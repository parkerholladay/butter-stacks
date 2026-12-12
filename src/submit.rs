use crate::{
    create,
    git::{self, run_git},
    nav, stack,
    upstream::Upstream,
};
use github::Github;

mod github;

type Result<T> = std::result::Result<T, String>;
const USAGE: &str = "Usage: bs submit [--stack] [--dry-run]
Publish GitHub PRs through the current tracked branch, or the whole stack with --stack.
--dry-run previews changes using authenticated gh reads without pushing or writing.";

pub(super) fn run(args: &[String]) -> Result<()> {
    if matches!(args, [flag] if flag == "-h" || flag == "--help") {
        println!("{USAGE}");
        return Ok(());
    }
    let (mut whole, mut preview) = (false, false);
    for arg in args {
        match arg.as_str() {
            "--stack" if !whole => whole = true,
            "--dry-run" if !preview => preview = true,
            _ => return Err(USAGE.into()),
        }
    }
    git::require_supported_version()?;
    let retry = format!("bs submit {}", args.join(" "));
    submit(whole, preview).map_err(|error| {
        format!(
            "{error}\nResolve the issue and rerun `{}`.",
            retry.trim_end()
        )
    })
}

fn short(reference: &str) -> &str {
    reference.strip_prefix("refs/heads/").unwrap()
}

struct Layer<'a> {
    head: &'a str,
    base: &'a str,
    action: PullAction,
}

enum PullAction {
    Create(String),
    Retarget(u64),
    Keep(u64),
}

fn submit(whole: bool, preview: bool) -> Result<()> {
    create::ensure_no_operation_files()?;
    let current = run_git(&["symbolic-ref", "--quiet", "--no-recurse", "HEAD"])
        .map_err(|_| "switch to a tracked branch before submitting")?;
    let current = current.trim_end_matches(['\r', '\n']);
    let (_, path) = stack::get_state_paths()?;
    let bytes = std::fs::read(path)
        .map_err(|e| format!("cannot read stack metadata: {e}; check `bs init`"))?;
    let state = stack::parse_state(&bytes)?;
    let inspection = stack::inspect_state(&state)?;
    let (chain, through_current) = state
        .chains()
        .into_iter()
        .find_map(|chain| {
            let index = chain.iter().position(|e| e.child == current)?;
            Some((chain, index + 1))
        })
        .ok_or("switch to a tracked branch or run `bs track`")?;
    let count = if whole { chain.len() } else { through_current };
    let upstream = Upstream::resolve(&state.trunk)?;
    validate(&chain[..count], &inspection, &upstream.base)?;
    let gh = Github::connect(upstream.publish_repo()?)?;
    let (layers, descendants) = prepare(&chain, count, &inspection, &upstream.base, &gh)?;
    if preview {
        println!("Dry run (no writes):");
    }
    let mut numbers = Vec::new();
    for layer in &layers {
        numbers.push(layer.publish(&gh, &upstream.remote, preview)?);
    }
    numbers.extend(descendants.into_iter().map(Some));
    for (index, layer) in layers.iter().enumerate() {
        let body = github::navigation(&numbers, index);
        let existing = match numbers[index] {
            Some(number) => gh.find_comment(number)?,
            None => None,
        };
        let action = match &existing {
            Some(comment) if comment.body == body => "keep",
            Some(_) => "update",
            None => "create",
        };
        println!("{action} comment for {}", layer.head);
        if preview {
            println!("{body}");
        } else if action != "keep" {
            gh.write_comment(numbers[index].unwrap(), existing.as_ref(), &body)?;
        }
    }
    Ok(())
}

fn validate(
    selected: &[&stack::Edge],
    inspection: &stack::Inspection,
    remote_trunk: &str,
) -> Result<()> {
    let trunk = &selected[0].parent;
    if nav::is_symbolic_branch(trunk)? {
        return Err("configure a direct local branch as trunk".into());
    }
    for edge in selected {
        let head = short(&edge.child);
        if head == remote_trunk || nav::is_symbolic_branch(&edge.child)? {
            return Err(format!(
                "cannot publish {head}; choose a direct branch distinct from remote trunk"
            ));
        }
        if inspection.stale.contains(&edge.child) {
            return Err(format!(
                "stale cutoff for {head}; inspect `bs ls` and run `bs track --refresh {}`",
                nav::bash_quote(head)
            ));
        }
        let tip = &inspection.tips[&edge.child].oid;
        let parent = &inspection.tips[&edge.parent].oid;
        if tip == &edge.cutoff || git::is_ancestor(tip, parent)? {
            return Err(format!(
                "empty layer {head}; add a commit or check for landed work with `bs sync`"
            ));
        }
        if &edge.parent != trunk && !git::is_ancestor(parent, tip)? {
            return Err(format!(
                "{head} does not include {}; run `bs restack` first",
                short(&edge.parent)
            ));
        }
    }

    Ok(())
}

fn prepare<'a>(
    chain: &[&'a stack::Edge],
    count: usize,
    inspection: &stack::Inspection,
    remote_trunk: &'a str,
    gh: &Github,
) -> Result<(Vec<Layer<'a>>, Vec<u64>)> {
    let mut layers = Vec::new();
    let mut descendants = Vec::new();
    for (index, edge) in chain.iter().enumerate() {
        let head = short(&edge.child);
        let tip = &inspection.tips[&edge.child].oid;
        let selected = index < count;
        let pr = gh.find_pr(head, selected.then_some(tip.as_str()))?;
        if !selected {
            if let Some(pr) = pr {
                descendants.push(pr.number);
            }
            continue;
        }
        let base = if index == 0 {
            remote_trunk
        } else {
            short(&edge.parent)
        };
        let action = match pr {
            Some(pr) if pr.base != base => PullAction::Retarget(pr.number),
            Some(pr) => PullAction::Keep(pr.number),
            None => {
                let title = run_git(&["show", "-s", "--format=%s", tip, "--"])?;
                if title.trim().is_empty() {
                    return Err(format!(
                        "add a commit subject to {head} before creating a PR"
                    ));
                }
                PullAction::Create(title.trim_end().to_owned())
            }
        };
        layers.push(Layer { head, base, action });
    }
    Ok((layers, descendants))
}

impl Layer<'_> {
    fn publish(&self, gh: &Github, remote: &str, preview: bool) -> Result<Option<u64>> {
        let Layer { head, base, .. } = self;
        println!("push {head} to {remote}; {head} -> {base}");
        if !preview {
            push(remote, head)?;
        }
        let number = match &self.action {
            PullAction::Create(title) => {
                println!("create PR for {head}: {title}");
                if preview {
                    return Ok(None);
                }
                gh.create_pr(head, base, title)?
            }
            PullAction::Retarget(n) => {
                println!("retarget PR #{n} to {base}");
                if !preview {
                    gh.retarget(*n, base)?;
                }
                *n
            }
            PullAction::Keep(n) => {
                println!("keep PR #{n}");
                *n
            }
        };
        println!("https://github.com/{}/pull/{number}", gh.repo);
        Ok(Some(number))
    }
}

fn push(remote: &str, head: &str) -> Result<()> {
    let reference = format!("refs/heads/{head}");
    run_git(&[
        "push",
        "--no-follow-tags",
        "--recurse-submodules=no",
        &format!("--force-with-lease={reference}"),
        "--force-if-includes",
        "--",
        remote,
        &format!("{reference}:{reference}"),
    ])
    .map(|_| ())
    .map_err(|e| {
        format!("push of {head} stopped: {e}; inspect remote changes and reconcile before retrying")
    })
}
