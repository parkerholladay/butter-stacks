use std::{
    collections::{BTreeSet, HashMap},
    path::PathBuf,
};

use crate::{CliResult, Diagnostic, failure, warning};

pub(crate) mod native;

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
    pub(super) fn apply_repairs(
        &mut self,
        repairs: &HashMap<String, String>,
        stale: &mut BTreeSet<String>,
    ) {
        for edge in &mut self.edges {
            if let Some(cutoff) = repairs.get(&edge.child) {
                edge.cutoff.clone_from(cutoff);
                stale.remove(&edge.child);
            }
        }
    }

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

pub(super) fn missing_branch(branch: &str) -> Diagnostic {
    warning(format!("missing local branch `{branch}`")).inspect("bs ls")
}

pub(super) fn stale_cutoff(child: &str) -> Diagnostic {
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
    let rows = state.leaf_first();
    for edge in &rows {
        validate_oid(&edge.cutoff, oid_length)?;
        if let Some(tip) = crate::git::lookup_local(&common, &edge.child)? {
            tips.insert(edge.child.clone(), tip);
        }
    }
    Ok(classify_inventory(&rows, tips))
}

fn classify_inventory(rows: &[&Edge], tips: HashMap<String, crate::git::BranchTip>) -> Inventory {
    let mut missing = Vec::new();
    let mut disconnected = BTreeSet::new();
    let mut blockers = Vec::new();
    for edge in rows.iter().rev() {
        if !tips.contains_key(&edge.child) {
            missing.push(edge.child.clone());
            disconnected.insert(&edge.child);
        } else if disconnected.contains(&edge.parent) {
            blockers.push(edge.child.clone());
            disconnected.insert(&edge.child);
        }
    }
    missing.reverse();
    blockers.reverse();
    Inventory {
        tips,
        missing,
        blockers,
    }
}

