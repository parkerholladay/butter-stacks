use super::harness::{self, Fixture, commit_empty};
#[cfg(unix)]
use super::harness::{Terminal, install_executable};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

fn snapshot(dir: &Path) -> BTreeMap<PathBuf, (Vec<u8>, Option<std::time::SystemTime>)> {
    let mut files = BTreeMap::new();
    for entry in fs::read_dir(dir).unwrap() {
        let entry = entry.unwrap();
        let path = entry.path();
        if entry.file_type().unwrap().is_dir() {
            files.extend(snapshot(&path));
            files.insert(path, (Vec::new(), None));
        } else {
            let modified = entry.metadata().unwrap().modified().unwrap();
            files.insert(path.clone(), (fs::read(path).unwrap(), Some(modified)));
        }
    }
    files
}

pub(super) fn check(
    fixture: &Fixture,
    checkout: &Path,
    args: &[&str],
    should_succeed: bool,
) -> String {
    let output = check_output(fixture, checkout, args, should_succeed);
    String::from_utf8_lossy(&output.stderr).into_owned()
}

pub(super) fn check_preview(fixture: &Fixture, checkout: &Path, args: &[&str]) -> String {
    let output = check_output(fixture, checkout, args, true);
    String::from_utf8(output.stdout).unwrap()
}

fn check_output(
    fixture: &Fixture,
    checkout: &Path,
    args: &[&str],
    should_succeed: bool,
) -> std::process::Output {
    let before = snapshot(&fixture.root);

    let output = fixture.run_butter(checkout, args);

    let after = snapshot(&fixture.root);
    for path in before.keys().chain(after.keys()) {
        assert_eq!(before.get(path), after.get(path), "{args:?}: {path:?}");
    }
    assert_eq!(
        output.status.success(),
        should_succeed,
        "{args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    if should_succeed {
        assert!(!output.stdout.is_empty(), "{args:?}");
    } else {
        assert!(!output.stderr.is_empty(), "{args:?}");
    }
    output
}

fn age(path: &Path) {
    fs::File::open(path)
        .unwrap()
        .set_modified(std::time::UNIX_EPOCH)
        .unwrap();
}

fn split_index(f: &Fixture, repo: &Path) {
    f.run_git(repo, &["update-index", "--split-index"]);
    let output = f.run_git(repo, &["rev-parse", "--shared-index-path"]);
    age(&repo.join(String::from_utf8(output.stdout).unwrap().trim_end()));
}

fn moving_stack() -> Fixture {
    let f = harness::setup();
    let repo = f.root.join("repo");
    harness::git(&f, &["config", "maintenance.auto", "false"]);
    fs::write(repo.join("tracked"), "same").unwrap();
    harness::git(&f, &["add", "tracked"]);
    commit_empty(&f, &repo, "tracked");
    harness::add_layer(&f, "topic", "trunk");
    harness::git(&f, &["switch", "trunk"]);
    commit_empty(&f, &repo, "trunk moved");
    f.run_git(&f.root, &["clone", "repo", "remote"]);
    f.run_git(
        &f.root.join("remote"),
        &["config", "maintenance.auto", "false"],
    );
    commit_empty(&f, &f.root.join("remote"), "upstream moved");
    harness::git(&f, &["remote", "add", "origin", "../remote"]);
    harness::git(&f, &["switch", "topic"]);
    fs::write(repo.join("local"), "untracked").unwrap();
    f
}

#[test]
#[cfg(unix)]
fn color_marks_preview_actions_without_changing_data_or_state() {
    let f = moving_stack();
    harness::git(&f, &["branch", "api", "trunk"]);
    let before = snapshot(&f.root);

    for (args, labels) in [
        (
            &["create", "child", "-a"][..],
            &[
                "Would stage",
                "Would create and switch to",
                "Would commit",
                "Would track",
            ][..],
        ),
        (&["track", "api", "--parent", "trunk"], &["Would track"]),
        (&["untrack", "topic"], &["Would untrack"]),
        (&["restack"], &["Dry run", "Would replay"]),
        (&["sync"], &["Dry run", "Would fast-forward"]),
    ] {
        let args = [args, &["--dry-run", "-q", "--no-interactive"]].concat();

        let (colored, _) = f.assert_color_parity(Terminal::Stdout(120), &args, true);

        for label in labels {
            assert!(
                colored.contains(&format!("\x1b[1m{label}\x1b[0m")),
                "{args:?}: {colored:?}"
            );
        }
        assert_eq!(snapshot(&f.root), before, "{args:?}");
    }
}

#[test]
fn create_short_cluster_previews_match_split_flags_without_writes() {
    let f = harness::setup();
    fs::write(f.root.join("repo/new"), "new").unwrap();
    let before = snapshot(&f.root);

    let split = harness::bs(&f, &["create", "api", "-a", "-m", "Add API", "--dry-run"]);
    assert_eq!(snapshot(&f.root), before);
    let clustered = harness::bs(&f, &["create", "api", "-am", "Add API", "--dry-run"]);

    assert_eq!(clustered, split);
    assert_eq!(snapshot(&f.root), before);
}

