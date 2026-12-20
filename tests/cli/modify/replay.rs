use super::*;

#[cfg(unix)]
#[test]
fn protects_ignored_files_in_intermediate_commits_with_literal_pathspecs() {
    let f = setup_ui("temp");
    git(&f, &["rm", "temp"]);
    git(&f, &["commit", "-m", "remove temp"]);
    git(&f, &["switch", "web"]);
    write(&f, ".git/info/exclude", "temp\n");
    write(&f, "temp", "local user data");
    let file = f.root.join("repo/temp");
    let child = oid(&f, "ui");
    let before = snapshot(&f);
    let modify = || {
        let mut command = f.terminal_command(None);
        command
            .env("GIT_LITERAL_PATHSPECS", "1")
            .args(["modify", "-m", "new subject"]);
        command
    };

    let preview = modify().arg("--dry-run").output().unwrap();

    assert_eq!(snapshot(&f), before);
    assert_eq!(fs::read(&file).unwrap(), b"local user data");

    let execution = modify().output().unwrap();

    for output in [preview, execution] {
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("local file collision at temp"),
            "{output:?}"
        );
    }
    assert_eq!(fs::read(file).unwrap(), b"local user data");
    assert_eq!(oid(&f, "ui"), child);
}

fn reject_before_staging(f: &Fixture, problem: &str) {
    write(f, "page", "pending");
    let before = snapshot(f);
    for args in [&["modify", "-un", "--dry-run"][..], &["modify", "-un"]] {
        let error = reject(f, args);

        assert!(error.contains(problem), "{error}");
        assert_eq!(snapshot(f), before);
    }
}

#[test]
fn rejects_partial_inheritance_before_replaying_reverted_parent_work() {
    let f = setup_untracked_web();
    git(&f, &["branch", "ui"]);
    track_path(&f, "ui", &["web", "trunk"]);
    write(&f, "temp", "temporary");
    git(&f, &["add", "temp"]);
    git(&f, &["commit", "-m", "temporary"]);
    git(&f, &["switch", "ui"]);
    git(&f, &["merge", "--ff-only", "web"]);
    git(&f, &["commit", "--allow-empty", "-m", "child"]);
    git(&f, &["switch", "web"]);
    git(&f, &["revert", "--no-edit", "HEAD"]);

    reject_before_staging(&f, "cutoff for ui");
}

#[test]
fn rejects_current_branch_checked_out_in_another_worktree() {
    let f = setup();
    git(&f, &["worktree", "add", "-f", "../also", "web"]);

    reject_before_staging(&f, "worktree");

    assert!(git(&f, &["-C", "../also", "status", "--porcelain"]).is_empty());
}

fn fork(first_file: &str) -> Fixture {
    let f = setup_untracked_web();
    layer(&f, "a", first_file);
    track_path(&f, "a", &["web", "trunk"]);
    git(&f, &["switch", "web"]);
    layer(&f, "b", "b");
    track_path(&f, "b", &["web"]);
    git(&f, &["switch", "web"]);
    write(&f, "page", "parent");
    f
}

#[cfg(unix)]
fn move_sibling_on_checkout(f: &Fixture) {
    install_hook(
        f,
        "post-checkout",
        r#"if test "$(git branch --show-current)" = a; then git branch -f b trunk; fi"#,
    );
}

#[cfg(unix)]
#[test]
fn refuses_to_rewrite_a_pending_sibling_moved_by_checkout() {
    let f = fork("a");
    move_sibling_on_checkout(&f);

    let error = reject(&f, &["modify", "-un"]);

    assert!(
        error.contains("branch changed") && error.contains("bs restack"),
        "{error}"
    );
    assert_eq!(oid(&f, "b"), oid(&f, "trunk"));
    assert_eq!(oid(&f, "a^"), oid(&f, "web"));
}

#[cfg(unix)]
#[test]
fn reports_a_completed_branch_moved_by_a_later_checkout() {
    let f = fork("a");
    install_hook(
        &f,
        "post-checkout",
        r#"if test "$(git branch --show-current)" = b; then git branch -f a trunk; fi"#,
    );

    let error = reject(&f, &["modify", "-un"]);

    assert!(
        error.contains("branch changed") && error.contains("bs ls"),
        "{error}"
    );
    assert_eq!(oid(&f, "a"), oid(&f, "trunk"));
}

