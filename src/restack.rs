use std::{
    fs,
    path::{Path, PathBuf},
};

use crate::{
    git::{self, run_git},
    nav,
    stack::{self, Edge, StackState},
    store,
};

mod checkout;
mod sync;

type Result<T> = std::result::Result<T, String>;

fn short(reference: &str) -> &str {
    reference.strip_prefix("refs/heads/").unwrap_or(reference)
}

fn current() -> Result<String> {
    run_git(&["symbolic-ref", "--quiet", "--no-recurse", "HEAD"])
        .map(|name| name.trim_end_matches(['\r', '\n']).to_owned())
        .map_err(|_| "switch to a tracked branch before restacking".into())
}

fn load() -> Result<StackState> {
    let (_, path) = stack::get_state_paths()?;
    let bytes =
        fs::read(path).map_err(|e| format!("cannot read stack metadata: {e}; check `bs init`"))?;
    stack::parse_state(&bytes)
}

pub(super) fn start(command: &str, root: Option<&str>) -> Result<()> {
    checkout::require_clean()?;
    let state = load()?;
    let original = current()?;
    let inspection = stack::inspect_state(&state)?;
    let chain = match (original == state.trunk, root) {
        (true, None) => {
            return Err(format!(
                "on trunk select a stack with `bs {command} --stack <root>`"
            ));
        }
        (false, Some(_)) => return Err("use --stack only from trunk".into()),
        (true, Some(name)) => state
            .chains()
            .into_iter()
            .find(|c| short(&c[0].child) == name)
            .ok_or("unknown stack root; inspect `bs ls`")?,
        (false, None) => state
            .chains()
            .into_iter()
            .find(|c| c.iter().any(|e| e.child == original))
            .ok_or("switch to a tracked branch or run `bs track`")?,
    };
    if command == "sync" {
        return sync::run(&state, &chain, inspection, &original);
    }
    validate_chain(&chain, &inspection)?;
    replay(
        state.clone(),
        &chain,
        Checkout {
            branch: &original,
            landed: None,
        },
    )
}

fn validate_boundaries(chain: &[&Edge], inspection: &stack::Inspection) -> Result<()> {
    for edge in chain {
        let child = short(&edge.child);
        if nav::is_symbolic_branch(&edge.child)? {
            return Err(format!(
                "use a direct branch instead of symbolic ref {child}"
            ));
        }
        if inspection.stale.contains(&edge.child) {
            return Err(format!(
                "stale cutoff for {child}; inspect `bs ls` then run `bs track --refresh {}`",
                nav::bash_quote(child)
            ));
        }
    }
    Ok(())
}

fn validate_chain(chain: &[&Edge], inspection: &stack::Inspection) -> Result<()> {
    validate_boundaries(chain, inspection)?;
    for edge in chain {
        let child = short(&edge.child);
        let tip = &inspection.tips[&edge.child].oid;
        let parent = &inspection.tips[&edge.parent].oid;
        let base = if parent != &edge.cutoff && is_inherited(edge, parent, tip)? {
            parent
        } else {
            &edge.cutoff
        };
        let range = format!("{base}..{tip}");
        if !run_git(&["rev-list", "--merges", "-1", &range, "--"])?.is_empty() {
            return Err(format!(
                "non-linear history on {child}; inspect `git log --graph` and linearize before restacking"
            ));
        }
    }
    Ok(())
}

fn is_inherited(edge: &Edge, parent: &str, tip: &str) -> Result<bool> {
    Ok(git::is_ancestor(&edge.cutoff, parent)? && git::is_ancestor(parent, tip)?)
}

#[derive(Clone, Copy)]
struct Checkout<'a> {
    branch: &'a str,
    landed: Option<&'a str>,
}

fn replay(mut state: StackState, chain: &[&Edge], original: Checkout<'_>) -> Result<()> {
    for edge in chain {
        let parent = git::resolve_reference(&edge.parent)?.oid;
        let tip = git::resolve_reference(&edge.child)?.oid;
        let child = short(&edge.child);
        if parent == edge.cutoff {
            println!("{child} is up to date");
            continue;
        }
        if !is_inherited(edge, &parent, &tip)? {
            if current()? != edge.child {
                checkout::protect_files(&tip, None)?;
                nav::switch_to_branch(&edge.child).map_err(|e| {
                    format!("{e}\nResolve the checkout conflict and rerun `bs restack`.")
                })?;
            }
            checkout::require_clean()?;
            checkout::protect_files(&parent, Some((&edge.cutoff, &tip)))?;
            if current()? != edge.child || git::resolve_reference(&edge.child)?.oid != tip {
                return Err(format!(
                    "checkout changed before replaying {child}. {RECOVERY}"
                ));
            }
            if let Err(error) = run_git(&[
                "-c",
                "advice.mergeConflict=false",
                "rebase",
                "--merge",
                "--no-update-refs",
                "--no-autosquash",
                "--no-autostash",
                "--no-fork-point",
                "--onto",
                &parent,
                &edge.cutoff,
            ]) {
                let dir = rebase_dir()?;
                if !matches_rebase(&dir, edge, &tip, &parent) {
                    return Err(format!(
                        "{error}; inspect `git status` before rerunning `bs restack`"
                    ));
                }
                checkout::record_pause(&dir)?;
                fs::write(dir.join("butter"), marker(original, edge, &tip, &parent))
                    .map_err(|e| format!("could not mark stopped rebase: {e}. {RECOVERY}"))?;
                return Err(stopped(edge, &error));
            }
        }
        finish(&mut state, edge, &parent)?;
    }
    restore(original.branch)
}

