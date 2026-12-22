use super::harness::*;
use std::fs;

fn write(f: &Fixture, file: &str, contents: &str) {
    fs::write(f.root.join("repo").join(file), contents).unwrap();
}

fn commit(f: &Fixture, file: &str, contents: &str, message: &str) {
    write(f, file, contents);
    git(f, &["add", "--", file]);
    git(f, &["commit", "-m", message]);
}

fn topic() -> Fixture {
    let f = setup();
    git(&f, &["switch", "-c", "api"]);
    commit(&f, "file", "first\nmiddle\nlast", "initial");
    bs(&f, &["track", "api", "--parent", "trunk"]);
    f
}

fn object_times(
    f: &Fixture,
) -> std::collections::BTreeMap<std::path::PathBuf, std::time::SystemTime> {
    fs::read_dir(f.root.join("repo/.git/objects"))
        .unwrap()
        .flat_map(|dir| fs::read_dir(dir.unwrap().path()).unwrap())
        .map(|entry| {
            let entry = entry.unwrap();
            (entry.path(), entry.metadata().unwrap().modified().unwrap())
        })
        .collect()
}

fn assert_boundary(f: &Fixture, child: &str, parent: &str, base: &str) {
    let metadata = fs::read_to_string(f.root.join("repo/.git/butter-stacks")).unwrap();
    assert!(
        metadata
            .lines()
            .any(|row| row == format!("refs/heads/{child}\trefs/heads/{parent}\t{base}")),
        "{metadata}"
    );
}

#[test]
fn rewrites_owners_across_layers_preserving_residual_edits_and_unrelated_refs() {
    let f = topic();
    commit(&f, "file", "second\nfirst\nmiddle\nlast", "prefix");
    git(
        &f,
        &[
            "commit",
            "--amend",
            "--no-edit",
            "--author",
            "Other Author <author@example.invalid>",
        ],
    );
    git(&f, &["branch", "unrelated"]);
    let api = oid(&f, "api");
    let trunk = oid(&f, "trunk");
    add_layer(&f, "fork", "api");
    add_layer(&f, "ui", "api");
    commit(&f, "file", "second\nfirst\nmiddle\nui", "frontend");
    write(&f, "file", "second\nfixed\nmiddle\nUI");
    write(&f, "new", "staged");
    git(&f, &["add", "-A"]);
    write(&f, "file", "unstaged");
    write(&f, "local", "private");
    let repo = f.root.join("repo");
    let remote = f.root.join("remote");
    git(&f, &["clone", "--bare", ".", remote.to_str().unwrap()]);
    git(&f, &["remote", "add", "origin", remote.to_str().unwrap()]);
    let snapshot = || {
        (
            get_navigation_snapshot(&f, &repo),
            object_times(&f),
            f.run_git(&remote, &["show-ref"]).stdout,
            fs::read(repo.join("local")).unwrap(),
        )
    };
    let before = snapshot();

    let preview = bs(&f, &["absorb", "--dry-run"]);
    assert!(
        preview.contains("api")
            && preview.contains("ui")
            && preview.contains("fork")
            && preview.contains("new"),
        "{preview}"
    );
    assert_eq!(snapshot(), before);
    assert!(reject(&f, &["absorb"]).contains("--force"));
    assert_eq!(snapshot(), before);
    bs(&f, &["absorb", "--force"]);

    assert_eq!(oid(&f, "trunk"), trunk);
    assert_eq!(oid(&f, "unrelated"), api);
    assert_eq!(
        git(&f, &["show", "-s", "--format=%an <%ae>", "api"]),
        "Other Author <author@example.invalid>"
    );
    assert_eq!(oid(&f, "fork^"), oid(&f, "api"));
    assert_eq!(oid(&f, "ui~2"), oid(&f, "api"));
    assert_boundary(&f, "fork", "api", &oid(&f, "api"));
    assert_boundary(&f, "ui", "api", &oid(&f, "api"));
    assert_eq!(git(&f, &["show", "api^:file"]), "fixed\nmiddle\nlast");
    assert_eq!(
        git(&f, &["show", "api:file"]),
        "second\nfixed\nmiddle\nlast"
    );
    assert_eq!(git(&f, &["show", "ui:file"]), "second\nfixed\nmiddle\nUI");
    assert_eq!(
        git(&f, &["log", "--format=%s", "trunk..ui"]),
        "frontend\nwork on ui\nprefix\ninitial"
    );
    assert_eq!(
        git(&f, &["status", "--porcelain"]),
        " M file\nA  new\n?? local"
    );
    assert_eq!(fs::read(repo.join("file")).unwrap(), b"unstaged");
    assert_eq!(f.run_git(&remote, &["show-ref"]).stdout, before.2);
}

