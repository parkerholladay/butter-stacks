use std::collections::HashMap;

use super::{
    History, ReplayPlan, Result, Scope, StackState, checkout, current, git, load, plan_replay,
    replay, short, stack, store,
};
use crate::{Invocation, create::CheckoutPreview, failure, warning};

pub(crate) struct ModifyPlan {
    pub(super) branch: String,
    pub(super) state: StackState,
    pub(super) inspection: stack::Inspection,
    pub(super) plan: ReplayPlan,
}

pub(crate) fn plan_modify(branch: &str, tip: &str, commit: bool) -> Result<ModifyPlan> {
    let state = load()?;
    if branch == state.trunk {
        return Err(warning("cannot modify trunk").inspect("bs ls"));
    }
    let inspection = stack::inspect_state(&state)?;
    let chain = state.subtree(branch);
    let layer = chain.first().ok_or_else(stack::untracked_branch)?;
    if inspection.tips[branch].oid != tip {
        return Err(failure("branch changed before modify").inspect("git status"));
    }
    if crate::untrack::occupied_branches(true)?
        .iter()
        .any(|name| name == branch.as_bytes())
    {
        return Err(warning(format!(
            "{} is checked out in another worktree",
            short(branch)
        ))
        .inspect("git worktree list"));
    }
    let plan = plan_replay(&state, &chain, &inspection, History::Local, Some(branch))?;
    plan.validate_ranges(&chain, &inspection, "modifying")?;
    let parent = &inspection.tips[&layer.parent].oid;
    let base = &plan.rewrites[branch];
    if !commit && (tip == base || (parent != base && git::is_ancestor(tip, parent)?)) {
        return Err(warning(format!(
            "no commit of its own to amend on {}",
            short(branch)
        ))
        .text("; stage changes and run ")
        .command("bs modify --commit -m <message>"));
    }
    Ok(ModifyPlan {
        branch: branch.into(),
        state,
        inspection,
        plan,
    })
}

pub(super) fn direct_tips(patterns: &[&str]) -> Result<HashMap<String, String>> {
    let args = [
        &[
            "for-each-ref",
            "--format=%(refname)%09%(objectname)%09%(symref)",
        ][..],
        patterns,
    ]
    .concat();
    let output = git::run_git_output(&args)?;
    if !output.status.success() || !output.stderr.is_empty() {
        return Err(failure("cannot verify branches").stderr(&output.stderr));
    }
    Ok(output
        .stdout
        .split(|&b| b == b'\n')
        .filter_map(|row| {
            let (name, oid) = std::str::from_utf8(row)
                .ok()?
                .strip_suffix('\t')?
                .split_once('\t')?;
            Some((name.to_owned(), oid.to_owned()))
        })
        .collect())
}

pub(super) fn verify_tip(
    expected: &stack::Inspection,
    direct: &HashMap<String, String>,
    name: &str,
) -> Result<()> {
    if direct.get(name) != Some(&expected.tips[name].oid) {
        return Err(failure(format!("branch changed: {}", short(name))).inspect("bs ls --long"));
    }
    Ok(())
}

pub(super) fn verify_edge(expected: &stack::Inspection, edge: &stack::Edge) -> Result<()> {
    let direct = direct_tips(&[&edge.parent, &edge.child])?;
    verify_tip(expected, &direct, &edge.parent)?;
    verify_tip(expected, &direct, &edge.child)
}

impl Scope<'_> {
    pub(super) fn verify_selected(
        &self,
        expected: &stack::Inspection,
        state: &StackState,
    ) -> Result<()> {
        self.verify_with_parent(expected, state, None)
    }

    pub(super) fn verify_with_parent(
        &self,
        expected: &stack::Inspection,
        state: &StackState,
        old_parent: Option<&str>,
    ) -> Result<()> {
        let direct = direct_tips(&["refs/heads/"])?;
        if let Some(old_parent) = old_parent {
            verify_tip(expected, &direct, old_parent)?;
        }
        if self.descendants_only || self.pins_return() {
            verify_tip(expected, &direct, self.branch)?;
        } else {
            verify_tip(expected, &direct, &state.trunk)?;
        }
        for edge in self.edges(state) {
            if self.pins_return() && self.roots.contains(&edge.child) {
                verify_tip(expected, &direct, &edge.parent)?;
            }
            verify_tip(expected, &direct, &edge.child)?;
        }
        Ok(())
    }
}

