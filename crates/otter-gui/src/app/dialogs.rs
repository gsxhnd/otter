use std::path::Path;

use cpui::Ui;
use otter_core::model::Status;

use crate::i18n::{Lang, tr};
use crate::model::{ExtractDraft, FormSnapshot, Page, TaskDraft};
use crate::tf;
use crate::views::settings::shortcut_list;
use crate::views::sheets::{FormAction, SubmitMode, TaskDialog, extract_form, new_task_form};

use super::{
    DELETE_FILE, DELETE_PRESET, DELETE_TASK, EXTRACT_TASK, NEW_TASK, RENAME_TASK, SHORTCUTS, Shell,
};

fn confirm_delete(
    ui: &mut Ui<'_>,
    lang: Lang,
    key: &str,
    title: String,
    description: &str,
) -> bool {
    ui.alert_dialog(key, title)
        .description(description)
        .cancel(tr(lang, "取消", "Cancel"))
        .confirm(tr(lang, "删除", "Delete"))
        .danger()
        .confirmed()
}

impl Shell {
    /// 右键指定的源文件优先；从工作区工具栏新建时才采用勾选清单。
    pub fn open_new_task(&mut self, ui: &mut Ui<'_>, source: Option<&Path>) {
        if let Err(error) =
            otter_ffmpeg::command::path_text(source.unwrap_or(&self.engine.workspace_dir))
        {
            ui.toast(error).danger();
            return;
        }
        self.draft = TaskDraft::for_workspace(&self.engine.workspace_dir, source);
        if source.is_none() && self.page == Page::Workspace {
            self.draft.checked_files = self
                .workspace
                .selected_sources()
                .map(|file| file.path.clone())
                .collect();
        }
        self.open_create_dialog(ui, NEW_TASK);
    }

    pub fn open_extract_task(&mut self, ui: &mut Ui<'_>, source: Option<&Path>) {
        let focused = self
            .workspace
            .focused_source()
            .filter(|_| self.page == Page::Workspace)
            .map(|file| file.path.as_path());
        let source = source.or(focused).unwrap_or_else(|| Path::new(""));
        let Ok(source) = otter_ffmpeg::command::path_text(source) else {
            ui.toast(tr(
                self.settings.lang,
                "源文件名不是有效的 UTF-8，请重命名后重试",
                "Rename the source file to a valid UTF-8 name",
            ))
            .danger();
            return;
        };
        self.extract = ExtractDraft::new(source);
        self.open_create_dialog(ui, EXTRACT_TASK);
    }

    fn open_create_dialog(&mut self, ui: &mut Ui<'_>, key: &'static str) {
        self.form_error.clear();
        self.edit_target = None;
        ui.open_dialog(key);
    }

    /// 用任务保存的表单快照重新打开表单；正在执行或没有快照时给出提示。
    pub fn open_edit_task(&mut self, ui: &mut Ui<'_>, task_id: &str) {
        let lang = self.settings.lang;
        let task = self.engine.task(task_id);
        if self.engine.is_running(task_id)
            || task.is_some_and(|task| task.status == Status::Running)
        {
            ui.toast(tr(
                lang,
                "执行中的任务不能修改",
                "A running task cannot be edited",
            ))
            .warning();
            return;
        }
        let Some(snapshot) = task
            .and_then(|task| task.task_form.as_ref())
            .and_then(FormSnapshot::from_task_form)
        else {
            ui.toast(tr(
                lang,
                "这个任务没有保存创建表单，无法修改；可以重命名或重新执行",
                "This task has no saved form to edit; rename or run it again instead",
            ))
            .warning();
            return;
        };
        match snapshot {
            FormSnapshot::Task(form) => {
                let preset = self
                    .engine
                    .presets
                    .iter()
                    .position(|preset| preset.id == form.preset)
                    .unwrap_or(0);
                self.draft = form.into_draft(preset);
                ui.open_dialog(NEW_TASK);
            }
            FormSnapshot::Extract(form) => {
                self.extract = form;
                ui.open_dialog(EXTRACT_TASK);
            }
        }
        self.edit_target = Some(task_id.to_string());
        self.form_error.clear();
    }

    pub(super) fn overlays(&mut self, ui: &mut Ui<'_>) {
        self.task_dialog(ui, TaskDialog::Video);
        self.task_dialog(ui, TaskDialog::Extract);
        self.rename_dialog(ui);
        self.delete_task_dialog(ui);
        self.delete_preset_dialog(ui);
        self.delete_file_dialog(ui);
        self.shortcuts_dialog(ui);
    }

