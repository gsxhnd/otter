use std::path::{Path, PathBuf};

use crate::media::{MediaInfo, StreamInfo, StreamKind};

use super::{PlannedJob, base_args, clean_format};

fn containers(kind: StreamKind, codec: &str) -> &'static [&'static str] {
    use StreamKind::{Audio, Subtitle, Video};
    match (kind, codec) {
        (Video, "h264" | "hevc" | "prores") => &["mkv", "mp4", "mov"],
        (Video, "vp8") => &["mkv", "webm"],
        (Video, "vp9") => &["mkv", "mp4", "webm"],
        (Video, "mjpeg" | "mpeg2video" | "ffv1") => &["mkv", "mp4", "mov"],
        (Audio, "aac" | "ac3" | "eac3" | "dts") => &["m4a", "mp4", "mkv", "mka", "wav"],
        (Audio, "alac") => &["m4a", "mp4", "mkv", "mka"],
        (Audio, "flac") => &["flac", "mp4", "mkv", "mka", "ogg", "opus", "wav"],
        (Audio, "mp3") => &["mp3", "mp4", "mkv", "mka", "wav"],
        (Audio, "opus") => &["opus", "mp4", "mkv", "mka", "ogg", "webm"],
        (
            Audio,
            "pcm_s16le" | "pcm_s24le" | "pcm_s32le" | "pcm_u8" | "pcm_f32le" | "pcm_f64le"
            | "pcm_s16be" | "pcm_s24be" | "pcm_s32be",
        ) => &["wav", "mp4", "mkv", "mka"],
        (Audio, "truehd" | "wavpack" | "ape" | "amr_nb") => &["mkv", "mka"],
        (Audio, "vorbis") => &["mkv", "mka", "ogg", "webm"],
        (Audio, "wmav2") => &["mkv", "mka", "asf", "wma"],
        (Audio, "aiff") => &["aiff", "mkv", "mka", "aif"],
        (Subtitle, "ass" | "ssa") => &["ass", "mkv", "mka", "ssa"],
        (Subtitle, "subrip" | "srt") => &["srt", "mkv", "mka"],
        (Subtitle, "mov_text") => &["mp4", "m4a"],
        (Subtitle, "webvtt") => &["vtt", "mkv", "mka", "webvtt"],
        (Subtitle, "dvdsub") => &["mkv", "mka", "vob"],
        (
            Subtitle,
            "text" | "microdvd" | "subviewer" | "hdmv_pgs_subtitle" | "dvb_subtitle" | "xsub",
        ) => &["mkv", "mka"],
        _ => &[],
    }
}

fn validate_suffix(
    input: &Path,
    stream: &StreamInfo,
    kind: StreamKind,
    suffix: &str,
) -> Result<(), String> {
    let allowed = containers(kind, &stream.codec);
    if !allowed.is_empty() && !allowed.contains(&suffix) {
        return Err(format!(
            "{} 的{} #{}：编码 {} 不能原样复制进 .{}（可用：{}）",
            input.display(),
            kind.label(),
            stream.index,
            stream.codec,
            suffix,
            allowed.join(" / ")
        ));
    }
    Ok(())
}

pub(super) fn validate_bulk(
    input: &Path,
    info: &MediaInfo,
    audio: Option<&str>,
    subtitle: Option<&str>,
) -> Result<(), String> {
    for (kind, suffix) in [(StreamKind::Audio, audio), (StreamKind::Subtitle, subtitle)] {
        let Some(suffix) = suffix else { continue };
        for stream in info.streams_of(kind) {
            validate_suffix(input, stream, kind, suffix)?;
        }
        if kind == StreamKind::Subtitle
            && matches!(suffix, "srt" | "ass" | "ssa" | "vtt" | "webvtt" | "sub")
            && info.streams_of(kind).count() > 1
        {
            return Err(format!(
                "{} 有多条字幕流，.{suffix} 只能装一条；请改用容器或逐轨提取",
                input.display()
            ));
        }
    }
    Ok(())
}

pub fn supports_track(kind: StreamKind) -> bool {
    matches!(
        kind,
        StreamKind::Video | StreamKind::Audio | StreamKind::Subtitle | StreamKind::Attachment
    )
}

