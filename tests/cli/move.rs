use super::{
    Fixture,
    dry_run::check,
    fs,
    harness::{add_layer, bs, git, reject_without_changes, setup},
};

#[test]
fn moves_only_the_selected_subtree_and_returns_to_trunk() {
    let f = setup();
    for (child, parent) in [
        ("api", "trunk"),
        ("other", "api"),
        ("web", "api"),
        ("ui", "web"),
        ("mobile", "web"),
    ] {
        add_layer(&f, child, parent);
    }
    git(&f, &["switch", "trunk"]);
    git(&f, &["config", "rebase.updateRefs", "true"]);
    git(&f, &["config", "rebase.autoSquash", "true"]);
    git(&f, &["branch", "backup", "web"]);
    let unchanged = ["rev-parse", "trunk", "api", "other", "backup"];
    let before = git(&f, &unchanged);

    bs(&f, &["move", "trunk", "-s", "web"]);

    assert_eq!(git(&f, &unchanged), before);
    assert_eq!(git(&f, &["branch", "--show-current"]), "trunk");
    for child in ["ui", "mobile"] {
        assert_eq!(
            git(&f, &["log", "--format=%s", &format!("trunk..{child}")]),
            format!("work on {child}\nwork on web")
        );
    }
}

#[test]
fn defaults_to_current_and_restacks_even_with_the_same_parent() {
    let f = setup();
    add_layer(&f, "help", "trunk");
    add_layer(&f, "web", "help");
    git(&f, &["switch", "help"]);
    git(&f, &["commit", "--allow-empty", "-m", "new parent work"]);
    git(&f, &["switch", "web"]);

    let output = bs(&f, &["-q", "move", "--no-interactive", "--", "help"]);

    assert!(output.is_empty());
    assert_eq!(git(&f, &["branch", "--show-current"]), "web");
    assert_eq!(
        git(&f, &["log", "-1", "--format=%s", "HEAD^"]),
        "new parent work"
    );
}

#[test]
fn previews_the_original_ranges_and_new_cutoffs_without_touching_either_repo() {
    let f = setup();
    add_layer(&f, "api", "trunk");
    add_layer(&f, "web", "api");
    add_layer(&f, "ui", "web");
    add_layer(&f, "help", "trunk");
    git(&f, &["switch", "-c", "outside"]);
    f.run_git(&f.root, &["clone", "repo", "remote"]);
    git(&f, &["remote", "add", "origin", "../remote"]);
    let repo = f.root.join("repo");
    let args = ["move", "--source", "web", "-q", "--dry-run", "--", "help"];
    let [api, web, ui] = ["api", "web", "ui"].map(|name| git(&f, &["rev-parse", name]));

    check(&f, &repo, &args, true);
    let preview = bs(&f, &args);
    check(&f, &repo, &["move", "ui", "-s", "web", "--dry-run"], false);

    assert_eq!(
        preview,
        format!(
            "Dry run: checkout and conflict outcomes are not guaranteed.\n\
        Would reparent web from api to help\n\
        Would replay web {api}..{web} onto help; would update cutoff to the new parent tip\n\
        Would replay ui {web}..{ui} onto web; would update cutoff to the new parent tip\n\
        Would finish on outside\n"
        )
    );
    bs(&f, &["move", "--source", "web", "help"]);
    assert_eq!(git(&f, &["branch", "--show-current"]), "outside");
    assert_eq!(
        git(&f, &["rev-parse", "ui^^"]),
        git(&f, &["rev-parse", "help"])
    );
}

#[test]
fn rejects_ambiguous_or_invalid_arguments_before_running_git() {
    let f = Fixture::new();
    for args in [
        &["move", "-s"][..],
        &["move", "--source", "--quiet"],
        &["move", "-s", "x", "--source", "y"],
        &["move", "a", "b"],
        &["move", "--dry-run", "--dry-run"],
        &["move", "--stack", "a"],
        &["move", "--"],
        &["move", "--", "a", "b"],
        &["move", ""],
        &["mv", "x"],
    ] {
        let result = f.run_butter_without_git(&f.root, args);

        assert!(!result.status.success());
        let expected = if args[0] == "mv" {
            "unknown command"
        } else {
            "bs move"
        };
        assert!(
            String::from_utf8_lossy(&result.stderr).contains(expected),
            "{result:?}"
        );
    }
}

