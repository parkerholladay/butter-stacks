use crate::{CliResult, Diagnostic, failure, warning};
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
) -> CliResult<Vec<u8>> {
    match fs::read(state) {
        Ok(bytes) => return Ok(bytes),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(format!("could not read tracked stacks metadata: {error}").into()),
    }
    if !allow_selection || !invocation.is_interactive() {
        return Err(warning("run")
            .text(" ")
            .command("bs init <local-trunk>")
            .text(" first"));
    }
    if dry_run {
        let trunk = select_branch(invocation)?;
        if state.with_file_name(LOCK_FILE).exists() {
            return Err(crate::store::locked());
        }
        println!(
            "{} tracked stacks with local trunk `{}`.",
            invocation.stdout().bold("Would initialize"),
            trunk.name
        );
        return Ok(initial_state(&trunk).into_bytes());
    }
    initialize(None, invocation)?;
    fs::read(state).map_err(|error| {
        failure("could not read initialized tracked stacks metadata").detail(error)
    })
}

fn initial_state(trunk: &Branch) -> String {
    format!("{}refs/heads/{}\n", crate::store::STATE_HEADER, trunk.name)
}

pub(super) fn initialize(
    explicit_trunk: Option<&String>,
    invocation: &mut crate::Invocation,
) -> CliResult<()> {
    if git(&["rev-parse", "--is-inside-work-tree"])?.trim() != "true" {
        return Err(Diagnostic::outside_checkout("bs init"));
    }
    let common_dir = git(&["rev-parse", "--path-format=absolute", "--git-common-dir"])?;
    let common_dir = PathBuf::from(strip_line_ending(&common_dir));

    let trunk = match explicit_trunk {
        Some(name) => validate_branch(name)?,
        None if invocation.is_interactive() => select_branch(invocation)?,
        None => return Err(Diagnostic::noninteractive_usage("bs init <local-trunk>")),
    };
    let state = common_dir.join(STATE_FILE);
    write_state(&common_dir, &state, &trunk, invocation.stderr())?;
    invocation.completed(format_args!(
        "Initialized tracked stacks with local trunk `{}`.",
        trunk.name
    ));
    Ok(())
}

fn git(args: &[&str]) -> CliResult<String> {
    crate::git::run_git(args).map_err(|_| Diagnostic::outside_checkout("bs init"))
}

fn strip_line_ending(value: &str) -> &str {
    let value = value.strip_suffix('\n').unwrap_or(value);
    value.strip_suffix('\r').unwrap_or(value)
}

fn validate_branch(name: &str) -> CliResult<Branch> {
    if name.is_empty()
        || name.starts_with('-')
        || name.starts_with("refs/")
        || name.contains("..")
        || name.contains('^')
        || name.contains('~')
        || name.contains(':')
        || name.contains("@{")
    {
        return Err(crate::git::invalid_branch(name));
    }
    let reference = format!("refs/heads/{name}");
    let verified = git(&["check-ref-format", &reference]);
    if verified.is_err() {
        return Err(crate::git::invalid_branch(name));
    }
    let oid = resolve_branch_oid(name)?;
    if git(&["cat-file", "-e", &format!("{oid}^{{commit}}")]).is_err() {
        return Err(warning(format!(
            "local branch `{name}` does not name a commit"
        )));
    }
    Ok(Branch {
        name: name.to_owned(),
        oid,
    })
}

fn resolve_branch_oid(name: &str) -> CliResult<String> {
    let reference = format!("refs/heads/{name}");
    let oid = git(&["show-ref", "--verify", "--hash", &reference]).map_err(|_| {
        warning(format!(
            "local branch `{name}` does not exist or does not name a commit"
        ))
    })?;
    Ok(oid.trim().to_owned())
}

fn select_branch(invocation: &crate::Invocation) -> CliResult<Branch> {
    let output = git(&["for-each-ref", "--format=%(refname:strip=2)", "refs/heads"])?;
    let mut branches: Vec<_> = output.lines().filter(|branch| !branch.is_empty()).collect();
    branches.sort_unstable();
    if branches.is_empty() {
        return Err(warning("no local branches are available to select"));
    }
    let branches: Vec<String> = branches.into_iter().map(str::to_owned).collect();
    let result = invocation.select("Select local trunk", branches).prompt();
    let branch = crate::terminal::handle_prompt(result, "Initialization", |error| {
        failure("could not select a trunk").detail(error)
    })?;
    validate_branch(&branch)
}

fn write_state(
    common_dir: &std::path::Path,
    state: &std::path::Path,
    trunk: &Branch,
    color: crate::terminal::Color,
) -> CliResult<()> {
    let prefix = initial_state(trunk);
    let existing = match fs::read(state) {
        Ok(existing) if existing.starts_with(prefix.as_bytes()) => Some(existing),
        Ok(existing) if existing.starts_with(crate::store::STATE_HEADER.as_bytes()) => {
            return Err(warning(format!(
                "tracked stacks already initialized for {}; refusing replacement",
                String::from_utf8_lossy(&existing)
                    .lines()
                    .nth(1)
                    .unwrap_or("malformed metadata")
            )));
        }
        Ok(_) => return Err("malformed tracked stacks metadata; refusing replacement".into()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(format!("could not read tracked stacks metadata: {error}").into()),
    };
    let desired = existing.as_deref().unwrap_or(prefix.as_bytes()).to_vec();
    crate::store::transact(
        common_dir,
        state,
        LOCK_FILE,
        existing.as_deref(),
        &desired,
        color,
        || {
            if resolve_branch_oid(&trunk.name)? != trunk.oid {
                return Err("selected trunk ref is stale; it changed during initialization".into());
            }
            if git(&["cat-file", "-e", &format!("{}^{{commit}}", trunk.oid)]).is_err() {
                return Err("selected trunk no longer names a commit".into());
            }
            Ok(())
        },
    )?;
    Ok(())
}
