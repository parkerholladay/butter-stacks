use super::*;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    time::SystemTime,
};

fn setup() -> Fixture {
    let f = super::setup();
    // Finish Git maintenance before snapshotting every file, including transient locks.
    git(&f, &["config", "maintenance.autoDetach", "false"]);
    f
}

fn snapshot(dir: &Path) -> BTreeMap<PathBuf, (Vec<u8>, SystemTime)> {
    let mut files = BTreeMap::new();
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            files.extend(snapshot(&path));
        } else {
            let modified = path.metadata().unwrap().modified().unwrap();
            files.insert(path.clone(), (fs::read(path).unwrap(), modified));
        }
    }
    files
}

fn preview(f: &Fixture, args: &[&str], success: bool) -> String {
    let before = snapshot(&f.root);

    let output = f.run_butter(&f.root.join("repo"), args);

    let after = snapshot(&f.root);
    for path in before.keys().chain(after.keys()) {
        assert_eq!(before.get(path), after.get(path), "{path:?}");
    }
    let error = String::from_utf8(output.stderr).unwrap();
    assert_eq!(output.status.success(), success, "{args:?}: {error}");
    if success {
        String::from_utf8(output.stdout).unwrap()
    } else {
        error
    }
}

#[test]
fn refresh_seeds_healthy_relatives_and_updates_changed_tips_once() {
    let f = setup();
    add_layer(&f, "outside", "trunk");
    add_chain(&f, &["base", "middle", "tip"]);
    let repo = f.root.join("repo");
    let tips = repo.join(".git/butter-stacks-tips");
    fs::remove_file(&tips).unwrap();
    let metadata = fs::read(repo.join(".git/butter-stacks")).unwrap();

    let dry = preview(&f, &["track", "--refresh", "middle", "--dry-run"], true);
    let applied = bs(&f, &["track", "--refresh", "middle"]);
    commit_empty(&f, &repo, "more");
    let changed = bs(&f, &["track", "--refresh"]);

    assert_eq!(dry.matches("Would save local tip").count(), 3);
    assert_eq!(applied.matches("Saved local tip").count(), 3);
    assert_eq!(changed.matches("Saved local tip").count(), 1);
    let saved: serde_json::Value = serde_json::from_slice(&fs::read(tips).unwrap()).unwrap();
    assert_eq!(saved["refs/heads/tip"][2], git(&f, &["rev-parse", "tip"]));
    assert!(saved.get("refs/heads/outside").is_none());
    assert_eq!(fs::read(repo.join(".git/butter-stacks")).unwrap(), metadata);
    assert!(preview(&f, &["track", "--refresh"], true).contains("already up to date"));
    autosquash(&f);
    assert!(preview(&f, &["ls", "--long"], true).contains("work on middle"));
}

#[test]
fn tip_only_refresh_preserves_crlf_tracking_and_saves_once() {
    let f = setup();
    add_layer(&f, "selected", "trunk");
    let tracking = f.root.join("repo/.git/butter-stacks");
    let crlf = fs::read_to_string(&tracking).unwrap().replace('\n', "\r\n");
    fs::write(&tracking, &crlf).unwrap();
    commit_empty(&f, &f.root.join("repo"), "new tip");

    let dry = preview(&f, &["track", "--refresh", "--dry-run"], true);
    let applied = bs(&f, &["track", "--refresh"]);

    assert_eq!(dry.matches("Would save local tip for selected").count(), 1);
    assert_eq!(applied.matches("Saved local tip for selected").count(), 1);
    assert_eq!(fs::read(&tracking).unwrap(), crlf.as_bytes());
    assert!(preview(&f, &["track", "--refresh"], true).contains("already up to date"));
}

