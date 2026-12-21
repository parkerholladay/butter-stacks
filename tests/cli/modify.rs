use super::harness::{
    Fixture, NavigationSnapshot, bs, get_navigation_snapshot, git, oid, setup as setup_trunk,
};
#[cfg(unix)]
use super::harness::{Terminal, install_executable};
use std::fs;

#[path = "modify/replay.rs"]
mod replay;

fn reject(f: &Fixture, args: &[&str]) -> String {
    let out = f.run_butter(&f.root.join("repo"), args);
    assert_eq!(out.status.code(), Some(1), "{args:?}: {out:?}");
    String::from_utf8(out.stderr).unwrap()
}

fn write(f: &Fixture, path: &str, text: &str) {
    fs::write(f.root.join("repo").join(path), text).unwrap();
}

fn layer(f: &Fixture, branch: &str, file: &str) {
    git(f, &["switch", "-c", branch]);
    write(f, file, branch);
    git(f, &["add", file]);
    git(f, &["commit", "-m", branch]);
}

fn track_path(f: &Fixture, tip: &str, parents: &[&str]) {
    let mut args = vec!["track", tip];
    for parent in parents {
        args.extend(["--parent", *parent]);
    }
    bs(f, &args);
}

fn setup_untracked_web() -> Fixture {
    let f = setup_trunk();
    layer(&f, "web", "page");
    f
}

fn setup() -> Fixture {
    let f = setup_untracked_web();
    track_path(&f, "web", &["trunk"]);
    f
}

fn setup_ui(file: &str) -> Fixture {
    let f = setup_untracked_web();
    layer(&f, "ui", file);
    track_path(&f, "ui", &["web", "trunk"]);
    f
}

fn snapshot(f: &Fixture) -> NavigationSnapshot {
    get_navigation_snapshot(f, &f.root.join("repo"))
}

fn conflicting_stash() -> Fixture {
    let f = setup();
    let root = f.root.join("repo");
    let sub = root.join("sub");
    fs::create_dir(&sub).unwrap();
    write(&f, "page", "stashed");
    git(&f, &["stash"]);
    write(&f, "page", "recent");
    git(&f, &["commit", "-am", "newer"]);
    assert!(!f.run_git_output(&root, &["stash", "pop"]).status.success());
    f
}

#[test]
fn refuses_staging_across_unmerged_paths_outside_the_current_directory() {
    let f = conflicting_stash();
    let root = f.root.join("repo");
    let sub = root.join("sub");
    let conflict = git(&f, &["ls-files", "--unmerged"]);
    assert!(!conflict.is_empty());
    let contents = fs::read(root.join("page")).unwrap();
    let before = snapshot(&f);

    for args in [&["modify", "-un", "--dry-run"][..], &["modify", "-un"]] {
        let out = f.run_butter(&sub, args);

        assert_eq!(out.status.code(), Some(1), "{out:?}");
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("unmerged"),
            "{out:?}"
        );
        assert_eq!(snapshot(&f), before);
        assert_eq!(git(&f, &["ls-files", "--unmerged"]), conflict);
        assert_eq!(fs::read(root.join("page")).unwrap(), contents);
    }
}

#[cfg(unix)]
#[test]
fn modify_and_create_refuse_unmerged_paths_even_with_literal_pathspecs() {
    let f = conflicting_stash();
    let root = f.root.join("repo");
    write(&f, "other", "staged");
    git(&f, &["add", "other"]);
    write(&f, "other", "unstaged");
    let contents = fs::read(root.join("page")).unwrap();
    let before = snapshot(&f);

    for args in [
        &["modify", "-un"][..],
        &["modify", "-un", "--dry-run"],
        &["create", "child", "-um", "new"],
        &["create", "child", "-um", "new", "--dry-run"],
    ] {
        let out = f
            .terminal_command(None)
            .current_dir(root.join("sub"))
            .env("GIT_LITERAL_PATHSPECS", "1")
            .args(args)
            .output()
            .unwrap();

        assert_eq!(out.status.code(), Some(1), "{args:?}: {out:?}");
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("unmerged"),
            "{args:?}: {out:?}"
        );
        assert_eq!(snapshot(&f), before);
        assert_eq!(fs::read(root.join("page")).unwrap(), contents);
        assert_eq!(fs::read(root.join("other")).unwrap(), b"unstaged");
    }
}

