use crate::upstream::Upstream;
use crate::{failure, warning};
use std::{collections::BTreeSet, process::Command};

mod cleanup;
pub(super) use cleanup::Outcome;

use super::{
    Edge, History, ReplayPlan, Result, Scope, StackState, checkout, current, execute_replay, git,
    nav, plan_replay, replay, restore, run_git, short, stack, store, validate_boundaries,
};

#[derive(Clone, Copy)]
enum LandingCheckout<'a> {
    Unchanged,
    Vacate,
    KeepOccupied(&'a str),
}

pub(super) fn run(
    state: &StackState,
    chain: &[&Edge],
    mut inspection: stack::Inspection,
    selected: &Scope<'_>,
    repairs: stack::native::RepairPlan<'_>,
    dry_run: bool,
    invocation: &mut crate::Invocation,
) -> Result<()> {
    let original = selected.branch;
    validate_boundaries(chain, &inspection)?;
    if nav::is_symbolic_branch(&state.trunk)? {
        return Err(warning("configure a direct local branch as trunk"));
    }
    let upstream = Upstream::resolve(&state.trunk)?;
    let tracking = upstream.tracking_ref(&state.trunk)?;
    let preview = dry_run
        .then(|| git::PreviewRepo::new(invocation.stderr()))
        .transpose()?;
    let history = preview.as_ref().map_or(History::Local, History::Preview);
    let fetched = upstream.fetch(history)?;
    let trunk = inspection.tips.get_mut(&state.trunk).unwrap();
    if dry_run {
        println!(
            "{}: fetched {}/{} at {fetched}; Git may still reject checkout or merge.",
            invocation.stdout().bold("Dry run"),
            upstream.remote,
            upstream.base
        );
    }
    let needs_fast_forward = trunk.oid != fetched;
    if needs_fast_forward {
        fast_forward(trunk, &fetched, original, history, invocation)?;
        if dry_run {
            println!(
                "{} {} to {fetched}",
                invocation.stdout().bold("Would fast-forward"),
                short(&state.trunk)
            );
        }
        trunk.oid = fetched;
    } else if dry_run {
        println!("{} is up to date", short(&state.trunk));
    }
    if dry_run {
        println!(
            "{} {tracking} to {}",
            invocation.stdout().bold("Would refresh"),
            trunk.oid
        );
    } else {
        run_git(&["update-ref", "--no-deref", &tracking, &trunk.oid])?;
        invocation.completed(format_args!("Refreshed {tracking} to {}", trunk.oid));
        selected.verify_selected(&inspection, state)?;
        invocation.status(format_args!(
            "{} is up to date with {}/{}",
            short(&state.trunk),
            upstream.remote,
            upstream.base
        ));
    }

    let landed = upstream.landed_prefixes(state, chain, &inspection, history)?;
    if landed.is_empty() {
        let root = chain[0];
        let trunk = &inspection.tips[&state.trunk].oid;
        if history.is_ancestor(trunk, &inspection.tips[&root.child].oid)? {
            repairs.persist(state, &inspection, dry_run, invocation)?;
            if repairs.is_empty() && (dry_run || !invocation.quiet) {
                println!("No confirmed landing; stack unchanged");
            }
            return Ok(());
        }
        let plan = plan_replay(state, chain, &inspection, history, None)?;
        validate_saved_ranges(chain, &inspection, trunk, history, Some(&plan))?;
        repairs.persist(state, &inspection, dry_run, invocation)?;
        if dry_run {
            return plan.preview(
                chain,
                &inspection,
                history,
                &crate::create::CheckoutPreview::current(invocation.stderr())?,
                invocation.stdout(),
            );
        }
        return execute_replay(
            state.clone(),
            &plan.inherited,
            selected,
            inspection,
            true,
            invocation,
        );
    }
    let survivors: Vec<_> = chain
        .iter()
        .copied()
        .filter(|e| !landed.contains(e.child.as_str()))
        .collect();
    validate_saved_ranges(
        &survivors,
        &inspection,
        &inspection.tips[&state.trunk].oid,
        history,
        None,
    )?;
    let mut updated = state.clone();
    updated.edges.retain(|e| !landed.contains(e.child.as_str()));
    let mut roots = Vec::new();
    for edge in &mut updated.edges {
        if landed.contains(edge.parent.as_str()) {
            edge.parent.clone_from(&state.trunk);
            roots.push(edge.child.clone());
        }
    }
    let landed_tips: Vec<_> = chain
        .iter()
        .filter(|edge| landed.contains(edge.child.as_str()) && edge.child != state.trunk)
        .map(|edge| inspection.tips[&edge.child].clone())
        .collect();
    let mut scope = Scope {
        branch: original,
        reparent: None,
        descendants_only: false,
        landed: None,
        roots,
    };
    stack::validate_graph(&updated)?;
    let remaining = scope.edges(&updated);
    let plan = plan_replay(&updated, &remaining, &inspection, history, None)?;
    let (dir, path) = stack::get_state_paths()?;
    let mut destination = if survivors.is_empty() {
        finish_checkout(
            &inspection.tips[&state.trunk],
            original,
            needs_fast_forward,
            history,
            invocation,
        )?
    } else {
        LandingCheckout::Unchanged
    };
    if dry_run {
        repairs.report(&updated, &inspection, true, invocation);
        for tip in &landed_tips {
            println!(
                "{} landed {}",
                invocation.stdout().bold("Would untrack"),
                short(&tip.reference)
            );
        }
        for edge in survivors
            .iter()
            .filter(|e| landed.contains(e.parent.as_str()))
        {
            println!(
                "{} {} from {} to {}",
                invocation.stdout().bold("Would reparent"),
                short(&edge.child),
                short(&edge.parent),
                short(&state.trunk)
            );
        }
        if !survivors.is_empty() {
            let view = crate::create::CheckoutPreview::current(invocation.stderr())?;
            plan.preview(&remaining, &inspection, history, &view, invocation.stdout())?;
            let last = remaining
                .iter()
                .rev()
                .find(|edge| plan.rewrites.contains_key(&edge.child))
                .map_or(original, |edge| edge.child.as_str());
            let target = partial_target(
                &inspection.tips[&state.trunk],
                original,
                last,
                &landed_tips,
                &dir,
                true,
                invocation,
            )?;
            if target != last {
                nav::check_switch_name(target)?;
                if target == original && is_occupied_elsewhere(target, original)? {
                    return Err(describe_occupancy(target).text("; cannot return after replay"));
                }
                checkout::protect_destination(
                    Some(&view),
                    history,
                    &inspection.tips[target].oid,
                    None,
                )?;
                println!(
                    "{} to {}",
                    invocation.stdout().bold("Would switch"),
                    nav::escape_ref_name(target)
                );
            }
            if landed.contains(original) {
                destination = if target == state.trunk {
                    LandingCheckout::Vacate
                } else {
                    LandingCheckout::KeepOccupied(original)
                };
            }
        }
        return cleanup::offer(
            &landed_tips,
            &dir,
            destination,
            Outcome::Preview,
            invocation,
        );
    }
    store::transact(
        &dir,
        &path,
        "butter-stacks.lock",
        Some(repairs.original),
        stack::serialize_state(&updated).as_bytes(),
        invocation.stderr(),
        || selected.verify_selected(&inspection, state),
    )?;
    repairs.report(&updated, &inspection, false, invocation);
    for tip in &landed_tips {
        invocation.completed(format_args!("Untracked landed {}", short(&tip.reference)));
    }
    if !survivors.is_empty() {
        scope.landed = Some(super::Landing::Sync(landed_tips));
        return replay(
            updated.clone(),
            &remaining,
            0,
            &scope,
            Some(inspection),
            invocation,
        );
    }
    cleanup::offer(&landed_tips, &dir, destination, Outcome::Sync, invocation)
}