#[cfg(unix)]
fn with_unreadable_tips(tips: &Path, run: impl FnOnce()) {
    use std::os::unix::fs::{PermissionsExt, symlink};

    let before = fs::read(tips).unwrap();
    let permissions = tips.metadata().unwrap().permissions();
    fs::set_permissions(tips, fs::Permissions::from_mode(0o000)).unwrap();
    let backup = tips.with_extension("backup");
    // Privileged test users can still read mode 000; exercise a dangling link instead.
    let can_bypass_permissions = fs::read(tips).is_ok();
    if can_bypass_permissions {
        fs::rename(tips, &backup).unwrap();
        symlink("missing-tips", tips).unwrap();
    }

    run();

    if can_bypass_permissions {
        assert_eq!(fs::read_link(tips).unwrap(), Path::new("missing-tips"));
        fs::rename(backup, tips).unwrap();
    }
    fs::set_permissions(tips, permissions).unwrap();
    assert_eq!(fs::read(tips).unwrap(), before);
}

#[cfg(unix)]
fn check_unreadable_tips(args: &[&str]) {
    let f = setup();
    let repo = f.root.join("repo");
    let tips = repo.join(".git/butter-stacks-tips");
    add_layer(&f, "other", "trunk");
    let other = fs::read(&tips).unwrap();
    add_layer(&f, "selected", "trunk");
    let control = fs::read(&tips).unwrap();
    fs::write(&tips, &other).unwrap();

    with_unreadable_tips(&tips, || {
        let output = f.run_butter(&repo, args);

        let error = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success(), "{args:?}: {output:?}");
        assert!(
            error.contains("local tips") && error.contains("bs track --refresh"),
            "{error}"
        );
        assert!(!String::from_utf8_lossy(&output.stdout).contains("Saved local tip"));
    });

    assert!(bs(&f, args).contains("Saved local tip for selected"));
    assert_eq!(fs::read(tips).unwrap(), control);
}

#[cfg(unix)]
#[test]
fn refresh_preserves_unreadable_tips_until_retry() {
    check_unreadable_tips(&["track", "--refresh"]);
}

#[cfg(unix)]
#[test]
fn backfill_preserves_unreadable_tips_until_retry() {
    check_unreadable_tips(&["restack"]);
}

#[cfg(unix)]
#[test]
fn ordinary_tracking_and_listing_preserve_unreadable_tips() {
    let f = setup();
    add_layer(&f, "other", "trunk");
    let tips = f.root.join("repo/.git/butter-stacks-tips");

    with_unreadable_tips(&tips, || {
        add_layer(&f, "selected", "trunk");

        assert!(bs(&f, &["ls", "--long"]).contains("work on selected"));
    });
}

#[test]
fn refresh_reports_a_failed_tip_write_and_can_retry() {
    let f = setup();
    add_layer(&f, "base", "trunk");
    let tips = f.root.join("repo/.git/butter-stacks-tips");
    fs::remove_file(&tips).unwrap();
    fs::create_dir(&tips).unwrap();

    let error = preview(&f, &["track", "--refresh"], false);

    assert!(
        error.contains("local tips") && error.contains("bs track --refresh"),
        "{error}"
    );
    fs::remove_dir(tips).unwrap();
    assert!(bs(&f, &["track", "--refresh"]).contains("Saved local tip"));
}

#[test]
fn restack_backfills_only_missing_selected_tips_after_success() {
    let f = setup();
    add_chain(&f, &["base", "middle", "tip"]);
    add_layer(&f, "arm", "middle");
    let tips = f.root.join("repo/.git/butter-stacks-tips");
    fs::remove_file(&tips).unwrap();
    let refs = git(&f, &["show-ref"]);

    let dry = preview(&f, &["restack", "--dry-run"], true);
    let applied = bs(&f, &["restack"]);

    assert_eq!(dry.matches("Would save local tip").count(), 3);
    assert_eq!(applied.matches("Saved local tip").count(), 3);
    assert_eq!(git(&f, &["show-ref"]), refs);
    let saved: serde_json::Value = serde_json::from_slice(&fs::read(&tips).unwrap()).unwrap();
    assert!(saved.get("refs/heads/tip").is_none());
    commit_empty(&f, &f.root.join("repo"), "new arm work");
    let before = fs::read(&tips).unwrap();
    assert!(!bs(&f, &["restack"]).contains("Saved local tip"));
    assert_eq!(fs::read(&tips).unwrap(), before);
    git(&f, &["switch", "base"]);
    commit_empty(&f, &f.root.join("repo"), "new base");
    fs::remove_file(&tips).unwrap();
    bs(&f, &["restack"]);
    let saved: serde_json::Value = serde_json::from_slice(&fs::read(tips).unwrap()).unwrap();
    for name in ["base", "middle", "tip", "arm"] {
        assert_eq!(
            saved[format!("refs/heads/{name}")][2],
            git(&f, &["rev-parse", name])
        );
    }
}

