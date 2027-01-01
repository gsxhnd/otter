//! 离屏截图：把真实数据渲染成 BMP，供人工核对界面排版。
//!
//! 只在测试里编译。用法：
//!
//! ```text
//! cargo test -p otter-gui snapshots -- --nocapture
//! ```
//!
//! 产物写到 `/tmp/gui-*.bmp`。

use std::path::{Path, PathBuf};
use std::process::Command;

use cpui::{App, Context, Offscreen, Theme, Ui, Window};
use otter_core::model::{Attempt, LogLevel, LogLine, Status};
use otter_core::store::Store;
use otter_ffmpeg::media;

use crate::app::{EXTRACT_TASK, NEW_TASK, SHORTCUTS, Shell, empty_subtitle_group, settings_window};
use crate::engine::Engine;
use crate::i18n::Lang;
use crate::model::{Page, SubtitleDraft, TaskDraft};
use crate::settings;
use crate::views::settings::SettingsSection;

/// 用 ffmpeg 生成一个带音轨和字幕轨的小视频。
fn fixture_video(dir: &Path, name: &str, seconds: u32) -> PathBuf {
    let path = dir.join(name);
    let srt = dir.join("sub.srt");
    std::fs::write(
        &srt,
        format!(
            "1\n00:00:00,000 --> 00:00:0{},000\n测试字幕\n\n",
            seconds.min(9)
        ),
    )
    .unwrap();
    let status = Command::new("ffmpeg")
        .args([
            "-y",
            "-hide_banner",
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            &format!("testsrc=size=1280x720:rate=24:duration={seconds}"),
            "-f",
            "lavfi",
            "-i",
            &format!("sine=frequency=440:duration={seconds}"),
            "-i",
            srt.to_str().unwrap(),
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
            "-c:s",
            "mov_text",
            "-shortest",
            path.to_str().unwrap(),
        ])
        .status()
        .expect("ffmpeg 应当可用");
    assert!(status.success(), "生成 {name} 失败");
    path
}

fn write_bmp(path: &Path, width: u32, height: u32, pixels: &[u32]) {
    let row = (width * 3).div_ceil(4) * 4;
    let data_size = row * height;
    let mut out = Vec::with_capacity(54 + data_size as usize);
    out.extend_from_slice(b"BM");
    out.extend_from_slice(&(54 + data_size).to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&54u32.to_le_bytes());
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&(width as i32).to_le_bytes());
    out.extend_from_slice(&(height as i32).to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&24u16.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&data_size.to_le_bytes());
    out.extend_from_slice(&2835u32.to_le_bytes());
    out.extend_from_slice(&2835u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    for y in (0..height).rev() {
        let mut written = 0;
        for x in 0..width {
            let pixel = pixels[(y * width + x) as usize];
            out.push((pixel & 0xff) as u8);
            out.push(((pixel >> 8) & 0xff) as u8);
            out.push(((pixel >> 16) & 0xff) as u8);
            written += 3;
        }
        while written < row {
            out.push(0);
            written += 1;
        }
    }
    std::fs::write(path, out).unwrap();
}

/// 渲染一帧并写成 BMP。
fn render(shell: &mut Shell, theme: Theme, name: &str) {
    render_at_size(shell, theme, name, 1180.0, 760.0);
}

fn render_at_size(shell: &mut Shell, theme: Theme, name: &str, width: f32, height: f32) {
    render_window(shell, theme, name, width, height, Window::MAIN);
}

fn render_settings(shell: &mut Shell, theme: Theme, name: &str, width: f32, height: f32) {
    render_window(shell, theme, name, width, height, settings_window());
}

