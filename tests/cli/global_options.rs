#[cfg(unix)]
use super::harness::{self, Terminal, expected_problem, install_executable, strip_color};
use super::harness::{Fixture, get_navigation_snapshot};
use std::fs;

fn setup() -> Fixture {
    let f = Fixture::new();
    let repo = f.root.join("repo");
    f.create_checkout(&repo);
    f.run_git(&repo, &["config", "user.name", "Butter Stacks"]);
    f.run_git(&repo, &["config", "user.email", "test@example.invalid"]);
    f
}

fn silent(f: &Fixture, args: &[&str]) {
    let out = f.run_butter(&f.root.join("repo"), args);
    assert!(
        out.status.success() && out.stdout.is_empty() && out.stderr.is_empty(),
        "{args:?}: {out:?}"
    );
}

#[test]
fn upgrade_rejects_invalid_arguments_before_git_or_downloads() {
    let f = Fixture::new();
    for args in [
        &["--version"][..],
        &["--check", "--check"],
        &["--version", "1.2.3", "--version", "1.2.3"],
        &["--dry-run"],
        &["--check", "extra"],
    ] {
        let args = [&["-q", "upgrade", "--no-interactive"][..], args].concat();

        let out = f.run_butter_without_git(&f.root, &args);

        assert_eq!(out.status.code(), Some(1), "{args:?}");
        assert!(out.stdout.is_empty());
        assert_eq!(
            out.stderr, b"bs: Usage: bs upgrade [--check] [--version <version>]\n",
            "{args:?}"
        );
    }
}

#[test]
fn uninstall_rejects_invalid_arguments_before_installation_checks() {
    let f = Fixture::new();
    for args in [
        &["--yes", "-q", "--yes"][..],
        &["--dry-run"],
        &["-y"],
        &["extra"],
    ] {
        let args = [&["--no-interactive", "uninstall"][..], args].concat();

        let out = f.run_butter_without_git(&f.root, &args);

        assert_eq!(out.status.code(), Some(1), "{args:?}");
        assert!(out.stdout.is_empty());
        assert_eq!(out.stderr, b"bs: Usage: bs uninstall [--yes]\n", "{args:?}");
    }
}

#[test]
fn normalizes_before_help_and_version_but_not_after_a_separator() {
    let f = setup();
    let repo = f.root.join("repo");

    for args in [
        &["create", "help", "--no-interactive"][..],
        &["--quiet", "help", "--no-color", "create"],
        &["-q", "create", "--help"],
    ] {
        let out = f.run_butter_without_git(&repo, args);
        assert!(
            out.status.success() && out.stdout.starts_with(b"Usage: bs create"),
            "{out:?}"
        );
    }
    let version = f.run_butter_without_git(&repo, &["--no-color", "-V", "-q"]);
    assert!(version.status.success() && version.stdout.starts_with(b"bs "));
    silent(&f, &["init", "-q", "trunk"]);
    silent(&f, &["create", "--no-interactive", "--quiet", "--", "help"]);
    assert_eq!(
        f.run_git(&repo, &["branch", "--show-current"]).stdout,
        b"help\n"
    );
    let listing = f.run_butter(&repo, &["-q", "ls", "-l", "--no-color"]);
    assert!(listing.status.success() && String::from_utf8_lossy(&listing.stdout).contains("help"));
}

#[test]
fn preserves_query_results_and_protects_branch_values() {
    use super::harness::{add_layer, bs, reject, setup};
    let f = setup();
    add_layer(&f, "help", "trunk");

    assert_eq!(bs(&f, &["trunk", "--quiet"]), "trunk\n");
    for (command, branch, expected) in [
        ("parent", "help", "trunk\n"),
        ("children", "trunk", "help\n"),
        ("info", "help", "Branch: help\n"),
    ] {
        for flag in ["-b", "--branch"] {
            let result = bs(
                &f,
                &[
                    "-q",
                    command,
                    "--no-interactive",
                    flag,
                    branch,
                    "--no-color",
                ],
            );

            assert!(result.starts_with(expected));
            assert!(reject(&f, &[command, flag, "--quiet", branch]).contains("Usage:"));
        }
    }
}

