use super::{
    fs, get_navigation_snapshot,
    harness::{add_layer, bs, git, reject_without_changes, setup},
};

mod missing {
    use super::*;

    #[test]
    fn removes_twelve_deleted_layers_not_cached_remotes_or_local_work() {
        let f = setup();
        let repo = f.root.join("repo");
        let mut parent = "trunk".to_owned();
        let mut names = Vec::new();
        for n in 1..=12 {
            let name = format!("feat/{n}");
            add_layer(&f, &name, &parent);
            git(
                &f,
                &["update-ref", &format!("refs/remotes/origin/{name}"), "HEAD"],
            );
            names.push(name.clone());
            parent = name;
        }
        git(&f, &["switch", "trunk"]);
        git(&f, &["commit", "--allow-empty", "-m", "rewritten landing"]);
        git(&f, &["switch", "-c", "fix"]);
        git(&f, &["commit", "--allow-empty", "-m", "local work"]);
        for name in &names {
            git(&f, &["branch", "-D", name]);
        }
        let mut expected = get_navigation_snapshot(&f, &repo);
        let bullets: String = names
            .iter()
            .rev()
            .map(|name| format!("  - {name}\n"))
            .collect();

        for args in [&["ls"][..], &["ls", "--long"]] {
            let listing = f.run_butter(&repo, args);

            assert!(!listing.status.success());
            assert!(
                listing.stdout.is_empty(),
                "{}",
                String::from_utf8_lossy(&listing.stdout)
            );
            assert_eq!(
                String::from_utf8(listing.stderr).unwrap(),
                format!(
                    "bs: Missing local branches:\n{bullets}Preview cleanup: bs untrack --missing --dry-run\n"
                )
            );
            assert_eq!(get_navigation_snapshot(&f, &repo), expected);
        }

        let preview = bs(&f, &["untrack", "--missing", "--dry-run"]);

        assert_eq!(preview, format!("Would untrack:\n{bullets}"));
        assert_eq!(get_navigation_snapshot(&f, &repo), expected);

        let applied = bs(&f, &["untrack", "--missing"]);

        assert_eq!(applied, format!("Untracked:\n{bullets}"));
        expected.metadata = b"butter-stacks-v0\nrefs/heads/trunk\n".to_vec();
        assert_eq!(get_navigation_snapshot(&f, &repo), expected);
        assert_eq!(bs(&f, &["ls", "--long"]), "No tracked stacks.\n");
        assert!(bs(&f, &["untrack", "--missing"]).contains("No missing"));
        assert_eq!(get_navigation_snapshot(&f, &repo), expected);
        bs(&f, &["track", "fix", "--parent", "trunk"]);
    }

    #[test]
    fn preserves_stale_siblings_and_discards_gone_cutoffs() {
        let f = setup();
        add_layer(&f, "base", "trunk");
        add_layer(&f, "live", "base");
        add_layer(&f, "lost", "base");
        add_layer(&f, "tip", "lost");
        let gone = git(&f, &["rev-parse", "lost"]);
        git(&f, &["switch", "trunk"]);
        git(&f, &["branch", "-f", "live", "trunk"]);
        git(&f, &["branch", "-D", "lost", "tip"]);
        fs::remove_file(
            f.root
                .join("repo/.git/objects")
                .join(&gone[..2])
                .join(&gone[2..]),
        )
        .unwrap();
        let path = f.root.join("repo/.git/butter-stacks");
        let expected: String = fs::read_to_string(&path)
            .unwrap()
            .split_inclusive('\n')
            .filter(|line| {
                !line.starts_with("refs/heads/lost\t") && !line.starts_with("refs/heads/tip\t")
            })
            .collect();

        let applied = bs(&f, &["untrack", "--missing"]);

        assert_eq!(applied, "Untracked:\n  - tip\n  - lost\n");
        assert_eq!(fs::read_to_string(path).unwrap(), expected);
        let error = reject_without_changes(&f, &["ls"]);
        assert!(error.contains("  - live\nInspect"), "{error}");
        assert!(!error.contains("--refresh"));
        assert!(
            reject_without_changes(&f, &["track", "--refresh", "live"]).contains("not an ancestor")
        );
    }

