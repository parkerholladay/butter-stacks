use std::{
    collections::{BTreeMap, HashMap},
    ops::Range,
};

use super::{Layer, Result, failure, git::PreviewRepo, replay, short, warning};

#[derive(Clone, PartialEq, Eq, Hash)]
struct Entry {
    mode: String,
    oid: String,
}

struct Hunk {
    old: Range<usize>,
    new: Range<usize>,
}

struct Change {
    old: Entry,
    new: Entry,
    status: u8,
    hunks: Vec<Hunk>,
}

fn parse_range(token: &[u8]) -> Option<Range<usize>> {
    let text = std::str::from_utf8(token.get(1..)?).ok()?;
    let (start, count) = text.split_once(',').unwrap_or((text, "1"));
    let count: usize = count.parse().ok()?;
    let start = start
        .parse::<usize>()
        .ok()?
        .checked_sub(usize::from(count != 0))?;
    Some(start..start.checked_add(count)?)
}

fn read_diff(repo: &PreviewRepo, old: &str, new: &str) -> Result<BTreeMap<Vec<u8>, Change>> {
    let bytes = replay::read(
        repo,
        &[
            "-c",
            "diff.suppressBlankEmpty=false",
            "diff-tree",
            "--no-commit-id",
            "-r",
            "--raw",
            "-z",
            "-p",
            "--no-abbrev",
            "-U0",
            "--inter-hunk-context=0",
            "--diff-algorithm=myers",
            "--no-indent-heuristic",
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
            "--find-renames",
            "--ignore-submodules=none",
            old,
            new,
            "--",
        ],
    )?;
    parse_diff(&bytes)
}

fn parse_diff(bytes: &[u8]) -> Result<BTreeMap<Vec<u8>, Change>> {
    let (mut raw, patch) = parse_raw(bytes)?;
    let mut patches = Vec::new();
    for (index, (_, change)) in raw.iter().enumerate() {
        patches.push(index);
        // A type change has one raw entry, but Git emits delete and add patches.
        if change.status == b'T' {
            patches.push(index);
        }
    }
    let invalid = || failure("cannot parse Git diff");
    let mut patches = patches.into_iter();
    let mut current = None;
    for line in patch.split(|b| *b == b'\n') {
        if line.starts_with(b"diff --git ") {
            current = Some(patches.next().ok_or_else(invalid)?);
        } else if let Some(header) = line.strip_prefix(b"@@ ") {
            let mut ranges = header.split(|b| *b == b' ');
            let mut next = || ranges.next().and_then(parse_range).ok_or_else(invalid);
            raw[current.ok_or_else(invalid)?].1.hunks.push(Hunk {
                old: next()?,
                new: next()?,
            });
        } else if line.starts_with(b" ") {
            return Err(failure("unexpected context in zero-context Git diff"));
        }
    }
    if patches.next().is_some() {
        return Err(invalid());
    }
    Ok(raw.into_iter().collect())
}

type RawChanges = Vec<(Vec<u8>, Change)>;

fn parse_raw(bytes: &[u8]) -> Result<(RawChanges, &[u8])> {
    let mut fields = bytes.split(|b| *b == 0);
    let mut raw = Vec::new();
    let invalid = || failure("cannot parse Git diff");
    loop {
        let header = fields.next().ok_or_else(invalid)?;
        if header.is_empty() {
            break;
        }
        let header = std::str::from_utf8(header.strip_prefix(b":").ok_or_else(invalid)?)
            .map_err(|_| invalid())?;
        let mut parts = header.split(' ');
        let mut next = || parts.next().map(str::to_owned).ok_or_else(invalid);
        let old_mode = next()?;
        let new_mode = next()?;
        let old = Entry {
            mode: old_mode,
            oid: next()?,
        };
        let new = Entry {
            mode: new_mode,
            oid: next()?,
        };
        let status = *next()?.as_bytes().first().ok_or_else(invalid)?;
        let mut path = fields.next().ok_or_else(invalid)?;
        if matches!(status, b'R' | b'C') {
            path = fields.next().ok_or_else(invalid)?;
        }
        raw.push((
            path.to_vec(),
            Change {
                old,
                new,
                status,
                hunks: Vec::new(),
            },
        ));
    }
    let patch = fields.next().unwrap_or_default();
    if fields.next().is_some() {
        return Err(invalid());
    }
    Ok((raw, patch))
}

