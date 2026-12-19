use super::{
    Fixture, fs, get_navigation_snapshot,
    harness::{add_layer, bs, git, reject_without_changes, setup},
};

fn current(f: &Fixture) -> String {
    git(f, &["branch", "--show-current"])
}

#[test]
fn accepts_exact_local_names_and_trunk_without_a_prompt_or_metadata_changes() {
    let f = setup();
    add_layer(&f, "help", "trunk");
    add_layer(&f, "feature/one", "help");
    git(&f, &["switch", "-c", "outside"]);
    git(&f, &["tag", "feature/one", "trunk"]);
    let repo = f.root.join("repo");
    let before = get_navigation_snapshot(&f, &repo);

    assert_eq!(
        bs(&f, &["switch", "--no-interactive", "-q", "feature/one"]),
        ""
    );
    assert_eq!(current(&f), "feature/one");
    bs(&f, &["switch", "--", "help"]);
    assert_eq!(current(&f), "help");
    bs(&f, &["switch", "trunk"]);
    let after = get_navigation_snapshot(&f, &repo);
    bs(&f, &["switch", "trunk"]);

    assert_eq!(current(&f), "trunk");
    assert_eq!(get_navigation_snapshot(&f, &repo), after);
    assert_eq!(before.metadata, after.metadata);
    assert_eq!(before.refs, after.refs);
}

#[test]
fn jumps_to_configured_trunk_without_a_picker_and_stays_there() {
    let f = Fixture::new();
    let repo = f.root.join("repo");
    f.create_checkout(&repo);
    git(&f, &["branch", "stable"]);
    bs(&f, &["init", "stable"]);

    for flag in ["--trunk", "-t"] {
        git(&f, &["switch", "trunk"]);
        let before = get_navigation_snapshot(&f, &repo);

        bs(&f, &["switch", flag, "--no-interactive"]);
        let after = get_navigation_snapshot(&f, &repo);
        bs(&f, &["switch", flag]);

        assert_eq!(current(&f), "stable");
        assert_eq!(before.metadata, after.metadata);
        assert_eq!(before.refs, after.refs);
        assert_eq!(get_navigation_snapshot(&f, &repo), after);
    }
}

#[test]
fn rejects_invalid_syntax_before_git() {
    let f = setup();
    for args in [
        &["--"][..],
        &["--dry-run"],
        &["-s"],
        &["--stack", "trunk"],
        &["--stack", "--stack"],
        &["--stack", "-t"],
        &["--trunk", "--stack"],
        &["--trunk", "trunk"],
        &["trunk", "-t"],
        &["-t", "--trunk"],
        &["a", "b"],
        &["--", "a", "b"],
    ] {
        let out = f.run_butter_without_git(&f.root.join("repo"), &[&["switch"], args].concat());

        assert!(!out.status.success());
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("bs switch"),
            "{out:?}"
        );
    }
}

#[test]
fn refuses_noninteractive_picker_untracked_filter_unknown_missing_and_detached() {
    let f = setup();
    add_layer(&f, "gone", "trunk");
    git(&f, &["switch", "-c", "outside"]);
    git(&f, &["branch", "-D", "gone"]);
    git(&f, &["update-ref", "refs/remotes/origin/gone", "HEAD"]);

    for args in [&["switch"][..], &["switch", "--no-interactive"]] {
        assert!(reject_without_changes(&f, args).contains("bs switch <branch>"));
    }
    assert!(reject_without_changes(&f, &["switch", "--stack"]).contains("tracked"));
    for name in ["outside", "refs/heads/trunk", "unknown", "gone", "HEAD"] {
        assert!(reject_without_changes(&f, &["switch", name]).contains("bs ls"));
    }
    git(&f, &["switch", "--detach"]);
    let out = f.run_butter(&f.root.join("repo"), &["switch", "trunk"]);

    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("detached HEAD"));
    assert_eq!(current(&f), "");
}

