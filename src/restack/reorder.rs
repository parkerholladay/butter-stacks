use super::{
    Edge, History, Reparent, Result, Scope, checkout, current, failure, fs, git, is_inherited,
    load, plan_replay, replay, run_git, short, stack, store, warning,
};
use crate::{Invocation, create::CheckoutPreview};
use std::collections::BTreeMap;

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

pub(super) fn check_reserved_branches(common: &std::path::Path, chain: &[&Edge]) -> Result<()> {
    check_reserved_names(common, chain.iter().map(|edge| edge.child.as_str()))
}

pub(crate) fn check_reserved_names<'a>(
    common: &std::path::Path,
    names: impl IntoIterator<Item = &'a str>,
) -> Result<()> {
    let names: Vec<_> = names.into_iter().collect();
    let moved: std::collections::HashSet<_> = names.iter().map(|name| name.as_bytes()).collect();
    // Worktree porcelain reports a detached HEAD while Git still owns the branch.
    for dir in crate::untrack::worktree_dirs(common)? {
        let bisect = dir.join("BISECT_START");
        if bisect.try_exists().map_err(|e| e.to_string())? {
            let start =
                fs::read(bisect).map_err(|e| failure("cannot verify worktree bisect").detail(e))?;
            if names
                .iter()
                .any(|name| short(name).as_bytes() == start.trim_ascii_end())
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
            if moved.contains(head.trim_ascii_end())
                || (backend == "rebase-merge" && has_pending_updates(&rebase, &moved)?)
            {
                return Err(warning("a worktree has a rebase in progress")
                    .inspect("git worktree list")
                    .text(" and finish recovery first"));
            }
        }
    }
    Ok(())
}

fn has_pending_updates(
    rebase: &std::path::Path,
    moved: &std::collections::HashSet<&[u8]>,
) -> Result<bool> {
    let updates = match fs::read(rebase.join("update-refs")) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(failure("cannot verify worktree rebase updates").detail(error)),
    };
    Ok(updates
        .split(|byte| *byte == b'\n')
        .any(|line| moved.contains(line.trim_ascii_end())))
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
    reparent(
        &state,
        inspection,
        &start,
        &root.child,
        Change::Reorder(&order),
        dry_run,
        invocation,
    )
}

