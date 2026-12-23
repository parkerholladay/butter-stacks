use crate::{
    CliResult as Result, Diagnostic, create, failure,
    git::{self, run_git},
    nav, stack,
    upstream::Upstream,
    warning,
};
use github::{CommentCheck, Entry, Github};
use std::collections::HashMap;

mod github;
mod output;
mod remote;
pub(super) use remote::{Publication, read_publications};

const DETAILS: &str = "
Publish GitHub PRs through the current tracked branch. --stack adds its descendants.
--no-verify skips the local pre-push hook for each push.
--no-web skips opening the last published PR after interactive success.
--dry-run previews changes using authenticated gh reads without pushing or writing.";

#[derive(Default)]
pub(super) struct Options {
    pub(super) stack: bool,
    pub(super) dry_run: bool,
    pub(super) no_verify: bool,
    pub(super) no_web: bool,
}

pub(super) fn parse_args(args: &[String]) -> Result<Options> {
    let mut options = Options::default();
    for arg in args {
        match arg.as_str() {
            "--stack" if !options.stack => options.stack = true,
            "--dry-run" if !options.dry_run => options.dry_run = true,
            "--no-verify" if !options.no_verify => options.no_verify = true,
            "--no-web" if !options.no_web => options.no_web = true,
            _ => {
                return Err(Diagnostic::usage(
                    "bs submit [--stack] [--no-verify] [--no-web] [--dry-run]",
                )
                .text(DETAILS));
            }
        }
    }
    Ok(options)
}

pub(super) fn run(args: &[String], invocation: &mut crate::Invocation) -> Result<()> {
    let options = parse_args(args)?;
    git::require_supported_version()?;
    let retry = format!("bs submit {}", args.join(" "));
    submit(options, invocation).map_err(|error| {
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
    tip: &'a str,
    base: &'a str,
    action: PullAction,
}

enum PullAction {
    Create(String),
    Existing { pull: github::Pull, retarget: bool },
}

fn submit(options: Options, invocation: &mut crate::Invocation) -> Result<()> {
    let preview = options.dry_run;
    if !preview {
        invocation.status("Checking stack and existing PRs…");
    }
    create::ensure_no_operation_files()?;
    let current = run_git(&["symbolic-ref", "--quiet", "--no-recurse", "HEAD"])
        .map_err(|_| warning("switch to a tracked branch before submitting"))?;
    let current = current.trim_end_matches(['\r', '\n']);
    let (common, path) = stack::get_state_paths()?;
    let bytes = std::fs::read(path).map_err(stack::read_error)?;
    let mut state = stack::parse_state(&bytes)?;
    let mut inspection = stack::inspect_state(&state)?;
    let mut selected = select_layers(&state, current, options.stack);
    let repairs =
        stack::native::RepairPlan::resolve(&common, &bytes, &state, &inspection, &selected);
    if !repairs.is_empty() {
        repairs.apply(&mut state, &mut inspection);
        selected = select_layers(&state, current, options.stack);
    }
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
    repairs.persist(&state, &inspection, preview, invocation)?;
    let output = if invocation.quiet && !preview {
        output::Output::plain()
    } else {
        output::Output::stdout(preview, invocation.stdout())
    };
    let find_comment = |layer: &Layer, number| {
        gh.find_comment(number).map_err(|e| {
            e.context(format!(
                "checking comments for {} (#{number}): ",
                layer.head
            ))
        })
    };
    if preview {
        println!("{}", output.header(&upstream.remote));
        for layer in &layers {
            println!(
                "{}",
                output.result(layer, gh.repo, entries[layer.index].number)
            );
        }
        for layer in &layers {
            if let Some(number) = entries[layer.index].number {
                find_comment(layer, number)?;
            }
        }
        return Ok(());
    }
    {
        let mut observations = remote::Observations::default();
        let publication = layers.iter().try_for_each(|layer| -> Result<()> {
            push(&upstream.remote, layer.head, options.no_verify)?;
            let row = observations.record_push(layer.head, layer.tip);
            let (number, pr) = layer.publish_pr(&gh)?;
            row["pr"] = pr;
            entries[layer.index].number = Some(number);
            invocation.completed(output.result(layer, gh.repo, Some(number)));
            Ok(())
        });
        if let Err(error) = observations.save(&common, gh.repo, &upstream.remote) {
            eprintln!(
                "{}",
                warning("could not update remote cache")
                    .detail(error)
                    .text("; local branch and PR information may be outdated")
                    .report(invocation.stderr())
            );
        }
        publication?;
        invocation.status("Updating stack navigation comments…");
    }
    for chunk in layers.chunks(5) {
        let batch: Vec<_> = chunk
            .iter()
            .map(|layer| {
                let number = entries[layer.index].number.unwrap();
                (number, github::navigation(&entries, layer.index))
            })
            .collect();
        let checks = gh.check_comments(&batch)?;
        for ((layer, (number, body)), check) in chunk.iter().zip(batch).zip(checks) {
            let existing = match check {
                CommentCheck::Current => continue,
                CommentCheck::Create => None,
                CommentCheck::Verify => find_comment(layer, number)?,
            };
            if existing.as_ref().is_none_or(|comment| comment.body != body) {
                gh.write_comment(number, existing.as_ref(), &body)?;
                if invocation.quiet {
                    invocation.completed(format_args!("Wrote navigation comment for #{number}"));
                }
            }
        }
    }
    if !options.no_web
        && invocation.is_interactive()
        && let Some(layer) = layers.last()
        && let Err(warning) = gh.open_pr(entries[layer.index].number.unwrap())
    {
        eprintln!("{}", warning.report(invocation.stderr()));
    }
    Ok(())
}

fn select_layers<'a>(
    state: &'a stack::StackState,
    current: &str,
    include_descendants: bool,
) -> Vec<&'a stack::Edge> {
    if include_descendants {
        state.relative(current)
    } else {
        state.path(current)
    }
}

