use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    fs,
    path::Path,
};

use super::{Edge, Inspection, StackState, validate_oid};
use crate::git::{self, BranchTip};
use crate::{CliResult, Invocation, failure, restack, store};

const TIPS: &str = "butter-stacks-tips";
type SavedTips = BTreeMap<String, [String; 3]>;

fn matches_edge(state: &StackState, branch: &str, parent: &str, cutoff: &str) -> bool {
    state
        .edges
        .binary_search_by(|edge| edge.child.as_str().cmp(branch))
        .is_ok_and(|index| {
            let edge = &state.edges[index];
            edge.parent == parent && edge.cutoff == cutoff
        })
}

fn read_tips(common: &Path, state: &StackState) -> CliResult<SavedTips> {
    let path = common.join(TIPS);
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error)
            if error.kind() == std::io::ErrorKind::NotFound
                && fs::symlink_metadata(&path)
                    .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound) =>
        {
            return Ok(SavedTips::new());
        }
        Err(error) => {
            return Err(failure("could not read local tips")
                .detail(error)
                .text(format!("; restore access to {} and retry ", path.display()))
                .command("bs track --refresh <branch>"));
        }
    };
    let rows: serde_json::Map<String, serde_json::Value> =
        serde_json::from_slice(&bytes).unwrap_or_default();
    Ok(rows
        .into_iter()
        .filter_map(|(branch, row)| {
            let [parent, cutoff, tip]: [String; 3] = serde_json::from_value(row).ok()?;
            (matches_edge(state, &branch, &parent, &cutoff)
                && tip.bytes().any(|byte| byte != b'0')
                && validate_oid(&tip, cutoff.len()).is_ok())
            .then_some((branch, [parent, cutoff, tip]))
        })
        .collect())
}

pub(crate) fn record_tips<'a>(
    common: &Path,
    state: &StackState,
    updates: impl IntoIterator<Item = (&'a str, &'a str)>,
) {
    let Ok(mut saved) = read_tips(common, state) else {
        return;
    };
    let updates: HashMap<_, _> = updates.into_iter().collect();
    for edge in &state.edges {
        if let Some(&tip) = updates.get(edge.child.as_str()) {
            saved.insert(
                edge.child.clone(),
                [edge.parent.clone(), edge.cutoff.clone(), tip.to_owned()],
            );
        }
    }
    let _ = write_tips(common, &saved);
}

fn write_tips(common: &Path, saved: &SavedTips) -> std::io::Result<()> {
    let mut file = tempfile::NamedTempFile::new_in(common)?;
    serde_json::to_writer(&mut file, saved)?;
    file.persist(common.join(TIPS))?;
    Ok(())
}

#[derive(Default)]
pub(crate) struct TipUpdates(SavedTips);

impl TipUpdates {
    pub(crate) fn plan<'a>(
        common: &Path,
        state: &StackState,
        inspection: &Inspection,
        edges: impl IntoIterator<Item = &'a Edge>,
        refresh: bool,
    ) -> CliResult<Self> {
        let mut edges = edges.into_iter().peekable();
        if edges.peek().is_none() {
            return Ok(Self::default());
        }
        let saved = read_tips(common, state)?;
        let mut updates = Self::default();
        for edge in edges {
            let branch = &edge.child;
            let tip = &inspection.tips[branch].oid;
            if saved
                .get(branch)
                .is_none_or(|row| refresh && row[2] != *tip)
            {
                updates.0.insert(
                    branch.clone(),
                    [edge.parent.clone(), edge.cutoff.clone(), tip.clone()],
                );
            }
        }
        Ok(updates)
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(crate) fn preview(&self, invocation: &Invocation) {
        for (branch, [_, _, tip]) in &self.0 {
            println!(
                "{} local tip for {} at {tip}",
                invocation.stdout().bold("Would save"),
                short(branch)
            );
        }
    }

    pub(crate) fn refresh(
        &self,
        common: &Path,
        state: &StackState,
        invocation: &Invocation,
    ) -> CliResult<()> {
        self.save(common, read_tips(common, state)?, invocation)
    }

    fn save(&self, common: &Path, mut saved: SavedTips, invocation: &Invocation) -> CliResult<()> {
        saved.extend(self.0.clone());
        write_tips(common, &saved).map_err(|error| {
            failure("could not save local tips")
                .detail(error)
                .text("; check metadata permissions and retry ")
                .command("bs track --refresh <branch>")
        })?;
        for (branch, [_, _, tip]) in &self.0 {
            invocation.status(format_args!(
                "Saved local tip for {} at {tip}",
                short(branch)
            ));
        }
        Ok(())
    }

    pub(crate) fn backfill(
        &self,
        common: &Path,
        path: &Path,
        invocation: &Invocation,
    ) -> CliResult<()> {
        if self.is_empty() {
            return Ok(());
        }
        let bytes = fs::read(path).map_err(super::read_error)?;
        let state = super::parse_state(&bytes)?;
        store::transact(
            common,
            path,
            "butter-stacks.lock",
            Some(&bytes),
            &bytes,
            invocation.stderr(),
            || {
                let tips = restack::direct_tips(&["refs/heads/"])?;
                let saved = read_tips(common, &state)?;
                for (branch, [parent, cutoff, expected]) in &self.0 {
                    if !matches_edge(&state, branch, parent, cutoff)
                        || saved.contains_key(branch)
                        || tips.get(branch) != Some(expected)
                        || tips.get(parent) != Some(cutoff)
                    {
                        return Err(failure(format!("branch changed: {}", short(branch)))
                            .inspect("bs ls --long"));
                    }
                }
                self.save(common, saved, invocation)
            },
        )?;
        Ok(())
    }
}

