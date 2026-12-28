use cpui::{IconName, Ui};
use otter_core::model::Status;

use crate::app::Shell;
use crate::components::{ghost_icon, mini_progress, nav_item};
use crate::i18n::{Lang, tr};
use crate::model::Page;
use crate::settings::{Settings, ThemeMode, chrome_color};
use crate::tf;

const PANE_GUTTER: f32 = 8.0;
const PANE_BORDER: f32 = 1.0;
const PANE_INSET: f32 = PANE_GUTTER + PANE_BORDER;

fn toolbar_height(ui: &Ui<'_>) -> f32 {
    48.0_f32
        .max(ui.title_bar_insets().height)
        .max(ui.theme().control_height_sm + 12.0)
}

pub(super) fn footer_height(ui: &Ui<'_>) -> f32 {
    32.0_f32.max(ui.theme().control_height_sm + 8.0)
}

/// 工具栏和页面内容共用一个圆角面板，四周留出相同的间距。
fn content_pane<'a>(ui: &mut Ui<'a>, body: impl FnOnce(&mut Ui<'a>)) {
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

pub(super) fn toolbar<'a>(
    ui: &mut Ui<'a>,
    settings: &mut Settings,
    content: impl FnOnce(&mut Ui<'a>),
) -> bool {
    let lang = settings.lang;
    let height = toolbar_height(ui);
    let collapsed = settings.sidebar_collapsed;
    let inset = (ui.title_bar_insets().left - sidebar_width(ui, collapsed) - PANE_INSET).max(0.0);
    let mut toggled = false;
    ui.row()
        .w_fill()
        .h(height)
        .min_h(height)
        .px(8)
        .pl(8.0 + inset)
        .gap(6)
        .items_center()
        .drag_window()
        .children(|ui| {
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
            toggled = ghost_icon(ui, icon, label);
            content(ui);
            window_controls(ui, lang);
        });
    if toggled {
        settings.sidebar_collapsed = !collapsed;
        ui.request_repaint();
    }
    toggled
}

fn sidebar_width(ui: &Ui<'_>, collapsed: bool) -> f32 {
    if collapsed {
        return 58.0_f32.max(ui.theme().control_height + 16.0);
    }
    (if ui.window_size().0 < 1100.0 {
        140.0_f32
    } else {
        152.0_f32
    })
    .max(ui.title_bar_insets().left + 8.0)
    .max(ui.theme().font_size * 11.5)
}

impl Shell {
    pub(crate) fn open_settings(&mut self) {
        if self.page != Page::Settings {
            self.previous_page = self.page;
            self.page = Page::Settings;
        }
    }

    pub(super) fn content_width(&self, ui: &Ui<'_>) -> f32 {
        ui.window_size().0 - sidebar_width(ui, self.settings.sidebar_collapsed) - 2.0 * PANE_INSET
    }

    pub(crate) fn render_window(&mut self, ui: &mut Ui<'_>) {
        let t = ui.theme();
        let collapsed = self.settings.sidebar_collapsed;
        let sidebar_width = sidebar_width(ui, collapsed);
        let height = PANE_INSET + toolbar_height(ui);
        let footer_height = footer_height(ui);
        ui.row().fill().bg(chrome_color(&t)).children(|ui| {
            ui.column()
                .w(sidebar_width)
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
                    let in_settings = self.page == Page::Settings;
                    ui.column().fill().px(8).children(|ui| {
                        if in_settings {
                            self.settings_sidebar(ui);
                        } else {
                            self.sidebar(ui);
                        }
                    });
                    if !in_settings && collapsed {
                        ui.column().w_fill().gap(4).items_center().children(|ui| {
                            self.sidebar_settings_button(ui, true);
                            self.sidebar_theme_button(ui);
                        });
                    } else if !in_settings {
                        ui.row()
                            .w_fill()
                            .h(footer_height)
                            .min_h(footer_height)
                            .px(8)
                            .items_center()
                            .gap(4)
                            .children(|ui| {
                                self.sidebar_settings_button(ui, false);
                                ui.spacer();
                                self.sidebar_theme_button(ui);
                            });
                    }
                });
            content_pane(ui, |ui| match self.page {
                Page::Queue => self.queue_page(ui),
                Page::Workspace => self.workspace_page(ui),
                Page::Presets => self.presets_page(ui),
                Page::Settings => self.settings_page(ui),
            });
        });
    }
    fn sidebar(&mut self, ui: &mut Ui<'_>) {
        let t = ui.theme();
        let lang = self.settings.lang;
        let collapsed = self.settings.sidebar_collapsed;
        let failed = self
            .engine
            .tasks
            .iter()
            .filter(|task| task.status == Status::Failed)
            .count();
        let mut selected = self.page;
        let items = ui.column().w_fill().gap(3);
        let items = if collapsed {
            items.items_center()
        } else {
            items
        };
        items.children(|ui| {
            for (page, icon, label, badge) in [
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
            ] {
                nav_item(ui, &mut selected, page, label, icon, badge, collapsed);
            }
        });
        self.page = selected;
        ui.column().fill().children(|_| {});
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
            let clicked = if collapsed {
                ui.row()
                    .w_fill()
                    .justify_center()
                    .children(|ui| ghost_icon(ui, IconName::Loader, &tip))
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
            if count == 1 && !collapsed {
                ui.column().px(6).pb(8).children(|ui| {
                    mini_progress(ui, progress, t.accent, (t.font_size * 8.0).min(114.0));
                });
            }
        }
    }

    fn sidebar_settings_button(&mut self, ui: &mut Ui<'_>, collapsed: bool) {
        let lang = self.settings.lang;
        let label = tr(lang, "设置", "Settings");
        let clicked = if collapsed {
            ghost_icon(ui, IconName::Gear, label)
        } else {
            ui.button(label)
                .icon(IconName::Gear)
                .small()
                .ghost()
                .clicked()
        };
        if clicked {
            self.open_settings();
        }
    }

    fn sidebar_theme_button(&mut self, ui: &mut Ui<'_>) {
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
