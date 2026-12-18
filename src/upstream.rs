use crate::git::{self, run_git};

use crate::{CliResult as Result, failure, warning};

pub(super) struct Upstream {
    pub remote: String,
    pub base: String,
    pub repo: Option<String>,
    has_merge: bool,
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

fn match_refspec<'a>(pattern: &str, reference: &'a str) -> Option<&'a str> {
    match pattern.split_once('*') {
        Some((prefix, suffix)) => reference.strip_prefix(prefix)?.strip_suffix(suffix),
        None => (reference == pattern).then_some(""),
    }
}

fn has_unique_mapping(specs: &str, source: &str, destination: &str) -> bool {
    let mut found = false;
    for spec in specs.split_terminator('\0') {
        if let Some(excluded) = spec.strip_prefix('^') {
            if match_refspec(excluded, source).is_some() {
                return false;
            }
            continue;
        }
        let spec = spec.strip_prefix('+').unwrap_or(spec);
        let Some((mut from, mut to)) = spec.split_once(':') else {
            continue;
        };
        // Exact fetch refspecs also accept abbreviated branch and remote refs.
        if source.strip_prefix("refs/heads/") == Some(from)
            || source.strip_prefix("refs/") == Some(from)
        {
            from = source;
        }
        if destination.strip_prefix("refs/") == Some(to) {
            to = destination;
        }
        // Git reports the first upstream. Every mapping touching either end
        // must describe the same pair, including the wildcard substitution.
        let matched = match_refspec(from, source);
        if matched != match_refspec(to, destination) {
            return false;
        }
        found |= matched.is_some();
    }
    found
}

impl Upstream {
    pub fn resolve(trunk: &str) -> Result<Self> {
        let key = format!(
            "branch.{}",
            trunk.strip_prefix("refs/heads/").unwrap_or(trunk)
        );
        let remote = config(&format!("{key}.remote"))?.unwrap_or_else(|| "origin".into());
        let merge = config(&format!("{key}.merge"))?;
        let reference = merge.as_deref().unwrap_or(trunk);
        run_git(&["check-ref-format", reference])?;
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
            has_merge: merge.is_some(),
        })
    }

    pub fn tracking_ref(&self, trunk: &str) -> Result<String> {
        let branch = trunk.strip_prefix("refs/heads/").unwrap_or(trunk);
        let source = format!("refs/heads/{}", self.base);
        let remote = format!("branch.{branch}.remote={}", self.remote);
        let merge = format!("branch.{branch}.merge={source}");
        let mut args = vec!["-c", &remote];
        if !self.has_merge {
            args.extend(["-c", &merge]);
        }
        args.extend(["for-each-ref", "--format=%(upstream)", trunk]);
        let output = run_git(&args)?;
        let reference = output.trim_end_matches(['\r', '\n']);
        let mappings = git::run_git_output(&[
            "config",
            "--null",
            "--get-all",
            &format!("remote.{}.fetch", self.remote),
        ])?;
        if !reference.starts_with("refs/remotes/")
            || !mappings.status.success()
            || !has_unique_mapping(&git::decode_stdout(mappings.stdout)?, &source, reference)
            || !git::run_git_output(&["check-ref-format", reference])?
                .status
                .success()
            || crate::nav::is_symbolic_branch(reference)?
        {
            return Err(warning(
                "configure one direct remote-tracking ref for trunk",
            ));
        }
        Ok(reference.to_owned())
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

#[cfg(test)]
mod tests {
    use super::has_unique_mapping;

    #[test]
    fn has_unique_mapping_checks_both_directions() {
        let release = "+refs/heads/release:refs/remotes/origin/trunk\0";
        let wildcard = "+refs/heads/*:refs/remotes/origin/*\0";
        for specs in [
            "+refs/heads/trunk:refs/remotes/origin/trunk\0",
            wildcard,
            "+trunk:remotes/origin/trunk\0",
        ] {
            assert!(
                has_unique_mapping(specs, "refs/heads/trunk", "refs/remotes/origin/trunk"),
                "{specs:?}"
            );
        }

        for specs in [
            release.to_owned(),
            format!("{wildcard}{release}"),
            format!("{wildcard}+refs/heads/release:remotes/origin/trunk\0"),
            format!("{wildcard}+trunk:refs/remotes/other/trunk\0"),
            format!("{wildcard}+heads/trunk:refs/remotes/other/trunk\0"),
            format!("{wildcard}+refs/heads/trunk:refs/remotes/other/trunk\0"),
            format!("{wildcard}^refs/heads/trunk\0"),
        ] {
            assert!(
                !has_unique_mapping(&specs, "refs/heads/trunk", "refs/remotes/origin/trunk"),
                "{specs:?}"
            );
        }
    }
}
