use cpui::{IconName, Motion, Ui};
use otter_core::model::Status;

use crate::app::Shell;
use crate::components::{ghost_icon, mini_progress, navigation};
use crate::i18n::{Lang, tr};
use crate::model::Page;
use crate::settings::{Settings, ThemeMode, chrome_color};
use crate::tf;

const PANE_GUTTER: f32 = 8.0;
const PANE_BORDER: f32 = 1.0;
const PANE_INSET: f32 = PANE_GUTTER + PANE_BORDER;

pub(super) fn header_height(ui: &Ui<'_>) -> f32 {
    40.0_f32
        .max(ui.title_bar_insets().height)
        .max(ui.theme().control_height + 4.0)
}

fn toolbar_height(ui: &Ui<'_>) -> f32 {
    48.0_f32
        .max(ui.title_bar_insets().height)
        .max(ui.theme().control_height_sm + 12.0)
}

pub(super) fn footer_height(ui: &Ui<'_>) -> f32 {
    32.0_f32.max(ui.theme().control_height_sm + 8.0)
}

/// 工具栏和页面内容共用一个圆角面板，四周留出相同的间距。
pub(super) fn content_pane<'a>(ui: &mut Ui<'a>, body: impl FnOnce(&mut Ui<'a>)) {
    let t = ui.theme();
    let radius = t.radius_lg.min(10.0);
    ui.column()
        .fill()
        .min_w(0)
        .min_h(0)
        .p(PANE_GUTTER)
        .children(|ui| {
            ui.column()
                .fill()
                .min_w(0)
                .min_h(0)
                .p(PANE_BORDER)
                .bg(t.border)
                .rounded(radius)
                .overflow_hidden()
                .children(|ui| {
                    ui.column()
                        .fill()
                        .min_w(0)
                        .min_h(0)
                        .bg(t.background)
                        .rounded(radius - PANE_BORDER)
                        .overflow_hidden()
                        .children(body);
                });
        });
}

fn sidebar_toggle(ui: &mut Ui<'_>, lang: Lang, collapsed: bool) -> bool {
    let (icon, label) = if collapsed {
        (
            IconName::SidebarCollapsed,
            tr(lang, "展开侧边栏", "Expand sidebar"),
        )
    } else {
        (
            IconName::Sidebar,
            tr(lang, "收起侧边栏", "Collapse sidebar"),
        )
    };
    ui.button(label)
        .icon(icon)
        .ghost()
        .icon_only()
        .tooltip(label)
        .clicked()
}

/// 同一帧的页面和工具栏共用侧栏过渡进度。
pub(super) struct PaneLayout {
    pub width: f32,
    progress: f32,
}

impl PaneLayout {
    pub(super) fn toolbar<'a>(
        &self,
        ui: &mut Ui<'a>,
        settings: &mut Settings,
        content: impl FnOnce(&mut Ui<'a>),
    ) -> bool {
        let lang = settings.lang;
        let height = toolbar_height(ui);
        let toggle_width = (ui.theme().control_height + 6.0) * (1.0 - self.progress);
        let mut toggled = false;
        ui.row()
            .w_fill()
            .h(height)
            .min_h(height)
            .px(8)
            .items_center()
            .drag_window()
            .children(|ui| {
                // 按钮随侧栏淡出，工具栏内容连续向左移动。
                ui.row()
                    .w(toggle_width)
                    .overflow_hidden()
                    .opacity((1.0 - 2.0 * self.progress).max(0.0))
                    .children(|ui| {
                        if self.progress < 0.5 {
                            toggled = sidebar_toggle(ui, lang, false);
                        }
                    });
                ui.row()
                    .w_fill()
                    .min_w(0)
                    .gap(6)
                    .items_center()
                    .children(|ui| {
                        content(ui);
                        if self.progress < 0.5 {
                            window_controls(ui, lang);
                        }
                    });
            });
        if toggled {
            settings.sidebar_collapsed = true;
            ui.request_repaint();
        }
        toggled
    }
}

