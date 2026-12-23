use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
};

use crate::{
    CliResult as GitResult, Diagnostic, failure,
    git::{self, BranchTip, decode_stdout},
    stack::{Edge, Inspection, StackState},
    warning,
};

const LOCK_FILE: &str = "butter-stacks.lock";

#[derive(Clone, Debug)]
struct Selection {
    new_edges: Vec<Edge>,
    observed_tips: BTreeMap<String, String>,
}

#[derive(Clone)]
struct ParentChoice {
    tip: BranchTip,
    edge: Edge,
    label: String,
}

enum EdgeRejection {
    ParentCreatesCycle,
    ParentIsNotStrictAncestor,
    TrunkMergeBaseCount,
}

impl fmt::Display for ParentChoice {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.label)
    }
}

pub(super) struct ParsedArgs {
    pub(super) branch: Option<String>,
    pub(super) parents: Vec<String>,
    pub(super) refresh: bool,
    pub(super) dry_run: bool,
}

pub(super) fn track(args: &[String], invocation: &mut crate::Invocation) -> GitResult<()> {
    ensure_worktree()?;
    let parsed = parse_args(args).map_err(warning)?;
    let (target_name, target) = match parsed.branch {
        Some(branch) => {
            let target = git::resolve_track_input(&branch)?;
            (branch, target)
        }
        None => {
            let branch = current_branch(parsed.refresh)?;
            let target = git::resolve_branch(&branch)?;
            (branch, target)
        }
    };
    let (common_dir, state_path) = crate::stack::get_state_paths()?;
    let original =
        crate::init::load_or_initialize(&state_path, !parsed.refresh, parsed.dry_run, invocation)?;
    let unchanged = |message: String| {
        if parsed.dry_run {
            println!("{}: {message}", invocation.stdout().bold("Dry run"));
        } else {
            invocation.status(message);
        }
    };
    let state = crate::stack::parse_state(&original)?;
    let inspection = crate::stack::inspect_state(&state)?;
    let trunk_tip = &inspection.tips[&state.trunk];
    let is_tracked =
        target.reference != state.trunk && inspection.tips.contains_key(&target.reference);
    let is_repair = parsed.refresh || (is_tracked && !parsed.parents.is_empty());
    if !is_repair {
        inspection.require_fresh()?;
        if target.reference == state.trunk {
            if !parsed.parents.is_empty() {
                return Err(warning("the trunk cannot be assigned a parent"));
            }
            unchanged(format!("Branch `{target_name}` is already the trunk."));
            return Ok(());
        }
        if is_tracked {
            unchanged(format!("Branch `{target_name}` is already tracked."));
            return Ok(());
        }
    }
    let selection = if is_repair {
        build_repair(&target, &parsed.parents, &state, &inspection)?
    } else if parsed.parents.is_empty() {
        if !invocation.is_interactive() {
            return Err(Diagnostic::noninteractive_usage(
                "bs track [<branch>] --parent <parent> [--parent <parent> ...]",
            ));
        }
        build_interactive_selection(&target, &state, trunk_tip, invocation)?
    } else {
        build_selection(&target, &parsed.parents, &state, trunk_tip)?
    };
    let change_count = selection.new_edges.len();
    let mut proposed = state.clone();
    proposed.edges.retain(|edge| {
        !selection
            .new_edges
            .iter()
            .any(|new| new.child == edge.child)
    });
    proposed.edges.extend_from_slice(&selection.new_edges);
    proposed
        .edges
        .sort_by(|left, right| left.child.cmp(&right.child));
    if is_repair {
        crate::stack::validate_graph(&proposed).map_err(warning)?;
    } else {
        crate::stack::validate_state(&proposed)?;
    }
    let updates = if parsed.refresh {
        crate::stack::native::TipUpdates::plan(
            &common_dir,
            &proposed,
            &inspection,
            proposed
                .edges
                .iter()
                .filter(|edge| selection.observed_tips.contains_key(&edge.child)),
            true,
        )?
    } else {
        Default::default()
    };
    if change_count == 0 && updates.is_empty() {
        unchanged("Tracking is already up to date.".into());
        return Ok(());
    }
    let validate = || {
        if !parsed.refresh {
            return validate_observed_tips(&selection.observed_tips);
        }
        let direct = crate::restack::direct_tips(&["refs/heads/"])?;
        for branch in selection.observed_tips.keys() {
            crate::restack::verify_tip(&inspection, &direct, branch)?;
        }
        Ok(())
    };
    if parsed.dry_run {
        if common_dir.join(LOCK_FILE).exists() {
            return Err(crate::store::locked());
        }
        validate()?;
        for edge in &selection.new_edges {
            if let Some(old) = state.edges.iter().find(|old| old.child == edge.child) {
                println!(
                    "{} {} to {}",
                    invocation.stdout().bold("Would update"),
                    describe_edge(old),
                    describe_edge(edge)
                );
            } else {
                println!(
                    "{} {}",
                    invocation.stdout().bold("Would track"),
                    describe_edge(edge)
                );
            }
        }
        updates.preview(invocation);
        return Ok(());
    }
    let desired = (change_count != 0).then(|| crate::stack::serialize_state(&proposed));
    crate::store::transact(
        &common_dir,
        &state_path,
        LOCK_FILE,
        Some(&original),
        desired.as_deref().map_or(&original, str::as_bytes),
        invocation.stderr(),
        || {
            validate()?;
            if change_count == 0 {
                updates.refresh(&common_dir, &proposed, invocation)?;
            }
            Ok(())
        },
    )?;
    if change_count == 0 {
        return Ok(());
    }
    invocation.completed(format_args!(
        "{} {} branch(es) in the local stack.",
        if is_repair { "Updated" } else { "Tracked" },
        change_count
    ));
    if parsed.refresh {
        return updates.refresh(&common_dir, &proposed, invocation);
    }
    crate::stack::native::record_tips(
        &common_dir,
        &proposed,
        selection.new_edges.iter().map(|edge| {
            (
                edge.child.as_str(),
                selection.observed_tips[&edge.child].as_str(),
            )
        }),
    );
    Ok(())
}

