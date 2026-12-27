use std::fs;

use cpui::{Context, Offscreen, Shortcut};
use otter_core::media::MediaInfo;
use otter_core::store::Store;

use crate::app::Shell;
use crate::engine::Engine;
use crate::model::Page;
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
        shell.ws_show_info = false;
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
    app.shell.ws_query = "-v".into();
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
fn select_all_respects_search_focus_and_dialogs() {
    let mut app = Workspace::new("focus");
    app.click(930.0, 24.0); // 筛选输入框。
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