    fn task_dialog(&mut self, ui: &mut Ui<'_>, dialog: TaskDialog) {
        let lang = self.settings.lang;
        let mode = if self.edit_target.is_some() {
            SubmitMode::Edit
        } else if self.settings.auto_start {
            SubmitMode::Start
        } else {
            SubmitMode::Queue
        };
        let key = match dialog {
            TaskDialog::Video => NEW_TASK,
            TaskDialog::Extract => EXTRACT_TASK,
        };
        let title = match (dialog, mode) {
            (TaskDialog::Video, SubmitMode::Edit) => tr(lang, "修改任务", "Edit Task"),
            (TaskDialog::Video, _) => tr(lang, "新建任务", "New Task"),
            (TaskDialog::Extract, SubmitMode::Edit) => {
                tr(lang, "修改提取任务", "Edit extract task")
            }
            (TaskDialog::Extract, _) => tr(lang, "提取单个文件", "Extract one file"),
        };
        let action = dialog.show(ui, key, lang, title, &self.form_error, |ui| {
            let workspace = &self.engine.workspace_dir;
            match dialog {
                TaskDialog::Video => new_task_form(
                    ui,
                    lang,
                    &mut self.draft,
                    workspace,
                    &self.engine.presets,
                    mode,
                ),
                TaskDialog::Extract => extract_form(ui, lang, &mut self.extract, workspace, mode),
            }
        });
        if ui.dialog_dismissed(key) {
            self.form_error.clear();
            self.edit_target = None;
            return;
        }
        match action {
            FormAction::None => return,
            FormAction::Cancel => {}
            FormAction::Submit => {
                let edit_id = self.edit_target.as_deref();
                let result = match dialog {
                    TaskDialog::Video => self.engine.save_task(&self.draft, edit_id),
                    TaskDialog::Extract => self.engine.save_extract_task(&self.extract, edit_id),
                };
                match result {
                    Ok(id) => self.task_saved(ui, &id, mode),
                    Err(error) => {
                        self.form_error = error;
                        ui.request_repaint();
                        return;
                    }
                }
            }
        }
        self.form_error.clear();
        self.edit_target = None;
        ui.close_dialog(key);
    }

    fn task_saved(&mut self, ui: &mut Ui<'_>, id: &str, mode: SubmitMode) {
        self.select_task(id);
        let lang = self.settings.lang;
        let message = match mode {
            SubmitMode::Edit => tr(lang, "任务已更新", "Task updated"),
            SubmitMode::Queue => tr(lang, "已加入队列", "Added to queue"),
            SubmitMode::Start => {
                if let Err(error) = self.engine.start(id) {
                    ui.toast(tf!(
                        lang,
                        "已入队，但启动失败：{error}",
                        "Queued, but could not start: {error}"
                    ))
                    .danger();
                    return;
                }
                tr(lang, "已加入并开始执行", "Added and started")
            }
        };
        ui.toast(message).success();
    }

    fn rename_dialog(&mut self, ui: &mut Ui<'_>) {
        if self.rename_target.is_none() {
            return;
        }
        let lang = self.settings.lang;
        let mut save = false;
        let mut cancel = false;
        {
            let text = &mut self.rename_text;
            let title = tr(lang, "重命名任务", "Rename Task");
            let prompt = tr(lang, "输入新的任务名称", "Enter a new task name");
            let empty_label = tr(lang, "任务名称不能为空", "Task name cannot be empty");
            let cancel_label = tr(lang, "取消", "Cancel");
            let save_label = tr(lang, "保存", "Save");
            ui.dialog(RENAME_TASK).title(title).children(|ui| {
                let t = ui.theme();
                ui.column().w_fill().gap(12).children(|ui| {
                    ui.text(prompt).text_sm().muted();
                    if ui.text_input(text).autofocus().w_fill().submitted() {
                        save = true;
                    }
                    let empty = text.trim().is_empty();
                    if empty {
                        ui.text(empty_label).text_sm().text_color(t.danger);
                    }
                    ui.row().w_fill().justify_end().gap(8).children(|ui| {
                        if ui.button(cancel_label).outline().clicked() {
                            cancel = true;
                        }
                        if ui.button(save_label).primary().disabled(empty).clicked() {
                            save = true;
                        }
                    });
                });
            });
        }
        if save && let Some(id) = self.rename_target.as_deref() {
            match self.engine.rename(id, &self.rename_text) {
                Ok(()) => {
                    ui.toast(tr(lang, "已重命名任务", "Task renamed")).success();
                }
                Err(error) => {
                    ui.toast(error).danger();
                }
            }
        }
        if cancel || save {
            ui.close_dialog(RENAME_TASK);
        }
        if cancel || save || ui.dialog_dismissed(RENAME_TASK) {
            self.rename_target = None;
        }
    }

