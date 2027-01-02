//! 工作区顶部的路径栏。
//!
//! 面包屑与单击路径编辑共用同一行；候选列表以浮层展示。

use std::path::{Component, Path, PathBuf};

use crate::components::{ghost_icon, refresh_icon};
use crate::i18n::{Lang, tr};
use crate::settings::selected_fill;
use crate::views::sheets::path::{smart_dir_suggestions, suggestion_label};
use cpui::{IconName, Key, Place, Shortcut, Style, Ui};

/// 路径栏的返回动作。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum PathBarAction {
    None,
    Refresh,
    /// 跳转到指定目录。
    Jump(PathBuf),
    /// 应用输入框里的内容。
    Apply,
    /// 把输入框还原成当前目录。
    Reset,
    /// 弹出系统文件夹选择框。
    ChooseFolder,
    /// 在文件管理器中打开当前目录。
    OpenFolder,
    /// 复制当前目录的完整路径。
    CopyPath,
}

/// 一个可点击的目录段：`label` 是显示文字，`path` 是点击后要切换到的完整目录。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Crumb {
    pub label: String,
    pub path: PathBuf,
}

/// 补全弹层跨帧保留的状态。
#[derive(Clone, Default)]
struct PathBarState {
    editing: bool,
    select_all: bool,
    active: Option<usize>,
    focused: bool,
    overlay: Option<cpui::Rect>,
}

/// 把绝对路径拆成从根到当前目录的面包屑段。
///
/// 根目录段用 `/`（Unix）或盘符（Windows）表示，中间段按路径组件逐级累加。
/// 窄栏仅保留上级和当前目录，其余情况下用 `…` 代表折叠区的第一个目录。
fn split_crumbs(path: &Path, max_visible: usize) -> Vec<Crumb> {
    let mut crumbs: Vec<Crumb> = Vec::new();
    let mut acc = PathBuf::new();

    let mut components = path.components().peekable();
    while let Some(component) = components.next() {
        acc.push(component.as_os_str());
        let label = match component {
            Component::Prefix(_) => {
                // Windows 的 C: 是盘符相对路径；根分隔符必须与盘符或共享名一起跳转。
                if matches!(components.peek(), Some(Component::RootDir)) {
                    components.next();
                    acc.push(std::path::MAIN_SEPARATOR_STR);
                }
                acc.to_string_lossy().into_owned()
            }
            Component::RootDir => "/".to_string(),
            Component::Normal(part) => part.to_string_lossy().into_owned(),
            Component::CurDir | Component::ParentDir => continue,
        };
        crumbs.push(Crumb {
            label,
            path: acc.clone(),
        });
    }

    if crumbs.len() > max_visible {
        if max_visible <= 2 {
            return crumbs.split_off(crumbs.len() - 2);
        }
        crumbs[1].label = "…".to_string();
        crumbs.drain(2..crumbs.len() - (max_visible - 2));
    }
    crumbs
}

/// 按上/下方向键移动高亮项；首尾循环。没有候选时返回 `None`。
fn move_active(active: Option<usize>, len: usize, down: bool) -> Option<usize> {
    if len == 0 {
        return None;
    }
    Some(match (active.filter(|&i| i < len), down) {
        (None, true) => 0,
        (None, false) => len - 1,
        (Some(i), true) => (i + 1) % len,
        (Some(i), false) => (i + len - 1) % len,
    })
}

fn jump_button(
    ui: &mut Ui<'_>,
    icon: IconName,
    label: &str,
    target: Option<&Path>,
) -> Option<PathBuf> {
    if ui
        .button(label)
        .small()
        .icon(icon)
        .ghost()
        .icon_only()
        .disabled(target.is_none())
        .tooltip(label)
        .clicked()
    {
        target.map(Path::to_path_buf)
    } else {
        None
    }
}

