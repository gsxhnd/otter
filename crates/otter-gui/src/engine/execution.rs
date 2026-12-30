use std::time::{Duration, Instant};

use otter_core::logging;
use otter_core::model::{Attempt, LogLevel, Status, Task};
use otter_ffmpeg::media::format_elapsed;
use otter_ffmpeg::queue::{self, QueueEvent, RunHandle};

use super::Engine;

pub(super) struct ActiveRun {
    pub(super) handle: RunHandle,
    started_at: Instant,
    first_item: usize,
    next_item: usize,
    attempt_started: Option<Instant>,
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
        self.drain_probes();

        while let Ok(event) = self.events_rx.try_recv() {
            self.apply_event(event);
        }
        self.drain_task_logs();

        // 执行中的任务刷新已用时，界面直接读 elapsed 字段。
        for task in &mut self.tasks {
            if let Some(run) = self.runs.get(&task.id) {
                task.elapsed = format_elapsed(run.started_at.elapsed());
            }
        }
    }

    fn task_item_index(&self, id: &str, index: usize) -> Option<usize> {
        self.runs.get(id).map(|run| run.first_item + index)
    }

    /// 把 tracing layer 回传的任务日志写入任务快照；任务尚未落地时先缓存。
    pub(super) fn drain_task_logs(&mut self) {
        while let Ok(event) = self.log_rx.try_recv() {
            if let Some(task) = self.tasks.iter_mut().find(|task| task.id == event.task_id) {
                event.apply(task);
            } else {
                self.pending_logs
                    .entry(event.task_id.clone())
                    .or_default()
                    .push(event);
            }
        }
    }

    pub(super) fn emit_task_log(
        &mut self,
        task_id: &str,
        attempt: Option<usize>,
        level: LogLevel,
        text: impl AsRef<str>,
    ) {
        logging::task_log(task_id, attempt, level, text);
        self.drain_task_logs();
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
                let Some(run) = self.runs.get_mut(&task_id) else {
                    return;
                };
                let item = run.first_item + index;
                run.next_item = item;
                run.attempt_started = Some(Instant::now());
                if let Some(task) = self.task_mut(&task_id) {
                    if let Some(sub) = task.subtasks.get_mut(item) {
                        sub.status = Status::Running;
                        sub.progress = sub.progress.max(0.02);
                    }
                    if let Some(argv) = task.commands.get(item) {
                        task.command = argv.clone();
                    }
                    begin_attempt(task, item);
                }
                self.emit_task_log(
                    &task_id,
                    None,
                    LogLevel::Info,
                    format!("开始执行子任务 {}/{}", index + 1, total),
                );
            }
            QueueEvent::Progress {
                task_id,
                index,
                fraction,
                out_time,
                speed,
            } => {
                let Some(item) = self.task_item_index(&task_id, index) else {
                    return;
                };
                if let Some(task) = self.task_mut(&task_id) {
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
            }
            QueueEvent::CommandFinished { task_id, index, .. } => {
                let Some(run) = self.runs.get_mut(&task_id) else {
                    return;
                };
                let item = run.first_item + index;
                let started = run.attempt_started.take();
                run.next_item = item + 1;
                if let Some(task) = self.task_mut(&task_id) {
                    if let Some(sub) = task.subtasks.get_mut(item) {
                        sub.status = Status::Done;
                        sub.progress = 1.0;
                    }
                    if let Some(attempt) = running_attempt(task, item) {
                        finish_attempt(attempt, Status::Done, started);
                    }
                }
                self.persist(&task_id);
            }
            QueueEvent::Log { task_id, line } => {
                let item = self.runs.get(&task_id).map(|run| run.next_item);
                // Worker 在发送 CommandFinished 前等待 stderr 读完，日志属于当前子任务。
                logging::task_log(&task_id, None, LogLevel::Info, &line);
                if let Some(item) = item {
                    logging::task_log(&task_id, Some(item), LogLevel::Info, &line);
                }
                self.drain_task_logs();
            }
            QueueEvent::Finished { task_id } => {
                if self.runs.remove(&task_id).is_none() {
                    return;
                }
                if let Some(task) = self.task_mut(&task_id) {
                    task.finish();
                    task.speed = "—".into();
                }
                self.drain_task_logs();
                self.persist(&task_id);
                self.status = format!("任务 {task_id} 已完成");
            }
            QueueEvent::Failed { task_id, message } => {
                let Some(run) = self.runs.remove(&task_id) else {
                    return;
                };
                let item = run.next_item;
                if let Some(task) = self.task_mut(&task_id) {
                    if let Some(sub) = task.subtasks.get_mut(item) {
                        sub.status = Status::Failed;
                        if let Some(argv) = task.commands.get(item) {
                            task.command = argv.clone();
                        }
                        // 输出检查可能在 CommandStarted 之前失败，也要记到对应子任务。
                        if run.attempt_started.is_none() {
                            begin_attempt(task, item);
                        }
                        if let Some(attempt) = running_attempt(task, item) {
                            finish_attempt(attempt, Status::Failed, run.attempt_started);
                        }
                    }
                    task.fail();
                    task.speed = "—".into();
                }
                let attempt_index = self
                    .task(&task_id)
                    .is_some_and(|task| task.subtasks.get(item).is_some())
                    .then_some(item);
                logging::task_log(&task_id, None, LogLevel::Error, &message);
                if let Some(item) = attempt_index {
                    logging::task_log(&task_id, Some(item), LogLevel::Error, &message);
                }
                self.drain_task_logs();
                self.persist(&task_id);
                self.status = format!("任务 {task_id} 失败: {message}");
            }
            QueueEvent::Cancelled { task_id } => {
                let Some(run) = self.runs.remove(&task_id) else {
                    return;
                };
                if let Some(task) = self.task_mut(&task_id) {
                    if let Some(attempt) = running_attempt(task, run.next_item) {
                        finish_attempt(attempt, Status::Cancelled, run.attempt_started);
                    }
                    if matches!(task.status, Status::Running | Status::Queued) {
                        task.status = Status::Paused;
                    }
                    for sub in &mut task.subtasks {
                        if sub.status == Status::Running {
                            sub.status = Status::Paused;
                        }
                    }
                    task.speed = "—".into();
                }
                self.persist(&task_id);
                self.status = format!("任务 {task_id} 已中止");
            }
        }
    }

    /// 任务是否正在执行（有运行中的 ffmpeg 队列）。
    pub fn is_running(&self, task_id: &str) -> bool {
        self.runs.contains_key(task_id)
    }

    /// 启动（或继续）一个任务：按快照里的命令逐条执行。
    pub fn start(&mut self, task_id: &str) -> Result<(), String> {
        self.start_with(task_id, false)
    }

    /// 重新执行：把全部子任务重置为等待后从头启动，并允许覆盖已有输出。
    pub fn rerun(&mut self, task_id: &str) -> Result<(), String> {
        if self.runs.contains_key(task_id) {
            return Err("任务已在执行".into());
        }
        {
            let Some(task) = self.task_mut(task_id) else {
                return Err("任务不存在".into());
            };
            if task.commands.is_empty() {
                return Err("该任务没有可执行命令".into());
            }
            task.status = Status::Queued;
            task.elapsed = "—".into();
            task.speed = "—".into();
            for sub in &mut task.subtasks {
                sub.status = Status::Queued;
                sub.progress = 0.0;
                sub.duration.clear();
            }
        }
        self.emit_task_log(task_id, None, LogLevel::Info, "重新执行：已重置全部子任务");
        self.persist(task_id);
        self.start_with(task_id, true)
    }

    /// 启动（或继续）一个任务；`force_overwrite` 时忽略命令里的 `-y`，一律允许覆盖已有输出。
    fn start_with(&mut self, task_id: &str, force_overwrite: bool) -> Result<(), String> {
        if self.runs.contains_key(task_id) {
            return Err("任务已在执行".into());
        }
        let Some(index) = self.tasks.iter().position(|task| task.id == task_id) else {
            return Err("任务不存在".into());
        };
        // 队列回报的索引从零开始；继续执行时要映射回任务快照的索引。
        let (resume_from, jobs) = {
            let task = &self.tasks[index];
            if task.commands.is_empty() {
                return Err("该任务没有可执行命令".into());
            }
            let resume_from = task
                .subtasks
                .iter()
                .position(|sub| sub.status != Status::Done)
                .unwrap_or(0);
            let jobs: Vec<_> = task
                .commands
                .iter()
                .enumerate()
                .skip(resume_from)
                .map(|(item, argv)| {
                    let overwrite = force_overwrite
                        || argv
                            .iter()
                            .take_while(|arg| arg.as_str() != "-i")
                            .any(|arg| arg == "-y");
                    otter_core::queue::job_for_task_item(task, item, overwrite)
                })
                .collect::<Result<_, _>>()?;
            (resume_from, jobs)
        };
        if jobs.is_empty() {
            return Err("没有需要执行的命令".into());
        }
        let mut started = self.tasks[index].clone();
        started.start();
        self.tasks[index] = started;
        self.emit_task_log(
            task_id,
            None,
            LogLevel::Info,
            format!("已启动 ffmpeg（{} 条命令）", jobs.len()),
        );
        let snapshot = self.tasks[index].clone();
        self.store
            .save_task(&snapshot)
            .map_err(|error| format!("保存执行状态失败：{error}"))?;
        let runtime = super::runtime_handle();
        let handle = queue::spawn_jobs(&runtime, task_id.to_string(), jobs, self.events_tx.clone());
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

fn running_attempt(task: &mut Task, item: usize) -> Option<&mut Attempt> {
    task.attempts
        .get_mut(item)?
        .last_mut()
        .filter(|attempt| attempt.status == Status::Running)
}

fn finish_attempt(attempt: &mut Attempt, status: Status, started: Option<Instant>) {
    attempt.status = status;
    attempt.duration =
        started.map_or_else(|| "—".into(), |started| format_elapsed(started.elapsed()));
}