    fn delete_task_dialog(&mut self, ui: &mut Ui<'_>) {
        let Some(id) = self.delete_target.as_deref() else {
            return;
        };
        let lang = self.settings.lang;
        let title = self
            .engine
            .task(id)
            .map(|task| task.title.as_str())
            .unwrap_or(tr(lang, "任务", "Task"));
        let confirmed = confirm_delete(
            ui,
            lang,
            DELETE_TASK,
            tf!(lang, "删除任务「{title}」？", "Delete task “{title}”?"),
            tr(
                lang,
                "任务记录和子任务进度会从列表与数据库中移除；已经生成的输出文件不会被删除。",
                "The task record and subtask progress are removed from the list and database; generated output files are kept.",
            ),
        );
        if confirmed {
            let result = self.engine.delete(id);
            self.delete_target = None;
            match result {
                Ok(()) => {
                    self.queue.reconcile(self.engine.tasks.len());
                    ui.toast(tr(lang, "任务已删除", "Task deleted")).success();
                }
                Err(error) => {
                    ui.toast(error).danger();
                }
            }
        } else if ui.dialog_dismissed(DELETE_TASK) {
            self.delete_target = None;
        }
    }

    fn delete_preset_dialog(&mut self, ui: &mut Ui<'_>) {
        let Some(index) = self.delete_preset_target else {
            return;
        };
        let lang = self.settings.lang;
        let name = self
            .engine
            .presets
            .get(index)
            .map(|preset| preset.name.as_str())
            .unwrap_or(tr(lang, "预设", "Preset"));
        let confirmed = confirm_delete(
            ui,
            lang,
            DELETE_PRESET,
            tf!(lang, "删除预设「{name}」？", "Delete preset “{name}”?"),
            tr(
                lang,
                "仅删除这条预设配置；使用该预设的历史任务记录不受影响。",
                "Only this preset is removed; historical task records are unaffected.",
            ),
        );
        if confirmed {
            self.delete_preset_target = None;
            if index < self.engine.presets.len() {
                self.engine.presets.remove(index);
                if self.selected_preset > index {
                    self.selected_preset -= 1;
                }
                if self.selected_preset >= self.engine.presets.len() {
                    self.selected_preset = self.engine.presets.len().saturating_sub(1);
                }
                if let Err(error) = self.engine.save_presets() {
                    ui.toast(error).danger();
                } else {
                    ui.toast(tr(lang, "预设已删除", "Preset deleted")).success();
                }
            }
        } else if ui.dialog_dismissed(DELETE_PRESET) {
            self.delete_preset_target = None;
        }
    }

    fn delete_file_dialog(&mut self, ui: &mut Ui<'_>) {
        let Some(path) = self.workspace.delete_target.as_deref() else {
            return;
        };
        let lang = self.settings.lang;
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.to_string_lossy().into_owned());
        let confirmed = confirm_delete(
            ui,
            lang,
            DELETE_FILE,
            tf!(lang, "删除文件「{name}」？", "Delete file “{name}”?"),
            tr(
                lang,
                "文件会从磁盘上删除，无法恢复。",
                "The file is removed from disk and cannot be recovered.",
            ),
        );
        if confirmed {
            let result = self.engine.delete_workspace_file(path);
            self.workspace.delete_target = None;
            match result {
                Ok(()) => {
                    self.workspace.sync_files(&self.engine);
                    ui.toast(tf!(lang, "已删除「{name}」", "Deleted “{name}”"))
                        .success();
                }
                Err(error) => {
                    ui.toast(error).danger();
                }
            }
        } else if ui.dialog_dismissed(DELETE_FILE) {
            self.workspace.delete_target = None;
        }
    }

    fn shortcuts_dialog(&mut self, ui: &mut Ui<'_>) {
        let lang = self.settings.lang;
        let mut close = false;
        let title = tr(lang, "键盘快捷键", "Keyboard Shortcuts");
        ui.dialog(SHORTCUTS).title(title).children(|ui| {
            ui.column().w(440.0).gap(4).children(|ui| {
                shortcut_list(ui, lang);
                ui.row().w_fill().justify_end().pt(8).children(|ui| {
                    if ui
                        .button(tr(lang, "关闭", "Close"))
                        .primary()
                        .small()
                        .clicked()
                    {
                        close = true;
                    }
                });
            });
        });
        if close {
            ui.close_dialog(SHORTCUTS);
        }
    }
}
