//! 应用外壳：持有 engine（真实数据与执行），并把界面事件转成对 engine 的调用。

mod dialogs;
mod presets;
mod queue;
mod shortcuts;
mod workspace;

pub(crate) use workspace::WorkspaceState;

use cpui::{App, Options, Ui, Window};

use crate::engine::Engine;
use crate::i18n::tr;
use crate::model::{ExtractDraft, Page, SubtitleDraft, TaskDraft};
use crate::settings::Settings;
use crate::views::settings::SettingsSection;

pub const NEW_TASK: &str = "new-task";
pub const EXTRACT_TASK: &str = "extract-task";
pub const RENAME_TASK: &str = "rename-task";
pub const DELETE_TASK: &str = "delete-task";
pub const DELETE_FILE: &str = "delete-file";
pub const SHORTCUTS: &str = "shortcuts";

pub(crate) fn settings_window() -> Window {
    Window::named("settings")
}

pub struct Shell {
    pub engine: Engine,
    pub page: Page,
    pub settings: Settings,
    pub(crate) settings_section: SettingsSection,
    pub settings_dirty: bool,
    pub queue: queue::QueueState,
    pub workspace: WorkspaceState,
    pub selected_preset: usize,
    pub preset_query: String,
    pub draft: TaskDraft,
    pub extract: ExtractDraft,
    pub rename_text: String,
    pub rename_target: Option<String>,
    pub delete_target: Option<String>,
    /// 正在修改的任务 id；`None` 表示表单处于新建模式。
    pub edit_target: Option<String>,
    /// 上一次操作的错误信息，弹窗内展示。
    pub form_error: String,
}

impl Shell {
    pub fn new(mut engine: Engine) -> Self {
        engine.detect_encoders();
        Self::with_settings(engine, Settings::load())
    }

    pub(crate) fn with_settings(engine: Engine, settings: Settings) -> Self {
        let workspace = WorkspaceState::new(&engine);
        let draft = TaskDraft::for_workspace(&engine.workspace_dir, None);
        Self {
            engine,
            page: Page::Queue,
            settings,
            settings_section: SettingsSection::default(),
            settings_dirty: false,
            queue: queue::QueueState::default(),
            workspace,
            selected_preset: 0,
            preset_query: String::new(),
            draft,
            extract: ExtractDraft::new(""),
            rename_text: String::new(),
            rename_target: None,
            delete_target: None,
            edit_target: None,
            form_error: String::new(),
        }
    }

    pub(crate) fn open_settings(&self, ui: &mut Ui<'_>) {
        let options = Options::new(tr(self.settings.lang, "设置", "Settings"))
            .parent(Window::MAIN)
            .size(820, 660)
            .min_size(720, 520)
            .centered()
            .integrated_title_bar(cfg!(target_os = "macos"));
        ui.open_window(settings_window(), options);
    }

    fn apply_settings_if_needed(&mut self, ui: &mut Ui<'_>) {
        if !self.settings_dirty {
            return;
        }
        let (light, dark) = crate::settings::themes(&self.settings);
        ui.set_themes(light, dark);
        ui.set_appearance(self.settings.theme_mode.appearance());
        ui.set_locale(self.settings.lang.locale());
        self.settings_dirty = false;
        self.settings.save();
        ui.request_repaint();
    }

    /// 从本地存储重新加载任务、预设与工作区。
    pub fn refresh(&mut self) {
        self.engine.reload();
        self.engine.detect_encoders();
        self.queue.reconcile(self.engine.tasks.len());
        self.workspace.reset_tree(&self.engine);
        if self.selected_preset >= self.engine.presets.len() {
            self.selected_preset = self.engine.presets.len().saturating_sub(1);
        }
    }
}

impl App for Shell {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        // 后台线程用这个句柄唤醒界面，替代定时轮询重绘。
        crate::engine::notify::set_waker(ui.waker());
        // 后台线程回报的队列事件与探测结果在这里汇入界面状态；设置窗口也要收，
        // 否则合并标记不复位，后续唤醒会被吞掉。
        self.engine.drain();
        self.apply_settings_if_needed(ui);
        self.shortcuts(ui);
        if ui.window() == settings_window() {
            self.render_settings(ui);
            return;
        }

        crate::views::report_open_results(ui, self.settings.lang);
        // 后台结果到达时会唤醒界面；这里只留 1 秒兜底，保证已用时与进度不会因漏唤醒而停住。
        if self.engine.is_active() || self.engine.background_pending() {
            ui.request_repaint_after(std::time::Duration::from_secs(1));
        }
        self.render_window(ui);
        self.overlays(ui);
    }

    fn close_requested(&mut self, window: Window) -> bool {
        if window == Window::MAIN {
            // 退出前中止仍在运行的 ffmpeg 并保存任务状态。
            self.engine.close();
        }
        true
    }
}

/// 供视图层复用的字幕流默认值：默认按视频同名 + 后缀匹配。
pub fn empty_subtitle_group() -> SubtitleDraft {
    SubtitleDraft {
        same_name: true,
        suffix: "srt".into(),
        file: String::new(),
        language: 0,
        title: String::new(),
        default: false,
    }
}
