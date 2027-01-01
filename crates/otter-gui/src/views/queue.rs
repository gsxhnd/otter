//! 任务队列页：左侧任务列表，右侧当前任务的进度、子任务、命令与日志。

mod detail;
mod list;
mod subtask;

use crate::app::{DELETE_TASK, RENAME_TASK, Shell};
use crate::components::{ghost_icon, primary_icon, search_input};
use crate::i18n::{Lang, tr};
use cpui::{IconName, Ui};
use list::{empty_queue, queue_filters, queue_list, visible_tasks};
use otter_core::model::Status;
use otter_ffmpeg::command::format_command;
use std::path::Path;

#[derive(Clone, Copy)]
enum TaskAction {
    Select,
    Primary,
    Edit,
    Rename,
    Rerun,
    CopyCmd,
    Delete,
    OpenOutput,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TaskMenu {
    Row,
    Detail,
}

/// 详情页把等待中、失败任务的编辑入口放在主按钮旁。
fn show_edit_button(status: Status) -> bool {
    matches!(status, Status::Queued | Status::Failed)
}

fn task_menu(ui: &mut Ui<'_>, lang: Lang, status: Status, menu: TaskMenu) -> Option<TaskAction> {
    let running = status == Status::Running;
    let mut action = None;
    if (menu == TaskMenu::Row || (!running && !show_edit_button(status)))
        && ui
            .menu_item(tr(lang, "修改任务", "Edit task"))
            .icon(IconName::Settings)
            .disabled(running)
            .clicked()
    {
        action = Some(TaskAction::Edit);
    }
    if ui
        .menu_item(tr(lang, "重命名任务", "Rename task"))
        .icon(IconName::Edit)
        .clicked()
    {
        action = Some(TaskAction::Rename);
    }
    match menu {
        TaskMenu::Row => {
            if ui
                .menu_item(tr(lang, "重新执行任务", "Run task again"))
                .icon(IconName::RotateCcw)
                .disabled(running)
                .clicked()
            {
                action = Some(TaskAction::Rerun);
            }
            ui.menu_separator();
        }
        TaskMenu::Detail => {
            if ui
                .menu_item(tr(lang, "复制当前命令", "Copy current command"))
                .icon(IconName::Copy)
                .clicked()
            {
                action = Some(TaskAction::CopyCmd);
            }
        }
    }
    if ui
        .menu_item(tr(lang, "删除任务", "Delete task"))
        .icon(IconName::Trash)
        .disabled(running)
        .danger()
        .clicked()
    {
        action = Some(TaskAction::Delete);
    }
    action
}

impl Shell {
    pub(super) fn queue_page(&mut self, ui: &mut Ui<'_>, layout: &super::chrome::PaneLayout) {
        self.queue_toolbar(ui, layout);
        let tasks = &self.engine.tasks;
        let lang = self.settings.lang;
        if tasks.is_empty() {
            empty_queue(self, ui, lang);
            return;
        }

        let queue = &mut self.queue;
        let visible = visible_tasks(tasks, &queue.query, queue.filter);
        let selected = queue.visible_selection(&visible);
        let mut row_action = None;
        let mut detail_action = None;
        ui.row().fill().min_h(0).children(|ui| {
            ui.resizable(&mut queue.width)
                .min(228.0)
                .max(380.0)
                .min_rest(425.0)
                .first(|ui| {
                    row_action = queue_list(ui, lang, tasks, &visible, selected);
                })
                .second(|ui| {
                    detail_action = detail::detail_pane(
                        ui,
                        lang,
                        selected.map(|index| &tasks[index]),
                        &mut queue.detail_tab,
                        &mut queue.subtask,
                    );
                });
        });

        // 详情操作属于本帧显示的任务；列表操作始终使用被点击的行。
        if let Some((index, _)) = row_action
            && queue.select_row(index)
        {
            ui.request_repaint();
        }
        if let Some((index, action)) = row_action.or(selected.zip(detail_action)) {
            self.handle_task_action(ui, index, action);
        }
    }

    fn queue_toolbar(&mut self, ui: &mut Ui<'_>, layout: &super::chrome::PaneLayout) {
        let lang = self.settings.lang;
        let mut open_new = false;
        let mut refresh = false;
        let narrow = ui.window_size().0 < 1100.0;
        self.settings_dirty |= layout.toolbar(ui, &mut self.settings, |ui| {
            queue_filters(ui, lang, &self.engine.tasks, &mut self.queue.filter);
            ui.spacer();
            ui.row()
                .w(if narrow { 142.0 } else { 176.0 })
                .children(|ui| {
                    search_input(
                        ui,
                        &mut self.queue.query,
                        tr(lang, "搜索任务…", "Search tasks…"),
                    );
                });
            refresh = ghost_icon(
                ui,
                IconName::Refresh,
                tr(lang, "从数据库重新加载", "Reload from database"),
            );
            open_new = primary_icon(ui, IconName::Plus, tr(lang, "新建任务", "New Task"));
        });
        if refresh {
            self.refresh();
            ui.toast(tr(lang, "已从数据库重新加载", "Reloaded from database"))
                .success();
        }
        if open_new {
            self.open_new_task(ui, None);
        }
    }

    fn handle_task_action(&mut self, ui: &mut Ui<'_>, index: usize, action: TaskAction) {
        let lang = self.settings.lang;
        let task = &self.engine.tasks[index];
        let id = task.id.clone();
        match action {
            TaskAction::Select => {}
            TaskAction::Edit => self.open_edit_task(ui, &id),
            TaskAction::Rename => {
                self.rename_text.clone_from(&task.title);
                self.rename_target = Some(id);
                ui.open_dialog(RENAME_TASK);
            }
            TaskAction::Delete => {
                self.delete_target = Some(id);
                ui.open_dialog(DELETE_TASK);
            }
            TaskAction::Primary => {
                if task.status == Status::Running {
                    self.engine.stop(&id);
                } else if let Err(error) = self.engine.start(&id) {
                    ui.toast(error).danger();
                }
            }
            TaskAction::Rerun => match self.engine.rerun(&id) {
                Ok(()) => {
                    ui.toast(tr(lang, "已重新执行任务", "Task started again"))
                        .success();
                }
                Err(error) => {
                    ui.toast(error).danger();
                }
            },
            TaskAction::CopyCmd => {
                ui.copy_text(format_command(&task.command));
                ui.toast(tr(lang, "已复制命令", "Command copied")).success();
            }
            TaskAction::OpenOutput => open_output_location(ui, lang, &task.output),
        }
    }
}

fn open_output_location(ui: &mut Ui<'_>, lang: crate::i18n::Lang, path: &str) {
    let output = Path::new(path);
    let directory = if output.is_dir() {
        Some(output)
    } else {
        output.parent().map(|parent| {
            if parent.as_os_str().is_empty() {
                Path::new(".")
            } else {
                parent
            }
        })
    };
    if let Some(directory) = directory.filter(|path| path.is_dir()) {
        super::open_in_file_manager(directory, ui, lang);
    } else {
        ui.toast(tr(
            lang,
            "输出目录尚不存在",
            "Output folder does not exist yet",
        ))
        .warning();
    }
}
