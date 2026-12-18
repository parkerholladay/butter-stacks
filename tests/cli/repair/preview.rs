use super::*;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    time::SystemTime,
};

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
