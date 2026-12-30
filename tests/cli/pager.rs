use super::harness::{Fixture, add_chain, git, install_executable, setup, strip_color};
use super::logo::{LOGO, check_index, check_rgb_index};
use std::{fs, process::Command};

fn prepare_terminal(f: &Fixture, args: &[&str]) -> Command {
    let mut cmd = f.terminal_env("python3");
    cmd.env("TERM", "xterm")
        .env_remove("GIT_CONFIG_GLOBAL")
        .env("GIT_PAGER", f.root.join("record"))
        .args([
            "-c",
            r#"
import errno, fcntl, os, pty, select, struct, sys, termios, time, tty
redirect = os.getenv('REDIRECT')
separate = os.getenv('SEPARATE_ERRORS')
if separate:
    errors, slave = pty.openpty()
    tty.setraw(slave)
if redirect:
    stream = int(redirect)
    saved = os.dup(stream)
pid, fd = pty.fork()
if not pid:
    tty.setraw(0)
    cols = int(os.getenv('TEST_COLS', '100'))
    fcntl.ioctl(0, termios.TIOCSWINSZ, struct.pack('HHHH', int(os.getenv('ROWS', '2')), cols, 0, 0))
    if redirect:
        os.dup2(saved, stream)
    if separate:
        os.dup2(slave, 2)
    if 'TEST_PATH' in os.environ:
        os.environ['PATH'] = os.environ['TEST_PATH']
    os.execv(sys.argv[1], sys.argv[1:])
streams = {fd: sys.stdout.buffer}
if separate:
    os.close(slave)
    streams[errors] = sys.stderr.buffer
end = time.monotonic() + 10
while streams:
    ready = select.select(list(streams), [], [], max(0, end-time.monotonic()))[0]
    if not ready:
        os.killpg(pid, 9)
        os.waitpid(pid, 0)
        raise TimeoutError()
    stream = ready[0]
    try:
        data = os.read(stream, 4096)
    except OSError as error:
        if error.errno != errno.EIO:
            raise
        data = b''
    if not data:
        del streams[stream]
    else:
        streams[stream].write(data)
sys.exit(os.waitstatus_to_exitcode(os.waitpid(pid, 0)[1]))
"#,
            env!("CARGO_BIN_EXE_bs"),
        ])
        .args(args);
    cmd
}

fn setup_pager() -> Fixture {
    let f = setup();
    install_executable(
        &f.root.join("record"),
        r#"#!/bin/sh
printf '%s\n' "$0" "$LESS" "$LV" "$@" > "$HOME/args"
/bin/cat > "$HOME/report"
"#,
        0o755,
    );
    f
}

#[test]
fn prints_overflowing_guide_list_directly() {
    let f = setup_pager();

    let out = prepare_terminal(&f, &["guide", "--list"]).output().unwrap();

    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        strip_color(std::str::from_utf8(&out.stdout).unwrap()),
        format!(
            "{LOGO}Usage: bs guide [<topic>]\n\nAvailable guides\n  intro              Build a stack and revise an earlier layer.\n  fixup              Use Git fixups and autosquash to revise an earlier layer.\n\nDefault: intro (bundled). fixup requires bs-education beside bs. See bs help guide for setup.\n"
        )
    );
    assert!(!f.home.join("args").exists());
}

#[test]
fn pages_overflowing_help() {
    let f = setup_pager();

    let out = prepare_terminal(&f, &["help", "--all"])
        .env("NO_COLOR", "1")
        .output()
        .unwrap();

    assert!(out.status.success(), "{out:?}");
    assert!(
        out.stdout.is_empty(),
        "printed directly: {}",
        String::from_utf8_lossy(&out.stdout)
    );
    let report = fs::read_to_string(f.home.join("report")).unwrap();
    assert!(report.contains("Butter Stacks") && !report.contains('\x1b'));
}

