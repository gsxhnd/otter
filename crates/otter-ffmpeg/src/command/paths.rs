use std::collections::HashSet;
use std::path::{Path, PathBuf};

use super::{PlannedJob, output_arg_index};

/// 使用真实父路径比较尚未生成的输出，已有文件另外按文件身份比较硬链接。
pub(crate) fn path_key(path: &Path) -> std::io::Result<PathBuf> {
    let path = std::path::absolute(path)?;
    if let Ok(resolved) = path.canonicalize() {
        return Ok(resolved);
    }
    match (path.parent(), path.file_name()) {
        (Some(parent), Some(name)) => Ok(path_key(parent)?.join(name)),
        _ => Ok(path),
    }
}

pub fn check_output<'a>(
    output: &Path,
    inputs: impl IntoIterator<Item = &'a Path>,
) -> Result<(), String> {
    let output_key = path_key(output).map_err(|e| e.to_string())?;
    let exists = output.exists();
    for input in inputs {
        let input_key = path_key(input).map_err(|e| e.to_string())?;
        if input_key == output_key
            || (exists && same_file::is_same_file(input, output).unwrap_or(false))
        {
            return Err(format!("输出与输入是同一个文件：{}", output.display()));
        }
    }
    Ok(())
}

pub fn input_paths(argv: &[String]) -> impl Iterator<Item = &Path> {
    argv.windows(2)
        .filter(|pair| matches!(pair[0].as_str(), "-i" | "-attach"))
        .map(|pair| Path::new(&pair[1]))
}

/// 命令和任务 JSON 都使用 UTF-8，禁止用替换字符构造实际执行的文件名。
pub fn path_text(path: &Path) -> Result<&str, String> {
    path.to_str().ok_or_else(|| {
        format!(
            "文件路径不是有效的 UTF-8，请重命名后重试：{}",
            path.display()
        )
    })
}

/// 对尚不存在的输出也采用保守的跨平台比较，实际写入仍保留原名。
fn output_key(path: &Path) -> Result<String, String> {
    use unicode_normalization::UnicodeNormalization;

    let key = path_key(path).map_err(|e| e.to_string())?;
    Ok(path_text(&key)?
        .nfc()
        .flat_map(char::to_lowercase)
        .nfc()
        .collect())
}

/// 旧快照可能在其他文件系统上生成；重跑授权不能让同批输出互相覆盖。
pub fn check_snapshot_outputs(outputs: &[String]) -> Result<(), String> {
    let mut used = HashSet::new();
    for output in outputs {
        if !used.insert(output_key(Path::new(output))?) {
            return Err(format!("任务输出路径冲突，请修改任务后重试：{output}"));
        }
    }
    Ok(())
}

pub fn finish_plan(jobs: &mut [PlannedJob]) -> Result<(), String> {
    let mut used = HashSet::new();
    for job in jobs.iter_mut() {
        if job.argv.is_empty() && !job.notes.is_empty() {
            return Err(job.notes.join("；"));
        }
        let output = &job.output;
        path_text(output)?;
        let parent = output.parent().unwrap_or_else(|| Path::new("."));
        let stem = output.file_stem().unwrap_or_default().to_string_lossy();
        let suffix = output
            .extension()
            .map(|ext| format!(".{}", ext.to_string_lossy()))
            .unwrap_or_default();
        let mut candidate = output.clone();
        let mut count = 1;
        while !used.insert(output_key(&candidate)?) {
            count += 1;
            candidate = parent.join(format!("{stem}-{count}{suffix}"));
        }
        let index = output_arg_index(&job.argv);
        let Some(argument) = job.argv.get_mut(index) else {
            return Err(format!("缺少输出参数：{}", job.output.display()));
        };
        *argument = path_text(&candidate)?.to_owned();
        job.output = candidate;
    }
    let inputs: HashSet<&Path> = jobs.iter().flat_map(|job| input_paths(&job.argv)).collect();
    let keys: HashSet<PathBuf> = inputs
        .iter()
        .map(|path| path_key(path))
        .collect::<Result<_, _>>()
        .map_err(|e| e.to_string())?;
    for job in jobs.iter() {
        let key = path_key(&job.output).map_err(|e| e.to_string())?;
        if keys.contains(&key) {
            return Err(format!("输出与输入是同一个文件：{}", job.output.display()));
        }
        if job.output.exists() {
            check_output(&job.output, inputs.iter().copied())?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn equivalent_unicode_names_are_disambiguated_before_writing() {
        let dir = crate::test_support::temp_dir("unicode-outputs");
        let mut jobs = ["Café.mkv", "Cafe\u{301}.mkv"].map(|name| PlannedJob {
            argv: vec!["ffmpeg".into(), name.into()],
            output: dir.join(name),
            label: String::new(),
            notes: Vec::new(),
        });
        let old = jobs.each_ref().map(|job| job.output.display().to_string());
        assert!(check_snapshot_outputs(&old).is_err());
        finish_plan(&mut jobs).unwrap();
        assert_eq!(jobs[1].output, dir.join("Cafe\u{301}-2.mkv"));
        assert_eq!(Path::new(&jobs[1].argv[1]), jobs[1].output);
    }

    #[cfg(unix)]
    #[test]
    fn rejects_non_utf8_paths() {
        use std::os::unix::ffi::OsStrExt;
        assert!(path_text(Path::new(std::ffi::OsStr::from_bytes(b"a\xff.mkv"))).is_err());
    }
}
