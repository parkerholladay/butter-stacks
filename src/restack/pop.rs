use super::{Result, failure, fs, git, nav, reorder, run_git, short, stack, store, warning};
use crate::{Invocation, create, git::BranchTip, terminal::Color, untrack};
use std::path::Path;

const LOCK: &str = "butter-stacks.lock";

struct Pop {
    leaf: BranchTip,
    parent: BranchTip,
    metadata: String,
}

fn plan_pop(common: &Path, before: &[u8], warnings: Color) -> Result<Pop> {
    let mut state = stack::parse_state(before)?;
    stack::validate_graph(&state)?;
    create::ensure_no_operation_files()?;
    let current = nav::read_current_branch()?;
    if current == state.trunk {
        return Err(warning("cannot pop trunk").inspect("bs ls"));
    }
    let index = state
        .edges
        .iter()
        .position(|edge| edge.child == current)
        .ok_or_else(stack::untracked_branch)?;
    if !state.children(&current).is_empty() {
        return Err(warning("cannot pop a branch with saved children").inspect("bs ls"));
    }
    let edge = state.edges.remove(index);
    super::check_history_overlays(common)?;
    let lookup =
        |name: &str| git::lookup_local(common, name)?.ok_or_else(|| stack::missing_branch(name));
    let leaf = lookup(&edge.child)?;
    let parent = lookup(&edge.parent)?;
    if parent.oid != edge.cutoff {
        return Err(warning("parent moved since the saved cutoff")
            .text("; run ")
            .command("bs restack")
            .text(" first"));
    }
    if !git::is_ancestor(&parent.oid, &leaf.oid)? {
        return Err(stack::stale_cutoff(&current).inspect("bs ls --long"));
    }
    create::CheckoutPreview::check_index(common, &leaf.oid, warnings)?;
    let plan = Pop {
        leaf,
        parent,
        metadata: stack::serialize_state(&state),
    };
    plan.check_worktrees(common)?;
    Ok(plan)
}

impl Pop {
    fn check_worktrees(&self, common: &Path) -> Result<()> {
        let names = [self.leaf.reference.as_str(), self.parent.reference.as_str()];
        reorder::check_reserved_names(common, names)?;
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
        Ok(())
    }

    fn recovery_command(&self) -> String {
        let name = short(&self.leaf.reference);
        if name == "HEAD" || name.starts_with('-') {
            return format!(
                "git update-ref --no-deref {} {} ''",
                nav::bash_quote(&self.leaf.reference),
                self.leaf.oid
            );
        }
        format!("git branch -- {} {}", nav::bash_quote(name), self.leaf.oid)
    }

    fn has_recovery_tip(&self) -> bool {
        // Walking an empty HEAD log can fall back to the branch we're deleting.
        let path = run_git(&["rev-parse", "--git-path", "logs/HEAD"]);
        if !path.is_ok_and(|path| {
            fs::metadata(path.trim_end_matches(['\r', '\n']))
                .is_ok_and(|log| log.is_file() && log.len() > 0)
        }) {
            return false;
        }
        let recent =
            git::run_git_output(&["rev-list", "--walk-reflogs", "--max-count=2", "HEAD", "--"]);
        recent.is_ok_and(|log| {
            log.status.success()
                && log.stderr.is_empty()
                && String::from_utf8_lossy(&log.stdout)
                    .lines()
                    .any(|oid| oid == self.leaf.oid)
        })
    }

    fn check_recovery(&self, color: Color) {
        if !self.has_recovery_tip() {
            let message = warning("HEAD reflog recovery is uncertain")
                .text("; unreachable commits may be pruned. To restore the branch after deletion, run ")
                .command(self.recovery_command());
            eprintln!("{}", message.report(color));
        }
    }

    fn preview(&self, color: Color) {
        let leaf = short(&self.leaf.reference);
        println!(
            "{}: ref locks and hook outcomes are not guaranteed.",
            color.bold("Dry run")
        );
        println!(
            "{} to {} at {} without changing the index or files",
            color.bold("Would switch"),
            short(&self.parent.reference),
            self.parent.oid
        );
        println!("{} {leaf}", color.bold("Would untrack"));
        println!(
            "{} {leaf} locally at {}",
            color.bold("Would delete"),
            self.leaf.oid
        );
    }

    fn execute(
        &self,
        common: &Path,
        file: &Path,
        before: &[u8],
        invocation: &mut Invocation,
    ) -> Result<()> {
        let leaf = short(&self.leaf.reference);
        let parent = short(&self.parent.reference);
        let verify = || {
            if super::current()? != self.parent.reference {
                return Err(failure("HEAD changed during pop"));
            }
            Ok(())
        };
        run_git(&[
            "symbolic-ref",
            "-m",
            &format!("bs pop: {leaf} to {parent}"),
            "HEAD",
            &self.parent.reference,
        ])?;
        invocation.completed(format_args!(
            "Switched to {parent} without changing the index or files"
        ));
        self.check_worktrees(common)?;
        store::transact(
            common,
            file,
            LOCK,
            Some(before),
            self.metadata.as_bytes(),
            invocation.stderr(),
            verify,
        )?;
        invocation.completed(format_args!("Untracked {leaf}"));
        self.check_recovery(invocation.stderr());
        git::delete_branch(&self.leaf, &self.parent)?;
        invocation.completed(format_args!("Deleted {leaf} locally at {}", self.leaf.oid));
        Ok(())
    }
}

pub(crate) fn run(dry_run: bool, invocation: &mut Invocation) -> Result<()> {
    let (common, file) = stack::get_state_paths()?;
    if common.join(LOCK).try_exists().map_err(|e| e.to_string())? {
        return Err(store::locked());
    }
    let before = fs::read(&file).map_err(stack::read_error)?;
    let plan = plan_pop(&common, &before, invocation.stderr())?;
    if dry_run {
        plan.check_recovery(invocation.stderr());
        plan.preview(invocation.stdout());
        return Ok(());
    }
    plan.execute(&common, &file, &before, invocation)
        .map_err(|error| {
            error
                .text(format!(
                    "\nOriginal tip: {} {}. Do not repeat ",
                    short(&plan.leaf.reference),
                    plan.leaf.oid
                ))
                .command("bs pop")
                .text(". Check ")
                .command("git status")
                .text(" and ")
                .command("bs ls --long")
                .text(". If the branch is missing, restore it with ")
                .command(plan.recovery_command())
                .text(". If it is present but untracked, review ")
                .command("bs help track")
                .text(" before restoring tracking.")
        })
}
