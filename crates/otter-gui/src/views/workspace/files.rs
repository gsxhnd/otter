use super::tree::{DirectoryRow, TreeRow, tree_rows};
use crate::app::{Shell, WorkspaceState};
use crate::components::divider;
use crate::engine::Engine;
use crate::i18n::{Lang, tr};
use crate::model::FileEntry;
use crate::settings::{Settings, selected_fill};
use crate::tf;
use cpui::{Align, IconName, Input, Shortcut, Style, Ui};
use otter_ffmpeg::media::{MediaInfo, format_size};
use std::path::{Path, PathBuf};

const INDENT: f32 = 14.0;
const TABLE_PADDING: f32 = 14.0;
const COLUMN_GAP: f32 = 8.0;

pub(super) enum FileAction {
    ToggleDir(PathBuf),
    EnterDir(PathBuf),
    CreateTask(PathBuf),
    ExtractTask(PathBuf),
    Delete(PathBuf),
}

#[derive(Default)]
pub(super) struct FileEvents {
    pub cursor: Option<usize>,
    pub anchor: Option<usize>,
    pub toggles: Vec<(usize, bool)>,
    pub visible: Vec<usize>,
    pub action: Option<FileAction>,
    pub file_count: usize,
}

impl FileEvents {
    fn set_checked(&mut self, indices: &[usize], checked: bool) {
        self.toggles.extend(indices.iter().map(|&i| (i, checked)));
    }

    fn click_file(
        &mut self,
        input: &Input,
        checkable: &[usize],
        index: usize,
        file: &FileEntry,
        checkbox_changed: bool,
    ) {
        if !checkbox_changed {
            self.cursor = Some(index);
        }
        if file.product {
            self.anchor = None;
            return;
        }

        if input.shift {
            // 用目录树的显示顺序连选，包含滚动区域外的行。再次按 Shift 时沿用同一起点。
            let position = |file| checkable.iter().position(|&i| i == file);
            if let Some(start) = self.anchor.and_then(position)
                && let Some(end) = position(index)
            {
                self.set_checked(&checkable[start.min(end)..=start.max(end)], true);
                return;
            }
            self.toggles.push((index, true));
        } else if checkbox_changed || input.command {
            self.toggles.push((index, !file.selected));
        }
        self.anchor = Some(index);
    }
}

pub(super) fn files_panel(
    ui: &mut Ui<'_>,
    workspace: &WorkspaceState,
    engine: &Engine,
    settings: &Settings,
    pane_width: f32,
) -> FileEvents {
    let lang = settings.lang;
    let files = &workspace.files;
    let rows = tree_rows(
        &engine.workspace_dir,
        &engine.workspace_dirs,
        &workspace.expanded,
        files,
        &workspace.query,
        settings.show_products,
    );
    let mut events = FileEvents::default();
    let mut checkable = Vec::new();
    let mut checked = 0;
    for &row in &rows {
        let TreeRow::File { index, .. } = row else {
            continue;
        };
        events.file_count += 1;
        if events.cursor.is_none() || workspace.cursor == Some(index) {
            events.cursor = Some(index);
        }
        if files[index].product {
            continue;
        }
        checkable.push(index);
        checked += usize::from(files[index].selected);
        if workspace.anchor == Some(index) {
            events.anchor = Some(index);
        }
    }
    let focused = events.cursor;
    if ui.shortcut_pressed(Shortcut::command('a')) && !Shell::modal_open(ui) {
        events.anchor = None;
        events.set_checked(&checkable, true);
    }

    let layout = FileTable::new(ui, settings, pane_width);
    let filtering = !workspace.query.trim().is_empty();
    ui.column().fill().min_w(0).min_h(0).children(|ui| {
        if let Some(all) = layout.header(ui, checked, checkable.len()) {
            events.anchor = None;
            events.set_checked(&checkable, all);
        }
        divider(ui);
        if rows.is_empty() {
            empty_files(ui, lang, filtering);
            return;
        }
        ui.list(rows.len())
            .estimated_row_height(layout.row_height)
            .fill()
            .show(|ui, pos| match rows[pos] {
                TreeRow::Dir(dir) => {
                    let response = layout.directory_row(ui, dir);
                    if response.double_clicked() {
                        events.action = Some(FileAction::EnterDir(dir.path.to_path_buf()));
                    } else if response.clicked() && !filtering {
                        events.action = Some(FileAction::ToggleDir(dir.path.to_path_buf()));
                    }
                }
                TreeRow::File { index, depth } => {
                    let file = &files[index];
                    events.visible.push(index);
                    let (response, toggled) = layout.file_row(
                        ui,
                        file,
                        depth,
                        focused == Some(index),
                        engine.probes.get(&file.path),
                    );
                    if toggled || response.clicked() {
                        events.click_file(ui.input(), &checkable, index, file, toggled);
                    }
                    if let Some(action) = file_menu(ui, &response, lang, file) {
                        events.cursor = Some(index);
                        events.action = Some(action);
                    }
                }
            });
    });
    events
}

