use std::path::Path;

use cpui::{CursorIcon, IconName, Ui};
use otter_core::model::{Attempt, Status, Task};
use otter_ffmpeg::command::input_paths;

use crate::components::{divider, ghost_icon, section_label};
use crate::i18n::{Lang, tr};
use crate::model::StatusExt;
use crate::settings::selected_fill;
use crate::tf;

use super::detail::{command_panel, logs_panel};
use super::open_output_location;

fn output_at(task: &Task, index: usize) -> Option<&str> {
    task.outputs
        .get(index)
        .map(String::as_str)
        .filter(|path| !path.is_empty())
}

pub(super) fn subtasks_panel(ui: &mut Ui<'_>, lang: Lang, task: &Task) -> Option<usize> {
    if task.subtasks.is_empty() {
        ui.column()
            .fill()
            .p(16)
            .items_center()
            .justify_center()
            .children(|ui| {
                ui.empty(tr(lang, "没有子任务", "No subtasks"));
            });
        return None;
    }
    let t = ui.theme();
    let mut selected = None;
    let status_width = t.font_size * 6.8;
    ui.row()
        .w_fill()
        .px(16)
        .py(8)
        .gap(10)
        .bg(t.surface)
        .children(|ui| {
            ui.text(tr(lang, "子任务 / 输出文件", "Subtask / Output file"))
                .text_sm()
                .muted()
                .w_fill();
            ui.text(tr(lang, "状态 / 进度", "Status / Progress"))
                .text_sm()
                .muted()
                .w(status_width + t.control_height_sm + 10.0);
        });
    divider(ui);
    ui.list(task.total())
        .estimated_row_height(t.font_size * 2.7 + 18.0)
        .fill()
        .show(|ui, index| {
            let sub = &task.subtasks[index];
            let color = sub.status.color(&t);
            let background = if sub.status == Status::Running {
                selected_fill(&t)
            } else {
                t.background
            };
            ui.column().w_fill().children(|ui| {
                let (_, row) = ui
                    .row()
                    .w_fill()
                    .px(16)
                    .py(8)
                    .gap(10)
                    .items_center()
                    .bg(background)
                    .hover(|style| style.bg(t.muted))
                    .children_with_response(|ui| {
                        ui.text(format!("{:02}", index + 1))
                            .mono()
                            .text_sm()
                            .muted()
                            .w(t.font_size * 1.8);
                        ui.column().w_fill().min_w(0).gap(3).children(|ui| {
                            ui.text(&sub.name)
                                .font_medium()
                                .w_fill()
                                .truncate()
                                .tooltip(&sub.name);
                            if let Some(output) = output_at(task, index) {
                                let name = Path::new(output)
                                    .file_name()
                                    .and_then(|name| name.to_str())
                                    .unwrap_or(output);
                                ui.row().w_fill().gap(5).items_center().children(|ui| {
                                    ui.icon(IconName::File)
                                        .size(t.font_size_sm)
                                        .text_color(t.muted_foreground);
                                    ui.text(name)
                                        .text_sm()
                                        .muted()
                                        .w_fill()
                                        .truncate()
                                        .tooltip(output);
                                });
                            }
                        });
                        ui.column().w(status_width).gap(3).children(|ui| {
                            ui.row().w_fill().gap(5).items_center().children(|ui| {
                                ui.icon(sub.status.icon()).size(13).text_color(color);
                                ui.text(sub.status.label_for(lang))
                                    .text_sm()
                                    .text_color(color)
                                    .truncate();
                            });
                            if sub.status != Status::Queued {
                                ui.text(progress_label(sub.fraction()))
                                    .text_sm()
                                    .muted()
                                    .tabular_nums(true);
                            }
                        });
                        if ghost_icon(
                            ui,
                            IconName::ChevronRight,
                            tr(lang, "查看子任务详情", "View subtask details"),
                        ) {
                            selected = Some(index);
                        }
                    });
                if row.hovered() {
                    ui.set_cursor(CursorIcon::Pointer);
                }
                if row.clicked() {
                    selected = Some(index);
                }
                divider(ui);
            });
        });
    selected
}