#[test]
fn backfill_keeps_valid_history_beside_an_invalid_entry() {
    let f = setup();
    add_chain(&f, &["base", "middle", "tip"]);
    let tips = f.root.join("repo/.git/butter-stacks-tips");
    let mut saved: serde_json::Value = serde_json::from_slice(&fs::read(&tips).unwrap()).unwrap();
    saved["refs/heads/middle"] = serde_json::Value::Null;
    fs::write(&tips, saved.to_string()).unwrap();
    commit_empty(&f, &f.root.join("repo"), "more");

    let dry = preview(&f, &["restack", "--dry-run"], true);
    bs(&f, &["restack"]);

    assert_eq!(dry.matches("Would save local tip").count(), 1);
    let updated: serde_json::Value = serde_json::from_slice(&fs::read(tips).unwrap()).unwrap();
    assert_eq!(updated["refs/heads/tip"], saved["refs/heads/tip"]);
    assert_eq!(
        updated["refs/heads/middle"][2],
        git(&f, &["rev-parse", "middle"])
    );
}

#[test]
fn repairs_native_boundaries_once_without_replaying_aligned_layers() {
    let f = setup();
    add_chain(&f, &["other", "outside"]);
    add_chain(&f, &["base", "middle", "tip"]);
    let tips = f.root.join("repo/.git/butter-stacks-tips");
    let before: serde_json::Value = serde_json::from_slice(&fs::read(&tips).unwrap()).unwrap();
    assert_eq!(before["refs/heads/tip"][2], git(&f, &["rev-parse", "tip"]));
    autosquash(&f);
    let metadata = f.root.join("repo/.git/butter-stacks");
    let outside = git(&f, &["rev-parse", "other"]);

    preview(&f, &["ls"], true);
    let listing = preview(&f, &["ls", "--long"], true);
    git(&f, &["branch", "-f", "outside", "trunk"]);
    git(&f, &["branch", "-f", "other", "trunk"]);
    let refs = git(&f, &["show-ref"]);
    let dry = preview(&f, &["restack", "--dry-run"], true);
    let applied = bs(&f, &["restack"]);

    for branch in ["base", "middle", "tip"] {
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
                .ends_with(&subject)
        );
    }
    let saved = fs::read_to_string(metadata).unwrap();
    let after: serde_json::Value = serde_json::from_slice(&fs::read(tips).unwrap()).unwrap();
    assert!(saved.contains(&format!("refs/heads/outside\trefs/heads/other\t{outside}")));
    assert_eq!(before["refs/heads/outside"], after["refs/heads/outside"]);
    for branch in ["middle", "tip"] {
        assert!(
            dry.contains(&format!("Would repair cutoff for {branch}")),
            "{dry}"
        );
        assert!(
            applied.contains(&format!("Repaired cutoff for {branch}")),
            "{applied}"
        );
        assert_eq!(
            after[format!("refs/heads/{branch}")][2],
            git(&f, &["rev-parse", branch])
        );
    }
    assert_eq!(git(&f, &["show-ref"]), refs);
    assert!(!preview(&f, &["restack", "--dry-run"], true).contains("Would repair"));
    assert!(!bs(&f, &["restack"]).contains("Repaired"));
}

