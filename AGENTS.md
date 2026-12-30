# otter — Agent Notes

Rust workspace：ffmpeg 批处理工具，启动 CPUI 桌面 GUI。支持转码、添加字幕、内嵌字体、逐轨提取音频/字幕/视频/附件。没有保留 Go 代码。

## 常用命令

```bash
cargo fmt --all -- --check
cargo test --workspace
cargo build -p otter
cargo run                    # 启动 GUI
```

- CI 在 `.github/workflows/test.yml`：`cargo fmt --all -- --check` 和 `cargo test --workspace`。
- `otter-ffmpeg` 的队列测试会真实调用 `ffmpeg`，本机需要同时安装 `ffmpeg` 和同发行版的 `ffprobe`。
- GUI 用 CPUI 渲染截图验收（注意是 `cpui = "0.4.3"`，不是 GPUI）。
- 提交信息使用英文 conventional commits。

## Workspace 包

```text
crates/otter-ffmpeg/ lib：ffmpeg/ffprobe 封装，model / command / media / queue / output
crates/otter-core/   lib：业务核心，model / plan / presets / queue（任务适配）/ store
crates/otter-gui/    lib：CPUI 桌面 GUI，app/ 处理交互，engine/ 管理任务、执行与工作区，views/ 渲染
crates/otter/        唯一 bin：启动 GUI，支持 --version
```

依赖方向：`otter` → `otter-gui` → `otter-core` → `otter-ffmpeg`。ffmpeg 层不认识任务模型和数据库，只处理参数、探测、进程与输出文件。

默认成员是 `crates/otter`，`cargo run` 进入 GUI。

## ffmpeg 封装（otter-ffmpeg）

- **`model/`**：`Preset`、`PresetList`、`SubtitleGroup`、`VideoBatchOption`、`ExtractOption`，都可 serde。给持久化结构新增字段必须加 `#[serde(default)]` 保持旧记录可读；合法的非空 `Preset.command_args` 覆盖结构化编码选项，否则使用结构化字段。
- **`command/`**：生成 argv、校验输出路径。规划可用 ffprobe 获取流信息，但不执行 ffmpeg 或创建产物。
  - `build_command` / `build_batch_plan` / `plan_directory_batch` 生成主视频命令；主命令把所有输入排在编码选项之前，**新增字幕通过独立 `-map <input>:s?` 排在原字幕之前**，然后 `-map 0` 保留原视频全部流，元数据用 `-c:s/-c:t/-c:d copy` 与 `-disposition:s:<n>` 设置。
  - `build_track_job` 生成逐轨提取：`-map 0:<index> -c copy`；附件用输入侧 `-dump_attachment:<index> <output> -i <input> -f null -`。后缀留空时根据编码/容器表自动选择，填了不兼容后缀会在规划阶段报错。输出名形如 `<stem>.a<index>.<ext>`、`.s<index>.<ext>`、`.v<index>.<ext>`、`.t<index>.<ext>`。
  - `build_remove_tracks_job` 生成额外的去轨道视频：`-map 0 -map -0:<index>... -c copy`，原视频不动。
  - `finish_plan` 按规范化路径（含大小写不敏感比较）去重输出路径，`check_output`/`input_paths` 用真实路径和 `same_file` 识别输入输出重合、硬链接、符号链接。
  - `main_job`、`output_arg_index`、`BatchTarget::is_single_file`、`encode::preset_uses_crf` 对上层公开；`preset_args` 生成与执行参数一致的预览文本。
- **`media/`**：`scan_inputs_with` 扫描视频并排除输出目录；默认只扫第一层，递归时遍历子目录、跳过点目录与 `node_modules`/`target`、避免目录环，并且不把 `.d.ts` 声明文件当成 `.ts` 视频。`scan_dir` 只读取目录一层（直接子目录与直接子视频文件），供工作区懒加载使用。`probe` 调用 ffprobe，解析流类型、编码/profile、帧率、像素格式、位深、声道、采样率、语言、标题、默认/强制轨等；`StreamInfo`/`StreamKind` 可 serde。`scan_fonts` 识别 ttf/otf/ttc。
- **`queue/`**：基于 tokio 的异步执行层。`spawn_jobs(runtime, task_id, jobs, events)` 在传入的 runtime 上启动异步任务，用 `tokio::process` 顺序执行一个批次的 `QueueJob`，stdout/stderr 由并发异步任务读取，发送 `Started/CommandStarted/Progress/Log/CommandFinished/Finished/Failed/Cancelled` 事件；只在 ffmpeg 上注入 `-progress pipe:1 -nostats`。`RunHandle.stop()` 通过 watch 通道通知任务 kill 子进程，`join()`/`wait()` 阻塞等待完成通知。带输出时先创建同目录临时文件，ffmpeg 写临时文件（对 ffmpeg 参数使用临时文件专属 `-y`，正式文件仍由提交器保护），成功再提交，失败/取消清理临时文件；目标已存在且无授权时在启动前失败。`with_input_probe` 用 `tokio::task::spawn_blocking` 探测输入时长，避免阻塞异步线程。`QueueJob::for_snapshot(commands, outputs, index, overwrite)` 从命令快照构造执行并重新核对输出与输入，不依赖任务模型。
- **`output.rs`**：`OutputCommit` 创建独占临时文件（保留目标扩展名），提交前检查临时输出是非空普通文件；不覆盖时用 `renameat_with(RENAME_NOREPLACE)`（macOS/Linux，依赖 rustix）或 `MoveFileExW`（Windows），回退硬链接；覆盖模式原子替换。`authorize_overwrite` 只对下一次提交生效，即使提交失败也会消耗授权。

