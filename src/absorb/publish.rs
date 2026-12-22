use std::collections::BTreeSet;

use super::{
    Edge, Invocation, Plan, Result, Snapshot, StageSelection, create, failure, fs,
    git::{self, PreviewRepo},
    modify, replay, restack, short, stack, warning,
};
use crate::{Diagnostic, store};

impl Plan {
    fn transfer(&self, repo: &PreviewRepo, snapshot: &Snapshot) -> Result<()> {
        replay::restore_alternates(repo)?;
        let mut revisions = String::new();
        for (name, tip) in &self.tips {
            revisions.push_str(&format!("{tip}\n^{}\n", snapshot.tip(name)));
        }
        let pack = replay::send(
            repo.command(&["pack-objects", "--stdout", "--revs", "--quiet"]),
            revisions.as_bytes(),
        )?;
        replay::send(git::git_command(None, &["unpack-objects", "-q"]), &pack)?;
        Ok(())
    }

    fn update_refs(&self, snapshot: &Snapshot, edges: &[&Edge]) -> Result<()> {
        let mut transaction = String::from("start\n");
        let names = edges
            .iter()
            .flat_map(|edge| [&edge.child, &edge.parent])
            .collect::<BTreeSet<_>>();
        for name in &names {
            let old = snapshot.tip(name);
            let new = self.tips.get(*name).map_or(old, String::as_str);
            transaction.push_str(&format!("update {name} {new} {old}\n"));
        }
        transaction.push_str("prepare\ncommit\n");
        replay::send(
            git::git_command(
                None,
                &["update-ref", "--no-deref", "--stdin", "-m", "bs absorb"],
            ),
            transaction.as_bytes(),
        )?;
        let direct = restack::direct_tips(&["refs/heads/"])?;
        for name in names {
            let expected = self
                .tips
                .get(name)
                .map_or(snapshot.tip(name), String::as_str);
            if direct.get(name).map(String::as_str) != Some(expected) {
                return Err(failure(format!(
                    "branch changed during publication: {}",
                    short(name)
                )));
            }
        }
        if fs::read(&snapshot.file).map_err(stack::read_error)? != snapshot.metadata {
            return Err(failure("tracking changed during ref publication"));
        }
        Ok(())
    }

    fn recovery(&self, snapshot: &Snapshot) -> Diagnostic {
        let mut error = failure("absorb publication not confirmed")
            .inspect("git status")
            .text(", ")
            .command("git branch -vv")
            .text(" and ")
            .command("bs ls --long")
            .text(" before retrying. Original → planned tips and cutoffs:");
        for edge in &snapshot.state.edges {
            if let Some(base) = self.cutoffs.get(&edge.child) {
                let old = snapshot.tip(&edge.child);
                let new = self.tips.get(&edge.child).map_or(old, String::as_str);
                error = error.text(format!(
                    "\n  {}: {old} → {new}; cutoff {} → {base}",
                    short(&edge.child),
                    edge.cutoff
                ));
            }
        }
        error
    }

    pub(super) fn publish(
        &self,
        snapshot: &Snapshot,
        affected: &[&Edge],
        repo: &PreviewRepo,
        selection: Option<StageSelection>,
        staged: &str,
        invocation: &mut Invocation,
    ) -> Result<()> {
        let mut edges = snapshot.state.path(&snapshot.branch);
        edges.extend_from_slice(affected);
        let verify = || {
            create::ensure_no_operation_files()?;
            restack::check_history_overlays(&snapshot.common)?;
            restack::fold::check_worktrees(&snapshot.common, affected)?;
            snapshot.check_refs(&edges)?;
            if fs::read(&snapshot.file).map_err(stack::read_error)? != snapshot.metadata {
                return Err(warning("tracking changed during absorb").inspect("bs ls --long"));
            }
            Ok(())
        };
        modify::check_operations(&snapshot.common)?;
        verify()?;
        if create::snapshot_index()? != snapshot.index {
            return Err(warning("staging changed during absorb").inspect("git status"));
        }
        if let Some(mode) = selection {
            let tip = snapshot.tip(&snapshot.branch);
            let current =
                create::CheckoutPreview::for_tip(&snapshot.common, tip, invocation.stderr())?;
            current.stage_changes(mode)?;
            replay::isolate(&current.repo, &[])?;
            if replay::read_text(&current.repo, &["write-tree"])? != staged {
                return Err(
                    warning("selected changes no longer match the plan").inspect("git status")
                );
            }
            create::run_add(mode, &snapshot.branch, tip).map_err(|e| e.inspect("git status"))?;
            invocation.completed(format!("completed staging on {}", short(&snapshot.branch)));
            if git::run_git(&["write-tree"])?.trim() != staged {
                return Err(warning("staging differs from preview; no branches moved")
                    .inspect("git diff --cached"));
            }
        }
        let index = create::snapshot_index()?;
        if selection.is_none() && index != snapshot.index {
            return Err(warning("staging changed during absorb").inspect("git status"));
        }
        self.transfer(repo, snapshot)?;
        let mut desired = snapshot.state.clone();
        for edge in &mut desired.edges {
            if let Some(base) = self.cutoffs.get(&edge.child) {
                edge.cutoff.clone_from(base);
            }
        }
        let desired = stack::serialize_state(&desired);
        let publish = || {
            verify()?;
            create::check_live_index()?;
            if create::snapshot_index()? != index {
                return Err(warning("staging changed before publication").inspect("git status"));
            }
            self.update_refs(snapshot, &edges)
        };
        let changed = desired.as_bytes() != snapshot.metadata;
        store::replace(
            &snapshot.common,
            &snapshot.file,
            "butter-stacks.lock",
            Some(&snapshot.metadata),
            desired.as_bytes(),
            invocation.stderr(),
            (|| if changed { Ok(()) } else { publish() }, publish),
        )
        .map_err(|e| self.recovery(snapshot).text("\n").append(e))?;
        Ok(())
    }
}
