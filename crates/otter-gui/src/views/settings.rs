mod appearance;
mod shortcuts;

pub(crate) use shortcuts::shortcut_list;

use crate::app::Shell;
use crate::components::{divider, icon_tile, navigation};
use crate::i18n::{Lang, tr};
use crate::settings::{Settings, chrome_color};
use appearance::appearance;
use cpui::{IconName, Scrollbar, Ui};

#[derive(Clone, Copy, Default, Hash, PartialEq, Eq)]
pub(crate) enum SettingsSection {
    #[default]
    Appearance,
    Language,
    Workflow,
    Shortcuts,
    About,
}

impl SettingsSection {
    pub(crate) fn label(self, lang: Lang) -> &'static str {
        match self {
            Self::Appearance => tr(lang, "外观", "Appearance"),
            Self::Language => tr(lang, "语言", "Language"),
            Self::Workflow => tr(lang, "工作流", "Workflow"),
            Self::Shortcuts => tr(lang, "快捷键", "Shortcuts"),
            Self::About => tr(lang, "关于", "About"),
        }
    }
}

impl Shell {
    pub(crate) fn render_settings(&mut self, ui: &mut Ui<'_>) {
        let lang = self.settings.lang;
        ui.set_title(tr(lang, "设置", "Settings"));
        let width = 150.0_f32
            .max(ui.title_bar_insets().left + 8.0)
            .max(ui.theme().font_size * 9.5);
        let height = super::chrome::header_height(ui);
        let background = chrome_color(&ui.theme());
        let sections = [
            (SettingsSection::Appearance, IconName::Palette),
            (SettingsSection::Language, IconName::Globe),
            (SettingsSection::Workflow, IconName::Settings),
            (SettingsSection::Shortcuts, IconName::Keyboard),
            (SettingsSection::About, IconName::Info),
        ];
        ui.row().fill().bg(background).children(|ui| {
            // 设置分类始终固定在左侧，顶部为系统窗口按钮保留拖动区域。
            ui.column()
                .w(width)
                .min_w(width)
                .h_fill()
                .px(8)
                .children(|ui| {
                    ui.row().w_fill().h(height).drag_window().children(|_| {});
                    navigation(
                        ui,
                        &mut self.settings_section,
                        sections.map(|(section, icon)| (section, icon, section.label(lang), None)),
                        false,
                    );
                    ui.column().fill().drag_window().children(|_| {});
                });
            super::chrome::content_pane(ui, |ui| self.settings_content(ui));
        });
    }

    fn settings_content(&mut self, ui: &mut Ui<'_>) {
        let lang = self.settings.lang;
        let section = self.settings_section;
        let changed = ui.key(section, |ui| {
            ui.scroll()
                .fill()
                .px(24)
                .py(20)
                .scrollbar(Scrollbar::Auto)
                .children(|ui| {
                    ui.column().w_fill().max_w(900).gap(12).children(|ui| {
                        if section != SettingsSection::Appearance {
                            ui.text(section.label(lang)).text_size(16.0).font_semibold();
                        }
                        ui.column().w_fill().children(|ui| match section {
                            SettingsSection::Appearance => appearance(ui, &mut self.settings, lang),
                            SettingsSection::Language => language(ui, &mut self.settings, lang),
                            SettingsSection::Workflow => workflow(ui, &mut self.settings, lang),
                            SettingsSection::Shortcuts => {
                                shortcut_list(ui, lang);
                                false
                            }
                            SettingsSection::About => about(ui, &mut self.settings, lang),
                        })
                    })
                })
        });
        if changed {
            self.settings_dirty = true;
            ui.request_repaint();
        }
    }
}

fn language(ui: &mut Ui<'_>, settings: &mut Settings, lang: Lang) -> bool {
    let name = tr(lang, "界面语言", "Interface language");
    setting_row(
        ui,
        name,
        tr(lang, "切换后立即生效。", "Changes take effect immediately."),
        |ui| {
            ui.select(
                &mut settings.lang,
                &[(Lang::Zh, "简体中文"), (Lang::En, "English")],
            )
            .aria_label(name)
            .w(160)
            .changed()
        },
    )
}

fn workflow(ui: &mut Ui<'_>, settings: &mut Settings, lang: Lang) -> bool {
    let auto_start = switch_row(
        ui,
        &mut settings.auto_start,
        tr(lang, "入队后自动开始", "Start tasks when added"),
        tr(
            lang,
            "关闭后，新建任务会停在等待状态。",
            "When off, new tasks wait in the queue.",
        ),
    );
    let show_products = switch_row(
        ui,
        &mut settings.show_products,
        tr(lang, "在工作区显示产物", "Show outputs in the workspace"),
        tr(
            lang,
            "在文件列表中显示 result/ 下的产物。",
            "Include files under result/ in the file list.",
        ),
    );
    auto_start || show_products
}

fn about(ui: &mut Ui<'_>, settings: &mut Settings, lang: Lang) -> bool {
    let t = ui.theme();
    ui.row()
        .w_fill()
        .gap(10)
        .py(12)
        .items_center()
        .children(|ui| {
            icon_tile(ui, IconName::Film, t.accent, 38.0);
            ui.column().w_fill().min_w(0).gap(3).children(|ui| {
                ui.text(concat!("Otter ", env!("CARGO_PKG_VERSION")))
                    .font_semibold();
                ui.text(tr(
                    lang,
                    "批量转码、字幕封装和媒体轨道提取",
                    "Batch transcoding, subtitle muxing and track extraction",
                ))
                .text_sm()
                .muted()
                .w_fill();
            });
        });
    divider(ui);
    let reset = setting_row(
        ui,
        tr(lang, "恢复默认设置", "Reset preferences"),
        tr(
            lang,
            "重置外观、语言与工作流偏好。",
            "Reset appearance, language and workflow preferences.",
        ),
        |ui| {
            ui.button(tr(lang, "恢复默认", "Reset to defaults"))
                .icon(IconName::RotateCcw)
                .outline()
                .small()
                .clicked()
        },
    );
    if reset {
        *settings = Settings::default();
    }
    reset
}

fn switch_row(ui: &mut Ui<'_>, value: &mut bool, label: &str, description: &str) -> bool {
    setting_row(ui, label, description, |ui| {
        ui.switch(value, "")
            .min_w(42)
            .min_h(30)
            .aria_label(label)
            .changed()
    })
}

fn setting_row<'a>(
    ui: &mut Ui<'a>,
    label: &str,
    description: &str,
    control: impl FnOnce(&mut Ui<'a>) -> bool,
) -> bool {
    let changed = ui
        .row()
        .w_fill()
        .gap(16)
        .py(6)
        .min_h(44)
        .items_center()
        .children(|ui| {
            ui.column().w_fill().min_w(0).gap(3).children(|ui| {
                ui.text(label).font_medium();
                if !description.is_empty() {
                    ui.text(description).text_sm().muted().w_fill();
                }
            });
            control(ui)
        });
    divider(ui);
    changed
}