pub(super) fn is_stale(edge: &Edge, child: &crate::git::BranchTip) -> CliResult<bool> {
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

pub(super) fn validate_oid(oid: &str, expected_length: usize) -> GitResult<()> {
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
    use super::{Edge, StackState, classify_inventory, is_exact_extension};
    use super::{parse_state, serialize_state, validate_graph, validate_oid};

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

    #[test]
    fn reads_and_writes_trunk_only_metadata() {
        let bytes = b"butter-stacks-v0\nrefs/heads/stable\n";
        let state = StackState {
            trunk: "refs/heads/stable".into(),
            edges: vec![],
        };

        let parsed = parse_state(bytes).unwrap();
        let serialized = serialize_state(&state);

        assert_eq!(parsed.trunk, state.trunk);
        assert!(parsed.edges.is_empty());
        assert_eq!(serialized.as_bytes(), bytes);
    }

    #[test]
    fn preserves_each_parent_and_cutoff_in_child_order() {
        let bytes = b"butter-stacks-v0\nrefs/heads/main\n\
            refs/heads/api\trefs/heads/base\taaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\n\
            refs/heads/base\trefs/heads/main\tbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb\n";
        let state = StackState {
            trunk: "refs/heads/main".into(),
            edges: vec![
                Edge {
                    cutoff: "a".repeat(40),
                    ..make_edge("refs/heads/api", "refs/heads/base")
                },
                Edge {
                    cutoff: "b".repeat(40),
                    ..make_edge("refs/heads/base", "refs/heads/main")
                },
            ],
        };

        let parsed = parse_state(bytes).unwrap();
        let serialized = serialize_state(&state);

        assert_eq!(parsed.trunk, state.trunk);
        assert_eq!(parsed.edges, state.edges);
        assert_eq!(serialized.as_bytes(), bytes);
    }

    #[test]
    fn rejects_invalid_encoding_termination_header_or_trunk() {
        let invalid: &[&[u8]] = &[
            b"butter-stacks-v0\nrefs/heads/\xff\n",
            b"butter-stacks-v0\nrefs/heads/main",
            b"other\nrefs/heads/main\n",
            b"butter-stacks-v0\n",
            b"butter-stacks-v0\nrefs/remotes/origin/main\n",
            b"butter-stacks-v0\nrefs/heads/\n",
        ];

        for bytes in invalid {
            assert!(parse_state(bytes).is_err(), "{bytes:?}");
        }
    }

    #[test]
    fn rejects_malformed_rows_and_non_increasing_children() {
        let valid = b"butter-stacks-v0\nrefs/heads/main\n\
            refs/heads/a\trefs/heads/main\tone\nrefs/heads/b\trefs/heads/main\ttwo\n";
        assert!(parse_state(valid).is_ok());

        for rows in [
            "refs/heads/a\trefs/heads/main",
            "refs/heads/a\trefs/heads/main\tone\textra",
            "refs/tags/a\trefs/heads/main\tone",
            "refs/heads/a\trefs/tags/main\tone",
            "refs/heads/a\trefs/heads/main\t",
            "refs/heads/a\trefs/heads/main\tone\nrefs/heads/a\trefs/heads/main\ttwo",
            "refs/heads/b\trefs/heads/main\tone\nrefs/heads/a\trefs/heads/main\ttwo",
        ] {
            let contents = format!("butter-stacks-v0\nrefs/heads/main\n{rows}\n");

            let result = parse_state(contents.as_bytes());

            assert!(result.is_err(), "{rows:?}");
        }
    }

    #[test]
    fn validates_hex_cutoffs_at_the_repository_object_id_length() {
        for length in [40, 64] {
            let oid = "0aF9".repeat(length / 4);
            let short = &oid[1..];

            assert!(validate_oid(&oid, length).is_ok());
            assert!(validate_oid(short, length).is_err());
            assert!(validate_oid(&format!("{oid}0"), length).is_err());
            assert!(validate_oid(&format!("{short}g"), length).is_err());
        }

        assert!(validate_oid(&"a".repeat(40), 64).is_err());
        assert!(validate_oid(&"a".repeat(64), 40).is_err());
    }

    fn make_stack(rows: &[(&str, &str)]) -> StackState {
        StackState {
            trunk: "main".into(),
            edges: rows
                .iter()
                .map(|(child, parent)| make_edge(child, parent))
                .collect(),
        }
    }

    #[test]
    fn classifies_alternating_gaps_and_live_descendants_in_leaf_first_order() {
        let state = make_stack(&[
            ("a", "main"),
            ("b", "a"),
            ("c", "b"),
            ("d", "c"),
            ("e", "d"),
            ("f", "e"),
            ("g", "b"),
            ("h", "a"),
            ("z", "main"),
        ]);
        let tips = ["main", "a", "c", "d", "f", "g", "h", "z"]
            .into_iter()
            .map(|name| {
                let tip = crate::git::BranchTip {
                    reference: name.into(),
                    oid: format!("{name}-tip"),
                };
                (name.into(), tip)
            })
            .collect();

        let inventory = classify_inventory(&state.leaf_first(), tips);

        assert_eq!(inventory.missing, ["e", "b"]);
        assert_eq!(inventory.blockers, ["f", "d", "c", "g"]);
        assert_eq!(inventory.tips["d"].oid, "d-tip");
        assert_eq!(inventory.tips["h"].oid, "h-tip");
        assert_eq!(inventory.tips["z"].oid, "z-tip");
    }

    #[test]
    fn rejects_invalid_links_even_beside_a_healthy_stack() {
        for invalid in [
            vec![("main", "a")],
            vec![("x", "x")],
            vec![("x", "missing")],
            vec![("x", "y"), ("y", "z"), ("z", "x")],
        ] {
            let mut rows = vec![("a", "main"), ("b", "a")];
            rows.extend(invalid);
            let state = make_stack(&rows);

            let result = validate_graph(&state);

            assert!(result.is_err(), "{rows:?}");
        }
    }

    #[test]
    fn accepts_an_empty_graph_and_returns_no_edges() {
        let state = make_stack(&[]);

        validate_graph(&state).unwrap();

        assert!(state.leaf_first().is_empty());
        assert!(state.children("main").is_empty());
        assert!(state.path("main").is_empty());
        assert!(state.subtree("main").is_empty());
        assert!(state.relative("main").is_empty());
    }

    #[test]
    fn visits_a_chain_in_the_requested_direction() {
        let state = make_stack(&[("a", "main"), ("b", "a"), ("c", "b")]);
        let [a, b, c] = &state.edges[..] else {
            unreachable!()
        };

        validate_graph(&state).unwrap();

        assert_eq!(state.children("a"), [b]);
        assert!(state.children("c").is_empty());
        assert_eq!(state.leaf_first(), [c, b, a]);
        assert_eq!(state.path("c"), [a, b, c]);
        assert_eq!(state.subtree("b"), [b, c]);
        assert_eq!(state.relative("b"), [a, b, c]);
    }

    #[test]
    fn visits_nested_forks_in_order_and_limits_relatives_to_the_selected_lineage() {
        let state = make_stack(&[
            ("a", "main"),
            ("b", "a"),
            ("c", "a"),
            ("d", "b"),
            ("e", "b"),
            ("z", "main"),
        ]);
        let [a, b, c, d, e, z] = &state.edges[..] else {
            unreachable!()
        };

        validate_graph(&state).unwrap();

        assert_eq!(state.children("main"), [a, z]);
        assert_eq!(state.children("a"), [b, c]);
        assert_eq!(state.leaf_first(), [d, e, b, c, a, z]);
        assert_eq!(state.path("d"), [a, b, d]);
        assert_eq!(state.subtree("a"), [a, b, d, e, c]);
        assert_eq!(state.relative("b"), [a, b, d, e]);
        assert_eq!(state.relative("d"), [a, b, d]);
        assert!(state.children("unknown").is_empty());
        for branch in ["main", "unknown"] {
            assert!(state.path(branch).is_empty());
            assert!(state.subtree(branch).is_empty());
            assert!(state.relative(branch).is_empty());
        }
    }
}
