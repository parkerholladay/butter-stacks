use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

use super::{History, Result, git};
use crate::{Diagnostic, create::CheckoutPreview, failure, warning};

pub(super) fn require_clean() -> Result<()> {
    check_clean(None)
}

pub(super) fn check_clean(preview: Option<&CheckoutPreview>) -> Result<()> {
    crate::create::ensure_no_operation_files()?;
    if !checkout_paths(
        preview,
        &[
            "status",
            "--porcelain",
            "-z",
            "--untracked-files=no",
            "--ignore-submodules=none",
        ],
    )?
    .is_empty()
    {
        return Err(warning("tracked changes").text("; commit or stash them before restacking"));
    }
    Ok(())
}

fn paths(args: &[&str]) -> Result<Vec<u8>> {
    history_paths(History::Local, args)
}

fn checkout_paths(preview: Option<&CheckoutPreview>, args: &[&str]) -> Result<Vec<u8>> {
    match preview {
        Some(view) => view.paths(args),
        None => paths(args),
    }
}

fn history_paths(history: History<'_>, args: &[&str]) -> Result<Vec<u8>> {
    let output = history.output(args)?;
    if !output.status.success() {
        return Err(
            failure("cannot inspect checkout").detail(String::from_utf8_lossy(&output.stderr))
        );
    }
    Ok(output.stdout)
}

fn filenames(bytes: &[u8]) -> impl Iterator<Item = &[u8]> {
    bytes.split(|b| *b == 0).filter(|path| !path.is_empty())
}

fn staged() -> Result<Vec<u8>> {
    paths(&[
        "diff",
        "--cached",
        "--raw",
        "--no-abbrev",
        "--no-relative",
        "--no-renames",
        "-z",
        "HEAD",
        "--",
    ])
}

pub(super) fn record_pause(dir: &Path, scope: &super::Scope<'_>) -> Result<()> {
    let head = git::run_git(&["rev-parse", "--verify", "HEAD"])?;
    fs::write(dir.join("butter-pause"), staged()?)
        .and_then(|()| fs::write(dir.join("butter-head"), head))
        .map_err(|e| scope.recovery(failure("cannot record paused paths").detail(e)))
}

pub(super) fn protect_abort(dir: &Path, scope: &super::Scope<'_>) -> Result<()> {
    // Git's actual unmerged paths may differ from the patch after a rename.
    // Auto-staged paths are safe to discard only if their entries haven't changed.
    let saved = fs::read(dir.join("butter-pause"))
        .map_err(|e| scope.recovery(failure("cannot verify paused paths").detail(e)))?;
    let mut fields = filenames(&saved);
    let mut original = BTreeMap::new();
    while let Some(info) = fields.next() {
        original.insert(fields.next().ok_or("invalid paused paths")?, info);
    }
    let current = staged()?;
    let mut fields = filenames(&current);
    let unstaged = paths(&[
        "diff",
        "--name-only",
        "--no-relative",
        "--no-renames",
        "-z",
        "--",
    ])?;
    let mut changed: BTreeSet<_> = filenames(&unstaged).collect();
    while let Some(info) = fields.next() {
        let path = fields.next().ok_or("invalid staged paths")?;
        if original.get(path) != Some(&info) {
            changed.insert(path);
        }
    }
    for path in changed {
        if !original.get(path).is_some_and(|info| info.ends_with(b" U")) {
            return Err(warning(format!(
                "aborting could discard changes to {}",
                String::from_utf8_lossy(path)
            ))
            .inspect("git status")
            .text(" and save unrelated edits first"));
        }
    }
    Ok(())
}

fn collision(path: &[u8]) -> Diagnostic {
    warning(format!(
        "local file collision at {}",
        String::from_utf8_lossy(path)
    ))
    .text("; move local files aside and retry")
}

pub(super) fn protect_files(tree: &str, replay: Option<(&str, &str)>) -> Result<()> {
    protect_destination(None, History::Local, tree, replay)
}

pub(super) fn check_replay(
    view: &CheckoutPreview,
    history: History<'_>,
    tip: &str,
    parent: &str,
    base: &str,
    parent_moves: bool,
) -> Result<()> {
    protect_destination(
        Some(view),
        History::Local,
        tip,
        parent_moves.then_some((base, tip)),
    )?;
    if !parent_moves {
        protect_destination(Some(view), history, parent, Some((base, tip)))?;
    }
    Ok(())
}

