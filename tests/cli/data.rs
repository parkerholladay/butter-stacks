use super::harness::{Fixture, add_layer, bs, commit_empty, get_navigation_snapshot, git, setup};
use std::fs;

fn assert_failure(f: &Fixture, args: &[&str], reason: &str) -> String {
    let out = f.run_butter(&f.root.join("repo"), args);

    assert_eq!(out.status.code(), Some(1), "{args:?}");
    assert!(out.stdout.is_empty(), "{args:?}");
    let stderr = String::from_utf8(out.stderr).unwrap();
    assert!(stderr.contains(reason), "{args:?}: {stderr}");
    stderr
}

#[test]
fn reads_direct_saved_links_without_touching_dirty_work() {
    let f = Fixture::new();
    let repo = f.root.join("repo");
    f.create_checkout(&repo);
    git(&f, &["branch", "-m", "develop"]);
    bs(&f, &["init", "develop"]);
    assert_eq!(bs(&f, &["trunk"]), "develop\n");
    assert_eq!(bs(&f, &["parent"]), "");
    assert_eq!(bs(&f, &["children"]), "");
    add_layer(&f, "api", "develop");
    add_layer(&f, "cli", "api");
    add_layer(&f, "deep", "cli");
    add_layer(&f, "web", "api");
    fs::write(repo.join("dirty"), "staged").unwrap();
    git(&f, &["add", "dirty"]);
    fs::write(repo.join("dirty"), "edited").unwrap();
    let before = get_navigation_snapshot(&f, &repo);

    assert_eq!(bs(&f, &["parent"]), "api\n");
    assert_eq!(bs(&f, &["children"]), "");
    for flag in ["-b", "--branch"] {
        assert_eq!(bs(&f, &["parent", flag, "api"]), "develop\n");
        assert_eq!(bs(&f, &["children", flag, "api"]), "cli\nweb\n");
        assert!(bs(&f, &["info", flag, "api"]).contains("Children: cli, web\n"));
    }
    assert_failure(&f, &["info", "-b", "HEAD~1"], "not tracked");
    assert_eq!(get_navigation_snapshot(&f, &repo), before);
    assert_eq!(fs::read(repo.join("dirty")).unwrap(), b"edited");
}

#[test]
fn reads_saved_names_even_when_detached_untracked_or_missing_branches() {
    let f = setup();
    add_layer(&f, "api", "trunk");
    add_layer(&f, "web", "api");
    git(&f, &["checkout", "-b", "other"]);
    git(&f, &["branch", "-D", "api"]);

    assert_eq!(bs(&f, &["trunk"]), "trunk\n");
    assert_failure(&f, &["children"], "not tracked");
    assert_failure(&f, &["parent", "-b", "other"], "not tracked");
    assert_eq!(bs(&f, &["parent", "-b", "web"]), "api\n");
    git(&f, &["checkout", "--detach"]);
    assert_eq!(bs(&f, &["trunk"]), "trunk\n");
    for command in ["parent", "children", "info"] {
        let error = assert_failure(&f, &[command], "detached HEAD");
        assert!(error.contains(&format!("bs {command} -b <branch>")));
    }
    assert_eq!(bs(&f, &["children", "-b", "api"]), "web\n");
    assert_eq!(bs(&f, &["parent", "-b", "api"]), "trunk\n");
    assert_failure(&f, &["info", "-b", "api"], "missing");
    assert_failure(&f, &["info", "-b", "web"], "missing");
    assert_eq!(
        bs(&f, &["info", "--branch", "trunk"]),
        "Branch: trunk\nTrunk: trunk\nParent: (none)\nChildren: api\nNeeds restack: not applicable\nCommits: not applicable\n"
    );
}

