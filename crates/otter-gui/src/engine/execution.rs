use std::time::{Duration, Instant};

use otter_core::logging;
use otter_core::model::{Attempt, LogLevel, Status, Task};
use otter_ffmpeg::media::format_elapsed;
use otter_ffmpeg::queue::{self, QueueEvent, QueueJob, RunHandle};

use super::Engine;

pub(super) struct ActiveRun {
    pub(super) handle: RunHandle,
    started_at: Instant,
    first_item: usize,
    next_item: usize,
    attempt_started: Option<Instant>,
}

enum RunOutcome {
    Done,
    Failed(String),
    Cancelled,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RunMode {
    Resume,
    Restart,
}

impl RunMode {
    /// 队列从零开始回报索引，继续执行时需保留第一条命令在快照中的位置。
    fn jobs(self, task: &Task) -> Result<(usize, Vec<QueueJob>), String> {
        if task.commands.is_empty() {
            return Err("该任务没有可执行命令".into());
        }
        // 老任务未记录创建时的工作目录，不能按本次启动目录猜测源文件。
        for argv in &task.commands {
            for (i, pair) in argv.windows(2).enumerate() {
                let virtual_input =
                    pair[0] == "-i" && i >= 2 && argv[i - 2] == "-f" && argv[i - 1] == "lavfi";
                if matches!(pair[0].as_str(), "-i" | "-attach")
                    && !virtual_input
                    && std::path::Path::new(&pair[1]).is_relative()
                {
                    return Err(format!(
                        "旧任务含相对输入路径，请修改或重建任务：{}",
                        pair[1]
                    ));
                }
            }
        }
        if task
            .outputs
            .iter()
            .any(|path| std::path::Path::new(path).is_relative())
        {
            return Err("旧任务含相对输出路径，请修改或重建任务".into());
        }
        otter_ffmpeg::command::check_snapshot_outputs(&task.outputs)?;
        let first = match self {
            Self::Resume => task
                .subtasks
                .iter()
                .position(|sub| sub.status != Status::Done)
                .unwrap_or(0),
            Self::Restart => 0,
        };
        let mut jobs = Vec::with_capacity(task.commands.len().saturating_sub(first));
        for (index, argv) in task.commands.iter().enumerate().skip(first) {
            let overwrite = self == Self::Restart
                || argv
                    .iter()
                    .take_while(|arg| arg.as_str() != "-i")
                    .any(|arg| arg == "-y");
            jobs.push(otter_core::queue::job_for_task_item(
                task, index, overwrite,
            )?);
        }
        if jobs.is_empty() {
            return Err("没有需要执行的命令".into());
        }
        Ok((first, jobs))
    }
}

impl Engine {
    /// 有任务在跑时界面需要持续重绘。
    pub fn is_active(&self) -> bool {
        !self.runs.is_empty()
            || self
                .tasks
                .iter()
                .any(|task| matches!(task.status, Status::Running | Status::Paused))
    }

    /// 收集后台线程回报的队列事件与探测结果。
    pub fn drain(&mut self) {
        // 先复位唤醒合并标记：之后到达的后台结果会重新唤醒界面。
        super::notify::clear();
        self.drain_encoders();
        self.drain_probes();

        while let Ok(event) = self.events_rx.try_recv() {
            self.apply_event(event);
        }
        self.drain_task_logs(None);

        // 执行中的任务刷新已用时，界面直接读 elapsed 字段。
        for task in &mut self.tasks {
            if let Some(run) = self.runs.get(&task.id) {
                task.elapsed = format_elapsed(run.started_at.elapsed());
            }
        }
    }

    /// 构建或修改任务时，同一 id 的日志优先写到待保存的快照，避免污染旧任务。
    pub(super) fn drain_task_logs(&mut self, mut draft: Option<&mut Task>) {
        for event in self.log_rx.try_iter() {
            let task = draft
                .as_deref_mut()
                .filter(|task| task.id == event.task_id)
                .or_else(|| self.tasks.iter_mut().find(|task| task.id == event.task_id));
            if let Some(task) = task {
                event.apply(task);
            }
        }
    }

    /// FFmpeg 的输出和错误同时记入任务及其当前尝试。
    fn log_execution(&mut self, id: &str, item: Option<usize>, level: LogLevel, text: &str) {
        logging::task_log(id, None, level, text);
        if let Some(item) = item {
            logging::task_log(id, Some(item), level, text);
        }
        self.drain_task_logs(None);
    }