#[test]
fn pages_help_at_the_wrapped_row_count() {
    let f = setup_pager();
    let narrow = || {
        let mut cmd = prepare_terminal(&f, &["help"]);
        cmd.env("TEST_COLS", "40");
        cmd
    };

    let direct = narrow().arg("--no-pager").output().unwrap();
    let text = std::str::from_utf8(&direct.stdout).unwrap();
    let rows = text.lines().count();
    let fits = narrow()
        .env("ROWS", (rows + 1).to_string())
        .output()
        .unwrap();
    let paged = narrow().env("ROWS", rows.to_string()).output().unwrap();
    let redirected = narrow().env("REDIRECT", "1").output().unwrap();

    for out in [&direct, &fits, &paged, &redirected] {
        assert!(out.status.success(), "{out:?}");
    }
    assert!(text.contains("  bs init\n    Set the local trunk"));
    assert_eq!(fits.stdout, direct.stdout);
    assert!(paged.stdout.is_empty());
    assert_eq!(fs::read(f.home.join("report")).unwrap(), direct.stdout);
    let plain = String::from_utf8(redirected.stdout).unwrap();
    assert!(plain.lines().any(|line| line.len() > 40));
    assert!(!plain.contains('\x1b'));
}

#[test]
fn delivers_the_complete_report_with_the_same_styling_and_order() {
    let f = setup_pager();
    add_chain(&f, &["api", "web"]);
    for args in [
        &[][..],
        &["help"],
        &["--help"],
        &["-h"],
        &["help", "all"],
        &["help", "ls"],
        &["ls", "--help"],
        &["-h", "info"],
        &["info", "help"],
        &["ls"],
        &["-q", "ls", "-l"],
        &["info"],
        &["ls", "--no-color"],
    ] {
        let direct = prepare_terminal(&f, args)
            .arg("--no-pager")
            .output()
            .unwrap();

        let paged = prepare_terminal(&f, args).output().unwrap();

        assert!(
            direct.status.success() && !direct.stdout.is_empty(),
            "{args:?} {direct:?}"
        );
        assert!(
            paged.status.success() && paged.stdout.is_empty(),
            "{args:?} {paged:?}"
        );
        assert_eq!(
            fs::read(f.home.join("report")).unwrap(),
            direct.stdout,
            "{args:?}"
        );
        fs::remove_file(f.home.join("report")).unwrap();
    }
}

#[test]
fn skips_lookup_and_paging_unless_interactive_and_overflowing() {
    let mut f = setup_pager();
    f.wrap_git("echo \"$*\" >> \"$HOME/git-log\"");
    for (key, value) in [
        ("ROWS", "200"),
        ("ROWS", "0"),
        ("TERM", ""),
        ("TERM", "dumb"),
        ("REDIRECT", "0"),
        ("REDIRECT", "1"),
        ("REDIRECT", "2"),
        ("FLAG", "--no-interactive"),
        ("FLAG", "--no-pager"),
    ] {
        let mut cmd = prepare_terminal(&f, &["help"]);
        cmd.env_remove("GIT_PAGER")
            .env("PAGER", f.root.join("record"));
        if key == "FLAG" {
            cmd.arg(value);
        } else {
            cmd.env(key, value);
        }

        let out = cmd.output().unwrap();

        assert!(out.status.success(), "{key} {value}: {out:?}");
        if (key, value) == ("REDIRECT", "1") {
            assert!(out.stdout.starts_with(b"Usage:"));
        } else {
            check_index(&out.stdout);
        }
        assert!(!f.home.join("git-log").exists());
        assert!(!f.home.join("args").exists());
    }
}

#[test]
fn never_pages_machine_output_previews_progress_or_failures() {
    let f = setup_pager();
    add_chain(&f, &["api"]);
    for args in [
        &["trunk"][..],
        &["parent"],
        &["children", "-b", "trunk"],
        &["--version"],
        &["completion", "bash", "--print"],
        &["__complete", "--"],
        &["create", "next", "--dry-run"],
        &["down"],
        &["ls", "--invalid"],
        &["info", "-b", "unknown"],
    ] {
        let fails = matches!(args, ["ls", ..] | ["info", ..]);

        let out = prepare_terminal(&f, args)
            .env("ROWS", "1")
            .env("SEPARATE_ERRORS", "1")
            .output()
            .unwrap();

        assert_eq!(
            out.status.code(),
            Some(i32::from(fails)),
            "{args:?} {out:?}"
        );
        assert!(!f.home.join("args").exists(), "{args:?}");
        if fails {
            assert!(
                out.stdout.is_empty() && out.stderr.starts_with(b"\x1b[33mbs:"),
                "{out:?}"
            );
        } else {
            assert!(!out.stdout.is_empty(), "{args:?}");
        }
    }
}

