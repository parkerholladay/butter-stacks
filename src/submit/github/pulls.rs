use super::{Github, PAGE_SIZE, Pull, Result, failure, object, select_pull};
use serde_json::{Value, json};

impl Github<'_> {
    pub(in crate::submit) fn find_prs(
        &self,
        heads: &[(&str, Option<&str>)],
    ) -> Result<Vec<Option<Pull>>> {
        let mut pulls = Vec::with_capacity(heads.len());
        for batch in heads.chunks(5) {
            if let &[(head, tip)] = batch {
                pulls.push(self.find_pr(head, tip)?);
                continue;
            }
            let response = self.query_pulls(batch).map_err(|e| {
                let names = batch.iter().map(|&(head, _)| head).collect::<Vec<_>>();
                e.context(format!("reading PRs for {}: ", names.join(", ")))
            })?;
            let repo = &response["data"]["repository"];
            for (i, &(head, tip)) in batch.iter().enumerate() {
                let page = read_page(&repo[format!("b{i}")])
                    .ok_or_else(|| failure(format!("invalid GraphQL PR response for {head}")))?;
                pulls.push(match page {
                    Page::Complete(items) => select_pull(items, self.repo, head, tip)?,
                    Page::Verify => self.find_pr(head, tip)?,
                });
            }
        }
        Ok(pulls)
    }

    fn query_pulls(&self, batch: &[(&str, Option<&str>)]) -> Result<Value> {
        let (owner, name) = self.repo.split_once('/').unwrap();
        let mut query = String::from("query($owner: String!, $name: String!");
        let mut selections = String::new();
        let mut variables = Vec::new();
        for (i, &(head, _)) in batch.iter().enumerate() {
            variables.push((format!("h{i}"), head));
            query.push_str(&format!(", $h{i}: String!"));
            selections.push_str(&format!(
                " b{i}: pullRequests(headRefName: $h{i}, first: {PAGE_SIZE}, states: [OPEN, CLOSED, MERGED]) \
                 {{ totalCount pageInfo {{ hasNextPage }} nodes {{ number state baseRefName \
                 headRefName headRefOid headRepository {{ nameWithOwner }} title isDraft }} }}"
            ));
        }
        query.push_str(") { repository(owner: $owner, name: $name) {");
        query.push_str(&selections);
        query.push_str(" } }");
        let mut fields = vec![("query", query.as_str()), ("owner", owner), ("name", name)];
        fields.extend(variables.iter().map(|(key, value)| (key.as_str(), *value)));
        let response = object("POST", "graphql", &fields)?;
        if response.get("errors").is_some() {
            return Err(failure("GitHub returned GraphQL errors"));
        }
        Ok(response)
    }
}

enum Page {
    Complete(Vec<Value>),
    Verify,
}

fn read_page(connection: &Value) -> Option<Page> {
    let nodes = connection["nodes"].as_array()?;
    let total = connection["totalCount"].as_u64()?;
    let has_next = connection["pageInfo"]["hasNextPage"].as_bool()?;
    if nodes.len() as u64 != total.min(PAGE_SIZE as u64) || has_next != (total > PAGE_SIZE as u64) {
        return None;
    }
    let mut needs_rest = has_next;
    let mut items = Vec::new();
    for node in nodes {
        let head = node["headRefName"].as_str().filter(|s| !s.is_empty())?;
        let base = node["baseRefName"].as_str().filter(|s| !s.is_empty())?;
        let number = node["number"].as_u64().filter(|n| *n > 0)?;
        let title = node["title"].as_str()?;
        let draft = node["isDraft"].as_bool()?;
        let sha = node.get("headRefOid")?;
        let state = match node["state"].as_str()? {
            "OPEN" => "open",
            "CLOSED" | "MERGED" => {
                let oid = sha.as_str()?;
                if !matches!(oid.len(), 40 | 64) || !oid.bytes().all(|b| b.is_ascii_hexdigit()) {
                    return None;
                }
                "closed"
            }
            _ => return None,
        };
        let source = node.get("headRepository")?;
        if source.is_null() {
            needs_rest = true;
            continue;
        }
        let repo = source["nameWithOwner"].as_str()?;
        let (owner, name) = repo.split_once('/')?;
        if owner.is_empty() || name.is_empty() || name.contains('/') {
            return None;
        }
        items.push(json!({
            "number": number, "state": state, "title": title, "draft": draft,
            "head": {"ref": head, "repo": {"full_name": repo}, "sha": sha},
            "base": {"ref": base}
        }));
    }
    Some(if needs_rest {
        Page::Verify
    } else {
        Page::Complete(items)
    })
}

#[cfg(test)]
mod tests {
    use super::{Page, Value, json, read_page, select_pull};

    fn make_page() -> Value {
        json!({
            "totalCount": 1, "pageInfo": {"hasNextPage": false},
            "nodes": [{
                "number": 5, "state": "MERGED", "headRefOid": "a".repeat(40),
                "headRefName": "topic", "headRepository": {"nameWithOwner": "Team/Example"},
                "baseRefName": "main", "title": "Subject", "isDraft": false
            }]
        })
    }

    #[test]
    fn blocks_merged_tips_only_on_selected_heads() {
        let page = make_page();
        let tip = "a".repeat(40);
        let Some(Page::Complete(items)) = read_page(&page) else {
            panic!("expected a complete page");
        };

        let selected = select_pull(items.clone(), "team/example", "topic", Some(&tip));
        let context = select_pull(items, "team/example", "topic", None);

        assert!(
            selected
                .err()
                .unwrap()
                .to_string()
                .contains("closed or merged")
        );
        assert!(context.unwrap().is_none());
    }

    #[test]
    fn rejects_incomplete_pages_and_malformed_nodes() {
        for (path, value) in [
            ("/totalCount", json!(0)),
            ("/totalCount", json!(2)),
            ("/pageInfo/hasNextPage", json!(true)),
            ("/pageInfo", Value::Null),
            ("/nodes", Value::Null),
            ("/nodes/0", Value::Null),
            ("/nodes/0/number", json!(0)),
            ("/nodes/0/state", json!("UNKNOWN")),
            ("/nodes/0/headRefOid", Value::Null),
            ("/nodes/0/headRefOid", json!("abc")),
            ("/nodes/0/headRefOid", json!("z".repeat(40))),
            ("/nodes/0/headRepository", json!({})),
            ("/nodes/0/headRepository/nameWithOwner", json!("")),
            ("/nodes/0/headRefName", Value::Null),
            ("/nodes/0/baseRefName", json!("")),
            ("/nodes/0/title", Value::Null),
            ("/nodes/0/isDraft", json!("false")),
        ] {
            let mut page = make_page();
            *page.pointer_mut(path).unwrap() = value;

            let result = read_page(&page);

            assert!(result.is_none(), "{page}");
        }
    }
}
