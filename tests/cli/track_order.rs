use super::harness::{Fixture, add_layer, commit_empty, get_navigation_snapshot, git, oid, setup};

fn run_track(f: &Fixture, args: &[&str], keys: &str) -> String {
    let out = f
        .terminal_env("python3")
        .env("TERM", "xterm")
        .args([
            "-c",
            r#"
import errno, fcntl, os, pty, select, struct, sys, termios, time
keys = sys.argv[1].encode()
pid, fd = pty.fork()
if not pid:
    fcntl.ioctl(0, termios.TIOCSWINSZ, struct.pack('HHHH', 24, 120, 0, 0))
    os.execv(sys.argv[2], sys.argv[2:])
end = time.monotonic() + 10
seen = b''
while select.select([fd], [], [], max(0, end-time.monotonic()))[0]:
    try:
        data = os.read(fd, 4096)
    except OSError as error:
        if error.errno != errno.EIO:
            raise
        break
    if not data:
        break
    seen += data
    if keys and b'Select parent for' in seen:
        os.write(fd, keys)
        keys = b''
else:
    os.kill(pid, 9)
    os.waitpid(pid, 0)
    raise TimeoutError(seen)
sys.stdout.buffer.write(seen)
sys.exit(os.waitstatus_to_exitcode(os.waitpid(pid, 0)[1]))
"#,
            keys,
            env!("CARGO_BIN_EXE_bs"),
            "track",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    String::from_utf8(out.stdout).unwrap()
}

#[test]
fn enter_tracks_each_layer_then_trunk_before_older_history() {
    let f = setup();
    let repo = f.root.join("repo");
    git(&f, &["branch", "old"]);
    commit_empty(&f, &repo, "fork point");
    let cutoff = oid(&f, "trunk");
    for name in ["base", "web", "tip"] {
        git(&f, &["switch", "-c", name]);
        commit_empty(&f, &repo, name);
    }
    git(&f, &["switch", "trunk"]);
    commit_empty(&f, &repo, "advance trunk");
    git(&f, &["switch", "tip"]);
    let base = oid(&f, "base");
    let web = oid(&f, "web");
    let mut expected = get_navigation_snapshot(&f, &repo);
    expected.metadata = format!(
        "butter-stacks-v0\nrefs/heads/trunk\n\
         refs/heads/base\trefs/heads/trunk\t{cutoff}\n\
         refs/heads/tip\trefs/heads/web\t{web}\n\
         refs/heads/web\trefs/heads/base\t{base}\n"
    )
    .into_bytes();

    run_track(&f, &[], "\r\r\r");

    let actual = get_navigation_snapshot(&f, &repo);
    assert_eq!(
        String::from_utf8_lossy(&actual.metadata),
        String::from_utf8_lossy(&expected.metadata)
    );
    assert_eq!(actual, expected);
}

#[test]
fn prefers_first_parent_but_allows_selecting_a_merged_anchor() {
    let f = setup();
    let repo = f.root.join("repo");
    add_layer(&f, "aside", "trunk");
    add_layer(&f, "web", "trunk");
    git(&f, &["switch", "-c", "tip"]);
    git(&f, &["merge", "--no-edit", "aside"]);
    let before = get_navigation_snapshot(&f, &repo);

    let default = run_track(&f, &["--dry-run"], "\r");
    let manual = run_track(&f, &["--dry-run"], "aside\r");

    assert!(default.contains("tip -> web (cutoff"), "{default}");
    assert!(manual.contains("tip -> aside (cutoff"), "{manual}");
    assert_eq!(get_navigation_snapshot(&f, &repo), before);
}