#[test]
fn rejects_an_independent_rebase_onto_a_previously_rewritten_parent() {
    let f = setup();
    add_chain(&f, &["base", "child"]);
    add_layer(&f, "sibling", "base");
    let old = git(&f, &["rev-parse", "base"]);
    autosquash(&f);

    git(&f, &["switch", "child"]);
    git(&f, &["rebase", "--no-update-refs", "--onto", "base", &old]);

    assert_eq!(
        git(&f, &["rev-parse", "child^"]),
        git(&f, &["rev-parse", "base"])
    );
    for args in [
        &["ls"][..],
        &["ls", "--long"],
        &["restack", "--dry-run"],
        &["restack"],
    ] {
        let error = preview(&f, args, false);
        assert!(error.contains("bs track --refresh 'child'"), "{error}");
    }
}

#[test]
fn repairs_a_shared_ancestor_from_the_other_arm_and_preserves_the_rewritten_tip() {
    let f = setup();
    add_chain(&f, &["base", "middle", "tip"]);
    add_layer(&f, "arm", "middle");
    let old_middle = git(&f, &["rev-parse", "middle"]);
    git(&f, &["switch", "tip"]);
    autosquash(&f);
    git(&f, &["switch", "arm"]);
    let unchanged = git(&f, &["rev-parse", "base", "middle", "tip"]);
    let middle = git(&f, &["rev-parse", "middle"]);
    let base = git(&f, &["rev-parse", "base"]);
    let metadata = f.root.join("repo/.git/butter-stacks");
    let tips = f.root.join("repo/.git/butter-stacks-tips");
    let before: serde_json::Value = serde_json::from_slice(&fs::read(&tips).unwrap()).unwrap();
    assert!(preview(&f, &["ls"], true).contains("arm (needs restack)"));

    let dry = preview(&f, &["restack", "--dry-run"], true);
    let applied = bs(&f, &["restack"]);

    assert!(dry.contains("Would repair cutoff for middle"), "{dry}");
    assert!(dry.contains("Would replay arm"), "{dry}");
    assert!(!dry.contains("Would repair cutoff for tip"), "{dry}");
    assert!(applied.contains("Repaired cutoff for middle"), "{applied}");
    assert!(applied.contains("restacked arm onto middle"), "{applied}");
    assert_eq!(git(&f, &["rev-parse", "base", "middle", "tip"]), unchanged);
    assert_eq!(git(&f, &["rev-parse", "arm^"]), middle);
    let saved = fs::read_to_string(metadata).unwrap();
    assert!(saved.contains(&format!("refs/heads/middle\trefs/heads/base\t{base}")));
    assert!(saved.contains(&format!("refs/heads/arm\trefs/heads/middle\t{middle}")));
    assert!(saved.contains(&format!("refs/heads/tip\trefs/heads/middle\t{old_middle}")));
    let after: serde_json::Value = serde_json::from_slice(&fs::read(tips).unwrap()).unwrap();
    assert_eq!(before["refs/heads/tip"], after["refs/heads/tip"]);
    let listing = preview(&f, &["ls", "--long"], true);
    for branch in ["base", "middle", "tip", "arm"] {
        assert_eq!(
            listing.matches(&format!("work on {branch}")).count(),
            1,
            "{listing}"
        );
    }
    git(&f, &["switch", "tip"]);
    assert!(bs(&f, &["restack"]).contains("Repaired cutoff for tip"));
    assert_eq!(git(&f, &["rev-parse", "base", "middle", "tip"]), unchanged);
}

#[test]
fn protects_a_siblings_rewrite_evidence_when_the_shared_parent_would_move() {
    check_fork_retry(false);
}

#[test]
fn protects_a_siblings_rewrite_evidence_when_a_shared_ancestor_inherits_trunk() {
    check_fork_retry(true);
}