struct FileTable {
    lang: Lang,
    check_width: f32,
    row_height: f32,
    columns: [Option<f32>; 4],
}

impl FileTable {
    fn new(ui: &Ui<'_>, settings: &Settings, pane_width: f32) -> Self {
        let t = ui.theme();
        let font_size = t.font_size;
        let height = if settings.compact { 30.0_f32 } else { 34.0_f32 };
        Self {
            lang: settings.lang,
            check_width: (font_size + 5.0).max(18.0),
            row_height: height.max(t.control_height_sm + 4.0),
            columns: [
                Some(font_size * 5.6),
                (pane_width >= font_size * 35.0).then_some(font_size * 7.3),
                (pane_width >= font_size * 46.0).then_some(font_size * 5.7),
                Some(font_size * 6.2),
            ],
        }
    }

    fn header(&self, ui: &mut Ui<'_>, checked: usize, total: usize) -> Option<bool> {
        let t = ui.theme();
        let lang = self.lang;
        let mut all = total > 0 && checked == total;
        let mixed = checked > 0 && !all;
        let mut change = None;
        ui.row()
            .w_fill()
            .h(self.row_height)
            .min_h(self.row_height)
            .px(TABLE_PADDING)
            .gap(COLUMN_GAP)
            .items_center()
            .bg(t.surface)
            .children(|ui| {
                ui.row().w(self.check_width).items_center().children(|ui| {
                    if ui
                        .checkbox(&mut all, "")
                        .aria_label(tr(lang, "全选可见源文件", "Select all visible sources"))
                        .disabled(total == 0)
                        .indeterminate(mixed)
                        .changed()
                    {
                        change = Some(all);
                    }
                });
                ui.text(tr(lang, "名称", "Name"))
                    .text_sm()
                    .muted()
                    .w_fill()
                    .truncate();
                self.render_columns(
                    ui,
                    [
                        tr(lang, "时长", "Duration"),
                        tr(lang, "分辨率", "Resolution"),
                        tr(lang, "编码", "Codec"),
                        tr(lang, "大小", "Size"),
                    ],
                );
            });
        change
    }

    fn directory_row(&self, ui: &mut Ui<'_>, dir: DirectoryRow<'_>) -> cpui::Response {
        let t = ui.theme();
        let indent = dir.depth.min(5) as f32 * INDENT;
        let name = dir
            .path
            .file_name()
            .unwrap_or(dir.path.as_os_str())
            .to_string_lossy();
        let (_, response) = ui
            .container(
                Style::row()
                    .w_fill()
                    .h(self.row_height)
                    .pl(TABLE_PADDING + indent)
                    .pr(TABLE_PADDING)
                    .gap(COLUMN_GAP)
                    .items_center(),
            )
            .hover(|style| style.bg(t.muted))
            .children_with_response(|ui| {
                ui.icon(if dir.open {
                    IconName::ChevronDown
                } else {
                    IconName::ChevronRight
                })
                .size(14)
                .text_color(t.muted_foreground);
                ui.icon(IconName::Folder)
                    .size(16)
                    .text_color(t.muted_foreground);
                ui.text(name)
                    .text_sm()
                    .font_medium()
                    .w_fill()
                    .truncate()
                    .tooltip(dir.path.to_string_lossy());
                if dir.product {
                    ui.text(tr(self.lang, "产物", "Output")).text_sm().muted();
                }
                if let Some(count) = dir.count {
                    ui.text(count).text_sm().muted().tabular_nums(true);
                }
            });

        response
    }

    fn file_row(
        &self,
        ui: &mut Ui<'_>,
        file: &FileEntry,
        depth: usize,
        is_focused: bool,
        info: Option<&MediaInfo>,
    ) -> (cpui::Response, bool) {
        let t = ui.theme();
        let lang = self.lang;
        let mut checked = file.selected;
        let indent = depth.saturating_sub(1).min(5) as f32 * INDENT;
        let resolution = info.and_then(MediaInfo::resolution);
        let duration = info.map(MediaInfo::duration_text);
        let codec = info
            .and_then(|info| info.video_codec.as_ref())
            .map(|codec| match codec.as_str() {
                "h264" => "H.264".into(),
                "hevc" => "HEVC".into(),
                codec => codec.to_uppercase(),
            });
        let size = format_size(file.size.or_else(|| info.and_then(|info| info.size)));
        let row = Style::row()
            .w_fill()
            .h(self.row_height)
            .px(TABLE_PADDING)
            .gap(COLUMN_GAP)
            .items_center();
        let (_, response) = ui
            .container(if is_focused {
                row.bg(selected_fill(&t))
            } else {
                row
            })
            .hover(|style| {
                style.bg(if is_focused {
                    selected_fill(&t)
                } else {
                    t.muted
                })
            })
            .children_with_response(|ui| {
                if is_focused {
                    ui.container(
                        Style::default()
                            .absolute()
                            .left(0)
                            .inset_y(0)
                            .w(2)
                            .bg(t.accent),
                    )
                    .children(|_| {});
                }
                ui.row().w(self.check_width).items_center().children(|ui| {
                    if !file.product {
                        ui.checkbox(&mut checked, "").aria_label(tf!(
                            lang,
                            "勾选 {}",
                            "Select {}",
                            file.name
                        ));
                    }
                });
                ui.row()
                    .w_fill()
                    .min_w(0)
                    .pl(indent)
                    .gap(7)
                    .items_center()
                    .children(|ui| {
                        ui.icon(IconName::FileVideo)
                            .size(15)
                            .text_color(if is_focused {
                                t.accent
                            } else {
                                t.muted_foreground
                            });
                        file_name(ui, &file.name, &file.path);
                        if file.product {
                            ui.text(tr(lang, "产物", "Output")).text_sm().muted();
                        }
                    });
                self.render_columns(
                    ui,
                    [
                        duration.as_deref().unwrap_or("—"),
                        resolution.as_deref().unwrap_or("—"),
                        codec.as_deref().unwrap_or("—"),
                        &size,
                    ],
                );
            });
        (response, checked != file.selected)
    }