#[test]
fn stages_tracked_then_includes_both_kinds_of_new_file_only_with_all() {
    let f = topic();
    write(&f, "added", "staged");
    git(&f, &["add", "added"]);
    write(&f, "other file", "untracked");
    write(&f, "file", "first\ninsert\nmiddle\nlast");

    bs(&f, &["absorb", "-uf"]);

    assert_eq!(
        git(&f, &["show", "HEAD:file"]),
        "first\ninsert\nmiddle\nlast"
    );
    assert_eq!(
        git(&f, &["status", "--porcelain"]),
        "A  added\n?? \"other file\""
    );
    bs(&f, &["absorb", "-fa"]);
    assert_eq!(git(&f, &["show", "HEAD:added"]), "staged");
    assert_eq!(git(&f, &["show", "HEAD:other file"]), "untracked");
    assert_eq!(git(&f, &["status", "--porcelain"]), "");
}

#[test]
fn skips_mixed_and_trunk_ownership_without_staging() {
    let f = setup();
    commit(&f, "base", "trunk", "trunk");
    git(&f, &["switch", "-c", "api"]);
    commit(&f, "file", "a\nb\n", "one");
    commit(&f, "file", "a\nc\n", "two");
    bs(&f, &["track", "api", "--parent", "trunk"]);
    write(&f, "file", "both\n");
    write(&f, "base", "change");
    let repo = f.root.join("repo");
    let before = get_navigation_snapshot(&f, &repo);

    let text = bs(&f, &["absorb", "-u"]);

    assert!(
        text.contains("file") && text.contains("base") && text.contains("Nothing"),
        "{text}"
    );
    assert_eq!(get_navigation_snapshot(&f, &repo), before);
}

#[test]
fn leaves_unowned_hunks_staged_and_handles_deletion_with_advanced_trunk() {
    let f = setup();
    commit(&f, "file", "base\nseparator\n", "base");
    git(&f, &["switch", "-c", "api"]);
    commit(&f, "file", "base\nseparator\nowned", "own");
    commit(&f, "vanishes", "gone", "remove later");
    bs(&f, &["track", "api", "--parent", "trunk"]);
    git(&f, &["switch", "trunk"]);
    commit(&f, "later", "new", "later");
    git(&f, &["switch", "api"]);
    write(&f, "file", "residual\nlines\nseparator\nfix");
    fs::remove_file(f.root.join("repo/vanishes")).unwrap();
    let trunk = oid(&f, "trunk");

    bs(&f, &["absorb", "--update", "--force"]);

    assert_eq!(oid(&f, "trunk"), trunk);
    assert_eq!(oid(&f, "api~2"), oid(&f, "trunk^"));
    assert_eq!(git(&f, &["show", "api^:file"]), "base\nseparator\nfix");
    assert_eq!(
        git(&f, &["show", ":file"]),
        "residual\nlines\nseparator\nfix"
    );
    assert_eq!(git(&f, &["ls-tree", "--name-only", "HEAD"]), "file");
    assert_eq!(git(&f, &["status", "--porcelain"]), "M  file");
}

