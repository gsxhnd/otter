use cpui::{Shortcut, Ui};

use crate::model::Page;

use crate::i18n::tr;
use crate::settings::ThemeMode;

use super::{
    DELETE_FILE, DELETE_PRESET, DELETE_TASK, EXTRACT_TASK, NEW_TASK, RENAME_TASK, SHORTCUTS, Shell,
};

impl Shell {
    pub(crate) fn modal_open(ui: &Ui<'_>) -> bool {
        ui.is_dialog_open(NEW_TASK)
            || ui.is_dialog_open(EXTRACT_TASK)
            || ui.is_dialog_open(RENAME_TASK)
            || ui.is_dialog_open(DELETE_TASK)
            || ui.is_dialog_open(DELETE_PRESET)
            || ui.is_dialog_open(DELETE_FILE)
            || ui.is_dialog_open(SHORTCUTS)
    }

    pub(super) fn shortcuts(&mut self, ui: &mut Ui<'_>) {
        if Self::modal_open(ui) {
            return;
        }
        if ui.shortcut_pressed(Shortcut::command('l').shift()) {
            let dark = ui.theme().is_dark();
            self.settings.theme_mode = if dark {
                ThemeMode::Light
            } else {
                ThemeMode::Dark
            };
            self.settings_dirty = true;
            ui.request_repaint();
        }
        if ui.shortcut_pressed(Shortcut::command('q')) {
            ui.quit();
        }
        if ui.window() == super::settings_window() {
            if ui.shortcut_pressed(Shortcut::command('w')) {
                ui.request_close();
            }
            return;
        }
        if ui.shortcut_pressed(Shortcut::command('1')) {
            self.page = Page::Queue;
        }
        if ui.shortcut_pressed(Shortcut::command('2')) {
            self.page = Page::Workspace;
        }
        if ui.shortcut_pressed(Shortcut::command('3')) {
            self.page = Page::Presets;
        }
        if ui.shortcut_pressed(Shortcut::command('4'))
            || ui.shortcut_pressed(Shortcut::command(','))
        {
            self.open_settings(ui);
        }
        if ui.shortcut_pressed(Shortcut::command('n')) {
            self.open_new_task(ui, None);
        }
        if ui.shortcut_pressed(Shortcut::command('e')) {
            self.open_extract_task(ui, None);
        }
        if ui.shortcut_pressed(Shortcut::command('r')) {
            self.refresh();
            ui.toast(tr(self.settings.lang, "已刷新", "Refreshed"))
                .success();
        }
        if ui.shortcut_pressed(Shortcut::command('/')) {
            ui.open_dialog(SHORTCUTS);
        }
    }
}
