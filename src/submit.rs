use crate::{
    create,
    git::{self, run_git},
    nav, stack,
    upstream::Upstream,
};
use github::{Entry, Github};
use std::collections::HashMap;

mod github;
mod output;

type Result<T> = std::result::Result<T, String>;
const USAGE: &str = "Usage: bs submit [--stack] [--dry-run]
Publish GitHub PRs through the current tracked branch. --stack adds its descendants.
--dry-run previews changes using authenticated gh reads without pushing or writing.";

pub(super) fn run(args: &[String], invocation: &mut crate::Invocation) -> Result<()> {
    let (mut include_descendants, mut preview) = (false, false);
    for arg in args {
        match arg.as_str() {
            "--stack" if !include_descendants => include_descendants = true,
            "--dry-run" if !preview => preview = true,
            _ => return Err(USAGE.into()),
        }
    }
    git::require_supported_version()?;
    let retry = format!("bs submit {}", args.join(" "));
    submit(include_descendants, preview, invocation).map_err(|error| {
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
    index: usize,
    head: &'a str,
    base: &'a str,
    action: PullAction,
}

enum PullAction {
    Create(String),
    Existing {
        number: u64,
        retarget: bool,
        head_changed: Option<bool>,
    },
}

fn submit(
    include_descendants: bool,
    preview: bool,
    invocation: &mut crate::Invocation,
) -> Result<()> {
    create::ensure_no_operation_files()?;
    let current = run_git(&["symbolic-ref", "--quiet", "--no-recurse", "HEAD"])
        .map_err(|_| "switch to a tracked branch before submitting")?;
    let current = current.trim_end_matches(['\r', '\n']);
    let (_, path) = stack::get_state_paths()?;
    let bytes = std::fs::read(path)
        .map_err(|e| format!("cannot read stack metadata: {e}; check `bs init`"))?;
    let state = stack::parse_state(&bytes)?;
    let inspection = stack::inspect_state(&state)?;
    let selected = if include_descendants {
        state.relative(current)
    } else {
        state.path(current)
    };
    let root = selected
        .first()
        .ok_or("switch to a tracked branch or run `bs track`")?;
    let upstream = Upstream::resolve(&state.trunk)?;
    validate(&selected, &inspection, &upstream.base)?;
    let gh = Github::connect(upstream.publish_repo()?)?;
    let (layers, mut entries) = prepare(
        &state.subtree(&root.child),
        &selected,
        &inspection,
        &upstream.base,
        &gh,
    )?;
    let output = if invocation.quiet && !preview {
        output::Output::plain()
    } else {
        output::Output::stdout(preview)
    };
    if preview {
        println!("{}", output.header(&upstream.remote));
    }
    for layer in &layers {
        let entry = &mut entries[layer.index];
        if !preview {
            entry.number = Some(layer.publish(&gh, &upstream.remote)?);
            invocation.completed(output.result(layer, gh.repo, entry.number));
        } else {
            println!("{}", output.result(layer, gh.repo, entry.number));
        }
    }
    for layer in &layers {
        let Some(number) = entries[layer.index].number else {
            continue;
        };
        let existing = gh
            .find_comment(number)
            .map_err(|e| format!("checking comments for {} (#{number}): {e}", layer.head))?;
        if preview {
            continue;
        }
        let body = github::navigation(&entries, layer.index);
        if existing.as_ref().is_none_or(|comment| comment.body != body) {
            gh.write_comment(number, existing.as_ref(), &body)?;
            if invocation.quiet {
                invocation.completed(format_args!("Wrote navigation comment for #{number}"));
            }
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
    tree: &[&'a stack::Edge],
    selected: &[&stack::Edge],
    inspection: &stack::Inspection,
    remote_trunk: &'a str,
    gh: &Github,
) -> Result<(Vec<Layer<'a>>, Vec<Entry>)> {
    let mut layers = Vec::new();
    let mut entries = Vec::new();
    let mut depths = HashMap::new();
    for edge in tree {
        let head = short(&edge.child);
        let tip = &inspection.tips[&edge.child].oid;
        let publish = selected.iter().any(|e| e.child == edge.child);
        let pr = gh.find_pr(head, publish.then_some(tip.as_str()))?;
        let depth = depths.get(&edge.parent).copied().unwrap_or(0);
        let visible = publish || pr.is_some();
        depths.insert(&edge.child, depth + usize::from(visible));
        if !visible {
            continue;
        }
        let index = entries.len();
        entries.push(Entry {
            depth,
            number: pr.as_ref().map(|pr| pr.number),
        });
        if !publish {
            continue;
        }
        let base = if edge.parent == selected[0].parent {
            remote_trunk
        } else {
            short(&edge.parent)
        };
        let action = match pr {
            Some(pr) => PullAction::Existing {
                number: pr.number,
                retarget: pr.base != base,
                head_changed: pr.head_changed,
            },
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
        layers.push(Layer {
            index,
            head,
            base,
            action,
        });
    }
    Ok((layers, entries))
}

impl PullAction {
    fn status(&self) -> &'static str {
        match self {
            Self::Create(_) => "created",
            Self::Existing {
                retarget,
                head_changed,
                ..
            } => match (head_changed, retarget) {
                (Some(true), true) => "updated, retargeted",
                (_, true) => "retargeted",
                (Some(true), false) => "updated",
                (Some(false), false) => "up to date",
                (None, false) => "head unknown",
            },
        }
    }
}

impl Layer<'_> {
    fn publish(&self, gh: &Github, remote: &str) -> Result<u64> {
        let Layer { head, base, .. } = self;
        push(remote, head)?;
        let number = match &self.action {
            PullAction::Create(title) => gh
                .create_pr(head, base, title)
                .map_err(|e| format!("pushed {head}; creating PR against {base}: {e}"))?,
            PullAction::Existing {
                number, retarget, ..
            } => {
                if *retarget {
                    gh.retarget(*number, base).map_err(|e| {
                        format!("pushed {head}; retargeting #{number} to {base}: {e}")
                    })?;
                }
                *number
            }
        };
        Ok(number)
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
