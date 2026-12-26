use super::harness::{bs, git, oid, reject, setup_with_user};
use super::{Fixture, fs};

fn rows(f: &Fixture) -> String {
    fs::read_to_string(f.root.join("repo/.git/butter-stacks")).unwrap()
}

fn preview(f: &Fixture, args: &[&str], should_succeed: bool) -> String {
    let snapshot = || {
        (
            rows(f),
            fs::read(f.root.join("repo/.git/butter-stacks-tips")).ok(),
            fs::read(f.root.join("repo/.git/butter-stacks-remote")).ok(),
            git(f, &["show-ref", "--head"]),
            git(f, &["branch", "--show-current"]),
            git(f, &["count-objects", "-v"]),
            fs::read(f.root.join("repo/.git/index")).unwrap(),
            fs::read(f.root.join("repo/.git/FETCH_HEAD")).ok(),
            remote(f, &["show-ref"]),
        )
    };
    let before = snapshot();

    let output = if should_succeed {
        bs(f, args)
    } else {
        let output = f.run_butter(&f.root.join("repo"), args);
        assert!(!output.status.success(), "{output:?}");
        assert!(
            !String::from_utf8_lossy(&output.stdout).contains("Would offer local cleanup"),
            "{output:?}"
        );
        String::from_utf8(output.stderr).unwrap()
    };

    assert_eq!(snapshot(), before);
    assert!(!fs::read_dir(&f.root).unwrap().any(|entry| {
        entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with("butter-preview-")
    }));
    output
}

fn setup() -> Fixture {
    let f = setup_with_user("Butter");
    for branch in ["other", "a", "b", "c"] {
        git(&f, &["switch", "-c", branch]);
        commit(&f, branch, branch);
        if branch == "other" {
            git(&f, &["switch", "trunk"]);
        } else if branch == "a" {
            commit(&f, "extra", "second");
        }
    }
    bs(&f, &["track", "other", "--parent", "trunk"]);
    bs(
        &f,
        &[
            "track", "c", "--parent", "b", "--parent", "a", "--parent", "trunk",
        ],
    );
    setup_upstream(&f);
    f
}

fn setup_single_child() -> Fixture {
    let f = setup_with_user("Butter");
    git(&f, &["switch", "-c", "c"]);
    commit(&f, "c", "c");
    bs(&f, &["track", "c", "--parent", "trunk"]);
    setup_upstream(&f);
    f
}

fn rewrite_stack() -> Fixture {
    let f = setup();
    fs::write(f.root.join("repo/fix"), "fixed").unwrap();
    git(&f, &["add", "fix"]);
    git(&f, &["commit", "--fixup=a"]);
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
    f
}

#[test]
fn sync_repairs_without_replay_and_refuses_unproven_rewrites() {
    let f = rewrite_stack();
    let tips = f.root.join("repo/.git/butter-stacks-tips");
    let saved = fs::read(&tips).unwrap();
    fs::remove_file(&tips).unwrap();
    let refs = git(&f, &["show-ref", "--heads"]);

    for args in [&["sync", "--dry-run"][..], &["sync"]] {
        assert!(preview(&f, args, false).contains("stale cutoff"));
    }
    fs::write(tips, saved).unwrap();
    let dry = preview(&f, &["sync", "--dry-run"], true);
    let applied = bs(&f, &["sync"]);

    assert_eq!(dry.matches("Would repair cutoff").count(), 2);
    assert_eq!(applied.matches("Repaired cutoff").count(), 2);
    assert_eq!(git(&f, &["show-ref", "--heads"]), refs);
    assert!(!bs(&f, &["sync"]).contains("Repaired"));
}

#[test]
fn sync_defers_repairs_until_shared_history_checks_pass_after_fast_forward() {
    let f = rewrite_stack();
    land(&f, "a");
    let before = rows(&f);
    let tips = f.root.join("repo/.git/butter-stacks-tips");
    let saved = fs::read(&tips).unwrap();

    let dry = preview(&f, &["sync", "--dry-run"], false);
    let error = reject(&f, &["sync"]);

    assert!(dry.contains("shared commits"), "{dry}");
    assert!(error.contains("shared commits"), "{error}");
    assert_eq!(oid(&f, "trunk"), remote(&f, &["rev-parse", "trunk"]));
    assert_eq!(rows(&f), before);
    assert_eq!(fs::read(tips).unwrap(), saved);
}

#[test]
fn sync_repairs_and_replays_the_whole_stack_on_new_trunk() {
    let f = rewrite_stack();
    git(&f, &["switch", "a"]);
    remote(&f, &["commit", "--allow-empty", "-m", "advance"]);

    let dry = preview(&f, &["sync", "--dry-run"], true);
    let applied = bs(&f, &["sync"]);

    assert_eq!(dry.matches("Would repair cutoff").count(), 2);
    assert_eq!(applied.matches("Repaired cutoff").count(), 2);
    assert_eq!(oid(&f, "a^^"), oid(&f, "trunk"));
    assert_eq!(oid(&f, "b^"), oid(&f, "a"));
    assert_eq!(oid(&f, "c^"), oid(&f, "b"));
    assert_eq!(
        git(&f, &["log", "--format=%s", "trunk..c"]),
        "c\nb\nsecond\na"
    );
}

#[test]
fn sync_saves_repaired_survivors_with_landing_before_replay() {
    let f = rewrite_stack();
    git(&f, &["push", "--force", "origin", "a"]);
    remote(&f, &["merge", "--no-ff", "--no-edit", "a"]);
    let other = oid(&f, "other");

    let dry = preview(&f, &["sync", "--dry-run"], true);
    let applied = bs(&f, &["sync"]);

    assert!(
        dry.contains("Would repair cutoff for b") && dry.contains("Would replay b"),
        "{dry}"
    );
    assert!(applied.contains("Repaired cutoff for b"), "{applied}");
    assert!(!rows(&f).contains("refs/heads/a\t"));
    assert_eq!(oid(&f, "other"), other);
    assert_survivors(&f);
}

fn setup_upstream(f: &Fixture) {
    git(f, &["clone", "-q", "-b", "trunk", ".", "../upstream"]);
    git(f, &["remote", "add", "origin", "../upstream"]);
    remote(f, &["config", "user.name", "Butter"]);
    remote(f, &["config", "user.email", "test@example.invalid"]);
}

fn commit(f: &Fixture, path: &str, text: &str) {
    fs::write(f.root.join("repo").join(path), text).unwrap();
    git(f, &["add", path]);
    git(f, &["commit", "-m", text]);
}

fn remote(f: &Fixture, args: &[&str]) -> String {
    String::from_utf8(f.run_git(&f.root.join("upstream"), args).stdout)
        .unwrap()
        .trim_end()
        .into()
}

fn land(f: &Fixture, branch: &str) {
    remote(
        f,
        &["merge", "--no-ff", "--no-edit", &format!("origin/{branch}")],
    );
}

fn assert_survivors(f: &Fixture) {
    assert_eq!(oid(f, "b^"), oid(f, "trunk"));
    assert_eq!(oid(f, "c^"), oid(f, "b"));
    assert_eq!(git(f, &["log", "--format=%s", "trunk..c"]), "c\nb");
    for (child, parent) in [("b", "trunk"), ("c", "b")] {
        assert!(rows(f).contains(&format!(
            "refs/heads/{child}\trefs/heads/{parent}\t{}\n",
            oid(f, parent)
        )));
    }
    let listing = bs(f, &["ls", "--long"]);
    assert!(
        listing.contains("other") && !listing.contains("second"),
        "{listing}"
    );
}

#[cfg(unix)]
fn assert_preview_failure(f: &Fixture, problem: &str, advice: &str) {
    let (styled, plain) =
        f.assert_color_parity(super::Terminal::Stderr, &["sync", "--dry-run"], false);

    assert_eq!(plain, format!("bs: {problem}; {advice}\n"));
    assert_eq!(
        styled,
        format!("{}; {advice}\n", super::expected_problem(31, problem))
    );
}

#[cfg(unix)]
#[test]
fn color_keeps_transport_configuration_advice_plain() {
    let f = setup_single_child();
    git(&f, &["config", "protocol.file.allow", "never"]);

    assert_preview_failure(
        &f,
        "cannot verify upstream transport for preview",
        "check Git configuration",
    );
}

#[cfg(unix)]
#[test]
fn color_keeps_preview_fetch_advice_plain() {
    let f = setup_single_child();
    git(&f, &["remote", "set-url", "origin", "../missing"]);

    assert_preview_failure(
        &f,
        "cannot fetch trunk for preview",
        "check upstream access and configuration",
    );
}

#[cfg(unix)]
#[test]
fn color_keeps_ambiguous_fetch_advice_plain() {
    let mut f = setup_single_child();
    f.wrap_git(
        r#"if [ "$3" = fetch ] && [ -n "$GIT_DIR" ]; then
    real-git "$@" || exit $?
    echo extra >> "$GIT_DIR/FETCH_HEAD"
    exit
fi"#,
    );

    assert_preview_failure(&f, "ambiguous fetch result", "check trunk's upstream");
}

#[test]
fn preview_preserves_loose_blob_mtime_on_success_and_after_fetch_failure() {
    let f = setup_single_child();
    let file = f.root.join("repo/incoming");
    fs::write(&file, "previously staged content").unwrap();
    let oid = git(&f, &["hash-object", "-w", "incoming"]);
    fs::rename(file, f.root.join("upstream/incoming")).unwrap();
    remote(&f, &["add", "incoming"]);
    remote(&f, &["commit", "-m", "advance"]);
    let object = f
        .root
        .join("repo/.git/objects")
        .join(&oid[..2])
        .join(&oid[2..]);
    let blob = fs::File::open(object).unwrap();
    blob.set_modified(std::time::UNIX_EPOCH).unwrap();
    let modified = || blob.metadata().unwrap().modified().unwrap();
    let before = modified();

    let plan = preview(&f, &["sync", "--dry-run"], true);
    let after_success = modified();
    git(&f, &["switch", "trunk"]);
    commit(&f, "local", "diverge");
    git(&f, &["switch", "c"]);
    let error = preview(&f, &["sync", "--dry-run"], false);

    assert!(plan.contains("Would fast-forward"), "{plan}");
    assert!(error.contains("cannot fast-forward"), "{error}");
    assert_eq!(after_success, before);
    assert_eq!(modified(), before);
}

