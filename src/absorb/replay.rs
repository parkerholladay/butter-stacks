use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Write,
    process::{Command, Stdio},
};

use super::{
    Edge, Layer, Plan, Result, Snapshot,
    edits::Edits,
    failure,
    git::{self, PreviewRepo},
    short,
    terminal::Color,
};

pub(super) fn read(repo: &PreviewRepo, args: &[&str]) -> Result<Vec<u8>> {
    let output = repo
        .command(args)
        .env_remove("GIT_DIFF_OPTS")
        .env_remove("GIT_ATTR_SOURCE")
        .output()
        .map_err(|e| e.to_string())?;
    if !output.status.success() {
        return Err(failure("cannot plan absorb").stderr(&output.stderr));
    }
    Ok(output.stdout)
}

pub(super) fn read_text(repo: &PreviewRepo, args: &[&str]) -> Result<String> {
    Ok(git::decode_stdout(read(repo, args)?)?.trim().to_owned())
}

pub(super) fn send(mut command: Command, input: &[u8]) -> Result<Vec<u8>> {
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let mut stdin = child.stdin.take().unwrap();
    let (written, output) = std::thread::scope(|scope| {
        let writer = scope.spawn(move || stdin.write_all(input));
        let output = child.wait_with_output();
        (writer.join().unwrap(), output)
    });
    let output = output.map_err(|e| e.to_string())?;
    if !output.status.success() || written.is_err() {
        return Err(failure("Git transaction failed").stderr(&output.stderr));
    }
    Ok(output.stdout)
}

pub(super) struct Drivers {
    attribute_settings: Vec<String>,
    has_diff_set_driver: bool,
    has_merge_set_driver: bool,
    is_builtin_text: bool,
    is_default_text: bool,
}

impl Drivers {
    pub(super) fn load() -> Result<Self> {
        let config = git::run_git(&["config", "--null", "--list", "--includes"])?;
        let mut drivers = Self {
            attribute_settings: Vec::new(),
            has_diff_set_driver: false,
            has_merge_set_driver: false,
            is_builtin_text: true,
            is_default_text: true,
        };
        for entry in config.split_terminator('\0') {
            let (key, value) = entry.split_once('\n').unwrap_or((entry, "true"));
            match key {
                "core.attributesfile" | "core.ignorecase" => {
                    drivers.attribute_settings.push(format!("{key}={value}"));
                }
                _ if key.starts_with("diff.set.") => drivers.has_diff_set_driver = true,
                _ if key.starts_with("merge.set.") => drivers.has_merge_set_driver = true,
                "merge.text.driver" => drivers.is_builtin_text = false,
                "merge.default" => drivers.is_default_text = value == "text",
                _ => {}
            }
        }
        Ok(drivers)
    }

    // Resolve attributes against the private index, from the checkout root.
    // Forward matching settings only, never executable driver config.
    pub(super) fn restricted_paths<'a>(
        &self,
        repo: &PreviewRepo,
        attribute: &str,
        paths: impl Iterator<Item = &'a [u8]>,
    ) -> Result<BTreeSet<Vec<u8>>> {
        let mut input = Vec::new();
        for path in paths {
            input.extend(path);
            input.push(0);
        }
        if input.is_empty() {
            return Ok(BTreeSet::new());
        }
        let mut command = repo.command(&[]);
        for setting in &self.attribute_settings {
            command.arg("-c").arg(setting);
        }
        // --all omits absent attributes, distinguishing them from a driver
        // literally named "unspecified". A configured "set" remains ambiguous.
        command.args(["check-attr", "--cached", "-z", "--stdin", "--all"]);
        command.env_remove("GIT_ATTR_SOURCE");
        let output = send(command, &input)?;
        let mut values = BTreeMap::new();
        let mut fields = output.split(|b| *b == 0);
        while let Some(path) = fields.next().filter(|path| !path.is_empty()) {
            let name = fields.next().ok_or("cannot verify Git attributes")?;
            let value = fields.next().ok_or("cannot verify Git attributes")?;
            if name == attribute.as_bytes() {
                values.insert(path, value);
            }
        }
        let mut restricted = BTreeSet::new();
        for path in input.split_inclusive(|b| *b == 0) {
            let path = &path[..path.len() - 1];
            let is_supported = match (attribute, values.get(path).copied()) {
                ("diff", None) => true,
                ("diff", Some(b"set")) => !self.has_diff_set_driver,
                ("merge", None) => self.is_default_text && self.is_builtin_text,
                ("merge", Some(b"set")) => self.is_builtin_text && !self.has_merge_set_driver,
                ("merge", Some(b"text")) => self.is_builtin_text,
                _ => false,
            };
            if !is_supported {
                restricted.insert(path.to_vec());
            }
        }
        Ok(restricted)
    }
}

