use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
};

use crate::{CliResult, Diagnostic, failure, git, stack::StackState, warning};

#[derive(Clone, Copy)]
enum Direction {
    Up,
    Down,
    Top,
    Bottom,
}

enum Target<'a> {
    Branch(&'a str),
    Unchanged(String),
    Ambiguous(&'a str, Vec<&'a str>),
}

fn usage(command: &str) -> Diagnostic {
    if command == "down" {
        Diagnostic::usage("bs down")
    } else if matches!(command, "restack" | "sync") {
        Diagnostic::usage(format!("bs {command} [--stack <root-branch>] [--dry-run]"))
    } else {
        Diagnostic::usage(format!("bs {command} [--stack <root-branch>]"))
    }
}

pub(super) fn parse_args<'a>(command: &str, args: &'a [String]) -> CliResult<Option<&'a str>> {
    if args.is_empty() {
        return Ok(None);
    }
    if args.len() == 2 && args[0] == "--stack" {
        if command == "down" {
            return Err(warning(
                "`--stack <root-branch>` is supported only by `up`, `top`, `bottom`, `restack`, and `sync`",
            ));
        }
        let root = args[1].as_str();
        if root.is_empty() || root.starts_with('-') {
            return Err(warning(format!(
                "invalid stack root `{}`",
                escape_bytes(root.as_bytes())
            )));
        }
        return Ok(Some(root));
    }
    if command == "up" && args.len() == 1 && args[0] != "--stack" {
        return Err(Diagnostic::unknown_command());
    }
    Err(warning("invalid arguments for")
        .text(" `")
        .reference(format!("bs {command}"))
        .text("`; ")
        .append(usage(command)))
}

pub(super) fn read_metadata() -> CliResult<(PathBuf, Vec<u8>, StackState)> {
    let inside = git::run_git_output(&["rev-parse", "--is-inside-work-tree"])?;
    if !inside.status.success() || inside.stdout != b"true\n" {
        return Err(warning("not inside a Git working tree"));
    }
    let (_, path) = crate::stack::get_state_paths()?;
    let bytes = fs::read(&path).map_err(|error| {
        if error.kind() == io::ErrorKind::NotFound {
            warning("no tracked stacks metadata")
                .text("; run ")
                .command("bs init")
        } else {
            failure("could not read tracked stacks metadata").detail(error)
        }
    })?;
    let state = crate::stack::parse_state(&bytes)?;
    Ok((path, bytes, state))
}

pub(super) fn read_current_branch() -> CliResult<String> {
    let head = git::run_git_output(&["symbolic-ref", "--quiet", "--no-recurse", "HEAD"])?;
    if !head.status.success() {
        if head.status.code() == Some(1) {
            return Err(
                warning("detached HEAD").text("; switch to a tracked branch before navigating")
            );
        }
        return Err(failure("could not resolve current branch").detail(escape_bytes(&head.stderr)));
    }
    let current = strip_line_ending(
        std::str::from_utf8(&head.stdout)
            .map_err(|error| format!("Git returned invalid HEAD ref: {error}"))?,
    )
    .to_owned();
    if !current.starts_with("refs/heads/") {
        return Err(warning("HEAD is not attached to a local branch"));
    }
    if is_symbolic_branch(&current)? {
        return Err(
            warning(format!("current branch `{current}` is a symbolic ref"))
                .text("; switch to a direct tracked branch"),
        );
    }
    Ok(current)
}