pub(super) fn protect_destination(
    preview: Option<&CheckoutPreview>,
    history: History<'_>,
    tree: &str,
    replay: Option<(&str, &str)>,
) -> Result<()> {
    // Without exclude rules, --others includes ignored files too. Git's rebase
    // resets can overwrite either kind, even on the way to the final tree.
    let files = checkout_paths(
        preview,
        &[
            "--no-literal-pathspecs",
            "ls-files",
            "--others",
            "--full-name",
            "-z",
            "--",
            ":/",
        ],
    )?;
    if files.is_empty() {
        return Ok(());
    }
    let local: BTreeSet<_> = filenames(&files).collect();
    let check = |path: &[u8]| {
        let mut prefix = path.to_vec();
        prefix.push(b'/');
        let descendant = local.range(prefix.as_slice()..).next();
        if local.contains(path)
            || descendant.is_some_and(|p| p.starts_with(&prefix))
            || path
                .iter()
                .enumerate()
                .any(|(i, b)| *b == b'/' && local.contains(&path[..i]))
        {
            return Err(collision(path));
        }
        Ok(())
    };
    let destination = history_paths(
        history,
        &["ls-tree", "--full-tree", "-r", "--name-only", "-z", tree],
    )?;
    for path in filenames(&destination) {
        check(path)?;
    }
    if let Some((base, tip)) = replay {
        let range = format!("{base}..{tip}");
        let patch = checkout_paths(
            preview,
            &[
                "log",
                "--format=",
                "--no-relative",
                "--no-renames",
                "--name-only",
                "-z",
                &range,
                "--",
            ],
        )?;
        for path in filenames(&patch) {
            check(path)?;
        }
        let dirs = move_destinations(preview, history, base, tree, &range)?;
        if !dirs.is_empty() {
            let head = paths(&["ls-tree", "--full-tree", "-r", "--name-only", "-z", "HEAD"])?;
            let index = checkout_paths(
                preview,
                &[
                    "--no-literal-pathspecs",
                    "ls-files",
                    "--cached",
                    "--full-name",
                    "-z",
                    "--",
                    ":/",
                ],
            )?;
            // A move can carry a path introduced by either side, a previous
            // move or a staged resolution. Don't project chains of renames.
            let components: BTreeSet<_> = [&destination, &patch, &head, &index]
                .into_iter()
                .flat_map(|bytes| filenames(bytes))
                .flat_map(|path| path.split(|b| *b == b'/'))
                .collect();
            for path in local {
                let mut start = 0;
                for part in path.split(|b| *b == b'/') {
                    if dirs.contains(&path[..start]) && components.contains(part) {
                        return Err(collision(path));
                    }
                    start += part.len() + 1;
                }
            }
        }
    }
    Ok(())
}

fn directory(path: &[u8]) -> &[u8] {
    &path[..path.iter().rposition(|b| *b == b'/').map_or(0, |i| i + 1)]
}

fn move_destinations(
    preview: Option<&CheckoutPreview>,
    history: History<'_>,
    base: &str,
    tree: &str,
    range: &str,
) -> Result<BTreeSet<Vec<u8>>> {
    let mut directories = BTreeSet::new();
    let options = [
        "--no-relative",
        "-M",
        "--diff-filter=R",
        "--name-status",
        "-z",
    ];
    for (source, command, revisions) in [
        (history, "diff", [base, tree]),
        (History::Local, "log", ["--format=", range]),
        (History::Local, "diff", ["--cached", base]),
    ] {
        let args = [&[command][..], &options, &revisions, &["--"]].concat();
        let renames = match source {
            History::Local => checkout_paths(preview, &args)?,
            History::Preview(_) => history_paths(source, &args)?,
        };
        let mut records = filenames(&renames);
        while records.next().is_some() {
            let mut from = directory(records.next().ok_or("missing rename source")?);
            let mut to = directory(records.next().ok_or("missing rename destination")?);
            while from != to && !from.is_empty() {
                directories.insert(to.to_vec());
                if to.is_empty() {
                    break;
                }
                let old_parent = directory(&from[..from.len() - 1]);
                let new_parent = directory(&to[..to.len() - 1]);
                if from[old_parent.len()..] != to[new_parent.len()..] {
                    break;
                }
                from = old_parent;
                to = new_parent;
            }
        }
    }
    Ok(directories)
}
