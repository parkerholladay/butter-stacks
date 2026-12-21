use super::harness::{bs, get_navigation_snapshot, git, install_executable, oid, reject, setup};
use std::fs;

#[test]
fn skips_only_requested_commit_checks_and_never_runs_hooks_in_preview() {
    let f = setup();
    let repo = f.root.join("repo");
    let hooks = repo.join(".git/hooks");
    let log = repo.join(".git/hook-log");
    for hook in ["pre-commit", "commit-msg"] {
        install_executable(
            &hooks.join(hook),
            &format!("#!/bin/sh\necho {hook} >> .git/hook-log\nexit 1\n"),
            0o700,
        );
    }
    install_executable(
        &hooks.join("prepare-commit-msg"),
        "#!/bin/sh\necho prepare >> .git/hook-log\n",
        0o700,
    );

    let retry = |args: &[&str], subject: &str, parent: &str, hook: &str| {
        let expected_parent = oid(&f, parent);
        reject(&f, args);
        let blocked = fs::read_to_string(&log).unwrap();
        assert_eq!(blocked.lines().last(), Some(hook), "{args:?}");
        fs::remove_file(&log).unwrap();
        let before = get_navigation_snapshot(&f, &repo);

        bs(&f, &[args, &["--no-verify", "--dry-run"]].concat());

        assert_eq!(get_navigation_snapshot(&f, &repo), before);
        assert!(!log.exists());

        bs(&f, &[args, &["--no-verify"]].concat());

        assert_eq!(fs::read_to_string(&log).unwrap(), "prepare\n");
        fs::remove_file(&log).unwrap();
        assert_eq!(git(&f, &["log", "-1", "--format=%s"]), subject);
        assert_eq!(oid(&f, "web^"), expected_parent);
    };

    fs::write(repo.join("page"), "first").unwrap();
    retry(
        &["create", "web", "-am", "first"],
        "first",
        "trunk",
        "pre-commit",
    );
    fs::remove_file(hooks.join("pre-commit")).unwrap();
    retry(
        &["modify", "-m", "amended"],
        "amended",
        "trunk",
        "commit-msg",
    );
    fs::write(repo.join("page"), "second").unwrap();
    retry(
        &["modify", "-cam", "second"],
        "second",
        "HEAD",
        "commit-msg",
    );
    retry(&["squash", "-n"], "amended", "trunk", "commit-msg");

    let before = get_navigation_snapshot(&f, &repo);
    let error = reject(&f, &["squash", "--no-verify", "--dry-run"]);
    assert!(error.contains("two"), "{error}");
    assert_eq!(get_navigation_snapshot(&f, &repo), before);
    bs(&f, &["create", "--no-verify", "--", "help"]);
    assert_eq!(oid(&f, "help"), oid(&f, "web"));
    assert!(!log.exists());
}

#[test]
fn rejects_duplicates_and_unsupported_contexts() {
    let f = setup();

    for (args, problem) in [
        (
            "create web --no-verify --no-verify",
            "unknown create option",
        ),
        ("modify --no-verify --no-verify", "duplicate --no-verify"),
        (
            "squash --no-verify --no-verify",
            "unexpected squash argument",
        ),
        ("submit --no-verify --no-verify", "Usage: bs submit"),
        ("--no-verify create web", "unknown command"),
        ("track --no-verify -- web", "unknown track option"),
        ("restack --no-verify", "invalid arguments"),
    ] {
        let error = reject(&f, &args.split_whitespace().collect::<Vec<_>>());

        assert!(error.contains(problem), "{args}: {error}");
    }
}