#[test]
fn refuses_new_files_on_an_empty_layer_instead_of_amending_its_parent() {
    let f = topic();
    git(&f, &["switch", "-c", "ui"]);
    bs(&f, &["track", "ui", "--parent", "api"]);
    write(&f, "new", "work");

    let error = reject_without_changes(&f, &["absorb", "-af"]);

    assert!(error.contains("no commit of its own"), "{error}");
    write(&f, "file", "fix");
    bs(&f, &["absorb", "-uf"]);
    assert_eq!(oid(&f, "ui"), oid(&f, "api"));
    assert_boundary(&f, "ui", "api", &oid(&f, "api"));
    assert_eq!(git(&f, &["show", "api:file"]), "fix");
}

#[cfg(unix)]
#[test]
fn skips_renames_binary_and_type_changes_without_losing_a_literal_filename() {
    let f = topic();
    let repo = f.root.join("repo");
    let path = "line\nwith\ttab";
    commit(&f, path, "literal", "quoted");
    commit(&f, "bin", "a\0b", "binary");
    commit(&f, "link", "plain", "regular");
    git(&f, &["mv", "file", "renamed"]);
    write(&f, path, "fixed");
    write(&f, "bin", "a\0c");
    fs::remove_file(repo.join("link")).unwrap();
    std::os::unix::fs::symlink("bin", repo.join("link")).unwrap();
    git(&f, &["add", "-A"]);

    let output = bs(&f, &["absorb", "-f"]);

    assert!(
        output.contains("renamed") && output.contains("bin") && output.contains("link"),
        "{output}"
    );
    assert_eq!(git(&f, &["show", &format!("HEAD:{path}")]), "fixed");
    assert_eq!(git(&f, &["show", "HEAD:file"]), "first\nmiddle\nlast");
    assert_eq!(git(&f, &["show", "HEAD:bin"]), "a\0b");
    assert_eq!(git(&f, &["show", "HEAD:link"]), "plain");
}

#[cfg(unix)]
#[test]
fn refuses_unverifiable_staging_without_running_external_filters() {
    let f = topic();
    let tip = oid(&f, "api");
    write(&f, ".git/info/attributes", "file filter=edit\n");
    git(
        &f,
        &[
            "config",
            "filter.edit.clean",
            "echo invoked >> ran; tr a-z A-Z",
        ],
    );
    write(&f, "file", "changed");

    let error = reject(&f, &["absorb", "--dry-run", "-u"]);

    assert!(error.contains("external clean filter"), "{error}");
    assert!(!f.root.join("repo/ran").exists());
    assert_eq!(oid(&f, "api"), tip);
}