#[test]
fn refuses_an_amend_that_would_empty_the_commit_before_replay() {
    let f = setup_ui("ui");
    git(&f, &["switch", "web"]);
    fs::remove_file(f.root.join("repo/page")).unwrap();
    let before = snapshot(&f);

    let preview = f.run_butter(&f.root.join("repo"), &["modify", "-un", "--dry-run"]);

    assert_eq!(preview.status.code(), Some(1), "{preview:?}");
    assert!(!String::from_utf8_lossy(&preview.stdout).contains("Would replay"));
    assert!(String::from_utf8_lossy(&preview.stderr).contains("empty"));
    assert_eq!(snapshot(&f), before);
    git(&f, &["add", "-u"]);
    let staged = snapshot(&f);
    for args in [&["modify", "-n", "--dry-run"][..], &["modify", "-n"]] {
        let error = reject(&f, args);

        assert!(
            error.contains("empty") && error.contains("git status"),
            "{error}"
        );
        assert_eq!(snapshot(&f), staged);
    }
}

#[cfg(unix)]
#[test]
fn refuses_to_report_success_after_a_hook_reverses_a_reword() {
    let f = setup_ui("ui");
    git(&f, &["switch", "web"]);
    let old = oid(&f, "web");
    let child = oid(&f, "ui");
    install_hook(&f, "post-commit", &format!("git update-ref HEAD {old}"));

    let error = reject(&f, &["modify", "-q", "-m", "replacement"]);

    assert!(
        error.contains("git reflog") && error.contains("no replay"),
        "{error}"
    );
    assert!(!error.contains("amended web"), "{error}");
    assert_eq!(oid(&f, "web"), old);
    assert_eq!(oid(&f, "ui"), child);
    assert_eq!(
        git(&f, &["show", "-s", "--format=%s", "web@{1}"]),
        "replacement"
    );
}

#[cfg(unix)]
#[test]
fn accepts_identical_amends_and_message_hooks_even_without_reflogs() {
    let f = setup();
    let tip = oid(&f, "web");
    let date = git(&f, &["show", "-s", "--format=%cI", "HEAD"]);

    let identical = f
        .terminal_env(env!("CARGO_BIN_EXE_bs"))
        .env("GIT_COMMITTER_DATE", date)
        .args(["modify", "-n"])
        .output()
        .unwrap();

    assert!(identical.status.success(), "{identical:?}");
    assert_eq!(oid(&f, "web"), tip);
    git(&f, &["config", "core.logAllRefUpdates", "false"]);
    fs::remove_dir_all(f.root.join("repo/.git/logs")).unwrap();
    install_hook(&f, "commit-msg", "echo adjusted > \"$1\"");
    bs(&f, &["modify", "-m", "requested"]);
    assert_eq!(git(&f, &["show", "-s", "--format=%s", "HEAD"]), "adjusted");
}

#[test]
fn amends_only_the_index_then_appends_tracked_changes_and_stages_all() {
    let f = setup();
    write(&f, "page", "staged");
    git(&f, &["add", "page"]);
    write(&f, "page", "later");
    write(&f, "new", "notes");

    let progress = bs(&f, &["modify", "-n"]);

    assert!(progress.contains("web"));
    assert_eq!(git(&f, &["show", "HEAD:page"]), "staged");
    assert_eq!(git(&f, &["log", "-1", "--format=%s"]), "web");
    assert_eq!(oid(&f, "HEAD^"), oid(&f, "trunk"));
    let amended = oid(&f, "HEAD");
    let before = snapshot(&f);
    let preview = bs(&f, &["modify", "-q", "-cu", "--dry-run"]);
    assert!(preview.contains("Would commit on web"), "{preview}");
    assert!(preview.contains("  page\n") && !preview.contains("  new\n"));
    assert_eq!(snapshot(&f), before);
    assert!(bs(&f, &["modify", "-q", "-cum", "second"]).is_empty());
    assert_eq!(oid(&f, "HEAD^"), amended);
    assert_eq!(git(&f, &["show", "HEAD:page"]), "later");
    assert_eq!(git(&f, &["status", "--porcelain"]), "?? new");
    bs(&f, &["modify", "-am", "revised"]);
    assert_eq!(git(&f, &["show", "HEAD:new"]), "notes");
    assert_eq!(git(&f, &["log", "-1", "--format=%s"]), "revised");
}

#[test]
fn requires_explicit_unattended_choice_before_writes_and_allows_message_only() {
    let f = setup();
    write(&f, "new", "notes");
    let before = snapshot(&f);

    for flag in ["-a", "-ca", "--edit"] {
        let error = reject(&f, &["modify", "--no-interactive", flag]);

        assert!(error.contains("-m"), "{error}");
        assert_eq!(snapshot(&f), before);
    }
    assert!(reject(&f, &["modify", "-cm", "empty"]).contains("staged"));
    bs(&f, &["modify", "--message", "new subject"]);
    assert_eq!(git(&f, &["log", "-1", "--format=%s"]), "new subject");
    assert_eq!(git(&f, &["status", "--porcelain"]), "?? new");
}

