use std::{collections::BTreeSet, path::Path};

use super::{
    Diagnostic, Edge, History, Reparent, Result, Scope, StackState, check_history_overlays,
    checkout, current, failure, git, modify, move_branch, nav, plan_replay, reorder, replay, short,
    stack, store, warning,
};
use crate::{Invocation, create::CheckoutPreview, stack::Inspection, terminal::Color, untrack};

const LOCK: &str = "butter-stacks.lock";

#[derive(Default)]
struct Options<'a> {
    branch: Option<&'a str>,
    upstack: bool,
    force: bool,
    dry_run: bool,
}

fn parse_args(args: &[String]) -> Result<Options<'_>> {
    let usage = || Diagnostic::usage("bs delete [<branch>] [--upstack] [-f|--force] [--dry-run]");
    let mut options = Options::default();
    let mut args = args.iter().map(String::as_str);
    while let Some(arg) = args.next() {
        match arg {
            "--dry-run" if !options.dry_run => options.dry_run = true,
            "--upstack" if !options.upstack => options.upstack = true,
            "-f" | "--force" if !options.force => options.force = true,
            "--" if options.branch.is_none() && args.len() == 1 => {
                options.branch = Some(args.next().filter(|s| !s.is_empty()).ok_or_else(usage)?);
            }
            name if !name.is_empty() && !name.starts_with('-') && options.branch.is_none() => {
                options.branch = Some(name);
            }
            _ => return Err(usage()),
        }
    }
    Ok(options)
}

fn check_merged(
    selected: &[&Edge],
    inspection: &Inspection,
    trunk: &str,
    upstack: bool,
) -> Result<()> {
    let parent = &inspection.tips[&selected[0].parent].oid;
    let trunk = &inspection.tips[trunk].oid;
    let merged = git::run_git(&[
        "for-each-ref",
        "--format=%(objectname)",
        &format!("--merged={parent}"),
        &format!("--merged={trunk}"),
        "refs/heads/",
    ])?;
    let merged: BTreeSet<_> = merged.lines().collect();
    let unproven: Vec<_> = selected
        .iter()
        .filter(|edge| {
            let tip = &inspection.tips[&edge.child].oid;
            tip != &edge.cutoff && !merged.contains(tip.as_str())
        })
        .map(|edge| edge.child.clone())
        .collect();
    if !unproven.is_empty() {
        let range = if upstack { " --upstack" } else { "" };
        return Err(stack::branch_warning(
            "cannot prove these branches are merged locally:",
            &unproven,
        )
        .text("To preview discarding their commits, run ")
        .command(format!(
            "bs delete{range} --force --dry-run -- {}",
            nav::bash_quote(short(&selected[0].child))
        )));
    }
    Ok(())
}

fn project_cutoff<'a>(
    edge: &Edge,
    base: &'a str,
    destination: &'a str,
    tip: &str,
) -> Result<&'a str> {
    if base == destination || base == tip {
        return Ok(base);
    }
    // Every replayed layer will inherit the destination, even across empty parents.
    for common in History::Local.merge_bases(tip, destination, None)?.lines() {
        if common == base || git::is_ancestor(common, base)? {
            continue;
        }
        if common == destination && git::is_ancestor(base, destination)? {
            return Ok(destination);
        }
        return Err(warning(format!(
            "cutoff for {} includes shared parent work in the replay range",
            short(&edge.child)
        ))
        .inspect("bs ls --long")
        .text(" and reconcile shared history before deleting"));
    }
    Ok(base)
}

struct Plan<'a> {
    selected: &'a [&'a Edge],
    inherited: Vec<(String, String)>,
    scope: Scope<'a>,
    updated: StackState,
    survivors: BTreeSet<&'a str>,
}

