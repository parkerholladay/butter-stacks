use super::{
    Fixture, fs, get_navigation_snapshot,
    harness::{add_layer, bs, git, reject_without_changes, setup},
};

fn configure_editor(f: &Fixture, script: &str) {
    fs::write(f.root.join("editor script"), script).unwrap();
    git(f, &["config", "core.editor", "sh '../editor script' edit"]);
}

fn stack() -> Fixture {
    let f = setup();
    add_layer(&f, "other", "trunk");
    add_layer(&f, "api", "trunk");
    add_layer(&f, "web", "api");
    add_layer(&f, "ui", "web");
    git(&f, &["switch", "web"]);
    configure_editor(
        &f,
        r#"test "$1" = edit && test "$(head -2 "$2")" = "web
api" && grep -q '^# trunk' "$2" || exit 1
printf 'api\nweb\n' > "$2""#,
    );
    f
}

#[test]
fn swaps_layers_and_keeps_side_parents_and_ranges() {
    let f = stack();
    let repo = f.root.join("repo");
    git(&f, &["config", "rebase.updateRefs", "true"]);
    git(&f, &["config", "rebase.autoSquash", "true"]);
    git(&f, &["branch", "backup", "api"]);
    let before = get_navigation_snapshot(&f, &repo);
    let other = git(&f, &["rev-parse", "other", "backup"]);
    let [trunk, api, web, ui] =
        ["trunk", "api", "web", "ui"].map(|name| git(&f, &["rev-parse", name]));

    let preview = bs(&f, &["reorder", "--dry-run"]);
    assert_eq!(before, get_navigation_snapshot(&f, &repo));
    bs(&f, &["reorder"]);

    assert_eq!(
        preview,
        format!(
            "Dry run: checkout and conflict outcomes are not guaranteed.\n\
         Would reparent web from api to trunk\n\
         Would reparent api from trunk to web\n\
         Would replay web {api}..{web} onto trunk; would update cutoff to the new parent tip\n\
         Would replay api {trunk}..{api} onto web; would update cutoff to the new parent tip\n\
         Would replay ui {web}..{ui} onto web; would update cutoff to the new parent tip\n\
         Would finish on api\n"
        )
    );
    let metadata = fs::read_to_string(repo.join(".git/butter-stacks")).unwrap();
    assert_eq!(git(&f, &["branch", "--show-current"]), "api");
    assert_eq!(git(&f, &["rev-parse", "other", "backup"]), other);
    for (parent, child) in [("trunk", "web"), ("web", "api"), ("web", "ui")] {
        let cutoff = git(&f, &["rev-parse", parent]);
        assert!(metadata.contains(&format!(
            "refs/heads/{child}\trefs/heads/{parent}\t{cutoff}\n"
        )));
        assert_eq!(
            git(&f, &["log", "--format=%s", &format!("{parent}..{child}")]),
            format!("work on {child}")
        );
        assert_eq!(git(&f, &["rev-parse", &format!("{child}^")]), cutoff);
    }
}

#[test]
fn cancels_or_rejects_without_saving() {
    let f = stack();
    let before = get_navigation_snapshot(&f, &f.root.join("repo"));
    for script in ["exit 0", ": > \"$2\""] {
        configure_editor(&f, script);
        bs(&f, &["reorder"]);
        assert_eq!(before, get_navigation_snapshot(&f, &f.root.join("repo")));
    }
    for script in [
        "exit 1",
        "echo api > \"$2\"",
        "printf 'api\\napi\\n' > \"$2\"",
    ] {
        configure_editor(&f, script);
        reject_without_changes(&f, &["reorder", "--dry-run"]);
        reject_without_changes(&f, &["reorder"]);
    }
}

#[test]
fn checks_the_whole_stack_before_persisting_or_previewing() {
    let f = stack();
    let repo = f.root.join("repo");
    f.run_git(&f.root, &["clone", "repo", "remote"]);
    git(&f, &["remote", "add", "origin", "../remote"]);
    let preview = ["reorder", "--dry-run"];
    super::dry_run::check(&f, &repo, &preview, true);

    git(&f, &["worktree", "add", "../linked", "ui"]);

    assert!(super::dry_run::check(&f, &repo, &preview, false).contains("another worktree"));
    assert!(reject_without_changes(&f, &["reorder"]).contains("another worktree"));
}

