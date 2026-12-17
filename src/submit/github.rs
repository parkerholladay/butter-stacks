use super::Result;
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
        .map_err(|e| format!("install GitHub CLI (gh) and run `gh auth login`: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "gh {method} {path} failed; check `gh auth status` and repository access: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(output.stdout)
}

fn object(method: &str, path: &str, fields: &[(&str, &str)]) -> Result<Value> {
    serde_json::from_slice(&api(method, path, fields, false)?)
        .map_err(|error| format!("invalid gh response for {path}: {error}"))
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
            .map_err(|e| format!("invalid gh response for {path}: {e}"))?;
        for page in pages {
            items.extend(page.map_err(|e| format!("invalid gh response for {path}: {e}"))?);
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
            .map_err(|e| format!("reading PRs for {head}: {e}"))?;
        let mut open = None;
        let mut closed = false;
        for pr in pulls {
            let source = &pr["head"];
            let invalid = format!("cannot verify PR information for {head}");
            let branch = source["ref"].as_str().ok_or(&invalid)?;
            let repo = source["repo"]["full_name"].as_str().ok_or(&invalid)?;
            if branch != head || !repo.eq_ignore_ascii_case(self.repo) {
                continue;
            }
            match pr["state"].as_str() {
                Some("open") if open.is_none() => {
                    open = Some(Pull {
                        number: id(&pr["number"])?,
                        base: pr["base"]["ref"].as_str().ok_or(&invalid)?.to_owned(),
                        head_changed: tip.zip(source["sha"].as_str()).and_then(|(tip, sha)| {
                            (sha.len() == tip.len() && sha.bytes().all(|b| b.is_ascii_hexdigit()))
                                .then(|| !tip.eq_ignore_ascii_case(sha))
                        }),
                    });
                }
                Some("open") => {
                    return Err(format!(
                        "ambiguous open PRs for {head}; resolve duplicate PRs first"
                    ));
                }
                Some("closed") => {
                    let sha = source["sha"].as_str().ok_or(&invalid)?;
                    closed |= tip.is_some_and(|t| t == sha);
                }
                _ => return Err(invalid),
            }
        }
        if closed && open.is_none() {
            return Err(format!(
                "a closed or merged PR already covers {head}; inspect it before submitting new work"
            ));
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
                return Err(format!(
                    "conflicting Butter comment on #{number}; review edited, foreign or duplicate comments before retrying"
                ));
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
        .map_err(|e| format!("writing comment for #{number}: {e}"))?;
        Ok(())
    }
}

const MARKER: &str = "<!-- butter-stacks:navigation:v1 -->";
const CURRENT: &str = " ← current";

pub(super) struct Entry {
    pub depth: usize,
    pub number: Option<u64>,
}

pub(super) fn navigation(entries: &[Entry], index: usize) -> String {
    let mut body = format!("{MARKER}\n**Butter stack**\n");
    let has_fork = entries
        .windows(2)
        .any(|pair| pair[1].depth <= pair[0].depth);
    for (i, entry) in entries.iter().enumerate() {
        let link = entry.number.map_or_else(|| "?".into(), |n| n.to_string());
        let depth = if has_fork { entry.depth } else { 0 };
        body.push_str(&format!("\n{}- #{link}", "  ".repeat(depth)));
        if i == index {
            body.push_str(CURRENT);
        }
    }
    body
}

fn is_navigation(body: &str, number: u64) -> bool {
    let mut entries: Vec<Entry> = Vec::new();
    for line in body.lines().skip(3) {
        let Some((indent, link)) = line.split_once("- #") else {
            return false;
        };
        let depth = indent.len() / 2;
        if depth > entries.last().map_or(0, |entry| entry.depth + 1) {
            return false;
        }
        let Ok(n) = link.strip_suffix(CURRENT).unwrap_or(link).parse::<u64>() else {
            return false;
        };
        if n == 0 || entries.iter().any(|entry| entry.number == Some(n)) {
            return false;
        }
        entries.push(Entry {
            depth,
            number: Some(n),
        });
    }
    if entries.iter().any(|entry| entry.depth > 0)
        && entries.iter().skip(1).any(|entry| entry.depth == 0)
    {
        return false;
    }
    entries
        .iter()
        .position(|entry| entry.number == Some(number))
        .is_some_and(|i| navigation(&entries, i) == body)
}