fn changed_paths(repo: &PreviewRepo, base: &str, tip: &str) -> Result<BTreeMap<Vec<u8>, Vec<u8>>> {
    let names = read(
        repo,
        &[
            "diff-tree",
            "-r",
            "--no-commit-id",
            "--find-renames",
            "-l0",
            "--name-status",
            "-z",
            base,
            tip,
            "--",
        ],
    )?;
    let mut fields = names.split(|b| *b == 0);
    let mut paths = BTreeMap::new();
    while let Some(status) = fields.next().filter(|status| !status.is_empty()) {
        let mut next = || {
            fields
                .next()
                .filter(|name| !name.is_empty())
                .ok_or("invalid changed path")
        };
        let mut path = next()?;
        if status.starts_with(b"R") {
            let destination = next()?;
            paths.insert(path.to_vec(), destination.to_vec());
            path = destination;
        }
        paths.insert(path.to_vec(), path.to_vec());
    }
    Ok(paths)
}

fn needs_merge_driver(
    repo: &PreviewRepo,
    base: &str,
    parent: &str,
    commit: &str,
    drivers: &Drivers,
) -> Result<bool> {
    let child = changed_paths(repo, base, commit)?;
    if child.is_empty() {
        return Ok(false);
    }
    let upstream = changed_paths(repo, base, parent)?;
    let mut paths = BTreeSet::new();
    // A rename can overlap at the source but select a driver at the destination.
    for (path, destination) in &child {
        if let Some(other) = upstream.get(path) {
            paths.extend([path.as_slice(), destination.as_slice(), other.as_slice()]);
        }
    }
    if paths.is_empty() {
        return Ok(false);
    }
    for tree in [parent, commit] {
        read(repo, &["read-tree", tree])?;
        if !drivers
            .restricted_paths(repo, "merge", paths.iter().copied())?
            .is_empty()
        {
            return Ok(true);
        }
    }
    Ok(false)
}

pub(super) fn hash(repo: &PreviewRepo, kind: &str, bytes: &[u8]) -> Result<String> {
    let oid = send(
        repo.command(&["hash-object", "-w", "-t", kind, "--stdin"]),
        bytes,
    )?;
    Ok(git::decode_stdout(oid)?.trim().to_owned())
}

// Git can freshen even a borrowed object's timestamp when writing a
// duplicate. Borrow objects only while reading the selected snapshots.
pub(super) fn isolate(repo: &PreviewRepo, layers: &[Layer]) -> Result<()> {
    let objects = repo.dir().join("objects");
    let alternates = objects.join("info/alternates");
    let saved = objects.join("info/alternates.saved");
    if saved.exists() {
        fs::rename(&saved, &alternates).map_err(|e| e.to_string())?;
    }
    let mut revisions = String::new();
    for layer in layers {
        for oid in std::iter::once(&layer.base).chain(&layer.commits) {
            revisions.push_str(oid);
            revisions.push('\n');
        }
    }
    let oids = send(
        repo.command(&[
            "rev-list",
            "--objects",
            "--no-object-names",
            "--indexed-objects",
            "--no-walk=unsorted",
            "--stdin",
        ]),
        revisions.as_bytes(),
    )?;
    let pack = objects.join("pack/pack");
    send(
        repo.command(&[
            "pack-objects",
            "--window=0",
            "--compression=0",
            pack.to_str().ok_or("invalid preview pack path")?,
        ]),
        &oids,
    )?;
    fs::rename(alternates, saved).map_err(|e| e.to_string())?;
    Ok(())
}

pub(super) fn restore_alternates(repo: &PreviewRepo) -> Result<()> {
    let info = repo.dir().join("objects/info");
    fs::rename(info.join("alternates.saved"), info.join("alternates"))
        .map_err(|e| e.to_string().into())
}

pub(super) fn write_tree(repo: &PreviewRepo, base: &str, updates: &[u8]) -> Result<String> {
    read(repo, &["read-tree", base])?;
    send(
        repo.command(&["update-index", "-z", "--index-info"]),
        updates,
    )?;
    read_text(repo, &["write-tree"])
}

fn rewrite(repo: &PreviewRepo, commit: &str, tree: &str, parent: &str) -> Result<String> {
    let raw = read(repo, &["cat-file", "commit", commit])?;
    let split = raw
        .windows(2)
        .position(|pair| pair == b"\n\n")
        .ok_or("invalid commit")?;
    let mut new = format!("tree {tree}\nparent {parent}\n").into_bytes();
    let mut skip = false;
    for line in raw[..split].split(|b| *b == b'\n') {
        if !line.starts_with(b" ") {
            skip = line.starts_with(b"tree ")
                || line.starts_with(b"parent ")
                || line.starts_with(b"gpgsig ")
                || line.starts_with(b"gpgsig-sha256 ");
        }
        if !skip {
            new.extend(line);
            new.push(b'\n');
        }
    }
    new.extend(&raw[split + 1..]);
    hash(repo, "commit", &new)
}

