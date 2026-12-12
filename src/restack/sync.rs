use std::process::Command;

use super::{
    Checkout, Edge, Result, StackState, checkout, current, git, nav, replay, restore, run_git,
    short, stack, store, validate_boundaries, validate_chain,
};

pub(super) fn run(
    state: &StackState,
    chain: &[&Edge],
    mut inspection: stack::Inspection,
    original: &str,
) -> Result<()> {
    validate_boundaries(chain, &inspection)?;
    if nav::is_symbolic_branch(&state.trunk)? {
        return Err("configure a direct local branch as trunk".into());
    }
    let upstream = Upstream::resolve(&state.trunk)?;
    let fetched = upstream.fetch()?;
    let trunk = inspection.tips.get_mut(&state.trunk).unwrap();
    if trunk.oid != fetched {
        fast_forward(trunk, &fetched, original)?;
        trunk.oid = fetched;
    }
    println!(
        "{} is up to date with {}/{}",
        short(&state.trunk),
        upstream.remote,
        upstream.base
    );

    let count = upstream.landed_prefix(chain, &inspection)?;
    if count == 0 {
        println!("No confirmed landing; stack unchanged");
        return Ok(());
    }
    let (landed, survivors) = chain.split_at(count);
    let mut updated = state.clone();
    updated
        .edges
        .retain(|e| !landed.iter().any(|l| l.child == e.child));
    let remaining = if let Some(first) = survivors.first() {
        let row = updated
            .edges
            .iter_mut()
            .find(|e| e.child == first.child)
            .unwrap();
        row.parent.clone_from(&state.trunk);
        let remaining = updated
            .chains()
            .into_iter()
            .find(|c| c[0].child == first.child)
            .ok_or("cannot find surviving stack after reparenting")?;
        validate_chain(&remaining, &inspection)?;
        validate_saved_ranges(survivors, &inspection, &inspection.tips[&state.trunk].oid)?;
        remaining
    } else {
        Vec::new()
    };
    stack::validate_graph(&updated)?;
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
    for edge in landed {
        println!("Untracked landed {}; kept local branch", short(&edge.child));
    }
    let Some(first) = remaining.first() else {
        return Ok(());
    };
    let start = Checkout {
        branch: original,
        landed: landed
            .iter()
            .find(|e| e.child == original)
            .map(|e| inspection.tips[&e.child].oid.as_str()),
    };
    replay(updated.clone(), &remaining, start).map_err(|error| format!(
        "{error}\nTracking updated. After handling any active rebase, resume from trunk with `bs restack --stack {}`.",
        nav::bash_quote(short(&first.child))
    ))
}

fn validate_saved_ranges(
    survivors: &[&Edge],
    inspection: &stack::Inspection,
    trunk: &str,
) -> Result<()> {
    for edge in survivors {
        let parent = &inspection.tips[&edge.parent].oid;
        if *parent == edge.cutoff {
            continue;
        }
        if !git::is_ancestor(&edge.cutoff, parent)? && !git::is_ancestor(&edge.cutoff, trunk)? {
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

fn fast_forward(trunk: &git::BranchTip, fetched: &str, original: &str) -> Result<()> {
    if !git::is_ancestor(&trunk.oid, fetched)? {
        return Err(
            "cannot fast-forward trunk; reconcile local commits with upstream and retry".into(),
        );
    }
    checkout::protect_files(fetched, None)?;
    if original != trunk.reference {
        checkout::protect_files(&trunk.oid, None)?;
        nav::switch_to_branch(&trunk.reference)?;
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
    match (merge, restore(original)) {
        (Ok(_), restored) => restored,
        (Err(error), Ok(())) => Err(error),
        (Err(error), Err(issue)) => Err(format!(
            "{error}\nCould not restore {}: {issue}",
            short(original)
        )),
    }
}

struct Upstream {
    remote: String,
    base: String,
    repo: Option<String>,
}

fn config(key: &str) -> Result<Option<String>> {
    let output = git::run_git_output(&["config", "--get-all", key])?;
    if output.status.code() == Some(1) {
        return Ok(None);
    }
    let text = String::from_utf8(output.stdout).map_err(|e| e.to_string())?;
    if !output.status.success() || text.lines().count() != 1 {
        return Err(format!("check `{key}`; expected one upstream value"));
    }
    Ok(Some(text.lines().next().unwrap().to_owned()))
}

impl Upstream {
    fn resolve(trunk: &str) -> Result<Self> {
        let key = format!("branch.{}", short(trunk));
        let remote = config(&format!("{key}.remote"))?.unwrap_or_else(|| "origin".into());
        let reference = config(&format!("{key}.merge"))?.unwrap_or_else(|| trunk.into());
        run_git(&["check-ref-format", &reference])?;
        let base = reference
            .strip_prefix("refs/heads/")
            .ok_or("set trunk's upstream to a remote branch")?
            .to_owned();
        let url = run_git(&["remote", "get-url", "--", &remote])
            .map_err(|e| format!("{e}; configure trunk's upstream or origin before fetching"))?;
        Ok(Self {
            remote,
            base,
            repo: github_repo(url.trim_end()),
        })
    }

    fn fetch(&self) -> Result<String> {
        let output = git::run_git_output(&[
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
        ])?;
        if !output.status.success() {
            return Err(format!(
                "cannot fetch trunk: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            ));
        }
        let path = run_git(&["rev-parse", "--git-path", "FETCH_HEAD"])?;
        let record = std::fs::read_to_string(path.trim_end()).map_err(|e| e.to_string())?;
        let (oid, _) = record.split_once('\t').ok_or("missing fetched commit")?;
        if record.lines().count() != 1 || !oid.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("ambiguous fetch result; check trunk's upstream".into());
        }
        git::ensure_commit(oid)?;
        Ok(oid.to_owned())
    }

    fn landed_prefix(&self, chain: &[&Edge], inspection: &stack::Inspection) -> Result<usize> {
        let trunk = &inspection.tips[&chain[0].parent].oid;
        for (index, edge) in chain.iter().enumerate() {
            let tip = &inspection.tips[&edge.child].oid;
            let head = short(&edge.child);
            if tip != &edge.cutoff {
                if git::is_ancestor(tip, trunk)? {
                    continue;
                }
                if let Some(repo) = &self.repo
                    && verify_pr(repo, head, &self.base, tip, trunk)?
                {
                    continue;
                }
            }
            if let Some(child) = chain.get(index + 1)
                && child.cutoff != *tip
                && child.cutoff != edge.cutoff
                && git::is_ancestor(&child.cutoff, trunk)?
            {
                return Err(format!(
                    "{head}'s child cutoff landed but its local tip did not; reconcile local work before syncing"
                ));
            }
            return Ok(index);
        }
        Ok(chain.len())
    }
}

fn github_repo(url: &str) -> Option<String> {
    let path = [
        "https://github.com/",
        "git@github.com:",
        "ssh://git@github.com/",
        "ssh://git@github.com:22/",
    ]
    .into_iter()
    .find_map(|prefix| url.strip_prefix(prefix))?
    .trim_end_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    let (owner, repo) = path.split_once('/')?;
    if [owner, repo].iter().all(|s| {
        !s.is_empty()
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
    }) {
        Some(format!("github.com/{path}"))
    } else {
        None
    }
}

fn verify_pr(repo: &str, head: &str, base: &str, tip: &str, trunk: &str) -> Result<bool> {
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
        || !git::has_cutoff_commit(merge)?
        || !git::is_ancestor(merge, trunk)?
    {
        return Err(invalid);
    }
    Ok(true)
}
