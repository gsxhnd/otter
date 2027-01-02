const FORBIDDEN_ADVANCE_OPTIONS: &[&str] = &[
    "-i",
    "-y",
    "-stdin",
    "-progress",
    "-L",
    "-h",
    "-?",
    "-help",
    "--help",
    "-version",
    "-buildconf",
    "-formats",
    "-muxers",
    "-demuxers",
    "-devices",
    "-codecs",
    "-decoders",
    "-encoders",
    "-bsfs",
    "-protocols",
    "-filters",
    "-pix_fmts",
    "-layouts",
    "-sample_fmts",
    "-dispositions",
    "-colors",
    "-sources",
    "-sinks",
    "-hwaccels",
    "-report",
    "-print_graphs_file",
    "-vstats",
    "-vstats_file",
    "-sdp_file",
];

const FLAG_ONLY_ADVANCE_OPTIONS: &[&str] = &[
    "-an",
    "-vn",
    "-sn",
    "-dn",
    "-shortest",
    "-bitexact",
    "-copyinkf",
    "-autorotate",
    "-autoscale",
    "-stats",
    "-nostats",
    "-qphist",
    "-psnr",
    "-re",
];

/// 解析高级参数文本：支持单/双引号和反斜杠转义，不展开变量，不经 shell。
pub fn parse_advance(raw: &str) -> Result<Vec<String>, String> {
    let mut args = Vec::new();
    let mut current = String::new();
    let mut in_single = false;
    let mut in_double = false;
    let mut has_token = false;
    let mut chars = raw.chars().peekable();
    while let Some(ch) = chars.next() {
        if in_single {
            if ch == '\'' {
                in_single = false;
            } else {
                current.push(ch);
            }
            continue;
        }
        if ch == '\\' {
            // 只消费明确的转义；路径分隔符、UNC 前缀和滤镜的反斜杠原样保留。
            let next = chars.peek().copied();
            let escape = match next {
                Some('"') => true,
                Some('\\') => !current.is_empty() && !current.ends_with('='),
                Some(c) => !in_double && (c == '\'' || c.is_whitespace()),
                None => false,
            };
            current.push(if escape {
                chars.next().unwrap_or(ch)
            } else {
                ch
            });
            has_token = true;
            continue;
        }
        match ch {
            '"' => {
                in_double = !in_double;
                has_token = true;
            }
            '\'' if !in_double => {
                in_single = true;
                has_token = true;
            }
            c if !in_double && c.is_whitespace() => {
                if has_token {
                    args.push(std::mem::take(&mut current));
                    has_token = false;
                }
            }
            c => {
                current.push(c);
                has_token = true;
            }
        }
    }
    if in_single || in_double {
        return Err("高级参数引号未闭合".into());
    }
    if has_token {
        args.push(current);
    }
    validate_advance_args(&args)?;
    Ok(args)
}

fn validate_advance_args(args: &[String]) -> Result<(), String> {
    for (index, arg) in args.iter().enumerate() {
        if FORBIDDEN_ADVANCE_OPTIONS.contains(&arg.as_str())
            || arg == "-dump_attachment"
            || arg.starts_with("-dump_attachment:")
        {
            return Err(format!("高级参数不允许使用 {arg}"));
        }
        if arg.starts_with('-') {
            continue;
        }
        let previous_is_option = index > 0 && args[index - 1].starts_with('-');
        let previous_is_flag =
            index > 0 && FLAG_ONLY_ADVANCE_OPTIONS.contains(&args[index - 1].as_str());
        if index == 0 || !previous_is_option || previous_is_flag {
            return Err(format!("高级参数不能包含额外输出文件: {arg}"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_drive_paths_unc_and_explicit_escapes() {
        for (raw, expected) in [
            (
                r#"-passlogfile "D:\My Videos\logs\encode""#,
                r"D:\My Videos\logs\encode",
            ),
            (r"-passlogfile D:\Videos\logs", r"D:\Videos\logs"),
            (r"-passlogfile \\server\share\logs", r"\\server\share\logs"),
            (r#"-passlogfile "D:\\Videos\\logs""#, r"D:\Videos\logs"),
            (r#"-metadata "title=\"hello\"""#, r#"title="hello""#),
            (r"-metadata title=two\ words", "title=two words"),
            (r"-vf scale=min(1280\,iw):-2", r"scale=min(1280\,iw):-2"),
        ] {
            assert_eq!(parse_advance(raw).unwrap()[1], expected);
        }
    }
}