#[test]
fn honors_user_precedence_and_never_consults_local_config() {
    let mut f = setup_pager();
    git(&f, &["config", "core.pager", "cat"]);
    f.wrap_git("echo \"$*\" >> \"$HOME/git-log\"");
    let record = f.root.join("record");
    let run = |source: Option<&str>| {
        let mut cmd = prepare_terminal(&f, &[]);
        cmd.env("PAGER", format!("{} fallback", record.display()));
        if let Some(source) = source {
            cmd.env("GIT_PAGER", source);
        } else {
            cmd.env_remove("GIT_PAGER");
        }
        let out = cmd.output().unwrap();
        assert!(out.status.success(), "{out:?}");
        out.stdout
    };

    assert!(run(None).is_empty());
    assert!(
        fs::read_to_string(f.home.join("args"))
            .unwrap()
            .ends_with("fallback\n")
    );
    fs::write(
        f.home.join(".gitconfig"),
        format!("[core]\npager = {} global\n", record.display()),
    )
    .unwrap();
    assert!(run(None).is_empty());
    assert!(
        fs::read_to_string(f.home.join("args"))
            .unwrap()
            .ends_with("global\n")
    );
    assert!(run(Some(&format!("{} first", record.display()))).is_empty());
    assert!(
        fs::read_to_string(f.home.join("args"))
            .unwrap()
            .ends_with("first\n")
    );
    for disabled in ["", "  ", " cat "] {
        check_index(&run(Some(disabled)));
    }
    assert_eq!(
        fs::read_to_string(f.home.join("git-log")).unwrap(),
        "--no-pager config --global --get core.pager\n".repeat(2)
    );
}

#[test]
fn passes_quoted_paths_and_arguments_literally_and_preserves_environment() {
    let f = setup_pager();
    let path = f.root.join("my pager");
    fs::rename(f.root.join("record"), &path).unwrap();

    let out = prepare_terminal(&f, &["help"])
        .env(
            "GIT_PAGER",
            format!(
                "'{}' -R \"two words\" $HOME | /bin/touch ran",
                path.display()
            ),
        )
        .env("LESS", "")
        .env("LV", "custom")
        .output()
        .unwrap();

    assert!(out.status.success() && out.stdout.is_empty(), "{out:?}");
    assert_eq!(
        fs::read_to_string(f.home.join("args")).unwrap(),
        format!(
            "{}\n\ncustom\n-R\ntwo words\n$HOME\n|\n/bin/touch\nran\n",
            path.display()
        )
    );
    assert!(!f.root.join("repo/ran").exists());
}

#[test]
fn prefers_less_then_plain_more_then_direct_without_git_or_checkout_tools() {
    let f = setup_pager();
    let path = std::env::join_paths([
        std::path::PathBuf::from("."),
        f.root.join("repo"),
        f.root.clone(),
    ])
    .unwrap();
    let run = || {
        let out = prepare_terminal(&f, &[])
            .env_remove("GIT_PAGER")
            .env("COLORTERM", "truecolor")
            .env("TEST_PATH", &path)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        String::from_utf8(out.stdout).unwrap()
    };
    for name in ["less", "more", "repo/less", "repo/more"] {
        fs::copy(f.root.join("record"), f.root.join(name)).unwrap();
    }

    assert!(run().is_empty());
    let colored = fs::read_to_string(f.home.join("report")).unwrap();
    let body = check_rgb_index(&colored);
    assert!(body.contains('\x1b'));
    assert_eq!(
        fs::read_to_string(f.home.join("args")).unwrap(),
        format!("{}/less\nFRX\n-c\n", f.root.display())
    );
    fs::remove_file(f.root.join("less")).unwrap();
    assert!(run().is_empty());
    let plain = fs::read_to_string(f.home.join("report")).unwrap();
    assert_eq!(plain.strip_prefix(LOGO).unwrap(), strip_color(body));
    fs::remove_file(f.root.join("more")).unwrap();
    assert_eq!(run(), colored);
}

#[test]
fn honors_an_explicit_absolute_pager_inside_the_checkout() {
    let f = setup_pager();
    let pager = f.root.join("repo/preview");
    fs::copy(f.root.join("record"), &pager).unwrap();

    let out = prepare_terminal(&f, &[])
        .env("GIT_PAGER", &pager)
        .output()
        .unwrap();

    assert!(out.status.success() && out.stdout.is_empty(), "{out:?}");
    check_index(&fs::read(f.home.join("report")).unwrap());
}

