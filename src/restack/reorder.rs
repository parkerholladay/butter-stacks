use super::{
    Edge, History, Result, Scope, checkout, current, failure, fs, git, load, plan_replay, replay,
    run_git, short, stack, store, warning,
};
use crate::{Invocation, create::CheckoutPreview};

fn parse_order(text: &str, original: &[&str]) -> Result<Vec<String>> {
    let mut remaining = original.to_vec();
    let mut order = Vec::new();
    let invalid = || warning("list each branch on the current path exactly once").inspect("bs ls");
    for name in text.lines().map(|line| line.trim_matches([' ', '\t'])) {
        if name.is_empty() || name == "#" && !original.contains(&name) || name.starts_with("# ") {
            continue;
        }
        let index = remaining
            .iter()
            .position(|branch| *branch == name)
            .ok_or_else(invalid)?;
        remaining.swap_remove(index);
        order.push(format!("refs/heads/{name}"));
    }
    if !order.is_empty() && !remaining.is_empty() {
        return Err(invalid());
    }
    Ok(order)
}

fn edit(view: &CheckoutPreview, original: &[&str], trunk: &str) -> Result<Vec<String>> {
    let file = view.scratch_dir().join("reorder");
    let text = format!(
        "{}\n# {trunk} (trunk)\n# Move whole lines, tip first. Clear to cancel.\n",
        original.join("\n")
    );
    fs::write(&file, text).map_err(|e| failure("cannot write reorder file").detail(e))?;
    let editor = run_git(&["var", "GIT_EDITOR"])?;
    // Let Git's shell handle the editor's quoting and arguments, including on Windows.
    let alias = format!(
        "alias.bs-edit-order=!{}",
        editor.trim_end_matches(['\r', '\n'])
    );
    let status = git::git_command(None, &["-c", &alias, "bs-edit-order"])
        .arg(&file)
        .status()
        .map_err(|e| failure("cannot start Git editor").detail(e))?;
    if !status.success() {
        return Err(warning("Git editor failed").inspect("git var GIT_EDITOR"));
    }
    let text =
        fs::read_to_string(file).map_err(|e| failure("cannot read reorder file").detail(e))?;
    parse_order(&text, original)
}

fn check_reserved_branches(common: &std::path::Path, chain: &[&Edge]) -> Result<()> {
    // Worktree porcelain reports a detached HEAD while Git still owns the branch.
    for dir in crate::untrack::worktree_dirs(common)? {
        let bisect = dir.join("BISECT_START");
        if bisect.try_exists().map_err(|e| e.to_string())? {
            let start =
                fs::read(bisect).map_err(|e| failure("cannot verify worktree bisect").detail(e))?;
            if chain
                .iter()
                .any(|edge| short(&edge.child).as_bytes() == start.trim_ascii_end())
            {
                return Err(warning("a worktree has a bisect in progress")
                    .inspect("git worktree list")
                    .text(" and finish the bisect first"));
            }
        }
        for backend in ["rebase-merge", "rebase-apply"] {
            let rebase = dir.join(backend);
            if !rebase.try_exists().map_err(|e| e.to_string())? {
                continue;
            }
            let head = fs::read(rebase.join("head-name"))
                .map_err(|e| failure("cannot verify worktree rebase").detail(e))?;
            if chain
                .iter()
                .any(|edge| edge.child.as_bytes() == head.trim_ascii_end())
            {
                return Err(warning("a worktree has a rebase in progress")
                    .inspect("git worktree list")
                    .text(" and finish recovery first"));
            }
        }
    }
    Ok(())
}