#[test]
fn protects_trunk_untracked_detached_locked_and_in_progress_checkouts() {
    let f = setup();
    write(&f, "new", "pending");
    for marker in ["MERGE_HEAD", "index.lock", "butter-stacks.lock"] {
        let path = f.root.join("repo/.git").join(marker);
        fs::write(&path, oid(&f, "trunk")).unwrap();
        let before = snapshot(&f);

        let error = reject(&f, &["modify", "-an"]);

        assert!(
            error.contains("operation") || error.contains("lock"),
            "{error}"
        );
        assert_eq!(snapshot(&f), before);
        fs::remove_file(path).unwrap();
    }
    for target in [&["trunk"][..], &["-c", "other"], &["--detach", "web"]] {
        git(&f, &[&["switch"], target].concat());
        let refs = git(&f, &["show-ref"]);

        let error = reject(&f, &["modify", "-acm", "no"]);

        assert!(
            error.contains("trunk") || error.contains("tracked"),
            "{error}"
        );
        assert_eq!(git(&f, &["show-ref"]), refs);
        assert_eq!(git(&f, &["status", "--porcelain"]), "?? new");
    }
}

#[test]
fn rejects_a_stale_layer_before_staging() {
    let f = setup_ui("ui");
    git(&f, &["reset", "--hard", "trunk"]);
    write(&f, "new", "pending");
    let before = snapshot(&f);

    reject(&f, &["modify", "-acm", "blocked"]);

    assert_eq!(snapshot(&f), before);
}

#[test]
fn leaves_occupied_descendants_in_their_worktree() {
    let f = setup_ui("ui");
    git(&f, &["switch", "web"]);
    git(&f, &["worktree", "add", "../linked", "ui"]);
    let child = oid(&f, "ui");

    let error = reject(&f, &["modify", "-q", "-m", "updated"]);

    assert!(error.contains("linked"), "{error}");
    assert_eq!(oid(&f, "ui"), child);
    assert_eq!(git(&f, &["branch", "--show-current"]), "web");
    assert_eq!(fs::read(f.root.join("linked/ui")).unwrap(), b"ui");
}

#[test]
fn protects_empty_and_inherited_layers_but_allows_a_first_commit() {
    let f = setup_untracked_web();
    git(&f, &["switch", "-c", "ui"]);
    track_path(&f, "ui", &["web", "trunk"]);
    write(&f, "new", "pending");
    let before = snapshot(&f);

    reject(&f, &["modify", "-an"]);

    assert_eq!(snapshot(&f), before);
    git(&f, &["switch", "web"]);
    git(&f, &["commit", "--allow-empty", "-m", "parent"]);
    git(&f, &["switch", "ui"]);
    git(&f, &["merge", "--ff-only", "web"]);
    reject(&f, &["modify", "-am", "not mine"]);
    bs(&f, &["modify", "-acm", "mine"]);
    assert_eq!(oid(&f, "ui^"), oid(&f, "web"));
}

#[test]
fn replays_only_descendants_across_forks_in_both_modes() {
    let f = setup_untracked_web();
    layer(&f, "mobile", "mobile");
    track_path(&f, "mobile", &["web", "trunk"]);
    git(&f, &["switch", "web"]);
    layer(&f, "ui", "ui");
    layer(&f, "a", "a");
    track_path(&f, "a", &["ui", "web"]);
    git(&f, &["switch", "ui"]);
    layer(&f, "b", "b");
    track_path(&f, "b", &["ui"]);
    git(&f, &["switch", "ui"]);
    git(&f, &["branch", "unrelated", "a"]);
    git(&f, &["config", "rebase.updateRefs", "true"]);
    let untouched = oid(&f, "web");
    let original = git(&f, &["rev-parse", "mobile", "unrelated", "web"]);
    for flags in ["-um", "-cum"] {
        write(&f, "ui", flags);
        let old = oid(&f, "ui");

        bs(&f, &["modify", flags, "updated"]);

        assert_eq!(git(&f, &["branch", "--show-current"]), "ui");
        assert_eq!(
            oid(&f, "ui^"),
            if flags == "-um" {
                untouched.clone()
            } else {
                old
            }
        );
        assert_eq!(
            git(&f, &["rev-parse", "mobile", "unrelated", "web"]),
            original
        );
        for child in ["a", "b"] {
            assert_eq!(oid(&f, &format!("{child}^")), oid(&f, "ui"));
            assert_eq!(git(&f, &["show", &format!("{child}:ui")]), flags);
        }
    }
}