fn describe_edge(edge: &Edge) -> String {
    format!(
        "{} -> {} (cutoff {})",
        short_branch_name(&edge.child),
        short_branch_name(&edge.parent),
        edge.cutoff
    )
}

fn ensure_worktree() -> GitResult<()> {
    let output = crate::git::run_git_output(&["rev-parse", "--is-inside-work-tree"])?;
    if !output.status.success() || decode_stdout(output.stdout)?.trim() != "true" {
        return Err(Diagnostic::outside_checkout("bs track"));
    }
    Ok(())
}

pub(super) fn parse_args(args: &[String]) -> Result<ParsedArgs, String> {
    let has_prefix = args.first().is_some_and(|arg| arg == "--dry-run");
    if let [separator, name] = &args[usize::from(has_prefix)..]
        && separator == "--"
        && !name.starts_with('-')
    {
        return Ok(ParsedArgs {
            branch: Some(name.clone()),
            parents: Vec::new(),
            refresh: false,
            dry_run: has_prefix,
        });
    }
    let mut branch = None;
    let mut parents = Vec::new();
    let mut refresh = false;
    let mut dry_run = false;
    let mut index = 0;
    while index < args.len() {
        if args[index] == "--parent" {
            index += 1;
            let parent = args
                .get(index)
                .ok_or_else(|| "missing value for --parent".to_owned())?;
            if parent.starts_with('-') {
                return Err("missing value for --parent".to_owned());
            }
            parents.push(parent.clone());
        } else if args[index] == "--refresh" && !refresh {
            refresh = true;
        } else if args[index] == "--dry-run" && !dry_run {
            dry_run = true;
        } else if args[index].starts_with('-') {
            return Err(format!("unknown track option `{}`", args[index]));
        } else if branch.replace(args[index].clone()).is_some() {
            return Err("track accepts only one branch".to_owned());
        }
        index += 1;
    }
    if refresh && !parents.is_empty() {
        return Err("--refresh cannot be combined with --parent".to_owned());
    }
    Ok(ParsedArgs {
        branch,
        parents,
        refresh,
        dry_run,
    })
}

pub(super) fn can_refresh(state: &StackState, inspection: &Inspection, branch: &str) -> bool {
    build_repair(&inspection.tips[branch], &[], state, inspection).is_ok()
}