impl ModifyPlan {
    pub(super) fn prepared(&self) -> StackState {
        let mut state = self.state.clone();
        for edge in &mut state.edges {
            if let Some(base) = self.plan.rewrites.get(&edge.child) {
                edge.cutoff.clone_from(base);
            }
        }
        state
    }

    // Staging and commit hooks can change several branches at once. Check the
    // selected tips in one Git call, allowing only the confirmed commit to move.
    fn verify_tips(&self, committed: bool) -> Result<String> {
        let mut direct = direct_tips(&["refs/heads/"])?;
        let chain = self.state.subtree(&self.branch);
        if !committed {
            verify_tip(&self.inspection, &direct, &chain[0].parent)?;
            verify_tip(&self.inspection, &direct, &self.branch)?;
        }
        for edge in &chain[1..] {
            verify_tip(&self.inspection, &direct, &edge.child)?;
        }
        if current()? != self.branch {
            return Err(failure("checkout changed during modify").inspect("git status"));
        }
        direct
            .remove(&self.branch)
            .ok_or_else(|| failure("branch changed during modify").inspect("git status"))
    }

    pub(crate) fn prepare(&self, invocation: &mut Invocation) -> Result<()> {
        let (dir, path) = stack::get_state_paths()?;
        store::transact(
            &dir,
            &path,
            "butter-stacks.lock",
            Some(stack::serialize_state(&self.state).as_bytes()),
            stack::serialize_state(&self.prepared()).as_bytes(),
            invocation.stderr(),
            || self.verify_tips(false).map(drop),
        )?;
        for edge in &self.plan.inherited {
            invocation.completed(format_args!(
                "Recorded inherited boundary for {}",
                short(&edge.child)
            ));
        }
        Ok(())
    }

    pub(crate) fn preview_preparation(&self, invocation: &Invocation) {
        self.plan
            .preview_boundaries(&self.inspection, invocation.stdout());
    }

    pub(crate) fn preview(&self, view: &CheckoutPreview, invocation: &Invocation) -> Result<()> {
        let color = invocation.stdout();
        let edges = Scope::descendants(&self.branch).edges(&self.state);
        if edges.is_empty() {
            return Ok(());
        }
        if !view
            .paths(&[
                "diff",
                "--name-only",
                "--no-ext-diff",
                "--ignore-submodules=none",
                "-z",
                "--",
            ])?
            .is_empty()
        {
            return Err(warning("tracked changes would remain after committing")
                .text("; would stop before switching. Commit or stash them, then run ")
                .command("bs restack")
                .text(" (may also restack ancestors)."));
        }
        println!(
            "{}: checkout and conflict outcomes are not guaranteed.",
            color.bold("Dry run")
        );
        self.plan
            .preview_replays(&edges, &self.inspection, History::Local, view, color)?;
        println!("{} to {}", color.bold("Would return"), short(&self.branch));
        Ok(())
    }

    pub(crate) fn finish(mut self, invocation: &mut Invocation) -> Result<()> {
        let state = self.prepared();
        let validate = || {
            if stack::serialize_state(&load()?) != stack::serialize_state(&state) {
                return Err(failure("tracking changed during modify").inspect("bs ls --long"));
            }
            self.verify_tips(true)
        };
        let tip = validate().map_err(|error| error.text("; no descendant replay started"))?;
        self.inspection.tips.get_mut(&self.branch).unwrap().oid = tip;
        self.finish_verified(state, invocation)
    }

    pub(super) fn finish_verified(
        self,
        state: StackState,
        invocation: &mut Invocation,
    ) -> Result<()> {
        let scope = Scope::descendants(&self.branch);
        let edges = scope.edges(&state);
        if edges.is_empty() {
            return Ok(());
        }
        checkout::require_clean().map_err(|error| {
            error
                .text(". Stopped before switching; after saving your changes run ")
                .command("bs restack")
                .text(" (may also restack ancestors).")
        })?;
        replay(
            state.clone(),
            &edges,
            0,
            &scope,
            Some(self.inspection),
            invocation,
        )
    }
}
