use std::{
    collections::{BTreeMap, HashSet},
    fs,
    path::{Path, PathBuf},
};

use crate::{
    CliResult as Result, Diagnostic, failure,
    git::{self, run_git},
    nav,
    stack::{self, Edge, StackState},
    store, warning,
};

mod checkout;
pub(crate) mod delete;
pub(crate) mod fold;
mod history;
mod modify;
pub(crate) mod move_branch;
pub(crate) mod pop;
pub(crate) mod reorder;
mod scope;
pub(crate) mod squash;
mod sync;
use history::History;
pub(crate) use modify::{direct_tips, plan_modify, verify_tip};
use scope::{Landing, Reparent, Scope};

fn short(reference: &str) -> &str {
    reference.strip_prefix("refs/heads/").unwrap_or(reference)
}

pub(crate) fn check_history_overlays(common: &Path) -> Result<()> {
    let grafts = common.join("info/grafts");
    match fs::symlink_metadata(&grafts) {
        Ok(info) if !info.is_file() => {
            return Err(failure("cannot inspect Git grafts").detail(grafts.display()));
        }
        Ok(info) if info.len() != 0 => {
            return Err(
                warning("legacy Git grafts can hide commit parents").text(format!(
                    "; review {} and retry with unmodified history",
                    grafts.display()
                )),
            );
        }
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
            return Err(failure("cannot inspect Git grafts").detail(error));
        }
        _ => {}
    }
    let refs = git::run_git_output(&["for-each-ref", "--count=1", "refs/replace/"])?;
    if !refs.status.success() || !refs.stderr.is_empty() {
        return Err(failure("cannot inspect Git replacement refs").stderr(&refs.stderr));
    }
    if !refs.stdout.is_empty() {
        return Err(warning("Git replacement refs can hide commit parents")
            .inspect("git replace -l")
            .text(" and retry with unmodified history"));
    }
    Ok(())
}

fn current() -> Result<String> {
    run_git(&["symbolic-ref", "--quiet", "--no-recurse", "HEAD"])
        .map(|name| name.trim_end_matches(['\r', '\n']).to_owned())
        .map_err(|_| warning("switch to a tracked branch before restacking"))
}

fn load() -> Result<StackState> {
    let (_, path) = stack::get_state_paths()?;
    let bytes = fs::read(path).map_err(stack::read_error)?;
    Ok(stack::parse_state(&bytes)?)
}

pub(super) fn parse_args<'a>(command: &str, rest: &'a [String]) -> Result<(Option<&'a str>, bool)> {
    let (args, dry_run) = match rest {
        [flag, args @ ..] if flag == "--dry-run" => (args, true),
        [stack, _, flag] if stack == "--stack" && flag == "--dry-run" => (&rest[..2], true),
        _ => (rest, false),
    };
    Ok((nav::parse_args(command, args)?, dry_run))
}