#[test]
fn refuses_noninteractive_picker_cycles_revisions_and_untracked_names() {
    let f = setup();
    add_layer(&f, "api", "trunk");
    add_layer(&f, "web", "api");
    git(&f, &["branch", "outside"]);
    git(&f, &["switch", "api"]);

    assert!(
        reject_without_changes(&f, &["move", "--no-interactive"]).contains("bs move <destination>")
    );
    for name in [
        "api",
        "web",
        "HEAD",
        "trunk~1",
        "refs/heads/trunk",
        "outside",
    ] {
        assert!(reject_without_changes(&f, &["move", name]).contains("bs ls"));
    }
    for name in ["trunk", "outside", "HEAD"] {
        assert!(reject_without_changes(&f, &["move", "-s", name, "web"]).contains("source"));
    }
    git(&f, &["switch", "--detach"]);
    assert!(
        check(
            &f,
            &f.root.join("repo"),
            &["move", "-s", "web", "trunk"],
            false
        )
        .contains("detached HEAD")
    );
}

#[test]
fn records_full_inheritance_but_refuses_partial_inheritance() {
    let f = setup();
    add_layer(&f, "api", "trunk");
    add_layer(&f, "web", "api");
    git(&f, &["branch", "-f", "api", "web"]);
    git(&f, &["switch", "api"]);
    git(&f, &["commit", "--allow-empty", "-m", "more api"]);
    git(&f, &["switch", "web"]);
    assert!(reject_without_changes(&f, &["move", "trunk"]).contains("shared parent work"));
    git(&f, &["branch", "-f", "api", "web"]);
    git(&f, &["commit", "--allow-empty", "-m", "new web"]);
    let inherited = git(&f, &["rev-parse", "api"]);

    let preview = bs(&f, &["move", "trunk", "--dry-run"]);
    bs(&f, &["move", "trunk"]);

    assert!(preview.contains(&format!(
        "Would record inherited cutoff for web at {inherited}"
    )));
    assert_eq!(git(&f, &["log", "--format=%s", "trunk..web"]), "new web");
}

#[test]
fn refuses_divergent_siblings_with_a_shared_replay_prefix_before_saving() {
    let f = setup();
    let repo = f.root.join("repo");
    git(&f, &["switch", "-c", "source"]);
    fs::write(repo.join("file"), "common").unwrap();
    git(&f, &["add", "file"]);
    git(&f, &["commit", "-m", "common"]);
    git(&f, &["branch", "destination"]);
    for name in ["source", "destination"] {
        git(&f, &["switch", name]);
        fs::write(repo.join("file"), name).unwrap();
        git(&f, &["commit", "-am", name]);
        bs(&f, &["track", "--parent", "trunk"]);
    }
    git(&f, &["switch", "source"]);

    for args in [
        &["move", "destination", "--dry-run"][..],
        &["move", "destination"],
    ] {
        let error = check(&f, &repo, args, false);

        assert!(error.contains("shared parent work"), "{error}");
    }
}

#[test]
fn allows_a_fully_inherited_destination_without_trimming_the_original_range() {
    let f = setup();
    let repo = f.root.join("repo");
    git(&f, &["switch", "-c", "destination"]);
    fs::write(repo.join("shared"), "destination").unwrap();
    git(&f, &["add", "shared"]);
    git(&f, &["commit", "-m", "destination"]);
    bs(&f, &["track", "--parent", "trunk"]);
    git(&f, &["switch", "-c", "source"]);
    git(&f, &["commit", "--allow-empty", "-m", "source"]);
    bs(&f, &["track", "--parent", "trunk"]);
    let [base, destination, source] =
        ["trunk", "destination", "source"].map(|name| git(&f, &["rev-parse", name]));

    let preview = bs(&f, &["move", "destination", "--dry-run"]);
    bs(&f, &["move", "destination"]);

    assert!(preview.contains(&format!(
        "Would replay source {base}..{source} onto destination"
    )));
    let metadata = fs::read_to_string(repo.join(".git/butter-stacks")).unwrap();
    assert!(metadata.contains(&format!(
        "refs/heads/source\trefs/heads/destination\t{destination}\n"
    )));
    assert_eq!(git(&f, &["rev-parse", "destination"]), destination);
    assert_eq!(
        git(&f, &["log", "--format=%s", "destination..source"]),
        "source"
    );
}