pub(super) fn navigate(
    command: &str,
    selected_root: Option<&str>,
    invocation: &crate::Invocation,
) -> CliResult<()> {
    let (path, bytes, state) = read_metadata()?;
    crate::stack::validate_state(&state)?;
    let current = read_current_branch()?;
    if selected_root.is_some() && current != state.trunk {
        return Err(warning(
            "--stack may only be used from the configured trunk",
        ));
    }
    let direction = parse_direction(command)?;
    let mut target = resolve_target(&state, &current, direction, selected_root)?;
    let mut has_prompted = false;
    loop {
        match target {
            Target::Unchanged(message) => {
                invocation.status(message);
                return Ok(());
            }
            Target::Branch(reference) => {
                if has_prompted {
                    revalidate_selection(&path, &bytes, &current)?;
                    crate::stack::validate_state(&state)?;
                }
                return switch_to_branch(reference, invocation);
            }
            Target::Ambiguous(parent, choices) => {
                let selected = choose_branch(command, parent, &state.trunk, &choices, invocation)?;
                has_prompted = true;
                target = if matches!(direction, Direction::Top) {
                    resolve_ascent(&state, selected, direction)
                } else {
                    Target::Branch(selected)
                };
            }
        }
    }
}

fn choose_branch<'a>(
    command: &str,
    parent: &str,
    trunk: &str,
    choices: &[&'a str],
    invocation: &crate::Invocation,
) -> CliResult<&'a str> {
    let labels = choices
        .iter()
        .map(|name| escape_ref_name(name))
        .collect::<Vec<_>>();
    let names = labels.join(", ");
    let (prompt, guidance) = if parent == trunk {
        (
            "Choose a stack".to_owned(),
            warning("multiple stacks start at trunk")
                .text(format!(": {names}; use "))
                .command("bs ls")
                .text(" to inspect them, then ")
                .command(format!("bs {command} --stack <root-branch>")),
        )
    } else {
        let parent = escape_ref_name(parent);
        let guidance = warning(format!("multiple children of {parent}"))
            .text(format!(": {names}; choose one, "));
        let guidance = if let Some(name) = choices
            .iter()
            .filter_map(|reference| reference.strip_prefix("refs/heads/"))
            .find(|name| !matches!(*name, "-" | "@") && !name.chars().any(char::is_control))
        {
            let example = guidance
                .text("e.g. ")
                .command(format!("git switch -- {}", bash_quote(name)));
            if command == "top" {
                example.text(", then ").command("bs top")
            } else {
                example
            }
        } else {
            guidance
                .text("run ")
                .command(format!("bs {command}"))
                .text(" interactively")
        };
        (format!("Choose a child of {parent}"), guidance)
    };
    if !invocation.is_interactive() {
        return Err(guidance);
    }
    let selected =
        invocation
            .select(&prompt, labels)
            .raw_prompt()
            .map_err(|error| match error {
                inquire::InquireError::OperationCanceled => warning("stack selection cancelled")
                    .text("; ")
                    .append(guidance),
                inquire::InquireError::OperationInterrupted => {
                    warning("stack selection interrupted")
                        .text("; ")
                        .append(guidance)
                }
                error => failure("could not select a stack").detail(error),
            })?;
    Ok(choices[selected.index])
}

pub(super) fn escape_ref_name(reference: &str) -> String {
    let name = reference.strip_prefix("refs/heads/").unwrap_or(reference);
    escape_display_name(name)
}

fn escape_display_name(name: &str) -> String {
    name.chars()
        .map(|character| {
            if character == '\\' {
                "\\\\".to_owned()
            } else if character.is_control() {
                format!("\\u{{{:x}}}", character as u32)
            } else {
                character.to_string()
            }
        })
        .collect()
}

pub(super) fn revalidate_selection(
    path: &Path,
    original_bytes: &[u8],
    original_current: &str,
) -> CliResult<()> {
    let bytes = fs::read(path)
        .map_err(|error| format!("tracked stacks metadata changed or unreadable: {error}"))?;
    if bytes != original_bytes {
        return Err("tracked stacks metadata changed during selection".into());
    }
    let head = git::run_git_output(&["symbolic-ref", "--quiet", "--no-recurse", "HEAD"])?;
    if !head.status.success()
        || strip_line_ending(std::str::from_utf8(&head.stdout).unwrap_or("")) != original_current
    {
        return Err("current branch changed during selection".into());
    }
    if is_symbolic_branch(original_current)? {
        return Err("current branch is no longer a direct branch".into());
    }
    Ok(())
}