#[test]
fn preserves_conflicting_edits_and_points_to_occupied_worktrees() {
    let f = setup();
    add_layer(&f, "topic", "trunk");
    let file = f.root.join("repo/file");
    fs::write(&file, "saved").unwrap();
    git(&f, &["add", "file"]);
    git(&f, &["commit", "-m", "saved"]);
    fs::write(&file, "dirty").unwrap();

    assert!(reject_without_changes(&f, &["switch", "trunk"]).contains("Git switch"));
    assert!(reject_without_changes(&f, &["switch", "--trunk"]).contains("Git switch"));
    assert_eq!(fs::read_to_string(file).unwrap(), "dirty");
    git(&f, &["worktree", "add", "../other", "trunk"]);

    assert!(reject_without_changes(&f, &["switch", "trunk"]).contains("cd -- "));
}

#[cfg(unix)]
mod picker {
    use super::*;
    use crate::Terminal;

    fn choose(f: &Fixture, args: &[&str], keys: &str, change: &str, success: bool) -> String {
        choose_at_size(f, args, keys, change, success, (120, 24))
    }

    fn choose_at_size(
        f: &Fixture,
        args: &[&str],
        keys: &str,
        change: &str,
        success: bool,
        size: (u16, u16),
    ) -> String {
        run_picker(
            f,
            &[&["switch"][..], args].concat(),
            keys,
            change,
            success,
            size,
        )
    }

