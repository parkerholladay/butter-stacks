use super::{Fixture, PermissionsExt, fs};
use serde_json::{Value, json};

const GH: &str = r#"#!/usr/bin/env python3
import json, os, subprocess, sys
def remote_tip(branch):
    return subprocess.check_output(['git','--git-dir=../remote','rev-parse','refs/heads/'+branch], text=True).strip()
args = sys.argv[1:]
assert args[:3] == ['api', '--hostname', 'github.com']
assert os.environ['GH_PROMPT_DISABLED'] == '1'
method, path = args[4:6]
assert args[3] == '--method'
fields = dict(args[i+1].split('=',1) for i,a in enumerate(args) if a == '-f')
with open('../calls','a') as log:
    print(method, path, fields, file=log)
state = json.load(open('../state'))
if state.get('fail') == method+' '+path:
    sys.exit(state.get('detail', 'API unavailable'))
if path == 'user':
    print('{"id":42}')
    sys.exit()
assert path.startswith('repos/team/example/')
route = path.split('/')[3:]
prs, comments = state['prs'], state['comments']
if method == 'GET':
    assert '--paginate' in args
    print('[]')
    if route == ['pulls']:
        assert fields['state'] == 'all' and fields['head'].startswith('team:')
        result = [p for p in prs if p['head']['ref'] == fields['head'][5:]]
        for pr in result:
            if pr['state']=='open':
                pr['head']['sha'] = None if state.get('missing_sha') else remote_tip(pr['head']['ref'])
    else:
        assert route[0]=='issues' and route[2]=='comments'
        result = [c for c in comments if c['pr']==int(route[1])]
elif route[0]=='pulls':
    if method == 'POST':
        assert set(fields)=={'title','base','head'}
        result = dict(number=len(prs)+1, title=fields['title'], body='human description',
            head=dict(ref=fields['head'],repo=dict(full_name='team/example'),sha=remote_tip(fields['head'])),
            base=dict(ref=fields['base']),state='open')
        prs.append(result)
        if result['number'] == 3 and state.get('edit_during_expansion'):
            comments[0]['body'] += '\nHuman review notes'
    else:
        assert method=='PATCH' and set(fields)=={'base'}
        result = prs[int(route[1])-1]
        result['base']['ref']=fields['base']
else:
    assert route[0]=='issues' and set(fields)=={'body'}
    if method=='POST':
        result=dict(id=100+len(comments),pr=int(route[1]),user=dict(id=42))
        comments.append(result)
    else:
        assert method=='PATCH' and route[1]=='comments'
        result=next(c for c in comments if c['id']==int(route[2]))
    result.update(fields)
if method!='GET':
    json.dump(state,open('../state','w'))
print(json.dumps(result))
"#;

fn git(f: &Fixture, args: &[&str]) -> String {
    String::from_utf8(f.run_git(&f.root.join("repo"), args).stdout)
        .unwrap()
        .trim_end()
        .into()
}

fn run(f: &Fixture, args: &[&str], success: bool) -> String {
    let out = f.run_butter(&f.root.join("repo"), args);
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(out.status.success(), success, "{args:?}: {text}");
    text
}

fn save(f: &Fixture, state: &Value) {
    fs::write(f.root.join("state"), state.to_string()).unwrap();
}

fn state(f: &Fixture) -> Value {
    serde_json::from_slice(&fs::read(f.root.join("state")).unwrap()).unwrap()
}

fn calls(f: &Fixture) -> String {
    let path = f.root.join("calls");
    let log = fs::read_to_string(&path).unwrap();
    fs::write(path, "").unwrap();
    log
}

