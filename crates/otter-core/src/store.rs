use std::collections::{BTreeMap, HashSet};
use std::ffi::OsString;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::model::Task;
use otter_ffmpeg::Preset;

const META_FILE: &str = "meta.json";
const PRESETS_FILE: &str = "presets.json";
const TASKS_DIR: &str = "tasks";
const TASK_INDEX_FILE: &str = "index.json";
const APP_DIR_NAME: &str = "dev.newma.otter";

/// 默认数据目录：优先 `OTTER_DATA_DIR`（空值视为未设置），否则用户目录下的
/// `.config/dev.newma.otter`（多平台统一）。
/// 数据库、shell 配置等程序产出文件都放这里。
pub fn default_data_dir() -> PathBuf {
    if let Some(dir) = non_empty_env("OTTER_DATA_DIR") {
        return PathBuf::from(dir);
    }
    home_config_dir()
}

fn home_config_dir() -> PathBuf {
    home::home_dir()
        .map(|home| home.join(".config").join(APP_DIR_NAME))
        .unwrap_or_else(|| PathBuf::from("./.config").join(APP_DIR_NAME))
}

/// 读取环境变量；空值视为未设置，避免把空路径当成当前目录。
fn non_empty_env(key: &str) -> Option<OsString> {
    std::env::var_os(key).filter(|value| !value.is_empty())
}

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("IO 错误: {0}")]
    Io(#[from] std::io::Error),
    #[error("无法创建数据目录 {}: {source}", path.display())]
    CreateDir {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("数据目录 {} 不可写: {source}", path.display())]
    NotWritable {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("JSON 编解码错误: {0}")]
    Json(#[from] serde_json::Error),
}

mod legacy;

pub use legacy::load_legacy_presets;

/// 基于 JSON 文件的本地存储。
///
/// 数据目录结构：
/// - `meta.json`：键值元数据；
/// - `presets.json`：预设列表；
/// - `tasks/<id>.json`：每个任务一个文件，`tasks/index.json` 记录任务顺序。
///
/// 所有写入先写同目录临时文件再原子替换，避免中途失败留下半截文件。
pub struct Store {
    dir: PathBuf,
    warnings: Mutex<Vec<String>>,
}

impl Store {
    /// 打开指定数据目录（不存在时自动创建），并确认目录真的可写。
    pub fn open_dir(dir: impl AsRef<Path>) -> Result<Self, StoreError> {
        let dir = dir.as_ref().to_path_buf();
        for path in [dir.clone(), dir.join(TASKS_DIR)] {
            std::fs::create_dir_all(&path)
                .map_err(|source| StoreError::CreateDir { path, source })?;
        }
        // 目录已存在时 `create_dir_all` 不会报错，这里实际写一次，
        // 否则要到保存任务时才会发现目录不可写。
        ensure_writable(&dir.join(TASKS_DIR))?;
        Ok(Self {
            dir,
            warnings: Mutex::new(Vec::new()),
        })
    }

    /// 数据目录路径。
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// 保留接口：JSON 存储没有需要显式释放的句柄。
    pub fn close(&self) -> Result<(), StoreError> {
        Ok(())
    }

    /// 打开和读取时记录的问题（损坏记录、旧预设导入失败等），同一提示只记录一次。
    pub fn warnings(&self) -> Vec<String> {
        self.warnings
            .lock()
            .map(|guard| guard.clone())
            .unwrap_or_default()
    }

    fn add_warning(&self, message: impl Into<String>) {
        let message = message.into();
        if let Ok(mut guard) = self.warnings.lock()
            && !guard.contains(&message)
        {
            tracing::warn!("{message}");
            guard.push(message);
        }
    }

    fn read_json_or_default<T: DeserializeOwned + Default>(
        &self,
        path: &Path,
        label: &str,
    ) -> Result<T, StoreError> {
        match std::fs::read_to_string(path) {
            Ok(text) => match serde_json::from_str::<T>(&text) {
                Ok(value) => Ok(value),
                Err(error) => {
                    self.add_warning(format!("{label}损坏，已忽略: {error}"));
                    Ok(T::default())
                }
            },
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(T::default()),
            Err(error) => Err(error.into()),
        }
    }

    pub fn save_task(&self, task_data: &Task) -> Result<(), StoreError> {
        let tasks_dir = self.dir.join(TASKS_DIR);
        write_json_atomic(&tasks_dir.join(task_file_name(&task_data.id)), task_data)?;
        let mut index = self.read_task_index()?;
        if !index.iter().any(|id| id == &task_data.id) {
            index.push(task_data.id.clone());
            write_json_atomic(&tasks_dir.join(TASK_INDEX_FILE), &index)?;
        }
        Ok(())
    }

    pub fn list_tasks(&self) -> Result<Vec<Task>, StoreError> {
        let tasks_dir = self.dir.join(TASKS_DIR);
        let mut found: BTreeMap<String, Task> = BTreeMap::new();
        let mut paths: Vec<PathBuf> = std::fs::read_dir(&tasks_dir)?
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| is_task_file(path))
            .collect();
        paths.sort();
        for path in paths {
            match std::fs::read_to_string(&path) {
                Ok(text) => match serde_json::from_str::<Task>(&text) {
                    Ok(task) => {
                        found.insert(task.id.clone(), task);
                    }
                    Err(error) => {
                        self.add_warning(format!("损坏任务记录 {}: {error}", path.display()));
                    }
                },
                Err(error) => {
                    self.add_warning(format!("无法读取任务记录 {}: {error}", path.display()));
                }
            }
        }
        let index = self.read_task_index()?;
        let mut ordered = Vec::with_capacity(found.len());
        let mut seen = HashSet::new();
        for id in index.iter().chain(found.keys()) {
            if found.contains_key(id) && seen.insert(id.clone()) {
                ordered.push(id.clone());
            }
        }
        if ordered != index {
            // 索引缺失或包含已删除的任务时顺手修复；失败不影响本次读取。
            let _ = write_json_atomic(&tasks_dir.join(TASK_INDEX_FILE), &ordered);
        }
        Ok(ordered
            .into_iter()
            .filter_map(|id| found.remove(&id))
            .collect())
    }

    pub fn delete_task(&self, id: &str) -> Result<(), StoreError> {
        let tasks_dir = self.dir.join(TASKS_DIR);
        match std::fs::remove_file(tasks_dir.join(task_file_name(id))) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
        let mut index = self.read_task_index()?;
        if index.iter().any(|item| item == id) {
            index.retain(|item| item != id);
            write_json_atomic(&tasks_dir.join(TASK_INDEX_FILE), &index)?;
        }
        Ok(())
    }

    fn read_task_index(&self) -> Result<Vec<String>, StoreError> {
        self.read_json_or_default(&self.dir.join(TASKS_DIR).join(TASK_INDEX_FILE), "任务索引")
    }

    pub fn save_presets(&self, presets: &[Preset]) -> Result<(), StoreError> {
        write_json_atomic(&self.dir.join(PRESETS_FILE), &presets)?;
        self.set_meta("presetsSaved", "1")
    }

    pub fn load_presets(&self) -> Result<Vec<Preset>, StoreError> {
        self.read_json_or_default(&self.dir.join(PRESETS_FILE), "预设文件")
    }

    /// 首次启动时的预设准备：
    /// - 已经有预设记录（包括用户主动清空）：保持原样；
    /// - 否则尝试导入 presets/advance_presets.json；
    /// - 旧文件不存在或为空：写入内置预设；
    /// - 旧文件损坏：记录警告并改用内置预设。
    pub fn initialize_presets(&self, data_dir: &Path) -> Result<Vec<Preset>, StoreError> {
        let imported = self.get_meta("presetsImported")?.is_some();
        if self.get_meta("presetsSaved")?.is_some() {
            let list = self.load_presets()?;
            if !imported {
                self.set_meta("presetsImported", "1")?;
            }
            return Ok(list);
        }
        let mut list = Vec::new();
        if !imported {
            let path = data_dir.join("presets").join("advance_presets.json");
            match load_legacy_presets(&path) {
                Ok(legacy) => list = legacy,
                Err(error) => {
                    self.add_warning(format!("旧预设文件无法导入，已改用内置预设: {error}"))
                }
            }
        }
        if list.is_empty() {
            list = crate::presets::builtin_presets();
        }
        self.save_presets(&list)?;
        self.set_meta("presetsImported", "1")?;
        Ok(list)
    }

    pub fn set_meta(&self, key: &str, value: &str) -> Result<(), StoreError> {
        let mut meta: BTreeMap<String, String> =
            self.read_json_or_default(&self.dir.join(META_FILE), "元数据文件")?;
        meta.insert(key.to_owned(), value.to_owned());
        write_json_atomic(&self.dir.join(META_FILE), &meta)
    }

    pub fn get_meta(&self, key: &str) -> Result<Option<String>, StoreError> {
        let meta: BTreeMap<String, String> =
            self.read_json_or_default(&self.dir.join(META_FILE), "元数据文件")?;
        Ok(meta.get(key).cloned())
    }
}

