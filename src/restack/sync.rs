use crate::upstream::Upstream;
use std::{collections::BTreeSet, process::Command};

use super::{
    Edge, History, Result, Scope, StackState, checkout, current, git, nav, plan_replay, replay,
    restore, run_git, short, stack, store, validate_boundaries,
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
        return Err("configure a direct local branch as trunk".into());
    }
    let upstream = Upstream::resolve(&state.trunk)?;
    let preview = dry_run.then(git::PreviewRepo::new).transpose()?;
    let history = preview.as_ref().map_or(History::Local, History::Preview);
    let fetched = upstream.fetch(history)?;
    let trunk = inspection.tips.get_mut(&state.trunk).unwrap();
    if dry_run {
        println!(
            "Dry run: fetched {}/{} at {fetched}; Git may still reject checkout or merge.",
            upstream.remote, upstream.base
        );
    }
    if trunk.oid != fetched {
        fast_forward(trunk, &fetched, original, history, invocation)?;
        if dry_run {
            println!("Would fast-forward {} to {fetched}", short(&state.trunk));
        }
        trunk.oid = fetched;
    } else if dry_run {
        println!("{} is up to date", short(&state.trunk));
    }
    if !dry_run {
        invocation.status(format_args!(
            "{} is up to date with {}/{}",
            short(&state.trunk),
            upstream.remote,
            upstream.base
        ));
    }

    let landed = upstream.landed_prefixes(state, chain, &inspection, history)?;
    if landed.is_empty() {
        if dry_run || !invocation.quiet {
            println!("No confirmed landing; stack unchanged");
        }
        return Ok(());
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
        landed: landed
            .contains(original)
            .then(|| inspection.tips[original].oid.as_str()),
        roots,
    };
    stack::validate_graph(&updated)?;
    let remaining = scope.edges(&updated);
    let plan = plan_replay(&updated, &remaining, &inspection, history)?;
    if dry_run {
        for edge in chain.iter().filter(|e| landed.contains(e.child.as_str())) {
            println!(
                "Would untrack landed {}; keep local branch",
                short(&edge.child)
            );
        }
        for edge in survivors
            .iter()
            .filter(|e| landed.contains(e.parent.as_str()))
        {
            println!(
                "Would reparent {} from {} to {}",
                short(&edge.child),
                short(&edge.parent),
                short(&state.trunk)
            );
        }
        return plan.preview(
            &remaining,
            &inspection,
            history,
            &crate::create::CheckoutPreview::current()?,
        );
    }
    let (dir, path) = stack::get_state_paths()?;
    store::transact(
        &dir,
        &path,
        "butter-stacks.lock",
        Some(stack::serialize_state(state).as_bytes()),
        stack::serialize_state(&updated).as_bytes(),
        || {
            for reference in std::iter::once(&state.trunk).chain(chain.iter().map(|e| &e.child)) {
                if git::resolve_reference(reference)? != inspection.tips[reference] {
                    return Err("branch changed during sync; inspect `bs ls` and retry".into());
                }
            }
            Ok(())
        },
    )?;
    for edge in chain.iter().filter(|e| landed.contains(e.child.as_str())) {
        invocation.completed(format_args!(
            "Untracked landed {}; kept local branch",
            short(&edge.child)
        ));
    }
    replay(updated.clone(), &remaining, 0, &scope, invocation)
}

