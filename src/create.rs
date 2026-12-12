use std::{
    fs::{self, File, OpenOptions},
    io::{self, BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, Stdio},
};

#[cfg(not(any(unix, windows)))]
use std::ffi::OsString;

use crate::stack::{Edge, StackState};

const METADATA_LOCK: &str = "butter-stacks.lock";

#[derive(Default)]
pub(super) struct Options {
    branch: Option<String>,
    message: Option<String>,
    stage_all: bool,
    stage_update: bool,
    no_interactive: bool,
}

pub(super) enum PreparedCreate {
    Help,
    Run(Options),
}

struct IndexSnapshot {
    path: PathBuf,
    bytes: Option<Vec<u8>>,
    modified: Option<std::time::SystemTime>,
    #[cfg(unix)]
    mode: Option<u32>,
    #[cfg(windows)]
    permissions: Option<std::fs::Permissions>,
}

struct CreateContext<'a> {
    target_ref: &'a str,
    parent_ref: &'a str,
    parent_oid: &'a str,
    common_dir: &'a Path,
    metadata_path: &'a Path,
    original_metadata: &'a [u8],
}

struct RefTransaction {
    child: Option<Child>,
    input: Option<ChildStdin>,
    output: std::sync::mpsc::Receiver<io::Result<String>>,
    output_reader: Option<std::thread::JoinHandle<()>>,
    is_complete: bool,
}

impl Drop for RefTransaction {
    fn drop(&mut self) {
        if self.is_complete {
            return;
        }
        if let Some(mut input) = self.input.take() {
            let _ = input.write_all(b"abort\n");
        }
        self.input.take();
        if let Some(mut child) = self.child.take() {
            let _ = child.wait();
        }
        if let Some(reader) = self.output_reader.take() {
            let _ = reader.join();
        }
    }
}

pub(super) fn prepare(args: &[String]) -> Result<PreparedCreate, String> {
    if args == ["--help"] || args == ["-h"] {
        return Ok(PreparedCreate::Help);
    }
    let options = parse_args(args)?;
    if options.branch.is_none() {
        return Err(usage());
    }
    Ok(PreparedCreate::Run(options))
}

pub(super) fn create(options: Options) -> Result<(), String> {
    let branch = options.branch.as_deref().ok_or_else(usage)?;
    reject_existing_name(branch)?;
    if git(&["rev-parse", "--is-inside-work-tree"])?.trim() != "true" {
        return Err("not inside a Git working tree".to_owned());
    }
    let target_ref = format!("refs/heads/{branch}");
    let parent_ref = current_ref()?;
    let parent_symbolic =
        crate::git::run_git_output(&["symbolic-ref", "--quiet", "--no-recurse", &parent_ref])?;
    if parent_symbolic.status.success() {
        return Err("current branch is a symbolic ref; switch to a direct branch first".to_owned());
    }
    if parent_symbolic.status.code() != Some(1) {
        return Err("could not verify that the current branch is direct".to_owned());
    }
    let parent_oid = git(&["rev-parse", "--verify", "HEAD^{commit}"])?
        .trim()
        .to_owned();
    ensure_no_operation()?;

    let (common_dir, metadata_path) = crate::stack::get_state_paths()?;
    if common_dir.join(METADATA_LOCK).exists() {
        return Err("another butter metadata update is in progress (lock exists)".to_owned());
    }
    let original = match fs::read(&metadata_path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            if options.no_interactive || !crate::terminal::is_interactive() {
                return Err("run `bs init <local-trunk>` first".to_owned());
            }
            crate::init::initialize(None)?;
            fs::read(&metadata_path).map_err(|error| {
                format!("could not read initialized tracked stacks metadata: {error}")
            })?
        }
        Err(error) => return Err(format!("could not read tracked stacks metadata: {error}")),
    };
    let mut state = crate::stack::parse_state(&original)?;
    crate::stack::validate_state(&state)?;
    let parent_tip = crate::git::resolve_reference(&parent_ref)?;
    if parent_tip.oid != parent_oid {
        return Err("current branch changed while preparing create".to_owned());
    }
    validate_parent(&state, &parent_ref)?;
    if target_ref == parent_ref {
        return Err("new branch must differ from the current branch".to_owned());
    }
    let context = CreateContext {
        target_ref: &target_ref,
        parent_ref: &parent_ref,
        parent_oid: &parent_oid,
        common_dir: &common_dir,
        metadata_path: &metadata_path,
        original_metadata: &original,
    };

    let snapshot = snapshot_index()?;
    let interactive = !options.no_interactive && crate::terminal::is_interactive();
    let message = options.message.as_deref();
    let stage_selection = if options.stage_all {
        Some(StageSelection::All)
    } else if options.stage_update {
        Some(StageSelection::Update)
    } else if interactive && has_worktree_changes()? {
        let choices = vec![
            "Keep current staging",
            "Stage tracked changes",
            "Stage all changes",
        ];
        match inquire::Select::new("Choose changes to commit", choices).prompt() {
            Ok("Stage tracked changes") => Some(StageSelection::Update),
            Ok("Stage all changes") => Some(StageSelection::All),
            Ok(_) => None,
            Err(error) => return Err(error.to_string()),
        }
    } else {
        None
    };

    validate_operation_and_source(&parent_ref, &parent_oid)?;
    if let Some(selection) = stage_selection {
        if message.is_none() && !interactive {
            return preview_exact_result(&snapshot, selection, &mut state, &context);
        }
        validate_operation_and_source(&parent_ref, &parent_oid)?;
        run_add(selection, &parent_ref, &parent_oid)?;
    }
    let commit_oid = if index_has_changes(&snapshot.path, &parent_oid, false)? {
        if message.is_none() && !interactive {
            return Err("staged changes require -m <message> in non-interactive mode".to_owned());
        }
        commit_detached(&parent_ref, &parent_oid, message)
            .map_err(|error| format_create_failure(&context, "unavailable", error))?
    } else {
        parent_oid.clone()
    };
    validate_source(&parent_ref, &parent_oid)
        .and_then(|_| ensure_no_operation_files())
        .map_err(|error| format_create_failure(&context, &commit_oid, error))?;
    publish_and_record(&mut state, &commit_oid, &context)
}

