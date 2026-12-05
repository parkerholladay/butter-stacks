use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fmt, fs, io,
    path::PathBuf,
};

const STATE_FILE: &str = "butter-stacks";
const LOCK_FILE: &str = "butter-stacks.lock";

type GitResult<T> = Result<T, String>;

#[derive(Clone, Debug, PartialEq, Eq)]
struct BranchTip {
    reference: String,
    oid: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Edge {
    child: String,
    parent: String,
    cutoff: String,
}

#[derive(Clone, Debug)]
struct StackState {
    trunk: String,
    edges: Vec<Edge>,
}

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
    ParentAlreadyHasChild,
    ParentIsNotStrictAncestor,
    TrunkMergeBaseCount,
}

impl fmt::Display for ParentChoice {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.label)
    }
}

struct ParsedArgs {
    branch: Option<String>,
    parents: Vec<String>,
}

pub(super) fn track(args: &[String]) -> GitResult<()> {
    ensure_worktree()?;
    let parsed = parse_args(args)?;
    let target_name = match parsed.branch {
        Some(branch) => branch,
        None => current_branch()?,
    };
    let target = resolve_branch(&target_name)?;
    let (common_dir, state_path) = get_state_paths()?;
    let original = match fs::read(&state_path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            if !crate::terminal::is_interactive() {
                return Err("run `butter init <local-trunk>` first".to_owned());
            }
            crate::init::initialize(None)?;
            fs::read(&state_path).map_err(|error| {
                format!("could not read initialized tracked stacks metadata: {error}")
            })?
        }
        Err(error) => return Err(format!("could not read tracked stacks metadata: {error}")),
    };
    let mut state = parse_state(&original)?;
    validate_state(&state)?;
    let trunk_tip = resolve_reference(&state.trunk)?;

    if target.reference == state.trunk {
        if parsed.parents.is_empty() {
            println!("Branch `{target_name}` is already the trunk.");
            return Ok(());
        }
        return Err("the trunk cannot be assigned a parent".to_owned());
    }
    if state
        .edges
        .iter()
        .any(|edge| edge.child == target.reference)
    {
        if parsed.parents.is_empty() {
            println!("Branch `{target_name}` is already tracked.");
            return Ok(());
        }
        return Err(format!("branch `{target_name}` is already tracked"));
    }
    let selection = if parsed.parents.is_empty() {
        if !crate::terminal::is_interactive() {
            return Err(
                "usage: butter track [<branch>] --parent <parent> [--parent <parent> ...] (interactive selection requires a terminal)"
                    .to_owned(),
            );
        }
        build_interactive_selection(&target, &state, &trunk_tip)?
    } else {
        build_selection(&target, &parsed.parents, &state, &trunk_tip)?
    };
    state.edges.extend(selection.new_edges.clone());
    state
        .edges
        .sort_by(|left, right| left.child.cmp(&right.child));
    validate_state(&state)?;
    let desired = serialize_state(&state);
    crate::store::transact(
        &common_dir,
        &state_path,
        LOCK_FILE,
        Some(&original),
        desired.as_bytes(),
        || validate_observed_tips(&selection.observed_tips),
    )?;
    println!(
        "Tracked {} branch(es) in the local stack.",
        selection.new_edges.len()
    );
    Ok(())
}

fn ensure_worktree() -> GitResult<()> {
    let output = crate::git::run_git_output(&["rev-parse", "--is-inside-work-tree"])?;
    if !output.status.success() || decode_stdout(output.stdout)?.trim() != "true" {
        return Err("not inside a Git working tree; run `butter track` from a checkout".to_owned());
    }
    Ok(())
}

fn parse_args(args: &[String]) -> GitResult<ParsedArgs> {
    let mut branch = None;
    let mut parents = Vec::new();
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
        } else if args[index].starts_with('-') {
            return Err(format!("unknown track option `{}`", args[index]));
        } else if branch.replace(args[index].clone()).is_some() {
            return Err("track accepts only one branch".to_owned());
        }
        index += 1;
    }
    Ok(ParsedArgs { branch, parents })
}