#[test]
fn respects_exact_update_refs_reservations_in_a_detached_worktree() {
    let f = setup();
    let repo = f.root.join("repo");
    add_layer(&f, "api", "trunk");
    add_layer(&f, "we", "api");
    add_layer(&f, "web", "api");
    git(&f, &["switch", "-c", "topic"]);
    git(&f, &["commit", "--allow-empty", "-m", "topic"]);
    git(&f, &["switch", "trunk"]);
    git(&f, &["worktree", "add", "../linked", "topic"]);
    let pause = f.run_git_output(
        &f.root.join("linked"),
        &["rebase", "--update-refs", "--exec", "false", "api"],
    );
    assert!(!pause.status.success());
    let rebase = repo.join(".git/worktrees/linked/rebase-merge");
    assert_eq!(
        fs::read_to_string(rebase.join("head-name")).unwrap().trim(),
        "refs/heads/topic"
    );
    let updates = fs::read_to_string(rebase.join("update-refs")).unwrap();
    assert!(updates.lines().any(|line| line == "refs/heads/web"));
    let reserved = git(&f, &["rev-parse", "web", "topic"]);

    for args in [
        &["move", "trunk", "-s", "web", "--dry-run"][..],
        &["move", "trunk", "-s", "web"],
    ] {
        let error = check(&f, &repo, args, false);
        assert!(error.contains("rebase in progress"), "{error}");
    }
    check(&f, &repo, &["move", "trunk", "-s", "we", "--dry-run"], true);
    bs(&f, &["move", "trunk", "-s", "we"]);

    assert_eq!(
        fs::read_to_string(rebase.join("update-refs")).unwrap(),
        updates
    );
    assert_eq!(git(&f, &["rev-parse", "web", "topic"]), reserved);
    let trunk = git(&f, &["rev-parse", "trunk"]);
    assert_eq!(git(&f, &["rev-parse", "we^"]), trunk);
    let metadata = fs::read_to_string(repo.join(".git/butter-stacks")).unwrap();
    assert!(metadata.contains(&format!("refs/heads/we\trefs/heads/trunk\t{trunk}\n")));

    fs::rename(rebase.join("update-refs"), rebase.join("saved-updates")).unwrap();
    fs::create_dir(rebase.join("update-refs")).unwrap();
    let error = check(&f, &repo, &["move", "api", "-s", "we"], false);
    assert!(
        error.contains("cannot verify worktree rebase updates"),
        "{error}"
    );
}

#[test]
fn rejects_occupied_and_detached_reserved_descendants_before_saving() {
    let f = setup();
    add_layer(&f, "api", "trunk");
    add_layer(&f, "web", "api");
    add_layer(&f, "ui", "web");
    git(&f, &["switch", "web"]);
    git(&f, &["worktree", "add", "../linked", "ui"]);
    assert!(reject_without_changes(&f, &["move", "trunk"]).contains("another worktree"));

    let pause = f.run_git_output(
        &f.root.join("linked"),
        &["rebase", "--exec", "false", "web"],
    );

    assert!(!pause.status.success());
    for args in [&["move", "trunk"][..], &["move", "--dry-run", "trunk"]] {
        assert!(check(&f, &f.root.join("repo"), args, false).contains("rebase in progress"));
    }
}

