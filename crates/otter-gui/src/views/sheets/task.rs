use super::path::{
    dialog_start, folder_dialog, smart_dir_suggestions, suggestion_label, sync_output_with_source,
};
use super::{FormAction, SubmitMode, form_footer, scroll_options};
use crate::app::empty_subtitle_group;
use crate::components::{divider, ghost_icon, section_label};
use crate::engine::expand_home;
use crate::i18n::{Lang, tr};
use crate::model::{LANGUAGES, SubtitleDraft, TaskDraft, language_label, language_title};
use crate::tf;
use cpui::{FileDialog, IconName, Ui};
use std::path::{Path, PathBuf};

const FONT_LIST_LIMIT: usize = 50;
const SOURCE_FOLDER_DIALOG: &str = "new-task-source-folder";
const OUTPUT_FOLDER_DIALOG: &str = "new-task-output-folder";
const FONTS_FOLDER_DIALOG: &str = "new-task-fonts-folder";

fn subtitle_file_dialog(index: usize) -> String {
    format!("new-task-subtitle-file-{index}")
}

pub fn new_task_form(
    ui: &mut Ui<'_>,
    lang: Lang,
    draft: &mut TaskDraft,
    engine: &crate::engine::Engine,
    mode: SubmitMode,
) -> FormAction {
    if let Some(path) = crate::views::chosen_path(ui, SOURCE_FOLDER_DIALOG, lang)
        && draft.checked_files.is_empty()
    {
        let old = std::mem::replace(&mut draft.source, path.display().to_string());
        sync_output_with_source(draft, &old);
    }
    for (dialog, field) in [
        (OUTPUT_FOLDER_DIALOG, &mut draft.output),
        (FONTS_FOLDER_DIALOG, &mut draft.fonts_dir),
    ] {
        if let Some(path) = crate::views::chosen_path(ui, dialog, lang) {
            *field = path.display().to_string();
        }
    }
    for (index, group) in draft.groups.iter_mut().enumerate() {
        if let Some(path) = crate::views::chosen_path(ui, subtitle_file_dialog(index), lang) {
            group.file = path.display().to_string();
        }
    }
    let workspace_dir = &engine.workspace_dir;
    let issues: Vec<_> = engine
        .presets
        .iter()
        .map(|preset| {
            use otter_ffmpeg::media::EncoderIssue;
            engine
                .encoders
                .as_ref()?
                .preset_issue(preset)
                .map(|issue| match issue {
                    EncoderIssue::DetectionFailed => tr(
                        lang,
                        "无法检测 FFmpeg，请检查安装并刷新",
                        "Check FFmpeg installation and refresh",
                    ),
                    EncoderIssue::Missing => tr(
                        lang,
                        "当前 FFmpeg 缺少编码器",
                        "Encoder missing from FFmpeg",
                    ),
                    EncoderIssue::Hardware => tr(
                        lang,
                        "硬件编码初始化失败",
                        "Hardware encoder failed to initialize",
                    ),
                })
        })
        .collect();
    let t = ui.theme();
    ui.row().fill().min_h(0).children(|ui| {
        ui.column()
            .w(312)
            .h_fill()
            .min_h(0)
            .bg(t.background)
            .children(|ui| {
                input_panel(ui, lang, draft, workspace_dir);
            });
        ui.column().w(1).h_fill().bg(t.border).children(|_| {});
        scroll_options(ui, |ui| {
            task_options(ui, lang, draft, workspace_dir, &engine.presets, &issues);
        });
    });
    let scanning = draft.source_preview.is_pending();
    let detecting = engine.detecting_encoders();
    let hint = if let Some(files) = draft.input_files() {
        let count = files.len();
        tf!(
            lang,
            "{count} 个输入 → {count} 个输出",
            "{count} inputs → {count} outputs"
        )
    } else if scanning {
        // 扫描在后台进行，完成时会唤醒界面，不需要定时轮询。
        tr(lang, "正在扫描文件…", "Scanning files…").into()
    } else {
        tr(lang, "请选择有效的源路径", "Choose a valid source path").into()
    };
    let blocked = if detecting {
        Some(tr(
            lang,
            "正在检测 FFmpeg 编码器…",
            "Checking FFmpeg encoders…",
        ))
    } else {
        issues.get(draft.preset).copied().flatten()
    };
    form_footer(
        ui,
        lang,
        &hint,
        mode,
        IconName::Plus,
        blocked,
        scanning || detecting,
    )
}