#[derive(Clone, Copy)]
enum StageSelection {
    All,
    Update,
}

pub(super) fn usage() -> String {
    "usage: bs create <branch> [-m <message>] [-a|--all | -u|--update] [--no-interactive]"
        .to_owned()
}

fn parse_args(args: &[String]) -> Result<Options, String> {
    let mut options = Options::default();
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "-m" => {
                index += 1;
                let value = args
                    .get(index)
                    .ok_or_else(|| "missing value for -m".to_owned())?;
                if value.starts_with('-') {
                    return Err("missing value for -m".to_owned());
                }
                if options.message.replace(value.clone()).is_some() {
                    return Err("create accepts only one -m <message>".to_owned());
                }
            }
            "-a" | "--all" => {
                if options.stage_all || options.stage_update {
                    return Err(
                        "--all and --update are mutually exclusive and may appear only once"
                            .to_owned(),
                    );
                }
                options.stage_all = true;
            }
            "-u" | "--update" => {
                if options.stage_update || options.stage_all {
                    return Err(
                        "--all and --update are mutually exclusive and may appear only once"
                            .to_owned(),
                    );
                }
                options.stage_update = true;
            }
            "--no-interactive" => {
                if options.no_interactive {
                    return Err("duplicate --no-interactive".to_owned());
                }
                options.no_interactive = true;
            }
            value if value.starts_with('-') => {
                return Err(format!("unknown create option `{value}`"));
            }
            value => {
                if options.branch.replace(value.to_owned()).is_some() {
                    return Err("create accepts only one branch".to_owned());
                }
            }
        }
        index += 1;
    }
    Ok(options)
}

fn git(args: &[&str]) -> Result<String, String> {
    crate::git::run_git(args)
}

fn reject_existing_name(branch: &str) -> Result<(), String> {
    let reference = format!("refs/heads/{branch}");
    let result = crate::git::run_git_output(&["check-ref-format", &reference])?;
    if !result.status.success() || matches!(branch, "-" | "@" | "") {
        return Err(format!("`{branch}` is not a valid local branch name"));
    }
    let refs = git(&["for-each-ref", "--format=%(refname)", "refs/heads"])?;
    if refs.lines().any(|existing| {
        existing == reference
            || existing.starts_with(&format!("{reference}/"))
            || reference.starts_with(&format!("{existing}/"))
    }) {
        return Err(format!(
            "branch `{branch}` conflicts with an existing local ref"
        ));
    }
    let sym = crate::git::run_git_output(&["symbolic-ref", "--quiet", "--no-recurse", &reference])?;
    if sym.status.success() {
        return Err(format!("branch `{branch}` already exists"));
    }
    if sym.status.code() != Some(1) {
        return Err(format!("could not inspect branch `{branch}`"));
    }
    Ok(())
}

fn current_ref() -> Result<String, String> {
    let result = crate::git::run_git_output(&["symbolic-ref", "--quiet", "--no-recurse", "HEAD"])?;
    if !result.status.success() {
        if result.status.code() == Some(1) {
            return Err("detached HEAD; switch to a tracked branch before creating".to_owned());
        }
        return Err(format!(
            "could not verify current HEAD ref: {}",
            String::from_utf8_lossy(&result.stderr).trim()
        ));
    }
    let reference = String::from_utf8(result.stdout)
        .map_err(|error| format!("Git returned invalid HEAD ref: {error}"))?;
    let reference = reference.trim_end_matches(['\r', '\n']).to_owned();
    if !reference.starts_with("refs/heads/") {
        return Err("HEAD is not attached to a local branch".to_owned());
    }
    Ok(reference)
}

fn validate_parent(state: &StackState, parent: &str) -> Result<(), String> {
    if parent == state.trunk {
        return Ok(());
    }
    if !state.edges.iter().any(|edge| edge.child == parent) {
        return Err(
            "current branch is not tracked; create from the trunk or a tracked stack tip"
                .to_owned(),
        );
    }
    if state.edges.iter().any(|edge| edge.parent == parent) {
        return Err("current branch is not the tip of its tracked stack".to_owned());
    }
    Ok(())
}

fn ensure_no_operation() -> Result<(), String> {
    let git_dir = git_path(&["rev-parse", "--path-format=absolute", "--git-dir"])?;
    ensure_no_operation_at(&git_dir)?;
    let unmerged = crate::git::run_git_output(&["ls-files", "--unmerged"])?;
    if !unmerged.status.success() {
        return Err("could not inspect Git index".to_owned());
    }
    if !unmerged.stdout.is_empty() {
        return Err("cannot create with unmerged index entries".to_owned());
    }
    Ok(())
}