pub(super) fn start_with_options(
    command: &str,
    root: Option<&str>,
    dry_run: bool,
    invocation: &mut crate::Invocation,
) -> Result<()> {
    let view = dry_run
        .then(|| crate::create::CheckoutPreview::current(invocation.stderr()))
        .transpose()?;
    checkout::check_clean(view.as_ref())?;
    let (common, path) = stack::get_state_paths()?;
    let original_bytes = fs::read(&path).map_err(stack::read_error)?;
    let mut state = stack::parse_state(&original_bytes)?;
    let original = current()?;
    let mut inspection = stack::inspect_state(&state)?;
    let root = match (original == state.trunk, root) {
        (true, None) => {
            return Err(warning("on trunk select a stack")
                .text(" with ")
                .command(format!("bs {command} --stack <root>")));
        }
        (false, Some(_)) => return Err(warning("use --stack only from trunk")),
        (true, Some(name)) => state
            .children(&state.trunk)
            .into_iter()
            .find(|e| short(&e.child) == name)
            .ok_or_else(|| warning("unknown stack root").inspect("bs ls"))?,
        (false, None) => state
            .path(&original)
            .into_iter()
            .next()
            .ok_or_else(stack::untracked_branch)?,
    };
    let is_sync = command == "sync";
    let scope = Scope {
        branch: &original,
        reparent: None,
        descendants_only: false,
        landed: None,
        roots: (is_sync || original == state.trunk)
            .then(|| root.child.clone())
            .into_iter()
            .collect(),
    };
    let repairs = stack::native::RepairPlan::resolve(
        &common,
        &original_bytes,
        &state,
        &inspection,
        &scope.edges(&state),
    );
    repairs.apply(&mut state, &mut inspection);
    let edges = scope.edges(&state);
    if is_sync {
        return sync::run(
            &state, &edges, inspection, &scope, repairs, dry_run, invocation,
        );
    }
    let plan = plan_replay(&state, &edges, &inspection, History::Local, None)?;
    if !repairs.witnesses.is_empty() {
        // Inheriting a cutoff can invalidate the old side of a sibling's
        // proof even when every shared branch stays at its current tip.
        let selected: HashSet<_> = edges.iter().map(|edge| &edge.child).collect();
        let threatened = repairs.witnesses.iter().filter_map(|witness| {
            let path = state.path(witness);
            let fork = path
                .iter()
                .position(|edge| !selected.contains(&edge.child))?;
            let changes_boundary = path[..fork].iter().any(|edge| {
                plan.rewrites.contains_key(&edge.child)
                    || edge.cutoff != inspection.tips[&edge.parent].oid
            });
            changes_boundary.then_some((fork, path[fork]))
        });
        if let Some((_, edge)) = threatened.min_by_key(|(depth, edge)| (*depth, &edge.child)) {
            return Err(preserve_boundary(edge));
        }
    }
    // Replays, inherited boundaries and repairs already record their final tips.
    let updates = stack::native::TipUpdates::plan(
        &common,
        &state,
        &inspection,
        edges.iter().copied().filter(|edge| {
            !repairs.records_tip(edge)
                && !plan.rewrites.contains_key(&edge.child)
                && edge.cutoff == inspection.tips[&edge.parent].oid
        }),
        false,
    )?;
    repairs.persist(&state, &inspection, dry_run, invocation)?;
    if let Some(view) = view {
        if !updates.is_empty() && common.join("butter-stacks.lock").exists() {
            return Err(store::locked());
        }
        plan.preview(
            &edges,
            &inspection,
            History::Local,
            &view,
            invocation.stdout(),
        )?;
        updates.preview(invocation);
        return Ok(());
    }
    execute_replay(
        state,
        &plan.inherited,
        &scope,
        inspection,
        false,
        invocation,
    )?;
    updates.backfill(&common, &path, invocation)
}

fn execute_replay(
    mut prepared: StackState,
    inherited: &[Edge],
    scope: &Scope<'_>,
    inspection: stack::Inspection,
    verify: bool,
    invocation: &mut crate::Invocation,
) -> Result<()> {
    for edge in inherited {
        let parent = &inspection.tips[&edge.parent].oid;
        save_boundary(
            &mut prepared,
            edge,
            parent,
            &inspection.tips[&edge.child].oid,
            invocation.stderr(),
            scope,
        )?;
        invocation.completed(format_args!(
            "Recorded inherited boundary for {}",
            short(&edge.child)
        ));
    }
    replay(
        prepared.clone(),
        &scope.edges(&prepared),
        0,
        scope,
        verify.then_some(inspection),
        invocation,
    )
}

fn validate_boundaries(chain: &[&Edge], inspection: &stack::Inspection) -> Result<()> {
    for edge in chain {
        let child = short(&edge.child);
        if nav::is_symbolic_branch(&edge.child)? {
            return Err(warning(format!(
                "use a direct branch instead of symbolic ref {child}"
            )));
        }
        if inspection.stale.contains(&edge.child) {
            return Err(warning(format!("stale cutoff for {child}"))
                .inspect("bs ls")
                .text(" then run ")
                .command(format!("bs track --refresh {}", nav::bash_quote(child))));
        }
    }
    Ok(())
}

#[derive(Default)]
struct ReplayPlan {
    inherited: Vec<Edge>,
    rewrites: BTreeMap<String, String>,
}