fn partial_target<'a>(
    trunk: &'a git::BranchTip,
    original: &'a str,
    current: &'a str,
    tips: &[git::BranchTip],
    common: &std::path::Path,
    preview: bool,
    invocation: &crate::Invocation,
) -> Result<&'a str> {
    let Some(start) = tips.iter().find(|tip| tip.reference == original) else {
        return Ok(original);
    };
    if !is_occupied_elsewhere(&trunk.reference, current)? {
        return Ok(&trunk.reference);
    }
    let mut reason = describe_occupancy(&trunk.reference);
    let target = if current == original {
        cleanup::check_start(start, common, preview, true)?;
        original
    } else {
        let available = cleanup::check_start(start, common, preview, false)
            .and_then(|()| nav::check_switch_name(original))
            .and_then(|()| {
                if preview {
                    Ok(())
                } else {
                    checkout::protect_files(&start.oid, None)
                }
            });
        match available {
            Ok(()) => original,
            Err(error) => {
                reason = reason
                    .text(format!("; cannot return to {}: ", short(original)))
                    .append(error);
                current
            }
        }
    };
    if preview {
        println!(
            "{} on {}: {}",
            invocation.stdout().bold("Would finish"),
            short(target),
            reason.render(invocation.stdout())
        );
    } else {
        eprintln!(
            "{}",
            reason
                .context(format!("Finishing on {}: ", short(target)))
                .report(invocation.stderr())
        );
    }
    Ok(target)
}

