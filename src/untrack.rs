use std::{fs, io, path::Path};

use crate::{
    git,
    stack::{self, Inventory, StackState},
    store,
};

const LOCK: &str = "butter-stacks.lock";
const USAGE: &str = "Usage: bs untrack [<branch> | --missing] [--dry-run]";
type Result<T> = std::result::Result<T, String>;

pub(super) enum Selection {
    Missing,
    Current,
    Named(String),
}

pub(super) fn parse_args(args: &[String]) -> Result<(Selection, bool)> {
    let mut selection = Selection::Current;
    let mut dry_run = false;
    let mut words = args.iter();
    while let Some(word) = words.next() {
        match word.as_str() {
            "--dry-run" if !dry_run => dry_run = true,
            "--missing" if matches!(selection, Selection::Current) => {
                selection = Selection::Missing
            }
            "--" if matches!(selection, Selection::Current) && words.len() == 1 => {
                selection = Selection::Named(format!("refs/heads/{}", words.next().unwrap()));
            }
            name if !name.starts_with('-') && matches!(selection, Selection::Current) => {
                selection = Selection::Named(format!("refs/heads/{name}"));
            }
            _ => return Err(USAGE.into()),
        }
    }
    Ok((selection, dry_run))
}

fn current_branch() -> Result<Option<String>> {
    let out = git::run_git_output(&["symbolic-ref", "--quiet", "--no-recurse", "HEAD"])?;
    match out.status.code() {
        Some(0) => String::from_utf8(out.stdout)
            .map(|name| Some(name.trim_end_matches(['\r', '\n']).to_owned()))
            .map_err(|_| "invalid current branch".into()),
        Some(1) => Ok(None),
        _ => Err("could not inspect HEAD".into()),
    }
}

fn plan_untrack(
    state: &StackState,
    inventory: &Inventory,
    selection: &Selection,
    current: Option<&str>,
    occupied: &[Vec<u8>],
) -> Result<Vec<String>> {
    let branch = match selection {
        Selection::Missing if inventory.blockers.is_empty() => {
            return Ok(inventory.missing.clone());
        }
        Selection::Missing => return Err(stack::missing_advice(state, inventory, occupied)),
        Selection::Current => current.ok_or("detached HEAD; specify a tracked leaf")?,
        Selection::Named(name) => name,
    };
    if branch == state.trunk {
        return Err("cannot untrack the trunk".into());
    }
    if !inventory.tips.contains_key(branch) {
        return Err("expected a live tracked branch; inspect `bs ls`".into());
    }
    let children: Vec<_> = state
        .children(branch)
        .iter()
        .map(|edge| edge.child.clone())
        .collect();
    if !children.is_empty() {
        let advice = if children
            .iter()
            .any(|child| inventory.missing.contains(child))
        {
            stack::missing_advice(state, inventory, occupied)
        } else {
            "If intended, untrack the live leaves first.".into()
        };
        return Err(format!(
            "Cannot untrack a branch with saved children:\n{}{advice}",
            stack::bullets(&children)
        ));
    }
    Ok(vec![branch.to_owned()])
}

fn check_operations(common: &Path) -> Result<()> {
    crate::create::ensure_no_operation_files()?;
    let mut dirs = vec![common.to_owned()];
    match fs::read_dir(common.join("worktrees")) {
        Ok(entries) => {
            for entry in entries {
                dirs.push(entry.map_err(|e| e.to_string())?.path());
            }
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(format!("cannot inspect worktrees: {e}")),
    }
    for dir in dirs {
        crate::create::ensure_no_other_operation(&dir)?;
        if dir
            .join("rebase-merge")
            .try_exists()
            .map_err(|e| e.to_string())?
        {
            return Err("a worktree has a rebase in progress; finish recovery first".into());
        }
    }
    Ok(())
}

pub(super) fn occupied_branches(allow_current: bool) -> Result<Vec<Vec<u8>>> {
    let out = git::run_git_output(&["worktree", "list", "--porcelain", "-z"])?;
    if !out.status.success() || !out.stderr.is_empty() || !out.stdout.starts_with(b"worktree ") {
        return Err("cannot inspect worktrees".into());
    }
    let mut allowed = if allow_current {
        current_branch()?
    } else {
        None
    };
    let mut occupied = Vec::new();
    for field in out.stdout.split(|byte| *byte == 0) {
        if let Some(branch) = field.strip_prefix(b"branch ") {
            if allowed.as_deref().map(str::as_bytes) == Some(branch) {
                allowed = None;
            } else {
                occupied.push(branch.to_owned());
            }
        }
    }
    Ok(occupied)
}

pub(super) fn run(args: &[String], invocation: &crate::Invocation) -> Result<()> {
    let (selection, dry_run) = parse_args(args)?;
    git::require_supported_version()?;
    if git::run_git(&["rev-parse", "--is-inside-work-tree"])?.trim() != "true" {
        return Err("run `bs untrack` from a Git working tree".into());
    }
    let (common, path) = stack::get_state_paths()?;
    if common.join(LOCK).try_exists().map_err(|e| e.to_string())? {
        return Err("another butter metadata update is in progress (lock exists)".into());
    }
    let original =
        fs::read(&path).map_err(|e| format!("cannot read stack metadata: {e}; check `bs init`"))?;
    let state = stack::parse_state(&original)?;
    let build_plan = || {
        check_operations(&common)?;
        let inventory = stack::inventory(&state)?;
        let occupied = occupied_branches(
            !matches!(selection, Selection::Missing) || !inventory.blockers.is_empty(),
        )?;
        let current = if matches!(selection, Selection::Current) {
            current_branch()?
        } else {
            None
        };
        let selected = plan_untrack(
            &state,
            &inventory,
            &selection,
            current.as_deref(),
            &occupied,
        )?;
        if let Some(held) = selected
            .iter()
            .find(|name| occupied.iter().any(|branch| branch == name.as_bytes()))
        {
            return Err(format!(
                "branch `{held}` is in use by a worktree; inspect `git worktree list` first"
            ));
        }
        Ok::<_, String>(selected)
    };
    let selected = build_plan()?;
    if selected.is_empty() {
        if dry_run || !invocation.quiet {
            println!("No missing tracked branches.");
        }
        return Ok(());
    }
    let mut retained = state.clone();
    retained
        .edges
        .retain(|edge| !selected.contains(&edge.child));
    stack::validate_graph(&retained)?;
    if !dry_run {
        let desired = stack::serialize_state(&retained);
        store::transact(
            &common,
            &path,
            LOCK,
            Some(&original),
            desired.as_bytes(),
            || {
                if build_plan()? != selected
                    || fs::read(&path).map_err(|e| e.to_string())? != original
                {
                    return Err("tracking or branch selection changed; rerun `bs ls`".into());
                }
                Ok(())
            },
        )?;
    }
    let heading = if dry_run {
        "Would untrack"
    } else {
        "Untracked"
    };
    if dry_run || !invocation.quiet {
        print!("{heading}:\n{}", stack::bullets(&selected));
    }
    Ok(())
}