#[cfg(unix)]
#[test]
fn preview_applies_only_one_rewrite_across_local_and_global_config() {
    let mut f = setup();
    git(&f, &["clone", "-q", "-b", "trunk", ".", "../wrong"]);
    land(&f, "a");
    let expected = remote(&f, &["rev-parse", "trunk"]);
    git(&f, &["remote", "set-url", "origin", "fixture-alias"]);
    git(
        &f,
        &["config", "url.../upstream.insteadOf", "fixture-alias"],
    );
    fs::write(
        f.home.join("global"),
        "[url \"../wrong\"]\n insteadOf = ../upstream\n",
    )
    .unwrap();
    let bin = f.root.join("bin");
    fs::create_dir(&bin).unwrap();
    let wrapper = bin.join("git");
    super::install_executable(
        &wrapper,
        r#"#!/bin/sh
export GIT_CONFIG_GLOBAL="$HOME/global" GIT_ALLOW_PROTOCOL=file
PATH=${PATH#*:} exec git "$@"
"#,
        0o755,
    );
    f.path =
        std::env::join_paths(std::iter::once(bin).chain(std::env::split_paths(&f.path))).unwrap();

    let plan = preview(&f, &["sync", "--dry-run"], true);
    bs(&f, &["sync"]);

    assert_eq!(oid(&f, "trunk"), expected);
    assert!(
        plan.contains(&expected) && plan.contains("Would untrack landed a"),
        "{plan}"
    );
}

#[cfg(unix)]
#[test]
fn preview_respects_named_uploadpack_and_keeps_transport_details_private() {
    let f = setup_single_child();
    git(&f, &["config", "remote.origin.uploadpack", "false"]);

    let error = preview(&f, &["sync", "--dry-run"], false);

    assert!(
        error.contains("fetch") && !error.contains("../upstream"),
        "{error}"
    );
    assert!(reject(&f, &["sync"]).contains("fetch"));
}

#[test]
fn selects_from_trunk_and_fetches_only_the_configured_upstream() {
    let f = setup();
    remote(&f, &["switch", "-c", "main"]);
    remote(&f, &["commit", "--allow-empty", "-m", "advance"]);
    remote(&f, &["tag", "unexpected"]);
    git(&f, &["remote", "rename", "origin", "source"]);
    git(&f, &["config", "branch.trunk.remote", "source"]);
    git(&f, &["config", "branch.trunk.merge", "refs/heads/main"]);
    git(&f, &["config", "fetch.prune", "true"]);
    git(&f, &["update-ref", "refs/remotes/source/keep", "c"]);
    git(
        &f,
        &[
            "config",
            "remote.source.fetch",
            "+refs/heads/*:refs/remotes/mapped/*",
        ],
    );
    git(&f, &["update-ref", "refs/remotes/source/main", "c"]);
    git(&f, &["update-ref", "refs/remotes/mapped/main", "trunk"]);
    let c = oid(&f, "c");

    assert!(bs(&f, &["--help"]).contains("sync"));
    assert!(bs(&f, &["sync", "--help"]).contains("--stack"));
    assert!(reject(&f, &["sync", "--stack", "a"]).contains("trunk"));
    git(&f, &["switch", "trunk"]);
    assert!(reject(&f, &["sync"]).contains("--stack"));
    assert!(reject(&f, &["sync", "--stack", "b"]).contains("root"));
    let plan = preview(&f, &["sync", "--stack", "a", "--dry-run"], true);
    let tip = remote(&f, &["rev-parse", "main"]);
    assert!(
        plan.contains(&format!("Would fast-forward trunk to {tip}")),
        "{plan}"
    );
    assert!(
        plan.contains("source/main") && plan.contains("Would replay a"),
        "{plan}"
    );
    bs(&f, &["sync", "--stack", "a"]);

    assert_eq!(git(&f, &["branch", "--show-current"]), "trunk");
    assert_eq!(oid(&f, "HEAD"), tip);
    assert_eq!(oid(&f, "mapped/main"), tip);
    assert_eq!(oid(&f, "source/main"), c);
    assert_eq!(oid(&f, "c~4"), tip);
    assert!(plan.contains("Would refresh refs/remotes/mapped/main"));
    assert_eq!(git(&f, &["tag"]), "");
    assert_eq!(oid(&f, "source/keep"), c);
    assert!(!git(&f, &["branch", "-r"]).contains("source/c"));
    assert!(!git(&f, &["branch", "-r"]).contains("mapped/c"));
}

#[test]
fn syncs_a_second_stack_from_its_tip_when_trunk_is_already_current() {
    let f = setup();
    fork_mobile(&f);
    git(&f, &["switch", "a"]);
    bs(&f, &["create", "empty", "--no-interactive"]);
    git(&f, &["switch", "c"]);
    let old = oid(&f, "trunk");
    let c = oid(&f, "c");
    remote(&f, &["commit", "--allow-empty", "-m", "advance"]);
    let upstream = remote(&f, &["show-ref"]);
    let tip = remote(&f, &["rev-parse", "trunk"]);
    git(&f, &["switch", "trunk"]);
    bs(&f, &["sync", "--stack", "other"]);
    assert_eq!(oid(&f, "c"), c);
    assert_eq!(oid(&f, "other^"), tip);
    assert_eq!(oid(&f, "origin/trunk"), tip);
    let other = oid(&f, "other");
    git(&f, &["update-ref", "refs/remotes/origin/trunk", &old]);
    git(&f, &["switch", "c"]);

    let plan = preview(&f, &["sync", "--dry-run"], true);
    assert!(bs(&f, &["sync", "-q"]).is_empty());

    assert_eq!(oid(&f, "origin/trunk"), tip);
    assert!(plan.contains("Would refresh refs/remotes/origin/trunk"));
    assert!(plan.contains("Would replay mobile") && !plan.contains("other"));
    assert_eq!(git(&f, &["branch", "--show-current"]), "c");
    assert_eq!(
        git(&f, &["log", "--format=%s", "trunk..c"]),
        "c\nb\nsecond\na"
    );
    for (child, parent, depth) in [
        ("a", "trunk", 2),
        ("b", "a", 1),
        ("c", "b", 1),
        ("mobile", "a", 1),
        ("empty", "a", 0),
    ] {
        let base = oid(&f, parent);
        assert_eq!(oid(&f, &format!("{child}~{depth}")), base);
        assert!(rows(&f).contains(&format!(
            "refs/heads/{child}\trefs/heads/{parent}\t{base}\n"
        )));
    }
    assert_eq!(oid(&f, "other"), other);
    assert_eq!(remote(&f, &["show-ref"]), upstream);
    let after = (rows(&f), git(&f, &["show-ref"]));
    assert!(bs(&f, &["sync"]).contains("stack unchanged"));
    assert_eq!((rows(&f), git(&f, &["show-ref"])), after);
}

#[test]
fn preserves_a_newly_inherited_parent_boundary_before_moving_the_parent() {
    let f = setup();
    git(&f, &["switch", "b"]);
    commit(&f, "new", "new parent work");
    let parent = oid(&f, "b");
    git(&f, &["rebase", "b", "c"]);
    let child = oid(&f, "c");
    remote(&f, &["commit", "--allow-empty", "-m", "advance"]);

    let plan = preview(&f, &["sync", "--dry-run"], true);
    bs(&f, &["sync"]);

    assert!(plan.contains(&format!("Would replay c {parent}..{child} onto b")));
    assert_eq!(oid(&f, "c^"), oid(&f, "b"));
    assert_eq!(oid(&f, "c~5"), oid(&f, "trunk"));
    assert_eq!(git(&f, &["log", "--format=%s", "b..c"]), "c");
}

#[test]
fn rejects_partially_shared_parent_work_before_moving_the_stack() {
    let f = setup();
    git(&f, &["switch", "b"]);
    commit(&f, "new", "shared");
    git(&f, &["rebase", "b", "c"]);
    git(&f, &["switch", "b"]);
    commit(&f, "later", "not shared");
    remote(&f, &["commit", "--allow-empty", "-m", "advance"]);
    let stack = || (rows(&f), oid(&f, "a"), oid(&f, "b"), oid(&f, "c"));
    let before = stack();

    assert!(preview(&f, &["sync", "--dry-run"], false).contains("cutoff for c"));
    assert!(reject(&f, &["sync"]).contains("cutoff for c"));

    assert_eq!(stack(), before);
}

#[test]
fn refuses_symbolic_and_local_tracking_destinations_before_fast_forward() {
    let f = setup_single_child();
    remote(&f, &["commit", "--allow-empty", "-m", "advance"]);
    git(
        &f,
        &["symbolic-ref", "refs/remotes/origin/trunk", "refs/heads/c"],
    );
    git(&f, &["config", "branch.trunk.remote", "origin"]);
    git(&f, &["config", "branch.trunk.merge", "refs/heads/trunk"]);
    let before = git(&f, &["show-ref"]);

    for target in ["refs/remotes/origin/trunk", "refs/heads/c"] {
        let mapping = format!("+refs/heads/trunk:{target}");
        git(&f, &["config", "remote.origin.fetch", &mapping]);

        assert!(preview(&f, &["sync", "--dry-run"], false).contains("tracking"));
        assert!(reject(&f, &["sync"]).contains("tracking"));

        assert_eq!(git(&f, &["show-ref"]), before);
    }
}

#[test]
fn resolves_an_implicit_upstream_through_the_remote_fetch_mapping() {
    let f = setup_single_child();
    let old = oid(&f, "trunk");
    git(&f, &["update-ref", "refs/remotes/origin/trunk", &old]);
    let mapping = "+refs/heads/*:refs/remotes/custom/*";
    git(&f, &["config", "remote.origin.fetch", mapping]);
    remote(&f, &["commit", "--allow-empty", "-m", "advance"]);
    let tip = remote(&f, &["rev-parse", "trunk"]);

    let plan = preview(&f, &["sync", "--dry-run"], true);
    bs(&f, &["sync"]);

    assert!(plan.contains("Would refresh refs/remotes/custom/trunk"));
    assert_eq!(oid(&f, "custom/trunk"), tip);
    assert_eq!(oid(&f, "origin/trunk"), old);
}

#[test]
fn refuses_missing_or_competing_fetch_mappings_in_both_directions() {
    let f = setup_single_child();
    remote(&f, &["commit", "--allow-empty", "-m", "advance"]);
    git(&f, &["update-ref", "refs/remotes/origin/trunk", "c"]);
    let before = git(&f, &["show-ref"]);
    let release = "+refs/heads/release:refs/remotes/origin/trunk";
    let wildcard = "+refs/heads/*:refs/remotes/origin/*";
    for mappings in [
        vec![release],
        vec![wildcard, release],
        vec![wildcard, "+refs/heads/trunk:refs/remotes/other/trunk"],
        vec![wildcard, "^refs/heads/trunk"],
    ] {
        git(&f, &["config", "--unset-all", "remote.origin.fetch"]);
        for mapping in mappings {
            git(&f, &["config", "--add", "remote.origin.fetch", mapping]);
        }

        assert!(preview(&f, &["sync", "--dry-run"], false).contains("tracking"));
        assert!(reject(&f, &["sync"]).contains("tracking"));

        assert_eq!(git(&f, &["show-ref"]), before);
    }
}

#[test]
fn rejects_trunk_work_reverted_upstream_inside_a_child_of_an_empty_root() {
    let f = setup();
    git(&f, &["switch", "trunk"]);
    bs(&f, &["create", "empty", "--no-interactive"]);
    bs(&f, &["create", "child", "--no-interactive"]);
    commit(&f, "shared", "shared");
    commit(&f, "own", "own");
    remote(&f, &["fetch", "origin", "child"]);
    remote(&f, &["merge", "--ff-only", "FETCH_HEAD^"]);
    remote(&f, &["revert", "--no-edit", "HEAD"]);
    let stack = || (rows(&f), oid(&f, "empty"), oid(&f, "child"));
    let before = stack();

    assert!(preview(&f, &["sync", "--dry-run"], false).contains("cutoff for child"));
    assert!(reject(&f, &["sync"]).contains("cutoff for child"));

    assert_eq!(stack(), before);
}

#[cfg(unix)]
fn install_pending_branch_hook(f: &Fixture, hook: &str) {
    let path = f.root.join("repo/.git/hooks").join(hook);
    super::install_executable(
        &path,
        "#!/bin/sh\ngit update-ref refs/heads/b other && rm \"$0\"\n",
        0o755,
    );
}

#[cfg(unix)]
#[test]
fn stops_before_replay_when_post_merge_changes_a_child() {
    let f = setup();
    remote(&f, &["commit", "--allow-empty", "-m", "advance"]);
    install_pending_branch_hook(&f, "post-merge");
    let before = (rows(&f), oid(&f, "a"), oid(&f, "c"));

    let error = reject(&f, &["sync"]);

    assert!(error.contains("branch changed: b"), "{error}");
    assert_eq!(oid(&f, "b"), oid(&f, "other"));
    assert_eq!((rows(&f), oid(&f, "a"), oid(&f, "c")), before);
}

#[cfg(unix)]
#[test]
fn preserves_a_pending_child_changed_by_a_replay_hook() {
    let f = setup();
    remote(&f, &["commit", "--allow-empty", "-m", "advance"]);
    install_pending_branch_hook(&f, "post-rewrite");
    let c = oid(&f, "c");

    let error = reject(&f, &["sync"]);

    assert!(error.contains("branch changed: b"), "{error}");
    assert_eq!(oid(&f, "b"), oid(&f, "other"));
    assert_eq!(oid(&f, "c"), c);
}

#[cfg(unix)]
#[test]
fn continues_a_behind_stack_unless_a_hook_moves_pending_work() {
    for has_hook in [false, true] {
        let f = setup();
        fs::write(f.root.join("upstream/a"), "incoming").unwrap();
        remote(&f, &["add", "a"]);
        remote(&f, &["commit", "-m", "conflict"]);
        let c = oid(&f, "c");
        assert!(reject(&f, &["sync"]).contains("bs continue"));
        fs::write(f.root.join("repo/a"), "resolution").unwrap();
        git(&f, &["add", "a"]);

        if has_hook {
            install_pending_branch_hook(&f, "post-rewrite");
            let error = reject(&f, &["continue"]);

            assert!(error.contains("branch changed: b"), "{error}");
            assert_eq!(oid(&f, "b"), oid(&f, "other"));
            assert_eq!(oid(&f, "c"), c);
        } else {
            bs(&f, &["continue"]);

            assert_eq!(git(&f, &["branch", "--show-current"]), "c");
            assert_eq!(oid(&f, "c~4"), oid(&f, "trunk"));
            assert_eq!(git(&f, &["show", "c:a"]), "resolution");
        }
    }
}

#[test]
fn preserves_divergent_trunk_and_stack_on_failure() {
    let f = setup();
    land(&f, "a");
    git(&f, &["switch", "trunk"]);
    commit(&f, "local", "local");
    git(&f, &["switch", "a"]);
    let before = (rows(&f), git(&f, &["show-ref"]));

    assert!(preview(&f, &["sync", "--dry-run"], false).contains("fast-forward"));
    assert!(reject(&f, &["sync"]).contains("fast-forward"));
    git(&f, &["remote", "set-url", "origin", "../missing"]);
    let error = preview(&f, &["sync", "--dry-run"], false);
    assert!(
        error.contains("fetch") && !error.contains("../missing"),
        "{error}"
    );
    assert!(reject(&f, &["sync"]).contains("fetch"));

    assert_eq!(before, (rows(&f), git(&f, &["show-ref"])));
    assert_eq!(git(&f, &["branch", "--show-current"]), "a");
}

#[test]
fn preview_refuses_to_bypass_repository_transport_policy() {
    let f = setup_single_child();
    git(&f, &["config", "protocol.file.allow", "never"]);

    let error = preview(&f, &["sync", "--dry-run"], false);

    assert!(
        error.contains("cannot verify upstream transport"),
        "{error}"
    );
    assert!(reject(&f, &["sync"]).contains("fetch"));
}

#[test]
fn restores_the_starting_branch_when_git_rejects_an_unsigned_fast_forward() {
    let f = setup();
    land(&f, "a");
    git(&f, &["config", "merge.verifySignatures", "true"]);
    let before = (rows(&f), git(&f, &["show-ref"]));

    let error = reject(&f, &["sync"]);

    assert!(error.contains("signature"), "{error}");
    assert_eq!(git(&f, &["branch", "--show-current"]), "c");
    assert_eq!(before, (rows(&f), git(&f, &["show-ref"])));

    let quiet = reject(&f, &["sync", "-q"]);
    assert!(
        quiet.contains("signature") && !quiet.contains("switched to"),
        "{quiet}"
    );
    assert_eq!(git(&f, &["branch", "--show-current"]), "c");
    assert_eq!(before, (rows(&f), git(&f, &["show-ref"])));
}

#[test]
fn replays_only_survivors_and_leaves_other_refs_and_remote_untouched() {
    let f = setup();
    land(&f, "a");
    git(&f, &["config", "rebase.updateRefs", "true"]);
    git(&f, &["config", "rebase.autoSquash", "true"]);
    git(&f, &["branch", "keep", "b"]);
    let refs = || {
        [
            oid(&f, "a"),
            oid(&f, "other"),
            oid(&f, "keep"),
            remote(&f, &["show-ref"]),
        ]
    };
    let before = refs();

    let output = bs(&f, &["sync"]);

    assert!(
        output.contains("Kept local branches: non-interactive sync."),
        "{output}"
    );
    assert_survivors(&f);
    assert_eq!(refs(), before);
    assert_eq!(git(&f, &["branch", "--show-current"]), "c");
    let after = git(&f, &["show-ref"]);
    bs(&f, &["sync"]);
    assert_eq!(git(&f, &["show-ref"]), after);
}

#[test]
fn untracks_multiple_or_all_landed_layers_without_deletion() {
    for branch in ["b", "c"] {
        let f = setup();
        land(&f, branch);
        git(&f, &["switch", "b"]);
        let landed = oid(&f, branch);

        bs(&f, &["sync"]);

        assert_eq!(git(&f, &["branch", "--show-current"]), "trunk");
        assert_eq!(oid(&f, branch), landed);
        assert!(!rows(&f).contains("refs/heads/a\t"));
        assert!(!rows(&f).contains("refs/heads/b\t"));
        if branch == "b" {
            assert_eq!(oid(&f, "c^"), oid(&f, "trunk"));
        } else {
            assert!(!rows(&f).contains("refs/heads/c\t"));
        }
    }
}

fn setup_landed() -> Fixture {
    let f = setup_single_child();
    land(&f, "c");
    git(&f, &["fetch", "origin", "trunk:trunk"]);
    f
}

#[cfg(unix)]
#[test]
fn untracks_from_trunk_without_an_extra_checkout() {
    let f = setup_landed();
    git(&f, &["switch", "trunk"]);
    super::install_executable(
        &f.root.join("repo/.git/hooks/post-checkout"),
        "#!/bin/sh\nexit 1\n",
        0o755,
    );

    let plan = preview(&f, &["sync", "--stack", "c", "--dry-run"], true);
    let output = bs(&f, &["sync", "--stack", "c"]);

    assert!(!plan.contains("Would switch"), "{plan}");
    assert!(!output.contains("switched to"), "{output}");
    assert_eq!(git(&f, &["branch", "--show-current"]), "trunk");
    assert!(!rows(&f).contains("refs/heads/c\t"));
}

#[test]
fn protects_local_files_before_switching_to_current_trunk() {
    for ignored in [false, true] {
        let f = setup_landed();
        fs::write(f.root.join("upstream/new"), "upstream").unwrap();
        remote(&f, &["add", "new"]);
        remote(&f, &["commit", "-m", "new"]);
        git(&f, &["fetch", "origin", "trunk:trunk"]);
        if ignored {
            fs::write(f.root.join("repo/.git/info/exclude"), "new\n").unwrap();
        }
        let file = f.root.join("repo/new");
        fs::write(&file, "mine").unwrap();
        let before = rows(&f);

        assert!(preview(&f, &["sync", "--dry-run"], false).contains("new"));
        assert_eq!(fs::read(&file).unwrap(), b"mine");
        assert!(reject(&f, &["sync"]).contains("new"));

        assert_eq!(fs::read(file).unwrap(), b"mine");
        assert_eq!(rows(&f), before);
        assert_eq!(git(&f, &["branch", "--show-current"]), "c");
    }
}

#[cfg(unix)]
#[test]
fn verifies_final_checkout_before_untracking_and_reports_quiet_progress() {
    for (hook, expected, problem) in [
        (
            "git symbolic-ref HEAD refs/heads/c",
            "c",
            "HEAD is attached to c",
        ),
        ("git branch -f c trunk", "trunk", "branch changed: c"),
        ("echo mine >> c", "trunk", "tracked changes"),
        ("touch .git/butter-stacks.lock", "trunk", "lock"),
    ] {
        let f = setup_landed();
        let before = rows(&f);
        super::install_executable(
            &f.root.join("repo/.git/hooks/post-checkout"),
            &format!("#!/bin/sh\n{hook}\n"),
            0o755,
        );

        let error = reject(&f, &["sync", "-q"]);

        assert!(error.contains(problem), "{error}");
        assert!(error.contains("refs/remotes/origin/trunk"), "{error}");
        assert_eq!(
            error.contains("switched to trunk"),
            expected == "trunk",
            "{error}"
        );
        assert!(!error.contains("Untracked landed"), "{error}");
        assert_eq!(git(&f, &["branch", "--show-current"]), expected);
        assert_eq!(rows(&f), before);
        if hook.starts_with("git branch") {
            assert_eq!(oid(&f, "c"), oid(&f, "trunk"));
        }
    }
}

#[cfg(unix)]
mod cleanup {
    use super::*;

    const QUESTION: &str = "Delete these local branches? [y/N]";

    fn terminal(f: &Fixture, args: &[&str], answer: &str, change: &str, success: bool) -> String {
        run_terminal(f, "sync", args, answer, change, success)
    }

    fn run_terminal(
        f: &Fixture,
        command: &str,
        args: &[&str],
        answer: &str,
        change: &str,
        success: bool,
    ) -> String {
        let output = f
            .terminal_env("python3")
            .args([
                "-c",
                r#"
import errno, fcntl, os, pty, select, struct, subprocess, sys, termios, time
question, answer, change = sys.argv[1:4]
cancel = answer.endswith(('\x1b', '\x03', '\x04'))
stdout = os.dup(1)
pid, fd = pty.fork()
if not pid:
    fcntl.ioctl(0, termios.TIOCSWINSZ, struct.pack('HHHH', 24, 120, 0, 0))
    if cancel:
        os.dup2(stdout, 1)
    os.execv(sys.argv[4], sys.argv[4:])
seen = b''
end = time.monotonic() + 15
while True:
    if not select.select([fd], [], [], max(0, end-time.monotonic()))[0]:
        os.kill(pid, 9)
        os.waitpid(pid, 0)
        raise TimeoutError(seen)
    try:
        data = os.read(fd, 4096)
    except OSError as error:
        if error.errno != errno.EIO:
            raise
        break
    if not data:
        break
    seen += data
    if question and question.encode() in seen:
        if change:
            subprocess.run(['sh', '-ec', change], check=True, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        os.write(fd, answer.encode())
        question = ''
(sys.stderr if cancel else sys.stdout).buffer.write(seen)
sys.exit(os.waitstatus_to_exitcode(os.waitpid(pid, 0)[1]))
"#,
                QUESTION,
                answer,
                change,
                env!("CARGO_BIN_EXE_bs"),
                command,
            ])
            .args(args)
            .output()
            .unwrap();
        let cancel = answer.ends_with(['\x1b', '\x03', '\x04']);
        if cancel {
            if command == "abort" {
                assert!(String::from_utf8_lossy(&output.stdout).contains("Retry from trunk"));
            } else {
                assert!(output.stdout.is_empty(), "{output:?}");
            }
        } else {
            assert!(output.stderr.is_empty(), "{output:?}");
        }
        assert_eq!(
            output.status.code(),
            Some(i32::from(!success)),
            "{output:?}"
        );
        let stream = if cancel { output.stderr } else { output.stdout };
        let text = String::from_utf8(stream).unwrap().replace('\r', "");
        // Inquire redraws the question on the same line for each keystroke.
        assert!(
            text.lines().filter(|line| line.contains(QUESTION)).count() <= 1,
            "{text}"
        );
        text
    }

    fn pause_fork(is_squash: bool) -> Fixture {
        let f = if is_squash { squash() } else { setup() };
        fork_mobile(&f);
        git(&f, &["branch", "alias", "c"]);
        if is_squash {
            let answers = [
                squash_layer(&f, "a", "trunk"),
                squash_layer(&f, "b", "a"),
                squash_layer(&f, "c", "b"),
            ];
            fs::write(f.root.join("answer"), answers.concat()).unwrap();
        } else {
            land(&f, "c");
        }
        fs::write(f.root.join("upstream/mobile"), "incoming").unwrap();
        remote(&f, &["add", "mobile"]);
        remote(&f, &["commit", "-m", "conflict"]);
        let stop = terminal(&f, &[], "y\n", "", false);
        assert!(
            stop.contains("Stopped restacking mobile") && !stop.contains(QUESTION),
            "{stop}"
        );
        f
    }

    fn resolve(f: &Fixture, path: &str) {
        fs::write(f.root.join("repo").join(path), "resolution").unwrap();
        git(f, &["add", path]);
    }

    #[test]
    fn reviews_the_confirmed_fork_once_and_keeps_aborted_work_retryable() {
        for action in ["continue", "abort"] {
            let f = pause_fork(true);
            let queries = fs::read(f.root.join("queries")).unwrap();
            fs::write(
                f.root.join("bin/gh"),
                "#!/bin/sh\necho unexpected >> ../queries\nexit 1\n",
            )
            .unwrap();
            let protected = || {
                [
                    oid(&f, "alias"),
                    oid(&f, "other"),
                    oid(&f, "trunk"),
                    remote(&f, &["show-ref"]),
                ]
            };
            let before = protected();
            let mobile = oid(&f, "mobile");
            let cutoff = oid(&f, "a");
            if action == "continue" {
                resolve(&f, "mobile");
            }

            let output = run_terminal(&f, action, &["-q"], "yes\n", "", true);

            assert_eq!(
                output
                    .matches("3 local branches eligible for deletion:\n  a\n  b\n  c\n")
                    .count(),
                1,
                "{output}"
            );
            assert!(output.contains(QUESTION));
            assert_eq!(fs::read(f.root.join("queries")).unwrap(), queries);
            assert_eq!(protected(), before);
            assert_eq!(git(&f, &["branch", "--show-current"]), "trunk");
            assert_eq!(git(&f, &["branch", "--list", "a", "b", "c"]), "");
            assert!(!run_terminal(&f, action, &[], "y\n", "", false).contains(QUESTION));
            if action == "abort" {
                assert_eq!(oid(&f, "mobile"), mobile);
                assert!(
                    rows(&f).contains(&format!("refs/heads/mobile\trefs/heads/trunk\t{cutoff}"))
                );
                assert!(reject(&f, &["restack", "--stack", "mobile"]).contains("bs continue"));
                resolve(&f, "mobile");
                assert!(!run_terminal(&f, "continue", &[], "y\n", "", true).contains(QUESTION));
            }
            assert_eq!(oid(&f, "mobile^"), oid(&f, "trunk"));
            assert_eq!(git(&f, &["show", "mobile:mobile"]), "resolution");
            assert!(rows(&f).contains(&format!(
                "refs/heads/mobile\trefs/heads/trunk\t{}",
                oid(&f, "trunk")
            )));
        }
    }

    #[test]
    fn carries_the_batch_across_two_conflicts_and_a_later_root() {
        let f = setup();
        fork_mobile(&f);
        git(&f, &["switch", "mobile"]);
        commit(&f, "second", "second");
        git(&f, &["switch", "a"]);
        bs(&f, &["create", "tablet", "--no-interactive"]);
        commit(&f, "tablet", "tablet");
        land(&f, "c");
        for name in ["mobile", "second", "tablet"] {
            fs::write(f.root.join("upstream").join(name), "incoming").unwrap();
            remote(&f, &["add", name]);
        }
        remote(&f, &["commit", "-m", "conflicts"]);
        git(&f, &["switch", "mobile"]);
        for (action, path) in [
            ("sync", "mobile"),
            ("continue", "second"),
            ("continue", "tablet"),
        ] {
            let stop = run_terminal(&f, action, &[], "y\n", "", false);

            assert!(
                stop.contains("Stopped restacking") && !stop.contains(QUESTION),
                "{stop}"
            );
            resolve(&f, path);
        }
        let completed = oid(&f, "mobile");

        let output = run_terminal(&f, "abort", &[], "y\n", "", true);

        assert!(
            output.contains("3 local branches eligible for deletion:\n  a\n  b\n  c\n"),
            "{output}"
        );
        assert_eq!(git(&f, &["branch", "--show-current"]), "mobile");
        assert_eq!(git(&f, &["branch", "--list", "a", "b", "c"]), "");
        git(&f, &["switch", "trunk"]);
        assert!(reject(&f, &["restack", "--stack", "tablet"]).contains("bs continue"));
        resolve(&f, "tablet");
        bs(&f, &["continue"]);
        assert_eq!(oid(&f, "mobile"), completed);
        assert_eq!(oid(&f, "tablet^"), oid(&f, "trunk"));
    }

    #[test]
    fn refuses_failed_recovery_and_substituted_names_and_never_upgrades_legacy_markers() {
        let f = pause_fork(false);
        let path = f.root.join("repo/.git/rebase-merge/butter");
        let saved = fs::read_to_string(&path).unwrap();
        let unchanged = oid(&f, "c");
        let failed = run_terminal(&f, "continue", &[], "y\n", "", false);
        assert!(!failed.contains(QUESTION));
        fs::write(f.root.join("repo/a"), "mine").unwrap();
        let failed = run_terminal(&f, "abort", &[], "y\n", "", false);
        assert!(
            failed.contains("could discard") && !failed.contains(QUESTION),
            "{failed}"
        );
        git(&f, &["restore", "a"]);
        fs::write(&path, saved.replace("refs/heads/c\t", "refs/heads/alias\t")).unwrap();
        for action in ["continue", "abort"] {
            let failed = run_terminal(&f, action, &[], "y\n", "", false);
            assert!(
                failed.contains("no matching") && !failed.contains(QUESTION),
                "{failed}"
            );
        }
        let snapshot = saved
            .lines()
            .find(|line| line.starts_with("refs/heads/mobile\t"))
            .unwrap();
        fs::write(
            &path,
            format!("refs/heads/c\n{unchanged}\n0\nrefs/heads/mobile\n{snapshot}\n"),
        )
        .unwrap();
        git(&f, &["branch", "-f", "c", "other"]);
        assert!(!run_terminal(&f, "abort", &[], "y\n", "", false).contains(QUESTION));
        git(&f, &["branch", "-f", "c", &unchanged]);

        let output = run_terminal(&f, "abort", &[], "y\n", "", true);

        assert!(!output.contains(QUESTION));
        assert_eq!(git(&f, &["branch", "--show-current"]), "c");
    }

    #[test]
    fn respects_recovery_confirmation_and_cancellation_without_reverting_checkout() {
        for (action, answer) in [
            ("continue", "\n"),
            ("abort", "n\n"),
            ("abort", "\x03"),
            ("continue", ""),
        ] {
            let f = pause_fork(false);
            let tip = oid(&f, "c");
            if action == "continue" {
                resolve(&f, "mobile");
            }
            let args = if answer.is_empty() {
                &["--no-interactive"][..]
            } else {
                &["-q"]
            };

            let output = run_terminal(&f, action, args, answer, "", answer != "\x03");

            assert_eq!(output.contains(QUESTION), !answer.is_empty(), "{output}");
            if answer == "\x03" {
                assert!(
                    output.contains("Rebase aborted") && output.contains("Cleanup cancelled"),
                    "{output}"
                );
                assert!(!output.contains("Sync completed"));
            }
            assert_eq!(oid(&f, "c"), tip);
            assert_eq!(git(&f, &["branch", "--show-current"]), "trunk");
        }
    }

    #[test]
    fn skips_unavailable_landings_and_falls_back_only_when_trunk_is_occupied() {
        for (occupied, change, target) in [
            (false, "move", "trunk"),
            (true, "keep", "c"),
            (true, "remove", "mobile"),
            (true, "occupied", "mobile"),
        ] {
            let f = pause_fork(false);
            if occupied {
                git(&f, &["worktree", "add", "../linked", "trunk"]);
            }
            match change {
                "remove" => {
                    git(&f, &["branch", "-D", "c"]);
                }
                "move" => {
                    git(&f, &["branch", "-f", "c", "other"]);
                }
                "occupied" => {
                    git(&f, &["worktree", "add", "../second", "c"]);
                }
                _ => {}
            }
            git(&f, &["symbolic-ref", "refs/heads/b", "refs/heads/alias"]);

            let output = run_terminal(&f, "abort", &[], "y\n", "", true);

            assert_eq!(git(&f, &["branch", "--show-current"]), target, "{output}");
            assert!(
                output.contains("1 local branch eligible for deletion:\n  a\n"),
                "{output}"
            );
            assert_eq!(output.contains("trunk is checked out"), occupied);
            assert_eq!(git(&f, &["branch", "--list", "a"]), "");
            assert_eq!(
                git(&f, &["symbolic-ref", "refs/heads/b"]),
                "refs/heads/alias"
            );
        }
    }

    #[test]
    fn checks_tracking_again_after_consent_and_each_deletion() {
        let f = pause_fork(false);
        let mut state = rows(&f);
        for name in ["b", "c"] {
            let position = state.find("refs/heads/mobile\t").unwrap();
            state.insert_str(
                position,
                &format!(
                    "refs/heads/{name}\trefs/heads/trunk\t{}\n",
                    oid(&f, "trunk")
                ),
            );
            fs::write(f.root.join(name), &state).unwrap();
        }
        let change = r#"cp ../b .git/butter-stacks
cat > .git/hooks/reference-transaction <<'EOF'
#!/bin/sh
if test "$1" = committed && grep -q ' refs/heads/a$'; then
    cp ../c .git/butter-stacks
fi
EOF
chmod +x .git/hooks/reference-transaction"#;

        let output = run_terminal(&f, "abort", &[], "y\n", change, true);

        for name in ["b", "c"] {
            assert!(
                output.contains(&format!(
                    "Rebase aborted. Skipped {name}: branch is now tracked"
                )),
                "{output}"
            );
        }
        assert_eq!(
            git(
                &f,
                &[
                    "branch",
                    "--format=%(refname:short)",
                    "--list",
                    "a",
                    "b",
                    "c"
                ]
            ),
            "b\nc"
        );
    }

    #[test]
    fn stops_without_review_if_a_final_switch_hook_changes_the_survivor() {
        let f = pause_fork(false);
        super::super::install_executable(
            &f.root.join("repo/.git/hooks/post-checkout"),
            "#!/bin/sh\nif test \"$(git branch --show-current)\" = trunk; then git branch -f mobile other; fi\n",
            0o755,
        );

        let output = run_terminal(&f, "abort", &[], "y\n", "", false);

        assert!(
            output.contains("branch changed: mobile") && !output.contains(QUESTION),
            "{output}"
        );
        assert_eq!(oid(&f, "alias"), oid(&f, "c"));
    }

    #[test]
    fn previews_return_to_a_landed_start_only_when_trunk_is_occupied() {
        let f = setup();
        fork_mobile(&f);
        land(&f, "c");
        git(&f, &["fetch", "origin", "trunk:trunk"]);
        git(&f, &["worktree", "add", "../linked", "trunk"]);

        let plan = preview(&f, &["sync", "--dry-run"], true);
        let output = terminal(&f, &[], "\n", "", true);

        for text in [plan, output] {
            assert!(
                text.contains("trunk is checked out")
                    && text.contains("2 local branches eligible for deletion:\n  a\n  b\n"),
                "{text}"
            );
        }
        assert_eq!(git(&f, &["branch", "--show-current"]), "c");
    }

    #[test]
    fn never_reviews_unconfirmed_branches_after_sync_recovery() {
        let f = setup_single_child();
        fs::write(f.root.join("upstream/c"), "incoming").unwrap();
        remote(&f, &["add", "c"]);
        remote(&f, &["commit", "-m", "conflict"]);
        assert!(reject(&f, &["sync"]).contains("bs continue"));

        let output = run_terminal(&f, "abort", &[], "y\n", "", true);

        assert!(!output.contains(QUESTION));
        assert_eq!(git(&f, &["branch", "--show-current"]), "c");
        assert!(rows(&f).contains("refs/heads/c\trefs/heads/trunk"));
    }

    #[test]
    fn duplicate_checkout_keeps_the_attached_landing_when_no_replay_is_needed() {
        let f = setup();
        remote(&f, &["merge", "--ff-only", "origin/b"]);
        git(&f, &["fetch", "origin", "trunk:trunk"]);
        git(&f, &["switch", "b"]);
        git(&f, &["worktree", "add", "../linked", "trunk"]);
        git(&f, &["worktree", "add", "--force", "../duplicate", "b"]);
        let before = [oid(&f, "b"), oid(&f, "c")];

        let plan = preview(&f, &["sync", "--dry-run"], true);
        let output = terminal(&f, &[], "yes\n", "", true);

        assert!(!plan.contains("Would switch") && !plan.contains("Would replay"));
        for text in [plan, output] {
            assert!(
                text.contains("1 local branch eligible for deletion:\n  a\n"),
                "{text}"
            );
            assert!(!text.contains("cannot return"), "{text}");
        }
        assert_eq!(git(&f, &["branch", "--list", "a"]), "");
        assert_eq!(git(&f, &["branch", "--show-current"]), "b");
        assert_eq!([oid(&f, "b"), oid(&f, "c")], before);
        assert!(rows(&f).contains(&format!("refs/heads/c\trefs/heads/trunk\t{}", before[0])));
    }

    #[test]
    fn duplicate_checkout_blocks_a_planned_return_to_trunk_after_replay() {
        let f = setup();
        land(&f, "a");
        git(&f, &["fetch", "origin", "trunk:trunk"]);
        git(&f, &["switch", "trunk"]);
        git(&f, &["worktree", "add", "--force", "../linked", "trunk"]);
        let tip = oid(&f, "a");

        let blocked = preview(&f, &["sync", "--stack", "a", "--dry-run"], false);
        let output = terminal(&f, &["--stack", "a"], "yes\n", "", false);

        assert!(blocked.contains("trunk is checked out"), "{blocked}");
        assert!(
            output.contains("Git switch failed") && !output.contains(QUESTION),
            "{output}"
        );
        assert_eq!(git(&f, &["branch", "--show-current"]), "c");
        assert_eq!(oid(&f, "a"), tip);
    }

    #[test]
    fn partial_preview_discounts_only_the_checkout_that_will_move() {
        let f = setup();
        fork_mobile(&f);
        land(&f, "c");
        git(&f, &["worktree", "add", "--force", "../linked", "c"]);
        let blocked = preview(&f, &["sync", "--dry-run"], false);
        assert!(blocked.contains("cannot restore"), "{blocked}");
        git(&f, &["fetch", "origin", "trunk:trunk"]);

        let plan = preview(&f, &["sync", "--dry-run"], true);
        let output = terminal(&f, &[], "y\n", "", true);

        assert!(
            plan.split_once("Would replay mobile")
                .unwrap()
                .1
                .contains("Would switch to trunk"),
            "{plan}"
        );
        for text in [plan, output] {
            assert!(
                text.contains("2 local branches eligible for deletion:\n  a\n  b\n"),
                "{text}"
            );
        }
        assert_eq!(git(&f, &["branch", "--show-current"]), "trunk");
    }

    #[test]
    fn previews_and_deletes_only_reviewed_branches_even_in_quiet_mode() {
        let f = setup();
        land(&f, "c");
        land(&f, "other");
        git(&f, &["branch", "keep", "b"]);
        git(&f, &["config", "branch.a.description", "landed"]);
        let upstream = remote(&f, &["show-ref"]);
        let protected = || ["keep", "other"].map(|name| oid(&f, name));
        let before = protected();
        let list = "3 local branches eligible for deletion:\n  a\n  b\n  c\n";

        let plan = preview(&f, &["sync", "--dry-run", "-q"], true);
        let preview_output = terminal(&f, &["--dry-run", "-q"], "y\n", "", true);
        let output = terminal(&f, &["-q"], "YES\n", "", true);

        assert!(plan.contains(list) && !plan.contains(QUESTION), "{plan}");
        assert!(
            plan.contains("Would switch to trunk\nWould untrack landed a"),
            "{plan}"
        );
        for text in [&plan, &output] {
            assert_eq!(text.matches(list).count(), 1, "{text}");
            assert!(!text.contains("in use by a worktree"), "{text}");
        }
        assert_eq!(preview_output, plan);
        assert!(
            output
                .split_once(list)
                .is_some_and(|(_, rest)| rest.contains(QUESTION)),
            "{output}"
        );
        assert_eq!(protected(), before);
        assert_eq!(remote(&f, &["show-ref"]), upstream);
        assert_eq!(oid(&f, "trunk"), remote(&f, &["rev-parse", "trunk"]));
        assert_eq!(git(&f, &["branch", "--show-current"]), "trunk");
        assert_eq!(git(&f, &["branch", "--list", "a", "b", "c"]), "");
        assert!(!git(&f, &["config", "--list"]).contains("branch.a.description"));
        assert!(rows(&f).contains("refs/heads/other\t"));
    }

    #[test]
    fn deletes_literal_option_and_ref_like_names_without_touching_their_aliases() {
        let f = setup();
        land(&f, "b");
        let state = rows(&f)
            .replace("refs/heads/a\t", "refs/heads/-D\t")
            .replace("refs/heads/b\t", "refs/heads/refs/heads/a\t");
        let mut lines: Vec<_> = state.split_inclusive('\n').collect();
        lines[2..].sort();
        fs::write(f.root.join("repo/.git/butter-stacks"), lines.concat()).unwrap();
        git(&f, &["update-ref", "refs/heads/-D", "a"]);
        git(&f, &["update-ref", "refs/heads/refs/heads/a", "b"]);
        let aliases = || ["refs/heads/a", "refs/heads/b"].map(|name| oid(&f, name));
        let before = aliases();

        let output = terminal(&f, &[], "y\n", "", true);

        assert!(output.contains("  -D\n  refs/heads/a\n"), "{output}");
        assert_eq!(aliases(), before);
        assert_eq!(
            git(&f, &["branch", "--list", "--", "-D", "refs/heads/a"]),
            ""
        );
    }

    #[test]
    fn stays_on_the_original_when_current_trunk_is_occupied() {
        for (f, answer) in [
            (setup_single_child(), "y\n"),
            (setup(), "n\n"),
            (setup(), "y\n"),
        ] {
            land(&f, "c");
            git(&f, &["fetch", "origin", "trunk:trunk"]);
            git(&f, &["worktree", "add", "../linked", "trunk"]);
            let file = f.root.join("linked/c");
            fs::write(&file, "mine").unwrap();
            let tip = oid(&f, "c");
            let trunk = oid(&f, "trunk");
            let has_others = rows(&f).contains("refs/heads/a\t");

            let plan = preview(&f, &["sync", "--dry-run"], true);
            let output = terminal(&f, &[], answer, "", true);

            for text in [&plan, &output] {
                assert!(
                    text.contains("trunk is checked out") && text.contains("linked"),
                    "{text}"
                );
                assert!(!text.contains("in use by a worktree"), "{text}");
                assert_eq!(
                    text.contains("eligible for deletion:\n  a\n  b\n"),
                    has_others,
                    "{text}"
                );
                assert!(!text.contains("\n  c\n"), "{text}");
            }
            assert_eq!(output.contains(QUESTION), has_others);
            assert_eq!(git(&f, &["branch", "--show-current"]), "c");
            assert_eq!(oid(&f, "c"), tip);
            assert_eq!(oid(&f, "trunk"), trunk);
            assert_eq!(
                git(&f, &["-C", "../linked", "branch", "--show-current"]),
                "trunk"
            );
            assert_eq!(fs::read(file).unwrap(), b"mine");
            assert_eq!(
                git(
                    &f,
                    &["branch", "--format=%(refname:short)", "--list", "a", "b"]
                ),
                if answer == "n\n" { "a\nb" } else { "" }
            );
            assert!(!rows(&f).contains("refs/heads/c\t"));
        }
    }

    #[test]
    fn discounts_only_one_checkout_of_the_vacated_tip() {
        let f = setup_landed();
        git(&f, &["worktree", "add", "--force", "../linked", "c"]);
        let tip = oid(&f, "c");

        let plan = preview(&f, &["sync", "--dry-run"], true);
        let output = terminal(&f, &[], "y\n", "", true);

        for text in [plan, output] {
            assert!(text.contains("in use by a worktree"), "{text}");
            assert!(!text.contains(QUESTION) && !text.contains("eligible for deletion"));
        }
        assert_eq!(oid(&f, "c"), tip);
        assert_eq!(git(&f, &["branch", "--show-current"]), "trunk");
    }

    #[test]
    fn preserves_synced_branches_without_explicit_consent() {
        for answer in ["n\n", "\n", ""] {
            let f = setup_landed();
            let tip = oid(&f, "c");
            let args = if answer.is_empty() {
                &["--no-interactive"][..]
            } else {
                &[]
            };

            let output = terminal(&f, args, answer, "", true);

            assert_eq!(output.contains(QUESTION), !answer.is_empty(), "{output}");
            assert_eq!(oid(&f, "c"), tip);
            assert_eq!(git(&f, &["branch", "--show-current"]), "trunk");
            assert!(!rows(&f).contains("refs/heads/c\t"));
        }
    }

    #[test]
    fn cancels_cleanup_without_undoing_sync_or_deleting_branches() {
        for answer in ["\x04", "yes\x04", "y\x03", "yes\x1b"] {
            let f = setup_landed();
            let tip = oid(&f, "c");

            let text = terminal(&f, &["-q"], answer, "", false);

            assert!(text.contains("Sync completed"), "{text}");
            assert_eq!(text.matches("✖ Cleanup cancelled").count(), 1, "{text}");
            assert!(
                !text.contains("<canceled>") && !text.contains("bs:"),
                "{text}"
            );
            assert_eq!(oid(&f, "c"), tip);
            assert_eq!(git(&f, &["branch", "--show-current"]), "trunk");
            assert!(!rows(&f).contains("refs/heads/c\t"));
        }
    }

    #[test]
    fn excludes_occupied_branches_and_never_prompts_after_failure() {
        let f = setup();
        land(&f, "b");
        git(&f, &["switch", "b"]);
        git(&f, &["worktree", "add", "../linked", "a"]);

        let plan = preview(&f, &["sync", "--dry-run"], true);
        let output = terminal(&f, &[], "y\n", "", true);
        let failed = terminal(&setup_occupied_fork(), &[], "y\n", "", false);

        for text in [plan, output] {
            assert!(
                text.contains("1 local branch eligible for deletion:\n  b\n"),
                "{text}"
            );
        }
        assert!(!failed.contains(QUESTION) && !failed.contains("eligible for deletion"));
        assert_eq!(git(&f, &["branch", "--show-current"]), "trunk");
        assert_eq!(git(&f, &["branch", "--list", "b"]), "");
        assert_eq!(oid(&f, "a"), remote(&f, &["rev-parse", "origin/a"]));
    }

    #[test]
    fn rechecks_moved_symbolic_and_occupied_refs_after_confirmation() {
        let f = setup();
        land(&f, "c");
        git(&f, &["switch", "trunk"]);
        git(&f, &["branch", "alias-target", "b"]);
        let tip = oid(&f, "b");
        let change = "git branch -f a other
                      git symbolic-ref refs/heads/b refs/heads/alias-target
                      git worktree add ../linked c";

        let output = terminal(&f, &["--stack", "a"], "y\n", change, true);

        assert!(output.contains("Skipped a: tip changed"), "{output}");
        assert!(output.contains("Skipped b: not a direct"), "{output}");
        assert!(
            output.contains("Skipped c: in use by a worktree"),
            "{output}"
        );
        assert_eq!(oid(&f, "a"), oid(&f, "other"));
        assert_eq!(
            git(&f, &["symbolic-ref", "refs/heads/b"]),
            "refs/heads/alias-target"
        );
        assert_eq!(oid(&f, "c^"), tip);
        assert!(!rows(&f).contains("refs/heads/c\t"));
    }

    #[test]
    fn never_adds_newly_vacated_branches_to_the_reviewed_list() {
        let f = setup();
        land(&f, "b");
        git(&f, &["worktree", "add", "../linked", "a"]);
        let tip = oid(&f, "a");

        let output = terminal(
            &f,
            &[],
            "y\n",
            "git worktree remove ../linked; git branch -D b",
            true,
        );

        assert!(
            output.contains("1 local branch eligible for deletion:\n  b\n"),
            "{output}"
        );
        assert!(
            output.contains("Skipped b: local branch missing"),
            "{output}"
        );
        assert_eq!(oid(&f, "a"), tip);
    }

    #[test]
    fn lets_git_protect_a_branch_reserved_by_a_detached_bisect() {
        let f = setup();
        land(&f, "a");
        let tip = oid(&f, "a");
        let change = "git worktree add ../linked a
                      git -C ../linked bisect start a a~2";

        let output = terminal(&f, &[], "y\n", change, true);

        assert!(output.contains("Skipped a: Git"), "{output}");
        assert_eq!(oid(&f, "a"), tip);
    }

    #[test]
    fn keeps_sync_and_continues_after_a_locked_ref() {
        let f = setup();
        land(&f, "b");
        let tip = oid(&f, "a");

        let output = terminal(&f, &[], "y\n", "touch .git/refs/heads/a.lock", true);

        assert!(
            output.contains("Skipped a: Git") && output.contains("lock"),
            "{output}"
        );
        assert!(output.contains("Deleted local branch b"), "{output}");
        assert_eq!(oid(&f, "a"), tip);
        assert_eq!(git(&f, &["branch", "--list", "b"]), "");
        assert_eq!(oid(&f, "c^"), oid(&f, "trunk"));
        assert!(!rows(&f).contains("refs/heads/a\t"));
    }

    #[test]
    fn rechecks_each_tip_after_prior_deletion_hooks() {
        let f = setup();
        land(&f, "b");
        let hook = "cat > .git/hooks/reference-transaction <<'EOF'
#!/bin/sh
if test \"$1\" = committed && grep -q ' refs/heads/a$'; then
    git update-ref refs/heads/b refs/heads/other
fi
EOF
chmod +x .git/hooks/reference-transaction";

        let output = terminal(&f, &[], "y\n", hook, true);

        assert!(output.contains("Skipped b: tip changed"), "{output}");
        assert_eq!(oid(&f, "b"), oid(&f, "other"));
        assert_eq!(git(&f, &["branch", "--list", "a"]), "");
    }

    #[test]
    fn deletes_verified_squashes_including_historical_bases() {
        let f = squash();
        let answers = [squash_layer(&f, "a", "trunk"), squash_layer(&f, "b", "a")];
        fs::write(f.root.join("answer"), answers.concat()).unwrap();

        let output = terminal(&f, &[], "y\n", "", true);

        assert!(
            output.contains("2 local branches eligible for deletion:\n  a\n  b\n"),
            "{output}"
        );
        assert_eq!(git(&f, &["branch", "--list", "a", "b"]), "");
        assert_eq!(oid(&f, "c^"), oid(&f, "trunk"));
    }
}

#[cfg(unix)]
fn squash() -> Fixture {
    let mut f = setup();
    remote(&f, &["merge", "--squash", "origin/a"]);
    remote(&f, &["commit", "-m", "squashed"]);
    let bin = f.root.join("bin");
    fs::create_dir(&bin).unwrap();
    for (name, script) in [
        (
            "git",
            r#"export GIT_ALLOW_PROTOCOL=file
if [ "$*" = "remote get-url -- origin" ]; then echo git@github.com:org/project.git; exit; fi
PATH=${PATH#*:} exec git "$@""#,
        ),
        (
            "gh",
            r#"test "$1 $2 $3 $4 $5" = 'pr list --repo github.com/org/project --head' || exit 1
head=$6
shift 6
base=any
if [ "$1" = --base ]; then
    test "$2" = trunk || exit 1
    base=$2
    shift 2
fi
echo "$head $base" >> ../queries
test "$1 $2 $3 $4 $5" = '--state merged --limit 2 --json' || exit 1
test "$6" = 'state,isCrossRepository,headRefName,baseRefName,headRefOid,mergeCommit' || exit 1
test "$7" = '--jq' && test -n "$8" || exit 1
if [ -f "../fail-$base" ]; then exit 1; fi
if [ "$base" = trunk ] && [ -f ../direct ]; then cat ../direct; exit; fi
awk -F '\t' -v head="$head" -v base="$base" '$3 == head && (base == "any" || $4 == base)' ../answer"#,
        ),
    ] {
        super::install_executable(&bin.join(name), &format!("#!/bin/sh\n{script}\n"), 0o755);
    }
    f.path =
        std::env::join_paths(std::iter::once(bin).chain(std::env::split_paths(&f.path))).unwrap();
    f
}

#[cfg(unix)]
fn squash_layer(f: &Fixture, head: &str, base: &str) -> String {
    if head != "a" {
        remote(f, &["merge", "--squash", &format!("origin/{head}")]);
        remote(f, &["commit", "-m", &format!("squash {head}")]);
    }
    let tip = oid(f, head);
    let merge = remote(f, &["rev-parse", "trunk"]);
    format!("MERGED\tfalse\t{head}\t{base}\t{tip}\t{merge}\n")
}

#[cfg(unix)]
#[test]
fn skips_all_squashed_layers_even_after_overlapping_trunk_edits() {
    let f = squash();
    let tips = || ["a", "b", "c"].map(|name| oid(&f, name));
    let before = tips();
    let answers =
        [("a", "trunk"), ("b", "a"), ("c", "b")].map(|(head, base)| squash_layer(&f, head, base));
    fs::write(f.root.join("answer"), answers.concat()).unwrap();
    fs::write(f.root.join("upstream/b"), "later edit").unwrap();
    remote(&f, &["commit", "-am", "follow-up"]);

    let plan = preview(&f, &["sync", "--dry-run"], true);

    assert!(!plan.contains("Would replay"), "{plan}");
    assert_eq!(plan.matches("Would untrack landed").count(), 3);
    assert_eq!(
        fs::read_to_string(f.root.join("queries")).unwrap(),
        "a trunk\nb trunk\nb any\nc trunk\nc any\n"
    );
    bs(&f, &["sync"]);
    assert_eq!(tips(), before);
    assert_eq!(git(&f, &["branch", "--show-current"]), "trunk");
    assert_eq!(oid(&f, "trunk"), remote(&f, &["rev-parse", "trunk"]));
    for head in ["a", "b", "c"] {
        assert!(!rows(&f).contains(&format!("refs/heads/{head}\t")));
    }
}

#[cfg(unix)]
#[test]
fn recognizes_a_historical_base_after_an_earlier_sync_reparented_the_root() {
    let f = squash();
    let other = oid(&f, "other");
    let before = rows(&f);
    let untouched = before
        .lines()
        .find(|s| s.starts_with("refs/heads/other\t"))
        .unwrap();
    fs::write(f.root.join("answer"), squash_layer(&f, "a", "trunk")).unwrap();
    bs(&f, &["sync"]);
    assert_survivors(&f);
    let b = oid(&f, "b");
    fs::write(f.root.join("answer"), squash_layer(&f, "b", "a")).unwrap();
    git(&f, &["fetch", "origin", "trunk:trunk"]);

    let plan = preview(&f, &["sync", "--dry-run"], true);

    assert!(plan.contains("Would untrack landed b"), "{plan}");
    assert!(plan.contains("Would replay c") && !plan.contains("Would replay b"));
    bs(&f, &["sync"]);
    assert_eq!(oid(&f, "b"), b);
    assert_eq!(oid(&f, "c^"), oid(&f, "trunk"));
    assert_eq!(git(&f, &["log", "--format=%s", "trunk..c"]), "c");
    assert_eq!(oid(&f, "other"), other);
    assert!(rows(&f).contains(untouched));
    assert!(!rows(&f).contains("refs/heads/b\t"));
}

#[cfg(unix)]
#[test]
fn keeps_an_empty_sibling_of_squashed_layers_tracked_on_trunk() {
    let f = squash();
    git(&f, &["switch", "a"]);
    bs(&f, &["create", "empty", "--no-interactive"]);
    git(&f, &["switch", "c"]);
    let answers =
        [("a", "trunk"), ("b", "a"), ("c", "b")].map(|(head, base)| squash_layer(&f, head, base));
    fs::write(f.root.join("answer"), answers.concat()).unwrap();

    let plan = preview(&f, &["sync", "--dry-run"], true);

    assert!(
        plan.contains("Would reparent empty from a to trunk"),
        "{plan}"
    );
    assert_eq!(plan.matches("Would untrack landed").count(), 3);
    for head in ["a", "b", "c"] {
        assert!(!plan.contains(&format!("Would replay {head}")));
    }
    bs(&f, &["sync"]);
    assert!(plan.contains("Would switch to trunk"), "{plan}");
    assert_eq!(git(&f, &["branch", "--show-current"]), "trunk");
    assert_eq!(oid(&f, "empty"), oid(&f, "trunk"));
    assert!(rows(&f).contains(&format!(
        "refs/heads/empty\trefs/heads/trunk\t{}",
        oid(&f, "trunk")
    )));
}

#[cfg(unix)]
#[test]
fn verifies_squash_without_replaying_parent_commits() {
    let f = squash();
    let head = oid(&f, "a");
    let merge = remote(&f, &["rev-parse", "trunk"]);
    fs::write(f.root.join("upstream/a"), "post-merge change").unwrap();
    remote(&f, &["commit", "-am", "follow-up"]);
    fs::write(
        f.root.join("answer"),
        format!("MERGED\tfalse\ta\ttrunk\t{head}\t{merge}\n"),
    )
    .unwrap();

    let plan = preview(&f, &["sync", "--dry-run"], true);
    assert!(plan.contains("Would untrack landed a"), "{plan}");
    assert!(
        plan.contains("Would replay b") && plan.contains("Would replay c"),
        "{plan}"
    );
    bs(&f, &["sync"]);

    assert_survivors(&f);
    assert_eq!(oid(&f, "a"), head);
    assert_eq!(git(&f, &["show", "c:a"]), "post-merge change");
    assert_eq!(oid(&f, "trunk"), remote(&f, &["rev-parse", "trunk"]));
}

#[cfg(unix)]
#[test]
fn fork_c_verified_squash_replays_both_arms() {
    let f = squash();
    fork_mobile(&f);
    let head = oid(&f, "a");
    let merge = remote(&f, &["rev-parse", "trunk"]);
    fs::write(
        f.root.join("answer"),
        format!("MERGED\tfalse\ta\ttrunk\t{head}\t{merge}\n"),
    )
    .unwrap();

    bs(&f, &["sync"]);

    assert_survivors(&f);
    assert_eq!(oid(&f, "mobile^"), oid(&f, "trunk"));
}

fn fork_mobile(f: &Fixture) {
    git(f, &["switch", "a"]);
    bs(f, &["create", "mobile", "--no-interactive"]);
    commit(f, "mobile", "mobile");
    git(f, &["switch", "c"]);
}

#[test]
fn fork_c_partial_landing_reparents_each_first_survivor() {
    let f = setup();
    fork_mobile(&f);
    land(&f, "b");
    let untouched = || {
        [
            oid(&f, "a"),
            oid(&f, "b"),
            oid(&f, "other"),
            remote(&f, &["show-ref"]),
        ]
    };
    let before = untouched();
    git(&f, &["switch", "mobile"]);

    let plan = preview(&f, &["sync", "--dry-run"], true);

    let mut lines = plan.lines();
    for action in [
        "Would untrack landed a",
        "Would untrack landed b",
        "Would reparent c from b to trunk",
        "Would reparent mobile from a to trunk",
        "Would replay c",
        "Would replay mobile",
    ] {
        assert!(lines.any(|line| line.contains(action)), "{plan}");
    }
    assert!(!plan.contains("other"), "{plan}");
    bs(&f, &["sync"]);

    assert_eq!(untouched(), before);
    for branch in ["c", "mobile"] {
        assert_eq!(oid(&f, &format!("{branch}^")), oid(&f, "trunk"));
        assert!(rows(&f).contains(&format!(
            "refs/heads/{branch}\trefs/heads/trunk\t{}",
            oid(&f, "trunk")
        )));
    }
}

#[test]
fn fork_c_unsafe_sibling_blocks_all_tracking_changes() {
    let f = setup();
    fork_mobile(&f);
    land(&f, "a");
    let before = rows(&f).replace(
        &format!("refs/heads/mobile\trefs/heads/a\t{}", oid(&f, "a")),
        &format!("refs/heads/mobile\trefs/heads/a\t{}", oid(&f, "a^")),
    );
    fs::write(f.root.join("repo/.git/butter-stacks"), &before).unwrap();
    let b = oid(&f, "b");

    let error = reject(&f, &["sync"]);

    assert!(error.contains("mobile"), "{error}");
    assert_eq!(rows(&f), before);
    assert_eq!(oid(&f, "b"), b);
    assert_eq!(oid(&f, "trunk"), remote(&f, &["rev-parse", "trunk"]));
}

#[test]
fn global_options_keep_successful_sync_and_no_op_silent() {
    let f = setup();
    land(&f, "a");

    for _ in 0..2 {
        let out = f.run_butter(&f.root.join("repo"), &["sync", "-q"]);

        assert!(
            out.status.success() && out.stdout.is_empty() && out.stderr.is_empty(),
            "{out:?}"
        );
        assert_survivors(&f);
    }
}

#[cfg(unix)]
#[test]
fn global_options_report_switch_before_sync_clean_check_fails() {
    let f = setup();
    land(&f, "a");
    let trunk = oid(&f, "trunk");
    let hook = f.root.join("repo/.git/hooks/post-checkout");
    super::install_executable(
        &hook,
        "#!/bin/sh\necho changed > generated\ngit add generated\n",
        0o755,
    );

    let out = f.run_butter(&f.root.join("repo"), &["sync", "-q"]);

    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
    assert_eq!(git(&f, &["branch", "--show-current"]), "trunk");
    assert_eq!(oid(&f, "trunk"), trunk);
    let error = String::from_utf8(out.stderr).unwrap();
    assert!(error.contains("tracked changes"), "{error}");
    assert_eq!(error.matches("switched to trunk").count(), 1, "{error}");
    assert!(!error.contains("Fast-forwarded"));
}

#[cfg(unix)]
#[test]
fn global_options_confirm_fast_forward_even_if_restore_fails() {
    let f = setup();
    land(&f, "a");
    let trunk = remote(&f, &["rev-parse", "trunk"]);
    let hook = f.root.join("repo/.git/hooks/post-merge");
    super::install_executable(&hook, "#!/bin/sh\necho changed >> a\n", 0o755);

    let out = f.run_butter(&f.root.join("repo"), &["sync", "-q"]);

    assert!(!out.status.success() && out.stdout.is_empty());
    let error = String::from_utf8(out.stderr).unwrap();
    assert!(
        error.contains(&format!("Fast-forwarded trunk to {trunk}")),
        "{error}"
    );
    assert!(!error.contains("Untracked landed"));
    assert!(error.contains("switched to trunk"), "{error}");
    assert_eq!(oid(&f, "trunk"), trunk);
    assert_eq!(git(&f, &["branch", "--show-current"]), "trunk");
}

fn setup_occupied_fork() -> Fixture {
    let f = setup();
    fork_mobile(&f);
    land(&f, "a");
    git(&f, &["worktree", "add", "../linked", "mobile"]);
    f
}

#[test]
#[cfg(unix)]
fn color_keeps_sync_progress_neutral_before_an_occupied_worktree() {
    let f = setup_occupied_fork();
    let trunk = remote(&f, &["rev-parse", "trunk"]);
    let preview = f.terminal(
        super::Terminal::Stdout(120),
        &["sync", "-q", "--dry-run"],
        true,
    );

    let error = f.terminal_error(&["sync", "--quiet"]);

    assert!(preview.contains("\x1b[1mWould untrack\x1b[0m landed a\n"));
    assert!(preview.contains("\x1b[1mWould reparent\x1b[0m b from a to trunk"));
    let (progress, fault) = error.split_once("\x1b[33mbs:\x1b[0m ").unwrap();
    assert_eq!(
        progress,
        format!(
            "Fast-forwarded trunk to {trunk}\nRefreshed refs/remotes/origin/trunk to {trunk}\nUntracked landed a\nrestacked b onto trunk\nrestacked c onto b\n"
        )
    );
    assert!(fault.contains("\x1b[1mGit switch\x1b[0m \x1b[33mfailed\x1b[0m: "));
    assert!(fault.contains(&format!(
        "Bash: \x1b[36mcd -- '{}'\x1b[0m",
        f.root.join("linked").display()
    )));
    assert!(fault.ends_with("\n  `\x1b[36mbs restack --stack 'mobile'\x1b[0m`\n"));
    assert_survivors(&f);
}

#[test]
fn global_options_report_confirmed_trunk_landing_and_replay_on_late_failure() {
    let f = setup_occupied_fork();
    let trunk = remote(&f, &["rev-parse", "trunk"]);
    let plan = preview(&f, &["-q", "sync", "--dry-run"], true);
    assert!(plan.contains("Would fast-forward"));

    let out = f.run_butter(&f.root.join("repo"), &["sync", "--quiet"]);

    assert!(!out.status.success() && out.stdout.is_empty());
    let error = String::from_utf8(out.stderr).unwrap();
    assert!(
        error.contains(&format!("Fast-forwarded trunk to {trunk}")),
        "{error}"
    );
    for text in [
        "Untracked landed a",
        "restacked b onto trunk",
        "restacked c onto b",
        "bs restack --stack 'mobile'",
    ] {
        assert!(error.contains(text), "{error}");
    }
    assert!(!error.contains("restacked mobile"));
    assert!(!error.contains("switched to trunk"), "{error}");
    assert_survivors(&f);
}

#[test]
fn fork_c_split_interruption_skips_finished_root_on_retry() {
    let f = setup();
    fork_mobile(&f);
    land(&f, "a");
    git(&f, &["worktree", "add", "../linked", "mobile"]);
    let mobile = oid(&f, "mobile");

    let error = reject(&f, &["sync"]);

    assert!(error.contains("bs restack --stack 'mobile'"), "{error}");
    assert!(!error.contains("bs restack --stack 'b'"), "{error}");
    assert_survivors(&f);
    assert_eq!(oid(&f, "mobile"), mobile);
    let completed = oid(&f, "c");
    git(&f, &["worktree", "remove", "../linked"]);
    git(&f, &["switch", "trunk"]);
    bs(&f, &["restack", "--stack", "mobile"]);
    assert_eq!(oid(&f, "mobile^"), oid(&f, "trunk"));
    assert_eq!(oid(&f, "c"), completed);
}

#[test]
fn fork_c_split_conflict_resumes_or_prints_each_unfinished_root() {
    for action in ["continue", "abort"] {
        let f = setup();
        fork_mobile(&f);
        land(&f, "a");
        fs::write(f.root.join("upstream/b"), "incoming").unwrap();
        remote(&f, &["add", "b"]);
        remote(&f, &["commit", "-m", "conflict"]);
        git(&f, &["switch", "a"]);
        let before = [oid(&f, "b"), oid(&f, "mobile")];
        let error = reject(&f, &["sync"]);
        assert!(error.contains("Finished: 0\nPending: 2\n"), "{error}");
        assert!(error.ends_with(concat!(
            "Retry from trunk:\n  `git switch 'trunk'`\n",
            "  `bs restack --stack 'b'`\n  `bs restack --stack 'mobile'`\n"
        )));
        if action == "continue" {
            fs::write(f.root.join("repo/b"), "resolution").unwrap();
            git(&f, &["add", "b"]);
        }

        let output = bs(&f, &[action]);

        assert_eq!(git(&f, &["branch", "--show-current"]), "trunk");
        if action == "continue" {
            assert_survivors(&f);
            assert_eq!(oid(&f, "mobile^"), oid(&f, "trunk"));
        } else {
            for branch in ["b", "mobile"] {
                assert!(
                    output.contains(&format!("bs restack --stack '{branch}'")),
                    "{output}"
                );
                assert!(rows(&f).contains(&format!(
                    "refs/heads/{branch}\trefs/heads/trunk\t{}",
                    oid(&f, "a")
                )));
            }
            assert_eq!([oid(&f, "b"), oid(&f, "mobile")], before);
        }
    }
}

#[cfg(unix)]
#[test]
fn rejects_failed_ambiguous_or_mismatched_squash_evidence() {
    let f = squash();
    let before = rows(&f);
    let head = oid(&f, "a");
    let merge = remote(&f, &["rev-parse", "trunk"]);
    let valid = format!("MERGED\tfalse\ta\ttrunk\t{head}\t{merge}\n");
    let nonancestor = oid(&f, "c");
    let missing = "f".repeat(merge.len());
    let invalid = "cannot verify a unique merged PR for a";
    let assert_queries = |expected: &str| {
        let path = f.root.join("queries");
        assert_eq!(fs::read_to_string(&path).unwrap(), expected);
        fs::write(path, "").unwrap();
    };

    assert!(preview(&f, &["sync", "--dry-run"], false).contains("gh could not verify a"));
    assert!(reject(&f, &["sync"]).contains("gh could not verify a"));
    assert_eq!(oid(&f, "trunk"), merge);
    assert_eq!(rows(&f), before);
    assert_queries("a trunk\na trunk\n");

    fs::write(f.root.join("answer"), "").unwrap();
    for answer in [
        valid.replace("trunk", "other"),
        valid.repeat(2),
        valid.replace(&merge, &nonancestor),
    ] {
        fs::write(f.root.join("direct"), answer).unwrap();
        assert!(reject(&f, &["sync"]).contains(invalid));
        assert_eq!(rows(&f), before);
        assert_queries("a trunk\n");
    }
    fs::remove_file(f.root.join("direct")).unwrap();

    fs::write(f.root.join("fail-any"), "").unwrap();
    assert!(preview(&f, &["sync", "--dry-run"], false).contains("gh could not verify a"));
    assert_queries("a trunk\na any\n");
    fs::remove_file(f.root.join("fail-any")).unwrap();

    let historical = valid.replace("trunk", "previous");
    for answer in [
        historical.replace("previous", ""),
        historical.replace("previous", "bad..name"),
        historical.replace(&head, &oid(&f, "a^")),
        historical.replace(&merge, &nonancestor),
        historical.replace(&merge, &missing),
    ] {
        fs::write(f.root.join("answer"), answer).unwrap();
        assert!(preview(&f, &["sync", "--dry-run"], false).contains(invalid));
        assert_queries("a trunk\na any\n");
        assert!(reject(&f, &["sync"]).contains(invalid));
        assert_eq!(rows(&f), before);
        assert_queries("a trunk\na any\n");
    }

    fs::write(f.root.join("answer"), "").unwrap();
    let plan = preview(&f, &["sync", "--dry-run"], true);
    assert_queries("a trunk\na any\n");
    assert!(plan.contains("Would replay a") && !plan.contains("Would untrack"));
    assert_eq!(rows(&f), before);
    bs(&f, &["sync"]);
    assert_queries("a trunk\na any\n");
    assert!(rows(&f).contains(&format!("refs/heads/a\trefs/heads/trunk\t{merge}")));
}

#[test]
fn protects_unpublished_parent_work_and_stale_cutoffs() {
    let f = setup();
    land(&f, "a");
    git(&f, &["switch", "a"]);
    let before = rows(&f);
    commit(&f, "local", "unpublished");
    let local = oid(&f, "a");

    assert!(reject(&f, &["sync"]).contains("local"));
    assert_eq!(oid(&f, "a"), local);
    git(&f, &["branch", "-f", "b", "other"]);
    assert!(reject(&f, &["sync"]).contains("cutoff"));
    assert_eq!(rows(&f), before);
}

#[test]
fn refuses_a_reachable_cutoff_that_would_replay_landed_work() {
    let f = setup();
    land(&f, "a");
    let before = rows(&f).replace(&oid(&f, "a"), &oid(&f, "a^"));
    fs::write(f.root.join("repo/.git/butter-stacks"), &before).unwrap();
    let b = oid(&f, "b");

    let error = reject(&f, &["sync"]);

    assert!(error.contains("cutoff") && error.contains("b"), "{error}");
    assert_eq!(oid(&f, "b"), b);
    assert_eq!(rows(&f), before);
}

#[test]
fn refuses_to_drop_unlanded_work_after_a_parent_rewind() {
    let f = setup();
    git(&f, &["branch", "-f", "a", "a^"]);
    remote(&f, &["merge", "--ff-only", "origin/a^"]);
    let before = rows(&f);
    let b = oid(&f, "b");

    let error = reject(&f, &["sync"]);

    assert!(error.contains("cutoff") && error.contains("b"), "{error}");
    assert_eq!(oid(&f, "b"), b);
    assert_eq!(rows(&f), before);
}

#[test]
fn preserves_unpublished_parent_work_when_a_divergent_replacement_lands() {
    let f = setup();
    git(&f, &["switch", "other"]);
    commit(&f, "unpublished", "local only");
    bs(&f, &["create", "child", "--no-interactive"]);
    commit(&f, "child", "child work");
    git(&f, &["branch", "-f", "other", "other^"]);
    git(&f, &["switch", "other"]);
    commit(&f, "replacement", "different work");
    git(&f, &["switch", "child"]);
    remote(&f, &["fetch", "origin", "other"]);
    remote(&f, &["merge", "--ff-only", "FETCH_HEAD"]);
    let before = rows(&f);
    let child = oid(&f, "child");

    let error = reject(&f, &["sync"]);

    assert!(
        error.contains("cutoff for child") && error.contains("reconcile"),
        "{error}"
    );
    assert_eq!(oid(&f, "child"), child);
    assert_eq!(git(&f, &["branch", "--show-current"]), "child");
    assert_eq!(
        fs::read(f.root.join("repo/unpublished")).unwrap(),
        b"local only"
    );
    assert_eq!(rows(&f), before);
}

#[test]
fn validates_the_surviving_range_against_its_new_parent_before_untracking() {
    let f = setup();
    git(&f, &["switch", "a"]);
    git(&f, &["merge", "--no-ff", "--no-edit", "other"]);
    git(&f, &["branch", "-f", "b", "HEAD"]);
    git(&f, &["switch", "b"]);
    commit(&f, "content", "survivor");
    remote(&f, &["fetch", "origin", "a"]);
    land(&f, "a");
    let before = rows(&f);

    let error = reject(&f, &["sync"]);

    assert!(
        error.contains("non-linear") || error.contains("cutoff"),
        "{error}"
    );
    assert_eq!(rows(&f), before);
}

#[test]
fn empty_root_is_not_evidence_of_landing() {
    let f = setup();
    git(&f, &["switch", "trunk"]);
    bs(&f, &["create", "empty", "--no-interactive"]);
    let before = rows(&f);

    bs(&f, &["sync"]);

    assert_eq!(rows(&f), before);
}

fn assert_duplicate_trunk_blocks_fast_forward(dry_run: bool) {
    let f = setup();
    land(&f, "c");
    git(&f, &["switch", "trunk"]);
    git(&f, &["worktree", "add", "--force", "../linked", "trunk"]);
    let linked = f.root.join("linked");
    fs::write(linked.join("a"), "local work").unwrap();
    let admin = std::path::PathBuf::from(git(
        &f,
        &["-C", "../linked", "rev-parse", "--absolute-git-dir"],
    ));
    let snapshot = || {
        let files = fs::read_dir(&linked)
            .unwrap()
            .map(|entry| {
                let entry = entry.unwrap();
                (entry.file_name(), fs::read(entry.path()).unwrap())
            })
            .collect::<std::collections::BTreeMap<_, _>>();
        (
            oid(&f, "trunk"),
            rows(&f),
            fs::read(admin.join("HEAD")).unwrap(),
            fs::read(admin.join("index")).unwrap(),
            files,
        )
    };
    let before = snapshot();

    let error = if dry_run {
        preview(&f, &["sync", "--stack", "a", "--dry-run"], false)
    } else {
        reject(&f, &["sync", "--stack", "a"])
    };

    assert!(error.contains("linked"), "{error}");
    assert_eq!(snapshot(), before);
}

#[test]
fn duplicate_trunk_blocks_fast_forward_preview() {
    assert_duplicate_trunk_blocks_fast_forward(true);
}

#[test]
fn duplicate_trunk_blocks_fast_forward_execution() {
    assert_duplicate_trunk_blocks_fast_forward(false);
}

#[test]
fn respects_operations_local_files_and_occupied_worktrees() {
    let f = setup();
    land(&f, "a");
    let before = rows(&f);
    let trunk = oid(&f, "trunk");
    let marker = f.root.join("repo/.git/MERGE_HEAD");
    fs::write(&marker, &trunk).unwrap();
    assert!(reject(&f, &["sync"]).contains("git status"));
    fs::remove_file(marker).unwrap();
    git(&f, &["worktree", "add", "../linked", "trunk"]);
    assert!(preview(&f, &["sync", "--dry-run"], false).contains("linked"));
    assert!(reject(&f, &["sync"]).contains("linked"));
    assert_eq!(oid(&f, "trunk"), trunk);
    git(&f, &["worktree", "remove", "../linked"]);
    git(&f, &["switch", "trunk"]);
    fs::write(f.root.join("repo/.git/info/exclude"), "extra\n").unwrap();
    fs::write(f.root.join("repo/extra"), "mine").unwrap();

    assert!(preview(&f, &["sync", "--stack", "a", "--dry-run"], false).contains("extra"));
    assert!(reject(&f, &["sync", "--stack", "a"]).contains("extra"));

    assert_eq!(fs::read(f.root.join("repo/extra")).unwrap(), b"mine");
    assert_eq!(rows(&f), before);
    assert_eq!(oid(&f, "trunk"), trunk);
}

#[test]
fn resumes_from_saved_cutoff_after_checkout_is_blocked() {
    let f = setup();
    land(&f, "a");
    git(&f, &["switch", "a"]);
    git(&f, &["worktree", "add", "../linked", "b"]);

    let error = reject(&f, &["sync"]);

    assert!(
        error.contains("bs restack") && error.contains("linked"),
        "{error}"
    );
    assert!(rows(&f).contains(&format!("refs/heads/b\trefs/heads/trunk\t{}", oid(&f, "a"))));
    git(&f, &["worktree", "remove", "../linked"]);
    git(&f, &["switch", "b"]);
    bs(&f, &["restack"]);
    assert_survivors(&f);
}

#[test]
fn continues_or_aborts_conflict_and_returns_to_trunk_after_landing() {
    for action in ["continue", "abort"] {
        let f = setup();
        land(&f, "a");
        fs::write(f.root.join("upstream/b"), "incoming").unwrap();
        remote(&f, &["add", "b"]);
        remote(&f, &["commit", "-m", "conflict"]);
        git(&f, &["switch", "a"]);
        let before = [oid(&f, "b"), oid(&f, "c")];
        assert!(reject(&f, &["sync"]).contains("bs continue"));
        if action == "continue" {
            fs::write(f.root.join("repo/b"), "resolution").unwrap();
            git(&f, &["add", "b"]);
        }

        bs(&f, &[action]);

        assert_eq!(git(&f, &["branch", "--show-current"]), "trunk");
        if action == "continue" {
            assert_survivors(&f);
            assert_eq!(git(&f, &["show", "c:b"]), "resolution");
        } else {
            assert_eq!([oid(&f, "b"), oid(&f, "c")], before);
            assert!(
                rows(&f).contains(&format!("refs/heads/b\trefs/heads/trunk\t{}", oid(&f, "a")))
            );
        }
    }
}
