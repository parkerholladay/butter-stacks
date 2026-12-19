use super::{
    Fixture, add_layer, assert_boundary, bs, commit, create_tracked_branch, fs, git, oid, reject,
    resolve, setup,
};

fn fork() -> Fixture {
    let f = setup();
    for (branch, parent) in [
        ("docs", "trunk"),
        ("api", "trunk"),
        ("mobile", "api"),
        ("web", "api"),
        ("ui", "web"),
    ] {
        git(&f, &["switch", "-c", branch, parent]);
        commit(&f, branch, branch);
    }
    bs(&f, &["track", "docs", "--parent", "trunk"]);
    bs(
        &f,
        &["track", "mobile", "--parent", "api", "--parent", "trunk"],
    );
    bs(&f, &["track", "ui", "--parent", "web", "--parent", "api"]);
    git(&f, &["config", "rebase.updateRefs", "true"]);
    f
}

fn assert_web(f: &Fixture) {
    assert_eq!(oid(f, "ui^"), oid(f, "web"));
    assert_eq!(oid(f, "web^"), oid(f, "api"));
    assert_boundary(f, "ui", "web");
    assert_boundary(f, "web", "api");
}

#[test]
fn previews_amended_parent_in_fork_order_without_touching_the_stack() {
    let f = fork();
    git(&f, &["switch", "api"]);
    git(&f, &["commit", "--amend", "-m", "replacement"]);
    let before = snapshot(&f);
    let expected = [("mobile", "api"), ("web", "api"), ("ui", "web")];

    let plan = bs(&f, &["restack", "--dry-run"]);

    assert_eq!(snapshot(&f), before);
    assert!(!plan.contains("docs"), "{plan}");
    let mut lines = plan.lines();
    for (branch, parent) in expected {
        let base = oid(&f, &format!("{branch}^"));
        let tip = oid(&f, branch);
        let action = format!("Would replay {branch} {base}..{tip} onto {parent}");
        assert!(lines.any(|line| line.contains(&action)), "{plan}");
    }
    let output = bs(&f, &["restack"]);
    let mut lines = output.lines();
    for (branch, parent) in expected {
        let action = format!("restacked {branch} onto {parent}");
        assert!(lines.any(|line| line.contains(&action)), "{output}");
        assert_boundary(&f, branch, parent);
    }
    assert_web(&f);
    let plan = bs(&f, &["restack", "--dry-run"]);
    assert!(
        plan.contains("up to date") && !plan.contains("replay"),
        "{plan}"
    );
}

#[test]
fn fork_c_amend_replays_relative_scope_then_trunk_catches_up_sibling() {
    let f = fork();
    let mobile = oid(&f, "mobile");
    let docs = oid(&f, "docs");
    git(&f, &["switch", "api"]);
    git(&f, &["commit", "--amend", "-m", "replacement"]);
    git(&f, &["switch", "web"]);

    let plan = bs(&f, &["restack", "--dry-run"]);
    assert!(!plan.contains("replay mobile"), "{plan}");
    assert!(
        plan.contains("replay web") && plan.contains("replay ui"),
        "{plan}"
    );
    let output = bs(&f, &["restack"]);

    assert!(output.contains("mobile"), "{output}");
    assert_web(&f);
    assert_eq!(oid(&f, "mobile"), mobile);
    let rows = fs::read_to_string(f.root.join("repo/.git/butter-stacks")).unwrap();
    assert!(rows.contains(&format!(
        "refs/heads/mobile\trefs/heads/api\t{}",
        oid(&f, "mobile^")
    )));
    git(&f, &["switch", "trunk"]);
    bs(&f, &["restack", "--stack", "api"]);
    assert_eq!(oid(&f, "mobile^"), oid(&f, "api"));
    assert_boundary(&f, "mobile", "api");
    assert_eq!(oid(&f, "docs"), docs);
}

fn advance(f: &Fixture, path: &str, start: &str) {
    git(f, &["switch", "trunk"]);
    commit(f, path, "upstream");
    git(f, &["switch", start]);
}