fn sidebar_width(ui: &Ui<'_>) -> f32 {
    (if ui.window_size().0 < 1100.0 {
        140.0_f32
    } else {
        152.0_f32
    })
    .max(ui.title_bar_insets().left + 8.0)
    .max(ui.theme().font_size * 11.5)
}

impl Shell {
    pub(crate) fn render_window(&mut self, ui: &mut Ui<'_>) {
        crate::window_rounding::ensure();
        let theme = ui.theme();
        let collapsed = self.settings.sidebar_collapsed;
        let progress = ui.animate_with(
            "sidebar",
            if collapsed { 1.0 } else { 0.0 },
            Motion::new(0.2).ease_in_out(),
        );
        let width = sidebar_width(ui);
        let height = header_height(ui);
        let visible_width = (width * (1.0 - progress)).round();
        // 收起时先让顶栏避开红绿灯，展开时等侧栏移回后再收起顶栏。
        let visible_height = (height * (progress * 2.0).min(1.0)).round();
        let layout = PaneLayout {
            width: ui.window_size().0 - visible_width - 2.0 * PANE_INSET,
            progress,
        };
        ui.column().fill().bg(chrome_color(&theme)).children(|ui| {
            ui.column()
                .w_fill()
                .h(visible_height)
                .min_h(visible_height)
                .overflow_hidden()
                .translate(0, visible_height - height)
                .opacity((2.0 * progress - 1.0).max(0.0))
                .children(|ui| {
                    if progress >= 0.5 {
                        self.header(ui, height);
                    }
                });
            ui.row().fill().min_h(0).children(|ui| {
                ui.column()
                    .w(visible_width)
                    .min_w(visible_width)
                    .h_fill()
                    .overflow_hidden()
                    .translate(visible_width - width, 0)
                    .opacity(1.0 - progress)
                    .children(|ui| {
                        if visible_width > 0.0 {
                            self.sidebar(ui, width);
                        }
                    });
                content_pane(ui, |ui| match self.page {
                    Page::Queue => self.queue_page(ui, &layout),
                    Page::Workspace => self.workspace_page(ui, &layout),
                    Page::Presets => self.presets_page(ui, &layout),
                });
            });
        });
    }

    fn header(&mut self, ui: &mut Ui<'_>, height: f32) {
        let lang = self.settings.lang;
        let insets = ui.title_bar_insets();
        // 原生窗口按钮只占顶栏，下面的圆角面板可以使用整个窗口宽度。
        ui.row()
            .w_fill()
            .h(height)
            .min_h(height)
            .pl(insets.left + PANE_GUTTER)
            .pr(insets.right + PANE_GUTTER)
            .items_center()
            .gap(4)
            .drag_window()
            .children(|ui| {
                let expand = sidebar_toggle(ui, lang, true);
                self.workbench_navigation(ui, true);
                ui.spacer();
                self.running_task(ui, true);
                self.settings_button(ui, true);
                self.theme_button(ui);
                window_controls(ui, lang);
                if expand {
                    self.settings.sidebar_collapsed = false;
                    self.settings_dirty = true;
                    ui.request_repaint();
                }
            });
    }

    fn sidebar(&mut self, ui: &mut Ui<'_>, width: f32) {
        let height = PANE_INSET + toolbar_height(ui);
        let footer_height = footer_height(ui);
        ui.column()
            .w(width)
            .min_w(width)
            .h_fill()
            .pb(PANE_INSET)
            .children(|ui| {
                // 侧栏导航与工具栏下方的页面内容对齐。
                ui.row()
                    .w_fill()
                    .h(height)
                    .min_h(height)
                    .drag_window()
                    .children(|_| {});
                ui.column().fill().px(8).children(|ui| {
                    self.workbench_navigation(ui, false);
                    ui.column().fill().children(|_| {});
                    self.running_task(ui, false);
                });
                ui.row()
                    .w_fill()
                    .h(footer_height)
                    .min_h(footer_height)
                    .px(8)
                    .items_center()
                    .gap(4)
                    .children(|ui| {
                        self.settings_button(ui, false);
                        ui.spacer();
                        self.theme_button(ui);
                    });
            });
    }

