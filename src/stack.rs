use std::{
    collections::{BTreeSet, HashMap},
    path::PathBuf,
};

type GitResult<T> = Result<T, String>;
const STATE_FILE: &str = "butter-stacks";

#[derive(Clone, Debug)]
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
    pub(super) fn chains(&self) -> Vec<Vec<&Edge>> {
        let children: HashMap<_, _> = self
            .edges
            .iter()
            .filter(|edge| edge.parent != self.trunk)
            .map(|edge| (&edge.parent, edge))
            .collect();
        self.edges
            .iter()
            .filter(|edge| edge.parent == self.trunk)
            .map(|root| {
                std::iter::successors(Some(root), |edge| children.get(&edge.child).copied())
                    .collect()
            })
            .collect()
    }
}

pub(super) struct Inspection {
    pub(super) tips: HashMap<String, crate::git::BranchTip>,
    pub(super) stale: BTreeSet<String>,
}

impl Inspection {
    pub(super) fn require_fresh(&self) -> GitResult<()> {
        if let Some(child) = self.stale.first() {
            return Err(format!(
                "stale tracked stacks metadata: cutoff for `{child}` is missing or not reachable from its child"
            ));
        }
        Ok(())
    }
}

pub(super) fn get_state_paths() -> GitResult<(PathBuf, PathBuf)> {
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

pub(super) fn validate_state(state: &StackState) -> GitResult<()> {
    inspect_state(state)?.require_fresh()
}

pub(super) fn inspect_state(state: &StackState) -> GitResult<Inspection> {
    let format = crate::git::run_git(&["rev-parse", "--show-object-format=storage"])?;
    let oid_length = match strip_line_ending(&format) {
        "sha1" => 40,
        "sha256" => 64,
        _ => return Err("unsupported Git object storage format".to_owned()),
    };
    let mut tips = HashMap::new();
    tips.insert(
        state.trunk.clone(),
        crate::git::resolve_reference(&state.trunk)?,
    );
    let mut stale = BTreeSet::new();
    for edge in &state.edges {
        validate_oid(&edge.cutoff, oid_length)?;
        let child = crate::git::resolve_reference(&edge.child)?;
        if !crate::git::has_cutoff_commit(&edge.cutoff)?
            || !crate::git::is_ancestor(&edge.cutoff, &child.oid)?
        {
            stale.insert(edge.child.clone());
        }
        tips.insert(edge.child.clone(), child);
    }
    validate_graph(state)?;
    Ok(Inspection { tips, stale })
}

pub(super) fn validate_graph(state: &StackState) -> GitResult<()> {
    let parents: HashMap<_, _> = state
        .edges
        .iter()
        .map(|edge| (edge.child.as_str(), edge.parent.as_str()))
        .collect();
    let mut occupied_parents = BTreeSet::new();
    for edge in &state.edges {
        if edge.child == state.trunk || edge.child == edge.parent {
            return Err("malformed tracked stacks metadata: invalid child or self edge".to_owned());
        }
        if edge.parent != state.trunk && !occupied_parents.insert(edge.parent.as_str()) {
            return Err(
                "malformed tracked stacks metadata: parent has multiple children".to_owned(),
            );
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
