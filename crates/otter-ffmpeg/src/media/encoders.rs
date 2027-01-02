use std::collections::HashSet;
use std::time::Duration;

use crate::command::{parse_advance, preset_args};
use crate::model::Preset;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EncoderIssue {
    DetectionFailed,
    Missing,
    Hardware,
}

#[derive(Default)]
pub struct VideoEncoders {
    available: HashSet<String>,
    failed_hardware: HashSet<String>,
}

impl VideoEncoders {
    /// 列表只能说明编译时启用了编码器；硬件还需要能初始化设备和驱动。
    pub async fn detect() -> Self {
        let mut command = super::media_command_tokio("ffmpeg");
        command
            .args(["-hide_banner", "-encoders"])
            .kill_on_drop(true);
        let Ok(Ok(output)) = tokio::time::timeout(Duration::from_secs(8), command.output()).await
        else {
            return Self::default();
        };
        if !output.status.success() {
            return Self::default();
        }
        let mut result = Self::parse(&String::from_utf8_lossy(&output.stdout));
        for codec in ["h264_videotoolbox", "hevc_nvenc"] {
            if result.available.contains(codec) && !hardware_works(codec).await {
                result.failed_hardware.insert(codec.to_owned());
            }
        }
        result
    }

    fn parse(text: &str) -> Self {
        let available = text
            .lines()
            .filter_map(|line| {
                let mut columns = line.split_whitespace();
                let flags = columns.next()?;
                let name = columns.next()?;
                (flags.starts_with('V') && name != "=").then(|| name.to_owned())
            })
            .collect();
        Self {
            available,
            ..Self::default()
        }
    }

    pub fn issue(&self, codec: &str) -> Option<EncoderIssue> {
        if self.available.is_empty() {
            Some(EncoderIssue::DetectionFailed)
        } else if self.failed_hardware.contains(codec) {
            Some(EncoderIssue::Hardware)
        } else if !matches!(codec, "copy" | "h264" | "hevc") && !self.available.contains(codec) {
            Some(EncoderIssue::Missing)
        } else {
            None
        }
    }

    /// 以实际输出选项为准，避免自定义参数覆盖结构化编码器后仍被错误禁用。
    pub fn preset_issue(&self, preset: &Preset) -> Option<EncoderIssue> {
        if preset.command_args.is_none() && preset.args.trim().is_empty() {
            return self.issue(&preset.codec);
        }
        let args = parse_advance(&preset_args(preset)).ok()?;
        self.command_issue(&args)
    }

    pub fn command_issue(&self, args: &[String]) -> Option<EncoderIssue> {
        if args.iter().any(|arg| arg == "-vn") {
            return None;
        }
        let pair = args.windows(2).rev().find(|pair| {
            matches!(
                pair[0].as_str(),
                "-c:v" | "-codec:v" | "-vcodec" | "-c" | "-codec" | "-c:v:0"
            )
        })?;
        // 允许用户在高级参数里使用 FFmpeg 的编码别名或其他自定义编码器。
        match pair[1].as_str() {
            codec @ ("libx264" | "libx265" | "prores_ks" | "h264_videotoolbox" | "hevc_nvenc"
            | "copy") => self.issue(codec),
            _ => None,
        }
    }
}

async fn hardware_works(codec: &str) -> bool {
    // 只编码一帧合成画面，不读取用户素材，不产生文件。
    let mut command = super::media_command_tokio("ffmpeg");
    command
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=size=640x480:rate=1",
            "-frames:v",
            "1",
            "-pix_fmt",
            "nv12",
            "-c:v",
            codec,
            "-f",
            "null",
            "-",
        ])
        .kill_on_drop(true);
    matches!(tokio::time::timeout(Duration::from_secs(8), command.output()).await,
        Ok(Ok(output)) if output.status.success())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distinguishes_missing_encoder_from_device_failure_and_custom_override() {
        let mut encoders =
            VideoEncoders::parse(" V..... = Video\n V....D hevc_nvenc NVIDIA\n A..... aac AAC");
        assert_eq!(encoders.issue("libx264"), Some(EncoderIssue::Missing));
        assert_eq!(encoders.issue("aac"), Some(EncoderIssue::Missing));
        assert_eq!(encoders.issue("hevc_nvenc"), None);
        encoders.failed_hardware.insert("hevc_nvenc".into());
        let mut preset = Preset::new("p", "测试");
        preset.codec = "hevc_nvenc".into();
        assert_eq!(encoders.preset_issue(&preset), Some(EncoderIssue::Hardware));
        preset.command_args = Some("-c:v copy".into());
        assert_eq!(encoders.preset_issue(&preset), None);
        assert_eq!(
            VideoEncoders::parse(" V..... = Video").issue("libx264"),
            Some(EncoderIssue::DetectionFailed)
        );
    }
}
