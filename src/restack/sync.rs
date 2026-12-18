use crate::upstream::Upstream;
use crate::{failure, warning};
use std::{collections::BTreeSet, process::Command};

mod cleanup;

use super::{
    Edge, History, ReplayPlan, Result, Scope, StackState, checkout, current, execute_replay, git,
    nav, plan_replay, replay, restore, run_git, short, stack, store, validate_boundaries,
};

pub(super) fn run(
    state: &StackState,
    chain: &[&Edge],
    mut inspection: stack::Inspection,
    original: &str,
    dry_run: bool,
    invocation: &mut crate::Invocation,
) -> Result<()> {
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
    if trunk.oid != fetched {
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
    let selected = Scope {
        branch: original,
        reparent: None,
        descendants_only: false,
        landed: None,
        roots: vec![chain[0].child.clone()],
    };
    if dry_run {
        println!(
            "{} {tracking} to {}",
            invocation.stdout().bold("Would refresh"),
            trunk.oid
        );
    } else {
        run_git(&["update-ref", "--no-deref", &tracking, &trunk.oid])?;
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
            if dry_run || !invocation.quiet {
                println!("No confirmed landing; stack unchanged");
            }
            return Ok(());
        }
        let plan = plan_replay(state, chain, &inspection, history, None)?;
        validate_saved_ranges(chain, &inspection, trunk, history, Some(&plan))?;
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
            &selected,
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
    let scope = Scope {
        branch: original,
        reparent: None,
        descendants_only: false,
        landed: landed
            .contains(original)
            .then(|| inspection.tips[original].oid.as_str()),
        roots,
    };
    stack::validate_graph(&updated)?;
    let remaining = scope.edges(&updated);
    let plan = plan_replay(&updated, &remaining, &inspection, history, None)?;
    let (dir, path) = stack::get_state_paths()?;
    let landed_tips: Vec<_> = chain
        .iter()
        .filter(|edge| landed.contains(edge.child.as_str()) && edge.child != state.trunk)
        .map(|edge| &inspection.tips[&edge.child])
        .collect();
    if dry_run {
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
        plan.preview(
            &remaining,
            &inspection,
            history,
            &crate::create::CheckoutPreview::current(invocation.stderr())?,
            invocation.stdout(),
        )?;
        return cleanup::offer(&landed_tips, &dir, true, invocation);
    }
    store::transact(
        &dir,
        &path,
        "butter-stacks.lock",
        Some(stack::serialize_state(state).as_bytes()),
        stack::serialize_state(&updated).as_bytes(),
        invocation.stderr(),
        || selected.verify_selected(&inspection, state),
    )?;
    for tip in &landed_tips {
        invocation.completed(format_args!("Untracked landed {}", short(&tip.reference)));
    }
    replay(updated.clone(), &remaining, 0, &scope, None, invocation)?;
    cleanup::offer(&landed_tips, &dir, false, invocation)
        .map_err(|error| error.context("Sync completed; local cleanup stopped: "))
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
    let view = matches!(history, History::Preview(_))
        .then(|| crate::create::CheckoutPreview::current(invocation.stderr()))
        .transpose()?;
    checkout::protect_destination(view.as_ref(), history, fetched, None)?;
    if original != trunk.reference {
        checkout::protect_destination(view.as_ref(), History::Local, &trunk.oid, None)?;
    }
    if matches!(history, History::Preview(_)) {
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
    let text = std::str::from_utf8(&rows).map_err(|_| invalid.clone())?;
    let mut lines = text.lines();
    let fields: Vec<_> = lines.next().unwrap_or_default().split('\t').collect();
    let ["MERGED", "false", branch, target, oid, merge] = fields.as_slice() else {
        return Err(invalid);
    };
    if lines.next().is_some()
        || *branch != head
        || (is_direct && *target != base)
        || *oid != tip
        || merge.len() != trunk.len()
        || !merge.bytes().all(|b| b.is_ascii_hexdigit())
        || (!is_direct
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