#[test]
fn create_short_cluster_rejects_invalid_arguments_before_mutation() {
    let f = harness::setup();
    let repo = f.root.join("repo");
    fs::write(repo.join("new"), "new").unwrap();
    for (args, diagnostic) in [
        (&["-"][..], "unknown create option"),
        (&["-ah"], "unknown create option"),
        (&["-au"], "mutually exclusive"),
        (&["--update", "-um", "msg"], "mutually exclusive"),
        (&["-am", "msg", "-u"], "mutually exclusive"),
        (&["-m", "one", "-am", "two"], "only one -m"),
        (&["-um"], "missing value for -m"),
        (&["-am", "--dry-run"], "missing value for -m"),
        (&["-ma", "msg"], "unknown create option"),
        (&["-amAttached"], "unknown create option"),
    ] {
        let command = [&["create", "api"][..], args].concat();

        let error = check(&f, &repo, &command, false);

        assert!(error.contains(diagnostic), "{command:?}: {error}");
    }
}

#[test]
fn moving_previews_preserve_split_index_even_during_collision_checks() {
    let f = moving_stack();
    let repo = f.root.join("repo");
    split_index(&f, &repo);

    for command in ["restack", "sync"] {
        check(&f, &repo, &[command, "--dry-run"], true);
    }
    fs::write(repo.join("tracked"), "dirty").unwrap();
    for command in ["restack", "sync"] {
        assert!(check(&f, &repo, &[command, "--dry-run"], false).contains("tracked changes"));
    }
}

#[cfg(unix)]
#[test]
fn restack_compares_raw_checkout_paths_without_utf8_conversion() {
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt};
    let f = moving_stack();
    let repo = f.root.join("repo");
    harness::git(&f, &["switch", "trunk"]);
    let path = repo.join(OsStr::from_bytes(b"local-\xff"));
    fs::write(&path, "incoming").unwrap();
    f.run_git_raw(&repo, &[OsStr::new("add"), path.as_os_str()]);
    commit_empty(&f, &repo, "incoming");
    harness::git(&f, &["switch", "topic"]);
    fs::write(repo.join(OsStr::from_bytes(b"local-\xfe")), "unrelated").unwrap();

    check(&f, &repo, &["restack", "--dry-run"], true);
    fs::write(&path, "obstructed").unwrap();
    let error = check(&f, &repo, &["restack", "--dry-run"], false);

    assert!(error.contains("collision"), "{error}");
}

#[cfg(unix)]
#[test]
fn moving_previews_never_invoke_fsmonitor_or_external_filters() {
    let f = moving_stack();
    let repo = f.root.join("repo");
    let monitor = f.root.join("monitor");
    install_executable(&monitor, "#!/bin/sh\ntouch monitor-ran\n", 0o755);
    harness::git(&f, &["config", "core.fsmonitor", monitor.to_str().unwrap()]);
    harness::git(
        &f,
        &["config", "filter.side.clean", "touch filter-ran; cat"],
    );
    age(&repo.join("tracked"));
    for command in ["restack", "sync"] {
        check(&f, &repo, &[command, "--dry-run"], true);
    }
    fs::write(repo.join(".git/info/attributes"), "tracked filter=side\n").unwrap();
    for command in ["restack", "sync"] {
        let error = check(&f, &repo, &[command, "--dry-run"], false);
        assert!(error.contains("filter"), "{error}");
    }
}

#[test]
fn restack_checks_transient_descendant_paths_even_when_parent_will_move() {
    let f = moving_stack();
    let repo = f.root.join("repo");
    harness::add_layer(&f, "child", "topic");
    let path = repo.join("transient");
    fs::write(&path, "temporary").unwrap();
    harness::git(&f, &["add", "transient"]);
    commit_empty(&f, &repo, "add");
    harness::git(&f, &["rm", "transient"]);
    commit_empty(&f, &repo, "remove");
    fs::write(&path, "local").unwrap();

    let error = check(&f, &repo, &["restack", "--dry-run"], false);

    assert!(error.contains("collision at transient"), "{error}");
}

