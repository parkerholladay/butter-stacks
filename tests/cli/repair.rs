use super::{Fixture, commit_empty, fs, get_navigation_snapshot};

pub(super) fn setup() -> Fixture {
    let f = Fixture::new();
    f.create_checkout(&f.root.join("repo"));
    git(&f, &["config", "user.name", "Butter Tests"]);
    git(&f, &["config", "user.email", "test@example.invalid"]);
    bs(&f, &["init", "trunk"]);
    f
}

pub(super) fn git(f: &Fixture, args: &[&str]) -> String {
    String::from_utf8(f.run_git(&f.root.join("repo"), args).stdout)
        .unwrap()
        .trim_end()
        .to_owned()
}

pub(super) fn bs(f: &Fixture, args: &[&str]) -> String {
    let output = f.run_butter(&f.root.join("repo"), args);
    assert!(
        output.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

pub(super) fn add_layer(f: &Fixture, branch: &str, parent: &str) {
    git(f, &["checkout", "-b", branch, parent]);
    commit_empty(f, &f.root.join("repo"), &format!("work on {branch}"));
    bs(f, &["track", branch, "--parent", parent]);
}

pub(super) fn reject(f: &Fixture, args: &[&str]) -> String {
    let repo = f.root.join("repo");
    let before = get_navigation_snapshot(f, &repo);
    let output = f.run_butter(&repo, args);
    assert!(!output.status.success(), "{args:?}");
    assert_eq!(get_navigation_snapshot(f, &repo), before);
    String::from_utf8(output.stderr).unwrap()
}

#[test]
fn retains_child_range_after_parent_only_amendment() {
    let f = setup();
    add_layer(&f, "parent", "trunk");
    add_layer(&f, "child", "parent");
    let repo = f.root.join("repo");
    let metadata = repo.join(".git/butter-stacks");
    let before = fs::read(&metadata).unwrap();
    git(&f, &["checkout", "parent"]);
    git(
        &f,
        &["commit", "--amend", "--allow-empty", "-m", "changed parent"],
    );

    bs(&f, &["track", "--refresh"]);
    bs(&f, &["track", "child", "--parent", "parent"]);

    assert_eq!(fs::read(metadata).unwrap(), before);
    let listing = bs(&f, &["ls", "--long"]);
    assert!(listing.contains("work on child"));
    assert!(listing.contains("changed parent"));
    assert!(!listing.contains("work on parent"));
}

#[test]
fn refreshes_only_the_selected_stack_after_native_autosquash() {
    let f = setup();
    let repo = f.root.join("repo");
    add_layer(&f, "healthy", "trunk");
    add_layer(&f, "other", "trunk");
    add_layer(&f, "other-tip", "other");
    add_layer(&f, "base", "trunk");
    add_layer(&f, "middle", "base");
    add_layer(&f, "tip", "middle");
    fs::write(repo.join("fix"), "fixup").unwrap();
    git(&f, &["add", "fix"]);
    git(&f, &["commit", "--fixup=base"]);
    git(
        &f,
        &[
            "-c",
            "sequence.editor=true",
            "rebase",
            "-i",
            "--autosquash",
            "--update-refs",
            "trunk",
        ],
    );
    git(&f, &["branch", "-f", "other-tip", "trunk"]);
    fs::write(repo.join("fix"), "staged").unwrap();
    git(&f, &["add", "fix"]);
    fs::write(repo.join("fix"), "dirty").unwrap();
    fs::write(repo.join("untracked"), "untouched").unwrap();
    let mut expected = get_navigation_snapshot(&f, &repo);

    for args in [&["ls"][..], &["ls", "--long"]] {
        let output = f.run_butter(&repo, args);
        let rows = String::from_utf8(output.stdout).unwrap();
        let errors = String::from_utf8(output.stderr).unwrap();
        assert!(!output.status.success());
        for branch in ["middle", "tip", "other-tip"] {
            assert!(
                rows.lines()
                    .any(|line| line.ends_with(&format!(" {branch}"))),
                "{rows}"
            );
            assert!(!rows.contains(&format!("work on {branch}")));
        }
        for (affected, target) in [("tip, middle", "tip"), ("other-tip", "other-tip")] {
            let advice = format!("cutoff for {affected}; run bs track --refresh '{target}'");
            assert!(
                errors.lines().any(|line| line.ends_with(&advice)),
                "{errors}"
            );
        }
        assert_eq!(errors.matches("bs track --refresh").count(), 2);
        if args.len() == 2 {
            assert!(rows.contains("work on healthy"));
            assert!(rows.contains("work on base"));
        }
        assert_eq!(get_navigation_snapshot(&f, &repo), expected);
    }

    git(&f, &["checkout", "middle"]);
    expected = get_navigation_snapshot(&f, &repo);
    let mut metadata = String::from_utf8(expected.metadata).unwrap();
    for (child, parent) in [("middle", "base"), ("tip", "middle")] {
        let row = metadata
            .lines()
            .find(|line| line.starts_with(&format!("refs/heads/{child}\t")))
            .unwrap();
        metadata = metadata.replace(
            row,
            &format!(
                "refs/heads/{child}\trefs/heads/{parent}\t{}",
                git(&f, &["rev-parse", parent])
            ),
        );
    }
    expected.metadata = metadata.into_bytes();
    bs(&f, &["track", "--refresh"]);
    assert_eq!(get_navigation_snapshot(&f, &repo), expected);
    let lock = repo.join(".git/butter-stacks.lock");
    fs::create_dir(&lock).unwrap();
    bs(&f, &["track", "--refresh", "tip"]);
    fs::remove_dir(lock).unwrap();
    assert_eq!(get_navigation_snapshot(&f, &repo), expected);
    assert_eq!(
        fs::read_to_string(repo.join("untracked")).unwrap(),
        "untouched"
    );
    assert_eq!(reject(&f, &["ls"]).matches("bs track --refresh").count(), 1);

    git(&f, &["branch", "-f", "other-tip", "other"]);
    assert!(bs(&f, &["ls"]).contains("middle"));
    let listing = bs(&f, &["ls", "--long"]);
    for branch in ["base", "middle", "tip", "healthy"] {
        let subject = format!("work on {branch}");
        assert_eq!(listing.matches(&subject).count(), 1, "{listing}");
        let row = listing
            .lines()
            .find(|line| line.ends_with(&format!(" {branch}")))
            .unwrap();
        assert!(
            listing
                .split_once(row)
                .unwrap()
                .1
                .lines()
                .nth(1)
                .unwrap()
                .ends_with(&subject),
            "{listing}"
        );
    }
}

#[test]
fn corrects_one_parent_and_rejects_invalid_edits() {
    let f = setup();
    add_layer(&f, "base", "trunk");
    git(&f, &["checkout", "-b", "child"]);
    commit_empty(&f, &f.root.join("repo"), "child work");
    bs(&f, &["track", "child", "--parent", "trunk"]);
    add_layer(&f, "other", "trunk");
    git(&f, &["branch", "unknown"]);

    bs(&f, &["track", "child", "--parent", "base"]);

    assert_eq!(bs(&f, &["ls", "--long"]).matches("work on base").count(), 1);
    for args in [
        &["track", "--refresh", "unknown"][..],
        &["track", "--refresh", "trunk"],
        &["track", "--refresh", "--parent", "base"],
        &["track", "child", "--parent", "other"],
        &["track", "other", "--parent", "base"],
        &["track", "child", "--parent", "unknown"],
        &["track", "child", "--parent", "base", "--parent", "trunk"],
    ] {
        assert!(!reject(&f, args).is_empty());
    }
    git(&f, &["branch", "-f", "child", "base"]);
    assert!(reject(&f, &["track", "base", "--parent", "child"]).contains("cycle"));
    bs(&f, &["track", "child", "--parent", "trunk"]);
}

#[test]
fn rejects_partial_and_non_linear_replacements() {
    let f = setup();
    add_layer(&f, "a", "trunk");
    add_layer(&f, "b", "a");
    add_layer(&f, "c", "b");
    git(&f, &["checkout", "a"]);
    git(&f, &["commit", "--amend", "--allow-empty", "-m", "new a"]);
    git(&f, &["branch", "-f", "b", "a"]);
    git(&f, &["branch", "-f", "c", "trunk"]);

    assert!(reject(&f, &["track", "--refresh"]).contains("not an ancestor"));

    git(&f, &["checkout", "c"]);
    commit_empty(&f, &f.root.join("repo"), "side");
    git(&f, &["merge", "--no-ff", "-m", "merge", "b"]);
    assert!(reject(&f, &["track", "--refresh"]).contains("linear"));
}

#[test]
fn refuses_ambiguous_trunk_repair() {
    let f = setup();
    add_layer(&f, "base", "trunk");
    add_layer(&f, "topic", "base");
    git(&f, &["branch", "left"]);
    git(&f, &["checkout", "trunk"]);
    commit_empty(&f, &f.root.join("repo"), "right");
    git(&f, &["checkout", "topic"]);
    git(&f, &["merge", "--no-ff", "-m", "left first", "trunk"]);
    git(&f, &["checkout", "trunk"]);
    git(&f, &["merge", "--no-ff", "-m", "right first", "left"]);

    let error = reject(&f, &["track", "topic", "--parent", "trunk"]);

    assert!(error.contains("exactly one merge base"), "{error}");
}

#[test]
fn distinguishes_missing_cutoffs_from_corrupt_objects_and_wrong_types() {
    let f = setup();
    add_layer(&f, "parent", "trunk");
    add_layer(&f, "child'$", "parent");
    let old = git(&f, &["rev-parse", "parent"]);
    git(&f, &["reset", "--hard", "trunk"]);
    git(&f, &["branch", "-f", "parent", "trunk"]);
    let object = f
        .root
        .join("repo/.git/objects")
        .join(&old[..2])
        .join(&old[2..]);
    fs::remove_file(&object).unwrap();
    fs::write(&object, "broken").unwrap();

    for args in [&["ls"][..], &["track", "--refresh"]] {
        assert!(!reject(&f, args).contains("bs track --refresh"));
    }
    fs::remove_file(object).unwrap();
    let metadata = f.root.join("repo/.git/butter-stacks");
    let saved = fs::read_to_string(&metadata).unwrap();
    fs::write(
        &metadata,
        saved.replace(&old, &git(&f, &["rev-parse", "HEAD^{tree}"])),
    )
    .unwrap();
    assert!(reject(&f, &["ls"]).contains("not a commit"));
    fs::write(metadata, saved).unwrap();
    let error = reject(&f, &["ls"]);
    assert!(
        error.contains("bs track --refresh 'child'\\''$'"),
        "{error}"
    );
    git(&f, &["checkout", "trunk"]);
    bs(&f, &["track", "--refresh", "child'$"]);
    bs(&f, &["ls", "--long"]);
}

#[test]
fn help_explains_refresh_without_git() {
    let f = Fixture::new();

    let help = f.run_butter_without_git(&f.root, &["track", "--help"]);
    let global = f.run_butter_without_git(&f.root, &["help", "--all"]);

    assert!(help.status.success());
    assert!(String::from_utf8_lossy(&help.stdout).contains("--refresh"));
    assert!(global.status.success());
    let usage = String::from_utf8_lossy(&global.stdout);
    assert!(usage.contains("track [<branch>] [--parent <parent> ...]"));
    assert!(usage.contains("track --refresh [<branch>]"));
}

#[test]
fn detached_advice_preserves_the_requested_track_operation() {
    let f = setup();
    git(&f, &["switch", "--detach"]);

    for (args, advice) in [
        (&["track"][..], "bs track <branch>"),
        (&["track", "--refresh"], "bs track --refresh <branch>"),
    ] {
        let output = f.run_butter(&f.root.join("repo"), args);
        let error = String::from_utf8_lossy(&output.stderr);

        assert!(!output.status.success());
        assert!(error.contains("detached HEAD"), "{error}");
        assert!(error.contains(advice), "{error}");
    }
}
