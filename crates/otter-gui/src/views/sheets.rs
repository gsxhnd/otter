//! 新建、编辑与提取任务共用的居中弹窗。

mod extract;
pub(crate) mod path;
mod task;

pub use extract::extract_form;
pub use task::new_task_form;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SubmitMode {
    Edit,
    Queue,
    Start,
}

pub enum FormAction {
    None,
    Cancel,
    Submit,
}

use crate::components::{divider, ghost_icon, icon_tile};
use crate::i18n::{Lang, tr};
use cpui::{IconName, Place, Ui};

#[derive(Clone, Copy)]
pub enum TaskDialog {
    Video,
    Extract,
}

impl TaskDialog {
    pub fn show(
        self,
        ui: &mut Ui<'_>,
        key: &str,
        lang: Lang,
        title: &str,
        error: &str,
        form: impl FnOnce(&mut Ui<'_>) -> FormAction,
    ) -> FormAction {
        // CPUI 0.4 的 dialog 宽度固定。让它只负责遮罩、焦点和 Esc，
        // 隐去其默认面板，避免动画或系统文字缩放时透出第二层边框和标题。
        let theme = ui.theme();
        let clear = theme.surface.alpha(0.0);
        let host = cpui::Theme {
            surface: clear,
            foreground: clear,
            border: clear,
            shadow: clear,
            ..theme
        };
        ui.with_theme(host, |ui| {
            ui.dialog(key)
                .title(title)
                .children(|ui| ui.with_theme(theme, |ui| self.panel(ui, lang, title, error, form)))
        })
        .unwrap_or(FormAction::None)
    }

    fn panel(
        self,
        ui: &mut Ui<'_>,
        lang: Lang,
        title: &str,
        error: &str,
        form: impl FnOnce(&mut Ui<'_>) -> FormAction,
    ) -> FormAction {
        let t = ui.theme();
        let (win_w, win_h) = ui.window_size();
        let (width, height, icon) = match self {
            Self::Video => (880.0_f32, (win_h * 0.76).min(720.0), IconName::FilePlus),
            Self::Extract => (
                540.0,
                406.0 + (t.font_size - 13.0).max(0.0) * 12.0,
                IconName::Scissors,
            ),
        };
        ui.overlay(Place::Center)
            .w(width.min(win_w - 48.0))
            .h(height.min(win_h - 48.0))
            .bg(t.surface)
            .border(1, t.border)
            .rounded(t.radius_lg)
            .shadow(40, 16, t.shadow.alpha((t.shadow.a * 2.5).min(1.0)))
            .children(|ui| {
                let mut close = false;
                ui.row()
                    .w_fill()
                    .px(18)
                    .py(13)
                    .gap(9)
                    .items_center()
                    .children(|ui| {
                        icon_tile(ui, icon, t.accent, 28.0);
                        ui.text(title).font_semibold().text_size(t.font_size + 2.0);
                        ui.spacer();
                        close = ghost_icon(ui, IconName::Close, tr(lang, "关闭", "Close"));
                    });
                divider(ui);
                render_form_error(ui, error);
                let action = form(ui);
                if close { FormAction::Cancel } else { action }
            })
    }
}

fn render_form_error(ui: &mut Ui<'_>, form_error: &str) {
    let t = ui.theme();
    if !form_error.is_empty() {
        ui.scroll()
            .w_fill()
            .max_h(96)
            .scrollbar_gutter()
            .children(|ui| {
                ui.row()
                    .w_fill()
                    .gap(8)
                    .items_start()
                    .p(10)
                    .rounded(t.radius)
                    .bg(t.danger.alpha(0.08))
                    .children(|ui| {
                        ui.icon(IconName::Warning).size(14).text_color(t.danger);
                        ui.text(form_error)
                            .text_sm()
                            .text_color(t.danger)
                            .w_fill()
                            .line_height(t.font_size_sm + 7.0);
                    });
            });
    }
}

fn scroll_options(ui: &mut Ui<'_>, body: impl FnOnce(&mut Ui<'_>)) {
    ui.scroll()
        .fill()
        .min_w(0)
        .min_h(0)
        .scrollbar(cpui::Scrollbar::Auto)
        .scrollbar_gutter()
        .pl(20)
        .pr(6)
        .py(16)
        .children(body);
}
fn form_footer(
    ui: &mut Ui<'_>,
    lang: Lang,
    hint: &str,
    mode: SubmitMode,
    icon: IconName,
    blocked: Option<&str>,
    busy: bool,
) -> FormAction {
    let hint = if let Some(reason) = blocked {
        reason
    } else if mode == SubmitMode::Edit {
        tr(
            lang,
            "保存后重新排队，已有文件按覆盖设置处理。",
            "Saving requeues the task. Existing files follow the overwrite setting.",
        )
    } else {
        hint
    };
    let (submit_label, icon) = match mode {
        SubmitMode::Edit => (tr(lang, "保存修改", "Save changes"), IconName::Check),
        SubmitMode::Start => (tr(lang, "加入并开始", "Add & Start"), icon),
        SubmitMode::Queue => (tr(lang, "加入队列", "Add to Queue"), icon),
    };
    let mut action = FormAction::None;
    divider(ui);
    ui.row()
        .w_fill()
        .px(18)
        .py(14)
        .gap(8)
        .items_center()
        .justify_between()
        .children(|ui| {
            ui.row()
                .w_fill()
                .min_w(0)
                .gap(7)
                .items_center()
                .children(|ui| {
                    // 后台还在扫描源目录或检测编码器时，用不确定进度环表示「长度未知」。
                    if busy {
                        ui.progress_ring(None::<f64>).size(14.0);
                    }
                    ui.text(hint)
                        .text_sm()
                        .muted()
                        .w_fill()
                        .truncate()
                        .tooltip(hint);
                });
            ui.row().gap(8).items_center().children(|ui| {
                if ui.button(tr(lang, "取消", "Cancel")).outline().clicked() {
                    action = FormAction::Cancel;
                }
                if ui
                    .button(submit_label)
                    .icon(icon)
                    .primary()
                    .disabled(blocked.is_some())
                    .clicked()
                {
                    action = FormAction::Submit;
                }
            });
        });
    action
}
