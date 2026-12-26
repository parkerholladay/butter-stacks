use super::{Diagnostic, Result};
use crate::{failure, warning};
use serde_json::Value;
use std::process::Command;

mod pulls;

pub(super) struct Github<'a> {
    pub repo: &'a str,
    viewer: u64,
}

pub(super) struct Pull {
    pub number: u64,
    pub base: String,
    pub head_changed: Option<bool>,
    pub snapshot: Value,
}

pub(super) struct Comment {
    id: u64,
    pub body: String,
}

pub(super) enum CommentCheck {
    Create,
    Current,
    Verify,
}

const PAGE_SIZE: usize = 20;

fn check_page(pr: &Value, number: u64, desired: &str) -> Option<CommentCheck> {
    let comments = &pr["comments"];
    let nodes = comments["nodes"].as_array()?;
    let total = comments["totalCount"].as_u64()?;
    let has_next = comments["pageInfo"]["hasNextPage"].as_bool()?;
    if pr["number"] != number
        || nodes.len() as u64 != total.min(PAGE_SIZE as u64)
        || has_next != (total > PAGE_SIZE as u64)
    {
        return None;
    }
    let mut check = if has_next {
        CommentCheck::Verify
    } else {
        CommentCheck::Create
    };
    for node in nodes {
        let body = node["body"].as_str()?;
        let is_owner = node["viewerDidAuthor"].as_bool()?;
        if body.contains(MARKER) {
            check = match check {
                CommentCheck::Create if is_owner && body == desired => CommentCheck::Current,
                _ => CommentCheck::Verify,
            };
        }
    }
    Some(check)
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

pub(super) fn pr_url(repo: &str, number: u64) -> String {
    format!("https://github.com/{repo}/pull/{number}")
}

impl<'a> Github<'a> {
    pub fn connect(repo: &'a str) -> Result<Self> {
        let viewer = id(&object("GET", "user", &[])?["id"])?;
        Ok(Self { repo, viewer })
    }

    pub fn open_pr(&self, number: u64) -> Result<()> {
        let url = pr_url(self.repo, number);
        let has_opened = Command::new("gh")
            .args(["pr", "view", &url, "--web"])
            .env("GH_PROMPT_DISABLED", "1")
            .output()
            .is_ok_and(|output| output.status.success());
        if !has_opened {
            return Err(warning("could not open the browser").text(format!("; visit {url}")));
        }
        Ok(())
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

    fn find_pr(&self, head: &str, tip: Option<&str>) -> Result<Option<Pull>> {
        let owner = self.repo.split_once('/').unwrap().0;
        let pulls = self
            .list(
                "pulls",
                &[("state", "all"), ("head", &format!("{owner}:{head}"))],
            )
            .map_err(|e| e.context(format!("reading PRs for {head}: ")))?;
        select_pull(pulls, self.repo, head, tip)
    }

    pub fn create_pr(&self, head: &str, base: &str, title: &str) -> Result<(u64, Value)> {
        let response = object(
            "POST",
            &format!("repos/{}/pulls", self.repo),
            &[("head", head), ("base", base), ("title", title)],
        )?;
        let number = id(&response["number"])?;
        Ok((number, self.snapshot(&response, number, head, base)))
    }

    pub fn retarget(&self, number: u64, head: &str, base: &str) -> Result<Value> {
        let response = object(
            "PATCH",
            &format!("repos/{}/pulls/{number}", self.repo),
            &[("base", base)],
        )?;
        Ok(self.snapshot(&response, number, head, base))
    }

    fn snapshot(&self, pr: &Value, number: u64, head: &str, base: &str) -> Value {
        if pr["number"] != number
            || pr["head"]["ref"] != head
            || pr["base"]["ref"] != base
            || !pr["head"]["repo"]["full_name"]
                .as_str()
                .is_some_and(|repo| repo.eq_ignore_ascii_case(self.repo))
        {
            return Value::Null;
        }
        super::remote::snapshot_pr(pr, Some(base))
    }

    pub fn check_comments(&self, batch: &[(u64, String)]) -> Result<Vec<CommentCheck>> {
        if batch.len() == 1 {
            return Ok(vec![CommentCheck::Verify]);
        }
        let (owner, name) = self.repo.split_once('/').unwrap();
        let mut query = String::from(
            "query($owner: String!, $name: String!) { repository(owner: $owner, name: $name) {",
        );
        for (number, _) in batch {
            query.push_str(&format!(
                " p{number}: pullRequest(number: {number}) {{ number comments(first: {PAGE_SIZE}) \
                 {{ totalCount pageInfo {{ hasNextPage }} nodes {{ body viewerDidAuthor }} }} }}"
            ));
        }
        query.push_str(" } }");
        let context = || {
            let prs = batch
                .iter()
                .map(|(n, _)| format!("#{n}"))
                .collect::<Vec<_>>();
            format!("checking comments for {}: ", prs.join(", "))
        };
        let response = object(
            "POST",
            "graphql",
            &[("query", &query), ("owner", owner), ("name", name)],
        )
        .map_err(|e| e.context(context()))?;
        if response.get("errors").is_some() {
            return Err(failure("GitHub returned GraphQL errors").context(context()));
        }
        let repo = &response["data"]["repository"];
        batch
            .iter()
            .map(|(number, body)| {
                check_page(&repo[format!("p{number}")], *number, body).ok_or_else(|| {
                    failure(format!("invalid GraphQL comment response for #{number}"))
                })
            })
            .collect()
    }

    pub fn find_comment(&self, number: u64) -> Result<Option<Comment>> {
        let items = self.list(&format!("issues/{number}/comments"), &[])?;
        select_comment(items, self.viewer, number)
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

fn select_pull(
    pulls: Vec<Value>,
    expected_repo: &str,
    head: &str,
    tip: Option<&str>,
) -> Result<Option<Pull>> {
    let mut open = None;
    let mut has_closed_tip = false;
    for pr in pulls {
        let source = &pr["head"];
        let invalid = || failure(format!("cannot verify PR information for {head}"));
        let branch = source["ref"].as_str().ok_or_else(invalid)?;
        let repo = source["repo"]["full_name"].as_str().ok_or_else(invalid)?;
        if branch != head || !repo.eq_ignore_ascii_case(expected_repo) {
            continue;
        }
        match pr["state"].as_str() {
            Some("open") if open.is_none() => {
                open = Some(Pull {
                    number: id(&pr["number"])?,
                    base: pr["base"]["ref"].as_str().ok_or_else(invalid)?.to_owned(),
                    snapshot: super::remote::snapshot_pr(&pr, pr["base"]["ref"].as_str()),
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
                has_closed_tip |= tip.is_some_and(|t| t == sha);
            }
            _ => return Err(invalid()),
        }
    }
    if has_closed_tip && open.is_none() {
        return Err(
            warning(format!("a closed or merged PR already covers {head}"))
                .text("; inspect it before submitting new work"),
        );
    }
    Ok(open)
}

fn select_comment(items: Vec<Value>, viewer: u64, number: u64) -> Result<Option<Comment>> {
    let mut found = None;
    for item in items {
        let body = item["body"].as_str().ok_or("invalid GitHub comment body")?;
        if !body.contains(MARKER) {
            continue;
        }
        if found.is_some() || id(&item["user"]["id"])? != viewer || !is_navigation(body, number) {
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
    use super::{is_navigation, select_comment, select_pull};
    use serde_json::{Value, json};

    const TIP: &str = "abcdef0123456789abcdef0123456789abcdef01";

    fn make_pull(state: &str) -> Value {
        json!({
            "state": state,
            "number": 17,
            "head": {"ref": "topic", "repo": {"full_name": "Team/Example"}, "sha": TIP},
            "base": {"ref": "parent"}
        })
    }

    #[test]
    fn matches_the_exact_branch_and_ignores_repo_case_but_not_forks() {
        let fork = json!({"head": {"ref": "topic", "repo": {"full_name": "fork/example"}}});
        let other = json!({"head": {"ref": "Topic", "repo": {"full_name": "team/example"}}});
        let pulls = vec![fork, make_pull("open"), other];

        let pull = select_pull(pulls, "team/example", "topic", Some(TIP))
            .unwrap()
            .unwrap();

        assert_eq!(pull.number, 17);
        assert_eq!(pull.base, "parent");
        assert_eq!(pull.head_changed, Some(false));
    }

    #[test]
    fn compares_only_well_formed_open_shas_with_a_known_tip() {
        for (sha, tip, expected) in [
            (Some(json!(TIP.to_uppercase())), Some(TIP), Some(false)),
            (Some(json!("b".repeat(40))), Some(TIP), Some(true)),
            (Some(json!("z".repeat(40))), Some(TIP), None),
            (Some(json!("abc")), Some(TIP), None),
            (Some(json!(42)), Some(TIP), None),
            (None, Some(TIP), None),
            (Some(json!(TIP)), None, None),
        ] {
            let mut item = make_pull("open");
            item["head"].as_object_mut().unwrap().remove("sha");
            if let Some(sha) = sha {
                item["head"]["sha"] = sha;
            }

            let pull = select_pull(vec![item], "team/example", "topic", tip)
                .unwrap()
                .unwrap();

            assert_eq!(pull.head_changed, expected);
        }
    }

    #[test]
    fn blocks_only_an_exact_closed_tip_without_an_open_pull() {
        let mut closed = make_pull("closed");
        closed["number"] = json!(16);
        let select = |pulls| select_pull(pulls, "team/example", "topic", Some(TIP));

        let error = select(vec![closed.clone()]).err().unwrap();

        assert!(
            error
                .to_string()
                .contains("a closed or merged PR already covers topic")
        );
        assert!(select(vec![]).unwrap().is_none());
        assert!(
            select_pull(vec![closed.clone()], "team/example", "topic", None)
                .unwrap()
                .is_none()
        );
        for sha in [TIP.to_uppercase(), "b".repeat(40)] {
            let mut other = closed.clone();
            other["head"]["sha"] = json!(sha);

            assert!(select(vec![other]).unwrap().is_none());
        }
        for pulls in [
            vec![closed.clone(), make_pull("open")],
            vec![make_pull("open"), closed],
        ] {
            assert_eq!(select(pulls).unwrap().unwrap().number, 17);
        }
    }

    #[test]
    fn validates_identity_before_filtering_and_matching_fields_before_selection() {
        let mut missing_base = make_pull("open");
        missing_base["base"] = Value::Null;
        let mut bad_closed = make_pull("closed");
        bad_closed["head"]["sha"] = Value::Null;
        for item in [
            json!({"head": {"repo": {"full_name": "fork/example"}}}),
            json!({"head": {"ref": "other"}}),
            make_pull("unknown"),
            missing_base,
            bad_closed,
        ] {
            let result = select_pull(vec![item], "team/example", "topic", None);

            assert_eq!(
                result.err().unwrap().to_string(),
                "cannot verify PR information for topic"
            );
        }
    }

    #[test]
    fn rejects_a_bad_first_number_before_base_and_a_duplicate_before_its_number() {
        let mut invalid = make_pull("open");
        invalid["number"] = json!(0);
        invalid["base"] = Value::Null;
        let select = |pulls| select_pull(pulls, "team/example", "topic", Some(TIP));

        let first = select(vec![invalid.clone()]).err().unwrap();
        let duplicate = select(vec![make_pull("open"), invalid]).err().unwrap();

        assert_eq!(first.to_string(), "invalid GitHub ID or PR number");
        assert_eq!(
            duplicate.to_string(),
            "ambiguous open PRs for topic; resolve duplicate PRs first"
        );
    }

    const BODY: &str = "<!-- butter-stacks:navigation:v1 -->\n**Butter Stacks**\n\n- #17 ← current";

    #[test]
    fn rejects_untrusted_comment_pages_even_without_a_marker() {
        let page = json!({"number":17, "comments":{
            "nodes":[{"body":"note","viewerDidAuthor":false}],
            "totalCount":1, "pageInfo":{"hasNextPage":false}
        }});
        for (path, value) in [
            ("/number", json!(18)),
            ("/comments/nodes", Value::Null),
            ("/comments/nodes/0", Value::Null),
            ("/comments/nodes/0/body", json!(1)),
            ("/comments/nodes/0/viewerDidAuthor", Value::Null),
            ("/comments/totalCount", json!(0)),
            ("/comments/totalCount", json!(2)),
            ("/comments/pageInfo/hasNextPage", json!(true)),
            ("/comments/pageInfo/hasNextPage", Value::Null),
        ] {
            let mut invalid = page.clone();
            *invalid.pointer_mut(path).unwrap() = value;

            assert!(super::check_page(&invalid, 17, BODY).is_none(), "{invalid}");
        }
    }

    #[test]
    fn selects_only_the_viewers_navigation_among_unrelated_notes() {
        let note = json!({"body": "Review notes"});
        let navigation = json!({"id": 81, "user": {"id": 9}, "body": BODY});
        let items = vec![note.clone(), navigation, note.clone()];

        let comment = select_comment(items, 9, 17).unwrap().unwrap();

        assert_eq!(comment.id, 81);
        assert_eq!(comment.body, BODY);
        assert!(select_comment(vec![note], 9, 17).unwrap().is_none());
        assert!(select_comment(vec![], 9, 17).unwrap().is_none());
    }

    #[test]
    fn rejects_foreign_edited_or_duplicate_navigation_before_reading_comment_ids() {
        let valid = json!({"id": 81, "user": {"id": 9}, "body": BODY});
        for items in [
            vec![json!({"user": {"id": 8}, "body": BODY})],
            vec![json!({"user": {"id": 9}, "body": format!("notes\n{BODY}")})],
            vec![json!({"user": {"id": 9}, "body": BODY.replace("#17", "#18")})],
            vec![valid.clone(), valid.clone()],
            vec![valid.clone(), json!({"body": BODY})],
        ] {
            let error = select_comment(items, 9, 17).err().unwrap();

            assert_eq!(
                error.to_string(),
                "conflicting Butter comment on #17; review edited, foreign or duplicate comments before retrying"
            );
        }
    }

    #[test]
    fn validates_each_body_then_the_marked_author_then_the_navigation_id() {
        let valid = json!({"id": 81, "user": {"id": 9}, "body": BODY});
        let invalid_id = "invalid GitHub ID or PR number";
        for (items, expected) in [
            (vec![json!({})], "invalid GitHub comment body"),
            (
                vec![valid, json!({"body": 42})],
                "invalid GitHub comment body",
            ),
            (
                vec![json!({"id": 81, "body": format!("{BODY}\nedited")})],
                invalid_id,
            ),
            (
                vec![json!({"body": BODY, "user": {"id": 9}, "id": 0})],
                invalid_id,
            ),
        ] {
            let error = select_comment(items, 9, 17).err().unwrap();

            assert_eq!(error.to_string(), expected);
        }
    }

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
