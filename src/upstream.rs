use crate::git::{self, run_git};

use crate::{CliResult as Result, failure, warning};

pub(super) struct Upstream {
    pub remote: String,
    pub base: String,
    pub repo: Option<String>,
}

fn config(key: &str) -> Result<Option<String>> {
    let output = git::run_git_output(&["config", "--get-all", key])?;
    if output.status.code() == Some(1) {
        return Ok(None);
    }
    let text = String::from_utf8(output.stdout).map_err(|e| e.to_string())?;
    if !output.status.success() || text.lines().count() != 1 {
        let issue = format!("check `{key}`; expected one upstream value");
        return Err(if output.status.success() {
            warning(issue)
        } else {
            failure(issue)
        });
    }
    Ok(Some(text.lines().next().unwrap().to_owned()))
}

impl Upstream {
    pub fn resolve(trunk: &str) -> Result<Self> {
        let key = format!(
            "branch.{}",
            trunk.strip_prefix("refs/heads/").unwrap_or(trunk)
        );
        let remote = config(&format!("{key}.remote"))?.unwrap_or_else(|| "origin".into());
        let reference = config(&format!("{key}.merge"))?.unwrap_or_else(|| trunk.into());
        run_git(&["check-ref-format", &reference])?;
        let base = reference
            .strip_prefix("refs/heads/")
            .ok_or_else(|| warning("set trunk's upstream to a remote branch"))?
            .to_owned();
        let url = run_git(&["remote", "get-url", "--", &remote]).map_err(|e| {
            warning("configure trunk's upstream or origin").context(format!("{e}; "))
        })?;
        Ok(Self {
            remote,
            base,
            repo: github_repo(url.trim_end_matches(['\r', '\n'])),
        })
    }

    pub fn publish_repo(&self) -> Result<&str> {
        let repo = self
            .repo
            .as_deref()
            .ok_or_else(|| warning("configure a GitHub.com upstream for trunk"))?;
        let urls = run_git(&["remote", "get-url", "--push", "--all", "--", &self.remote])?;
        if urls.lines().count() != 1
            || !github_repo(urls.lines().next().unwrap())
                .is_some_and(|target| target.eq_ignore_ascii_case(repo))
        {
            return Err(warning(
                "configure exactly one push URL matching trunk's GitHub.com repository",
            ));
        }
        let key = format!("remote.{}.mirror", self.remote);
        if config(&key)?.is_some() && run_git(&["config", "--bool", &key])?.trim() != "false" {
            return Err(warning("cannot submit to a mirror").text(format!("; disable {key}")));
        }
        Ok(repo.strip_prefix("github.com/").unwrap())
    }
}

fn github_repo(url: &str) -> Option<String> {
    let path = [
        "https://github.com/",
        "git@github.com:",
        "github.com:",
        "ssh://git@github.com/",
        "ssh://git@github.com:22/",
    ]
    .into_iter()
    .find_map(|prefix| url.strip_prefix(prefix))?
    .trim_end_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    let (owner, repo) = path.split_once('/')?;
    if [owner, repo].iter().all(|s| {
        !matches!(*s, "" | "." | "..")
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
    }) {
        Some(format!("github.com/{path}"))
    } else {
        None
    }
}

#[test]
fn github_ssh_shorthand() {
    assert_eq!(
        github_repo("github.com:team/example").as_deref(),
        Some("github.com/team/example")
    );
    assert_eq!(github_repo("notgithub.com:team/example"), None);
}
