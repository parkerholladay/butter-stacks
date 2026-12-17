use super::{Fixture, fs};

#[path = "restack/forks.rs"]
mod forks;

fn setup() -> Fixture {
    let f = Fixture::new();
    f.create_checkout(&f.root.join("repo"));
    git(&f, &["config", "user.name", "Butter Tests"]);
    git(&f, &["config", "user.email", "test@example.invalid"]);
    bs(&f, &["init", "trunk"]);
    fs::write(f.root.join("repo/.git/info/exclude"), "target/\n").unwrap();
    fs::create_dir(f.root.join("repo/target")).unwrap();
    fs::write(f.root.join("repo/target/build"), "binary").unwrap();
    fs::write(f.root.join("repo/notes"), "local").unwrap();
    f
}

fn assert_local(f: &Fixture) {
    assert_eq!(
        fs::read(f.root.join("repo/target/build")).unwrap(),
        b"binary"
    );
    assert_eq!(fs::read(f.root.join("repo/notes")).unwrap(), b"local");
    assert_eq!(git(f, &["status", "--porcelain"]), "?? notes");
}

fn git(f: &Fixture, args: &[&str]) -> String {
    String::from_utf8(f.run_git(&f.root.join("repo"), args).stdout)
        .unwrap()
        .trim_end()
        .to_owned()
}

