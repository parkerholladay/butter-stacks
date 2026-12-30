mod guide;

use std::{
    io::{self, Read, Write},
    process::ExitCode,
};

use serde::{Deserialize, Deserializer, Serialize};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Create {
    command: String,
    depth: String,
    outcome: String,
    #[serde(default, deserialize_with = "present")]
    parent: Option<String>,
    #[serde(default, deserialize_with = "present")]
    branch: Option<String>,
    #[serde(default, deserialize_with = "present")]
    parent_oid: Option<String>,
    #[serde(default, deserialize_with = "present")]
    branch_oid: Option<String>,
    #[serde(default, deserialize_with = "present")]
    staging: Option<String>,
    #[serde(default, deserialize_with = "present")]
    no_verify: Option<bool>,
    #[serde(default, deserialize_with = "present")]
    staging_result: Option<String>,
    #[serde(default, deserialize_with = "present")]
    cleanup: Option<String>,
}

// Omission is allowed for some outcomes, explicit null never is.
fn present<'de, D: Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}

#[derive(Serialize)]
struct Response {
    lesson: String,
}

enum Mode {
    Plain,
    Render,
    Guide,
}

fn main() -> ExitCode {
    let mut args = std::env::args_os().skip(1);
    let mode = match (args.next(), args.next()) {
        (None, None) => Mode::Plain,
        (Some(arg), None) if arg == "--render" => Mode::Render,
        (Some(arg), None) if arg == "--guide" => Mode::Guide,
        _ => return reject_input(),
    };
    let mut input = Vec::new();
    if io::stdin().take(4097).read_to_end(&mut input).is_err()
        || input.len() > 4096
        || !input.trim_ascii_start().starts_with(b"{")
    {
        return reject_input();
    }
    let lesson = match mode {
        Mode::Guide => guide::render(&input),
        Mode::Plain | Mode::Render => serde_json::from_slice::<Create>(&input)
            .ok()
            .and_then(|facts| facts.render(matches!(mode, Mode::Render))),
    };
    let Some(lesson) = lesson else {
        return reject_input();
    };
    let output = if matches!(mode, Mode::Plain) {
        lesson.into_bytes()
    } else {
        let Ok(bytes) = serde_json::to_vec(&Response { lesson }) else {
            return reject_input();
        };
        if bytes.len() > 32768 {
            return reject_input();
        }
        bytes
    };
    if io::stdout().write_all(&output).is_err() {
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

fn reject_input() -> ExitCode {
    eprintln!("bs-education: expected one valid request (up to 4096 bytes)");
    ExitCode::FAILURE
}

fn quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

fn is_safe_branch(name: &str) -> bool {
    !matches!(name, "@" | "HEAD")
        && !name.starts_with('-')
        && !name.ends_with('.')
        && !name.contains("..")
        && !name.contains("@{")
        && name
            .bytes()
            .all(|b| b.is_ascii_graphic() && !b"~^:?*[\\".contains(&b))
        && name
            .split('/')
            .all(|part| !part.is_empty() && !part.starts_with('.') && !part.ends_with(".lock"))
}

fn is_oid(value: &str) -> bool {
    matches!(value.len(), 40 | 64)
        && value
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        && value.contains(|c| c != '0')
}

impl Create {
    fn render(&self, is_render: bool) -> Option<String> {
        let outcome = self.outcome.as_str();
        let is_preview = matches!(outcome, "plan_branch" | "plan_commit" | "plan_failed");
        let is_success = matches!(outcome, "branch_only" | "committed");
        if self.command != "create"
            || !matches!(self.depth.as_str(), "standard" | "deep")
            || self.no_verify.is_some() != is_render
            || self.staging.is_some() != is_render
            || (!is_render && !is_success)
        {
            return None;
        }
        let staging = self.describe_staging(is_preview)?;
        let cleanup = match (outcome, self.cleanup.as_deref()) {
            (_, None) => "",
            ("switch_failed" | "commit_failed", Some("removed")) => {
                "After checking the source checkout, Butter Stacks removed the unchanged child.\n"
            }
            ("switch_failed" | "commit_failed", Some("incomplete")) => {
                "Branch cleanup was incomplete. Check HEAD and the refs before changing either.\n"
            }
            _ => return None,
        };
        let (parent, branch, cutoff) = match (
            self.parent.as_deref(),
            self.branch.as_deref(),
            self.parent_oid.as_deref(),
        ) {
            (Some(p), Some(b), Some(id))
                if is_safe_branch(p)
                    && is_safe_branch(b)
                    && p != b
                    && !p.starts_with(&format!("{b}/"))
                    && !b.starts_with(&format!("{p}/"))
                    && is_oid(id) =>
            {
                (p, b, id)
            }
            (None, None, None) if matches!(outcome, "failed" | "plan_failed") => ("", "", ""),
            _ => return None,
        };
        let tip = self.branch_oid.as_deref();
        let has_tip = is_success || matches!(outcome, "tracking_failed" | "cleanup_failed");
        if has_tip != tip.is_some() || tip.is_some_and(|id| !is_oid(id) || id.len() != cutoff.len())
        {
            return None;
        }
        let has_commit = tip.is_some_and(|id| id != cutoff);
        if (is_success && has_commit != (outcome == "committed"))
            || (self.staging_result.as_deref() == Some("alternate_ready")
                && (has_commit || outcome == "commit_failed"))
        {
            return None;
        }
        let mut text = staging;
        if is_success || matches!(outcome, "plan_branch" | "plan_commit") {
            text.push_str(&self.render_workflow(parent, branch, cutoff, has_commit)?);
        } else {
            text.push_str(&self.render_stop(parent, branch, cutoff, cleanup)?);
        }
        if self.no_verify == Some(true)
            && (has_commit || matches!(outcome, "plan_commit" | "commit_failed"))
        {
            text.push_str(include_str!("../lessons/no-verify.md"));
        }
        Some(text.replace("\r\n", "\n"))
    }

    fn render_workflow(
        &self,
        parent: &str,
        branch: &str,
        cutoff: &str,
        has_commit: bool,
    ) -> Option<String> {
        let commit = match (has_commit || self.outcome == "plan_commit", self.no_verify) {
            (false, _) => "",
            (true, Some(true)) => "\n    git commit --no-verify",
            (true, _) => "\n    git commit",
        };
        let mut text;
        if matches!(self.outcome.as_str(), "branch_only" | "committed") {
            let result = if has_commit {
                format!(
                    include_str!("../lessons/committed.md"),
                    tip = self.branch_oid.as_deref()?
                )
            } else {
                include_str!("../lessons/branch-only.md").to_owned()
            };
            text = format!(
                include_str!("../lessons/create.md"),
                parent = quote(parent),
                branch = quote(branch),
                cutoff = cutoff,
                commit = commit,
                result = result,
            );
            if self.depth == "deep" {
                text.push_str(&format!(
                    include_str!("../lessons/deep.md"),
                    parent_ref = quote(&format!("refs/heads/{parent}")),
                    branch_ref = quote(&format!("refs/heads/{branch}")),
                ));
            }
        } else {
            let result = if self.outcome == "plan_commit" {
                include_str!("../lessons/plan-commit.md")
            } else {
                include_str!("../lessons/plan-branch.md")
            };
            text = format!(
                include_str!("../lessons/plan.md"),
                parent = quote(parent),
                branch = quote(branch),
                cutoff = cutoff,
                commit = commit,
                result = result,
            );
            if self.depth == "deep" {
                text.push_str(&format!(
                    include_str!("../lessons/plan-deep.md"),
                    parent_ref = quote(&format!("refs/heads/{parent}")),
                ));
            }
        }
        Some(text)
    }

    fn render_stop(
        &self,
        parent: &str,
        branch: &str,
        cutoff: &str,
        cleanup: &str,
    ) -> Option<String> {
        let branch = quote(branch);
        let context = if cutoff.is_empty() {
            String::new()
        } else {
            format!(
                "Requested child: {branch} from {} at {cutoff}.\n",
                quote(parent)
            )
        };
        let tip = self.branch_oid.as_deref();
        let stop = match self.outcome.as_str() {
            "failed" => include_str!("../lessons/early.md").to_owned(),
            "plan_failed" => include_str!("../lessons/plan-stop.md").to_owned(),
            "publish_failed" => include_str!("../lessons/publication.md").to_owned(),
            "switch_failed" => format!(include_str!("../lessons/switch.md"), branch = branch),
            "commit_failed" => format!(include_str!("../lessons/commit-stop.md"), branch = branch),
            "tracking_failed" | "cleanup_failed" => {
                let tip = tip?;
                let result = if tip == cutoff {
                    "The child shared the parent's tip. No commit was made.".to_owned()
                } else {
                    format!(include_str!("../lessons/committed.md"), tip = tip)
                };
                let tracking = if self.outcome == "tracking_failed" {
                    include_str!("../lessons/tracking.md")
                } else {
                    include_str!("../lessons/cleanup.md")
                };
                format!("{}\n\n{tracking}", result.trim_end())
            }
            _ => return None,
        };
        let mut text = format!(
            include_str!("../lessons/stop.md"),
            context = context,
            stop = stop.trim_end(),
            cleanup = cleanup,
        );
        if self.depth == "deep" {
            text.push_str(include_str!("../lessons/stop-deep.md"));
        }
        Some(text)
    }

    fn describe_staging(&self, is_preview: bool) -> Option<String> {
        let action = match self.staging.as_deref() {
            None | Some("keep") if self.staging_result.is_none() => {
                return Some(match self.outcome.as_str() {
                    "failed" | "plan_failed" => String::new(),
                    _ if self.staging.is_none() => String::new(),
                    _ if is_preview => {
                        "Dry run: use the current index without staging more.\n\n".into()
                    }
                    _ => "Butter Stacks used the current index without staging more.\n\n".into(),
                });
            }
            Some("all") => "`git add -A` (tracked changes and non-ignored new files)",
            Some("update") => "`git add -u` (tracked changes only, including deletions)",
            _ => return None,
        };
        if is_preview && self.staging_result.is_some() {
            return None;
        }
        Some(match self.staging_result.as_deref() {
            None if is_preview => format!("Dry run staging choice: {action}.\n\n"),
            None => format!("Staging choice: {action}.\n\n"),
            Some("live") => format!("Ran {action}\non the live index.\n\n"),
            Some("alternate_only") if self.outcome == "failed" => {
                format!("Ran {action}\non a temporary index; installation was not confirmed.\n\n")
            }
            Some("alternate_ready") => {
                format!(
                    "Ran {action}\non a temporary index. Staging finished with no changes to commit.\n\n"
                )
            }
            _ => return None,
        })
    }
}