## 业务核心（otter-core）

- **`model/`**：`Task`、`Subtask`、`Attempt`、`LogLine`、`Status`（`Queued/Running/Paused/Done/Failed/Skipped/Cancelled`）。给持久化结构新增字段必须加 `#[serde(default)]` 保持旧记录可读；`Task.task_form` 保存 GUI 表单快照（JSON），`Task.attempts` 按子任务保存每次尝试状态/耗时/日志。
- **`plan/`**：`TaskPlan` 校验并组装任务快照（`finish_plan` 去重与输入输出冲突检查都在 ffmpeg 层），`VideoBatch` 逐个视频生成 `PlannedJob`；同目录字幕匹配位于 `plan/subtitle.rs`，精确名优先，其次唯一 `<视频名>.<标记>.<后缀>`，找不到或歧义时记录提示并跳过。
- **`presets.rs`**：内置预设 `builtin_presets`；参数文本用 `otter_ffmpeg::preset_args`。
- **`queue.rs`**：`job_for_task_item` 把 `Task` 快照适配成 `otter_ffmpeg::queue::QueueJob`。
- **`logging.rs`**：基于 tracing 的任务日志。`logging::init()` 安装全局 subscriber（终端诊断日志写 stderr，`EnvFilter` 读取 `RUST_LOG`，默认 `info,otter::task=off` 避免重复输出任务日志）；自定义 `TaskLogLayer` 解析 target 为 `otter::task` 的事件字段（`task_id`/`scope`/`kind`/`text`）并广播 `TaskLogEvent`；`logging::task_log(task_id, attempt, level, text)` 发出事件，`TaskLogEvent::apply` 写入 `Task.logs` 或对应子任务最近一次尝试的日志，随后随任务 JSON 落盘。任务日志统一走 tracing，不再直接调用 `push_log`。
- **`store.rs`**：基于 JSON 文件的本地存储，默认数据目录 `~/.config/dev.newma.otter/`（`OTTER_DATA_DIR` 覆盖目录）。目录结构：`meta.json`（键值元数据）、`presets.json`（预设列表）、`tasks/<id>.json`（每个任务一个文件）与 `tasks/index.json`（任务顺序）。`save_task` 写入任务文件并在索引缺失时追加 id，更新已有任务不改顺序；`list_tasks` 按索引顺序读取并自动修复索引，单个任务文件损坏时跳过并记录警告；`delete_task` 删除文件并更新索引。所有写入先写同目录临时文件（`.name.tmp-<pid>-<n>`）再原子 rename，失败清理临时文件；任务 id 中字母数字和 `-_` 以外的字节按 `%XX` 转义为文件名。`initialize_presets(data_dir)` 在没有预设记录（`presetsSaved` 标记）时导入一次 `presets/advance_presets.json`（`presetsImported` 标记），支持对象或字符串数组，损坏时改用内置预设并记录警告；`warnings()` 去重保存读取期间的问题。旧版本 `otter.db` 不读取、不迁移；`close()` 保留为空操作。

## GUI（otter-gui）

- CPUI 无边框桌面窗口，`crates/otter/src/main.rs` 默认调用 `otter_gui::run()`。页面包括任务队列、文件工作区（目录树、勾选、result/ 产物、预览信息；单文件右键菜单可创建任务/提取任务/删除文件）、转码预设、设置；工作区目录按展开懒加载，只读取展开目录的一层内容，不递归扫描整个工作区；设置持久化到 `~/.config/dev.newma.otter/shell.conf`（`OTTER_SHELL_CONFIG` 覆盖）。侧边栏顺序：文件工作区、任务队列、转码预设。后台队列、探测、帧预览与源扫描由 `engine.rs` 的共享 tokio runtime（`spawn_blocking` / `tokio::process`）执行，UI 线程继续同步 `drain()` 事件与任务日志。
- `model.rs`/`components.rs`/`views/queue/` 必须覆盖 `Status::Skipped`/`Cancelled`；预设摘要使用 `otter-ffmpeg` 的 `preset_args`；预设编辑页允许清除 `Preset.command_args` 回到结构化设置。
- 任务列表行有自定义右键菜单：修改任务（用 `Task.task_form` 里的 `{"gui": …}` 快照重新打开新建/提取表单，保存后沿用原 id 重新规划并重置进度，不自动开始）、重命名任务、重新执行任务（`engine.rerun`：重置全部子任务并允许覆盖已有输出后立即开始）、删除任务；执行中的任务这几项都不可用。GUI 新建任务会把表单快照写进 `task_form`（`model.rs` 的 `FormSnapshot`），没有快照的旧任务只能重命名/重新执行。

## 测试约定

- 新逻辑优先补对应 crate 的单元测试，绝不读写真实 `~/.config/dev.newma.otter/` 数据目录。
- 需要真实媒体的测试运行时用 ffmpeg 生成小文件到临时目录，不新增 repo 内 testdata。
- 修改解析/规划/输出提交时同时检查旧任务 JSON 反序列化兼容（新增字段加 serde default）和 GUI 对枚举新变体的匹配。

## 约定

- 界面文案、注释、错误信息一律中文；Rust 错误给库用 `thiserror`，二进制入口可用 `Box<dyn Error>`，避免生产代码 `unwrap`。
- 保持 `cargo fmt --all -- --check`、`cargo test --workspace`、`cargo build -p otter` 通过后再提交。
- 不提交构建/缓存/临时文件；`target/`、`testdata/`、`result/` 已在 `.gitignore`。
