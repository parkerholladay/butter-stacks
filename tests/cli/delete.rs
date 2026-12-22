use super::{
    dry_run::{check, check_preview},
    harness::{Fixture, add_chain, add_layer, bs, git, reject},
};
use std::fs;

fn setup() -> Fixture {
    let f = super::harness::setup();
    git(&f, &["config", "maintenance.auto", "false"]);
    f
}

#[test]
fn deletes_current_and_replays_only_its_forked_descendants() {
    let f = setup();
    add_chain(&f, &["base", "api", "web", "ui"]);
    add_layer(&f, "mobile", "api");
    add_layer(&f, "other", "base");
    git(&f, &["switch", "api"]);
    git(&f, &["config", "branch.api.description", "keep"]);
    let other = git(&f, &["rev-parse", "other"]);
    let repo = f.root.join("repo");
    git(&f, &["update-ref", "refs/remotes/origin/api", "api"]);
    let original = git(&f, &["rev-parse", "api"]);
    f.run_git(&f.root, &["clone", "--bare", "repo", "remote"]);
    git(&f, &["remote", "add", "origin", "../remote"]);

    let preview = check_preview(&f, &repo, &["delete", "-f", "--dry-run"]);
    let output = bs(&f, &["delete", "-f"]);

    let mut rest = preview.as_str();
    for action in [
        "Would switch to base",
        "Would untrack api",
        "Would reparent mobile to base",
        "Would reparent web to base",
        "Would delete api",
        "Would replay mobile",
        "Would replay web",
        "Would replay ui",
        "Would finish on base",
    ] {
        rest = rest
            .split_once(action)
            .unwrap_or_else(|| panic!("{preview}"))
            .1;
    }
    assert!(output.contains(&original));
    assert_eq!(git(&f, &["rev-parse", "origin/api"]), original);
    assert_eq!(git(&f, &["branch", "--show-current"]), "base");
    assert!(git(&f, &["branch", "--list", "api"]).is_empty());
    assert_eq!(git(&f, &["config", "branch.api.description"]), "keep");
    assert_eq!(git(&f, &["rev-parse", "other"]), other);
    for (name, parent) in [("mobile", "base"), ("web", "base"), ("ui", "web")] {
        assert_eq!(
            git(&f, &["rev-parse", &format!("{name}^")]),
            git(&f, &["rev-parse", parent])
        );
    }
}

#[test]
fn checks_every_upstack_tip_against_survivors_before_deleting_the_fork() {
    let f = setup();
    add_chain(&f, &["api", "web"]);
    add_layer(&f, "mobile", "api");
    git(&f, &["branch", "-f", "trunk", "web"]);
    git(&f, &["switch", "-c", "empty"]);
    bs(&f, &["track", "--parent", "mobile"]);
    let repo = f.root.join("repo");
    let args = ["delete", "--upstack", "api"];

    for args in [&args[..], &["delete", "api", "--upstack", "--dry-run"]] {
        let error = check(&f, &repo, args, false);

        assert!(error.contains("  - mobile\n"), "{error}");
        for proven in ["api", "web", "empty"] {
            assert!(!error.contains(&format!("  - {proven}\n")), "{error}");
        }
        assert!(error.contains("bs delete --upstack --force --dry-run"));
    }

    let preview = check_preview(
        &f,
        &repo,
        &["delete", "--force", "--upstack", "api", "--dry-run"],
    );
    bs(&f, &["delete", "--force", "api", "--upstack"]);

    assert_eq!(preview.matches("Would delete").count(), 4);
    assert!(!preview.contains("Would replay"));
    assert_eq!(git(&f, &["branch", "--format=%(refname:short)"]), "trunk");
    assert_eq!(git(&f, &["branch", "--show-current"]), "trunk");
}

