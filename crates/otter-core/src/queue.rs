//! 任务快照到 ffmpeg 执行作业的适配：ffmpeg 层不认识业务任务模型。

use otter_ffmpeg::queue::QueueJob;

use crate::model::Task;

/// 从任务快照构造一次执行，在重试时重新核对输出与所有输入。
pub fn job_for_task_item(task: &Task, index: usize, overwrite: bool) -> Result<QueueJob, String> {
    QueueJob::for_snapshot(&task.commands, &task.outputs, index, overwrite)
}
