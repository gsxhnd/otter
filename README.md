# otter

基于 ffmpeg 的视频批处理工具，提供 Rust 桌面界面（GUI）。支持视频转码、添加字幕、添加字体、提取音频 / 字幕的任意组合；同一条 ffmpeg 命令可以一次完成多个输出操作，也可以逐条探测并选择具体轨道提取。

## 桌面版下载与安装

从 [GitHub Releases](https://github.com/gsxhnd/otter/releases) 选择对应系统和架构的 GUI 包。Windows、Linux 和 macOS 的 Intel / AMD 64 位设备选 `amd64`，64 位 ARM 设备选 `arm64`。

| 系统 | 安装包 | 运行要求 |
| --- | --- | --- |
| Windows | `-setup.exe`（NSIS）或 `.zip` 便携包 | 安装 FFmpeg，将包含 `ffmpeg.exe` 和 `ffprobe.exe` 的目录加入 `PATH` |
| macOS 13+（Apple 芯片 / Intel） | `.dmg`，将 Otter 拖入「应用程序」 | 可用 `brew install ffmpeg`，从访达启动也会查找 `/opt/homebrew/bin` 和 `/usr/local/bin` |
| Linux（glibc 2.35+） | `.deb`、`.rpm` 或 `.tar.gz` 便携包 | Debian/Ubuntu 用 `sudo apt install ./包名.deb`、Fedora/RHEL 用 `sudo dnf install ./包名.rpm`，安装包会声明系统依赖；便携版需自行安装 FFmpeg、桌面运行库和字体 |

安装包不内置 FFmpeg。Linux 需要 X11 或 Wayland 桌面；中文字体可安装 `fonts-noto-cjk`，文件选择对话框需要 `xdg-desktop-portal`、`zenity` 或 `kdialog`。Windows 和 macOS 安装包均未签名，系统可能警告或阻止启动。

### 使用 GitHub Actions 打包

[Release (Windows)](.github/workflows/release-windows.yml)、[Release (macOS)](.github/workflows/release-macos.yml)、[Release (Linux)](.github/workflows/release-linux.yml) 三个工作流参考 [CPUI 分发指南](https://cpui.io/zh-cn/guides/distribution/)，用 `cargo-packager` 打包（Linux 的 RPM 由 `rpmbuild` 按 `packaging/rpm/otter.spec` 生成）。macOS 在 Ubuntu 上用 `macos-cross-action` 交叉编译 ARM64 和 Intel 两个架构，再组装 `.app` 并生成 `.dmg`（未签名）。

- **试打包**：在 GitHub 的 **Actions → Release (Windows / macOS / Linux) → Run workflow** 选择分支。完成后从 **Artifacts** 下载对应系统的产物，不创建 Release。
- **准备发布**：更新根目录 `Cargo.toml` 的 `[workspace.package].version` 和 `Cargo.lock` 中 `otter`、`otter-gui` 的版本，提交后推送同版本的 `vX.Y.Z` 标签。[Release](.github/workflows/release.yml) 并行调用三个平台的打包工作流，检查 12 个产物的版本、架构和文件名后，统一上传安装包与 `SHA256SUMS-<系统>` 到同一个草稿。某个平台失败时，在 Release 工作流中选择 **Re-run failed jobs**。检查安装与启动后手动发布。

## 工作区

```text
crates/
  otter-ffmpeg/      ffmpeg/ffprobe 封装：媒体探测、参数构建、进程执行与输出提交
  otter-core/        业务核心：任务快照、规划、内置预设与 JSON 文件存储
  otter-gui/         CPUI 桌面界面：app/ 处理交互，engine/ 管理工作区和执行，views/ 渲染
  otter/             可执行入口：启动桌面 GUI
```

```bash
cargo run                   # 启动桌面 GUI
cargo build --release -p otter
```

### 规划与执行约定

- **路径与重试**：新任务将源文件、输出、字幕和字体路径保存为绝对路径。旧任务含相对路径时需修改或重建后再运行；无法无损写入 UTF-8 快照的文件需先重命名。同批输出按 Unicode NFC 和小写形式比较，重名自动加序号。
- **编码器检测**：程序启动和刷新时在后台读取 FFmpeg 编码器列表，并对已列出的 VideoToolbox H.264、NVENC HEVC 各试编码一帧合成画面到空输出。不可用的预设会在任务表单里标明原因。安装 FFmpeg 或更新驱动后请刷新。
- **创建任务只生成计划**：预览阶段不写文件、不创建目录、不启动 ffmpeg；确认入队后使用当时的任务快照执行，不重新扫描目录。
- **输入与输出**：所有输入都排在编码选项之前，转码、字幕、字体、提取合并规划；多个操作不会拆成多条无关命令。视频默认只扫描输入目录第一层，勾选递归后扫描全部子目录，并排除输出目录；同名输出会分配不同文件名。输出与任一输入重合（包括硬链接和符号链接）会拒绝任务。
- **字幕与字体**：字幕在各视频所在目录查找，精确的 `<视频名>.<后缀>` 优先，其次接受唯一的 `<视频名>.<标记>.<后缀>`；未找到或匹配有歧义时跳过并提示。新增字幕排在原字幕之前，语言、标题和默认标记不会写到原字幕上。字体以附件形式内嵌。
- **逐轨提取**：新建任务勾选提取后会探测源文件并按音频/字幕流分别列出，用户勾选具体轨道后只生成所选轨道的流复制命令（`-map 0:<index> -c copy`）。独立提取入口可提取视频、音频、字幕和附件（附件用 `-dump_attachment`），输出后缀留空时自动选择能容纳该编码的容器。修改源路径、输入后缀、递归或输出目录后，旧探测结果和勾选会失效并重新探测。
- **删除已提取轨道**：默认关闭。勾选后在输出目录额外生成一份只去掉所勾选轨道的新视频（`-map 0 -map -0:<index>`），原视频文件不改动。
- **高级参数**：输出侧选项，支持单/双引号和转义，不展开变量、通配符或命令替换，不经过 shell。不允许 `-y`、`-stdin`、额外 `-i`、`-progress`、提前退出或明显额外输出/写文件选项。路径含空格时需要引号。Windows 盘符和 UNC 路径可直接使用，路径以反斜杠结尾时可使用单引号。
- **覆盖与提交**：已有输出默认报错，确认覆盖后重试一次，授权只对下一次尝试有效。每次尝试先写同目录临时文件，成功且输出非空普通文件后才以不覆盖已有文件的方式提交；失败或取消只清理本次临时文件，输出目录只在执行时创建。
- **队列**：一次只执行一批主任务，一个主任务的子任务也按顺序串行执行；失败后暂停，当前任务可重试／跳过／中止。

## 数据存储

数据目录默认是 `~/.config/dev.newma.otter/`，可用 `OTTER_DATA_DIR` 覆盖：

- `meta.json`：键值元数据。
- `presets.json`：转码预设列表。
- `tasks/<任务 id>.json`：每个任务一个文件，`tasks/index.json` 记录任务顺序。
- `shell.conf`：GUI 设置。
- 首次打开且还没有预设记录时写入内置预设；之后以文件为准。数据目录下的旧版 `presets/advance_presets.json` 会在初始化时导入一次。
- 所有写入使用同目录临时文件 + 原子替换；单个任务文件损坏时跳过并提示。
- 旧版本的 `otter.db`（SQLite）不会读取或迁移。

## 日志

诊断日志通过 `tracing` 输出到 stderr，级别由 `RUST_LOG` 控制（默认 `info`）。任务执行日志也以 tracing 事件产生，由自定义 layer 回传并随任务 JSON 保存，供界面查看。

## 测试

```bash
cargo fmt --all -- --check
cargo test --workspace
cargo build -p otter
```

ffmpeg 相关测试需要本机已安装 `ffmpeg` 和 `ffprobe`。测试会在临时目录运行时生成微型媒体文件，不依赖仓库内 testdata。ffmpeg 常用参数速查见 [docs/ffmpeg.md](docs/ffmpeg.md)。