fn input_panel(ui: &mut Ui<'_>, lang: Lang, draft: &mut TaskDraft, workspace: &Path) {
    let t = ui.theme();
    let explicit = !draft.checked_files.is_empty();
    if !explicit {
        let old = draft.source.clone();
        let suggestions = smart_dir_suggestions(&draft.source, workspace, None, false);
        ui.column().w_fill().px(16).pt(16).children(|ui| {
            ui.field(tr(lang, "源目录或视频文件", "Source folder or video"))
                .required()
                .children(|ui| {
                    folder_field(
                        ui,
                        lang,
                        &mut draft.source,
                        SOURCE_FOLDER_DIALOG,
                        tr(lang, "输入源路径", "Enter source path"),
                        workspace,
                        &suggestions,
                    );
                });
        });
        if old != draft.source {
            sync_output_with_source(draft, &old);
        }
        draft.source_preview.update(&draft.source, &draft.output);
    }
    let Some(files) = draft.input_files() else {
        return;
    };
    let title = if explicit {
        tr(lang, "已选文件", "Selected files")
    } else {
        tr(lang, "输入文件", "Input files")
    };
    ui.row()
        .w_fill()
        .px(16)
        .pt(16)
        .pb(8)
        .gap(8)
        .items_center()
        .children(|ui| {
            ui.text(title).font_semibold();
            ui.row()
                .px(7)
                .py(2)
                .rounded(t.radius_sm)
                .bg(t.accent.alpha(0.12))
                .children(|ui| {
                    ui.text(files.len())
                        .text_sm()
                        .font_medium()
                        .tabular_nums(true)
                        .text_color(t.accent);
                });
        });
    if files.is_empty() {
        ui.column().fill().center().children(|ui| {
            ui.empty(tr(lang, "没有视频文件", "No videos here"))
                .icon(IconName::FileVideo);
        });
        return;
    }
    let mut remove = None;
    let height = (t.control_height_sm + 8.0).max(34.0);
    ui.list(files.len())
        .fill()
        .row_height(height)
        .scrollbar(cpui::Scrollbar::Auto)
        .scrollbar_gutter()
        .show(|ui, index| {
            if input_row(ui, lang, &files[index], workspace, height, files.len() > 1) {
                remove = Some(index);
            }
        });
    if let Some(index) = remove {
        draft.remove_input(index);
        ui.request_repaint();
    }
}

fn input_row(
    ui: &mut Ui<'_>,
    lang: Lang,
    path: &Path,
    workspace: &Path,
    height: f32,
    removable: bool,
) -> bool {
    let t = ui.theme();
    // 工作区以外的文件优先显示文件名，避免长绝对路径挤掉可区分的部分。
    let label = path
        .strip_prefix(workspace)
        .map(Path::as_os_str)
        .unwrap_or_else(|_| path.file_name().unwrap_or(path.as_os_str()))
        .to_string_lossy();
    let tip = if removable {
        tr(lang, "从本次任务移除", "Remove from this task")
    } else {
        tr(lang, "至少保留一个文件", "Keep at least one file")
    };
    ui.row()
        .w_fill()
        .h(height)
        .pl(16)
        .gap(8)
        .items_center()
        .hover(|s| s.bg(t.muted))
        .children(|ui| {
            ui.icon(IconName::FileVideo)
                .size(15)
                .text_color(t.muted_foreground);
            ui.text(&label)
                .w_fill()
                .text_sm()
                .truncate()
                .tooltip(path.to_string_lossy());
            ui.button(tip)
                .icon(IconName::Close)
                .small()
                .ghost()
                .icon_only()
                .aria_label(tf!(lang, "移除 {label}", "Remove {label}"))
                .tooltip(tip)
                .disabled(!removable)
                .clicked()
        })
}