#[test]
fn uses_inherited_child_cutoff_after_amend() {
    let f = setup_untracked_web();
    git(&f, &["branch", "ui"]);
    track_path(&f, "ui", &["web", "trunk"]);
    git(&f, &["commit", "--allow-empty", "-m", "parent"]);
    git(&f, &["switch", "ui"]);
    git(&f, &["merge", "--ff-only", "web"]);
    git(&f, &["commit", "--allow-empty", "-m", "child"]);
    git(&f, &["switch", "web"]);
    write(&f, "new", "pending");
    let before = snapshot(&f);
    let range = format!("{}..{}", oid(&f, "web"), oid(&f, "ui"));

    let preview = bs(&f, &["modify", "-a", "--dry-run"]);

    let stage = preview.find("Would stage").unwrap();
    let boundary = preview
        .find("Would record inherited boundary for ui")
        .unwrap();
    let amend = preview.find("Would amend web").unwrap();
    let replay = preview
        .find(&format!("Would replay ui {range} onto web"))
        .unwrap();
    assert!(
        stage < boundary && boundary < amend && amend < replay,
        "{preview}"
    );
    assert_eq!(snapshot(&f), before);
    bs(&f, &["modify", "-m", "replacement"]);
    assert_eq!(oid(&f, "ui^"), oid(&f, "web"));
    assert_eq!(git(&f, &["log", "-1", "--format=%s", "ui"]), "child");
}

#[test]
fn predicts_then_preserves_partial_commit_without_switching() {
    let f = setup_ui("ui");
    git(&f, &["switch", "web"]);
    let child = oid(&f, "ui");
    write(&f, "page", "selected");
    git(&f, &["add", "page"]);
    write(&f, "page", "local");
    let before = snapshot(&f);

    let preview = reject(&f, &["modify", "--dry-run"]);

    assert!(preview.contains("stash"), "{preview}");
    assert_eq!(snapshot(&f), before);
    let error = reject(&f, &["modify", "-q", "-n"]);
    for part in ["web", "stash", "bs restack"] {
        assert!(error.contains(part), "{error}");
    }
    assert_eq!(git(&f, &["show", "web:page"]), "selected");
    assert_eq!(git(&f, &["branch", "--show-current"]), "web");
    assert_eq!(oid(&f, "ui"), child);
    assert_eq!(fs::read(f.root.join("repo/page")).unwrap(), b"local");
}

#[test]
fn resumes_or_aborts_only_descendants_keeping_completed_work() {
    for action in ["continue", "abort"] {
        let f = setup_untracked_web();
        layer(&f, "sibling", "other");
        track_path(&f, "sibling", &["web", "trunk"]);
        git(&f, &["switch", "web"]);
        layer(&f, "parent", "parent");
        layer(&f, "a", "a");
        layer(&f, "b", "page");
        layer(&f, "c", "c");
        track_path(&f, "c", &["b", "a", "parent", "web"]);
        git(&f, &["switch", "web"]);
        git(&f, &["commit", "--allow-empty", "-m", "advance ancestor"]);
        git(&f, &["switch", "parent"]);
        let untouched = git(&f, &["rev-parse", "web", "sibling", "parent^"]);
        let old = oid(&f, "b");
        write(&f, "page", "parent");

        let error = reject(&f, &["modify", "-q", "-un"]);

        for part in ["amended parent", "bs continue", "bs abort"] {
            assert!(error.contains(part), "{error}");
        }
        let updated = oid(&f, "parent");
        let completed = oid(&f, "a");
        assert_eq!(oid(&f, "a^"), updated);
        if action == "continue" {
            write(&f, "page", "resolved");
            git(&f, &["add", "page"]);
        }
        bs(&f, &[action]);
        assert_eq!(git(&f, &["branch", "--show-current"]), "parent");
        assert_eq!(
            git(&f, &["rev-parse", "web", "sibling", "parent^"]),
            untouched
        );
        assert_eq!(oid(&f, "parent"), updated);
        assert_eq!(oid(&f, "a"), completed);
        if action == "continue" {
            assert_eq!(oid(&f, "c^^"), completed);
            assert_eq!(git(&f, &["show", "c:page"]), "resolved");
        } else {
            assert_eq!(oid(&f, "b"), old);
        }
    }
}

#[cfg(unix)]
fn install_hook(f: &Fixture, name: &str, script: &str) {
    let path = f.root.join("repo/.git/hooks").join(name);
    install_executable(&path, &format!("#!/bin/sh\n{script}\n"), 0o700);
}