impl ReplayPlan {
    fn record_edge<'a>(
        &mut self,
        edge: &'a Edge,
        parent: &'a str,
        has_inherited: bool,
        modifying: Option<&str>,
    ) -> &'a str {
        let base = if has_inherited { parent } else { &edge.cutoff };
        let is_forced = modifying == Some(&edge.child)
            || modifying == Some(&edge.parent)
            || self.rewrites.contains_key(edge.parent.as_str());
        // Once the parent moves, its old tip may no longer prove where this child's work starts.
        if is_forced && has_inherited {
            self.inherited.push(edge.clone());
        }
        if is_forced || parent != base {
            self.rewrites.insert(edge.child.clone(), base.to_owned());
        }
        base
    }

    fn validate_ranges(
        &self,
        chain: &[&Edge],
        inspection: &stack::Inspection,
        action: &str,
    ) -> Result<()> {
        for edge in chain {
            let parent = &inspection.tips[&edge.parent].oid;
            let child = &inspection.tips[&edge.child].oid;
            let base = &self.rewrites[&edge.child];
            if parent == base || child == base {
                continue;
            }
            for common in git::run_git(&["merge-base", "--all", parent, child])?.lines() {
                if common != base && !git::is_ancestor(common, base)? {
                    return Err(warning(format!(
                        "cutoff for {} includes shared parent work in the replay range",
                        short(&edge.child)
                    ))
                    .inspect("bs ls --long")
                    .text(format!(" and reconcile shared history before {action}")));
                }
            }
        }
        Ok(())
    }

    fn preview(
        &self,
        edges: &[&Edge],
        inspection: &stack::Inspection,
        history: History<'_>,
        view: &crate::create::CheckoutPreview,
        color: crate::terminal::Color,
    ) -> Result<()> {
        println!(
            "{}: checkout and conflict outcomes are not guaranteed.",
            color.bold("Dry run")
        );
        self.preview_boundaries(inspection, color);
        self.preview_replays(edges, inspection, history, view, color)
    }

    fn preview_boundaries(&self, inspection: &stack::Inspection, color: crate::terminal::Color) {
        for edge in &self.inherited {
            println!(
                "{} inherited boundary for {} at {}",
                color.bold("Would record"),
                short(&edge.child),
                inspection.tips[&edge.parent].oid
            );
        }
    }

    fn preview_replays(
        &self,
        edges: &[&Edge],
        inspection: &stack::Inspection,
        history: History<'_>,
        view: &crate::create::CheckoutPreview,
        color: crate::terminal::Color,
    ) -> Result<()> {
        for edge in edges {
            let child = short(&edge.child);
            let tip = &inspection.tips[&edge.child].oid;
            let parent = &inspection.tips[&edge.parent].oid;
            if let Some(base) = self.rewrites.get(edge.child.as_str()) {
                let parent_moves = self.rewrites.contains_key(edge.parent.as_str());
                checkout::check_replay(view, history, tip, parent, base, parent_moves)?;
                println!(
                    "{} {child} {base}..{tip} onto {}",
                    color.bold("Would replay"),
                    short(&edge.parent)
                );
            } else if parent != &edge.cutoff {
                println!(
                    "{} inherited boundary for {child} at {parent}",
                    color.bold("Would record")
                );
            } else {
                println!("{child} is up to date");
            }
        }
        Ok(())
    }
}

fn plan_replay(
    state: &StackState,
    chain: &[&Edge],
    inspection: &stack::Inspection,
    history: History<'_>,
    modifying: Option<&str>,
) -> Result<ReplayPlan> {
    validate_boundaries(chain, inspection)?;
    let mut plan = ReplayPlan::default();
    for edge in chain {
        let child = short(&edge.child);
        let tip = &inspection.tips[&edge.child].oid;
        let parent = &inspection.tips[&edge.parent].oid;
        let has_inherited = parent != &edge.cutoff && is_inherited(history, edge, parent, tip)?;
        let base = plan.record_edge(edge, parent, has_inherited, modifying);
        let range = format!("{base}..{tip}");
        if !run_git(&["rev-list", "--merges", "-1", &range, "--"])?.is_empty() {
            return Err(warning(format!("non-linear history on {child}"))
                .inspect("git log --graph")
                .text(" and linearize before restacking"));
        }
    }
    for edge in &state.edges {
        if !plan.rewrites.contains_key(edge.parent.as_str())
            || chain.iter().any(|selected| selected.child == edge.child)
            || inspection.stale.contains(&edge.child)
        {
            continue;
        }
        let parent = &inspection.tips[&edge.parent].oid;
        if parent != &edge.cutoff
            && is_inherited(history, edge, parent, &inspection.tips[&edge.child].oid)?
        {
            return Err(preserve_boundary(edge));
        }
    }
    Ok(plan)
}

