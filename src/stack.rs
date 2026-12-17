use std::{
    collections::{BTreeSet, HashMap},
    path::PathBuf,
};

use crate::{CliResult, Diagnostic, failure, warning};

type GitResult<T> = Result<T, String>;
const STATE_FILE: &str = "butter-stacks";

pub(super) fn untracked_branch() -> Diagnostic {
    warning("switch to a tracked branch")
        .text(" or run ")
        .command("bs track")
}

pub(super) fn read_error(error: std::io::Error) -> Diagnostic {
    let message = "cannot read stack metadata";
    let reason = if error.kind() == std::io::ErrorKind::NotFound {
        warning(message)
    } else {
        failure(message)
    };
    reason.detail(error).text("; check ").command("bs init")
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Edge {
    pub(super) child: String,
    pub(super) parent: String,
    pub(super) cutoff: String,
}

#[derive(Clone, Debug)]
pub(super) struct StackState {
    pub(super) trunk: String,
    pub(super) edges: Vec<Edge>,
}

impl StackState {
    pub(super) fn leaf_first(&self) -> Vec<&Edge> {
        let mut pending = self.children(&self.trunk);
        let mut rows = Vec::new();
        while let Some(edge) = pending.pop() {
            rows.push(edge);
            pending.extend(self.children(&edge.child));
        }
        rows.reverse();
        rows
    }

    pub(super) fn children(&self, parent: &str) -> Vec<&Edge> {
        self.edges
            .iter()
            .filter(|edge| edge.parent == parent)
            .collect()
    }

    pub(super) fn subtree(&self, branch: &str) -> Vec<&Edge> {
        let mut pending = Vec::from_iter(self.edges.iter().find(|edge| edge.child == branch));
        let mut result = Vec::new();
        while let Some(edge) = pending.pop() {
            result.push(edge);
            pending.extend(self.children(&edge.child).into_iter().rev());
        }
        result
    }

    pub(super) fn path(&self, branch: &str) -> Vec<&Edge> {
        let mut result = Vec::new();
        let mut current = branch;
        while let Some(edge) = self.edges.iter().find(|edge| edge.child == current) {
            result.push(edge);
            current = &edge.parent;
        }
        result.reverse();
        result
    }

    pub(super) fn relative(&self, branch: &str) -> Vec<&Edge> {
        let mut result = self.path(branch);
        result.extend(self.subtree(branch).into_iter().skip(1));
        result
    }
}

pub(super) struct Inspection {
    pub(super) tips: HashMap<String, crate::git::BranchTip>,
    pub(super) stale: BTreeSet<String>,
}

impl Inspection {
    pub(super) fn require_fresh(&self) -> CliResult<()> {
        if let Some(child) = self.stale.first() {
            return Err(stale_cutoff(child));
        }
        Ok(())
    }
}

pub(super) fn get_state_paths() -> CliResult<(PathBuf, PathBuf)> {
    let common_dir =
        crate::git::run_git(&["rev-parse", "--path-format=absolute", "--git-common-dir"])?;
    let common_dir = strip_line_ending(&common_dir);
    let common_dir = PathBuf::from(common_dir);
    let state_path = common_dir.join(STATE_FILE);
    Ok((common_dir, state_path))
}

pub(super) fn parse_state(bytes: &[u8]) -> GitResult<StackState> {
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
    if !is_local_ref(&trunk) {
        return Err("malformed tracked stacks metadata".to_owned());
    }
    let mut edges = Vec::new();
    let mut previous_child = None;
    for line in lines {
        let fields: Vec<_> = line.split('\t').collect();
        if fields.len() != 3
            || !is_local_ref(fields[0])
            || !is_local_ref(fields[1])
            || fields[2].is_empty()
        {
            return Err("malformed tracked stacks metadata".to_owned());
        }
        if previous_child.is_some_and(|previous: &str| previous >= fields[0]) {
            return Err(
                "malformed tracked stacks metadata: rows are not sorted by child".to_owned(),
            );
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

fn is_local_ref(reference: &str) -> bool {
    reference.starts_with("refs/heads/") && reference != "refs/heads/"
}

pub(super) fn validate_state(state: &StackState) -> CliResult<()> {
    inspect_state(state)?.require_fresh()
}

pub(super) fn validate_create_extension(
    existing: &StackState,
    desired: &[u8],
    added: &Edge,
) -> CliResult<()> {
    validate_state(existing)?;
    let proposed = parse_state(desired)?;
    if !is_exact_extension(existing, &proposed, added) {
        return validate_state(&proposed);
    }

    validate_graph(&proposed)?;
    let oid_length = get_oid_length()?;
    let (common, _) = get_state_paths()?;
    validate_oid(&added.cutoff, oid_length)?;
    let tip = crate::git::lookup_local(&common, &added.child)?
        .ok_or_else(|| missing_branch(&added.child))?;
    if is_stale(added, &tip)? {
        return Err(stale_cutoff(&added.child));
    }
    Ok(())
}

fn is_exact_extension(existing: &StackState, proposed: &StackState, added: &Edge) -> bool {
    if existing.trunk != proposed.trunk || proposed.edges.len() != existing.edges.len() + 1 {
        return false;
    }
    let mut expected = HashMap::new();
    for edge in existing.edges.iter().chain([added]) {
        if expected.insert(&edge.child, edge).is_some() {
            return false;
        }
    }
    proposed
        .edges
        .iter()
        .all(|edge| expected.remove(&edge.child) == Some(edge))
}

fn missing_branch(branch: &str) -> Diagnostic {
    warning(format!("missing local branch `{branch}`")).inspect("bs ls")
}

fn stale_cutoff(child: &str) -> Diagnostic {
    warning(format!(
        "stale tracked stacks metadata: cutoff for `{child}` is missing or not reachable from its child"
    ))
}

pub(super) fn inspect_state(state: &StackState) -> CliResult<Inspection> {
    inspect_inventory(state, inventory(state)?)
}

pub(super) fn inspect_inventory(state: &StackState, inventory: Inventory) -> CliResult<Inspection> {
    if let Some(branch) = inventory.missing.first() {
        return Err(missing_branch(branch));
    }
    let stale = find_stale(state, &inventory.tips)?;
    Ok(Inspection {
        tips: inventory.tips,
        stale,
    })
}

pub(super) struct Inventory {
    pub(super) tips: HashMap<String, crate::git::BranchTip>,
    pub(super) missing: Vec<String>,
    pub(super) blockers: Vec<String>,
}

fn get_oid_length() -> CliResult<usize> {
    let format = crate::git::run_git(&["rev-parse", "--show-object-format=storage"])?;
    match strip_line_ending(&format) {
        "sha1" => Ok(40),
        "sha256" => Ok(64),
        _ => Err("unsupported Git object storage format".into()),
    }
}

pub(super) fn inventory(state: &StackState) -> CliResult<Inventory> {
    validate_graph(state)?;
    let oid_length = get_oid_length()?;
    let (common, _) = get_state_paths()?;
    let mut tips = HashMap::new();
    tips.insert(
        state.trunk.clone(),
        crate::git::lookup_local(&common, &state.trunk)?.ok_or_else(|| {
            warning(format!("missing local trunk `{}`", state.trunk))
                .text("; restore it from verified history")
        })?,
    );
    let mut missing = Vec::new();
    let rows = state.leaf_first();
    for edge in &rows {
        validate_oid(&edge.cutoff, oid_length)?;
        if let Some(tip) = crate::git::lookup_local(&common, &edge.child)? {
            tips.insert(edge.child.clone(), tip);
        } else {
            missing.push(edge.child.clone());
        }
    }
    let mut disconnected = BTreeSet::new();
    let mut blockers = Vec::new();
    for edge in rows.into_iter().rev() {
        if !tips.contains_key(&edge.parent) || disconnected.contains(&edge.parent) {
            disconnected.insert(&edge.child);
            if tips.contains_key(&edge.child) {
                blockers.push(edge.child.clone());
            }
        }
    }
    blockers.reverse();
    Ok(Inventory {
        tips,
        missing,
        blockers,
    })
}

fn is_stale(edge: &Edge, child: &crate::git::BranchTip) -> CliResult<bool> {
    Ok(!crate::git::has_cutoff_commit(&edge.cutoff)?
        || !crate::git::is_ancestor(&edge.cutoff, &child.oid)?)
}

pub(super) fn find_stale(
    state: &StackState,
    tips: &HashMap<String, crate::git::BranchTip>,
) -> CliResult<BTreeSet<String>> {
    let mut stale = BTreeSet::new();
    for edge in &state.edges {
        let Some(child) = tips.get(&edge.child) else {
            continue;
        };
        if is_stale(edge, child)? {
            stale.insert(edge.child.clone());
        }
    }
    Ok(stale)
}

pub(super) fn bullets(branches: &[String]) -> String {
    branches
        .iter()
        .map(|branch| format!("  - {}\n", branch.strip_prefix("refs/heads/").unwrap()))
        .collect()
}

pub(super) fn branch_warning(problem: &str, branches: &[String]) -> Diagnostic {
    warning(problem).text("\n").text(bullets(branches))
}

pub(super) fn missing_advice(
    state: &StackState,
    inventory: &Inventory,
    occupied: &[Vec<u8>],
) -> Diagnostic {
    let in_use = |branch: &str| occupied.iter().any(|name| name == branch.as_bytes());
    let mut message = warning("");
    if !inventory.blockers.is_empty() {
        message = branch_warning("Live descendants block cleanup:", &inventory.blockers);
    }
    if let Some(held) = inventory
        .missing
        .iter()
        .chain(&inventory.blockers)
        .find(|branch| in_use(branch))
    {
        let name = held.strip_prefix("refs/heads/").unwrap();
        return message.text(format!(
            "Restore missing branches from verified Git history or resolve the worktree conflict for `{name}` first."
        ));
    }
    if inventory.blockers.is_empty() {
        return message
            .text("Preview cleanup: ")
            .suggest("bs untrack --missing --dry-run");
    }
    message = message.text("Restore missing branches from verified Git history.");
    if let Some(leaf) = inventory
        .blockers
        .iter()
        .find(|branch| state.children(branch).is_empty())
    {
        let name = crate::nav::bash_quote(leaf.strip_prefix("refs/heads/").unwrap());
        message = message
            .text("\nOr deliberately untrack live leaves first: ")
            .suggest(format!("bs untrack --dry-run -- {name}"));
    }
    message
}

pub(super) fn validate_graph(state: &StackState) -> GitResult<()> {
    let parents: HashMap<_, _> = state
        .edges
        .iter()
        .map(|edge| (edge.child.as_str(), edge.parent.as_str()))
        .collect();
    for edge in &state.edges {
        if edge.child == state.trunk || edge.child == edge.parent {
            return Err("malformed tracked stacks metadata: invalid child or self edge".to_owned());
        }
        if edge.parent != state.trunk && !parents.contains_key(edge.parent.as_str()) {
            return Err("malformed tracked stacks metadata: dangling non-trunk parent".to_owned());
        }
    }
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

pub(super) fn serialize_state(state: &StackState) -> String {
    let mut contents = format!("{}{}\n", crate::store::STATE_HEADER, state.trunk);
    for edge in &state.edges {
        contents.push_str(&format!(
            "{}\t{}\t{}\n",
            edge.child, edge.parent, edge.cutoff
        ));
    }
    contents
}

fn validate_oid(oid: &str, expected_length: usize) -> GitResult<()> {
    if oid.len() != expected_length || !oid.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err("malformed tracked stacks metadata: invalid cutoff object ID".to_owned());
    }
    Ok(())
}

fn strip_line_ending(value: &str) -> &str {
    let value = value.strip_suffix('\n').unwrap_or(value);
    value.strip_suffix('\r').unwrap_or(value)
}

#[cfg(test)]
mod tests {
    use super::{Edge, StackState, is_exact_extension};

    fn make_edge(child: &str, parent: &str) -> Edge {
        Edge {
            child: child.into(),
            parent: parent.into(),
            cutoff: "original".into(),
        }
    }

    #[test]
    fn accepts_only_the_expected_addition_regardless_of_row_order() {
        let existing = StackState {
            trunk: "main".into(),
            edges: vec![make_edge("a", "main"), make_edge("b", "a")],
        };
        let added = make_edge("c", "b");

        let mut proposed = existing.clone();
        proposed.edges.reverse();
        proposed.edges.insert(1, added.clone());

        assert!(is_exact_extension(&existing, &proposed, &added));
        let wrong_parent = make_edge("c", "a");
        assert!(!is_exact_extension(&existing, &proposed, &wrong_parent));
        assert!(!is_exact_extension(
            &existing,
            &proposed,
            &existing.edges[0]
        ));
        for index in 0..proposed.edges.len() {
            let mut changed = proposed.clone();
            changed.edges[index].cutoff = "different".into();
            assert!(!is_exact_extension(&existing, &changed, &added));
        }
        proposed.edges[0].parent = "main".into();
        assert!(!is_exact_extension(&existing, &proposed, &added));
    }

    #[test]
    fn rejects_changed_trunk_removed_rows_and_extra_rows() {
        let existing = StackState {
            trunk: "main".into(),
            edges: vec![make_edge("a", "main")],
        };
        let added = make_edge("b", "main");

        let mut proposed = existing.clone();
        proposed.edges.push(added.clone());
        let mut changed_trunk = proposed.clone();
        changed_trunk.trunk = "other".into();
        let mut removed = proposed.clone();
        removed.edges.remove(0);
        let mut extra = proposed.clone();
        extra.edges.push(make_edge("c", "main"));
        let mut replaced = proposed;
        replaced.edges[0] = added.clone();

        for changed in [changed_trunk, removed, extra, replaced] {
            assert!(!is_exact_extension(&existing, &changed, &added));
        }
    }
}
