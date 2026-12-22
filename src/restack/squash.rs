use std::{io::Write, path::Path, process::Stdio};

use super::{
    Edge, History, Result, Scope, checkout, current, failure, git, load, modify::ModifyPlan, nav,
    plan_replay, reorder, run_git, short, stack, warning,
};
use crate::{
    Invocation,
    create::CheckoutPreview,
    modify::{check_operations, commit, commit_info},
    modify_args::Options,
};

fn parse_args(args: &[String]) -> Result<Options> {
    let mut options = Options::default();
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--dry-run" if !options.dry_run => options.dry_run = true,
            "--no-verify" if !options.no_verify => options.no_verify = true,
            "-m" | "--message" | "--edit" | "-n" | "--no-edit" => {
                if options.message.is_some() || options.edit || options.no_edit {
                    return Err(warning("use only one of --message, --edit or --no-edit"));
                }
                match arg.as_str() {
                    "-n" | "--no-edit" => options.no_edit = true,
                    "--edit" => options.edit = true,
                    _ => {
                        let message = args
                            .next()
                            .filter(|value| !value.starts_with('-'))
                            .ok_or_else(|| warning(format!("missing value for {arg}")))?;
                        options.message = Some(message.clone());
                    }
                }
            }
            _ => {
                return Err(warning(format!("unexpected squash argument `{arg}`"))
                    .text("; see ")
                    .command("bs help squash"));
            }
        }
    }
    Ok(options)
}

fn check_worktrees(common: &Path, chain: &[&Edge], attached: bool) -> Result<()> {
    reorder::check_reserved_branches(common, chain)?;
    let occupied = crate::untrack::occupied_branches(attached)?;
    for edge in chain {
        if occupied.iter().any(|name| name == edge.child.as_bytes()) {
            return Err(warning(format!(
                "{} is checked out in another worktree",
                short(&edge.child)
            ))
            .inspect("git worktree list"));
        }
    }
    Ok(())
}

fn plan_squash(common: &Path) -> Result<ModifyPlan> {
    let branch = nav::read_current_branch()?;
    let state = load()?;
    if branch == state.trunk {
        return Err(warning("cannot squash trunk").inspect("bs ls"));
    }
    let chain = state.subtree(&branch);
    let layer = chain.first().ok_or_else(stack::untracked_branch)?;
    for edge in &chain {
        nav::check_switch_name(&edge.child)?;
    }
    let inspection = stack::inspect_state(&state)?;
    check_worktrees(common, &chain, true)?;
    let plan = plan_replay(&state, &chain, &inspection, History::Local, Some(&branch))?;
    plan.validate_ranges(&chain, &inspection, "squashing")?;
    Scope::descendants(&branch).verify_with_parent(&inspection, &state, Some(&layer.parent))?;
    Ok(ModifyPlan {
        branch,
        state,
        inspection,
        plan,
    })
}

fn verify_detached(expected: &str) -> Result<()> {
    let head = git::run_git_output(&["symbolic-ref", "-q", "HEAD"])?;
    if head.status.code() != Some(1)
        || run_git(&["rev-parse", "--verify", "HEAD"])?.trim() != expected
    {
        return Err(failure("checkout changed during squash"));
    }
    Ok(())
}

fn verify_state(plan: &ModifyPlan, common: &Path, attached: bool) -> Result<()> {
    check_operations(common)?;
    let chain = plan.state.subtree(&plan.branch);
    check_worktrees(common, &chain, attached)?;
    Scope::descendants(&plan.branch).verify_with_parent(
        &plan.inspection,
        &plan.state,
        Some(&chain[0].parent),
    )?;
    if stack::serialize_state(&load()?) != stack::serialize_state(&plan.prepared()) {
        return Err(failure("tracking changed during squash").inspect("bs ls --long"));
    }
    Ok(())
}