fn preserve_boundary(edge: &Edge) -> Diagnostic {
    warning(format!(
        "{} already includes commits from {}",
        short(&edge.child),
        short(&edge.parent)
    ))
    .text("; preserve its boundary by running ")
    .command(format!(
        "git switch {}",
        nav::bash_quote(short(&edge.parent))
    ))
    .text(" then ")
    .command("bs restack")
}

fn is_inherited(history: History<'_>, edge: &Edge, parent: &str, tip: &str) -> Result<bool> {
    Ok(history.is_ancestor(&edge.cutoff, parent)? && history.is_ancestor(parent, tip)?)
}

fn replay(
    mut state: StackState,
    edges: &[&Edge],
    start: usize,
    scope: &Scope<'_>,
    mut expected: Option<stack::Inspection>,
    invocation: &mut crate::Invocation,
) -> Result<()> {
    // A stopped rebase already counts finished layers, including the one just continued.
    let checkpoint = if start == 0 {
        invocation.checkpoint()
    } else {
        0
    };
    let mut checkout = if start == 0 {
        scope.branch
    } else {
        &edges[start - 1].child
    };
    for (index, edge) in edges.iter().enumerate().skip(start) {
        let did_rebase = replay_one(
            &mut state,
            edge,
            scope,
            index,
            invocation,
            checkpoint,
            expected.as_mut(),
        )
        .map_err(|error| {
            error
                .text("\n")
                .append(scope.rerun(&state, &edges[index..]))
        })?;
        if did_rebase {
            checkout = &edge.child;
        }
    }
    if scope.roots.is_empty() && !scope.descendants_only {
        for edge in &state.edges {
            if edges.iter().any(|e| e.child == edge.parent)
                && !edges.iter().any(|e| e.child == edge.child)
                && git::resolve_reference(&edge.parent)?.oid != edge.cutoff
            {
                println!(
                    "{}; outside selected scope",
                    invocation
                        .stdout()
                        .yellow(&format!("{} still needs restacking", short(&edge.child)))
                );
            }
        }
    }
    if let Some(Landing::Sync(tips)) = &scope.landed {
        let outcome = if start == 0 {
            sync::Outcome::Sync
        } else {
            sync::Outcome::Continued
        };
        return sync::finish_partial(
            scope,
            tips,
            &state,
            expected.as_ref().expect("sync pins replay tips"),
            checkout,
            outcome,
            invocation,
        );
    }
    restore(scope.branch, expected.is_some(), invocation)?;
    if let Some(expected) = &expected {
        scope.verify_selected(expected, &state)?;
    }
    Ok(())
}