fn build_repair(
    target: &BranchTip,
    parents: &[String],
    state: &StackState,
    inspection: &Inspection,
) -> GitResult<Selection> {
    if parents.len() > 1 {
        return Err(warning("correct only one tracked parent at a time"));
    }
    let scope = state.relative(&target.reference);
    if scope.is_empty() {
        return Err(warning(format!(
            "`{}` is not a tracked non-trunk branch",
            target.reference
        )));
    }
    if inspection.tips[&target.reference] != *target {
        return Err(format!(
            "selected branch ref `{}` changed during tracking",
            target.reference
        )
        .into());
    }
    let requested = parents.first().map(|name| format!("refs/heads/{name}"));
    let mut observed_tips = BTreeMap::new();
    let mut new_edges = Vec::new();
    for edge in scope {
        if requested.is_some() && edge.child != target.reference {
            continue;
        }
        let reference = requested.as_ref().unwrap_or(&edge.parent);
        let parent = inspection
            .tips
            .get(reference)
            .ok_or_else(|| warning(format!("parent `{reference}` must be tracked or the trunk")))?;
        let child = &inspection.tips[&edge.child];
        for tip in [child, parent] {
            observed_tips.insert(tip.reference.clone(), tip.oid.clone());
        }
        if *reference == edge.parent && !inspection.stale.contains(&edge.child) {
            continue;
        }
        let replacement = build_edge(child, parent, state, &[])?;
        let range = format!("{}..{}", replacement.cutoff, child.oid);
        if !git(&["rev-list", "--merges", "-1", &range, "--"])?.is_empty() {
            return Err(warning(format!(
                "replacement range for `{}` must be linear",
                edge.child
            )));
        }
        new_edges.push(replacement);
    }
    Ok(Selection {
        new_edges,
        observed_tips,
    })
}

fn current_branch(is_refresh: bool) -> GitResult<String> {
    let output = crate::git::run_git_output(&["symbolic-ref", "--quiet", "HEAD"])?;
    if !output.status.success() {
        if output.status.code() == Some(1) {
            let option = if is_refresh { " --refresh" } else { "" };
            return Err(warning("detached HEAD")
                .text("; specify a local branch with ")
                .command(format!("bs track{option} <branch>")));
        }
        return Err(failure("could not resolve current local branch").stderr(&output.stderr));
    }
    let output = decode_stdout(output.stdout)?;
    let reference = strip_line_ending(&output);
    let branch = reference.strip_prefix("refs/heads/").ok_or_else(|| {
        warning("current HEAD does not point to a local branch").text("; specify `<branch>`")
    })?;
    if branch.is_empty() {
        return Err(warning("current HEAD does not name a local branch"));
    }
    Ok(branch.to_owned())
}

fn build_selection(
    target: &BranchTip,
    parent_names: &[String],
    state: &StackState,
    trunk_tip: &BranchTip,
) -> GitResult<Selection> {
    let (selection, _, reached_anchor) = follow_parents(
        target,
        parent_names,
        state,
        trunk_tip,
        git::resolve_track_input,
    )?;
    if !reached_anchor {
        return Err(warning(
            "explicit parent chain must end at the trunk or an already tracked branch",
        ));
    }
    Ok(selection)
}

pub(super) fn complete_parents(args: &[String], state: &StackState) -> GitResult<Vec<String>> {
    let parsed = parse_args(args)?;
    if parsed.refresh {
        return Ok(vec![]);
    }
    let name = match parsed.branch {
        Some(name) => name,
        None => current_branch(false)?,
    };
    let target = git::resolve_branch(&name)?;
    if target.reference == state.trunk {
        return Ok(vec![]);
    }
    let inspection = crate::stack::inspect_state(state)?;
    if inspection.tips.contains_key(&target.reference) {
        if !parsed.parents.is_empty() {
            return Ok(vec![]);
        }
        let descendants = state.subtree(&target.reference);
        let mut choices = Vec::new();
        for reference in inspection.tips.keys() {
            if descendants.iter().any(|edge| edge.child == *reference) {
                continue;
            }
            let name = short_branch_name(reference).to_owned();
            if build_repair(&target, std::slice::from_ref(&name), state, &inspection).is_ok() {
                choices.push(name);
            }
        }
        choices.sort_unstable();
        return Ok(choices);
    }
    inspection.require_fresh()?;
    let trunk = &inspection.tips[&state.trunk];
    let (selection, child, reached_anchor) =
        follow_parents(&target, &parsed.parents, state, trunk, git::resolve_branch)?;
    if reached_anchor {
        return Ok(vec![]);
    }
    Ok(
        get_parent_choices(&child, state, &selection.new_edges, trunk)?
            .into_iter()
            .map(|choice| short_branch_name(&choice.tip.reference).to_owned())
            .collect(),
    )
}

