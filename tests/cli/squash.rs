use super::harness::{
    Fixture, add_layer, bs, get_navigation_snapshot, git, oid, reject, reject_without_changes,
    setup,
};
use std::fs;

fn setup_web() -> Fixture {
    let f = setup();
    add_layer(&f, "web", "trunk");
    git(&f, &["commit", "--allow-empty", "-m", "second"]);
    f
}

#[test]
fn refuses_merges_hidden_by_loose_or_packed_replacements_without_writes() {
    let f = setup();
    add_layer(&f, "web", "trunk");
    git(&f, &["switch", "-c", "side"]);
    git(&f, &["commit", "--allow-empty", "-m", "side work"]);
    git(&f, &["switch", "web"]);
    git(&f, &["merge", "--no-ff", "-m", "merge side", "side"]);
    git(&f, &["replace", "--graft", "HEAD", "HEAD^"]);

    for packed in [false, true] {
        if packed {
            git(&f, &["pack-refs", "--all"]);
        }
        for flag in ["--dry-run", "-n"] {
            let error = reject_without_changes(&f, &["squash", flag]);

            assert!(error.contains("git replace -l"), "{error}");
        }
    }
}

#[test]
fn refuses_nonempty_or_uninspectable_grafts_without_writes() {
    let f = setup_web();
    let grafts = f.root.join("repo/.git/info/grafts");
    fs::write(&grafts, format!("{}\n", oid(&f, "HEAD"))).unwrap();

    for flag in ["--dry-run", "-n"] {
        assert!(reject_without_changes(&f, &["squash", flag]).contains("grafts"));
    }
    fs::remove_file(&grafts).unwrap();
    fs::create_dir(&grafts).unwrap();
    assert!(reject_without_changes(&f, &["squash", "-n"]).contains("cannot inspect"));
}

#[test]
fn keeps_verbatim_message_and_author_with_an_alias_at_the_oldest_commit() {
    let f = setup();
    add_layer(&f, "web", "trunk");
    let message = "subject   \n\n#1234 correct redirect\n\n\n  body \t\n\n";
    git(
        &f,
        &[
            "commit",
            "--amend",
            "--allow-empty",
            "--cleanup=verbatim",
            "-m",
            message,
        ],
    );
    git(&f, &["branch", "alias"]);
    let oldest = oid(&f, "alias");
    git(&f, &["config", "user.name", "Another author"]);
    git(&f, &["config", "commit.cleanup", "strip"]);
    git(&f, &["commit", "--allow-empty", "-m", "second"]);
    let raw_message = || {
        f.run_git(&f.root.join("repo"), &["log", "-1", "--format=format:%B"])
            .stdout
    };

    bs(&f, &["squash", "-n"]);

    assert_eq!(raw_message(), message.as_bytes());
    assert_eq!(oid(&f, "alias"), oldest);
    assert_eq!(oid(&f, "web^"), oid(&f, "trunk"));
    assert_eq!(git(&f, &["log", "-1", "--format=%an"]), "Butter Tests");
}

#[test]
fn rejects_untracked_descendant_collisions_before_squashing() {
    let f = setup_web();
    add_layer(&f, "ui", "web");
    let path = f.root.join("repo/page");
    fs::write(&path, "tracked").unwrap();
    git(&f, &["add", "page"]);
    git(&f, &["commit", "-m", "add page"]);
    git(&f, &["switch", "web"]);
    fs::write(&path, "local").unwrap();

    for flag in ["--dry-run", "-n"] {
        let error = reject_without_changes(&f, &["squash", flag]);

        assert!(error.contains("collision"), "{error}");
        assert_eq!(fs::read(&path).unwrap(), b"local");
    }
}

#[test]
fn rejects_shorthand_descendants_before_squashing() {
    let f = setup_web();
    git(&f, &["update-ref", "refs/heads/@", "web"]);
    bs(&f, &["track", "@", "--parent", "web"]);

    for flag in ["--dry-run", "-n"] {
        let error = reject_without_changes(&f, &["squash", flag]);

        assert!(error.contains("shorthand"), "{error}");
    }
}

#[cfg(unix)]
#[test]
fn pre_commit_reattachment_cannot_redirect_the_amend_to_an_existing_ref() {
    for target in ["ui", "alias"] {
        let f = setup();
        add_layer(&f, "web", "trunk");
        git(&f, &["branch", target]);
        if target == "ui" {
            bs(&f, &["track", "ui", "--parent", "web"]);
        }
        git(&f, &["commit", "--allow-empty", "-m", "second"]);
        let before = git(&f, &["show-ref"]);
        install_hook(
            &f,
            "pre-commit",
            &format!("git symbolic-ref HEAD refs/heads/{target}"),
        );

        let error = reject(&f, &["squash", "-m", "combined"]);

        assert_eq!(git(&f, &["show-ref"]), before);
        assert_eq!(git(&f, &["branch", "--show-current"]), target);
        assert!(error.contains("checkout changed during squash"), "{error}");
        assert!(!error.contains("another worktree"), "{error}");
        assert!(
            error.contains("git status") && error.contains("git switch"),
            "{error}"
        );
    }
}