#[test]
fn accepts_empty_and_locally_merged_tips_without_zeroing_the_return_reflog() {
    let f = setup();
    add_chain(&f, &["base", "api"]);
    git(&f, &["branch", "-f", "base", "api"]);
    git(&f, &["switch", "-c", "empty"]);
    bs(&f, &["track", "--parent", "base"]);
    git(&f, &["switch", "-c", "outside", "trunk"]);
    let log = f.root.join("repo/.git/logs/HEAD");
    let before = fs::read_to_string(&log).unwrap();
    let head = git(&f, &["rev-parse", "HEAD"]);

    bs(&f, &["delete", "api"]);
    bs(&f, &["delete", "--", "empty"]);

    assert_eq!(git(&f, &["branch", "--show-current"]), "outside");
    let after = fs::read_to_string(log).unwrap();
    for entry in after.strip_prefix(&before).unwrap().lines() {
        assert!(entry.starts_with(&format!("{head} {head} ")), "{entry}");
    }
    assert!(git(&f, &["branch", "--list", "api", "empty"]).is_empty());
}

#[test]
fn refuses_to_count_a_deleted_parent_as_proof_for_its_child() {
    let f = setup();
    add_chain(&f, &["api", "web"]);
    git(&f, &["branch", "-f", "api", "web"]);

    let error = check(
        &f,
        &f.root.join("repo"),
        &["delete", "api", "--upstack"],
        false,
    );

    assert!(error.contains("  - api\n  - web\n"), "{error}");
}

fn assert_refused(f: &Fixture, reason: &str) {
    for args in [
        &["delete", "--force", "api", "--dry-run"][..],
        &["delete", "--force", "api"],
    ] {
        let error = check(f, &f.root.join("repo"), args, false);

        assert!(error.contains(reason), "{error}");
    }
}

#[test]
fn force_does_not_bypass_safety_or_allow_invalid_targets() {
    let f = setup();
    add_chain(&f, &["api", "web"]);
    git(&f, &["switch", "-c", "outside"]);
    let repo = f.root.join("repo");
    for branch in ["trunk", "outside", "api~", "unknown"] {
        let error = check(&f, &repo, &["delete", "-f", branch], false);

        assert!(error.contains("tracked non-trunk"), "{error}");
    }
    fs::write(repo.join(".git/MERGE_HEAD"), "active").unwrap();
    assert_refused(&f, "operation is in progress");
    fs::remove_file(repo.join(".git/MERGE_HEAD")).unwrap();
    fs::write(repo.join("notes"), "mine").unwrap();
    git(&f, &["add", "notes"]);
    assert_refused(&f, "tracked changes");
    git(&f, &["reset", "--", "notes"]);
    git(&f, &["replace", "--graft", "web", "trunk"]);
    assert_refused(&f, "Git replacement refs");
    git(&f, &["replace", "-d", "web"]);
    git(&f, &["branch", "-f", "web", "trunk"]);
    assert_refused(
        &f,
        "stale tracked stacks metadata: cutoff for `refs/heads/web`",
    );
    git(&f, &["branch", "-D", "web"]);
    assert_refused(&f, "missing");
    git(&f, &["symbolic-ref", "refs/heads/web", "refs/heads/api"]);
    assert_refused(&f, "symbolic ref");
}

#[test]
fn checks_affected_worktrees_and_checkout_destination_only() {
    let f = setup();
    add_chain(&f, &["api", "web"]);
    git(&f, &["switch", "api"]);
    git(&f, &["worktree", "add", "../linked", "web"]);
    assert_refused(&f, "web is checked out");
    let linked = f.root.join("linked");
    let paused = f.run_git_output(&linked, &["rebase", "--exec", "false", "api"]);
    assert!(!paused.status.success());
    assert_refused(&f, "rebase in progress");
    f.run_git(&linked, &["rebase", "--abort"]);
    f.run_git(&linked, &["switch", "trunk"]);
    assert_refused(&f, "trunk is checked out");
    f.run_git(&linked, &["switch", "-c", "outside"]);

    bs(&f, &["delete", "--force"]);

    assert_eq!(git(&f, &["branch", "--show-current"]), "trunk");
}

