use serde_json::{Value, json};
use std::{
    collections::HashMap,
    fs, io,
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

const FILE: &str = "butter-stacks-remote";

fn read_cache(path: &Path) -> io::Result<Option<Vec<u8>>> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_file() => fs::read(path).map(Some),
        Ok(_) => Err(io::Error::other("expected a regular file")),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Publication {
    Unknown,
    Unusable,
    Pushed,
    Open(u64),
}

pub(crate) fn read_publications(common: &Path, trunk: &str, names: [&str; 2]) -> [Publication; 2] {
    match read_cache(&common.join(FILE)) {
        Ok(None) => [Publication::Unknown; 2],
        Err(_) => [Publication::Unusable; 2],
        Ok(Some(bytes)) => {
            let repo = crate::upstream::Upstream::resolve(trunk)
                .ok()
                .and_then(|u| u.repo);
            classify_publications(&bytes, repo.as_deref(), names)
        }
    }
}

fn classify_publications(bytes: &[u8], repo: Option<&str>, names: [&str; 2]) -> [Publication; 2] {
    use Publication::*;
    let cache: Value = serde_json::from_slice(bytes).unwrap_or_default();
    let (Some(repo), Some(repository), Some(branches)) = (
        repo,
        cache["repository"].as_str(),
        cache["branches"].as_object(),
    ) else {
        return [Unusable; 2];
    };
    if cache["version"] != 1 {
        return [Unusable; 2];
    }
    if !repository.eq_ignore_ascii_case(repo) {
        return [Unknown; 2];
    }
    names.map(|name| {
        let Some(row) = branches.get(name) else {
            return Unknown;
        };
        if row["observed_at"].as_u64().is_none() {
            return Unusable;
        }
        match snapshot_pr(&row["pr"], None)["number"].as_u64() {
            Some(number) => Open(number),
            None if row["pr"].is_null() => Pushed,
            None => Unusable,
        }
    })
}

fn is_oid(oid: &str) -> bool {
    matches!(oid.len(), 40 | 64)
        && oid.bytes().all(|b| b.is_ascii_hexdigit())
        && oid.bytes().any(|b| b != b'0')
}

pub(super) fn snapshot_pr(pr: &Value, base: Option<&str>) -> Value {
    let Some(number) = pr["number"].as_u64().filter(|n| *n > 0) else {
        return Value::Null;
    };
    if pr["state"] != "open" {
        return Value::Null;
    }
    json!({
        "number": number, "state": "open", "base": base,
        "title": pr["title"].as_str(), "draft": pr["draft"].as_bool()
    })
}

#[derive(Default)]
pub(super) struct Observations(HashMap<String, Value>);

impl Observations {
    pub(super) fn record_push(&mut self, head: &str, tip: &str) -> &mut Value {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        let row = self.0.entry(format!("refs/heads/{head}")).or_default();
        *row =
            json!({"observed_at": now.as_secs(), "pushed_sha": tip, "head_sha": null, "pr": null});
        row
    }

    pub(super) fn save(mut self, common: &Path, repo: &str, remote: &str) -> io::Result<()> {
        if self.0.is_empty() {
            return Ok(());
        }
        let refs = crate::git::run_git(&[
            "for-each-ref",
            "--format=%(refname)%09%(objectname)%09%(symref)%09%(upstream)%09%(upstream:remotename)%09%(upstream:remoteref)",
            "refs/heads", "refs/remotes",
        ]).map_err(|error| io::Error::other(error.to_string()))?;
        self.set_heads(remote, &refs);
        let path = common.join(FILE);
        let lock = path.with_extension("lock");
        fs::create_dir(&lock)?;
        let result = self.write(common, &path, repo, remote);
        result.and(fs::remove_dir(lock))
    }

    fn set_heads(&mut self, remote: &str, refs: &str) {
        let mut mappings = HashMap::new();
        let mut tips = HashMap::new();
        let mut sources = HashMap::new();
        for line in refs.lines() {
            let fields = line.split('\t').collect::<Vec<_>>();
            let &[reference, oid, "", upstream, alias, source] = fields.as_slice() else {
                continue;
            };
            if reference.starts_with("refs/remotes/") && is_oid(oid) {
                tips.insert(reference, oid);
            } else if self.0.contains_key(reference) {
                sources.insert(reference, oid);
                if alias == remote && source == reference {
                    mappings.insert(reference, upstream);
                }
            }
        }
        for (reference, row) in &mut self.0 {
            // Push uses a named source, which a hook may have moved since inspection.
            if sources.get(reference.as_str()).copied() != row["pushed_sha"].as_str() {
                row["pushed_sha"] = Value::Null;
            }
            row["head_sha"] = json!(
                mappings
                    .get(reference.as_str())
                    .and_then(|key| tips.get(key))
            );
        }
    }

    fn write(self, common: &Path, path: &Path, repo: &str, remote: &str) -> io::Result<()> {
        let bytes = read_cache(path)?.unwrap_or_default();
        let snapshot = self.merge(&bytes, repo, remote)?;
        let mut temp = tempfile::NamedTempFile::new_in(common)?;
        serde_json::to_writer(&mut temp, &snapshot)?;
        temp.persist(path)?;
        Ok(())
    }

    fn merge(mut self, bytes: &[u8], repo: &str, remote: &str) -> io::Result<Value> {
        let repository = format!("github.com/{}", repo.to_ascii_lowercase());
        let old: Value = serde_json::from_slice(bytes).unwrap_or_default();
        if old["version"].as_u64().is_some_and(|v| v > 1) {
            return Err(io::Error::other(
                "newer cache version; upgrade Butter Stacks",
            ));
        }
        if old["version"] == 1
            && old["repository"]
                .as_str()
                .is_some_and(|r| r.eq_ignore_ascii_case(&repository))
            && let Some(branches) = old["branches"].as_object()
        {
            for (reference, row) in branches {
                if !reference.starts_with("refs/heads/") || self.0.contains_key(reference) {
                    continue;
                }
                let Some(observed_at) = row["observed_at"].as_u64() else {
                    continue;
                };
                let head = row["head_sha"].as_str().filter(|oid| is_oid(oid));
                let pushed = row["pushed_sha"].as_str().filter(|oid| is_oid(oid));
                let pr = snapshot_pr(&row["pr"], row["pr"]["base"].as_str());
                self.0.insert(
                    reference.clone(),
                    json!({
                        "observed_at": observed_at, "head_sha": head, "pushed_sha": pushed, "pr": pr
                    }),
                );
            }
        }
        Ok(json!({"version":1, "repository":repository, "remote":remote, "branches":self.0}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rename_uses_exact_observations_for_the_same_repository_even_after_tip_changes() {
        use Publication::*;
        let mut cache = json!({"version":1,"repository":"github.com/Team/Project","remote":"fork",
            "branches":{"refs/heads/api":{"observed_at":1,"head_sha":"a".repeat(40),"pr":{"number":9,"state":"open","draft":true}},
            "refs/heads/API":{"observed_at":2,"pr":null}}});
        let lookup = |cache: &Value, repo| {
            classify_publications(
                cache.to_string().as_bytes(),
                repo,
                ["refs/heads/api", "refs/heads/API"],
            )
        };
        let repo = Some("github.com/team/project");

        assert_eq!(lookup(&cache, repo), [Open(9), Pushed]);
        assert_eq!(
            lookup(&cache, Some("github.com/other/project")),
            [Unknown; 2]
        );
        assert_eq!(lookup(&cache, None), [Unusable; 2]);
        cache["branches"]
            .as_object_mut()
            .unwrap()
            .remove("refs/heads/API");
        assert_eq!(lookup(&cache, repo), [Open(9), Unknown]);
        for pr in [
            json!({"number":0,"state":"open"}),
            json!({"number":9,"state":"closed"}),
        ] {
            cache["branches"]["refs/heads/api"]["pr"] = pr;
            assert_eq!(lookup(&cache, repo), [Unusable, Unknown]);
        }
        cache["version"] = json!(2);
        assert_eq!(lookup(&cache, repo), [Unusable; 2]);
        assert_eq!(classify_publications(b"{", repo, ["a", "b"]), [Unusable; 2]);
    }

    #[test]
    fn retains_only_open_pr_fields_and_preserves_unknown_draft() {
        let title = "Quoted \"PR\"\n界";
        let mut pr = json!({"state":"open","number":3,"title":title,"draft":"no","body":"secret"});

        let saved = snapshot_pr(&pr, Some("main"));

        assert_eq!(
            saved,
            json!({"state":"open","number":3,"title":title,"draft":null,"base":"main"})
        );
        pr["state"] = json!("closed");
        assert_eq!(snapshot_pr(&pr, None), Value::Null);
    }

    #[test]
    fn replaces_touched_rows_and_preserves_same_repository_history_only() {
        let mut old = Observations::default();
        old.record_push("a", &"a".repeat(40))["pr"] = json!({"state":"open","number":2});
        old.record_push("b", &"b".repeat(40))["pr"] =
            json!({"state":"open","number":3,"body":"secret"});
        let bytes = old.merge(&[], "Team/Project", "fork").unwrap().to_string();
        let mut updates = Observations::default();
        updates.record_push("a", &"c".repeat(40));

        let saved = updates
            .merge(bytes.as_bytes(), "team/project", "origin")
            .unwrap();

        assert_eq!(saved["remote"], "origin");
        assert_eq!(saved["branches"]["refs/heads/a"]["pr"], Value::Null);
        assert_eq!(saved["branches"]["refs/heads/b"]["pr"]["number"], 3);
        assert!(!saved.to_string().contains("secret"));
        for input in [bytes.as_bytes(), b"bad"] {
            let other = Observations::default()
                .merge(input, "team/other", "fork")
                .unwrap();
            assert_eq!(other["branches"], json!({}));
        }
    }

    #[test]
    fn preserves_only_valid_pushed_tips_for_the_same_repository_and_exact_ref() {
        let tip = "a".repeat(40);
        let previous = json!({"version":1, "repository":"github.com/Team/Project", "branches":{
            "refs/heads/API":{"observed_at":1, "pushed_sha":tip, "head_sha":"b".repeat(40)},
            "refs/heads/api":{"observed_at":2, "head_sha":tip},
            "refs/heads/bad":{"observed_at":3, "pushed_sha":"0".repeat(40)}
        }})
        .to_string();
        let merge = |repo| {
            Observations::default()
                .merge(previous.as_bytes(), repo, "origin")
                .unwrap()
        };

        let same = merge("team/project");
        let other = merge("other/project");

        assert_eq!(same["branches"]["refs/heads/API"]["pushed_sha"], tip);
        assert_eq!(
            same["branches"]["refs/heads/api"]["pushed_sha"],
            Value::Null
        );
        assert_eq!(
            same["branches"]["refs/heads/bad"]["pushed_sha"],
            Value::Null
        );
        assert_eq!(other["branches"], json!({}));
    }

    #[test]
    fn joins_only_matching_direct_tracking_refs_without_using_the_local_tip() {
        let mut updates = Observations::default();
        for head in ["a", "b", "c", "d", "e"] {
            updates.record_push(head, &"a".repeat(40));
        }
        let refs = "refs/heads/a\tlocal\t\trefs/remotes/r/a\tr\trefs/heads/a\n\
                    refs/heads/b\tlocal\t\trefs/remotes/r/a\tother\trefs/heads/b\n\
                    refs/heads/c\tlocal\t\trefs/remotes/r/a\tr\trefs/heads/a\n\
                    refs/heads/d\tlocal\t\trefs/remotes/r/d\tr\trefs/heads/d\n\
                    refs/heads/e\tlocal\t\trefs/custom/e\tr\trefs/heads/e\n\
                    refs/remotes/r/d\ttip\trefs/remotes/r/a\t\t\t\n\
                    refs/custom/e\ttip\t\t\t\t\n\
                    refs/remotes/r/a\ttip\t\t\t\t\n";

        let tip = "b".repeat(40);
        updates.set_heads("r", &refs.replace("tip", &tip));

        assert_eq!(updates.0["refs/heads/a"]["head_sha"], tip);
        for head in ["b", "c", "d", "e"] {
            assert_eq!(
                updates.0[&format!("refs/heads/{head}")]["head_sha"],
                Value::Null
            );
        }
    }
}