fn follow_parents(
    target: &BranchTip,
    parent_names: &[String],
    state: &StackState,
    trunk_tip: &BranchTip,
    resolve_parent: impl Fn(&str) -> GitResult<BranchTip>,
) -> GitResult<(Selection, BranchTip, bool)> {
    let mut observed_tips = BTreeMap::new();
    observed_tips.insert(target.reference.clone(), target.oid.clone());
    observed_tips.insert(trunk_tip.reference.clone(), trunk_tip.oid.clone());
    let mut selected_parents = BTreeSet::new();
    let mut new_edges = Vec::new();
    let mut child = target.clone();
    let mut reached_anchor = false;

    for (index, parent_name) in parent_names.iter().enumerate() {
        let parent_reference = format!("refs/heads/{parent_name}");
        let parent = if parent_reference == trunk_tip.reference {
            trunk_tip.clone()
        } else {
            resolve_parent(parent_name)?
        };
        if !selected_parents.insert(parent.reference.clone()) {
            return Err(warning(format!(
                "duplicate parent `{parent_name}` in explicit chain"
            )));
        }
        observed_tips.insert(parent.reference.clone(), parent.oid.clone());
        let edge = build_edge(&child, &parent, state, &new_edges)?;
        new_edges.push(edge);
        let is_trunk = parent.reference == state.trunk;
        let is_tracked_anchor = state
            .edges
            .iter()
            .any(|edge| edge.child == parent.reference);
        reached_anchor = is_trunk || is_tracked_anchor;
        if reached_anchor && index + 1 != parent_names.len() {
            return Err(warning(
                "explicit parent chain contains entries below a tracked anchor",
            ));
        }
        child = parent;
    }
    Ok((
        Selection {
            new_edges,
            observed_tips,
        },
        child,
        reached_anchor,
    ))
}

fn build_interactive_selection(
    target: &BranchTip,
    state: &StackState,
    trunk_tip: &BranchTip,
    invocation: &crate::Invocation,
) -> GitResult<Selection> {
    let mut observed_tips = BTreeMap::new();
    observed_tips.insert(target.reference.clone(), target.oid.clone());
    observed_tips.insert(trunk_tip.reference.clone(), trunk_tip.oid.clone());
    let mut new_edges = Vec::new();
    let mut child = target.clone();

    loop {
        let mut choices = get_parent_choices(&child, state, &new_edges, trunk_tip)?;
        if choices.is_empty() {
            return Err(warning(format!(
                "no eligible local parent is available for `{}`",
                child.reference
            )));
        }
        order_parent_choices(&mut choices, &child.oid, &state.trunk)?;
        let result = invocation
            .select(
                &format!("Select parent for {}", short_branch_name(&child.reference)),
                choices,
            )
            .prompt();
        let selected = crate::terminal::handle_prompt(result, "Tracking", |error| {
            failure("could not select a parent").detail(error)
        })?;
        observed_tips.insert(selected.tip.reference.clone(), selected.tip.oid.clone());
        let is_anchor = selected.edge.parent == state.trunk
            || state
                .edges
                .iter()
                .any(|edge| edge.child == selected.edge.parent);
        child = selected.tip;
        new_edges.push(selected.edge);
        if is_anchor {
            break;
        }
    }
    Ok(Selection {
        new_edges,
        observed_tips,
    })
}

fn order_parent_choices(choices: &mut [ParentChoice], child: &str, trunk: &str) -> GitResult<()> {
    if choices.len() < 2 {
        return Ok(());
    }
    let cutoff = choices
        .iter()
        .find(|choice| choice.tip.reference == trunk)
        .map(|choice| choice.edge.cutoff.as_str());
    let history = if cutoff == Some(child)
        || choices
            .iter()
            .all(|choice| choice.tip.reference == trunk || choice.tip.oid == child)
    {
        String::new()
    } else {
        let range = cutoff.map_or_else(|| child.to_owned(), |base| format!("{base}..{child}"));
        git(&["rev-list", "--first-parent", &range, "--"])?
    };
    sort_parent_choices(choices, child, trunk, &history);
    Ok(())
}

fn sort_parent_choices(choices: &mut [ParentChoice], child: &str, trunk: &str, history: &str) {
    #[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
    enum Rank {
        FirstParent(usize),
        Trunk,
        Other,
    }

    let mut ranks: BTreeMap<_, _> = choices
        .iter()
        .map(|choice| (choice.tip.oid.clone(), Rank::Other))
        .collect();
    for (distance, oid) in history.lines().enumerate() {
        if let Some(rank) = ranks.get_mut(oid) {
            *rank = Rank::FirstParent(distance);
        }
    }
    ranks.insert(child.to_owned(), Rank::FirstParent(0));
    // Stable sorting preserves the picker's alphabetical order within each rank.
    choices.sort_by_key(|choice| {
        if choice.tip.reference == trunk {
            Rank::Trunk
        } else {
            ranks[&choice.tip.oid]
        }
    });
}