    fn workbench_navigation(&mut self, ui: &mut Ui<'_>, in_header: bool) {
        let lang = self.settings.lang;
        let failed = self
            .engine
            .tasks
            .iter()
            .filter(|task| task.status == Status::Failed)
            .count();
        navigation(
            ui,
            &mut self.page,
            [
                (
                    Page::Workspace,
                    IconName::FolderOpen,
                    tr(lang, "文件工作区", "Workspace"),
                    None,
                ),
                (
                    Page::Queue,
                    IconName::ListTree,
                    tr(lang, "任务队列", "Task Queue"),
                    (failed > 0).then_some(failed),
                ),
                (
                    Page::Presets,
                    IconName::Settings,
                    tr(lang, "转码预设", "Presets"),
                    None,
                ),
            ],
            in_header,
        );
    }

    fn running_task(&mut self, ui: &mut Ui<'_>, in_header: bool) {
        let t = ui.theme();
        let lang = self.settings.lang;
        let mut running = self
            .engine
            .tasks
            .iter()
            .filter(|task| task.status == Status::Running);
        if let Some(task) = running.next() {
            let progress = task.progress();
            let count = 1 + running.count();
            let label = if count == 1 {
                tf!(lang, "执行中 {:.0}%", "Running {:.0}%", progress * 100.0)
            } else {
                tf!(lang, "{count} 个任务执行中", "{count} running")
            };
            let tip = format!("{label} · {}", task.title);
            let clicked = if in_header {
                ghost_icon(ui, IconName::Loader, &tip)
            } else {
                ui.button(label)
                    .icon(IconName::Loader)
                    .small()
                    .ghost()
                    .w_fill()
                    .tooltip(&tip)
                    .clicked()
            };
            if clicked {
                let id = task.id.clone();
                self.select_task(&id);
            }
            if count == 1 && !in_header {
                ui.column().px(6).pb(8).children(|ui| {
                    mini_progress(ui, progress, t.accent, (t.font_size * 8.0).min(114.0));
                });
            }
        }
    }

    fn settings_button(&mut self, ui: &mut Ui<'_>, in_header: bool) {
        let lang = self.settings.lang;
        let label = tr(lang, "设置", "Settings");
        let clicked = if in_header {
            ghost_icon(ui, IconName::Gear, label)
        } else {
            ui.button(label)
                .icon(IconName::Gear)
                .small()
                .ghost()
                .clicked()
        };
        if clicked {
            self.open_settings(ui);
        }
    }

    fn theme_button(&mut self, ui: &mut Ui<'_>) {
        let lang = self.settings.lang;
        let dark = ui.theme().is_dark();
        if ghost_icon(
            ui,
            if dark { IconName::Sun } else { IconName::Moon },
            tr(lang, "切换浅色 / 深色主题", "Toggle light / dark theme"),
        ) {
            self.settings.theme_mode = if dark {
                ThemeMode::Light
            } else {
                ThemeMode::Dark
            };
            self.settings_dirty = true;
            ui.request_repaint();
        }
    }
}

fn window_controls(ui: &mut Ui<'_>, lang: Lang) {
    if cfg!(target_os = "macos") {
        return;
    }
    if ghost_icon(
        ui,
        IconName::Minus,
        tr(lang, "最小化窗口", "Minimize window"),
    ) {
        ui.minimize_window();
    }
    let maximized = ui.window_maximized();
    let (icon, label) = if maximized {
        (
            IconName::WindowRestore,
            tr(lang, "还原窗口", "Restore window"),
        )
    } else {
        (
            IconName::WindowMaximize,
            tr(lang, "最大化窗口", "Maximize window"),
        )
    };
    if ui
        .button(label)
        .icon(icon)
        .small()
        .ghost()
        .icon_only()
        .tooltip(label)
        .maximize_button()
        .clicked()
    {
        ui.set_window_maximized(!maximized);
    }
    if ghost_icon(ui, IconName::Close, tr(lang, "关闭窗口", "Close window")) {
        ui.request_close();
    }
}
