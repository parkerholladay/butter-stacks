use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, ExitStatus, Output, Stdio},
};

use crate::{CliResult, Diagnostic, failure, warning};

type GitResult<T> = Result<T, String>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct BranchTip {
    pub(super) reference: String,
    pub(super) oid: String,
}

pub(super) fn delete_branch(removed: &BranchTip, survivor: &BranchTip) -> CliResult<()> {
    delete_branches(&[removed], &[survivor])
}

pub(super) fn delete_branches(removed: &[&BranchTip], survivors: &[&BranchTip]) -> CliResult<()> {
    let mut transaction = String::from("start\n");
    // A bare verify of the checked-out ref can log a spurious HEAD transition to zero.
    // A same-OID update locks and checks the survivor without breaking the reflog.
    for tip in survivors {
        transaction.push_str(&format!(
            "update {} {} {}\n",
            tip.reference, tip.oid, tip.oid
        ));
    }
    for tip in removed {
        transaction.push_str(&format!("delete {} {}\n", tip.reference, tip.oid));
    }
    transaction.push_str("prepare\ncommit\n");
    let mut child = git_command(None, &["update-ref", "--no-deref", "--stdin"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .map_err(|e| failure("cannot start branch deletion").detail(e))?;
    let written = child
        .stdin
        .take()
        .unwrap()
        .write_all(transaction.as_bytes());
    let status = child
        .wait()
        .map_err(|e| failure("cannot confirm branch deletion").detail(e))?;
    if !status.success() || written.is_err() {
        let names = removed
            .iter()
            .map(|tip| tip.reference.strip_prefix("refs/heads/").unwrap())
            .collect::<Vec<_>>()
            .join(", ");
        return Err(failure(format!("could not delete {names}")).inspect("git branch -vv"));
    }
    Ok(())
}

pub(super) struct RefTransition<'a> {
    branch: &'a str,
    old: &'a str,
    entries: u64,
}

impl<'a> RefTransition<'a> {
    pub(super) fn start(branch: &'a str, old: &'a str) -> CliResult<Self> {
        Ok(Self {
            branch,
            old,
            entries: count_reflog_entries(branch)?,
        })
    }

    pub(super) fn verify(self, new: &str) -> CliResult<()> {
        // Identical amends may add no entry. Repeated hook reversals can have
        // identical recent OIDs and timestamps, but still add two entries.
        let after = count_reflog_entries(self.branch)?;
        if after == self.entries && (after == 0 || new == self.old) {
            return Ok(());
        }
        if after == self.entries + 1 {
            let recent = run_git(&[
                "rev-list",
                "--walk-reflogs",
                "--max-count=2",
                self.branch,
                "--",
            ])?;
            let mut tips = recent.lines();
            if tips.next() == Some(new) && (self.entries == 0 || tips.next() == Some(self.old)) {
                return Ok(());
            }
        }
        Err(
            failure(format!("unexpected branch movement on {}", self.branch))
                .text(format!("; original tip {}, current tip {new}", self.old)),
        )
    }
}

fn count_reflog_entries(branch: &str) -> CliResult<u64> {
    run_git(&["rev-list", "--walk-reflogs", "--count", branch, "--"])?
        .trim()
        .parse()
        .map_err(|_| failure("cannot verify branch reflog"))
}

pub(super) const INHERITED_SELECTORS: [&str; 16] = [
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

pub(super) fn run_git(args: &[&str]) -> CliResult<String> {
    let output = run_git_output(args)?;
    if !output.status.success() {
        return Err(failure("Git command failed").stderr(&output.stderr));
    }
    decode_stdout(output.stdout)
}

pub(super) fn decode_stdout(bytes: Vec<u8>) -> CliResult<String> {
    String::from_utf8(bytes).map_err(|error| failure(format!("Git returned invalid text: {error}")))
}

pub(super) fn run_git_output(args: &[&str]) -> Result<GitOutput, String> {
    run_git_output_at(None, args)
}

pub(super) fn run_git_output_at(
    cwd: Option<&std::path::Path>,
    args: &[&str],
) -> Result<GitOutput, String> {
    git_command(cwd, args)
        .output()
        .map(GitOutput::from)
        .map_err(|error| format!("could not run Git: {error}"))
}

pub(super) fn git_command(cwd: Option<&std::path::Path>, args: &[&str]) -> Command {
    let mut command = sanitized_command(cwd, args);
    command.args(args);
    command
}

fn sanitized_command(cwd: Option<&Path>, args: &[&str]) -> Command {
    sanitized_command_for(Path::new("git"), cwd, args)
}

pub(super) fn sanitized_command_for(program: &Path, cwd: Option<&Path>, args: &[&str]) -> Command {
    let mut command = Command::new(program);
    if let Some(cwd) = cwd {
        command.current_dir(cwd);
    }
    for selector in INHERITED_SELECTORS {
        command.env_remove(selector);
    }
    if !matches!(args.first(), Some(&"fetch" | &"push")) {
        command.env("GIT_ALLOW_PROTOCOL", "");
    }
    if args.first() == Some(&"status") {
        command.env("GIT_OPTIONAL_LOCKS", "0");
    }
    command
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_TERMINAL_PROMPT", "0");
    command
}

pub(super) struct PreviewRepo {
    root: PathBuf,
    dir: PathBuf,
    warnings: crate::terminal::Color,
}

impl PreviewRepo {
    pub(super) fn new(warnings: crate::terminal::Color) -> CliResult<Self> {
        let root = PathBuf::from(strip_line_ending(&run_git(&[
            "rev-parse",
            "--show-toplevel",
        ])?));
        let common = run_git(&["rev-parse", "--path-format=absolute", "--git-common-dir"])?;
        let common = Path::new(strip_line_ending(&common));
        let format = run_git(&["rev-parse", "--show-object-format"])?;
        let parent = std::env::temp_dir()
            .canonicalize()
            .map_err(|e| e.to_string())?;
        if parent.starts_with(&root) || parent.starts_with(common) {
            return Err(warning(
                "set a temporary directory outside the repository for preview",
            ));
        }
        let repo = Self {
            root,
            warnings,
            dir: create_preview_dir(&parent)?,
        };
        let init = repo
            .command(&[
                "init",
                "--bare",
                "--quiet",
                "--template=",
                &format!("--object-format={}", format.trim()),
            ])
            .output()
            .map_err(|e| e.to_string())?;
        if !init.status.success() {
            return Err(failure("cannot initialize preview").stderr(&init.stderr));
        }
        let objects = common.join("objects");
        let objects = objects.to_str().ok_or("invalid object directory")?;
        if objects.contains(['\r', '\n']) {
            return Err("cannot preview with a newline in the object directory".into());
        }
        fs::write(
            repo.dir.join("objects/info/alternates"),
            format!("{objects}\n"),
        )
        .map_err(|e| format!("cannot read local objects during preview: {e}"))?;
        Ok(repo)
    }

    pub(super) fn dir(&self) -> &Path {
        &self.dir
    }

    pub(super) fn command(&self, args: &[&str]) -> Command {
        let mut command = sanitized_command(Some(&self.root), args);
        command
            .env("GIT_DIR", self.dir())
            .env("GIT_OPTIONAL_LOCKS", "0")
            .args(["-c", "core.hooksPath=/dev/null"])
            .args(args);
        command
    }
}

impl Drop for PreviewRepo {
    fn drop(&mut self) {
        remove_preview(&self.dir, &mut std::io::stderr(), self.warnings);
    }
}

fn remove_preview(dir: &Path, warnings: &mut impl Write, color: crate::terminal::Color) {
    if let Err(error) = fs::remove_dir_all(dir)
        && error.kind() != std::io::ErrorKind::NotFound
    {
        let _ = writeln!(
            warnings,
            "{}",
            warning("warning: cannot remove preview directory")
                .text(format!(" {}: {error}", dir.display()))
                .report(color)
        );
    }
}

#[cfg(test)]
mod cleanup_tests {
    use super::*;

    #[test]
    fn warns_only_for_failed_preview_cleanup() {
        let dir = create_preview_dir(&std::env::temp_dir()).unwrap();
        let file = dir.join("not-a-directory");
        fs::write(&file, "").unwrap();
        let reason = fs::remove_dir_all(&file).unwrap_err().to_string();
        let mut warnings = Vec::new();

        let mut colored = Vec::new();
        remove_preview(&file, &mut colored, crate::terminal::Color(true));
        for path in [&file, &dir, &dir] {
            remove_preview(path, &mut warnings, crate::terminal::Color(false));
        }

        assert!(!dir.exists());
        let warning = String::from_utf8(warnings).unwrap();
        assert_eq!(warning.lines().count(), 1);
        assert!(warning.contains(&file.display().to_string()));
        assert!(warning.contains(&reason));
        assert_eq!(
            String::from_utf8(colored).unwrap(),
            format!(
                "\x1b[33mbs:\x1b[0m \x1b[33mwarning: cannot remove preview directory\x1b[0m {}: {reason}\n",
                file.display()
            )
        );
    }
}

fn create_preview_dir(parent: &Path) -> GitResult<PathBuf> {
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    for attempt in 0..100 {
        let path = parent.join(format!("butter-preview-{}-{attempt}", std::process::id()));
        match builder.create(&path) {
            Ok(()) => return Ok(path),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("cannot create preview directory: {e}")),
        }
    }
    Err("cannot allocate preview directory".into())
}

pub(super) fn require_supported_version() -> CliResult<()> {
    check_supported_version(git_command(None, &["--version"]))
}

pub(super) fn check_supported_version(mut command: Command) -> CliResult<()> {
    let output = command.output().map_err(|error| {
        warning("Git 2.39 or newer is required").text(format!(
            "; could not run Git: {error}. Install Git 2.39+ and ensure it is on PATH"
        ))
    })?;
    if !output.status.success() {
        return Err(failure(format!(
            "could not determine Git version (exit {})",
            output.status
        ))
        .text(format!(
            ": {}; install Git 2.39+ and ensure it is on PATH",
            escape_output(&output.stderr)
        )));
    }
    let version = String::from_utf8_lossy(&output.stdout);
    match parse_git_version(&version) {
        Some(_) if supports_git_version(&version) => Ok(()),
        Some(_) => Err(warning("Git 2.39 or newer is required").text(format!(
            " (detected {}); upgrade Git or adjust PATH to select Git 2.39+",
            escape_output(output.stdout.trim_ascii())
        ))),
        None => Err(failure("could not determine Git version").text(format!(
            " from `{}`; install Git 2.39+ and ensure it is on PATH",
            escape_output(output.stdout.trim_ascii())
        ))),
    }
}

fn parse_git_version(value: &str) -> Option<(u32, u32)> {
    let version = value
        .strip_prefix("git version ")?
        .split_whitespace()
        .next()?;
    let mut components = version.splitn(3, '.');
    let major = components.next()?.parse().ok()?;
    let minor = components.next()?.parse().ok()?;
    let patch = components.next()?;
    let patch_digits = patch.bytes().take_while(u8::is_ascii_digit).count();
    if patch_digits == 0 {
        return None;
    }
    let suffix = &patch[patch_digits..];
    if !suffix.is_empty() && !suffix.starts_with(['.', '-']) {
        return None;
    }
    Some((major, minor))
}

fn escape_output(bytes: &[u8]) -> String {
    let mut escaped = String::new();
    for byte in bytes {
        if (0x20..=0x7e).contains(byte) && *byte != b'\\' && *byte != b'`' {
            escaped.push(*byte as char);
        } else if *byte == b'\\' {
            escaped.push_str("\\\\");
        } else {
            escaped.push_str(&format!("\\x{byte:02x}"));
        }
    }
    escaped
}

fn supports_git_version(value: &str) -> bool {
    parse_git_version(value).is_some_and(|version| version >= (2, 39))
}

pub(super) fn is_ancestor(ancestor_oid: &str, descendant_oid: &str) -> CliResult<bool> {
    let output = run_git_output(&["merge-base", "--is-ancestor", ancestor_oid, descendant_oid])?;
    if output.stderr.is_empty() && output.stdout.is_empty() {
        match output.status.code() {
            Some(0) => return Ok(true),
            Some(1) => return Ok(false),
            _ => {}
        }
    }
    Err(failure("could not check local commit ancestry").stderr(&output.stderr))
}

pub(super) fn has_cutoff_commit(oid: &str) -> CliResult<bool> {
    // Unlike cat-file -t, batch-check reports absence separately from command failure.
    let mut child = git_command(None, &["cat-file", "--batch-check=%(objecttype)"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("could not run Git: {error}"))?;
    let sent = writeln!(child.stdin.take().unwrap(), "{oid}");
    let output = child
        .wait_with_output()
        .map_err(|error| error.to_string())?;
    if sent.is_err() || !output.status.success() || !output.stderr.is_empty() {
        return Err(failure(format!("could not inspect cutoff `{oid}`")).stderr(&output.stderr));
    }
    match output.stdout.as_slice() {
        b"commit\n" => Ok(true),
        line if line == format!("{oid} missing\n").as_bytes() => Ok(false),
        _ => Err(format!("object `{oid}` is not a commit").into()),
    }
}

pub(super) fn resolve_branch(name: &str) -> CliResult<BranchTip> {
    resolve_reference(&format!("refs/heads/{name}"))
}

pub(super) fn resolve_track_input(name: &str) -> CliResult<BranchTip> {
    let reference = format!("refs/heads/{name}");
    validate_reference_name(&reference)?;
    read_tip(&reference, Lookup::ExplicitTrack)
}

pub(super) fn resolve_reference(reference: &str) -> CliResult<BranchTip> {
    validate_reference_name(reference)?;
    read_tip(reference, Lookup::Normal)
}

pub(super) fn lookup_local(
    common: &std::path::Path,
    reference: &str,
) -> CliResult<Option<BranchTip>> {
    validate_saved_reference(reference)?;
    // Git can resolve a filesystem symlink as a direct branch or report it absent.
    let has_loose_ref = match std::fs::symlink_metadata(common.join(reference)) {
        Ok(entry) if entry.is_symlink() => {
            return Err(warning(format!(
                "expected a direct branch, found symbolic link `{reference}`"
            )));
        }
        Ok(entry) => !entry.is_dir(),
        Err(e)
            if matches!(
                e.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
            ) =>
        {
            false
        }
        Err(e) => {
            return Err(failure(format!("cannot inspect local branch `{reference}`")).detail(e));
        }
    };
    // Quiet verification alone also misses dangling symrefs and broken loose refs.
    if crate::nav::is_symbolic_branch(reference)? {
        return Err(warning(format!(
            "expected a direct branch, found symbolic ref `{reference}`"
        )));
    }
    let output = run_git_output(&["show-ref", "--verify", "--quiet", reference])?;
    if !output.stdout.is_empty() || !output.stderr.is_empty() {
        return Err(format!("could not check local branch `{reference}`").into());
    }
    match output.status.code() {
        Some(0) => read_tip(reference, Lookup::Normal).map(Some),
        Some(1) if !has_loose_ref => Ok(None),
        _ => Err(format!("could not check local branch `{reference}`").into()),
    }
}

enum Lookup {
    Normal,
    ExplicitTrack,
}

fn read_tip(reference: &str, lookup: Lookup) -> CliResult<BranchTip> {
    let output = run_git_output(&["show-ref", "--verify", "--hash", reference])?;
    if !output.status.success() {
        if output.status.code() == Some(1) {
            return Err(warning(format!(
                "local branch `{reference}` does not exist"
            )));
        }
        // show-ref --hash exits 128 for both absent and broken refs.
        let is_missing = matches!(lookup, Lookup::ExplicitTrack)
            && output.status.code() == Some(128)
            && crate::stack::get_state_paths()
                .and_then(|(common, _)| lookup_local(&common, reference))
                .is_ok_and(|tip| tip.is_none());
        let reason = format!("could not resolve local branch `{reference}`");
        let diagnostic = if is_missing {
            warning(reason)
        } else {
            failure(reason)
        };
        return Err(diagnostic.stderr(&output.stderr));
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

pub(super) fn invalid_branch(name: &str) -> Diagnostic {
    warning(format!("`{name}` is not a valid local branch name"))
}

pub(super) fn validate_saved_reference(reference: &str) -> CliResult<()> {
    validate_reference_name(reference)
        .map_err(|_| failure("malformed tracked stacks metadata: invalid local branch name"))
}

fn validate_reference_name(reference: &str) -> CliResult<()> {
    if !reference.starts_with("refs/heads/") || reference.len() == "refs/heads/".len() {
        return Err(invalid_branch(reference));
    }
    let output = run_git_output(&["check-ref-format", reference])?;
    if !output.status.success() {
        if output.status.code() == Some(1) {
            return Err(invalid_branch(reference));
        }
        return Err(
            failure(format!("could not validate local branch `{reference}`"))
                .stderr(&output.stderr),
        );
    }
    Ok(())
}

pub(super) fn ensure_commit(oid: &str) -> CliResult<()> {
    let object_type = run_git(&["cat-file", "-t", oid])?;
    if object_type.trim_end_matches(['\r', '\n']) != "commit" {
        return Err(format!("object `{oid}` is not a commit").into());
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

#[cfg(test)]
mod version_tests {
    use super::{parse_git_version, supports_git_version};

    #[test]
    fn parses_git_versions_and_vendor_suffixes() {
        assert_eq!(parse_git_version("git version 2.38.9"), Some((2, 38)));
        assert_eq!(parse_git_version("git version 2.39.0"), Some((2, 39)));
        assert_eq!(
            parse_git_version("git version 2.39.0.windows.1"),
            Some((2, 39))
        );
        assert_eq!(
            parse_git_version("git version 2.56.1 Apple Git-123"),
            Some((2, 56))
        );
        assert_eq!(parse_git_version("git version 3.0.0"), Some((3, 0)));
        assert_eq!(parse_git_version("not a version"), None);
        assert_eq!(parse_git_version("git version 2.39garbage"), None);
    }

    #[test]
    fn supports_git_2_39_and_newer() {
        assert!(!supports_git_version("git version 2.38.9"));
        assert!(supports_git_version("git version 2.39.0"));
        assert!(supports_git_version("git version 3.0.0"));
    }
}