pub(crate) fn run(dry_run: bool, invocation: &mut Invocation) -> Result<()> {
    if invocation.no_interactive {
        return Err(warning("reorder requires the Git editor").text("; omit --no-interactive"));
    }
    let state = load()?;
    let start = current()?;
    if start == state.trunk {
        return Err(warning("cannot reorder trunk").inspect("bs ls"));
    }
    let inspection = stack::inspect_state(&state)?;
    let path = state.path(&start);
    let root = path.first().ok_or_else(stack::untracked_branch)?;
    let original: Vec<_> = path.iter().rev().map(|edge| short(&edge.child)).collect();
    let order = {
        let view = CheckoutPreview::current(invocation.stderr())?;
        checkout::check_clean(Some(&view))?;
        edit(&view, &original, short(&state.trunk))?
    };
    if order.is_empty() || order.iter().map(|name| short(name)).eq(original) {
        invocation.status("Order unchanged");
        return Ok(());
    }
    let scope = Scope {
        branch: &order[0],
        reorder_start: Some(&start),
        roots: vec![order.last().unwrap().clone()],
        descendants_only: false,
        landed: None,
    };
    let (dir, file) = stack::get_state_paths()?;
    let before = stack::serialize_state(&state);
    if fs::read(&file).map_err(stack::read_error)? != before.as_bytes() {
        return Err(failure("tracking changed during reorder").inspect("bs ls --long"));
    }
    let chain = state.subtree(&root.child);
    check_reserved_branches(&dir, &chain)?;
    let occupied = crate::untrack::occupied_branches(true)?;
    for edge in &chain {
        crate::nav::check_switch_name(&edge.child)?;
        if occupied
            .iter()
            .any(|branch| branch == edge.child.as_bytes())
        {
            return Err(warning(format!(
                "{} is checked out in another worktree",
                short(&edge.child)
            ))
            .inspect("git worktree list"));
        }
    }
    let view = CheckoutPreview::current(invocation.stderr())?;
    checkout::check_clean(Some(&view))?;
    // Force planning of every original range before changing any parent.
    let ranges = plan_replay(
        &state,
        &chain,
        &inspection,
        History::Local,
        Some(&root.child),
    )?;
    ranges.validate_ranges(&chain, &inspection, "reordering")?;
    let mut updated = state.clone();
    for edge in &mut updated.edges {
        if let Some(base) = ranges.rewrites.get(&edge.child) {
            edge.cutoff.clone_from(base);
        }
        if let Some(index) = order.iter().position(|branch| branch == &edge.child) {
            edge.parent
                .clone_from(order.get(index + 1).unwrap_or(&state.trunk));
        }
    }
    stack::validate_graph(&updated)?;
    let validate = || {
        if current()? != start {
            return Err(failure("checkout changed during reorder").inspect("git status"));
        }
        scope.verify_selected(&inspection, &updated)
    };
    validate()?;
    let edges = scope.edges(&updated);
    if dry_run {
        preview_links(&chain, &edges, invocation.stdout());
    }
    check_replays(
        &edges,
        &inspection,
        &view,
        scope.branch,
        dry_run.then(|| invocation.stdout()),
    )?;
    if dry_run {
        return Ok(());
    }
    store::transact(
        &dir,
        &file,
        "butter-stacks.lock",
        Some(before.as_bytes()),
        stack::serialize_state(&updated).as_bytes(),
        invocation.stderr(),
        validate,
    )?;
    invocation.completed("Saved new branch order and replay cutoffs");
    replay(
        updated.clone(),
        &edges,
        0,
        &scope,
        Some(inspection),
        invocation,
    )
}

fn preview_links(chain: &[&Edge], edges: &[&Edge], color: crate::terminal::Color) {
    println!(
        "{}: checkout and conflict outcomes are not guaranteed.",
        color.bold("Dry run")
    );
    for edge in edges {
        let old = chain.iter().find(|old| old.child == edge.child).unwrap();
        if edge.parent != old.parent {
            println!(
                "{} {} from {} to {}",
                color.bold("Would reparent"),
                short(&edge.child),
                short(&old.parent),
                short(&edge.parent)
            );
        }
        if edge.cutoff != old.cutoff {
            println!(
                "{} inherited cutoff for {} at {}",
                color.bold("Would record"),
                short(&edge.child),
                edge.cutoff
            );
        }
    }
}

fn check_replays(
    edges: &[&Edge],
    inspection: &stack::Inspection,
    view: &CheckoutPreview,
    finish: &str,
    preview: Option<crate::terminal::Color>,
) -> Result<()> {
    let mut moving = std::collections::BTreeSet::new();
    for edge in edges {
        let parent = &inspection.tips[&edge.parent].oid;
        let tip = &inspection.tips[&edge.child].oid;
        let parent_moves = moving.contains(&edge.parent);
        if !parent_moves && parent == &edge.cutoff {
            continue;
        }
        moving.insert(&edge.child);
        checkout::check_replay(
            view,
            History::Local,
            tip,
            parent,
            &edge.cutoff,
            parent_moves,
        )?;
        if let Some(color) = preview {
            println!(
                "{} {} {}..{tip} onto {}; {} cutoff to the new parent tip",
                color.bold("Would replay"),
                short(&edge.child),
                edge.cutoff,
                short(&edge.parent),
                color.bold("would update")
            );
        }
    }
    checkout::protect_destination(
        Some(view),
        History::Local,
        &inspection.tips[finish].oid,
        None,
    )?;
    if let Some(color) = preview {
        println!("{} {}", color.bold("Would finish on"), short(finish));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reorder_preserves_hash_names_and_requires_an_exact_permutation() {
        let path = ["#api", "web#2"];
        let order = parse_order("web#2\r\n#api\n# trunk\n", &path).unwrap();
        assert_eq!(order, ["refs/heads/web#2", "refs/heads/#api"]);
        for invalid in ["web#2", "#api\n#api", "web#2\n#api\nother"] {
            assert!(parse_order(invalid, &path).is_err());
        }
    }
}