fn short(branch: &str) -> &str {
    branch.strip_prefix("refs/heads/").unwrap_or(branch)
}

pub(crate) struct RepairPlan<'a> {
    common: &'a Path,
    pub original: &'a [u8],
    pub witnesses: HashSet<String>,
    selected: Vec<String>,
    recorded_tips: HashSet<String>,
    replacements: HashMap<String, String>,
}

impl<'a> RepairPlan<'a> {
    pub(crate) fn resolve(
        common: &'a Path,
        original: &'a [u8],
        state: &StackState,
        inspection: &Inspection,
        edges: &[&Edge],
    ) -> Self {
        let mut plan = Self {
            common,
            original,
            witnesses: HashSet::new(),
            selected: Vec::new(),
            recorded_tips: HashSet::new(),
            replacements: HashMap::new(),
        };
        if inspection.stale.is_empty() || edges.is_empty() {
            return plan;
        }
        // A sibling can prove a shared boundary without becoming selected.
        let stale = state
            .subtree(&edges[0].child)
            .into_iter()
            .filter(|edge| inspection.stale.contains(&edge.child))
            .map(|edge| edge.child.clone())
            .collect();
        plan.replacements = resolve_repairs(common, state, &inspection.tips, &stale);
        let selected: HashSet<_> = edges.iter().map(|edge| &edge.child).collect();
        plan.witnesses.extend(
            plan.replacements
                .extract_if(|branch, _| !selected.contains(branch))
                .map(|(branch, _)| branch),
        );
        plan.selected = edges.iter().map(|edge| edge.child.clone()).collect();
        plan.recorded_tips = edges
            .iter()
            .filter(|edge| plan.replacements.contains_key(&edge.child))
            .flat_map(|edge| [edge.parent.clone(), edge.child.clone()])
            .collect();
        plan
    }

    pub(crate) fn apply(&self, state: &mut StackState, inspection: &mut Inspection) {
        if !self.is_empty() {
            state.apply_repairs(&self.replacements, &mut inspection.stale);
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.replacements.is_empty()
    }

    pub(crate) fn records_tip(&self, edge: &Edge) -> bool {
        self.recorded_tips.contains(&edge.child)
    }

    pub(crate) fn persist(
        &self,
        state: &StackState,
        inspection: &Inspection,
        dry_run: bool,
        invocation: &mut Invocation,
    ) -> CliResult<()> {
        if self.replacements.is_empty() {
            return Ok(());
        }
        if dry_run {
            if self.common.join("butter-stacks.lock").exists() {
                return Err(store::locked());
            }
        } else {
            store::transact(
                self.common,
                &self.common.join(super::STATE_FILE),
                "butter-stacks.lock",
                Some(self.original),
                super::serialize_state(state).as_bytes(),
                invocation.stderr(),
                || {
                    let direct = restack::direct_tips(&["refs/heads/"])?;
                    restack::verify_tip(inspection, &direct, &state.trunk)?;
                    for branch in self.selected.iter().chain(&self.witnesses) {
                        restack::verify_tip(inspection, &direct, branch)?;
                    }
                    Ok(())
                },
            )?;
        }
        self.report(state, inspection, dry_run, invocation);
        Ok(())
    }

    pub(crate) fn report(
        &self,
        state: &StackState,
        inspection: &Inspection,
        dry_run: bool,
        invocation: &mut Invocation,
    ) {
        let repaired = self
            .selected
            .iter()
            .filter(|branch| self.replacements.contains_key(*branch))
            .filter_map(|branch| state.edges.iter().find(|edge| edge.child == *branch));
        if !dry_run && !self.replacements.is_empty() {
            record_tips(
                self.common,
                state,
                self.recorded_tips
                    .iter()
                    .map(|branch| (branch.as_str(), inspection.tips[branch].oid.as_str())),
            );
        }
        for edge in repaired {
            let detail = format!("cutoff for {} at {}", short(&edge.child), edge.cutoff);
            if dry_run {
                println!("{} {detail}", invocation.stdout().bold("Would repair"));
            } else {
                invocation.completed(format_args!("Repaired {detail}"));
            }
        }
    }
}

struct Transition<'a> {
    old: &'a str,
    new: &'a str,
    time: u64,
    action: &'a str,
}

fn parse_transition(line: &str, length: usize) -> Option<Transition<'_>> {
    let (header, action) = line.split_once('\t')?;
    let mut fields = header.split(' ');
    let old = fields.next()?;
    let new = fields.next()?;
    let time = fields.nth_back(1)?.parse().ok()?;
    validate_oid(old, length).ok()?;
    validate_oid(new, length).ok()?;
    Some(Transition {
        old,
        new,
        time,
        action,
    })
}

