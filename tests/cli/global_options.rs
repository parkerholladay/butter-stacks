use super::*;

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
        &["--no-interactive", "create", "--no-interactive", "work"],
        &["create", "work", "--no-color", "--no-color"],
        &["-qq", "create", "work"],
        &["create", "work", "-aq"],
        &["create", "work", "-qm", "text"],
        &["create", "work", "-m", "-q", "text"],
        &["create", "work", "-am", "--quiet", "text"],
        &["create", "work", "-um", "--no-color", "text"],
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
    fs::write(&hook, "#!/bin/sh\necho checked >&2\n").unwrap();
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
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
    assert_no_tracked_stacks(&f.run_butter(&repo, &["-q", "ls"]));
}

#[cfg(unix)]
mod tty {
    use super::*;

    fn run(
        f: &Fixture,
        args: &[&str],
        prompt: &str,
        term: &str,
        no_color: Option<&str>,
        success: bool,
    ) -> String {
        let mut cmd = Command::new("python3");
        cmd.env_clear()
            .current_dir(f.root.join("repo"))
            .env("PATH", &f.path)
            .env("HOME", &f.home)
            .env("TMPDIR", &f.root)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_EDITOR", "touch editor; false")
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
        assert!(has_color(&select(&["-q", "init"], "Select local trunk")));
        assert!(!has_color(&run(
            &f,
            &["init"],
            "Select local trunk",
            "xterm",
            Some(""),
            true
        )));
        assert!(!has_color(&select(
            &["--no-color", "init"],
            "Select local trunk"
        )));
        f.run_git(&repo, &["branch", "api"]);
        assert!(!has_color(&select(
            &["track", "api", "--no-color"],
            "Select parent"
        )));
        fs::write(repo.join("file"), "work").unwrap();
        assert!(!has_color(&select(
            &["create", "web", "--no-color"],
            "Choose changes"
        )));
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