pub(super) fn path_bar(
    ui: &mut Ui<'_>,
    lang: Lang,
    dir: &Path,
    home: Option<&Path>,
    input: &mut String,
) -> PathBarAction {
    let mut state = ui.local("workspace-path-bar", PathBarState::default);
    if ui.shortcut_pressed(Shortcut::command('l')) {
        state.start_editing();
    }
    let mut action = PathBarAction::None;
    ui.row()
        .w_fill()
        .min_w(0)
        .gap(4)
        .items_center()
        .children(|ui| {
            if ghost_icon(
                ui,
                IconName::FolderOpen,
                tr(lang, "选择文件夹", "Choose folder"),
            ) {
                action = PathBarAction::ChooseFolder;
            }
            let parent = dir.parent().filter(|path| !path.as_os_str().is_empty());
            if let Some(path) = jump_button(
                ui,
                IconName::ArrowUp,
                tr(lang, "返回上级目录", "Go to parent folder"),
                parent,
            ) {
                action = PathBarAction::Jump(path);
            }
            if refresh_icon(ui, tr(lang, "刷新当前目录", "Refresh folder")) {
                action = PathBarAction::Refresh;
            }
            if let Some(path) = jump_button(
                ui,
                IconName::Home,
                tr(lang, "返回用户主目录", "Go to home folder"),
                home,
            ) {
                action = PathBarAction::Jump(path);
            }
            if state.editing {
                let edit = edit_path(ui, lang, dir, input, &dir.to_string_lossy(), &mut state);
                if action == PathBarAction::None {
                    action = edit;
                }
            } else {
                let (jump, bar) = breadcrumbs(ui, dir);
                if let Some(path) = jump {
                    action = PathBarAction::Jump(path);
                } else if bar.clicked() {
                    state.start_editing();
                    ui.request_repaint();
                }
            }
        });
    if state.editing
        && !matches!(
            action,
            PathBarAction::None | PathBarAction::CopyPath | PathBarAction::OpenFolder
        )
    {
        state = PathBarState::default();
        ui.request_repaint();
    }
    ui.local_mut("workspace-path-bar", PathBarState::default, |kept| {
        *kept = state
    });
    action
}

impl PathBarState {
    fn start_editing(&mut self) {
        *self = Self {
            editing: true,
            select_all: true,
            ..Self::default()
        };
    }
}

/// 各级目录按钮负责跳转，其余区域（含当前目录名）单击进入编辑。
fn breadcrumbs(ui: &mut Ui<'_>, dir: &Path) -> (Option<PathBuf>, cpui::Response) {
    let t = ui.theme();
    let mut over_link = false;
    let (jump, bar) = ui
        .row()
        .w_fill()
        .min_w(0)
        .h(t.control_height_sm)
        .px(6)
        .gap(3)
        .items_center()
        .bg(t.surface)
        .border(1, t.border)
        .rounded(t.radius)
        .overflow_hidden()
        .hover(|s| s.border(1, t.border_strong))
        .children_with_response(|ui| {
            let width = ui.available_width() / t.font_size;
            let (max_visible, limit) = if width < 20.0 {
                (2, 4)
            } else if width < 33.0 {
                (4, 5)
            } else {
                (5, 10)
            };
            let crumbs = split_crumbs(dir, max_visible);
            let mut jump = None;
            for (index, crumb) in crumbs.iter().enumerate() {
                if index > 0 {
                    ui.icon(IconName::ChevronRight)
                        .size(12)
                        .text_color(t.muted_foreground);
                }
                if index + 1 == crumbs.len() {
                    ui.text(&crumb.label)
                        .text_sm()
                        .font_semibold()
                        .w_fill()
                        .truncate();
                } else {
                    let link = ui
                        .button(short_crumb(&crumb.label, limit))
                        .small()
                        .ghost()
                        .tooltip(crumb.path.to_string_lossy())
                        .response();
                    over_link |= link.hovered();
                    if link.clicked() {
                        jump = Some(crumb.path.clone());
                    }
                }
            }
            jump
        });
    if bar.hovered() && !over_link {
        ui.set_cursor(cpui::CursorIcon::Text);
        ui.tooltip(&bar, dir.display());
    }
    (jump, bar)
}