fn snapshot(f: &Fixture) -> (String, String, Vec<u8>) {
    (
        git(f, &["show-ref", "--head"]),
        git(f, &["status"]),
        fs::read(f.root.join("repo/.git/butter-stacks")).unwrap(),
    )
}

fn assert_changed_head_refused(action: &str) {
    let f = fork();
    advance(&f, "mobile", "api");
    assert!(reject(&f, &["restack"]).contains("mobile onto api"));
    git(&f, &["reset", "--hard", "web"]);
    let before = snapshot(&f);

    let error = reject(&f, &[action]);

    assert_eq!(snapshot(&f), before);
    assert!(error.contains("git status"), "{error}");
    assert!(f.root.join("repo/.git/rebase-merge").is_dir());
}

#[test]
fn fork_c_continue_refuses_changed_detached_head() {
    assert_changed_head_refused("continue");
}

#[test]
fn fork_c_abort_refuses_changed_detached_head() {
    assert_changed_head_refused("abort");
}

#[test]
fn fork_c_continue_accepts_new_pause_on_same_branch() {
    let f = fork();
    git(&f, &["switch", "mobile"]);
    commit(&f, "later", "second");
    advance(&f, "mobile", "trunk");
    commit(&f, "later", "upstream second");
    git(&f, &["switch", "api"]);
    reject(&f, &["restack"]);
    let first = oid(&f, "HEAD");
    resolve(&f, "mobile");

    assert!(reject(&f, &["continue"]).contains("mobile onto api"));
    assert_ne!(oid(&f, "HEAD"), first);
    resolve(&f, "later");
    bs(&f, &["continue"]);

    assert_eq!(oid(&f, "mobile~2"), oid(&f, "api"));
    assert_eq!(git(&f, &["show", "mobile:later"]), "resolved");
    assert_web(&f);
}

fn inherited(is_empty: bool) -> Fixture {
    let f = setup();
    add_layer(&f, "api", "trunk", "api");
    add_layer(&f, "mobile", "api", "mobile");
    git(&f, &["switch", "api"]);
    create_tracked_branch(&f, "web", "api");
    git(&f, &["switch", "api"]);
    if is_empty {
        git(&f, &["commit", "--allow-empty", "-m", "api2"]);
    } else {
        commit(&f, "shared", "api2");
        commit(&f, "shared", "api3");
    }
    git(&f, &["switch", "web"]);
    git(&f, &["merge", "--ff-only", "api"]);
    commit(&f, "web", "web");
    f
}

#[test]
fn fork_c_inherited_content_is_not_reapplied_after_parent_rewrite() {
    let f = inherited(false);
    advance(&f, "independent", "web");
    let before = snapshot(&f);
    let range = format!("{}..{}", oid(&f, "api"), oid(&f, "web"));

    let plan = bs(&f, &["restack", "--dry-run"]);

    assert_eq!(snapshot(&f), before);
    assert!(plan.contains("inherited boundary for web"), "{plan}");
    assert!(
        plan.contains(&format!("replay web {range} onto api")),
        "{plan}"
    );
    bs(&f, &["restack"]);

    assert_eq!(git(&f, &["show", "web:shared"]), "api3");
    assert_eq!(oid(&f, "web^"), oid(&f, "api"));
    assert_boundary(&f, "web", "api");
}

#[test]
fn fork_c_inherited_empty_commit_occurs_once_after_parent_rewrite() {
    let f = inherited(true);
    advance(&f, "independent", "web");

    bs(&f, &["restack"]);

    assert_eq!(
        git(&f, &["log", "--format=%s", "trunk..web"]),
        "web\napi2\napi"
    );
}