pub(super) fn finish_partial(
    scope: &Scope<'_>,
    tips: &[git::BranchTip],
    state: &StackState,
    expected: &stack::Inspection,
    attached: &str,
    outcome: Outcome,
    invocation: &mut crate::Invocation,
) -> Result<()> {
    let mut finish = || -> Result<_> {
        let (common, _) = stack::get_state_paths()?;
        verify_checkout(attached)?;
        checkout::require_clean()?;
        let selected = scope.edges(state);
        let target = partial_target(
            &expected.tips[&state.trunk],
            scope.branch,
            attached,
            tips,
            &common,
            false,
            invocation,
        )?;
        let landed = tips.iter().find(|tip| tip.reference == target);
        if landed.is_none() {
            super::verify_tip(expected, &super::direct_tips(&[target])?, target)?;
        }
        restore(target, true, invocation)?;
        verify_checkout(target)?;
        checkout::require_clean()?;
        let live = super::load()?;
        stack::validate_graph(&live)?;
        if live.trunk != state.trunk || scope.edges(&live) != selected {
            return Err(failure("tracking changed during sync").inspect("bs ls --long"));
        }
        scope.verify_selected(expected, state)?;
        if let Some(tip) = landed {
            cleanup::check_start(tip, &common, false, target == attached)?;
        }
        let destination = if target == state.trunk {
            LandingCheckout::Unchanged
        } else {
            LandingCheckout::KeepOccupied(scope.branch)
        };
        Ok((common, destination))
    };
    let (common, destination) = finish().map_err(|error| {
        let progress = if matches!(outcome, Outcome::Aborted) {
            "Rebase aborted"
        } else {
            "Sync replay completed"
        };
        error.context(format!("{progress}; final checkout failed: "))
    })?;
    cleanup::offer(tips, &common, destination, outcome, invocation)
}

fn is_occupied_elsewhere(reference: &str, original: &str) -> Result<bool> {
    let checkouts = crate::untrack::occupied_branches(false)?
        .iter()
        .filter(|branch| branch.as_slice() == reference.as_bytes())
        .count();
    Ok(checkouts > usize::from(reference == original))
}

fn describe_occupancy(reference: &str) -> crate::Diagnostic {
    let message = warning(format!(
        "{} is checked out in another worktree",
        nav::escape_ref_name(reference)
    ));
    if let Ok(Some(paths)) = nav::find_occupied_worktrees(reference)
        && let Some(path) = paths.first().and_then(|path| path.to_str())
        && !path.chars().any(char::is_control)
    {
        return message.text(format!(" at {path}"));
    }
    message.inspect("git worktree list")
}

fn verify_checkout(expected: &str) -> Result<()> {
    let actual = nav::read_current_branch().map_err(|error| error.inspect("git status"))?;
    if actual != expected {
        return Err(failure("checkout changed during sync")
            .text(format!(
                "; HEAD is attached to {}",
                nav::escape_ref_name(&actual)
            ))
            .inspect("git status"));
    }
    Ok(())
}

