use std::{collections::HashSet, io::Write, path::Path, process::Stdio};

use super::{
    Diagnostic, Edge, History, ReplayPlan, Result, Scope, StackState, checkout, current, failure,
    fs, git, is_inherited, nav, plan_replay, reorder, replay, run_git, short, stack, store,
    warning,
};
use crate::{Invocation, create::CheckoutPreview, stack::Inspection, terminal::Color};

const LOCK: &str = "butter-stacks.lock";

fn check_tracking(dir: &Path, file: &Path, expected: &[u8]) -> Result<()> {
    if dir.join(LOCK).try_exists().map_err(|e| e.to_string())? {
        return Err(store::locked());
    }
    if fs::read(file).map_err(stack::read_error)? != expected {
        return Err(failure("tracking changed during fold").inspect("bs ls --long"));
    }
    Ok(())
}

fn check_worktrees(dir: &Path, chain: &[&Edge]) -> Result<()> {
    reorder::check_reserved_branches(dir, chain)?;
    let occupied: HashSet<_> = crate::untrack::occupied_branches(true)?
        .into_iter()
        .collect();
    for edge in chain {
        nav::check_switch_name(&edge.child)?;
        if occupied.contains(edge.child.as_bytes()) {
            return Err(warning(format!(
                "{} is checked out in another worktree",
                short(&edge.child)
            ))
            .inspect("git worktree list"));
        }
    }
    Ok(())
}

struct Fold<'a> {
    start: &'a str,
    parent: &'a Edge,
    survivor: &'a str,
    removed: &'a str,
}

fn projected_cutoff(edge: &Edge, inspection: &Inspection) -> Result<String> {
    let parent = &inspection.tips[&edge.parent].oid;
    let child = &inspection.tips[&edge.child].oid;
    let inherited = parent != &edge.cutoff && is_inherited(History::Local, edge, parent, child)?;
    let mut projected = ReplayPlan::default();
    let base = projected.record_edge(edge, parent, inherited, Some(&edge.child));
    projected.validate_ranges(&[edge], inspection, "folding")?;
    Ok(base.to_owned())
}