fn bs(f: &Fixture, args: &[&str]) -> String {
    let output = f.run_butter(&f.root.join("repo"), args);
    assert!(
        output.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

fn reject(f: &Fixture, args: &[&str]) -> String {
    let output = f.run_butter(&f.root.join("repo"), args);
    assert!(!output.status.success(), "{args:?}");
    String::from_utf8(output.stderr).unwrap()
}

fn commit(f: &Fixture, path: &str, text: &str) {
    fs::write(f.root.join("repo").join(path), text).unwrap();
    git(f, &["add", "-f", path]);
    git(f, &["commit", "-m", text]);
}

fn layer(f: &Fixture, name: &str, path: &str) {
    bs(f, &["create", name, "--no-interactive"]);
    commit(f, path, name);
}

fn oid(f: &Fixture, name: &str) -> String {
    git(f, &["rev-parse", name])
}

fn assert_boundary(f: &Fixture, child: &str, parent: &str) {
    let rows = fs::read_to_string(f.root.join("repo/.git/butter-stacks")).unwrap();
    assert!(
        rows.contains(&format!(
            "refs/heads/{child}\trefs/heads/{parent}\t{}\n",
            oid(f, parent)
        )),
        "{rows}"
    );
}

fn conflict(second: bool) -> Fixture {
    let f = setup();
    layer(&f, "a", "first");
    layer(&f, "b", "second");
    layer(&f, "c", "third");
    layer(&f, "d", "fourth");
    git(&f, &["switch", "trunk"]);
    commit(&f, "third", "upstream");
    if second {
        commit(&f, "fourth", "another");
    }
    git(&f, &["switch", "b"]);
    let c = oid(&f, "c");
    let d = oid(&f, "d");

    let stop = f.run_butter(&f.root.join("repo"), &["restack"]);

    assert!(!stop.status.success());
    let progress = String::from_utf8(stop.stdout).unwrap();
    let message = String::from_utf8(stop.stderr).unwrap();
    assert!(progress.contains("restacked a") && progress.contains("restacked b"));
    for part in ["c onto b", "git add", "bs continue", "bs abort"] {
        assert!(message.contains(part), "{message}");
    }
    assert_boundary(&f, "a", "trunk");
    assert_boundary(&f, "b", "a");
    assert_eq!(oid(&f, "c"), c);
    assert_eq!(oid(&f, "d"), d);
    assert_boundary(&f, "d", "c");
    f
}

fn resolve(f: &Fixture, path: &str) {
    fs::write(f.root.join("repo").join(path), "resolved").unwrap();
    git(f, &["add", path]);
}

#[test]
fn global_options_report_switch_before_replay_collision() {
    let f = setup();
    layer(&f, "api", "api");
    layer(&f, "web", "web");
    git(&f, &["switch", "trunk"]);
    commit(&f, "config", "incoming");
    git(&f, &["switch", "web"]);
    let repo = f.root.join("repo");
    fs::write(repo.join("config"), "local").unwrap();

    let out = f.run_butter(&repo, &["restack", "-q"]);

    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
    assert_eq!(git(&f, &["branch", "--show-current"]), "api");
    assert_eq!(fs::read(repo.join("config")).unwrap(), b"local");
    let error = String::from_utf8(out.stderr).unwrap();
    assert!(
        error.contains("config") && error.contains("bs restack"),
        "{error}"
    );
    assert_eq!(error.matches("switched to api").count(), 1, "{error}");
    assert!(!error.contains("restacked api"));
}

fn setup_fork_conflict() -> Fixture {
    let f = setup();
    layer(&f, "api", "api");
    layer(&f, "web", "web");
    git(&f, &["switch", "api"]);
    layer(&f, "mobile", "mobile");
    git(&f, &["switch", "trunk"]);
    commit(&f, "web", "conflict");
    git(&f, &["switch", "web"]);
    f
}

#[test]
#[cfg(unix)]
fn color_preserves_quiet_stop_continue_and_abort_context() {
    use super::Terminal::Stdout;
    let f = setup_fork_conflict();
    let original = oid(&f, "web");

    let stop = f.terminal_error(&["-q", "restack"]);
    let retry = f.terminal_error(&["continue", "-q"]);

    for error in [&stop, &retry] {
        assert_stop(error, 33, 1, 0, "web onto api");
        let (detail, recovery) = error.split_once("\n\nRecovery:\n").unwrap();
        let detail = detail.split_once("\nPending: 0").unwrap().1;
        assert!(detail.is_empty() || detail.starts_with("\n\nGit output:\n"));
        assert!(!detail.contains('\x1b'));
        assert!(recovery.starts_with(concat!(
            "Resolve and stage changes:\n",
            "  `\x1b[36mgit add\x1b[0m`\n",
            "  or `\x1b[36mgit rm\x1b[0m`\n",
            "Then run `\x1b[36mbs continue\x1b[0m`.\n",
            "Or cancel only this rebase: `\x1b[36mbs abort\x1b[0m`.\n",
            "Completed branches stay restacked."
        )));
        assert!(!error.contains("restacked api"));
    }
    assert!(stop.contains("\n\nGit output:\nGit command failed: "));
    assert_boundary(&f, "api", "trunk");
    let guidance = "After handling any active rebase:\nRetry this scope:\n  `\x1b[36mgit switch 'web'\x1b[0m`\n  `\x1b[36mbs restack\x1b[0m`\n";
    assert!(stop.ends_with(guidance));
    let aborted = f.terminal(Stdout(120), &["abort", "-q"], true);
    assert_eq!(
        aborted,
        format!("aborted web; completed branches stay restacked\n{guidance}")
    );
    assert_eq!(oid(&f, "web"), original);
    git(&f, &["switch", "mobile"]);
    assert_eq!(
        f.terminal(Stdout(120), &["restack", "-q"], true),
        "\x1b[33mweb still needs restacking\x1b[0m; outside selected scope\n"
    );
    assert_boundary(&f, "mobile", "api");
}

#[test]
#[cfg(unix)]
fn color_treats_an_unsaved_boundary_as_a_fault_even_with_a_retry() {
    let f = setup();
    layer(&f, "alpha", "one");
    git(&f, &["switch", "trunk"]);
    commit(&f, "base", "advance");
    fs::create_dir(f.root.join("repo/.git/butter-stacks.lock")).unwrap();

    let error = f.terminal_error(&["restack", "--stack", "alpha"]);

    let problem =
        super::expected_problem(31, "alpha may have moved but its boundary was not saved");
    assert!(error.starts_with(&format!("{problem}: another butter metadata update is in progress (lock exists). Inspect `\x1b[36mgit status\x1b[0m`")));
    assert!(error.contains("use `\x1b[36mbs track --refresh\x1b[0m` only for stale cutoffs"));
    assert!(error.ends_with(
        "Retry from trunk:\n  `\x1b[36mgit switch 'trunk'\x1b[0m`\n  `\x1b[36mbs restack --stack 'alpha'\x1b[0m`\n"
    ));
    assert_eq!(oid(&f, "alpha^"), oid(&f, "trunk"));
}

#[test]
fn global_options_keep_scope_warnings_conflict_progress_and_abort_guidance() {
    let f = setup_fork_conflict();

    let stop = f.run_butter(&f.root.join("repo"), &["-q", "restack"]);

    assert!(!stop.status.success() && stop.stdout.is_empty());
    let error = String::from_utf8(stop.stderr).unwrap();
    assert!(error.starts_with("bs: Stopped restacking web onto api\nFinished: 1\nPending: 0\n"));
    assert!(error.contains("bs abort") && !error.contains('\x1b'));
    assert!(!error.contains("restacked api"));
    assert!(!error.contains("switched to"), "{error}");
    assert_boundary(&f, "api", "trunk");
    assert!(bs(&f, &["abort", "-q"]).contains("bs restack"));
    git(&f, &["switch", "mobile"]);
    let warning = bs(&f, &["restack", "-q"]);
    assert_eq!(
        warning,
        "web still needs restacking; outside selected scope\n"
    );
    assert_boundary(&f, "mobile", "api");
}

#[test]
fn refuses_to_discard_unrelated_tracked_edits_during_abort() {
    let f = conflict(false);
    let path = f.root.join("repo/first");
    fs::write(&path, "work during pause").unwrap();

    let error = reject(&f, &["abort"]);

    assert!(error.contains("first"));
    assert_eq!(fs::read(path).unwrap(), b"work during pause");
}

#[test]
fn refuses_non_linear_history_before_moving_any_layer() {
    let f = setup();
    layer(&f, "alpha", "one");
    layer(&f, "beta", "two");
    git(&f, &["switch", "-c", "side", "alpha"]);
    commit(&f, "extra", "side");
    assert!(reject(&f, &["restack"]).contains("tracked"));
    git(&f, &["switch", "beta"]);
    git(&f, &["merge", "--no-edit", "side"]);
    git(&f, &["switch", "trunk"]);
    commit(&f, "base", "advance");
    let refs = git(&f, &["show-ref"]);

    assert!(reject(&f, &["restack", "--stack", "alpha"]).contains("non-linear"));

    assert_eq!(git(&f, &["show-ref"]), refs);
}

#[test]
fn continues_twice_and_returns_to_original_checkout() {
    let f = conflict(true);
    let b = oid(&f, "b");
    assert!(reject(&f, &["continue"]).contains("git add"));
    resolve(&f, "third");

    assert!(reject(&f, &["continue"]).contains("d onto c"));
    assert_boundary(&f, "c", "b");
    resolve(&f, "fourth");
    bs(&f, &["continue"]);

    assert_eq!(git(&f, &["branch", "--show-current"]), "b");
    assert_eq!(oid(&f, "b"), b);
    assert_eq!(oid(&f, "d~2"), b);
    assert_eq!(git(&f, &["show", "d:fourth"]), "resolved");
    assert_local(&f);
    assert_boundary(&f, "d", "c");
    assert!(bs(&f, &["restack"]).contains("up to date"));
}

#[test]
fn abort_keeps_completed_layers_and_rerun_finishes() {
    let f = conflict(false);
    let refs = git(&f, &["show-ref"]);

    bs(&f, &["abort"]);

    assert_local(&f);
    assert_eq!(git(&f, &["show-ref"]), refs);
    assert_eq!(git(&f, &["branch", "--show-current"]), "b");
    assert_boundary(&f, "b", "a");
    let b = oid(&f, "b");
    reject(&f, &["restack"]);
    resolve(&f, "third");
    bs(&f, &["continue"]);
    assert_eq!(oid(&f, "d~2"), b);
    assert_boundary(&f, "c", "b");
    assert_boundary(&f, "d", "c");
    assert_eq!(git(&f, &["show", "d:third"]), "resolved");
}

#[test]
fn manual_completion_leaves_no_session_to_adopt() {
    let f = conflict(false);
    resolve(&f, "third");
    git(&f, &["-c", "core.editor=true", "rebase", "--continue"]);
    let c = oid(&f, "c");

    for command in ["continue", "abort"] {
        assert!(reject(&f, &[command]).contains("bs restack"));
    }
    assert!(reject(&f, &["restack"]).contains("track --refresh"));
    bs(&f, &["track", "--refresh"]);
    bs(&f, &["restack"]);

    assert_eq!(oid(&f, "c"), c);
    assert_boundary(&f, "c", "b");
    assert_boundary(&f, "d", "c");
}

#[test]
#[cfg(unix)]
fn color_distinguishes_absent_sessions_from_unverifiable_recovery_markers() {
    let check = |f: &Fixture, code| {
        for action in ["abort", "continue"] {
            let styled = f.terminal_error(&[action]);
            let plain = reject(f, &[action, "--no-color"]);

            assert_eq!(super::strip_color(&styled), plain);
            let prefix = super::expected_problem(code, "no matching Butter rebase");
            assert!(
                styled.starts_with(&format!("{prefix}. Inspect `\x1b[36mgit status\x1b[0m`")),
                "{styled:?}"
            );
        }
    };
    check(&setup(), 33);
    let f = conflict(false);
    let dir = f.root.join("repo/.git/rebase-merge");
    for file in ["butter", "butter-head"] {
        let marker = dir.join(file);
        let saved = fs::read(&marker).unwrap();
        fs::write(&marker, "invalid\n").unwrap();
        check(&f, 31);
        fs::remove_file(&marker).unwrap();
        fs::create_dir(&marker).unwrap();
        check(&f, 31);
        fs::remove_dir(&marker).unwrap();
        fs::write(&marker, saved).unwrap();
    }
    git(&f, &["branch", "-f", "b", "a"]);
    check(&f, 31);
}

#[test]
#[cfg(unix)]
fn color_only_trusts_a_verified_conflict_after_failed_continue() {
    let mut f = conflict(false);
    let marker = f.root.join("repo/.git/rebase-merge/butter");
    let saved = fs::read(&marker).unwrap();
    let check = |f: &Fixture, code| {
        let error = f.terminal_error(&["continue"]);
        let plain = reject(f, &["continue", "--no-color"]);

        let expected = if code == 33 {
            plain.replacen("bs: ", "bs: Conflict: ", 1)
        } else {
            plain
        };
        assert_eq!(super::strip_color(&error), expected);
        assert_eq!(fs::read(&marker).unwrap(), saved);
        assert_stop(&error, code, 2, 1, "c onto b");
        assert!(error.contains("`\x1b[36mbs continue\x1b[0m`"));
    };

    check(&f, 33);
    f.wrap_git(
        r#"if [ "$*" = 'rebase --continue' ]; then
    echo 'git add' >&2
    if [ -f ../fatal ]; then exit 128; fi
    exit 1
fi"#,
    );
    let fatal = f.root.join("fatal");
    fs::write(&fatal, "").unwrap();
    check(&f, 31);
    fs::remove_file(fatal).unwrap();
    let stopped_sha = f.root.join("repo/.git/rebase-merge/stopped-sha");
    fs::write(&stopped_sha, "invalid\n").unwrap();
    check(&f, 31);
    fs::remove_file(stopped_sha).unwrap();
    check(&f, 31);
}

#[test]
#[cfg(unix)]
fn color_rejects_null_and_mismatched_stopped_commits() {
    let f = conflict(false);
    let marker = f.root.join("repo/.git/rebase-merge/stopped-sha");
    let other = oid(&f, "trunk");

    for value in ["0".repeat(other.len()), other] {
        fs::write(&marker, format!("{value}\n")).unwrap();

        assert_uncertain_continue(&f);
    }
}

#[test]
#[cfg(unix)]
fn color_rejects_a_staged_resolution_blocked_by_a_commit_hook() {
    use std::os::unix::fs::PermissionsExt;
    let f = conflict(false);
    resolve(&f, "third");
    let hook = f.root.join("repo/.git/hooks/prepare-commit-msg");
    fs::write(&hook, "#!/bin/sh\necho 'rejected `git add`' >&2\nexit 1\n").unwrap();
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();

    let error = assert_uncertain_continue(&f);

    assert!(
        error.contains("\nGit output:\nrejected `git add`\n"),
        "{error:?}"
    );
}

#[cfg(unix)]
fn assert_uncertain_continue(f: &Fixture) -> String {
    let (error, _) = f.assert_color_parity(super::Terminal::Stderr, &["continue", "-q"], false);

    assert_stop(&error, 31, 2, 1, "c onto b");
    error
}

#[cfg(unix)]
fn assert_stop(error: &str, code: u8, finished: usize, pending: usize, target: &str) {
    let prefix = if code == 33 { "Conflict: " } else { "" };
    let problem = super::expected_problem(code, &format!("{prefix}Stopped restacking {target}"));
    assert!(
        error.starts_with(&format!(
            "{problem}\nFinished: {finished}\nPending: {pending}\n"
        )),
        "{error:?}"
    );
}

#[test]
#[cfg(unix)]
fn color_treats_unavailable_index_evidence_as_uncertain_on_the_initial_stop() {
    let mut f = setup();
    layer(&f, "topic", "shared");
    git(&f, &["switch", "trunk"]);
    commit(&f, "shared", "upstream");
    git(&f, &["switch", "topic"]);
    f.wrap_git(
        r#"if [ "$1 $2" = "ls-files --unmerged" ] || [ "$1 $2 ${3-}" = "--no-literal-pathspecs ls-files --unmerged" ]; then
    echo 'verification unavailable' >&2
    exit 1
fi"#,
    );

    let error = f.terminal_error(&["restack"]);

    assert_stop(&error, 31, 0, 0, "topic onto trunk");
    assert!(!error.contains("verification unavailable"));
}

#[test]
#[cfg(unix)]
fn color_verifies_successive_conflicts_outside_the_current_directory() {
    use std::os::unix::ffi::OsStrExt;
    let mut f = setup();
    let path = f
        .root
        .join("repo")
        .join(std::ffi::OsStr::from_bytes(b"bad-\xff"));
    let commit_bytes = |text| {
        fs::write(&path, text).unwrap();
        git(&f, &["add", "--", "bad-*"]);
        git(&f, &["commit", "-m", text]);
    };
    layer(&f, "topic", "shared");
    let first = oid(&f, "topic");
    commit_bytes("second");
    let second = oid(&f, "topic");
    git(&f, &["switch", "trunk"]);
    commit(&f, "shared", "upstream");
    commit_bytes("different");
    git(&f, &["switch", "topic"]);
    f.wrap_git(
        r#"case "$1 $2 ${3-}" in
    'rev-parse --verify '*|'ls-files --unmerged '*|'--no-literal-pathspecs ls-files --unmerged') echo "$*" >> "$HOME/calls";;
esac"#,
    );
    let run = |args: &[&str]| {
        f.terminal_command(Some(super::Terminal::Stderr))
            .current_dir(f.root.join("repo/target"))
            .env("TERM", "xterm")
            .args(args)
            .output()
            .unwrap()
    };
    let check = |action, expected: &str| {
        let out = run(&[action, "-q"]);

        assert_eq!(out.status.code(), Some(1));
        assert!(out.stdout.is_empty());
        let error = String::from_utf8_lossy(&out.stderr);
        assert_stop(&error, 33, 0, 0, "topic onto trunk");
        assert_eq!(oid(&f, "REBASE_HEAD"), expected);
    };

    check("restack", &first);
    check("continue", &first);
    resolve(&f, "shared");
    check("continue", &second);
    let calls = f.home.join("calls");
    fs::write(&calls, "").unwrap();
    assert_eq!(run(&["continue", "--no-color"]).status.code(), Some(1));
    fs::write(path, "resolved").unwrap();
    git(&f, &["add", "--", "bad-*"]);
    let done = run(&["continue"]);

    assert!(done.status.success(), "{done:?}");
    let trace = fs::read_to_string(calls).unwrap();
    assert!(
        !trace.contains("REBASE_HEAD") && !trace.contains("ls-files --unmerged"),
        "{trace}"
    );
    assert_boundary(&f, "topic", "trunk");
}

#[test]
fn refuses_recovery_if_parent_moved_during_conflict() {
    let f = conflict(false);
    git(&f, &["branch", "-f", "b", "a"]);
    let status = git(&f, &["status"]);

    for action in ["continue", "abort"] {
        assert!(reject(&f, &[action]).contains("git status"));
        assert_eq!(git(&f, &["status"]), status);
    }
}

#[test]
fn rerun_records_a_reachable_cutoff_after_manual_completion() {
    let f = setup();
    layer(&f, "alpha", "shared");
    git(&f, &["switch", "trunk"]);
    commit(&f, "shared", "advance");
    reject(&f, &["restack", "--stack", "alpha"]);
    resolve(&f, "shared");
    git(&f, &["-c", "core.editor=true", "rebase", "--continue"]);
    let tip = oid(&f, "alpha");

    assert!(reject(&f, &["continue"]).contains("bs restack"));
    bs(&f, &["restack"]);

    assert_eq!(oid(&f, "alpha"), tip);
    assert_boundary(&f, "alpha", "trunk");
    assert!(!bs(&f, &["ls", "--long"]).contains("advance"));
}

#[test]
fn replays_selected_layers_and_keeps_other_refs() {
    let f = setup();
    layer(&f, "other", "other");
    git(&f, &["switch", "trunk"]);
    layer(&f, "alpha", "one");
    git(&f, &["branch", "anchor"]);
    commit(&f, "two", "second");
    layer(&f, "beta", "three");
    git(&f, &["commit", "--allow-empty", "-m", "intentional"]);
    bs(&f, &["create", "empty", "--no-interactive"]);
    git(&f, &["config", "rebase.updateRefs", "true"]);
    git(&f, &["switch", "trunk"]);
    commit(&f, "base", "advance");
    let untouched = oid(&f, "other");
    let anchor = oid(&f, "anchor");
    git(&f, &["switch", "beta"]);

    bs(&f, &["restack"]);

    assert_eq!(git(&f, &["branch", "--show-current"]), "beta");
    assert_eq!(
        git(&f, &["log", "--format=%s", "trunk..empty"]),
        "intentional\nbeta\nsecond\nalpha"
    );
    assert_eq!(
        git(&f, &["ls-tree", "--name-only", "empty"]),
        "base\none\nthree\ntwo"
    );
    assert_eq!(oid(&f, "empty"), oid(&f, "beta"));
    assert_eq!(oid(&f, "other"), untouched);
    assert_eq!(oid(&f, "anchor"), anchor);
    for (child, parent) in [("alpha", "trunk"), ("beta", "alpha"), ("empty", "beta")] {
        assert_boundary(&f, child, parent);
    }
    let listing = bs(&f, &["ls", "--long"]);
    let detail = |rev: &str| git(&f, &["show", "-s", "--format=%h %s", rev]);
    let mut lines = listing.lines();
    for suffix in [
        " beta",
        &detail("beta"),
        &detail("beta^"),
        " alpha",
        &detail("alpha"),
        &detail("alpha^"),
    ] {
        assert!(lines.any(|line| line.ends_with(suffix)), "{listing}");
    }
    assert!(!listing.contains("advance"));
    let refs = git(&f, &["show-ref"]);
    assert!(bs(&f, &["restack"]).contains("up to date"));
    assert_eq!(git(&f, &["show-ref"]), refs);
    assert_local(&f);
}

#[test]
fn help_is_available_without_git() {
    let f = Fixture::new();
    for command in ["restack", "continue", "abort"] {
        let output = f.run_butter_without_git(&f.root, &[command, "--help"]);
        assert!(output.status.success());
        assert!(String::from_utf8_lossy(&output.stdout).contains(command));
    }
}

#[test]
fn stops_before_overwriting_local_files_in_destination_or_intermediate_commit() {
    let f = setup();
    layer(&f, "alpha", "one");
    commit(&f, "target/temp", "temporary");
    git(&f, &["rm", "target/temp"]);
    git(&f, &["commit", "-m", "remove temporary"]);
    git(&f, &["switch", "trunk"]);
    commit(&f, "target/incoming", "upstream");
    git(&f, &["switch", "alpha"]);
    let tip = oid(&f, "alpha");

    for path in ["target/incoming", "target/temp"] {
        let local = f.root.join("repo").join(path);
        fs::create_dir(&local).unwrap();
        fs::write(local.join("valuable"), "mine").unwrap();

        let error = reject(&f, &["restack"]);

        assert!(error.contains(path), "{error}");
        assert_eq!(fs::read(local.join("valuable")).unwrap(), b"mine");
        assert_eq!(oid(&f, "alpha"), tip);
        fs::remove_dir_all(local).unwrap();
    }
}

#[test]
fn protects_new_files_on_continue_and_abort() {
    let f = setup();
    layer(&f, "alpha", "shared");
    commit(&f, "target/later", "later");
    git(&f, &["switch", "trunk"]);
    commit(&f, "shared", "upstream");
    reject(&f, &["restack", "--stack", "alpha"]);
    resolve(&f, "shared");
    let path = f.root.join("repo/target/later");
    fs::write(&path, "new local").unwrap();

    for action in ["abort", "continue"] {
        assert!(reject(&f, &[action]).contains("target/later"));
        assert_eq!(fs::read(&path).unwrap(), b"new local");
    }
    fs::remove_file(path).unwrap();
    bs(&f, &["abort"]);
    assert_eq!(git(&f, &["branch", "--show-current"]), "trunk");
    assert_local(&f);
}

#[test]
fn refuses_dirty_work_and_unrelated_rebase() {
    let f = setup();
    layer(&f, "alpha", "shared");
    git(&f, &["switch", "trunk"]);
    commit(&f, "shared", "upstream");
    let repo = f.root.join("repo");
    fs::write(repo.join("shared"), "ours").unwrap();

    assert!(reject(&f, &["restack", "--stack", "alpha"]).contains("commit"));
    assert_eq!(fs::read(repo.join("shared")).unwrap(), b"ours");
    git(&f, &["restore", "shared"]);
    git(&f, &["switch", "alpha"]);
    assert!(
        !f.run_git_output(&repo, &["rebase", "trunk"])
            .status
            .success()
    );
    let status = git(&f, &["status"]);
    for action in ["restack", "continue", "abort"] {
        assert!(reject(&f, &[action]).contains("git status"));
        assert_eq!(git(&f, &["status"]), status);
    }
}

#[test]
fn occupied_layer_interrupts_run_and_restarts_after_completed_boundary() {
    let f = setup();
    layer(&f, "alpha", "one");
    layer(&f, "beta", "two");
    git(&f, &["switch", "trunk"]);
    commit(&f, "base", "advance");
    git(&f, &["worktree", "add", "../linked", "beta"]);
    let beta = oid(&f, "beta");

    let stop = f.run_butter(&f.root.join("repo"), &["restack", "--stack", "alpha"]);

    assert!(!stop.status.success());
    assert!(String::from_utf8_lossy(&stop.stderr).contains("linked"));
    assert!(String::from_utf8_lossy(&stop.stdout).contains("restacked alpha"));
    assert_boundary(&f, "alpha", "trunk");
    assert_eq!(oid(&f, "beta"), beta);
    let alpha = oid(&f, "alpha");
    git(&f, &["worktree", "remove", "../linked"]);
    bs(&f, &["restack"]);
    assert_eq!(oid(&f, "beta^"), alpha);
    assert_boundary(&f, "beta", "alpha");
}

#[test]
fn rerun_saves_reachable_boundary_after_metadata_write_failure() {
    let f = setup();
    layer(&f, "alpha", "one");
    git(&f, &["switch", "trunk"]);
    commit(&f, "base", "advance");
    let lock = f.root.join("repo/.git/butter-stacks.lock");
    fs::create_dir(&lock).unwrap();

    let error = reject(&f, &["restack", "--stack", "alpha"]);

    assert!(error.contains("bs restack") && error.contains("not saved"));
    assert_eq!(oid(&f, "alpha^"), oid(&f, "trunk"));
    let tip = oid(&f, "alpha");
    fs::remove_dir(lock).unwrap();
    bs(&f, &["restack"]);
    assert_eq!(oid(&f, "alpha"), tip);
    assert_boundary(&f, "alpha", "trunk");
}

#[test]
fn uses_saved_cutoff_after_parent_amendment_from_trunk() {
    let f = setup();
    layer(&f, "alpha", "one");
    layer(&f, "beta", "two");
    git(&f, &["switch", "alpha"]);
    fs::write(f.root.join("repo/one"), "new").unwrap();
    git(&f, &["commit", "-am", "amended", "--amend"]);
    let parent = oid(&f, "alpha");
    assert!(reject(&f, &["restack", "--stack", "alpha"]).contains("trunk"));
    git(&f, &["switch", "trunk"]);
    assert!(reject(&f, &["restack"]).contains("--stack"));
    assert!(reject(&f, &["restack", "--stack", "beta"]).contains("root"));

    bs(&f, &["restack", "--stack", "alpha"]);

    assert_eq!(git(&f, &["branch", "--show-current"]), "trunk");
    assert_eq!(oid(&f, "beta^"), parent);
    assert_eq!(git(&f, &["show", "beta:one"]), "new");
    assert_boundary(&f, "beta", "alpha");
    git(&f, &["branch", "-f", "beta", "trunk"]);
    assert!(reject(&f, &["restack", "--stack", "alpha"]).contains("track --refresh"));
}

fn directory_move(pause: bool) -> Fixture {
    let f = setup();
    fs::create_dir(f.root.join("repo/old")).unwrap();
    commit(&f, "old/file", "base");
    bs(&f, &["create", "topic", "--no-interactive"]);
    if pause {
        commit(&f, "shared", "child");
    }
    commit(&f, "old/newfile", "topic");
    git(&f, &["switch", "trunk"]);
    git(&f, &["mv", "old", "target/moved"]);
    git(&f, &["commit", "-m", "move directory"]);
    if pause {
        commit(&f, "shared", "parent");
    }
    git(&f, &["switch", "topic"]);
    f
}

#[test]
fn protects_ignored_destination_of_directory_move_before_rebase() {
    let f = directory_move(false);
    let dir = f.root.join("repo/target/moved");
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("newfile");
    fs::write(&path, "mine").unwrap();

    let error = reject(&f, &["restack"]);

    assert_eq!(fs::read(&path).unwrap(), b"mine");
    assert!(error.contains("target/moved/newfile"));
    assert_eq!(git(&f, &["branch", "--show-current"]), "topic");
    fs::remove_file(path).unwrap();
    assert!(reject(&f, &["restack"]).contains("bs continue"));
    assert!(git(&f, &["status", "--porcelain"]).contains("UA target/moved/newfile"));
}

#[test]
fn protects_ignored_destination_of_directory_move_on_continue() {
    let f = directory_move(true);
    assert!(reject(&f, &["restack"]).contains("bs continue"));
    resolve(&f, "shared");
    let path = f.root.join("repo/target/moved/newfile");
    fs::write(&path, "mine").unwrap();

    let error = reject(&f, &["continue"]);

    assert_eq!(fs::read(&path).unwrap(), b"mine");
    assert!(error.contains("target/moved/newfile"));
    fs::remove_file(path).unwrap();
    assert!(reject(&f, &["continue"]).contains("bs abort"));
    bs(&f, &["abort"]);
    assert_local(&f);
}

#[test]
fn protects_relocated_upstream_addition_when_child_moves_directory() {
    let f = setup();
    fs::create_dir(f.root.join("repo/old")).unwrap();
    commit(&f, "old/file", "base");
    bs(&f, &["create", "topic", "--no-interactive"]);
    git(&f, &["mv", "old", "target/moved"]);
    git(&f, &["commit", "-m", "move directory"]);
    git(&f, &["switch", "trunk"]);
    commit(&f, "old/newfile", "upstream");
    git(&f, &["switch", "topic"]);
    git(&f, &["config", "merge.directoryRenames", "true"]);
    let path = f.root.join("repo/target/moved/newfile");
    fs::write(&path, "mine").unwrap();

    let error = reject(&f, &["restack"]);

    assert!(error.contains("target/moved/newfile"));
    assert_eq!(fs::read(&path).unwrap(), b"mine");
    fs::remove_file(&path).unwrap();
    bs(&f, &["restack"]);
    assert_eq!(fs::read(path).unwrap(), b"upstream");
    assert_local(&f);
}

fn assert_blocked_move(f: &Fixture, action: &str, blocker: &str) {
    let path = f.root.join("repo").join(blocker);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, "mine").unwrap();
    git(f, &["check-ignore", blocker]);
    let progress = || {
        (
            git(f, &["show-ref", "--head"]),
            git(f, &["status", "--porcelain"]),
            git(f, &["ls-files", "--stage"]),
            fs::read(f.root.join("repo/.git/butter-stacks")).unwrap(),
        )
    };
    let before = progress();

    let output = f.run_butter(&f.root.join("repo"), &[action]);

    assert_eq!(fs::read(&path).unwrap(), b"mine");
    assert!(!output.status.success());
    let error = String::from_utf8(output.stderr).unwrap();
    assert!(
        error.contains(blocker) && error.contains("move local files"),
        "{error}"
    );
    assert_eq!(progress(), before);
    fs::remove_file(path).unwrap();
}