fn render_window(
    shell: &mut Shell,
    theme: Theme,
    name: &str,
    width: f32,
    height: f32,
    window: Window,
) {
    let scale = 2;
    let mut target = Offscreen::new(width, height, scale as f32).expect("离屏渲染目标");
    let mut ctx = Context::new(theme);
    if window == settings_window() {
        ctx.set_windows(window, &[Window::MAIN, window]);
    }
    let has_header = window == Window::MAIN && shell.settings.sidebar_collapsed;
    let insets = cpui::TitleBarInsets::new(78.0, 0.0, 28.0);
    if has_header || window == settings_window() {
        ctx.set_title_bar_insets(insets);
    }
    ctx.frame(&mut target, shell);
    let snapshot = target.snapshot();
    let at = |x: u32, y: u32| snapshot.pixels[(y * snapshot.width + x) as usize];
    let pixel = |y: u32| at(snapshot.width / 2, y);
    let gutter = 8 * scale;
    let header = if has_header {
        40.0_f32.max(theme.control_height + 4.0) as u32 * scale
    } else {
        0
    };
    let top = header + gutter;
    let bottom = snapshot.height - gutter - 1;
    if has_header || window == settings_window() {
        for y in 0..insets.height as u32 * scale {
            assert!(
                (0..insets.left as u32 * scale).all(|x| at(x, y) == at(0, 0)),
                "{name} 遮挡窗口按钮"
            );
        }
    }
    if window == settings_window() {
        assert_eq!(at(120 * scale, top), at(0, 0), "{name} 左侧分类区缺失");
    }
    if has_header {
        assert_eq!(
            at(gutter, snapshot.height / 2),
            pixel(top),
            "{name} 左侧仍占用侧栏宽度"
        );
    }
    assert_ne!(pixel(top), pixel(top - 1), "{name} 缺少上边框");
    assert_eq!(pixel(top), pixel(bottom), "{name} 上下边框未对齐");
    assert_eq!(pixel(top - 1), pixel(bottom + 1), "{name} 上下外间距不一致");
    let path = std::env::temp_dir().join(format!("gui-{name}.bmp"));
    write_bmp(&path, snapshot.width, snapshot.height, &snapshot.pixels);
    println!(
        "wrote {} ({}x{})",
        path.display(),
        snapshot.width,
        snapshot.height
    );
}