    pub(super) fn apply_event(&mut self, event: QueueEvent) {
        match event {
            QueueEvent::Started { task_id } => {
                if let Some(task) = self.task_mut(&task_id) {
                    task.status = Status::Running;
                }
            }
            QueueEvent::CommandStarted {
                task_id,
                index,
                total,
            } => {
                self.command_started(&task_id, index, total);
            }
            QueueEvent::Progress {
                task_id,
                index,
                fraction,
                out_time,
                speed,
            } => {
                self.update_progress(&task_id, index, fraction, out_time, speed);
            }
            QueueEvent::CommandFinished { task_id, index, .. } => {
                self.command_finished(&task_id, index);
            }
            QueueEvent::Log { task_id, line } => {
                // Worker 在发送 CommandFinished 前等待 stderr 读完。
                let item = self.runs.get(&task_id).map(|run| run.next_item);
                self.log_execution(&task_id, item, LogLevel::Info, &line);
            }
            QueueEvent::Finished { task_id } => self.finish_run(&task_id, RunOutcome::Done),
            QueueEvent::Failed { task_id, message } => {
                self.finish_run(&task_id, RunOutcome::Failed(message))
            }
            QueueEvent::Cancelled { task_id } => self.finish_run(&task_id, RunOutcome::Cancelled),
        }
    }

    fn command_started(&mut self, id: &str, index: usize, total: usize) {
        let Some(run) = self.runs.get_mut(id) else {
            return;
        };
        let item = run.first_item + index;
        run.next_item = item;
        run.attempt_started = Some(Instant::now());
        if let Some(task) = self.task_mut(id) {
            if let Some(sub) = task.subtasks.get_mut(item) {
                sub.status = Status::Running;
                sub.progress = sub.progress.max(0.02);
            }
            begin_attempt(task, item);
        }
        self.log_execution(
            id,
            None,
            LogLevel::Info,
            &format!("开始执行子任务 {}/{}", index + 1, total),
        );
    }

    fn update_progress(
        &mut self,
        id: &str,
        index: usize,
        fraction: Option<f32>,
        out_time: f64,
        speed: Option<f64>,
    ) {
        let Some(run) = self.runs.get(id) else { return };
        let item = run.first_item + index;
        let Some(task) = self.task_mut(id) else {
            return;
        };
        if let Some(sub) = task.subtasks.get_mut(item) {
            sub.status = Status::Running;
            if let Some(fraction) = fraction {
                sub.progress = sub.progress.max(fraction);
            }
            sub.duration = format_elapsed(Duration::from_secs_f64(out_time.max(0.0)));
        }
        if let Some(speed) = speed {
            task.speed = format!("{speed:.2}x");
        }
    }

    fn command_finished(&mut self, id: &str, index: usize) {
        let Some(run) = self.runs.get_mut(id) else {
            return;
        };
        let item = run.first_item + index;
        let started = run.attempt_started.take();
        run.next_item = item + 1;
        if let Some(task) = self.task_mut(id) {
            if let Some(sub) = task.subtasks.get_mut(item) {
                sub.status = Status::Done;
                sub.progress = 1.0;
            }
            finish_attempt(task, item, Status::Done, started);
        }
        self.persist(id);
    }

    fn finish_run(&mut self, id: &str, outcome: RunOutcome) {
        let Some(run) = self.runs.remove(id) else {
            return;
        };
        let Some(task) = self.task_mut(id) else {
            return;
        };
        task.speed = "—".into();
        let item = run.next_item;
        self.status = match outcome {
            RunOutcome::Done => {
                task.finish();
                format!("任务 {id} 已完成")
            }
            RunOutcome::Failed(message) => {
                let has_item = item < task.subtasks.len();
                if has_item {
                    task.subtasks[item].status = Status::Failed;
                    // 输出检查可能早于 CommandStarted 失败，也要记录这次尝试。
                    if run.attempt_started.is_none() {
                        begin_attempt(task, item);
                    }
                    finish_attempt(task, item, Status::Failed, run.attempt_started);
                }
                task.fail();
                self.log_execution(id, has_item.then_some(item), LogLevel::Error, &message);
                format!("任务 {id} 失败: {message}")
            }
            RunOutcome::Cancelled => {
                finish_attempt(task, item, Status::Cancelled, run.attempt_started);
                if matches!(task.status, Status::Running | Status::Queued) {
                    task.status = Status::Paused;
                }
                for sub in &mut task.subtasks {
                    if sub.status == Status::Running {
                        sub.status = Status::Paused;
                    }
                }
                format!("任务 {id} 已中止")
            }
        };
        self.drain_task_logs(None);
        self.persist(id);
    }

