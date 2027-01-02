mod progress;
mod worker;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};

use crate::command::{check_output, input_paths};

pub use progress::{Progress, ProgressParser};
pub use worker::spawn_jobs;

#[derive(Debug, Clone)]
pub enum QueueEvent {
    Started {
        task_id: String,
    },
    CommandStarted {
        task_id: String,
        index: usize,
        total: usize,
    },
    /// 一条命令的实时进度。`fraction` 在总时长未知时为 `None`，
    /// 此时界面只能展示已处理时长与速度。
    Progress {
        task_id: String,
        index: usize,
        fraction: Option<f32>,
        out_time: f64,
        speed: Option<f64>,
    },
    CommandFinished {
        task_id: String,
        index: usize,
        total: usize,
    },
    Log {
        task_id: String,
        line: String,
    },
    Finished {
        task_id: String,
    },
    Failed {
        task_id: String,
        message: String,
    },
    Cancelled {
        task_id: String,
    },
}

/// 一条待执行的命令。带 output 时，argv 最后一个参数会被替换为同目录临时文件，
/// 进程成功后由 OutputCommit 提交到最终输出路径。
#[derive(Debug, Clone)]
pub struct QueueJob {
    pub argv: Vec<String>,
    pub output: Option<PathBuf>,
    pub overwrite: bool,
    /// 输入媒体总时长（秒）。提供后进度事件才能给出百分比。
    pub duration: Option<f64>,
    probe_input: bool,
}

impl QueueJob {
    pub fn command(argv: Vec<String>) -> Self {
        Self {
            argv,
            output: None,
            overwrite: false,
            duration: None,
            probe_input: false,
        }
    }

    pub fn with_output(argv: Vec<String>, output: PathBuf, overwrite: bool) -> Self {
        Self {
            argv,
            output: Some(output),
            overwrite,
            duration: None,
            probe_input: false,
        }
    }

    /// 从一组命令快照构造一次执行，在重试时重新核对输出与所有输入。
    pub fn for_snapshot(
        commands: &[Vec<String>],
        outputs: &[String],
        index: usize,
        overwrite: bool,
    ) -> Result<Self, String> {
        let (Some(argv), Some(output)) = (commands.get(index), outputs.get(index)) else {
            return Err("缺少命令或输出路径".into());
        };
        if argv.len() < 2 || output.is_empty() {
            return Err("缺少命令或输出路径".into());
        }
        check_output(
            Path::new(output),
            commands.iter().flat_map(|argv| input_paths(argv)),
        )?;
        Ok(Self::with_output(argv.clone(), PathBuf::from(output), overwrite).with_input_probe())
    }

    /// 附带输入总时长，用于把 ffmpeg 的 out_time 换算成百分比。
    pub fn with_duration(mut self, duration: Option<f64>) -> Self {
        self.duration = duration.filter(|value| value.is_finite() && *value > 0.0);
        self
    }

    /// 在执行线程探测输入时长，避免阻塞界面。
    pub fn with_input_probe(mut self) -> Self {
        self.probe_input = true;
        self
    }
}

pub struct RunHandle {
    pub task_id: String,
    stop_tx: tokio::sync::watch::Sender<bool>,
    finished: Arc<AtomicBool>,
    done_rx: Option<mpsc::Receiver<()>>,
}

impl RunHandle {
    /// 请求停止当前进程；后台任务收到通知后 kill 子进程并退出。
    pub fn stop(&self) {
        let _ = self.stop_tx.send(true);
    }

    pub fn is_running(&self) -> bool {
        !self.finished.load(Ordering::SeqCst)
    }

    pub fn join(mut self) {
        self.wait();
    }

    pub fn wait(&mut self) {
        if self.finished.load(Ordering::SeqCst) {
            self.done_rx = None;
            return;
        }
        if let Some(done_rx) = self.done_rx.take() {
            let _ = done_rx.recv();
        }
        self.finished.store(true, Ordering::SeqCst);
    }
}