#[test]
fn refuses_a_layer_paused_in_a_detached_linked_worktree() {
    let f = stack();
    let repo = f.root.join("repo");
    let linked = f.root.join("linked");
    git(&f, &["worktree", "add", "../linked", "ui"]);
    let pause = f.run_git_output(&linked, &["rebase", "--exec", "false", "web"]);
    assert!(!pause.status.success());
    assert!(
        f.run_git(&linked, &["branch", "--show-current"])
            .stdout
            .is_empty()
    );
    assert_eq!(
        fs::read_to_string(repo.join(".git/worktrees/linked/rebase-merge/head-name"))
            .unwrap()
            .trim(),
        "refs/heads/ui"
    );

    for args in [&["reorder", "--dry-run"][..], &["reorder"]] {
        let error = super::dry_run::check(&f, &repo, args, false);

        assert!(error.contains("rebase in progress"), "{error}");
    }
}

#[test]
fn refuses_a_bisected_layer_but_preserves_unrelated_bisects() {
    let f = stack();
    let repo = f.root.join("repo");
    let linked = f.root.join("linked");
    git(&f, &["worktree", "add", "../linked", "ui"]);
    f.run_git(&linked, &["bisect", "start", "ui", "trunk"]);
    assert!(
        f.run_git(&linked, &["branch", "--show-current"])
            .stdout
            .is_empty()
    );

    for args in [&["reorder", "--dry-run"][..], &["reorder"]] {
        let error = super::dry_run::check(&f, &repo, args, false);

        assert!(error.contains("bisect in progress"), "{error}");
    }

    f.run_git(&linked, &["bisect", "reset"]);
    f.run_git(&linked, &["switch", "other"]);
    f.run_git(&linked, &["commit", "--allow-empty", "-m", "other change"]);
    f.run_git(&linked, &["bisect", "start", "other", "trunk"]);
    let head = f.run_git(&linked, &["rev-parse", "HEAD", "other"]).stdout;

    super::dry_run::check(&f, &repo, &["reorder", "--dry-run"], true);
    bs(&f, &["reorder"]);

    assert_eq!(
        head,
        f.run_git(&linked, &["rev-parse", "HEAD", "other"]).stdout
    );
    f.run_git(&linked, &["bisect", "reset"]);
    assert_eq!(
        f.run_git(&linked, &["branch", "--show-current"]).stdout,
        b"other\n"
    );
}

#[test]
fn rejects_checkout_collisions_and_dirty_work_before_saving_links() {
    let f = stack();
    let repo = f.root.join("repo");
    git(&f, &["switch", "ui"]);
    fs::write(repo.join("notes"), "ui").unwrap();
    git(&f, &["add", "notes"]);
    git(&f, &["commit", "-m", "notes"]);
    git(&f, &["switch", "web"]);
    fs::write(repo.join("notes"), "mine").unwrap();

    for args in [&["reorder"][..], &["reorder", "--dry-run"]] {
        assert!(reject_without_changes(&f, args).contains("local file collision"));
    }
    git(&f, &["add", "notes"]);

    assert!(reject_without_changes(&f, &["reorder"]).contains("tracked changes"));
    assert_eq!(fs::read_to_string(repo.join("notes")).unwrap(), "mine");
}

#[test]
fn detects_a_changed_side_ref_after_editing() {
    let f = stack();
    let repo = f.root.join("repo");
    let before = fs::read(repo.join(".git/butter-stacks")).unwrap();
    configure_editor(
        &f,
        "git branch -f ui trunk && printf 'api\\nweb\\n' > \"$2\"",
    );

    let output = f.run_butter(&repo, &["reorder"]);

    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("branch changed"));
    assert_eq!(before, fs::read(repo.join(".git/butter-stacks")).unwrap());
    assert_eq!(git(&f, &["branch", "--show-current"]), "web");
}

