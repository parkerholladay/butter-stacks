use std::{
    fs::{self, File, OpenOptions},
    io::{self, BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, Stdio},
};

#[cfg(not(any(unix, windows)))]
use std::ffi::OsString;

use crate::{
    CliResult, Diagnostic,
    education::CreateLesson,
    failure,
    stack::{Edge, StackState},
    warning,
};

const METADATA_LOCK: &str = "butter-stacks.lock";
const UNMERGED_INDEX: &[&str] = &[
    "--no-literal-pathspecs",
    "ls-files",
    "--unmerged",
    "-z",
    "--",
    ":/",
];
const MESSAGE_REQUIRED: &str = "staged changes require -m <message> in non-interactive mode";

#[derive(Default)]
pub(super) struct Options {
    pub(super) explanation: Option<&'static str>,
    branch: Option<String>,
    pub(super) message: Option<String>,
    pub(super) stage_all: bool,
    pub(super) stage_update: bool,
    pub(super) dry_run: bool,
    pub(super) no_verify: bool,
}

impl Options {
    pub(super) fn accepts_separator(&self) -> bool {
        self.branch.is_none() && self.message.is_none() && !self.stage_all && !self.stage_update
    }
}

#[derive(PartialEq)]
pub(super) struct IndexSnapshot {
    path: PathBuf,
    bytes: Option<Vec<u8>>,
    modified: Option<std::time::SystemTime>,
    #[cfg(unix)]
    mode: Option<u32>,
    #[cfg(windows)]
    permissions: Option<std::fs::Permissions>,
}

struct CreateContext<'a> {
    lesson: &'a mut CreateLesson,
    invocation: &'a crate::Invocation,
    target_ref: &'a str,
    parent_ref: &'a str,
    parent_oid: &'a str,
    common_dir: &'a Path,
    metadata_path: &'a Path,
    original_metadata: &'a [u8],
}

enum CreateAction<'a> {
    Commit(&'a Options),
    UseParentTip,
}

impl CreateContext<'_> {
    fn proposed_edge(&self) -> Edge {
        Edge {
            child: self.target_ref.to_owned(),
            parent: self.parent_ref.to_owned(),
            cutoff: self.parent_oid.to_owned(),
        }
    }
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

pub(super) fn prepare(args: &[String], invocation: &crate::Invocation) -> CliResult<Options> {
    let mut options = parse_args(args).map_err(warning)?;
    if options.branch.is_none() {
        if !invocation.is_interactive() {
            return Err(usage());
        }
        let result = invocation.text("New branch name:").prompt();
        options.branch = Some(crate::terminal::handle_prompt(result, "Create", |error| {
            failure("could not prompt for a branch name").detail(error)
        })?);
    }
    Ok(options)
}

pub(super) fn create(options: Options, invocation: &mut crate::Invocation) -> CliResult<()> {
    let depth = options
        .explanation
        .unwrap_or_else(|| crate::config::read_preference().unwrap_or("off"));
    let mut lesson = CreateLesson::new(depth, &options);
    let result = execute(options, invocation, &mut lesson);
    if depth != "off" && !result.as_ref().is_err_and(Diagnostic::is_cancelled) {
        invocation.lesson = Some(lesson);
    }
    result
}

fn execute(
    options: Options,
    invocation: &mut crate::Invocation,
    lesson: &mut CreateLesson,
) -> CliResult<()> {
    let branch = options.branch.as_deref().ok_or_else(usage)?;
    reject_existing_name(branch)?;
    if git(&["rev-parse", "--is-inside-work-tree"])?.trim() != "true" {
        return Err(warning("not inside a Git working tree"));
    }
    let target_ref = format!("refs/heads/{branch}");
    let parent_ref = current_ref()?;
    let parent_symbolic =
        crate::git::run_git_output(&["symbolic-ref", "--quiet", "--no-recurse", &parent_ref])?;
    if parent_symbolic.status.success() {
        return Err(
            warning("current branch is a symbolic ref").text("; switch to a direct branch first")
        );
    }
    if parent_symbolic.status.code() != Some(1) {
        return Err("could not verify that the current branch is direct".into());
    }
    let parent_oid = git(&["rev-parse", "--verify", "HEAD^{commit}"])?
        .trim()
        .to_owned();
    if options.dry_run {
        ensure_no_operation_files()?;
    } else {
        ensure_no_operation()?;
    }

    let (common_dir, metadata_path) = crate::stack::get_state_paths()?;
    if common_dir.join(METADATA_LOCK).exists() {
        return Err(crate::store::locked());
    }
    let original =
        crate::init::load_or_initialize(&metadata_path, true, options.dry_run, invocation)?;
    let mut state = crate::stack::parse_state(&original)?;
    crate::stack::validate_state(&state)?;
    let parent_tip = crate::git::resolve_reference(&parent_ref)?;
    if parent_tip.oid != parent_oid {
        return Err("current branch changed while preparing create".into());
    }
    validate_parent(&state, &parent_ref)?;
    if target_ref == parent_ref {
        return Err(warning("new branch must differ from the current branch"));
    }
    lesson.set_refs(&parent_ref, branch, &parent_oid);
    let mut context = CreateContext {
        lesson,
        invocation,
        target_ref: &target_ref,
        parent_ref: &parent_ref,
        parent_oid: &parent_oid,
        common_dir: &common_dir,
        metadata_path: &metadata_path,
        original_metadata: &original,
    };
    context.reject_symlink(&parent_ref)?;
    context.reject_symlink(&target_ref)?;

    let snapshot = snapshot_index()?;
    let interactive = invocation.is_interactive();
    let preview = if options.dry_run {
        let mut view =
            CheckoutPreview::new(&snapshot, &common_dir, &parent_oid, invocation.stderr())?;
        if interactive || options.stage_all || options.stage_update {
            view.guard_worktree()?;
        }
        Some(view)
    } else {
        None
    };
    let message = options.message.as_deref();
    let stage_selection = select_staging(
        options.stage_all,
        options.stage_update,
        preview.as_ref(),
        invocation,
    )?;
    context.lesson.staging = stage_selection;

    state.edges.push(context.proposed_edge());
    state
        .edges
        .sort_by(|left, right| left.child.cmp(&right.child));
    crate::stack::validate_graph(&state)?;
    if let Some(preview) = preview {
        return preview.report(stage_selection, &mut context, message.is_none());
    }
    validate_operation_and_source(&parent_ref, &parent_oid)?;
    if let Some(selection) = stage_selection {
        if message.is_none() && !interactive {
            return preview_exact_result(&snapshot, selection, &state, &mut context);
        }
        run_add(selection, &parent_ref, &parent_oid)?;
        context.lesson.staging_result = Some("live");
    }
    let action = if index_has_changes(&snapshot.path, &parent_oid, false)? {
        if message.is_none() && !interactive {
            return Err(warning(MESSAGE_REQUIRED));
        }
        CreateAction::Commit(&options)
    } else {
        CreateAction::UseParentTip
    };
    create_child(&state, &mut context, action)
}