#[cfg(unix)]
#[test]
fn no_verify_keeps_pre_rebase_protection_for_descendants() {
    let f = setup_ui("ui");
    git(&f, &["switch", "web"]);
    let ui = oid(&f, "ui");
    install_hook(&f, "pre-rebase", "touch .git/rejected; exit 1");

    reject(&f, &["modify", "--no-verify", "-m", "updated"]);

    assert!(f.root.join("repo/.git/rejected").exists());
    assert_eq!(git(&f, &["log", "-1", "--format=%s", "web"]), "updated");
    assert_eq!(oid(&f, "ui"), ui);
}

#[cfg(unix)]
#[test]
fn skips_hooks_editor_and_unsafe_filters_in_ordered_preview() {
    let f = setup_ui("ui");
    git(&f, &["switch", "web"]);
    git(&f, &["update-ref", "refs/remotes/origin/web", "web"]);
    git(&f, &["config", "core.editor", "touch editor; false"]);
    install_hook(&f, "pre-commit", "touch hook; exit 1");
    write(&f, "new", "pending");
    let before = snapshot(&f);

    let text = bs(&f, &["modify", "-a", "--dry-run"]);

    assert_eq!(snapshot(&f), before);
    assert!(text.find("Would stage").unwrap() < text.find("Would amend").unwrap());
    assert!(text.find("Would amend").unwrap() < text.find("ui").unwrap());
    assert!(text.contains("new") && text.contains("hooks"), "{text}");
    git(&f, &["config", "filter.custom.clean", "touch filter; cat"]);
    write(&f, ".gitattributes", "new filter=custom");
    let before = snapshot(&f);
    reject(&f, &["modify", "-ca", "--dry-run"]);
    assert_eq!(snapshot(&f), before);
}

#[cfg(unix)]
#[test]
fn stops_if_staging_changes_the_checkout() {
    let f = setup();
    let original = git(&f, &["show-ref"]);
    install_hook(
        &f,
        "post-index-change",
        "git symbolic-ref HEAD refs/heads/trunk",
    );
    write(&f, "page", "local");

    let error = reject(&f, &["modify", "-q", "-un"]);

    assert!(error.contains("checkout"), "{error}");
    assert_eq!(git(&f, &["show-ref"]), original);
    assert_eq!(git(&f, &["show", ":page"]), "local");
}

#[cfg(unix)]
#[test]
fn preserves_hook_changes_and_stops_before_replay_on_unexpected_checkout() {
    let f = setup_ui("ui");
    git(&f, &["switch", "web"]);
    let old = oid(&f, "web");
    let child = oid(&f, "ui");
    install_hook(&f, "pre-commit", "echo changed >page; exit 1");
    write(&f, "page", "selected");

    let error = reject(&f, &["modify", "-q", "-un"]);

    assert!(error.contains("git status"), "{error}");
    assert_eq!(oid(&f, "web"), old);
    assert_eq!(git(&f, &["show", ":page"]), "selected");
    assert_eq!(fs::read(f.root.join("repo/page")).unwrap(), b"changed\n");
    install_hook(&f, "pre-commit", "exit 0");
    install_hook(&f, "post-commit", "git symbolic-ref HEAD refs/heads/trunk");
    let error = reject(&f, &["modify", "-q", "-un"]);
    assert!(error.contains("git status"), "{error}");
    assert_ne!(oid(&f, "web"), old);
    assert_eq!(oid(&f, "ui"), child);
    assert_eq!(git(&f, &["branch", "--show-current"]), "trunk");
}

#[cfg(unix)]
#[test]
fn uses_git_editor_interactively_and_colors_only_terminal_output() {
    let f = setup();
    git(
        &f,
        &["config", "core.editor", "sh -c 'echo edited > \"$1\"' -"],
    );

    let output = f.terminal_env("python3").args([
        "-c",
        "import os, subprocess, sys; m,s = os.openpty(); sys.exit(subprocess.run(sys.argv[1:], stdin=s, stderr=s, timeout=10).returncode)",
        env!("CARGO_BIN_EXE_bs"), "modify",
    ]).output().unwrap();

    assert!(output.status.success(), "{output:?}");
    assert_eq!(git(&f, &["log", "-1", "--format=%s"]), "edited");
    let (styled, plain) =
        f.assert_color_parity(Terminal::Stdout(100), &["modify", "--dry-run"], true);
    assert!(styled.contains("\x1b[1mWould amend\x1b[0m"));
    assert!(!plain.contains('\x1b'));
    let err = f.terminal_error(&["modify", "-c", "-m", "empty"]);
    assert!(err.contains("\x1b[33mbs:"), "{err}");
}
