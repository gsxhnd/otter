use std::fs;
use std::path::PathBuf;

use super::*;
use crate::model::{ExtractDraft, FormSnapshot, SubtitleDraft, TaskDraft};
use otter_core::model::Status;
use otter_core::plan::TaskPlan;
use otter_ffmpeg::command::PlannedJob;

fn test_engine(name: &str) -> (Engine, PathBuf) {
    let root = std::env::temp_dir().join(format!("otter-gui-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    // 数据目录放在隐藏子目录，避免干扰以 root 为工作区的扫描断言。
    let store = Store::open_dir(root.join(".data")).unwrap();
    (Engine::new(store), root)
}

fn same_name(suffix: &str, default: bool) -> SubtitleDraft {
    SubtitleDraft {
        suffix: suffix.into(),
        default,
        ..crate::app::empty_subtitle_group()
    }
}

#[test]
fn rejects_gui_batch_that_would_overwrite_the_source() {
    let (mut engine, dir) = test_engine("planning-conflict");
    let input = dir.join("source.mkv");
    fs::write(&input, b"video").unwrap();
    let path = input.to_str().unwrap();
    let mut batch = TaskDraft::new(path, path);
    batch.overwrite = true;
    let batch_error = engine.save_task(&batch, None).unwrap_err();
    assert!(batch_error.contains("输出与输入是同一个文件"));
    assert!(engine.store.list_tasks().unwrap().is_empty());
    assert_eq!(fs::read(input).unwrap(), b"video");
}

/// 用 ffmpeg 生成一个带视频、音频流的小文件；`subtitles` 决定是否再加两条字幕流。
fn fixture_with_tracks(path: &std::path::Path, subtitles: bool) -> PathBuf {
    let stem = path.file_stem().unwrap().to_string_lossy().into_owned();
    let srt = path.with_file_name(format!("{stem}-fixture.srt"));
    fs::write(&srt, "1\n00:00:00,000 --> 00:00:00,500\n测试字幕\n\n").unwrap();
    let mut args: Vec<String> = [
        "-y",
        "-hide_banner",
        "-loglevel",
        "error",
        "-f",
        "lavfi",
        "-i",
        "testsrc=size=64x64:rate=10:duration=0.5",
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=440:duration=0.5",
    ]
    .iter()
    .map(|arg| (*arg).to_owned())
    .collect();
    if subtitles {
        for _ in 0..2 {
            args.push("-i".into());
            args.push(srt.to_string_lossy().into_owned());
        }
    }
    args.extend(["-map".into(), "0:v".into(), "-map".into(), "1:a".into()]);
    if subtitles {
        args.extend(["-map".into(), "2".into(), "-map".into(), "3".into()]);
    }
    args.extend([
        "-c:v".into(),
        "ffv1".into(),
        "-c:a".into(),
        "aac".into(),
        "-c:s".into(),
        "copy".into(),
    ]);
    args.push(path.to_string_lossy().into_owned());
    let status = std::process::Command::new("ffmpeg")
        .args(&args)
        .status()
        .expect("ffmpeg 应当可用");
    assert!(status.success(), "生成 {} 失败", path.display());
    let _ = fs::remove_file(&srt);
    path.to_path_buf()
}

fn output_names(task: &Task) -> Vec<String> {
    task.outputs
        .iter()
        .map(|output| {
            std::path::Path::new(output)
                .file_name()
                .unwrap()
                .to_string_lossy()
                .into_owned()
        })
        .collect()
}

#[test]
fn extract_task_writes_one_file_per_selected_track() {
    let (mut engine, dir) = test_engine("extract-tracks");
    let source = fixture_with_tracks(&dir.join("clip.mkv"), true);
    let mut draft = ExtractDraft::new(source.to_str().unwrap());
    draft.video = false;
    draft.audio = false;
    let id = engine.save_extract_task(&draft, None).unwrap();
    let task = engine.task(&id).unwrap();
    assert_eq!(output_names(task), ["clip.s2.srt", "clip.s3.srt"]);
    assert_eq!(task.output, dir.join("result").to_string_lossy().as_ref());
    assert!(task.summary.contains("2 条轨道"), "{}", task.summary);
    for (argv, index) in task.commands.iter().zip(["0:2", "0:3"]) {
        assert!(
            argv.windows(2)
                .any(|pair| pair[0] == "-map" && pair[1] == index)
        );
        assert!(
            argv.windows(2)
                .any(|pair| pair[0] == "-c" && pair[1] == "copy")
        );
        assert!(argv.contains(&"-n".to_string()));
    }

    // 真正跑一遍：两条字幕各自落成 .srt 文件。
    engine.start(&id).unwrap();
    pump(&mut engine, &id);
    let task = engine.task(&id).unwrap();
    assert_eq!(task.status, Status::Done, "{:?}", task.logs);
    for output in &task.outputs {
        let text = fs::read_to_string(output).unwrap();
        assert!(text.contains("测试字幕"), "{output}: {text}");
    }
}

#[test]
fn extract_task_uses_native_formats_and_keeps_the_source_container_for_video() {
    let (mut engine, dir) = test_engine("extract-formats");
    let source = fixture_with_tracks(&dir.join("clip.mkv"), true);
    let path = source.to_str().unwrap();

    let mut audio = ExtractDraft::new(path);
    audio.video = false;
    audio.subtitle = false;
    let id = engine.save_extract_task(&audio, None).unwrap();
    assert_eq!(output_names(engine.task(&id).unwrap()), ["clip.a1.m4a"]);

    let mut video = ExtractDraft::new(path);
    video.audio = false;
    video.subtitle = false;
    let id = engine.save_extract_task(&video, None).unwrap();
    assert_eq!(output_names(engine.task(&id).unwrap()), ["clip.v0.mkv"]);

    let id = engine
        .save_extract_task(&ExtractDraft::new(path), None)
        .unwrap();
    assert_eq!(
        output_names(engine.task(&id).unwrap()),
        ["clip.v0.mkv", "clip.a1.m4a", "clip.s2.srt", "clip.s3.srt"]
    );
}

#[test]
fn extract_task_notes_skipped_kinds() {
    let (mut engine, dir) = test_engine("extract-notes");
    let source = fixture_with_tracks(&dir.join("clip.mkv"), false);
    let id = engine
        .save_extract_task(&ExtractDraft::new(source.to_str().unwrap()), None)
        .unwrap();
    let task = engine.task(&id).unwrap();
    assert_eq!(output_names(task), ["clip.v0.mkv", "clip.a1.m4a"]);
    assert!(
        task.logs.iter().any(|log| log.text.contains("没有字幕流")),
        "{:?}",
        task.logs
    );
}

#[test]
fn extract_task_rejects_sources_without_the_selected_streams() {
    let (mut engine, dir) = test_engine("extract-empty");
    let source = fixture_with_tracks(&dir.join("clip.mkv"), false);
    let mut draft = ExtractDraft::new(source.to_str().unwrap());
    draft.video = false;
    draft.audio = false;
    let error = engine.save_extract_task(&draft, None).unwrap_err();
    assert!(error.contains("没有可提取的字幕流"), "{error}");
    assert!(engine.store.list_tasks().unwrap().is_empty());
}

#[test]
fn extract_task_reports_a_source_that_cannot_be_probed() {
    let (mut engine, dir) = test_engine("extract-probe");
    let source = dir.join("broken.mkv");
    fs::write(&source, b"not media").unwrap();
    let error = engine
        .save_extract_task(&ExtractDraft::new(source.to_str().unwrap()), None)
        .unwrap_err();
    assert!(error.contains("无法探测源文件"), "{error}");
    assert!(engine.store.list_tasks().unwrap().is_empty());
}

#[test]
fn same_name_subtitles_resolve_per_video_and_fonts_are_attached() {
    let (mut engine, dir) = test_engine("subtitle-fonts");
    let output = dir.join("result");
    fs::create_dir_all(&output).unwrap();
    for name in ["ep01.mkv", "ep02.mkv"] {
        fs::write(dir.join(name), b"video").unwrap();
        fs::write(dir.join(name.replace(".mkv", ".zh.srt")), b"sub").unwrap();
    }
    let fonts = dir.join("fonts");
    fs::create_dir_all(&fonts).unwrap();
    fs::write(fonts.join("SourceHan.otf"), b"font").unwrap();

    let mut draft = TaskDraft::new(dir.to_str().unwrap(), output.to_str().unwrap());
    draft.add_subtitle = true;
    draft.groups.push(same_name("zh.srt", true));
    draft.add_fonts = true;
    draft.fonts_dir = fonts.to_string_lossy().into_owned();
    draft.sync_fonts(&fonts);
    let id = engine.save_task(&draft, None).unwrap();
    let task = engine.task(&id).unwrap();
    assert_eq!(task.commands.len(), 2);
    for (command, stem) in task.commands.iter().zip(["ep01", "ep02"]) {
        let subtitle = dir.join(format!("{stem}.zh.srt"));
        assert!(
            command
                .windows(2)
                .any(|pair| pair[0] == "-i" && pair[1] == subtitle.to_string_lossy()),
            "{stem} 应该带上自己的同名字幕"
        );
        assert!(command.windows(2).any(|pair| pair[0] == "-attach"));
        assert!(command.iter().any(|arg| arg == "title=简体中文"));
    }
}

#[test]
fn subtitle_and_font_options_are_validated() {
    let (mut engine, dir) = test_engine("subtitle-validation");
    let input = dir.join("clip.mkv");
    fs::write(&input, b"video").unwrap();
    let source = dir.to_str().unwrap();
    let output = dir.join("result");
    let output = output.to_str().unwrap();

    let mut draft = TaskDraft::new(source, output);
    draft.add_subtitle = true;
    let no_subtitle = engine.save_task(&draft, None).unwrap_err();
    assert!(no_subtitle.contains("至少添加一条字幕"));

    draft.groups = vec![same_name("", false)];
    let empty_suffix = engine.save_task(&draft, None).unwrap_err();
    assert!(empty_suffix.contains("后缀"));

    draft.groups = vec![same_name("zh.srt", true), same_name("zh-Hant.srt", true)];
    let two_defaults = engine.save_task(&draft, None).unwrap_err();
    assert!(two_defaults.contains("默认字幕"));

    draft.add_subtitle = false;
    draft.add_fonts = true;
    let missing_font = engine.save_task(&draft, None).unwrap_err();
    assert!(missing_font.contains("字体"));

    let mp4 = dir.join("clip.mp4");
    fs::write(&mp4, b"video").unwrap();
    draft.source = mp4.to_string_lossy().into_owned();
    draft.font_files = vec![dir.join("SourceHan.otf")];
    let wrong_container = engine.save_task(&draft, None).unwrap_err();
    assert!(wrong_container.contains("mkv/mka"));
    assert!(engine.store.list_tasks().unwrap().is_empty());
}

#[test]
fn resumes_at_the_second_command_and_leaves_the_completed_subtask_untouched() {
    let (mut engine, dir) = test_engine("resume-offset");
    let done = dir.join("done.mkv");
    let pending = dir.join("pending.mkv");
    fs::write(&done, "原有输出".as_bytes()).unwrap();
    let jobs = [lavfi_job(&done), lavfi_job(&pending)];
    let plan = TaskPlan::new(jobs.into(), Vec::new()).unwrap();
    let mut task = plan.into_task(Task::new("resume", "恢复", "队列"), "—");
    task.status = Status::Paused;
    task.subtasks[0].status = Status::Done;
    task.subtasks[0].progress = 1.0;
    task.subtasks[0].duration = "12:34".into();
    let completed = task.subtasks[0].clone();
    engine.tasks = vec![task];
    engine.start("resume").unwrap();
    pump(&mut engine, "resume");
    let task = engine.task("resume").unwrap();
    assert_eq!(task.status, Status::Done);
    assert_eq!(task.subtasks[0], completed);
    assert_eq!(task.command, task.commands[1]);
    assert!(pending.is_file());
    assert_eq!(fs::read(done).unwrap(), "原有输出".as_bytes());
}

#[test]
fn subtask_attempts_keep_separate_logs_when_a_later_output_already_exists() {
    let (mut engine, dir) = test_engine("subtask-attempts");
    let outputs = [dir.join("first.mkv"), dir.join("second.mkv")];
    fs::write(&outputs[1], b"existing").unwrap();
    let jobs = outputs.iter().map(|output| lavfi_job(output)).collect();
    let plan = TaskPlan::new(jobs, Vec::new()).unwrap();
    engine.tasks = vec![plan.into_task(Task::new("attempts", "批次", "队列"), "—")];

    engine.start("attempts").unwrap();
    pump(&mut engine, "attempts");

    let task = engine.task("attempts").unwrap();
    assert_eq!(task.subtasks[0].status, Status::Done);
    assert_eq!(task.subtasks[1].status, Status::Failed);
    let [first, second] = task.attempts.as_slice() else {
        panic!("两条子任务应有独立的执行记录");
    };
    assert_eq!(first[0].status, Status::Done);
    assert!(
        first[0]
            .logs
            .iter()
            .any(|line| line.text.contains("Output #0"))
    );
    assert_eq!(second[0].status, Status::Failed);
    assert_eq!(second[0].logs.len(), 1);
    assert!(second[0].logs[0].text.contains("second.mkv"));

    fs::remove_file(&outputs[1]).unwrap();
    engine.start("attempts").unwrap();
    pump(&mut engine, "attempts");
    engine.reload();

    let task = engine.task("attempts").unwrap();
    assert_eq!(task.attempts[0].len(), 1);
    let statuses: Vec<_> = task.attempts[1]
        .iter()
        .map(|attempt| attempt.status)
        .collect();
    assert_eq!(statuses, [Status::Failed, Status::Done]);
    assert!(
        task.attempts[1][1]
            .logs
            .iter()
            .any(|line| line.text.contains("Output #0"))
    );
}

#[test]
fn workspace_loads_only_root_until_directory_expands() {
    let (mut engine, dir) = test_engine("lazy-workspace");
    let clips = dir.join("clips");
    let nested = clips.join("nested");
    fs::create_dir_all(&nested).unwrap();
    fs::create_dir_all(dir.join("node_modules/pkg")).unwrap();
    fs::write(dir.join("a.mp4"), b"").unwrap();
    fs::write(clips.join("b.mkv"), b"").unwrap();
    fs::write(nested.join("c.mov"), b"").unwrap();
    fs::write(dir.join("node_modules/pkg/skip.mp4"), b"").unwrap();

    assert!(engine.set_workspace_dir(&dir));
    assert_eq!(engine.files, vec![dir.join("a.mp4")]);
    let root = engine.workspace_dirs.get(&dir).unwrap();
    assert_eq!(root.dirs, vec![clips.clone()]);
    assert_eq!(root.files, vec![dir.join("a.mp4")]);
    assert!(!engine.files.contains(&clips.join("b.mkv")));

    assert!(engine.load_workspace_dir(&clips));
    assert_eq!(engine.files, vec![dir.join("a.mp4"), clips.join("b.mkv")]);
    assert!(!engine.files.contains(&nested.join("c.mov")));
    assert!(!engine.load_workspace_dir(&clips));

    assert!(engine.load_workspace_dir(&nested));
    assert!(engine.files.contains(&nested.join("c.mov")));

    engine.delete_workspace_file(&clips.join("b.mkv")).unwrap();
    assert!(!engine.files.contains(&clips.join("b.mkv")));
    assert!(
        !engine
            .workspace_dirs
            .get(&clips)
            .unwrap()
            .files
            .contains(&clips.join("b.mkv"))
    );
}

#[test]
fn checked_sources_enqueue_only_the_list_even_across_directories() {
    let (mut engine, dir) = test_engine("checked-inputs");
    let nested = dir.join("nested");
    fs::create_dir(&nested).unwrap();
    let files = [dir.join("selected.mkv"), nested.join("also-selected.mkv")];
    for file in files
        .iter()
        .cloned()
        .chain([dir.join("unchecked.mkv"), nested.join("unchecked.mkv")])
    {
        fs::write(file, b"video").unwrap();
    }
    let output = dir.join("output.v1");
    let mut draft = TaskDraft::new(dir.to_str().unwrap(), output.to_str().unwrap());
    draft.checked_files = files.to_vec();
    let id = engine.save_task(&draft, None).unwrap();
    let stored = engine.store.list_tasks().unwrap();
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].id, id);
    assert_eq!(stored[0].commands.len(), files.len());
    for (argv, input) in stored[0].commands.iter().zip(&files) {
        assert!(
            argv.windows(2)
                .any(|pair| pair[0] == "-i" && pair[1] == input.to_string_lossy())
        );
        assert!(PathBuf::from(argv.last().unwrap()).starts_with(&output));
    }
    fs::remove_file(&files[1]).unwrap();
    let error = engine.save_task(&draft, None).unwrap_err();
    assert!(error.contains("also-selected.mkv"));
    assert_eq!(engine.store.list_tasks().unwrap().len(), 1);
}