#[derive(Debug, PartialEq)]
enum Origin {
    Here,
    Earlier(usize),
    Ambiguous,
}

// Trace an entire interval backwards. A partial overlap or a deleted gap
// inside it means we cannot apply this edit as one contiguous replacement.
fn trace(lines: Range<usize>, hunks: &[Hunk]) -> Origin {
    let mut start = lines.start;
    for hunk in hunks {
        if hunk.new.end <= lines.start {
            start = hunk.old.end + (lines.start - hunk.new.end);
        } else if hunk.new.start >= lines.end {
            break;
        } else if hunk.new.start <= lines.start && hunk.new.end >= lines.end {
            return Origin::Here;
        } else {
            return Origin::Ambiguous;
        }
    }
    Origin::Earlier(start)
}

fn anchors(range: &Range<usize>, count: usize) -> Range<usize> {
    if range.is_empty() {
        range.start.saturating_sub(1)..(range.end + 1).min(count)
    } else {
        range.clone()
    }
}

#[derive(PartialEq, Eq, Hash)]
struct Edit {
    range: Range<usize>,
    before: Vec<u8>,
    after: Vec<u8>,
}

fn lines(bytes: &[u8]) -> Vec<&[u8]> {
    bytes.split_inclusive(|b| *b == b'\n').collect()
}

fn apply(blob: &[u8], edits: &[Edit]) -> Result<Vec<u8>> {
    let lines = lines(blob);
    let mut result = Vec::new();
    let mut cursor = 0;
    for edit in edits {
        if edit.range.start < cursor
            || edit.range.end > lines.len()
            || lines[edit.range.clone()].concat() != edit.before
        {
            return Err(
                warning("edit no longer matches its owning commit").inspect("git diff --cached")
            );
        }
        result.extend(lines[cursor..edit.range.start].concat());
        result.extend(&edit.after);
        cursor = edit.range.end;
    }
    result.extend(lines[cursor..].concat());
    Ok(result)
}

#[derive(Default)]
pub(super) struct Edits {
    updates: BTreeMap<String, Vec<u8>>,
    expected: BTreeMap<Vec<u8>, Entry>,
}

fn update(index: &mut Vec<u8>, path: &[u8], entry: &Entry) {
    index.extend(format!("{} {}\t", entry.mode, entry.oid).bytes());
    index.extend(path);
    index.push(0);
}

impl Edits {
    pub(super) fn has_updates(&self, commit: &str) -> bool {
        self.updates.contains_key(commit)
    }

    pub(super) fn first_layer(&self, layers: &[Layer]) -> Option<usize> {
        layers
            .iter()
            .position(|layer| layer.commits.iter().any(|commit| self.has_updates(commit)))
    }

    pub(super) fn tree(&self, repo: &PreviewRepo, commit: &str) -> Result<String> {
        replay::write_tree(repo, commit, &self.updates[commit])
    }

    pub(super) fn verify(&self, repo: &PreviewRepo, tip: &str, new: &str) -> Result<()> {
        // update-index can drop an existing file to make room for a
        // directory (or vice versa). Compare every path, mode and blob
        // directly instead of constructing another index the same way.
        let bytes = replay::read(
            repo,
            &[
                "diff-tree",
                "-r",
                "--raw",
                "--no-renames",
                "--no-abbrev",
                "--no-commit-id",
                "--ignore-submodules=none",
                "-z",
                tip,
                new,
                "--",
            ],
        )?;
        let (changes, _) = parse_raw(&bytes)?;
        for (path, change) in &changes {
            let Some(expected) = self.expected.get(path) else {
                return Err(warning(format!(
                    "rewrite would displace unmatched path {}",
                    String::from_utf8_lossy(path).escape_debug()
                ))
                .inspect("git status"));
            };
            if expected != &change.new {
                return Err(failure("rewritten tree does not match selected edits"));
            }
        }
        if changes.len() != self.expected.len() {
            return Err(failure("rewritten tree does not match selected edits"));
        }
        Ok(())
    }
}