pub(super) fn ensure_no_operation_files() -> Result<(), String> {
    let git_dir = git_path(&["rev-parse", "--path-format=absolute", "--git-dir"])?;
    ensure_no_operation_at(&git_dir)
}

fn ensure_no_operation_at(git_dir: &Path) -> Result<(), String> {
    if git_dir.join("rebase-merge").exists() {
        return Err("a Git rebase operation is in progress; inspect `git status` first".to_owned());
    }
    ensure_no_other_operation(git_dir)
}

pub(super) fn ensure_no_other_operation(git_dir: &Path) -> Result<(), String> {
    for name in [
        "MERGE_HEAD",
        "CHERRY_PICK_HEAD",
        "REVERT_HEAD",
        "BISECT_LOG",
        "rebase-apply",
        "sequencer",
    ] {
        if git_dir.join(name).exists() {
            return Err("a Git operation is in progress; inspect `git status` first".to_owned());
        }
    }
    Ok(())
}

fn snapshot_index() -> Result<IndexSnapshot, String> {
    let git_dir = git_path(&["rev-parse", "--path-format=absolute", "--absolute-git-dir"])?;
    let path = git_dir.join("index");
    let reported_path = git_path(&["rev-parse", "--path-format=absolute", "--git-path", "index"])?;
    if reported_path != path {
        return Err("refusing a Git index path redirected through a link".to_owned());
    }
    let before = match fs::symlink_metadata(&path) {
        Ok(metadata) => {
            if metadata.file_type().is_symlink()
                || !metadata.is_file()
                || is_reparse_point(&metadata)
            {
                return Err("refusing a non-regular Git index".to_owned());
            }
            Some(metadata)
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(format!("could not inspect Git index: {error}")),
    };
    let bytes = match &before {
        Some(_) => {
            Some(fs::read(&path).map_err(|error| format!("could not read Git index: {error}"))?)
        }
        None => None,
    };
    let after = match fs::symlink_metadata(&path) {
        Ok(metadata) => Some(metadata),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(format!("could not restat Git index: {error}")),
    };
    if after.as_ref().is_some_and(|metadata| {
        metadata.file_type().is_symlink() || !metadata.is_file() || is_reparse_point(metadata)
    }) {
        return Err("Git index changed to a non-regular path while being inspected".to_owned());
    }
    if before.as_ref().map(|value| value.len()) != bytes.as_ref().map(|value| value.len() as u64)
        || after.as_ref().map(|value| value.len()) != bytes.as_ref().map(|value| value.len() as u64)
        || before.as_ref().map(|value| value.modified().ok())
            != after.as_ref().map(|value| value.modified().ok())
        || before.as_ref().map(permission_key) != after.as_ref().map(permission_key)
    {
        return Err("Git index changed while it was being inspected".to_owned());
    }
    Ok(IndexSnapshot {
        path,
        bytes,
        modified: after
            .as_ref()
            .map(|value| value.modified())
            .transpose()
            .map_err(|error| format!("could not read Git index timestamp: {error}"))?,
        #[cfg(unix)]
        mode: after.as_ref().map(|value| {
            use std::os::unix::fs::PermissionsExt;
            value.permissions().mode() & 0o777
        }),
        #[cfg(windows)]
        permissions: after.map(|value| value.permissions()),
    })
}

fn git_path(args: &[&str]) -> Result<PathBuf, String> {
    let output = crate::git::run_git_output(args)?;
    if !output.status.success() {
        return Err(format!(
            "could not resolve Git path: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    #[cfg(windows)]
    let bytes = if let Some(path) = output.stdout.strip_suffix(b"\r\n") {
        path
    } else {
        output.stdout.strip_suffix(b"\n").unwrap_or(&output.stdout)
    };
    #[cfg(not(windows))]
    let bytes = output.stdout.strip_suffix(b"\n").unwrap_or(&output.stdout);
    if bytes.is_empty() {
        return Err("Git returned an empty path".to_owned());
    }
    #[cfg(unix)]
    let path = {
        use std::os::unix::ffi::OsStringExt;
        PathBuf::from(std::ffi::OsString::from_vec(bytes.to_vec()))
    };
    #[cfg(windows)]
    let path = PathBuf::from(
        String::from_utf8(bytes.to_vec())
            .map_err(|error| format!("Git returned a non-UTF-8 path on Windows: {error}"))?,
    );
    #[cfg(not(any(unix, windows)))]
    let path = PathBuf::from(OsString::from(String::from_utf8(bytes.to_vec()).map_err(
        |error| format!("Git returned an unsupported path encoding: {error}"),
    )?));
    Ok(path)
}

#[cfg(unix)]
fn permission_key(metadata: &fs::Metadata) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    metadata.permissions().mode() & 0o777
}

#[cfg(windows)]
fn permission_key(metadata: &fs::Metadata) -> bool {
    metadata.permissions().readonly()
}

#[cfg(unix)]
fn apply_snapshot_permissions(file: &File, snapshot: &IndexSnapshot) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    if let Some(mode) = snapshot.mode {
        file.set_permissions(fs::Permissions::from_mode(mode))
            .map_err(|error| format!("could not preserve Git index permissions: {error}"))?;
    }
    Ok(())
}

#[cfg(windows)]
fn apply_snapshot_permissions(file: &File, snapshot: &IndexSnapshot) -> Result<(), String> {
    if let Some(permissions) = &snapshot.permissions {
        file.set_permissions(permissions.clone())
            .map_err(|error| format!("could not preserve Git index permissions: {error}"))?;
    }
    Ok(())
}

#[cfg(not(any(unix, windows)))]
fn apply_snapshot_permissions(_: &File, _: &IndexSnapshot) -> Result<(), String> {
    Ok(())
}

#[cfg(unix)]
fn same_permissions(left: &IndexSnapshot, right: &IndexSnapshot) -> bool {
    left.mode == right.mode
}

#[cfg(windows)]
fn same_permissions(left: &IndexSnapshot, right: &IndexSnapshot) -> bool {
    left.permissions.as_ref().map(|value| value.readonly())
        == right.permissions.as_ref().map(|value| value.readonly())
}

#[cfg(not(any(unix, windows)))]
fn same_permissions(_: &IndexSnapshot, _: &IndexSnapshot) -> bool {
    true
}

#[cfg(not(any(unix, windows)))]
fn permission_key(metadata: &fs::Metadata) -> bool {
    metadata.permissions().readonly()
}

#[cfg(windows)]
fn is_reparse_point(metadata: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    metadata.file_attributes() & 0x400 != 0
}

#[cfg(not(windows))]
fn is_reparse_point(_: &fs::Metadata) -> bool {
    false
}

fn index_has_changes(index: &Path, parent: &str, no_fsmonitor: bool) -> Result<bool, String> {
    let args = if no_fsmonitor {
        vec![
            "-c",
            "core.fsmonitor=false",
            "-c",
            "splitIndex.sharedIndexExpire=never",
            "diff-index",
            "--cached",
            "--quiet",
            "--no-ext-diff",
            "--no-textconv",
            "--ignore-submodules=none",
            "--ita-invisible-in-index",
            parent,
            "--",
        ]
    } else {
        vec![
            "diff-index",
            "--cached",
            "--quiet",
            "--no-ext-diff",
            "--no-textconv",
            "--ignore-submodules=none",
            "--ita-invisible-in-index",
            parent,
            "--",
        ]
    };
    let output = run_index_read(index, &args, no_fsmonitor, no_fsmonitor)
        .map_err(|error| format!("could not inspect staged index: {error}"))?;
    match output.status.code() {
        Some(0) => Ok(false),
        Some(1) => Ok(true),
        _ => Err(format!(
            "could not inspect staged changes: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )),
    }
}

fn index_has_unmerged(index: &Path) -> Result<bool, String> {
    let output = run_index_read(index, &["ls-files", "--unmerged"], true, true)
        .map_err(|error| format!("could not inspect preview index conflicts: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "could not inspect preview index conflicts: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(!output.stdout.is_empty())
}

fn run_index_read(
    index: &Path,
    args: &[&str],
    disable_fsmonitor: bool,
    is_alternate_index: bool,
) -> io::Result<std::process::Output> {
    let mut command = safe_git_command();
    if disable_fsmonitor {
        command.args(["-c", "core.fsmonitor=false"]);
    }
    if is_alternate_index {
        command.args(["-c", "splitIndex.sharedIndexExpire=never"]);
    }
    command
        .args(args)
        .env("GIT_INDEX_FILE", index)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .output()
}

fn has_worktree_changes() -> Result<bool, String> {
    let output = safe_git_command()
        .args([
            "status",
            "--porcelain=v1",
            "-z",
            "--untracked-files=normal",
            "--ignore-submodules=none",
        ])
        .env("GIT_OPTIONAL_LOCKS", "0")
        .output()
        .map_err(|error| format!("could not inspect worktree changes: {error}"))?;
    if !output.status.success() {
        return Err("could not inspect worktree changes".to_owned());
    }
    let records = output.stdout.split(|byte| *byte == 0).collect::<Vec<_>>();
    let mut index = 0;
    while index < records.len() {
        let record = records[index];
        index += 1;
        if record.is_empty() {
            continue;
        }
        if record.len() < 3 || record[2] != b' ' {
            return Err("Git returned malformed porcelain status".to_owned());
        }
        let staged_status = record[0];
        let worktree_status = record[1];
        if (staged_status == b'?' && worktree_status == b'?') || worktree_status != b' ' {
            return Ok(true);
        }
        if matches!(staged_status, b'R' | b'C') || matches!(worktree_status, b'R' | b'C') {
            index += 1;
        }
    }
    Ok(false)
}

fn run_add(selection: StageSelection, parent_ref: &str, parent_oid: &str) -> Result<(), String> {
    let root = git_path(&["rev-parse", "--show-toplevel"])?;
    let args = if matches!(selection, StageSelection::All) {
        &["add", "-A"][..]
    } else {
        &["add", "-u"][..]
    };
    validate_attached_source(parent_ref, parent_oid)?;
    let output = safe_git_command()
        .args(args)
        .current_dir(root)
        .output()
        .map_err(|error| format!("could not run Git add: {error}"))?;
    if output.status.success() {
        Ok(())
    } else {
        Err(format!(
            "Git add failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ))
    }
}

fn preview_exact_result(
    snapshot: &IndexSnapshot,
    selection: StageSelection,
    state: &mut StackState,
    context: &CreateContext<'_>,
) -> Result<(), String> {
    let index_dir = snapshot
        .path
        .parent()
        .ok_or_else(|| "Git index has no parent directory".to_owned())?;
    let temp_dir = create_temp_dir(index_dir)?;
    let candidate = temp_dir.join("index");
    let result = (|| {
        if let Some(bytes) = &snapshot.bytes {
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&candidate)
                .map_err(|error| format!("could not create alternate Git index: {error}"))?;
            file.write_all(bytes)
                .map_err(|error| format!("could not copy Git index: {error}"))?;
            if let Some(modified) = snapshot.modified {
                file.set_modified(modified)
                    .map_err(|error| format!("could not preserve Git index timestamp: {error}"))?;
                if file.metadata().and_then(|meta| meta.modified()).ok() != Some(modified) {
                    return Err("alternate index timestamp was not preserved".to_owned());
                }
            }
            apply_snapshot_permissions(&file, snapshot)?;
            file.sync_all()
                .map_err(|error| format!("could not sync alternate Git index: {error}"))?;
        }
        run_alternate_add(
            &candidate,
            selection,
            context.parent_ref,
            context.parent_oid,
        )?;
        let candidate_has_changes = index_has_changes(&candidate, context.parent_oid, true)?;
        if candidate_has_changes {
            return Err("staged changes require -m <message> in non-interactive mode".to_owned());
        }
        install_empty_preview(snapshot, &candidate, &temp_dir, context)?;
        create_child_without_commit(state, context)
    })();
    let cleanup = fs::remove_dir_all(&temp_dir);
    match (result, cleanup) {
        (Err(error), Err(cleanup)) => Err(format!(
            "{error}; could not clean preview directory: {cleanup}"
        )),
        (Err(error), _) => Err(error),
        (Ok(()), Err(error)) => Err(format!(
            "create succeeded but could not clean preview directory: {error}"
        )),
        (Ok(()), Ok(())) => Ok(()),
    }
}

fn create_temp_dir(parent: &Path) -> Result<PathBuf, String> {
    for attempt in 0..100 {
        let path = parent.join(format!(".butter-create-{}-{attempt}", std::process::id()));
        #[cfg(unix)]
        let mut builder = fs::DirBuilder::new();
        #[cfg(not(unix))]
        let builder = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        match builder.create(&path) {
            Ok(()) => return Ok(path),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => {
                return Err(format!(
                    "could not create private preview directory: {error}"
                ));
            }
        }
    }
    Err("could not allocate private preview directory".to_owned())
}

fn run_alternate_add(
    candidate: &Path,
    selection: StageSelection,
    parent_ref: &str,
    parent_oid: &str,
) -> Result<(), String> {
    let root = git_path(&["rev-parse", "--show-toplevel"])?;
    let args = if matches!(selection, StageSelection::All) {
        &["-c", "splitIndex.sharedIndexExpire=never", "add", "-A"][..]
    } else {
        &["-c", "splitIndex.sharedIndexExpire=never", "add", "-u"][..]
    };
    validate_attached_source(parent_ref, parent_oid)?;
    let output = safe_git_command()
        .args(args)
        .current_dir(root)
        .env("GIT_INDEX_FILE", candidate)
        .output()
        .map_err(|error| format!("could not run alternate-index staging: {error}"))?;
    if output.status.success() {
        Ok(())
    } else {
        Err(format!(
            "Git staging preview failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ))
    }
}

fn install_empty_preview(
    snapshot: &IndexSnapshot,
    candidate: &Path,
    temp_dir: &Path,
    context: &CreateContext<'_>,
) -> Result<(), String> {
    let lock_path = snapshot.path.with_file_name("index.lock");
    let mut lock_file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&lock_path)
        .map_err(|error| format!("could not acquire Git index lock: {error}"))?;
    let mut owns_lock = true;
    let install_result = (|| {
        let current = snapshot_index()?;
        if current.bytes != snapshot.bytes || current.modified != snapshot.modified {
            return Err("Git index changed during staging preview".to_owned());
        }
        if !same_permissions(&current, snapshot) {
            return Err("Git index permissions changed during staging preview".to_owned());
        }
        if current_ref()? != context.parent_ref
            || git(&["rev-parse", "HEAD^{commit}"])?.trim() != context.parent_oid
        {
            return Err("HEAD changed during staging preview".to_owned());
        }
        validate_source(context.parent_ref, context.parent_oid)?;
        ensure_no_operation_files()?;
        let candidate_metadata = match fs::symlink_metadata(candidate) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == io::ErrorKind::NotFound && snapshot.bytes.is_none() => {
                return Ok(());
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Err("alternate Git index disappeared during staging preview".to_owned());
            }
            Err(error) => {
                return Err(format!("could not inspect alternate Git index: {error}"));
            }
        };
        if candidate_metadata.file_type().is_symlink()
            || !candidate_metadata.is_file()
            || is_reparse_point(&candidate_metadata)
        {
            return Err("alternate Git index is not a regular file".to_owned());
        }
        if index_has_unmerged(candidate)? {
            return Err("alternate index acquired unmerged entries".to_owned());
        }
        if index_has_changes(candidate, context.parent_oid, true)? {
            return Err("staging preview changed before index installation".to_owned());
        }
        let candidate_bytes = fs::read(candidate)
            .map_err(|error| format!("could not read alternate Git index: {error}"))?;
        lock_file
            .write_all(&candidate_bytes)
            .map_err(|error| format!("could not write Git index lock: {error}"))?;
        let modified = candidate_metadata
            .modified()
            .map_err(|error| format!("could not read alternate index timestamp: {error}"))?;
        lock_file
            .set_modified(modified)
            .map_err(|error| format!("could not preserve Git index timestamp: {error}"))?;
        if lock_file.metadata().and_then(|meta| meta.modified()).ok() != Some(modified) {
            return Err("replacement index timestamp was not preserved".to_owned());
        }
        apply_snapshot_permissions(&lock_file, snapshot)?;
        lock_file
            .sync_all()
            .map_err(|error| format!("could not sync Git index lock: {error}"))?;
        drop(lock_file);
        if let Some(expected) = &snapshot.bytes
            && fs::read(&snapshot.path).ok().as_ref() != Some(expected)
        {
            return Err("Git index changed immediately before replacement".to_owned());
        }
        fs::rename(&lock_path, &snapshot.path)
            .map_err(|error| format!("could not atomically replace Git index: {error}"))?;
        owns_lock = false;
        let _ = temp_dir;
        Ok(())
    })();
    let cleanup = if owns_lock {
        fs::remove_file(&lock_path)
    } else {
        Ok(())
    };
    match (install_result, cleanup) {
        (Err(error), Err(cleanup)) => Err(format!(
            "{error}; could not remove owned Git index lock: {cleanup}"
        )),
        (Err(error), _) => Err(error),
        (Ok(()), Err(cleanup)) => Err(format!(
            "preview installed but could not remove owned Git index lock: {cleanup}"
        )),
        (Ok(()), Ok(())) => Ok(()),
    }
}

fn create_child_without_commit(
    state: &mut StackState,
    context: &CreateContext<'_>,
) -> Result<(), String> {
    if current_ref()? != context.parent_ref
        || git(&["rev-parse", "HEAD^{commit}"])?.trim() != context.parent_oid
    {
        return Err("HEAD changed during empty-child creation".to_owned());
    }
    ensure_no_operation_files()?;
    validate_source(context.parent_ref, context.parent_oid)?;
    publish_and_record(state, context.parent_oid, context)
}

fn commit_detached(
    parent_ref: &str,
    parent: &str,
    message: Option<&str>,
) -> Result<String, String> {
    validate_operation_and_source(parent_ref, parent)?;
    if current_ref()? != parent_ref || git(&["rev-parse", "HEAD^{commit}"])?.trim() != parent {
        return Err("source branch or HEAD changed before commit".to_owned());
    }
    let detach =
        crate::git::run_git_output(&["switch", "--detach", "--no-recurse-submodules", parent])?;
    let detached_oid = git(&["rev-parse", "HEAD^{commit}"])?.trim().to_owned();
    if !detach.status.success() || detached_oid != parent {
        if detached_oid == parent
            && head_is_detached_at(parent).unwrap_or(false)
            && ensure_no_operation().is_ok()
            && validate_source(parent_ref, parent).is_ok()
        {
            let reattach = crate::git::run_git_output(&[
                "switch",
                "--no-guess",
                "--no-recurse-submodules",
                "--no-overwrite-ignore",
                "--",
                parent_ref.trim_start_matches("refs/heads/"),
            ])?;
            if reattach.status.success() {
                return Err(format!(
                    "Git could not complete detach; non-forcing switch back to the source branch exited successfully: {}",
                    String::from_utf8_lossy(&detach.stderr).trim()
                ));
            }
        }
        return Err(format!(
            "Git could not complete detach at the original parent: {}",
            String::from_utf8_lossy(&detach.stderr).trim(),
        ));
    }
    validate_detached_parent(parent_ref, parent)?;
    let mut command = safe_git_command();
    command.arg("commit");
    if let Some(message) = message {
        command.args(["-m", message]).stdin(Stdio::null());
    } else {
        command.stdin(Stdio::inherit());
    }
    let status = command
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .status()
        .map_err(|error| {
            format!("could not run Git commit from detached HEAD at {parent}: {error}")
        })?;
    if status.success() {
        let actual = match git(&["rev-parse", "HEAD^{commit}"]) {
            Ok(actual) => actual.trim().to_owned(),
            Err(_) => {
                return Err("Git commit command succeeded, but the resulting HEAD could not be verified; leaving the observed state unchanged".to_owned());
            }
        };
        if actual != parent {
            let has_expected_parent = git(&["show", "-s", "--format=%P", &actual])
                .map(|parents| parents.trim() == parent)
                .unwrap_or(false);
            let is_detached_at_result = head_is_detached_at(&actual).unwrap_or(false);
            if has_expected_parent && is_detached_at_result {
                return Ok(actual);
            }
        }
        return Err("Git commit command succeeded, but the resulting HEAD could not be verified; leaving the observed state unchanged".to_owned());
    }
    let actual = git(&["rev-parse", "HEAD^{commit}"])?.trim().to_owned();
    if actual != parent {
        return Err(
            "Git commit failed; see observed HEAD below, leaving that state unchanged".to_owned(),
        );
    }
    if !head_is_detached_at(parent)? {
        return Err(
            "HEAD is no longer detached at the original parent after Git commit failure; leaving the observed state unchanged"
                .to_owned(),
        );
    }
    ensure_no_operation()?;
    validate_source(parent_ref, parent)?;
    let reattach = crate::git::run_git_output(&[
        "switch",
        "--no-guess",
        "--no-recurse-submodules",
        "--no-overwrite-ignore",
        "--",
        parent_ref.trim_start_matches("refs/heads/"),
    ])?;
    if reattach.status.success() {
        return Err(
            "Git commit failed; non-forcing switch back to the source branch exited successfully"
                .to_owned(),
        );
    }
    Err(format!(
        "Git commit failed; non-forcing switch back to the source branch failed: {}",
        String::from_utf8_lossy(&reattach.stderr).trim()
    ))
}

fn validate_source(parent_ref: &str, parent_oid: &str) -> Result<(), String> {
    let symbolic =
        crate::git::run_git_output(&["symbolic-ref", "--quiet", "--no-recurse", parent_ref])?;
    if symbolic.status.success() {
        return Err(format!("source ref `{parent_ref}` became symbolic"));
    }
    if symbolic.status.code() != Some(1) {
        return Err(format!(
            "could not verify source ref `{parent_ref}` is direct"
        ));
    }
    let tip = crate::git::resolve_reference(parent_ref)?;
    if tip.oid != parent_oid {
        return Err(
            "source branch moved during create; refusing to publish over the changed ref"
                .to_owned(),
        );
    }
    Ok(())
}

fn validate_operation_and_source(parent_ref: &str, parent_oid: &str) -> Result<(), String> {
    ensure_no_operation()?;
    validate_source(parent_ref, parent_oid)
}

fn validate_attached_source(parent_ref: &str, parent_oid: &str) -> Result<(), String> {
    validate_operation_and_source(parent_ref, parent_oid)?;
    if current_ref()? != parent_ref
        || git(&["rev-parse", "--verify", "HEAD^{commit}"])?.trim() != parent_oid
    {
        return Err("HEAD changed from the captured source branch before staging".to_owned());
    }
    Ok(())
}

fn head_is_detached_at(expected_oid: &str) -> Result<bool, String> {
    let symbolic =
        crate::git::run_git_output(&["symbolic-ref", "--quiet", "--no-recurse", "HEAD"])?;
    if symbolic.status.success() {
        return Ok(false);
    }
    if symbolic.status.code() != Some(1) {
        return Err(format!(
            "could not determine whether HEAD is detached: {}",
            String::from_utf8_lossy(&symbolic.stderr).trim()
        ));
    }
    Ok(git(&["rev-parse", "--verify", "HEAD^{commit}"])?.trim() == expected_oid)
}

fn validate_detached_parent(parent_ref: &str, parent_oid: &str) -> Result<(), String> {
    validate_operation_and_source(parent_ref, parent_oid)?;
    if !head_is_detached_at(parent_oid)? {
        return Err("HEAD is not detached at the expected parent; refusing to commit".to_owned());
    }
    Ok(())
}

fn safe_git_command() -> Command {
    let mut command = Command::new("git");
    for selector in [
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
    ] {
        command.env_remove(selector);
    }
    command
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_ALLOW_PROTOCOL", "")
        .env("GIT_TERMINAL_PROMPT", "0");
    command
}

fn publish_ref(
    reference: &str,
    oid: &str,
    parent_ref: &str,
    parent_oid: &str,
    has_detached_commit: bool,
) -> Result<(), String> {
    let mut child = safe_git_command()
        .args(["update-ref", "--stdin"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .map_err(|error| format!("could not start guarded ref publication: {error}"))?;
    let input = child
        .stdin
        .take()
        .ok_or_else(|| "Git ref transaction has no input pipe".to_owned())?;
    let output = child
        .stdout
        .take()
        .ok_or_else(|| "Git ref transaction has no output pipe".to_owned())?;
    let (sender, receiver) = std::sync::mpsc::channel();
    let output_reader = std::thread::spawn(move || {
        let mut output = BufReader::new(output);
        loop {
            let mut line = String::new();
            match output.read_line(&mut line) {
                Ok(0) => break,
                Ok(_) => {
                    if sender.send(Ok(line)).is_err() {
                        break;
                    }
                }
                Err(error) => {
                    let _ = sender.send(Err(error));
                    break;
                }
            }
        }
    });
    let mut transaction = RefTransaction {
        child: Some(child),
        input: Some(input),
        output: receiver,
        output_reader: Some(output_reader),
        is_complete: false,
    };
    transaction
        .input
        .as_mut()
        .expect("ref transaction input is available")
        .write_all(
            format!("start\noption no-deref\ncreate {reference} {oid}\nprepare\n").as_bytes(),
        )
        .map_err(|error| format!("could not prepare branch publication: {error}"))?;
    transaction
        .input
        .as_mut()
        .expect("ref transaction input is available")
        .flush()
        .map_err(|error| format!("could not flush branch publication: {error}"))?;
    read_ref_acknowledgment(&transaction.output, "start: ok", "start")?;
    read_ref_acknowledgment(&transaction.output, "prepare: ok", "prepare")?;
    let symbolic =
        crate::git::run_git_output(&["symbolic-ref", "--quiet", "--no-recurse", reference])?;
    if symbolic.status.success() || symbolic.status.code() != Some(1) {
        return Err(format!(
            "refusing symbolic or unverifiable branch ref `{reference}`"
        ));
    }
    validate_source(parent_ref, parent_oid)?;
    ensure_no_operation_files()?;
    let head_matches = if has_detached_commit {
        head_is_detached_at(oid)?
    } else {
        current_ref()? == parent_ref && git(&["rev-parse", "HEAD^{commit}"])?.trim() == parent_oid
    };
    if !head_matches {
        return Err("HEAD or source ref changed before branch publication".to_owned());
    }
    transaction
        .input
        .as_mut()
        .expect("ref transaction input is available")
        .write_all(b"commit\n")
        .map_err(|error| format!("could not publish branch ref: {error}"))?;
    drop(transaction.input.take());
    read_ref_acknowledgment(&transaction.output, "commit: ok", "commit")?;
    let child_status = transaction
        .child
        .as_mut()
        .expect("ref transaction child is available")
        .wait()
        .map_err(|error| format!("could not finish branch publication: {error}"))?;
    transaction.child.take();
    if let Some(reader) = transaction.output_reader.take() {
        reader
            .join()
            .map_err(|_| "could not drain ref transaction output".to_owned())?;
    }
    transaction.is_complete = true;
    if !child_status.success() {
        return Err(format!(
            "Git rejected guarded branch publication (exit status {})",
            child_status
        ));
    }
    if transaction.output.try_recv().is_ok() {
        return Err("Git returned unexpected output after ref transaction commit".to_owned());
    }
    Ok(())
}

fn read_ref_acknowledgment(
    output: &std::sync::mpsc::Receiver<io::Result<String>>,
    expected: &str,
    phase: &str,
) -> Result<(), String> {
    let line = output
        .recv()
        .map_err(|_| format!("Git omitted the {phase} acknowledgment"))?
        .map_err(|error| format!("could not read {phase} acknowledgment: {error}"))?;
    if line.trim_end_matches(['\r', '\n']) != expected {
        return Err(format!(
            "Git returned unexpected {phase} acknowledgment: {}",
            line.trim_end()
        ));
    }
    Ok(())
}

fn publish_and_record(
    state: &mut StackState,
    child_oid: &str,
    context: &CreateContext<'_>,
) -> Result<(), String> {
    let failure = |error| format_create_failure(context, child_oid, error);
    publish_ref(
        context.target_ref,
        child_oid,
        context.parent_ref,
        context.parent_oid,
        child_oid != context.parent_oid,
    )
    .map_err(failure)?;
    crate::nav::switch_to_branch(context.target_ref)
        .map_err(|error| failure(format!("checkout failed: {error}")))?;
    let current = current_ref();
    let child = crate::git::resolve_reference(context.target_ref);
    let parent = crate::git::resolve_reference(context.parent_ref);
    if current.as_deref() != Ok(context.target_ref)
        || child.as_ref().map(|reference| reference.oid.as_str()) != Ok(child_oid)
        || parent.as_ref().map(|reference| reference.oid.as_str()) != Ok(context.parent_oid)
    {
        return Err(failure(
            "checkout/ref verification failed; preserve current HEAD and refs".to_owned(),
        ));
    }
    state.edges.push(Edge {
        child: context.target_ref.to_owned(),
        parent: context.parent_ref.to_owned(),
        cutoff: context.parent_oid.to_owned(),
    });
    state
        .edges
        .sort_by(|left, right| left.child.cmp(&right.child));
    let desired = crate::stack::serialize_state(state);
    crate::store::transact(
        context.common_dir,
        context.metadata_path,
        METADATA_LOCK,
        Some(context.original_metadata),
        desired.as_bytes(),
        || {
            let existing = crate::stack::parse_state(context.original_metadata)?;
            crate::stack::validate_state(&existing)?;
            let proposed = crate::stack::parse_state(desired.as_bytes())?;
            crate::stack::validate_state(&proposed)?;
            let current = current_ref()?;
            if current != context.target_ref {
                return Err("HEAD moved before stack metadata save".to_owned());
            }
            validate_source(context.target_ref, child_oid)?;
            validate_source(context.parent_ref, context.parent_oid)?;
            let child = crate::git::resolve_reference(context.target_ref)?;
            let parent = crate::git::resolve_reference(context.parent_ref)?;
            if child.oid != child_oid || parent.oid != context.parent_oid {
                return Err("branch refs changed before stack metadata save".to_owned());
            }
            Ok(())
        },
    )
    .map_err(|error| failure(format!("stack metadata was not saved: {error}")))?;
    println!(
        "Created {} from {}.",
        context.target_ref.trim_start_matches("refs/heads/"),
        context.parent_ref.trim_start_matches("refs/heads/")
    );
    Ok(())
}

fn format_create_failure(context: &CreateContext<'_>, child_oid: &str, error: String) -> String {
    let head_ref = crate::git::run_git_output(&["symbolic-ref", "--quiet", "--no-recurse", "HEAD"]);
    let head = match head_ref {
        Ok(output) if output.status.success() => {
            let reference = String::from_utf8_lossy(&output.stdout)
                .trim_end_matches(['\r', '\n'])
                .to_owned();
            match git(&["rev-parse", "--verify", "HEAD^{commit}"]) {
                Ok(oid) => format!("attached to {reference} at {}", oid.trim()),
                Err(_) => format!("attached to {reference}, commit unverifiable"),
            }
        }
        Ok(output) if output.status.code() == Some(1) => {
            match git(&["rev-parse", "--verify", "HEAD^{commit}"]) {
                Ok(oid) => format!("detached at {}", oid.trim()),
                Err(_) => "detached, commit unverifiable".to_owned(),
            }
        }
        _ => "unverifiable".to_owned(),
    };
    let child = crate::git::resolve_reference(context.target_ref)
        .map(|reference| reference.oid)
        .unwrap_or_else(|_| "unverifiable".to_owned());
    let parent = crate::git::resolve_reference(context.parent_ref)
        .map(|reference| reference.oid)
        .unwrap_or_else(|_| "unverifiable".to_owned());
    format!(
        "{error}; HEAD {head}; source {}={parent} (expected {}); child {}={child} (expected {child_oid}); metadata_saved=false",
        context.parent_ref, context.parent_oid, context.target_ref
    )
}
