use super::*;

pub(super) const COMMANDS: [&str; 34] = [
    "guide",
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
    "absorb",
    "pop",
    "delete",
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
    "config",
    "upgrade",
    "uninstall",
    "completion",
    "help",
];
const ALIASES: [&str; 3] = ["help", "--help", "-h"];
pub(super) const COMMAND_ALIASES: [(&str, &str); 23] = [
    ("c", "create"),
    ("tr", "track"),
    ("ut", "untrack"),
    ("l", "ls"),
    ("sw", "switch"),
    ("co", "switch"),
    ("u", "up"),
    ("d", "down"),
    ("t", "top"),
    ("b", "bottom"),
    ("m", "modify"),
    ("ab", "absorb"),
    ("dl", "delete"),
    ("f", "fold"),
    ("sq", "squash"),
    ("rn", "rename"),
    ("mv", "move"),
    ("ro", "reorder"),
    ("r", "restack"),
    ("y", "sync"),
    ("cn", "continue"),
    ("s", "submit"),
    ("update", "upgrade"),
];

#[test]
fn shows_primary_aliases_in_indexes_and_all_spellings_on_canonical_pages() {
    let f = Fixture::new();
    let full = get_help(&f, &["help", "--all"]);
    let quick = get_help(&f, &["help"]);

    for (alias, command) in COMMAND_ALIASES {
        let page = get_help(&f, &["help", command]);

        assert_eq!(get_help(&f, &["-q", "help", alias]), page);
        assert_eq!(get_help(&f, &[alias, "--help"]), page);
        let label = match command {
            "switch" => "Aliases: sw, co".to_owned(),
            _ => format!("Alias: {alias}"),
        };
        assert!(page.lines().any(|line| line == label), "{command}");
        for index in [&full, &quick] {
            let row = index
                .lines()
                .find(|line| line.starts_with(&format!("  bs {command} ")));
            if let Some(row) = row {
                assert_eq!(
                    row.split_whitespace().nth(2) == Some(alias),
                    !matches!(alias, "co" | "update"),
                    "{row}"
                );
            } else {
                assert_eq!(index, &quick, "{command}");
            }
        }
    }
}

#[test]
fn executes_aliases_without_rewriting_branch_names_or_mutating_during_preview() {
    let f = Fixture::new();
    let repo = f.root.join("repo");
    f.create_checkout(&repo);
    let run = |args: &[&str]| {
        let output = f.run_butter(&repo, args);
        assert!(output.status.success(), "{args:?}: {output:?}");
        String::from_utf8(output.stdout).unwrap()
    };
    run(&["init", "trunk"]);

    let before = run(&["ls"]);
    let preview = run(&["c", "--dry-run", "--", "sw"]);

    assert_eq!(preview, run(&["create", "--dry-run", "--", "sw"]));
    assert_eq!(run(&["l"]), before);
    run(&["-q", "c", "sw"]);
    run(&["co", "trunk"]);
    run(&["sw", "--", "sw"]);
    assert_eq!(run(&["l"]), "◉ sw\n◯ trunk\n");
    let error = f.run_butter(&repo, &["sw", "--bad"]);
    assert!(!error.status.success());
    assert_eq!(
        error.stderr,
        f.run_butter(&repo, &["switch", "--bad"]).stderr
    );
}