static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);

/// 确认目录真的可写：新建再删除一个探测文件。
fn ensure_writable(dir: &Path) -> Result<(), StoreError> {
    let probe = dir.join(format!(
        ".write-probe-{}-{}",
        std::process::id(),
        NEXT_TEMP.fetch_add(1, Ordering::Relaxed)
    ));
    let result = std::fs::File::create(&probe).map(drop);
    let _ = std::fs::remove_file(&probe);
    result.map_err(|source| StoreError::NotWritable {
        path: dir.to_path_buf(),
        source,
    })
}

fn write_json_atomic<T: Serialize>(path: &Path, value: &T) -> Result<(), StoreError> {
    let bytes = serde_json::to_vec_pretty(value)?;
    write_bytes_atomic(path, &bytes)
}

fn write_bytes_atomic(path: &Path, bytes: &[u8]) -> Result<(), StoreError> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(parent).map_err(|source| StoreError::CreateDir {
        path: parent.to_path_buf(),
        source,
    })?;
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let temp = parent.join(format!(
        ".{name}.tmp-{}-{}",
        std::process::id(),
        NEXT_TEMP.fetch_add(1, Ordering::Relaxed)
    ));
    let result = (|| -> std::io::Result<()> {
        let mut file = std::fs::File::create(&temp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&temp, path)
    })();
    if let Err(error) = result {
        let _ = std::fs::remove_file(&temp);
        return Err(error.into());
    }
    Ok(())
}