fn check_fork_retry(advance_before_autosquash: bool) {
    let f = setup();
    add_chain(&f, &["base", "middle", "tip"]);
    add_layer(&f, "arm", "middle");
    let advance_trunk = || {
        git(&f, &["switch", "trunk"]);
        commit_empty(&f, &f.root.join("repo"), "advance trunk");
    };
    if advance_before_autosquash {
        advance_trunk();
    }
    git(&f, &["switch", "tip"]);
    autosquash(&f);
    if !advance_before_autosquash {
        advance_trunk();
    }
    git(&f, &["switch", "arm"]);
    preview(&f, &["ls", "--long"], true);

    for args in [&["restack", "--dry-run"][..], &["restack"]] {
        let error = preview(&f, args, false);
        assert!(
            error.contains("git switch 'middle'") && error.contains("bs restack"),
            "{error}"
        );
    }
    git(&f, &["switch", "middle"]);
    let dry = preview(&f, &["restack", "--dry-run"], true);
    if advance_before_autosquash {
        assert!(
            dry.contains("Would record inherited boundary for base"),
            "{dry}"
        );
    } else {
        assert!(dry.contains("Would replay base"), "{dry}");
    }
    bs(&f, &["restack"]);
    preview(&f, &["ls", "--long"], true);
    for branch in ["tip", "arm"] {
        assert_eq!(
            git(&f, &["rev-parse", &format!("{branch}^")]),
            git(&f, &["rev-parse", "middle"])
        );
    }
    git(&f, &["switch", "tip"]);
    let refs = git(&f, &["show-ref"]);
    assert!(!bs(&f, &["restack"]).contains("Repaired"));
    assert_eq!(git(&f, &["show-ref"]), refs);
}

#[test]
fn requires_matching_local_evidence_and_rebase_transitions() {
    let f = setup();
    add_layer(&f, "base", "trunk");
    bs(&f, &["create", "tip"]);
    let path = f.root.join("repo/.git/butter-stacks-tips");
    let original = fs::read_to_string(&path).unwrap();
    let old = git(&f, &["rev-parse", "tip"]);
    let saved: serde_json::Value = serde_json::from_str(&original).unwrap();
    assert_eq!(saved["refs/heads/tip"][2], old);
    commit_empty(&f, &f.root.join("repo"), "tip work");
    autosquash(&f);
    preview(&f, &["ls"], true);

    fs::remove_file(&path).unwrap();
    assert!(preview(&f, &["ls"], false).contains("bs track --refresh"));
    for contents in [
        "invalid".to_owned(),
        original.replace(&old, &git(&f, &["rev-parse", "tip"])),
    ] {
        fs::write(&path, contents).unwrap();
        assert!(preview(&f, &["restack", "--dry-run"], false).contains("stale cutoff"));
    }
    fs::write(&path, original).unwrap();
    let log = f.root.join("repo/.git/logs/refs/heads/base");
    let transitions = fs::read_to_string(&log).unwrap();
    fs::remove_file(&log).unwrap();
    assert!(preview(&f, &["restack"], false).contains("stale cutoff"));
    let timestamp = transitions
        .lines()
        .next_back()
        .unwrap()
        .split_once('\t')
        .unwrap()
        .0
        .split(' ')
        .nth_back(1)
        .unwrap();
    fs::write(&log, transitions.replace(&format!(" {timestamp} "), " 1 ")).unwrap();
    assert!(preview(&f, &["restack", "--dry-run"], false).contains("stale cutoff"));
    fs::write(&log, transitions).unwrap();
    let tip = git(&f, &["rev-parse", "tip"]);
    git(&f, &["reset", "--hard", "base"]);
    git(&f, &["reset", "--hard", &tip]);

    assert!(preview(&f, &["ls", "--long"], false).contains("bs track --refresh"));
    assert!(preview(&f, &["restack"], false).contains("stale cutoff"));
    bs(&f, &["track", "--refresh"]);
    preview(&f, &["ls"], true);
}