fn finish_checkout<'a>(
    trunk: &git::BranchTip,
    original: &'a str,
    needs_fast_forward: bool,
    history: History<'_>,
    invocation: &mut crate::Invocation,
) -> Result<LandingCheckout<'a>> {
    let dry_run = matches!(history, History::Preview(_));
    if !dry_run {
        verify_checkout(original)?;
        checkout::require_clean()?;
    }
    if original == trunk.reference {
        return Ok(LandingCheckout::Unchanged);
    }
    if !needs_fast_forward && is_occupied_elsewhere(&trunk.reference, original)? {
        let reason = describe_occupancy(&trunk.reference);
        let name = nav::escape_ref_name(original);
        if dry_run {
            println!(
                "{} on {name}: {}",
                invocation.stdout().bold("Would stay"),
                reason.render(invocation.stdout())
            );
        } else {
            eprintln!(
                "{}",
                reason
                    .context(format!("Staying on {name}: "))
                    .report(invocation.stderr())
            );
        }
        return Ok(LandingCheckout::KeepOccupied(original));
    }
    nav::check_switch_name(&trunk.reference)?;
    if dry_run {
        if !needs_fast_forward {
            let view = crate::create::CheckoutPreview::current(invocation.stderr())?;
            checkout::protect_destination(Some(&view), history, &trunk.oid, None)?;
        }
        println!(
            "{} to {}",
            invocation.stdout().bold("Would switch"),
            nav::escape_ref_name(&trunk.reference)
        );
    } else {
        checkout::protect_destination(None, history, &trunk.oid, None)?;
        nav::switch_with_confirmation(&trunk.reference, invocation, || {
            verify_checkout(&trunk.reference)
        })?;
        if invocation.quiet {
            invocation.remember_switch(nav::escape_ref_name(&trunk.reference));
        }
        checkout::require_clean()?;
    }
    Ok(LandingCheckout::Vacate)
}

fn validate_saved_ranges(
    survivors: &[&Edge],
    inspection: &stack::Inspection,
    trunk: &str,
    history: History<'_>,
    plan: Option<&ReplayPlan>,
) -> Result<()> {
    for edge in survivors {
        let parent = &inspection.tips[&edge.parent].oid;
        let cutoff = plan
            .and_then(|plan| plan.rewrites.get(&edge.child))
            .unwrap_or(&edge.cutoff);
        if parent != cutoff
            && !history.is_ancestor(cutoff, parent)?
            && (parent == trunk || !history.is_ancestor(cutoff, trunk)?)
        {
            return Err(warning(format!(
                "cutoff for {} is on neither its parent nor trunk",
                short(&edge.child)
            ))
            .inspect("bs ls --long")
            .text(" and reconcile unlanded work before syncing"));
        }
        let child = &inspection.tips[&edge.child].oid;
        let check_trunk = plan.is_some() && parent != trunk;
        if child == cutoff || (parent == cutoff && !check_trunk) {
            continue;
        }
        let bases = history.merge_bases(child, parent, check_trunk.then_some(trunk))?;
        for common in bases.lines() {
            if common != cutoff && !history.is_ancestor(common, cutoff)? {
                return Err(warning(format!(
                    "cutoff for {} would replay shared commits",
                    short(&edge.child)
                ))
                .inspect("bs ls --long")
                .text(" and reconcile the shared history before syncing"));
            }
        }
    }
    Ok(())
}