fn parse_direction(command: &str) -> Result<Direction, String> {
    match command {
        "up" => Ok(Direction::Up),
        "down" => Ok(Direction::Down),
        "top" => Ok(Direction::Top),
        "bottom" => Ok(Direction::Bottom),
        _ => Err(format!("unknown navigation command `{command}`")),
    }
}

fn resolve_target<'a>(
    state: &'a StackState,
    current: &'a str,
    direction: Direction,
    requested_root: Option<&str>,
) -> CliResult<Target<'a>> {
    let path = state.path(current);
    if current != state.trunk && path.is_empty() {
        return Err(
            warning(format!("current branch `{current}` is not tracked"))
                .text("; switch to a tracked branch"),
        );
    }
    let target = match direction {
        Direction::Down => {
            return Ok(match path.last() {
                Some(edge) => Target::Branch(&edge.parent),
                None => Target::Unchanged("already at trunk".to_owned()),
            });
        }
        Direction::Bottom if !path.is_empty() => Target::Branch(&path[0].child),
        _ if let Some(requested) = requested_root => {
            let root = state
                .children(current)
                .into_iter()
                .find(|edge| edge.child.strip_prefix("refs/heads/") == Some(requested))
                .ok_or_else(|| {
                    warning(format!(
                        "`{}` is not a saved stack root",
                        escape_display_name(requested)
                    ))
                })?;
            if matches!(direction, Direction::Top) {
                resolve_ascent(state, &root.child, direction)
            } else {
                Target::Branch(&root.child)
            }
        }
        _ => resolve_ascent(state, current, direction),
    };
    if matches!(target, Target::Branch(selected) if selected == current) {
        let message = match direction {
            _ if current == state.trunk => "no tracked stacks",
            Direction::Up => "already at the tip of this stack",
            _ => "already at the requested stack position",
        };
        return Ok(Target::Unchanged(message.to_owned()));
    }
    Ok(target)
}

fn resolve_ascent<'a>(
    state: &'a StackState,
    mut branch: &'a str,
    direction: Direction,
) -> Target<'a> {
    loop {
        let children = state.children(branch);
        match children.as_slice() {
            [] => return Target::Branch(branch),
            [child] if matches!(direction, Direction::Top) => branch = &child.child,
            [child] => return Target::Branch(&child.child),
            _ => {
                return Target::Ambiguous(
                    branch,
                    children.iter().map(|edge| edge.child.as_str()).collect(),
                );
            }
        }
    }
}

pub(super) fn switch_for_update(
    reference: &str,
    original: &str,
    invocation: &mut crate::Invocation,
) -> CliResult<()> {
    switch_to_branch(reference, invocation)?;
    if reference == original {
        invocation.clear_switch();
    } else if invocation.quiet {
        invocation.remember_switch(escape_ref_name(reference));
    }
    Ok(())
}

pub(super) fn switch_to_branch(reference: &str, invocation: &crate::Invocation) -> CliResult<()> {
    switch_with_confirmation(reference, invocation, || Ok(()))
}

pub(super) fn check_switch_name(reference: &str) -> CliResult<()> {
    let name = reference.strip_prefix("refs/heads/").unwrap_or(reference);
    if matches!(name, "-" | "@") {
        return Err(warning(format!(
            "cannot switch to branch `{name}` because Git treats it as shorthand"
        )));
    }
    Ok(())
}

