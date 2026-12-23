use super::harness::{Fixture, bs, get_navigation_snapshot, git, setup};
use std::fs;

const NAME: &str = "New branch name:";

fn run_create(
    f: &Fixture,
    args: &[&str],
    keys: &str,
    redirect: &str,
    expected_code: i32,
) -> (String, String) {
    let output = f
        .terminal_env("python3")
        .env("TERM", "xterm")
        .args([
            "-c",
            r#"
import errno, fcntl, os, select, struct, subprocess, sys, termios, time
keys, redirect, expected = sys.argv[1:4]
master, slave = os.openpty()
fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack('HHHH', 24, 120, 0, 0))
child = subprocess.Popen(sys.argv[4:], stdin=None if redirect == 'stdin' else slave,
                         stderr=None if redirect == 'stderr' else slave)
os.close(slave)
end = time.monotonic() + 10
seen = b''
answered = False
while select.select([master], [], [], max(0, end-time.monotonic()))[0]:
    try:
        data = os.read(master, 4096)
    except OSError as error:
        if error.errno != errno.EIO:
            raise
        break
    if not data:
        break
    seen += data
    if keys and b'New branch name:' in seen:
        os.write(master, keys.encode())
        keys = ''
    if not answered and b'Choose changes to commit' in seen:
        os.write(master, b'\r')
        answered = True
else:
    child.kill()
    child.wait()
    raise TimeoutError(seen)
sys.stderr.buffer.write(seen)
actual = child.wait(timeout=2)
if actual != int(expected):
    sys.exit(f'expected bs exit {expected}, got {actual}')
"#,
            keys,
            redirect,
            &expected_code.to_string(),
            env!("CARGO_BIN_EXE_bs"),
            "create",
            "--no-color",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(output.status.success(), "{args:?}: {output:?}");
    let stdout = String::from_utf8(output.stdout).unwrap();
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(!stdout.contains(NAME), "{stdout}");
    assert_eq!(stderr.contains(NAME), !keys.is_empty(), "{stderr}");
    (stdout, stderr)
}

#[test]
fn create_name_precedes_staging_and_tracks_the_entered_child() {
    let f = setup();
    fs::write(f.root.join("repo/new"), "contents").unwrap();

    let (_, prompts) = run_create(&f, &[], "api\r", "", 0);

    assert!(
        prompts
            .split_once(NAME)
            .unwrap()
            .1
            .contains("Choose changes to commit")
    );
    assert_eq!(git(&f, &["branch", "--show-current"]), "api");
    assert_eq!(bs(&f, &["parent"]).trim(), "trunk");

    run_create(&f, &["-am", "Add file"], "help\r", "", 0);

    assert_eq!(git(&f, &["branch", "--show-current"]), "help");
    assert_eq!(git(&f, &["show", "HEAD:new"]), "contents");
    assert_eq!(git(&f, &["log", "-1", "--format=%s"]), "Add file");
    assert_eq!(bs(&f, &["parent"]).trim(), "api");
}

#[test]
fn create_name_preview_accepts_prompted_and_explicit_names_without_writes() {
    let f = setup();
    let repo = f.root.join("repo");
    fs::write(repo.join("new"), "contents").unwrap();
    let before = get_navigation_snapshot(&f, &repo);

    for (args, keys, name) in [
        (&["--dry-run", "-a"][..], "api\r", "api"),
        (&["--dry-run", "-a", "web"], "", "web"),
        (&["--dry-run", "--", "help"], "", "help"),
    ] {
        let (preview, _) = run_create(&f, args, keys, "", 0);

        assert!(preview.contains(&format!("Would create and switch to {name}")));
        assert!(preview.contains(&format!("Would track {name} -> trunk")));
        if args.contains(&"-a") {
            assert!(preview.contains("Would commit") && preview.contains("new"));
        }
        assert_eq!(get_navigation_snapshot(&f, &repo), before);
        assert_eq!(fs::read(repo.join("new")).unwrap(), b"contents");
    }
}

#[test]
fn create_name_errors_and_cancellation_stop_before_setup_or_staging() {
    let f = Fixture::new();
    let repo = f.root.join("repo");
    f.create_checkout(&repo);
    fs::write(repo.join("new"), "contents").unwrap();
    let snapshot = || {
        assert!(!repo.join(".git/butter-stacks").try_exists().unwrap());
        (
            fs::read(repo.join(".git/HEAD")).unwrap(),
            git(&f, &["show-ref"]),
            fs::read(repo.join(".git/index")).unwrap(),
            fs::read(repo.join("new")).unwrap(),
            git(&f, &["ls-files", "--others"]),
        )
    };
    let before = snapshot();

    for (args, keys, redirect, reason) in [
        (&["-a"][..], "\x1b", "", "Create cancelled"),
        (&["-a"], "\x03", "", "Create cancelled"),
        (&["-a"], "\r", "", "`` is not a valid local branch name"),
        (
            &["-a"],
            " api \r",
            "",
            "` api ` is not a valid local branch name",
        ),
        (
            &["-a"],
            "--help\r",
            "",
            "`--help` is not a valid local branch name",
        ),
        (
            &["--dry-run"],
            "trunk\r",
            "",
            "conflicts with an existing local ref",
        ),
        (&["-m"], "", "", "missing value for -m"),
        (&["--"], "", "", "unknown create option"),
        (&["--no-interactive"], "", "", "usage: bs create"),
        (&[], "", "stdin", "usage: bs create"),
        (&[], "", "stderr", "usage: bs create"),
    ] {
        let (stdout, stderr) = run_create(&f, args, keys, redirect, 1);

        assert!(stdout.is_empty(), "{stdout}");
        assert!(stderr.contains(reason), "{stderr}");
        assert_eq!(snapshot(), before);
    }
}