fn fast_forward(
    trunk: &git::BranchTip,
    fetched: &str,
    original: &str,
    history: History<'_>,
    invocation: &mut crate::Invocation,
) -> Result<()> {
    if !history.is_ancestor(&trunk.oid, fetched)? {
        return Err(warning("cannot fast-forward trunk")
            .text("; reconcile local commits with upstream and retry"));
    }
    let dry_run = matches!(history, History::Preview(_));
    let view = dry_run
        .then(|| crate::create::CheckoutPreview::current(invocation.stderr()))
        .transpose()?;
    checkout::protect_destination(view.as_ref(), history, fetched, None)?;
    if original != trunk.reference {
        checkout::protect_destination(view.as_ref(), History::Local, &trunk.oid, None)?;
    }
    // A live switch enforces occupancy itself. Check explicitly when there is no switch.
    if (dry_run || original == trunk.reference)
        && is_occupied_elsewhere(&trunk.reference, original)?
    {
        return Err(describe_occupancy(&trunk.reference).text("; free it before fast-forwarding"));
    }
    if dry_run {
        if original != trunk.reference && is_occupied_elsewhere(original, original)? {
            return Err(
                describe_occupancy(original).text("; cannot restore it after fast-forwarding")
            );
        }
        return Ok(());
    }
    if original != trunk.reference {
        nav::switch_for_update(&trunk.reference, original, invocation)?;
    }
    checkout::require_clean()?;
    if current()? != trunk.reference {
        return Err(warning("checkout changed")
            .inspect("git status")
            .text(" before syncing"));
    }
    let merge = run_git(&[
        "merge",
        "--ff-only",
        "--no-autostash",
        "--no-overwrite-ignore",
        "--no-squash",
        fetched,
    ]);
    let progress = format!("Fast-forwarded {} to {fetched}", short(&trunk.reference));
    if merge.is_ok() && invocation.quiet {
        invocation.completed(&progress);
    }
    match (merge, restore(original, false, invocation)) {
        (Ok(_), restored) => restored.inspect(|_| invocation.status(progress)),
        (Err(error), Ok(())) => Err(error),
        (Err(error), Err(issue)) => Err(error
            .text("\n")
            .problem(format!("Could not restore {}", short(original)))
            .text(": ")
            .append(issue)),
    }
}

impl Upstream {
    fn preview_fetch(&self, repo: &git::PreviewRepo, args: &[&str]) -> Result<()> {
        let unknown = || {
            failure("cannot verify upstream transport for preview")
                .text("; check Git configuration")
        };
        let transport = [
            "config",
            "--null",
            "--get-regexp",
            r"^(protocol\.|credential\.|http\.|ssh\.|core\.(sshcommand|gitproxy|askpass)$|remote\..*\.(vcs|proxy|proxyauthmethod|serveroption)$)",
        ];
        let real = git::run_git_output(&transport)?;
        let private = History::Preview(repo).output(&transport)?;
        if !matches!(real.status.code(), Some(0 | 1))
            || real.status != private.status
            || real.stdout != private.stdout
        {
            return Err(unknown());
        }
        let settings = git::run_git_output(&[
            "config",
            "--null",
            "--get-regexp",
            r"^(remote\..*\.(url|uploadpack)|url\..*\.insteadof)$",
        ])?;
        if !settings.status.success() {
            return Err(unknown());
        }
        let raw = std::str::from_utf8(&settings.stdout).map_err(|_| unknown())?;
        let url = format!("remote.{}.url", self.remote);
        let uploadpack = format!("remote.{}.uploadpack", self.remote);
        // Unpacking can freshen matching loose objects in the real alternate.
        let mut config = vec![("fetch.unpackLimit", "1")];
        for entry in raw.split_terminator('\0') {
            let (key, value) = entry.split_once('\n').ok_or_else(unknown)?;
            if key == url || key == uploadpack || key.starts_with("url.") {
                config.push((key, value));
            }
        }
        let run = |args: &[&str]| {
            let mut command = repo.command(args);
            command.env("GIT_CONFIG_COUNT", config.len().to_string());
            for (i, (key, value)) in config.iter().enumerate() {
                command
                    .env(format!("GIT_CONFIG_KEY_{i}"), key)
                    .env(format!("GIT_CONFIG_VALUE_{i}"), value);
            }
            command.output().map_err(|_| unknown())
        };
        // Resolve the named remote in both contexts, never fetch an already rewritten URL.
        let resolve = ["ls-remote", "--get-url", "--", &self.remote];
        let expected = git::run_git_output(&resolve)?;
        let resolved = run(&resolve)?;
        if !expected.status.success()
            || !resolved.status.success()
            || expected.stdout != resolved.stdout
        {
            return Err(unknown());
        }
        let output = run(args)?;
        if !output.status.success() {
            return Err(failure("cannot fetch trunk for preview")
                .text("; check upstream access and configuration"));
        }
        Ok(())
    }