fn restore_cancelled(plan: &ModifyPlan, common: &Path, preparation: &str) -> Result<()> {
    verify_detached(preparation)?;
    verify_state(plan, common, false)?;
    // Reattach only HEAD. Never reset the index or files a hook may have edited.
    run_git(&["symbolic-ref", "HEAD", &plan.branch])?;
    Ok(())
}

fn has_ref_at(oid: &str) -> Result<bool> {
    let refs = git::run_git_output(&["for-each-ref", "--format=%(objectname)"])?;
    if !refs.status.success() || !refs.stderr.is_empty() {
        return Err(failure("cannot check squash preparation refs").stderr(&refs.stderr));
    }
    Ok(refs
        .stdout
        .split(|&b| b == b'\n')
        .any(|line| line == oid.as_bytes()))
}

fn prepare_amend(oldest: &str) -> Result<String> {
    if !has_ref_at(oldest)? {
        return Ok(oldest.to_owned());
    }
    // Change only the committer, retaining the original author, encoding and message bytes.
    let mut raw = git::run_git_output(&["cat-file", "commit", oldest])?;
    if !raw.status.success() {
        return Err(failure("cannot read oldest commit").stderr(&raw.stderr));
    }
    let marker = b"\ncommitter ";
    let offset = raw
        .stdout
        .windows(marker.len())
        .position(|bytes| bytes == marker)
        .ok_or("missing committer in oldest commit")?
        + marker.len();
    raw.stdout.splice(
        offset..offset,
        b"Butter Stacks preparation ".iter().copied(),
    );
    let mut child = git::git_command(None, &["hash-object", "-w", "-t", "commit", "--stdin"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| failure("cannot prepare squash").detail(error))?;
    let sent = child.stdin.take().unwrap().write_all(&raw.stdout);
    let output = child
        .wait_with_output()
        .map_err(|error| failure("cannot prepare squash").detail(error))?;
    if sent.is_err() || !output.status.success() {
        return Err(failure("cannot prepare squash").stderr(&output.stderr));
    }
    Ok(git::decode_stdout(output.stdout)?.trim().to_owned())
}

fn amend_detached<'a>(preparation: &'a str, options: &Options) -> Result<git::RefTransition<'a>> {
    // Git's expected-old check must fail if a hook reattaches HEAD to an existing ref.
    verify_detached(preparation)?;
    if has_ref_at(preparation)? {
        return Err(failure("a ref points at the squash preparation commit"));
    }
    let transition = git::RefTransition::start("HEAD", preparation)?;
    let cleanup: &[&str] = if options.no_edit {
        &["--cleanup=verbatim"]
    } else {
        &[]
    };
    commit(options, true, cleanup)?;
    Ok(transition)
}

fn publish(
    plan: &mut ModifyPlan,
    common: &Path,
    tree: &str,
    oldest: &str,
    options: &Options,
) -> Result<String> {
    let branch = &plan.branch;
    let original = &plan.inspection.tips[branch].oid;
    let base = &plan.plan.rewrites[branch];
    let author = commit_info(oldest, "%an <%ae> %at")?;
    let preparation = prepare_amend(oldest)?;
    run_git(&["update-ref", "--no-deref", "HEAD", &preparation, original])?;
    let transition =
        amend_detached(&preparation, options).map_err(|error| {
            match restore_cancelled(plan, common, &preparation) {
                Ok(()) => error.text(format!("; restored checkout of {}", short(branch))),
                Err(restore) => error.text("; could not restore checkout: ").append(restore),
            }
        })?;
    let actual = commit_info("HEAD", "%H %T %P %an <%ae> %at")?;
    let (tip, details) = actual.split_once(' ').ok_or("missing commit details")?;
    if details != format!("{tree} {base} {author}") {
        return Err(failure("unexpected squash tree, parent or author").text(format!(" at {tip}")));
    }
    transition.verify(tip)?;
    if run_git(&["write-tree"])?.trim() != tree {
        return Err(failure("index changed during squash"));
    }
    checkout::require_clean()?;
    verify_state(plan, common, false)?;
    verify_detached(tip)?;
    run_git(&[
        "update-ref",
        "--no-deref",
        "-m",
        "bs squash",
        branch,
        tip,
        original,
    ])?;
    plan.inspection.tips.get_mut(branch).unwrap().oid = tip.into();
    Ok(tip.into())
}