fn validate(
    selected: &[&stack::Edge],
    inspection: &stack::Inspection,
    remote_trunk: &str,
) -> Result<()> {
    let trunk = &selected[0].parent;
    for edge in selected {
        let head = short(&edge.child);
        if head == remote_trunk {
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
        // Inspection already proved the fresh cutoff is an ancestor of this tip.
        let parent_moved = parent != &edge.cutoff;
        if tip == &edge.cutoff || (parent_moved && git::is_ancestor(tip, parent)?) {
            return Err(warning(format!("empty layer {head}"))
                .text("; add a commit or check for landed work with ")
                .command("bs sync"));
        }
        if parent_moved && &edge.parent != trunk && !git::is_ancestor(parent, tip)? {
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
    inspection: &'a stack::Inspection,
    remote_trunk: &'a str,
    gh: &Github,
) -> Result<(Vec<Layer<'a>>, Vec<Entry>)> {
    let mut layers = Vec::new();
    let mut entries = Vec::new();
    let mut depths = HashMap::new();
    let heads: Vec<_> = tree
        .iter()
        .map(|edge| {
            let tip = selected
                .iter()
                .any(|e| e.child == edge.child)
                .then(|| inspection.tips[&edge.child].oid.as_str());
            (short(&edge.child), tip)
        })
        .collect();
    let pulls = gh.find_prs(&heads)?;
    for ((edge, (head, tip)), pr) in tree.iter().zip(heads).zip(pulls) {
        let depth = depths.get(&edge.parent).copied().unwrap_or(0);
        let visible = tip.is_some() || pr.is_some();
        depths.insert(&edge.child, depth + usize::from(visible));
        if !visible {
            continue;
        }
        let index = entries.len();
        entries.push(Entry {
            depth,
            number: pr.as_ref().map(|pr| pr.number),
        });
        let Some(tip) = tip else {
            continue;
        };
        let base = if edge.parent == selected[0].parent {
            remote_trunk
        } else {
            short(&edge.parent)
        };
        let action = match pr {
            Some(pr) => PullAction::Existing {
                retarget: pr.base != base,
                pull: pr,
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
            tip,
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
            Self::Existing { pull, retarget } => match (pull.head_changed, retarget) {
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
    fn publish_pr(&self, gh: &Github) -> Result<(u64, serde_json::Value)> {
        let Layer { head, base, .. } = self;
        match &self.action {
            PullAction::Create(title) => gh
                .create_pr(head, base, title)
                .map_err(|e| e.context(format!("pushed {head}; creating PR against {base}: "))),
            PullAction::Existing { pull, retarget } => {
                let number = pull.number;
                let snapshot = if *retarget {
                    gh.retarget(number, head, base).map_err(|e| {
                        e.context(format!("pushed {head}; retargeting #{number} to {base}: "))
                    })?
                } else {
                    pull.snapshot.clone()
                };
                Ok((number, snapshot))
            }
        }
    }
}

fn push(remote: &str, head: &str, no_verify: bool) -> Result<()> {
    let reference = format!("refs/heads/{head}");
    let lease = format!("--force-with-lease={reference}");
    let refspec = format!("{reference}:{reference}");
    let mut args = vec![
        "push",
        "--set-upstream",
        "--no-follow-tags",
        "--recurse-submodules=no",
        &lease,
        "--force-if-includes",
    ];
    if no_verify {
        args.push("--no-verify");
    }
    args.extend(["--", remote, &refspec]);
    run_git(&args).map(|_| ()).map_err(|e| {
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
                pull: super::github::Pull {
                    number: 42,
                    base: "main".into(),
                    head_changed,
                    snapshot: serde_json::Value::Null,
                },
                retarget,
            };

            assert_eq!(
                action.status(),
                expected,
                "{head_changed:?}, retarget={retarget}"
            );
        }
    }
}