#[test]
fn protects_nested_move_with_the_same_directory_name() {
    let f = setup();
    let repo = f.root.join("repo");
    fs::write(repo.join(".git/info/exclude"), "target/\napps/\n").unwrap();
    fs::create_dir(repo.join("pkg")).unwrap();
    commit(&f, "pkg/file", "base");
    layer(&f, "topic", "pkg/newfile");
    git(&f, &["switch", "trunk"]);
    fs::create_dir(repo.join("apps")).unwrap();
    git(&f, &["mv", "pkg", "apps/pkg"]);
    git(&f, &["commit", "-m", "nest package"]);
    git(&f, &["switch", "topic"]);

    assert_blocked_move(&f, "restack", "apps/pkg/newfile");

    assert!(reject(&f, &["restack"]).contains("bs continue"));
    assert!(git(&f, &["status", "--porcelain"]).contains("UA apps/pkg/newfile"));
    bs(&f, &["abort"]);
    assert_local(&f);
}

fn successive_moves() -> Fixture {
    let f = setup();
    fs::create_dir(f.root.join("repo/old")).unwrap();
    commit(&f, "old/file", "base");
    bs(&f, &["create", "topic", "--no-interactive"]);
    for (from, to) in [("old", "middle"), ("middle", "target/moved")] {
        git(&f, &["mv", from, to]);
        git(&f, &["commit", "-m", to]);
    }
    git(&f, &["switch", "trunk"]);
    commit(&f, "old/newfile", "upstream");
    git(&f, &["switch", "topic"]);
    f
}