const RECOVERY: &str = "Inspect `git status` and handle any outstanding operation with Git. Check `bs ls --long`; use `bs track --refresh` only for stale cutoffs, then rerun `bs restack`.";

fn restore(original: &str) -> Result<()> {
    if current()? != original {
        checkout::require_clean()?;
        checkout::protect_files(&git::resolve_reference(original)?.oid, None)?;
        nav::switch_to_branch(original)?;
    }
    Ok(())
}

fn rebase_dir() -> Result<PathBuf> {
    let dir = run_git(&["rev-parse", "--absolute-git-dir"])?;
    Ok(Path::new(dir.trim_end_matches(['\r', '\n'])).join("rebase-merge"))
}

fn matches_rebase(dir: &Path, edge: &Edge, tip: &str, parent: &str) -> bool {
    [
        ("head-name", edge.child.as_str()),
        ("orig-head", tip),
        ("onto", parent),
    ]
    .iter()
    .all(|(file, expected)| {
        fs::read_to_string(dir.join(file)).is_ok_and(|s| s.trim_end() == *expected)
    })
}

fn marker(original: Checkout<'_>, edge: &Edge, tip: &str, parent: &str) -> String {
    let prefix = original
        .landed
        .map_or_else(String::new, |oid| format!("sync {oid}\n"));
    format!(
        "{prefix}{}\n{}\n{}\n{}\n{tip}\n{parent}\n",
        original.branch, edge.child, edge.parent, edge.cutoff
    )
}

fn stopped(edge: &Edge, error: &str) -> String {
    format!(
        "{error}\nStopped restacking {} onto {}; completed branches stay restacked. Resolve and stage with `git add` or `git rm`, then `bs continue`, or `bs abort` to cancel this branch only.",
        short(&edge.child),
        short(&edge.parent)
    )
}

pub(super) fn resume(command: &str) -> Result<()> {
    let dir = rebase_dir()?;
    crate::create::ensure_no_other_operation(dir.parent().unwrap())?;
    let invalid = format!("no matching Butter rebase. {RECOVERY}");
    let saved = fs::read_to_string(dir.join("butter")).map_err(|_| invalid.clone())?;
    let mut lines = saved.lines();
    let first = lines.next().ok_or(&invalid)?;
    let landed = first.strip_prefix("sync ");
    let branch = if landed.is_some() {
        lines.next().ok_or(&invalid)?
    } else {
        first
    };
    let original = Checkout { branch, landed };
    let child = lines.next().ok_or(&invalid)?;
    let state = load()?;
    let inspection = stack::inspect_state(&state)?;
    let chain = state
        .chains()
        .into_iter()
        .find(|c| c.iter().any(|e| e.child == child))
        .ok_or(&invalid)?;
    let index = chain.iter().position(|e| e.child == child).unwrap();
    let edge = chain[index];
    let tip = &inspection.tips[child].oid;
    let parent = &inspection.tips[&edge.parent].oid;
    if saved != marker(original, edge, tip, parent)
        || !matches_rebase(&dir, edge, tip, parent)
        || match landed {
            Some(oid) => {
                inspection.tips.contains_key(branch)
                    || nav::is_symbolic_branch(branch)?
                    || git::resolve_reference(branch)?.oid != oid
            }
            None => branch != state.trunk && !chain.iter().any(|e| e.child == branch),
        }
        || git::run_git_output(&["symbolic-ref", "-q", "HEAD"])?
            .status
            .code()
            != Some(1)
    {
        return Err(invalid);
    }
    if command == "abort" {
        checkout::protect_files(tip, None)?;
        checkout::protect_abort(&dir)?;
        run_git(&["rebase", "--abort"])?;
        println!(
            "aborted {}; completed branches stay restacked",
            short(child)
        );
        return restore(branch);
    }
    validate_chain(&chain[index..], &inspection)?;
    checkout::protect_files(parent, Some((&edge.cutoff, tip)))?;
    let stopped_at = fs::read(dir.join("stopped-sha")).ok();
    let output = git::git_command(None, &["rebase", "--continue"])
        .env("GIT_EDITOR", "true")
        .output()
        .map_err(|e| e.to_string())?;
    if !output.status.success() {
        if fs::read(dir.join("stopped-sha")).ok() != stopped_at {
            checkout::record_pause(&dir)?;
        }
        return Err(stopped(edge, &String::from_utf8_lossy(&output.stderr)));
    }
    let mut updated = state.clone();
    finish(&mut updated, edge, parent)?;
    replay(updated, &chain[index + 1..], original)
}

fn finish(state: &mut StackState, edge: &Edge, parent: &str) -> Result<()> {
    let child = short(&edge.child);
    let (dir, path) = stack::get_state_paths()?;
    let before = stack::serialize_state(state);
    let row = state
        .edges
        .iter_mut()
        .find(|e| e.child == edge.child)
        .unwrap();
    row.cutoff = parent.to_owned();
    let after = stack::serialize_state(state);
    let tip = git::resolve_reference(&edge.child)?.oid;
    let validate = || {
        if git::resolve_reference(&edge.parent)?.oid != parent
            || git::resolve_reference(&edge.child)?.oid != tip
            || !git::is_ancestor(parent, &tip)?
        {
            return Err("branch tips changed".into());
        }
        Ok(())
    };
    store::transact(
        &dir,
        &path,
        "butter-stacks.lock",
        Some(before.as_bytes()),
        after.as_bytes(),
        validate,
    )
    .map_err(|e| {
        format!("{child} may have moved but its boundary was not saved: {e}. {RECOVERY}")
    })?;
    println!("restacked {child} onto {}", short(&edge.parent));
    Ok(())
}
