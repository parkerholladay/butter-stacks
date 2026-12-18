use std::{fs, io, path::Path};

use crate::{
    CliResult as Result, Diagnostic, git,
    stack::{self, Inventory, StackState},
    store, warning,
};

const LOCK: &str = "butter-stacks.lock";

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
            _ => {
                return Err(Diagnostic::usage(
                    "bs untrack [<branch> | --missing] [--dry-run]",
                ));
            }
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
        Selection::Current => {
            current.ok_or_else(|| warning("detached HEAD").text("; specify a tracked leaf"))?
        }
        Selection::Named(name) => name,
    };
    if branch == state.trunk {
        return Err(warning("cannot untrack the trunk"));
    }
    if !inventory.tips.contains_key(branch) {
        return Err(warning("expected a live tracked branch").inspect("bs ls"));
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
            Diagnostic::advice("If intended, untrack the live leaves first.")
        };
        return Err(stack::branch_warning(
            "Cannot untrack a branch with saved children:",
            &children,
        )
        .append(advice));
    }
    Ok(vec![branch.to_owned()])
}

pub(super) fn worktree_dirs(common: &Path) -> Result<Vec<std::path::PathBuf>> {
    let mut dirs = vec![common.to_owned()];
    match fs::read_dir(common.join("worktrees")) {
        Ok(entries) => {
            for entry in entries {
                dirs.push(entry.map_err(|e| e.to_string())?.path());
            }
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(format!("cannot inspect worktrees: {e}").into()),
    }
    Ok(dirs)
}

pub(super) fn check_operations(common: &Path) -> Result<()> {
    crate::create::ensure_no_operation_files()?;
    for dir in worktree_dirs(common)? {
        crate::create::ensure_no_other_operation(&dir)?;
        if dir
            .join("rebase-merge")
            .try_exists()
            .map_err(|e| e.to_string())?
        {
            return Err(
                warning("a worktree has a rebase in progress").text("; finish recovery first")
            );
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
        return Err(warning("run")
            .text(" ")
            .command("bs untrack")
            .text(" from a Git working tree"));
    }
    let (common, path) = stack::get_state_paths()?;
    if common.join(LOCK).try_exists().map_err(|e| e.to_string())? {
        return Err(store::locked());
    }
    let original = fs::read(&path).map_err(stack::read_error)?;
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
            return Err(warning(format!("branch `{held}` is in use by a worktree"))
                .inspect("git worktree list")
                .text(" first"));
        }
        Ok::<_, Diagnostic>(selected)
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
            invocation.stderr(),
            || {
                if build_plan()? != selected
                    || fs::read(&path).map_err(|e| e.to_string())? != original
                {
                    return Err(warning("tracking or branch selection changed")
                        .text("; rerun ")
                        .command("bs ls"));
                }
                Ok(())
            },
        )?;
    }
    let heading = if dry_run {
        invocation.stdout().bold("Would untrack")
    } else {
        "Untracked".to_owned()
    };
    if dry_run || !invocation.quiet {
        print!("{heading}:\n{}", stack::bullets(&selected));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{Inventory, Selection, StackState, parse_args, plan_untrack};
    use crate::{git::BranchTip, stack::Edge};

    const MAIN: &str = "refs/heads/main";
    const BASE: &str = "refs/heads/base";
    const TOP: &str = "refs/heads/it's-top";

    fn make_chain(missing: &[&str], blockers: &[&str]) -> (StackState, Inventory) {
        let state = StackState {
            trunk: MAIN.into(),
            edges: [(BASE, MAIN), (TOP, BASE)]
                .into_iter()
                .map(|(child, parent)| Edge {
                    child: child.into(),
                    parent: parent.into(),
                    cutoff: "cutoff".into(),
                })
                .collect(),
        };
        let tips = [MAIN, BASE, TOP]
            .into_iter()
            .filter(|name| !missing.contains(name))
            .map(|name| {
                let tip = BranchTip {
                    reference: name.into(),
                    oid: "tip".into(),
                };
                (name.into(), tip)
            })
            .collect();
        let inventory = Inventory {
            tips,
            missing: missing.iter().copied().map(String::from).collect(),
            blockers: blockers.iter().copied().map(String::from).collect(),
        };
        (state, inventory)
    }

    #[test]
    fn selects_only_the_current_or_named_live_leaf_before_the_worktree_veto() {
        let (state, inventory) = make_chain(&[], &[]);
        let occupied = [TOP.as_bytes().to_vec()];

        let plan =
            |selection, current| plan_untrack(&state, &inventory, &selection, current, &occupied);

        assert_eq!(plan(Selection::Current, Some(TOP)).unwrap(), [TOP]);
        assert_eq!(plan(Selection::Named(TOP.into()), None).unwrap(), [TOP]);
        assert!(plan(Selection::Missing, None).unwrap().is_empty());
        for (current, problem) in [
            (None, "detached HEAD"),
            (Some(MAIN), "cannot untrack the trunk"),
            (Some("refs/heads/other"), "expected a live tracked branch"),
            (Some(BASE), "untrack the live leaves first"),
        ] {
            let error = plan(Selection::Current, current).unwrap_err();
            assert!(error.to_string().contains(problem), "{error}");
        }
    }

    #[test]
    fn preserves_missing_order_and_distinguishes_saved_children_from_live_leaves() {
        let (state, inventory) = make_chain(&[TOP, BASE], &[]);

        let selected = plan_untrack(&state, &inventory, &Selection::Missing, None, &[]).unwrap();

        assert_eq!(selected, [TOP, BASE]);

        let (state, inventory) = make_chain(&[TOP], &[]);
        let plan = |name: &str| {
            plan_untrack(
                &state,
                &inventory,
                &Selection::Named(name.into()),
                None,
                &[],
            )
            .unwrap_err()
            .to_string()
        };

        let error = plan(BASE);

        assert!(error.contains("saved children:\n  - it's-top\n"), "{error}");
        assert!(error.contains("bs untrack --missing --dry-run"), "{error}");
        assert!(plan(TOP).contains("expected a live tracked branch"));
    }

    #[test]
    fn quotes_a_blocking_leaf_but_withholds_cleanup_advice_for_occupied_branches() {
        let (state, inventory) = make_chain(&[BASE], &[TOP]);
        let rejection = |occupied: &[Vec<u8>]| {
            plan_untrack(&state, &inventory, &Selection::Missing, None, occupied)
                .unwrap_err()
                .to_string()
        };

        let error = rejection(&[]);

        assert!(error.contains("Live descendants block cleanup:\n  - it's-top\n"));
        assert!(
            error.contains(r"bs untrack --dry-run -- 'it'\''s-top'"),
            "{error}"
        );
        for (held, name) in [(BASE, "base"), (TOP, "it's-top")] {
            let error = rejection(&[held.as_bytes().to_vec()]);
            assert!(
                error.contains(&format!("worktree conflict for `{name}`")),
                "{error}"
            );
            assert!(!error.contains("bs untrack"), "{error}");
        }
    }

    #[test]
    fn distinguishes_current_missing_and_literal_branch_targets() {
        use Selection::*;
        for (input, expected, preview) in [
            ("", Current, false),
            ("--dry-run", Current, true),
            ("--missing", Missing, false),
            ("--missing --dry-run", Missing, true),
            ("--dry-run --missing", Missing, true),
            ("api --dry-run", Named("refs/heads/api".into()), true),
            ("-- help", Named("refs/heads/help".into()), false),
            (
                "--dry-run -- --missing",
                Named("refs/heads/--missing".into()),
                true,
            ),
        ] {
            let args = input
                .split_whitespace()
                .map(String::from)
                .collect::<Vec<_>>();

            let (selection, dry_run) = parse_args(&args).unwrap();

            assert_eq!(dry_run, preview, "{input}");
            match (selection, expected) {
                (Current, Current) | (Missing, Missing) => {}
                (Named(actual), Named(name)) => assert_eq!(actual, name),
                _ => panic!("wrong selection for {input}"),
            }
        }
    }

    #[test]
    fn rejects_repeated_flags_and_multiple_or_incomplete_targets() {
        for input in [
            "api web",
            "--missing api",
            "api --missing",
            "--missing --missing",
            "--dry-run --dry-run",
            "--refresh",
            "--",
            "-- api web",
            "--missing -- api",
        ] {
            let args = input
                .split_whitespace()
                .map(String::from)
                .collect::<Vec<_>>();

            assert!(parse_args(&args).is_err(), "{input}");
        }
    }
}