    #[test]
    fn blocks_the_entire_batch_across_forks_and_alternating_gaps() {
        let f = setup();
        add_layer(&f, "other", "trunk");
        add_layer(&f, "base", "trunk");
        add_layer(&f, "left", "base");
        add_layer(&f, "lost", "left");
        add_layer(&f, "right", "base");
        git(&f, &["branch", "-D", "base", "other", "lost"]);

        for args in [
            &["untrack", "--missing"][..],
            &["untrack", "--dry-run", "--missing"],
        ] {
            let error = reject_without_changes(&f, args);

            assert!(error.contains("  - left\n  - right\n"), "{error}");
            assert!(error.contains("Restore"));
            assert!(error.contains("leaves first"));
        }
        bs(&f, &["untrack"]);
        let error = reject_without_changes(&f, &["ls"]);
        assert!(error.contains("Restore"));
        assert!(!error.contains("bs untrack"));
        assert!(reject_without_changes(&f, &["untrack", "left"]).contains("lost"));
    }
}

mod leaf {
    use super::*;

    #[test]
    fn accepts_current_named_and_literal_leaves_without_cascading() {
        let f = setup();
        add_layer(&f, "parent", "trunk");
        add_layer(&f, "help", "parent");
        add_layer(&f, "leaf", "parent");
        git(&f, &["branch", "-D", "parent"]);
        git(&f, &["reset", "--hard", "trunk"]);

        let preview = bs(&f, &["untrack", "--dry-run"]);

        assert_eq!(preview, "Would untrack:\n  - leaf\n");
        assert_eq!(bs(&f, &["untrack"]), "Untracked:\n  - leaf\n");
        assert_eq!(bs(&f, &["untrack", "--", "help"]), "Untracked:\n  - help\n");
        assert!(reject_without_changes(&f, &["ls"]).contains("  - parent\n"));
    }

    #[test]
    fn rejects_ambiguous_targets_and_saved_children() {
        let f = setup();
        add_layer(&f, "parent", "trunk");
        add_layer(&f, "live", "parent");
        add_layer(&f, "gone", "parent");
        git(&f, &["switch", "-c", "other"]);
        git(&f, &["branch", "-D", "gone"]);

        let error = reject_without_changes(&f, &["untrack", "parent"]);

        assert!(error.contains("  - gone\n  - live\n"), "{error}");
        for args in [
            &["untrack"][..],
            &["untrack", "trunk"],
            &["untrack", "gone"],
            &["untrack", "unknown"],
            &["untrack", "--missing", "live"],
            &["untrack", "--missing", "--missing"],
            &["untrack", "--dry-run", "--dry-run"],
            &["untrack", "live", "other"],
            &["untrack", "--"],
            &["untrack", "--force"],
        ] {
            reject_without_changes(&f, args);
        }
        git(&f, &["switch", "--detach"]);
        let out = f.run_butter(&f.root.join("repo"), &["untrack"]);
        assert!(!out.status.success());
        assert!(String::from_utf8_lossy(&out.stderr).contains("detached"));
        bs(&f, &["untrack", "live"]);
        bs(&f, &["untrack", "--missing"]);
    }
}

mod safety {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn refuses_loose_ref_symlinks_to_existing_branches() {
        let f = setup();
        add_layer(&f, "leaf", "trunk");
        git(&f, &["switch", "trunk"]);
        git(&f, &["branch", "-D", "leaf"]);
        let repo = f.root.join("repo");
        let path = repo.join(".git/refs/heads/leaf");
        std::os::unix::fs::symlink("trunk", &path).unwrap();
        let before = get_navigation_snapshot(&f, &repo);

        let preview = f.run_butter(&repo, &["untrack", "leaf", "--dry-run"]);
        let apply = f.run_butter(&repo, &["untrack", "leaf"]);

        for result in [preview, apply] {
            assert!(!result.status.success());
            assert!(result.stdout.is_empty());
            assert!(String::from_utf8_lossy(&result.stderr).contains("symbolic"));
        }
        assert_eq!(fs::read_link(path).unwrap(), std::path::Path::new("trunk"));
        assert_eq!(get_navigation_snapshot(&f, &repo), before);
    }

    #[cfg(unix)]
    #[test]
    fn refuses_dangling_loose_ref_symlinks_even_when_git_reports_absence() {
        let f = setup();
        add_layer(&f, "leaf", "trunk");
        git(&f, &["switch", "trunk"]);
        git(&f, &["branch", "-D", "leaf"]);
        let repo = f.root.join("repo");
        let path = repo.join(".git/butter-stacks");
        let before = fs::read(&path).unwrap();
        std::os::unix::fs::symlink("absent", repo.join(".git/refs/heads/leaf")).unwrap();

        let output = f.run_butter(&repo, &["untrack", "--missing"]);

        assert!(!output.status.success());
        assert!(output.stdout.is_empty());
        assert_eq!(fs::read(path).unwrap(), before);
    }