pub(super) fn subtask_detail(ui: &mut Ui<'_>, lang: Lang, task: &Task, index: usize) -> bool {
    let sub = &task.subtasks[index];
    let argv = task.commands.get(index).map_or(&[][..], Vec::as_slice);
    let attempts = task.attempts.get(index).map_or(&[][..], Vec::as_slice);
    let t = ui.theme();
    let mut back = false;
    let mut tab = ui.local_mut(
        "detail-tab",
        || usize::from(sub.status == Status::Failed),
        |tab| *tab,
    );
    ui.column().fill().min_w(0).min_h(0).children(|ui| {
        ui.column().w_fill().px(16).py(10).gap(8).children(|ui| {
            ui.row().w_fill().gap(8).items_center().children(|ui| {
                back = ui
                    .button(tr(lang, "返回子任务列表", "Back to subtasks"))
                    .icon(IconName::ArrowLeft)
                    .small()
                    .ghost()
                    .clicked();
                ui.spacer();
                let number = index + 1;
                let total = task.total();
                ui.text(tf!(
                    lang,
                    "子任务 {number} / {total}",
                    "Subtask {number} / {total}"
                ))
                .text_sm()
                .muted();
            });
            ui.text(&sub.name)
                .text_size(t.font_size + 4.0)
                .font_semibold()
                .w_fill()
                .truncate()
                .tooltip(&sub.name);
            ui.row().w_fill().gap(10).items_center().children(|ui| {
                let color = sub.status.color(&t);
                ui.icon(sub.status.icon()).size(14).text_color(color);
                ui.text(sub.status.label_for(lang))
                    .text_sm()
                    .font_medium()
                    .text_color(color);
                if sub.status != Status::Queued {
                    ui.text(progress_label(sub.fraction()))
                        .text_sm()
                        .tabular_nums(true);
                }
                if !sub.duration.is_empty() && sub.duration != "—" {
                    ui.text(tf!(lang, "已处理 {}", "Processed {}", sub.duration))
                        .text_sm()
                        .muted();
                }
            });
            if let Some(input) = input_paths(argv).next() {
                let input = input.to_string_lossy();
                ui.text(tf!(lang, "输入：{input}", "Input: {input}"))
                    .text_sm()
                    .muted()
                    .w_fill()
                    .truncate()
                    .tooltip(&input);
            }
            output_card(ui, lang, output_at(task, index));
            ui.segmented(&mut tab)
                .small()
                .aria_label(tr(lang, "子任务详情", "Subtask details"))
                .children(|group| {
                    group.item(0, tr(lang, "命令行", "Command"));
                    group.item(1, tr(lang, "运行日志", "Logs"));
                });
        });
        divider(ui);
        ui.key(tab, |ui| match tab {
            0 => command_panel(ui, lang, tr(lang, "FFmpeg 命令", "FFmpeg command"), argv),
            _ => attempt_logs(ui, lang, attempts),
        });
    });
    ui.local_mut("detail-tab", || tab, |saved| *saved = tab);
    back
}

fn output_card(ui: &mut Ui<'_>, lang: Lang, output: Option<&str>) {
    let t = ui.theme();
    ui.row()
        .w_fill()
        .p(10)
        .gap(6)
        .items_center()
        .rounded(t.radius)
        .bg(t.surface)
        .children(|ui| {
            ui.column().w_fill().min_w(0).gap(4).children(|ui| {
                section_label(ui, tr(lang, "输出文件", "Output file"));
                let Some(output) = output else {
                    ui.text(tr(lang, "未记录输出路径", "No output path recorded"))
                        .muted();
                    return;
                };
                let path = Path::new(output);
                let name = path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or(output);
                ui.text(name)
                    .w_fill()
                    .truncate()
                    .tooltip(output)
                    .selectable();
                if let Some(parent) = path
                    .parent()
                    .and_then(Path::to_str)
                    .filter(|parent| !parent.is_empty())
                {
                    ui.text(parent)
                        .text_sm()
                        .muted()
                        .w_fill()
                        .truncate()
                        .tooltip(output);
                }
            });
            if let Some(output) = output {
                ui.copy_button(output).small();
                if ghost_icon(
                    ui,
                    IconName::FolderOpen,
                    tr(lang, "打开输出目录", "Open output folder"),
                ) {
                    open_output_location(ui, lang, output);
                }
            }
        });
}

/// 每次尝试一条时间线：状态作标题、耗时作说明，选中的那次在下方展开日志。
fn attempt_logs(ui: &mut Ui<'_>, lang: Lang, attempts: &[Attempt]) {
    let Some(latest) = attempts.len().checked_sub(1) else {
        logs_panel(ui, lang, &[]);
        return;
    };
    let mut selected = ui
        .local_mut("attempt", || None, |index| *index)
        .filter(|&index| index <= latest)
        .unwrap_or(latest);
    let t = ui.theme();
    ui.column().fill().min_h(0).children(|ui| {
        // 尝试次数多时只让时间线自己滚动，不挤掉下面的日志。
        ui.scroll()
            .w_fill()
            .max_h(t.font_size * 13.0)
            .px(16)
            .pt(12)
            .children(|ui| {
                ui.timeline().children(|timeline| {
                    for (index, attempt) in attempts.iter().enumerate().rev() {
                        let number = index + 1;
                        let status = attempt.status.label_for(lang);
                        let duration = if attempt.duration.is_empty() {
                            "—"
                        } else {
                            &attempt.duration
                        };
                        timeline
                            .item(tf!(
                                lang,
                                "第 {number} 次 · {status}",
                                "Attempt {number} · {status}"
                            ))
                            .description(duration)
                            .tone(attempt.status.tone())
                            .icon(attempt.status.icon())
                            .children(|ui| {
                                // 只有一次尝试时没有可切换的记录，不加多余的说明和按钮。
                                if attempts.len() < 2 {
                                    return;
                                }
                                if index == selected {
                                    ui.text(tr(lang, "下方显示这次日志", "Logs below"))
                                        .text_sm()
                                        .muted();
                                } else if ui
                                    .button(tr(lang, "查看这次日志", "Show these logs"))
                                    .small()
                                    .ghost()
                                    .clicked()
                                {
                                    selected = index;
                                }
                            });
                    }
                });
            });
        divider(ui);
        ui.key(selected, |ui| {
            logs_panel(ui, lang, &attempts[selected].logs)
        });
    });
    ui.local_mut(
        "attempt",
        || None,
        |index| *index = (selected != latest).then_some(selected),
    );
}

fn progress_label(fraction: f32) -> String {
    format!("{:.0}%", fraction * 100.0)
}