enum Replay {
    Moved(String),
    Blocked(&'static str),
}

fn replay_layer(
    repo: &PreviewRepo,
    layer: &Layer,
    parent: &str,
    drivers: &Drivers,
) -> Result<Replay> {
    let mut tip = parent.to_owned();
    let mut base = &layer.base;
    for commit in &layer.commits {
        if needs_merge_driver(repo, base, &tip, commit, drivers)? {
            return Ok(Replay::Blocked("merge driver conflict"));
        }
        // Git 2.39 has no --merge-base. Give the new tree the old parent
        // so merge-tree uses exactly the same base as a cherry-pick.
        let tree = read_text(repo, &["rev-parse", &format!("{tip}^{{tree}}")])?;
        let synthetic = rewrite(repo, commit, &tree, base)?;
        let output = repo
            .command(&["merge-tree", "--write-tree", &synthetic, commit])
            .env_remove("GIT_ATTR_SOURCE")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .output()
            .map_err(|e| e.to_string())?;
        let first = output
            .stdout
            .split(|b| *b == b'\n')
            .next()
            .unwrap_or_default();
        let valid_tree = first.len() == tip.len() && first.iter().all(u8::is_ascii_hexdigit);
        if output.status.code() == Some(1) && output.stderr.is_empty() && valid_tree {
            return Ok(Replay::Blocked("conflict"));
        }
        if !output.status.success() || !output.stderr.is_empty() || !valid_tree {
            return Err(failure("cannot replay descendant").stderr(&output.stderr));
        }
        let tree = git::decode_stdout(first.to_vec())?;
        tip = rewrite(repo, commit, &tree, &tip)?;
        base = commit;
    }
    Ok(Replay::Moved(tip))
}

pub(super) fn build(
    repo: &PreviewRepo,
    drivers: &Drivers,
    snapshot: &Snapshot,
    layers: &[Layer],
    affected: &[&Edge],
    edits: Edits,
    color: Option<Color>,
) -> Result<Plan> {
    let mut plan = Plan::default();
    let mut tip = layers[0].base.clone();
    for layer in layers {
        plan.cutoffs.insert(layer.edge.child.clone(), tip.clone());
        if layer.commits.is_empty()
            && let Some(color) = color
        {
            println!(
                "{} {} onto {} (empty layer)",
                color.bold("Would move"),
                short(&layer.edge.child),
                short(&layer.edge.parent)
            );
        }
        for commit in &layer.commits {
            if !edits.has_updates(commit) {
                tip.clone_from(commit);
                continue;
            }
            if let Some(color) = color {
                println!(
                    "{} {} {commit}",
                    color.bold("Would rewrite"),
                    short(&layer.edge.child)
                );
            }
            let tree = edits.tree(repo, commit)?;
            tip = rewrite(repo, commit, &tree, &tip)?;
        }
        plan.tips.insert(layer.edge.child.clone(), tip.clone());
    }
    edits.verify(repo, snapshot.tip(&snapshot.branch), &tip)?;
    let forks = affected
        .iter()
        .filter(|edge| !plan.tips.contains_key(&edge.child))
        .map(|edge| snapshot.layer(edge, false))
        .collect::<Result<Vec<_>>>()?;
    if forks.is_empty() {
        return Ok(plan);
    }
    isolate(repo, &forks)?;
    for layer in forks {
        let edge = layer.edge;
        let Some(parent) = plan.tips.get(&edge.parent) else {
            if let Some(color) = color {
                println!(
                    "{} {} (blocked parent)",
                    color.bold("Would skip"),
                    short(&edge.child)
                );
            }
            continue;
        };
        match replay_layer(repo, &layer, parent, drivers)? {
            Replay::Moved(new) => {
                if let Some(color) = color {
                    println!(
                        "{} {} onto {}",
                        color.bold("Would replay"),
                        short(&edge.child),
                        short(&edge.parent)
                    );
                }
                plan.cutoffs.insert(edge.child.clone(), parent.clone());
                plan.tips.insert(edge.child.clone(), new);
            }
            Replay::Blocked(reason) => {
                if let Some(color) = color {
                    println!(
                        "{} {} at {} (replay boundary {})",
                        color.bold("Would keep"),
                        short(&edge.child),
                        snapshot.tip(&edge.child),
                        layer.base
                    );
                }
                plan.cutoffs.insert(edge.child.clone(), layer.base);
                plan.conflicts.push((edge.child.clone(), reason));
            }
        }
    }
    Ok(plan)
}