fn short_crumb(label: &str, limit: usize) -> String {
    let shortened: String = label.chars().take(limit).collect();
    if shortened.len() < label.len() {
        format!("{shortened}…")
    } else {
        shortened
    }
}

fn edit_path(
    ui: &mut Ui<'_>,
    lang: Lang,
    dir: &Path,
    input: &mut String,
    display: &str,
    state: &mut PathBarState,
) -> PathBarAction {
    let t = ui.theme();
    let mut action = PathBarAction::None;
    let suggestions = smart_dir_suggestions(input, dir, None, false);
    let down = state.focused && ui.take_key(Key::Down);
    if state.focused && (down || ui.take_key(Key::Up)) {
        // 输入控件之前处理方向键，避免同时移动文本光标。
        state.active = move_active(state.active, suggestions.len(), down);
    }
    if state.focused && ui.take_key(Key::Enter) {
        if let Some(path) = state.active.and_then(|index| suggestions.get(index)) {
            *input = path.to_string_lossy().into_owned();
        }
        return PathBarAction::Apply;
    }
    let (response, editor) = ui
        .row()
        .w_fill()
        .min_w(0)
        .gap(4)
        .items_center()
        .children_with_response(|ui| {
            let response = ui
                .text_input(input)
                .placeholder(display)
                .aria_label(tr(lang, "工作区目录", "Workspace folder"))
                .small()
                .w_fill()
                .response();
            if std::mem::take(&mut state.select_all) {
                ui.focus(&response);
                ui.select_text(&response, 0..input.len());
            }
            if response.changed() || response.clicked() {
                state.active = None;
            }
            if response.submitted()
                || ghost_icon(ui, IconName::Check, tr(lang, "应用路径", "Apply path"))
            {
                action = PathBarAction::Apply;
            }
            if ghost_icon(
                ui,
                IconName::Copy,
                tr(lang, "复制完整路径", "Copy full path"),
            ) {
                action = PathBarAction::CopyPath;
            }
            if ghost_icon(
                ui,
                IconName::ExternalLink,
                tr(lang, "在文件管理器中打开", "Open in file manager"),
            ) {
                action = PathBarAction::OpenFolder;
            }
            if ghost_icon(ui, IconName::Close, tr(lang, "取消编辑", "Cancel edit")) {
                action = PathBarAction::Reset;
            }
            response
        });
    let rect = response.rect();
    state.focused = response.focused();
    let outside = ui.input().pressed
        && ui.input().pointer.is_some_and(|(x, y)| {
            !editor.rect().contains(x, y)
                && !state.overlay.is_some_and(|panel| panel.contains(x, y))
        });
    if outside || ui.take_key(Key::Escape) {
        return PathBarAction::Reset;
    }

    if rect.w > 0.0 && !suggestions.is_empty() && matches!(action, PathBarAction::None) {
        let panel = Style::column()
            .p(4)
            .gap(2)
            .w(rect.w)
            .bg(t.surface)
            .border(1, t.border)
            .rounded(t.radius)
            .shadow(16, 4, t.shadow);
        let (chosen, panel) = ui
            .overlay_for(&response, Place::Below(rect))
            .style(panel)
            .children_with_response(|ui| {
                let mut chosen = None;
                for (index, path) in suggestions.iter().enumerate() {
                    let label = suggestion_label(path, input, dir, lang);
                    let bg = if state.active == Some(index) {
                        selected_fill(&t)
                    } else {
                        t.surface
                    };
                    let (_, row) = ui.key(index, |ui| {
                        ui.container(
                            Style::row()
                                .w_fill()
                                .min_h(t.row_height)
                                .px(8)
                                .gap(8)
                                .items_center()
                                .rounded(t.radius_sm)
                                .bg(bg),
                        )
                        .hover(|s| s.bg(t.muted))
                        .children_with_response(|ui| {
                            ui.icon(IconName::Folder)
                                .size(14)
                                .text_color(t.muted_foreground);
                            ui.text(&label).text_sm().w_fill().truncate();
                        })
                    });
                    if row.clicked() {
                        chosen = Some(path.clone());
                    }
                }
                chosen
            });
        if panel.rect().w > 0.0 {
            state.overlay = Some(panel.rect());
        }
        if let Some(path) = chosen {
            *input = path.to_string_lossy().into_owned();
            action = PathBarAction::Apply;
        }
    }
    action
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn windows_roots_include_the_separator() {
        for root in [r"C:\", r"\\server\share\"] {
            let path = Path::new(root).join("clips");
            let crumbs = split_crumbs(&path, 5);
            assert_eq!(crumbs.len(), 2);
            assert_eq!(crumbs[0].path, Path::new(root));
            assert!(crumbs[0].path.is_absolute());
            assert_eq!(crumbs[1].path, path);
        }
    }

    #[test]
    fn splits_unix_absolute_path_into_cumulative_crumbs() {
        let crumbs = split_crumbs(Path::new("/var/folders/tt/workspace"), 5);
        assert_eq!(crumbs.len(), 5);
        assert_eq!(crumbs[0].label, "/");
        assert_eq!(crumbs[0].path, PathBuf::from("/"));
        assert_eq!(crumbs[1].label, "var");
        assert_eq!(crumbs[1].path, PathBuf::from("/var"));
        assert_eq!(crumbs[4].label, "workspace");
        assert_eq!(crumbs[4].path, PathBuf::from("/var/folders/tt/workspace"));
    }

    #[test]
    fn folds_deep_path_keeping_jump_target() {
        let crumbs = split_crumbs(Path::new("/a/b/c/d/e/f/g"), 5);
        assert_eq!(crumbs[0].label, "/");
        assert_eq!(crumbs[1].label, "…");
        assert_eq!(crumbs[1].path, PathBuf::from("/a"));
        assert_eq!(crumbs.last().unwrap().label, "g");
        assert_eq!(crumbs.last().unwrap().path, PathBuf::from("/a/b/c/d/e/f/g"));
    }

    #[test]
    fn short_path_is_not_folded() {
        let crumbs = split_crumbs(Path::new("/Users/me/videos"), 5);
        assert!(crumbs.iter().all(|crumb| crumb.label != "…"));
    }

    #[test]
    fn navigation_moves_and_wraps_around_candidates() {
        assert_eq!(move_active(None, 3, true), Some(0));
        assert_eq!(move_active(None, 3, false), Some(2));
        assert_eq!(move_active(Some(0), 3, true), Some(1));
        assert_eq!(move_active(Some(2), 3, true), Some(0));
        assert_eq!(move_active(Some(0), 3, false), Some(2));
        assert_eq!(move_active(Some(1), 3, false), Some(0));
        assert_eq!(move_active(Some(9), 3, true), Some(0));
        assert_eq!(move_active(None, 0, true), None);
    }

    struct Harness {
        dir: PathBuf,
        home: PathBuf,
        input: String,
        action: PathBarAction,
    }

    impl cpui::App for Harness {
        fn ui(&mut self, ui: &mut Ui<'_>) {
            let action = path_bar(ui, Lang::En, &self.dir, Some(&self.home), &mut self.input);
            if !matches!(action, PathBarAction::None) {
                if action == PathBarAction::Reset {
                    self.input = self.dir.to_string_lossy().into_owned();
                }
                self.action = action;
            }
        }
    }

    fn temp_root(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("otter-gui-path-bar-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("alpha")).unwrap();
        std::fs::create_dir_all(dir.join("beta")).unwrap();
        dir
    }

    fn frame(
        ctx: &mut cpui::Context,
        target: &mut cpui::Offscreen,
        app: &mut Harness,
        time: &mut std::time::Instant,
    ) {
        *time += std::time::Duration::from_millis(16);
        ctx.input.time = Some(*time);
        ctx.frame(target, app);
    }

    fn key(
        ctx: &mut cpui::Context,
        target: &mut cpui::Offscreen,
        app: &mut Harness,
        time: &mut std::time::Instant,
        key: Key,
    ) {
        ctx.input.keys = vec![key];
        frame(ctx, target, app, time);
        ctx.input.keys.clear();
    }

    fn new_harness(name: &str) -> (Harness, cpui::Offscreen, cpui::Context, std::time::Instant) {
        let dir = temp_root(name);
        let display = dir.to_string_lossy().into_owned();
        let app = Harness {
            home: dir.join("alpha"),
            dir,
            input: display,
            action: PathBarAction::None,
        };
        let target = cpui::Offscreen::new(800.0, 400.0, 1.0).unwrap();
        let ctx = cpui::Context::new(cpui::Theme::light());
        (app, target, ctx, std::time::Instant::now())
    }

    fn enter_edit(
        ctx: &mut cpui::Context,
        target: &mut cpui::Offscreen,
        app: &mut Harness,
        time: &mut std::time::Instant,
    ) {
        ctx.input.push_shortcut(Shortcut::command('l'));
        frame(ctx, target, app, time);
        frame(ctx, target, app, time);
    }

    #[test]
    fn keyboard_navigation_opens_dropdown_and_applies_suggestion() {
        let (mut app, mut target, mut ctx, mut time) = new_harness("keyboard");
        let dir = app.dir.clone();
        frame(&mut ctx, &mut target, &mut app, &mut time);
        frame(&mut ctx, &mut target, &mut app, &mut time);
        enter_edit(&mut ctx, &mut target, &mut app, &mut time);
        key(&mut ctx, &mut target, &mut app, &mut time, Key::Down);
        key(&mut ctx, &mut target, &mut app, &mut time, Key::Down);
        key(&mut ctx, &mut target, &mut app, &mut time, Key::Enter);
        assert_eq!(app.action, PathBarAction::Apply);
        assert_eq!(PathBuf::from(&app.input), dir.join("beta"));
    }

    #[test]
    fn typing_then_escape_restores_workspace_path() {
        let (mut app, mut target, mut ctx, mut time) = new_harness("escape");
        let display = app.input.clone();
        frame(&mut ctx, &mut target, &mut app, &mut time);
        frame(&mut ctx, &mut target, &mut app, &mut time);
        enter_edit(&mut ctx, &mut target, &mut app, &mut time);
        ctx.input.text = "partial".into();
        frame(&mut ctx, &mut target, &mut app, &mut time);
        ctx.input.text.clear();
        assert_ne!(app.input, display);
        key(&mut ctx, &mut target, &mut app, &mut time, Key::Escape);
        assert_eq!(app.input, display);
        assert_eq!(app.action, PathBarAction::Reset);
    }

    #[test]
    fn home_button_jumps_to_user_home_folder() {
        let (mut app, mut target, mut ctx, mut time) = new_harness("home");
        frame(&mut ctx, &mut target, &mut app, &mut time);
        frame(&mut ctx, &mut target, &mut app, &mut time);
        for _ in 0..4 {
            key(&mut ctx, &mut target, &mut app, &mut time, Key::Tab);
        }
        key(&mut ctx, &mut target, &mut app, &mut time, Key::Enter);
        assert_eq!(app.action, PathBarAction::Jump(app.home.clone()));
    }

    #[test]
    fn keyboard_activation_on_breadcrumb_jumps_to_that_segment() {
        let (mut app, mut target, mut ctx, mut time) = new_harness("crumb");
        let dir = app.dir.clone();
        frame(&mut ctx, &mut target, &mut app, &mut time);
        frame(&mut ctx, &mut target, &mut app, &mut time);
        // 依次经过选择文件夹、上一级、刷新、主目录，到达第一个面包屑。
        for _ in 0..5 {
            key(&mut ctx, &mut target, &mut app, &mut time, Key::Tab);
        }
        key(&mut ctx, &mut target, &mut app, &mut time, Key::Enter);
        let root = dir.ancestors().last().unwrap();
        assert_eq!(app.action, PathBarAction::Jump(root.to_path_buf()));
        assert_ne!(dir, root);
    }
}
