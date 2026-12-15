use std::{fs, io, path::PathBuf};

const STATE_FILE: &str = "butter-stacks";
const LOCK_FILE: &str = "butter-stacks.lock";

struct Branch {
    name: String,
    oid: String,
}

pub(super) fn load_or_initialize(
    state: &std::path::Path,
    allow_selection: bool,
    dry_run: bool,
    invocation: &mut crate::Invocation,
) -> Result<Vec<u8>, String> {
    match fs::read(state) {
        Ok(bytes) => return Ok(bytes),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(format!("could not read tracked stacks metadata: {error}")),
    }
    if !allow_selection || !invocation.is_interactive() {
        return Err("run `bs init <local-trunk>` first".to_owned());
    }
    if dry_run {
        let trunk = select_branch(invocation)?;
        if state.with_file_name(LOCK_FILE).exists() {
            return Err("another butter metadata update is in progress (lock exists)".into());
        }
        println!(
            "Would initialize tracked stacks with local trunk `{}`.",
            trunk.name
        );
        return Ok(initial_state(&trunk).into_bytes());
    }
    initialize(None, invocation)?;
    fs::read(state)
        .map_err(|error| format!("could not read initialized tracked stacks metadata: {error}"))
}

fn initial_state(trunk: &Branch) -> String {
    format!("{}refs/heads/{}\n", crate::store::STATE_HEADER, trunk.name)
}

pub(super) fn initialize(
    explicit_trunk: Option<&String>,
    invocation: &mut crate::Invocation,
) -> Result<(), String> {
    if git(&["rev-parse", "--is-inside-work-tree"])?.trim() != "true" {
        return Err("not inside a Git working tree; run `bs init` from a checkout".to_owned());
    }
    let common_dir = git(&["rev-parse", "--path-format=absolute", "--git-common-dir"])?;
    let common_dir = PathBuf::from(strip_line_ending(&common_dir));

    let trunk = match explicit_trunk {
        Some(name) => validate_branch(name)?,
        None if invocation.is_interactive() => select_branch(invocation)?,
        None => {
            return Err(
                "usage: bs init <local-trunk> (interactive selection requires a terminal)"
                    .to_owned(),
            );
        }
    };
    let state = common_dir.join(STATE_FILE);
    write_state(&common_dir, &state, &trunk)?;
    invocation.completed(format_args!(
        "Initialized tracked stacks with local trunk `{}`.",
        trunk.name
    ));
    Ok(())
}

fn git(args: &[&str]) -> Result<String, String> {
    crate::git::run_git(args)
        .map_err(|_| "not inside a Git working tree; run `bs init` from a checkout".to_owned())
}

fn strip_line_ending(value: &str) -> &str {
    let value = value.strip_suffix('\n').unwrap_or(value);
    value.strip_suffix('\r').unwrap_or(value)
}

fn validate_branch(name: &str) -> Result<Branch, String> {
    if name.is_empty()
        || name.starts_with('-')
        || name.starts_with("refs/")
        || name.contains("..")
        || name.contains('^')
        || name.contains('~')
        || name.contains(':')
        || name.contains("@{")
    {
        return Err(format!("`{name}` is not a valid local branch name"));
    }
    let reference = format!("refs/heads/{name}");
    let verified = git(&["check-ref-format", &reference]);
    if verified.is_err() {
        return Err(format!("`{name}` is not a valid local branch name"));
    }
    let oid = resolve_branch_oid(name)?;
    if git(&["cat-file", "-e", &format!("{oid}^{{commit}}")]).is_err() {
        return Err(format!("local branch `{name}` does not name a commit"));
    }
    Ok(Branch {
        name: name.to_owned(),
        oid,
    })
}

fn resolve_branch_oid(name: &str) -> Result<String, String> {
    let reference = format!("refs/heads/{name}");
    let oid = git(&["show-ref", "--verify", "--hash", &reference])
        .map_err(|_| format!("local branch `{name}` does not exist or does not name a commit"))?;
    Ok(oid.trim().to_owned())
}

fn select_branch(invocation: &crate::Invocation) -> Result<Branch, String> {
    let output = git(&["for-each-ref", "--format=%(refname:strip=2)", "refs/heads"])?;
    let mut branches: Vec<_> = output.lines().filter(|branch| !branch.is_empty()).collect();
    branches.sort_unstable();
    if branches.is_empty() {
        return Err("no local branches are available to select".to_owned());
    }
    let branches: Vec<String> = branches.into_iter().map(str::to_owned).collect();
    let branch = invocation
        .select("Select local trunk", branches)
        .prompt()
        .map_err(|error| error.to_string())?;
    validate_branch(&branch)
}

fn write_state(
    common_dir: &std::path::Path,
    state: &std::path::Path,
    trunk: &Branch,
) -> Result<(), String> {
    let prefix = initial_state(trunk);
    let existing = match fs::read(state) {
        Ok(existing) if existing.starts_with(prefix.as_bytes()) => Some(existing),
        Ok(existing) if existing.starts_with(crate::store::STATE_HEADER.as_bytes()) => {
            return Err(format!(
                "tracked stacks already initialized for {}; refusing replacement",
                String::from_utf8_lossy(&existing)
                    .lines()
                    .nth(1)
                    .unwrap_or("malformed metadata")
            ));
        }
        Ok(_) => return Err("malformed tracked stacks metadata; refusing replacement".to_owned()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(format!("could not read tracked stacks metadata: {error}")),
    };
    let desired = existing.as_deref().unwrap_or(prefix.as_bytes()).to_vec();
    crate::store::transact(
        common_dir,
        state,
        LOCK_FILE,
        existing.as_deref(),
        &desired,
        || {
            if resolve_branch_oid(&trunk.name)? != trunk.oid {
                return Err(
                    "selected trunk ref is stale; it changed during initialization".to_owned(),
                );
            }
            if git(&["cat-file", "-e", &format!("{}^{{commit}}", trunk.oid)]).is_err() {
                return Err("selected trunk no longer names a commit".to_owned());
            }
            Ok(())
        },
    )?;
    Ok(())
}