// Read the actual old OID, not @{1}: expiration can leave gaps between entries.
fn previous_tip(common: &Path, tip: &BranchTip, is_finish: bool) -> Option<(String, u64)> {
    let log = fs::read_to_string(common.join("logs").join(&tip.reference)).ok()?;
    let entry = parse_transition(log.lines().next_back()?, tip.oid.len())?;
    if entry.new != tip.oid || entry.old == entry.new {
        return None;
    }
    if is_finish {
        let onto = entry
            .action
            .strip_prefix(&format!("rebase (finish): {} onto ", tip.reference))?;
        validate_oid(onto, tip.oid.len()).ok()?;
    } else if entry.action != "rewritten during rebase" {
        return None;
    }
    Some((entry.old.to_owned(), entry.time))
}

fn find_rebase<'a>(
    log: &'a str,
    tip: &BranchTip,
    old: &str,
    finish_time: u64,
) -> Option<HashSet<&'a str>> {
    let finish = format!("rebase (finish): returning to {}", tip.reference);
    let mut lines = log.lines().rev();
    let mut next = tip.oid.as_str();
    let mut rewritten = HashSet::new();
    let last = lines.find_map(|line| {
        let entry = parse_transition(line, tip.oid.len())?;
        (entry.action == finish && entry.new == next).then_some(entry)
    })?;
    if last.old != next || last.time < finish_time {
        return None;
    }
    for line in lines {
        let entry = parse_transition(line, tip.oid.len())?;
        if entry.new != next || entry.time > finish_time {
            return None;
        }
        if entry.action.starts_with("rebase (start): ") {
            return (entry.old == old).then_some(rewritten);
        }
        if entry.old == entry.new
            || !matches!(
                entry.action.split_once(": ")?.0,
                "rebase (pick)" | "rebase (fixup)" | "rebase (squash)"
            )
        {
            return None;
        }
        rewritten.insert(entry.new);
        next = entry.old;
    }
    None
}

fn is_linear(base: &str, tip: &str) -> bool {
    if base == tip {
        return true;
    }
    let range = format!("{base}..{tip}");
    git::is_ancestor(base, tip).unwrap_or(false)
        && git::run_git_output(&["rev-list", "--merges", "-1", &range, "--"])
            .is_ok_and(|out| out.status.success() && out.stdout.is_empty() && out.stderr.is_empty())
}

pub(crate) fn resolve_repairs(
    common: &Path,
    state: &StackState,
    tips: &HashMap<String, BranchTip>,
    stale: &BTreeSet<String>,
) -> HashMap<String, String> {
    let mut repairs = HashMap::new();
    if stale.is_empty() {
        return repairs;
    }
    let Ok(saved) = read_tips(common, state) else {
        return repairs;
    };
    if !stale.iter().any(|branch| saved.contains_key(branch))
        || crate::restack::check_history_overlays(common).is_err()
    {
        return repairs;
    }
    let Some(head) = git::run_git(&["rev-parse", "--git-path", "logs/HEAD"])
        .ok()
        .and_then(|path| fs::read_to_string(path.trim_end()).ok())
    else {
        return repairs;
    };
    for branch in stale.iter().filter(|branch| saved.contains_key(*branch)) {
        let tip = &tips[branch];
        let Some((mut old, finish_time)) = previous_tip(common, tip, true) else {
            continue;
        };
        let Some(rewritten) = find_rebase(&head, tip, &old, finish_time) else {
            continue;
        };
        // Accept the whole rewritten path only when both versions reach
        // the same still-valid boundary below the rewritten parents.
        let mut changes = Vec::new();
        for edge in state.path(branch).into_iter().rev() {
            let current = &tips[&edge.child].oid;
            let is_stale = stale.contains(&edge.child);
            if !is_stale && !rewritten.contains(edge.cutoff.as_str()) {
                if is_linear(&edge.cutoff, &old) && is_linear(&edge.cutoff, current) {
                    repairs.extend(changes);
                }
                break;
            }
            let Some(parent) = tips.get(&edge.parent) else {
                break;
            };
            let Some([_, _, recorded]) = saved.get(&edge.child) else {
                break;
            };
            if edge.parent == state.trunk || !rewritten.contains(parent.oid.as_str()) {
                break;
            }
            let Some((previous, updated)) = previous_tip(common, parent, false) else {
                break;
            };
            if updated < finish_time || !is_linear(&parent.oid, current) {
                break;
            }
            // Another arm may already have saved this shared edge. Verify
            // its former range too, but never replace a valid cutoff.
            if is_stale {
                if previous != edge.cutoff
                    || !is_linear(&previous, recorded)
                    || !is_linear(recorded, &old)
                {
                    break;
                }
                changes.push((edge.child.clone(), parent.oid.clone()));
            } else if edge.cutoff != parent.oid
                || recorded != current
                || !is_linear(&previous, &old)
            {
                break;
            }
            old = previous;
        }
    }
    repairs
}