#[cfg(unix)]
#[test]
fn create_previews_protect_populated_submodule_indexes_and_filters() {
    let f = harness::setup();
    let repo = f.root.join("repo");
    let source = f.root.join("source");
    f.create_checkout(&source);
    harness::git(&f, &["config", "maintenance.auto", "false"]);
    fs::write(source.join("inner"), "inner").unwrap();
    f.run_git(&source, &["add", "inner"]);
    commit_empty(&f, &source, "submodule");
    harness::git(
        &f,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            "../source",
            "module",
        ],
    );
    commit_empty(&f, &repo, "populate");
    harness::git(&f, &["branch", "topic"]);
    harness::bs(&f, &["track", "topic", "--parent", "trunk"]);
    f.run_git(&f.root, &["clone", "--bare", "repo", "remote"]);
    harness::git(&f, &["remote", "add", "origin", "../remote"]);
    let module = repo.join("module");
    age(&module.join("inner"));
    fs::write(repo.join("outer"), "new").unwrap();
    let commands = [
        ["create", "child", "--dry-run", "-a"],
        ["create", "child", "--dry-run", "-u"],
        ["restack", "--stack", "topic", "--dry-run"],
        ["sync", "--stack", "topic", "--dry-run"],
    ];
    for args in &commands {
        check(&f, &repo, args, true);
    }
    f.run_git(
        &module,
        &["config", "filter.nested.clean", "touch nested-ran; cat"],
    );
    let attrs = repo.join(".git/modules/module/info/attributes");
    fs::write(&attrs, "inner filter=nested\n").unwrap();
    for args in &commands {
        let error = check(&f, &repo, args, false);
        assert!(error.contains("filter"), "{error}");
    }
    fs::remove_file(attrs).unwrap();
    split_index(&f, &module);
    check(&f, &repo, &["create", "child", "--dry-run"], true);
    for args in &commands {
        let error = check(&f, &repo, args, false);
        assert!(error.contains("split index"), "{error}");
    }
}

#[test]
fn previews_tracking_and_staging_without_writing() {
    let fixture = Fixture::new();
    let checkout = fixture.root.join("setup");
    fixture.create_checkout(&checkout);
    fixture.run_git(&checkout, &["branch", "topic"]);

    assert!(
        fixture
            .run_butter(&checkout, &["init", "trunk"])
            .status
            .success()
    );
    check(
        &fixture,
        &checkout,
        &["track", "topic", "--parent", "trunk", "--dry-run"],
        true,
    );
    fs::write(checkout.join("new"), "not yet a blob").unwrap();
    check(
        &fixture,
        &checkout,
        &["create", "new", "-a", "--dry-run"],
        true,
    );
}

#[test]
fn previews_selected_stack_without_refreshing_index_or_fetch_head() {
    let fixture = Fixture::new();
    let checkout = fixture.root.join("stack");
    fixture.create_checkout(&checkout);
    let file = checkout.join("tracked");
    fs::write(&file, "same").unwrap();
    fixture.run_git(&checkout, &["add", "tracked"]);
    commit_empty(&fixture, &checkout, "tracked file");
    fixture.run_git(&fixture.root, &["clone", "--bare", "stack", "remote"]);
    fixture.run_git(&checkout, &["remote", "add", "origin", "../remote"]);
    fixture.run_git(&checkout, &["branch", "topic"]);
    assert!(
        fixture
            .run_butter(&checkout, &["init", "trunk"])
            .status
            .success()
    );
    let tracked = fixture.run_butter(&checkout, &["track", "topic", "--parent", "trunk"]);
    assert!(tracked.status.success());
    fs::write(checkout.join(".git/FETCH_HEAD"), "previous fetch\n").unwrap();
    fs::File::open(&file)
        .unwrap()
        .set_modified(std::time::UNIX_EPOCH)
        .unwrap();

    check(
        &fixture,
        &checkout,
        &["restack", "--dry-run", "--stack", "topic"],
        true,
    );
    check(
        &fixture,
        &checkout,
        &["sync", "--stack", "topic", "--dry-run"],
        true,
    );

    fs::write(&file, "dirty").unwrap();
    for command in ["restack", "sync"] {
        check(&fixture, &checkout, &[command, "--dry-run"], false);
    }
}

#[test]
fn init_rejects_dry_run_even_when_a_branch_has_that_name() {
    let fixture = Fixture::new();
    let checkout = fixture.root.join("init");
    fixture.create_checkout(&checkout);
    fixture.run_git(&checkout, &["update-ref", "refs/heads/--dry-run", "HEAD"]);

    check(&fixture, &checkout, &["init", "--dry-run"], false);
    check(&fixture, &checkout, &["init", "--dry-run", "trunk"], false);
    check(&fixture, &checkout, &["init", "--", "--dry-run"], false);
}

#[test]
fn rejects_unsupported_and_repeated_flags_without_writing() {
    let fixture = Fixture::new();
    let checkout = fixture.root.join("flags");
    fixture.create_checkout(&checkout);

    check(&fixture, &checkout, &["--dry-run", "init", "trunk"], false);
    for command in [
        "ls",
        "up",
        "down",
        "top",
        "bottom",
        "continue",
        "abort",
        "completion",
    ] {
        check(&fixture, &checkout, &[command, "--dry-run"], false);
    }
    for command in ["track", "create", "fold", "squash", "restack", "sync"] {
        check(
            &fixture,
            &checkout,
            &[command, "--dry-run", "--dry-run"],
            false,
        );
    }
}
