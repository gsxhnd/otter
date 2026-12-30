//! 基于 tracing 的任务日志：事件经自定义 layer 回传给界面并随任务落盘。
//!
//! 任务日志通过 `task_log` 发出 tracing 事件（target 为 `otter::task`），
//! 自定义 layer 解析字段后广播给已订阅的界面；终端诊断日志使用同一个
//! tracing subscriber，默认过滤掉任务日志 target，避免重复输出。

use std::fmt;
use std::sync::{Mutex, Once, OnceLock, mpsc};

use tracing::field::{Field, Visit};
use tracing::{Event, Subscriber};
use tracing_subscriber::layer::{Context, Layer, SubscriberExt};
use tracing_subscriber::{EnvFilter, Registry, fmt as tracing_fmt};

use crate::model::{LogLevel, LogLine, Task, now_string};

const TASK_LOG_TARGET: &str = "otter::task";

/// 任务日志归属：主任务日志或某个子任务的最近一次尝试。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskLogScope {
    Task,
    Attempt(usize),
}

/// 一条从 tracing 事件回传的任务日志。
#[derive(Clone, Debug, PartialEq)]
pub struct TaskLogEvent {
    pub task_id: String,
    pub scope: TaskLogScope,
    pub line: LogLine,
}

impl TaskLogEvent {
    /// 把日志写入任务快照；尝试日志写到该子任务最近一次尝试。
    pub fn apply(self, task: &mut Task) {
        match self.scope {
            TaskLogScope::Task => task.push_line(self.line),
            TaskLogScope::Attempt(index) => {
                if let Some(attempt) = task
                    .attempts
                    .get_mut(index)
                    .and_then(|attempts| attempts.last_mut())
                {
                    attempt.push_line(self.line);
                } else {
                    task.push_line(self.line);
                }
            }
        }
    }
}

fn listeners() -> &'static Mutex<Vec<mpsc::Sender<TaskLogEvent>>> {
    static LISTENERS: OnceLock<Mutex<Vec<mpsc::Sender<TaskLogEvent>>>> = OnceLock::new();
    LISTENERS.get_or_init(|| Mutex::new(Vec::new()))
}

/// 安装全局 tracing subscriber（只执行一次）。终端日志输出到 stderr，级别由 RUST_LOG 控制。
pub fn init() {
    static INIT: Once = Once::new();
    INIT.call_once(|| {
        let filter = EnvFilter::try_from_default_env()
            .unwrap_or_else(|_| EnvFilter::new(format!("info,{TASK_LOG_TARGET}=off")));
        let fmt_layer = tracing_fmt::layer()
            .with_writer(std::io::stderr)
            .with_target(false)
            .with_filter(filter);
        let subscriber = Registry::default().with(fmt_layer).with(TaskLogLayer);
        let _ = tracing::subscriber::set_global_default(subscriber);
    });
}

/// 订阅任务日志事件；接收端断开后会在下一次广播时自动清理。
pub fn subscribe() -> mpsc::Receiver<TaskLogEvent> {
    init();
    let (sender, receiver) = mpsc::channel();
    if let Ok(mut list) = listeners().lock() {
        list.push(sender);
    }
    receiver
}

/// 发出任务日志 tracing 事件。`attempt` 为 `Some(index)` 时同时归属对应子任务的尝试。
pub fn task_log(task_id: &str, attempt: Option<usize>, level: LogLevel, text: impl AsRef<str>) {
    let scope = attempt.map_or(-1, |index| index as i64);
    tracing::info!(
        target: TASK_LOG_TARGET,
        task_id = task_id,
        scope = scope,
        kind = level.key(),
        text = text.as_ref(),
    );
}

fn broadcast(event: TaskLogEvent) {
    if let Ok(mut list) = listeners().lock() {
        list.retain(|sender| sender.send(event.clone()).is_ok());
    }
}

struct TaskLogLayer;

impl<S: Subscriber> Layer<S> for TaskLogLayer {
    fn on_event(&self, event: &Event<'_>, _ctx: Context<'_, S>) {
        if event.metadata().target() != TASK_LOG_TARGET {
            return;
        }
        let mut visitor = TaskLogVisitor::default();
        event.record(&mut visitor);
        let Some(task_id) = visitor.task_id else {
            return;
        };
        let Some(text) = visitor.text else {
            return;
        };
        let scope = match visitor.scope {
            Some(index) if index >= 0 => TaskLogScope::Attempt(index as usize),
            _ => TaskLogScope::Task,
        };
        let level = LogLevel::from_key(visitor.kind.as_deref().unwrap_or("info"));
        let line = LogLine {
            time: now_string(),
            level,
            text,
        };
        broadcast(TaskLogEvent {
            task_id,
            scope,
            line,
        });
    }
}

#[derive(Default)]
struct TaskLogVisitor {
    task_id: Option<String>,
    scope: Option<i64>,
    kind: Option<String>,
    text: Option<String>,
}

impl Visit for TaskLogVisitor {
    fn record_str(&mut self, field: &Field, value: &str) {
        match field.name() {
            "task_id" => self.task_id = Some(value.to_owned()),
            "kind" => self.kind = Some(value.to_owned()),
            "text" => self.text = Some(value.to_owned()),
            _ => {}
        }
    }

    fn record_i64(&mut self, field: &Field, value: i64) {
        if field.name() == "scope" {
            self.scope = Some(value);
        }
    }

    fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
        if field.name() == "text" && self.text.is_none() {
            self.text = Some(format!("{value:?}"));
        }
    }
}
