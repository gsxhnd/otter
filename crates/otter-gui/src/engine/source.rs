use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};

use otter_ffmpeg::media;

/// 勾选文件时只检查这份清单，避免重新扫描把未勾选的文件带进批次。
pub(super) fn task_inputs<'a>(
    source: &Path,
    output: &Path,
    checked: &'a [PathBuf],
) -> Result<Cow<'a, [PathBuf]>, String> {
    if !checked.is_empty() {
        if let Some(missing) = checked.iter().find(|path| !path.is_file()) {
            return Err(format!("勾选的源文件已不存在：{}", missing.display()));
        }
        return Ok(Cow::Borrowed(checked));
    }
    if !source.is_file() && !source.is_dir() {
        return Err(format!("源路径不存在或不是文件/目录：{}", source.display()));
    }
    media::scan_inputs(source, output)
        .map(Cow::Owned)
        .map_err(|error| format!("扫描源目录失败：{error}"))
}

pub(crate) fn expand_home(raw: &str) -> PathBuf {
    let trimmed = raw.trim();
    if trimmed == "~" {
        return home_dir().unwrap_or_else(|| PathBuf::from("~"));
    }
    if let Some(rest) = trimmed
        .strip_prefix("~/")
        .or_else(|| trimmed.strip_prefix("~\\"))
        && let Some(home) = home_dir()
    {
        return home.join(rest);
    }
    PathBuf::from(trimmed)
}

pub(crate) fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

/// 在后台生成输入清单。未修改的目录任务提交时仍会重新扫描。
#[derive(Default)]
pub struct SourcePreview {
    request: Option<(String, String)>,
    receiver: Option<Receiver<Option<Vec<PathBuf>>>>,
    pub files: Option<Vec<PathBuf>>,
}

impl SourcePreview {
    pub fn update(&mut self, source: &str, output: &str) {
        if let Some(receiver) = &self.receiver {
            match receiver.try_recv() {
                Ok(files) => self.files = files,
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => self.files = None,
            }
            self.receiver = None;
        }
        if self
            .request
            .as_ref()
            .is_some_and(|(last_source, last_output)| {
                last_source == source && last_output == output
            })
        {
            return;
        }
        let (source, output) = (source.to_owned(), output.to_owned());
        self.request = Some((source.clone(), output.clone()));
        self.files = None;
        let (sender, receiver) = mpsc::channel();
        self.receiver = Some(receiver);
        super::runtime_handle().spawn_blocking(move || {
            let source = expand_home(&source);
            let files = task_output(&source, &output)
                .and_then(|output| task_inputs(&source, &output, &[]).map(Cow::into_owned))
                .ok();
            let _ = sender.send(files);
            super::notify::wake();
        });
    }

    pub fn is_pending(&self) -> bool {
        self.receiver.is_some()
    }
}

/// 任务可能在另一个工作目录恢复。只补全绝对路径，不改变符号链接语义。
pub(super) fn task_path(path: &Path) -> Result<PathBuf, String> {
    otter_ffmpeg::command::path_text(path)?;
    let path = std::path::absolute(path)
        .map_err(|error| format!("无法解析路径 {}：{error}", path.display()))?;
    otter_ffmpeg::command::path_text(&path)?;
    Ok(path)
}

pub(super) fn task_output(source: &Path, output: &str) -> Result<PathBuf, String> {
    let path = if !output.trim().is_empty() {
        expand_home(output)
    } else if source.is_dir() {
        source.join("result")
    } else {
        source
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .join("result")
    };
    // 目录扫描和实际执行应指向同一个输出目录。
    task_path(&path)
}

/// 提取任务的输出目录：源文件所在目录下的 `result/`，每条轨道写一个文件。
pub(crate) fn extract_dir(source: &Path) -> PathBuf {
    source
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join("result")
}