#[cfg(unix)]
#[test]
fn keeps_name_queries_plain_and_styles_only_terminal_diagnostics() {
    let f = harness::setup();
    harness::add_layer(&f, "api", "trunk");

    for (args, expected) in [
        (&["trunk"][..], "trunk\n"),
        (&["parent"], "trunk\n"),
        (&["children", "-b", "trunk"], "api\n"),
    ] {
        assert_eq!(f.terminal(Terminal::Stdout(120), args, true), expected);
        assert_eq!(
            f.terminal_output(Terminal::Stderr, args).stdout,
            expected.as_bytes()
        );
    }
    let args = ["parent", "-b", "unknown"];
    let (styled, plain) = f.assert_color_parity(Terminal::Stderr, &args, false);
    assert!(styled.contains("\x1b[36mbs ls\x1b[0m"));
    assert_eq!(
        f.terminal_output(Terminal::Stdout(120), &args).stderr,
        plain.as_bytes()
    );
}

#[test]
fn rejects_duplicates_clusters_and_incomplete_values_without_writes() {
    let f = setup();
    let repo = f.root.join("repo");
    assert!(f.run_butter(&repo, &["init", "trunk"]).status.success());
    f.run_git(&repo, &["branch", "api"]);
    assert!(
        f.run_butter(&repo, &["track", "api", "--parent", "trunk"])
            .status
            .success()
    );
    let before = get_navigation_snapshot(&f, &repo);

    for args in [
        &["--quiet", "create", "work", "-q"][..],
        &["create", "work", "--no-color", "--no-color"],
        &["-qq", "create", "work"],
        &["create", "work", "-aq"],
        &["create", "work", "-qm", "text"],
        &["create", "work", "-m", "-q", "text"],
        &["create", "work", "-am", "--quiet", "text"],
        &["create", "-q", "work", "-m"],
        &["create", "--", "work", "--quiet"],
        &["track", "api", "--parent", "--no-interactive", "trunk"],
        &["--dry-run", "create", "work"],
        &["up", "--stack", "-q", "api"],
        &["sync", "--stack", "--quiet", "api"],
        &["restack", "--stack", "--no-color", "api"],
    ] {
        let out = f.run_butter(&repo, args);

        assert!(
            !out.status.success() && !out.stderr.is_empty(),
            "{args:?}: {out:?}"
        );
        if args.contains(&"--stack") {
            assert!(
                String::from_utf8_lossy(&out.stderr).contains("Usage:"),
                "{out:?}"
            );
        }
        assert_eq!(get_navigation_snapshot(&f, &repo), before);
    }
}

#[test]
fn quiet_delete_keeps_the_preview_and_silences_success() {
    let f = setup();
    let repo = f.root.join("repo");
    silent(&f, &["init", "trunk", "-q"]);
    silent(&f, &["-q", "create", "--", "help"]);

    let preview = f.run_butter(&repo, &["delete", "--quiet", "--dry-run", "--", "help"]);

    assert!(
        preview.status.success() && !preview.stdout.is_empty(),
        "{preview:?}"
    );
    silent(&f, &["--no-interactive", "delete", "-q", "--no-color"]);
    super::assert_no_tracked_stacks(&f.run_butter(&repo, &["ls"]));
}

#[test]
fn keeps_previews_and_completion_data_but_silences_installs_and_no_ops() {
    let f = setup();
    let repo = f.root.join("repo");
    silent(&f, &["--quiet", "completion", "bash"]);
    silent(&f, &["completion", "bash", "-q"]);
    assert!(f.home.join(".bashrc").exists());
    silent(&f, &["init", "trunk", "-q"]);
    silent(&f, &["track", "-q"]);
    silent(&f, &["down", "-q"]);
    silent(&f, &["-q", "untrack", "--missing"]);
    let before = get_navigation_snapshot(&f, &repo);

    for args in [
        &["completion", "-q", "bash", "--print"][..],
        &["-q", "track", "--dry-run"],
        &["untrack", "--missing", "--quiet", "--dry-run"],
        &["create", "api", "-q", "--dry-run"],
    ] {
        let out = f.run_butter(&repo, args);
        assert!(out.status.success() && !out.stdout.is_empty(), "{out:?}");
    }
    let failure = f.run_butter(&repo, &["-q", "track", "missing", "--dry-run"]);
    assert!(!failure.status.success() && !failure.stderr.is_empty());
    assert_eq!(get_navigation_snapshot(&f, &repo), before);
}

