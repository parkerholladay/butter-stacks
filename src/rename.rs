use crate::{
    CliResult as Result, Diagnostic, Invocation, create, failure, git, nav, restack,
    stack::{self, StackState},
    store,
    submit::{Publication, read_publications},
    terminal::{Color, prompt_color},
    untrack, warning,
};
use std::{fs, path::Path};

const LOCK: &str = "butter-stacks.lock";

#[derive(Default)]
pub(super) struct Options<'a> {
    pub name: Option<&'a str>,
    pub force: bool,
    pub dry_run: bool,
}

pub(super) fn parse_args(args: &[String]) -> Result<Options<'_>> {
    let mut options = Options::default();
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-f" | "--force" if !options.force => options.force = true,
            "--dry-run" if !options.dry_run => options.dry_run = true,
            "--" if options.name.is_none() && args.len() == 1 => {
                options.name = args.next().map(String::as_str);
            }
            name if !name.starts_with('-') && options.name.is_none() => options.name = Some(name),
            _ => {
                return Err(Diagnostic::usage(
                    "bs rename [<new-name>] [-f|--force] [--dry-run]",
                ));
            }
        }
    }
    Ok(options)
}

fn prompt(old: &str, invocation: &Invocation) -> Result<String> {
    if !invocation.is_interactive() {
        return Err(warning("provide a new name")
            .text("; use ")
            .command("bs rename <new-name>"));
    }
    inquire::Text::new("New branch name:")
        .with_initial_value(old)
        .with_render_config(prompt_color(invocation.stderr()).picker_config())
        .prompt()
        .map_err(|error| match error {
            inquire::InquireError::OperationCanceled
            | inquire::InquireError::OperationInterrupted => Diagnostic::cancelled("rename"),
            _ => failure("could not prompt for a branch name").detail(error),
        })
}

fn short(reference: &str) -> &str {
    reference.strip_prefix("refs/heads/").unwrap()
}

pub(super) fn read_source(common: &Path, state: &StackState) -> Result<git::BranchTip> {
    let current = nav::read_current_branch()?;
    let tip =
        git::lookup_local(common, &current)?.ok_or_else(|| stack::missing_branch(&current))?;
    validate_source(state, &current, tip.oid.len())?;
    Ok(tip)
}

fn validate_source(state: &StackState, current: &str, oid_length: usize) -> Result<()> {
    stack::validate_graph(state)?;
    // The graph covers every parent. Check saved names without a Git process per edge.
    for name in std::iter::once(&state.trunk).chain(state.edges.iter().map(|e| &e.child)) {
        if name.contains("..")
            || name.contains("@{")
            || name.ends_with('.')
            || name
                .bytes()
                .any(|b| b.is_ascii_control() || b" ~^:?*[\\".contains(&b))
            || name
                .split('/')
                .any(|part| part.is_empty() || part.starts_with('.') || part.ends_with(".lock"))
        {
            return Err(failure(
                "malformed tracked stacks metadata: invalid local branch name",
            ));
        }
    }
    for edge in &state.edges {
        stack::validate_oid(&edge.cutoff, oid_length)?;
    }
    if current == state.trunk {
        return Err(warning("cannot rename trunk").inspect("bs ls"));
    }
    if !state.edges.iter().any(|edge| edge.child == current) {
        return Err(stack::untracked_branch());
    }
    Ok(())
}

fn relink(state: &StackState, old: &str, new: &str) -> Result<String> {
    if state.trunk == new || state.edges.iter().any(|edge| edge.child == new) {
        return Err(
            warning(format!("{} is already saved in the stack", short(new))).inspect("bs ls"),
        );
    }
    let mut updated = state.clone();
    for edge in &mut updated.edges {
        for name in [&mut edge.child, &mut edge.parent] {
            if name == old {
                new.clone_into(name);
            }
        }
    }
    updated.edges.sort_unstable_by(|a, b| a.child.cmp(&b.child));
    Ok(stack::serialize_state(&updated))
}

fn conflicts(existing: &str, old: &str, new: &str) -> bool {
    let nested = |a: &str, b: &str| a.strip_prefix(b).is_some_and(|tail| tail.starts_with('/'));
    existing != old && (existing == new || nested(existing, new) || nested(new, existing))
}