#[test]
fn bounds_inherited_work_and_rejects_partial_inheritance() {
    let f = stack();
    git(&f, &["branch", "-f", "api", "web"]);
    git(&f, &["switch", "api"]);
    git(&f, &["commit", "--allow-empty", "-m", "more api"]);
    git(&f, &["switch", "web"]);
    assert!(reject_without_changes(&f, &["reorder"]).contains("shared parent work"));
    git(&f, &["branch", "-f", "api", "web"]);
    git(&f, &["commit", "--allow-empty", "-m", "new web"]);
    let inherited = git(&f, &["rev-parse", "api"]);

    let preview = bs(&f, &["reorder", "--dry-run"]);
    bs(&f, &["reorder"]);

    assert!(preview.contains(&format!(
        "Would record inherited cutoff for web at {inherited}\n"
    )));
    assert_eq!(git(&f, &["log", "--format=%s", "trunk..web"]), "new web");
    assert_eq!(
        git(&f, &["log", "--format=%s", "web..api"]),
        "work on web\nwork on api"
    );
}

fn pause_on_side_branch() -> Fixture {
    let f = setup();
    let repo = f.root.join("repo");
    git(&f, &["switch", "-c", "api"]);
    fs::write(repo.join("shared"), "api").unwrap();
    git(&f, &["add", "shared"]);
    git(&f, &["commit", "-m", "api"]);
    bs(&f, &["track", "--parent", "trunk"]);
    add_layer(&f, "web", "api");
    git(&f, &["switch", "-c", "ui"]);
    fs::write(repo.join("shared"), "ui").unwrap();
    git(&f, &["commit", "-am", "ui"]);
    bs(&f, &["track", "--parent", "web"]);
    git(&f, &["switch", "web"]);
    configure_editor(&f, "printf 'api\\nweb\\n' > \"$2\"");
    let output = f.run_butter(&repo, &["reorder"]);
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(
        !output.status.success() && error.contains("Stopped restacking ui onto web"),
        "{error}"
    );
    f
}

#[test]
fn continue_checks_changed_refs_then_finishes_on_edited_tip() {
    let f = pause_on_side_branch();
    let api = git(&f, &["rev-parse", "api"]);
    git(&f, &["add", "shared"]);
    git(&f, &["branch", "-f", "api", "trunk"]);
    let error = super::dry_run::check(&f, &f.root.join("repo"), &["continue"], false);
    assert!(error.contains("no matching Butter rebase"), "{error}");
    git(&f, &["branch", "-f", "api", &api]);

    bs(&f, &["continue"]);

    assert_eq!(git(&f, &["branch", "--show-current"]), "api");
    assert_eq!(git(&f, &["show", "ui:shared"]), "ui");
    assert_eq!(git(&f, &["show", "api:shared"]), "api");
    assert_eq!(git(&f, &["log", "--format=%s", "web..ui"]), "ui");
}

#[test]
fn abort_restores_original_branch_and_rerun_uses_saved_order() {
    let f = pause_on_side_branch();
    git(&f, &["worktree", "add", "../linked", "trunk"]);
    let finished = git(&f, &["rev-parse", "api", "web"]);

    let message = bs(&f, &["abort"]);

    assert!(
        message.contains("Retry this scope:\n  `git switch 'web'`\n  `bs restack`"),
        "{message}"
    );
    assert_eq!(git(&f, &["branch", "--show-current"]), "web");
    git(&f, &["switch", "web"]);
    let output = f.run_butter(&f.root.join("repo"), &["restack"]);
    assert!(
        !output.status.success()
            && String::from_utf8_lossy(&output.stderr).contains("Stopped restacking ui onto web")
    );
    git(&f, &["add", "shared"]);
    bs(&f, &["continue"]);
    assert_eq!(finished, git(&f, &["rev-parse", "api", "web"]));
    assert_eq!(
        git(&f, &["log", "--format=%s", "trunk..ui"]),
        "ui\nwork on web"
    );
}