fn replay_one(
    state: &mut StackState,
    edge: &Edge,
    scope: &Scope<'_>,
    index: usize,
    invocation: &mut crate::Invocation,
    checkpoint: usize,
    expected: Option<&mut stack::Inspection>,
) -> Result<bool> {
    let (parent, tip) = if let Some(expected) = &expected {
        modify::verify_edge(expected, edge)?;
        (
            expected.tips[&edge.parent].oid.clone(),
            expected.tips[&edge.child].oid.clone(),
        )
    } else {
        (
            git::resolve_reference(&edge.parent)?.oid,
            git::resolve_reference(&edge.child)?.oid,
        )
    };
    let child = short(&edge.child);
    if parent == edge.cutoff {
        invocation.status(format_args!("{child} is up to date"));
        return Ok(false);
    }
    let mut transition = None;
    let needs_rebase =
        scope.reparent.is_some() || !is_inherited(History::Local, edge, &parent, &tip)?;
    if needs_rebase {
        if current()? != edge.child {
            checkout::protect_files(&tip, None)?;
            nav::switch_for_update(&edge.child, scope.branch, invocation)?;
        }
        if matches!(scope.reparent, Some(Reparent::Delete)) {
            check_history_overlays(&stack::get_state_paths()?.0)?;
        }
        checkout::require_clean()?;
        checkout::protect_files(&parent, Some((&edge.cutoff, &tip)))?;
        if let Some(expected) = &expected {
            modify::verify_edge(expected, edge)?;
        }
        if current()? != edge.child
            || (expected.is_none() && git::resolve_reference(&edge.child)?.oid != tip)
        {
            return Err(scope.recovery(failure(format!(
                "checkout changed before replaying {child}"
            ))));
        }
        if expected.is_some() {
            transition = Some(git::RefTransition::start(&edge.child, &tip)?);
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
                if scope.pins_return() {
                    return Err(error.inspect("git status"));
                }
                return Err(error
                    .inspect("git status")
                    .text(" before rerunning ")
                    .command("bs restack"));
            }
            let marker = if let Some(expected) = &expected {
                scope
                    .verify_selected(expected, state)
                    .map_err(|e| scope.recovery(e))?;
                scope.marker(state, expected, index)
            } else {
                scope.marker(state, &stack::inspect_state(state)?, index)
            };
            checkout::record_pause(&dir, scope)?;
            fs::write(dir.join("butter"), marker)
                .map_err(|e| scope.recovery(failure("could not mark stopped rebase").detail(e)))?;
            invocation.discard_since(checkpoint);
            let is_verified = invocation.stderr().0
                && fs::read(dir.join("stopped-sha"))
                    .is_ok_and(|marker| has_verified_conflict(&marker, tip.len()));
            return Err(stopped(
                &scope.edges(state),
                index,
                &error.to_string(),
                is_verified,
            ));
        }
    }
    let updated = finish(state, edge, &parent, transition, invocation, scope)?;
    if let Some(expected) = expected {
        expected.tips.get_mut(&edge.child).unwrap().oid = updated;
    }
    Ok(needs_rebase)
}

fn recovery_checks(reason: Diagnostic) -> Diagnostic {
    reason
        .text(". Inspect ")
        .command("git status")
        .text(" and handle any outstanding operation with Git. Check ")
        .command("bs ls --long")
        .text("; use ")
        .command("bs track --refresh")
        .text(" only for stale cutoffs")
}

fn recovery(reason: Diagnostic) -> Diagnostic {
    recovery_checks(reason)
        .text(", then rerun ")
        .command("bs restack")
        .text(".")
}

impl Scope<'_> {
    fn recovery(&self, reason: Diagnostic) -> Diagnostic {
        if self.pins_return() {
            recovery_checks(reason).text(".")
        } else {
            recovery(reason)
        }
    }
}