    fn run_picker(
        f: &Fixture,
        args: &[&str],
        keys: &str,
        change: &str,
        success: bool,
        (width, height): (u16, u16),
    ) -> String {
        let out = f
            .terminal_env("python3")
            .env("TERM", "xterm")
            .env("COLUMNS", width.to_string())
            .env("LINES", height.to_string())
            .args([
                "-c",
                r#"
import errno, fcntl, os, pty, select, struct, subprocess, sys, termios, time
keys, change = sys.argv[1:3]
pid, fd = pty.fork()
if not pid:
    rows, cols = int(os.environ['LINES']), int(os.environ['COLUMNS'])
    fcntl.ioctl(0, termios.TIOCSWINSZ, struct.pack('HHHH', rows, cols, 0, 0))
    os.dup2(os.open(os.devnull, os.O_WRONLY), 1)
    os.execv(sys.argv[3], sys.argv[3:])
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
    if keys and b'Choose a branch' in seen:
        if change == 'metadata':
            with open('.git/butter-stacks', 'ab') as metadata:
                metadata.write(b'\n')
        elif change:
            subprocess.run(['git', *change.split()], check=True, stdout=subprocess.DEVNULL)
        os.write(fd, keys.encode())
        keys = ''
sys.stdout.buffer.write(seen)
sys.exit(os.waitstatus_to_exitcode(os.waitpid(pid, 0)[1]))
"#,
                keys,
                change,
                env!("CARGO_BIN_EXE_bs"),
            ])
            .args(args)
            .output()
            .unwrap();
        let text = String::from_utf8(out.stdout).unwrap();
        assert!(
            out.stderr.is_empty(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(out.status.code(), Some(i32::from(!success)), "{text}");
        assert!(text.contains("Choose a branch"), "{text}");
        text
    }

    #[test]
    fn move_filters_destinations_cancels_and_rechecks_before_saving() {
        let f = setup();
        add_layer(&f, "api", "trunk");
        add_layer(&f, "web", "api");
        add_layer(&f, "widget", "web");
        add_layer(&f, "other", "trunk");
        git(&f, &["branch", "-f", "trunk", "other"]);
        let repo = f.root.join("repo");
        let before = get_navigation_snapshot(&f, &repo);
        let pick = |keys, change, success| {
            run_picker(
                &f,
                &["move", "-s", "web", "--no-color"],
                keys,
                change,
                success,
                (120, 24),
            )
        };

        let menu = pick("\x1b", "", false);

        assert!(
            menu.contains("Move cancelled") && menu.contains("api") && menu.contains("trunk"),
            "{menu}"
        );
        assert!(!menu.contains("web") && !menu.contains("widget"), "{menu}");
        assert!(!menu.contains("(needs restack)"), "{menu}");
        assert_eq!(get_navigation_snapshot(&f, &repo), before);
        let error = pick("trunk\r", "branch -f api trunk", false);
        assert!(error.contains("branch changed"), "{error}");
        assert_eq!(get_navigation_snapshot(&f, &repo).metadata, before.metadata);
        git(&f, &["branch", "-f", "api", "web^"]);
        pick("trunk\r", "", true);
        assert_eq!(current(&f), "other");
        assert_eq!(
            git(&f, &["log", "--format=%s", "trunk..web"]),
            "work on web"
        );
    }

    #[test]
    fn colors_only_terminal_diagnostics_when_not_prompting() {
        let f = setup();
        let args = ["switch", "--no-interactive"];

        let (styled, plain) = f.assert_color_parity(Terminal::Stderr, &args, false);
        let redirected = f.terminal_output(Terminal::Stdout(100), &args);

        assert!(styled.contains("\x1b[36mbs switch <branch>"));
        assert!(!redirected.status.success());
        assert!(redirected.stdout.is_empty());
        assert_eq!(redirected.stderr, plain.as_bytes());
    }

    #[test]
    fn focuses_current_filters_forks_and_supports_arrows_and_search() {
        let f = setup();
        for (name, parent) in [
            ("api", "trunk"),
            ("web", "api"),
            ("ui", "web"),
            ("cli", "api"),
            ("docs", "trunk"),
        ] {
            add_layer(&f, name, parent);
        }
        git(&f, &["branch", "outside"]);
        for (start, expected) in [
            ("trunk", &["cli", "ui", "web", "api", "docs", "trunk"][..]),
            ("api", &["cli", "ui", "web", "api", "trunk"]),
            ("web", &["ui", "web", "api", "trunk"]),
        ] {
            git(&f, &["switch", start]);
            let repo = f.root.join("repo");
            let before = get_navigation_snapshot(&f, &repo);

            let text = choose(&f, &["--stack", "--no-color"], "\r", "", true);

            assert_eq!(get_navigation_snapshot(&f, &repo), before);
            if start == "web" {
                assert!(!text.contains('│') && !text.contains('┘'), "{text}");
            }
            for sequence in text.split("\x1b[").skip(1) {
                let code = sequence.trim_start_matches(|c: char| c.is_ascii_digit() || c == ';');
                assert!(
                    !code.starts_with('m') || sequence.starts_with("0m"),
                    "{text}"
                );
            }
            let mut rest = text.as_str();
            for name in expected {
                rest = rest.split_once(name).unwrap_or_else(|| panic!("{text}")).1;
            }
            for name in ["cli", "docs", "outside"] {
                assert_eq!(text.contains(name), expected.contains(&name), "{text}");
            }
        }
        choose(&f, &["--stack"], "\x1b[A\r", "", true);
        assert_eq!(current(&f), "ui");
        choose(&f, &["-q"], "docs\r", "", true);
        assert_eq!(current(&f), "docs");
    }

    #[test]
    fn shows_restack_hints_without_searching_or_selecting_the_suffix() {
        let f = setup();
        add_layer(&f, "api", "trunk");
        add_layer(&f, "web", "api");
        git(&f, &["switch", "api"]);
        git(&f, &["commit", "--allow-empty", "-m", "advanced"]);

        let plain = choose(&f, &["--stack", "--no-color"], "n\x7f\x1b[Bweb\r", "", true);

        assert!(plain.contains("◯ web (needs restack)"), "{plain}");
        let query = plain.split_once("Choose a branch n").unwrap().1;
        assert!(
            !query
                .split_once("Choose a branch ")
                .unwrap()
                .0
                .contains("web")
        );
        let filtered = query.split_once("Choose a branch w").unwrap().1;
        assert!(filtered.contains("❯ ◯ web (needs restack)"), "{plain}");
        assert!(
            !plain
                .rsplit_once("Choose a branch")
                .unwrap()
                .1
                .contains("(needs restack)")
        );
        assert_eq!(current(&f), "web");

        let colored = choose(&f, &[], "api\r", "", true);

        assert!(colored.contains("\x1b[1;32mweb\x1b[0m \x1b[33m(needs restack)\x1b[0m"));
        assert_eq!(current(&f), "api");
    }

    #[test]
    fn skips_stale_and_failed_hint_checks_without_blocking_navigation() {
        let mut f = setup();
        add_layer(&f, "api", "trunk");
        add_layer(&f, "web", "api");
        git(&f, &["switch", "api"]);
        git(&f, &["commit", "--allow-empty", "-m", "advanced"]);
        git(&f, &["branch", "-f", "web", "trunk"]);

        let stale = choose(&f, &[], "web\r", "", true);

        assert!(!stale.contains("(needs restack)"));
        assert_eq!(current(&f), "web");
        git(&f, &["reset", "--hard", "api^"]);
        f.wrap_git(
            r#"case "$*" in *"merge-base --is-ancestor"*) echo checked >> checks; exit 128;; esac"#,
        );

        let failed = choose(&f, &[], "api\r", "", true);
        bs(&f, &["switch", "web"]);

        assert!(!failed.contains("(needs restack)"));
        assert_eq!(
            fs::read_to_string(f.root.join("repo/checks")).unwrap(),
            "checked\n"
        );
        assert_eq!(current(&f), "web");
    }

    #[test]
    fn shows_compact_forks_until_search_and_matches_only_names() {
        let f = setup();
        add_layer(&f, "api", "trunk");
        add_layer(&f, "alpha", "api");
        add_layer(&f, "beta", "api");

        let text = choose(&f, &["--no-color"], "\x1b[Bb\x7f◯\x7fal\r", "", true);

        assert!(text.contains("❯ │ ◉ beta"), "{text}");
        assert!(text.contains("❯ ◯─┘ api"), "{text}");
        assert!(text.contains("❯ ◉ beta"), "{text}");
        let after_search = text.split_once("❯ ◉ beta").unwrap().1;
        let (restored, marker_query) = after_search.split_once("Choose a branch ◯").unwrap();
        assert!(restored.contains("◯─┘ api"), "{text}");
        let results = marker_query.split_once("Choose a branch ").unwrap().0;
        assert!(!results.contains('◯'), "{text}");
        assert_eq!(current(&f), "alpha");
    }

    #[test]
    fn keeps_lane_colors_and_bold_current_when_cursor_moves() {
        let f = setup();
        add_layer(&f, "alpha", "trunk");
        add_layer(&f, "beta", "trunk");

        let text = choose(&f, &[], "\x1b[Abe\r", "", true);

        assert!(text.contains("\x1b[32malpha"), "{text}");
        assert!(text.matches("\x1b[1;36mbeta").count() >= 2, "{text}");
        assert_eq!(current(&f), "beta");
    }

    #[test]
    fn pages_ten_aligned_rows_with_direction_indicators() {
        let f = setup();
        let mut parent = "trunk".to_owned();
        for i in 1..=11 {
            let branch = format!("layer{i}");
            add_layer(&f, &branch, &parent);
            parent = branch;
        }

        let text = choose(&f, &["--no-color"], "\x1b[A\r", "", true);

        let first = text.split_once("↑↓").unwrap().0;
        assert_eq!(first.matches("◯ layer").count(), 9, "{text}");
        assert!(first.contains("❯ ◉ layer11"), "{text}");
        assert!(first.contains("↓ ◯ layer2"), "{text}");
        assert!(text.contains("↑ ◯ layer9"), "{text}");
        assert_eq!(current(&f), "trunk");
    }

    #[test]
    fn reserves_space_for_wrapped_restack_hints() {
        let f = setup();
        add_layer(&f, "api", "trunk");
        add_layer(&f, "feature/with-a-long-branch-name", "api");
        git(&f, &["branch", "-f", "api", "HEAD"]);

        let menu = choose_at_size(&f, &["--no-color"], "\r", "", true, (42, 7));

        let first = menu.split_once("↑↓").unwrap().0;
        assert!(first.contains("(needs"), "{menu}");
        assert!(
            first.contains("↓ ◯ api") && !first.contains("trunk"),
            "{menu}"
        );
    }

    #[test]
    fn keeps_wrapped_choices_on_screen_after_moving_down_twice() {
        let f = setup();
        let mut parent = "trunk".to_owned();
        for i in 1..=8 {
            let branch = format!("feature/HOL-{i}-implement-a-new-switch-command");
            add_layer(&f, &branch, &parent);
            parent = branch;
        }

        for args in [&[][..], &["--no-color"]] {
            let text = choose_at_size(&f, args, "\x1b[B\x1b[B\x1b", "", false, (42, 12));

            let first = text.split_once("↑↓").unwrap().0;
            assert_eq!(first.matches("feature/HOL-").count(), 4, "{text}");
            let moved = text.rsplit_once('❯').unwrap().1;
            assert!(
                moved.lines().next().unwrap().contains("feature/HOL-6"),
                "{text}"
            );
            assert_eq!(current(&f), parent);
        }
    }

    #[test]
    fn reports_one_cancellation_on_escape_or_interrupt() {
        let f = setup();
        add_layer(&f, "topic", "trunk");
        let repo = f.root.join("repo");
        let before = get_navigation_snapshot(&f, &repo);
        for key in ["\x1b", "\x03"] {
            let keys = format!("\x1b[Btr{key}");

            let colored = choose(&f, &[], &keys, "", false);
            let plain = choose(&f, &["--no-color"], &keys, "", false);

            assert!(colored.contains("\x1b[33m✖ Switch cancelled\x1b[0m"));
            assert!(!plain.contains("\x1b[33m"));
            for text in [colored, plain] {
                assert_eq!(text.matches("✖ Switch cancelled").count(), 1, "{text}");
                assert!(
                    !text.contains("<canceled>") && !text.contains("bs:"),
                    "{text}"
                );
            }
            assert_eq!(get_navigation_snapshot(&f, &repo), before);
        }
    }

    #[test]
    fn starts_outside_on_trunk_and_skips_missing_without_blocking_stale_branches() {
        let f = setup();
        add_layer(&f, "lost", "trunk");
        add_layer(&f, "child", "lost");
        git(&f, &["switch", "-c", "outside"]);
        git(&f, &["branch", "-D", "lost"]);
        git(&f, &["branch", "-f", "child", "trunk"]);

        let text = choose(&f, &[], "\r", "", true);

        assert_eq!(current(&f), "trunk");
        assert!(!text.contains("lost") && !text.contains("outside"));
        assert!(!text.contains("(needs restack)"));
        choose(&f, &[], "child\r", "", true);
        assert_eq!(current(&f), "child");
        bs(&f, &["switch", "trunk"]);
    }

    #[test]
    fn stops_on_cancellation_changed_head_metadata_or_disappearing_target() {
        for (keys, change, problem) in [
            ("\x1b", "", "cancel"),
            ("topic\r", "switch -q outside", "changed"),
            ("topic\r", "commit -q --allow-empty -m advanced", "changed"),
            ("topic\r", "metadata", "changed"),
            ("topic\r", "branch -D topic", "missing"),
        ] {
            let f = setup();
            add_layer(&f, "topic", "trunk");
            git(&f, &["switch", "trunk"]);
            git(&f, &["branch", "outside"]);

            let text = choose(&f, &[], keys, change, false);

            assert!(text.contains(problem), "{text}");
            assert_eq!(
                current(&f),
                if change.starts_with("switch") {
                    "outside"
                } else {
                    "trunk"
                }
            );
        }
    }
}