#[test]
fn rejects_partial_inheritance_and_uses_the_full_original_parent_boundary() {
    let f = setup();
    add_chain(&f, &["api", "web"]);
    git(&f, &["branch", "-f", "api", "web"]);
    git(&f, &["switch", "api"]);
    git(&f, &["commit", "--allow-empty", "-m", "more api"]);
    assert_refused(&f, "shared parent work");
    git(&f, &["switch", "web"]);
    git(&f, &["branch", "-f", "api", "web"]);
    git(&f, &["commit", "--allow-empty", "-m", "new web"]);
    let base = git(&f, &["rev-parse", "api"]);

    let preview = check_preview(
        &f,
        &f.root.join("repo"),
        &["delete", "api", "-f", "--dry-run"],
    );
    bs(&f, &["delete", "api", "-f"]);

    assert!(preview.contains(&format!("Would replay web {base}..")));
    assert_eq!(git(&f, &["log", "--format=%s", "trunk..web"]), "new web");
    assert_eq!(git(&f, &["branch", "--show-current"]), "web");
}

#[test]
fn only_surviving_replay_ranges_must_be_linear() {
    let f = setup();
    add_chain(&f, &["api", "web"]);
    add_layer(&f, "other", "trunk");
    git(&f, &["switch", "web"]);
    git(
        &f,
        &[
            "-c",
            "maintenance.auto=false",
            "merge",
            "--no-edit",
            "other",
        ],
    );
    assert_refused(&f, "non-linear history on web");

    bs(&f, &["delete", "--upstack", "api", "-f"]);

    assert_eq!(git(&f, &["branch", "--show-current"]), "trunk");
    assert_eq!(git(&f, &["branch", "--list", "other"]).trim(), "other");
}

fn assert_cutoff(f: &Fixture, child: &str, parent: &str, cutoff: &str) {
    let metadata = fs::read_to_string(f.root.join("repo/.git/butter-stacks")).unwrap();
    assert!(
        metadata.contains(&format!(
            "refs/heads/{child}\trefs/heads/{parent}\t{cutoff}\n"
        )),
        "{metadata}"
    );
}

#[test]
fn preserves_a_child_tip_when_trunk_inherits_cancelling_edits_in_its_range() {
    let f = setup();
    let repo = f.root.join("repo");
    add_layer(&f, "api", "trunk");
    git(&f, &["switch", "-c", "web"]);
    bs(&f, &["track", "--parent", "api"]);
    fs::write(repo.join("file"), "first").unwrap();
    git(&f, &["add", "file"]);
    git(&f, &["commit", "-m", "first"]);
    git(&f, &["rm", "file"]);
    git(&f, &["commit", "-m", "second"]);
    git(&f, &["branch", "-f", "trunk", "web"]);
    git(&f, &["commit", "--allow-empty", "-m", "third"]);
    let tip = git(&f, &["rev-parse", "web"]);
    let trunk = git(&f, &["rev-parse", "trunk"]);

    let preview = check_preview(&f, &repo, &["delete", "api", "--dry-run"]);
    bs(&f, &["delete", "api"]);

    assert_eq!(git(&f, &["rev-parse", "web"]), tip);
    assert_eq!(git(&f, &["log", "--format=%s", "trunk..web"]), "third");
    assert_cutoff(&f, "web", "trunk", &trunk);
    assert!(!preview.contains("Would replay"), "{preview}");
}

#[test]
fn shows_inherited_cutoff_updates_even_when_no_branch_needs_replay() {
    let f = setup();
    add_chain(&f, &["api", "web"]);
    git(&f, &["branch", "-f", "api", "web"]);
    git(&f, &["branch", "-f", "trunk", "web"]);
    git(&f, &["commit", "--allow-empty", "-m", "second"]);
    let tip = git(&f, &["rev-parse", "web"]);
    let trunk = git(&f, &["rev-parse", "trunk"]);

    let preview = check_preview(&f, &f.root.join("repo"), &["delete", "api", "--dry-run"]);
    bs(&f, &["delete", "api"]);

    let (tracking, _) = preview.split_once("Would delete").unwrap();
    assert!(
        tracking.contains(&format!("Would record inherited cutoff for web at {trunk}")),
        "{preview}"
    );
    assert!(!preview.contains("Would replay"), "{preview}");
    assert_eq!(git(&f, &["rev-parse", "web"]), tip);
    assert_cutoff(&f, "web", "trunk", &trunk);
}