fn restore(
    original: &str,
    verify_checkout: bool,
    invocation: &mut crate::Invocation,
) -> Result<()> {
    if current()? != original {
        checkout::require_clean()?;
        checkout::protect_files(&git::resolve_reference(original)?.oid, None)?;
        nav::switch_with_confirmation(original, invocation, || {
            if !verify_checkout {
                return Ok(());
            }
            let problem = || {
                failure(format!(
                    "could not restore checkout of {}",
                    nav::escape_ref_name(original)
                ))
            };
            let actual = nav::read_current_branch()
                .map_err(|error| problem().text(": ").append(error).inspect("git status"))?;
            if actual != original {
                return Err(problem()
                    .text(format!(
                        "; HEAD is attached to {}",
                        nav::escape_ref_name(&actual)
                    ))
                    .inspect("git status")
                    .text(" and check checkout hooks before running ")
                    .command(format!("git switch {}", nav::bash_quote(short(original)))));
            }
            Ok(())
        })?;
    }
    invocation.clear_switch();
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

fn has_verified_conflict(marker: &[u8], oid_len: usize) -> bool {
    let oid = marker.strip_suffix(b"\n").unwrap_or(marker);
    if oid.len() != oid_len
        || !oid.iter().all(u8::is_ascii_hexdigit)
        || oid.iter().all(|b| *b == b'0')
    {
        return false;
    }
    git::run_git_output(&["rev-parse", "--verify", "REBASE_HEAD^{commit}"]).is_ok_and(|head| {
        head.status.success()
            && head.stderr.is_empty()
            && head.stdout.strip_suffix(b"\n") == Some(oid)
    }) && git::run_git_output(&[
        "--no-literal-pathspecs",
        "ls-files",
        "--unmerged",
        "-z",
        "--",
        ":/",
    ])
    .is_ok_and(|index| {
        index.status.success()
            && index.stderr.is_empty()
            && index.stdout.ends_with(b"\0")
            && index.stdout.contains(&b'\t')
    })
}

fn stopped(edges: &[&Edge], index: usize, error: &str, is_verified: bool) -> Diagnostic {
    let edge = edges[index];
    let pending = edges.len() - index - 1;
    let problem = format!(
        "Stopped restacking {} onto {}",
        short(&edge.child),
        short(&edge.parent)
    );
    let mut diagnostic = if is_verified {
        warning(format!("Conflict: {problem}"))
    } else {
        failure(problem)
    }
    .text(format!("\nFinished: {index}\nPending: {pending}"));
    if !error.is_empty() {
        diagnostic = diagnostic.text("\n\nGit output:\n").text(error);
    }
    diagnostic
        .text(if error.ends_with('\n') { "\n" } else { "\n\n" })
        .text("Recovery:\nResolve and stage changes:\n  ")
        .command("git add")
        .text("\n  or ")
        .command("git rm")
        .text("\nThen run ")
        .command("bs continue")
        .text(".\nOr cancel only this rebase: ")
        .command("bs abort")
        .text(".\nCompleted branches stay restacked.")
}

pub(super) fn resume(command: &str, invocation: &mut crate::Invocation) -> Result<()> {
    let dir = rebase_dir()?;
    crate::create::ensure_no_other_operation(dir.parent().unwrap())?;
    const NO_MATCH: &str = "no matching Butter rebase";
    let saved = fs::read_to_string(dir.join("butter")).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            recovery(warning(NO_MATCH))
        } else {
            recovery(failure(NO_MATCH))
        }
    })?;
    let (scope, index) = Scope::parse(&saved).ok_or_else(|| recovery(failure(NO_MATCH)))?;
    if matches!(scope.reparent, Some(Reparent::Delete)) {
        check_history_overlays(&stack::get_state_paths()?.0).map_err(|error| {
            error.text("\nDeletion and new parents stay in place. Resolve the history overlay before recovery.")
        })?;
    }
    let state = load()?;
    let mut inspection = stack::inspect_state(&state)?;
    let invalid = || scope.recovery(failure(NO_MATCH));
    let edges = scope.edges(&state);
    let edge = *edges.get(index).ok_or_else(invalid)?;
    let child = &edge.child;
    let branch = scope.branch;
    let verify = scope.descendants_only || !scope.roots.is_empty();
    let return_branch = match scope.reparent {
        Some(Reparent::Move | Reparent::Delete) => {
            move_branch::include_return_branch(&mut inspection.tips, branch)?;
            validate_boundaries(&edges, &inspection)?;
            branch
        }
        Some(Reparent::Reorder { start }) => {
            if edges[0].parent != state.trunk
                || !edges.iter().any(|edge| edge.child == start)
                || !edges.iter().any(|edge| edge.child == branch)
            {
                return Err(invalid());
            }
            start
        }
        None => branch,
    };
    if !scope.roots.is_empty() {
        scope.verify_selected(&inspection, &state)?;
    }
    let tip = &inspection.tips[child].oid;
    let parent = &inspection.tips[&edge.parent].oid;
    if saved != scope.marker(&state, &inspection, index)
        || !matches_rebase(&dir, edge, tip, parent)
        || fs::read_to_string(dir.join("butter-head")).map_err(|_| invalid())?
            != run_git(&["rev-parse", "--verify", "HEAD"])?
        || match &scope.landed {
            Some(Landing::Sync(_)) => !scope.valid_sync(&state, &inspection),
            Some(Landing::LegacyReturn(oid)) => {
                inspection.tips.contains_key(branch)
                    || nav::is_symbolic_branch(branch)?
                    || git::resolve_reference(branch)?.oid != *oid
            }
            None if scope.descendants_only => !state.edges.iter().any(|e| e.child == branch),
            None if scope.pins_return() => false,
            None => branch != state.trunk && !edges.iter().any(|e| e.child == branch),
        }
        || git::run_git_output(&["symbolic-ref", "-q", "HEAD"])?
            .status
            .code()
            != Some(1)
    {
        return Err(invalid());
    }
    if command == "abort" {
        checkout::protect_files(tip, None)?;
        checkout::protect_abort(&dir, &scope)?;
        run_git(&["rebase", "--abort"])?;
        println!(
            "aborted {}; completed branches stay restacked",
            short(child)
        );
        println!(
            "{}",
            scope
                .rerun(&state, &edges[index..])
                .render(invocation.stdout())
        );
        if let Some(Landing::Sync(tips)) = &scope.landed {
            return sync::finish_partial(
                &scope,
                tips,
                &state,
                &inspection,
                child,
                sync::Outcome::Aborted,
                invocation,
            );
        }
        return restore(return_branch, verify, invocation);
    }
    // A newly assigned parent cannot prove inheritance. Keep the pinned ranges.
    match scope.reparent {
        Some(Reparent::Move | Reparent::Delete) => {}
        Some(Reparent::Reorder { .. }) => validate_boundaries(&edges[index..], &inspection)?,
        None => {
            plan_replay(&state, &edges[index..], &inspection, History::Local, None)?;
        }
    }
    checkout::protect_files(parent, Some((&edge.cutoff, tip)))?;
    let stopped_at = fs::read(dir.join("stopped-sha")).ok();
    let transition = verify
        .then(|| git::RefTransition::start(child, tip))
        .transpose()?;
    let output = git::git_command(None, &["rebase", "--continue"])
        .env("GIT_EDITOR", "true")
        .output()
        .map_err(|e| e.to_string())?;
    if !output.status.success() {
        let next = fs::read(dir.join("stopped-sha")).ok();
        let is_matching = next.is_some() && matches_rebase(&dir, edge, tip, parent);
        if is_matching && next != stopped_at {
            if verify {
                scope
                    .verify_selected(&inspection, &state)
                    .map_err(|e| scope.recovery(e))?;
            }
            checkout::record_pause(&dir, &scope)?;
        }
        let is_verified = is_matching
            && output.status.code() == Some(1)
            && invocation.stderr().0
            && next.is_some_and(|bytes| has_verified_conflict(&bytes, tip.len()));
        return Err(stopped(
            &edges,
            index,
            &String::from_utf8_lossy(&output.stderr),
            is_verified,
        ));
    }
    let mut updated = state.clone();
    let updated_tip =
        finish(&mut updated, edge, parent, transition, invocation, &scope).map_err(|error| {
            error
                .text("\n")
                .append(scope.rerun(&state, &edges[index..]))
        })?;
    inspection.tips.get_mut(child).unwrap().oid = updated_tip;
    replay(
        updated,
        &edges,
        index + 1,
        &scope,
        verify.then_some(inspection),
        invocation,
    )
}