// for-each-ref omits dangling symrefs. Inspect only the proposed loose ref's
// ancestors and subtree, without following symlinks or counting the moving ref.
fn has_loose_conflict(common: &Path, old: &str, new: &str) -> std::io::Result<bool> {
    let source = common.join(old);
    let mut path = common.join("refs/heads");
    for part in short(new).split('/') {
        path.push(part);
        match fs::symlink_metadata(&path) {
            Ok(entry) if entry.is_dir() => {}
            Ok(_) => return Ok(path != source),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(error) => return Err(error),
        }
    }
    let mut pending = vec![path];
    while let Some(dir) = pending.pop() {
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            if entry.file_type()?.is_dir() {
                pending.push(entry.path());
            } else if entry.path() != source {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

fn has_reftable_conflict(old: &str, new: &str) -> Result<bool> {
    // Unlike for-each-ref, the read-only replacement listing includes dangling symrefs.
    let output = git::git_command(
        None,
        &[
            "--no-replace-objects",
            "replace",
            "--list",
            "--format=short",
        ],
    )
    .env("GIT_REPLACE_REF_BASE", "refs/heads/")
    .output()
    .map_err(|e| failure("cannot inspect local branch namespace").detail(e))?;
    if !output.status.success() {
        return Err(failure("cannot inspect local branch namespace").stderr(&output.stderr));
    }
    let names = git::decode_stdout(output.stdout)?;
    if !names.lines().any(|name| name == old) {
        return Err(failure("current branch missing from local branch listing"));
    }
    Ok(names.lines().any(|name| conflicts(name, old, new)))
}

fn check_available(common: &Path, old: &str, new: &str) -> Result<()> {
    let names = [old, new];
    create::ensure_no_operation_files()?;
    restack::reorder::check_reserved_names(common, names)?;
    let occupied = untrack::occupied_branches(true)?;
    for name in names {
        if occupied.iter().any(|branch| branch == name.as_bytes()) {
            return Err(warning(format!(
                "{} is checked out in another worktree",
                short(name)
            ))
            .inspect("git worktree list"));
        }
    }
    // Reftable uses a placeholder file at refs/heads. Older Git only has loose/packed refs.
    let uses_reftable = common.join("refs/heads").is_file()
        && git::run_git(&["rev-parse", "--show-ref-format"])?.trim_end() == "reftable";
    let has_conflict = if uses_reftable {
        has_reftable_conflict(short(old), short(new))?
    } else {
        let refs = git::run_git(&["for-each-ref", "--format=%(refname)", "refs/heads"])?;
        refs.lines().any(|r| conflicts(r, old, new))
            || has_loose_conflict(common, old, new)
                .map_err(|e| failure("cannot inspect local branch namespace").detail(e))?
    };
    if has_conflict || git::lookup_local(common, new)?.is_some() {
        return Err(warning(format!(
            "{} conflicts with an existing local branch",
            short(new)
        )));
    }
    Ok(())
}

#[derive(Default, PartialEq, Eq)]
struct Settings {
    entries: Vec<(String, String)>,
    upstream: String,
}

fn branch_settings(config: &str, name: &str) -> Vec<(String, String)> {
    config
        .split_terminator('\0')
        .filter_map(|entry| {
            let (key, value) = entry.split_once('\n').unwrap_or((entry, ""));
            let (branch, field) = key.strip_prefix("branch.")?.rsplit_once('.')?;
            (branch == name).then(|| (field.to_owned(), value.to_owned()))
        })
        .collect()
}

fn read_config(args: &[&str]) -> Result<String> {
    let result = git::run_git_output(args)?;
    if !result.status.success() || !result.stderr.is_empty() {
        return Err(failure("cannot inspect Git branch settings"));
    }
    git::decode_stdout(result.stdout)
}

fn inspect_settings(source: &str, destination: &str) -> Result<Settings> {
    let output = git::run_git(&[
        "for-each-ref",
        "--format=%(upstream)",
        &format!("refs/heads/{source}"),
    ])?;
    let mut lines = output.lines();
    let (Some(upstream), None) = (lines.next(), lines.next()) else {
        return Err(failure("could not determine Git upstream"));
    };
    let config = read_config(&["config", "--null", "--list"])?;
    if !branch_settings(&config, destination).is_empty() {
        return Err(
            warning(format!("Git settings already exist for `{destination}`"))
                .text("; inspect branch settings with ")
                .command("git config --list")
                .text(" or choose another name"),
        );
    }
    let entries = branch_settings(&config, source);
    // branch -m rewrites the common config, not includes or config.worktree.
    if !entries.is_empty() {
        let local = read_config(&["config", "--null", "--list", "--local", "--no-includes"])?;
        if branch_settings(&local, source) != entries {
            return Err(
                warning(format!("Git cannot move all settings for `{source}`"))
                    .text("; inspect their origins with ")
                    .command("git config --show-origin --list")
                    .text(" and move the branch settings into the repository config first"),
            );
        }
    }
    Ok(Settings {
        entries,
        upstream: upstream.to_owned(),
    })
}

fn check_publications(
    names: [&str; 2],
    publications: [Publication; 2],
    settings: &Settings,
    options: &Options,
) -> Result<Option<Diagnostic>> {
    let mut messages = Vec::new();
    if publications.contains(&Publication::Unusable) {
        messages.push("Cannot verify cached PR information.".to_owned());
    }
    for (name, publication) in names.into_iter().zip(publications) {
        match publication {
            Publication::Open(number) => {
                messages.push(format!("{name}: PR #{number} last seen open."))
            }
            Publication::Pushed => messages.push(format!("{name}: previously pushed.")),
            _ => {}
        }
    }
    if !settings.upstream.is_empty() {
        let upstream = settings
            .upstream
            .strip_prefix("refs/remotes/")
            .unwrap_or(&settings.upstream);
        messages.push(format!("Current Git upstream: {upstream}."));
    } else if settings.entries.iter().any(|(key, _)| key == "merge") {
        messages.push("Git has upstream settings but no tracking ref mapping.".to_owned());
    }
    if messages.is_empty() {
        return Ok(None);
    }
    let mut notice = warning("local rename only").detail(messages.join(" "))
        .text(" Remote branches and PRs stay put. The next submit may create a PR or update one for the destination; preview with ")
        .command("bs submit --dry-run");
    if !options.force
        && publications
            .iter()
            .any(|p| matches!(p, Publication::Open(_)))
    {
        notice = notice.text(". Execution requires --force to acknowledge the cached PR.");
        if !options.dry_run {
            return Err(notice);
        }
    }
    Ok(Some(notice))
}

struct Rename<'a> {
    common: &'a Path,
    old: &'a str,
    new: &'a str,
    oid: &'a str,
    settings: Settings,
    metadata: String,
}

impl Rename<'_> {
    fn check_attached(&self, expected: &str) -> Result<()> {
        if nav::read_current_branch()? != expected
            || !git::lookup_local(self.common, expected)?.is_some_and(|tip| tip.oid == self.oid)
        {
            return Err(failure("HEAD or branch tip changed during rename"));
        }
        Ok(())
    }

    fn verify_move(&self) -> Result<()> {
        self.check_attached(self.new)?;
        if git::lookup_local(self.common, self.old)?.is_some() {
            return Err(failure("old branch still exists"));
        }
        if !inspect_settings(short(self.new), short(self.old))
            .is_ok_and(|current| current == self.settings)
        {
            return Err(failure(
                "could not confirm branch settings and upstream after rename",
            ));
        }
        Ok(())
    }

    fn guard(&self, trunk: &str, options: &Options) -> Result<Option<Diagnostic>> {
        let names = [self.old, self.new];
        let publications = read_publications(self.common, trunk, names);
        check_publications(names.map(short), publications, &self.settings, options)
    }

    fn preview(&self, color: Color) {
        println!(
            "{} {} to {} locally at {}",
            color.bold("Would rename"),
            short(self.old),
            short(self.new),
            self.oid
        );
        println!(
            "{} stack metadata and saved children without changing replay cutoffs",
            color.bold("Would relink")
        );
        println!("Cannot verify live PRs or guarantee Git and metadata writes.");
    }

    fn recover(&self, error: Diagnostic, file: &Path, before: &[u8]) -> Diagnostic {
        let metadata = fs::read(file).ok();
        let unchanged = metadata.as_deref() == Some(before);
        let moved = self.verify_move().is_ok();
        let mut report = error.text(format!(
            "\nOriginal tip: {} {}. ",
            short(self.old),
            self.oid
        ));
        if moved {
            report = report.text(format!("Git renamed the branch to {}. ", short(self.new)));
        } else if let Ok(head) = nav::read_current_branch() {
            report = report.text(format!("HEAD points to {head}. "));
        }
        if unchanged {
            report = report.text("Stack metadata is unchanged. ");
        }
        if can_reverse(moved, unchanged, short(self.old)) {
            return report
                .text("After checking refs and config, restore the original name with ")
                .command(format!(
                    "git branch -m -- {}",
                    nav::bash_quote(short(self.old))
                ));
        }
        report
            .text("Rename state uncertain; stop and inspect ")
            .command("git status")
            .text(", ")
            .command("git branch -vv")
            .text(", ")
            .command("git reflog")
            .text(" and ")
            .command("bs ls")
    }
}

fn can_reverse(moved: bool, unchanged: bool, old: &str) -> bool {
    moved && unchanged && old != "HEAD" && !old.starts_with('-')
}

pub(super) fn run(args: &[String], invocation: &Invocation) -> Result<()> {
    let options = parse_args(args)?;
    git::require_supported_version()?;
    let (file, before, state) = nav::read_metadata()?;
    let common = file.parent().unwrap();
    let git::BranchTip {
        reference: old,
        oid,
    } = read_source(common, &state)?;
    let name = match options.name {
        Some(name) => name.to_owned(),
        None => {
            let name = prompt(short(&old), invocation)?;
            nav::revalidate_selection(&file, &before, &old)?;
            name
        }
    };
    if name == short(&old) {
        let message = format!("Already on {name}; no changes");
        if options.dry_run {
            println!("{message}");
        } else {
            invocation.status(message);
        }
        return Ok(());
    }
    let validated = git::run_git_output(&["check-ref-format", "--branch", &name])?;
    if !validated.status.success() || validated.stdout != format!("{name}\n").as_bytes() {
        return Err(git::invalid_branch(&name));
    }
    if common.join(LOCK).try_exists().map_err(|e| e.to_string())? {
        return Err(store::locked());
    }
    let new = format!("refs/heads/{name}");
    let plan = Rename {
        common,
        old: &old,
        new: &new,
        oid: &oid,
        metadata: relink(&state, &old, &new)?,
        settings: inspect_settings(short(&old), &name)?,
    };
    check_available(common, &old, &new)?;
    let color = invocation.stderr();
    let notice = plan.guard(&state.trunk, &options)?;
    if options.dry_run {
        if let Some(notice) = notice {
            eprintln!("{}", notice.report(color));
        }
        plan.preview(invocation.stdout());
        return Ok(());
    }
    let mut attempted = false;
    let rename = || {
        plan.check_attached(&old)?;
        check_available(common, &old, &new)?;
        if let Some(notice) = plan.guard(&state.trunk, &options)? {
            eprintln!("{}", notice.report(color));
        }
        if inspect_settings(short(&old), &name)? != plan.settings {
            return Err(failure("Git branch settings changed during rename"));
        }
        attempted = true;
        git::run_git(&["branch", "-m", "--", &name])?;
        plan.verify_move()?;
        if fs::read(&file).map_err(stack::read_error)? != before {
            return Err(failure("stack metadata changed during rename"));
        }
        Ok(())
    };
    store::replace(
        common,
        &file,
        LOCK,
        Some(&before),
        plan.metadata.as_bytes(),
        color,
        (|| Ok(()), rename),
    )
    .map_err(|error| {
        if attempted {
            plan.recover(error, &file, &before)
        } else {
            error
        }
    })?;
    invocation.status(format!(
        "Renamed {} to {name} and updated stack links",
        short(&old)
    ));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_only_one_name_and_distinct_flags() {
        let args = ["--dry-run", "-f", "--", "help"].map(String::from);

        let options = parse_args(&args).unwrap();

        assert!(options.dry_run && options.force);
        assert_eq!(options.name, Some("help"));
        assert!(parse_args(&[]).unwrap().name.is_none());
        for invalid in [
            "--",
            "a b",
            "a -- b",
            "-- a -f",
            "-f --force",
            "--dry-run --dry-run",
            "--source x",
            "-ff",
        ] {
            let args = invalid
                .split_whitespace()
                .map(String::from)
                .collect::<Vec<_>>();
            assert!(parse_args(&args).is_err(), "{invalid}");
        }
    }

    #[test]
    fn sorts_relinked_rows_preserving_missing_children_and_unrelated_links() {
        let input = "butter-stacks-v0\nrefs/heads/t\nrefs/heads/a\trefs/heads/t\t1111\nrefs/heads/aa\trefs/heads/t\t2222\nrefs/heads/b\trefs/heads/a\t3333\n";
        let state = stack::parse_state(input.as_bytes()).unwrap();
        let old = "refs/heads/a";

        let saved = relink(&state, old, "refs/heads/z").unwrap();

        assert_eq!(
            saved,
            "butter-stacks-v0\nrefs/heads/t\nrefs/heads/aa\trefs/heads/t\t2222\nrefs/heads/b\trefs/heads/z\t3333\nrefs/heads/z\trefs/heads/t\t1111\n"
        );
        assert!(validate_source(&state, old, 4).is_ok());
        assert!(validate_source(&state, old, 40).is_err());
        for invalid in ["refs/heads/t", "refs/heads/untracked"] {
            assert!(validate_source(&state, invalid, 4).is_err());
        }
        for saved in ["refs/heads/b", "refs/heads/t"] {
            assert!(relink(&state, old, saved).is_err());
        }
    }

    #[test]
    fn checks_ref_namespaces_except_the_ref_being_moved() {
        assert!(conflicts("a/b", "old", "a"));
        assert!(conflicts("a", "old", "a/b"));
        assert!(conflicts("a", "old", "a"));
        assert!(!conflicts("a", "a", "a/b"));
        assert!(!conflicts("a/b", "a/b", "a"));
        assert!(!conflicts("abc", "old", "a"));
    }

    #[test]
    fn matches_config_subsections_exactly_and_warns_for_upstream_alone() {
        let config = "branch.api.v2.merge\nrefs/heads/topic\0branch.api.v2.remote\nfork\0branch.API.v2.test\0branch.api.v2.extra.x\nvalue\0";

        let settings = Settings {
            entries: branch_settings(config, "api.v2"),
            upstream: "refs/remotes/fork/topic".to_owned(),
        };
        let notice = check_publications(
            ["api.v2", "new"],
            [Publication::Unknown; 2],
            &settings,
            &Options::default(),
        )
        .unwrap();

        assert_eq!(settings.entries.len(), 2);
        assert!(branch_settings(config, "api").is_empty());
        assert_eq!(branch_settings(config, "API.v2").len(), 1);
        assert!(notice.unwrap().to_string().contains("fork/topic"));
    }

    #[test]
    fn requires_acknowledgement_only_for_open_prs_on_either_name() {
        use Publication::*;
        let guard = |pair| {
            check_publications(
                ["old", "new"],
                pair,
                &Settings::default(),
                &Options::default(),
            )
        };

        assert!(guard([Unknown, Unknown]).unwrap().is_none());
        assert!(guard([Pushed, Unknown]).unwrap().is_some());
        assert!(guard([Unknown, Unusable]).unwrap().is_some());
        assert!(guard([Open(1), Unknown]).is_err());
        assert!(guard([Pushed, Open(2)]).is_err());
        assert!(guard([Open(1), Open(2)]).is_err());
    }

    #[test]
    fn suggests_inverse_only_for_a_confirmed_move_and_unchanged_stack() {
        assert!(can_reverse(true, true, "old"));
        assert!(!can_reverse(false, true, "old"));
        assert!(!can_reverse(true, false, "old"));
        assert!(!can_reverse(true, true, "HEAD"));
        assert!(!can_reverse(true, true, "-old"));
    }
}
