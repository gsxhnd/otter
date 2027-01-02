use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, BufReader};

use crate::command::{input_paths, output_arg_index};
use crate::media;
use crate::output::{OutputCommit, OutputError};

use super::{ProgressParser, QueueEvent, QueueJob, RunHandle};

pub(super) fn is_ffmpeg(program: &str) -> bool {
    std::path::Path::new(program)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .map(|stem| stem.eq_ignore_ascii_case("ffmpeg"))
        .unwrap_or(false)
}

/// 顺次执行多个子任务命令；任一失败即停止后续命令。
pub fn spawn_jobs(
    runtime: &tokio::runtime::Handle,
    task_id: impl Into<String>,
    jobs: Vec<QueueJob>,
    events: mpsc::Sender<QueueEvent>,
) -> RunHandle {
    let task_id = task_id.into();
    let (stop_tx, stop_rx) = tokio::sync::watch::channel(false);
    let finished = Arc::new(AtomicBool::new(false));
    let (done_tx, done_rx) = mpsc::channel();
    let worker_id = task_id.clone();
    let worker_finished = Arc::clone(&finished);
    runtime.spawn(async move {
        run_jobs(worker_id, jobs, events, stop_rx).await;
        worker_finished.store(true, Ordering::SeqCst);
        let _ = done_tx.send(());
    });
    RunHandle {
        task_id,
        stop_tx,
        finished,
        done_rx: Some(done_rx),
    }
}

