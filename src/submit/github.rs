use super::{Diagnostic, Result};
use crate::{failure, warning};
use serde_json::Value;
use std::process::Command;

pub(super) struct Github<'a> {
    pub repo: &'a str,
    viewer: u64,
}

pub(super) struct Pull {
    pub number: u64,
    pub base: String,
    pub head_changed: Option<bool>,
}

pub(super) struct Comment {
    id: u64,
    pub body: String,
}

fn api(method: &str, path: &str, fields: &[(&str, &str)], paginate: bool) -> Result<Vec<u8>> {
    let mut command = Command::new("gh");
    command.args(["api", "--hostname", "github.com", "--method", method, path]);
    if paginate {
        command.arg("--paginate");
    }
    for (name, value) in fields {
        command.arg("-f").arg(format!("{name}={value}"));
    }
    let output = command
        .env("GH_PROMPT_DISABLED", "1")
        .output()
        .map_err(|e| {
            warning("install GitHub CLI (gh)")
                .text(" and run ")
                .command("gh auth login")
                .detail(e)
        })?;
    if !output.status.success() {
        return Err(
            Diagnostic::failed_command(format!("gh {method} {path}")).github_access(&output.stderr)
        );
    }
    Ok(output.stdout)
}

fn object(method: &str, path: &str, fields: &[(&str, &str)]) -> Result<Value> {
    serde_json::from_slice(&api(method, path, fields, false)?)
        .map_err(|error| invalid_response(path, error))
}

fn invalid_response(path: &str, error: serde_json::Error) -> Diagnostic {
    failure(format!("invalid gh response for {path}")).detail(error)
}

fn id(value: &Value) -> Result<u64> {
    value
        .as_u64()
        .filter(|n| *n > 0)
        .ok_or_else(|| "invalid GitHub ID or PR number".into())
}

impl<'a> Github<'a> {
    pub fn connect(repo: &'a str) -> Result<Self> {
        let viewer = id(&object("GET", "user", &[])?["id"])?;
        Ok(Self { repo, viewer })
    }

    fn list(&self, route: &str, fields: &[(&str, &str)]) -> Result<Vec<Value>> {
        let path = format!("repos/{}/{route}", self.repo);
        let bytes = api("GET", &path, fields, true)?;
        let mut pages = serde_json::Deserializer::from_slice(&bytes).into_iter::<Vec<Value>>();
        let mut items = pages
            .next()
            .ok_or_else(|| format!("empty gh response for {path}"))?
            .map_err(|e| invalid_response(&path, e))?;
        for page in pages {
            items.extend(page.map_err(|e| invalid_response(&path, e))?);
        }
        Ok(items)
    }

    pub fn find_pr(&self, head: &str, tip: Option<&str>) -> Result<Option<Pull>> {
        let owner = self.repo.split_once('/').unwrap().0;
        let pulls = self
            .list(
                "pulls",
                &[("state", "all"), ("head", &format!("{owner}:{head}"))],
            )
            .map_err(|e| e.context(format!("reading PRs for {head}: ")))?;
        let mut open = None;
        let mut closed = false;
        for pr in pulls {
            let source = &pr["head"];
            let invalid = || failure(format!("cannot verify PR information for {head}"));
            let branch = source["ref"].as_str().ok_or_else(invalid)?;
            let repo = source["repo"]["full_name"].as_str().ok_or_else(invalid)?;
            if branch != head || !repo.eq_ignore_ascii_case(self.repo) {
                continue;
            }
            match pr["state"].as_str() {
                Some("open") if open.is_none() => {
                    open = Some(Pull {
                        number: id(&pr["number"])?,
                        base: pr["base"]["ref"].as_str().ok_or_else(invalid)?.to_owned(),
                        head_changed: tip.zip(source["sha"].as_str()).and_then(|(tip, sha)| {
                            (sha.len() == tip.len() && sha.bytes().all(|b| b.is_ascii_hexdigit()))
                                .then(|| !tip.eq_ignore_ascii_case(sha))
                        }),
                    });
                }
                Some("open") => {
                    return Err(warning(format!("ambiguous open PRs for {head}"))
                        .text("; resolve duplicate PRs first"));
                }
                Some("closed") => {
                    let sha = source["sha"].as_str().ok_or_else(invalid)?;
                    closed |= tip.is_some_and(|t| t == sha);
                }
                _ => return Err(invalid()),
            }
        }
        if closed && open.is_none() {
            return Err(
                warning(format!("a closed or merged PR already covers {head}"))
                    .text("; inspect it before submitting new work"),
            );
        }
        Ok(open)
    }

