use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::env;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio, exit};

type Fields<'a> = BTreeMap<&'a str, &'a str>;

fn parse_fields(args: &[String]) -> Fields<'_> {
    args.iter()
        .enumerate()
        .filter(|(_, arg)| *arg == "-f")
        .map(|(i, _)| args[i + 1].split_once('=').unwrap())
        .collect()
}

fn log_call(method: &str, path: &str, fields: &Fields<'_>) {
    let mut log = OpenOptions::new()
        .create(true)
        .append(true)
        .open("../calls")
        .unwrap();
    let fields = serde_json::to_string(fields).unwrap();
    writeln!(log, "{method} {path} {fields}").unwrap();
}

fn get_remote_tip(branch: &str) -> Value {
    let output = Command::new("git")
        .args([
            "--git-dir=../remote",
            "rev-parse",
            &format!("refs/heads/{branch}"),
        ])
        .stderr(Stdio::inherit())
        .output()
        .unwrap();
    assert!(output.status.success());
    json!(String::from_utf8(output.stdout).unwrap().trim())
}

fn get_page(state: &Value, route: &[&str], fields: &Fields<'_>) -> Value {
    if route == ["pulls"] {
        assert_eq!(fields["state"], "all");
        let branch = fields["head"].strip_prefix("team:").unwrap();
        let mut result = Vec::new();
        for pr in state["prs"].as_array().unwrap() {
            if pr["head"]["ref"] == branch {
                let mut pr = pr.clone();
                if pr["state"] == "open" {
                    pr["head"]["sha"] = if state["missing_sha"] == true {
                        Value::Null
                    } else {
                        get_remote_tip(branch)
                    };
                }
                result.push(pr);
            }
        }
        Value::Array(result)
    } else {
        assert_eq!(route[0], "issues");
        assert_eq!(route[2], "comments");
        let number = route[1].parse::<usize>().unwrap();
        Value::Array(
            state["comments"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|c| c["pr"] == number)
                .cloned()
                .collect(),
        )
    }
}

fn query_pulls(state: &Value, fields: &Fields<'_>) -> Value {
    let query = fields["query"];
    let count = query.matches("pullRequests(").count();
    assert!((2..=5).contains(&count));
    assert_eq!(fields.len(), count + 3);
    let mut repo = json!({});
    let mut has_errors = false;
    for i in 0..count {
        let head = fields[format!("h{i}").as_str()];
        assert!(query.contains(&format!("$h{i}: String!")));
        assert!(query.contains(&format!(
            "b{i}: pullRequests(headRefName: $h{i}, first: 20, states: [OPEN, CLOSED, MERGED])"
        )));
        for field in [
            "totalCount",
            "pageInfo { hasNextPage }",
            "nodes",
            "number",
            "state",
            "baseRefName",
            "headRefName",
            "headRefOid",
            "headRepository { nameWithOwner }",
            "title",
            "isDraft",
        ] {
            assert!(query.contains(field));
        }
        let problem = &state["pull_errors"][head];
        if problem == "transport" {
            eprintln!("API unavailable");
            exit(1);
        }
        if problem == "partial" {
            continue;
        }
        has_errors |= problem == "errors";
        let filter = format!("team:{head}");
        let pulls = get_page(
            state,
            &["pulls"],
            &Fields::from([("head", filter.as_str()), ("state", "all")]),
        );
        let pulls = pulls.as_array().unwrap();
        let mut nodes: Vec<_> = pulls.iter().take(20).map(|pr| json!({
            "number": pr["number"], "state": pr["state"].as_str().unwrap().to_uppercase(),
            "baseRefName": pr["base"]["ref"], "headRefName": pr["head"]["ref"],
            "headRefOid": pr["head"]["sha"], "headRepository": {"nameWithOwner": pr["head"]["repo"]["full_name"]},
            "title": pr["title"], "isDraft": pr["draft"]
        })).collect();
        match problem.as_str() {
            Some("null") => nodes[0]["headRepository"] = Value::Null,
            Some("missing") => {
                nodes[0].as_object_mut().unwrap().remove("headRepository");
            }
            _ => {}
        }
        repo[format!("b{i}")] = json!({
            "nodes": nodes, "totalCount": pulls.len(), "pageInfo": {"hasNextPage": pulls.len() > 20}
        });
    }
    let mut response = json!({"data": {"repository": repo}});
    if has_errors {
        response["errors"] = json!([{"message":"unavailable"}]);
    }
    response
}

fn query_comments(state: &Value, fields: &Fields<'_>) -> Value {
    let query = fields["query"];
    let mut repo = json!({});
    for selection in query.split(": pullRequest(number: ").skip(1) {
        let (number, fields) = selection.split_once(')').unwrap();
        let number = number.parse::<usize>().unwrap();
        assert!(query.contains(&format!("p{number}: pullRequest(number: {number})")));
        assert!(fields.starts_with(" { number comments(first: 20) { totalCount pageInfo { hasNextPage } nodes { body viewerDidAuthor } } }"));
        assert!(
            state["prs"]
                .as_array()
                .unwrap()
                .iter()
                .any(|pr| pr["number"] == number)
        );
        let comments = get_page(
            state,
            &["issues", &number.to_string(), "comments"],
            &Fields::new(),
        );
        let comments = comments.as_array().unwrap();
        let nodes: Vec<_> = comments
            .iter()
            .take(20)
            .map(|c| json!({"body": c["body"], "viewerDidAuthor": c["user"]["id"] == 42}))
            .collect();
        repo[format!("p{number}")] = json!({
            "number": number,
            "comments": {"nodes": nodes, "totalCount": comments.len(),
                         "pageInfo": {"hasNextPage": comments.len() > 20}}
        });
    }
    assert!((2..=5).contains(&repo.as_object().unwrap().len()));
    let mut response = json!({"data": {"repository": repo}});
    match state["graphql_error"].as_str() {
        Some("partial") => response["data"]["repository"]["p2"] = Value::Null,
        Some("errors") => response["errors"] = json!([{"message":"unavailable"}]),
        _ => {}
    }
    response
}