fn task_options(
    ui: &mut Ui<'_>,
    lang: Lang,
    draft: &mut TaskDraft,
    workspace_dir: &Path,
    presets: &[otter_ffmpeg::Preset],
    issues: &[Option<&str>],
) {
    let t = ui.theme();
    ui.column().w_fill().gap(14).children(|ui| {
        ui.grid_cols(2).gap(10).children(|ui| {
            ui.field(tr(lang, "任务名称", "Task name")).children(|ui| {
                ui.text_input(&mut draft.queue_name)
                    .placeholder(tr(lang, "自动命名", "Automatic name"))
                    .small()
                    .w_fill();
            });
            ui.field(tr(lang, "转码预设", "Transcode preset"))
                .children(|ui| {
                    if presets.is_empty() {
                        ui.text(tr(lang, "暂无预设", "No presets"))
                            .text_sm()
                            .muted();
                    } else {
                        let mut disabled = Vec::new();
                        let options: Vec<_> = presets
                            .iter()
                            .enumerate()
                            .map(|(index, preset)| {
                                let label = if let Some(reason) = issues[index] {
                                    disabled.push(index);
                                    format!("{} · {reason}", preset.name)
                                } else {
                                    preset.name.clone()
                                };
                                (index, label)
                            })
                            .collect();
                        ui.select(&mut draft.preset, &options)
                            .disabled_options(&disabled)
                            .small()
                            .w_fill();
                    }
                });
        });
        let source_hint = expand_home(&draft.source);
        let suggestions =
            smart_dir_suggestions(&draft.output, workspace_dir, Some(&source_hint), true);
        ui.field(tr(lang, "输出位置", "Output location"))
            .children(|ui| {
                folder_field(
                    ui,
                    lang,
                    &mut draft.output,
                    OUTPUT_FOLDER_DIALOG,
                    tr(lang, "源目录下的 result", "result next to source"),
                    workspace_dir,
                    &suggestions,
                );
            });
        divider(ui);
        ui.row().w_fill().gap(6).items_center().children(|ui| {
            ui.icon(IconName::FileText)
                .size(16)
                .text_color(t.muted_foreground);
            if ui
                .switch(
                    &mut draft.add_subtitle,
                    tr(lang, "添加字幕", "Add subtitles"),
                )
                .changed()
                && draft.add_subtitle
                && draft.groups.is_empty()
            {
                draft.groups.push(empty_subtitle_group());
            }
            ui.spacer();
            if draft.add_subtitle
                && ghost_icon(
                    ui,
                    IconName::Plus,
                    tr(lang, "添加字幕轨", "Add subtitle track"),
                )
            {
                draft.groups.push(empty_subtitle_group());
            }
        });
        if draft.add_subtitle {
            let language_options: Vec<_> = (0..LANGUAGES.len())
                .map(|index| (index, language_label(lang, index)))
                .collect();
            let mut remove = None;
            for (index, row) in draft.groups.iter_mut().enumerate() {
                ui.key(index, |ui| {
                    if subtitle_group(ui, lang, index, row, &language_options, workspace_dir) {
                        remove = Some(index);
                    }
                });
            }
            if let Some(index) = remove {
                draft.groups.remove(index);
            }
        }
        divider(ui);
        ui.row().w_fill().gap(6).items_center().children(|ui| {
            ui.icon(IconName::FileFont)
                .size(16)
                .text_color(t.muted_foreground);
            ui.switch(&mut draft.add_fonts, tr(lang, "内嵌字体", "Embed fonts"));
        });
        if draft.add_fonts {
            ui.field(tr(lang, "字体目录（MKV / MKA）", "Font folder (MKV / MKA)"))
                .required()
                .children(|ui| {
                    folder_field(
                        ui,
                        lang,
                        &mut draft.fonts_dir,
                        FONTS_FOLDER_DIALOG,
                        tr(lang, "选择字体目录", "Choose font folder"),
                        workspace_dir,
                        &[],
                    );
                });
            draft.sync_fonts(&expand_home(&draft.fonts_dir));
            font_list(ui, lang, draft);
        }
        divider(ui);
        ui.checkbox(
            &mut draft.overwrite,
            tr(
                lang,
                "本次允许覆盖已有输出",
                "Allow overwriting outputs for this task",
            ),
        );
    });
}

fn folder_field(
    ui: &mut Ui<'_>,
    lang: Lang,
    value: &mut String,
    dialog: &str,
    placeholder: &str,
    workspace: &Path,
    suggestions: &[PathBuf],
) {
    ui.row().w_fill().gap(5).items_center().children(|ui| {
        let full_path = value.clone();
        ui.text_input(value)
            .placeholder(placeholder)
            .tooltip(full_path)
            .small()
            .w_fill();
        if !suggestions.is_empty() {
            let label = tr(lang, "路径建议", "Path suggestions");
            let button = ui
                .button(label)
                .icon(IconName::ChevronDown)
                .icon_only()
                .small()
                .ghost()
                .tooltip(label)
                .response();
            if let Some(Some(path)) = ui.dropdown_menu(&button).children(|ui| {
                suggestions.iter().find(|path| {
                    ui.menu_item(suggestion_label(path, value, workspace, lang))
                        .icon(IconName::Folder)
                        .clicked()
                })
            }) {
                *value = path.to_string_lossy().into_owned();
            }
        }
        let label = tr(lang, "选择文件夹", "Choose folder");
        if ghost_icon(ui, IconName::FolderOpen, label) {
            ui.show_file_dialog(
                dialog,
                folder_dialog(label, &dialog_start(&expand_home(value), workspace)),
            );
        }
    });
}