impl<'a> Plan<'a> {
    fn build(
        state: &'a StackState,
        chain: &'a [&'a Edge],
        inspection: &Inspection,
        start: &'a str,
        options: &Options<'_>,
    ) -> Result<Self> {
        let source = &chain[0].child;
        let parent = &chain[0].parent;
        let (selected, remaining) = chain.split_at(if options.upstack { chain.len() } else { 1 });
        let removed: BTreeSet<_> = selected.iter().map(|edge| edge.child.as_str()).collect();
        let finish = if removed.contains(start) {
            parent.as_str()
        } else {
            start
        };
        let mut survivors = BTreeSet::from([finish, parent, &state.trunk]);
        for edge in chain {
            if inspection.stale.contains(&edge.child) {
                return Err(stack::stale_cutoff(&edge.child).inspect("bs ls --long"));
            }
        }
        if inspection.stale.contains(parent) {
            return Err(stack::stale_cutoff(parent).inspect("bs ls --long"));
        }
        if !options.force {
            check_merged(selected, inspection, &state.trunk, options.upstack)?;
        }
        let ranges = plan_replay(state, remaining, inspection, History::Local, Some(source))?;
        ranges.validate_ranges(remaining, inspection, "deleting")?;
        let mut updated = state.clone();
        updated
            .edges
            .retain(|edge| !removed.contains(edge.child.as_str()));
        let mut roots = Vec::new();
        let mut inherited = Vec::new();
        let destination = &inspection.tips[parent].oid;
        for edge in remaining {
            nav::check_switch_name(&edge.child)?;
            survivors.insert(&edge.child);
            if edge.parent == *source {
                roots.push(edge.child.clone());
            }
        }
        for edge in &mut updated.edges {
            let Some(base) = ranges.rewrites.get(&edge.child) else {
                continue;
            };
            let tip = &inspection.tips[&edge.child];
            let cutoff = project_cutoff(edge, base, destination, &tip.oid)?;
            if cutoff != edge.cutoff {
                inherited.push((edge.child.clone(), cutoff.to_owned()));
                edge.cutoff = cutoff.to_owned();
            }
            if edge.parent == *source {
                edge.parent.clone_from(parent);
            }
        }
        stack::validate_graph(&updated)?;
        nav::check_switch_name(finish)?;
        let scope = Scope {
            branch: finish,
            reparent: Some(Reparent::Delete),
            roots,
            descendants_only: false,
            landed: None,
        };
        Ok(Self {
            selected,
            inherited,
            scope,
            updated,
            survivors,
        })
    }

    fn check_worktrees(&self, common: &Path) -> Result<()> {
        let names = self
            .selected
            .iter()
            .map(|edge| edge.child.as_str())
            .chain(
                self.scope
                    .edges(&self.updated)
                    .into_iter()
                    .map(|edge| edge.child.as_str()),
            )
            .chain([self.scope.branch]);
        reorder::check_reserved_names(common, names.clone())?;
        let occupied = untrack::occupied_branches(true)?;
        for name in names {
            if occupied.iter().any(|branch| branch == name.as_bytes()) {
                return Err(warning(format!(
                    "{} is checked out in another worktree",
                    short(name)
                ))
                .inspect("git worktree list"));
            }
        }
        Ok(())
    }

    fn verify(&self, inspection: &Inspection, checkout: &str, deleted: bool) -> Result<()> {
        if current()? != checkout {
            return Err(failure("checkout changed during delete").inspect("git status"));
        }
        let direct = modify::direct_tips(&["refs/heads/"])?;
        for name in &self.survivors {
            modify::verify_tip(inspection, &direct, name)?;
        }
        for edge in self.selected {
            if !deleted {
                modify::verify_tip(inspection, &direct, &edge.child)?;
            } else if direct.contains_key(&edge.child) {
                return Err(
                    failure(format!("branch reappeared: {}", short(&edge.child)))
                        .inspect("git branch -vv"),
                );
            }
        }
        Ok(())
    }

    fn preview(&self, inspection: &Inspection, start: &str, color: Color) {
        println!(
            "{}: checkout, ref locks, hooks and conflict outcomes are not guaranteed.",
            color.bold("Dry run")
        );
        if start != self.scope.branch {
            println!(
                "{} to {}",
                color.bold("Would switch"),
                short(self.scope.branch)
            );
        }
        for edge in self.selected {
            println!("{} {}", color.bold("Would untrack"), short(&edge.child));
        }
        for root in &self.scope.roots {
            println!(
                "{} {} to {}",
                color.bold("Would reparent"),
                short(root),
                short(&self.selected[0].parent)
            );
        }
        for (name, cutoff) in &self.inherited {
            println!(
                "{} inherited cutoff for {} at {cutoff}",
                color.bold("Would record"),
                short(name)
            );
        }
        for edge in self.selected {
            println!(
                "{} {} locally at {}",
                color.bold("Would delete"),
                short(&edge.child),
                inspection.tips[&edge.child].oid
            );
        }
    }

    fn delete_refs(&self, inspection: &Inspection, invocation: &mut Invocation) -> Result<()> {
        let removed: Vec<_> = self
            .selected
            .iter()
            .map(|edge| &inspection.tips[&edge.child])
            .collect();
        let survivors: Vec<_> = self
            .survivors
            .iter()
            .map(|name| &inspection.tips[*name])
            .collect();
        git::delete_branches(&removed, &survivors).map_err(|error| {
            let mut error = error.text(
                "\nTracking was saved; ref deletion was not confirmed. No replay started. Original tips:",
            );
            for tip in &removed {
                error = error.text(format!("\n  {} {}", short(&tip.reference), tip.oid));
            }
            error.text("\nCheck ")
                .command("git branch -vv")
                .text(" and ")
                .command("bs ls --long")
                .text(" before restoring tracking or replaying descendants.")
        })?;
        for tip in removed {
            invocation.completed(format_args!(
                "Deleted {} locally at {}",
                short(&tip.reference),
                tip.oid
            ));
        }
        Ok(())
    }
}

