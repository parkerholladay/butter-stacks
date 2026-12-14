use std::{fs, io};

use crate::git;

const LANE_COLORS: [u8; 5] = [36, 32, 33, 34, 35];

type DisplaySegment = (Option<usize>, String);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ListStyle {
    Long,
    Compact,
}

pub(super) enum ListArgs {
    Help,
    Run(ListStyle),
}

pub(super) fn usage() -> &'static str {
    "Usage: bs ls [--long]\n\nList tracked stacks. --long includes commit details.\n"
}

pub(super) fn parse_args(args: &[String]) -> Result<ListArgs, String> {
    if args.is_empty() {
        return Ok(ListArgs::Run(ListStyle::Compact));
    }
    if args == ["--help"] || args == ["-h"] {
        return Ok(ListArgs::Help);
    }
    if args == ["--long"] {
        return Ok(ListArgs::Run(ListStyle::Long));
    }
    Err(format!(
        "invalid ls arguments; run `{}` for usage",
        "bs ls --help"
    ))
}

pub(super) fn list_stacks(style: ListStyle) -> Result<(), String> {
    let worktree = git::run_git_output(&["rev-parse", "--is-inside-work-tree"])?;
    if !worktree.status.success() || String::from_utf8_lossy(&worktree.stdout).trim() != "true" {
        return Err("not inside a Git working tree; run `bs ls` from a checkout".to_owned());
    }

    let (_, state_path) = crate::stack::get_state_paths()?;
    let bytes = match fs::read(&state_path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            println!("No tracked stacks.");
            return Ok(());
        }
        Err(error) => return Err(format!("could not read tracked stacks metadata: {error}")),
    };
    let state = crate::stack::parse_state(&bytes)?;
    let inspection = crate::stack::inspect_state(&state)?;
    if state.edges.is_empty() {
        println!("No tracked stacks.");
        return Ok(());
    }

    let attached = git::run_git_output(&["symbolic-ref", "--quiet", "HEAD"])?;
    let current_ref = if attached.status.success() {
        Some(
            String::from_utf8(attached.stdout)
                .map_err(|error| format!("Git returned invalid text: {error}"))?
                .trim_end_matches(['\r', '\n'])
                .to_owned(),
        )
    } else if attached.status.code() == Some(1) {
        None
    } else {
        return Err(format!(
            "could not resolve current local branch: {}",
            String::from_utf8_lossy(&attached.stderr).trim()
        ));
    };

    // Reverse a right-first walk so each parent joins its children below them.
    let mut pending = vec![(&state.trunk, None)];
    let mut rows = Vec::new();
    let mut width = 1;
    while let Some((branch, cutoff)) = pending.pop() {
        let children = state.children(branch);
        rows.push((branch, cutoff, children.len()));
        pending.extend(
            children
                .into_iter()
                .map(|edge| (&edge.child, Some(&edge.cutoff))),
        );
        width = width.max(pending.len());
    }
    let mut stale_paths = Vec::new();
    let mut lines: Vec<Vec<DisplaySegment>> = Vec::new();
    let mut prefix = Vec::new();
    for (branch, cutoff, children) in rows.into_iter().rev() {
        let lane = prefix.len() - children;
        prefix.truncate(lane);
        let color = cutoff.map(|_| lane);
        let mut row = prefix.clone();
        row.push((color, get_marker(current_ref.as_deref(), branch).to_owned()));
        for offset in 1..children {
            row.push((
                Some(lane + offset),
                if offset + 1 == children {
                    "─┘"
                } else {
                    "─┴"
                }
                .to_owned(),
            ));
        }
        let padding = " ".repeat((width - lane - children.max(1)) * 2);
        row.push((
            color,
            format!(" {padding}{}", get_short_branch_name(branch)),
        ));
        lines.push(row);
        let Some(cutoff) = cutoff else { continue };
        if children == 0 {
            stale_paths.push(Vec::new());
        }
        if inspection.stale.contains(branch) {
            stale_paths
                .last_mut()
                .expect("a leaf starts each path")
                .push(get_short_branch_name(branch));
        } else if style == ListStyle::Long {
            for (oid, subject) in get_branch_commits(cutoff, branch)? {
                let mut detail = prefix.clone();
                detail.push((color, format!("│ {}", " ".repeat((width - lane - 1) * 2))));
                detail.push((None, format_commit_detail(&oid, &subject)));
                lines.push(detail);
            }
        }
        prefix.push((color, "│ ".to_owned()));
    }
    let mut warnings = Vec::new();
    for affected in stale_paths {
        if let Some(branch) = affected.first() {
            let quoted = crate::nav::bash_quote(branch);
            warnings.push(format!(
                "missing or unreachable cutoff for {}; run bs track --refresh {quoted}",
                affected.join(", ")
            ));
        }
    }

    let use_color = crate::terminal::supports_color();
    for line in lines {
        for (lane, segment) in line {
            if use_color {
                if let Some(lane) = lane {
                    print!(
                        "\x1b[{}m{segment}\x1b[0m",
                        LANE_COLORS[lane % LANE_COLORS.len()]
                    );
                } else {
                    print!("{segment}");
                }
            } else {
                print!("{segment}");
            }
        }
        println!();
    }
    if !warnings.is_empty() {
        return Err(format!(
            "stale tracked stacks metadata: {}",
            warnings.join("\n")
        ));
    }
    Ok(())
}