impl Fold<'_> {
    fn project(
        &self,
        prepared: &StackState,
        ranges: &ReplayPlan,
        inspection: &Inspection,
    ) -> Result<StackState> {
        let mut folded = prepared.clone();
        folded.edges.retain(|edge| edge.child != self.removed);
        // Use the current name for both sides of the fold: it already points at the final tip.
        for edge in &mut folded.edges {
            if edge.child == self.survivor {
                edge.parent.clone_from(&self.parent.parent);
                edge.cutoff = projected_cutoff(
                    &Edge {
                        child: self.start.into(),
                        parent: edge.parent.clone(),
                        cutoff: ranges.rewrites[&self.parent.child].clone(),
                    },
                    inspection,
                )?;
            } else if edge.parent == self.parent.child {
                edge.parent = self.start.into();
                edge.cutoff = projected_cutoff(edge, inspection)?;
                edge.parent = self.survivor.into();
            } else if edge.parent == self.start {
                edge.parent = self.survivor.into();
            }
        }
        stack::validate_graph(&folded)?;
        Ok(folded)
    }

    fn check_plan(
        &self,
        prepared: &StackState,
        folded: &StackState,
        ranges: &ReplayPlan,
        inspection: &Inspection,
        view: &CheckoutPreview,
        preview: Option<Color>,
    ) -> Result<()> {
        let tip = &inspection.tips[self.start].oid;
        let chain = folded.subtree(self.survivor);
        if let Some(color) = preview {
            println!(
                "{}: checkout, hooks and conflict outcomes are not guaranteed.",
                color.bold("Dry run")
            );
            ranges.preview_boundaries(inspection, color);
            if self.start != self.survivor {
                if inspection.tips[self.survivor].oid != *tip {
                    println!(
                        "{} {} to {tip}",
                        color.bold("Would advance"),
                        short(self.survivor)
                    );
                }
                println!("{} to {}", color.bold("Would switch"), short(self.survivor));
            }
            println!(
                "{} {} into {} above {} at {}",
                color.bold("Would fold"),
                short(self.removed),
                short(self.survivor),
                short(&self.parent.parent),
                chain[0].cutoff
            );
            for edge in prepared.children(self.removed) {
                if edge.child != self.survivor {
                    println!(
                        "{} {} from {} to {}",
                        color.bold("Would reparent"),
                        short(&edge.child),
                        short(self.removed),
                        short(self.survivor)
                    );
                }
            }
            for child in folded.children(self.survivor) {
                if child.cutoff != ranges.rewrites[&child.child] {
                    println!(
                        "{} inherited boundary for {} at {tip}",
                        color.bold("Would record"),
                        short(&child.child)
                    );
                }
            }
            println!(
                "{} {} locally",
                color.bold("Would delete"),
                short(self.removed)
            );
        }
        let mut moving = HashSet::new();
        for edge in chain.into_iter().skip(1) {
            let parent = if edge.parent == self.survivor {
                tip
            } else {
                &inspection.tips[&edge.parent].oid
            };
            let parent_moves = moving.contains(&edge.parent);
            if !parent_moves && parent == &edge.cutoff {
                continue;
            }
            let child = &inspection.tips[&edge.child].oid;
            checkout::check_replay(
                view,
                History::Local,
                child,
                parent,
                &edge.cutoff,
                parent_moves,
            )?;
            moving.insert(&edge.child);
            if let Some(color) = preview {
                println!(
                    "{} {} {}..{child} onto {}",
                    color.bold("Would replay"),
                    short(&edge.child),
                    edge.cutoff,
                    short(&edge.parent)
                );
            }
        }
        if let Some(color) = preview {
            println!("{} on {}", color.bold("Would finish"), short(self.survivor));
        }
        Ok(())
    }

    fn delete_redundant(&self, inspection: &Inspection) -> Result<()> {
        // Lock both names so deletion cannot remove the only copy of the folded history.
        let mut child = git::git_command(None, &["update-ref", "--no-deref", "--stdin"])
            .stdin(Stdio::piped())
            .spawn()
            .map_err(|e| failure("cannot start branch deletion").detail(e))?;
        let written = writeln!(
            child.stdin.take().unwrap(),
            "verify {} {}\ndelete {} {}",
            self.survivor,
            inspection.tips[self.survivor].oid,
            self.removed,
            inspection.tips[self.removed].oid
        );
        let status = child
            .wait()
            .map_err(|e| failure("cannot confirm branch deletion").detail(e))?;
        if !status.success() || written.is_err() {
            return Err(failure(format!("could not delete {}", short(self.removed)))
                .inspect("git branch -vv"));
        }
        Ok(())
    }
}