    /// 任务是否正在执行（有运行中的 ffmpeg 队列）。
    pub fn is_running(&self, task_id: &str) -> bool {
        self.runs.contains_key(task_id)
    }

    /// 启动（或继续）一个任务：按快照里的命令逐条执行。
    pub fn start(&mut self, task_id: &str) -> Result<(), String> {
        self.start_with(task_id, RunMode::Resume)
    }

    /// 重新执行：把全部子任务重置为等待后从头启动，并允许覆盖已有输出。
    pub fn rerun(&mut self, task_id: &str) -> Result<(), String> {
        self.start_with(task_id, RunMode::Restart)
    }

    fn start_with(&mut self, task_id: &str, mode: RunMode) -> Result<(), String> {
        if self.is_running(task_id) {
            return Err("任务已在执行".into());
        }
        let index = self.task_index(task_id)?;
        let (resume_from, jobs) = mode.jobs(&self.tasks[index])?;
        if self.detecting_encoders() {
            return Err("正在检测 FFmpeg 编码器，请稍后重试".into());
        }
        if let Some(encoders) = &self.encoders {
            for job in &jobs {
                if let Some(issue) = encoders.command_issue(&job.argv) {
                    use otter_ffmpeg::media::EncoderIssue;
                    return Err(match issue {
                        EncoderIssue::DetectionFailed => "无法检测 FFmpeg，请检查安装并刷新",
                        EncoderIssue::Missing => "当前 FFmpeg 缺少任务使用的视频编码器，请修改预设",
                        EncoderIssue::Hardware => "硬件编码初始化失败，请检查设备、驱动或修改预设",
                    }
                    .into());
                }
            }
        }
        let mut task = self.tasks[index].clone();
        if mode == RunMode::Restart {
            task.elapsed = "—".into();
            task.speed = "—".into();
            for sub in &mut task.subtasks {
                sub.status = Status::Queued;
                sub.progress = 0.0;
                sub.duration.clear();
            }
            logging::task_log(task_id, None, LogLevel::Info, "重新执行：已重置全部子任务");
        }
        task.start();
        logging::task_log(
            task_id,
            None,
            LogLevel::Info,
            format!("已启动 ffmpeg（{} 条命令）", jobs.len()),
        );
        self.save_snapshot(Some(index), task)
            .map_err(|error| format!("保存执行状态失败：{error}"))?;

        let runtime = super::runtime_handle();
        let handle = queue::spawn_jobs(&runtime, task_id.to_string(), jobs, self.worker_tx.clone());
        self.runs.insert(
            task_id.to_owned(),
            ActiveRun {
                handle,
                started_at: Instant::now(),
                first_item: resume_from,
                next_item: resume_from,
                attempt_started: None,
            },
        );
        self.status = format!("任务 {task_id} 已启动");
        Ok(())
    }

    /// 中止正在执行的任务。
    pub fn stop(&mut self, task_id: &str) {
        if let Some(run) = self.runs.get(task_id) {
            run.handle.stop();
        }
    }

    /// 关闭时中止所有仍在跑的进程并刷新存储。
    pub fn close(&mut self) {
        for run in self.runs.values() {
            run.handle.stop();
        }
        for run in self.runs.values_mut() {
            run.handle.wait();
        }
        self.drain();
        let _ = self.store.close();
    }
}

fn begin_attempt(task: &mut Task, item: usize) {
    if let Some(argv) = task.commands.get(item) {
        task.command.clone_from(argv);
    }
    if item < task.subtasks.len() {
        if task.attempts.len() <= item {
            task.attempts.resize_with(item + 1, Vec::new);
        }
        task.attempts[item].push(Attempt {
            status: Status::Running,
            duration: String::new(),
            logs: Vec::new(),
        });
    }
}

fn finish_attempt(task: &mut Task, item: usize, status: Status, started: Option<Instant>) {
    if let Some(attempt) = task
        .attempts
        .get_mut(item)
        .and_then(|attempts| attempts.last_mut())
        && attempt.status == Status::Running
    {
        attempt.status = status;
        attempt.duration =
            started.map_or_else(|| "—".into(), |started| format_elapsed(started.elapsed()));
    }
}