#[cfg(unix)]
#[test]
fn refuses_to_use_a_modified_parent_moved_by_checkout() {
    let f = fork("a");
    let original = oid(&f, "a");
    install_hook(
        &f,
        "post-checkout",
        r#"if test "$(git branch --show-current)" = a; then git branch -f web trunk; fi"#,
    );

    let error = reject(&f, &["modify", "-un"]);

    assert!(error.contains("branch changed"), "{error}");
    assert_eq!(oid(&f, "web"), oid(&f, "trunk"));
    assert_eq!(oid(&f, "a"), original);
}

#[cfg(unix)]
#[test]
fn does_not_record_a_moved_sibling_as_the_planned_tip_on_conflict() {
    let f = fork("page");
    move_sibling_on_checkout(&f);

    let error = reject(&f, &["modify", "-un"]);

    assert!(
        error.contains("branch changed") && error.contains("git status"),
        "{error}"
    );
    assert_eq!(oid(&f, "b"), oid(&f, "trunk"));
    assert!(!f.root.join("repo/.git/rebase-merge/butter").exists());
}

#[cfg(unix)]
#[test]
fn refuses_to_rewrite_a_sibling_moved_during_continue() {
    let f = fork("page");
    assert!(reject(&f, &["modify", "-un"]).contains("bs continue"));
    write(&f, "page", "resolved");
    git(&f, &["add", "page"]);
    install_hook(&f, "post-rewrite", "git branch -f b trunk");

    let error = reject(&f, &["continue"]);

    assert!(error.contains("branch changed"), "{error}");
    assert_eq!(oid(&f, "b"), oid(&f, "trunk"));
}

fn recover_after_ancestor_advances(action: &str) {
    let f = fork("page");
    let original = oid(&f, "a");
    assert!(reject(&f, &["modify", "-un"]).contains("bs continue"));
    let modified = oid(&f, "web");
    git(&f, &["worktree", "add", "../other", "trunk"]);
    git(
        &f,
        &[
            "-C",
            "../other",
            "commit",
            "--allow-empty",
            "-m",
            "unrelated",
        ],
    );
    let ancestor = oid(&f, "trunk");
    if action == "continue" {
        write(&f, "page", "resolved");
        git(&f, &["add", "page"]);
    }

    bs(&f, &[action]);

    assert_eq!(git(&f, &["branch", "--show-current"]), "web");
    assert_eq!(oid(&f, "web"), modified);
    assert_eq!(oid(&f, "trunk"), ancestor);
    if action == "continue" {
        assert_eq!(oid(&f, "a^"), modified);
        assert_eq!(oid(&f, "b^"), modified);
    } else {
        assert_eq!(oid(&f, "a"), original);
    }
}

#[test]
fn abort_after_unselected_ancestor_advances() {
    recover_after_ancestor_advances("abort");
}

#[test]
fn continue_after_unselected_ancestor_advances() {
    recover_after_ancestor_advances("continue");
}

#[test]
fn recovery_still_refuses_moved_selected_tips() {
    let f = fork("page");
    assert!(reject(&f, &["modify", "-un"]).contains("bs continue"));
    git(&f, &["branch", "-f", "b", "trunk"]);

    for action in ["continue", "abort"] {
        let error = reject(&f, &[action]);

        assert!(error.contains("no matching"), "{error}");
        assert_eq!(oid(&f, "b"), oid(&f, "trunk"));
    }
}

#[cfg(unix)]
#[test]
fn rejects_repeated_reword_reversals_with_identical_timestamps() {
    let f = setup_ui("ui");
    git(&f, &["switch", "web"]);
    let old = oid(&f, "web");
    let child = oid(&f, "ui");
    install_hook(
        &f,
        "post-commit",
        &format!("git update-ref -m hook-restore refs/heads/web {old} HEAD"),
    );

    for _ in 0..2 {
        let output = f
            .terminal_env(env!("CARGO_BIN_EXE_bs"))
            .env("GIT_AUTHOR_DATE", "2025-01-01T12:00:00+0000")
            .env("GIT_COMMITTER_DATE", "2025-01-01T12:00:00+0000")
            .args(["modify", "-m", "replacement"])
            .output()
            .unwrap();

        assert_eq!(output.status.code(), Some(1), "{output:?}");
        let error = String::from_utf8(output.stderr).unwrap();
        assert!(
            error.contains("git reflog") && error.contains("no replay"),
            "{error}"
        );
        assert!(!String::from_utf8_lossy(&output.stdout).contains("amended web"));
        assert_eq!(oid(&f, "web"), old);
        assert_eq!(oid(&f, "ui"), child);
    }
    assert_eq!(oid(&f, "web@{1}"), oid(&f, "web@{3}"));
}

