//! 文件工作区页：左侧按目录树展示真实扫描到的文件，右侧 ffprobe 探测结果。

mod files;
mod info;
mod path_bar;
#[cfg(test)]
mod tests;
mod tree;

use crate::app::{DELETE_FILE, Shell};
use crate::components::{ghost_icon, primary_icon, search_input};
use crate::engine::{expand_home, home_dir};
use crate::i18n::tr;
use crate::tf;
use cpui::{IconName, Ui};
use files::{FileAction, FileEvents, files_panel, workspace_footer};
use info::info_panel;
use path_bar::{PathBarAction, path_bar};

const FOLDER_DIALOG: &str = "workspace-folder-dialog";

impl Shell {
    pub(super) fn workspace_page(&mut self, ui: &mut Ui<'_>, layout: &super::chrome::PaneLayout) {
        if let Some(paths) = ui.file_dialog_result(FOLDER_DIALOG)
            && let Some(path) = paths.first()
        {
            self.apply_workspace_path(ui, path.clone());
        }
        self.workspace_toolbar(ui, layout);
        let events = self.workspace_panels(ui, layout.width);
        workspace_footer(ui, self.settings.lang, events.file_count, &self.workspace);
        self.handle_file_events(ui, events);
    }

    fn workspace_toolbar(&mut self, ui: &mut Ui<'_>, layout: &super::chrome::PaneLayout) {
        let lang = self.settings.lang;
        let workspace = &mut self.workspace;
        let checked = workspace.selected_sources().count();
        let new_label = if checked > 0 {
            tf!(
                lang,
                "用 {checked} 个勾选文件新建任务",
                "New task for {checked} selected files"
            )
        } else {
            tr(lang, "从当前目录新建任务", "New task from this folder").into()
        };
        let (width, _) = ui.window_size();
        let mut path_action = PathBarAction::None;
        let mut extract = false;
        let mut create = false;
        let can_extract = workspace.focused_source().is_some();
        self.settings_dirty |= layout.toolbar(ui, &mut self.settings, |ui| {
            path_action = path_bar(
                ui,
                lang,
                &self.engine.workspace_dir,
                home_dir().as_deref(),
                &mut workspace.dir_input,
            );
            ui.row()
                .w(if width < 1100.0 { 145.0 } else { 176.0 })
                .children(|ui| {
                    search_input(
                        ui,
                        &mut workspace.query,
                        tr(lang, "筛选文件…", "Filter files…"),
                    );
                });
            let (icon, label) = if workspace.show_info {
                (
                    IconName::PanelRight,
                    tr(lang, "收起文件信息", "Hide file information"),
                )
            } else {
                (
                    IconName::PanelRightCollapsed,
                    tr(lang, "展开文件信息", "Show file information"),
                )
            };
            if ghost_icon(ui, icon, label) {
                workspace.show_info = !workspace.show_info;
            }
            let label = tr(lang, "提取当前文件", "Extract from current file");
            extract = ui
                .button(label)
                .icon(IconName::Scissors)
                .small()
                .icon_only()
                .ghost()
                .disabled(!can_extract)
                .tooltip(label)
                .clicked();
            create = primary_icon(ui, IconName::Plus, &new_label);
        });
        self.handle_path_action(ui, path_action);
        if create {
            self.open_new_task(ui, None);
        }
        if extract {
            self.open_extract_task(ui, None);
        }
    }