/// 任务 id 只允许字母、数字、`-`、`_` 直接作为文件名，其余字节按 `%XX` 转义。
fn task_file_name(id: &str) -> String {
    let mut name = String::new();
    for byte in id.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_') {
            name.push(byte as char);
        } else {
            name.push_str(&format!("%{byte:02X}"));
        }
    }
    if name.is_empty() {
        name.push_str("%00");
    }
    format!("{name}.json")
}

fn is_task_file(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    !name.starts_with('.')
        && name != TASK_INDEX_FILE
        && path.extension().is_some_and(|ext| ext == "json")
        && path.is_file()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Attempt, LogLevel, LogLine, Status, Subtask};
    use crate::test_support::temp_dir;

    fn sample_task(id: &str) -> Task {
        let mut task = Task::new(id, "测试任务", "测试队列");
        task.status = Status::Queued;
        task.output = "result/test.mp4".into();
        task.source = "/videos/test.mp4".into();
        task.subtasks = vec![Subtask {
            name: "test.mp4".into(),
            status: Status::Queued,
            progress: 0.0,
            duration: "—".into(),
        }];
        task.command = vec!["ffmpeg".into(), "-i".into(), "/videos/test.mp4".into()];
        task.commands = vec![task.command.clone()];
        task.outputs = vec!["result/test.mp4".into()];
        task.logs = vec![LogLine {
            time: "12:00:00".into(),
            level: LogLevel::Info,
            text: "已加入队列".into(),
        }];
        task
    }

    #[test]
    fn tasks_round_trip_and_persist_across_reopen() {
        let dir = temp_dir("tasks");
        {
            let store = Store::open_dir(&dir).unwrap();
            store.save_task(&sample_task("task-1")).unwrap();
            store.save_task(&sample_task("task-2")).unwrap();
            let tasks = store.list_tasks().unwrap();
            assert_eq!(tasks.len(), 2);
            assert_eq!(tasks[0].id, "task-1");
            store.delete_task("task-1").unwrap();
            assert_eq!(store.list_tasks().unwrap().len(), 1);
            store.close().unwrap();
        }
        {
            let store = Store::open_dir(&dir).unwrap();
            let tasks = store.list_tasks().unwrap();
            assert_eq!(tasks.len(), 1);
            assert_eq!(tasks[0].id, "task-2");
            assert_eq!(tasks[0], sample_task("task-2"));
            assert!(dir.join("tasks").join("task-2.json").is_file());
            assert!(!dir.join("tasks").join("task-1.json").exists());
        }
    }

    #[test]
    fn updating_a_task_keeps_its_position() {
        let dir = temp_dir("order");
        let store = Store::open_dir(&dir).unwrap();
        store.save_task(&sample_task("task-1")).unwrap();
        store.save_task(&sample_task("task-2")).unwrap();
        let mut first = sample_task("task-1");
        first.title = "改过的标题".into();
        store.save_task(&first).unwrap();
        let tasks = store.list_tasks().unwrap();
        assert_eq!(
            tasks
                .iter()
                .map(|task| task.id.as_str())
                .collect::<Vec<_>>(),
            ["task-1", "task-2"]
        );
        assert_eq!(tasks[0].title, "改过的标题");
        let index = std::fs::read_to_string(dir.join("tasks").join(TASK_INDEX_FILE)).unwrap();
        assert_eq!(
            index.matches("task-").count(),
            2,
            "索引不应重复记录同一任务"
        );
    }

    #[test]
    fn subtasks_attempts_and_logs_round_trip() {
        let dir = temp_dir("children");
        let store = Store::open_dir(&dir).unwrap();
        let mut task = sample_task("task-children");
        task.subtasks.push(Subtask {
            name: "second.mkv".into(),
            status: Status::Failed,
            progress: 0.42,
            duration: "00:12".into(),
        });
        task.commands
            .push(vec!["ffmpeg".into(), "second.mkv".into()]);
        task.outputs.push("result/second.mkv".into());
        task.attempts = vec![
            vec![Attempt {
                status: Status::Failed,
                duration: "00:03".into(),
                logs: vec![LogLine {
                    time: "12:00:01".into(),
                    level: LogLevel::Error,
                    text: "ffmpeg 退出码 1".into(),
                }],
            }],
            Vec::new(),
        ];
        task.task_form = Some(serde_json::json!({"gui": {"convert": true}}));
        store.save_task(&task).unwrap();

        let loaded = store.list_tasks().unwrap();
        assert_eq!(loaded, [task.clone()]);
        assert_eq!(loaded[0].attempts[0][0].logs[0].text, "ffmpeg 退出码 1");

        store.delete_task("task-children").unwrap();
        let leftovers: Vec<_> = std::fs::read_dir(dir.join("tasks"))
            .unwrap()
            .filter_map(Result::ok)
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name != TASK_INDEX_FILE)
            .collect();
        assert!(
            leftovers.is_empty(),
            "删除任务应移除任务文件: {leftovers:?}"
        );
        store.close().unwrap();
    }

    #[test]
    fn large_task_round_trips_in_order() {
        let store = Store::open_dir(temp_dir("batch-save")).unwrap();
        let mut task = sample_task("many");
        for i in 1..230 {
            let name = format!("电影 '{i}'.mkv");
            task.subtasks.push(Subtask {
                name: name.clone(),
                ..task.subtasks[0].clone()
            });
            task.commands.push(vec!["ffmpeg".into(), "-i".into(), name]);
            task.outputs.push(format!("result/{i}.mkv"));
        }
        for i in 1..500 {
            task.logs
                .push(LogLine::new(LogLevel::Info, format!("进度 {i}：'?,()'")));
        }
        task.attempts = vec![
            Vec::new(),
            vec![Attempt {
                status: Status::Failed,
                duration: "00:03".into(),
                logs: task.logs.clone(),
            }],
        ];
        store.save_task(&task).unwrap();
        assert_eq!(store.list_tasks().unwrap(), [task]);
    }

    #[test]
    fn failed_save_cleans_temp_file() {
        let dir = temp_dir("save-fail");
        let store = Store::open_dir(&dir).unwrap();
        // 目标路径被目录占用，原子替换会失败。
        std::fs::create_dir_all(dir.join("tasks").join("blocked.json")).unwrap();
        assert!(store.save_task(&sample_task("blocked")).is_err());
        let leftovers: Vec<_> = std::fs::read_dir(dir.join("tasks"))
            .unwrap()
            .filter_map(Result::ok)
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.contains(".tmp"))
            .collect();
        assert!(
            leftovers.is_empty(),
            "写入失败应清理临时文件: {leftovers:?}"
        );
    }

    #[test]
    fn unusual_task_ids_use_safe_file_names() {
        let dir = temp_dir("task-id");
        let store = Store::open_dir(&dir).unwrap();
        let task = sample_task("../evil/id");
        store.save_task(&task).unwrap();
        let path = dir.join("tasks").join(task_file_name(&task.id));
        assert!(path.is_file());
        let loaded = store.list_tasks().unwrap();
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0], task);
        store.delete_task(&task.id).unwrap();
        assert!(!path.exists());
        assert!(store.list_tasks().unwrap().is_empty());
    }

    #[test]
    fn presets_and_meta_round_trip() {
        let dir = temp_dir("presets");
        let store = Store::open_dir(&dir).unwrap();
        let presets = crate::presets::builtin_presets();
        store.save_presets(&presets).unwrap();
        let loaded = store.load_presets().unwrap();
        assert_eq!(loaded, presets, "预设顺序与内容都应保持一致");
        assert_eq!(loaded[0].name, "H.264 · 1080p 通用");

        store.set_meta("workspaceDir", "/videos").unwrap();
        assert_eq!(
            store.get_meta("workspaceDir").unwrap().as_deref(),
            Some("/videos")
        );
        assert_eq!(store.get_meta("missing").unwrap(), None);
        store.close().unwrap();
    }

    #[test]
    fn empty_database_returns_empty_lists() {
        let dir = temp_dir("empty");
        let store = Store::open_dir(&dir).unwrap();
        assert!(store.list_tasks().unwrap().is_empty());
        assert!(store.load_presets().unwrap().is_empty());
        store.close().unwrap();
    }

    #[test]
    fn existing_sqlite_database_is_ignored() {
        let dir = temp_dir("ignore-db");
        std::fs::write(dir.join("otter.db"), b"SQLite format 3\0").unwrap();
        let store = Store::open_dir(&dir).unwrap();
        assert!(store.list_tasks().unwrap().is_empty());
        assert!(store.load_presets().unwrap().is_empty());
    }

    #[test]
    fn open_dir_checks_writability_and_leaves_no_probe() {
        let dir = temp_dir("probe");
        let store = Store::open_dir(&dir).unwrap();
        assert_eq!(store.dir(), dir);
        let leftovers: Vec<_> = std::fs::read_dir(dir.join(TASKS_DIR))
            .unwrap()
            .filter_map(Result::ok)
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        assert!(
            leftovers.is_empty(),
            "可写性探测不应留下文件: {leftovers:?}"
        );
    }

    #[test]
    fn open_dir_rejects_a_path_blocked_by_a_file() {
        let root = temp_dir("blocked");
        let blocked = root.join("data");
        std::fs::write(&blocked, b"not a dir").unwrap();
        let Err(error) = Store::open_dir(&blocked) else {
            panic!("被文件占用的路径不应打开成功");
        };
        assert!(matches!(error, StoreError::CreateDir { .. }), "{error}");
    }

    #[test]
    fn default_data_dir_is_dot_config_dev_newma_otter_under_home() {
        let dir = home_config_dir();
        assert!(
            dir.ends_with(Path::new(".config/dev.newma.otter")),
            "默认数据目录应为用户目录下的 .config/dev.newma.otter: {}",
            dir.display()
        );
        if let Some(home) = home::home_dir() {
            assert_eq!(dir, home.join(".config").join("dev.newma.otter"));
        }
    }

    #[test]
    fn legacy_presets_are_imported_once_and_support_old_formats() {
        let dir = temp_dir("legacy");
        std::fs::create_dir_all(dir.join("presets")).unwrap();
        std::fs::write(
            dir.join("presets").join("advance_presets.json"),
            r#"[{"name":"旧 H.264","args":"-c:v libx264 -preset fast -crf 23 -c:a copy"}, "-c copy"]"#,
        )
        .unwrap();
        {
            let store = Store::open_dir(&dir).unwrap();
            let list = store.initialize_presets(&dir).unwrap();
            assert_eq!(list.len(), 2);
            assert_eq!(list[0].name, "旧 H.264");
            assert_eq!(list[0].codec, "libx264");
            assert_eq!(list[0].speed, "fast");
            assert_eq!(list[0].crf, 23.0);
            assert_eq!(list[1].codec, "copy");
            assert_eq!(
                store.get_meta("presetsImported").unwrap().as_deref(),
                Some("1")
            );
            store.close().unwrap();
        }
        {
            let store = Store::open_dir(&dir).unwrap();
            // 修改列表后再次初始化，不应被旧文件覆盖
            store
                .save_presets(&[Preset::new("custom", "自定义")])
                .unwrap();
            let list = store.initialize_presets(&dir).unwrap();
            assert_eq!(list.len(), 1);
            assert_eq!(list[0].name, "自定义");
            store.close().unwrap();
        }
    }

    #[test]
    fn clearing_presets_does_not_reimport_builtins() {
        let dir = temp_dir("presets-cleared");
        let store = Store::open_dir(&dir).unwrap();
        store.initialize_presets(&dir).unwrap();
        store.save_presets(&[]).unwrap();
        assert!(store.initialize_presets(&dir).unwrap().is_empty());
        store.close().unwrap();
    }

    #[test]
    fn corrupt_legacy_presets_warn_and_fall_back_to_builtins() {
        let dir = temp_dir("legacy-bad");
        std::fs::create_dir_all(dir.join("presets")).unwrap();
        std::fs::write(
            dir.join("presets").join("advance_presets.json"),
            "{not json",
        )
        .unwrap();
        let store = Store::open_dir(&dir).unwrap();
        let list = store.initialize_presets(&dir).unwrap();
        assert!(list.iter().any(|preset| preset.builtin));
        assert!(
            store
                .warnings()
                .iter()
                .any(|w| w.contains("旧预设文件无法导入"))
        );
        store.close().unwrap();
    }

    #[test]
    fn corrupt_task_files_warn_once_without_dropping_other_tasks() {
        let dir = temp_dir("corrupt");
        let store = Store::open_dir(&dir).unwrap();
        store.save_task(&sample_task("good")).unwrap();
        std::fs::write(dir.join("tasks").join("broken.json"), "{broken").unwrap();
        std::fs::write(
            dir.join("tasks").join("partial.json"),
            r#"{"id":"partial"}"#,
        )
        .unwrap();
        let first = store.list_tasks().unwrap();
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].id, "good");
        let warning_count = store.warnings().len();
        assert!(warning_count >= 2, "每个损坏文件应记录一条警告");
        let _ = store.list_tasks().unwrap();
        let _ = store.list_tasks().unwrap();
        assert_eq!(
            store.warnings().len(),
            warning_count,
            "warnings must be deduplicated"
        );
        store.close().unwrap();
    }
}