#[test]
fn rejects_a_non_linear_selected_arm_before_saving_proven_repairs() {
    let f = setup();
    add_chain(&f, &["base", "middle", "tip"]);
    add_layer(&f, "arm", "base");
    git(&f, &["checkout", "tip"]);
    autosquash(&f);
    git(&f, &["checkout", "arm"]);
    git(&f, &["checkout", "-b", "side"]);
    commit_empty(&f, &f.root.join("repo"), "side work");
    git(&f, &["checkout", "arm"]);
    git(&f, &["merge", "--no-ff", "-m", "merge side", "side"]);
    git(&f, &["checkout", "base"]);
    preview(&f, &["ls"], true);
    for args in [&["restack", "--dry-run"][..], &["restack"]] {
        assert!(preview(&f, args, false).contains("non-linear history on arm"));
    }
}

#[test]
fn track_previews_adoption_correction_and_refresh_before_recording_each_cutoff() {
    let f = setup();
    add_layer(&f, "base", "trunk");
    git(&f, &["checkout", "-b", "child"]);
    let metadata = f.root.join("repo/.git/butter-stacks");
    let trunk = git(&f, &["rev-parse", "trunk"]);
    let base = git(&f, &["rev-parse", "base"]);

    for (args, parent, cutoff, previous) in [
        (
            vec!["track", "child", "--parent", "trunk"],
            "trunk",
            &trunk,
            None,
        ),
        (
            vec!["track", "child", "--parent", "base"],
            "base",
            &base,
            Some(&trunk),
        ),
        (vec!["track", "--refresh"], "base", &trunk, Some(&base)),
    ] {
        if args.contains(&"--refresh") {
            git(&f, &["reset", "--hard", "trunk"]);
            git(&f, &["branch", "-f", "base", "trunk"]);
        }
        let mut dry = args.clone();
        dry.push("--dry-run");

        let report = preview(&f, &dry, true);
        bs(&f, &args);

        assert!(
            report.contains(&format!("child -> {parent} (cutoff {cutoff})")),
            "{report}"
        );
        if let Some(old) = previous {
            assert!(report.contains(old), "{report}");
        }
        assert!(
            fs::read_to_string(&metadata)
                .unwrap()
                .contains(&format!("refs/heads/child\trefs/heads/{parent}\t{cutoff}"))
        );
    }
    assert!(preview(&f, &["track", "--dry-run", "--refresh"], true).contains("already up to date"));
    assert!(
        preview(&f, &["track", "--dry-run", "--parent", "missing"], false)
            .contains("must be tracked")
    );
}

#[test]
fn create_previews_split_index_staging_and_commit_sets_with_local_rules() {
    let f = setup();
    let repo = f.root.join("repo");
    fs::write(repo.join("deleted"), "old").unwrap();
    fs::write(repo.join("normalized"), "same\n").unwrap();
    git(&f, &["add", "-A"]);
    commit_empty(&f, &repo, "initial");
    fs::write(repo.join(".git/info/exclude"), "ignored\n").unwrap();
    fs::write(repo.join(".git/info/attributes"), "normalized text\n").unwrap();
    fs::write(repo.join("normalized"), "same\r\n").unwrap();
    fs::write(repo.join("ignored"), "ignore").unwrap();
    fs::write(repo.join("staged"), "existing change").unwrap();
    git(&f, &["add", "staged"]);
    git(&f, &["update-index", "--split-index"]);
    fs::remove_file(repo.join("deleted")).unwrap();
    fs::write(repo.join("new file"), "fresh blob").unwrap();
    git(&f, &["config", "core.safecrlf", "true"]);

    let error = preview(&f, &["create", "child", "-a", "--dry-run"], false);
    assert!(error.contains("CRLF"), "{error}");
    git(&f, &["config", "core.safecrlf", "false"]);
    let report = preview(&f, &["create", "child", "-a", "--dry-run"], true);
    bs(&f, &["create", "child", "-a", "-m", "child"]);

    assert!(
        report.contains("Would stage:\n  deleted\n  new file\n"),
        "{report}"
    );
    assert!(
        report.contains("Would commit:\n  deleted\n  new file\n  staged\n"),
        "{report}"
    );
    assert!(report.contains("-m <message>"));
    let stage = report.find("Would stage").unwrap();
    let switch = report.find("Would create and switch to child").unwrap();
    let commit = report.find("Would commit").unwrap();
    let track = report.find("Would track child -> trunk (cutoff ").unwrap();
    assert!(
        stage < switch && switch < commit && commit < track,
        "{report}"
    );
    assert_eq!(
        git(&f, &["diff", "--name-only", "trunk", "child"]),
        "deleted\nnew file\nstaged"
    );
}

