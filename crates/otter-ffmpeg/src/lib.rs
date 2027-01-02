//! ffmpeg / ffprobe 封装层：媒体探测、参数构建、进程执行与输出提交。
//!
//! 这一层不认识任务、队列或数据库，业务层（`otter-core`）在它之上组装任务快照。

pub mod command;
pub mod media;
pub mod model;
pub mod output;
pub mod queue;

pub use command::encode::preset_uses_crf;
pub use command::{
    BatchTarget, PlannedJob, build_batch_plan, build_command, build_extract_command,
    build_remove_tracks_job, build_track_job, format_command, main_job, output_arg_index,
    parse_advance, plan_batch_target, plan_directory_batch, preset_args, supports_track,
    try_build_command, try_build_extract_command,
};
pub use media::{
    DirListing, MediaInfo, ProbeError, StreamInfo, StreamKind, format_bitrate, format_duration,
    format_size, probe, scan_dir, scan_fonts, scan_inputs, scan_inputs_with, scan_videos,
};
pub use model::{ExtractOption, Preset, SubtitleGroup, VideoBatchOption};
pub use output::{OutputCommit, OutputError};
pub use queue::{
    Progress, ProgressParser, QueueEvent, QueueJob, RunHandle, spawn as spawn_run, spawn_jobs,
};

#[cfg(test)]
mod test_support;