#[test]
fn squashes_current_layer_onto_parent_with_oldest_message() {
    let f = setup();
    add_layer(&f, "api", "trunk");
    add_layer(&f, "web", "api");
    let author = git(&f, &["log", "-1", "--format=%an <%ae> %at"]);
    git(&f, &["config", "user.name", "Another author"]);
    std::fs::write(f.root.join("repo/web"), "second change").unwrap();
    git(&f, &["add", "web"]);
    git(&f, &["commit", "-m", "second change"]);
    let base = git(&f, &["rev-parse", "api"]);
    let tree = git(&f, &["rev-parse", "web^{tree}"]);

    bs(&f, &["squash", "-n"]);

    assert_eq!(git(&f, &["branch", "--show-current"]), "web");
    assert_eq!(git(&f, &["rev-parse", "web^"]), base);
    assert_eq!(git(&f, &["rev-parse", "web^{tree}"]), tree);
    assert_eq!(git(&f, &["log", "-1", "--format=%s"]), "work on web");
    assert_eq!(git(&f, &["log", "-1", "--format=%an <%ae> %at"]), author);
}

#[test]
fn previews_and_replays_only_descendants_using_inherited_boundaries() {
    let f = setup();
    add_layer(&f, "api", "trunk");
    add_layer(&f, "mobile", "api");
    add_layer(&f, "web", "api");
    git(&f, &["branch", "ui"]);
    bs(&f, &["track", "ui", "--parent", "web"]);
    git(&f, &["commit", "--allow-empty", "-m", "second"]);
    git(&f, &["switch", "ui"]);
    git(&f, &["merge", "--ff-only", "web"]);
    git(&f, &["commit", "--allow-empty", "-m", "child"]);
    git(&f, &["switch", "web"]);
    git(&f, &["update-ref", "refs/remotes/origin/web", "web"]);
    let untouched = ["rev-parse", "api", "mobile", "origin/web", "trunk"];
    let refs = git(&f, &untouched);
    let snapshot = || get_navigation_snapshot(&f, &f.root.join("repo"));
    let before = snapshot();

    let preview = bs(&f, &["squash", "--dry-run"]);

    assert_eq!(snapshot(), before);
    let boundary = preview
        .find("Would record inherited boundary for ui")
        .unwrap();
    let squash = preview.find("Would squash web").unwrap();
    let replay = preview.find("Would replay ui").unwrap();
    assert!(boundary < squash && squash < replay, "{preview}");

    bs(&f, &["squash", "--message", "combined"]);

    assert_eq!(git(&f, &untouched), refs);
    assert_eq!(oid(&f, "ui^"), oid(&f, "web"));
    assert_eq!(oid(&f, "web^"), oid(&f, "api"));
    assert_eq!(git(&f, &["branch", "--show-current"]), "web");
    assert_eq!(
        git(&f, &["log", "-2", "--format=%s", "ui"]),
        "child\ncombined"
    );
}

#[test]
fn refuses_invalid_choices_and_insufficient_or_unsafe_ranges_without_writes() {
    let f = setup();
    add_layer(&f, "web", "trunk");
    let repo = f.root.join("repo");
    f.run_git(&f.root, &["clone", "repo", "remote"]);
    git(&f, &["remote", "add", "origin", "../remote"]);
    for flags in [&["squash"][..], &["squash", "--edit"]] {
        assert!(reject_without_changes(&f, flags).contains("non-interactive"));
    }
    assert!(reject_without_changes(&f, &["squash", "-n"]).contains("at least two"));
    let preview = ["squash", "--dry-run"];
    assert!(super::dry_run::check(&f, &repo, &preview, false).contains("at least two"));
    git(
        &f,
        &[
            "-c",
            "maintenance.auto=false",
            "commit",
            "--allow-empty",
            "-m",
            "second",
        ],
    );
    super::dry_run::check(&f, &repo, &preview, true);
    for args in [
        &["squash", "-n", "--edit"][..],
        &["squash", "-m"],
        &["squash", "--no-edit", "--no-edit"],
        &["squash", "--dry-run", "--dry-run"],
        &["squash", "-nm"],
    ] {
        reject_without_changes(&f, args);
    }
    fs::write(f.root.join("repo/file"), "dirty").unwrap();
    git(&f, &["add", "file"]);
    assert!(reject_without_changes(&f, &["squash", "-n"]).contains("tracked changes"));
    git(&f, &["restore", "--staged", "file"]);
    add_layer(&f, "child", "web");
    git(&f, &["switch", "web"]);
    git(&f, &["worktree", "add", "../other", "child"]);
    for flag in ["-n", "--dry-run"] {
        assert!(reject_without_changes(&f, &["squash", flag]).contains("another worktree"));
    }
    git(&f, &["worktree", "remove", "../other"]);
    git(&f, &["branch", "-f", "child", "trunk"]);
    assert!(reject_without_changes(&f, &["squash", "-n"]).contains("stale"));
}