struct Revision<'a> {
    oid: &'a str,
    branch: &'a str,
    diff: BTreeMap<Vec<u8>, Change>,
}

fn locate<'a>(
    history: &'a [Revision],
    path: &[u8],
    change: &'a Change,
    hunk: &Hunk,
    count: usize,
) -> Vec<(&'a Entry, usize)> {
    let mut span = anchors(&hunk.old, count);
    if span.is_empty() {
        return Vec::new();
    }
    let offset = hunk.old.start - span.start;
    let mut positions = Vec::new();
    let mut entry = &change.old;
    for revision in history {
        positions.push((entry, span.start + offset));
        let Some(delta) = revision.diff.get(path) else {
            continue;
        };
        if delta.new != *entry
            || !matches!(delta.status, b'A' | b'M')
            || (delta.hunks.is_empty() && delta.old.oid != delta.new.oid)
        {
            break;
        }
        match trace(span.clone(), &delta.hunks) {
            Origin::Here => return positions,
            Origin::Earlier(start) => span = start..start + span.len(),
            Origin::Ambiguous => break,
        }
        entry = &delta.old;
    }
    Vec::new()
}

pub(super) fn match_edits(
    repo: &PreviewRepo,
    drivers: &replay::Drivers,
    layers: &[Layer],
    staged: &str,
    tip: &str,
    all: bool,
    show: bool,
) -> Result<Edits> {
    let changes = read_diff(repo, tip, staged)?;
    let check_attributes = || {
        drivers.restricted_paths(
            repo,
            "diff",
            changes
                .iter()
                .filter(|(_, change)| matches!(change.status, b'M' | b'D'))
                .map(|(path, _)| path.as_slice()),
        )
    };
    let mut restricted = check_attributes()?;
    if changes.iter().any(|(path, change)| {
        change.status == b'R' || path == b".gitattributes" || path.ends_with(b"/.gitattributes")
    }) {
        replay::read(repo, &["read-tree", tip])?;
        restricted.extend(check_attributes()?);
    }
    let mut history = Vec::new();
    if changes.iter().any(|(path, change)| {
        !restricted.contains(path)
            && !change.hunks.is_empty()
            && matches!(change.status, b'M' | b'D')
    }) {
        for layer in layers.iter().rev() {
            for oid in layer.commits.iter().rev() {
                let mut diff = read_diff(repo, &format!("{oid}^"), oid)?;
                diff.retain(|path, _| changes.contains_key(path));
                history.push(Revision {
                    oid,
                    branch: short(&layer.edge.child),
                    diff,
                });
            }
        }
    }
    let mut edits = Edits::default();
    for (path, change) in changes {
        let name = String::from_utf8_lossy(&path).escape_debug().to_string();
        if change.status == b'A' && all && change.new.mode != "160000" {
            let layer = layers.last().unwrap();
            if layer.commits.is_empty() {
                return Err(
                    warning("current branch has no commit of its own for new files")
                        .inspect("bs ls --long"),
                );
            }
            if show {
                println!("  {name} → {} {tip}", short(&layer.edge.child));
            }
            update(
                edits.updates.entry(tip.into()).or_default(),
                &path,
                &change.new,
            );
            edits.expected.insert(path, change.new);
            continue;
        }
        if restricted.contains(&path)
            || change.hunks.is_empty()
            || !change.old.mode.starts_with("100")
            || !(change.status == b'D'
                || (change.status == b'M' && change.old.mode == change.new.mode))
        {
            if show {
                println!("  Skip {name}: new or unsupported change");
            }
            continue;
        }
        edits.match_file(repo, &history, &path, &change, &name, show)?;
    }
    Ok(edits)
}