pub(super) fn switch_with_confirmation(
    reference: &str,
    invocation: &crate::Invocation,
    confirm: impl FnOnce() -> CliResult<()>,
) -> CliResult<()> {
    check_switch_name(reference)?;
    let name = reference.strip_prefix("refs/heads/").unwrap_or(reference);
    if is_symbolic_branch(reference)? {
        return Err(warning(format!(
            "destination branch `{reference}` is a symbolic ref"
        ))
        .text("; switch it to a direct branch first"));
    }
    let output = git::run_git_output(&[
        "switch",
        "--no-guess",
        "--no-recurse-submodules",
        "--no-overwrite-ignore",
        "--",
        name,
    ])?;
    if output.status.success() {
        confirm()?;
        invocation.status(format_args!(
            "switched to {}",
            escape_bytes(name.as_bytes())
        ));
        return Ok(());
    }
    let diagnostic = format_switch_diagnostic(&output.stderr);
    let mut message = format!(": {diagnostic}");
    let switch_failure = |message| Diagnostic::failed_command("Git switch").text(message);
    let current_ref = git::run_git_output(&["symbolic-ref", "--quiet", "--no-recurse", "HEAD"])
        .ok()
        .filter(|head| head.status.success())
        .map(|head| head.stdout);
    if let Some(current_ref) = &current_ref {
        let current_ref = current_ref.strip_suffix(b"\n").unwrap_or(current_ref);
        message.push_str(&format!(
            "\nHEAD is currently attached to `{}`",
            escape_bytes(current_ref)
        ));
        if current_ref == reference.as_bytes() {
            message.push_str("; Git reported an error after moving HEAD");
            return Err(switch_failure(message));
        }
    } else {
        message.push_str("\nCould not verify HEAD after Git reported the switch error");
    }
    if let Ok(Some(paths)) = find_occupied_worktrees(reference) {
        let mut occupied = warning("")
            .reference("Git switch")
            .text(" ")
            .problem("failed")
            .text(message);
        for path in paths {
            if let Some(path_text) = path
                .to_str()
                .filter(|path| path.chars().all(|ch| !ch.is_control()))
            {
                occupied = occupied
                    .text("\n")
                    .problem("Branch is already checked out")
                    .text(format!(" at {path_text}\nBash: "))
                    .suggest(format!("cd -- {}", bash_quote(path_text)));
            } else {
                occupied = occupied
                    .text("\n")
                    .problem("Branch is checked out")
                    .text(format!(
                        " at {} (path bytes escaped; no shell command provided)",
                        escape_bytes(path.as_os_str().as_encoded_bytes())
                    ));
            }
        }
        return Err(occupied);
    }
    Err(switch_failure(message))
}

fn find_occupied_worktrees(reference: &str) -> Result<Option<Vec<std::path::PathBuf>>, String> {
    let current = git::run_git_output(&["rev-parse", "--path-format=absolute", "--show-toplevel"])
        .ok()
        .filter(|output| output.status.success())
        .and_then(|output| canonical_git_path(&output.stdout));
    let Some(current) = current else {
        return Ok(None);
    };
    let output = git::run_git_output(&["worktree", "list", "--porcelain", "-z"])?;
    if !output.status.success() {
        return Ok(None);
    }
    let mut path: Option<PathBuf> = None;
    let mut branch = None;
    let mut prunable = false;
    let mut bare = false;
    let mut is_first = true;
    let mut matches = BTreeMap::new();
    let fields = output.stdout.split(|byte| *byte == 0);
    for field in fields.chain([b"".as_slice()]) {
        if field.is_empty() {
            let primary = is_first && !bare;
            if path.is_some() {
                is_first = false;
            }
            if !prunable
                && has_exact_branch_ref(branch, reference.as_bytes())
                && let Some(candidate) = path.take()
                && let Some(validated) = validate_worktree_candidate(&candidate, reference, primary)
                && current != validated.root
            {
                matches
                    .entry(validated.root)
                    .and_modify(|display: &mut PathBuf| {
                        if candidate < *display {
                            *display = candidate.clone();
                        }
                    })
                    .or_insert(candidate);
            }
            path = None;
            branch = None;
            prunable = false;
            bare = false;
            continue;
        }
        if let Some(value) = field.strip_prefix(b"worktree ") {
            path = Some(PathBuf::from(std::ffi::OsStr::from_bytes(value)));
        } else if let Some(value) = field.strip_prefix(b"branch ") {
            branch = Some(value);
        } else if field.starts_with(b"prunable ") {
            prunable = true;
        } else if field == b"bare" {
            bare = true;
        }
    }
    let mut matches: Vec<_> = matches.into_values().collect();
    matches.sort();
    Ok((!matches.is_empty()).then_some(matches))
}