    #[test]
    fn preserves_dirty_checkout_and_refuses_operation_recovery_lock_and_other_worktree() {
        let f = setup();
        add_layer(&f, "leaf", "trunk");
        let repo = f.root.join("repo");
        git(&f, &["switch", "trunk"]);
        git(&f, &["worktree", "add", "../linked", "leaf"]);
        let linked = f.root.join("linked");
        let original = fs::read(linked.join(".git")).unwrap();

        assert!(reject_without_changes(&f, &["untrack", "leaf"]).contains("worktree"));
        assert_eq!(fs::read(linked.join(".git")).unwrap(), original);
        git(&f, &["worktree", "remove", "../linked"]);
        for name in ["butter-stacks.lock", "rebase-merge", "sequencer"] {
            let marker = repo.join(".git").join(name);
            fs::create_dir(&marker).unwrap();
            fs::write(marker.join("butter-pause"), "saved").unwrap();

            reject_without_changes(&f, &["untrack", "leaf"]);
            reject_without_changes(&f, &["untrack", "--dry-run", "leaf"]);

            assert_eq!(fs::read(marker.join("butter-pause")).unwrap(), b"saved");
            fs::remove_dir_all(marker).unwrap();
        }
        fs::write(repo.join("dirty"), "staged").unwrap();
        git(&f, &["add", "dirty"]);
        fs::write(repo.join("dirty"), "unstaged").unwrap();
        fs::write(repo.join("new"), "untracked").unwrap();
        let mut expected = get_navigation_snapshot(&f, &repo);

        bs(&f, &["untrack", "leaf"]);

        expected.metadata = b"butter-stacks-v0\nrefs/heads/trunk\n".to_vec();
        assert_eq!(get_navigation_snapshot(&f, &repo), expected);
        assert_eq!(fs::read(repo.join("new")).unwrap(), b"untracked");
    }