impl Edits {
    fn match_file(
        &mut self,
        repo: &PreviewRepo,
        history: &[Revision],
        path: &[u8],
        change: &Change,
        name: &str,
        show: bool,
    ) -> Result<()> {
        let old = replay::read(repo, &["cat-file", "blob", &change.old.oid])?;
        let new = if change.status == b'D' {
            Vec::new()
        } else {
            replay::read(repo, &["cat-file", "blob", &change.new.oid])?
        };
        let before = lines(&old);
        let after = lines(&new);
        let mut residual = Vec::new();
        let mut versions = BTreeMap::new();
        for hunk in &change.hunks {
            let positions = locate(history, path, change, hunk, before.len());
            let label = format!(
                "{name}:{} (+{}, -{})",
                hunk.old.start + 1,
                hunk.new.len(),
                hunk.old.len()
            );
            let removed = before
                .get(hunk.old.clone())
                .ok_or("invalid preimage")?
                .concat();
            let added = after
                .get(hunk.new.clone())
                .ok_or("invalid postimage")?
                .concat();
            if positions.is_empty() {
                if show {
                    println!("  Skip {label}: ambiguous or outside the stack");
                }
                residual.push(Edit {
                    range: hunk.new.clone(),
                    before: added,
                    after: removed,
                });
                continue;
            }
            let owner = &history[positions.len() - 1];
            if show {
                println!("  {label} → {} {}", owner.branch, owner.oid);
            }
            for (revision, (entry, start)) in history.iter().zip(positions) {
                let (_, patches) = versions.entry(revision.oid).or_insert((entry, Vec::new()));
                patches.push(Edit {
                    range: start..start + hunk.old.len(),
                    before: removed.clone(),
                    after: added.clone(),
                });
            }
        }
        if versions.is_empty() {
            return Ok(());
        }
        // Verify from the opposite direction: undo only skipped edits on
        // the staged blob, independently of the per-commit coordinates.
        let mut expected = change.new.clone();
        if !residual.is_empty() {
            expected.oid = replay::hash(repo, "blob", &apply(&new, &residual)?)?;
        }
        self.expected.insert(path.to_vec(), expected);
        let mut groups = HashMap::new();
        for (commit, version) in versions {
            groups.entry(version).or_insert_with(Vec::new).push(commit);
        }
        for ((entry, patches), commits) in groups {
            let blob = if entry.oid == change.old.oid {
                old.as_slice()
            } else {
                &replay::read(repo, &["cat-file", "blob", &entry.oid])?
            };
            let content = apply(blob, &patches)?;
            let result = if change.status == b'D' && content.is_empty() {
                change.new.clone()
            } else {
                Entry {
                    mode: entry.mode.clone(),
                    oid: replay::hash(repo, "blob", &content)?,
                }
            };
            for commit in commits {
                update(
                    self.updates.entry(commit.to_owned()).or_default(),
                    path,
                    &result,
                );
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_context_in_a_zero_context_patch() {
        let patch = b":100644 100644 a b M\0file\0\0diff --git a/file b/file\n@@ -1,2 +1,2 @@\n-before\n+after\n unchanged\n";

        let result = parse_diff(patch);

        assert!(result.is_err());
    }

    #[test]
    fn maps_zero_context_ranges_and_rejects_mixed_owners() {
        let hunks = [Hunk {
            old: 0..0,
            new: 0..2,
        }];

        let mapped = trace(3..5, &hunks);

        assert_eq!(mapped, Origin::Earlier(1));
        assert_eq!(trace(0..2, &hunks), Origin::Here);
        assert_eq!(trace(1..3, &hunks), Origin::Ambiguous);
        assert_eq!(parse_range(b"-3,0"), Some(3..3));
        assert_eq!(parse_range(b"+4"), Some(3..4));
    }

    #[test]
    fn requires_both_neighbors_except_at_file_boundaries() {
        let hunks = [Hunk {
            old: 0..0,
            new: 0..2,
        }];

        let between = trace(anchors(&(2..2), 3), &hunks);

        assert_eq!(between, Origin::Ambiguous);
        assert_eq!(anchors(&(0..0), 3), 0..1);
        assert_eq!(anchors(&(3..3), 3), 2..3);
        assert_eq!(anchors(&(0..0), 0), 0..0);
    }
}