/// 一条用 lavfi 生成 0.2 秒视频的命令，输出路径是最后一个参数。
fn lavfi_job(output: &std::path::Path) -> PlannedJob {
    let mut argv = [
        "ffmpeg",
        "-hide_banner",
        "-nostdin",
        "-n",
        "-f",
        "lavfi",
        "-i",
        "color=size=16x16:rate=10",
        "-t",
        "0.2",
        "-c:v",
        "ffv1",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect::<Vec<_>>();
    argv.push(output.to_string_lossy().into_owned());
    PlannedJob {
        argv,
        output: output.to_path_buf(),
        label: String::new(),
        notes: Vec::new(),
    }
}

/// 等后台队列把事件都回报完。
fn pump(engine: &mut Engine, id: &str) {
    while engine.runs.contains_key(id) {
        let event = engine
            .events_rx
            .recv_timeout(std::time::Duration::from_secs(5))
            .unwrap();
        engine.apply_event(event);
    }
}

#[test]
fn rerun_resets_every_subtask_and_overwrites_existing_outputs() {
    let (mut engine, dir) = test_engine("rerun");
    let outputs = [dir.join("first.mkv"), dir.join("second.mkv")];
    for output in &outputs {
        fs::write(output, "原有输出".as_bytes()).unwrap();
    }
    let jobs = outputs.iter().map(|output| lavfi_job(output)).collect();
    let plan = TaskPlan::new(jobs, Vec::new()).unwrap();
    let mut task = plan.into_task(Task::new("rerun", "重跑", "队列"), "—");
    task.status = Status::Done;
    for sub in &mut task.subtasks {
        sub.status = Status::Done;
        sub.progress = 1.0;
        sub.duration = "12:34".into();
    }
    engine.tasks = vec![task];

    engine.rerun("rerun").unwrap();
    pump(&mut engine, "rerun");

    let task = engine.task("rerun").unwrap();
    assert_eq!(task.status, Status::Done);
    assert!(task.logs.iter().any(|line| line.text.contains("重新执行")));
    // 已经完成的子任务也重跑了一遍：旧输出被覆盖，旧耗时不再保留。
    for output in &outputs {
        assert_ne!(fs::read(output).unwrap(), "原有输出".as_bytes());
    }
    assert!(
        task.subtasks.iter().all(|sub| sub.status == Status::Done
            && sub.progress == 1.0
            && sub.duration != "12:34")
    );
}

#[test]
fn rerun_and_update_refuse_while_the_task_is_running() {
    let (mut engine, dir) = test_engine("rerun-busy");
    let output = dir.join("busy.mkv");
    let plan = TaskPlan::new(vec![lavfi_job(&output)], Vec::new()).unwrap();
    engine.tasks = vec![plan.into_task(Task::new("busy", "运行中", "队列"), "—")];
    engine.start("busy").unwrap();
    assert!(engine.is_running("busy"));
    assert!(engine.rerun("busy").unwrap_err().contains("已在执行"));
    let draft = TaskDraft::new(dir.to_str().unwrap(), "");
    let update = engine.save_task(&draft, Some("busy"));
    assert!(update.unwrap_err().contains("正在执行"));

    engine.stop("busy");
    pump(&mut engine, "busy");
    assert!(!engine.is_running("busy"));
}

#[test]
fn update_failed_task_keeps_the_id_and_resets_progress() {
    let (mut engine, dir) = test_engine("update-task");
    fs::write(dir.join("a.mkv"), b"video").unwrap();
    let output = dir.join("result");
    let source = dir.to_str().unwrap();
    let mut draft = TaskDraft::new(source, output.to_str().unwrap());
    draft.queue_name = "原任务".into();
    draft.preset = usize::MAX;
    let id = engine.save_task(&draft, None).unwrap();
    let original = engine.store.list_tasks().unwrap().remove(0);
    let snapshot = original.task_form.as_ref().unwrap();
    assert_eq!(snapshot["gui"]["preset"], engine.presets[0].id);
    assert_eq!(snapshot["gui"]["queue_name"], "原任务");
    {
        let task = engine.task_mut(&id).unwrap();
        task.status = Status::Failed;
        for sub in &mut task.subtasks {
            sub.status = Status::Failed;
            sub.progress = 0.4;
        }
    }

    draft.queue_name = "新任务".into();
    engine.save_task(&draft, Some(&id)).unwrap();
    assert_eq!(engine.tasks.len(), 1);
    let task = engine.task(&id).unwrap();
    assert_eq!(task.queue, "新任务");
    assert!(task.title.contains("新任务"));
    assert_eq!(task.status, Status::Queued);
    assert!(
        task.subtasks
            .iter()
            .all(|sub| sub.status == Status::Queued && sub.progress == 0.0)
    );
    let stored = engine.store.list_tasks().unwrap();
    assert_eq!(stored, engine.tasks);
    assert_eq!(
        stored[0].task_form.as_ref().unwrap()["gui"]["queue_name"],
        "新任务"
    );
    assert!(engine.save_task(&draft, Some("missing")).is_err());
}

#[test]
fn update_extract_task_keeps_the_id() {
    let (mut engine, dir) = test_engine("update-extract");
    let source = fixture_with_tracks(&dir.join("clip.mkv"), true);
    let mut draft = ExtractDraft::new(source.to_str().unwrap());
    let id = engine.save_extract_task(&draft, None).unwrap();
    draft.audio = false;
    draft.subtitle = false;
    draft.overwrite = true;
    engine.save_extract_task(&draft, Some(&id)).unwrap();

    assert_eq!(engine.tasks.len(), 1);
    let task = engine.task(&id).unwrap();
    assert_eq!(task.status, Status::Queued);
    assert_eq!(task.commands.len(), 1);
    assert!(
        task.command
            .windows(2)
            .any(|pair| pair[0] == "-map" && pair[1] == "0:0")
    );
    assert!(task.command.contains(&"-y".to_string()));
    assert_eq!(output_names(task), ["clip.v0.mkv"]);
    let stored = engine.store.list_tasks().unwrap();
    assert_eq!(stored, engine.tasks);
    assert_eq!(
        FormSnapshot::from_task_form(stored[0].task_form.as_ref().unwrap()),
        Some(FormSnapshot::Extract(draft))
    );
}

#[test]
fn invalid_edit_preserves_the_saved_plan_and_form() {
    let (mut engine, dir) = test_engine("invalid-edit");
    fs::write(dir.join("a.mkv"), b"video").unwrap();
    let mut draft = TaskDraft::new(dir.to_str().unwrap(), "");
    let id = engine.save_task(&draft, None).unwrap();
    let original = engine.store.list_tasks().unwrap();
    draft.add_subtitle = true;
    assert!(engine.save_task(&draft, Some(&id)).is_err());
    assert_eq!(engine.tasks, original);
    assert_eq!(engine.store.list_tasks().unwrap(), original);
}

#[test]
fn reloading_preserves_live_progress_and_uses_stored_order() {
    let (mut engine, dir) = test_engine("reload-live");
    let plan = TaskPlan::new(vec![lavfi_job(&dir.join("live.mkv"))], Vec::new()).unwrap();
    let idle = Task::new("idle", "等待", "队列");
    engine.store.save_task(&idle).unwrap();
    engine
        .tasks
        .push(plan.into_task(Task::new("live", "执行", "队列"), "—"));
    engine.start("live").unwrap();
    // 模拟上次保存后收到的进度，直到刷新完成才消费后台事件。
    engine.tasks[0].subtasks[0].progress = 0.42;
    engine.reload();
    assert_eq!(engine.tasks[0].id, "idle");
    assert_eq!(engine.tasks[1].id, "live");
    assert_eq!(engine.tasks[1].status, Status::Running);
    assert_eq!(engine.tasks[1].subtasks[0].progress, 0.42);
    engine.close();
}

#[test]
fn failed_snapshot_write_leaves_the_original_task_idle() {
    let (mut engine, dir) = test_engine("snapshot-write-error");
    let output = dir.join("output.mkv");
    let plan = TaskPlan::new(vec![lavfi_job(&output)], Vec::new()).unwrap();
    let task = plan.into_task(Task::new("write-error", "原任务", "队列"), "—");
    engine.store.save_task(&task).unwrap();
    engine.tasks.push(task.clone());

    // 用普通文件占住任务目录，在各平台稳定触发写入失败。
    let tasks = engine.store.dir().join("tasks");
    let backup = engine.store.dir().join("saved-tasks");
    fs::rename(&tasks, &backup).unwrap();
    fs::write(&tasks, []).unwrap();
    let source = dir.join("input.mkv");
    fs::write(&source, []).unwrap();
    let draft = TaskDraft::new(source.to_str().unwrap(), "");
    assert!(
        engine
            .save_task(&draft, Some(&task.id))
            .unwrap_err()
            .contains("保存任务失败")
    );
    assert!(engine.rename(&task.id, "临时名称").is_err());
    assert!(engine.start(&task.id).is_err());
    assert!(engine.rerun(&task.id).is_err());
    engine.drain();
    assert!(!engine.is_running(&task.id));
    assert_eq!(engine.task(&task.id), Some(&task));
    assert!(!output.exists());

    fs::remove_file(&tasks).unwrap();
    fs::rename(&backup, &tasks).unwrap();
    assert_eq!(engine.store.list_tasks().unwrap(), [task]);
}

#[test]
fn editing_a_task_keeps_only_the_new_plan_logs() {
    let (mut engine, dir) = test_engine("edit-plan-logs");
    let source = dir.join("video.mkv");
    fs::write(&source, []).unwrap();
    let mut draft = TaskDraft::new(source.to_str().unwrap(), "");
    draft.add_subtitle = true;
    draft.groups.push(same_name("srt", false));
    let id = engine.save_task(&draft, None).unwrap();
    assert!(
        engine
            .task(&id)
            .unwrap()
            .logs
            .iter()
            .any(|log| log.text.contains("srt"))
    );

    draft.groups[0].suffix = "ass".into();
    engine.save_task(&draft, Some(&id)).unwrap();
    let saved = engine.store.list_tasks().unwrap().remove(0);
    assert_eq!(engine.task(&id), Some(&saved));
    assert!(saved.logs.iter().any(|log| log.text.contains("ass")));
    assert!(!saved.logs.iter().any(|log| log.text.contains("srt")));
}

#[test]
fn relative_task_paths_are_fixed_in_commands_and_forms() {
    let (mut engine, dir) = test_engine("absolute");
    let mut draft = TaskDraft::new("Cargo.toml", "output");
    draft.add_subtitle = true;
    draft.groups.push(SubtitleDraft {
        same_name: false,
        file: "Cargo.toml".into(),
        ..crate::app::empty_subtitle_group()
    });
    let id = engine.save_task(&draft, None).unwrap();
    let task = engine.task(&id).unwrap();
    assert!(otter_ffmpeg::command::input_paths(&task.command).all(|p| p.is_absolute()));
    assert!(std::path::Path::new(&task.outputs[0]).is_absolute());
    let Some(FormSnapshot::Task(form)) =
        FormSnapshot::from_task_form(task.task_form.as_ref().unwrap())
    else {
        panic!("未保存表单")
    };
    assert_eq!(form.source, task.source);
    assert_eq!(form.output, task.output);
    assert!(std::path::Path::new(&form.groups[0].file).is_absolute());
    let mut task = task.clone();
    let input = task.commands[0].iter().position(|arg| arg == "-i").unwrap() + 1;
    task.commands[0][input] = "clip.mkv".into();
    engine.tasks = vec![task];
    assert!(engine.rerun(&id).unwrap_err().contains("相对输入路径"));
    let _ = fs::remove_dir_all(dir);
}

#[cfg(target_os = "linux")]
#[test]
fn directory_task_rejects_non_utf8_inputs_before_saving() {
    use std::os::unix::ffi::OsStrExt;
    let (mut engine, dir) = test_engine("non-utf8");
    fs::write(
        dir.join(std::ffi::OsStr::from_bytes(b"a\xff.mp4")),
        b"video",
    )
    .unwrap();
    let draft = TaskDraft::new(dir.to_str().unwrap(), "");
    assert!(
        engine
            .save_task(&draft, None)
            .unwrap_err()
            .contains("UTF-8")
    );
    assert!(engine.tasks.is_empty());
}