#[cfg(unix)]
fn reject_reset_after_replay(conflict: bool) {
    let f = setup_untracked_web();
    layer(&f, "ui", if conflict { "page" } else { "ui" });
    layer(&f, "widget", "widget");
    track_path(&f, "widget", &["ui", "web", "trunk"]);
    git(&f, &["switch", "web"]);
    let grandchild = oid(&f, "widget");
    let state = f.root.join("repo/.git/butter-stacks");
    let before = fs::read(&state).unwrap();
    install_hook(
        &f,
        "post-rewrite",
        r#"if test "$1" = rebase && test "$(git branch --show-current)" = ui; then git reset --hard refs/heads/web --; fi"#,
    );
    write(&f, "page", "parent");
    let args = if conflict {
        assert!(reject(&f, &["modify", "-un"]).contains("bs continue"));
        write(&f, "page", "resolved");
        git(&f, &["add", "page"]);
        &["continue"][..]
    } else {
        &["modify", "-un"]
    };

    let output = f.run_butter(&f.root.join("repo"), args);

    assert_eq!(oid(&f, "ui"), oid(&f, "web"));
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let error = String::from_utf8(output.stderr).unwrap();
    assert!(
        error.contains("ui") && error.contains("git reflog"),
        "{error}"
    );
    assert!(!String::from_utf8_lossy(&output.stdout).contains("restacked ui"));
    assert_eq!(oid(&f, "widget"), grandchild);
    assert_eq!(fs::read(state).unwrap(), before);
}

#[cfg(unix)]
#[test]
fn rejects_post_rewrite_reset_before_saving_child_boundary() {
    reject_reset_after_replay(false);
}

#[cfg(unix)]
#[test]
fn rejects_post_rewrite_reset_on_continue() {
    reject_reset_after_replay(true);
}

#[cfg(unix)]
fn reject_redirected_restore(action: &str) {
    let f = setup_ui(if action == "modify" { "ui" } else { "page" });
    git(&f, &["switch", "web"]);
    write(&f, "page", "parent");
    install_hook(
        &f,
        "post-checkout",
        r#"if test "$(git branch --show-current)" = web; then git switch --quiet trunk; fi"#,
    );
    let args = if action == "modify" {
        &["modify", "-un"][..]
    } else {
        assert!(reject(&f, &["modify", "-un"]).contains("bs continue"));
        if action == "continue" {
            write(&f, "page", "resolved");
            git(&f, &["add", "page"]);
        }
        &[action]
    };

    let output = f.run_butter(&f.root.join("repo"), args);

    assert_eq!(git(&f, &["branch", "--show-current"]), "trunk");
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let error = String::from_utf8(output.stderr).unwrap();
    assert!(
        error.contains("trunk") && error.contains("web") && error.contains("git status"),
        "{error}"
    );
    assert!(!String::from_utf8_lossy(&output.stdout).contains("switched to web"));
    assert_eq!(git(&f, &["show", "web:page"]), "parent");
}

#[cfg(unix)]
#[test]
fn detects_redirected_restore_after_modify() {
    reject_redirected_restore("modify");
}

#[cfg(unix)]
#[test]
fn detects_redirected_restore_after_continue() {
    reject_redirected_restore("continue");
}

#[cfg(unix)]
#[test]
fn detects_redirected_restore_after_abort() {
    reject_redirected_restore("abort");
}

#[test]
fn replays_empty_and_nonempty_layers_without_reflogs() {
    let f = setup_untracked_web();
    git(&f, &["switch", "-c", "empty"]);
    layer(&f, "ui", "ui");
    track_path(&f, "ui", &["empty", "web", "trunk"]);
    git(&f, &["switch", "web"]);
    git(&f, &["config", "core.logAllRefUpdates", "false"]);
    fs::remove_dir_all(f.root.join("repo/.git/logs")).unwrap();

    bs(&f, &["modify", "-m", "replacement"]);

    assert_eq!(oid(&f, "empty"), oid(&f, "web"));
    assert_eq!(oid(&f, "ui^"), oid(&f, "web"));
    assert_eq!(git(&f, &["show", "ui:ui"]), "ui");
}