impl Drop for RunHandle {
    fn drop(&mut self) {
        if self.done_rx.is_some() {
            self.stop();
            self.wait();
        }
    }
}

/// 启动单条 argv（不经过 shell），兼容旧调用。
pub fn spawn(
    runtime: &tokio::runtime::Handle,
    task_id: impl Into<String>,
    argv: Vec<String>,
    events: mpsc::Sender<QueueEvent>,
) -> RunHandle {
    spawn_jobs(runtime, task_id, vec![QueueJob::command(argv)], events)
}

#[cfg(test)]
mod tests {
    use super::worker::is_ffmpeg;
    use super::*;
    use std::process::{Command, Stdio};

    #[test]
    fn progress_parser_reads_out_time_speed_and_completion() {
        let mut parser = ProgressParser::new(Some(100.0));
        assert_eq!(parser.handle("frame=120"), None);
        assert_eq!(parser.handle("out_time_us=25000000"), None);
        assert_eq!(parser.handle("speed=2.5x"), None);
        assert_eq!(parser.handle("total_size=1024"), None);
        let snapshot = parser.handle("progress=continue").expect("block completes");
        assert_eq!(snapshot.out_time, 25.0);
        assert_eq!(snapshot.speed, Some(2.5));
        assert_eq!(snapshot.total_size, Some(1024));
        assert!(!snapshot.done);
        assert_eq!(snapshot.fraction(), Some(0.25));

        // 下一个块从干净状态开始。
        assert_eq!(parser.handle("out_time_us=50000000"), None);
        let snapshot = parser.handle("progress=end").expect("block completes");
        assert_eq!(snapshot.out_time, 50.0);
        assert!(snapshot.done);
        assert_eq!(snapshot.speed, None);
    }

    #[test]
    fn progress_fraction_is_unknown_without_duration() {
        let mut parser = ProgressParser::new(None);
        assert_eq!(parser.handle("out_time_us=10000000"), None);
        let snapshot = parser.handle("progress=continue").expect("block completes");
        assert_eq!(snapshot.fraction(), None);
        assert_eq!(snapshot.out_time, 10.0);
    }

    #[test]
    fn progress_parser_ignores_non_progress_lines() {
        let mut parser = ProgressParser::new(Some(10.0));
        assert_eq!(parser.handle("ffmpeg version 7.0"), None);
        assert_eq!(parser.handle(""), None);
        assert_eq!(parser.handle("progress"), None);
    }

    #[test]
    fn only_ffmpeg_gets_progress_injection() {
        assert!(is_ffmpeg("ffmpeg"));
        assert!(is_ffmpeg("/opt/homebrew/bin/ffmpeg"));
        assert!(!is_ffmpeg("sh"));
        assert!(!is_ffmpeg("/usr/bin/ffprobe"));
    }

    fn collect(events: mpsc::Receiver<QueueEvent>) -> Vec<QueueEvent> {
        let mut result = Vec::new();
        while let Ok(event) = events.try_recv() {
            result.push(event);
        }
        result
    }

    use crate::test_support::temp_dir;