fn current_branch() -> GitResult<String> {
    let output = crate::git::run_git_output(&["symbolic-ref", "--quiet", "HEAD"])?;
    if !output.status.success() {
        if output.status.code() == Some(1) {
            return Err(
                "detached HEAD; specify a local branch with `butter track <branch>`".to_owned(),
            );
        }
        return Err(format!(
            "could not resolve current local branch: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    let output = decode_stdout(output.stdout)?;
    let reference = strip_line_ending(&output);
    let branch = reference.strip_prefix("refs/heads/").ok_or_else(|| {
        "current HEAD does not point to a local branch; specify `<branch>`".to_owned()
    })?;
    if branch.is_empty() {
        return Err("current HEAD does not name a local branch".to_owned());
    }
    Ok(branch.to_owned())
}

fn get_state_paths() -> GitResult<(PathBuf, PathBuf)> {
    let common_dir = git(&["rev-parse", "--path-format=absolute", "--git-common-dir"])?;
    let common_dir = PathBuf::from(common_dir);
    let state_path = common_dir.join(STATE_FILE);
    Ok((common_dir, state_path))
}

fn parse_state(bytes: &[u8]) -> GitResult<StackState> {
    let contents =
        std::str::from_utf8(bytes).map_err(|_| "malformed tracked stacks metadata".to_owned())?;
    if !contents.ends_with('\n') {
        return Err("malformed tracked stacks metadata".to_owned());
    }
    let mut lines = contents.lines();
    if lines.next() != crate::store::STATE_HEADER.strip_suffix('\n') {
        return Err("malformed tracked stacks metadata".to_owned());
    }
    let trunk = lines
        .next()
        .ok_or_else(|| "malformed tracked stacks metadata".to_owned())?
        .to_owned();
    if !trunk.starts_with("refs/heads/") || trunk == "refs/heads/" {
        return Err("malformed tracked stacks metadata".to_owned());
    }
    let mut edges = Vec::new();
    let mut previous_child = None;
    let mut children = BTreeSet::new();
    for line in lines {
        let fields: Vec<_> = line.split('\t').collect();
        if fields.len() != 3
            || !fields[0].starts_with("refs/heads/")
            || fields[0] == "refs/heads/"
            || !fields[1].starts_with("refs/heads/")
            || fields[1] == "refs/heads/"
            || fields[2].is_empty()
        {
            return Err("malformed tracked stacks metadata".to_owned());
        }
        if previous_child.is_some_and(|previous: &str| previous >= fields[0]) {
            return Err(
                "malformed tracked stacks metadata: rows are not sorted by child".to_owned(),
            );
        }
        if !children.insert(fields[0].to_owned()) {
            return Err("malformed tracked stacks metadata: duplicate child".to_owned());
        }
        previous_child = Some(fields[0]);
        edges.push(Edge {
            child: fields[0].to_owned(),
            parent: fields[1].to_owned(),
            cutoff: fields[2].to_owned(),
        });
    }
    Ok(StackState { trunk, edges })
}

fn validate_state(state: &StackState) -> GitResult<()> {
    let format = git(&["rev-parse", "--show-object-format=storage"])?;
    let oid_length = match strip_line_ending(&format) {
        "sha1" => 40,
        "sha256" => 64,
        _ => return Err("unsupported Git object storage format".to_owned()),
    };
    resolve_reference(&state.trunk)?;

    let child_refs: BTreeSet<_> = state.edges.iter().map(|edge| edge.child.as_str()).collect();
    let mut occupied_parents = BTreeSet::new();
    for edge in &state.edges {
        if edge.child == state.trunk || edge.child == edge.parent {
            return Err("malformed tracked stacks metadata: invalid child or self edge".to_owned());
        }
        resolve_reference(&edge.child)?;
        resolve_reference(&edge.parent)?;
        if edge.parent != state.trunk && !occupied_parents.insert(edge.parent.as_str()) {
            return Err(
                "malformed tracked stacks metadata: parent has multiple children".to_owned(),
            );
        }
        if edge.parent != state.trunk && !child_refs.contains(edge.parent.as_str()) {
            return Err("malformed tracked stacks metadata: dangling non-trunk parent".to_owned());
        }
        validate_oid(&edge.cutoff, oid_length)?;
        ensure_commit(&edge.cutoff)?;
        if !is_ancestor(&edge.cutoff, &resolve_reference(&edge.child)?.oid)? {
            return Err(format!(
                "stale tracked stacks metadata: cutoff for `{}` is not reachable from its child",
                edge.child
            ));
        }
    }

    let parents: HashMap<_, _> = state
        .edges
        .iter()
        .map(|edge| (edge.child.as_str(), edge.parent.as_str()))
        .collect();
    for edge in &state.edges {
        let mut cursor = edge.child.as_str();
        let mut seen = BTreeSet::new();
        while cursor != state.trunk {
            if !seen.insert(cursor) {
                return Err("malformed tracked stacks metadata: cycle in graph".to_owned());
            }
            cursor = parents.get(cursor).copied().ok_or_else(|| {
                "malformed tracked stacks metadata: graph does not reach trunk".to_owned()
            })?;
        }
    }
    Ok(())
}

fn validate_oid(oid: &str, expected_length: usize) -> GitResult<()> {
    if oid.len() != expected_length || !oid.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err("malformed tracked stacks metadata: invalid cutoff object ID".to_owned());
    }
    Ok(())
}

fn build_selection(
    target: &BranchTip,
    parent_names: &[String],
    state: &StackState,
    trunk_tip: &BranchTip,
) -> GitResult<Selection> {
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
            resolve_branch(parent_name)?
        };
        if !selected_parents.insert(parent.reference.clone()) {
            return Err(format!(
                "duplicate parent `{parent_name}` in explicit chain"
            ));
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
            return Err("explicit parent chain contains entries below a tracked anchor".to_owned());
        }
        child = parent;
    }
    if !reached_anchor {
        return Err(
            "explicit parent chain must end at the trunk or an already tracked branch".to_owned(),
        );
    }
    Ok(Selection {
        new_edges,
        observed_tips,
    })
}