fn reattach(plan: &ModifyPlan, common: &Path, tip: &str) -> Result<()> {
    let branch = &plan.branch;
    verify_detached(tip)?;
    run_git(&["symbolic-ref", "HEAD", branch])?;
    checkout::require_clean()?;
    verify_state(plan, common, true)?;
    if current()? != *branch {
        return Err(failure("checkout changed after squash"));
    }
    Ok(())
}

pub(crate) fn run(args: &[String], invocation: &mut Invocation) -> Result<()> {
    let options = parse_args(args)?;
    let needs_editor = options.message.is_none() && !options.no_edit;
    if needs_editor && !options.dry_run && !invocation.is_interactive() {
        return Err(warning(
            "squashing requires -m <message> or -n in non-interactive mode",
        ));
    }
    let (common, _) = stack::get_state_paths()?;
    super::check_history_overlays(&common)?;
    check_operations(&common)?;
    let view = options
        .dry_run
        .then(|| CheckoutPreview::current(invocation.stderr()))
        .transpose()?;
    checkout::check_clean(view.as_ref())?;
    let mut plan = plan_squash(&common)?;
    let branch = plan.branch.clone();
    let name = short(&branch);
    let original = plan.inspection.tips[&branch].oid.clone();
    let base = &plan.plan.rewrites[&branch];
    let range = format!("{base}..{original}");
    let commits = run_git(&[
        "--no-replace-objects",
        "rev-list",
        "--reverse",
        &range,
        "--",
    ])?;
    let mut lines = commits.lines();
    let oldest = lines
        .next()
        .filter(|_| lines.next().is_some())
        .ok_or_else(|| {
            warning(format!("need at least two commits on {name}")).inspect("bs ls --long")
        })?;
    if let Some(view) = view {
        plan.preview_preparation(invocation);
        let message = if needs_editor {
            "edit the oldest message (non-interactive execution requires -m or -n)"
        } else if options.no_edit {
            "keep the oldest message"
        } else {
            "use the supplied message"
        };
        println!(
            "{} {name} {range} into one commit and {message}.",
            invocation.stdout().bold("Would squash")
        );
        println!("Commit hooks and the editor are not run in preview.");
        return plan.preview(&view, invocation);
    }
    for edge in Scope::descendants(&branch).edges(&plan.state) {
        let tip = &plan.inspection.tips[&edge.child].oid;
        checkout::protect_files(tip, Some((&plan.plan.rewrites[&edge.child], tip)))?;
    }
    crate::create::check_live_index()?;
    let tree = commit_info(&original, "%T")?;
    plan.prepare(invocation)?;
    let tip = publish(&mut plan, &common, &tree, oldest, &options).map_err(|error| {
        error
            .text(format!(
                "; stopped squashing {name} (original tip {original}); no descendant replay started"
            ))
            .inspect("git status")
            .text(" and ")
            .command("git reflog")
            .text("; save any detached commit and local changes before returning with ")
            .command(format!("git switch {}", nav::bash_quote(name)))
    })?;
    invocation.completed(format!(
        "squashed {name} at {tip} (original tip {original})"
    ));
    reattach(&plan, &common, &tip).map_err(|error| {
        error.text(format!("; {name} was updated to {tip}, but checkout verification failed; no descendant replay started"))
            .inspect("git status").text(" and ").command("git reflog")
            .text("; save local changes before returning with ")
            .command(format!("git switch {}", nav::bash_quote(name)))
            .text(" and running ").command("bs restack")
            .text(" (may also restack ancestors)")
    })?;
    let state = plan.prepared();
    plan.finish_verified(state, invocation)
}
