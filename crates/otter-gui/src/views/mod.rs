mod chrome;
pub mod presets;
pub mod queue;
pub mod settings;
pub mod sheets;
pub mod workspace;

use crate::i18n::{Lang, tr};
use cpui::Ui;
use std::path::Path;

/// 取消、系统无法打开对话框和文件名无法写入任务快照是不同的结果。
pub(crate) fn chosen_path(
    ui: &mut Ui<'_>,
    key: impl std::hash::Hash,
    lang: Lang,
) -> Option<std::path::PathBuf> {
    match ui.file_dialog_outcome(key)? {
        cpui::FileDialogOutcome::Chosen(paths) => {
            let path = paths.first()?;
            match otter_ffmpeg::command::path_text(path) {
                Ok(_) => Some(path.clone()),
                Err(error) => {
                    ui.toast(error).danger();
                    None
                }
            }
        }
        cpui::FileDialogOutcome::Unavailable => {
            let message = if cfg!(target_os = "linux") {
                tr(
                    lang,
                    "文件选择器不可用，请安装 Zenity、KDialog 或配置桌面门户。",
                    "Install Zenity, KDialog, or a desktop portal for file selection.",
                )
            } else {
                tr(
                    lang,
                    "系统文件选择器不可用",
                    "System file picker unavailable",
                )
            };
            ui.toast(message).danger();
            None
        }
        _ => None,
    }
}

thread_local! {
    // 工作区、任务和子任务共享主窗口；切换页面后也要回报启动结果。
    static OPEN_RESULTS: std::cell::RefCell<Vec<tokio::sync::oneshot::Receiver<bool>>> = const { std::cell::RefCell::new(Vec::new()) };
}

pub(crate) fn report_open_results(ui: &mut Ui<'_>, lang: Lang) {
    use tokio::sync::oneshot::error::TryRecvError;
    OPEN_RESULTS.with_borrow_mut(|results| {
        results.retain_mut(|rx| {
            match rx.try_recv() {
                Err(TryRecvError::Empty) => return true,
                Ok(true) => {
                    ui.toast(tr(lang, "已在文件管理器中打开", "Opened in file manager"))
                        .success();
                }
                _ => {
                    ui.toast(tr(
                        lang,
                        "打开文件管理器失败",
                        "Could not open file manager",
                    ))
                    .danger();
                }
            }
            false
        })
    });
}

fn open_in_file_manager(dir: &Path, ui: &mut Ui<'_>) {
    let dir = dir.to_owned();
    let wake = ui.waker();
    let (tx, rx) = tokio::sync::oneshot::channel();
    OPEN_RESULTS.with_borrow_mut(|results| results.push(rx));
    crate::engine::runtime_handle().spawn_blocking(move || {
        let ok = std::path::absolute(dir).is_ok_and(|dir| open_folder(&dir));
        let _ = tx.send(ok);
        wake.wake();
    });
}

#[cfg(not(windows))]
fn open_folder(dir: &Path) -> bool {
    let program = if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    std::process::Command::new(program)
        .arg(dir)
        .status()
        .is_ok_and(|status| status.success())
}

#[cfg(windows)]
fn open_folder(dir: &Path) -> bool {
    use std::os::windows::ffi::OsStrExt;
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};

    // Explorer 的进程退出码不能表示目录是否打开，使用系统 Shell 的返回值。
    if !dir.is_dir() {
        return false;
    }
    let path: Vec<u16> = dir.as_os_str().encode_wide().chain([0]).collect();
    // SAFETY: path 以 NUL 结尾并在整个调用期间有效；其余指针为可选参数。
    let result = unsafe {
        ShellExecuteW(
            null_mut(),
            null(),
            path.as_ptr(),
            null(),
            null(),
            SW_SHOWNORMAL,
        )
    };
    result as isize > 32
}