#[test]
fn fork_c_inherited_boundary_survives_parent_pause_abort_and_retry() {
    let f = inherited(true);
    advance(&f, "api", "web");
    let web = oid(&f, "web");

    assert!(reject(&f, &["restack"]).contains("api onto trunk"));
    assert_boundary(&f, "web", "api");
    bs(&f, &["abort"]);

    assert_eq!(oid(&f, "web"), web);
    assert_boundary(&f, "web", "api");
    reject(&f, &["restack"]);
    resolve(&f, "api");
    bs(&f, &["continue"]);
    assert_eq!(
        git(&f, &["log", "--format=%s", "trunk..web"]),
        "web\napi2\napi"
    );
}

#[test]
fn fork_c_excluded_inheritance_blocks_before_parent_rewrite_only() {
    let f = inherited(true);
    git(&f, &["switch", "mobile"]);
    let web = oid(&f, "web");
    let rows = f.root.join("repo/.git/butter-stacks");
    let original = fs::read_to_string(&rows).unwrap();
    bs(&f, &["restack"]);
    assert_eq!(oid(&f, "web"), web);
    let web_row = |text: &str| {
        text.lines()
            .find(|row| row.starts_with("refs/heads/web\t"))
            .unwrap()
            .to_owned()
    };
    assert_eq!(
        web_row(&original),
        web_row(&fs::read_to_string(rows).unwrap())
    );
    advance(&f, "independent", "mobile");
    let before = snapshot(&f);

    let preview = reject(&f, &["restack", "--dry-run"]);
    assert_eq!(snapshot(&f), before);
    let error = reject(&f, &["restack"]);

    assert_eq!(preview, error);
    assert_eq!(snapshot(&f), before);
    assert!(
        error.contains("web") && error.contains("git switch 'api'"),
        "{error}"
    );
    git(&f, &["switch", "api"]);
    bs(&f, &["restack"]);
    assert_eq!(oid(&f, "web^"), oid(&f, "api"));
    assert_eq!(oid(&f, "mobile^"), oid(&f, "api"));
}

#[test]
fn fork_c_shared_ancestor_pause_keeps_relative_selection() {
    let f = fork();
    advance(&f, "api", "web");
    let mobile = oid(&f, "mobile");

    let error = reject(&f, &["restack"]);
    assert!(error.contains("Finished: 0\nPending: 2\n"), "{error}");
    resolve(&f, "api");
    bs(&f, &["continue"]);

    assert_web(&f);
    assert_eq!(oid(&f, "api^"), oid(&f, "trunk"));
    assert_eq!(oid(&f, "mobile"), mobile);
    assert_eq!(git(&f, &["branch", "--show-current"]), "web");
}

#[test]
fn fork_c_moved_pending_sibling_blocks_continue_before_finishing_conflict() {
    let f = fork();
    advance(&f, "mobile", "api");
    reject(&f, &["restack"]);
    resolve(&f, "mobile");
    git(&f, &["branch", "-f", "web", "ui"]);
    let before = git(&f, &["show-ref", "--head"]);

    let error = reject(&f, &["continue"]);

    assert!(error.contains("git status"), "{error}");
    assert_eq!(git(&f, &["show-ref", "--head"]), before);
}

#[test]
fn fork_c_abort_keeps_completed_parent_then_rerun_finishes_both_arms() {
    let f = fork();
    advance(&f, "mobile", "api");
    let before = [oid(&f, "mobile"), oid(&f, "web")];
    let error = reject(&f, &["restack"]);
    assert!(error.contains("Finished: 1\nPending: 2\n"), "{error}");
    let api = oid(&f, "api");

    let output = bs(&f, &["abort"]);

    assert!(output.contains("bs restack"), "{output}");
    assert_eq!(git(&f, &["branch", "--show-current"]), "api");
    assert_eq!([oid(&f, "mobile"), oid(&f, "web")], before);
    assert_boundary(&f, "api", "trunk");
    reject(&f, &["restack"]);
    resolve(&f, "mobile");
    bs(&f, &["continue"]);
    assert_eq!(oid(&f, "api"), api);
    assert_eq!(oid(&f, "mobile^"), api);
    assert_web(&f);
}
