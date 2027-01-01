mod chrome;
pub mod presets;
pub mod queue;
pub mod settings;
pub mod sheets;
pub mod workspace;

use crate::i18n::{Lang, tr};
use cpui::Ui;
use std::path::Path;

/// 用系统文件管理器打开目录，供工作区和任务输出入口共用。
fn open_in_file_manager(dir: &Path, ui: &mut Ui<'_>, lang: Lang) {
    let program = if cfg!(target_os = "macos") {
        "open"
    } else if cfg!(windows) {
        "explorer"
    } else if cfg!(unix) {
        "xdg-open"
    } else {
        ""
    };
    if !program.is_empty() && std::process::Command::new(program).arg(dir).spawn().is_ok() {
        ui.toast(tr(lang, "已在文件管理器中打开", "Opened in file manager"))
            .success();
    } else {
        ui.toast(tr(
            lang,
            "打开文件管理器失败",
            "Could not open file manager",
        ))
        .danger();
    }
}