    pub fn create_pr(&self, head: &str, base: &str, title: &str) -> Result<u64> {
        let response = object(
            "POST",
            &format!("repos/{}/pulls", self.repo),
            &[("head", head), ("base", base), ("title", title)],
        )?;
        id(&response["number"])
    }

    pub fn retarget(&self, number: u64, base: &str) -> Result<()> {
        object(
            "PATCH",
            &format!("repos/{}/pulls/{number}", self.repo),
            &[("base", base)],
        )?;
        Ok(())
    }

    pub fn find_comment(&self, number: u64) -> Result<Option<Comment>> {
        let mut found = None;
        for item in self.list(&format!("issues/{number}/comments"), &[])? {
            let body = item["body"].as_str().ok_or("invalid GitHub comment body")?;
            if !body.contains(MARKER) {
                continue;
            }
            if found.is_some()
                || id(&item["user"]["id"])? != self.viewer
                || !is_navigation(body, number)
            {
                return Err(warning(format!("conflicting Butter comment on #{number}"))
                    .text("; review edited, foreign or duplicate comments before retrying"));
            }
            found = Some(Comment {
                id: id(&item["id"])?,
                body: body.to_owned(),
            });
        }
        Ok(found)
    }

    pub fn write_comment(&self, number: u64, existing: Option<&Comment>, body: &str) -> Result<()> {
        let (method, path) = match existing {
            Some(comment) => ("PATCH", format!("issues/comments/{}", comment.id)),
            None => ("POST", format!("issues/{number}/comments")),
        };
        object(
            method,
            &format!("repos/{}/{path}", self.repo),
            &[("body", body)],
        )
        .map_err(|e| e.context(format!("writing comment for #{number}: ")))?;
        Ok(())
    }
}

const MARKER: &str = "<!-- butter-stacks:navigation:v1 -->";
const HEADING: &str = "\n**Butter Stacks**\n\n";
const LEGACY: &str = "\n**Butter stack**\n\n";
const CURRENT: &str = " ← current";

pub(super) struct Entry {
    pub depth: usize,
    pub number: Option<u64>,
}

fn connector(lane: usize, children: usize) -> String {
    let mut graph = format!("`{}◯", "│ ".repeat(lane));
    if children > 1 {
        graph.push_str(&"─┴".repeat(children - 2));
        graph.push_str("─┘");
    }
    graph.push('`');
    graph
}

pub(super) fn navigation(entries: &[Entry], index: usize) -> String {
    let has_fork = entries
        .windows(2)
        .any(|pair| pair[1].depth <= pair[0].depth);
    let mut rows = Vec::new();
    let mut pending = Vec::new();
    let mut lanes = 0;
    for i in 0..entries.len() {
        // Each subtree closes in its starting lane after all its children.
        pending.push((i, lanes));
        let next_depth = entries.get(i + 1).map_or(0, |entry| entry.depth);
        while pending.len() > next_depth {
            let (row, lane) = pending.pop().unwrap();
            let prefix = if has_fork {
                connector(lane, lanes - lane)
            } else {
                "-".to_owned()
            };
            let link = entries[row]
                .number
                .map_or_else(|| "?".into(), |n| n.to_string());
            let current = if row == index { CURRENT } else { "" };
            rows.push(format!("{prefix} #{link}{current}"));
            lanes = lane + 1;
        }
    }
    let separator = if has_fork { "\n\n" } else { "\n" };
    format!("{MARKER}{HEADING}{}", rows.join(separator))
}

