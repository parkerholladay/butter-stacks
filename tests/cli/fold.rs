use super::{
    Fixture,
    dry_run::check,
    fs,
    harness::{add_layer, bs, git, reject_without_changes, setup},
};

fn make_stack() -> Fixture {
    let f = setup();
    add_layer(&f, "api", "trunk");
    add_layer(&f, "web", "api");
    f
}

fn assert_fold_refused(f: &Fixture, reason: &str) {
    for args in [
        &["fold", "--dry-run"][..],
        &["fold", "--keep", "--dry-run"],
        &["fold"],
        &["fold", "--keep"],
    ] {
        let error = check(f, &f.root.join("repo"), args, false);

        assert!(error.contains(reason), "{args:?}: {error}");
    }
}

#[test]
fn refuses_replacement_history_that_hides_a_divergent_parent() {
    let f = make_stack();
    git(&f, &["switch", "api"]);
    git(&f, &["commit", "--allow-empty", "-m", "parent only"]);
    git(&f, &["switch", "web"]);

    git(&f, &["replace", "--graft", "web", "api"]);

    assert_fold_refused(&f, "Git replacement refs");
}

fn make_empty_parent_stack() -> Fixture {
    let f = setup();
    git(&f, &["switch", "-c", "api"]);
    bs(&f, &["track", "--parent", "trunk"]);
    add_layer(&f, "web", "api");
    git(&f, &["branch", "-f", "trunk", "web"]);
    git(&f, &["commit", "--allow-empty", "-m", "web only"]);
    f
}

#[test]
fn refuses_partial_overlap_between_the_folded_range_and_grandparent() {
    let f = make_empty_parent_stack();

    git(&f, &["switch", "trunk"]);
    git(&f, &["commit", "--allow-empty", "-m", "trunk only"]);
    git(&f, &["switch", "web"]);

    assert_fold_refused(&f, "shared parent work");
}

#[test]
fn saves_a_fully_inherited_grandparent_as_the_folded_boundary() {
    let f = make_empty_parent_stack();
    let trunk = git(&f, &["rev-parse", "trunk"]);

    let preview = bs(&f, &["fold", "--dry-run"]);
    bs(&f, &["fold"]);

    assert!(
        preview.contains(&format!("above trunk at {trunk}")),
        "{preview}"
    );
    let metadata = fs::read_to_string(f.root.join("repo/.git/butter-stacks")).unwrap();
    assert!(metadata.contains(&format!("refs/heads/api\trefs/heads/trunk\t{trunk}\n")));
}

#[test]
fn folds_current_layer_into_parent_without_rewriting_commits() {
    let f = make_stack();
    let tip = git(&f, &["rev-parse", "web"]);

    bs(&f, &["fold"]);

    assert_eq!(git(&f, &["branch", "--show-current"]), "api");
    assert_eq!(git(&f, &["rev-parse", "api"]), tip);
    assert!(git(&f, &["branch", "--list", "web"]).is_empty());
}

#[test]
fn restacks_both_arms_only_and_preserves_the_effective_parent_base() {
    for (args, survivor, removed) in [
        (&["fold"][..], "api", "web"),
        (&["fold", "--keep"], "web", "api"),
    ] {
        let f = setup();
        add_layer(&f, "base", "trunk");
        add_layer(&f, "api", "base");
        git(&f, &["branch", "-f", "base", "api"]);
        git(&f, &["commit", "--allow-empty", "-m", "new api"]);
        add_layer(&f, "mobile", "api");
        add_layer(&f, "web", "api");
        add_layer(&f, "ui", "web");
        add_layer(&f, "other", "base");
        git(&f, &["switch", "web"]);
        git(&f, &["commit", "--allow-empty", "-m", "new web"]);
        let tip = git(&f, &["rev-parse", "web"]);
        let base = git(&f, &["rev-parse", "base"]);
        let unchanged = ["rev-parse", "trunk", "base", "other"];
        let before = git(&f, &unchanged);

        bs(&f, args);

        assert_eq!(git(&f, &unchanged), before);
        assert_eq!(git(&f, &["branch", "--show-current"]), survivor);
        assert_eq!(git(&f, &["rev-parse", "HEAD"]), tip);
        assert!(git(&f, &["branch", "--list", removed]).is_empty());
        let metadata = fs::read_to_string(f.root.join("repo/.git/butter-stacks")).unwrap();
        assert!(metadata.contains(&format!("refs/heads/{survivor}\trefs/heads/base\t{base}\n")));
        for child in ["mobile", "ui"] {
            assert_eq!(git(&f, &["rev-parse", &format!("{child}^")]), tip);
            assert!(metadata.contains(&format!(
                "refs/heads/{child}\trefs/heads/{survivor}\t{tip}\n"
            )));
        }
    }
}