fn get_branch_commits(cutoff: &str, branch: &str) -> Result<Vec<(String, String)>, String> {
    let range = format!("{cutoff}..{branch}");
    let output = git::run_git_output(&[
        "--no-pager",
        "log",
        "--no-color",
        "--no-decorate",
        "--no-notes",
        "--no-show-signature",
        "--no-patch",
        "--topo-order",
        "--encoding=UTF-8",
        "-z",
        "--format=%h%x09%s",
        &range,
        "--",
    ])?;
    if !output.status.success() {
        return Err(format!(
            "could not list commits for {}: {}",
            get_short_branch_name(branch),
            sanitize_text(&String::from_utf8_lossy(&output.stderr))
        ));
    }
    parse_commit_records(&output.stdout).map_err(|_| {
        format!(
            "invalid commit history output for branch {}",
            get_short_branch_name(branch)
        )
    })
}

fn parse_commit_records(bytes: &[u8]) -> Result<Vec<(String, String)>, &'static str> {
    if bytes.is_empty() {
        return Ok(Vec::new());
    }
    if bytes.last() != Some(&0) {
        return Err("missing final NUL");
    }

    bytes[..bytes.len() - 1]
        .split(|byte| *byte == 0)
        .map(|record| {
            if record.is_empty() {
                return Err("empty record");
            }
            let tab = record
                .iter()
                .position(|byte| *byte == b'\t')
                .ok_or("missing subject delimiter")?;
            let oid = &record[..tab];
            if !(4..=64).contains(&oid.len()) || !oid.iter().all(u8::is_ascii_hexdigit) {
                return Err("invalid abbreviated object ID");
            }

            Ok((
                String::from_utf8_lossy(oid).into_owned(),
                sanitize_text(&String::from_utf8_lossy(&record[tab + 1..])),
            ))
        })
        .collect()
}

fn sanitize_text(text: &str) -> String {
    text.chars()
        .map(|character| {
            if character.is_control() {
                format!("\\u{{{:x}}}", character as u32)
            } else {
                character.to_string()
            }
        })
        .collect()
}

fn format_commit_detail(oid: &str, subject: &str) -> String {
    if subject.is_empty() {
        oid.to_owned()
    } else {
        format!("{oid} {subject}")
    }
}

fn get_marker(current_ref: Option<&str>, branch: &str) -> &'static str {
    if current_ref == Some(branch) {
        "◉"
    } else {
        "◯"
    }
}

fn get_short_branch_name(reference: &str) -> &str {
    reference.strip_prefix("refs/heads/").unwrap_or(reference)
}

#[cfg(test)]
mod tests {
    use super::{format_commit_detail, parse_commit_records};

    #[test]
    fn parse_commit_records_preserves_framing_and_sanitizes_subject_bytes() {
        let records = b"abc123\tbad\xff\ttext\0def456\t\0";
        let parsed = parse_commit_records(records).unwrap();
        assert_eq!(parsed[0].0, "abc123");
        assert_eq!(parsed[0].1, "bad\u{fffd}\\u{9}text");
        assert_eq!(parsed[1], ("def456".to_owned(), String::new()));
        assert_eq!(format_commit_detail(&parsed[1].0, &parsed[1].1), "def456");
    }

    #[test]
    fn parse_commit_records_rejects_malformed_git_framing_and_ids() {
        for records in [
            &b"abc123\tsubject"[..],
            b"abc123subject\0",
            b"abc123\tsubject\0\0",
            b"ab\x1b123\tsubject\0",
            b"ghij\tsubject\0",
            b"abc\tsubject\0",
            b"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\tsubject\0",
        ] {
            assert!(parse_commit_records(records).is_err(), "{records:?}");
        }
        assert!(parse_commit_records(b"").unwrap().is_empty());

        let full_oid_record = format!("{}\tsubject\0", "a".repeat(64));
        let parsed = parse_commit_records(full_oid_record.as_bytes()).unwrap();
        assert_eq!(parsed[0].0.len(), 64);
    }
}
