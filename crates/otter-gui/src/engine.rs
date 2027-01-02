//! GUI 与 otter-core 之间的桥接层。
//!
//! 这里持有真实状态：本地 JSON 存储、任务与预设、工作区扫描与探测缓存、
//! 以及正在运行的 ffmpeg 队列。界面层只读这里的数据，并把用户操作转成对这里的调用。

mod execution;
pub(crate) mod notify;
mod preview;
mod source;
mod task;
mod workspace;

pub(crate) use source::{SourcePreview, expand_home, extract_dir, home_dir};

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{OnceLock, mpsc};

use execution::ActiveRun;
use otter_core::logging::{self, TaskLogEvent};
use otter_core::model::Task;
use otter_core::presets::builtin_presets;
use otter_core::store::Store;
use otter_ffmpeg::Preset;
use otter_ffmpeg::media::{DirListing, MediaInfo, VideoEncoders};
use otter_ffmpeg::queue::QueueEvent;

/// 共享的后台 tokio runtime：队列执行、探测、预览与扫描都在这里运行。
fn runtime() -> &'static tokio::runtime::Runtime {
    static RUNTIME: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    RUNTIME.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .thread_name("otter-worker")
            .build()
            .expect("无法创建后台 tokio runtime")
    })
}

pub(super) fn runtime_handle() -> tokio::runtime::Handle {
    runtime().handle().clone()
}

/// 一次探测请求的结果。
pub struct ProbeResult {
    pub path: PathBuf,
    pub info: Result<MediaInfo, String>,
    generation: u64,
}

pub struct Engine {
    pub store: Store,
    pub tasks: Vec<Task>,
    pub presets: Vec<Preset>,
    pub encoders: Option<VideoEncoders>,
    encoder_rx: Option<tokio::sync::oneshot::Receiver<VideoEncoders>>,
    pub workspace_dir: PathBuf,
    /// 已加载目录里的视频文件（随目录展开逐步增加）。
    pub files: Vec<PathBuf>,
    /// 已加载的目录内容；目录只在展开时读取一层，不做递归扫描。
    pub workspace_dirs: HashMap<PathBuf, DirListing>,
    /// 已经探测过的文件。命中缓存时界面直接读，不再起 ffprobe。
    pub probes: HashMap<PathBuf, MediaInfo>,
    pub probe_errors: HashMap<PathBuf, String>,
    /// 正在探测中的文件，避免重复起进程。
    probing: Vec<PathBuf>,
    probe_generation: u64,
    frame_preview: preview::FramePreview,
    runs: HashMap<String, ActiveRun>,
    /// 交给后台队列的事件发送端；事件经转发线程回到 `events_rx` 并唤醒界面。
    worker_tx: mpsc::Sender<QueueEvent>,
    events_rx: mpsc::Receiver<QueueEvent>,
    probe_tx: mpsc::Sender<ProbeResult>,
    probe_rx: mpsc::Receiver<ProbeResult>,
    log_rx: mpsc::Receiver<TaskLogEvent>,
    /// 最近一次操作的结果说明，界面在状态区展示。
    pub status: String,
}

impl Engine {
    pub fn new(store: Store) -> Self {
        let (worker_tx, worker_rx) = mpsc::channel();
        let (events_tx, events_rx) = mpsc::channel();
        // 队列事件由后台 tokio 任务发出；转发线程按顺序搬回界面通道并唤醒界面，
        // 这样 otter-ffmpeg 不需要知道界面的存在，界面也不需要定时轮询。
        std::thread::Builder::new()
            .name("otter-events".into())
            .spawn(move || {
                while let Ok(event) = worker_rx.recv() {
                    if events_tx.send(event).is_err() {
                        break;
                    }
                    notify::wake();
                }
            })
            .expect("无法创建队列事件转发线程");
        let (probe_tx, probe_rx) = mpsc::channel();
        let log_rx = logging::subscribe();
        let mut engine = Self {
            store,
            tasks: Vec::new(),
            presets: Vec::new(),
            encoders: None,
            encoder_rx: None,
            workspace_dir: PathBuf::from("."),
            files: Vec::new(),
            workspace_dirs: HashMap::new(),
            probes: HashMap::new(),
            probe_errors: HashMap::new(),
            probing: Vec::new(),
            probe_generation: 0,
            frame_preview: preview::FramePreview::default(),
            runs: HashMap::new(),
            worker_tx,
            events_rx,
            probe_tx,
            probe_rx,
            log_rx,
            status: String::new(),
        };
        engine.reload();
        engine
    }

    pub fn reload(&mut self) {
        match self.store.list_tasks() {
            Ok(mut tasks) => {
                // 沿用运行中的任务及其未落盘的进度和日志，顺序以存储中的索引为准。
                let mut active: HashMap<_, _> = self
                    .tasks
                    .drain(..)
                    .filter(|task| self.runs.contains_key(&task.id))
                    .map(|task| (task.id.clone(), task))
                    .collect();
                for task in &mut tasks {
                    if let Some(running) = active.remove(&task.id) {
                        *task = running;
                    } else {
                        task.restore();
                    }
                }
                self.tasks = tasks;
            }
            Err(error) => self.status = format!("读取任务失败：{error}"),
        }
        let data_dir = self.store.dir().to_path_buf();
        self.presets = match self.store.initialize_presets(&data_dir) {
            Ok(list) => list,
            Err(error) => {
                self.status = format!("初始化预设失败: {error}");
                builtin_presets()
            }
        };
        if let Some(warning) = self.store.warnings().into_iter().next() {
            self.status = warning;
        }
        self.workspace_dir = self
            .store
            .get_meta("workspaceDir")
            .ok()
            .flatten()
            .map(PathBuf::from)
            .filter(|path| path.is_absolute() && path.is_dir())
            .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
        self.rescan_workspace();
    }

    pub fn detect_encoders(&mut self) {
        if self.encoder_rx.is_some() {
            return;
        }
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.encoder_rx = Some(rx);
        runtime_handle().spawn(async move {
            let encoders = VideoEncoders::detect().await;
            let _ = tx.send(encoders);
            notify::wake();
        });
    }

    fn drain_encoders(&mut self) {
        use tokio::sync::oneshot::error::TryRecvError;
        let Some(rx) = &mut self.encoder_rx else {
            return;
        };
        self.encoders = Some(match rx.try_recv() {
            Ok(encoders) => encoders,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Closed) => VideoEncoders::default(),
        });
        self.encoder_rx = None;
    }

    pub fn detecting_encoders(&self) -> bool {
        self.encoder_rx.is_some()
    }

    pub fn background_pending(&self) -> bool {
        self.detecting_encoders() || !self.probing.is_empty() || self.frame_preview.is_pending()
    }

    /// 执行事件已生效，保存失败时保留最新进度并记录错误。
    fn persist(&self, task_id: &str) {
        if let Some(task) = self.task(task_id)
            && let Err(error) = self.store.save_task(task)
        {
            tracing::warn!(task_id, %error, "保存任务进度失败");
        }
    }

    fn task_mut(&mut self, task_id: &str) -> Option<&mut Task> {
        self.tasks.iter_mut().find(|task| task.id == task_id)
    }

    pub fn task(&self, task_id: &str) -> Option<&Task> {
        self.tasks.iter().find(|task| task.id == task_id)
    }

    pub fn save_presets(&mut self) -> Result<(), String> {
        self.store
            .save_presets(&self.presets)
            .map_err(|error| format!("保存预设失败: {error}"))
    }
}

#[cfg(test)]
mod tests;