#[test]
fn protects_final_destination_across_two_automatic_moves() {
    let f = successive_moves();
    git(&f, &["config", "merge.directoryRenames", "true"]);

    assert_blocked_move(&f, "restack", "target/moved/newfile");

    bs(&f, &["restack"]);
    assert_eq!(git(&f, &["show", "topic:target/moved/newfile"]), "upstream");
    assert_boundary(&f, "topic", "trunk");
    assert_local(&f);
}

#[test]
fn protects_files_created_after_the_first_move_conflicts() {
    let f = successive_moves();
    assert!(reject(&f, &["restack"]).contains("bs continue"));
    assert!(git(&f, &["status", "--porcelain"]).contains("AU middle/newfile"));
    git(&f, &["add", "middle/newfile"]);

    assert_blocked_move(&f, "continue", "target/moved/newfile");

    assert!(reject(&f, &["continue"]).contains("bs continue"));
    assert!(git(&f, &["status", "--porcelain"]).contains("AU target/moved/newfile"));
    git(&f, &["add", "-f", "target/moved/newfile"]);
    bs(&f, &["continue"]);
    assert_eq!(git(&f, &["show", "topic:target/moved/newfile"]), "upstream");
    assert_local(&f);
}

#[test]
fn protects_a_destination_known_only_from_the_staged_resolution() {
    let f = successive_moves();
    reject(&f, &["restack"]);
    git(&f, &["add", "middle/newfile"]);
    git(&f, &["mv", "middle/newfile", "middle/resolved"]);

    assert_blocked_move(&f, "continue", "target/moved/resolved");

    assert!(reject(&f, &["continue"]).contains("bs continue"));
    assert!(git(&f, &["status", "--porcelain"]).contains("AU target/moved/resolved"));
    git(&f, &["add", "-f", "target/moved/resolved"]);
    bs(&f, &["continue"]);
    assert_eq!(
        git(&f, &["show", "topic:target/moved/resolved"]),
        "upstream"
    );
    assert_local(&f);
}

