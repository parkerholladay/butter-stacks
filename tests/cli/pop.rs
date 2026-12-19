use super::{
    Fixture,
    dry_run::check,
    fs,
    harness::{add_layer, bs, git, oid, reject, setup},
};

fn assert_refused(f: &Fixture, reason: &str) {
    for args in [&["pop", "--dry-run"][..], &["pop"]] {
        let error = check(f, &f.root.join("repo"), args, false);

        assert!(error.contains(reason), "{args:?}: {error}");
    }
}

#[test]
fn returns_the_entire_leaf_as_staged_work_without_touching_local_edits() {
    let f = setup();
    let repo = f.root.join("repo");
    add_layer(&f, "api", "trunk");
    let parent = oid(&f, "api");
    git(&f, &["switch", "-c", "web"]);
    for file in ["one", "two"] {
        fs::write(repo.join(file), "committed").unwrap();
        git(&f, &["add", file]);
        git(&f, &["commit", "-m", file]);
    }
    bs(&f, &["track", "--parent", "api"]);
    let tip = oid(&f, "web");
    git(&f, &["config", "branch.web.description", "keep"]);
    f.run_git(&f.root, &["clone", "--bare", "repo", "remote"]);
    git(&f, &["remote", "add", "origin", "../remote"]);
    git(&f, &["fetch", "origin"]);
    let refs = ["rev-parse", "trunk", "api", "origin/web"];
    let before = git(&f, &refs);
    fs::write(repo.join("one"), "staged").unwrap();
    git(&f, &["add", "one"]);
    fs::write(repo.join("one"), "unstaged").unwrap();
    fs::write(repo.join("local"), "untracked").unwrap();
    let index = fs::read(repo.join(".git/index")).unwrap();

    check(&f, &repo, &["pop", "--dry-run"], true);
    let preview = bs(&f, &["pop", "--dry-run"]);
    bs(&f, &["pop"]);

    let (switch, rest) = preview.split_once("Would untrack web").unwrap();
    assert!(switch.contains("Would switch to api"));
    assert!(rest.contains("Would delete web"));
    assert!(preview.contains("not guaranteed"));
    assert_eq!(fs::read(repo.join(".git/index")).unwrap(), index);
    assert_eq!(git(&f, &["branch", "--show-current"]), "api");
    assert_eq!(oid(&f, "HEAD"), parent);
    assert_head_history(&f, &[&parent, &tip]);
    assert_eq!(git(&f, &refs), before);
    assert_eq!(
        git(&f, &["ls-remote", "origin", "refs/heads/web"]),
        format!("{tip}\trefs/heads/web")
    );
    assert_eq!(git(&f, &["config", "branch.web.description"]), "keep");
    assert!(git(&f, &["branch", "--list", "web"]).is_empty());
    assert!(bs(&f, &["children"]).is_empty());
    assert_eq!(git(&f, &["diff", "--cached", "--name-only"]), "one\ntwo");
    assert_eq!(git(&f, &["show", ":one"]), "staged");
    assert_eq!(fs::read_to_string(repo.join("one")).unwrap(), "unstaged");
    assert_eq!(fs::read_to_string(repo.join("local")).unwrap(), "untracked");
}

fn assert_head_history(f: &Fixture, expected: &[&str]) {
    let log = git(f, &["reflog", "show", "--format=%H", "HEAD"]);
    let mut tips: Vec<_> = log.lines().collect();
    // Git may log the guarded same-OID update as a second entry for the parent.
    tips.dedup();
    assert!(tips.starts_with(expected), "{log}");
}

#[test]
fn keeps_head_reflog_continuous_through_the_next_commit() {
    let f = setup();
    let repo = f.root.join("repo");
    let parent = oid(&f, "trunk");
    add_layer(&f, "api", "trunk");
    let tip = oid(&f, "HEAD");

    assert!(check(&f, &repo, &["pop", "--dry-run"], true).is_empty());
    let pop = f.run_butter(&repo, &["pop", "--quiet"]);
    git(&f, &["commit", "--allow-empty", "-m", "next"]);
    let previous = f.run_git(&repo, &["rev-parse", "--verify", "HEAD@{1}"]);

    assert!(pop.status.success() && pop.stderr.is_empty(), "{pop:?}");
    assert!(previous.stderr.is_empty(), "{previous:?}");
    assert_eq!(String::from_utf8(previous.stdout).unwrap().trim(), parent);
    assert_head_history(&f, &[&oid(&f, "HEAD"), &parent, &tip]);
}