#[test]
fn skips_checkout_aliases_for_global_git_and_pager_lookup() {
    let f = setup_pager();
    let alias = f.root.join("alias");
    std::os::unix::fs::symlink(f.root.join("repo"), &alias).unwrap();
    let path = std::env::join_paths([&alias, &f.root]).unwrap();
    for program in ["git", "less"] {
        install_executable(
            &alias.join(program),
            "#!/bin/sh\necho \"$0\" >> \"$HOME/checkout-tools\"\nexit 1\n",
            0o755,
        );
    }
    fs::copy(f.root.join("record"), f.root.join("less")).unwrap();

    let out = prepare_terminal(&f, &[])
        .env_remove("GIT_PAGER")
        .env("TEST_PATH", path)
        .output()
        .unwrap();

    let calls = fs::read_to_string(f.home.join("checkout-tools")).unwrap_or_default();
    assert!(calls.is_empty(), "ran checkout tools: {calls}");
    assert!(out.status.success() && out.stdout.is_empty(), "{out:?}");
    check_index(&fs::read(f.home.join("report")).unwrap());
}

fn check_non_executable_shadow(preference: Option<&str>) {
    let f = setup_pager();
    let first = f.root.join("first");
    fs::create_dir(&first).unwrap();
    let path = std::env::join_paths([&first, &f.root]).unwrap();
    for name in ["less", "record"] {
        install_executable(&first.join(name), "#!/bin/sh\nexit 1\n", 0o644);
    }
    fs::copy(f.root.join("record"), f.root.join("less")).unwrap();
    let mut cmd = prepare_terminal(&f, &[]);
    cmd.env_remove("GIT_PAGER").env("TEST_PATH", path);
    if let Some(preference) = preference {
        cmd.env("PAGER", preference);
    }

    let out = cmd.output().unwrap();

    assert!(
        out.status.success() && out.stdout.is_empty(),
        "{}",
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .next()
            .unwrap_or_default()
    );
    let program = preference.unwrap_or("less");
    assert_eq!(
        fs::read_to_string(f.home.join("args")).unwrap(),
        format!("{}/{program}\nFRX\n-c\n", f.root.display())
    );
}

#[test]
fn continues_past_non_executable_configured_pager_shadows() {
    check_non_executable_shadow(Some("record"));
}

#[test]
fn continues_past_non_executable_default_pager_shadows() {
    check_non_executable_shadow(None);
}

#[test]
fn replays_only_on_start_failure_and_preserves_exit_status() {
    let f = setup_pager();
    let broken = f.root.join("broken");
    let run = || {
        let out = prepare_terminal(&f, &["--no-color"])
            .env("GIT_PAGER", &broken)
            .env("SEPARATE_ERRORS", "1")
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        out
    };

    let missing = run();
    install_executable(&broken, "#!/bin/sh\necho partial\nexit 2\n", 0o755);
    let failed = run();

    assert!(missing.stderr.starts_with(b"bs: could not start pager"));
    check_index(&missing.stdout);
    assert_eq!(failed.stdout, b"partial\n");
    assert!(failed.stderr.starts_with(b"bs: pager failed"));
    assert!(
        String::from_utf8(failed.stderr)
            .unwrap()
            .contains("--no-pager")
    );
}

#[test]
fn early_quit_preserves_missing_and_stale_diagnostics_without_replay() {
    let f = setup_pager();
    add_chain(&f, &["api", "web", "ui"]);
    fs::write(f.root.join("repo/message"), "x".repeat(1_200_000)).unwrap();
    git(&f, &["commit", "--allow-empty", "-F", "message"]);
    install_executable(&f.root.join("record"), "#!/bin/sh\necho quit\n", 0o755);
    let large = prepare_terminal(&f, &["info"]).output().unwrap();
    assert!(large.status.success());
    assert_eq!(large.stdout, b"quit\n");
    git(&f, &["branch", "-f", "web", "trunk"]);
    git(&f, &["branch", "-D", "api"]);

    let out = prepare_terminal(&f, &["ls", "-l", "--no-color"])
        .env("SEPARATE_ERRORS", "1")
        .output()
        .unwrap();

    assert_eq!(out.status.code(), Some(1));
    assert_eq!(out.stdout, b"quit\n");
    let text = String::from_utf8(out.stderr).unwrap();
    assert!(text.starts_with("bs: Missing local branches:"), "{text}");
    assert!(text.contains("stale tracked stacks metadata"), "{text}");
    assert!(!text.contains("pager") && !text.contains("xxxx"), "{text}");
}