pub fn build_track_job(
    input: &Path,
    stream: &StreamInfo,
    output_dir: &Path,
    requested: &str,
    overwrite: bool,
) -> Result<PlannedJob, String> {
    let kind = stream.kind.unwrap_or(StreamKind::Other);
    let letter = match kind {
        StreamKind::Video => 'v',
        StreamKind::Audio => 'a',
        StreamKind::Subtitle => 's',
        StreamKind::Attachment => 't',
        _ => return Err("该流类型不支持提取".into()),
    };
    let requested = clean_format(requested);
    let original = super::source_ext(input, "mkv");
    let allowed = containers(kind, &stream.codec);
    let suffix = if kind == StreamKind::Attachment {
        let suffix = super::source_ext(Path::new(&stream.file_name), "bin");
        if suffix.len() <= 16 && suffix.chars().all(|c| c.is_ascii_alphanumeric()) {
            suffix
        } else {
            "bin".into()
        }
    } else if !requested.is_empty() {
        if !requested.chars().all(|c| c.is_ascii_alphanumeric()) {
            return Err(format!("无效的输出后缀：{requested}"));
        }
        validate_suffix(input, stream, kind, &requested)?;
        requested
    } else if allowed.is_empty() {
        original
    } else if kind == StreamKind::Video && allowed.contains(&original.as_str()) {
        // 视频轨沿用源容器，不无谓地换封装。
        original
    } else {
        // 音频和字幕用表里第一个原生格式（subrip → srt、aac → m4a），
        // 而不是跟着源视频落进 .mkv。
        allowed[0].into()
    };
    super::path_text(input)?;
    super::path_text(output_dir)?;
    let stem = input.file_stem().unwrap_or_default().to_string_lossy();
    let index = stream.index;
    let output: PathBuf = output_dir.join(format!("{stem}.{letter}{index}.{suffix}"));
    let mut argv = base_args(overwrite);
    if kind == StreamKind::Attachment {
        argv.extend([
            format!("-dump_attachment:{index}"),
            output.to_string_lossy().into_owned(),
            "-i".into(),
            input.to_string_lossy().into_owned(),
            "-f".into(),
            "null".into(),
            "-".into(),
        ]);
    } else {
        argv.extend([
            "-i".into(),
            input.to_string_lossy().into_owned(),
            "-map".into(),
            format!("0:{index}"),
            "-c".into(),
            "copy".into(),
            output.to_string_lossy().into_owned(),
        ]);
    }
    Ok(PlannedJob {
        output,
        argv,
        label: format!("提取{} #{index}", kind.label()),
        notes: Vec::new(),
    })
}