#[test]
fn rejects_obstructions_tracked_changes_and_stale_history_before_writing() {
    let f = setup();
    let repo = f.root.join("repo");
    add_layer(&f, "api", "trunk");
    add_layer(&f, "web", "api");
    fs::write(repo.join("notes"), "web").unwrap();
    git(&f, &["add", "notes"]);
    git(&f, &["commit", "-m", "notes"]);
    git(&f, &["switch", "trunk"]);
    fs::write(repo.join("notes"), "mine").unwrap();
    let refuse = |problem: &str| {
        for args in [
            &["move", "trunk", "-s", "web"][..],
            &["move", "trunk", "-s", "web", "--dry-run"],
        ] {
            let error = check(&f, &repo, args, false);
            assert!(error.contains(problem), "{error}");
        }
    };

    refuse("local file collision");
    git(&f, &["add", "notes"]);
    refuse("tracked changes");
    git(&f, &["reset", "--", "notes"]);
    git(&f, &["branch", "-f", "web", "trunk"]);
    refuse("stale cutoff");
    assert_eq!(fs::read_to_string(repo.join("notes")).unwrap(), "mine");
}

fn pause_on_descendant() -> Fixture {
    let f = setup();
    let repo = f.root.join("repo");
    git(&f, &["switch", "-c", "api"]);
    fs::write(repo.join("shared"), "api").unwrap();
    git(&f, &["add", "shared"]);
    git(&f, &["commit", "-m", "api"]);
    bs(&f, &["track", "--parent", "trunk"]);
    add_layer(&f, "web", "api");
    git(&f, &["switch", "-c", "ui"]);
    fs::write(repo.join("shared"), "ui").unwrap();
    git(&f, &["commit", "-am", "ui"]);
    bs(&f, &["track", "--parent", "web"]);
    add_layer(&f, "widget", "ui");
    git(&f, &["switch", "-c", "outside", "api"]);

    let result = f.run_butter(&repo, &["move", "trunk", "-s", "web"]);

    let error = String::from_utf8_lossy(&result.stderr);
    assert!(!result.status.success());
    for text in [
        "Stopped restacking ui onto web",
        "Finished: 1\nPending: 1\n",
        "bs move --source 'web' 'trunk'",
    ] {
        assert!(error.contains(text), "{error}");
    }
    assert!(!error.contains("bs restack"));
    f
}

#[test]
fn refuses_an_active_operation_or_merge_in_the_selected_range() {
    let f = setup();
    let repo = f.root.join("repo");
    add_layer(&f, "api", "trunk");
    add_layer(&f, "web", "api");
    add_layer(&f, "other", "trunk");
    git(&f, &["switch", "web"]);
    git(&f, &["merge", "--no-commit", "other"]);

    for args in [&["move", "trunk"][..], &["move", "trunk", "--dry-run"]] {
        assert!(check(&f, &repo, args, false).contains("operation is in progress"));
    }
    git(&f, &["commit", "-m", "merge other"]);

    assert!(reject_without_changes(&f, &["move", "trunk"]).contains("non-linear history"));
}

#[test]
fn pins_inherited_descendant_ranges_before_a_source_conflict() {
    let f = setup();
    let repo = f.root.join("repo");
    add_layer(&f, "api", "trunk");
    fs::write(repo.join("shared"), "api").unwrap();
    git(&f, &["add", "shared"]);
    git(&f, &["commit", "-m", "api"]);
    add_layer(&f, "web", "api");
    fs::write(repo.join("shared"), "web").unwrap();
    git(&f, &["commit", "-am", "web"]);
    add_layer(&f, "ui", "web");
    git(&f, &["branch", "-f", "web", "ui"]);
    let inherited = git(&f, &["rev-parse", "web"]);
    git(&f, &["commit", "--allow-empty", "-m", "new ui"]);

    let stopped = f.run_butter(&repo, &["move", "-s", "web", "trunk"]);

    assert!(!stopped.status.success());
    assert!(String::from_utf8_lossy(&stopped.stderr).contains("Stopped restacking web onto trunk"));
    let metadata = fs::read_to_string(repo.join(".git/butter-stacks")).unwrap();
    assert!(metadata.contains(&format!("refs/heads/ui\trefs/heads/web\t{inherited}\n")));
    git(&f, &["add", "shared"]);
    bs(&f, &["continue"]);
    assert_eq!(git(&f, &["branch", "--show-current"]), "ui");
    assert_eq!(git(&f, &["log", "--format=%s", "web..ui"]), "new ui");
    assert_eq!(
        git(&f, &["log", "--format=%s", "trunk..web"]),
        "work on ui\nweb\nwork on web"
    );
}