pub(crate) fn run(args: &[String], invocation: &mut Invocation) -> Result<()> {
    let options = parse_args(args)?;
    git::require_supported_version()?;
    let (file, before, state) = nav::read_metadata()?;
    let common = file.parent().unwrap();
    if common.join(LOCK).try_exists().map_err(|e| e.to_string())? {
        return Err(store::locked());
    }
    crate::create::ensure_no_operation_files()?;
    let start = nav::read_current_branch()?;
    check_history_overlays(common)?;
    let mut inspection = stack::inspect_state(&state)?;
    let source = options.branch.map(|name| format!("refs/heads/{name}"));
    let chain = state.subtree(source.as_deref().unwrap_or(&start));
    if chain.is_empty() {
        return Err(warning("delete requires a tracked non-trunk branch").inspect("bs ls"));
    }
    move_branch::include_return_branch(&mut inspection.tips, &start)?;
    let plan = Plan::build(&state, &chain, &inspection, &start, &options)?;
    let finish = plan.scope.branch;
    let edges = plan.scope.edges(&plan.updated);
    plan.check_worktrees(common)?;
    plan.verify(&inspection, &start, false)?;
    let view = CheckoutPreview::current(invocation.stderr())?;
    if start != finish || !edges.is_empty() {
        checkout::check_clean(Some(&view))?;
    }
    if options.dry_run {
        plan.preview(&inspection, &start, invocation.stdout());
    }
    reorder::check_replays(
        &edges,
        &inspection,
        &view,
        finish,
        options.dry_run.then(|| invocation.stdout()),
    )?;
    if options.dry_run {
        return Ok(());
    }
    if start != finish {
        nav::switch_for_update(finish, &start, invocation)?;
        plan.verify(&inspection, finish, false)?;
        check_history_overlays(common)?;
        plan.check_worktrees(common)?;
        let switched = CheckoutPreview::current(invocation.stderr())?;
        checkout::check_clean(Some(&switched))?;
        if !edges.is_empty() {
            reorder::check_replays(&edges, &inspection, &switched, finish, None)?;
        }
    }
    let desired = stack::serialize_state(&plan.updated);
    store::transact(
        common,
        &file,
        LOCK,
        Some(&before),
        desired.as_bytes(),
        invocation.stderr(),
        || plan.verify(&inspection, finish, false),
    )?;
    invocation.completed("Saved tracking changes for deletion");
    plan.delete_refs(&inspection, invocation)?;
    let verify_deletion = || {
        plan.verify(&inspection, finish, true)?;
        if std::fs::read(&file).map_err(stack::read_error)? != desired.as_bytes() {
            return Err(failure("tracking changed during delete").inspect("bs ls --long"));
        }
        if !edges.is_empty() {
            check_history_overlays(common)?;
            checkout::require_clean()?;
            plan.check_worktrees(common)?;
        }
        Ok(())
    };
    verify_deletion().map_err(|error| {
        error
            .text("\nLocal deletion completed. No replay started. Check ")
            .command("git status")
            .text(" and ")
            .command("bs ls --long")
    })?;
    if edges.is_empty() {
        return Ok(());
    }
    replay(
        plan.updated.clone(),
        &edges,
        0,
        &plan.scope,
        Some(inspection),
        invocation,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_delete_flags_around_one_branch_or_literal() {
        for (input, branch) in [
            ("--upstack web -f --dry-run", "web"),
            ("--dry-run --force --upstack -- --force", "--force"),
        ] {
            let args: Vec<_> = input.split_whitespace().map(String::from).collect();

            let options = parse_args(&args).unwrap();

            assert_eq!(options.branch, Some(branch));
            assert!(options.force && options.upstack && options.dry_run);
        }
    }

    #[test]
    fn rejects_ambiguous_delete_arguments() {
        for input in [
            "a b",
            "--",
            "-- a b",
            "a -- b",
            "-f --force",
            "--dry-run --dry-run",
            "--upstack --upstack",
            "--stack",
            "--downstack",
        ] {
            let args: Vec<_> = input.split_whitespace().map(String::from).collect();

            assert!(parse_args(&args).is_err(), "{input}");
        }
    }
}