/// 生成一条去掉已勾选流、其余流原样复制的视频子任务，原视频文件不会被改写。
pub fn build_remove_tracks_job<'a>(
    input: &Path,
    streams: impl IntoIterator<Item = &'a StreamInfo>,
    output_dir: &Path,
    input_format: &str,
) -> Result<PlannedJob, String> {
    let mut indices: Vec<i64> = streams
        .into_iter()
        .filter(|stream| matches!(stream.kind, Some(StreamKind::Audio | StreamKind::Subtitle)))
        .map(|stream| stream.index)
        .filter(|index| *index >= 0)
        .collect();
    if indices.is_empty() {
        return Err("没有可移除的音频或字幕轨道".into());
    }
    indices.sort_unstable();
    indices.dedup();
    let suffix = super::source_ext(input, input_format);
    super::path_text(input)?;
    super::path_text(output_dir)?;
    let stem = input.file_stem().unwrap_or_default().to_string_lossy();
    let output = output_dir.join(format!("{stem}.{suffix}"));
    let input_text = input.to_string_lossy().into_owned();
    let mut argv = base_args(false);
    argv.extend(["-i".into(), input_text, "-map".into(), "0".into()]);
    for index in indices {
        argv.push("-map".into());
        argv.push(format!("-0:{index}"));
    }
    argv.extend([
        "-c".into(),
        "copy".into(),
        output.to_string_lossy().into_owned(),
    ]);
    Ok(PlannedJob {
        output,
        argv,
        label: "去轨道".into(),
        notes: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stream(index: i64, kind: StreamKind, codec: &str) -> StreamInfo {
        StreamInfo {
            index,
            kind: Some(kind),
            codec: codec.into(),
            ..StreamInfo::default()
        }
    }

    fn output_name(input: &str, stream: &StreamInfo) -> String {
        let job = build_track_job(Path::new(input), stream, Path::new("/out"), "", false).unwrap();
        job.output
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned()
    }

    #[test]
    fn audio_and_subtitle_tracks_use_the_native_format() {
        let cases = [
            (stream(2, StreamKind::Subtitle, "subrip"), "movie.s2.srt"),
            (stream(3, StreamKind::Subtitle, "ass"), "movie.s3.ass"),
            (stream(4, StreamKind::Subtitle, "webvtt"), "movie.s4.vtt"),
            (
                stream(5, StreamKind::Subtitle, "hdmv_pgs_subtitle"),
                "movie.s5.mkv",
            ),
            (stream(6, StreamKind::Subtitle, "mov_text"), "movie.s6.mp4"),
            (stream(1, StreamKind::Audio, "aac"), "movie.a1.m4a"),
            (stream(1, StreamKind::Audio, "flac"), "movie.a1.flac"),
            (stream(1, StreamKind::Audio, "mp3"), "movie.a1.mp3"),
            (stream(1, StreamKind::Audio, "pcm_s16le"), "movie.a1.wav"),
            (stream(1, StreamKind::Audio, "truehd"), "movie.a1.mkv"),
        ];
        for (stream, name) in cases {
            assert_eq!(output_name("/videos/movie.mkv", &stream), name);
        }
    }

    #[test]
    fn video_tracks_keep_the_source_container() {
        let video = stream(0, StreamKind::Video, "h264");
        assert_eq!(output_name("/videos/movie.mp4", &video), "movie.v0.mp4");
        assert_eq!(output_name("/videos/movie.mkv", &video), "movie.v0.mkv");
        // 源容器装不下该编码时退回表里第一个。
        assert_eq!(output_name("/videos/movie.ts", &video), "movie.v0.mkv");
    }

    #[test]
    fn unknown_codecs_keep_the_source_extension() {
        let audio = stream(1, StreamKind::Audio, "some_new_codec");
        assert_eq!(output_name("/videos/movie.mkv", &audio), "movie.a1.mkv");
    }

    #[test]
    fn track_job_copies_one_stream_and_honours_overwrite() {
        let subtitle = stream(2, StreamKind::Subtitle, "subrip");
        let input = Path::new("/videos/movie.mkv");
        let job = build_track_job(input, &subtitle, Path::new("/out"), "", false).unwrap();
        let mut expected: Vec<String> = [
            "ffmpeg",
            "-hide_banner",
            "-nostdin",
            "-n",
            "-i",
            "/videos/movie.mkv",
            "-map",
            "0:2",
            "-c",
            "copy",
        ]
        .iter()
        .map(|arg| (*arg).to_owned())
        .collect();
        expected.push(
            Path::new("/out")
                .join("movie.s2.srt")
                .to_string_lossy()
                .into_owned(),
        );
        assert_eq!(job.argv, expected);
        assert_eq!(job.output, Path::new("/out").join("movie.s2.srt"));
        assert_eq!(job.label, "提取字幕 #2");

        let job = build_track_job(input, &subtitle, Path::new("/out"), "", true).unwrap();
        assert!(job.argv.contains(&"-y".to_string()));
        assert!(!job.argv.contains(&"-n".to_string()));
    }

    #[test]
    fn requested_suffix_must_be_able_to_hold_the_codec() {
        let subtitle = stream(2, StreamKind::Subtitle, "subrip");
        let input = Path::new("/videos/movie.mkv");
        let job = build_track_job(input, &subtitle, Path::new("/out"), ".SRT", false).unwrap();
        assert_eq!(job.output, Path::new("/out/movie.s2.srt"));

        let error = build_track_job(input, &subtitle, Path::new("/out"), "mp4", false).unwrap_err();
        assert!(error.contains("不能原样复制进 .mp4"), "{error}");
    }
}