    fn render_columns(&self, ui: &mut Ui<'_>, values: [&str; 4]) {
        for (width, text) in self.columns.into_iter().zip(values) {
            if let Some(width) = width {
                ui.row().w(width).min_w(width).children(|ui| {
                    ui.text(text)
                        .text_sm()
                        .muted()
                        .w_fill()
                        .tabular_nums(true)
                        .text_align(Align::End)
                        .truncate();
                });
            }
        }
    }
}

fn empty_files(ui: &mut Ui<'_>, lang: Lang, filtering: bool) {
    ui.column()
        .fill()
        .items_center()
        .justify_center()
        .p(16)
        .children(|ui| {
            if !filtering {
                ui.empty(tr(lang, "没有视频文件", "No videos here"))
                    .icon(IconName::FileVideo)
                    .description(tr(
                        lang,
                        "选择其他目录或重新扫描",
                        "Choose another folder or rescan",
                    ));
            } else {
                ui.empty(tr(lang, "没有匹配的文件", "No matching files"))
                    .icon(IconName::Search);
            }
        });
}

/// 与侧栏底部控件对齐，统计属于整个工作区，跨越列表与详情分栏。
pub(super) fn workspace_footer(
    ui: &mut Ui<'_>,
    lang: Lang,
    count: usize,
    workspace: &WorkspaceState,
) {
    let t = ui.theme();
    let mut selected = 0;
    let mut sum = Some(0_u64);
    for file in workspace.selected_sources() {
        selected += 1;
        sum = sum.and_then(|bytes| bytes.checked_add(file.size?));
    }
    let height = super::super::chrome::footer_height(ui);
    divider(ui);
    ui.row()
        .w_fill()
        .h(height)
        .min_h(height)
        .px(TABLE_PADDING)
        .gap(8)
        .items_center()
        .bg(t.surface)
        .children(|ui| {
            ui.text(tf!(lang, "{count} 个文件", "{count} files"))
                .text_sm()
                .muted();
            ui.spacer();
            if selected > 0 {
                ui.text(tf!(lang, "已选 {selected} 个", "{selected} selected"))
                    .text_sm()
                    .font_medium();
                if let Some(bytes) = sum {
                    ui.text(format_size(Some(bytes)))
                        .text_sm()
                        .muted()
                        .tabular_nums(true);
                }
            }
        });
}

fn file_name(ui: &mut Ui<'_>, name: &str, path: &Path) {
    ui.row().w_fill().min_w(0).items_center().children(|ui| {
        let (stem, extension) = name.rsplit_once('.').unwrap_or((name, ""));
        let full = path.to_string_lossy();
        ui.text(stem).text_sm().truncate().tooltip(&full);
        if !extension.is_empty() {
            ui.row().layout_priority(1.0).children(|ui| {
                ui.text(format!(".{extension}"))
                    .text_sm()
                    .muted()
                    .tooltip(&full);
            });
        }
    });
}

fn file_menu(
    ui: &mut Ui<'_>,
    response: &cpui::Response,
    lang: Lang,
    file: &FileEntry,
) -> Option<FileAction> {
    ui.context_menu(response)
        .children(|ui| {
            let mut action = None;
            if !file.product {
                if ui
                    .menu_item(tr(lang, "创建任务", "Create Task"))
                    .icon(IconName::Plus)
                    .clicked()
                {
                    action = Some(FileAction::CreateTask(file.path.clone()));
                }
                if ui
                    .menu_item(tr(lang, "提取任务", "Extract Task"))
                    .icon(IconName::Scissors)
                    .clicked()
                {
                    action = Some(FileAction::ExtractTask(file.path.clone()));
                }
                ui.menu_separator();
            }
            if ui
                .menu_item(tr(lang, "删除", "Delete"))
                .icon(IconName::Trash)
                .danger()
                .clicked()
            {
                action = Some(FileAction::Delete(file.path.clone()));
            }
            action
        })
        .flatten()
}