#[derive(Clone, Copy)]
pub(super) enum StageSelection {
    All,
    Update,
}

pub(super) fn select_staging(
    all: bool,
    update: bool,
    preview: Option<&CheckoutPreview>,
    invocation: &crate::Invocation,
) -> CliResult<Option<StageSelection>> {
    if let Some(selection) = StageSelection::from_flags(all, update) {
        return Ok(Some(selection));
    }
    if !invocation.is_interactive() || !has_worktree_changes(preview)? {
        return Ok(None);
    }
    let choices = vec![
        "Keep current staging",
        "Stage tracked changes",
        "Stage all changes",
    ];
    let result = invocation
        .select("Choose changes to commit", choices)
        .prompt();
    let choice = crate::terminal::handle_prompt(result, "Staging", |error| {
        failure("could not select changes").detail(error)
    })?;
    Ok(match choice {
        "Stage tracked changes" => Some(StageSelection::Update),
        "Stage all changes" => Some(StageSelection::All),
        _ => None,
    })
}

impl StageSelection {
    pub(super) fn from_flags(all: bool, update: bool) -> Option<Self> {
        if all {
            Some(Self::All)
        } else if update {
            Some(Self::Update)
        } else {
            None
        }
    }

    fn add_args(self) -> [&'static str; 2] {
        match self {
            Self::All => ["add", "-A"],
            Self::Update => ["add", "-u"],
        }
    }
}

fn usage() -> Diagnostic {
    warning("usage:")
        .text(" ")
        .reference(
            "bs create [<branch>] [-m <message>] [-a|--all | -u|--update] [--no-verify] [--dry-run] [--explain[=deep] | --no-explain]",
        )
        .text("; provide a branch name in non-interactive mode; see ")
        .command("bs help --all")
        .text(" for global options")
}

pub(super) fn parse_args(args: &[String]) -> Result<Options, String> {
    let mut options = Options::default();
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let short = match arg.as_str() {
            "--explain" | "--explain=deep" | "--no-explain" => {
                if options.explanation.is_some() {
                    return Err(
                        "choose only one of --explain, --explain=deep or --no-explain".into(),
                    );
                }
                options.explanation = Some(match arg.as_str() {
                    "--explain" => "standard",
                    "--explain=deep" => "deep",
                    _ => "off",
                });
                continue;
            }
            "--all" => "a",
            "--update" => "u",
            "--" if options.accepts_separator() => {
                if let [branch] = args.as_slice()
                    && !branch.starts_with('-')
                {
                    options.branch = Some(branch.clone());
                    return Ok(options);
                }
                return Err("unknown create option `--`".to_owned());
            }
            "--no-verify" if !options.no_verify => {
                options.no_verify = true;
                continue;
            }
            "--dry-run" if !options.dry_run => {
                options.dry_run = true;
                continue;
            }
            value if !value.starts_with('-') => {
                if options.branch.replace(arg.clone()).is_some() {
                    return Err("create accepts only one branch".to_owned());
                }
                continue;
            }
            "-" => return Err("unknown create option `-`".to_owned()),
            value => &value[1..],
        };
        let mut flags = short.chars();
        while let Some(flag) = flags.next() {
            match flag {
                'a' | 'u' => {
                    if options.stage_all || options.stage_update {
                        return Err(
                            "--all and --update are mutually exclusive and may appear only once"
                                .to_owned(),
                        );
                    }
                    options.stage_all = flag == 'a';
                    options.stage_update = flag == 'u';
                }
                'm' if flags.as_str().is_empty() => {
                    let value = args
                        .next()
                        .filter(|value| !value.starts_with('-'))
                        .ok_or_else(|| "missing value for -m".to_owned())?;
                    if options.message.replace(value.clone()).is_some() {
                        return Err("create accepts only one -m <message>".to_owned());
                    }
                }
                _ => return Err(format!("unknown create option `{arg}`")),
            }
        }
    }
    Ok(options)
}

fn git(args: &[&str]) -> CliResult<String> {
    crate::git::run_git(args)
}

fn reject_existing_name(branch: &str) -> CliResult<()> {
    let reference = format!("refs/heads/{branch}");
    let result = crate::git::run_git_output(&["check-ref-format", &reference])?;
    if !result.status.success() || branch.starts_with('-') || matches!(branch, "@" | "") {
        return Err(crate::git::invalid_branch(branch));
    }
    let refs = git(&["for-each-ref", "--format=%(refname)", "refs/heads"])?;
    if refs.lines().any(|existing| {
        existing == reference
            || existing.starts_with(&format!("{reference}/"))
            || reference.starts_with(&format!("{existing}/"))
    }) {
        return Err(warning(format!(
            "branch `{branch}` conflicts with an existing local ref"
        )));
    }
    let sym = crate::git::run_git_output(&["symbolic-ref", "--quiet", "--no-recurse", &reference])?;
    if sym.status.success() {
        return Err(warning(format!("branch `{branch}` already exists")));
    }
    if sym.status.code() != Some(1) {
        return Err(format!("could not inspect branch `{branch}`").into());
    }
    Ok(())
}

fn current_ref() -> CliResult<String> {
    let result = crate::git::run_git_output(&["symbolic-ref", "--quiet", "--no-recurse", "HEAD"])?;
    if !result.status.success() {
        if result.status.code() == Some(1) {
            return Err(
                warning("detached HEAD").text("; switch to a tracked branch before creating")
            );
        }
        return Err(failure("could not verify current HEAD ref").stderr(&result.stderr));
    }
    let reference = String::from_utf8(result.stdout)
        .map_err(|error| format!("Git returned invalid HEAD ref: {error}"))?;
    let reference = reference.trim_end_matches(['\r', '\n']).to_owned();
    if !reference.starts_with("refs/heads/") {
        return Err(warning("HEAD is not attached to a local branch"));
    }
    Ok(reference)
}

fn validate_parent(state: &StackState, parent: &str) -> CliResult<()> {
    if parent != state.trunk && !state.edges.iter().any(|edge| edge.child == parent) {
        return Err(warning("current branch is not tracked")
            .text("; create from the trunk or a tracked branch"));
    }
    Ok(())
}

fn ensure_no_operation() -> CliResult<()> {
    let git_dir = git_path(&["rev-parse", "--path-format=absolute", "--git-dir"])?;
    ensure_no_operation_at(&git_dir)?;
    let unmerged = crate::git::run_git_output(UNMERGED_INDEX)?;
    if !unmerged.status.success() {
        return Err("could not inspect Git index".into());
    }
    if !unmerged.stdout.is_empty() {
        return Err(warning("cannot create with unmerged index entries"));
    }
    Ok(())
}