pub(super) enum Change<'a> {
    Reorder(&'a [String]),
    Move(&'a str),
}

fn update_links(
    state: &stack::StackState,
    source: &str,
    change: &Change<'_>,
    rewrites: &BTreeMap<String, String>,
) -> stack::StackState {
    let mut updated = state.clone();
    for edge in &mut updated.edges {
        if let Some(base) = rewrites.get(&edge.child) {
            edge.cutoff.clone_from(base);
        }
        match *change {
            Change::Move(target) => {
                if edge.child == source {
                    edge.parent = target.to_owned();
                }
            }
            Change::Reorder(order) => {
                if let Some(index) = order.iter().position(|branch| branch == &edge.child) {
                    edge.parent
                        .clone_from(order.get(index + 1).unwrap_or(&state.trunk));
                }
            }
        }
    }
    updated
}

pub(super) fn reparent(
    state: &stack::StackState,
    inspection: stack::Inspection,
    start: &str,
    source: &str,
    change: Change<'_>,
    dry_run: bool,
    invocation: &mut Invocation,
) -> Result<()> {
    let (branch, root, reparent, action) = match change {
        Change::Reorder(order) => (
            order[0].as_str(),
            order.last().unwrap().as_str(),
            Reparent::Reorder { start },
            "reorder",
        ),
        Change::Move(_) => (start, source, Reparent::Move, "move"),
    };
    let scope = Scope {
        branch,
        reparent: Some(reparent),
        roots: vec![root.to_owned()],
        descendants_only: false,
        landed: None,
    };
    let (dir, file) = stack::get_state_paths()?;
    let before = stack::serialize_state(state);
    if fs::read(&file).map_err(stack::read_error)? != before.as_bytes() {
        return Err(failure(format!("tracking changed during {action}")).inspect("bs ls --long"));
    }
    let chain = state.subtree(source);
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
    let ranges = plan_replay(state, &chain, &inspection, History::Local, Some(source))?;
    ranges.validate_ranges(
        &chain,
        &inspection,
        if scope.is_move() {
            "moving"
        } else {
            "reordering"
        },
    )?;
    let updated = update_links(state, source, &change, &ranges.rewrites);
    stack::validate_graph(&updated)?;
    let validate = || {
        if current()? != start {
            return Err(failure(format!("checkout changed during {action}")).inspect("git status"));
        }
        scope.verify_with_parent(&inspection, &updated, Some(&chain[0].parent))
    };
    validate()?;
    let edges = scope.edges(&updated);
    // Abort keeps the new link. Check that a retry could still use the saved range.
    if scope.is_move() && edges[0].parent != chain[0].parent {
        let parent = &inspection.tips[&edges[0].parent].oid;
        let tip = &inspection.tips[source].oid;
        if !is_inherited(History::Local, edges[0], parent, tip)? {
            ranges.validate_ranges(&edges[..1], &inspection, "moving")?;
        }
    }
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
    if let Change::Move(target) = change {
        invocation.completed(format_args!(
            "Saved parent {} for {} and replay cutoffs",
            short(target),
            short(source)
        ));
    } else {
        invocation.completed("Saved new branch order and replay cutoffs");
    }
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

pub(super) fn check_replays(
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

    fn make_edge(child: &str, parent: &str, cutoff: &str) -> Edge {
        Edge {
            child: child.into(),
            parent: parent.into(),
            cutoff: cutoff.into(),
        }
    }

    fn make_fork() -> stack::StackState {
        stack::StackState {
            trunk: "main".into(),
            edges: vec![
                make_edge("api", "main", "a"),
                make_edge("docs", "web", "d"),
                make_edge("other", "main", "o"),
                make_edge("ui", "web", "u"),
                make_edge("web", "api", "w"),
            ],
        }
    }

    #[test]
    fn moves_only_the_source_link_and_updates_only_supplied_cutoffs() {
        let state = make_fork();
        let rewrites = BTreeMap::from([("docs".into(), "new-d".into())]);

        let updated = update_links(&state, "web", &Change::Move("main"), &rewrites);

        assert_eq!(updated.trunk, "main");
        assert_eq!(
            updated.edges,
            [
                make_edge("api", "main", "a"),
                make_edge("docs", "web", "new-d"),
                make_edge("other", "main", "o"),
                make_edge("ui", "web", "u"),
                make_edge("web", "main", "w"),
            ]
        );
    }

    #[test]
    fn links_tip_first_order_without_reordering_edges_or_reparenting_side_arms() {
        let state = make_fork();
        let order = ["api", "web", "ui"].map(String::from);
        let rewrites = BTreeMap::from([
            ("api".into(), "new-a".into()),
            ("docs".into(), "new-d".into()),
        ]);

        let updated = update_links(&state, "api", &Change::Reorder(&order), &rewrites);

        assert_eq!(updated.trunk, "main");
        assert_eq!(
            updated.edges,
            [
                make_edge("api", "web", "new-a"),
                make_edge("docs", "web", "new-d"),
                make_edge("other", "main", "o"),
                make_edge("ui", "main", "u"),
                make_edge("web", "ui", "w"),
            ]
        );
    }

    #[test]
    fn preserves_every_three_layer_editor_order() {
        let a = "refs/heads/a";
        let b = "refs/heads/b";
        let c = "refs/heads/c";
        for (text, expected) in [
            ("a\nb\nc", [a, b, c]),
            ("a\nc\nb", [a, c, b]),
            ("b\na\nc", [b, a, c]),
            ("b\nc\na", [b, c, a]),
            ("c\na\nb", [c, a, b]),
            ("c\nb\na", [c, b, a]),
        ] {
            let order = parse_order(text, &["a", "b", "c"]).unwrap();

            assert_eq!(order, expected, "{text:?}");
        }
    }

    #[test]
    fn distinguishes_cancellation_and_comments_from_a_literal_hash_branch() {
        for text in ["", " \t\r\n\n", " # trunk\r\n\t#\n"] {
            assert!(parse_order(text, &["api"]).unwrap().is_empty(), "{text:?}");
        }
        let text = "\t# instructions\r\n  api\t\r\n\r\n # \r\n";

        let order = parse_order(text, &["#", "api"]).unwrap();

        assert_eq!(order, ["refs/heads/api", "refs/heads/#"]);
    }

    #[test]
    fn rejects_replacements_inline_comments_and_extra_entries_after_a_complete_path() {
        for text in [
            "api\n# web",
            "api\nWeb",
            "api\nrefs/heads/web",
            "api\nweb # note",
            "api\nweb\napi",
            "api\nweb\n#unknown",
            "api web",
        ] {
            assert!(parse_order(text, &["api", "web"]).is_err(), "{text:?}");
        }
    }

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