#[cfg(unix)]
#[test]
fn quiet_commit_preserves_hook_output_and_message() {
    let f = setup();
    let repo = f.root.join("repo");
    silent(&f, &["init", "trunk", "-q"]);
    fs::write(repo.join("staged"), "first").unwrap();
    f.run_git(&repo, &["add", "staged"]);
    silent(
        &f,
        &["-q", "create", "parent", "--no-interactive", "-m", "first"],
    );
    assert_eq!(
        f.run_git(&repo, &["show", "parent:staged"]).stdout,
        b"first"
    );
    let hook = repo.join(".git/hooks/pre-commit");
    install_executable(&hook, "#!/bin/sh\necho checked >&2\n", 0o755);
    fs::write(repo.join("file"), "work").unwrap();

    let out = f.run_butter(
        &repo,
        &["-q", "create", "api", "--no-interactive", "-am", "help"],
    );

    assert!(out.status.success() && out.stdout.is_empty(), "{out:?}");
    assert_eq!(out.stderr, b"checked\n");
    assert_eq!(
        f.run_git(&repo, &["log", "-1", "--format=%s", "api"])
            .stdout,
        b"help\n"
    );
    silent(&f, &["-q", "down"]);
    silent(&f, &["-q", "down"]);
    silent(&f, &["restack", "--stack", "parent", "-q"]);
    silent(&f, &["-q", "untrack", "api"]);
    silent(&f, &["-q", "untrack", "parent"]);
    super::assert_no_tracked_stacks(&f.run_butter(&repo, &["-q", "ls"]));
}

#[cfg(unix)]
mod tty {
    use super::*;
    use crate::logo::{LOGO, colored_logo};

    #[test]
    fn fold_and_squash_previews_style_only_the_receiving_terminal() {
        let f = harness::setup();
        harness::add_layer(&f, "web", "trunk");
        let args = ["squash", "--dry-run"];

        let (error, plain) = f.assert_color_parity(Terminal::Stderr, &args, false);
        let redirected = f.terminal_output(Terminal::Stdout(120), &args);

        assert!(error.starts_with(&expected_problem(33, "need at least two commits on web")));
        assert!(error.contains("\x1b[36mbs ls --long\x1b[0m"));
        assert_eq!(redirected.status.code(), Some(1));
        assert_eq!(redirected.stderr, plain.as_bytes());

        let assert_preview = |args: &[&str], action: &str| {
            let (preview, plain) = f.assert_color_parity(Terminal::Stdout(120), args, true);
            let redirected = f.terminal_output(Terminal::Stderr, args);

            assert!(preview.contains(action), "{preview:?}");
            assert!(redirected.status.success());
            assert_eq!(redirected.stdout, plain.as_bytes());
        };

        harness::git(&f, &["commit", "--allow-empty", "-m", "second"]);
        assert_preview(&args, "\x1b[1mWould squash\x1b[0m web");
        harness::add_layer(&f, "ui", "web");
        assert_preview(&["fold", "--dry-run"], "\x1b[1mWould delete\x1b[0m ui");
    }