fn subtitle_group(
    ui: &mut Ui<'_>,
    lang: Lang,
    index: usize,
    row: &mut SubtitleDraft,
    languages: &[(usize, &str)],
    workspace: &Path,
) -> bool {
    let t = ui.theme();
    ui.column()
        .w_fill()
        .p(9)
        .gap(7)
        .rounded(t.radius)
        .bg(t.background)
        .children(|ui| {
            let mut remove = false;
            ui.row().w_fill().gap(6).items_center().children(|ui| {
                section_label(ui, &tf!(lang, "字幕 {}", "Subtitle {}", index + 1));
                ui.spacer();
                remove = ghost_icon(ui, IconName::Trash, tr(lang, "移除字幕", "Remove subtitle"));
            });
            ui.checkbox(
                &mut row.same_name,
                tr(lang, "按视频文件名匹配", "Match the video filename"),
            );
            ui.grid_cols(2).gap(10).children(|ui| {
                if row.same_name {
                    ui.field(tr(lang, "同名字幕后缀", "Subtitle suffix"))
                        .required()
                        .children(|ui| {
                            ui.text_input(&mut row.suffix)
                                .placeholder("zh.srt")
                                .small()
                                .w_fill();
                        });
                } else {
                    ui.field(tr(lang, "字幕文件", "Subtitle file"))
                        .required()
                        .children(|ui| {
                            ui.row().w_fill().gap(4).items_center().children(|ui| {
                                ui.text_input(&mut row.file)
                                    .placeholder("subtitle.srt")
                                    .small()
                                    .w_fill();
                                let label = tr(lang, "选择字幕文件", "Choose subtitle file");
                                if ghost_icon(ui, IconName::FolderOpen, label) {
                                    ui.show_file_dialog(
                                        subtitle_file_dialog(index),
                                        FileDialog::open_file()
                                            .title(label)
                                            .directory(dialog_start(
                                                &expand_home(&row.file),
                                                workspace,
                                            ))
                                            .filter(
                                                tr(lang, "字幕", "Subtitles"),
                                                &["srt", "ass", "ssa", "vtt", "sub", "idx"],
                                            ),
                                    );
                                }
                            });
                        });
                }
                ui.field(tr(lang, "语言", "Language")).children(|ui| {
                    ui.select(&mut row.language, languages).small().w_fill();
                });
            });
            ui.field(tr(lang, "轨道名称", "Track title"))
                .children(|ui| {
                    ui.text_input(&mut row.title)
                        .placeholder(language_title(row.language))
                        .small()
                        .w_fill();
                });
            ui.checkbox(
                &mut row.default,
                tr(lang, "设为默认字幕", "Set as default subtitle"),
            );
            remove
        })
}
/// 列出将被打包进视频容器的字体文件。
fn font_list(ui: &mut Ui<'_>, lang: Lang, draft: &TaskDraft) {
    let t = ui.theme();
    if !draft.fonts_error.is_empty() {
        ui.text(tr(
            lang,
            "扫描字体目录失败：",
            "Failed to scan the font folder: ",
        ))
        .text_sm()
        .text_color(t.danger);
        ui.text(&draft.fonts_error).text_sm().text_color(t.danger);
        return;
    }
    if draft.fonts_dir.trim().is_empty() {
        return;
    }
    if draft.font_files.is_empty() {
        ui.text(tr(
            lang,
            "这个目录里没有 ttf/otf/ttc 字体",
            "No ttf/otf/ttc fonts in this folder",
        ))
        .text_sm()
        .muted();
        return;
    }
    let total = draft.font_files.len();
    ui.row().w_fill().gap(6).items_center().children(|ui| {
        ui.icon(IconName::FileFont).size(13).text_color(t.success);
        ui.text(crate::tf!(
            lang,
            "将打包 {total} 个字体文件",
            "{total} font files will be attached"
        ))
        .text_sm()
        .font_medium();
    });
    ui.container(
        cpui::Style::column()
            .w_fill()
            .gap(2)
            .p(8)
            .rounded(t.radius)
            .bg(t.background),
    )
    .children(|ui| {
        for path in draft.font_files.iter().take(FONT_LIST_LIMIT) {
            let name = path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.to_string_lossy().into_owned());
            let size = otter_ffmpeg::media::format_size(
                std::fs::metadata(path).ok().map(|meta| meta.len()),
            );
            ui.row().w_fill().gap(8).items_center().children(|ui| {
                ui.icon(IconName::FileFont)
                    .size(13)
                    .text_color(t.muted_foreground);
                ui.text(name)
                    .text_sm()
                    .w_fill()
                    .truncate()
                    .tooltip(path.to_string_lossy().into_owned());
                ui.text(size).text_sm().muted();
            });
        }
        if total > FONT_LIST_LIMIT {
            ui.text(crate::tf!(
                lang,
                "还有 {} 个字体未列出",
                "{} more fonts not listed",
                total - FONT_LIST_LIMIT
            ))
            .text_sm()
            .muted();
        }
    });
}