    fn handle_path_action(&mut self, ui: &mut Ui<'_>, action: PathBarAction) {
        let lang = self.settings.lang;
        match action {
            PathBarAction::None => {}
            PathBarAction::Refresh => {
                self.engine.rescan_workspace();
                self.workspace.reset_tree(&self.engine);
                ui.request_repaint();
            }
            PathBarAction::Jump(path) => self.apply_workspace_path(ui, path),
            PathBarAction::Apply => {
                let input = self.workspace.dir_input.trim();
                if !input.is_empty() {
                    self.apply_workspace_path(ui, expand_home(input));
                }
            }
            PathBarAction::Reset => {
                self.workspace.dir_input = self.engine.workspace_dir.to_string_lossy().into_owned();
            }
            PathBarAction::ChooseFolder => ui.show_file_dialog(
                FOLDER_DIALOG,
                cpui::FileDialog::open_folder()
                    .title(tr(lang, "选择工作区文件夹", "Choose workspace folder"))
                    .directory(self.engine.workspace_dir.clone()),
            ),
            PathBarAction::OpenFolder => {
                super::open_in_file_manager(&self.engine.workspace_dir, ui, lang)
            }
            PathBarAction::CopyPath => {
                ui.copy_text(self.engine.workspace_dir.to_string_lossy().into_owned());
                ui.toast(tr(lang, "已复制工作区路径", "Workspace path copied"))
                    .success();
            }
        }
    }

    fn workspace_panels(&mut self, ui: &mut Ui<'_>, width: f32) -> FileEvents {
        let workspace = &self.workspace;
        let render_list = |ui: &mut Ui<'_>, width| {
            files_panel(ui, workspace, &self.engine, &self.settings, width)
        };
        if !workspace.show_info {
            return render_list(ui, width);
        }

        let maximum = (width - 360.0).clamp(248.0, 430.0);
        let default_width = match ui.window_size().0 {
            w if w < 1100.0 => 272.0,
            w if w >= 1380.0 => 332.0,
            _ => 300.0,
        };
        let before = workspace.info_width.unwrap_or(default_width).min(maximum);
        let mut info_width = before;
        let mut events = FileEvents::default();
        // 右栏在同一帧使用左栏刚选中的文件。
        let cursor = std::cell::Cell::new(workspace.cursor);
        ui.row().fill().min_h(0).children(|ui| {
            ui.resizable(&mut info_width)
                .size_second()
                .min(248.0)
                .max(maximum)
                .min_rest(360.0)
                .first(|ui| {
                    events = render_list(ui, width - before);
                    cursor.set(events.cursor);
                })
                .second(|ui| {
                    let file = cursor.get().and_then(|index| workspace.files.get(index));
                    info_panel(ui, self.settings.lang, file, &self.engine)
                });
        });
        if (before - info_width).abs() > f32::EPSILON {
            self.workspace.info_width = Some(info_width);
        }
        events
    }

    fn handle_file_events(&mut self, ui: &mut Ui<'_>, events: FileEvents) {
        let workspace = &mut self.workspace;
        workspace.anchor = events.anchor;
        if workspace.cursor != events.cursor || !events.toggles.is_empty() {
            workspace.cursor = events.cursor;
            for (index, checked) in events.toggles {
                workspace.files[index].selected = checked;
            }
            ui.request_repaint();
        }
        // 目录变动会改变文件索引，等下一帧再按新列表请求探测。
        match events.action {
            Some(FileAction::EnterDir(path)) => return self.apply_workspace_path(ui, path),
            Some(FileAction::ToggleDir(path)) => {
                workspace.toggle_dir(&mut self.engine, path);
                ui.request_repaint();
                return;
            }
            Some(FileAction::CreateTask(path)) => self.open_new_task(ui, Some(&path)),
            Some(FileAction::ExtractTask(path)) => self.open_extract_task(ui, Some(&path)),
            Some(FileAction::Delete(path)) => {
                workspace.delete_target = Some(path);
                ui.open_dialog(DELETE_FILE);
            }
            None => {}
        }

        self.probe_visible_files(ui, events.visible);
    }

    fn probe_visible_files(&mut self, ui: &mut Ui<'_>, visible: Vec<usize>) {
        // 探测并发数有限，优先处理预览中的文件。
        if let Some(file) = self.workspace.focused_file() {
            self.engine.request_probe(&file.path);
            if self.workspace.show_info {
                self.engine.request_preview(&file.path);
            }
        }
        for index in visible {
            self.engine.request_probe(&self.workspace.files[index].path);
        }
        if self.engine.background_pending() {
            ui.request_repaint_after(std::time::Duration::from_millis(100));
        }
    }
}