    #[test]
    fn color_separates_untracked_branch_problems_from_explanations() {
        let f = harness::setup();
        harness::git(&f, &["switch", "-c", "other"]);

        for (args, problem, advice) in [
            (
                &["create", "c", "--dry-run", "--no-interactive"][..],
                "current branch is not tracked",
                "create from the trunk or a tracked branch",
            ),
            (
                &["down"],
                "current branch `refs/heads/other` is not tracked",
                "switch to a tracked branch",
            ),
        ] {
            let error = f.terminal_error(args);

            assert_eq!(
                error,
                format!("{}; {advice}\n", expected_problem(33, problem))
            );
            assert_eq!(
                strip_color(&error),
                harness::reject_without_changes(&f, args)
            );
        }
    }

    #[test]
    fn color_distinguishes_proposed_and_stored_tracking_cycles() {
        let f = harness::setup();
        harness::bs(&f, &["create", "a"]);
        harness::bs(&f, &["create", "b"]);
        let path = f.root.join("repo/.git/butter-stacks");
        let original = fs::read_to_string(&path).unwrap();
        let args = ["track", "a", "--parent", "b", "--dry-run"];

        let proposed = f.terminal_error(&args);
        assert_eq!(fs::read_to_string(&path).unwrap(), original);
        fs::write(
            &path,
            original.replace(
                "refs/heads/a\trefs/heads/trunk",
                "refs/heads/a\trefs/heads/b",
            ),
        )
        .unwrap();
        let stored = f.terminal_error(&args);

        let problem = "malformed tracked stacks metadata: cycle in graph";
        assert_eq!(proposed, format!("{}\n", expected_problem(33, problem)));
        assert_eq!(stored, format!("{}\n", expected_problem(31, problem)));
    }

    #[test]
    fn color_confirms_only_missing_explicit_track_inputs_and_preserves_git_details() {
        let f = harness::setup();
        harness::git(&f, &["branch", "topic"]);
        fs::write(f.root.join("repo/.git/refs/heads/broken"), "not an oid\n").unwrap();

        for (name, color) in [("missing", 33), ("broken", 31)] {
            for args in [
                ["track", name, "--parent", "trunk", "--dry-run"],
                ["track", "topic", "--parent", name, "--dry-run"],
            ] {
                let (error, plain) = f.assert_color_parity(Terminal::Stderr, &args, false);

                let (reason, detail) = plain
                    .strip_prefix("bs: ")
                    .unwrap()
                    .split_once(": ")
                    .unwrap();
                assert!(reason.contains(name) && !detail.is_empty());
                assert_eq!(
                    error,
                    format!("{}: {detail}", expected_problem(color, reason))
                );
            }
        }
    }

    #[test]
    fn color_does_not_probe_successful_or_implicit_track_inputs_or_completion() {
        let mut f = harness::setup();
        harness::git(&f, &["switch", "-c", "topic"]);
        f.wrap_git("echo \"$*\" >> ../calls");
        let calls = f.root.join("calls");
        let capture = |args: &[&str], success| {
            fs::write(&calls, "").unwrap();
            f.terminal(Terminal::Stderr, args, success);
            fs::read_to_string(&calls).unwrap()
        };

        let success = capture(&["track", "topic", "--parent", "trunk", "--dry-run"], true);
        let completion = capture(
            &[
                "__complete",
                "track",
                "topic",
                "--parent",
                "missing",
                "--parent",
                "",
            ],
            true,
        );
        let missing = capture(&["track", "missing"], false);
        harness::git(&f, &["symbolic-ref", "HEAD", "refs/heads/missing"]);
        let implicit = capture(&["track"], false);

        // The proposed graph's inventory already checks the new tip once.
        assert_eq!(
            success
                .matches("show-ref --verify --quiet refs/heads/topic\n")
                .count(),
            1,
            "{success}"
        );
        let failed = "show-ref --verify --hash refs/heads/missing\n";
        assert!(completion.ends_with(failed), "{completion}");
        assert!(implicit.ends_with(failed), "{implicit}");
        assert!(
            missing.contains("show-ref --verify --quiet refs/heads/missing"),
            "{missing}"
        );
    }