fn validate_saved_ranges(
    survivors: &[&Edge],
    inspection: &stack::Inspection,
    trunk: &str,
    history: History<'_>,
) -> Result<()> {
    for edge in survivors {
        let parent = &inspection.tips[&edge.parent].oid;
        if *parent == edge.cutoff {
            continue;
        }
        if !git::is_ancestor(&edge.cutoff, parent)? && !history.is_ancestor(&edge.cutoff, trunk)? {
            return Err(format!(
                "cutoff for {} is on neither its parent nor trunk; inspect `bs ls --long` and reconcile unlanded work before syncing",
                short(&edge.child)
            ));
        }
        let child = &inspection.tips[&edge.child].oid;
        for common in run_git(&["merge-base", "--all", parent, child])?.lines() {
            if !git::is_ancestor(common, &edge.cutoff)? {
                return Err(format!(
                    "cutoff for {} would replay parent commits; inspect `bs ls --long` and reconcile the shared history before syncing",
                    short(&edge.child)
                ));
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
        return Err(
            "cannot fast-forward trunk; reconcile local commits with upstream and retry".into(),
        );
    }
    let view = matches!(history, History::Preview(_))
        .then(crate::create::CheckoutPreview::current)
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
        return Err("checkout changed; inspect `git status` before syncing".into());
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
    match (merge, restore(original, invocation)) {
        (Ok(_), restored) => restored.inspect(|_| invocation.status(progress)),
        (Err(error), Ok(())) => Err(error),
        (Err(error), Err(issue)) => Err(format!(
            "{error}\nCould not restore {}: {issue}",
            short(original)
        )),
    }
}

impl Upstream {
    fn preview_fetch(&self, repo: &git::PreviewRepo, args: &[&str]) -> Result<()> {
        const UNKNOWN: &str =
            "cannot verify upstream transport for preview; check Git configuration";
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
            return Err(UNKNOWN.into());
        }
        let settings = git::run_git_output(&[
            "config",
            "--null",
            "--get-regexp",
            r"^(remote\..*\.(url|uploadpack)|url\..*\.insteadof)$",
        ])?;
        if !settings.status.success() {
            return Err(UNKNOWN.into());
        }
        let raw = std::str::from_utf8(&settings.stdout).map_err(|_| UNKNOWN)?;
        let url = format!("remote.{}.url", self.remote);
        let uploadpack = format!("remote.{}.uploadpack", self.remote);
        // Unpacking can freshen matching loose objects in the real alternate.
        let mut config = vec![("fetch.unpackLimit", "1")];
        for entry in raw.split_terminator('\0') {
            let (key, value) = entry.split_once('\n').ok_or(UNKNOWN)?;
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
            command.output().map_err(|_| UNKNOWN)
        };
        // Resolve the named remote in both contexts, never fetch an already rewritten URL.
        let resolve = ["ls-remote", "--get-url", "--", &self.remote];
        let expected = git::run_git_output(&resolve)?;
        let resolved = run(&resolve)?;
        if !expected.status.success()
            || !resolved.status.success()
            || expected.stdout != resolved.stdout
        {
            return Err(UNKNOWN.into());
        }
        let output = run(args)?;
        if !output.status.success() {
            return Err(
                "cannot fetch trunk for preview; check upstream access and configuration".into(),
            );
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
                    return Err(format!(
                        "cannot fetch trunk: {}",
                        String::from_utf8_lossy(&output.stderr).trim()
                    ));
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
            return Err("ambiguous fetch result; check trunk's upstream".into());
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
                    return Err(format!(
                        "{head}'s child cutoff landed but its local tip did not; reconcile local work before syncing"
                    ));
                }
            }
        }
        Ok(landed)
    }
}

fn verify_pr(
    repo: &str,
    head: &str,
    base: &str,
    tip: &str,
    trunk: &str,
    history: History<'_>,
) -> Result<bool> {
    let output = Command::new("gh").args([
        "pr", "list", "--repo", repo, "--head", head, "--base", base, "--state", "merged",
        "--limit", "2", "--json", "state,isCrossRepository,headRefName,baseRefName,headRefOid,mergeCommit",
        "--jq", r#".[] | [.state, (.isCrossRepository | tostring), .headRefName, .baseRefName, .headRefOid, .mergeCommit.oid] | join("\t")"#,
    ]).env("GH_PROMPT_DISABLED", "1").output()
        .map_err(|e| format!("install and authenticate gh to verify {head}: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "gh could not verify {head}; check `gh auth status` and repository access: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    if output.stdout.is_empty() {
        return Ok(false);
    }
    let invalid = format!(
        "cannot verify a unique merged PR for {head} into {base}; check local work, PR head and fetched trunk"
    );
    let text = String::from_utf8(output.stdout).map_err(|_| invalid.clone())?;
    let fields: Vec<_> = text.trim_end_matches(['\r', '\n']).split('\t').collect();
    let ["MERGED", "false", branch, target, oid, merge] = fields.as_slice() else {
        return Err(invalid);
    };
    if *branch != head
        || *target != base
        || *oid != tip
        || merge.len() != trunk.len()
        || !merge.bytes().all(|b| b.is_ascii_hexdigit())
        || !history.has_commit(merge)?
        || !history.is_ancestor(merge, trunk)?
    {
        return Err(invalid);
    }
    Ok(true)
}