fn get_parent_choices(
    child: &BranchTip,
    state: &StackState,
    new_edges: &[Edge],
    trunk_tip: &BranchTip,
) -> GitResult<Vec<ParentChoice>> {
    let refs = git(&["for-each-ref", "--format=%(refname)", "refs/heads"])?;
    let mut names: Vec<_> = refs.lines().filter(|name| !name.is_empty()).collect();
    names.sort_unstable_by(|left, right| {
        if *left == state.trunk {
            std::cmp::Ordering::Greater
        } else if *right == state.trunk {
            std::cmp::Ordering::Less
        } else {
            left.cmp(right)
        }
    });

    let mut choices = Vec::new();
    for name in names {
        let tip = if name == trunk_tip.reference {
            trunk_tip.clone()
        } else {
            git::resolve_reference(name)?
        };
        if tip.reference == child.reference {
            continue;
        }
        let edge = match evaluate_edge(child, &tip, state, new_edges)? {
            Ok(edge) => edge,
            Err(_) => continue,
        };
        let is_trunk = tip.reference == state.trunk;
        let is_anchor = state.edges.iter().any(|edge| edge.child == tip.reference);
        let mut label = short_branch_name(&tip.reference).to_owned();
        if is_trunk {
            label.push_str(" (trunk)");
        } else if is_anchor {
            label.push_str(" (tracked anchor)");
        }
        choices.push(ParentChoice { edge, tip, label });
    }
    Ok(choices)
}

fn build_edge(
    child: &BranchTip,
    parent: &BranchTip,
    state: &StackState,
    new_edges: &[Edge],
) -> GitResult<Edge> {
    match evaluate_edge(child, parent, state, new_edges)? {
        Ok(edge) => Ok(edge),
        Err(EdgeRejection::ParentCreatesCycle) => Err(format!(
            "parent `{}` creates a cycle in the explicit parent chain",
            short_branch_name(&parent.reference)
        )),
        Err(EdgeRejection::ParentIsNotStrictAncestor) => Err(format!(
            "parent `{}` is not an ancestor of `{}`",
            short_branch_name(&parent.reference),
            child.reference
        )),
        Err(EdgeRejection::TrunkMergeBaseCount) => Err(format!(
            "local trunk `{}` must have exactly one merge base with `{}`",
            short_branch_name(&parent.reference),
            child.reference
        )),
    }
    .map_err(warning)
}

fn evaluate_edge(
    child: &BranchTip,
    parent: &BranchTip,
    state: &StackState,
    new_edges: &[Edge],
) -> GitResult<Result<Edge, EdgeRejection>> {
    let is_trunk = parent.reference == state.trunk;
    if !is_trunk
        && (parent.reference == child.reference
            || new_edges.iter().any(|edge| edge.child == parent.reference))
    {
        return Ok(Err(EdgeRejection::ParentCreatesCycle));
    }
    let cutoff = if is_trunk {
        let merge_bases = get_merge_bases(&child.oid, &parent.oid)?;
        if merge_bases.len() != 1 {
            return Ok(Err(EdgeRejection::TrunkMergeBaseCount));
        }
        merge_bases[0].clone()
    } else {
        if parent.oid != child.oid && !git::is_ancestor(&parent.oid, &child.oid)? {
            return Ok(Err(EdgeRejection::ParentIsNotStrictAncestor));
        }
        parent.oid.clone()
    };
    Ok(Ok(Edge {
        child: child.reference.clone(),
        parent: parent.reference.clone(),
        cutoff,
    }))
}

fn short_branch_name(reference: &str) -> &str {
    reference.strip_prefix("refs/heads/").unwrap_or(reference)
}

fn validate_observed_tips(observed_tips: &BTreeMap<String, String>) -> GitResult<()> {
    for (reference, expected_oid) in observed_tips {
        let current = git::resolve_reference(reference)?;
        if current.oid != *expected_oid {
            return Err(warning(format!(
                "selected branch ref `{reference}` is stale; it changed during tracking"
            )));
        }
    }
    Ok(())
}