fn build_interactive_selection(
    target: &BranchTip,
    state: &StackState,
    trunk_tip: &BranchTip,
) -> GitResult<Selection> {
    let mut observed_tips = BTreeMap::new();
    observed_tips.insert(target.reference.clone(), target.oid.clone());
    observed_tips.insert(trunk_tip.reference.clone(), trunk_tip.oid.clone());
    let mut new_edges = Vec::new();
    let mut child = target.clone();

    loop {
        let choices = get_parent_choices(&child, state, &new_edges, trunk_tip)?;
        if choices.is_empty() {
            return Err(format!(
                "no eligible local parent is available for `{}`",
                child.reference
            ));
        }
        let selected = inquire::Select::new(
            &format!("Select parent for {}", short_branch_name(&child.reference)),
            choices,
        )
        .prompt()
        .map_err(|error| error.to_string())?;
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
            resolve_reference(name)?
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
        Err(EdgeRejection::ParentAlreadyHasChild) => Err(format!(
            "parent `{}` already has a child",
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
        if state
            .edges
            .iter()
            .any(|edge| edge.parent == parent.reference)
            || new_edges.iter().any(|edge| edge.parent == parent.reference)
        {
            return Ok(Err(EdgeRejection::ParentAlreadyHasChild));
        }
        if parent.oid != child.oid && !is_ancestor(&parent.oid, &child.oid)? {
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
        let current = resolve_reference(reference)?;
        if current.oid != *expected_oid {
            return Err(format!(
                "selected branch ref `{reference}` is stale; it changed during tracking"
            ));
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
        return Err(format!(
            "could not find local merge bases: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(decode_stdout(output.stdout)?
        .lines()
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect())
}

fn is_ancestor(ancestor_oid: &str, descendant_oid: &str) -> GitResult<bool> {
    let output =
        crate::git::run_git_output(&["merge-base", "--is-ancestor", ancestor_oid, descendant_oid])?;
    if output.status.success() {
        return Ok(true);
    }
    if output.status.code() == Some(1) {
        return Ok(false);
    }
    Err(format!(
        "could not check local commit ancestry: {}",
        String::from_utf8_lossy(&output.stderr).trim()
    ))
}

fn resolve_branch(name: &str) -> GitResult<BranchTip> {
    let reference = format!("refs/heads/{name}");
    validate_reference_name(&reference)?;
    resolve_reference(&reference)
}

fn resolve_reference(reference: &str) -> GitResult<BranchTip> {
    validate_reference_name(reference)?;
    let output = crate::git::run_git_output(&["show-ref", "--verify", "--hash", reference])?;
    if !output.status.success() {
        if output.status.code() == Some(1) {
            return Err(format!("local branch `{reference}` does not exist"));
        }
        return Err(format!(
            "could not resolve local branch `{reference}`: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    let oid = strip_line_ending(
        &decode_stdout(output.stdout)
            .map_err(|error| format!("Git returned invalid local ref output: {error}"))?,
    )
    .to_owned();
    ensure_commit(&oid)?;
    Ok(BranchTip {
        reference: reference.to_owned(),
        oid,
    })
}

fn validate_reference_name(reference: &str) -> GitResult<()> {
    if !reference.starts_with("refs/heads/") || reference.len() == "refs/heads/".len() {
        return Err(format!("`{reference}` is not a valid local branch name"));
    }
    let output = crate::git::run_git_output(&["check-ref-format", reference])?;
    if !output.status.success() {
        if output.status.code() == Some(1) {
            return Err(format!("`{reference}` is not a valid local branch name"));
        }
        return Err(format!(
            "could not validate local branch `{reference}`: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(())
}

fn ensure_commit(oid: &str) -> GitResult<()> {
    let object_type = git(&["cat-file", "-t", oid])?;
    if object_type != "commit" {
        return Err(format!("object `{oid}` is not a commit"));
    }
    Ok(())
}

fn serialize_state(state: &StackState) -> String {
    let mut contents = format!("{}{}\n", crate::store::STATE_HEADER, state.trunk);
    for edge in &state.edges {
        contents.push_str(&format!(
            "{}\t{}\t{}\n",
            edge.child, edge.parent, edge.cutoff
        ));
    }
    contents
}

fn git(args: &[&str]) -> GitResult<String> {
    let output = crate::git::run_git(args)?;
    Ok(strip_line_ending(&output).to_owned())
}

fn decode_stdout(bytes: Vec<u8>) -> GitResult<String> {
    String::from_utf8(bytes).map_err(|error| format!("Git returned invalid text: {error}"))
}

fn strip_line_ending(value: &str) -> &str {
    let value = value.strip_suffix('\n').unwrap_or(value);
    value.strip_suffix('\r').unwrap_or(value)
}
