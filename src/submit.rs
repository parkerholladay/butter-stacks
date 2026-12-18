use crate::{
    CliResult as Result, Diagnostic, create, failure,
    git::{self, run_git},
    nav, stack,
    upstream::Upstream,
    warning,
};
use github::{Entry, Github};
use std::collections::HashMap;

mod github;
mod output;

const DETAILS: &str = "
Publish GitHub PRs through the current tracked branch. --stack adds its descendants.
--dry-run previews changes using authenticated gh reads without pushing or writing.";

pub(super) fn run(args: &[String], invocation: &mut crate::Invocation) -> Result<()> {
    let (mut include_descendants, mut preview) = (false, false);
    for arg in args {
        match arg.as_str() {
            "--stack" if !include_descendants => include_descendants = true,
            "--dry-run" if !preview => preview = true,
            _ => return Err(Diagnostic::usage("bs submit [--stack] [--dry-run]").text(DETAILS)),
        }
    }
    git::require_supported_version()?;
    let retry = format!("bs submit {}", args.join(" "));
    submit(include_descendants, preview, invocation).map_err(|error| {
        error
            .text("\nResolve the issue and rerun ")
            .command(retry.trim_end())
            .text(".")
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
        .map_err(|_| warning("switch to a tracked branch before submitting"))?;
    let current = current.trim_end_matches(['\r', '\n']);
    let (_, path) = stack::get_state_paths()?;
    let bytes = std::fs::read(path).map_err(stack::read_error)?;
    let state = stack::parse_state(&bytes)?;
    let inspection = stack::inspect_state(&state)?;
    let selected = if include_descendants {
        state.relative(current)
    } else {
        state.path(current)
    };
    let root = selected.first().ok_or_else(stack::untracked_branch)?;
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
        output::Output::stdout(preview, invocation.stdout())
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
        let existing = gh.find_comment(number).map_err(|e| {
            e.context(format!(
                "checking comments for {} (#{number}): ",
                layer.head
            ))
        })?;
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
        return Err(warning("configure a direct local branch as trunk"));
    }
    for edge in selected {
        let head = short(&edge.child);
        if head == remote_trunk || nav::is_symbolic_branch(&edge.child)? {
            return Err(warning(format!("cannot publish {head}"))
                .text("; choose a direct branch distinct from remote trunk"));
        }
        if inspection.stale.contains(&edge.child) {
            return Err(warning(format!("stale cutoff for {head}"))
                .inspect("bs ls")
                .text(" and run ")
                .command(format!("bs track --refresh {}", nav::bash_quote(head))));
        }
        let tip = &inspection.tips[&edge.child].oid;
        let parent = &inspection.tips[&edge.parent].oid;
        if tip == &edge.cutoff || git::is_ancestor(tip, parent)? {
            return Err(warning(format!("empty layer {head}"))
                .text("; add a commit or check for landed work with ")
                .command("bs sync"));
        }
        if &edge.parent != trunk && !git::is_ancestor(parent, tip)? {
            return Err(
                warning(format!("{head} does not include {}", short(&edge.parent)))
                    .text("; run ")
                    .command("bs restack")
                    .text(" first"),
            );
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
                    return Err(warning(format!(
                        "add a commit subject to {head} before creating a PR"
                    )));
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
    fn status(&self) -> Option<&'static str> {
        match self {
            Self::Create(_) => Some("created"),
            Self::Existing {
                retarget,
                head_changed,
                ..
            } => match (head_changed, retarget) {
                (Some(true), true) => Some("updated, retargeted"),
                (_, true) => Some("retargeted"),
                (Some(true), false) => Some("updated"),
                (Some(false), false) => Some("up to date"),
                (None, false) => None,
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
                .map_err(|e| e.context(format!("pushed {head}; creating PR against {base}: ")))?,
            PullAction::Existing {
                number, retarget, ..
            } => {
                if *retarget {
                    gh.retarget(*number, base).map_err(|e| {
                        e.context(format!("pushed {head}; retargeting #{number} to {base}: "))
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
        failure(format!("push of {head} stopped")).text(format!(
            ": {e}; inspect remote changes and reconcile before retrying"
        ))
    })
}

#[cfg(test)]
mod tests {
    use super::PullAction;

    #[test]
    fn reports_publication_changes_without_claiming_an_unknown_head_is_up_to_date() {
        assert_eq!(PullAction::Create("title".into()).status(), Some("created"));
        for (head_changed, retarget, expected) in [
            (Some(true), true, Some("updated, retargeted")),
            (Some(true), false, Some("updated")),
            (Some(false), true, Some("retargeted")),
            (Some(false), false, Some("up to date")),
            (None, true, Some("retargeted")),
            (None, false, None),
        ] {
            let action = PullAction::Existing {
                number: 42,
                retarget,
                head_changed,
            };

            assert_eq!(
                action.status(),
                expected,
                "{head_changed:?}, retarget={retarget}"
            );
        }
    }
}