#[test]
fn previews_both_names_and_rejects_partial_sibling_overlap_without_writes() {
    let f = make_stack();
    let repo = f.root.join("repo");
    add_layer(&f, "mobile", "api");
    git(&f, &["switch", "web"]);
    f.run_git(&f.root, &["clone", "repo", "remote"]);
    git(&f, &["remote", "add", "origin", "../remote"]);

    for (args, deletion) in [
        (&["fold", "--dry-run"][..], "Would delete web"),
        (&["fold", "--dry-run", "-k"], "Would delete api"),
    ] {
        check(&f, &repo, args, true);
        let preview = bs(&f, args);

        assert!(preview.contains(deletion), "{preview}");
        assert!(preview.contains("Would replay mobile"), "{preview}");
    }
    git(&f, &["branch", "-f", "mobile", "web"]);
    git(&f, &["commit", "--allow-empty", "-m", "web only"]);
    git(&f, &["switch", "mobile"]);
    git(&f, &["commit", "--allow-empty", "-m", "mobile only"]);
    git(&f, &["switch", "web"]);

    for args in [&["fold", "-k", "--dry-run"][..], &["fold"]] {
        assert!(check(&f, &repo, args, false).contains("shared parent work"));
    }
}

#[test]
fn records_an_already_inherited_folded_tip_without_replaying_it() {
    let f = make_stack();
    add_layer(&f, "mobile", "api");
    git(&f, &["reset", "--hard", "web"]);
    git(&f, &["commit", "--allow-empty", "-m", "mobile only"]);
    git(&f, &["switch", "web"]);
    let mobile = git(&f, &["rev-parse", "mobile"]);
    let web = git(&f, &["rev-parse", "web"]);

    let preview = bs(&f, &["fold", "-k", "--dry-run"]);
    bs(&f, &["fold", "-k"]);

    assert!(preview.contains("Would record inherited boundary for mobile"));
    assert!(!preview.contains("Would replay mobile"));
    assert_eq!(git(&f, &["rev-parse", "mobile"]), mobile);
    let metadata = fs::read_to_string(f.root.join("repo/.git/butter-stacks")).unwrap();
    assert!(metadata.contains(&format!("refs/heads/mobile\trefs/heads/web\t{web}\n")));
}

#[test]
fn rejects_invalid_flags_trunk_untracked_and_divergence() {
    let f = make_stack();
    for flags in [
        ["-k", "--keep"],
        ["--dry-run", "--dry-run"],
        ["api", "-k"],
        ["-kk", "--dry-run"],
    ] {
        assert!(reject_without_changes(&f, &["fold", flags[0], flags[1]]).contains("bs fold"));
    }
    git(&f, &["switch", "-c", "outside"]);
    reject_without_changes(&f, &["fold"]);
    for name in ["trunk", "api"] {
        git(&f, &["switch", name]);
        assert!(reject_without_changes(&f, &["fold"]).contains("trunk"));
    }
    git(&f, &["commit", "--allow-empty", "-m", "parent only"]);
    git(&f, &["switch", "web"]);

    assert!(reject_without_changes(&f, &["fold", "--keep"]).contains("bs restack"));
}