fn get_help(fixture: &Fixture, args: &[&str]) -> String {
    let output = fixture.run_butter_without_git(&fixture.root, args);
    assert!(
        output.status.success() && output.stderr.is_empty(),
        "{args:?}: {output:?}"
    );
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn completion_help_distinguishes_the_picker_from_unattended_use() {
    let f = Fixture::new();

    let page = get_help(&f, &["completion", "--help"]);
    let index = get_help(&f, &["help", "--all"]);

    assert!(index.contains("  bs completion  "));
    for text in [
        "bs completion [<shell>] [--print]",
        "bash, zsh, fish or powershell",
        "A shell is required with --no-interactive",
        "stdin or stderr isn't a terminal",
        "install a loader",
        "without editing",
        "bs completion bash --print",
    ] {
        assert!(page.contains(text), "{page}");
    }
}

#[test]
fn absorb_help_explains_selection_confirmation_and_fork_recovery() {
    let f = Fixture::new();

    let page = get_help(&f, &["absorb", "--help"]);

    for text in [
        "bs absorb [-a|--all | -u|--update] [-f|--force] [--dry-run]",
        "lose signatures",
        "git add -p",
        "already staged",
        "default: No",
        "bs restack",
    ] {
        assert!(page.contains(text), "{text}: {page}");
    }
}

#[test]
fn delete_help_explains_scope_safety_and_recovery() {
    let f = Fixture::new();

    let page = get_help(&f, &["-q", "delete", "--help", "--no-interactive"]);

    for text in [
        "bs delete [<branch>] [--upstack] [-f|--force] [--dry-run]",
        "saved cutoff",
        "local trunk",
        "bs continue",
        "bs abort",
        "bs delete -- help",
    ] {
        assert!(page.contains(text), "{text}: {page}");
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
fn separates_learning_from_setup_before_each_index_footer() {
    let f = Fixture::new();
    let learning = "Learn Git with Butter Stacks\n  bs guide           Practice stacking in a separate repository\n  bs guide --list    Browse available guides\n\n  See bs help create for optional Git explanations with --explain.";

    let quick = get_help(&f, &["help"]);
    let full = get_help(&f, &["help", "--all"]);

    for (page, footer) in [(quick, "Help"), (full, "Global options")] {
        assert!(page.contains(&format!("\n\n{learning}\n\n{footer}\n")));
        assert_eq!(page.matches("Learn Git with Butter Stacks").count(), 1);
        assert_eq!(page.matches("bs guide").count(), 2);
        assert_eq!(page.matches("--explain").count(), 1);
    }
}

#[test]
fn distinguishes_the_quick_reference_from_the_full_index() {
    let f = Fixture::new();

    let quick = get_help(&f, &[]);
    let full = get_help(&f, &["help", "--all"]);

    for alias in ALIASES {
        assert_eq!(get_help(&f, &[alias]), quick);
        for all in ["all", "--all", "-a"] {
            assert_eq!(get_help(&f, &[alias, all]), full);
        }
    }
    assert!(quick.starts_with("Usage: bs "));
    assert!(quick.contains("global options"));
    assert!(full.contains("Global options"));
    for page in [&quick, &full] {
        assert!(!page.contains("[<"));
        assert!(page.lines().all(|line| line.len() <= 80));
        assert!(!page.contains("\n\n\n"));
        for section in page.split("\n\n").skip(2) {
            if section.starts_with("  See bs help create ") {
                assert!(!section.contains('\n'));
                continue;
            }
            let (heading, rows) = section.split_once('\n').unwrap();
            assert!(!heading.starts_with(' '));
            assert!(
                rows.lines()
                    .all(|line| line.starts_with("  bs ") || line.starts_with("  -"))
            );
        }
    }
    assert!(
        !quick
            .split_whitespace()
            .any(|word| matches!(word, "main" | "api"))
    );
    assert!(quick.contains("bs help --all"));
    assert!(quick.contains("bs help <command>"));
    assert!(!full.contains("bs help <command>"));
    for (topic, option) in [
        ("guide", "--next"),
        ("track", "--refresh"),
        ("rename", "--force"),
        ("info", "--branch"),
        ("untrack", "--missing"),
        ("submit", "--stack"),
        ("create", "--dry-run"),
        ("modify", "--no-verify"),
        ("completion", "--print"),
        ("config", "--unset education.explain"),
        ("config", "--list"),
        ("config", "education.explain [off|standard|deep]"),
        ("upgrade", "--check"),
        ("uninstall", "--yes"),
        ("ls", "--long"),
        ("create", "-m"),
        ("create", "-a"),
        ("create", "--all"),
        ("create", "-u"),
        ("create", "--update"),
        ("create", "--explain"),
        ("create", "--explain=deep"),
        ("create", "--no-explain"),
    ] {
        assert!(get_help(&f, &["help", topic]).contains(option), "{option}");
    }
    for option in [
        "--dry-run",
        "--refresh",
        "--stack",
        "--no-verify",
        "--print",
    ] {
        assert!(
            !quick.contains(option) && !full.contains(option),
            "{option}"
        );
    }
    let commands = |page: &str| {
        page.lines()
            .filter_map(|line| line.strip_prefix("  bs "))
            .filter(|row| !row.starts_with("guide --list "))
            .map(|row| row.split_whitespace().next().unwrap().to_owned())
            .collect::<Vec<_>>()
    };
    let mut full_order = COMMANDS;
    full_order.rotate_left(1);
    assert_eq!(commands(&full), full_order);
    assert_eq!(
        commands(&quick),
        [
            "init", "create", "track", "ls", "switch", "up", "down", "modify", "restack", "sync",
            "submit", "guide", "help", "help"
        ]
    );
    for flag in [
        "--no-interactive",
        "--no-color",
        "--no-pager",
        "--quiet",
        "-V",
        "--version",
        "-h",
        "--help",
    ] {
        assert!(!quick.contains(flag) && full.contains(flag), "{flag}");
    }
    assert!(!full.contains("__complete"));
}

#[test]
fn shows_the_same_topic_in_both_orders_without_setup() {
    let f = Fixture::new();
    for command in COMMANDS {
        let topic = get_help(&f, &["help", command]);
        let has_intro = matches!(command, "create" | "modify" | "restack");
        let has_fixup = matches!(command, "modify" | "absorb" | "restack");
        assert_eq!(
            topic.matches("Practice:").count(),
            usize::from(has_intro || has_fixup),
            "{topic}"
        );
        let practice = topic.split_once("Practice:").map_or("", |(_, rows)| rows);
        assert_eq!(
            practice.contains("bs guide intro  Build a stack and revise an earlier layer."),
            has_intro,
            "{topic}"
        );
        assert_eq!(
            practice.contains(
                "bs guide fixup  Use Git fixups and autosquash to revise an earlier layer."
            ),
            has_fixup,
            "{topic}"
        );
        assert_eq!(
            practice.contains("requires bs-education"),
            has_fixup,
            "{topic}"
        );
        assert_eq!(
            practice.matches("bs help guide").count(),
            usize::from(has_fixup),
            "{topic}"
        );
        if command == "guide" {
            assert!(topic.contains("bs guide --list") && topic.contains("bs guide intro"));
            assert!(topic.contains("bs guide fixup") && topic.contains("bs-education beside bs"));
            assert!(topic.contains("autosquash") && topic.contains("source"));
            assert!(topic.lines().any(|line| line.trim() == "https://github.com/parkerholladay/butter-stacks/blob/main/education/README.md"));
        }
        assert_eq!(topic.contains("--no-web"), command == "submit", "{topic}");
        assert_eq!(
            topic.contains("--no-verify"),
            matches!(command, "create" | "modify" | "squash" | "submit"),
            "{topic}"
        );
        for flag in [
            "-q",
            "--quiet",
            "--no-interactive",
            "--no-color",
            "--no-pager",
        ] {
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
        if command == "create" {
            assert!(topic.starts_with("Usage: bs create [<branch>]"));
            assert!(topic.contains("Non-interactive use requires a name"));
            assert!(topic.contains("result and exit status"));
            assert!(topic.contains("undo or retry"));
        }
        if matches!(command, "guide" | "create" | "help") {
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