    fn fetch(&self, history: History<'_>) -> Result<String> {
        let args = [
            "fetch",
            "--no-tags",
            "--no-prune",
            "--no-prune-tags",
            "--no-recurse-submodules",
            "--no-auto-maintenance",
            "--refmap=",
            "--",
            &self.remote,
            &format!("refs/heads/{}", self.base),
        ];
        let path = match history {
            History::Local => {
                let output = git::run_git_output(&args)?;
                if !output.status.success() {
                    return Err(failure("cannot fetch trunk").stderr(&output.stderr));
                }
                run_git(&["rev-parse", "--git-path", "FETCH_HEAD"])?
                    .trim_end()
                    .into()
            }
            History::Preview(repo) => {
                self.preview_fetch(repo, &args)?;
                repo.dir().join("FETCH_HEAD")
            }
        };
        let record = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
        let (oid, _) = record.split_once('\t').ok_or("missing fetched commit")?;
        if record.lines().count() != 1 || !oid.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(failure("ambiguous fetch result").text("; check trunk's upstream"));
        }
        if !history.has_commit(oid)? {
            return Err("cannot verify fetched trunk commit".into());
        }
        Ok(oid.to_owned())
    }

    fn landed_prefixes<'a>(
        &self,
        state: &StackState,
        chain: &[&'a Edge],
        inspection: &stack::Inspection,
        history: History<'_>,
    ) -> Result<BTreeSet<&'a str>> {
        let trunk = &inspection.tips[&state.trunk].oid;
        let mut landed = BTreeSet::new();
        for edge in chain {
            if edge.parent != state.trunk && !landed.contains(edge.parent.as_str()) {
                continue;
            }
            let tip = &inspection.tips[&edge.child].oid;
            let head = short(&edge.child);
            let is_landed = if tip == &edge.cutoff {
                false
            } else if history.is_ancestor(tip, trunk)? {
                true
            } else if let Some(repo) = &self.repo {
                verify_pr(repo, head, &self.base, tip, trunk, history)?
            } else {
                false
            };
            if is_landed {
                landed.insert(edge.child.as_str());
                continue;
            }
            for child in state.children(&edge.child) {
                if child.cutoff != *tip
                    && child.cutoff != edge.cutoff
                    && history.is_ancestor(&child.cutoff, trunk)?
                {
                    return Err(warning(format!(
                        "{head}'s child cutoff landed but its local tip did not"
                    ))
                    .text("; reconcile local work before syncing"));
                }
            }
        }
        Ok(landed)
    }
}

fn list_merged_prs(repo: &str, head: &str, base: Option<&str>) -> Result<Vec<u8>> {
    let mut command = Command::new("gh");
    command.args(["pr", "list", "--repo", repo, "--head", head]);
    if let Some(base) = base {
        command.args(["--base", base]);
    }
    let output = command.args([
        "--state", "merged", "--limit", "2", "--json", "state,isCrossRepository,headRefName,baseRefName,headRefOid,mergeCommit",
        "--jq", r#".[] | [.state, (.isCrossRepository | tostring), .headRefName, .baseRefName, .headRefOid, .mergeCommit.oid] | join("\t")"#,
    ]).env("GH_PROMPT_DISABLED", "1").output()
        .map_err(|e| warning(format!("install and authenticate gh to verify {head}")).detail(e))?;
    if !output.status.success() {
        return Err(failure(format!("gh could not verify {head}")).github_access(&output.stderr));
    }
    Ok(output.stdout)
}

