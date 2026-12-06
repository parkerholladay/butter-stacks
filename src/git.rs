use std::process::{Command, ExitStatus, Output};

type GitResult<T> = Result<T, String>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct BranchTip {
    pub(super) reference: String,
    pub(super) oid: String,
}

const INHERITED_SELECTORS: [&str; 16] = [
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_COMMON_DIR",
    "GIT_INDEX_FILE",
    "GIT_IMPLICIT_WORK_TREE",
    "GIT_PREFIX",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_QUARANTINE_PATH",
    "GIT_NAMESPACE",
    "GIT_GRAFT_FILE",
    "GIT_SHALLOW_FILE",
    "GIT_REPLACE_REF_BASE",
    "GIT_CONFIG",
    "GIT_CONFIG_PARAMETERS",
    "GIT_CONFIG_COUNT",
];

pub(super) fn run_git(args: &[&str]) -> Result<String, String> {
    let output = run_git_output(args)?;
    if !output.status.success() {
        return Err(format!(
            "Git command failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    String::from_utf8(output.stdout).map_err(|error| format!("Git returned invalid text: {error}"))
}

pub(super) fn run_git_output(args: &[&str]) -> Result<GitOutput, String> {
    let mut command = Command::new("git");
    command.args(args);
    for selector in INHERITED_SELECTORS {
        command.env_remove(selector);
    }
    command
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_ALLOW_PROTOCOL", "")
        .env("GIT_TERMINAL_PROMPT", "0");
    let output = command
        .output()
        .map_err(|error| format!("could not run Git: {error}"))?;
    Ok(GitOutput::from(output))
}

pub(super) fn is_ancestor(ancestor_oid: &str, descendant_oid: &str) -> GitResult<bool> {
    let output = run_git_output(&["merge-base", "--is-ancestor", ancestor_oid, descendant_oid])?;
    if output.status.success() {
        return Ok(true);
    }
    if output.status.code() == Some(1) {
        return Ok(false);
    }
    Err(format!(
        "could not check local commit ancestry: {}",
        String::from_utf8_lossy(&output.stderr).trim()
    ))
}

pub(super) fn resolve_branch(name: &str) -> GitResult<BranchTip> {
    resolve_reference(&format!("refs/heads/{name}"))
}

pub(super) fn resolve_reference(reference: &str) -> GitResult<BranchTip> {
    validate_reference_name(reference)?;
    let output = run_git_output(&["show-ref", "--verify", "--hash", reference])?;
    if !output.status.success() {
        if output.status.code() == Some(1) {
            return Err(format!("local branch `{reference}` does not exist"));
        }
        return Err(format!(
            "could not resolve local branch `{reference}`: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    let oid = strip_line_ending(
        &String::from_utf8(output.stdout)
            .map_err(|error| format!("Git returned invalid local ref output: {error}"))?,
    )
    .to_owned();
    ensure_commit(&oid)?;
    Ok(BranchTip {
        reference: reference.to_owned(),
        oid,
    })
}

fn validate_reference_name(reference: &str) -> GitResult<()> {
    if !reference.starts_with("refs/heads/") || reference.len() == "refs/heads/".len() {
        return Err(format!("`{reference}` is not a valid local branch name"));
    }
    let output = run_git_output(&["check-ref-format", reference])?;
    if !output.status.success() {
        if output.status.code() == Some(1) {
            return Err(format!("`{reference}` is not a valid local branch name"));
        }
        return Err(format!(
            "could not validate local branch `{reference}`: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(())
}

pub(super) fn ensure_commit(oid: &str) -> GitResult<()> {
    let object_type = run_git(&["cat-file", "-t", oid])?;
    if object_type.trim_end_matches(['\r', '\n']) != "commit" {
        return Err(format!("object `{oid}` is not a commit"));
    }
    Ok(())
}

fn strip_line_ending(value: &str) -> &str {
    let value = value.strip_suffix('\n').unwrap_or(value);
    value.strip_suffix('\r').unwrap_or(value)
}

pub(super) struct GitOutput {
    pub(super) stdout: Vec<u8>,
    pub(super) stderr: Vec<u8>,
    pub(super) status: ExitStatus,
}

impl From<Output> for GitOutput {
    fn from(output: Output) -> Self {
        Self {
            stdout: output.stdout,
            stderr: output.stderr,
            status: output.status,
        }
    }
}