fn get_merge_bases(left_oid: &str, right_oid: &str) -> GitResult<Vec<String>> {
    let output = crate::git::run_git_output(&["merge-base", "--all", left_oid, right_oid])?;
    if !output.status.success() {
        if output.status.code() == Some(1) {
            return Ok(Vec::new());
        }
        return Err(failure("could not find local merge bases").stderr(&output.stderr));
    }
    Ok(decode_stdout(output.stdout)?
        .lines()
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect())
}

fn git(args: &[&str]) -> GitResult<String> {
    let output = crate::git::run_git(args)?;
    Ok(strip_line_ending(&output).to_owned())
}

fn strip_line_ending(value: &str) -> &str {
    let value = value.strip_suffix('\n').unwrap_or(value);
    value.strip_suffix('\r').unwrap_or(value)
}

#[cfg(test)]
mod tests {
    use super::{
        BranchTip, Edge, ParentChoice, order_parent_choices, parse_args, sort_parent_choices,
    };

    fn build_choices(tips: &[(&str, &str)]) -> Vec<ParentChoice> {
        tips.iter()
            .map(|&(name, oid)| ParentChoice {
                tip: BranchTip {
                    reference: name.into(),
                    oid: oid.into(),
                },
                edge: Edge {
                    child: "tip".into(),
                    parent: name.into(),
                    cutoff: oid.into(),
                },
                label: name.into(),
            })
            .collect()
    }

    fn get_labels(choices: &[ParentChoice]) -> Vec<&str> {
        choices.iter().map(|choice| choice.label.as_str()).collect()
    }

    #[test]
    fn groups_tied_tips_before_trunk_and_keeps_other_choices_in_name_order() {
        let mut choices = build_choices(&[
            ("base", "1"),
            ("docs", "2"),
            ("old", "0"),
            ("side", "4"),
            ("ui", "3"),
            ("web", "2"),
            ("trunk", "0"),
        ]);

        sort_parent_choices(&mut choices, "3", "trunk", "3\n2\n1");

        assert_eq!(
            get_labels(&choices),
            ["ui", "docs", "web", "base", "trunk", "old", "side"]
        );
    }

    #[test]
    fn prefers_same_tip_branches_even_when_child_equals_trunk_cutoff() {
        let mut choices = build_choices(&[("old", "0"), ("ui", "1"), ("web", "1"), ("trunk", "1")]);

        order_parent_choices(&mut choices, "1", "trunk").unwrap();

        assert_eq!(get_labels(&choices), ["ui", "web", "trunk", "old"]);
    }

    #[test]
    fn ranks_first_parents_then_alternatives_without_an_eligible_trunk() {
        let mut choices = build_choices(&[("a", "4"), ("b", "1"), ("c", "5"), ("d", "2")]);

        sort_parent_choices(&mut choices, "3", "trunk", "3\n2\n1\n0");

        assert_eq!(get_labels(&choices), ["d", "b", "a", "c"]);
    }

    #[test]
    fn selects_current_or_named_branches_and_preserves_parent_order() {
        for (input, branch, parents, refresh, dry_run) in [
            ("", None, &[][..], false, false),
            ("--parent main", None, &["main"], false, false),
            (
                "--parent base api --parent main --dry-run",
                Some("api"),
                &["base", "main"],
                false,
                true,
            ),
            ("--refresh", None, &[], true, false),
            ("--dry-run api --refresh", Some("api"), &[], true, true),
            ("-- help", Some("help"), &[], false, false),
            ("--dry-run -- help", Some("help"), &[], false, true),
        ] {
            let args = input
                .split_whitespace()
                .map(String::from)
                .collect::<Vec<_>>();

            let options = parse_args(&args).unwrap();

            assert_eq!(options.branch.as_deref(), branch, "{input}");
            assert_eq!(options.parents, parents, "{input}");
            assert_eq!(options.refresh, refresh, "{input}");
            assert_eq!(options.dry_run, dry_run, "{input}");
        }
    }

    #[test]
    fn rejects_incomplete_parents_conflicting_refresh_and_extra_arguments() {
        for input in [
            "--parent",
            "api --parent --dry-run",
            "--refresh --parent main",
            "--parent main --refresh",
            "--refresh --refresh",
            "--dry-run --dry-run",
            "api web",
            "--missing",
            "--",
            "-- --refresh",
            "-- api --dry-run",
        ] {
            let args = input
                .split_whitespace()
                .map(String::from)
                .collect::<Vec<_>>();

            assert!(parse_args(&args).is_err(), "{input}");
        }
    }
}
