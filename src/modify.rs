use std::{path::Path, process::Stdio};

use crate::{
    CliResult, Diagnostic, Invocation,
    create::{self, CheckoutPreview},
    failure,
    git::{self, run_git},
    modify_args::Options,
    nav, restack, stack, store, warning,
};

pub(super) fn run(options: Options, invocation: &mut Invocation) -> CliResult<()> {
    let needs_editor = options.message.is_none() && !options.no_edit;
    let required = if options.commit {
        "a new commit requires -m <message> in non-interactive mode"
    } else {
        "amending requires -m <message> or -n in non-interactive mode"
    };
    if needs_editor && !options.dry_run && !invocation.is_interactive() {
        return Err(warning(required));
    }
    if run_git(&["rev-parse", "--is-inside-work-tree"])?.trim() != "true" {
        return Err(warning("not inside a Git working tree"));
    }
    let (common, _) = stack::get_state_paths()?;
    check_operations(&common)?;
    let branch = nav::read_current_branch()?;
    let name = nav::escape_ref_name(&branch);
    let tip = run_git(&["rev-parse", "--verify", "HEAD^{commit}"])?
        .trim()
        .to_owned();
    let plan = restack::plan_modify(&branch, &tip, options.commit)?;
    let preview = options
        .dry_run
        .then(|| CheckoutPreview::for_tip(&common, &tip, invocation.stderr()))
        .transpose()?;
    let selection = create::select_staging(
        options.stage_all,
        options.stage_update,
        preview.as_ref(),
        invocation,
    )?;
    if let Some(view) = preview {
        let color = invocation.stdout();
        let changes = view.preview_staging(selection, &tip, color)?;
        plan_commit(&tip, options.commit, !changes.is_empty(), |parent| {
            Ok(!view.staged_files(parent)?.is_empty())
        })?;
        plan.preview_preparation(invocation);
        let action = if options.commit {
            "Would commit on"
        } else {
            "Would amend"
        };
        println!("{} {name} ({tip}):", color.bold(action));
        if changes.is_empty() {
            println!("  No staged file changes.");
        }
        for file in changes.lines() {
            println!("  {file}");
        }
        if options.no_edit {
            println!("Keep the current commit message.");
        } else if needs_editor {
            println!("Use the Git editor interactively.");
            println!("Execution: {required}.");
        } else {
            println!("Use the supplied commit message.");
        }
        println!("Commit hooks and the editor are not run in preview.");
        return plan.preview(&view, invocation);
    }

    let index = create::check_live_index()?;
    if let Some(mode) = selection {
        check_operations(&common)?;
        create::run_add(mode, &branch, &tip).map_err(|e| e.inspect("git status"))?;
        invocation.completed(format!("completed staging on {name}"));
    }
    let has_changes = create::index_has_changes(&index, &tip, false)?;
    let parents = plan_commit(&tip, options.commit, has_changes, |parent| {
        create::index_has_changes(&index, parent, false)
    })?;
    let tree = run_git(&["write-tree"]).map_err(|error| error.inspect("git status"))?;
    check_operations(&common)?;
    plan.prepare(invocation)?;
    let transition = (!has_changes)
        .then(|| git::RefTransition::start(&branch, &tip))
        .transpose()?;
    commit(&options, !has_changes, &[]).map_err(|error| {
        error
            .text(format!(
                " on {name} (original tip {tip}); no replay started"
            ))
            .inspect("git status")
            .text(" and ")
            .command("git reflog")
    })?;

    let new_tip = verify_commit(&common, &branch, tree.trim(), &parents)
        .and_then(|new_tip| {
            if let Some(transition) = transition {
                transition.verify(&new_tip)?;
            }
            Ok(new_tip)
        })
        .map_err(|error| {
            failure("could not verify the commit")
                .text(format!(
                    " after Git reported success on {name} (original tip {tip}): "
                ))
                .append(error)
                .text("; no replay started")
                .inspect("git status")
                .text(" and ")
                .command("git reflog")
        })?;
    let action = if options.commit {
        "committed on"
    } else {
        "amended"
    };
    invocation.completed(format!("{action} {name} at {new_tip}"));
    plan.finish(invocation)
}

fn plan_commit(
    tip: &str,
    append: bool,
    has_changes: bool,
    differs_from: impl FnOnce(&str) -> CliResult<bool>,
) -> CliResult<String> {
    if append {
        if !has_changes {
            return Err(warning("no staged changes for a new commit")
                .text("; stage files with ")
                .command("git add <file>")
                .text(" or use -u or -a"));
        }
        return Ok(tip.to_owned());
    }
    let parents = commit_info(tip, "%P")?;
    if has_changes && parents.split_whitespace().count() == 1 && !differs_from(&parents)? {
        return Err(warning("amending would make the commit empty")
            .inspect("git status")
            .text(" and adjust the staging selection"));
    }
    Ok(parents)
}

pub(crate) fn check_operations(common: &Path) -> CliResult<()> {
    if common.join("butter-stacks.lock").exists() {
        return Err(store::locked());
    }
    create::ensure_no_operation_files()
}

pub(crate) fn commit(
    options: &Options,
    allow_empty_amend: bool,
    extra_args: &[&str],
) -> CliResult<()> {
    let mut command = git::git_command(None, &["commit", "--quiet"]);
    command.args(extra_args);
    if options.no_verify {
        command.arg("--no-verify");
    }
    if !options.commit {
        command.arg("--amend");
        if allow_empty_amend {
            command.arg("--allow-empty");
        }
    }
    if let Some(message) = &options.message {
        command.args(["-m", message]).stdin(Stdio::null());
    } else if options.no_edit {
        command.arg("--no-edit").stdin(Stdio::null());
    } else {
        command.arg("--edit");
    }
    let status = command.status().map_err(|error| {
        failure("could not run ")
            .reference("git commit")
            .detail(error)
    })?;
    if !status.success() {
        return Err(Diagnostic::failed_command("git commit"));
    }
    Ok(())
}

pub(crate) fn commit_info(tip: &str, format: &str) -> CliResult<String> {
    Ok(run_git(&[
        "--no-replace-objects",
        "show",
        "-s",
        "--no-show-signature",
        &format!("--format={format}"),
        tip,
        "--",
    ])?
    .trim()
    .to_owned())
}

fn verify_commit(common: &Path, branch: &str, tree: &str, parents: &str) -> CliResult<String> {
    check_operations(common)?;
    if nav::read_current_branch()? != branch {
        return Err(failure("checkout changed during commit"));
    }
    let actual = commit_info("HEAD", "%H %T %P")?;
    let (tip, details) = actual.split_once(' ').ok_or("missing commit details")?;
    if details != format!("{tree} {parents}").trim_end() {
        return Err(failure("unexpected commit tree or parents").text(format!(" at {tip}")));
    }
    Ok(tip.to_owned())
}
