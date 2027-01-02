use std::fs;

use cpui::{Context, Offscreen, Shortcut};
use otter_core::store::Store;
use otter_ffmpeg::media::MediaInfo;

use crate::app::Shell;
use crate::engine::Engine;
use crate::model::{FormSnapshot, Page};
use crate::settings::{Settings, themes};

struct Workspace {
    shell: Shell,
    ctx: Context,
    target: Offscreen,
}

impl Workspace {
    fn new(name: &str) -> Self {
        let root =
            std::env::temp_dir().join(format!("otter-selection-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let dir = root.join("videos");
        fs::create_dir_all(dir.join("2-clips")).unwrap();
        fs::create_dir_all(dir.join("result")).unwrap();
        let files = [
            "2-clips/a.mp4",
            "2-clips/b.mp4",
            "result/out.mp4",
            "1-v.mp4",
            "2.mp4",
            "3-v.mp4",
            "4-v.mp4",
            "5.mp4",
        ]
        .map(|name| dir.join(name));
        for path in &files {
            fs::write(path, []).unwrap();
        }
        let mut engine = Engine::new(Store::open_dir(&root).unwrap());
        assert!(engine.set_workspace_dir(dir));
        for path in files {
            engine.probes.insert(path, MediaInfo::default());
        }
        let settings = Settings {
            font_size: 13,
            animations: false,
            ..Settings::default()
        };
        let mut ctx = Context::new(themes(&settings).0);
        let mut shell = Shell::with_settings(engine, settings);
        shell.page = Page::Workspace;
        shell.workspace.show_info = false;
        let mut target = Offscreen::new(1180.0, 760.0, 1.0).unwrap();
        ctx.frame(&mut target, &mut shell);
        Self { shell, ctx, target }
    }

    fn frame(&mut self) {
        self.ctx.frame(&mut self.target, &mut self.shell);
    }

    fn click(&mut self, x: f32, y: f32) {
        self.ctx.input.pointer = Some((x, y));
        self.ctx.input.pressed = true;
        self.ctx.input.down = true;
        self.frame();
        self.ctx.input.down = false;
        self.ctx.input.released = true;
        self.frame();
        self.ctx.input.shift = false;
        self.ctx.input.command = false;
        self.frame();
    }

    fn selected(&self) -> Vec<&str> {
        self.shell
            .workspace
            .files
            .iter()
            .filter(|file| file.selected)
            .map(|file| file.name.as_str())
            .collect()
    }
}

// 默认布局的复选框、文件名横坐标和文件树行中心（从第 0 行开始）。
const CHECK: f32 = 182.0;
const NAME: f32 = 234.0;
fn row(index: u16) -> f32 {
    109.0 + 34.0 * f32::from(index)
}

#[test]
fn shift_checks_backwards_across_expanded_folders_and_skips_outputs() {
    let mut app = Workspace::new("tree");
    app.click(CHECK, row(3));
    assert_eq!(app.selected(), ["2.mp4"]);
    app.click(NAME, row(0)); // 展开 2-clips，文件索引变化，树中顺序与路径排序不同。
    app.click(NAME, row(3)); // 展开 result，产物位于连选范围内。
    app.ctx.input.shift = true;
    app.click(CHECK, row(1));
    assert_eq!(app.selected(), ["1-v.mp4", "a.mp4", "b.mp4", "2.mp4"]);
}

#[test]
fn collapsing_the_anchor_folder_starts_a_new_range_without_losing_checks() {
    let mut app = Workspace::new("collapse");
    app.click(NAME, row(0));
    app.click(CHECK, row(2));
    app.click(NAME, row(0));
    app.ctx.input.shift = true;
    app.click(NAME, row(4));
    assert_eq!(app.selected(), ["b.mp4", "3-v.mp4"]);
    app.ctx.input.shift = true;
    app.click(CHECK, row(6));
    assert_eq!(app.selected(), ["b.mp4", "3-v.mp4", "4-v.mp4", "5.mp4"]);
}

#[test]
fn row_shortcuts_follow_filter_and_preserve_other_checks() {
    let mut app = Workspace::new("filter");
    app.ctx.input.command = true;
    app.click(NAME, row(6));
    app.shell.workspace.query = "-v".into();
    app.frame();
    app.click(NAME, row(0));
    assert_eq!(app.selected(), ["5.mp4"]);
    app.ctx.input.shift = true;
    app.click(NAME, row(2));
    assert_eq!(app.selected(), ["1-v.mp4", "3-v.mp4", "4-v.mp4", "5.mp4"]);

    app.ctx.input.command = true;
    app.click(NAME, row(1));
    assert_eq!(app.selected(), ["1-v.mp4", "4-v.mp4", "5.mp4"]);
    app.ctx.input.push_shortcut(Shortcut::command('a'));
    app.frame();
    assert_eq!(app.selected(), ["1-v.mp4", "3-v.mp4", "4-v.mp4", "5.mp4"]);
}

#[test]
fn path_click_replaces_address_and_parent_button_returns_to_workspace() {
    let mut app = Workspace::new("path");
    let root = app.shell.engine.workspace_dir.clone();
    let child = root.join("2-clips");
    // 用快捷键进入编辑，避免点击坐标随字体度量和工具栏宽度变化。
    app.ctx.input.push_shortcut(Shortcut::command('l'));
    app.frame();
    app.ctx.input.text = child.to_string_lossy().into_owned();
    app.frame();
    assert_eq!(app.shell.workspace.dir_input, child.to_string_lossy());
    app.ctx.input.push_key(cpui::Key::Enter);
    app.frame();
    assert_eq!(app.shell.engine.workspace_dir, child);
    app.click(239.0, 33.0);
    assert_eq!(app.shell.engine.workspace_dir, root);
}

#[test]
fn path_suggestion_click_enters_the_selected_directory() {
    let mut app = Workspace::new("suggestion");
    let child = app.shell.engine.workspace_dir.join("2-clips");
    app.ctx.input.push_shortcut(Shortcut::command('l'));
    app.frame();
    // 浮层在声明后的下一帧才完成布局，先渲染一帧再点击候选。
    app.frame();
    app.click(355.0, 67.0);
    assert_eq!(app.shell.engine.workspace_dir, child);
}

#[test]
fn refresh_button_rescans_the_current_folder() {
    let mut app = Workspace::new("rescan");
    let root = app.shell.engine.workspace_dir.clone();
    let new_file = root.join("new.mp4");
    fs::write(&new_file, []).unwrap();
    assert!(!app.shell.engine.files.contains(&new_file));
    app.click(267.0, 33.0);
    assert_eq!(app.shell.engine.workspace_dir, root);
    assert!(app.shell.engine.files.contains(&new_file));
}

#[test]
fn select_all_respects_search_focus_and_dialogs() {
    let mut app = Workspace::new("focus");
    app.click(930.0, 33.0); // 筛选输入框。
    app.ctx.input.push_shortcut(Shortcut::command('a'));
    app.frame();
    assert!(app.selected().is_empty());
    app.click(NAME, row(2));
    app.ctx.input.push_shortcut(Shortcut::command('/'));
    app.frame();
    app.ctx.input.push_shortcut(Shortcut::command('a'));
    app.frame();
    assert!(app.selected().is_empty());
}

#[test]
fn task_dialog_blocks_unavailable_encoder_until_detection_recovers() {
    let mut app = Workspace::new("encoder-missing");
    app.shell.engine.encoders = Some(otter_ffmpeg::media::VideoEncoders::default());
    app.click(CHECK, row(2));
    app.ctx.input.push_shortcut(Shortcut::command('n'));
    app.frame();
    app.click(964.0, 638.0);
    assert!(app.shell.engine.tasks.is_empty());
    assert_eq!(app.shell.page, Page::Workspace);
    app.shell.engine.encoders = None;
    app.frame();
    app.click(964.0, 638.0);
    assert_eq!(app.shell.engine.tasks.len(), 1);
}

#[test]
fn task_dialog_removes_only_draft_files_and_enqueues_the_remainder() {
    let mut app = Workspace::new("remove-input");
    app.click(CHECK, row(2));
    app.click(CHECK, row(3));
    app.ctx.input.push_shortcut(Shortcut::command('n'));
    app.frame();
    app.click(436.0, 204.0); // 从左栏移除第一个文件。
    let remaining = app.shell.engine.workspace_dir.join("2.mp4");
    assert_eq!(
        app.shell.draft.checked_files.as_slice(),
        std::slice::from_ref(&remaining)
    );
    assert_eq!(app.selected(), ["1-v.mp4", "2.mp4"]);
    assert!(app.shell.engine.workspace_dir.join("1-v.mp4").is_file());
    app.click(436.0, 204.0); // 最后一个文件不能移除。
    app.click(964.0, 638.0);
    assert_eq!(app.shell.page, Page::Queue, "{}", app.shell.form_error);
    let task = &app.shell.engine.tasks[0];
    assert_eq!(task.commands.len(), 1);
    assert!(
        task.commands[0]
            .iter()
            .any(|p| p == &remaining.to_string_lossy())
    );
}

#[test]
fn task_dialog_scrolls_files_and_options_independently_with_fixed_actions() {
    let mut app = Workspace::new("dialog-scroll");
    app.click(CHECK, row(2));
    app.ctx.input.push_shortcut(Shortcut::command('n'));
    app.frame();
    let draft = &mut app.shell.draft;
    draft.checked_files = (0..60).map(|i| format!("ep{i:02}.mp4").into()).collect();
    draft.add_subtitle = true;
    draft.groups = vec![crate::app::empty_subtitle_group(); 4];
    app.frame();
    app.ctx.input.pointer = Some((253.0, 285.0));
    app.ctx.input.scroll = 136.0;
    app.frame();
    app.ctx.input.pointer = Some((737.0, 298.0));
    app.ctx.input.scroll = 3000.0;
    app.frame();
    app.click(436.0, 204.0);
    let files = &app.shell.draft.checked_files;
    assert_eq!(files.len(), 59);
    assert!(files[0].ends_with("ep00.mp4"));
    assert!(!files.iter().any(|file| file.ends_with("ep04.mp4")));
    app.click(490.0, 581.0); // 右栏滚到底后才出现的覆盖选项。
    assert!(app.shell.draft.overwrite);
    app.click(885.0, 638.0); // 固定的取消按钮。
    app.ctx.input.push_shortcut(Shortcut::command('a'));
    app.frame();
    assert_eq!(app.selected().len(), 5);
    assert!(app.shell.engine.tasks.is_empty());
}

#[test]
fn directory_preview_removal_is_preserved_in_the_task_snapshot() {
    let mut app = Workspace::new("preview-inputs");
    app.ctx.input.push_shortcut(Shortcut::command('n'));
    app.frame();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    while app.shell.draft.source_preview.is_pending() && std::time::Instant::now() < deadline {
        app.frame();
    }
    let mut expected = app.shell.draft.input_files().unwrap().to_vec();
    assert_eq!(expected.len(), 7);
    expected.remove(0);
    app.click(436.0, 269.0);
    assert_eq!(app.shell.draft.checked_files, expected);
    app.click(964.0, 638.0);
    let task = &app.shell.engine.tasks[0];
    assert_eq!(task.commands.len(), expected.len());
    let Some(FormSnapshot::Task(form)) = task
        .task_form
        .as_ref()
        .and_then(FormSnapshot::from_task_form)
    else {
        panic!("任务应保存修改后的表单")
    };
    assert_eq!(form.checked_files, expected);
}

#[test]
fn extract_dialog_keeps_validation_errors_open_and_closes_on_escape() {
    let mut app = Workspace::new("extract-dialog");
    app.ctx.input.push_shortcut(Shortcut::command('e'));
    app.frame();
    app.shell.extract.source.clear();
    app.click(794.0, 551.0);
    assert!(!app.shell.form_error.is_empty());
    assert!(app.shell.engine.tasks.is_empty());
    app.ctx.input.push_key(cpui::Key::Escape);
    app.frame();
    assert!(app.shell.form_error.is_empty());
    app.ctx.input.push_shortcut(Shortcut::command('a'));
    app.frame();
    assert_eq!(app.selected().len(), 5);
}

#[test]
fn refreshing_the_current_directory_resets_a_rejected_path() {
    let mut app = Workspace::new("retry-path");
    let root = app.shell.engine.workspace_dir.clone();
    app.ctx.input.push_shortcut(Shortcut::command('l'));
    app.frame();
    let rejected = root.join("missing").to_string_lossy().into_owned();
    app.ctx.input.text = rejected.clone();
    app.frame();
    app.ctx.input.push_key(cpui::Key::Enter);
    app.frame();
    assert_eq!(app.shell.engine.workspace_dir, root);
    assert_eq!(app.shell.workspace.dir_input, rejected);

    app.click(267.0, 33.0);
    assert_eq!(app.shell.workspace.dir_input, root.to_string_lossy());
}

#[test]
fn a_filtered_directory_keeps_the_selection_when_the_filter_clears() {
    let mut app = Workspace::new("filter-branch");
    app.click(NAME, row(0));
    app.click(CHECK, row(1));
    app.click(NAME, row(0));
    app.shell.workspace.query = "a.mp4".into();
    app.frame();
    assert_eq!(app.shell.workspace.focused_source().unwrap().name, "a.mp4");
    app.shell.workspace.query.clear();
    app.frame();
    assert!(app.shell.workspace.expanded.is_empty());
    assert_eq!(app.selected(), ["a.mp4"]);
}