struct WorktreeIdentity {
    root: PathBuf,
}

fn validate_worktree_candidate(
    candidate: &Path,
    reference: &str,
    primary: bool,
) -> Option<WorktreeIdentity> {
    let root = candidate.canonicalize().ok()?;
    if !root.is_dir() {
        return None;
    }
    let output = run_git_at(&root, &["rev-parse", "--is-inside-work-tree"])?;
    if !output.status.success()
        || strip_line_ending(std::str::from_utf8(&output.stdout).ok()?) != "true"
    {
        return None;
    }
    let reported_root = canonical_git_path(
        &run_git_at(
            &root,
            &["rev-parse", "--path-format=absolute", "--show-toplevel"],
        )?
        .stdout,
    )?;
    if reported_root != root {
        return None;
    }
    let common = canonical_git_path(
        &run_git_at(
            &root,
            &["rev-parse", "--path-format=absolute", "--git-common-dir"],
        )?
        .stdout,
    )?;
    let admin = canonical_git_path(
        &run_git_at(
            &root,
            &["rev-parse", "--path-format=absolute", "--absolute-git-dir"],
        )?
        .stdout,
    )?;
    let source = std::env::current_dir().ok()?.canonicalize().ok()?;
    let source_common = canonical_git_path(
        &run_git_at(
            &source,
            &["rev-parse", "--path-format=absolute", "--git-common-dir"],
        )?
        .stdout,
    )?;
    if common != source_common {
        return None;
    }
    if !admin.is_dir() {
        return None;
    }
    let head = run_git_at(&root, &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"])?;
    if !head.status.success()
        || strip_line_ending(std::str::from_utf8(&head.stdout).ok()?) != reference
    {
        return None;
    }
    if primary {
        if admin != source_common {
            return None;
        }
        if !root.join(".git").is_dir() {
            return None;
        }
        return Some(WorktreeIdentity { root });
    }
    if admin == common {
        return None;
    }
    if admin.parent()? != source_common.join("worktrees").canonicalize().ok()? {
        return None;
    }
    if validate_admin_backlink(&admin)? != root {
        return None;
    }
    Some(WorktreeIdentity { root })
}

fn validate_admin_backlink(admin: &Path) -> Option<PathBuf> {
    let backlink_path = admin.join("gitdir");
    if !backlink_path.metadata().ok()?.file_type().is_file() {
        return None;
    }
    let backlink = fs::read(backlink_path).ok()?;
    let backlink = backlink.strip_suffix(b"\n").unwrap_or(&backlink);
    #[cfg(windows)]
    let backlink = backlink.strip_suffix(b"\r").unwrap_or(backlink);
    let backlink = PathBuf::from(std::ffi::OsStr::from_bytes(backlink));
    let backlink = if backlink.is_absolute() {
        backlink
    } else {
        admin.join(backlink)
    };
    if backlink.file_name()? != ".git" {
        return None;
    }
    backlink.parent()?.canonicalize().ok()
}

fn canonical_git_path(bytes: &[u8]) -> Option<PathBuf> {
    #[cfg(unix)]
    let bytes = bytes.strip_suffix(b"\n").unwrap_or(bytes);
    #[cfg(windows)]
    let bytes = if let Some(bytes) = bytes.strip_suffix(b"\r\n") {
        bytes
    } else {
        bytes.strip_suffix(b"\n").unwrap_or(bytes)
    };
    #[cfg(not(any(unix, windows)))]
    let bytes = bytes.strip_suffix(b"\n").unwrap_or(bytes);
    #[cfg(windows)]
    let path = PathBuf::from(std::str::from_utf8(bytes).ok()?);
    #[cfg(not(windows))]
    let path = PathBuf::from(std::ffi::OsStr::from_bytes(bytes));
    if !path.is_absolute() {
        return None;
    }
    path.canonicalize().ok()
}

fn run_git_at(path: &Path, args: &[&str]) -> Option<git::GitOutput> {
    git::run_git_output_at(Some(path), args)
        .ok()
        .filter(|output| output.status.success())
}

fn has_exact_branch_ref(branch: Option<&[u8]>, reference: &[u8]) -> bool {
    branch == Some(reference)
}

#[cfg(unix)]
use std::os::unix::ffi::OsStrExt;
#[cfg(not(unix))]
trait OsStrBytes {
    fn from_bytes(bytes: &[u8]) -> &std::ffi::OsStr;
}
#[cfg(not(unix))]
impl OsStrBytes for std::ffi::OsStr {
    fn from_bytes(bytes: &[u8]) -> &std::ffi::OsStr {
        std::ffi::OsStr::new(std::str::from_utf8(bytes).unwrap_or(""))
    }
}

pub(super) fn is_symbolic_branch(reference: &str) -> CliResult<bool> {
    let output = git::run_git_output(&["symbolic-ref", "--quiet", "--no-recurse", reference])?;
    if output.status.success() {
        return Ok(true);
    }
    if output.status.code() == Some(1) {
        return Ok(false);
    }
    Err(failure(format!("could not inspect branch `{reference}`"))
        .detail(escape_bytes(&output.stderr)))
}

fn strip_line_ending(value: &str) -> &str {
    let value = value.strip_suffix('\n').unwrap_or(value);
    value.strip_suffix('\r').unwrap_or(value)
}

pub(super) fn bash_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

fn format_switch_diagnostic(stderr: &[u8]) -> String {
    let mut diagnostic = String::new();
    let mut bytes = stderr.iter().copied().peekable();
    while let Some(byte) = bytes.next() {
        match byte {
            b'\r' if bytes.peek() == Some(&b'\n') => continue,
            b'\t' | b'\n' => diagnostic.push(byte as char),
            _ => push_escaped_byte(&mut diagnostic, byte),
        }
    }
    diagnostic.truncate(diagnostic.trim_end_matches('\n').len());
    diagnostic
}

fn escape_bytes(bytes: &[u8]) -> String {
    let mut escaped = String::new();
    for &byte in bytes {
        push_escaped_byte(&mut escaped, byte);
    }
    escaped
}

fn push_escaped_byte(escaped: &mut String, byte: u8) {
    match byte {
        b'\\' => escaped.push_str("\\\\"),
        0x20..=0x7e => escaped.push(byte as char),
        _ => escaped.push_str(&format!("\\x{byte:02x}")),
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Direction, Target, escape_ref_name, format_switch_diagnostic, has_exact_branch_ref,
        resolve_target, validate_admin_backlink,
    };
    use crate::stack::{Edge, StackState};
    use std::{fs, path::PathBuf, time::SystemTime};

    fn make_stack(links: &[(&str, &str)]) -> StackState {
        StackState {
            trunk: "refs/heads/main".into(),
            edges: links
                .iter()
                .map(|(child, parent)| Edge {
                    child: format!("refs/heads/{child}"),
                    parent: format!("refs/heads/{parent}"),
                    cutoff: String::new(),
                })
                .collect(),
        }
    }

    #[test]
    fn navigates_one_step_or_to_the_end_of_a_linear_stack() {
        use Direction::*;
        let state = make_stack(&[("a", "main"), ("b", "a"), ("c", "b")]);

        for (current, direction, expected) in [
            ("main", Up, "a"),
            ("main", Top, "c"),
            ("main", Bottom, "a"),
            ("a", Down, "main"),
            ("a", Up, "b"),
            ("b", Up, "c"),
            ("b", Down, "a"),
            ("b", Top, "c"),
            ("b", Bottom, "a"),
            ("c", Down, "b"),
            ("c", Bottom, "a"),
        ] {
            let branch = format!("refs/heads/{current}");
            let target = resolve_target(&state, &branch, direction, None).unwrap();

            assert!(
                matches!(target, Target::Branch(name) if name == format!("refs/heads/{expected}"))
            );
        }
    }

    #[test]
    fn explains_empty_stacks_and_boundaries_and_rejects_untracked_starts() {
        use Direction::*;
        let empty = make_stack(&[]);
        let linear = make_stack(&[("a", "main"), ("b", "a")]);
        let at_position = "already at the requested stack position";

        for (state, current, direction, reason) in [
            (&empty, "main", Up, "no tracked stacks"),
            (&empty, "main", Top, "no tracked stacks"),
            (&empty, "main", Bottom, "no tracked stacks"),
            (&empty, "main", Down, "already at trunk"),
            (&linear, "main", Down, "already at trunk"),
            (&linear, "a", Bottom, at_position),
            (&linear, "b", Top, at_position),
            (&linear, "b", Up, "already at the tip of this stack"),
        ] {
            let branch = format!("refs/heads/{current}");
            let target = resolve_target(state, &branch, direction, None).unwrap();

            assert!(matches!(target, Target::Unchanged(message) if message == reason));
        }
        for direction in [Up, Down, Top, Bottom] {
            assert!(resolve_target(&linear, "refs/heads/other", direction, None).is_err());
        }
    }

    #[test]
    fn resolves_only_exact_short_roots_and_stops_at_the_next_fork() {
        use Direction::*;
        let state = make_stack(&[
            ("a", "main"),
            ("b", "a"),
            ("c", "b"),
            ("d", "b"),
            ("team/api", "main"),
            ("web", "team/api"),
        ]);
        let main = state.trunk.as_str();
        for (direction, expected) in [(Up, "team/api"), (Bottom, "team/api"), (Top, "web")] {
            let target = resolve_target(&state, main, direction, Some("team/api")).unwrap();

            assert!(
                matches!(target, Target::Branch(name) if name == format!("refs/heads/{expected}"))
            );
        }
        for root in [
            "api",
            "team",
            "Team/api",
            "refs/heads/team/api",
            "web",
            "main",
            "other",
        ] {
            for direction in [Up, Top, Bottom] {
                assert!(
                    resolve_target(&state, main, direction, Some(root)).is_err(),
                    "{root}"
                );
            }
        }
        for direction in [Up, Top, Bottom] {
            let target = resolve_target(&state, main, direction, None).unwrap();

            assert!(matches!(target, Target::Ambiguous(parent, choices)
                if parent == main && choices == ["refs/heads/a", "refs/heads/team/api"]));
        }
        for (current, direction, root) in [
            (main, Top, Some("a")),
            ("refs/heads/a", Top, None),
            ("refs/heads/b", Up, None),
        ] {
            let target = resolve_target(&state, current, direction, root).unwrap();

            assert!(matches!(target, Target::Ambiguous("refs/heads/b", choices)
                if choices == ["refs/heads/c", "refs/heads/d"]));
        }
    }

    #[test]
    fn parses_navigation_roots_and_distinguishes_unknown_commands_from_bad_arguments() {
        use super::parse_args;
        let root = ["--stack".into(), "team/api".into()];
        for command in ["up", "top", "bottom"] {
            assert_eq!(parse_args(command, &[]).unwrap(), None);
            assert_eq!(parse_args(command, &root).unwrap(), Some("team/api"));
        }
        assert_eq!(parse_args("down", &[]).unwrap(), None);
        for (command, words, problem) in [
            ("down", "--stack a", "is supported only by"),
            ("down", "a", "invalid arguments"),
            ("up", "other", "unknown command"),
            ("up", "--stack", "invalid arguments"),
            ("top", "--stack ", "invalid stack root"),
            ("bottom", "--stack -a", "invalid stack root"),
            ("up", "--stack a extra", "invalid arguments"),
            ("top", "--stack a --stack b", "invalid arguments"),
        ] {
            let args = words.split(' ').map(String::from).collect::<Vec<_>>();
            let error = parse_args(command, &args).unwrap_err();

            assert!(
                error.to_string().contains(problem),
                "{command} {words}: {error}"
            );
        }
        assert!(super::parse_direction("sideways").is_err());
    }

    #[test]
    fn nav_checkout_preserves_layout_and_escapes_other_bytes() {
        let stderr = b"error:\r\n\tfile\\name\n\nadvice\r\x1b\xff\r\n\n";

        let diagnostic = format_switch_diagnostic(stderr);

        assert_eq!(
            diagnostic,
            "error:\n\tfile\\\\name\n\nadvice\\x0d\\x1b\\xff"
        );
    }

    #[test]
    fn nav_checkout_resolves_relative_backlink_from_admin() {
        let unique = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let scratch = std::env::var_os("BUTTER_TEST_TMPDIR")
            .or_else(|| std::env::var_os("TMPDIR"))
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        let fixture = scratch.join(format!("butter-backlink-{}-{unique}", std::process::id()));
        let admin = fixture.join("common/worktrees/id");
        let root = fixture.join("linked");
        let different = fixture.join("linked-other");
        fs::create_dir_all(&admin).unwrap();
        fs::create_dir_all(&root).unwrap();
        fs::create_dir_all(&different).unwrap();
        fs::write(admin.join("gitdir"), b"../../../linked/.git\n").unwrap();

        let actual = validate_admin_backlink(&admin).unwrap();

        assert_eq!(actual, root.canonicalize().unwrap());
        assert_ne!(actual, different.canonicalize().unwrap());
        fs::remove_dir_all(fixture).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn compares_raw_worktree_branch_bytes_without_replacement_collisions() {
        let invalid = b"refs/heads/topic\xff";
        let replacement_character = "refs/heads/topic�".as_bytes();
        assert!(has_exact_branch_ref(Some(invalid), invalid));
        assert!(!has_exact_branch_ref(Some(invalid), replacement_character));
    }

    #[test]
    fn resolves_stack_ends_and_trunk_ambiguity_from_saved_edges() {
        let state = StackState {
            trunk: "refs/heads/trunk".to_owned(),
            edges: vec![
                Edge {
                    child: "refs/heads/a".to_owned(),
                    parent: "refs/heads/trunk".to_owned(),
                    cutoff: String::new(),
                },
                Edge {
                    child: "refs/heads/b".to_owned(),
                    parent: "refs/heads/a".to_owned(),
                    cutoff: String::new(),
                },
                Edge {
                    child: "refs/heads/z".to_owned(),
                    parent: "refs/heads/trunk".to_owned(),
                    cutoff: String::new(),
                },
            ],
        };
        assert!(matches!(
            resolve_target(&state, "refs/heads/a", Direction::Top, None).unwrap(),
            Target::Branch(target) if target == "refs/heads/b"
        ));
        assert!(matches!(
            resolve_target(&state, "refs/heads/b", Direction::Bottom, None).unwrap(),
            Target::Branch(target) if target == "refs/heads/a"
        ));
        assert!(matches!(
            resolve_target(&state, "refs/heads/trunk", Direction::Up, None).unwrap(),
            Target::Ambiguous(_, roots) if roots == ["refs/heads/a", "refs/heads/z"]
        ));
    }

    #[test]
    fn displays_printable_unicode_and_escapes_terminal_controls() {
        assert_eq!(escape_ref_name("refs/heads/feature/naïve"), "feature/naïve");
        assert_eq!(
            escape_ref_name("refs/heads/topic\u{1b}[31m"),
            "topic\\u{1b}[31m"
        );
    }
}