    #[test]
    fn colors_only_the_receiving_terminal_and_honors_parsed_global_options() {
        let f = setup();
        let failure = |args: &[&str], term, env| run(&f, args, "", term, env, false);
        let colored = format!("{}\n", expected_problem(33, "duplicate --quiet"));
        let plain = "bs: duplicate --quiet\n";

        for args in [
            &["-q", "-q", "create", "-m", "--no-color"][..],
            &["track", "-q", "-q", "--parent", "--no-color"],
            &["sync", "-q", "-q", "--stack", "--no-color"],
            &["-q", "-q", "--", "--no-color"],
        ] {
            assert_eq!(failure(args, "xterm", Some("")), colored);
        }
        for args in [
            &["--no-color", "ls", "-q", "-q"][..],
            &["-q", "-q", "ls", "--no-color", "--no-interactive"],
        ] {
            assert_eq!(failure(args, "xterm", None), plain);
        }
        for (term, env) in [("", None), ("dumb", None), ("xterm", Some("1"))] {
            assert_eq!(failure(&["-q", "-q"], term, env), plain);
        }
        assert_eq!(
            failure(&["--no-color", "--no-color"], "xterm", None),
            "bs: duplicate --no-color\n"
        );
        let unset = f
            .terminal_command(Some(Terminal::Stderr))
            .args(["-q", "-q"])
            .output()
            .unwrap();
        assert_eq!(unset.status.code(), Some(1));
        assert_eq!(unset.stderr, plain.as_bytes());
    }

    #[test]
    fn upgrade_consumes_global_looking_version_values_and_styles_only_the_problem() {
        let mut f = setup();
        f.record_curl_calls();
        let args = ["-q", "upgrade", "--version", "--no-color"];

        let colored = f.terminal_error(&args);
        let plain = f.terminal_error(&["--no-color", "upgrade", "--version", "latest"]);

        assert_eq!(
            colored,
            format!(
                "{}; use X.Y.Z or vX.Y.Z\n",
                expected_problem(33, "invalid --version")
            )
        );
        assert_eq!(plain, strip_color(&colored));
        assert!(!f.root.join("curl-called").exists());
    }

    #[test]
    fn bolds_only_overview_headings_on_supported_stdout() {
        let f = setup();
        for args in [&["help"][..], &["help", "--all"]] {
            let output = f.terminal_output(Terminal::Stderr, args);
            let plain = String::from_utf8(output.stdout).unwrap();
            let mut expected = plain.clone();
            let mut headings = vec!["Start a stack", "Explore", "Update a stack", "Publish"];
            if args.contains(&"--all") {
                headings.extend([
                    "Maintenance, shell and help",
                    "Learn Git with Butter Stacks",
                    "Global options",
                ]);
            } else {
                headings.extend(["Learn Git with Butter Stacks", "Help"]);
            }
            for heading in headings {
                assert!(plain.contains(&format!("\n{heading}\n")));
                expected = expected.replace(
                    &format!("\n{heading}\n"),
                    &format!("\n\x1b[1m{heading}\x1b[0m\n"),
                );
            }

            assert!(!plain.contains('\x1b'));
            assert_eq!(
                f.terminal(Terminal::Stdout(80), args, true),
                format!("{}{expected}", colored_logo())
            );
            let plain = format!("{LOGO}{plain}");
            assert_eq!(run(&f, args, "", "dumb", None, true), plain);
            assert_eq!(run(&f, args, "", "xterm", Some("1"), true), plain);
            let disabled = [args, &["--no-color"]].concat();
            assert_eq!(run(&f, &disabled, "", "xterm", None, true), plain);
        }
    }

    #[test]
    fn color_keeps_topics_version_scripts_and_candidates_plain() {
        let f = setup();
        for args in [
            &["help", "ls"][..],
            &["help", "uninstall"],
            &["--version"],
            &["__complete", "ls", "--"],
            &["completion", "bash", "--print"],
            &["completion", "zsh", "--print"],
            &["completion", "fish", "--print"],
            &["completion", "powershell", "--print"],
        ] {
            let text = run(&f, args, "", "xterm", None, true);

            assert!(!text.is_empty() && !text.contains('\x1b'), "{args:?}");
            assert_eq!(
                text.as_bytes(),
                f.run_butter(&f.root.join("repo"), args).stdout
            );
        }
    }

