use super::*;

pub(super) const COMMANDS: [&str; 30] = [
    "init",
    "create",
    "track",
    "untrack",
    "ls",
    "trunk",
    "parent",
    "children",
    "info",
    "switch",
    "up",
    "down",
    "top",
    "bottom",
    "modify",
    "pop",
    "fold",
    "squash",
    "rename",
    "move",
    "reorder",
    "restack",
    "sync",
    "continue",
    "abort",
    "submit",
    "upgrade",
    "uninstall",
    "completion",
    "help",
];
const ALIASES: [&str; 3] = ["help", "--help", "-h"];

fn get_help(fixture: &Fixture, args: &[&str]) -> String {
    let output = fixture.run_butter_without_git(&fixture.root, args);
    assert!(
        output.status.success() && output.stderr.is_empty(),
        "{args:?}: {output:?}"
    );
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn submit_help_discloses_upstream_replacement_and_partial_effects() {
    let f = Fixture::new();

    let page = get_help(&f, &["help", "submit"]);

    assert!(!page.to_ascii_lowercase().contains("cache"), "{page}");
    for text in [
        "--set-upstream",
        "replace",
        "later",
        "without pushing or writing",
    ] {
        assert!(page.contains(text), "{page}");
    }
}

#[test]
fn upgrade_help_distinguishes_checking_from_an_explicit_downgrade() {
    let f = Fixture::new();

    let page = get_help(&f, &["-q", "upgrade", "--help", "--no-interactive"]);

    for text in [
        "bs upgrade [--check] [--version <version>]",
        "latest stable",
        "downgrade",
        "bs upgrade --check",
        "bs upgrade --version v1.2.3",
    ] {
        assert!(page.contains(text), "{page}");
    }
}

#[test]
fn uninstall_help_explains_consent_and_cleanup_scope() {
    let f = Fixture::new();

    let page = get_help(&f, &["-q", "uninstall", "--help", "--no-interactive"]);

    for text in [
        "bs uninstall [--yes]",
        ".bs-install",
        "default: No",
        "completion",
        "PATH",
        "bs uninstall --yes",
    ] {
        assert!(page.contains(text), "{text}: {page}");
    }
}

#[test]
fn sync_help_explains_optional_local_cleanup() {
    let f = Fixture::new();

    let page = get_help(&f, &["help", "sync"]);

    for text in [
        "eligible local branches",
        "default: No",
        "non-interactive",
        "cleanup candidates",
    ] {
        assert!(page.contains(text), "{page}");
    }
}

#[test]
fn create_help_explains_short_cluster_messages() {
    let f = Fixture::new();

    let help = get_help(&f, &["help", "create"]);

    assert!(help.contains("Switch to the child before committing"));
    assert!(help.contains("-am \"Add API\""));
    assert!(help.contains("-um"));
    assert!(help.contains("separate argument"));
}

#[test]
fn modify_help_explains_commit_and_replay_choices() {
    let f = Fixture::new();

    let page = get_help(&f, &["help", "modify"]);

    for text in [
        "Amend",
        "descendants",
        "--commit",
        "--message",
        "--no-edit",
        "--edit",
        "--all",
        "--update",
        "-cam",
        "non-interactive",
        "bs continue",
        "bs abort",
    ] {
        assert!(page.contains(text), "{text}: {page}");
    }
}

#[test]
fn distinguishes_combining_branches_from_combining_commits() {
    let f = Fixture::new();

    let fold = get_help(&f, &["help", "fold"]);
    let squash = get_help(&f, &["help", "squash"]);

    for text in ["--keep", "parent", "preserve", "trunk"] {
        assert!(fold.contains(text), "{text}: {fold}");
    }
    for text in [
        "oldest",
        "--message",
        "--no-edit",
        "--edit",
        "non-interactive",
    ] {
        assert!(squash.contains(text), "{text}: {squash}");
    }
    for page in [fold, squash] {
        for text in ["descendants", "bs continue", "bs abort"] {
            assert!(page.contains(text), "{text}: {page}");
        }
    }
}

#[test]
fn distinguishes_the_quick_reference_from_the_full_index() {
    let f = Fixture::new();

    let quick = get_help(&f, &[]);
    let full = get_help(&f, &["help", "--all"]);

    for alias in ALIASES {
        assert_eq!(get_help(&f, &[alias]), quick);
        for all in ["all", "--all"] {
            assert_eq!(get_help(&f, &[alias, all]), full);
        }
    }
    assert!(quick.starts_with("Usage: bs "));
    assert!(quick.contains("global options"));
    assert!(full.contains("Global options"));
    for policy in [
        "colors and bold text",
        "PR links",
        "external programs",
        "nonempty TERM",
        "dumb",
        "empty NO_COLOR disables prompt colors",
    ] {
        assert!(full.contains(policy), "{policy}");
    }
    assert!(full.contains("quick reference"));
    assert!(
        !quick
            .split_whitespace()
            .any(|word| matches!(word, "main" | "api"))
    );
    for item in [
        "bs init [<local-trunk>]",
        "bs create <branch>",
        "bs track [<branch>]",
        "--parent <parent>",
        "ls",
        "bs trunk",
        "bs parent",
        "bs children",
        "bs info",
        "bs switch [<branch>]",
        "bs switch --trunk",
        "up",
        "down",
        "bs modify",
        "bs fold",
        "bs pop",
        "bs squash",
        "bs rename [<new-name>]",
        "bs move [<destination>]",
        "bs reorder",
        "restack",
        "sync",
        "submit",
        "bs help --all",
        "bs help <command>",
    ] {
        assert!(quick.contains(item), "{item}");
    }
    for option in [
        "--refresh",
        "--force",
        "--branch",
        "--missing",
        "--stack",
        "--no-interactive",
        "--no-color",
        "--quiet",
        "--dry-run",
        "--print",
        "--check",
        "--yes",
    ] {
        assert!(!quick.contains(option) && full.contains(option), "{option}");
    }
    for command in COMMANDS {
        assert!(
            full.lines()
                .any(|line| line.split_whitespace().next() == Some(command)),
            "{command}"
        );
    }
    for flag in [
        "-V",
        "--version",
        "-h",
        "--help",
        "--long",
        "-m",
        "-a",
        "--all",
        "-u",
        "--update",
    ] {
        assert!(full.contains(flag), "{flag}");
    }
    assert!(!full.contains("__complete"));
}

#[test]
fn explains_switch_picker_filter_and_literal_destination() {
    let f = Fixture::new();

    let page = get_help(&f, &["help", "switch"]);

    for text in [
        "bs switch --stack",
        "bs switch --trunk",
        "-t, --trunk",
        "ancestors",
        "descendants",
        "trunk",
        "bs switch -- help",
    ] {
        assert!(page.contains(text), "{page}");
    }
    assert!(!page.contains("--stack <"));
}

#[test]
fn lists_preview_only_on_supported_command_forms() {
    let f = Fixture::new();

    let full = get_help(&f, &["help", "--all"]);

    for command in COMMANDS {
        let page = get_help(&f, &["help", command]);
        let supports_preview = matches!(
            command,
            "create"
                | "track"
                | "untrack"
                | "modify"
                | "fold"
                | "pop"
                | "squash"
                | "rename"
                | "move"
                | "reorder"
                | "restack"
                | "sync"
                | "submit"
        );
        for usage in page.lines().take_while(|line| !line.is_empty()) {
            let usage = usage.trim().trim_start_matches("Usage: ");
            assert_eq!(usage.contains("[--dry-run]"), supports_preview, "{usage}");
            assert!(
                full.lines().any(|line| line.trim() == usage) || usage == format!("bs {command}")
            );
        }
        if supports_preview {
            assert!(page.contains("\n  --dry-run "), "{page}");
        }
    }
}

#[test]
fn explains_leaf_first_recovery_and_read_only_inspection() {
    let f = Fixture::new();

    let untrack = get_help(&f, &["help", "untrack"]);
    let ls = get_help(&f, &["help", "ls"]);

    for text in [
        "current branch",
        "leaf",
        "bs untrack --missing --dry-run",
        "bs untrack -- help",
        "Restore",
    ] {
        assert!(untrack.contains(text), "{untrack}");
    }
    assert!(ls.contains("bs untrack --missing --dry-run"));
    assert!(ls.contains("stale"));
}

#[test]
fn shows_the_same_topic_in_both_orders_without_setup() {
    let f = Fixture::new();
    for command in COMMANDS {
        let topic = get_help(&f, &["help", command]);
        for flag in ["-q", "--quiet", "--no-interactive", "--no-color"] {
            assert!(topic.contains(flag), "{topic}");
        }

        assert!(
            topic.starts_with(&format!("Usage: bs {command}")),
            "{topic}"
        );
        assert!(
            topic
                .split_once("Examples:")
                .is_some_and(|(_, examples)| examples.contains(&format!("bs {command}"))),
            "{topic}"
        );
        if matches!(command, "create" | "help") {
            for alias in ALIASES {
                assert_eq!(get_help(&f, &[alias, command]), topic);
                assert_eq!(get_help(&f, &[command, alias]), topic);
            }
        }
    }
    assert_eq!(fs::read_dir(&f.home).unwrap().count(), 0);
}

#[test]
fn rejects_unknown_topics_and_malformed_calls() {
    let f = Fixture::new();
    for args in [
        &["help", "missing"][..],
        &["missing", "--help"],
        &["help", "-all"],
        &["help", "__complete"],
        &["-h", "ls", "extra"],
        &["help", "all", "submit"],
        &["submit", "--stack", "help"],
        &["create", "--help", "name"],
        &["down", "help", "extra"],
    ] {
        let output = f.run_butter_without_git(&f.root, args);

        assert!(
            !output.status.success() && output.stdout.is_empty(),
            "{args:?}"
        );
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(
            error.starts_with("bs: ") && !error.contains("Git 2.39"),
            "{args:?}: {error}"
        );
    }
}

#[test]
fn accepts_literal_help_branches_and_values_without_reinterpreting_options() {
    let f = Fixture::new();
    let repo = f.root.join("repo");
    f.create_checkout(&repo);
    f.run_git(&repo, &["config", "user.name", "Butter Stacks Tests"]);
    f.run_git(
        &repo,
        &["config", "user.email", "butter-tests@example.invalid"],
    );
    let run = |args: &[&str]| {
        let output = f.run_butter(&repo, args);
        assert!(output.status.success(), "{args:?}: {output:?}");
        String::from_utf8(output.stdout).unwrap()
    };

    run(&["init", "trunk"]);
    run(&["create", "--", "help"]);
    assert_eq!(
        f.run_git(&repo, &["branch", "--show-current"]).stdout,
        b"help\n"
    );
    assert!(run(&["track", "--", "help"]).contains("already tracked"));
    assert!(run(&["track", "help", "--parent", "trunk"]).contains("already up to date"));
    f.run_git(&repo, &["branch", "child"]);
    run(&["track", "child", "--parent", "help"]);
    assert_eq!(run(&["ls"]), "◯ child\n◉ help\n◯ trunk\n");
    f.run_git(&repo, &["switch", "trunk"]);
    run(&["up", "--stack", "help"]);
    assert_eq!(
        f.run_git(&repo, &["branch", "--show-current"]).stdout,
        b"help\n"
    );
    fs::write(repo.join("change"), "new").unwrap();
    run(&["create", "work", "-a", "-m", "help"]);

    assert_eq!(
        f.run_git(&repo, &["log", "-1", "--format=%s"]).stdout,
        b"help\n"
    );
    let before = get_navigation_snapshot(&f, &repo);
    for command in ["init", "create", "track"] {
        for value in ["--refresh", "--all", "--help", "bad..name"] {
            let output = f.run_butter(&repo, &[command, "--", value]);
            assert!(!output.status.success(), "{command}: {value}");
        }
    }
    assert_eq!(get_navigation_snapshot(&f, &repo), before);

    let other = f.root.join("other");
    f.create_checkout(&other);
    f.run_git(&other, &["branch", "help"]);
    let init = f.run_butter(&other, &["init", "--", "help"]);
    assert!(init.status.success() && String::from_utf8_lossy(&init.stdout).contains("`help`"));
}