fn update_state(state: &mut Value, method: &str, route: &[&str], fields: &Fields<'_>) -> Value {
    if route[0] == "pulls" {
        let prs = state["prs"].as_array_mut().unwrap();
        if method == "POST" {
            assert_eq!(fields.len(), 3);
            let title = fields["title"];
            let base = fields["base"];
            let head = fields["head"];
            let result = json!({
                "number": prs.len() + 1,
                "title": title,
                "draft": false,
                "body": "human description",
                "head": {
                    "ref": head,
                    "repo": {"full_name": "team/example"},
                    "sha": get_remote_tip(head)
                },
                "base": {"ref": base},
                "state": "open"
            });
            prs.push(result.clone());
            if result["number"] == 3 && state["edit_during_expansion"] == true {
                let body = &mut state["comments"][0]["body"];
                *body = json!(format!("{}\nHuman review notes", body.as_str().unwrap()));
            }
            result
        } else {
            assert_eq!(method, "PATCH");
            assert_eq!(fields.len(), 1);
            let pr = &mut prs[route[1].parse::<usize>().unwrap() - 1];
            pr["base"]["ref"] = json!(fields["base"]);
            pr.clone()
        }
    } else {
        assert_eq!(route[0], "issues");
        assert_eq!(fields.len(), 1);
        let body = fields["body"];
        let comments = state["comments"].as_array_mut().unwrap();
        let comment = if method == "POST" {
            comments.push(json!({
                "id": 100 + comments.len(),
                "pr": route[1].parse::<usize>().unwrap(),
                "user": {"id": 42}
            }));
            comments.last_mut().unwrap()
        } else {
            assert_eq!(method, "PATCH");
            assert_eq!(route[1], "comments");
            let id = route[2].parse::<usize>().unwrap();
            comments.iter_mut().find(|c| c["id"] == id).unwrap()
        };
        comment["body"] = json!(body);
        comment.clone()
    }
}

fn main() {
    // Cargo can also run this harnessless test directly with test-runner flags.
    let program = env::args_os().next().unwrap();
    if Path::new(&program).file_name() != Some("gh".as_ref()) {
        return;
    }
    let args: Vec<_> = env::args().skip(1).collect();
    assert_eq!(env::var("GH_PROMPT_DISABLED").unwrap(), "1");
    let mut state: Value = serde_json::from_slice(&fs::read("../state").unwrap()).unwrap();
    if let [pr, view, url, web] = &args[..]
        && pr == "pr"
        && view == "view"
        && web == "--web"
    {
        log_call("WEB", url, &Fields::new());
        println!("browser stdout");
        eprintln!("browser stderr");
        if state["fail"] == "WEB" {
            exit(1);
        }
        return;
    }
    assert_eq!(args[..3], ["api", "--hostname", "github.com"]);
    assert_eq!(args[3], "--method");
    let (method, path) = (args[4].as_str(), args[5].as_str());
    let fields = parse_fields(&args);
    log_call(method, path, &fields);
    let is_pull_query = path == "graphql" && fields["query"].contains("pullRequests(");
    if !is_pull_query && state["fail"] == format!("{method} {path}") {
        eprintln!("{}", state["detail"].as_str().unwrap_or("API unavailable"));
        exit(1);
    }
    if path == "user" {
        println!("{{\"id\":42}}");
        return;
    }
    if path == "graphql" {
        assert_eq!(method, "POST");
        assert_eq!(fields["owner"], "team");
        assert_eq!(fields["name"], "example");
        let query = fields["query"];
        assert!(query.starts_with("query") && !query.contains("mutation"));
        assert!(query.contains("repository(owner: $owner, name: $name)"));
        if is_pull_query {
            println!("{}", query_pulls(&state, &fields));
            return;
        }
        let response = query_comments(&state, &fields);
        if state["edit_after_query"] == true {
            let body = &mut state["comments"][0]["body"];
            *body = json!(format!("{}\nHuman review notes", body.as_str().unwrap()));
            fs::write("../state", state.to_string()).unwrap();
        }
        println!("{response}");
        return;
    }
    let route: Vec<_> = path
        .strip_prefix("repos/team/example/")
        .unwrap()
        .split('/')
        .collect();
    let result = if method == "GET" {
        assert!(args.iter().any(|arg| arg == "--paginate"));
        println!("[]");
        get_page(&state, &route, &fields)
    } else {
        let result = update_state(&mut state, method, &route, &fields);
        fs::write("../state", state.to_string()).unwrap();
        result
    };
    println!("{result}");
}