    #[test]
    fn color_distinguishes_usage_suggestions_and_unreadable_metadata() {
        let f = setup();
        for (args, reason, guidance) in [
            (
                &["ls", "--bad", "-q", "--no-interactive"][..],
                "invalid ls arguments",
                "; run `\x1b[36mbs ls --help\x1b[0m` for usage",
            ),
            (
                &["continue", "extra"],
                "Usage:",
                " \x1b[1mbs continue\x1b[0m",
            ),
            (
                &["uninstall", "--dry-run"],
                "Usage:",
                " \x1b[1mbs uninstall [--yes]\x1b[0m",
            ),
            (
                &["help", "`bs abort`"],
                "unknown command ``bs abort``",
                "; run `\x1b[36mbs help --all\x1b[0m` for commands",
            ),
        ] {
            let problem = expected_problem(33, reason);
            assert_eq!(f.terminal_error(args), format!("{problem}{guidance}\n"));
        }
        assert_eq!(
            f.terminal_error(&["--no-color", "ls", "--bad"]),
            "bs: invalid ls arguments; run `bs ls --help` for usage\n"
        );
        let prefix = |code| format!("{}: ", expected_problem(code, "cannot read stack metadata"));
        assert!(f.terminal_error(&["untrack"]).starts_with(&prefix(33)));
        fs::create_dir(f.root.join("repo/.git/butter-stacks")).unwrap();
        let (fault, _) = f.assert_color_parity(Terminal::Stderr, &["untrack"], false);
        assert!(fault.starts_with(&prefix(31)));
        assert!(fault.ends_with("; check `\x1b[36mbs init\x1b[0m`\n"));
    }

    #[test]
    fn color_separates_graph_and_warning_streams_and_leaves_details_plain() {
        let f = harness::setup();
        harness::add_layer(&f, "api", "trunk");
        harness::add_layer(&f, "web", "api");
        harness::git(
            &f,
            &["commit", "--allow-empty", "-m", "`bs abort` and git status"],
        );
        let repo = f.root.join("repo");
        harness::git(&f, &["branch", "-D", "api"]);
        let args = ["ls", "--long", "--quiet"];
        let plain = f.run_butter(&repo, &args);

        let graph = f.terminal_output(Terminal::Stdout(120), &args);
        let warning = f.terminal_output(Terminal::Stderr, &args);

        for out in [&plain, &graph, &warning] {
            assert_eq!(out.status.code(), Some(1));
        }
        assert_eq!(graph.stderr, plain.stderr);
        assert_eq!(warning.stdout, plain.stdout);
        let graph = String::from_utf8(graph.stdout).unwrap();
        let warning = String::from_utf8(warning.stderr).unwrap();
        assert_eq!(strip_color(&graph).as_bytes(), plain.stdout);
        assert_eq!(strip_color(&warning).as_bytes(), plain.stderr);
        assert!(graph.contains("\x1b[1;32m◉\x1b[0m \x1b[1;32mweb\x1b[0m\n"));
        assert!(graph.contains("\x1b[33m×\x1b[0m \x1b[33m(missing)\x1b[0m\n"));
        assert!(warning.contains("\x1b[33mMissing local branches:\x1b[0m\n  - api\n\x1b[33mLive descendants block cleanup:\x1b[0m\n  - web\n"));
        assert!(warning.ends_with("\x1b[36mbs untrack --dry-run -- 'web'\x1b[0m\n"));
        harness::git(&f, &["branch", "api", "web~1"]);
        let (styled, plain) = f.assert_color_parity(Terminal::Stdout(120), &args, true);
        assert!(styled.contains("\x1b[1;32mweb\x1b[0m \x1b[33m(needs restack)\x1b[0m\n"));
        assert_eq!(plain, harness::bs(&f, &args));
        harness::git(&f, &["switch", "trunk"]);
        let long = f.terminal(Terminal::Stdout(120), &args, true);
        assert!(long.contains(" `bs abort` and git status\n"));
        assert!(long.ends_with("\x1b[1m◉\x1b[0m \x1b[1mtrunk\x1b[0m\n"));
        assert_eq!(strip_color(&long), harness::bs(&f, &args));
    }

