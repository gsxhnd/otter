use std::path::Path;

use super::path::dialog_start;
use super::{FormAction, SubmitMode, form_footer, scroll_options};
use crate::components::{divider, ghost_icon, section_label};
use crate::engine::expand_home;
use crate::engine::extract_dir;
use crate::i18n::{Lang, tr};
use crate::model::ExtractDraft;
use crate::tf;
use cpui::{FileDialog, IconName, Ui};

const VIDEO_DIALOG: &str = "extract-video-file";

pub fn extract_form(
    ui: &mut Ui<'_>,
    lang: Lang,
    draft: &mut ExtractDraft,
    workspace: &Path,
    mode: SubmitMode,
) -> FormAction {
    if let Some(paths) = ui.file_dialog_result(VIDEO_DIALOG)
        && let Some(path) = paths.first()
    {
        draft.source = path.to_string_lossy().into_owned();
    }
    let t = ui.theme();
    scroll_options(ui, |ui| {
        ui.column().w_fill().gap(12).children(|ui| {
            ui.field(tr(lang, "源视频", "Source video"))
                .required()
                .children(|ui| {
                    ui.row().w_fill().gap(5).items_center().children(|ui| {
                        ui.text_input(&mut draft.source)
                            .placeholder(tr(lang, "输入视频路径", "Enter video path"))
                            .small()
                            .icon(IconName::FileVideo)
                            .w_fill();
                        let label = tr(lang, "选择视频文件", "Choose video file");
                        if ghost_icon(ui, IconName::FolderOpen, label) {
                            ui.show_file_dialog(
                                VIDEO_DIALOG,
                                FileDialog::open_file().title(label).directory(dialog_start(
                                    &expand_home(&draft.source),
                                    workspace,
                                )),
                            );
                        }
                    });
                });
            let source = expand_home(&draft.source);
            if source.file_name().is_some() {
                let output = extract_dir(&source);
                let stem = source
                    .file_stem()
                    .map_or_else(|| "extracted".into(), |stem| stem.to_string_lossy());
                ui.text(tf!(
                    lang,
                    "输出：result / {stem}.s2.srt 等，每条轨道一个文件",
                    "Output: result / {stem}.s2.srt etc., one file per track"
                ))
                .text_sm()
                .muted()
                .w_fill()
                .truncate()
                .tooltip(output.to_string_lossy());
            }
            divider(ui);
            section_label(ui, tr(lang, "要提取的流", "Streams to extract"));
            for (icon, checked, label) in [
                (IconName::Video, &mut draft.video, tr(lang, "视频", "Video")),
                (IconName::Music, &mut draft.audio, tr(lang, "音频", "Audio")),
                (
                    IconName::FileText,
                    &mut draft.subtitle,
                    tr(lang, "字幕", "Subtitles"),
                ),
            ] {
                ui.row().w_fill().gap(8).items_center().children(|ui| {
                    ui.icon(icon).size(16).text_color(t.muted_foreground);
                    ui.checkbox(checked, label);
                });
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
    });
    form_footer(
        ui,
        lang,
        tr(
            lang,
            "每条轨道一个文件 · 不重新编码",
            "One file per track · No re-encoding",
        ),
        mode,
        IconName::Scissors,
    )
}
