use inquire::Select;
use std::{
    fs,
    io::{self, IsTerminal, Write},
    path::PathBuf,
    process::Command,
};

const STATE_FILE: &str = "butter-stacks";
const LOCK_FILE: &str = "butter-stacks.lock";
const STATE_HEADER: &str = "butter-stacks-v0\n";

struct Branch {
    name: String,
    oid: String,
}

pub(super) fn initialize(explicit_trunk: Option<&String>) -> Result<(), String> {
    if git(&["rev-parse", "--is-inside-work-tree"])?.trim() != "true" {
        return Err("not inside a Git working tree; run `butter init` from a checkout".to_owned());
    }
    let common_dir = git(&["rev-parse", "--path-format=absolute", "--git-common-dir"])?;
    let common_dir = PathBuf::from(strip_line_ending(&common_dir));

    let trunk = match explicit_trunk {
        Some(name) => validate_branch(name)?,
        None if io::stdin().is_terminal() => select_branch()?,
        None => {
            return Err(
                "usage: butter init <local-trunk> (interactive selection requires a terminal)"
                    .to_owned(),
            );
        }
    };
    let state = common_dir.join(STATE_FILE);
    let lock = common_dir.join(LOCK_FILE);
    fs::create_dir(&lock).map_err(|error| {
        if error.kind() == io::ErrorKind::AlreadyExists {
            "another butter init is in progress (lock exists)".to_owned()
        } else {
            format!("could not create init lock: {error}")
        }
    })?;

    let result = write_state(&common_dir, &state, &trunk);
    let cleanup = fs::remove_dir(&lock);
    result?;
    cleanup.map_err(|error| format!("could not remove init lock: {error}"))?;
    println!(
        "Initialized tracked stacks with local trunk `{}`.",
        trunk.name
    );
    Ok(())
}

fn git(args: &[&str]) -> Result<String, String> {
    let output = Command::new("git")
        .args(args)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .output()
        .map_err(|error| format!("could not run Git: {error}"))?;
    if !output.status.success() {
        return Err("not inside a Git working tree; run `butter init` from a checkout".to_owned());
    }
    String::from_utf8(output.stdout).map_err(|error| format!("Git returned invalid text: {error}"))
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

fn select_branch() -> Result<Branch, String> {
    let output = git(&["for-each-ref", "--format=%(refname:strip=2)", "refs/heads"])?;
    let mut branches: Vec<_> = output.lines().filter(|branch| !branch.is_empty()).collect();
    branches.sort_unstable();
    if branches.is_empty() {
        return Err("no local branches are available to select".to_owned());
    }
    let branches: Vec<String> = branches.into_iter().map(str::to_owned).collect();
    let branch = Select::new("Select local trunk", branches)
        .prompt()
        .map_err(|error| error.to_string())?;
    validate_branch(&branch)
}

fn write_state(
    common_dir: &std::path::Path,
    state: &std::path::Path,
    trunk: &Branch,
) -> Result<(), String> {
    let desired = format!("{STATE_HEADER}refs/heads/{}\n", trunk.name);
    match fs::read_to_string(state) {
        Ok(existing) if existing == desired => {
            if resolve_branch_oid(&trunk.name)? != trunk.oid {
                return Err(
                    "selected trunk ref is stale; it changed during initialization".to_owned(),
                );
            }
            return Ok(());
        }
        Ok(existing) if existing.starts_with(STATE_HEADER) => {
            return Err(format!(
                "tracked stacks already initialized for {}; refusing replacement",
                existing.lines().nth(1).unwrap_or("malformed metadata")
            ));
        }
        Ok(_) => return Err("malformed tracked stacks metadata; refusing replacement".to_owned()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(format!("could not read tracked stacks metadata: {error}")),
    }
    if resolve_branch_oid(&trunk.name)? != trunk.oid {
        return Err("selected trunk ref is stale; it changed during initialization".to_owned());
    }
    if git(&["cat-file", "-e", &format!("{}^{{commit}}", trunk.oid)]).is_err() {
        return Err("selected trunk no longer names a commit".to_owned());
    }
    let temp = common_dir.join(format!(".butter-stacks-{}.tmp", std::process::id()));
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)
        .map_err(|error| format!("could not create temporary metadata: {error}"))?;
    let result = (|| {
        file.write_all(desired.as_bytes())
            .map_err(|error| error.to_string())?;
        file.sync_all().map_err(|error| error.to_string())?;
        if resolve_branch_oid(&trunk.name)? != trunk.oid {
            return Err("selected trunk ref is stale; it changed during initialization".to_owned());
        }
        fs::rename(&temp, state).map_err(|error| error.to_string())
    })();
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result.map_err(|error| format!("could not write tracked stacks metadata: {error}"))
}