#[test]
fn reports_only_own_commits_from_the_saved_cutoff_after_parent_amendment() {
    let f = setup();
    add_layer(&f, "api", "trunk");
    add_layer(&f, "web", "api");
    let first = git(&f, &["rev-parse", "--short", "web"]);
    commit_empty(&f, &f.root.join("repo"), "second\x1b[31m");
    let second = git(&f, &["rev-parse", "--short", "web"]);
    let expected = |hint| {
        format!(
            "Branch: web\nTrunk: trunk\nParent: api\nChildren: (none)\nNeeds restack: {hint}\nCommits:\n  {second} second\\u{{1b}}[31m\n  {first} work on web\n"
        )
    };

    assert_eq!(bs(&f, &["info"]), expected("no"));
    git(&f, &["checkout", "api"]);
    git(
        &f,
        &["commit", "--allow-empty", "--amend", "-m", "new parent"],
    );
    assert_eq!(bs(&f, &["-q", "info", "-b", "web"]), expected("yes"));
    git(&f, &["branch", "-f", "web", "trunk"]);
    assert_failure(&f, &["info", "-b", "web"], "cutoff");
    assert_eq!(bs(&f, &["parent", "-b", "web"]), "api\n");
}

#[test]
fn shows_empty_range_despite_unrelated_missing_branch() {
    let f = setup();
    add_layer(&f, "gone", "trunk");
    git(&f, &["checkout", "-b", "empty", "trunk"]);
    bs(&f, &["track", "--parent", "trunk"]);
    git(&f, &["branch", "-D", "gone"]);

    assert!(bs(&f, &["info"]).ends_with("Needs restack: no\nCommits: (none)\n"));
}

#[test]
fn rejects_bad_usage_before_git() {
    let f = Fixture::new();
    for command in ["parent", "children", "info", "trunk"] {
        let invalid: &[&[&str]] = &[
            &["api"],
            &["--", "api"],
            &["--", "-b", "api"],
            &["--add"],
            &["-b"],
            &["--branch"],
            &["-b", ""],
            &["--branch", "-x"],
            &["--branch=api"],
            &["-b", "a", "-b", "a"],
            &["--branch", "a", "-b", "b"],
        ];
        let selectors: &[&[&str]] = &[&["-b", "api"], &["--branch", "api"]];
        for args in invalid
            .iter()
            .chain(selectors.iter().filter(|_| command == "trunk"))
        {
            let args = [&[command][..], args].concat();

            let out = f.run_butter_without_git(&f.root, &args);

            assert!(!out.status.success() && out.stdout.is_empty());
            assert!(
                String::from_utf8_lossy(&out.stderr).contains(&format!("Usage: bs {command}")),
                "{args:?}: {out:?}"
            );
        }
    }
}

#[test]
fn rejects_revision_expressions_even_when_saved_as_branch_names() {
    let f = setup();
    let repo = f.root.join("repo");
    let path = repo.join(".git/butter-stacks");
    let state = fs::read_to_string(&path).unwrap();
    let cutoff = git(&f, &["rev-parse", "trunk"]);
    fs::write(
        &path,
        format!("{state}refs/heads/HEAD~1\trefs/heads/trunk\t{cutoff}\n"),
    )
    .unwrap();

    assert_failure(&f, &["parent", "-b", "HEAD~1"], "invalid local branch");
    assert_failure(
        &f,
        &["children", "--branch", "HEAD~1"],
        "invalid local branch",
    );
}

#[test]
fn rejects_missing_or_corrupt_state_before_printing_any_name() {
    let f = Fixture::new();
    let repo = f.root.join("repo");
    fs::create_dir(&repo).unwrap();
    assert_failure(&f, &["trunk"], "working tree");
    fs::remove_dir(&repo).unwrap();
    f.create_checkout(&repo);
    assert_failure(&f, &["trunk"], "bs init");
    bs(&f, &["init", "trunk"]);
    let path = repo.join(".git/butter-stacks");
    let state = fs::read_to_string(&path).unwrap();

    fs::write(&path, "broken\n").unwrap();
    assert_failure(&f, &["parent"], "malformed");
    fs::write(&path, format!("{state}refs/heads/a\trefs/heads/a\tx\n")).unwrap();
    assert_failure(&f, &["trunk"], "malformed");
    fs::write(
        &path,
        format!(
            "{state}refs/heads/a\trefs/heads/trunk\tx\nrefs/heads/z\x1b\trefs/heads/trunk\tx\n"
        ),
    )
    .unwrap();
    assert_failure(&f, &["children"], "invalid local branch");
}