fn verify_pr(
    repo: &str,
    head: &str,
    base: &str,
    tip: &str,
    trunk: &str,
    history: History<'_>,
) -> Result<bool> {
    let mut rows = list_merged_prs(repo, head, Some(base))?;
    let is_direct = !rows.is_empty();
    if !is_direct {
        // A previous sync may already have replaced the PR's original parent with trunk.
        rows = list_merged_prs(repo, head, None)?;
    }
    if rows.is_empty() {
        return Ok(false);
    }
    let invalid = failure(format!("cannot verify a unique merged PR for {head}"))
        .text("; check local work, PR head and fetched trunk");
    let direct_base = is_direct.then_some(base);
    let Some((target, merge)) = parse_evidence(&rows, head, direct_base, tip, trunk.len()) else {
        return Err(invalid);
    };
    if (!is_direct
        && !git::run_git_output(&["check-ref-format", &format!("refs/heads/{target}")])?
            .status
            .success())
        || !history.has_commit(merge)?
        || !history.is_ancestor(merge, trunk)?
    {
        return Err(invalid);
    }
    Ok(true)
}

fn parse_evidence<'a>(
    rows: &'a [u8],
    head: &str,
    direct_base: Option<&str>,
    tip: &str,
    oid_len: usize,
) -> Option<(&'a str, &'a str)> {
    let mut lines = std::str::from_utf8(rows).ok()?.lines();
    let fields: Vec<_> = lines.next()?.split('\t').collect();
    let ["MERGED", "false", branch, target, oid, merge] = fields.as_slice() else {
        return None;
    };
    if lines.next().is_some()
        || *branch != head
        || direct_base.is_some_and(|base| *target != base)
        || *oid != tip
        || merge.len() != oid_len
        || !merge.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return None;
    }
    Some((target, merge))
}

#[cfg(test)]
mod tests {
    use super::parse_evidence;

    #[test]
    fn accepts_matching_squash_evidence_at_the_repository_oid_width() {
        for width in [40, 64] {
            let tip = "a".repeat(width);
            let merge = "B7".repeat(width / 2);
            let row = format!("MERGED\tfalse\ttopic\tmain\t{tip}\t{merge}\r\n");

            let parse = |base| parse_evidence(row.as_bytes(), "topic", base, &tip, width);

            assert_eq!(parse(Some("main")), Some(("main", merge.as_str())));
            assert_eq!(parse(None), Some(("main", merge.as_str())));
            assert_eq!(parse(Some("other")), None);
        }
    }

    #[test]
    fn leaves_historical_target_validation_to_git() {
        let merge = "b".repeat(40);
        for target in ["previous", "", "bad..name"] {
            let row = format!("MERGED\tfalse\ttopic\t{target}\ttip\t{merge}");

            let candidate = parse_evidence(row.as_bytes(), "topic", None, "tip", 40);

            assert_eq!(candidate, Some((target, merge.as_str())));
        }
    }

    #[test]
    fn rejects_malformed_ambiguous_or_mismatched_squash_evidence() {
        let merge = "b".repeat(40);
        let row = format!("MERGED\tfalse\ttopic\tmain\ttip\t{merge}\n");
        let mut invalid_utf8 = row.as_bytes().to_vec();
        invalid_utf8[row.find("main").unwrap()] = 0xff;
        for base in [Some("main"), None] {
            let is_invalid =
                |bytes: &[u8]| parse_evidence(bytes, "topic", base, "tip", 40).is_none();

            assert!(is_invalid(&invalid_utf8));
            for invalid in [
                String::new(),
                "\n".into(),
                format!("{row}\n"),
                row.repeat(2),
                row.replace("\ttip", ""),
                row.replace("\ttip", "\textra\ttip"),
                row.replace("MERGED", "CLOSED"),
                row.replace("false", "true"),
                row.replace("topic", "other"),
                row.replace("tip", "old"),
            ] {
                assert!(is_invalid(invalid.as_bytes()), "{base:?}: {invalid:?}");
            }
        }
    }

    #[test]
    fn rejects_nonhex_and_wrong_width_merge_ids() {
        for (width, other) in [(40, 64), (64, 40)] {
            for merge in ["a".repeat(other), format!("{}g", "a".repeat(width - 1))] {
                let row = format!("MERGED\tfalse\ttopic\tmain\ttip\t{merge}\n");

                let candidate = parse_evidence(row.as_bytes(), "topic", Some("main"), "tip", width);

                assert_eq!(candidate, None, "{width}: {merge}");
            }
        }
    }
}