#[test]
fn rejects_occupied_dirty_locked_missing_and_stale_branches_before_advancing() {
    let f = make_stack();
    let repo = f.root.join("repo");
    add_layer(&f, "ui", "web");
    git(&f, &["switch", "web"]);
    git(&f, &["worktree", "add", "../other", "api"]);
    let refuse = |message: &str| {
        for args in [&["fold", "--dry-run"][..], &["fold", "-k"]] {
            let error = check(&f, &repo, args, false);
            assert!(error.contains(message), "{error}");
        }
    };

    refuse("worktree");
    f.run_git(&f.root.join("other"), &["switch", "ui"]);
    refuse("worktree");
    git(&f, &["worktree", "remove", "../other"]);
    fs::create_dir(repo.join(".git/butter-stacks.lock")).unwrap();
    refuse("lock");
    fs::remove_dir(repo.join(".git/butter-stacks.lock")).unwrap();
    fs::write(repo.join("notes"), "mine").unwrap();
    git(&f, &["add", "notes"]);
    refuse("tracked changes");
    git(&f, &["reset", "--", "notes"]);
    git(&f, &["branch", "-f", "ui", "trunk"]);
    refuse("stale cutoff");
    git(&f, &["branch", "-D", "ui"]);
    refuse("missing");
}

#[cfg(unix)]
#[test]
fn keeps_the_saved_relationships_and_both_names_when_git_refuses_deletion() {
    let f = make_stack();
    let repo = f.root.join("repo");
    let before = git(&f, &["show-ref"]);
    super::harness::install_executable(
        &repo.join(".git/hooks/reference-transaction"),
        "#!/bin/sh\nif test \"$1\" = prepared; then exit 1; fi\n",
        0o755,
    );

    let result = f.run_butter(&repo, &["fold", "--keep"]);

    assert!(!result.status.success());
    let error = String::from_utf8_lossy(&result.stderr);
    assert!(error.contains("Do not fold again"), "{error}");
    assert_eq!(git(&f, &["show-ref"]), before);
    let metadata = fs::read_to_string(repo.join(".git/butter-stacks")).unwrap();
    assert!(metadata.contains("refs/heads/web\trefs/heads/trunk\t"));
    assert!(!metadata.contains("refs/heads/api"));
}

#[cfg(unix)]
#[test]
fn preserves_both_names_and_reports_original_tips_if_checkout_hook_moves_web() {
    let f = make_stack();
    let repo = f.root.join("repo");
    let api = git(&f, &["rev-parse", "api"]);
    let web = git(&f, &["rev-parse", "web"]);
    super::harness::install_executable(
        &repo.join(".git/hooks/post-checkout"),
        "#!/bin/sh\ngit branch -f web trunk\n",
        0o755,
    );

    let result = f.run_butter(&repo, &["fold"]);

    let error = String::from_utf8_lossy(&result.stderr);
    assert!(!result.status.success());
    assert!(error.contains(&api) && error.contains(&web), "{error}");
    assert_eq!(git(&f, &["rev-parse", "api"]), web);
    assert_eq!(
        git(&f, &["rev-parse", "web"]),
        git(&f, &["rev-parse", "trunk"])
    );
}

#[test]
fn recovers_sibling_conflicts_without_undoing_the_fold() {
    for command in ["continue", "abort"] {
        let f = make_stack();
        let repo = f.root.join("repo");
        add_layer(&f, "mobile", "api");
        for branch in ["mobile", "web"] {
            git(&f, &["switch", branch]);
            fs::write(repo.join("shared"), branch).unwrap();
            git(&f, &["add", "shared"]);
            git(&f, &["commit", "-m", branch]);
        }
        let tip = git(&f, &["rev-parse", "web"]);
        let mobile = git(&f, &["rev-parse", "mobile"]);

        let result = f.run_butter(&repo, &["fold"]);
        assert!(!result.status.success());
        assert!(
            String::from_utf8_lossy(&result.stderr).contains("Stopped restacking mobile onto api")
        );
        if command == "continue" {
            git(&f, &["add", "shared"]);
        }
        bs(&f, &[command]);

        assert_eq!(git(&f, &["branch", "--show-current"]), "api");
        assert_eq!(git(&f, &["rev-parse", "api"]), tip);
        assert!(git(&f, &["branch", "--list", "web"]).is_empty());
        assert_eq!(
            git(&f, &["rev-parse", "mobile"]) == mobile,
            command == "abort"
        );
    }
}
