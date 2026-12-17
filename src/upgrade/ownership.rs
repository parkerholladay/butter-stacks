use std::{
    fs, io,
    path::{Path, PathBuf},
};

use serde_json::Value;

use super::{BINARY, CliResult, Diagnostic, INSTALLED, REPOSITORY, archive, warning};

mod record;

pub(crate) struct Installation {
    pub binary: PathBuf,
    pub receipt: PathBuf,
    original: String,
}

#[derive(Clone, Copy)]
enum Operation<'a> {
    Upgrade(Option<&'a str>),
    Uninstall,
}

fn unmanaged() -> Diagnostic {
    warning("cannot verify Butter Stacks installer ownership")
        .text("; use your original installation method")
}

fn regular_file(path: &Path) -> CliResult<bool> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(unmanaged().detail(e)),
    };
    if !metadata.is_file() {
        return Err(unmanaged().detail(path.display()));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if metadata.nlink() != 1 {
            return Err(unmanaged().detail(path.display()));
        }
    }
    #[cfg(windows)]
    if super::windows::is_reparse(&metadata)
        || !super::windows::has_single_link(path).map_err(|e| unmanaged().detail(e))?
    {
        return Err(unmanaged().detail(path.display()));
    }
    Ok(true)
}

pub(crate) fn receipt_for(binary: &Path, version: &str) -> io::Result<String> {
    let ending = if cfg!(windows) { "" } else { "\n" };
    Ok(format!("bs {version} {}{ending}", archive::digest(binary)?))
}

impl Installation {
    pub fn inspect(binary: PathBuf, pin: Option<&str>) -> CliResult<Self> {
        Self::inspect_for(binary, Operation::Upgrade(pin))
    }

    pub fn inspect_for_uninstall(binary: PathBuf) -> CliResult<Self> {
        Self::inspect_for(binary, Operation::Uninstall)
    }

    fn inspect_for(binary: PathBuf, operation: Operation) -> CliResult<Self> {
        let dir = binary.parent().ok_or_else(unmanaged)?;
        if !binary.is_absolute() || binary.file_name().is_none_or(|name| name != BINARY) {
            return Err(unmanaged());
        }
        #[cfg(unix)]
        if binary.is_symlink() {
            return Err(linked_brew_advice(&binary, dir, operation)?.unwrap_or_else(unmanaged));
        }
        #[cfg(windows)]
        if super::windows::is_reparse(
            &fs::symlink_metadata(dir).map_err(|e| unmanaged().detail(e))?,
        ) {
            return Err(unmanaged().detail(dir.display()));
        }
        if !regular_file(&binary)? {
            return Err(unmanaged());
        }
        let receipt = dir.join(".bs-install");
        let has_receipt = regular_file(&receipt)?;
        if dir
            .file_name()
            .is_some_and(|name| name == "bin" || cfg!(windows) && name.eq_ignore_ascii_case("bin"))
            && let Some(root) = dir.parent()
        {
            let cargo = cargo_owner(root, operation)?;
            let brew = brew_owner(root, operation)?;
            match (cargo, brew, has_receipt) {
                (None, None, _) => {}
                (Some(advice), None, false) | (None, Some(advice), false) => return Err(advice),
                _ => return Err(unmanaged().detail("conflicting installation records")),
            }
        }
        if !has_receipt {
            return Err(unmanaged());
        }
        let original = fs::read_to_string(&receipt).map_err(|e| unmanaged().detail(e))?;
        if original != receipt_for(&binary, INSTALLED).map_err(|e| unmanaged().detail(e))? {
            return Err(unmanaged().detail("stale or invalid .bs-install"));
        }
        Ok(Self {
            binary,
            receipt,
            original,
        })
    }

    pub fn revalidate(&self) -> CliResult<()> {
        let changed = || unmanaged().detail("installation changed since verification");
        if Self::inspect(self.binary.clone(), None)
            .map_err(|_| changed())?
            .original
            != self.original
        {
            return Err(changed());
        }
        Ok(())
    }

    pub fn revalidate_receipt(&self) -> CliResult<()> {
        if !regular_file(&self.receipt)?
            || fs::read_to_string(&self.receipt).map_err(|e| unmanaged().detail(e))?
                != self.original
        {
            return Err(unmanaged().detail("receipt changed since verification"));
        }
        Ok(())
    }
}

fn read_record(path: &Path) -> CliResult<Option<Value>> {
    if !regular_file(path)? {
        return Ok(None);
    }
    let bytes = fs::read(path).map_err(|e| unmanaged().detail(e))?;
    record::parse(&bytes)
        .map(Some)
        .map_err(|_| unmanaged().detail(path.display()))
}