fn finish(
    state: &mut StackState,
    edge: &Edge,
    parent: &str,
    transition: Option<git::RefTransition<'_>>,
    invocation: &mut crate::Invocation,
    scope: &Scope<'_>,
) -> Result<String> {
    let tip = git::resolve_reference(&edge.child)?.oid;
    if let Some(transition) = transition {
        transition.verify(&tip).map_err(|error| {
            error
                .text(format!(
                    "; could not confirm replay of {}, boundary not saved",
                    short(&edge.child)
                ))
                .inspect("git status")
                .text(" and ")
                .command("git reflog")
                .text(" before retrying")
        })?;
    }
    save_boundary(state, edge, parent, &tip, invocation.stderr(), scope)?;
    invocation.completed(format_args!(
        "restacked {} onto {}",
        short(&edge.child),
        short(&edge.parent)
    ));
    Ok(tip)
}

fn save_boundary(
    state: &mut StackState,
    edge: &Edge,
    parent: &str,
    tip: &str,
    color: crate::terminal::Color,
    scope: &Scope<'_>,
) -> Result<()> {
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
    let validate = || {
        if git::resolve_reference(&edge.parent)?.oid != parent
            || git::resolve_reference(&edge.child)?.oid != tip
            || !git::is_ancestor(parent, tip)?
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
        color,
        validate,
    )
    .map_err(|e| {
        scope.recovery(
            failure(format!(
                "{child} may have moved but its boundary was not saved"
            ))
            .detail(e),
        )
    })?;
    stack::native::record_tips(&dir, state, [(edge.child.as_str(), tip)]);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{BTreeMap, Edge, ReplayPlan, parse_args};

    fn make_edge(child: &str, parent: &str, cutoff: &str) -> Edge {
        Edge {
            child: child.into(),
            parent: parent.into(),
            cutoff: cutoff.into(),
        }
    }

    #[test]
    fn skips_rewrites_for_current_and_already_inherited_parent_tips() {
        let edge = make_edge("api", "main", "saved");
        for (parent, has_inherited, modifying) in [
            ("saved", false, None),
            ("saved", false, Some("other")),
            ("advanced", true, None),
        ] {
            let mut plan = ReplayPlan::default();

            let base = plan.record_edge(&edge, parent, has_inherited, modifying);

            assert_eq!(base, parent);
            assert!(plan.rewrites.is_empty());
            assert!(plan.inherited.is_empty());
        }
    }

    #[test]
    fn forces_the_modified_edge_even_when_its_parent_is_current() {
        let edge = make_edge("api", "main", "saved");
        let mut plan = ReplayPlan::default();

        let base = plan.record_edge(&edge, "saved", false, Some("api"));

        assert_eq!(base, "saved");
        assert_eq!(
            plan.rewrites,
            BTreeMap::from([("api".into(), "saved".into())])
        );
        assert!(plan.inherited.is_empty());
    }

    #[test]
    fn records_the_original_boundary_when_forcing_an_inherited_edge() {
        let edge = make_edge("api", "main", "saved");
        let mut plan = ReplayPlan::default();

        let base = plan.record_edge(&edge, "advanced", true, Some("api"));

        assert_eq!(base, "advanced");
        assert_eq!(
            plan.rewrites,
            BTreeMap::from([("api".into(), "advanced".into())])
        );
        assert_eq!(plan.inherited, [make_edge("api", "main", "saved")]);
    }

    #[test]
    fn cascades_a_changed_parent_through_both_arms_but_not_an_unrelated_sibling() {
        let api = make_edge("api", "main", "old-main");
        let web = make_edge("web", "api", "old-api");
        let ui = make_edge("ui", "web", "web-tip");
        let mobile = make_edge("mobile", "api", "earlier-api");
        let other = make_edge("other", "main", "new-main");
        let mut plan = ReplayPlan::default();

        let bases = [
            plan.record_edge(&api, "new-main", false, None),
            plan.record_edge(&web, "api-tip", true, None),
            plan.record_edge(&ui, "web-tip", false, None),
            plan.record_edge(&mobile, "api-tip", true, None),
            plan.record_edge(&other, "new-main", false, None),
        ];

        assert_eq!(
            bases,
            ["old-main", "api-tip", "web-tip", "api-tip", "new-main"]
        );
        assert_eq!(plan.inherited, [web, mobile]);
        assert_eq!(
            plan.rewrites,
            BTreeMap::from([
                ("api".into(), "old-main".into()),
                ("web".into(), "api-tip".into()),
                ("ui".into(), "web-tip".into()),
                ("mobile".into(), "api-tip".into()),
            ])
        );
    }

    #[test]
    fn accepts_replay_previews_before_or_after_the_stack_selection() {
        for command in ["restack", "sync"] {
            for (input, expected) in [
                ("", (None, false)),
                ("--dry-run", (None, true)),
                ("--stack api", (Some("api"), false)),
                ("--dry-run --stack api", (Some("api"), true)),
                ("--stack api --dry-run", (Some("api"), true)),
            ] {
                let args = input
                    .split_whitespace()
                    .map(String::from)
                    .collect::<Vec<_>>();

                let options = parse_args(command, &args).unwrap();

                assert_eq!(options, expected, "{command} {input}");
            }
        }
    }

    #[test]
    fn rejects_invalid_roots_duplicate_options_and_stray_replay_arguments() {
        for command in ["restack", "sync"] {
            for input in [
                "api",
                "--stack",
                "--stack ",
                "--stack -x",
                "--stack --dry-run",
                "--dry-run --stack",
                "--dry-run --dry-run",
                "--stack api --stack web",
                "--dry-run --stack api --dry-run",
                "--stack api extra",
                "--unknown",
            ] {
                let args = input.split(' ').map(String::from).collect::<Vec<_>>();

                assert!(parse_args(command, &args).is_err(), "{command} {input}");
            }
        }
    }
}