fn setup() -> Fixture {
    let mut f = Fixture::new();
    f.create_checkout(&f.root.join("repo"));
    git(&f, &["config", "user.name", "Butter"]);
    git(&f, &["config", "user.email", "test@example.invalid"]);
    git(&f, &["init", "--bare", "../remote"]);
    git(&f, &["remote", "add", "origin", "../remote"]);
    git(&f, &["push", "origin", "trunk"]);
    run(&f, &["init", "trunk"], true);
    for branch in ["other", "a", "b", "c"] {
        run(&f, &["create", branch, "--no-interactive"], true);
        fs::write(f.root.join("repo").join(branch), branch).unwrap();
        git(&f, &["add", branch]);
        git(&f, &["commit", "-m", &format!("Add {branch}")]);
        if branch == "other" {
            git(&f, &["switch", "trunk"]);
        }
    }
    git(&f, &["switch", "b"]);
    save(&f, &json!({"prs":[],"comments":[]}));
    let bin = f.root.join("bin");
    fs::create_dir(&bin).unwrap();
    for (name, script) in [
        ("gh", GH),
        (
            "git",
            r#"#!/bin/sh
echo "git $*" >> ../calls
PATH=${PATH#*:}
if [ "$1 $2" = 'remote get-url' ]; then
    git "$@" | sed 's|^\.\./remote$|https://github.com/team/example.git|'
else
    exec git "$@"
fi
"#,
        ),
    ] {
        let path = bin.join(name);
        fs::write(&path, script).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    }
    f.path =
        std::env::join_paths(std::iter::once(bin).chain(std::env::split_paths(&f.path))).unwrap();
    f
}

fn setup_fork() -> Fixture {
    let f = setup();
    git(&f, &["switch", "a"]);
    run(&f, &["create", "arm", "--no-interactive"], true);
    git(&f, &["commit", "--allow-empty", "-m", "Add arm"]);
    git(&f, &["switch", "a"]);
    f
}

fn run_submit(f: &Fixture, width: Option<u16>, term: &str, args: &[&str]) -> std::process::Output {
    let mut cmd = f.terminal_command(width.map(super::Terminal::Stdout));
    cmd.env("TERM", term);
    if term == "dumb" || width.is_none() {
        cmd.env("FORCE_HYPERLINK", "1");
    }
    cmd.arg("submit").args(args).output().unwrap()
}

fn submit_output(f: &Fixture, width: Option<u16>, term: &str, args: &[&str]) -> String {
    let out = run_submit(f, width, term, args);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

#[test]
fn global_options_keep_plain_progress_through_comment_failure_and_silence_retries() {
    let f = setup();
    let mut data = state(&f);
    data["fail"] = json!("POST repos/team/example/issues/2/comments");
    save(&f, &data);
    let before = git(&f, &["--git-dir=../remote", "show-ref"]);
    let preview = run(&f, &["submit", "--stack", "-q", "--dry-run"], true);
    assert!(preview.contains("Dry run") && preview.contains("c:"));
    assert_eq!(git(&f, &["--git-dir=../remote", "show-ref"]), before);
    assert_eq!(state(&f), data);

    let out = f.run_butter(&f.root.join("repo"), &["-q", "submit"]);

    assert!(!out.status.success() && out.stdout.is_empty());
    let error = String::from_utf8(out.stderr).unwrap();
    for text in [
        "a: https://github.com/team/example/pull/1 (created)",
        "b: https://github.com/team/example/pull/2 (created)",
        "comment for #1",
        "writing comment for #2",
        "bs submit",
    ] {
        assert!(error.contains(text), "{error}");
    }
    let mut data = state(&f);
    assert_eq!(data["comments"].as_array().unwrap().len(), 1);
    data["fail"] = Value::Null;
    save(&f, &data);
    assert_eq!(run(&f, &["submit", "--quiet"], true), "");
    assert_eq!(state(&f)["comments"].as_array().unwrap().len(), 2);
}

#[test]
fn global_options_keep_full_plain_failure_progress_with_narrow_link_capable_stdout() {
    let f = setup();
    let branch = "feature/long-branch-for-narrow-terminal";
    run(&f, &["create", branch, "--no-interactive"], true);
    git(&f, &["commit", "--allow-empty", "-m", "New layer"]);
    let mut data = state(&f);
    data["fail"] = json!("POST repos/team/example/issues/3/comments");
    save(&f, &data);

    let out = run_submit(&f, Some(21), "xterm-kitty", &["-q"]);

    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
    let error = String::from_utf8(out.stderr).unwrap();
    assert!(
        error.contains(&format!(
            "{branch}: https://github.com/team/example/pull/3 (created)"
        )),
        "{error}"
    );
    assert!(
        error.contains("writing comment for #3") && !error.contains('\x1b'),
        "{error}"
    );
}

#[test]
fn color_links_only_known_numbers_and_fits_terminal_cells() {
    let f = setup();
    git(&f, &["switch", "trunk"]);
    run(
        &f,
        &["create", "界e\u{301}-middle-end", "--no-interactive"],
        true,
    );
    git(&f, &["commit", "--allow-empty", "-m", "New layer"]);
    let link = "\x1b]8;;https://github.com/team/example/pull/1\x1b\\#1\x1b]8;;\x1b\\";

    let kitty = |width, args: &[&str]| submit_output(&f, Some(width), "xterm-kitty", args);
    let new = kitty(80, &["--dry-run"]);
    let published = kitty(21, &[]);
    let preview = kitty(24, &["--dry-run"]);
    assert_eq!(
        super::strip_color(&preview),
        kitty(24, &["--no-color", "-q", "--dry-run"])
    );

    assert_eq!(
        new,
        "\x1b[1mDry run (no writes)\x1b[0m: push to origin\n界e\u{301}-middle-end: (created)\n"
    );
    assert_eq!(published, format!("界e\u{301}…end: {link} (created)\n"));
    assert_eq!(
        preview,
        format!("\x1b[1mDry run\x1b[0m: origin\n界e\u{301}…end: {link} (up to date)\n")
    );
}

#[test]
fn keeps_plain_terminal_numbers_and_unabridged_pipes_even_when_forced() {
    let f = setup();
    git(&f, &["switch", "a"]);

    let pipe = submit_output(&f, None, "xterm-kitty", &[]);
    let preview = submit_output(&f, None, "xterm-kitty", &["--dry-run"]);
    let unknown = submit_output(&f, Some(0), "xterm", &["--dry-run"]);
    let tiny = submit_output(&f, Some(1), "dumb", &[]);

    assert_eq!(
        pipe,
        "a: https://github.com/team/example/pull/1 (created)\n"
    );
    assert_eq!(
        preview,
        "Dry run (no writes): push to origin\na: #1 (up to date)\n"
    );
    assert_eq!(super::strip_color(&unknown), preview);
    assert_eq!(tiny, "…: #1 (up to date)\n");
}

#[test]
fn fork_d_publishes_both_arms_from_root_and_protects_tree_comments() {
    let f = setup_fork();
    git(&f, &["config", "branch.trunk.remote", "origin"]);
    git(&f, &["config", "branch.trunk.merge", "refs/heads/main"]);
    git(&f, &["push", "origin", "trunk:main"]);

    run(&f, &["submit"], true);

    assert_eq!(state(&f)["prs"].as_array().unwrap().len(), 1);

    run(&f, &["submit", "--stack"], true);
    let mut data = state(&f);
    let prs = data["prs"].as_array().unwrap();

    assert_eq!(prs.len(), 4);
    for (pr, (head, base)) in prs
        .iter()
        .zip([("a", "main"), ("arm", "a"), ("b", "a"), ("c", "b")])
    {
        assert_eq!(pr["head"]["ref"], head);
        assert_eq!(pr["base"]["ref"], base);
    }
    assert_eq!(data["comments"].as_array().unwrap().len(), 4);
    let body = data["comments"][2]["body"].as_str().unwrap();
    assert_eq!(
        body,
        "<!-- butter-stacks:navigation:v1 -->\n**Butter Stacks**\n\n`◯` #2\n\n`│ ◯` #4\n\n`│ ◯` #3 ← current\n\n`◯─┘` #1"
    );

    calls(&f);
    run(&f, &["submit", "--stack"], true);
    let log = calls(&f);

    assert!(!log.contains("POST") && !log.contains("PATCH"));
    assert_eq!(state(&f), data);

    data["comments"][2]["body"] = json!(format!("{body}\n  - human notes"));
    save(&f, &data);

    let error = run(&f, &["submit", "--stack"], false);

    assert!(error.contains("conflicting Butter comment on #3"));
    assert_eq!(state(&f), data);
}

#[test]
fn fork_d_reads_sibling_context_without_publishing_it_from_an_arm() {
    let f = setup_fork();
    git(&f, &["switch", "arm"]);
    run(&f, &["submit"], true);
    git(&f, &["commit", "--allow-empty", "-m", "unpublished"]);
    git(&f, &["switch", "b"]);
    let mut before = state(&f);
    before["prs"][1]["base"]["ref"] = json!("trunk");
    save(&f, &before);
    calls(&f);

    let preview = run(&f, &["submit", "--stack", "--dry-run"], true);
    let log = calls(&f);

    assert_eq!(
        preview,
        "Dry run (no writes): push to origin\na: #1 (up to date)\nb: (created)\nc: (created)\n"
    );
    assert!(log.contains("'head': 'team:arm'"));
    assert!(log.contains("GET repos/team/example/issues/1/comments"));
    assert!(!log.contains("issues/2/"));
    assert!(!log.contains("git push") && !log.contains("POST") && !log.contains("PATCH"));
    assert_eq!(state(&f), before);

    run(&f, &["submit"], true);

    assert_eq!(state(&f)["prs"].as_array().unwrap().len(), 3);
    assert_eq!(state(&f)["prs"][2]["head"]["ref"], "b");

    run(&f, &["submit", "--stack"], true);
    let data = state(&f);
    let log = calls(&f);

    assert_eq!(data["prs"][3]["head"]["ref"], "c");
    assert_eq!(data["prs"][1], before["prs"][1]);
    assert_eq!(data["comments"][1], before["comments"][1]);
    assert!(
        data["comments"][0]["body"]
            .as_str()
            .unwrap()
            .ends_with("`◯` #2\n\n`│ ◯` #4\n\n`│ ◯` #3\n\n`◯─┘` #1 ← current")
    );
    assert!(!log.contains("issues/2/") && !log.contains("team:other"));
    assert!(
        !log.lines()
            .any(|line| line.starts_with("git push") && line.contains("refs/heads/arm"))
    );
}

#[test]
fn previews_then_publishes_only_through_current_without_touching_local_work() {
    let f = setup();
    git(&f, &["tag", "-a", "v1", "-m", "release"]);
    git(&f, &["config", "push.followTags", "true"]);
    fs::write(f.root.join("repo/b"), "staged").unwrap();
    git(&f, &["add", "b"]);
    fs::write(f.root.join("repo/b"), "unstaged").unwrap();
    let snapshot = || {
        ["b", ".git/index", ".git/HEAD", ".git/butter-stacks"]
            .map(|p| fs::read(f.root.join("repo").join(p)).unwrap())
    };
    let before = snapshot();
    let refs = git(&f, &["show-ref"]);
    let initial = state(&f);

    let preview = run(&f, &["submit", "--dry-run"], true);
    let log = calls(&f);

    assert_eq!(
        preview,
        "Dry run (no writes): push to origin\na: (created)\nb: (created)\n"
    );
    assert!(!log.lines().any(|l| {
        ["POST", "PATCH", "git push", "git fetch"]
            .iter()
            .any(|s| l.starts_with(s))
    }));
    assert!(log.contains("GET repos/team/example/pulls"));
    assert_eq!(state(&f), initial);
    assert_eq!(snapshot(), before);
    assert_eq!(git(&f, &["show-ref"]), refs);

    let output = run(&f, &["submit"], true);
    let data = state(&f);
    let log = calls(&f);

    assert_eq!(
        output,
        "a: https://github.com/team/example/pull/1 (created)\nb: https://github.com/team/example/pull/2 (created)\n"
    );
    assert!(log.find("GET ").unwrap() < log.find("git push").unwrap());
    assert!(!log.contains("git fetch"));
    assert!(log.contains("--force-if-includes") && log.contains("--force-with-lease=refs/heads/a"));
    assert_eq!(snapshot(), before);
    assert_eq!(
        git(
            &f,
            &["--git-dir=../remote", "for-each-ref", "--format=%(refname)"]
        ),
        "refs/heads/a\nrefs/heads/b\nrefs/heads/trunk"
    );
    assert_eq!(data["prs"][0]["title"], "Add a");
    assert_eq!(data["prs"][0]["base"]["ref"], "trunk");
    assert_eq!(data["prs"][1]["title"], "Add b");
    assert_eq!(data["prs"][1]["base"]["ref"], "a");
    assert_eq!(data["comments"].as_array().unwrap().len(), 2);
    assert_eq!(
        data["comments"][1]["body"],
        "<!-- butter-stacks:navigation:v1 -->\n**Butter Stacks**\n\n- #2 ← current\n- #1"
    );
}

#[test]
fn joins_nested_forks_in_list_order() {
    let f = setup_fork();
    git(&f, &["switch", "b"]);
    run(&f, &["create", "d", "--no-interactive"], true);
    git(&f, &["commit", "--allow-empty", "-m", "Add d"]);
    git(&f, &["switch", "a"]);

    run(&f, &["submit", "--stack"], true);
    let data = state(&f);
    run(&f, &["submit", "--stack"], true);

    assert_eq!(
        data["comments"][0]["body"],
        "<!-- butter-stacks:navigation:v1 -->\n**Butter Stacks**\n\n`◯` #2\n\n`│ ◯` #4\n\n`│ │ ◯` #5\n\n`│ ◯─┘` #3\n\n`◯─┘` #1 ← current"
    );
    assert_eq!(state(&f), data);
}

#[test]
fn upgrades_legacy_navigation_in_place_once() {
    let f = setup_fork();
    run(&f, &["submit", "--stack"], true);
    let expected = state(&f);
    let mut old = expected.clone();
    old["comments"][0]["body"] =
        json!("<!-- butter-stacks:navigation:v1 -->\n**Butter stack**\n\n- #1 ← current\n- #3");
    old["comments"][2]["body"] = json!(
        "<!-- butter-stacks:navigation:v1 -->\n**Butter stack**\n\n- #1\n  - #2\n  - #3 ← current\n    - #4"
    );
    save(&f, &old);
    calls(&f);

    run(&f, &["submit", "--stack", "--dry-run"], true);
    let preview = calls(&f);

    assert_eq!(state(&f), old);
    assert!(
        !preview.contains("PATCH") && !preview.contains("POST") && !preview.contains("git push")
    );

    run(&f, &["submit", "--stack"], true);
    let log = calls(&f);

    assert!(log.contains("PATCH repos/team/example/issues/comments/100 "));
    assert!(log.contains("PATCH repos/team/example/issues/comments/102 "));
    assert!(!log.contains("POST"));
    assert_eq!(state(&f), expected);

    run(&f, &["submit", "--stack"], true);
    let log = calls(&f);

    assert!(!log.contains("PATCH") && !log.contains("POST"));
    assert_eq!(state(&f), expected);
}

#[test]
fn refuses_to_overwrite_malformed_navigation() {
    let f = setup_fork();
    run(&f, &["submit", "--stack"], true);
    let mut data = state(&f);
    for rows in [
        "`◯` #2\n\n`│ ◯` #3\n\n`◯─┴` #1 ← current",
        "`◯` #2\n\n`│ ◯` #3\n\n`│ ◯` #1 ← current",
        "`◯` #2 ← current\n\n`│ ◯` #3\n\n`◯─┘` #1",
        "`◯` #2\n\n`│ ◯` #2\n\n`◯─┘` #1 ← current",
        "- #0\n- #1 ← current",
    ] {
        data["comments"][0]["body"] = json!(format!(
            "<!-- butter-stacks:navigation:v1 -->\n**Butter Stacks**\n\n{rows}"
        ));
        save(&f, &data);
        calls(&f);

        let error = run(&f, &["submit", "--stack"], false);

        assert!(error.contains("conflicting Butter comment on #1"));
        let log = calls(&f);
        assert!(!log.contains("PATCH") && !log.contains("POST"));
        assert_eq!(state(&f), data);
    }
}

#[test]
fn retries_partial_publication_retargets_expands_and_keeps_open_descendants() {
    let f = setup();
    let mut data = state(&f);
    data["fail"] = json!("POST repos/team/example/issues/2/comments");
    save(&f, &data);

    let error = run(&f, &["submit"], false);

    assert!(error.contains("b: https://github.com/team/example/pull/2 (created)"));
    assert!(error.contains("writing comment for #2") && error.contains("bs submit"));
    let mut data = state(&f);
    assert_eq!(data["comments"].as_array().unwrap().len(), 1);
    data["fail"] = Value::Null;
    data["prs"][1]["base"]["ref"] = json!("trunk");
    data["comments"]
        .as_array_mut()
        .unwrap()
        .push(json!({"pr":1,"body":"my thoughts","id":500,"user":{"id":1}}));
    save(&f, &data);
    calls(&f);

    let preview = run(&f, &["submit", "--stack", "--dry-run"], true);
    let log = calls(&f);

    assert_eq!(
        preview,
        "Dry run (no writes): push to origin\na: #1 (up to date)\nb: #2 (retargeted)\nc: (created)\n"
    );
    assert!(log.contains("GET repos/team/example/issues/2/comments"));
    assert_eq!(state(&f), data);
    assert!(!log.lines().any(|line| {
        ["POST", "PATCH", "git push", "git fetch"]
            .iter()
            .any(|prefix| line.starts_with(prefix))
    }));

    let output = run(&f, &["submit", "--stack"], true);
    let data = state(&f);

    assert_eq!(
        output,
        "a: https://github.com/team/example/pull/1 (up to date)\nb: https://github.com/team/example/pull/2 (retargeted)\nc: https://github.com/team/example/pull/3 (created)\n"
    );
    assert_eq!(data["prs"][1]["base"]["ref"], "a");
    assert_eq!(data["prs"][1]["body"], "human description");
    assert_eq!(data["prs"].as_array().unwrap().len(), 3);
    assert_eq!(data["comments"][1]["body"], "my thoughts");
    assert_eq!(data["comments"].as_array().unwrap().len(), 4);
    assert!(data["comments"][0]["body"].as_str().unwrap().contains("#3"));
    calls(&f);

    run(&f, &["submit"], true);
    let log = calls(&f);

    assert_eq!(state(&f), data);
    assert!(!log.contains("PATCH") && !log.contains("POST") && !log.contains("issues/3/"));
}

#[test]
fn preserves_review_notes_added_while_creating_the_next_pr() {
    let f = setup();
    run(&f, &["submit"], true);
    let mut data = state(&f);
    let original = data["comments"][0]["body"].as_str().unwrap().to_owned();
    data["edit_during_expansion"] = json!(true);
    save(&f, &data);

    let output = f.run_butter(&f.root.join("repo"), &["submit", "--stack"]);
    let error = String::from_utf8(output.stderr).unwrap();
    let data = state(&f);

    assert_eq!(data["prs"][2]["number"], 3);
    assert_eq!(
        data["comments"][0]["body"],
        format!("{original}\nHuman review notes")
    );
    assert!(!output.status.success());
    assert!(
        error.contains("conflicting Butter comment on #1"),
        "{error}"
    );
    assert!(error.contains("rerun `bs submit --stack`"), "{error}");
}

#[test]
fn refuses_edited_foreign_and_duplicate_navigation_comments() {
    let f = setup();
    run(&f, &["submit"], true);
    let original = state(&f);
    for change in ["edit", "foreign", "duplicate"] {
        let mut data = original.clone();
        let comment = &mut data["comments"][0];
        match change {
            "edit" => {
                comment["body"] = json!(format!(
                    "{}\nhuman notes",
                    comment["body"].as_str().unwrap()
                ))
            }
            "foreign" => comment["user"]["id"] = json!(7),
            _ => data["comments"]
                .as_array_mut()
                .unwrap()
                .push(original["comments"][0].clone()),
        }
        save(&f, &data);

        calls(&f);
        let preview = run(&f, &["submit", "--dry-run"], false);
        assert!(preview.contains("conflicting Butter comment on #1"));
        assert!(!calls(&f).contains("git push"));
        let error = run(&f, &["submit"], false);

        assert!(error.contains("comment"));
        assert_eq!(state(&f), data);
    }
}

#[test]
fn distinguishes_forks_ambiguous_reads_failures_and_closed_tips() {
    let f = setup();
    run(&f, &["submit"], true);
    let mut data = state(&f);
    data["prs"][0]["head"]["repo"]["full_name"] = json!("fork/example");
    save(&f, &data);

    run(&f, &["submit"], true);

    assert_eq!(state(&f)["prs"].as_array().unwrap().len(), 3);
    calls(&f);
    let original = state(&f);
    for issue in ["ambiguous", "closed", "auth", "reading PRs"] {
        let mut data = original.clone();
        data["prs"][0]["head"]["repo"]["full_name"] = json!("team/example");
        if issue == "closed" {
            data["prs"].as_array_mut().unwrap().pop();
            data["prs"][0]["state"] = json!("closed");
            data["prs"][0]["head"]["sha"] = json!(git(&f, &["rev-parse", "a"]));
        }
        if issue == "auth" {
            data["fail"] = json!("GET user");
        }
        if issue == "reading PRs" {
            data["fail"] = json!("GET repos/team/example/pulls");
        }
        save(&f, &data);

        let error = run(&f, &["submit"], false);

        assert!(error.contains(issue), "{error}");
        assert!(!calls(&f).contains("git push"));
        assert_eq!(state(&f), data);
    }
}

#[test]
fn uses_configured_upstream_and_rejects_unsafe_targets() {
    let f = setup();
    git(&f, &["remote", "rename", "origin", "source"]);
    git(&f, &["config", "branch.trunk.remote", "source"]);
    git(&f, &["config", "branch.trunk.merge", "refs/heads/main"]);
    git(&f, &["push", "source", "trunk:main"]);
    calls(&f);

    let preview = run(&f, &["submit", "--dry-run"], true);
    assert_eq!(
        preview,
        "Dry run (no writes): push to source\na: (created)\nb: (created)\n"
    );
    run(&f, &["submit"], true);

    assert_eq!(state(&f)["prs"][0]["base"]["ref"], "main");
    for (key, value) in [
        ("branch.trunk.merge", "refs/heads/b"),
        ("remote.source.mirror", "true"),
        ("remote.source.pushurl", "../other"),
    ] {
        git(&f, &["config", key, value]);
        calls(&f);

        run(&f, &["submit"], false);

        assert!(!calls(&f).contains("git push"));
        git(&f, &["config", "--unset", key]);
    }
    for _ in 0..2 {
        git(
            &f,
            &["config", "--add", "remote.source.pushurl", "../remote"],
        );
    }

    let error = run(&f, &["submit"], false);

    assert!(error.contains("one push URL"));
    assert!(!calls(&f).contains("git push"));
}

#[test]
fn accepts_restack_but_rejects_external_updates_even_after_background_fetch() {
    let f = setup();
    run(&f, &["submit"], true);
    git(&f, &["switch", "a"]);
    git(&f, &["commit", "--amend", "-m", "amended"]);
    git(&f, &["switch", "b"]);
    assert!(run(&f, &["submit"], false).contains("restack"));
    run(&f, &["restack"], true);
    let mut data = state(&f);
    data["prs"][1]["base"]["ref"] = json!("trunk");
    save(&f, &data);

    let preview = run(&f, &["submit", "--dry-run"], true);
    let output = run(&f, &["submit"], true);

    assert_eq!(
        preview,
        "Dry run (no writes): push to origin\na: #1 (updated)\nb: #2 (updated, retargeted)\n"
    );
    assert_eq!(
        output,
        "a: https://github.com/team/example/pull/1 (updated)\nb: https://github.com/team/example/pull/2 (updated, retargeted)\n"
    );
    assert_eq!(state(&f)["prs"][1]["base"]["ref"], "a");
    assert_eq!(
        git(&f, &["rev-parse", "b"]),
        git(&f, &["rev-parse", "origin/b"])
    );
    git(&f, &["push", "../remote", "c:refs/heads/b"]);
    calls(&f);
    for fetched in [false, true] {
        if fetched {
            git(&f, &["fetch", "origin"]);
            calls(&f);
        }

        let error = run(&f, &["submit"], false);

        assert!(error.contains("a: https://github.com/team/example/pull/1 (up to date)"));
        assert!(!error.contains("/pull/2"));
        assert!(
            error.contains("push") && error.contains("bs submit"),
            "{error}"
        );
        assert!(!calls(&f).contains("git fetch"));
        assert_eq!(
            git(&f, &["--git-dir=../remote", "rev-parse", "b"]),
            git(&f, &["rev-parse", "c"])
        );
    }
}

fn setup_retarget() -> (Fixture, Value) {
    let f = setup();
    run(&f, &["submit"], true);
    let mut data = state(&f);
    data["prs"][1]["base"]["ref"] = json!("trunk");
    (f, data)
}

#[test]
fn color_highlights_only_unknown_heads_and_preserves_external_failure_detail() {
    let (f, mut data) = setup_retarget();
    data["missing_sha"] = json!(true);
    data["fail"] = json!("PATCH repos/team/example/pulls/2");
    data["detail"] = json!("run `bs abort` or gh auth login");
    save(&f, &data);
    let output = |args: &[&str]| submit_output(&f, Some(80), "xterm", args);
    let results = "a: #1 (\x1b[33mhead unknown\x1b[0m)\nb: #2 (retargeted)\n";

    let preview = output(&["--dry-run", "-q"]);
    let plain = output(&["--no-color", "--dry-run"]);

    assert_eq!(
        preview,
        format!("\x1b[1mDry run (no writes)\x1b[0m: push to origin\n{results}")
    );
    assert_eq!(super::strip_color(&preview), plain);
    assert_eq!(state(&f), data);
    let error = f.terminal_error(&["submit", "-q"]);
    assert_eq!(
        error,
        "a: https://github.com/team/example/pull/1 (head unknown)\n\
         \x1b[31mbs:\x1b[0m pushed b; retargeting #2 to a: \
         \x1b[1mgh PATCH repos/team/example/pulls/2\x1b[0m \x1b[31mfailed\x1b[0m; \
         check `\x1b[36mgh auth status\x1b[0m` and repository access: run `bs abort` or gh auth login\n\
         Resolve the issue and rerun `\x1b[36mbs submit\x1b[0m`.\n"
    );
    assert_eq!(
        super::strip_color(&error),
        run(&f, &["submit", "-q"], false)
    );
    data["fail"] = Value::Null;
    save(&f, &data);
    assert_eq!(output(&[]), results);
    assert!(!state(&f).to_string().contains("\\u001b"));
}

#[test]
fn reports_completed_push_but_not_pr_success_when_retarget_fails() {
    let (f, mut data) = setup_retarget();
    data["fail"] = json!("PATCH repos/team/example/pulls/2");
    save(&f, &data);

    let error = run(&f, &["submit"], false);

    assert!(error.contains("a: https://github.com/team/example/pull/1 (up to date)"));
    assert!(!error.contains("/pull/2"));
    assert!(error.contains("pushed b") && error.contains("retargeting #2 to a"));
    assert!(error.contains("rerun `bs submit`"));

    let quiet = f.run_butter(&f.root.join("repo"), &["submit", "--quiet"]);
    assert!(!quiet.status.success() && quiet.stdout.is_empty());
    assert_eq!(String::from_utf8(quiet.stderr).unwrap(), error);
}

#[test]
fn avoids_claiming_head_changes_without_a_pr_sha() {
    let (f, mut data) = setup_retarget();
    data["missing_sha"] = json!(true);
    save(&f, &data);

    let preview = run(&f, &["submit", "--dry-run"], true);
    let output = run(&f, &["submit"], true);

    assert_eq!(
        preview,
        "Dry run (no writes): push to origin\na: #1 (head unknown)\nb: #2 (retargeted)\n"
    );
    assert_eq!(
        output,
        "a: https://github.com/team/example/pull/1 (head unknown)\nb: https://github.com/team/example/pull/2 (retargeted)\n"
    );
}

#[test]
fn validates_scope_operations_and_selected_history_before_publication() {
    let f = setup();
    assert!(run(&f, &["--help"], true).contains("submit"));
    assert!(run(&f, &["submit", "--help"], true).contains("--dry-run"));
    run(&f, &["submit", "--stack", "--stack"], false);
    git(&f, &["branch", "untracked"]);
    for branch in ["trunk", "untracked", "--detach"] {
        git(&f, &["switch", branch]);
        assert!(run(&f, &["submit"], false).contains("tracked"));
    }
    git(&f, &["switch", "trunk"]);
    git(&f, &["commit", "--allow-empty", "-m", "advance"]);
    git(&f, &["switch", "b"]);
    let marker = f.root.join("repo/.git/MERGE_HEAD");
    fs::write(&marker, "").unwrap();
    assert!(run(&f, &["submit"], false).contains("operation"));
    fs::remove_file(marker).unwrap();
    git(&f, &["branch", "-f", "c", "other"]);

    run(&f, &["submit", "--dry-run"], true);

    assert!(run(&f, &["submit", "--stack"], false).contains("refresh"));
    git(&f, &["branch", "-f", "c", "b"]);
    assert!(run(&f, &["submit", "--stack"], false).contains("empty"));
    assert!(!calls(&f).contains("git push"));
}