    #[test]
    fn color_marks_implicit_init_and_quotes_the_entire_repair_command() {
        let f = setup();
        let repo = f.root.join("repo");
        let preview = run(
            &f,
            &["create", "--dry-run", "api", "-q"],
            "Select local trunk",
            "xterm",
            None,
            true,
        );

        assert!(preview.contains("\x1b[1mWould initialize\x1b[0m tracked stacks"));
        assert!(!repo.join(".git/butter-stacks").exists());
        silent(&f, &["-q", "init", "trunk"]);
        harness::add_layer(&f, "it's", "trunk");
        let metadata = repo.join(".git/butter-stacks");
        let saved = fs::read_to_string(&metadata).unwrap();
        let trunk = harness::git(&f, &["rev-parse", "trunk"]);
        fs::write(metadata, saved.replace(&trunk, &"0".repeat(trunk.len()))).unwrap();
        let problem = expected_problem(
            33,
            "stale tracked stacks metadata (missing or unreachable cutoff):",
        );
        assert_eq!(
            f.terminal_error(&["ls"]),
            format!("{problem}\n  - it's\nRun \x1b[36mbs track --refresh 'it'\\''s'\x1b[0m\n")
        );
    }

    fn run(
        f: &Fixture,
        args: &[&str],
        prompt: &str,
        term: &str,
        no_color: Option<&str>,
        success: bool,
    ) -> String {
        let mut cmd = f.terminal_env("python3");
        cmd.env("GIT_EDITOR", "touch editor; false")
            .env("GIT_PAGER", "cat")
            .env("TERM", term);
        if let Some(value) = no_color {
            cmd.env("NO_COLOR", value);
        }
        let out = cmd
            .args([
                "-c",
                r#"
import errno, fcntl, os, pty, select, struct, sys, termios, time
prompt = sys.argv[1].encode()
pid, fd = pty.fork()
if not pid:
    fcntl.ioctl(0, termios.TIOCSWINSZ, struct.pack('HHHH', 24, 120, 0, 0))
    os.execv(sys.argv[2], sys.argv[2:])
end = time.monotonic() + 10
seen = b''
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
    if prompt and prompt in seen:
        os.write(fd, b'\r')
        prompt = b''
sys.stdout.buffer.write(seen)
sys.exit(os.waitstatus_to_exitcode(os.waitpid(pid, 0)[1]))
"#,
                prompt,
                env!("CARGO_BIN_EXE_bs"),
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(out.stderr.is_empty(), "{out:?}");
        assert_eq!(
            out.status.code(),
            Some(i32::from(!success)),
            "{args:?}: {out:?}"
        );
        let text = String::from_utf8(out.stdout).unwrap().replace('\r', "");
        assert!(text.contains(prompt), "{text}");
        text
    }

    fn has_color(text: &str) -> bool {
        text.split("\x1b[").skip(1).any(|part| {
            let code = part.trim_start_matches(|c: char| c.is_ascii_digit() || c == ';');
            code.starts_with('m') && !part.starts_with("0m")
        })
    }

    #[test]
    fn disables_setup_parent_staging_editor_and_fork_prompts_on_terminals() {
        let f = setup();
        let repo = f.root.join("repo");
        let unattended = |args: &[&str], success| {
            let args = [&["--no-interactive", "-q"][..], args].concat();
            run(&f, &args, "", "xterm", None, success)
        };
        f.run_git(&repo, &["branch", "api"]);
        assert!(unattended(&["init"], false).contains("<local-trunk>"));
        assert!(unattended(&["track", "api"], false).contains("bs init"));
        assert!(unattended(&["create", "web"], false).contains("bs init"));
        assert!(!repo.join(".git/butter-stacks").exists());
        unattended(&["init", "trunk"], true);
        let before = get_navigation_snapshot(&f, &repo);

        assert!(unattended(&["track", "api"], false).contains("--parent"));
        assert_eq!(get_navigation_snapshot(&f, &repo), before);
        unattended(&["track", "api", "--parent", "trunk"], true);
        assert!(unattended(&["up"], true).is_empty());
        fs::write(repo.join("file"), "work").unwrap();
        unattended(&["create", "child"], true);
        f.run_git(&repo, &["add", "file"]);
        let before = get_navigation_snapshot(&f, &repo);
        assert!(unattended(&["create", "leaf", "--dry-run"], true).contains("Would commit"));
        assert!(unattended(&["create", "leaf"], false).contains("-m"));
        assert_eq!(get_navigation_snapshot(&f, &repo), before);
        assert!(!repo.join("editor").exists());
        unattended(&["create", "leaf", "-m", "work"], true);
        f.run_git(&repo, &["switch", "api"]);
        unattended(&["create", "fork"], true);
        unattended(&["down"], true);
        assert!(unattended(&["top"], false).contains("git switch"));
        unattended(&["down"], true);
        unattended(&["create", "other"], true);
        unattended(&["down"], true);
        assert!(unattended(&["up"], false).contains("--stack"));
        unattended(&["up", "--stack", "api"], true);
        assert_eq!(
            f.run_git(&repo, &["branch", "--show-current"]).stdout,
            b"api\n"
        );
    }

    #[test]
    fn keeps_quiet_prompts_and_removes_only_color_from_selectors_and_listings() {
        let f = setup();
        let repo = f.root.join("repo");
        let select = |args: &[&str], prompt| run(&f, args, prompt, "xterm", None, true);
        assert!(has_color(&select(
            &["-q", "--no-pager", "init"],
            "Select local trunk"
        )));
        let prompt = "Select local trunk";
        let init = run(&f, &["init"], prompt, "xterm", Some(""), true);
        let picker = init.strip_prefix(&colored_logo()).unwrap();
        assert!(picker.contains(prompt) && !has_color(picker));
        let plain = select(&["--no-color", "init"], prompt);
        assert!(plain.starts_with(LOGO) && !has_color(&plain));
        f.run_git(&repo, &["branch", "api"]);
        assert!(!has_color(&select(
            &["track", "api", "--no-color"],
            "Select parent"
        )));
        fs::write(repo.join("file"), "work").unwrap();
        let colored = select(&["create", "web", "--dry-run"], "Choose changes");
        let plain = select(&["create", "web", "--no-color"], "Choose changes");
        assert!(
            !has_color(&plain) && plain.contains("❯ Keep current staging"),
            "{plain}"
        );
        assert!(has_color(&colored) && colored.contains('❯'), "{colored}");
        silent(&f, &["down", "-q"]);
        assert!(!has_color(&select(&["--no-color", "up"], "Choose a stack")));

        let list = |args: &[&str], term, env| run(&f, args, "", term, env, true);
        let plain = list(&["ls", "--no-color"], "xterm", None);

        assert!(has_color(&list(&["ls"], "xterm", None)));
        assert!(has_color(&list(&["ls"], "xterm", Some(""))));
        assert!(!has_color(&plain) && plain.contains("api"));
        assert_eq!(plain, list(&["ls"], "dumb", None));
        assert_eq!(plain, list(&["ls"], "xterm", Some("1")));
        assert_eq!(plain.as_bytes(), f.run_butter(&repo, &["ls"]).stdout);
    }

    #[test]
    fn reports_confirmed_implicit_setup_on_later_failure() {
        let f = setup();
        let repo = f.root.join("repo");
        f.run_git(&repo, &["switch", "-c", "work"]);

        let text = run(
            &f,
            &["-q", "create", "child"],
            "Select local trunk",
            "xterm",
            None,
            false,
        );

        assert!(
            text.contains("Initialized") && text.contains("not tracked"),
            "{text}"
        );
        assert!(repo.join(".git/butter-stacks").exists());
    }
}