#[test]
fn create_previews_cancellation_without_a_commit() {
    let f = setup();
    let repo = f.root.join("repo");
    fs::write(repo.join("file"), "initial").unwrap();
    git(&f, &["add", "file"]);
    commit_empty(&f, &repo, "initial");
    fs::write(repo.join("file"), "staged").unwrap();
    git(&f, &["add", "file"]);
    fs::write(repo.join("file"), "initial").unwrap();

    let keep = preview(&f, &["create", "--dry-run", "--", "child"], true);
    let report = preview(&f, &["create", "--dry-run", "child", "-u"], true);
    bs(&f, &["create", "child", "-u"]);

    assert!(keep.contains("Would commit:\n  file\n"));
    assert!(report.contains("Would stage:\n  file\n"));
    assert!(report.contains("No commit"));
    assert_eq!(
        git(&f, &["rev-parse", "child"]),
        git(&f, &["rev-parse", "trunk"])
    );
    assert!(git(&f, &["diff", "--cached", "--name-only"]).is_empty());
}

#[test]
fn create_preview_uses_indexed_crlf_content_when_staging_cancels_an_edit() {
    let f = setup();
    let repo = f.root.join("repo");
    let file = repo.join("file");
    fs::write(&file, "original\r\n").unwrap();
    git(&f, &["add", "file"]);
    commit_empty(&f, &repo, "initial");
    fs::write(&file, "staged\r\n").unwrap();
    git(&f, &["add", "file"]);
    fs::write(&file, "original\r\n").unwrap();
    git(&f, &["config", "core.autocrlf", "true"]);

    let report = preview(&f, &["create", "child", "--dry-run", "-a"], true);
    bs(&f, &["create", "child", "-a"]);

    assert!(report.contains("Would stage:\n  file\n"), "{report}");
    assert!(report.contains("No commit"), "{report}");
    assert_eq!(
        git(&f, &["rev-parse", "child"]),
        git(&f, &["rev-parse", "trunk"])
    );
}

#[cfg(unix)]
#[test]
fn create_preview_skips_editor_hooks_and_external_filters() {
    let f = setup();
    let repo = f.root.join("repo");
    let hooks = repo.join(".git/hooks");
    fs::create_dir_all(&hooks).unwrap();
    for hook in ["pre-commit", "post-index-change", "post-checkout"] {
        let path = hooks.join(hook);
        crate::install_executable(&path, "#!/bin/sh\ntouch unexpected-hook\nexit 1\n", 0o755);
    }
    git(&f, &["config", "core.editor", "touch unexpected-editor"]);
    git(
        &f,
        &[
            "config",
            "filter.custom.clean",
            "touch unexpected-filter; cat",
        ],
    );
    fs::write(repo.join("new"), "contents").unwrap();

    let report = preview(&f, &["create", "child", "-a", "--dry-run"], true);

    assert!(report.contains("Would commit:\n  new\n"));
    fs::write(repo.join(".git/info/attributes"), "new filter=custom\n").unwrap();
    let error = preview(&f, &["create", "child", "-a", "--dry-run"], false);
    assert!(error.contains("clean filter"), "{error}");
}

#[test]
fn track_and_create_previews_require_init_without_a_terminal() {
    let f = Fixture::new();
    f.create_checkout(&f.root.join("repo"));
    git(&f, &["branch", "child"]);

    for args in [
        &["track", "child", "--parent", "trunk", "--dry-run"][..],
        &["track", "--refresh", "--dry-run"],
        &["create", "other", "--dry-run"],
    ] {
        assert!(preview(&f, args, false).contains("bs init"));
    }
}