async fn run_jobs(
    task_id: String,
    jobs: Vec<QueueJob>,
    events: mpsc::Sender<QueueEvent>,
    mut stop_rx: tokio::sync::watch::Receiver<bool>,
) {
    if jobs.is_empty() {
        let _ = events.send(QueueEvent::Failed {
            task_id,
            message: "命令参数为空".into(),
        });
        return;
    }
    if *stop_rx.borrow() {
        let _ = events.send(QueueEvent::Cancelled { task_id });
        return;
    }
    let total = jobs.len();
    let _ = events.send(QueueEvent::Started {
        task_id: task_id.clone(),
    });

    for (index, job) in jobs.into_iter().enumerate() {
        if *stop_rx.borrow() {
            let _ = events.send(QueueEvent::Cancelled { task_id });
            return;
        }
        if job.argv.len() < 2 {
            let _ = events.send(QueueEvent::Failed {
                task_id,
                message: format!("第 {} 条命令参数为空", index + 1),
            });
            return;
        }
        let job_duration = match job.duration {
            Some(duration) => Some(duration),
            None if job.probe_input => {
                let input = input_paths(&job.argv).next().map(PathBuf::from);
                match input {
                    Some(path) => tokio::task::spawn_blocking(move || {
                        media::probe(&path).ok().and_then(|info| info.duration)
                    })
                    .await
                    .ok()
                    .flatten(),
                    None => None,
                }
            }
            None => None,
        };
        let mut argv = job.argv;
        let mut commit = job
            .output
            .map(|output| OutputCommit::new(output, job.overwrite));
        let mut temp_path: Option<PathBuf> = None;
        if let Some(commit) = &mut commit {
            if !job.overwrite && commit.final_path().symlink_metadata().is_ok() {
                let _ = events.send(QueueEvent::Failed {
                    task_id,
                    message: OutputError::Exists(commit.final_path().to_path_buf()).to_string(),
                });
                return;
            }
            if let Err(error) = commit.prepare_parent() {
                let _ = events.send(QueueEvent::Failed {
                    task_id,
                    message: error.to_string(),
                });
                return;
            }
            let output_index = output_arg_index(&argv);
            let temp = match commit.reserve_temp() {
                Ok(temp) => temp,
                Err(error) => {
                    let _ = events.send(QueueEvent::Failed {
                        task_id,
                        message: error.to_string(),
                    });
                    return;
                }
            };
            let Ok(path) = crate::command::path_text(&temp) else {
                OutputCommit::cleanup(&temp);
                let _ = events.send(QueueEvent::Failed {
                    task_id,
                    message: "临时输出路径不是有效的 UTF-8".into(),
                });
                return;
            };
            argv[output_index] = path.to_owned();
            if is_ffmpeg(&argv[0]) {
                // 这里只覆盖本次独占创建的临时文件；正式文件仍由提交器保护。
                if let Some(flag) = argv
                    .iter_mut()
                    .take_while(|arg| arg.as_str() != "-i")
                    .find(|arg| arg.as_str() == "-n")
                {
                    *flag = "-y".into();
                } else {
                    argv.insert(1, "-y".into());
                }
            }
            temp_path = Some(temp);
        }

        tracing::debug!(task_id = %task_id, index, total, "开始执行队列命令");
        let _ = events.send(QueueEvent::CommandStarted {
            task_id: task_id.clone(),
            index,
            total,
        });

        // 只有 ffmpeg 才注入 -progress；其它程序保持原样。
        let wants_progress = is_ffmpeg(&argv[0]);
        let mut command = media::media_command_tokio(&argv[0]);
        if wants_progress {
            command.arg("-progress").arg("pipe:1").arg("-nostats");
        }
        let child = command
            .args(&argv[1..])
            .stdout(if wants_progress {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn();
        let mut child = match child {
            Ok(child) => child,
            Err(error) => {
                if let Some(temp) = &temp_path {
                    OutputCommit::cleanup(temp);
                }
                let _ = events.send(QueueEvent::Failed {
                    task_id,
                    message: format!("无法启动进程: {error}"),
                });
                return;
            }
        };
        let stderr = child.stderr.take();
        let stdout = child.stdout.take();

        let stderr_task = stderr.map(|stderr| {
            let events = events.clone();
            let task_id = task_id.clone();
            tokio::spawn(async move {
                let mut lines = BufReader::new(stderr).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    let line = line.trim().to_string();
                    if !line.is_empty() {
                        let _ = events.send(QueueEvent::Log {
                            task_id: task_id.clone(),
                            line,
                        });
                    }
                }
            })
        });
        let stdout_task = stdout.map(|stdout| {
            let events = events.clone();
            let task_id = task_id.clone();
            tokio::spawn(async move {
                let mut parser = ProgressParser::new(job_duration);
                let mut lines = BufReader::new(stdout).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    let line = line.trim();
                    if line.is_empty() {
                        continue;
                    }
                    if let Some(progress) = parser.handle(line) {
                        let _ = events.send(QueueEvent::Progress {
                            task_id: task_id.clone(),
                            index,
                            fraction: progress.fraction(),
                            out_time: progress.out_time,
                            speed: progress.speed,
                        });
                    }
                }
            })
        });

        let mut cancelled = false;
        let status = loop {
            if *stop_rx.borrow() {
                cancelled = true;
                break None;
            }
            match child.try_wait() {
                Ok(Some(status)) => break Some(Ok(status)),
                Ok(None) => {
                    tokio::select! {
                        _ = tokio::time::sleep(Duration::from_millis(10)) => {}
                        changed = stop_rx.changed() => {
                            if changed.is_err() {
                                cancelled = true;
                                break None;
                            }
                        }
                    }
                }
                Err(error) => break Some(Err(error)),
            }
        };

        if cancelled || *stop_rx.borrow() {
            let _ = child.start_kill();
            let _ = child.wait().await;
            if let Some(task) = stdout_task {
                task.abort();
            }
            if let Some(task) = stderr_task {
                task.abort();
            }
            if let Some(temp) = &temp_path {
                OutputCommit::cleanup(temp);
            }
            let _ = events.send(QueueEvent::Cancelled { task_id });
            return;
        }
        if let Some(task) = stdout_task {
            let _ = task.await;
        }
        if let Some(task) = stderr_task {
            let _ = task.await;
        }

        match status {
            Some(Ok(status)) if status.success() => {
                if let (Some(commit), Some(temp)) = (&mut commit, &temp_path)
                    && let Err(error) = commit.commit(temp)
                {
                    OutputCommit::cleanup(temp);
                    let _ = events.send(QueueEvent::Failed {
                        task_id,
                        message: error.to_string(),
                    });
                    return;
                }
                tracing::debug!(task_id = %task_id, index, "队列命令执行完成");
                let _ = events.send(QueueEvent::CommandFinished {
                    task_id: task_id.clone(),
                    index,
                    total,
                });
            }
            Some(Ok(status)) => {
                if let Some(temp) = &temp_path {
                    OutputCommit::cleanup(temp);
                }
                let _ = events.send(QueueEvent::Failed {
                    task_id,
                    message: format!(
                        "第 {} 条命令退出码 {}",
                        index + 1,
                        status.code().unwrap_or(-1)
                    ),
                });
                return;
            }
            Some(Err(error)) => {
                if let Some(temp) = &temp_path {
                    OutputCommit::cleanup(temp);
                }
                let _ = events.send(QueueEvent::Failed {
                    task_id,
                    message: format!("等待进程失败: {error}"),
                });
                return;
            }
            None => {
                if let Some(temp) = &temp_path {
                    OutputCommit::cleanup(temp);
                }
                let _ = events.send(QueueEvent::Cancelled { task_id });
                return;
            }
        }
    }

    let _ = events.send(QueueEvent::Finished { task_id });
}