#[test]
fn warns_in_preview_and_execution_when_only_the_head_log_has_expired() {
    let f = setup();
    let repo = f.root.join("repo");
    add_layer(&f, "api", "trunk");
    let tip = oid(&f, "HEAD");
    git(&f, &["reflog", "expire", "--expire=all", "HEAD"]);

    let preview = check(&f, &repo, &["pop", "--quiet", "--dry-run"], true);
    let output = f.run_butter(&repo, &["pop", "--quiet"]);

    assert!(output.status.success());
    for message in [preview, String::from_utf8(output.stderr).unwrap()] {
        assert!(
            message.contains("HEAD reflog recovery is uncertain"),
            "{message:?}"
        );
        assert!(message.contains(&format!("git branch -- 'api' {tip}")));
    }
}

#[test]
#[cfg(unix)]
fn printed_recovery_restores_special_branch_names_without_overwriting_a_new_tip() {
    for branch in ["refs/heads/-leaf", "refs/heads/HEAD"] {
        assert_guarded_recovery(branch);
    }
}

#[cfg(unix)]
fn assert_guarded_recovery(branch: &str) {
    let f = setup();
    let repo = f.root.join("repo");
    git(&f, &["update-ref", branch, "HEAD"]);
    git(&f, &["symbolic-ref", "HEAD", branch]);
    git(&f, &["commit", "--allow-empty", "-m", "leaf"]);
    bs(&f, &["track", "--parent", "trunk"]);
    let tip = oid(&f, branch);
    git(&f, &["config", "core.logAllRefUpdates", "false"]);
    fs::remove_dir_all(repo.join(".git/logs")).unwrap();

    let output = f.run_butter(&repo, &["pop", "--quiet"]);
    let warning = String::from_utf8(output.stderr).unwrap();
    let command = warning.split('`').nth(1).unwrap();
    let recover = || {
        f.command("sh", &repo)
            .args(["-c", command])
            .output()
            .unwrap()
    };
    let restored = recover();

    assert!(output.status.success(), "{warning}");
    assert!(restored.status.success(), "{command}: {restored:?}");
    assert_eq!(oid(&f, branch), tip);
    git(&f, &["update-ref", branch, "trunk"]);
    assert!(!recover().status.success());
    assert_eq!(oid(&f, branch), oid(&f, "trunk"));
}

#[test]
fn pops_an_empty_leaf_onto_trunk() {
    let f = setup();
    let trunk = oid(&f, "trunk");
    git(&f, &["switch", "-c", "empty"]);
    bs(&f, &["track", "--parent", "trunk"]);

    bs(&f, &["pop"]);

    assert_eq!(git(&f, &["branch", "--show-current"]), "trunk");
    assert_eq!(oid(&f, "HEAD"), trunk);
    assert!(git(&f, &["branch", "--list", "empty"]).is_empty());
    assert!(bs(&f, &["children"]).is_empty());
}

#[test]
fn warns_even_when_quiet_and_prints_a_usable_recovery_command_without_reflogs() {
    let f = setup();
    let repo = f.root.join("repo");
    let name = "O'Brien;$name";
    add_layer(&f, name, "trunk");
    let tip = oid(&f, "HEAD");
    git(&f, &["config", "core.logAllRefUpdates", "false"]);
    fs::remove_dir_all(repo.join(".git/logs")).unwrap();

    let preview = check(&f, &repo, &["pop", "--quiet", "--dry-run"], true);
    let output = f.run_butter(&repo, &["--quiet", "pop", "--no-interactive"]);

    assert!(output.status.success());
    assert!(output.stdout.is_empty());
    let command = format!("git branch -- 'O'\\''Brien;$name' {tip}");
    for message in [preview, String::from_utf8(output.stderr).unwrap()] {
        for text in ["reflog", "prun", &command] {
            assert!(message.contains(text), "{message}");
        }
    }
    #[cfg(unix)]
    assert!(
        f.command("sh", &repo)
            .args(["-c", &command])
            .status()
            .unwrap()
            .success()
    );
    #[cfg(not(unix))]
    git(&f, &["branch", "--", name, &tip]);
    assert_eq!(oid(&f, name), tip);
}

#[test]
#[cfg(unix)]
fn styles_preview_and_recovery_only_on_their_own_terminals() {
    use super::Terminal;
    let f = setup();
    add_layer(&f, "api", "trunk");
    fs::remove_file(f.root.join("repo/.git/logs/HEAD")).unwrap();
    let args = ["pop", "--dry-run"];

    let (preview, plain) = f.assert_color_parity(Terminal::Stdout(120), &args, true);
    let (warning, unstyled) = f.assert_color_parity(Terminal::Stderr, &args, true);

    assert!(preview.contains("\x1b[1mWould delete\x1b[0m api"));
    assert!(
        warning.contains("\x1b[36mgit branch -- 'api' "),
        "{warning:?}"
    );
    assert_eq!(
        f.terminal_output(Terminal::Stderr, &args).stdout,
        plain.as_bytes()
    );
    assert_eq!(
        f.terminal_output(Terminal::Stdout(120), &args).stderr,
        unstyled.as_bytes()
    );
}