fn check_queue_interaction(shell: Shell, theme: Theme) -> Shell {
    struct TestShell(Shell);

    impl App for TestShell {
        fn ui(&mut self, ui: &mut Ui<'_>) {
            self.0.ui(ui);
            // CPUI 可能在同一帧重建多次，不能等到 Context::frame 返回后再拦截写入。
            self.0.settings_dirty = false;
        }
    }

    fn click(
        ctx: &mut Context,
        target: &mut Offscreen,
        app: &mut TestShell,
        x: f32,
        y: f32,
    ) -> cpui::FrameOutput {
        ctx.frame(target, app);
        ctx.input.pointer = Some((x, y));
        ctx.input.pressed = true;
        ctx.input.down = true;
        ctx.frame(target, app);
        ctx.input.down = false;
        ctx.input.released = true;
        ctx.frame(target, app)
    }

    fn check_settings_window(
        ctx: &mut Context,
        target: &mut Offscreen,
        app: &mut TestShell,
        theme: Theme,
    ) {
        let right_x = if cfg!(target_os = "macos") {
            1160.0
        } else {
            1076.0
        };
        let opened = click(ctx, target, app, right_x - 28.0, 20.0);
        let [(window, options)] = opened.open_windows.as_slice() else {
            panic!("应打开一个设置窗口")
        };
        assert_eq!(*window, settings_window());
        assert_eq!(options.parent, Some(Window::MAIN));
        assert_eq!(app.0.page, Page::Presets);
        let windows = [Window::MAIN, *window];
        ctx.set_windows(Window::MAIN, &windows);
        for key in [',', '4'] {
            ctx.input.push_shortcut(cpui::Shortcut::command(key));
            let raised = ctx.frame(target, app);
            assert_eq!(raised.open_windows[0].0, *window);
        }

        let mut prefs = Context::new(theme);
        prefs.set_windows(*window, &windows);
        prefs.set_title_bar_insets(cpui::TitleBarInsets::new(78.0, 0.0, 28.0));
        let mut panel = Offscreen::new(options.size.0, options.size.1, 1.0).unwrap();
        let previous_theme = app.0.settings.theme_preset;
        click(&mut prefs, &mut panel, app, 405.0, 150.0);
        assert_eq!(app.0.settings.theme_preset, 1);
        click(&mut prefs, &mut panel, app, 65.0, 92.0);
        assert!(app.0.settings_section == SettingsSection::Language);
        prefs.input.push_shortcut(cpui::Shortcut::command('1'));
        prefs.frame(&mut panel, app);
        assert_eq!(app.0.page, Page::Presets);
        assert!(app.0.settings.sidebar_collapsed);
        prefs.input.push_shortcut(cpui::Shortcut::command('w'));
        assert!(prefs.frame(&mut panel, app).request_close);
        assert!(app.0.close_requested(*window));
        assert_eq!(app.0.settings.theme_preset, 1);
        assert!(!app.0.engine.store.list_tasks().unwrap().is_empty());
        app.0.settings.theme_preset = previous_theme;
        ctx.set_windows(Window::MAIN, &[Window::MAIN]);
        app.0.settings_section = SettingsSection::Appearance;
    }

    fn animate_sidebar(
        ctx: &mut Context,
        target: &mut Offscreen,
        app: &mut TestShell,
        theme: Theme,
    ) {
        let start = ctx.input.time.unwrap();
        // 与 views/chrome.rs 的 sidebar_width 保持一致：窗口宽 1180、标题栏左内边距 78。
        let sidebar_width = 152.0_f32
            .max(78.0 + 8.0)
            .max(theme.font_size * 11.5)
            .round() as usize;
        let expanded_left = 8 + sidebar_width;
        let mut positions = Vec::new();
        for frame in 1..=10 {
            ctx.input.time = Some(start + std::time::Duration::from_millis(frame * 25));
            ctx.frame(target, app);
            let snapshot = target.snapshot();
            let at = |x: usize, y: usize| snapshot.pixels[y * snapshot.width as usize + x];
            // 动画中途圆角面板不能从窗口按钮下方穿过。
            assert!((0..28).all(|y| (0..78).all(|x| at(x, y) == at(0, 0))));
            let border = at(590, 751);
            let left = (8..=expanded_left)
                .find(|&x| at(x, 380) == border)
                .expect("面板左边框");
            positions.push(left);
            if frame == 4 {
                let name = if app.0.settings.sidebar_collapsed {
                    "collapse"
                } else {
                    "expand"
                };
                write_bmp(
                    &std::env::temp_dir().join(format!("gui-{name}-mid.bmp")),
                    snapshot.width,
                    snapshot.height,
                    &snapshot.pixels,
                );
            }
        }
        assert!(
            positions.iter().any(|&x| x > 8 && x < expanded_left),
            "缺少过渡帧：{positions:?}"
        );
        if app.0.settings.sidebar_collapsed {
            assert!(positions.is_sorted_by(|a, b| a >= b));
            assert_eq!(positions.last(), Some(&8));
        } else {
            assert!(positions.is_sorted());
            assert_eq!(positions.last(), Some(&expanded_left));
        }
    }

    let mut target = Offscreen::new(1180.0, 760.0, 1.0).unwrap();
    let mut ctx = Context::new(theme);
    let mut app = TestShell(shell);

    // 先点击第二行，再从详情复制该行自己的输出路径。
    app.0.queue.selected = 0;
    click(&mut ctx, &mut target, &mut app, 575.0, 313.0);
    assert_eq!(app.0.queue.subtask, Some(1));
    let copied = click(&mut ctx, &mut target, &mut app, 1102.0, 216.0).clipboard;
    assert_eq!(
        copied.as_deref(),
        Some(app.0.engine.tasks[0].outputs[1].as_str())
    );
    click(&mut ctx, &mut target, &mut app, 531.0, 79.0);
    assert_eq!(app.0.queue.subtask, None);

    ctx.input.time = Some(std::time::Instant::now());
    ctx.set_title_bar_insets(cpui::TitleBarInsets::new(78.0, 0.0, 28.0));
    click(&mut ctx, &mut target, &mut app, 181.0, 33.0);
    assert!(app.0.settings.sidebar_collapsed);
    animate_sidebar(&mut ctx, &mut target, &mut app, theme);
    click(&mut ctx, &mut target, &mut app, 158.0, 20.0);
    assert_eq!(app.0.page, Page::Workspace);
    click(&mut ctx, &mut target, &mut app, 333.0, 20.0);
    assert_eq!(app.0.page, Page::Presets);
    check_settings_window(&mut ctx, &mut target, &mut app, theme);
    click(&mut ctx, &mut target, &mut app, 102.0, 20.0);
    assert!(!app.0.settings.sidebar_collapsed);
    animate_sidebar(&mut ctx, &mut target, &mut app, theme);

    // 关闭动效后，即使帧时间不前进也应当立即切换。
    ctx.set_theme(Theme {
        motion: 0.0,
        ..theme
    });
    click(&mut ctx, &mut target, &mut app, 185.0, 33.0);
    assert!(app.0.settings.sidebar_collapsed);
    click(&mut ctx, &mut target, &mut app, 102.0, 20.0);
    assert!(!app.0.settings.sidebar_collapsed);

    app.0.page = Page::Queue;
    app.0.queue.selected = 1;
    click(&mut ctx, &mut target, &mut app, 1012.0, 81.0);
    assert_eq!(
        app.0.edit_target.as_deref(),
        Some(app.0.engine.tasks[1].id.as_str())
    );
    assert_eq!(app.0.draft.queue_name, "纪录片");
    assert_eq!(app.0.draft.preset, 1);
    // 点取消时没有写入已失败任务。
    ctx.input.push_key(cpui::Key::Escape);
    ctx.frame(&mut target, &mut app);
    assert!(app.0.edit_target.is_none());
    assert_eq!(app.0.engine.tasks[1].status, Status::Failed);
    app.0
}