#[test]
fn rejects_divergent_grandchild_overlap_before_moving_an_empty_parent() {
    let f = setup();
    add_layer(&f, "api", "trunk");
    git(&f, &["switch", "-c", "web"]);
    bs(&f, &["track", "--parent", "api"]);
    add_layer(&f, "ui", "web");
    git(&f, &["branch", "-f", "trunk", "ui"]);
    git(&f, &["commit", "--allow-empty", "-m", "second"]);
    git(&f, &["switch", "trunk"]);
    git(&f, &["commit", "--allow-empty", "-m", "diverged"]);

    assert_refused(&f, "cutoff for ui includes shared parent work");
}

#[cfg(unix)]
#[test]
fn stops_before_replaying_if_checkout_installs_a_replacement() {
    let f = setup();
    add_chain(&f, &["api", "web"]);
    git(&f, &["switch", "trunk"]);
    let original = git(&f, &["rev-parse", "web"]);
    let cutoff = git(&f, &["rev-parse", "api"]);
    super::harness::install_executable(
        &f.root.join("repo/.git/hooks/post-checkout"),
        "#!/bin/sh\nif test \"$(git branch --show-current)\" = web; then git replace --graft web trunk; fi\n",
        0o755,
    );

    let error = reject(&f, &["delete", "-f", "api"]);

    assert!(error.contains("Git replacement refs"), "{error}");
    assert!(
        error.contains("Deletion and new parents stay in place"),
        "{error}"
    );
    assert_eq!(git(&f, &["rev-parse", "web"]), original);
    assert_cutoff(&f, "web", "trunk", &cutoff);
    assert!(git(&f, &["branch", "--list", "api"]).is_empty());
    assert!(!f.root.join("repo/.git/rebase-merge").exists());
}

#[cfg(unix)]
#[test]
fn rechecks_replacements_on_the_next_arm_after_continue() {
    let f = conflict("outside");
    git(&f, &["add", "shared"]);
    let original = git(&f, &["rev-parse", "c"]);
    let cutoff = git(&f, &["rev-parse", "c^"]);
    super::harness::install_executable(
        &f.root.join("repo/.git/hooks/post-checkout"),
        "#!/bin/sh\nif test \"$(git branch --show-current)\" = c; then git replace --graft c base; fi\n",
        0o755,
    );

    let error = reject(&f, &["continue"]);

    assert!(error.contains("Git replacement refs"), "{error}");
    assert!(
        error.contains("Deletion and new parents stay in place"),
        "{error}"
    );
    assert_eq!(git(&f, &["rev-parse", "c"]), original);
    assert_cutoff(&f, "c", "base", &cutoff);
}

#[cfg(unix)]
#[test]
fn rejected_transaction_keeps_all_refs_and_reports_saved_tracking_and_tips() {
    let f = setup();
    add_chain(&f, &["api", "web"]);
    git(&f, &["switch", "trunk"]);
    let repo = f.root.join("repo");
    let before = git(&f, &["show-ref"]);
    super::harness::install_executable(
        &repo.join(".git/hooks/reference-transaction"),
        "#!/bin/sh\nif test \"$1\" = prepared; then exit 1; fi\n",
        0o755,
    );

    let error = reject(&f, &["delete", "-f", "api", "--upstack"]);

    assert!(error.contains("Tracking was saved"), "{error}");
    for branch in ["api", "web"] {
        assert!(error.contains(&git(&f, &["rev-parse", branch])), "{error}");
    }
    assert_eq!(git(&f, &["show-ref"]), before);
    assert_eq!(
        fs::read_to_string(repo.join(".git/butter-stacks"))
            .unwrap()
            .lines()
            .count(),
        2
    );
}

