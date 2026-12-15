use std::{collections::BTreeMap, fs, io};

use crate::git;

const LANE_COLORS: [u8; 5] = [36, 32, 33, 34, 35];

type DisplaySegment = (Option<usize>, String);

pub(super) fn list_stacks() -> Result<(), String> {
    let worktree = git::run_git_output(&["rev-parse", "--is-inside-work-tree"])?;
    if !worktree.status.success() || String::from_utf8_lossy(&worktree.stdout).trim() != "true" {
        return Err("not inside a Git working tree; run `butter ls` from a checkout".to_owned());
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
    crate::stack::validate_state(&state)?;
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

    let mut children: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for edge in &state.edges {
        children.entry(&edge.parent).or_default().push(&edge.child);
    }
    let trunk_children = children
        .get(state.trunk.as_str())
        .cloned()
        .unwrap_or_default();
    let mut stacks = Vec::new();
    for root in trunk_children {
        let mut chain = vec![root];
        let mut branch = root;
        while let Some(next) = children.get(branch).and_then(|branches| branches.first()) {
            chain.push(*next);
            branch = next;
        }
        stacks.push(chain);
    }
    let mut lines: Vec<Vec<DisplaySegment>> = Vec::new();
    for (lane, chain) in stacks.iter().enumerate() {
        for branch in chain.iter().rev() {
            let mut row = Vec::new();
            for previous_lane in 0..lane {
                row.push((Some(previous_lane), "│ ".to_owned()));
            }
            row.push((
                Some(lane),
                get_marker(current_ref.as_deref(), branch).to_owned(),
            ));
            let padding = (stacks.len() - lane - 1) * 2;
            row.push((
                Some(lane),
                format!(" {}{}", " ".repeat(padding), get_short_branch_name(branch)),
            ));
            lines.push(row);
        }
    }
    let mut trunk = vec![(
        None,
        format!(
            "{}{}",
            get_marker(current_ref.as_deref(), &state.trunk),
            if stacks.len() == 1 { " " } else { "" }
        ),
    )];
    for lane in 1..stacks.len() {
        trunk.push((
            Some(lane),
            if lane + 1 == stacks.len() {
                "─┘ ".to_owned()
            } else {
                "─┴".to_owned()
            },
        ));
    }
    trunk.push((None, get_short_branch_name(&state.trunk).to_owned()));
    lines.push(trunk);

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
    Ok(())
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