#[test]
fn rejects_extra_arguments_and_duplicate_flags() {
    let f = setup();
    add_layer(&f, "leaf", "trunk");

    for args in [&["pop", "leaf"][..], &["pop", "--dry-run", "--dry-run"]] {
        let error = check(&f, &f.root.join("repo"), args, false);

        assert!(error.contains("bs pop [--dry-run]"), "{error}");
    }
}

#[test]
fn rejects_invalid_selection_and_saved_children_even_when_missing() {
    let f = setup();
    assert_refused(&f, "trunk");
    git(&f, &["switch", "--detach"]);
    assert_refused(&f, "detached");
    git(&f, &["switch", "-c", "api"]);
    assert_refused(&f, "tracked branch");
    bs(&f, &["track", "--parent", "trunk"]);
    add_layer(&f, "web", "api");
    git(&f, &["switch", "api"]);
    assert_refused(&f, "children");
    git(&f, &["branch", "-D", "web"]);
    assert_refused(&f, "children");
}

#[test]
fn requires_restack_for_a_moved_parent_and_rejects_a_divergent_leaf() {
    let f = setup();
    add_layer(&f, "api", "trunk");
    add_layer(&f, "web", "api");
    let api = oid(&f, "api");
    git(&f, &["branch", "-f", "api", "web"]);
    assert_refused(&f, "bs restack");
    git(&f, &["branch", "-f", "api", &api]);
    git(&f, &["reset", "--hard", "trunk"]);
    assert_refused(&f, "cutoff");
}

#[test]
fn checks_operation_markers_and_unmerged_entries_independently() {
    let f = setup();
    let repo = f.root.join("repo");
    add_layer(&f, "api", "trunk");
    fs::write(repo.join(".git/MERGE_HEAD"), oid(&f, "trunk")).unwrap();
    assert_refused(&f, "in progress");
    fs::remove_file(repo.join(".git/MERGE_HEAD")).unwrap();
    fs::write(repo.join("file"), "ours").unwrap();
    git(&f, &["add", "file"]);
    git(&f, &["commit", "-m", "ours"]);
    fs::write(repo.join("file"), "theirs").unwrap();
    git(&f, &["add", "file"]);
    let theirs = git(&f, &["write-tree"]);
    git(&f, &["read-tree", "HEAD"]);
    git(&f, &["read-tree", "-i", "-m", "trunk", "HEAD", &theirs]);
    assert_refused(&f, "unmerged");
}

#[test]
fn checks_both_names_in_attached_and_detached_worktrees() {
    let f = setup();
    add_layer(&f, "api", "trunk");
    git(&f, &["worktree", "add", "../other", "trunk"]);
    assert_refused(&f, "worktree");
    let other = f.root.join("other");
    f.run_git(&other, &["switch", "--ignore-other-worktrees", "api"]);
    assert_refused(&f, "worktree");
    f.run_git(&other, &["switch", "--detach"]);
    let rebase = f.root.join("repo/.git/worktrees/other/rebase-merge");
    fs::create_dir(&rebase).unwrap();
    for branch in ["api", "trunk"] {
        fs::write(rebase.join("head-name"), format!("refs/heads/{branch}\n")).unwrap();
        assert_refused(&f, "rebase");
    }
}

#[test]
fn reports_partial_progress_after_guarded_deletion_fails() {
    let f = setup();
    let repo = f.root.join("repo");
    add_layer(&f, "api", "trunk");
    let tip = oid(&f, "api");
    let trunk = oid(&f, "trunk");
    fs::write(repo.join("file"), "staged").unwrap();
    git(&f, &["add", "file"]);
    let index = fs::read(repo.join(".git/index")).unwrap();
    fs::create_dir_all(repo.join(".git/refs/heads/api.lock/block")).unwrap();

    let error = reject(&f, &["pop", "--quiet"]);

    for text in [
        "Switched to trunk",
        "Untracked api",
        &tip,
        "git status",
        "Do not",
        "bs pop",
    ] {
        assert!(error.contains(text), "{error}");
    }
    assert_eq!(git(&f, &["branch", "--show-current"]), "trunk");
    assert_eq!(oid(&f, "HEAD"), trunk);
    assert_eq!(oid(&f, "api"), tip);
    assert!(bs(&f, &["children"]).is_empty());
    assert_eq!(fs::read(repo.join(".git/index")).unwrap(), index);
    assert_eq!(fs::read_to_string(repo.join("file")).unwrap(), "staged");
}