    fn test_runtime() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .unwrap()
    }

    /// 用测试程序本身作子进程，所有平台都不依赖额外的命令解释器。
    fn fixture_command(action: &str) -> Vec<String> {
        vec![
            std::env::current_exe()
                .unwrap()
                .into_os_string()
                .into_string()
                .unwrap(),
            "--exact".into(),
            "queue::tests::process_fixture".into(),
            "--".into(),
            "otter-fixture".into(),
            action.into(),
            "PLACEHOLDER".into(),
        ]
    }

    #[test]
    fn process_fixture() {
        let mut args = std::env::args().skip_while(|arg| arg != "--").skip(1);
        if args.next().as_deref() != Some("otter-fixture") {
            return;
        }
        match args.next().unwrap().as_str() {
            "success" => {}
            "failure" => std::process::exit(2),
            "wait" => std::thread::sleep(std::time::Duration::from_secs(5)),
            text => std::fs::write(args.next().unwrap(), text).unwrap(),
        }
    }

    #[test]
    fn successful_process_reports_started_and_finished() {
        let runtime = test_runtime();
        let (tx, rx) = mpsc::channel();
        let handle = spawn(runtime.handle(), "task-1", fixture_command("success"), tx);
        handle.join();
        let events = collect(rx);
        assert!(matches!(events.first(), Some(QueueEvent::Started { .. })));
        assert!(matches!(events.last(), Some(QueueEvent::Finished { .. })));
    }

    #[test]
    fn failing_process_reports_failure_with_exit_code() {
        let runtime = test_runtime();
        let (tx, rx) = mpsc::channel();
        let handle = spawn(runtime.handle(), "task-2", fixture_command("failure"), tx);
        handle.join();
        let events = collect(rx);
        assert!(
            matches!(events.last(), Some(QueueEvent::Failed { message, .. }) if message.contains('2'))
        );
    }

    #[test]
    fn stop_kills_a_running_process_and_reports_cancelled() {
        let runtime = test_runtime();
        let (tx, rx) = mpsc::channel();
        let handle = spawn(runtime.handle(), "task-3", fixture_command("wait"), tx);
        std::thread::sleep(std::time::Duration::from_millis(50));
        handle.stop();
        handle.join();
        let events = collect(rx);
        assert!(
            events
                .iter()
                .any(|event| matches!(event, QueueEvent::Started { .. }))
        );
        assert!(
            !events
                .iter()
                .any(|event| matches!(event, QueueEvent::Finished { .. }))
        );
        assert!(
            events
                .iter()
                .any(|event| matches!(event, QueueEvent::Cancelled { .. }))
        );
    }

    #[test]
    fn multiple_jobs_run_sequentially_and_report_each_command() {
        let runtime = test_runtime();
        let (tx, rx) = mpsc::channel();
        let jobs = vec![
            QueueJob::command(fixture_command("success")),
            QueueJob::command(fixture_command("success")),
        ];
        let handle = spawn_jobs(runtime.handle(), "multi", jobs, tx);
        handle.join();
        let events = collect(rx);
        let started: Vec<usize> = events
            .iter()
            .filter_map(|event| match event {
                QueueEvent::CommandStarted { index, total, .. } => {
                    assert_eq!(*total, 2);
                    Some(*index)
                }
                _ => None,
            })
            .collect();
        let finished: Vec<usize> = events
            .iter()
            .filter_map(|event| match event {
                QueueEvent::CommandFinished { index, .. } => Some(*index),
                _ => None,
            })
            .collect();
        assert_eq!(started, vec![0, 1]);
        assert_eq!(finished, vec![0, 1]);
        assert!(matches!(events.last(), Some(QueueEvent::Finished { .. })));
    }

    #[test]
    fn output_job_writes_temp_and_commits_after_success() {
        let runtime = test_runtime();
        let dir = temp_dir("commit");
        let final_path = dir.join("result").join("out.txt");
        let argv = fixture_command("hello");
        let (tx, rx) = mpsc::channel();
        let handle = spawn_jobs(
            runtime.handle(),
            "out-ok",
            vec![QueueJob::with_output(
                argv.clone(),
                final_path.clone(),
                false,
            )],
            tx,
        );
        handle.join();
        let events = collect(rx);
        assert!(matches!(events.last(), Some(QueueEvent::Finished { .. })));
        assert_eq!(std::fs::read(&final_path).unwrap(), b"hello");
        let leftovers: Vec<_> = std::fs::read_dir(final_path.parent().unwrap())
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().starts_with(".otter-"))
            .collect();
        assert!(leftovers.is_empty(), "temp file must be renamed away");
    }

    #[test]
    fn output_job_refuses_overwrite_without_authorization_and_cleans_temp() {
        let runtime = test_runtime();
        let dir = temp_dir("exists");
        let final_path = dir.join("out.txt");
        std::fs::write(&final_path, b"old").unwrap();
        let argv = fixture_command("new");
        let (tx, rx) = mpsc::channel();
        let handle = spawn_jobs(
            runtime.handle(),
            "out-exists",
            vec![QueueJob::with_output(argv, final_path.clone(), false)],
            tx,
        );
        handle.join();
        let events = collect(rx);
        assert!(matches!(
            events.last(),
            Some(QueueEvent::Failed { message, .. }) if message.contains("覆盖授权")
        ));
        assert_eq!(std::fs::read(&final_path).unwrap(), b"old");
        let leftovers: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().starts_with(".otter-"))
            .collect();
        assert!(leftovers.is_empty(), "failed job must clean temp file");
    }

    #[test]
    fn output_job_with_overwrite_flag_replaces_existing() {
        let runtime = test_runtime();
        let dir = temp_dir("overwrite");
        let final_path = dir.join("out.txt");
        std::fs::write(&final_path, b"old").unwrap();
        let argv = fixture_command("new");
        let (tx, rx) = mpsc::channel();
        let handle = spawn_jobs(
            runtime.handle(),
            "out-overwrite",
            vec![QueueJob::with_output(argv, final_path.clone(), true)],
            tx,
        );
        handle.join();
        let events = collect(rx);
        assert!(matches!(events.last(), Some(QueueEvent::Finished { .. })));
        assert_eq!(std::fs::read(&final_path).unwrap(), b"new");
    }

    /// 端到端：真实 ffmpeg 转码，断言收到进度事件并成功提交输出。
    /// 没有 ffmpeg 时跳过，避免在没有工具链的环境里失败。
    #[test]
    fn real_ffmpeg_run_reports_progress_and_commits_output() {
        if Command::new("ffmpeg").arg("-version").output().is_err() {
            eprintln!("跳过：未找到 ffmpeg");
            return;
        }
        let runtime = test_runtime();
        let dir = temp_dir("real-ffmpeg");
        let input = dir.join("in.mp4");
        let generated = Command::new("ffmpeg")
            .args([
                "-y",
                "-f",
                "lavfi",
                "-i",
                "testsrc=size=320x240:rate=25:duration=4",
                "-pix_fmt",
                "yuv420p",
            ])
            .arg(&input)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .expect("生成测试素材");
        assert!(generated.success(), "生成测试素材失败");

        let info = crate::media::probe(&input).expect("探测测试素材");
        let duration = info.duration.expect("素材应有时长");
        assert!(duration > 0.0);

        let final_path = dir.join("result").join("out.mp4");
        let argv = vec![
            "ffmpeg".into(),
            "-hide_banner".into(),
            "-nostdin".into(),
            "-y".into(),
            "-i".into(),
            input.to_string_lossy().into_owned(),
            "-c:v".into(),
            "libx264".into(),
            "-preset".into(),
            "ultrafast".into(),
            "-pix_fmt".into(),
            "yuv420p".into(),
            "PLACEHOLDER".into(),
        ];
        let (tx, rx) = mpsc::channel();
        let handle = spawn_jobs(
            runtime.handle(),
            "real",
            vec![
                QueueJob::with_output(argv, final_path.clone(), true).with_duration(Some(duration)),
            ],
            tx,
        );
        handle.join();
        let events = collect(rx);

        let progress: Vec<&QueueEvent> = events
            .iter()
            .filter(|event| matches!(event, QueueEvent::Progress { .. }))
            .collect();
        assert!(
            !progress.is_empty(),
            "真实 ffmpeg 运行应产生进度事件，实际事件: {events:?}"
        );
        let last_fraction = events.iter().rev().find_map(|event| match event {
            QueueEvent::Progress { fraction, .. } => *fraction,
            _ => None,
        });
        if let Some(fraction) = last_fraction {
            assert!(
                (0.0..=1.0).contains(&fraction),
                "进度比例应在 0..=1，实际 {fraction}"
            );
        }
        assert!(
            matches!(events.last(), Some(QueueEvent::Finished { .. })),
            "任务应以 Finished 结束，实际: {events:?}"
        );
        assert!(final_path.exists(), "输出文件应已提交");
        assert!(std::fs::metadata(&final_path).unwrap().len() > 0);
    }
}