#[cfg(unix)]
#[test]
fn checkout_hook_cannot_change_a_selected_tip_before_tracking_is_saved() {
    let f = setup();
    add_chain(&f, &["api", "web"]);
    let repo = f.root.join("repo");
    let file = repo.join(".git/butter-stacks");
    let before = fs::read(&file).unwrap();
    super::harness::install_executable(
        &repo.join(".git/hooks/post-checkout"),
        "#!/bin/sh\ngit branch -f api trunk\n",
        0o755,
    );

    let error = reject(&f, &["delete", "-f", "api", "--upstack"]);

    assert!(error.contains("branch changed: api"), "{error}");
    assert_eq!(fs::read(file).unwrap(), before);
    assert_eq!(git(&f, &["branch", "--list", "web"]).trim(), "web");
}

fn conflict(start: &str) -> Fixture {
    let f = setup();
    let repo = f.root.join("repo");
    add_chain(&f, &["base", "api"]);
    fs::write(repo.join("shared"), "api").unwrap();
    git(&f, &["add", "shared"]);
    git(&f, &["commit", "-m", "api change"]);
    add_layer(&f, "a", "api");
    add_layer(&f, "b", "api");
    fs::write(repo.join("shared"), "b").unwrap();
    git(&f, &["commit", "-am", "b change"]);
    add_layer(&f, "c", "api");
    git(&f, &["branch", "outside", "trunk"]);
    git(&f, &["switch", start]);

    let error = reject(&f, &["delete", "api", "-f"]);

    assert!(error.contains("Stopped restacking b onto base"), "{error}");
    assert!(error.contains("Finished: 1\nPending: 1"), "{error}");
    assert!(error.contains("bs move --source 'b' 'base'"), "{error}");
    assert!(error.contains("bs move --source 'c' 'base'"), "{error}");
    f
}

#[test]
fn continue_checks_parent_and_return_tips_then_completes_the_remaining_arm() {
    let f = conflict("outside");
    for name in ["outside", "base", "c"] {
        let original = git(&f, &["rev-parse", name]);
        git(&f, &["branch", "-f", name, "b"]);

        for command in ["continue", "abort"] {
            let error = reject(&f, &[command]);

            assert!(error.contains("no matching Butter rebase"), "{error}");
        }
        git(&f, &["branch", "-f", name, &original]);
    }
    git(&f, &["add", "shared"]);

    bs(&f, &["continue"]);

    assert_eq!(git(&f, &["branch", "--show-current"]), "outside");
    assert_eq!(
        git(&f, &["rev-parse", "c^"]),
        git(&f, &["rev-parse", "base"])
    );
}

#[test]
fn abort_returns_to_the_already_replayed_descendant_without_undoing_deletion() {
    let f = conflict("a");

    let output = bs(&f, &["abort"]);

    assert!(output.contains("Deletion and new parents stay in place"));
    assert_eq!(git(&f, &["branch", "--show-current"]), "a");
    assert_eq!(
        git(&f, &["rev-parse", "a^"]),
        git(&f, &["rev-parse", "base"])
    );
    assert!(git(&f, &["branch", "--list", "api"]).is_empty());
    let metadata = fs::read_to_string(f.root.join("repo/.git/butter-stacks")).unwrap();
    for name in ["a", "b", "c"] {
        assert!(metadata.contains(&format!("refs/heads/{name}\trefs/heads/base\t")));
    }
}

#[cfg(unix)]
#[test]
fn styles_only_preview_actions_and_problems_on_the_corresponding_terminal() {
    use super::harness::{Terminal, expected_problem};
    let f = setup();
    add_chain(&f, &["api", "web"]);
    let preview = ["delete", "-f", "api", "--dry-run"];
    let refusal = ["delete", "api"];

    let (styled, plain) = f.assert_color_parity(Terminal::Stdout(120), &preview, true);
    let (problem, message) = f.assert_color_parity(Terminal::Stderr, &refusal, false);

    assert!(styled.contains("\x1b[1mWould delete\x1b[0m api"));
    assert!(problem.contains(&expected_problem(
        33,
        "cannot prove these branches are merged locally:"
    )));
    assert!(problem.contains("\x1b[36mbs delete --force --dry-run"));
    assert_eq!(
        f.terminal_output(Terminal::Stderr, &preview).stdout,
        plain.as_bytes()
    );
    assert_eq!(
        f.terminal_output(Terminal::Stdout(120), &refusal).stderr,
        message.as_bytes()
    );
}