#[test]
fn protects_a_directory_moved_by_a_staged_resolution() {
    let f = setup();
    fs::create_dir(f.root.join("repo/pkg")).unwrap();
    commit(&f, "pkg/file", "base");
    layer(&f, "topic", "shared");
    commit(&f, "pkg/newfile", "topic file");
    git(&f, &["switch", "trunk"]);
    commit(&f, "shared", "parent");
    reject(&f, &["restack", "--stack", "topic"]);
    resolve(&f, "shared");
    git(&f, &["mv", "pkg", "target/moved"]);

    assert_blocked_move(&f, "continue", "target/moved/newfile");

    assert!(reject(&f, &["continue"]).contains("bs continue"));
    assert!(git(&f, &["status", "--porcelain"]).contains("UA target/moved/newfile"));
    git(&f, &["add", "-f", "target/moved/newfile"]);
    bs(&f, &["continue"]);
    assert_eq!(
        git(&f, &["show", "topic:target/moved/newfile"]),
        "topic file"
    );
    assert_local(&f);
}

#[test]
fn aborts_real_conflict_at_renamed_path() {
    let f = setup();
    let body = "unchanged\n".repeat(30);
    commit(&f, "shared", &format!("base\n{body}"));
    bs(&f, &["create", "topic", "--no-interactive"]);
    commit(&f, "shared", &format!("child\n{body}"));
    git(&f, &["switch", "trunk"]);
    git(&f, &["mv", "shared", "renamed"]);
    commit(&f, "renamed", &format!("parent\n{body}"));
    let refs = git(&f, &["show-ref"]);
    reject(&f, &["restack", "--stack", "topic"]);
    assert!(git(&f, &["status", "--porcelain"]).contains("UU renamed"));

    bs(&f, &["abort"]);

    assert_eq!(git(&f, &["branch", "--show-current"]), "trunk");
    assert_eq!(git(&f, &["show-ref"]), refs);
    assert_local(&f);
}