    #[test]
    fn refuses_missing_trunk_symbolic_and_broken_refs() {
        let f = setup();
        add_layer(&f, "leaf", "trunk");
        git(&f, &["switch", "-c", "other"]);
        git(&f, &["branch", "-D", "leaf", "trunk"]);
        reject_without_changes(&f, &["untrack", "--missing"]);
        git(&f, &["branch", "trunk"]);
        let repo = f.root.join("repo");
        let path = repo.join(".git/butter-stacks");
        let before = fs::read(&path).unwrap();
        for contents in [
            "ref: refs/heads/trunk\n",
            "ref: refs/heads/absent\n",
            "broken\n",
        ] {
            fs::write(repo.join(".git/refs/heads/leaf"), contents).unwrap();

            for args in [&["untrack", "--missing"][..], &["untrack", "leaf"], &["ls"]] {
                let output = f.run_butter(&repo, args);

                assert!(!output.status.success(), "{args:?} {contents}");
                assert!(output.stdout.is_empty());
                assert_eq!(fs::read(&path).unwrap(), before);
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn fails_closed_on_lookup_errors_and_changes_under_lock() {
        for action in [
            "exit 128",
            "git branch leaf",
            "echo winner > .git/butter-stacks",
            "git symbolic-ref HEAD refs/heads/trunk",
        ] {
            let f = setup();
            add_layer(&f, "leaf", "trunk");
            let repo = f.root.join("repo");
            let path = repo.join(".git/butter-stacks");
            let original = fs::read(&path).unwrap();
            let mut args = vec!["untrack"];
            if !action.contains("HEAD") {
                git(&f, &["switch", "trunk"]);
                git(&f, &["branch", "-D", "leaf"]);
                args.push("--missing");
            }
            let condition = if action.starts_with("exit") {
                r#"[ "$1" = show-ref ] && [ "$4" = refs/heads/leaf ]"#
            } else {
                "[ -d .git/butter-stacks.lock ] && [ ! -f fired ]"
            };
            let shim = f.root.join("git");
            crate::install_executable(
                &shim,
                &format!(
                    "#!/bin/sh\nPATH=\"${{PATH#*:}}\"\nif {condition}; then touch fired; {action}; fi\nexec git \"$@\"\n"
                ),
                0o755,
            );
            let search = format!("{}:{}", f.root.display(), f.path.to_string_lossy());

            let out = f.run_butter_with_path(&repo, &args, search.as_ref());

            assert!(repo.join("fired").exists(), "{action}");
            assert!(!out.status.success(), "{action}");
            assert!(out.stdout.is_empty());
            assert_eq!(
                fs::read(path).unwrap(),
                if action.starts_with("echo") {
                    b"winner\n".to_vec()
                } else {
                    original
                }
            );
            assert!(!repo.join(".git/butter-stacks.lock").exists());
        }
    }
}

mod inspect {
    use super::*;

    #[test]
    fn avoids_recommending_an_occupied_live_leaf() {
        let f = setup();
        add_layer(&f, "base", "trunk");
        add_layer(&f, "leaf", "base");
        git(&f, &["switch", "trunk"]);
        git(&f, &["worktree", "add", "../linked", "leaf"]);
        git(&f, &["branch", "-D", "base"]);

        for args in [&["ls"][..], &["ls", "--long"], &["untrack", "--missing"]] {
            let error = reject_without_changes(&f, args);

            assert!(error.contains("  - leaf\n"), "{error}");
            assert!(
                error.contains("worktree") && error.contains("Restore"),
                "{error}"
            );
            assert!(!error.contains("bs untrack"), "{error}");
        }
    }

    #[test]
    fn avoids_recommending_cleanup_of_a_missing_worktree_head() {
        let f = setup();
        add_layer(&f, "leaf", "trunk");
        git(&f, &["switch", "trunk"]);
        git(&f, &["worktree", "add", "../linked", "leaf"]);
        git(&f, &["update-ref", "-d", "refs/heads/leaf"]);

        for args in [&["ls"][..], &["ls", "--long"]] {
            let error = reject_without_changes(&f, args);

            assert!(error.contains("  - leaf\n"), "{error}");
            assert!(
                error.contains("worktree") && error.contains("Restore"),
                "{error}"
            );
            assert!(!error.contains("bs untrack"), "{error}");
        }
        assert!(reject_without_changes(&f, &["untrack", "--missing"]).contains("worktree"));
    }

    #[test]
    fn lists_healthy_stacks_beside_missing_fork_and_stale_rows() {
        let f = setup();
        add_layer(&f, "base", "trunk");
        for branch in ["web", "api", "gone"] {
            add_layer(&f, branch, "base");
        }
        add_layer(&f, "healthy", "trunk");
        git(&f, &["branch", "-f", "api", "trunk"]);
        git(&f, &["branch", "-D", "base", "gone"]);
        let repo = f.root.join("repo");
        let before = get_navigation_snapshot(&f, &repo);

        for args in [&["ls"][..], &["ls", "--long"]] {
            let output = f.run_butter(&repo, args);

            assert!(!output.status.success());
            let rows = String::from_utf8(output.stdout).unwrap();
            let errors = String::from_utf8(output.stderr).unwrap();
            assert!(rows.contains("healthy"), "{rows}");
            assert_eq!(rows.matches('×').count(), 1, "{rows}");
            assert!(rows.contains("api") && rows.contains("web"));
            assert_eq!(rows.contains("work on healthy"), args.len() == 2);
            assert!(!rows.contains("work on web"));
            assert!(!rows.contains("work on api"));
            assert!(
                errors.starts_with("bs: Missing local branches:\n  - gone\n  - base\n"),
                "{errors}"
            );
            assert!(errors.contains("  - api\n  - web\n"));
            assert!(errors.contains("stale tracked stacks metadata"));
            assert!(errors.contains("Restore"));
            assert!(!errors.contains("--refresh"));
            assert!(!errors.contains("--missing"));
            assert!(!errors.contains('\x1b'));
            assert_eq!(get_navigation_snapshot(&f, &repo), before);
        }
        assert!(reject_without_changes(&f, &["track", "--refresh"]).contains("bs ls"));
    }

    #[test]
    fn suggests_preview_only_for_confirmed_absence() {
        let f = setup();
        add_layer(&f, "base", "trunk");
        add_layer(&f, "tip", "base");
        git(&f, &["switch", "trunk"]);
        git(&f, &["branch", "-D", "base", "tip"]);

        let error = reject_without_changes(&f, &["ls"]);

        assert!(
            error.contains("  - tip\n  - base\nPreview cleanup: bs untrack --missing --dry-run"),
            "{error}"
        );
        for reason in ["bad ref", "invalid cutoff"] {
            let path = f.root.join("repo/.git/butter-stacks");
            let saved = fs::read_to_string(&path).unwrap();
            let invalid = if reason == "bad ref" {
                saved.replace("tip", "ti\x1bp")
            } else {
                saved.replace(&git(&f, &["rev-parse", "trunk"]), "oops")
            };
            fs::write(&path, invalid).unwrap();

            let output = f.run_butter(&f.root.join("repo"), &["ls", "--long"]);

            assert!(!output.status.success());
            assert!(output.stdout.is_empty());
            let errors = String::from_utf8(output.stderr).unwrap();
            assert!(errors.contains("\n  - "), "{errors}");
            assert!(!errors.contains(['\x1b']));
            assert!(!errors.contains("untrack"));
            fs::write(path, saved).unwrap();
        }
    }
}