fn cargo_owner(root: &Path, operation: Operation) -> CliResult<Option<Diagnostic>> {
    let Some(record) = read_record(&root.join(".crates2.json"))? else {
        return Ok(None);
    };
    let installs = record["installs"].as_object().ok_or_else(unmanaged)?;
    let mut owner = None;
    for (id, record) in installs {
        let bins = record["bins"].as_array().ok_or_else(unmanaged)?;
        let mut has_binary = false;
        for bin in bins {
            let name = bin.as_str().ok_or_else(unmanaged)?;
            if name == BINARY || cfg!(windows) && name.eq_ignore_ascii_case(BINARY) {
                if has_binary {
                    return Err(unmanaged());
                }
                has_binary = true;
            }
        }
        if !has_binary {
            continue;
        }
        let prefix = format!("butter-stacks {INSTALLED} (");
        let source = id
            .strip_prefix(&prefix)
            .and_then(|id| id.strip_suffix(')'))
            .ok_or_else(unmanaged)?;
        if owner.is_some() || source.is_empty() {
            return Err(unmanaged());
        }
        let advice = warning("Cargo manages this installation")
            .text(format!("; installation root: {}", root.display()));
        let Operation::Upgrade(pin) = operation else {
            owner = Some(
                advice
                    .text("; replace <root> with that path and run ")
                    .command("cargo uninstall --root \"<root>\" butter-stacks"),
            );
            continue;
        };
        let command = "cargo install --locked --root \"<root>\"";
        let url = source.split(['?', '#']).next().unwrap_or_default();
        owner = Some(
            if matches!(
                source,
                "registry+https://github.com/rust-lang/crates.io-index"
                    | "sparse+https://index.crates.io/"
            ) {
                let version = pin.map_or_else(String::new, |v| format!(" --version {v}"));
                advice
                    .text("; replace <root> with that path and run ")
                    .command(format!(
                        "{command} --registry crates-io{version} butter-stacks"
                    ))
            } else if url.strip_suffix(".git").unwrap_or(url) == format!("git+{REPOSITORY}") {
                let (intro, tag) = match pin {
                    Some(v) => ("; run ", format!("v{v}")),
                    None => (
                        "; set TAG to a published release tag, then run ",
                        "\"$TAG\"".into(),
                    ),
                };
                advice
                    .text("; replace <root> with that path")
                    .text(intro)
                    .command(format!(
                        "{command} --git {REPOSITORY} --tag {tag} butter-stacks"
                    ))
            } else {
                advice.text("; reinstall with Cargo from your original source")
            },
        );
    }
    Ok(owner)
}

#[cfg(unix)]
fn linked_brew_advice(
    binary: &Path,
    dir: &Path,
    operation: Operation,
) -> CliResult<Option<Diagnostic>> {
    let target = binary.canonicalize().map_err(|e| unmanaged().detail(e))?;
    if !target.ends_with("bin/bs") || !regular_file(&target)? {
        return Ok(None);
    }
    let target_dir = target.parent().ok_or_else(unmanaged)?;
    let keg = target_dir.parent().ok_or_else(unmanaged)?;
    for bin in [dir, target_dir] {
        if regular_file(&bin.join(".bs-install"))? {
            return Err(unmanaged().detail("conflicting installation records"));
        }
        if bin.ends_with("bin")
            && let Some(root) = bin.parent()
            && (cargo_owner(root, operation)?.is_some()
                || root != keg && brew_owner(root, operation)?.is_some())
        {
            return Err(unmanaged().detail("conflicting installation records"));
        }
    }
    brew_owner(keg, operation)
}

fn brew_owner(root: &Path, operation: Operation) -> CliResult<Option<Diagnostic>> {
    if !root
        .parent()
        .is_some_and(|dir| dir.ends_with("Cellar/butter-stacks"))
    {
        return Ok(None);
    }
    let Some(record) = read_record(&root.join("INSTALL_RECEIPT.json"))? else {
        return Ok(None);
    };
    let version = root
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(unmanaged)?;
    let version = match version.split_once('_') {
        Some((version, suffix))
            if !suffix.is_empty() && suffix.bytes().all(|c| c.is_ascii_digit()) =>
        {
            version
        }
        _ => version,
    };
    if version != INSTALLED || record["source"]["tap"] != "parkerholladay/tap" {
        return Err(unmanaged());
    }
    Ok(Some(
        warning("Homebrew manages this installation")
            .text("; run ")
            .command(match operation {
                Operation::Upgrade(_) => "brew upgrade parkerholladay/tap/butter-stacks",
                Operation::Uninstall => "brew uninstall parkerholladay/tap/butter-stacks",
            }),
    ))
}