#[test]
fn abort_preserves_post_pause_edit_to_initially_clean_patch_path() {
    let f = setup();
    commit(&f, "auxiliary", "original");
    bs(&f, &["create", "topic", "--no-interactive"]);
    let auxiliary = f.root.join("repo/auxiliary");
    for (branch, text) in [("topic", "child"), ("trunk", "parent")] {
        git(&f, &["switch", branch]);
        fs::write(&auxiliary, "same").unwrap();
        git(&f, &["add", "auxiliary"]);
        commit(&f, "shared", text);
    }
    reject(&f, &["restack", "--stack", "topic"]);
    assert!(!git(&f, &["status", "--porcelain"]).contains("auxiliary"));
    fs::write(&auxiliary, "mine").unwrap();
    reject(&f, &["continue"]);

    let error = reject(&f, &["abort"]);

    assert_eq!(fs::read(&auxiliary).unwrap(), b"mine");
    assert!(error.contains("auxiliary"));
    git(&f, &["add", "auxiliary"]);
    assert!(reject(&f, &["abort"]).contains("auxiliary"));
}

#[test]
fn repairs_a_reachable_boundary_across_an_inherited_merge() {
    let f = setup();
    layer(&f, "topic", "shared");
    git(&f, &["switch", "-c", "side", "trunk"]);
    commit(&f, "shared", "upstream");
    git(&f, &["switch", "trunk"]);
    git(&f, &["merge", "--no-ff", "--no-edit", "side"]);
    reject(&f, &["restack", "--stack", "topic"]);
    resolve(&f, "shared");
    git(&f, &["-c", "core.editor=true", "rebase", "--continue"]);
    let tip = oid(&f, "topic");

    bs(&f, &["restack"]);

    assert_eq!(oid(&f, "topic"), tip);
    assert_boundary(&f, "topic", "trunk");
    assert!(!bs(&f, &["ls", "--long"]).contains("upstream"));
}

#[test]
fn quotes_stale_repair_command_and_lists_restack_as_stack_selector() {
    let f = setup();
    layer(&f, "alpha", "one");
    layer(&f, "topic$var", "two");
    git(&f, &["reset", "--hard", "trunk"]);

    let error = reject(&f, &["restack"]);

    assert!(error.contains("bs track --refresh 'topic$var'"), "{error}");
    assert!(reject(&f, &["down", "--stack", "alpha"]).contains("restack"));
}