#[cfg(unix)]
fn install_hook(f: &Fixture, name: &str, script: &str) {
    super::harness::install_executable(
        &f.root.join("repo/.git/hooks").join(name),
        &format!("#!/bin/sh\n{script}\n"),
        0o700,
    );
}

#[cfg(unix)]
#[test]
fn edits_the_oldest_message_interactively_and_restores_on_cancellation() {
    let f = setup_web();
    git(&f, &["branch", "alias", "web^"]);
    let alias = oid(&f, "alias");
    let original = oid(&f, "web");
    let run_editor = |editor: &str| {
        git(&f, &["config", "core.editor", editor]);
        f.terminal_env("python3").args([
            "-c",
            "import os, subprocess, sys; m,s = os.openpty(); sys.exit(subprocess.run(sys.argv[1:], stdin=s, stderr=s, timeout=10).returncode)",
            env!("CARGO_BIN_EXE_bs"), "squash",
        ]).output().unwrap()
    };

    let cancelled = run_editor("false");

    assert!(!cancelled.status.success());
    assert_eq!(oid(&f, "alias"), alias);
    assert_eq!(git(&f, &["branch", "--show-current"]), "web");
    assert_eq!(oid(&f, "web"), original);
    assert_eq!(git(&f, &["status", "--porcelain"]), "");

    let edited = run_editor("sh -c 'grep -q \"^work on web\" \"$1\" && echo edited > \"$1\"' -");

    assert!(edited.status.success(), "{edited:?}");
    assert_eq!(oid(&f, "alias"), alias);
    assert_eq!(git(&f, &["log", "-1", "--format=%s"]), "edited");
}

#[cfg(unix)]
#[test]
fn skips_hooks_in_preview_and_restores_without_discarding_cancelled_hook_edits() {
    let f = setup_web();
    let original = oid(&f, "web");
    install_hook(&f, "pre-commit", "echo hook > file; git add file; exit 1");

    bs(&f, &["squash", "--dry-run"]);
    assert!(!f.root.join("repo/file").exists());
    let error = reject(&f, &["squash", "--no-edit"]);

    assert!(
        error.contains("git status") && error.contains(&original),
        "{error}"
    );
    assert_eq!(oid(&f, "web"), original);
    assert_eq!(git(&f, &["branch", "--show-current"]), "web");
    assert_eq!(git(&f, &["show", ":file"]), "hook");
}

#[cfg(unix)]
#[test]
fn refuses_publication_when_hooks_change_the_commit_refs_checkout_index_or_tracking() {
    for (name, script) in [
        ("pre-commit", "echo extra > file; git add file"),
        ("post-commit", "git update-ref refs/heads/child trunk"),
        ("post-commit", "git update-ref refs/heads/web trunk"),
        ("post-commit", "git symbolic-ref HEAD refs/heads/trunk"),
        ("post-commit", "echo extra > file; git add file"),
        ("post-commit", "echo invalid > .git/butter-stacks"),
    ] {
        let f = setup_web();
        add_layer(&f, "child", "web");
        git(&f, &["switch", "web"]);
        let original = oid(&f, "web");
        install_hook(&f, name, script);

        let error = reject(&f, &["squash", "-m", "squashed"]);

        assert!(
            error.contains("git reflog") && error.contains(&original),
            "{error}"
        );
        if script.contains("refs/heads/web") {
            assert_eq!(oid(&f, "web"), oid(&f, "trunk"));
        } else {
            assert_eq!(oid(&f, "web"), original);
        }
        if script.contains("git add") {
            assert_eq!(git(&f, &["show", ":file"]), "extra");
        }
    }
}

#[test]
fn continues_or_aborts_only_the_conflicting_descendant() {
    for action in ["continue", "abort"] {
        let f = setup();
        add_layer(&f, "web", "trunk");
        add_layer(&f, "child", "web");
        for branch in ["child", "web"] {
            git(&f, &["switch", branch]);
            fs::write(f.root.join("repo/file"), branch).unwrap();
            git(&f, &["add", "file"]);
            git(&f, &["commit", "-m", branch]);
        }
        let child = oid(&f, "child");

        let error = reject(&f, &["squash", "-n"]);

        assert!(
            error.contains("bs continue") && error.contains("bs abort"),
            "{error}"
        );
        let squashed = oid(&f, "web");
        assert_eq!(oid(&f, "web^"), oid(&f, "trunk"));
        if action == "continue" {
            fs::write(f.root.join("repo/file"), "resolved").unwrap();
            git(&f, &["add", "file"]);
        }
        bs(&f, &[action]);
        assert_eq!(git(&f, &["branch", "--show-current"]), "web");
        assert_eq!(oid(&f, "web"), squashed);
        if action == "continue" {
            assert_eq!(git(&f, &["show", "child:file"]), "resolved");
        } else {
            assert_eq!(oid(&f, "child"), child);
        }
    }
}