#[cfg(unix)]
#[test]
fn real_staging_mismatch_stops_before_publication() {
    let mut f = topic();
    let tip = oid(&f, "api");
    write(&f, "file", "changed");
    f.wrap_git(r#"if [ "$1" = add ] && [ -z "$GIT_DIR" ]; then printf CHANGED > file; fi"#);

    let error = reject(&f, &["absorb", "-uf", "-q"]);

    assert!(
        error.contains("completed staging") && error.contains("git diff --cached"),
        "{error}"
    );
    assert_eq!(git(&f, &["show", ":file"]), "CHANGED");
    assert_eq!(oid(&f, "api"), tip);
}

#[cfg(unix)]
#[test]
fn reports_published_tips_and_does_not_overwrite_tracking_changed_by_a_ref_hook() {
    let f = topic();
    add_layer(&f, "fork", "api");
    git(&f, &["switch", "api"]);
    let old = oid(&f, "api");
    let repo = f.root.join("repo");
    write(&f, "file", "changed");
    git(&f, &["add", "file"]);
    install_executable(
        &repo.join(".git/hooks/reference-transaction"),
        "#!/bin/sh\nif [ \"$1\" = committed ]; then printf winner > .git/butter-stacks; fi\n",
        0o755,
    );

    let error = reject(&f, &["absorb", "-f"]);

    let new = oid(&f, "api");
    assert_ne!(old, new);
    assert!(
        error.contains(&old) && error.contains(&new) && error.contains("cutoff"),
        "{error}"
    );
    assert_eq!(
        fs::read(repo.join(".git/butter-stacks")).unwrap(),
        b"winner"
    );
}

#[test]
fn rejects_new_files_that_displace_unmatched_trunk_paths_in_either_direction() {
    for was_directory in [false, true] {
        let f = setup();
        let repo = f.root.join("repo");
        if was_directory {
            fs::create_dir(repo.join("path")).unwrap();
        }
        let old = if was_directory { "path/old" } else { "path" };
        commit(&f, old, "trunk only", "base");
        git(&f, &["switch", "-c", "api"]);
        commit(&f, "owned", "before", "api");
        bs(&f, &["track", "api", "--parent", "trunk"]);
        fs::remove_file(repo.join(old)).unwrap();
        if was_directory {
            fs::remove_dir(repo.join("path")).unwrap();
            write(&f, "path", "replacement");
        } else {
            fs::create_dir(repo.join("path")).unwrap();
            write(&f, "path/new", "replacement");
        }
        write(&f, "owned", "after");

        for args in [&["absorb", "-a", "--dry-run"][..], &["absorb", "-af"]] {
            let error = reject_without_changes(&f, args);

            assert!(error.contains("unmatched path"), "{error}");
        }
    }
}

#[test]
fn ignores_inherited_diff_context_when_matching_trunk_lines() {
    let f = setup();
    commit(&f, "file", "trunk\n", "base");
    git(&f, &["switch", "-c", "api"]);
    commit(&f, "file", "trunk\napi\n", "api");
    bs(&f, &["track", "api", "--parent", "trunk"]);
    write(&f, "file", "edit\napi\n");
    git(&f, &["add", "file"]);
    let repo = f.root.join("repo");
    let before = get_navigation_snapshot(&f, &repo);

    let out = f
        .command(env!("CARGO_BIN_EXE_bs"), &repo)
        .env("GIT_DIFF_OPTS", "-u3")
        .args(["absorb", "-f"])
        .output()
        .unwrap();

    assert!(out.status.success(), "{out:?}");
    assert_eq!(git(&f, &["show", "HEAD:file"]), "trunk\napi");
    assert_eq!(get_navigation_snapshot(&f, &repo), before);
}

#[test]
fn skips_attribute_marked_binary_edits_even_with_text_content() {
    let f = topic();
    commit(&f, ".gitattributes", "file -diff\n", "attributes");
    write(&f, "file", "changed");
    git(&f, &["add", "file"]);
    let tip = oid(&f, "HEAD");

    let plan = bs(&f, &["absorb", "-f"]);

    assert_eq!(oid(&f, "HEAD"), tip, "{plan}");
    assert_eq!(git(&f, &["show", ":file"]), "changed");
    assert!(plan.contains("Skip file"), "{plan}");
}

#[test]
fn honors_checkout_attributes_from_subdirectories_without_running_custom_drivers() {
    let f = topic();
    let repo = f.root.join("repo");
    let nested = repo.join("nested");
    fs::create_dir(&nested).unwrap();
    write(&f, "opaque", "before");
    write(&f, "custom", "before");
    git(&f, &["add", "opaque", "custom"]);
    git(&f, &["commit", "-m", "original"]);
    let parent = oid(&f, "api");
    git(&f, &["switch", "-c", "fork"]);
    commit(&f, "file", "first\nmiddle\nchild", "child");
    bs(&f, &["track", "fork", "--parent", "api"]);
    let fork = oid(&f, "fork");
    git(&f, &["switch", "api"]);
    write(&f, "file", "parent\nmiddle\nlast");
    write(&f, "opaque", "staged");
    write(&f, "custom", "staged");
    git(&f, &["add", "-u"]);
    write(
        &f,
        ".git/local attributes",
        "opaque -diff\ncustom diff=external\nfile -merge\n",
    );
    git(
        &f,
        &[
            "config",
            "diff.external.command",
            "touch \"$HOME/ran\"; exit 1",
        ],
    );
    let attributes = repo.join(".git/local attributes");

    for path in [attributes.to_str().unwrap(), ".git/local attributes"] {
        git(&f, &["config", "--local", "core.attributesFile", path]);
        let preview = f.run_butter(&nested, &["absorb", "--dry-run"]);

        assert!(preview.status.success(), "{preview:?}");
        let text = String::from_utf8_lossy(&preview.stdout);
        assert!(
            text.contains("Skip opaque") && text.contains("Skip custom"),
            "{path}: {text}"
        );
        assert!(
            text.contains(&format!("Would keep fork at {fork}")),
            "{path}: {text}"
        );
        assert_eq!(oid(&f, "api"), parent);
    }
    let out = f.run_butter(&nested, &["absorb", "-f"]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(git(&f, &["show", "api:file"]), "parent\nmiddle\nlast");
    for path in ["opaque", "custom"] {
        assert_eq!(git(&f, &["show", &format!("api:{path}")]), "before");
        assert_eq!(git(&f, &["show", &format!(":{path}")]), "staged");
    }
    assert!(!f.home.join("ran").exists());
    assert_eq!(oid(&f, "fork"), fork);
    assert_boundary(&f, "fork", "api", &parent);
}

#[test]
fn honors_case_insensitive_diff_and_merge_attributes_in_the_private_index() {
    let f = topic();
    commit(&f, "opaque", "before", "opaque");
    commit(
        &f,
        ".gitattributes",
        "FILE -merge\nOPAQUE -diff\n",
        "attributes",
    );
    git(&f, &["config", "core.ignoreCase", "true"]);
    let parent = oid(&f, "api");
    git(&f, &["switch", "-c", "fork"]);
    commit(&f, "file", "first\nmiddle\nchild", "fork");
    bs(&f, &["track", "fork", "--parent", "api"]);
    let fork = oid(&f, "fork");
    git(&f, &["switch", "api"]);
    write(&f, "opaque", "staged");
    write(&f, "file", "parent\nmiddle\nlast");
    git(&f, &["add", "-u"]);

    let preview = bs(&f, &["absorb", "--dry-run"]);
    let out = f.run_butter(&f.root.join("repo"), &["absorb", "-f"]);

    assert!(
        preview.contains("Skip opaque") && preview.contains("Would keep fork"),
        "{preview}"
    );
    assert!(out.status.success(), "{out:?}");
    assert_eq!(git(&f, &["show", "api:opaque"]), "before");
    assert_eq!(git(&f, &["show", ":opaque"]), "staged");
    assert_eq!(git(&f, &["show", "api:file"]), "parent\nmiddle\nlast");
    assert_eq!(oid(&f, "fork"), fork);
    assert_boundary(&f, "fork", "api", &parent);
}

#[test]
fn distinguishes_driver_names_from_attribute_states_and_keeps_ordinary_paths_eligible() {
    let f = setup();
    git(&f, &["switch", "-c", "api"]);
    write(
        &f,
        ".gitattributes",
        "d1 diff=set\nd2 diff=unspecified\nm1 merge=set\nm2 merge=unspecified\n",
    );
    for path in ["d1", "d2", "m1", "m2", "ordinary"] {
        write(&f, path, "first\nmiddle\nlast");
    }
    git(&f, &["add", "-A"]);
    git(&f, &["commit", "-m", "original"]);
    bs(&f, &["track", "api", "--parent", "trunk"]);
    let parent = oid(&f, "api");
    let mut forks = Vec::new();
    for path in ["m1", "m2", "ordinary"] {
        let name = format!("fork-{path}");
        git(&f, &["switch", "-c", &name, "api"]);
        commit(&f, path, "first\nmiddle\nchild", "fork");
        bs(&f, &["track", &name, "--parent", "api"]);
        forks.push((path, name.clone(), oid(&f, &name)));
    }
    git(&f, &["switch", "api"]);
    for driver in ["set", "unspecified"] {
        git(&f, &["config", &format!("diff.{driver}.binary"), "true"]);
        git(
            &f,
            &[
                "config",
                &format!("merge.{driver}.driver"),
                "touch \"$HOME/ran\"; exit 1",
            ],
        );
    }
    for path in ["d1", "d2", "m1", "m2", "ordinary"] {
        write(&f, path, "parent\nmiddle\nlast");
    }
    git(&f, &["add", "-u"]);

    let out = f.run_butter(&f.root.join("repo"), &["absorb", "-f"]);

    assert!(out.status.success(), "{out:?}");
    assert_eq!(git(&f, &["diff", "--cached", "--name-only"]), "d1\nd2");
    for (path, name, tip) in forks {
        let contents = git(&f, &["show", &format!("{name}:{path}")]);
        if path == "ordinary" {
            assert_eq!(oid(&f, "fork-ordinary^"), oid(&f, "api"));
            assert_eq!(contents, "parent\nmiddle\nchild");
        } else {
            assert_eq!(oid(&f, &name), tip, "{name}: {out:?}");
            assert_boundary(&f, &name, "api", &parent);
            assert_eq!(contents, "first\nmiddle\nchild");
        }
    }
    assert!(!f.home.join("ran").exists());
}

#[test]
fn checks_merge_drivers_at_rename_destinations_and_replays_plain_renames() {
    let f = topic();
    commit(
        &f,
        ".gitattributes",
        "binary -merge\ncustom merge=external\n",
        "attributes",
    );
    git(
        &f,
        &[
            "config",
            "merge.external.driver",
            "touch \"$HOME/ran\"; exit 1",
        ],
    );
    let parent = oid(&f, "api");
    let mut forks = Vec::new();
    for path in ["binary", "custom", "plain"] {
        let branch = format!("fork-{path}");
        git(&f, &["switch", "-c", &branch, "api"]);
        git(&f, &["mv", "file", path]);
        commit(&f, path, "first\nmiddle\nchild", "rename");
        bs(&f, &["track", &branch, "--parent", "api"]);
        let tip = oid(&f, &branch);
        forks.push((path, branch, tip));
    }
    git(&f, &["switch", "api"]);
    write(&f, "file", "parent\nmiddle\nlast");

    let out = f.run_butter(&f.root.join("repo"), &["absorb", "-uf"]);

    assert!(out.status.success(), "{out:?}");
    for (path, branch, tip) in forks {
        let contents = git(&f, &["show", &format!("{branch}:{path}")]);
        if path == "plain" {
            assert_eq!(oid(&f, "fork-plain^"), oid(&f, "api"));
            assert_eq!(contents, "parent\nmiddle\nchild");
        } else {
            assert_eq!(oid(&f, &branch), tip, "{branch}: {out:?}");
            assert_eq!(contents, "first\nmiddle\nchild");
            assert_boundary(&f, &branch, "api", &parent);
            assert!(String::from_utf8_lossy(&out.stderr).contains(&branch));
        }
    }
    assert!(!f.home.join("ran").exists());
}

#[test]
fn blocks_custom_text_merge_driver_selected_by_attribute_or_default() {
    let f = topic();
    commit(&f, ".gitattributes", "file merge=text\n", "attributes");
    commit(&f, "fallback", "first\nmiddle\nlast", "fallback");
    git(
        &f,
        &["config", "merge.text.driver", "touch \"$HOME/ran\"; exit 1"],
    );
    git(&f, &["config", "merge.default", "text"]);
    let parent = oid(&f, "api");
    let mut forks = Vec::new();
    for (branch, path) in [("explicit", "file"), ("implicit", "fallback")] {
        git(&f, &["switch", "-c", branch, "api"]);
        commit(&f, path, "first\nmiddle\nchild", "own");
        bs(&f, &["track", branch, "--parent", "api"]);
        forks.push((branch, oid(&f, branch)));
    }
    git(&f, &["switch", "api"]);
    write(&f, "file", "parent\nmiddle\nlast");
    write(&f, "fallback", "parent\nmiddle\nlast");

    let out = f.run_butter(&f.root.join("repo"), &["absorb", "-uf"]);

    assert!(out.status.success(), "{out:?}");
    for (branch, tip) in forks {
        assert_eq!(oid(&f, branch), tip, "{branch}: {out:?}");
        assert_boundary(&f, branch, "api", &parent);
    }
    assert!(!f.home.join("ran").exists());
}

#[test]
fn keeps_binary_merge_conflicts_and_replays_independent_arms() {
    let f = setup();
    git(&f, &["switch", "-c", "api"]);
    git(&f, &["config", "merge.custom.driver", "touch ran; exit 0"]);
    git(&f, &["config", "merge.default", "custom"]);
    let branches = ["blocked", "binary", "custom", "fallback", "clean"];
    write(
        &f,
        ".gitattributes",
        "blocked -merge\nbinary merge=binary\ncustom merge=custom\nclean merge=text\n",
    );
    for path in branches {
        write(&f, path, "first\nmiddle\nlast");
    }
    git(&f, &["add", "-A"]);
    git(&f, &["commit", "-m", "parent"]);
    bs(&f, &["track", "api", "--parent", "trunk"]);
    let parent = oid(&f, "api");
    let mut originals = Vec::new();
    for branch in branches {
        git(&f, &["switch", "-c", branch, "api"]);
        commit(&f, branch, "first\nmiddle\nchild", "own");
        bs(&f, &["track", branch, "--parent", "api"]);
        originals.push((branch, oid(&f, branch)));
    }
    git(&f, &["switch", "api"]);
    for path in branches {
        write(&f, path, "parent\nmiddle\nlast");
    }

    let out = f.run_butter(&f.root.join("repo"), &["absorb", "-uf"]);

    assert!(out.status.success(), "{out:?}");
    for (branch, tip) in originals {
        if branch == "clean" {
            assert_eq!(oid(&f, "clean^"), oid(&f, "api"));
            assert_eq!(git(&f, &["show", "clean:clean"]), "parent\nmiddle\nchild");
            continue;
        }
        assert_eq!(oid(&f, branch), tip, "{branch}: {out:?}");
        assert_boundary(&f, branch, "api", &parent);
        assert_eq!(
            git(&f, &["show", &format!("{branch}:{branch}")]),
            "first\nmiddle\nchild"
        );
    }
    assert!(!f.root.join("repo/ran").exists());
    assert!(String::from_utf8_lossy(&out.stderr).contains("bs restack"));
}

#[test]
fn preserves_inherited_boundary_on_blocked_arm_and_recovers_only_own_commits() {
    let f = topic();
    git(&f, &["switch", "-c", "blocked"]);
    bs(&f, &["track", "blocked", "--parent", "api"]);
    git(&f, &["switch", "api"]);
    commit(&f, "shared", "parent", "inherited");
    let old = oid(&f, "api");
    git(&f, &["switch", "blocked"]);
    git(&f, &["merge", "--ff-only", "api"]);
    commit(&f, "shared", "fork", "own");
    let blocked = oid(&f, "blocked");
    add_layer(&f, "leaf", "blocked");
    let leaf = oid(&f, "leaf");
    add_layer(&f, "clean", "api");
    git(&f, &["switch", "api"]);
    write(&f, "shared", "fix");
    let repo = f.root.join("repo");

    let preview = bs(&f, &["absorb", "-u", "--dry-run"]);
    assert!(
        preview.contains(&format!("Would keep blocked at {blocked}"))
            && preview.contains(&format!("boundary {old}")),
        "{preview}"
    );
    let result = f.run_butter(&repo, &["absorb", "-fu"]);

    assert!(result.status.success(), "{result:?}");
    let warning = String::from_utf8(result.stderr).unwrap();
    assert!(
        warning.contains("blocked") && warning.contains("bs restack"),
        "{warning}"
    );
    assert_eq!(oid(&f, "clean^"), oid(&f, "api"));
    assert_eq!(oid(&f, "blocked"), blocked);
    assert_eq!(oid(&f, "leaf"), leaf);
    assert_boundary(&f, "blocked", "api", &old);
    assert_boundary(&f, "leaf", "blocked", &blocked);
    assert_eq!(git(&f, &["branch", "--show-current"]), "api");
    assert!(!repo.join(".git/rebase-merge").exists());
    assert!(!repo.join(".git/rebase-apply").exists());
    git(&f, &["switch", "blocked"]);
    reject(&f, &["restack"]);
    assert_eq!(oid(&f, "REBASE_HEAD"), blocked);
    write(&f, "shared", "resolved");
    git(&f, &["add", "shared"]);
    git(&f, &["config", "core.editor", "true"]);
    bs(&f, &["continue"]);
    assert_eq!(oid(&f, "blocked^"), oid(&f, "api"));
    assert_eq!(oid(&f, "leaf^"), oid(&f, "blocked"));
}

#[test]
fn rejects_unsafe_previews_and_ref_lock_failure_without_moving_any_tip() {
    let f = topic();
    add_layer(&f, "fork", "api");
    git(&f, &["switch", "api"]);
    write(&f, "file", "fix");
    write(&f, "local", "new");
    let repo = f.root.join("repo");
    let remote = f.root.join("remote");
    git(&f, &["clone", "--bare", ".", remote.to_str().unwrap()]);
    git(&f, &["remote", "add", "origin", remote.to_str().unwrap()]);
    git(&f, &["add", "file"]);
    let failed_preview = || {
        let snapshot = || {
            (
                get_navigation_snapshot(&f, &repo),
                object_times(&f),
                f.run_git(&remote, &["show-ref"]).stdout,
                fs::read(repo.join("local")).unwrap(),
            )
        };
        let before = snapshot();
        let error = reject(&f, &["absorb", "-a", "--dry-run"]);
        assert_eq!(snapshot(), before);
        error
    };
    write(&f, ".git/MERGE_HEAD", &oid(&f, "trunk"));
    assert!(!failed_preview().is_empty());
    fs::remove_file(repo.join(".git/MERGE_HEAD")).unwrap();
    let worktree = f.root.join("linked");
    git(&f, &["worktree", "add", worktree.to_str().unwrap(), "fork"]);
    assert!(failed_preview().contains("worktree"));
    git(&f, &["worktree", "remove", worktree.to_str().unwrap()]);
    let fork = oid(&f, "fork");
    git(&f, &["branch", "-f", "fork", "trunk"]);
    assert!(failed_preview().contains("cutoff"));
    git(&f, &["branch", "-f", "fork", &fork]);
    write(&f, ".git/refs/heads/fork.lock", "held");

    let error = reject_without_changes(&f, &["absorb", "-f"]);

    assert!(error.contains(&fork), "{error}");
}

#[cfg(unix)]
#[test]
fn styles_only_the_terminal_stream_and_declines_by_default_after_staging_selection() {
    let f = topic();
    write(&f, "file", "edit");
    let before = get_navigation_snapshot(&f, &f.root.join("repo"));

    for stream in [Terminal::Stdout(120), Terminal::Stderr] {
        let result = f.terminal_output(stream, &["absorb", "-u", "--no-interactive"]);
        assert!(!result.status.success());
        assert_eq!(
            result.stdout.contains(&27),
            matches!(stream, Terminal::Stdout(_))
        );
        assert_eq!(
            result.stderr.contains(&27),
            matches!(stream, Terminal::Stderr)
        );
    }
    let result = f
        .terminal_env("python3")
        .env("TERM", "xterm")
        .args([
            "-c",
            r#"
import os, pty, select, sys, time, fcntl, struct, termios
pid, fd = pty.fork()
if not pid:
    fcntl.ioctl(0, termios.TIOCSWINSZ, struct.pack('HHHH', 24, 120, 0, 0))
    os.execv(sys.argv[1], [sys.argv[1], 'absorb', '--no-color'])
end = time.monotonic() + 12
for prompt, key in [(b'Choose changes', b'\x1b[B\r'), (b'Rewrite', b'\r'), (b'cancelled', b'')]:
    text = b''
    while prompt not in text:
        if not select.select([fd], [], [], max(0,end-time.monotonic()))[0]:
            os.kill(pid, 9)
            raise TimeoutError(text)
        text += os.read(fd, 4096)
    os.write(fd, key)
os.waitpid(pid, 0)
"#,
            env!("CARGO_BIN_EXE_bs"),
        ])
        .output()
        .unwrap();

    assert!(result.status.success(), "{result:?}");
    assert_eq!(get_navigation_snapshot(&f, &f.root.join("repo")), before);
}