/// 带一个已打开弹窗的外壳。`App` 要求 `'static`，所以这里持有所有权。
struct WithDialog {
    shell: Shell,
    key: &'static str,
}

impl App for WithDialog {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        ui.open_dialog(self.key);
        self.shell.ui(ui);
    }

    fn close_requested(&mut self, window: Window) -> bool {
        self.shell.close_requested(window)
    }
}

fn render_dialog(shell: Shell, theme: Theme, key: &'static str, name: &str) {
    render_dialog_sized(shell, theme, key, name, (1180.0, 760.0), false);
}

fn render_dialog_sized(
    shell: Shell,
    theme: Theme,
    key: &'static str,
    name: &str,
    (width, height): (f32, f32),
    scroll_to_fonts: bool,
) {
    let mut target = Offscreen::new(width, height, 2.0).expect("离屏渲染目标");
    let mut ctx = Context::new(theme);
    let mut app = WithDialog { shell, key };
    // 弹窗状态在帧末生效，打开动画要跑完才会停在最终位置。
    for frame in 0..40 {
        if scroll_to_fonts && frame == 25 {
            ctx.input.pointer = Some((width * 0.65, height * 0.5));
            ctx.input.scroll = 2000.0;
        }
        ctx.frame(&mut target, &mut app);
        std::thread::sleep(std::time::Duration::from_millis(16));
    }
    let snapshot = target.snapshot();
    let path = std::env::temp_dir().join(format!("gui-{name}.bmp"));
    write_bmp(&path, snapshot.width, snapshot.height, &snapshot.pixels);
    println!(
        "wrote {} ({}x{})",
        path.display(),
        snapshot.width,
        snapshot.height
    );
}

fn build_shell() -> Shell {
    build_shell_with(true)
}