pub(crate) fn run(args: &[String], invocation: &mut Invocation) -> Result<()> {
    let (mut keep, mut dry_run) = (false, false);
    for arg in args {
        match arg.as_str() {
            "-k" | "--keep" if !keep => keep = true,
            "--dry-run" if !dry_run => dry_run = true,
            _ => return Err(Diagnostic::usage("bs fold [-k|--keep] [--dry-run]")),
        }
    }
    let (dir, file) = stack::get_state_paths()?;
    super::check_history_overlays(&dir)?;
    let before = fs::read(&file).map_err(stack::read_error)?;
    let state = stack::parse_state(&before)?;
    let start = current()?;
    if start == state.trunk {
        return Err(warning("cannot fold trunk").inspect("bs ls"));
    }
    let mut inspection = stack::inspect_state(&state)?;
    let path = state.path(&start);
    let parent = match path.as_slice() {
        [] => return Err(stack::untracked_branch()),
        [_] => return Err(warning("cannot fold into trunk").inspect("bs ls")),
        [.., parent, _] => *parent,
    };
    let (survivor, removed) = if keep {
        (&start, &parent.child)
    } else {
        (&parent.child, &start)
    };
    let fold = Fold {
        start: &start,
        parent,
        survivor,
        removed,
    };
    let chain = state.subtree(&parent.child);
    let original = Scope::descendants(&parent.child);
    let view = CheckoutPreview::current(invocation.stderr())?;
    checkout::check_clean(Some(&view))?;
    check_worktrees(&dir, &chain)?;
    let ranges = plan_replay(
        &state,
        &chain,
        &inspection,
        History::Local,
        Some(&parent.child),
    )?;
    let old = inspection.tips[&parent.child].oid.clone();
    let tip = inspection.tips[&start].oid.clone();
    if ranges.rewrites[&start] != old {
        return Err(warning("current branch does not include its parent tip")
            .text("; run ")
            .command("bs restack")
            .text(" first"));
    }
    ranges.validate_ranges(&chain, &inspection, "folding")?;
    let mut prepared = state.clone();
    for edge in &mut prepared.edges {
        if let Some(base) = ranges.rewrites.get(&edge.child) {
            edge.cutoff.clone_from(base);
        }
    }
    let folded = fold.project(&prepared, &ranges, &inspection)?;
    let verify = |head: &str, expected: &Inspection| {
        if current()? != head {
            return Err(failure("checkout changed during fold").inspect("git status"));
        }
        original.verify_with_parent(expected, &state, Some(&parent.parent))
    };
    check_tracking(&dir, &file, &before)?;
    if dry_run {
        verify(&start, &inspection)?;
    }
    fold.check_plan(
        &prepared,
        &folded,
        &ranges,
        &inspection,
        &view,
        dry_run.then(|| invocation.stdout()),
    )?;
    if dry_run {
        return Ok(());
    }
    let boundaries = stack::serialize_state(&prepared);
    if store::transact(
        &dir,
        &file,
        LOCK,
        Some(&before),
        boundaries.as_bytes(),
        invocation.stderr(),
        || verify(&start, &inspection),
    )? {
        invocation.completed("Saved inherited replay boundaries");
    }
    let recovery = |error: Diagnostic| {
        error
            .text(format!(
                "\nOriginal tips: {} {old}, {} {tip}. Check ",
                short(&parent.child),
                short(&start)
            ))
            .command("git status")
            .text(" and ")
            .command("bs ls --long")
            .text(" before retrying.")
    };
    if !keep {
        if old != tip {
            run_git(&["update-ref", "--no-deref", survivor, &tip, &old]).map_err(recovery)?;
            inspection
                .tips
                .get_mut(survivor)
                .unwrap()
                .oid
                .clone_from(&tip);
            invocation.completed(format_args!("Advanced {} to {tip}", short(survivor)));
            check_tracking(&dir, &file, boundaries.as_bytes()).map_err(recovery)?;
            verify(&start, &inspection).map_err(recovery)?;
            checkout::require_clean().map_err(recovery)?;
            check_worktrees(&dir, &chain).map_err(recovery)?;
        }
        nav::switch_to_branch(survivor, invocation).map_err(recovery)?;
        checkout::require_clean().map_err(recovery)?;
        check_worktrees(&dir, &chain).map_err(recovery)?;
    }
    let metadata = stack::serialize_state(&folded);
    store::transact(
        &dir,
        &file,
        LOCK,
        Some(boundaries.as_bytes()),
        metadata.as_bytes(),
        invocation.stderr(),
        || verify(survivor, &inspection),
    )
    .map_err(recovery)?;
    invocation.completed(format_args!("Saved folded stack on {}", short(survivor)));
    let scope = Scope::descendants(survivor);
    let edges = scope.edges(&folded);
    let stopped = |error| {
        recovery(error)
            .text("\nFold tracking was saved. Do not fold again. Inspect ")
            .command("git branch -vv")
            .text(" before finishing descendant replay.\n")
            .append(scope.rerun(&folded, &edges))
    };
    fold.delete_redundant(&inspection).map_err(stopped)?;
    invocation.completed(format_args!("Deleted {} locally", short(removed)));
    check_tracking(&dir, &file, metadata.as_bytes()).map_err(stopped)?;
    if current().map_err(stopped)? != *survivor {
        return Err(stopped(failure("checkout changed during deletion")));
    }
    checkout::require_clean().map_err(stopped)?;
    check_worktrees(&dir, &folded.subtree(survivor)).map_err(stopped)?;
    scope
        .verify_with_parent(&inspection, &folded, Some(&parent.parent))
        .map_err(stopped)?;
    if edges.is_empty() {
        return Ok(());
    }
    replay(
        folded.clone(),
        &edges,
        0,
        &scope,
        Some(inspection),
        invocation,
    )
}