#[test]
fn rejects_stale_return_tip_and_invalid_marker_before_continue_or_abort() {
    let f = pause_on_descendant();
    let repo = f.root.join("repo");
    let marker = repo.join(".git/rebase-merge/butter");
    let saved = fs::read_to_string(&marker).unwrap();
    let reject_recovery = || {
        for command in ["abort", "continue"] {
            let error = check(&f, &repo, &[command], false);
            assert!(error.contains("no matching Butter rebase"), "{error}");
        }
    };
    git(&f, &["branch", "-f", "outside", "trunk"]);
    reject_recovery();
    git(&f, &["branch", "-f", "outside", "api"]);
    fs::write(
        &marker,
        saved.replace("move\trefs/heads/web", "move\trefs/heads/ui"),
    )
    .unwrap();
    reject_recovery();
    fs::write(&marker, saved).unwrap();
    git(&f, &["add", "shared"]);

    bs(&f, &["continue"]);

    assert_eq!(git(&f, &["branch", "--show-current"]), "outside");
    assert_eq!(git(&f, &["show", "widget:shared"]), "ui");
    assert_eq!(
        git(&f, &["log", "--format=%s", "trunk..widget"]),
        "work on widget\nui\nwork on web"
    );
}

#[test]
fn abort_returns_to_external_start_preserves_links_and_retries_only_the_subtree() {
    let f = pause_on_descendant();
    let repo = f.root.join("repo");
    let tips = git(&f, &["rev-parse", "web", "ui", "widget"]);

    let message = bs(&f, &["abort"]);

    assert!(message.contains("bs move --source 'web' 'trunk'") && !message.contains("bs restack"));
    assert_eq!(git(&f, &["branch", "--show-current"]), "outside");
    assert_eq!(git(&f, &["rev-parse", "web", "ui", "widget"]), tips);
    let metadata = fs::read_to_string(repo.join(".git/butter-stacks")).unwrap();
    assert!(metadata.contains("refs/heads/web\trefs/heads/trunk\t"));
    assert_eq!(
        git(&f, &["log", "--format=%s", "trunk..web"]),
        "work on web"
    );
    let result = f.run_butter(&repo, &["move", "--source", "web", "trunk"]);
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("Stopped restacking ui onto web"));
}

#[cfg(unix)]
#[test]
fn rechecks_destination_under_the_metadata_lock_before_saving() {
    let mut f = setup();
    add_layer(&f, "api", "trunk");
    add_layer(&f, "web", "api");
    add_layer(&f, "other", "trunk");
    git(&f, &["switch", "web"]);
    let repo = f.root.join("repo");
    let metadata = repo.join(".git/butter-stacks");
    let before = fs::read(&metadata).unwrap();
    f.wrap_git(
        r#"
        if test -d .git/butter-stacks.lock && test "$1" = for-each-ref; then
            real-git branch -f other trunk || exit 1
        fi
    "#,
    );

    let result = f.run_butter(&repo, &["move", "other"]);

    assert!(!result.status.success());
    assert!(
        String::from_utf8_lossy(&result.stderr).contains("branch changed: other"),
        "{result:?}"
    );
    assert_eq!(fs::read(metadata).unwrap(), before);
    assert_eq!(git(&f, &["branch", "--show-current"]), "web");
}

#[cfg(unix)]
#[test]
fn styles_move_preview_and_diagnostics_on_their_own_streams() {
    use super::Terminal;
    let f = setup();
    add_layer(&f, "api", "trunk");
    add_layer(&f, "web", "api");
    let preview = ["move", "trunk", "--dry-run"];

    let (styled, plain) = f.assert_color_parity(Terminal::Stdout(120), &preview, true);
    let redirected = f.terminal_output(Terminal::Stderr, &preview);
    let (error, _) = f.assert_color_parity(Terminal::Stderr, &["move", "--no-interactive"], false);

    assert!(styled.contains("\x1b[1mWould reparent"));
    assert_eq!(redirected.stdout, plain.as_bytes());
    assert!(error.contains("\x1b[36mbs move <destination>"));
}