fn build_shell_with(with_tasks: bool) -> Shell {
    let root = std::env::temp_dir().join(format!("otter-gui-snap-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let data = root.join("data");
    let workspace = root.join("workspace");
    std::fs::create_dir_all(&data).unwrap();
    std::fs::create_dir_all(&workspace).unwrap();
    std::fs::create_dir_all(workspace.join("result")).unwrap();

    fixture_video(&workspace, "ep01.mp4", 3);
    fixture_video(&workspace, "ep02.mp4", 4);
    fixture_video(&workspace, "ep03.mp4", 5);
    // 一个产物文件，用来验证「产物」标记。
    std::fs::copy(
        workspace.join("ep01.mp4"),
        workspace.join("result/ep01-out.mp4"),
    )
    .unwrap();

    let store = Store::open_dir(&data).unwrap();
    let mut engine = Engine::new(store);
    assert!(engine.set_workspace_dir(&workspace));

    if !with_tasks {
        let files = engine.files.clone();
        for path in files {
            if let Ok(info) = media::probe(&path) {
                engine.probes.insert(path, info);
            }
        }
        return Shell::with_settings(engine, settings::Settings::default());
    }

    let output = workspace.join("result");
    let mut batch = TaskDraft::new(workspace.to_str().unwrap(), output.to_str().unwrap());
    batch.queue_name = "电影批处理".into();
    batch.add_subtitle = true;
    batch.groups.push(SubtitleDraft {
        same_name: false,
        file: workspace.join("sub.srt").to_string_lossy().into_owned(),
        default: true,
        ..empty_subtitle_group()
    });
    let first = engine.save_task(&batch, None).unwrap();
    let mut single = TaskDraft::new(
        workspace.join("ep02.mp4").to_str().unwrap(),
        output.to_str().unwrap(),
    );
    single.queue_name = "纪录片".into();
    single.preset = 1;
    engine.save_task(&single, None).unwrap();

    // 伪造一个「执行到一半」的状态，让截图里能看到进度、速度和日志。
    if let Some(task) = engine.tasks.iter_mut().find(|task| task.id == first) {
        task.status = Status::Running;
        task.speed = "3.42x".into();
        task.elapsed = "00:12:41".into();
        for (index, sub) in task.subtasks.iter_mut().enumerate() {
            match index {
                0 => {
                    sub.status = Status::Done;
                    sub.progress = 1.0;
                    sub.duration = "00:03:12".into();
                }
                1 => {
                    sub.status = Status::Running;
                    sub.progress = 0.62;
                    sub.duration = "00:02:18".into();
                }
                _ => {}
            }
        }
        task.logs = vec![
            LogLine {
                time: "12:41:02".into(),
                level: LogLevel::Command,
                text: "ffmpeg -hide_banner -i ep02.mp4 -map 0:v:0 -c:v libx265 …".into(),
            },
            LogLine {
                time: "12:41:03".into(),
                level: LogLevel::Info,
                text: "开始执行子任务 2/3".into(),
            },
            LogLine {
                time: "12:42:19".into(),
                level: LogLevel::Ok,
                text: "ep01.mp4 已提交输出".into(),
            },
            LogLine {
                time: "12:43:51".into(),
                level: LogLevel::Warn,
                text: "字幕轨没有语言标签，按原顺序封装".into(),
            },
        ];
    }
    // 第二个任务标成失败，验证失败态的呈现。
    if let Some(task) = engine.tasks.get_mut(1) {
        task.status = Status::Failed;
        task.speed = "—".into();
        task.elapsed = "00:01:02".into();
        if let Some(sub) = task.subtasks.first_mut() {
            sub.status = Status::Failed;
            sub.progress = 0.31;
        }
        let error = LogLine {
            time: "12:44:10".into(),
            level: LogLevel::Error,
            text: "ffmpeg 退出码 1：输出目录不可写".into(),
        };
        task.logs.push(error.clone());
        task.attempts = vec![vec![Attempt {
            status: Status::Failed,
            duration: "00:01:02".into(),
            logs: vec![error],
        }]];
    }

    // 探测缓存直接填好，截图里就能看到流清单。
    let files = engine.files.clone();
    for path in files {
        if let Ok(info) = media::probe(&path) {
            engine.probes.insert(path, info);
        }
    }

    Shell::with_settings(engine, settings::Settings::default())
}

#[test]
fn snapshots_render_every_page() {
    let mut shell = build_shell();
    let (light, dark) = settings::themes(&shell.settings);

    shell.page = Page::Queue;
    shell.queue.detail_tab = 0;
    render(&mut shell, dark, "queue-subtasks-dark");

    shell.queue.detail_tab = 1;
    render(&mut shell, dark, "queue-command-dark");

    shell.queue.detail_tab = 2;
    render(&mut shell, dark, "queue-logs-dark");

    shell.queue.detail_tab = 0;
    render(&mut shell, light, "queue-light");
    shell.queue.selected = 1;
    shell.queue.detail_tab = 0;
    render(&mut shell, dark, "queue-failed-dark");
    shell.queue.subtask = Some(0);
    render(&mut shell, dark, "queue-subtask-failed-dark");
    shell.queue.subtask = None;
    shell = check_queue_interaction(shell, dark);
    shell.queue.selected = 0;
    shell.queue.detail_tab = 0;

    shell.page = Page::Workspace;
    let preview_file = shell.workspace.files[0].path.clone();
    shell.workspace.cursor = Some(0);
    shell
        .workspace
        .files
        .iter_mut()
        .take(2)
        .for_each(|file| file.selected = true);
    shell.engine.request_preview(&preview_file);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while shell.engine.preview(&preview_file).is_none() && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(20));
        shell.engine.drain();
    }
    assert!(matches!(shell.engine.preview(&preview_file), Some(Some(_))));
    render(&mut shell, dark, "workspace-dark");
    render(&mut shell, light, "workspace-light");
    shell.settings.sidebar_collapsed = true;
    render(&mut shell, light, "workspace-collapsed-light");
    shell.settings.sidebar_collapsed = false;

    shell.page = Page::Presets;
    render(&mut shell, dark, "presets-dark");
    shell.settings.sidebar_collapsed = true;
    render(&mut shell, dark, "presets-collapsed-dark");
    shell.settings.preset_font_size = 20;
    render_at_size(
        &mut shell,
        light,
        "presets-large-collapsed-light",
        1000.0,
        640.0,
    );
    shell.settings.preset_font_size = 15;
    shell.settings.sidebar_collapsed = false;

    render_settings(&mut shell, dark, "settings-dark", 820.0, 660.0);

    // 主题画廊：切换预设后重新生成主题，核对整套配色与选中态。
    shell.settings.theme_preset = 1;
    let (_, ocean_dark) = settings::themes(&shell.settings);
    render_settings(
        &mut shell,
        ocean_dark,
        "settings-theme-ocean-dark",
        820.0,
        660.0,
    );
    shell.page = Page::Queue;
    render(&mut shell, ocean_dark, "queue-theme-ocean-dark");
    shell.settings.theme_preset = 6;
    let (bamboo_light, _) = settings::themes(&shell.settings);
    render_settings(
        &mut shell,
        bamboo_light,
        "settings-theme-bamboo-light",
        820.0,
        660.0,
    );
    shell.settings.theme_preset = 0;
    shell.settings.lang = Lang::En;
    render_settings(&mut shell, light, "settings-light-en-min", 720.0, 520.0);
    shell.settings_section = SettingsSection::Workflow;
    render_settings(&mut shell, light, "settings-workflow-en-min", 720.0, 520.0);
    shell.page = Page::Queue;
    render_at_size(&mut shell, dark, "queue-dark-en-min", 1000.0, 640.0);
    shell.page = Page::Workspace;
    shell.settings.show_products = false;
    render_at_size(
        &mut shell,
        light,
        "workspace-light-no-outputs",
        1000.0,
        640.0,
    );
    shell.settings.font_size = 20;
    let (large_light, large_type) = settings::themes(&shell.settings);
    render_at_size(
        &mut shell,
        large_type,
        "workspace-large-type",
        1000.0,
        640.0,
    );
    shell.page = Page::Queue;
    render_at_size(&mut shell, large_type, "queue-large-type", 1000.0, 640.0);
    shell.settings.sidebar_collapsed = true;
    shell.queue.subtask = Some(1);
    render_at_size(
        &mut shell,
        large_light,
        "queue-subtask-large-collapsed-light",
        1000.0,
        640.0,
    );
    shell.queue.subtask = None;
    render_settings(
        &mut shell,
        large_type,
        "settings-workflow-large-dark",
        720.0,
        520.0,
    );
    shell.settings.sidebar_collapsed = false;
    shell.settings_section = SettingsSection::Appearance;
    render_settings(&mut shell, large_type, "settings-large-dark", 720.0, 520.0);
    shell.settings_section = SettingsSection::Language;
    render_settings(
        &mut shell,
        large_light,
        "settings-language-large-light",
        720.0,
        520.0,
    );
    shell.settings_section = SettingsSection::About;
    render_settings(
        &mut shell,
        large_type,
        "settings-about-large-dark",
        720.0,
        520.0,
    );
    shell.settings_section = SettingsSection::Shortcuts;
    render_settings(
        &mut shell,
        large_light,
        "shortcuts-large-light",
        720.0,
        520.0,
    );
    shell.settings.font_size = 13;
    shell.settings.lang = Lang::Zh;

    shell.page = Page::Queue;
    shell.queue.detail_tab = 0;
    let mut empty = build_shell_with(false);
    empty.page = Page::Queue;
    render(&mut empty, dark, "empty-queue-dark");
    empty.page = Page::Workspace;
    render(&mut empty, dark, "empty-workspace-dark");

    shell.draft.checked_files = shell
        .workspace
        .files
        .iter()
        .filter(|file| file.selected)
        .map(|file| file.path.clone())
        .collect();
    render_dialog(shell, dark, NEW_TASK, "new-task-dark");
    let mut extract = build_shell();
    extract.extract.source = extract.workspace.files[0]
        .path
        .to_string_lossy()
        .into_owned();
    render_dialog(extract, dark, EXTRACT_TASK, "extract-dark");
    render_dialog(build_shell(), dark, SHORTCUTS, "shortcuts-dark");

    // 新建任务表单：展开字幕与字体，核对多条字幕流和字体清单的排版。
    let mut form = build_shell_with(false);
    let workspace = form.engine.workspace_dir.clone();
    let fonts = workspace.join("fonts");
    std::fs::create_dir_all(&fonts).unwrap();
    for name in [
        "SourceHanSansSC-Regular.otf",
        "SourceHanSansTC-Regular.otf",
        "NotoSans-Regular.ttf",
    ] {
        std::fs::write(fonts.join(name), b"font").unwrap();
    }
    form.draft.source = workspace.to_string_lossy().into_owned();
    form.draft.output = workspace.join("result").to_string_lossy().into_owned();
    form.draft.add_subtitle = true;
    let mut group = empty_subtitle_group();
    group.suffix = "zh.srt".into();
    group.default = true;
    let mut traditional = empty_subtitle_group();
    traditional.language = 1;
    traditional.suffix = "zh-Hant.srt".into();
    form.draft.groups = vec![group, traditional];
    form.draft.add_fonts = true;
    form.draft.fonts_dir = fonts.to_string_lossy().into_owned();
    render_dialog_sized(
        form,
        dark,
        NEW_TASK,
        "new-task-subtitles-fonts-dark",
        (1180.0, 760.0),
        true,
    );

    let mut batch = build_shell_with(false);
    batch.page = Page::Workspace;
    batch.draft.checked_files = (1..=40)
        .map(|i| {
            batch
                .engine
                .workspace_dir
                .join(format!("第 1 季/第 {i:02} 集 - 山河与海.mkv"))
        })
        .collect();
    batch.draft.add_subtitle = true;
    batch.draft.groups = vec![empty_subtitle_group(); 3];
    batch.settings.font_size = 20;
    let (large_light, _) = settings::themes(&batch.settings);
    render_dialog_sized(
        batch,
        large_light,
        NEW_TASK,
        "new-task-large-light",
        (1000.0, 640.0),
        false,
    );
}