pub(super) fn ensure_no_operation_files() -> CliResult<()> {
    let git_dir = git_path(&["rev-parse", "--path-format=absolute", "--git-dir"])?;
    ensure_no_operation_at(&git_dir)
}

fn ensure_no_operation_at(git_dir: &Path) -> CliResult<()> {
    if git_dir.join("rebase-merge").exists() {
        return Err(warning("a Git rebase operation is in progress")
            .inspect("git status")
            .text(" first"));
    }
    ensure_no_other_operation(git_dir)
}

pub(super) fn ensure_no_other_operation(git_dir: &Path) -> CliResult<()> {
    for name in [
        "MERGE_HEAD",
        "CHERRY_PICK_HEAD",
        "REVERT_HEAD",
        "BISECT_LOG",
        "rebase-apply",
        "sequencer",
    ] {
        if git_dir.join(name).exists() {
            return Err(warning("a Git operation is in progress")
                .inspect("git status")
                .text(" first"));
        }
    }
    Ok(())
}

pub(super) fn snapshot_index() -> CliResult<IndexSnapshot> {
    let git_dir = git_path(&["rev-parse", "--path-format=absolute", "--absolute-git-dir"])?;
    let path = git_dir.join("index");
    let reported_path = git_path(&["rev-parse", "--path-format=absolute", "--git-path", "index"])?;
    if reported_path != path {
        return Err("refusing a Git index path redirected through a link".into());
    }
    let before = match fs::symlink_metadata(&path) {
        Ok(metadata) => {
            if metadata.file_type().is_symlink()
                || !metadata.is_file()
                || is_reparse_point(&metadata)
            {
                return Err("refusing a non-regular Git index".into());
            }
            Some(metadata)
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(failure("could not inspect Git index").detail(error)),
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
        Err(error) => return Err(failure("could not restat Git index").detail(error)),
    };
    if after.as_ref().is_some_and(|metadata| {
        metadata.file_type().is_symlink() || !metadata.is_file() || is_reparse_point(metadata)
    }) {
        return Err("Git index changed to a non-regular path while being inspected".into());
    }
    if before.as_ref().map(|value| value.len()) != bytes.as_ref().map(|value| value.len() as u64)
        || after.as_ref().map(|value| value.len()) != bytes.as_ref().map(|value| value.len() as u64)
        || before.as_ref().map(|value| value.modified().ok())
            != after.as_ref().map(|value| value.modified().ok())
        || before.as_ref().map(permission_key) != after.as_ref().map(permission_key)
    {
        return Err("Git index changed while it was being inspected".into());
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

fn git_path(args: &[&str]) -> CliResult<PathBuf> {
    let output = crate::git::run_git_output(args)?;
    if !output.status.success() {
        return Err(failure("could not resolve Git path").stderr(&output.stderr));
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
        return Err("Git returned an empty path".into());
    }
    Ok(path_from_bytes(bytes)?)
}

fn path_from_bytes(bytes: &[u8]) -> Result<PathBuf, String> {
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
pub(super) fn is_reparse_point(metadata: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    metadata.file_attributes() & 0x400 != 0
}

#[cfg(not(windows))]
pub(super) fn is_reparse_point(_: &fs::Metadata) -> bool {
    false
}

fn staged_diff<'a>(base: &'a str, format: &'static str) -> [&'a str; 9] {
    [
        "diff-index",
        "--cached",
        format,
        "--no-ext-diff",
        "--no-textconv",
        "--ignore-submodules=none",
        "--ita-invisible-in-index",
        base,
        "--",
    ]
}

pub(super) fn check_live_index() -> CliResult<PathBuf> {
    let index = snapshot_index()?.path;
    if index.with_extension("lock").exists() {
        return Err(warning("Git index lock exists").inspect("git status"));
    }
    if index_has_unmerged(&index)? {
        return Err(warning("unmerged index entries").inspect("git status"));
    }
    Ok(index)
}

pub(super) fn index_has_changes(index: &Path, parent: &str, no_fsmonitor: bool) -> CliResult<bool> {
    let args = staged_diff(parent, "--quiet");
    let output = run_index_read(index, &args, no_fsmonitor, no_fsmonitor)
        .map_err(|error| format!("could not inspect staged index: {error}"))?;
    match output.status.code() {
        Some(0) => Ok(false),
        Some(1) => Ok(true),
        _ => Err(failure("could not inspect staged changes").stderr(&output.stderr)),
    }
}

fn index_has_unmerged(index: &Path) -> CliResult<bool> {
    let output = run_index_read(index, UNMERGED_INDEX, true, true)
        .map_err(|error| format!("could not inspect preview index conflicts: {error}"))?;
    if !output.status.success() {
        return Err(failure("could not inspect preview index conflicts").stderr(&output.stderr));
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

fn has_worktree_changes(preview: Option<&CheckoutPreview>) -> Result<bool, String> {
    let mut command = preview.map_or_else(safe_git_command, CheckoutPreview::command);
    let output = command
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

pub(super) fn run_add(
    selection: StageSelection,
    parent_ref: &str,
    parent_oid: &str,
) -> CliResult<()> {
    let root = git_path(&["rev-parse", "--show-toplevel"])?;
    validate_attached_source(parent_ref, parent_oid)?;
    let output = safe_git_command()
        .args(selection.add_args())
        .current_dir(root)
        .output()
        .map_err(|error| {
            failure("could not run")
                .text(" ")
                .reference("Git add")
                .detail(error)
        })?;
    if output.status.success() {
        Ok(())
    } else {
        Err(Diagnostic::failed_command("Git add").stderr(&output.stderr))
    }
}

pub(super) struct CheckoutPreview {
    pub(super) repo: crate::git::PreviewRepo,
    settings: Vec<String>,
}

impl CheckoutPreview {
    pub(super) fn check_index(
        common: &Path,
        head: &str,
        warnings: crate::terminal::Color,
    ) -> CliResult<()> {
        Self::new(&snapshot_index()?, common, head, warnings).map(drop)
    }

    pub(super) fn scratch_dir(&self) -> &Path {
        self.repo.dir()
    }

    pub(super) fn current(warnings: crate::terminal::Color) -> CliResult<Self> {
        let (common, _) = crate::stack::get_state_paths()?;
        let head = git(&["rev-parse", "--verify", "HEAD^{commit}"])?;
        Self::for_tip(&common, head.trim(), warnings)
    }

    pub(super) fn for_tip(
        common: &Path,
        tip: &str,
        warnings: crate::terminal::Color,
    ) -> CliResult<Self> {
        let mut preview = Self::new(&snapshot_index()?, common, tip, warnings)?;
        preview.guard_worktree()?;
        Ok(preview)
    }

    fn new(
        snapshot: &IndexSnapshot,
        common_dir: &Path,
        head: &str,
        warnings: crate::terminal::Color,
    ) -> CliResult<Self> {
        let repo = crate::git::PreviewRepo::new(warnings)?;
        let dir = repo.dir();
        let index_dir = snapshot
            .path
            .parent()
            .ok_or("Git index has no parent directory")?;
        if index_dir.join("index.lock").exists() {
            return Err(warning("Git index lock exists").text("; cannot verify staging"));
        }
        copy_index(snapshot, &dir.join("index"))?;
        // Reading a live split index through Git can freshen its shared base.
        let prepare = || -> io::Result<()> {
            for entry in fs::read_dir(index_dir)? {
                let entry = entry?;
                if entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with("sharedindex.")
                    && entry.file_type()?.is_file()
                {
                    fs::copy(entry.path(), dir.join(entry.file_name()))?;
                }
            }
            fs::write(dir.join("HEAD"), format!("{head}\n"))?;
            fs::create_dir_all(dir.join("info"))?;
            for name in ["info/exclude", "info/attributes", "info/sparse-checkout"] {
                let source = if name == "info/sparse-checkout" {
                    index_dir
                } else {
                    common_dir
                }
                .join(name);
                if source.try_exists()? {
                    fs::copy(source, dir.join(name))?;
                }
            }
            Ok(())
        };
        prepare().map_err(|e| format!("cannot prepare checkout preview: {e}"))?;
        let preview = Self {
            repo,
            settings: Self::staging_settings()?,
        };
        if !preview.paths(UNMERGED_INDEX)?.is_empty() {
            return Err(warning("cannot preview with unmerged index entries"));
        }
        Ok(preview)
    }

    fn guard_worktree(&mut self) -> CliResult<()> {
        let root = git_path(&["rev-parse", "--show-toplevel"])?;
        let entries = self.paths(&["ls-files", "--stage", "-z"])?;
        Ok(self.guard_submodules(&root, &entries)?)
    }

    // Git add and status spawn Git inside populated submodules. Optional locks
    // prevent index refresh, but not clean filters or split-base freshening.
    fn guard_submodules(&mut self, root: &Path, entries: &[u8]) -> Result<(), String> {
        for entry in entries
            .split(|b| *b == 0)
            .filter(|e| e.starts_with(b"160000 "))
        {
            let start = entry
                .iter()
                .position(|b| *b == b'\t')
                .ok_or("invalid gitlink")?
                + 1;
            let path = root.join(path_from_bytes(&entry[start..])?);
            if !path.join(".git").try_exists().map_err(|e| e.to_string())? {
                continue;
            }
            let parent = root.canonicalize().map_err(|e| e.to_string())?;
            let child = path.canonicalize().map_err(|e| e.to_string())?;
            if child == parent || !child.starts_with(&parent) {
                return Err(format!(
                    "cannot safely inspect submodule {}",
                    path.display()
                ));
            }
            let read = |args: &[&str]| {
                let output = crate::git::git_command(
                    Some(&path),
                    &[
                        "-c",
                        "core.fsmonitor=false",
                        "-c",
                        "core.hooksPath=/dev/null",
                    ],
                )
                .env("GIT_OPTIONAL_LOCKS", "0")
                .args(args)
                .output()
                .map_err(|e| e.to_string())?;
                if !output.status.success() {
                    return Err(format!("cannot inspect submodule {}", path.display()));
                }
                Ok(output.stdout)
            };
            let git_dir = read(&["rev-parse", "--absolute-git-dir"])?;
            let git_dir = path_from_bytes(git_dir.strip_suffix(b"\n").unwrap_or(&git_dir))?;
            for file in fs::read_dir(git_dir).map_err(|e| e.to_string())? {
                if file
                    .map_err(|e| e.to_string())?
                    .file_name()
                    .to_string_lossy()
                    .starts_with("sharedindex.")
                {
                    return Err(format!(
                        "cannot safely preview submodule {} with a split index",
                        path.display()
                    ));
                }
            }
            let config = read(&["config", "--null", "--list", "--includes"])?;
            self.settings.extend(disable_filters(
                std::str::from_utf8(&config).map_err(|e| e.to_string())?,
            ));
            self.guard_submodules(&path, &read(&["ls-files", "--stage", "-z"])?)?;
        }
        Ok(())
    }

    fn staging_settings() -> CliResult<Vec<String>> {
        let mut settings = Vec::new();
        let config = git(&["config", "--null", "--list", "--includes"])?;
        for entry in config.split_terminator('\0') {
            let (key, value) = entry.split_once('\n').unwrap_or((entry, "true"));
            if (key.starts_with("core.") && key != "core.worktree")
                || key.starts_with("add.")
                || key.starts_with("index.")
                || key.starts_with("splitindex.")
                || (key.starts_with("filter.") && key.ends_with(".required"))
            {
                settings.push(format!("{key}={value}"));
            }
        }
        settings.extend(disable_filters(&config));
        Ok(settings)
    }

    fn command(&self) -> Command {
        let mut command = self.repo.command(&[]);
        command.env("GIT_WORK_TREE", ".");
        for setting in &self.settings {
            command.arg("-c").arg(setting);
        }
        command.args([
            "-c",
            "core.bare=false",
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "core.fsmonitor=false",
            "-c",
            "core.quotePath=true",
            "-c",
            "diff.renames=false",
        ]);
        command
    }

    pub(super) fn paths(&self, args: &[&str]) -> CliResult<Vec<u8>> {
        let output = self
            .command()
            .args(args)
            .output()
            .map_err(|e| e.to_string())?;
        if !output.status.success() {
            let error = String::from_utf8_lossy(&output.stderr);
            if error.contains("clean filter") {
                return Err(
                    "cannot verify checkout without running an external clean filter".into(),
                );
            }
            return Err(failure("cannot verify checkout preview").detail(error.trim()));
        }
        Ok(output.stdout)
    }

    fn run(&self, args: &[&str]) -> CliResult<String> {
        String::from_utf8(self.paths(args)?).map_err(|e| e.to_string().into())
    }

    pub(super) fn stage_changes(&self, selection: StageSelection) -> CliResult<String> {
        // Git freshens matching objects even in alternates. Keep only private
        // copies of indexed objects available while writing trees and blobs.
        let objects = self.repo.dir().join("objects");
        let pack = objects.join("pack/pack");
        self.run(&[
            "pack-objects",
            "--indexed-objects",
            "--window=0",
            "--compression=0",
            pack.to_str().ok_or("invalid preview pack path")?,
        ])?;
        let alternates = objects.join("info/alternates");
        let saved = objects.join("info/alternates.saved");
        fs::rename(&alternates, &saved).map_err(|e| e.to_string())?;
        let before = self.run(&["write-tree"])?;
        self.run(&selection.add_args())?;
        fs::rename(&saved, &alternates).map_err(|e| e.to_string())?;
        self.run(&staged_diff(before.trim(), "--name-only"))
    }

    fn report(
        &self,
        selection: Option<StageSelection>,
        context: &mut CreateContext<'_>,
        needs_message: bool,
    ) -> CliResult<()> {
        let color = context.invocation.stdout();
        ensure_no_operation_files()?;
        validate_source(context.parent_ref, context.parent_oid)?;
        if current_ref()? != context.parent_ref {
            return Err("HEAD changed during preview".into());
        }
        let changes = self.preview_staging(selection, context.parent_oid, color)?;
        let child = context.target_ref.trim_start_matches("refs/heads/");
        println!("{} {child}", color.bold("Would create and switch to"));
        if changes.is_empty() {
            context.lesson.outcome = "plan_branch";
            println!("No commit; would use the parent tip.");
        } else {
            context.lesson.outcome = "plan_commit";
            println!("{}:", color.bold("Would commit"));
            for file in changes.lines() {
                println!("  {file}");
            }
            if needs_message {
                println!("Execution requires -m <message> in non-interactive mode.");
            }
            println!("Commit hooks and the editor are not run in preview.");
        }
        println!(
            "{} {child} -> {} (cutoff {})",
            color.bold("Would track"),
            context.parent_ref.trim_start_matches("refs/heads/"),
            context.parent_oid
        );
        Ok(())
    }

    pub(super) fn preview_staging(
        &self,
        selection: Option<StageSelection>,
        tip: &str,
        color: crate::terminal::Color,
    ) -> CliResult<String> {
        let staged = selection.map(|mode| self.stage_changes(mode)).transpose()?;
        let changes = self.staged_files(tip)?;
        if let Some(staged) = staged {
            if staged.is_empty() {
                println!("No staging changes.");
            } else {
                println!("{}:", color.bold("Would stage"));
                for file in staged.lines() {
                    println!("  {file}");
                }
            }
        } else {
            println!("{} current staging.", color.bold("Would keep"));
        }
        Ok(changes)
    }

    pub(super) fn staged_files(&self, base: &str) -> CliResult<String> {
        self.run(&staged_diff(base, "--name-only"))
    }
}

fn disable_filters(config: &str) -> impl Iterator<Item = String> {
    config
        .split_terminator('\0')
        .filter_map(|entry| {
            let key = entry.split('\n').next()?;
            let (driver, action) = key.rsplit_once('.')?;
            (driver.starts_with("filter.") && matches!(action, "clean" | "process"))
                .then_some(driver)
        })
        .flat_map(|driver| {
            [
                format!("{driver}.clean="),
                format!("{driver}.process="),
                format!("{driver}.required=true"),
            ]
        })
}

fn copy_index(snapshot: &IndexSnapshot, candidate: &Path) -> Result<(), String> {
    if let Some(bytes) = &snapshot.bytes {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(candidate)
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
    Ok(())
}

fn preview_exact_result(
    snapshot: &IndexSnapshot,
    selection: StageSelection,
    state: &StackState,
    context: &mut CreateContext<'_>,
) -> CliResult<()> {
    let index_dir = snapshot
        .path
        .parent()
        .ok_or_else(|| "Git index has no parent directory".to_owned())?;
    let temp_dir = create_temp_dir(index_dir)?;
    let candidate = temp_dir.join("index");
    let result = (|| {
        copy_index(snapshot, &candidate)?;
        run_alternate_add(
            &candidate,
            selection,
            context.parent_ref,
            context.parent_oid,
        )?;
        context.lesson.staging_result = Some("alternate_only");
        let candidate_has_changes = index_has_changes(&candidate, context.parent_oid, true)?;
        if candidate_has_changes {
            return Err(warning(MESSAGE_REQUIRED));
        }
        install_empty_preview(snapshot, &candidate, &temp_dir, context)?;
        context.lesson.staging_result = Some("alternate_ready");
        create_child(state, context, CreateAction::UseParentTip)
    })();
    let cleanup = fs::remove_dir_all(&temp_dir);
    if result.is_ok() && cleanup.is_err() {
        context.lesson.outcome = "cleanup_failed";
    }
    with_cleanup(
        result,
        cleanup,
        "create succeeded but ",
        "could not clean preview directory",
    )
}

fn with_cleanup(
    result: CliResult<()>,
    cleanup: io::Result<()>,
    success: &str,
    problem: &str,
) -> CliResult<()> {
    let Err(error) = cleanup else { return result };
    let cleanup_warning = warning(problem).detail(error);
    Err(match result {
        Ok(()) => cleanup_warning.context(success),
        Err(error) => error.text("; ").append(cleanup_warning),
    })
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
) -> CliResult<()> {
    let root = git_path(&["rev-parse", "--show-toplevel"])?;
    validate_attached_source(parent_ref, parent_oid)?;
    let output = safe_git_command()
        .args(["-c", "splitIndex.sharedIndexExpire=never"])
        .args(selection.add_args())
        .current_dir(root)
        .env("GIT_INDEX_FILE", candidate)
        .output()
        .map_err(|error| format!("could not run alternate-index staging: {error}"))?;
    if output.status.success() {
        Ok(())
    } else {
        Err(failure("Git staging preview failed").stderr(&output.stderr))
    }
}

fn install_empty_preview(
    snapshot: &IndexSnapshot,
    candidate: &Path,
    temp_dir: &Path,
    context: &CreateContext<'_>,
) -> CliResult<()> {
    let lock_path = snapshot.path.with_file_name("index.lock");
    let mut lock_file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&lock_path)
        .map_err(|error| format!("could not acquire Git index lock: {error}"))?;
    let mut owns_lock = true;
    let install_result = (|| -> CliResult<()> {
        let current = snapshot_index()?;
        if current.bytes != snapshot.bytes || current.modified != snapshot.modified {
            return Err("Git index changed during staging preview".into());
        }
        if !same_permissions(&current, snapshot) {
            return Err("Git index permissions changed during staging preview".into());
        }
        if current_ref()? != context.parent_ref
            || git(&["rev-parse", "HEAD^{commit}"])?.trim() != context.parent_oid
        {
            return Err("HEAD changed during staging preview".into());
        }
        validate_source(context.parent_ref, context.parent_oid)?;
        ensure_no_operation_files()?;
        let candidate_metadata = match fs::symlink_metadata(candidate) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == io::ErrorKind::NotFound && snapshot.bytes.is_none() => {
                return Ok(());
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Err("alternate Git index disappeared during staging preview".into());
            }
            Err(error) => {
                return Err(format!("could not inspect alternate Git index: {error}").into());
            }
        };
        if candidate_metadata.file_type().is_symlink()
            || !candidate_metadata.is_file()
            || is_reparse_point(&candidate_metadata)
        {
            return Err("alternate Git index is not a regular file".into());
        }
        if index_has_unmerged(candidate)? {
            return Err("alternate index acquired unmerged entries".into());
        }
        if index_has_changes(candidate, context.parent_oid, true)? {
            return Err("staging preview changed before index installation".into());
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
            return Err("replacement index timestamp was not preserved".into());
        }
        apply_snapshot_permissions(&lock_file, snapshot)?;
        lock_file
            .sync_all()
            .map_err(|error| format!("could not sync Git index lock: {error}"))?;
        drop(lock_file);
        if let Some(expected) = &snapshot.bytes
            && fs::read(&snapshot.path).ok().as_ref() != Some(expected)
        {
            return Err("Git index changed immediately before replacement".into());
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
    with_cleanup(
        install_result,
        cleanup,
        "preview installed but ",
        "could not remove owned Git index lock",
    )
}

fn create_child(
    state: &StackState,
    context: &mut CreateContext<'_>,
    action: CreateAction<'_>,
) -> CliResult<()> {
    context.lesson.outcome = "publish_failed";
    context
        .publish_and_switch()
        .map_err(|error| format_create_failure(context, context.parent_oid, error))?;
    let child_oid = match action {
        CreateAction::UseParentTip => context.parent_oid.to_owned(),
        CreateAction::Commit(options) => {
            context.lesson.outcome = "commit_failed";
            context
                .commit(options)
                .map_err(|error| format_create_failure(context, "unavailable", error))?
        }
    };
    let result = record_child(state, &child_oid, context);
    context.lesson.outcome = if result.is_err() {
        "tracking_failed"
    } else if child_oid == context.parent_oid {
        "branch_only"
    } else {
        "committed"
    };
    context.lesson.branch_oid = Some(child_oid);
    result
}

impl CreateContext<'_> {
    fn reject_symlink(&self, reference: &str) -> CliResult<()> {
        match fs::symlink_metadata(self.common_dir.join(reference)) {
            Ok(entry) if entry.is_symlink() || is_reparse_point(&entry) => {
                Err(format!("ref `{reference}` is a symbolic link").into())
            }
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e.to_string().into()),
            _ => Ok(()),
        }
    }

    fn require_direct(&self, reference: &str) -> CliResult<()> {
        self.reject_symlink(reference)?;
        if crate::nav::is_symbolic_branch(reference)? {
            return Err(format!("branch ref `{reference}` became symbolic").into());
        }
        Ok(())
    }

    fn read_child_tip(&self, expected_head: &str) -> CliResult<String> {
        if current_ref()? != expected_head {
            return Err(failure("checkout/ref verification failed")
                .text("; preserve current HEAD and refs"));
        }
        self.require_direct(self.parent_ref)?;
        self.require_direct(self.target_ref)?;
        let tips = git(&[
            "show-ref",
            "--verify",
            "--hash",
            self.parent_ref,
            self.target_ref,
        ])?;
        let mut lines = tips.lines();
        if lines.next() != Some(self.parent_oid) {
            return Err("source branch moved during create".into());
        }
        let oid = lines.next().ok_or("missing child tip")?;
        if lines.next().is_some()
            || oid.len() != self.parent_oid.len()
            || !oid.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err("could not verify child tip".into());
        }
        Ok(oid.to_owned())
    }

    fn check_refs(&self, expected_head: &str, child_oid: &str) -> CliResult<()> {
        if self.read_child_tip(expected_head)? != child_oid {
            return Err("child branch moved during create".into());
        }
        Ok(())
    }

    fn publish_and_switch(&mut self) -> CliResult<()> {
        ensure_no_operation()?;
        self.check_publication()?;
        let create = format!("create {} {}", self.target_ref, self.parent_oid);
        transact_ref(&create, || {
            ensure_no_operation()?;
            self.check_publication()
        })?;
        self.lesson.outcome = "switch_failed";
        ensure_no_operation()?;
        self.check_refs(self.parent_ref, self.parent_oid)?;
        self.check_creation_history()?;
        let transition = crate::git::RefTransition::start(self.target_ref, self.parent_oid)?;
        let mut switched = false;
        let result = crate::nav::switch_with_confirmation(self.target_ref, self.invocation, || {
            switched = true;
            ensure_no_operation()?;
            self.check_refs(self.target_ref, self.parent_oid)
        });
        match result {
            Err(error) if !switched => Err(self.recover(Stop::SwitchFailed, transition, error)),
            Err(error) => Err(error),
            Ok(()) => transition.verify(self.parent_oid),
        }
    }

    fn check_creation_history(&self) -> CliResult<()> {
        // A committed reference-transaction hook can move the child and restore
        // its tip before we get our first transition snapshot.
        let history = git(&[
            "rev-list",
            "--walk-reflogs",
            "--max-count=2",
            self.target_ref,
            "--",
        ])?;
        if !history.is_empty() && history.lines().ne([self.parent_oid]) {
            return Err(
                failure(format!("unexpected branch movement on {}", self.target_ref))
                    .text(" during creation; preserving the branch")
                    .inspect("git reflog"),
            );
        }
        Ok(())
    }

    fn check_publication(&self) -> CliResult<()> {
        self.require_direct(self.target_ref)?;
        self.require_direct(self.parent_ref)?;
        if current_ref()? != self.parent_ref
            || git(&["show-ref", "--verify", "--hash", self.parent_ref])?.trim() != self.parent_oid
        {
            return Err("HEAD or source ref changed before branch publication".into());
        }
        Ok(())
    }

    fn commit(&mut self, options: &Options) -> CliResult<String> {
        let transition = crate::git::RefTransition::start(self.target_ref, self.parent_oid)?;
        let status = run_commit(options, self.invocation.quiet)?;
        if !status.success() {
            let error = Diagnostic::failed_command("Git commit");
            if status.code() != Some(1) {
                return Err(error.text("; outcome uncertain, no cleanup attempted"));
            }
            return Err(self.recover(Stop::CommitRejected, transition, error));
        }
        self.verify_commit(transition).map_err(|reason| {
            failure("")
                .reference("Git commit")
                .text(" command succeeded, but ")
                .problem("the resulting HEAD could not be verified")
                .detail(reason)
                .inspect("git reflog")
        })
    }

    fn verify_commit(&self, transition: crate::git::RefTransition<'_>) -> CliResult<String> {
        ensure_no_operation()?;
        let oid = self.read_child_tip(self.target_ref)?;
        crate::git::ensure_commit(&oid)?;
        if oid == self.parent_oid
            || git(&["show", "-s", "--format=%P", &oid])?.trim() != self.parent_oid
        {
            return Err("expected a new commit with only the original parent".into());
        }
        transition.verify(&oid)?;
        Ok(oid)
    }
}

fn run_commit(options: &Options, quiet: bool) -> CliResult<std::process::ExitStatus> {
    let mut command = safe_git_command();
    command.arg("commit");
    if options.no_verify {
        command.arg("--no-verify");
    }
    if quiet {
        command.arg("--quiet");
    }
    if let Some(message) = &options.message {
        command.args(["-m", message]).stdin(Stdio::null());
    } else {
        command.stdin(Stdio::inherit());
    }
    command
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .status()
        .map_err(|error| {
            failure("could not run")
                .text(" ")
                .reference("Git commit")
                .detail(error)
        })
}

fn validate_source(parent_ref: &str, parent_oid: &str) -> CliResult<()> {
    let symbolic =
        crate::git::run_git_output(&["symbolic-ref", "--quiet", "--no-recurse", parent_ref])?;
    if symbolic.status.success() {
        return Err(format!("source ref `{parent_ref}` became symbolic").into());
    }
    if symbolic.status.code() != Some(1) {
        return Err(format!("could not verify source ref `{parent_ref}` is direct").into());
    }
    let tip = crate::git::resolve_reference(parent_ref)?;
    if tip.oid != parent_oid {
        return Err(
            "source branch moved during create; refusing to publish over the changed ref".into(),
        );
    }
    Ok(())
}

fn validate_operation_and_source(parent_ref: &str, parent_oid: &str) -> CliResult<()> {
    ensure_no_operation()?;
    validate_source(parent_ref, parent_oid)
}

fn validate_attached_source(parent_ref: &str, parent_oid: &str) -> CliResult<()> {
    validate_operation_and_source(parent_ref, parent_oid)?;
    if current_ref()? != parent_ref
        || git(&["rev-parse", "--verify", "HEAD^{commit}"])?.trim() != parent_oid
    {
        return Err("HEAD changed from the captured source branch before staging".into());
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

enum Stop {
    SwitchFailed,
    CommitRejected,
}

#[derive(Debug, PartialEq)]
enum Recovery {
    ReturnToParent,
    RemoveChild,
    Preserve,
}

fn choose_recovery(stop: Stop, head: &str, parent: &str, child: &str) -> Recovery {
    if head == child {
        Recovery::ReturnToParent
    } else if matches!(stop, Stop::SwitchFailed) && head == parent {
        Recovery::RemoveChild
    } else {
        Recovery::Preserve
    }
}

impl CreateContext<'_> {
    fn recover(
        &mut self,
        stop: Stop,
        transition: crate::git::RefTransition<'_>,
        error: Diagnostic,
    ) -> Diagnostic {
        let result = self.clean_up(stop, transition);
        self.lesson.cleanup = Some(if result.is_ok() {
            "removed"
        } else {
            "incomplete"
        });
        match result {
            Ok(()) => error.text("; removed unchanged child after confirming the source checkout"),
            Err(reason) => error
                .text("; cleanup incomplete")
                .detail(reason)
                .inspect("git reflog"),
        }
    }

    fn clean_up(&self, stop: Stop, transition: crate::git::RefTransition<'_>) -> CliResult<()> {
        let head = current_ref()?;
        let recovery = choose_recovery(stop, &head, self.parent_ref, self.target_ref);
        if recovery == Recovery::Preserve {
            return Err("unexpected HEAD; leaving refs unchanged".into());
        }
        self.guard_cleanup(&head)?;
        transition.verify(self.parent_oid)?;
        if recovery == Recovery::ReturnToParent {
            let transition = crate::git::RefTransition::start(self.target_ref, self.parent_oid)?;
            crate::nav::switch_with_confirmation(self.parent_ref, self.invocation, || {
                self.guard_cleanup(self.parent_ref)?;
                transition.verify(self.parent_oid)
            })
            .map_err(|reason| {
                failure("non-forcing switch back to the source branch failed").detail(reason)
            })?;
        }
        let delete = format!("delete {} {}", self.target_ref, self.parent_oid);
        let transition = crate::git::RefTransition::start(self.target_ref, self.parent_oid)?;
        transact_ref(&delete, || {
            self.guard_cleanup(self.parent_ref)?;
            transition.verify(self.parent_oid)
        })?;
        if crate::git::lookup_local(self.common_dir, self.target_ref)?.is_some()
            || current_ref()? != self.parent_ref
        {
            return Err("checkout or child changed after deletion".into());
        }
        Ok(())
    }

    fn guard_cleanup(&self, head: &str) -> CliResult<()> {
        ensure_no_operation()?;
        crate::untrack::check_operations(self.common_dir)?;
        self.check_refs(head, self.parent_oid)?;
        match fs::symlink_metadata(self.common_dir.join(METADATA_LOCK)) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            _ => return Err(crate::store::locked()),
        }
        self.check_metadata()?;
        let occupied = crate::untrack::occupied_branches(head == self.target_ref)?;
        if occupied.iter().any(|branch| {
            branch == self.target_ref.as_bytes()
                || (head == self.target_ref && branch == self.parent_ref.as_bytes())
        }) {
            return Err("branch in use by another worktree".into());
        }
        Ok(())
    }

    fn check_metadata(&self) -> CliResult<()> {
        if fs::read(self.metadata_path).map_err(crate::stack::read_error)? != self.original_metadata
        {
            return Err("stack metadata changed".into());
        }
        Ok(())
    }
}

fn transact_ref(command: &str, confirm: impl FnOnce() -> CliResult<()>) -> CliResult<()> {
    let mut child = safe_git_command()
        .args(["update-ref", "--stdin"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .map_err(|error| format!("could not start guarded ref transaction: {error}"))?;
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
        .write_all(format!("start\noption no-deref\n{command}\nprepare\n").as_bytes())
        .map_err(|error| format!("could not prepare ref transaction: {error}"))?;
    transaction
        .input
        .as_mut()
        .expect("ref transaction input is available")
        .flush()
        .map_err(|error| format!("could not flush ref transaction: {error}"))?;
    read_ref_acknowledgment(&transaction.output, "start: ok", "start")?;
    read_ref_acknowledgment(&transaction.output, "prepare: ok", "prepare")?;
    confirm()?;
    transaction
        .input
        .as_mut()
        .expect("ref transaction input is available")
        .write_all(b"commit\n")
        .map_err(|error| format!("could not commit ref transaction: {error}"))?;
    drop(transaction.input.take());
    read_ref_acknowledgment(&transaction.output, "commit: ok", "commit")?;
    let child_status = transaction
        .child
        .as_mut()
        .expect("ref transaction child is available")
        .wait()
        .map_err(|error| format!("could not finish ref transaction: {error}"))?;
    transaction.child.take();
    if let Some(reader) = transaction.output_reader.take() {
        reader
            .join()
            .map_err(|_| "could not drain ref transaction output".to_owned())?;
    }
    transaction.is_complete = true;
    if !child_status.success() {
        return Err(format!(
            "Git rejected guarded ref transaction (exit status {})",
            child_status
        )
        .into());
    }
    if transaction.output.try_recv().is_ok() {
        return Err("Git returned unexpected output after ref transaction commit".into());
    }
    Ok(())
}

fn read_ref_acknowledgment(
    output: &std::sync::mpsc::Receiver<io::Result<String>>,
    expected: &str,
    phase: &str,
) -> CliResult<()> {
    let line = output
        .recv()
        .map_err(|_| format!("Git omitted the {phase} acknowledgment"))?
        .map_err(|error| failure(format!("could not read {phase} acknowledgment")).detail(error))?;
    if line.trim_end_matches(['\r', '\n']) != expected {
        return Err(
            failure(format!("Git returned unexpected {phase} acknowledgment"))
                .detail(line.trim_end()),
        );
    }
    Ok(())
}

fn record_child(state: &StackState, child_oid: &str, context: &CreateContext<'_>) -> CliResult<()> {
    let publication_failure = |error| format_create_failure(context, child_oid, error);
    let desired = crate::stack::serialize_state(state);
    crate::store::transact(
        context.common_dir,
        context.metadata_path,
        METADATA_LOCK,
        Some(context.original_metadata),
        desired.as_bytes(),
        context.invocation.stderr(),
        || {
            let existing = crate::stack::parse_state(context.original_metadata)?;
            crate::stack::validate_create_extension(
                &existing,
                desired.as_bytes(),
                &context.proposed_edge(),
            )?;
            context.check_refs(context.target_ref, child_oid)?;
            context.check_metadata()
        },
    )
    .map_err(|error| {
        let failure = failure("stack metadata was not saved").detail(error);
        let progress = if child_oid == context.parent_oid {
            failure.text("; created and switched to the child")
        } else {
            failure.text(format!("; verified commit {child_oid} on the child"))
        };
        publication_failure(progress.inspect("bs ls"))
    })?;
    crate::stack::native::record_tips(context.common_dir, state, [(context.target_ref, child_oid)]);
    context.invocation.status(format_args!(
        "Created {} from {}.",
        context.target_ref.trim_start_matches("refs/heads/"),
        context.parent_ref.trim_start_matches("refs/heads/")
    ));
    Ok(())
}

fn format_create_failure(
    context: &CreateContext<'_>,
    child_oid: &str,
    error: Diagnostic,
) -> Diagnostic {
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
    let observe = |reference| match crate::git::lookup_local(context.common_dir, reference) {
        Ok(Some(tip)) => tip.oid,
        Ok(None) => "absent".to_owned(),
        Err(_) => "unverifiable".to_owned(),
    };
    let child = observe(context.target_ref);
    let parent = observe(context.parent_ref);
    error.text(format!(
        "; HEAD {head}; source {}={parent} (expected {}); child {}={child} (expected {child_oid}); metadata_saved=false",
        context.parent_ref, context.parent_oid, context.target_ref
    )).inspect("git status")
}

#[cfg(test)]
mod tests {
    use super::{parse_args, prepare};

    #[test]
    fn only_removes_from_parent_when_initial_switch_failed() {
        use super::{Recovery::*, Stop::*, choose_recovery};
        for (stop, head, expected) in [
            (SwitchFailed, "parent", RemoveChild),
            (SwitchFailed, "child", ReturnToParent),
            (SwitchFailed, "other", Preserve),
            (CommitRejected, "child", ReturnToParent),
            (CommitRejected, "parent", Preserve),
            (CommitRejected, "other", Preserve),
        ] {
            let recovery = choose_recovery(stop, head, "parent", "child");

            assert_eq!(recovery, expected);
        }
    }

    #[test]
    fn requires_a_branch_at_preparation_time_when_non_interactive() {
        let mut invocation = crate::Invocation::default();
        invocation.no_interactive = true;
        for input in ["", "-am text --dry-run"] {
            let args = input
                .split_whitespace()
                .map(String::from)
                .collect::<Vec<_>>();

            let options = parse_args(&args).unwrap();

            assert_eq!(options.branch, None);
            assert!(prepare(&args, &invocation).is_err());
        }
    }

    #[test]
    fn prepares_split_and_clustered_options_on_either_side_of_the_branch() {
        for (input, message, stage_all, stage_update, dry_run) in [
            ("api", None, false, false, false),
            ("-- api", None, false, false, false),
            ("--dry-run -- api", None, false, false, true),
            ("--dry-run --no-verify -- api", None, false, false, true),
            ("--no-verify --dry-run -- api", None, false, false, true),
            ("api -m text", Some("text"), false, false, false),
            ("--all api", None, true, false, false),
            ("api --update", None, false, true, false),
            ("api -a -m text --dry-run", Some("text"), true, false, true),
            ("--dry-run -am text api", Some("text"), true, false, true),
            ("-m text api -u", Some("text"), false, true, false),
            ("api -um text", Some("text"), false, true, false),
        ] {
            let args = input
                .split_whitespace()
                .map(String::from)
                .collect::<Vec<_>>();

            let options = prepare(&args, &crate::Invocation::default()).unwrap();

            assert_eq!(options.branch.as_deref(), Some("api"), "{input}");
            assert_eq!(options.message.as_deref(), message, "{input}");
            assert_eq!(options.stage_all, stage_all, "{input}");
            assert_eq!(options.stage_update, stage_update, "{input}");
            assert_eq!(options.dry_run, dry_run, "{input}");
            assert_eq!(options.no_verify, input.contains("--no-verify"), "{input}");
        }
    }

    #[test]
    fn rejects_conflicting_staging_bad_clusters_and_ambiguous_values() {
        for (input, problem) in [
            ("api -", "unknown create option"),
            ("api -ax", "unknown create option"),
            ("api -ah", "unknown create option"),
            ("api -aa", "mutually exclusive"),
            ("api -au", "mutually exclusive"),
            ("api --update -um msg", "mutually exclusive"),
            ("api -am msg -u", "mutually exclusive"),
            ("api -m one -am two", "only one -m"),
            ("api -um", "missing value for -m"),
            ("api -am --dry-run", "missing value for -m"),
            ("api -ma msg", "unknown create option"),
            ("api -amAttached", "unknown create option"),
            ("api --dry-run --dry-run", "unknown create option"),
            ("--no-verify -a -- api", "unknown create option"),
            ("api web", "only one branch"),
            ("-- -api", "unknown create option"),
            ("-- api web", "unknown create option"),
        ] {
            let args = input
                .split_whitespace()
                .map(String::from)
                .collect::<Vec<_>>();

            let Err(error) = parse_args(&args) else {
                panic!("accepted {input}");
            };

            assert!(error.contains(problem), "{input}: {error}");
        }
    }
}