fn is_navigation(body: &str, number: u64) -> bool {
    let Some(body) = body.strip_prefix(MARKER) else {
        return false;
    };
    let legacy = body.starts_with(LEGACY);
    let Some(rows) = body.strip_prefix(if legacy { LEGACY } else { HEADING }) else {
        return false;
    };
    let tree = !legacy && rows.starts_with('`');
    let indented = legacy && rows.contains("\n ");
    let mut seen = std::collections::HashSet::new();
    let mut lanes = 0;
    let mut depth = 0;
    let mut has_fork = false;
    for row in rows.split(if tree { "\n\n" } else { "\n" }) {
        let Some((prefix, link)) = row.split_once(" #") else {
            return false;
        };
        let Ok(n) = link.strip_suffix(CURRENT).unwrap_or(link).parse::<u64>() else {
            return false;
        };
        let current = if n == number { CURRENT } else { "" };
        if n == 0 || !seen.insert(n) || link != format!("{n}{current}") {
            return false;
        }
        if tree {
            let lane = prefix.matches("│ ").count();
            if lane > lanes || prefix != connector(lane, lanes - lane) {
                return false;
            }
            has_fork |= lanes - lane > 1;
            lanes = lane + 1;
        } else if indented {
            let next = prefix.len() / 2;
            if (next == 0) != (seen.len() == 1)
                || next > depth + 1
                || prefix != format!("{}-", "  ".repeat(next))
            {
                return false;
            }
            has_fork |= next > 0 && next <= depth;
            depth = next;
        } else if prefix != "-" {
            return false;
        }
    }
    seen.contains(&number) && (!tree || lanes == 1) && (tree || indented) == has_fork
}

#[cfg(test)]
mod tests {
    use super::is_navigation;

    #[test]
    fn renders_flat_navigation_tip_first_with_the_current_layer_marked() {
        let entries = [(0, Some(11)), (1, Some(24)), (2, None)]
            .map(|(depth, number)| super::Entry { depth, number });

        let body = super::navigation(&entries, 1);

        assert_eq!(
            body,
            "<!-- butter-stacks:navigation:v1 -->\n**Butter Stacks**\n\n- #?\n- #24 ← current\n- #11"
        );
    }

    #[test]
    fn renders_fork_connectors_and_marks_the_selected_input_not_the_output_index() {
        let entries = [(0, Some(11)), (1, Some(24)), (1, None), (1, Some(38))]
            .map(|(depth, number)| super::Entry { depth, number });

        let body = super::navigation(&entries, 3);

        assert_eq!(
            body,
            "<!-- butter-stacks:navigation:v1 -->\n**Butter Stacks**\n\n\
             `◯` #24\n\n`│ ◯` #?\n\n`│ │ ◯` #38 ← current\n\n`◯─┴─┘` #11"
        );
    }

    #[test]
    fn is_navigation_validates_tree_and_flat_rows() {
        for (rows, expected) in [
            ("`◯` #2\n\n`│ ◯` #3\n\n`◯─┘` #1 ← current", true),
            ("- #2\n- #1 ← current", true),
            ("`◯` #2\n\n`│ ◯` #3\n\n`◯─┴` #1 ← current", false),
            ("`◯` #2\n\n`│ ◯` #3\n\n`│ ◯` #1 ← current", false),
            ("`◯` #2 ← current\n\n`│ ◯` #3\n\n`◯─┘` #1", false),
            ("`◯` #2\n\n`│ ◯` #2\n\n`◯─┘` #1 ← current", false),
            ("- #0\n- #1 ← current", false),
        ] {
            let body = format!("<!-- butter-stacks:navigation:v1 -->\n**Butter Stacks**\n\n{rows}");

            assert_eq!(is_navigation(&body, 1), expected, "{body}");
        }
    }
}
