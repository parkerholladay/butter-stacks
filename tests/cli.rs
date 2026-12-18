#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::{
    ffi::OsStr,
    fs, io,
    path::{Path, PathBuf},
    process::{Command, Output},
    sync::atomic::{AtomicUsize, Ordering},
};

#[cfg(unix)]
#[path = "cli/completion.rs"]
mod completion;
#[path = "cli/dry_run.rs"]
mod dry_run;
#[path = "cli/forks.rs"]
mod forks;
#[path = "cli/global_options.rs"]
mod global_options;
#[path = "cli/help.rs"]
mod help;
#[path = "cli/modify.rs"]
mod modify;
#[path = "cli/move.rs"]
mod move_branch;
#[cfg(unix)]
#[path = "cli/reorder.rs"]
mod reorder;
#[path = "cli/repair.rs"]
mod repair;
#[path = "cli/restack.rs"]
mod restack;
#[cfg(unix)]
#[path = "cli/submit.rs"]
mod submit;
#[path = "cli/switch.rs"]
mod switch;
#[path = "cli/sync.rs"]
mod sync;
#[path = "cli/untrack.rs"]
mod untrack;

static NEXT_FIXTURE: AtomicUsize = AtomicUsize::new(0);

#[cfg(unix)]
#[derive(Clone, Copy)]
enum Terminal {
    Stdout(u16),
    Stderr,
}

#[cfg(unix)]
fn expected_problem(code: u8, reason: &str) -> String {
    format!("\x1b[{code}mbs:\x1b[0m \x1b[{code}m{reason}\x1b[0m")
}

#[cfg(unix)]
fn strip_color(text: &str) -> String {
    [
        "0", "1", "31", "32", "33", "34", "35", "36", "1;32", "1;33", "1;34", "1;35", "1;36",
    ]
    .iter()
    .fold(text.to_owned(), |s, code| {
        s.replace(&format!("\x1b[{code}m"), "")
    })
}

#[cfg(unix)]
fn install_executable(path: &Path, script: &str, mode: u32) {
    match fs::symlink_metadata(path) {
        Ok(meta) => assert!(meta.is_file(), "not a regular fixture file: {path:?}"),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => panic!("inspect fixture executable {path:?}: {error}"),
    }

    // A writer opened in the harness can be inherited by another test's child, causing ETXTBSY.
    let output = Command::new("/bin/sh")
        .env_clear()
        .args([
            "-c",
            r#"printf '%s' "$1" > "$2""#,
            "install-executable",
            script,
        ])
        .arg(path)
        .output()
        .expect("run fixture executable writer");
    assert!(
        output.status.success(),
        "write fixture executable {path:?}: {}: {}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

#[cfg(unix)]
#[test]
fn install_executable_preserves_literal_scripts_and_replaces_contents_and_mode() {
    use std::os::unix::fs::MetadataExt;

    let fixture = Fixture::new();
    let path = fixture.root.join("tool '$1'");
    let script = "#!/bin/sh\nprintf '%s\\n' \"$0\" \"$1\" '$(exit 1)'\n";

    install_executable(&path, script, 0o700);
    let output = Command::new(&path).arg("two words").output().unwrap();

    assert_eq!(fs::read(&path).unwrap(), script.as_bytes());
    assert_eq!(fs::metadata(&path).unwrap().mode() & 0o7777, 0o700);
    assert!(output.status.success());
    assert_eq!(
        output.stdout,
        format!("{}\ntwo words\n$(exit 1)\n", path.display()).as_bytes()
    );

    let replacement = "#!/bin/sh\nexit 42";

    install_executable(&path, replacement, 0o755);

    assert_eq!(fs::read(&path).unwrap(), replacement.as_bytes());
    assert_eq!(fs::metadata(&path).unwrap().mode() & 0o7777, 0o755);
    assert_eq!(Command::new(path).status().unwrap().code(), Some(42));
}

#[cfg(unix)]
#[test]
fn install_executable_rejects_symlinks_without_changing_the_target() {
    let fixture = Fixture::new();
    let target = fixture.root.join("target");
    let link = fixture.root.join("link");
    fs::write(&target, "original").unwrap();
    let mode = fs::metadata(&target).unwrap().permissions().mode();
    std::os::unix::fs::symlink(&target, &link).unwrap();

    let result = std::panic::catch_unwind(|| install_executable(&link, "#!/bin/sh\n", 0o755));

    assert_eq!(fs::read_link(link).unwrap(), target);
    assert_eq!(fs::read(&target).unwrap(), b"original");
    assert_eq!(fs::metadata(target).unwrap().permissions().mode(), mode);
    assert!(result.is_err());
}

struct Fixture {
    root: PathBuf,
    home: PathBuf,
    path: std::ffi::OsString,
}

#[cfg(unix)]
impl Fixture {
    fn terminal_env(&self, program: &str) -> Command {
        let mut cmd = Command::new(program);
        cmd.env_clear()
            .current_dir(self.root.join("repo"))
            .env("PATH", &self.path)
            .env("HOME", &self.home)
            .env("TMPDIR", &self.root)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null");
        cmd
    }

    fn record_curl_calls(&mut self) {
        let curl = self.root.join("curl");
        fs::write(&curl, "#!/bin/sh\n: > \"${0%/*}/curl-called\"\nexit 1\n").unwrap();
        fs::set_permissions(curl, fs::Permissions::from_mode(0o755)).unwrap();
        self.path = std::env::join_paths(
            std::iter::once(self.root.clone()).chain(std::env::split_paths(&self.path)),
        )
        .unwrap();
    }

    fn wrap_git(&mut self, script: &str) {
        let bin = self.root.join("git-bin");
        fs::create_dir(&bin).unwrap();
        let real_git = std::env::split_paths(&self.path)
            .map(|dir| dir.join("git"))
            .find(|path| path.is_file())
            .unwrap();
        std::os::unix::fs::symlink(real_git, bin.join("real-git")).unwrap();
        let wrapper = bin.join("git");
        install_executable(
            &wrapper,
            &format!("#!/bin/sh\n{script}\nexec real-git \"$@\"\n"),
            0o755,
        );
        self.path =
            std::env::join_paths(std::iter::once(bin).chain(std::env::split_paths(&self.path)))
                .unwrap();
    }

    fn terminal_command(&self, terminal: Option<Terminal>) -> Command {
        let mut cmd = if let Some(terminal) = terminal {
            let (width, stream) = match terminal {
                Terminal::Stdout(width) => (width, "stdout"),
                Terminal::Stderr => (120, "stderr"),
            };
            let mut python = self.terminal_env("python3");
            python
                .args([
                    "-c",
                    r#"
import errno, fcntl, os, select, struct, subprocess, sys, termios, time, tty
master, slave = os.openpty()
tty.setraw(slave)
fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack('HHHH', 24, int(sys.argv[1]), 0, 0))
stream = sys.argv[2]
child = subprocess.Popen(sys.argv[3:], **{stream: slave})
os.close(slave)
try:
    end = time.monotonic() + 15
    while select.select([master], [], [], max(0, end - time.monotonic()))[0]:
        data = os.read(master, 4096)
        if not data:
            break
        getattr(sys, stream).buffer.write(data)
    else:
        child.kill()
        child.wait()
        raise TimeoutError()
except OSError as error:
    if error.errno != errno.EIO:
        raise
sys.exit(child.wait(timeout=2))
"#,
                ])
                .arg(width.to_string())
                .arg(stream)
                .arg(env!("CARGO_BIN_EXE_bs"));
            python
        } else {
            self.terminal_env(env!("CARGO_BIN_EXE_bs"))
        };
        cmd.env("GIT_TERMINAL_PROMPT", "0");
        cmd
    }

    fn terminal_error(&self, args: &[&str]) -> String {
        self.terminal(Terminal::Stderr, args, false)
    }

    fn assert_color_parity(
        &self,
        stream: Terminal,
        args: &[&str],
        success: bool,
    ) -> (String, String) {
        let styled = self.terminal(stream, args, success);
        let plain = self.terminal(stream, &[args, &["--no-color"]].concat(), success);
        assert_eq!(strip_color(&styled), plain, "{args:?}");
        (styled, plain)
    }

    fn terminal_output(&self, stream: Terminal, args: &[&str]) -> Output {
        self.terminal_command(Some(stream))
            .env("TERM", "xterm")
            .args(args)
            .output()
            .unwrap()
    }

    fn terminal(&self, stream: Terminal, args: &[&str], success: bool) -> String {
        let out = self.terminal_output(stream, args);
        assert_eq!(
            out.status.code(),
            Some(i32::from(!success)),
            "{args:?}: {out:?}"
        );
        String::from_utf8(match stream {
            Terminal::Stdout(_) => out.stdout,
            Terminal::Stderr => out.stderr,
        })
        .unwrap()
    }
}

impl Fixture {
    fn new() -> Self {
        let path = std::env::var_os("PATH").expect("test runner must provide PATH");
        let root = create_fixture_root().expect("create isolated fixture");
        let home = root.join("home");
        fs::create_dir(&home).expect("create isolated fixture HOME");
        Self { root, home, path }
    }

    fn run_git(&self, cwd: &Path, args: &[&str]) -> Output {
        assert!(cwd.starts_with(&self.root));
        let output = Command::new("git")
            .args(args)
            .current_dir(cwd)
            .env_clear()
            .env("PATH", &self.path)
            .env("HOME", &self.home)
            .env("TMPDIR", &self.root)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_TERMINAL_PROMPT", "0")
            .output()
            .expect("run isolated fixture Git command");
        assert!(
            output.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&output.stderr)
        );
        output
    }

    fn run_git_output(&self, cwd: &Path, args: &[&str]) -> Output {
        assert!(cwd.starts_with(&self.root));
        Command::new("git")
            .args(args)
            .current_dir(cwd)
            .env_clear()
            .env("PATH", &self.path)
            .env("HOME", &self.home)
            .env("TMPDIR", &self.root)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_TERMINAL_PROMPT", "0")
            .output()
            .expect("run isolated fixture Git command")
    }

    #[cfg(unix)]
    fn run_git_raw(&self, cwd: &Path, args: &[&OsStr]) -> Output {
        assert!(cwd.starts_with(&self.root));
        Command::new("git")
            .args(args)
            .current_dir(cwd)
            .env_clear()
            .env("PATH", &self.path)
            .env("HOME", &self.home)
            .env("TMPDIR", &self.root)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_TERMINAL_PROMPT", "0")
            .output()
            .expect("run isolated fixture Git command with raw path")
    }

    fn create_checkout(&self, path: &Path) {
        fs::create_dir(path).expect("create checkout");
        self.run_git(path, &["init", "--quiet"]);
        self.run_git(
            path,
            &[
                "-c",
                "user.name=Butter Tests",
                "-c",
                "user.email=butter-tests@example.invalid",
                "commit",
                "--allow-empty",
                "--quiet",
                "-m",
                "fixture",
            ],
        );
        self.run_git(path, &["branch", "-m", "trunk"]);
    }

    fn run_butter(&self, cwd: &Path, args: &[&str]) -> Output {
        self.run_butter_with_path(cwd, args, &self.path)
    }

    #[cfg(unix)]
    fn run_butter_bounded(&self, cwd: &Path, args: &[&str]) -> Output {
        assert!(cwd.starts_with(&self.root));
        Command::new("timeout")
            .args(["--signal=TERM", "--kill-after=2s", "10s"])
            .arg(env!("CARGO_BIN_EXE_bs"))
            .args(args)
            .current_dir(cwd)
            .env_clear()
            .env("PATH", &self.path)
            .env("HOME", &self.home)
            .env("TMPDIR", &self.root)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_TERMINAL_PROMPT", "0")
            .output()
            .expect("run bounded bs with isolated environment")
    }

    fn run_butter_without_git(&self, cwd: &Path, args: &[&str]) -> Output {
        let path = self.root.join("empty-bin");
        fs::create_dir_all(&path).expect("create empty PATH directory");
        self.run_butter_with_path(cwd, args, path.as_os_str())
    }

    fn run_butter_with_path(&self, cwd: &Path, args: &[&str], path: &OsStr) -> Output {
        assert!(cwd.starts_with(&self.root));
        Command::new(env!("CARGO_BIN_EXE_bs"))
            .args(args)
            .current_dir(cwd)
            .env_clear()
            .env("PATH", path)
            .env("HOME", &self.home)
            .env("TMPDIR", &self.root)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_TERMINAL_PROMPT", "0")
            .output()
            .expect("run bs with isolated environment")
    }
}

fn create_fixture_root() -> io::Result<PathBuf> {
    let parent = match std::env::var_os("BUTTER_TEST_TMPDIR") {
        Some(path) => {
            let path = PathBuf::from(path);
            if !path.is_dir() {
                return Err(io::Error::other(format!(
                    "BUTTER_TEST_TMPDIR must name an existing directory: {}",
                    path.display()
                )));
            }
            path
        }
        None => std::env::temp_dir(),
    };
    validate_existing_directory_path(&parent)?;
    let parent = parent.canonicalize()?;
    for _ in 0..100 {
        let name = format!(
            "butter-fixture-{}-{}",
            std::process::id(),
            NEXT_FIXTURE.fetch_add(1, Ordering::Relaxed)
        );
        let root = parent.join(name);
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        builder.mode(0o700);
        match builder.create(&root) {
            Ok(()) => return root.canonicalize(),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::other(
        "could not allocate a unique fixture directory",
    ))
}

fn validate_existing_directory_path(path: &Path) -> io::Result<()> {
    let metadata = fs::symlink_metadata(path)?;
    if metadata.file_type().is_symlink() || !metadata.is_dir() {
        return Err(io::Error::other(format!(
            "scratch ancestor is not a real directory: {}",
            path.display()
        )));
    }
    Ok(())
}

impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.root).expect("remove this test's fixture only");
    }
}

fn assert_no_tracked_stacks(output: &Output) {
    assert!(output.status.success());
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "No tracked stacks.\n"
    );
    assert!(output.stderr.is_empty());
}

#[derive(Debug, PartialEq, Eq)]
struct NavigationSnapshot {
    head: Vec<u8>,
    reflog: Vec<u8>,
    refs: Vec<u8>,
    index: Vec<u8>,
    metadata: Vec<u8>,
    worktree_diff: Vec<u8>,
    untracked_paths: Vec<u8>,
    has_lock: bool,
}

fn get_navigation_snapshot(fixture: &Fixture, checkout: &Path) -> NavigationSnapshot {
    NavigationSnapshot {
        head: fixture
            .run_git(
                checkout,
                &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"],
            )
            .stdout,
        reflog: fs::read(checkout.join(".git/logs/HEAD")).unwrap(),
        refs: fixture.run_git(checkout, &["show-ref"]).stdout,
        index: fs::read(checkout.join(".git/index")).unwrap(),
        metadata: fs::read(checkout.join(".git/butter-stacks")).unwrap(),
        worktree_diff: fixture
            .run_git(checkout, &["diff", "--binary", "HEAD"])
            .stdout,
        untracked_paths: fixture
            .run_git(
                checkout,
                &[
                    "ls-files",
                    "--others",
                    "--exclude-standard",
                    "--full-name",
                    "-z",
                ],
            )
            .stdout,
        has_lock: checkout.join(".git/butter-stacks.lock").exists(),
    }
}

#[test]
fn ls_reports_missing_and_initialized_empty_metadata_without_writing() {
    let fixture = Fixture::new();
    let checkout = fixture.root.join("ls-empty");
    fixture.create_checkout(&checkout);

    let missing = fixture.run_butter(&checkout, &["ls"]);

    assert_no_tracked_stacks(&missing);
    assert!(!checkout.join(".git/butter-stacks").exists());
    assert!(!checkout.join(".git/butter-stacks.lock").exists());

    let initialized = fixture.run_butter(&checkout, &["init", "trunk"]);
    assert!(initialized.status.success());
    let metadata = checkout.join(".git/butter-stacks");
    let before = fs::read(&metadata).unwrap();
    let empty = fixture.run_butter(&checkout, &["ls"]);

    assert_no_tracked_stacks(&empty);
    assert_eq!(fs::read(&metadata).unwrap(), before);
}

#[test]
fn ls_renders_saved_parent_links_in_tree_order() {
    let fixture = Fixture::new();
    let checkout = fixture.root.join("ls-tree");
    fixture.create_checkout(&checkout);
    fixture.run_butter(&checkout, &["init", "trunk"]);
    fixture.run_git(
        &checkout,
        &["checkout", "--quiet", "-b", "a/group", "trunk"],
    );
    fixture.run_git(
        &checkout,
        &[
            "-c",
            "user.name=Butter Tests",
            "-c",
            "user.email=butter-tests@example.invalid",
            "commit",
            "--allow-empty",
            "--quiet",
            "-m",
            "root",
        ],
    );
    fixture.run_git(&checkout, &["checkout", "--quiet", "-b", "z/name"]);
    fixture.run_git(
        &checkout,
        &[
            "-c",
            "user.name=Butter Tests",
            "-c",
            "user.email=butter-tests@example.invalid",
            "commit",
            "--allow-empty",
            "--quiet",
            "-m",
            "middle",
        ],
    );
    fixture.run_git(&checkout, &["checkout", "--quiet", "-b", "z/leaf"]);
    fixture.run_git(
        &checkout,
        &[
            "-c",
            "user.name=Butter Tests",
            "-c",
            "user.email=butter-tests@example.invalid",
            "commit",
            "--allow-empty",
            "--quiet",
            "-m",
            "leaf",
        ],
    );
    fixture.run_git(&checkout, &["branch", "m/root", "trunk"]);
    fixture.run_git(&checkout, &["branch", "unrelated"]);
    let root = fixture.run_butter(&checkout, &["track", "m/root", "--parent", "trunk"]);
    assert!(
        root.status.success(),
        "{}",
        String::from_utf8_lossy(&root.stderr)
    );
    let leaf = fixture.run_butter(
        &checkout,
        &[
            "track", "z/leaf", "--parent", "z/name", "--parent", "a/group", "--parent", "trunk",
        ],
    );
    assert!(
        leaf.status.success(),
        "{}",
        String::from_utf8_lossy(&leaf.stderr)
    );
    let two_stacks = fixture.run_butter(&checkout, &["ls"]);
    assert!(
        two_stacks.status.success(),
        "{}",
        String::from_utf8_lossy(&two_stacks.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&two_stacks.stdout),
        "◉   z/leaf\n◯   z/name\n◯   a/group\n│ ◯ m/root\n◯─┘ trunk\n"
    );

    fixture.run_git(
        &checkout,
        &["checkout", "--quiet", "-b", "m/child", "m/root"],
    );
    fixture.run_git(
        &checkout,
        &[
            "-c",
            "user.name=Butter Tests",
            "-c",
            "user.email=butter-tests@example.invalid",
            "commit",
            "--allow-empty",
            "--quiet",
            "-m",
            "side child",
        ],
    );
    let side_child = fixture.run_butter(&checkout, &["track", "m/child", "--parent", "m/root"]);
    assert!(
        side_child.status.success(),
        "{}",
        String::from_utf8_lossy(&side_child.stderr)
    );
    fixture.run_git(&checkout, &["branch", "n/root", "trunk"]);
    let third = fixture.run_butter(&checkout, &["track", "n/root", "--parent", "trunk"]);
    assert!(
        third.status.success(),
        "{}",
        String::from_utf8_lossy(&third.stderr)
    );
    fixture.run_git(&checkout, &["checkout", "--quiet", "z/leaf"]);
    let listed = fixture.run_butter(&checkout, &["ls"]);

    assert!(
        listed.status.success(),
        "{}",
        String::from_utf8_lossy(&listed.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&listed.stdout),
        "◉     z/leaf\n◯     z/name\n◯     a/group\n│ ◯   m/child\n│ ◯   m/root\n│ │ ◯ n/root\n◯─┴─┘ trunk\n"
    );
    assert!(listed.stderr.is_empty());
    let original = listed.stdout.clone();
    let moved_parent_worktree = fixture.root.join("moved-parent-worktree");
    fixture.run_git(
        &checkout,
        &[
            "worktree",
            "add",
            "--quiet",
            moved_parent_worktree.to_str().unwrap(),
            "-b",
            "moved-parent",
            "z/name",
        ],
    );
    fixture.run_git(
        &moved_parent_worktree,
        &[
            "-c",
            "user.name=Butter Tests",
            "-c",
            "user.email=butter-tests@example.invalid",
            "commit",
            "--allow-empty",
            "--quiet",
            "-m",
            "advance unrelated parent",
        ],
    );
    fixture.run_git(
        &checkout,
        &["update-ref", "refs/heads/z/name", "refs/heads/moved-parent"],
    );
    let ancestry = fixture.run_git_output(
        &checkout,
        &["merge-base", "--is-ancestor", "z/name", "z/leaf"],
    );
    assert_eq!(ancestry.status.code(), Some(1));
    let repeated = fixture.run_butter(&checkout, &["ls"]);
    assert!(
        repeated.status.success(),
        "{}",
        String::from_utf8_lossy(&repeated.stderr)
    );
    assert_eq!(repeated.stdout, original);
}

#[test]
fn ls_long_includes_saved_range_subjects_by_branch() {
    let fixture = Fixture::new();
    let checkout = fixture.root.join("ls-long");
    fixture.create_checkout(&checkout);
    fixture.run_butter(&checkout, &["init", "trunk"]);
    let make_commit = |message: &str| {
        fixture.run_git(
            &checkout,
            &[
                "-c",
                "user.name=Butter Tests",
                "-c",
                "user.email=butter-tests@example.invalid",
                "commit",
                "--allow-empty",
                "--quiet",
                "-m",
                message,
            ],
        );
    };
    let get_full_oid = |revision: &str| {
        String::from_utf8(
            fixture
                .run_git(&checkout, &["rev-parse", "--verify", revision])
                .stdout,
        )
        .unwrap()
        .trim()
        .to_owned()
    };
    fixture.run_git(&checkout, &["checkout", "--quiet", "-b", "parent", "trunk"]);
    make_commit("parent baseline");
    let parent_baseline_oid = get_full_oid("HEAD");
    let tracked_parent = fixture.run_butter(&checkout, &["track", "parent", "--parent", "trunk"]);
    assert!(tracked_parent.status.success());

    fixture.run_git(
        &checkout,
        &["checkout", "--quiet", "-b", "feature", "parent"],
    );
    make_commit("feature subject");
    let feature_subject_oid = get_full_oid("HEAD");
    let child_owned_oid = feature_subject_oid.clone();
    fixture.run_git(&checkout, &["checkout", "--quiet", "-b", "side", "parent"]);
    make_commit("merge side commit");
    let side_commit_oid = get_full_oid("HEAD");
    fixture.run_git(&checkout, &["checkout", "--quiet", "feature"]);
    fixture.run_git(
        &checkout,
        &[
            "-c",
            "user.name=Butter Tests",
            "-c",
            "user.email=butter-tests@example.invalid",
            "merge",
            "--no-ff",
            "--quiet",
            "side",
            "-m",
            "merge side",
        ],
    );
    let merge_commit_oid = get_full_oid("HEAD");
    make_commit("printable λ");
    let printable_unicode_oid = get_full_oid("HEAD");
    fixture.run_git(
        &checkout,
        &[
            "-c",
            "user.name=Butter Tests",
            "-c",
            "user.email=butter-tests@example.invalid",
            "commit",
            "--allow-empty",
            "--quiet",
            "--allow-empty-message",
            "-m",
            "",
        ],
    );
    let empty_message_oid = get_full_oid("HEAD");
    make_commit("terminal \u{1b}[31m");
    let terminal_control_oid = get_full_oid("HEAD");
    let tracked_feature =
        fixture.run_butter(&checkout, &["track", "feature", "--parent", "parent"]);
    assert!(tracked_feature.status.success());
    fixture.run_git(
        &checkout,
        &["update-ref", "refs/heads/parent", &child_owned_oid],
    );

    fixture.run_git(
        &checkout,
        &["checkout", "--quiet", "-b", "a-empty", "trunk"],
    );
    let tracked_empty = fixture.run_butter(&checkout, &["track", "a-empty", "--parent", "trunk"]);
    assert!(tracked_empty.status.success());
    fixture.run_git(
        &checkout,
        &["checkout", "--quiet", "-b", "z-later", "trunk"],
    );
    make_commit("later lane subject");
    let later_lane_oid = get_full_oid("HEAD");
    let tracked_later = fixture.run_butter(&checkout, &["track", "z-later", "--parent", "trunk"]);
    assert!(tracked_later.status.success());
    fixture.run_git(&checkout, &["checkout", "--quiet", "trunk"]);
    make_commit("trunk-only subject");
    fixture.run_git(&checkout, &["checkout", "--quiet", "-b", "unrelated"]);
    make_commit("unrelated subject");
    fixture.run_git(&checkout, &["checkout", "--quiet", "feature"]);

    let get_abbreviated_oid = |oid: &str| {
        String::from_utf8(
            fixture
                .run_git(&checkout, &["show", "-s", "--format=%h", oid])
                .stdout,
        )
        .unwrap()
        .trim()
        .to_owned()
    };
    let parent_baseline_abbrev = get_abbreviated_oid(&parent_baseline_oid);
    let feature_subject_abbrev = get_abbreviated_oid(&feature_subject_oid);
    let side_commit_abbrev = get_abbreviated_oid(&side_commit_oid);
    let merge_commit_abbrev = get_abbreviated_oid(&merge_commit_oid);
    let printable_unicode_abbrev = get_abbreviated_oid(&printable_unicode_oid);
    let empty_message_abbrev = get_abbreviated_oid(&empty_message_oid);
    let terminal_control_abbrev = get_abbreviated_oid(&terminal_control_oid);
    let later_lane_abbrev = get_abbreviated_oid(&later_lane_oid);

    let compact = fixture.run_butter(&checkout, &["ls"]);
    let explicit_long = fixture.run_butter(&checkout, &["ls", "--long"]);

    assert!(
        compact.status.success(),
        "{}",
        String::from_utf8_lossy(&compact.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&compact.stdout),
        "◯     a-empty\n│ ◉   feature\n│ ◯   parent\n│ │ ◯ z-later\n◯─┴─┘ trunk\n"
    );
    assert!(
        explicit_long.status.success(),
        "{}",
        String::from_utf8_lossy(&explicit_long.stderr)
    );
    let listing = String::from_utf8_lossy(&explicit_long.stdout);
    let fixed_output = format!(
        "◯     a-empty\n\
         │ ◉   feature\n\
         │ │   {terminal_control_abbrev} terminal \\u{{1b}}[31m\n\
         │ │   {empty_message_abbrev}\n\
         │ │   {printable_unicode_abbrev} printable λ\n\
         │ │   {merge_commit_abbrev} merge side\n"
    );
    let side_before_feature = format!(
        "│ │   {side_commit_abbrev} merge side commit\n\
         │ │   {feature_subject_abbrev} feature subject\n"
    );
    let feature_before_side = format!(
        "│ │   {feature_subject_abbrev} feature subject\n\
         │ │   {side_commit_abbrev} merge side commit\n"
    );
    let fixed_output_suffix = format!(
        "│ ◯   parent\n\
         │ │   {feature_subject_abbrev} feature subject\n\
         │ │   {parent_baseline_abbrev} parent baseline\n\
         │ │ ◯ z-later\n\
         │ │ │ {later_lane_abbrev} later lane subject\n\
         ◯─┴─┘ trunk\n"
    );
    assert!(
        listing == format!("{fixed_output}{side_before_feature}{fixed_output_suffix}")
            || listing == format!("{fixed_output}{feature_before_side}{fixed_output_suffix}"),
        "{listing}"
    );
    assert!(!explicit_long.stdout.contains(&0x1b));
    assert_eq!(String::from_utf8_lossy(&compact.stdout).lines().count(), 5);
}

#[test]
fn ls_long_single_stack_commit_detail_keeps_owning_lane_rail() {
    let fixture = Fixture::new();
    let checkout = fixture.root.join("ls-long-single-stack");
    fixture.create_checkout(&checkout);
    fixture.run_butter(&checkout, &["init", "trunk"]);
    fixture.run_git(&checkout, &["checkout", "--quiet", "-b", "topic", "trunk"]);
    commit_empty(&fixture, &checkout, "single stack subject");
    let abbreviated_oid = String::from_utf8(
        fixture
            .run_git(&checkout, &["show", "-s", "--format=%h", "HEAD"])
            .stdout,
    )
    .unwrap()
    .trim()
    .to_owned();
    let tracked = fixture.run_butter(&checkout, &["track", "topic", "--parent", "trunk"]);
    assert!(tracked.status.success());

    let compact = fixture.run_butter(&checkout, &["ls"]);
    let expanded = fixture.run_butter(&checkout, &["ls", "-l"]);
    let expanded_long_arg = fixture.run_butter(&checkout, &["ls", "--long"]);

    assert!(compact.status.success());
    assert_eq!(
        String::from_utf8_lossy(&compact.stdout),
        "◉ topic\n◯ trunk\n"
    );
    assert!(expanded.status.success());
    assert_eq!(
        String::from_utf8_lossy(&expanded.stdout),
        format!("◉ topic\n│ {abbreviated_oid} single stack subject\n◯ trunk\n")
    );
    assert!(expanded_long_arg.status.success());
    assert_eq!(expanded_long_arg.stdout, expanded.stdout);
}

#[cfg(unix)]
#[test]
fn ls_long_history_failure_is_atomic_and_compact_never_runs_history() {
    let fixture = Fixture::new();
    let checkout = fixture.root.join("ls-history-failure");
    fixture.create_checkout(&checkout);
    fixture.run_butter(&checkout, &["init", "trunk"]);

    for branch in ["alpha", "zulu"] {
        fixture.run_git(&checkout, &["checkout", "--quiet", "-b", branch, "trunk"]);
        fixture.run_git(
            &checkout,
            &[
                "-c",
                "user.name=Butter Tests",
                "-c",
                "user.email=butter-tests@example.invalid",
                "commit",
                "--allow-empty",
                "--quiet",
                "-m",
                "branch history",
            ],
        );
        let tracked = fixture.run_butter(&checkout, &["track", branch, "--parent", "trunk"]);
        assert!(
            tracked.status.success(),
            "{}",
            String::from_utf8_lossy(&tracked.stderr)
        );
    }
    fixture.run_git(&checkout, &["checkout", "--quiet", "trunk"]);

    let shim_dir = fixture.root.join("history-git");
    fs::create_dir(&shim_dir).unwrap();
    let real_git = Command::new("which")
        .arg("git")
        .output()
        .expect("find fixture Git");
    assert!(real_git.status.success());
    let real_git = String::from_utf8(real_git.stdout)
        .unwrap()
        .trim()
        .to_owned();
    let invocations = fixture.root.join("git-invocations");
    let shim = shim_dir.join("git");
    let script = format!(
        "#!/bin/sh\n\
         printf '%s\\n' \"$*\" >> {invocations}\n\
         case \"$*\" in\n\
           *'--no-pager log '*refs/heads/zulu*) printf 'history failed \\033[31m\\n' >&2; exit 1 ;;\n\
         esac\n\
         exec {real_git} \"$@\"\n",
        invocations = shell_quote(invocations.as_os_str()),
        real_git = shell_quote(OsStr::new(&real_git)),
    );
    let write_shim = Command::new("/bin/sh")
        .args(["-c", "printf '%s' \"$1\" > \"$2\"", "sh"])
        .arg(script)
        .arg(&shim)
        .output()
        .unwrap();
    assert!(
        write_shim.status.success(),
        "could not write Git shim: {}",
        String::from_utf8_lossy(&write_shim.stderr)
    );
    let mut permissions = fs::metadata(&shim).unwrap().permissions();
    permissions.set_mode(0o700);
    fs::set_permissions(&shim, permissions).unwrap();

    let compact = fixture.run_butter_with_path(&checkout, &["ls"], shim_dir.as_os_str());
    let compact_calls = fs::read_to_string(&invocations).unwrap();
    assert!(
        compact.status.success(),
        "{}",
        String::from_utf8_lossy(&compact.stderr)
    );
    assert!(
        !compact_calls
            .lines()
            .any(|line| line.split_whitespace().any(|argument| argument == "log")),
        "{compact_calls}"
    );

    fs::write(&invocations, "").unwrap();
    let expanded = fixture.run_butter_with_path(&checkout, &["ls", "--long"], shim_dir.as_os_str());
    let expanded_calls = fs::read_to_string(&invocations).unwrap();
    let diagnostic = String::from_utf8_lossy(&expanded.stderr);
    assert!(!expanded.status.success());
    assert!(expanded.stdout.is_empty());
    assert!(diagnostic.contains("zulu"), "{diagnostic}");
    assert!(diagnostic.contains(r"\u{1b}[31m"), "{diagnostic}");
    assert!(!expanded.stderr.contains(&0x1b));
    assert!(
        expanded_calls
            .lines()
            .any(|line| line.contains("--no-pager log")),
        "{expanded_calls}"
    );
}

#[cfg(unix)]
#[test]
fn ls_long_rejects_malformed_successful_history_output_without_partial_output() {
    let fixture = Fixture::new();
    let checkout = fixture.root.join("ls-malformed-history");
    fixture.create_checkout(&checkout);
    fixture.run_butter(&checkout, &["init", "trunk"]);

    for branch in ["alpha", "zulu"] {
        fixture.run_git(&checkout, &["checkout", "--quiet", "-b", branch, "trunk"]);
        fixture.run_git(
            &checkout,
            &[
                "-c",
                "user.name=Butter Tests",
                "-c",
                "user.email=butter-tests@example.invalid",
                "commit",
                "--allow-empty",
                "--quiet",
                "-m",
                "valid earlier history",
            ],
        );
        let tracked = fixture.run_butter(&checkout, &["track", branch, "--parent", "trunk"]);
        assert!(
            tracked.status.success(),
            "{}",
            String::from_utf8_lossy(&tracked.stderr)
        );
    }
    fixture.run_git(&checkout, &["checkout", "--quiet", "trunk"]);

    let shim_dir = fixture.root.join("malformed-history-git");
    fs::create_dir(&shim_dir).unwrap();
    let real_git = Command::new("which")
        .arg("git")
        .output()
        .expect("find fixture Git");
    assert!(real_git.status.success());
    let real_git = String::from_utf8(real_git.stdout)
        .unwrap()
        .trim()
        .to_owned();
    let invocations = fixture.root.join("malformed-git-invocations");
    let shim = shim_dir.join("git");
    let script = format!(
        "#!/bin/sh\n\
         printf '%s\\n' \"$*\" >> {invocations}\n\
         case \"$*\" in\n\
           *'--no-pager log '*refs/heads/zulu*) printf 'ab\\0331cd\\tsubject\\0'; exit 0 ;;\n\
         esac\n\
         exec {real_git} \"$@\"\n",
        invocations = shell_quote(invocations.as_os_str()),
        real_git = shell_quote(OsStr::new(&real_git)),
    );
    let write_shim = Command::new("/bin/sh")
        .args(["-c", "printf '%s' \"$1\" > \"$2\"", "sh"])
        .arg(script)
        .arg(&shim)
        .output()
        .unwrap();
    assert!(
        write_shim.status.success(),
        "could not write Git shim: {}",
        String::from_utf8_lossy(&write_shim.stderr)
    );
    let mut permissions = fs::metadata(&shim).unwrap().permissions();
    permissions.set_mode(0o700);
    fs::set_permissions(&shim, permissions).unwrap();

    let output = fixture.run_butter_with_path(&checkout, &["ls", "--long"], shim_dir.as_os_str());
    let calls = fs::read_to_string(&invocations).unwrap();
    let alpha_log = calls
        .lines()
        .position(|line| line.contains("--no-pager log") && line.contains("refs/heads/alpha"))
        .expect("valid earlier branch history lookup was recorded");
    let zulu_log = calls
        .lines()
        .position(|line| line.contains("--no-pager log") && line.contains("refs/heads/zulu"))
        .expect("malformed later branch history lookup was recorded");
    let diagnostic = String::from_utf8_lossy(&output.stderr);

    assert!(alpha_log < zulu_log, "{calls}");
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    assert!(diagnostic.contains("zulu"), "{diagnostic}");
    assert!(!output.stderr.contains(&0x1b));
    assert!(!diagnostic.contains("ab"));
}

#[test]
fn ls_marks_only_the_attached_branch_in_each_worktree() {
    let fixture = Fixture::new();
    let checkout = fixture.root.join("ls-worktrees");
    fixture.create_checkout(&checkout);
    fixture.run_butter(&checkout, &["init", "trunk"]);
    fixture.run_git(&checkout, &["branch", "topic"]);
    fixture.run_git(&checkout, &["checkout", "--quiet", "topic"]);
    fixture.run_git(
        &checkout,
        &[
            "-c",
            "user.name=Butter Tests",
            "-c",
            "user.email=butter-tests@example.invalid",
            "commit",
            "--allow-empty",
            "--quiet",
            "-m",
            "topic",
        ],
    );
    let tracked = fixture.run_butter(&checkout, &["track", "topic", "--parent", "trunk"]);
    assert!(
        tracked.status.success(),
        "{}",
        String::from_utf8_lossy(&tracked.stderr)
    );
    fixture.run_git(&checkout, &["checkout", "--quiet", "-b", "topic-tip"]);
    fixture.run_git(
        &checkout,
        &[
            "-c",
            "user.name=Butter Tests",
            "-c",
            "user.email=butter-tests@example.invalid",
            "commit",
            "--allow-empty",
            "--quiet",
            "-m",
            "topic tip",
        ],
    );
    let tracked_tip = fixture.run_butter(&checkout, &["track", "topic-tip", "--parent", "topic"]);
    assert!(
        tracked_tip.status.success(),
        "{}",
        String::from_utf8_lossy(&tracked_tip.stderr)
    );
    let topic_oid = String::from_utf8(fixture.run_git(&checkout, &["rev-parse", "topic"]).stdout)
        .unwrap()
        .trim()
        .to_owned();
    let linked = fixture.root.join("ls-linked");
    fixture.run_git(&checkout, &["checkout", "--quiet", "trunk"]);
    fixture.run_git(
        &checkout,
        &[
            "worktree",
            "add",
            "--quiet",
            linked.to_str().unwrap(),
            "topic",
        ],
    );
    fixture.run_git(&checkout, &["checkout", "--quiet", "trunk"]);

    let main_output = fixture.run_butter(&checkout, &["ls"]);
    let linked_output = fixture.run_butter(&linked, &["ls"]);
    assert_eq!(
        String::from_utf8_lossy(&main_output.stdout),
        "◯ topic-tip\n◯ topic\n◉ trunk\n"
    );
    assert_eq!(
        String::from_utf8_lossy(&linked_output.stdout),
        "◯ topic-tip\n◉ topic\n◯ trunk\n"
    );

    fixture.run_git(&checkout, &["checkout", "--detach", "--quiet", &topic_oid]);
    let detached = fixture.run_butter(&checkout, &["ls"]);
    assert_eq!(
        String::from_utf8_lossy(&detached.stdout),
        "◯ topic-tip\n◯ topic\n◯ trunk\n"
    );
    fixture.run_git(&checkout, &["checkout", "--quiet", "trunk"]);
    fixture.run_git(&checkout, &["branch", "untracked"]);
    fixture.run_git(&checkout, &["checkout", "--quiet", "untracked"]);
    let untracked = fixture.run_butter(&checkout, &["ls"]);
    assert_eq!(
        String::from_utf8_lossy(&untracked.stdout),
        "◯ topic-tip\n◯ topic\n◯ trunk\n"
    );
    let unicode_untracked = "topic\u{2003}".to_owned();
    fixture.run_git(&checkout, &["branch", &unicode_untracked, &topic_oid]);
    fixture.run_git(&checkout, &["checkout", "--quiet", &unicode_untracked]);
    let unicode_head = fixture.run_butter(&checkout, &["ls"]);
    assert_eq!(
        String::from_utf8_lossy(&unicode_head.stdout),
        "◯ topic-tip\n◯ topic\n◯ trunk\n"
    );
}

#[test]
fn ls_rejects_unreadable_metadata_without_partial_output() {
    let fixture = Fixture::new();
    let checkout = fixture.root.join("ls-unreadable");
    fixture.create_checkout(&checkout);
    let initialized = fixture.run_butter(&checkout, &["init", "trunk"]);
    assert!(initialized.status.success());
    let metadata = checkout.join(".git/butter-stacks");
    fs::remove_file(&metadata).unwrap();
    fs::create_dir(&metadata).unwrap();

    let output = fixture.run_butter(&checkout, &["ls"]);

    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("could not read tracked stacks metadata")
    );
    assert!(metadata.is_dir());
}

#[test]
fn ls_rejects_cycles_and_missing_saved_refs_without_partial_output() {
    let fixture = Fixture::new();
    let checkout = fixture.root.join("ls-invalid-state");
    fixture.create_checkout(&checkout);
    fixture.run_git(&checkout, &["branch", "alpha"]);
    fixture.run_git(&checkout, &["branch", "beta"]);
    let initialized = fixture.run_butter(&checkout, &["init", "trunk"]);
    assert!(initialized.status.success());
    let trunk_oid = String::from_utf8(fixture.run_git(&checkout, &["rev-parse", "trunk"]).stdout)
        .unwrap()
        .trim()
        .to_owned();
    let metadata = checkout.join(".git/butter-stacks");
    let cycle = format!(
        "butter-stacks-v0\nrefs/heads/trunk\nrefs/heads/alpha\trefs/heads/beta\t{trunk_oid}\nrefs/heads/beta\trefs/heads/alpha\t{trunk_oid}\n"
    );
    fs::write(&metadata, &cycle).unwrap();

    let rejected = fixture.run_butter(&checkout, &["ls"]);

    assert!(!rejected.status.success());
    assert!(rejected.stdout.is_empty());
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("cycle"));
    assert_eq!(fs::read(&metadata).unwrap(), cycle.as_bytes());

    fixture.run_git(&checkout, &["branch", "-m", "alpha", "renamed"]);
    let renamed = fixture.run_butter(&checkout, &["ls"]);
    assert!(!renamed.status.success());
    assert!(renamed.stdout.is_empty());
    assert!(String::from_utf8_lossy(&renamed.stderr).contains("  - cycle in graph"));
    assert_eq!(fs::read(&metadata).unwrap(), cycle.as_bytes());
}

#[test]
fn ls_reports_an_unreachable_saved_cutoff_without_writing() {
    let fixture = Fixture::new();
    let checkout = fixture.root.join("ls-stale-cutoff");
    fixture.create_checkout(&checkout);
    fixture.run_git(&checkout, &["branch", "topic"]);
    fixture.run_git(&checkout, &["checkout", "--orphan", "unrelated"]);
    fixture.run_git(
        &checkout,
        &[
            "-c",
            "user.name=Butter Tests",
            "-c",
            "user.email=butter-tests@example.invalid",
            "commit",
            "--allow-empty",
            "--quiet",
            "-m",
            "unrelated cutoff",
        ],
    );
    let cutoff = String::from_utf8(fixture.run_git(&checkout, &["rev-parse", "HEAD"]).stdout)
        .unwrap()
        .trim()
        .to_owned();
    fixture.run_git(&checkout, &["checkout", "--quiet", "trunk"]);
    let initialized = fixture.run_butter(&checkout, &["init", "trunk"]);
    assert!(initialized.status.success());
    let metadata = checkout.join(".git/butter-stacks");
    let invalid = format!(
        "butter-stacks-v0\nrefs/heads/trunk\nrefs/heads/topic\trefs/heads/trunk\t{cutoff}\n"
    );
    fs::write(&metadata, &invalid).unwrap();

    let rejected = fixture.run_butter(&checkout, &["ls"]);

    assert!(!rejected.status.success());
    assert!(String::from_utf8_lossy(&rejected.stdout).contains("topic"));
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("stale tracked stacks metadata"));
    assert_eq!(fs::read(&metadata).unwrap(), invalid.as_bytes());
}

#[test]
fn ls_preserves_metadata_git_state_dirty_files_and_existing_lock() {
    let fixture = Fixture::new();
    let checkout = fixture.root.join("ls-read-only");
    fixture.create_checkout(&checkout);
    fixture.run_butter(&checkout, &["init", "trunk"]);
    fixture.run_git(&checkout, &["branch", "topic"]);
    fixture.run_git(&checkout, &["checkout", "--quiet", "topic"]);
    fixture.run_git(
        &checkout,
        &[
            "-c",
            "user.name=Butter Tests",
            "-c",
            "user.email=butter-tests@example.invalid",
            "commit",
            "--allow-empty",
            "--quiet",
            "-m",
            "read-only branch commit",
        ],
    );
    fixture.run_git(&checkout, &["checkout", "--quiet", "trunk"]);
    let tracked = fixture.run_butter(&checkout, &["track", "topic", "--parent", "trunk"]);
    assert!(
        tracked.status.success(),
        "{}",
        String::from_utf8_lossy(&tracked.stderr)
    );
    let metadata = checkout.join(".git/butter-stacks");
    let metadata_before = fs::read(&metadata).unwrap();
    let lock = checkout.join(".git/butter-stacks.lock");
    fs::create_dir(&lock).unwrap();
    let lock_sentinel = lock.join("sentinel");
    fs::write(&lock_sentinel, "existing lock\n").unwrap();
    let index_before = fs::read(checkout.join(".git/index")).unwrap();
    let refs_before = fixture.run_git(&checkout, &["show-ref"]).stdout;
    let head_before = fixture
        .run_git(&checkout, &["symbolic-ref", "--quiet", "HEAD"])
        .stdout;
    let dirty = checkout.join("dirty.txt");
    fs::write(&dirty, "dirty\n").unwrap();

    let output = fixture.run_butter(&checkout, &["ls"]);
    let long_output = fixture.run_butter(&checkout, &["ls", "--long"]);

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        long_output.status.success(),
        "{}",
        String::from_utf8_lossy(&long_output.stderr)
    );
    assert!(!String::from_utf8_lossy(&output.stdout).contains("read-only branch commit"));
    assert!(String::from_utf8_lossy(&long_output.stdout).contains("read-only branch commit"));
    assert_eq!(fs::read(&metadata).unwrap(), metadata_before);
    assert!(lock.is_dir());
    assert_eq!(fs::read(&lock_sentinel).unwrap(), b"existing lock\n");
    assert_eq!(fs::read(checkout.join(".git/index")).unwrap(), index_before);
    assert_eq!(
        fixture.run_git(&checkout, &["show-ref"]).stdout,
        refs_before
    );
    assert_eq!(
        fixture
            .run_git(&checkout, &["symbolic-ref", "--quiet", "HEAD"])
            .stdout,
        head_before
    );
    assert_eq!(fs::read(&dirty).unwrap(), b"dirty\n");
}

#[test]
fn help_and_version_work_without_git() {
    let fixture = Fixture::new();
    let help = fixture.run_butter_without_git(&fixture.root, &["help", "--all"]);
    assert!(help.status.success());
    let help_text = String::from_utf8_lossy(&help.stdout);
    assert!(help_text.starts_with("Usage: bs <COMMAND>\n"));
    assert!(help_text.contains("ls"));
    assert!(help_text.contains("init [<local-trunk>]"));
    assert!(help_text.contains("track [<branch>]"));
    assert!(help_text.contains("--version"));

    let version = fixture.run_butter_without_git(&fixture.root, &["--version"]);
    assert!(version.status.success());
    assert_eq!(
        String::from_utf8_lossy(&version.stdout),
        format!("bs {}\n", env!("CARGO_PKG_VERSION"))
    );
}

#[test]
fn nav_moves_between_saved_stack_positions() {
    let fixture = Fixture::new();
    let checkout = fixture.root.join("nav-moves");
    fixture.create_checkout(&checkout);
    fixture.run_git(&checkout, &["branch", "middle"]);
    fixture.run_git(&checkout, &["checkout", "--quiet", "middle"]);
    fixture.run_git(
        &checkout,
        &[
            "-c",
            "user.name=Butter Tests",
            "-c",
            "user.email=butter-tests@example.invalid",
            "commit",
            "--allow-empty",
            "--quiet",
            "-m",
            "middle",
        ],
    );
    fixture.run_git(&checkout, &["branch", "leaf"]);
    fixture.run_git(&checkout, &["checkout", "--quiet", "leaf"]);
    fixture.run_git(
        &checkout,
        &[
            "-c",
            "user.name=Butter Tests",
            "-c",
            "user.email=butter-tests@example.invalid",
            "commit",
            "--allow-empty",
            "--quiet",
            "-m",
            "leaf",
        ],
    );
    fixture.run_butter(&checkout, &["init", "trunk"]);
    let tracked = fixture.run_butter(
        &checkout,
        &["track", "leaf", "--parent", "middle", "--parent", "trunk"],
    );
    assert!(
        tracked.status.success(),
        "{}",
        String::from_utf8_lossy(&tracked.stderr)
    );

    let bottom = fixture.run_butter(&checkout, &["bottom"]);
    assert!(
        bottom.status.success(),
        "{}",
        String::from_utf8_lossy(&bottom.stderr)
    );
    assert_eq!(
        fixture
            .run_git(
                &checkout,
                &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"]
            )
            .stdout,
        b"refs/heads/middle\n"
    );
    let top = fixture.run_butter(&checkout, &["top"]);
    assert!(
        top.status.success(),
        "{}",
        String::from_utf8_lossy(&top.stderr)
    );
    assert_eq!(
        fixture
            .run_git(
                &checkout,
                &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"]
            )
            .stdout,
        b"refs/heads/leaf\n"
    );
    let down = fixture.run_butter(&checkout, &["down"]);
    assert!(
        down.status.success(),
        "{}",
        String::from_utf8_lossy(&down.stderr)
    );
    assert_eq!(
        fixture
            .run_git(
                &checkout,
                &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"]
            )
            .stdout,
        b"refs/heads/middle\n"
    );
    let up = fixture.run_butter(&checkout, &["up"]);
    assert!(
        up.status.success(),
        "{}",
        String::from_utf8_lossy(&up.stderr)
    );
    assert_eq!(
        fixture
            .run_git(
                &checkout,
                &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"]
            )
            .stdout,
        b"refs/heads/leaf\n"
    );
}

#[test]
fn nav_moves_use_saved_stack_identity_and_skip_occupied_intermediate_branches() {
    let fixture = Fixture::new();
    let checkout = fixture.root.join("nav-two-stacks");
    fixture.create_checkout(&checkout);
    fs::write(checkout.join("collision.txt"), "tag bytes\n").unwrap();
    fixture.run_git(&checkout, &["add", "collision.txt"]);
    commit_empty(&fixture, &checkout, "tag content");
    fixture.run_butter(&checkout, &["init", "trunk"]);

    fixture.run_git(&checkout, &["checkout", "--quiet", "-b", "a/root", "trunk"]);
    fs::write(checkout.join("collision.txt"), "source bytes\n").unwrap();
    fixture.run_git(&checkout, &["add", "collision.txt"]);
    commit_empty(&fixture, &checkout, "a root");
    fixture.run_git(&checkout, &["checkout", "--quiet", "-b", "a/middle"]);
    commit_empty(&fixture, &checkout, "a middle");
    fixture.run_git(&checkout, &["checkout", "--quiet", "-b", "a/tip"]);
    fs::write(checkout.join("collision.txt"), "branch bytes\n").unwrap();
    fixture.run_git(&checkout, &["add", "collision.txt"]);
    commit_empty(&fixture, &checkout, "a tip");

    fixture.run_git(&checkout, &["checkout", "--quiet", "-b", "z/root", "trunk"]);
    commit_empty(&fixture, &checkout, "z root");
    fixture.run_git(&checkout, &["checkout", "--quiet", "-b", "z/tip"]);
    commit_empty(&fixture, &checkout, "z tip");
    fixture.run_git(&checkout, &["checkout", "--quiet", "trunk"]);
    fixture.run_git(
        &checkout,
        &[
            "-c",
            "user.name=Butter Tests",
            "-c",
            "user.email=butter-tests@example.invalid",
            "tag",
            "a/tip",
            "trunk",
        ],
    );
    fixture.run_git(&checkout, &["checkout", "--quiet", "a/tip"]);
    assert!(
        fixture
            .run_butter(
                &checkout,
                &[
                    "track", "a/tip", "--parent", "a/middle", "--parent", "a/root", "--parent",
                    "trunk",
                ],
            )
            .status
            .success()
    );
    fixture.run_git(&checkout, &["branch", "untracked/root", "trunk"]);
    assert!(
        fixture
            .run_butter(
                &checkout,
                &["track", "z/tip", "--parent", "z/root", "--parent", "trunk",],
            )
            .status
            .success()
    );

    let intermediate = fixture.root.join("occupied-intermediate");
    fixture.run_git(
        &checkout,
        &[
            "worktree",
            "add",
            "--quiet",
            intermediate.to_str().unwrap(),
            "a/middle",
        ],
    );
    commit_empty(
        &fixture,
        &intermediate,
        "advance saved parent after tracking",
    );
    fixture.run_git(&checkout, &["checkout", "--quiet", "a/root"]);
    let metadata = fs::read(checkout.join(".git/butter-stacks")).unwrap();
    let refs_before = fixture.run_git(&checkout, &["show-ref"]).stdout;
    assert_eq!(
        fs::read(checkout.join("collision.txt")).unwrap(),
        b"source bytes\n"
    );
    let tip = fixture
        .run_git(&checkout, &["rev-parse", "refs/heads/a/tip"])
        .stdout;

    let top = fixture.run_butter(&checkout, &["top"]);

    assert!(
        top.status.success(),
        "{}",
        String::from_utf8_lossy(&top.stderr)
    );
    assert_eq!(
        fixture
            .run_git(
                &checkout,
                &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"]
            )
            .stdout,
        b"refs/heads/a/tip\n"
    );
    assert_eq!(
        fixture.run_git(&checkout, &["rev-parse", "HEAD"]).stdout,
        tip
    );
    assert_eq!(
        fs::read(checkout.join("collision.txt")).unwrap(),
        b"branch bytes\n"
    );
    let bottom = fixture.run_butter(&checkout, &["bottom"]);
    assert!(
        bottom.status.success(),
        "{}",
        String::from_utf8_lossy(&bottom.stderr)
    );
    assert_eq!(
        fixture
            .run_git(
                &checkout,
                &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"]
            )
            .stdout,
        b"refs/heads/a/root\n"
    );
    fixture.run_git(&checkout, &["checkout", "--quiet", "trunk"]);
    let trunk_head = fixture
        .run_git(
            &checkout,
            &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"],
        )
        .stdout;
    for (command, expected) in [
        ("up", "refs/heads/z/root"),
        ("bottom", "refs/heads/z/root"),
        ("top", "refs/heads/z/tip"),
    ] {
        let selected = fixture.run_butter(&checkout, &[command, "--stack", "z/root"]);
        assert!(
            selected.status.success(),
            "{command}: {}",
            String::from_utf8_lossy(&selected.stderr)
        );
        assert_eq!(
            fixture
                .run_git(
                    &checkout,
                    &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"]
                )
                .stdout,
            format!("{expected}\n").as_bytes()
        );
        assert_eq!(
            fs::read(checkout.join(".git/butter-stacks")).unwrap(),
            metadata
        );
        assert_eq!(
            fixture.run_git(&checkout, &["show-ref"]).stdout,
            refs_before
        );
        fixture.run_git(&checkout, &["checkout", "--quiet", "trunk"]);
    }
    let multi_root_snapshot = get_navigation_snapshot(&fixture, &checkout);
    for root in [
        "missing",
        "Z/root",
        "refs/heads/z/root",
        "untracked/root",
        "z/tip",
        "trunk",
    ] {
        let rejected = fixture.run_butter(&checkout, &["up", "--stack", root]);
        assert!(!rejected.status.success(), "{root}");
        assert_eq!(
            get_navigation_snapshot(&fixture, &checkout),
            multi_root_snapshot,
            "{root}"
        );
    }
    fixture.run_git(&checkout, &["checkout", "--quiet", "a/root"]);
    let off_trunk_snapshot = get_navigation_snapshot(&fixture, &checkout);
    let off_trunk = fixture.run_butter(&checkout, &["top", "--stack", "z/root"]);
    assert!(!off_trunk.status.success());
    assert_eq!(
        get_navigation_snapshot(&fixture, &checkout),
        off_trunk_snapshot
    );
    fixture.run_git(&checkout, &["checkout", "--quiet", "trunk"]);
    let trunk_reflog_before_ambiguity = fs::read(checkout.join(".git/logs/HEAD")).unwrap();
    let trunk_snapshot = get_navigation_snapshot(&fixture, &checkout);
    for command in ["up", "top", "bottom"] {
        let ambiguous = fixture.run_butter(&checkout, &[command]);
        assert!(!ambiguous.status.success(), "{command}");
        let diagnostic = String::from_utf8_lossy(&ambiguous.stderr);
        assert!(diagnostic.contains("a/root"), "{diagnostic}");
        assert!(diagnostic.contains("z/root"), "{diagnostic}");
        assert!(diagnostic.find("a/root").unwrap() < diagnostic.find("z/root").unwrap());
        assert_eq!(
            fs::read(checkout.join(".git/logs/HEAD")).unwrap(),
            trunk_reflog_before_ambiguity
        );
        assert_eq!(get_navigation_snapshot(&fixture, &checkout), trunk_snapshot);
        assert!(
            diagnostic.contains(&format!("bs {command} --stack")),
            "{diagnostic}"
        );
        assert!(diagnostic.contains("bs ls"), "{diagnostic}");
        assert_eq!(
            fixture
                .run_git(
                    &checkout,
                    &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"]
                )
                .stdout,
            trunk_head
        );
    }
    let trunk_reflog = fs::read(checkout.join(".git/logs/HEAD")).unwrap();
    let trunk_down = fixture.run_butter(&checkout, &["down"]);
    assert!(trunk_down.status.success());
    assert_eq!(
        fixture
            .run_git(
                &checkout,
                &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"]
            )
            .stdout,
        trunk_head
    );
    assert_eq!(
        fs::read(checkout.join(".git/logs/HEAD")).unwrap(),
        trunk_reflog
    );
    assert_eq!(
        fixture.run_git(&checkout, &["show-ref"]).stdout,
        refs_before
    );
    assert_eq!(
        fs::read(checkout.join(".git/butter-stacks")).unwrap(),
        metadata
    );
    assert!(!checkout.join(".git/butter-stacks.lock").exists());
    assert_eq!(
        fixture
            .run_git(
                &intermediate,
                &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"]
            )
            .stdout,
        b"refs/heads/a/middle\n"
    );
}

fn commit_empty(fixture: &Fixture, checkout: &Path, message: &str) {
    fixture.run_git(
        checkout,
        &[
            "-c",
            "user.name=Butter Tests",
            "-c",
            "user.email=butter-tests@example.invalid",
            "commit",
            "--allow-empty",
            "--quiet",
            "-m",
            message,
        ],
    );
}

#[test]
fn nav_help_lists_commands_without_git() {
    let fixture = Fixture::new();
    let help = fixture.run_butter_without_git(&fixture.root, &["help", "--all"]);
    assert!(help.status.success());
    let text = String::from_utf8_lossy(&help.stdout);
    for command in ["up", "down", "top", "bottom"] {
        assert!(text.contains(command));
    }
    assert!(text.contains("--stack <root-branch>"));
    let extra = fixture.run_butter_without_git(&fixture.root, &["up", "extra"]);
    assert!(!extra.status.success());
    assert!(String::from_utf8_lossy(&extra.stderr).contains("unknown command"));
}

#[cfg(unix)]
#[test]
fn nav_stack_git_boundary_records_exactly_one_version_check_for_valid_calls() {
    let fixture = Fixture::new();
    let bin = fixture.root.join("fake-bin");
    let log = bin.join("git-invocations");
    fs::create_dir(&bin).unwrap();
    let script = "#!/bin/sh\nprintf '%s\\n' \"$*\" >> \"${0%/*}/git-invocations\" || exit 90\nif [ \"$1\" = --version ]; then echo 'git version 2.56.1'; exit 0; fi\nexit 1\n";
    let written = Command::new("sh")
        .args(["-c", "printf '%s' \"$1\" > \"$2\" && chmod 700 \"$2\""])
        .arg("write-git-shim")
        .arg(script)
        .arg(bin.join("git"))
        .status()
        .unwrap();
    assert!(written.success());

    let malformed = [
        vec!["up", "--stack"],
        vec!["up", "--stack", ""],
        vec!["up", "--stack", "--help"],
        vec!["up", "--stack", "topic", "extra"],
        vec!["up", "--stack", "topic", "--stack", "other"],
        vec!["up", "--unknown"],
        vec!["down", "--stack", "topic"],
        vec!["down", "extra"],
    ];
    for args in malformed {
        let output = fixture.run_butter_with_path(&fixture.root, &args, bin.as_os_str());
        assert!(!output.status.success(), "{args:?}");
    }
    for args in [
        vec!["--help"],
        vec!["up", "--help"],
        vec!["top", "-h"],
        vec!["bottom", "--help"],
    ] {
        let output = fixture.run_butter_with_path(&fixture.root, &args, bin.as_os_str());
        assert!(output.status.success(), "{args:?}");
        if args != ["--help"] {
            assert!(
                String::from_utf8_lossy(&output.stdout).contains("<root-branch>"),
                "{args:?}"
            );
        }
    }
    let down_error =
        fixture.run_butter_with_path(&fixture.root, &["down", "extra"], bin.as_os_str());
    assert!(!String::from_utf8_lossy(&down_error.stderr).contains("--stack"));
    assert!(
        !log.exists(),
        "unexpected Git calls: {}",
        fs::read_to_string(&log).unwrap_or_default()
    );

    for args in [
        vec!["up"],
        vec!["down"],
        vec!["top"],
        vec!["bottom"],
        vec!["up", "--stack", "topic"],
        vec!["top", "--stack", "topic"],
        vec!["bottom", "--stack", "topic"],
    ] {
        let _ = fixture.run_butter_with_path(&fixture.root, &args, bin.as_os_str());
    }
    let invocations = fs::read_to_string(log).unwrap();
    let expected = ["--version", "rev-parse --is-inside-work-tree"];
    let lines: Vec<_> = invocations.lines().collect();
    assert_eq!(lines.len(), 14);
    for pair in lines.chunks(2) {
        assert_eq!(pair, expected);
    }
}

#[test]
fn nav_boundaries_are_successful_noops() {
    let fixture = Fixture::new();
    let checkout = fixture.root.join("nav-boundaries");
    fixture.create_checkout(&checkout);
    fixture.run_butter(&checkout, &["init", "trunk"]);
    let initial_head = fixture
        .run_git(
            &checkout,
            &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"],
        )
        .stdout;
    let initial_reflog = fs::read(checkout.join(".git/logs/HEAD")).unwrap();
    let metadata_path = checkout.join(".git/butter-stacks");
    let initial_metadata = fs::read(&metadata_path).unwrap();
    let initial_refs = fixture.run_git(&checkout, &["show-ref"]).stdout;
    for command in ["up", "down", "top", "bottom"] {
        let output = fixture.run_butter(&checkout, &[command]);
        assert!(
            output.status.success(),
            "{command}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(!output.stdout.is_empty());
        assert_eq!(
            fixture
                .run_git(
                    &checkout,
                    &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"]
                )
                .stdout,
            initial_head
        );
        assert_eq!(
            fs::read(checkout.join(".git/logs/HEAD")).unwrap(),
            initial_reflog
        );
        assert_eq!(fs::read(&metadata_path).unwrap(), initial_metadata);
        assert_eq!(
            fixture.run_git(&checkout, &["show-ref"]).stdout,
            initial_refs
        );
        assert!(!checkout.join(".git/butter-stacks.lock").exists());
    }
    let zero_root_snapshot = get_navigation_snapshot(&fixture, &checkout);
    let missing = fixture.run_butter(&checkout, &["up", "--stack", "missing"]);
    assert!(!missing.status.success());
    assert_eq!(
        get_navigation_snapshot(&fixture, &checkout),
        zero_root_snapshot
    );
    assert_eq!(
        fixture
            .run_git(
                &checkout,
                &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"]
            )
            .stdout,
        initial_head
    );
    assert_eq!(
        fs::read(checkout.join(".git/logs/HEAD")).unwrap(),
        initial_reflog
    );
}

#[test]
fn nav_boundaries_enter_single_stack_and_keep_edge_noops_read_only() {
    let fixture = Fixture::new();
    let checkout = fixture.root.join("nav-single-stack");
    fixture.create_checkout(&checkout);
    fixture.run_git(&checkout, &["branch", "topic"]);
    assert!(
        fixture
            .run_butter(&checkout, &["init", "trunk"])
            .status
            .success()
    );
    assert!(
        fixture
            .run_butter(&checkout, &["track", "topic", "--parent", "trunk"])
            .status
            .success()
    );
    let explicit = fixture.run_butter(&checkout, &["up", "--stack", "topic"]);
    assert!(
        explicit.status.success(),
        "{}",
        String::from_utf8_lossy(&explicit.stderr)
    );
    assert_eq!(
        fixture
            .run_git(
                &checkout,
                &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"]
            )
            .stdout,
        b"refs/heads/topic\n"
    );
    fixture.run_git(&checkout, &["checkout", "--quiet", "trunk"]);
    let one_root_snapshot = get_navigation_snapshot(&fixture, &checkout);
    let missing = fixture.run_butter(&checkout, &["bottom", "--stack", "missing"]);
    assert!(!missing.status.success());
    assert_eq!(
        get_navigation_snapshot(&fixture, &checkout),
        one_root_snapshot
    );
    assert_eq!(
        fixture
            .run_git(
                &checkout,
                &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"]
            )
            .stdout,
        b"refs/heads/trunk\n"
    );
    let metadata_path = checkout.join(".git/butter-stacks");
    let metadata = fs::read(&metadata_path).unwrap();
    let refs = fixture.run_git(&checkout, &["show-ref"]).stdout;
    for command in ["top", "bottom"] {
        let entered = fixture.run_butter(&checkout, &[command]);
        assert!(entered.status.success(), "{command}");
        assert_eq!(
            fixture
                .run_git(
                    &checkout,
                    &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"]
                )
                .stdout,
            b"refs/heads/topic\n"
        );
        fixture.run_git(&checkout, &["checkout", "--quiet", "trunk"]);
    }
    let enter = fixture.run_butter(&checkout, &["up"]);
    assert!(enter.status.success());
    assert_eq!(
        fixture
            .run_git(
                &checkout,
                &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"]
            )
            .stdout,
        b"refs/heads/topic\n"
    );
    for command in ["up", "top", "bottom"] {
        let head = fixture
            .run_git(
                &checkout,
                &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"],
            )
            .stdout;
        let reflog = fs::read(checkout.join(".git/logs/HEAD")).unwrap();
        let noop = fixture.run_butter(&checkout, &[command]);
        assert!(noop.status.success(), "{command}");
        assert!(!noop.stdout.is_empty());
        assert_eq!(
            fixture
                .run_git(
                    &checkout,
                    &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"]
                )
                .stdout,
            head
        );
        assert_eq!(fs::read(checkout.join(".git/logs/HEAD")).unwrap(), reflog);
    }
    let down = fixture.run_butter(&checkout, &["down"]);
    assert!(down.status.success());
    let head = fixture
        .run_git(
            &checkout,
            &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"],
        )
        .stdout;
    let reflog = fs::read(checkout.join(".git/logs/HEAD")).unwrap();
    let down_noop = fixture.run_butter(&checkout, &["down"]);
    assert!(down_noop.status.success());
    assert_eq!(
        fixture
            .run_git(
                &checkout,
                &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"]
            )
            .stdout,
        head
    );
    assert_eq!(fs::read(checkout.join(".git/logs/HEAD")).unwrap(), reflog);
    assert_eq!(fixture.run_git(&checkout, &["show-ref"]).stdout, refs);
    assert_eq!(fs::read(&metadata_path).unwrap(), metadata);
    assert!(!checkout.join(".git/butter-stacks.lock").exists());
}

#[test]
fn nav_rejects_missing_metadata_and_detached_head() {
    let fixture = Fixture::new();
    let checkout = fixture.root.join("nav-invalid");
    fixture.create_checkout(&checkout);
    let missing_head = fixture
        .run_git(
            &checkout,
            &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"],
        )
        .stdout;
    let missing_oid = fixture.run_git(&checkout, &["rev-parse", "HEAD"]).stdout;
    let missing_refs = fixture.run_git(&checkout, &["show-ref"]).stdout;
    let missing_reflog = fs::read(checkout.join(".git/logs/HEAD")).unwrap();
    let missing = fixture.run_butter(&checkout, &["up"]);
    assert!(!missing.status.success());
    assert!(String::from_utf8_lossy(&missing.stderr).contains("bs init"));
    assert_eq!(
        fixture
            .run_git(
                &checkout,
                &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"]
            )
            .stdout,
        missing_head
    );
    assert_eq!(
        fixture.run_git(&checkout, &["rev-parse", "HEAD"]).stdout,
        missing_oid
    );
    assert_eq!(
        fixture.run_git(&checkout, &["show-ref"]).stdout,
        missing_refs
    );
    assert_eq!(
        fs::read(checkout.join(".git/logs/HEAD")).unwrap(),
        missing_reflog
    );
    assert!(!checkout.join(".git/butter-stacks").exists());
    assert!(!checkout.join(".git/butter-stacks.lock").exists());
    fixture.run_butter(&checkout, &["init", "trunk"]);
    fixture.run_git(&checkout, &["checkout", "--detach", "--quiet"]);
    let detached_head = fs::read(checkout.join(".git/HEAD")).unwrap();
    let detached_oid = fixture.run_git(&checkout, &["rev-parse", "HEAD"]).stdout;
    let detached_refs = fixture.run_git(&checkout, &["show-ref"]).stdout;
    let detached_reflog = fs::read(checkout.join(".git/logs/HEAD")).unwrap();
    let detached_metadata = fs::read(checkout.join(".git/butter-stacks")).unwrap();
    let detached = fixture.run_butter(&checkout, &["up"]);
    assert!(!detached.status.success());
    assert!(String::from_utf8_lossy(&detached.stderr).contains("detached HEAD"));
    assert_eq!(fs::read(checkout.join(".git/HEAD")).unwrap(), detached_head);
    assert_eq!(
        fixture.run_git(&checkout, &["rev-parse", "HEAD"]).stdout,
        detached_oid
    );
    assert_eq!(
        fixture.run_git(&checkout, &["show-ref"]).stdout,
        detached_refs
    );
    assert_eq!(
        fs::read(checkout.join(".git/logs/HEAD")).unwrap(),
        detached_reflog
    );
    assert_eq!(
        fs::read(checkout.join(".git/butter-stacks")).unwrap(),
        detached_metadata
    );
    assert!(!checkout.join(".git/butter-stacks.lock").exists());
}

#[test]
fn nav_rejects_invalid_metadata_untracked_branches_and_outside_worktrees() {
    let fixture = Fixture::new();
    let checkout = fixture.root.join("nav-invalid-data");
    fixture.create_checkout(&checkout);
    let outside_git = fixture.root.join(".git");
    let outside_metadata = fixture.root.join(".git/butter-stacks");
    let outside = fixture.run_butter(&fixture.root, &["up"]);
    assert!(!outside.status.success());
    assert!(String::from_utf8_lossy(&outside.stderr).contains("not inside a Git working tree"));
    assert!(!outside_git.exists());
    assert!(!outside_metadata.exists());
    assert!(!fixture.root.join(".git/butter-stacks.lock").exists());

    fixture.run_git(&checkout, &["branch", "untracked"]);
    let initialized = fixture.run_butter(&checkout, &["init", "trunk"]);
    assert!(initialized.status.success());
    let metadata = checkout.join(".git/butter-stacks");
    let valid = fs::read(&metadata).unwrap();
    let baseline_head = fixture
        .run_git(
            &checkout,
            &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"],
        )
        .stdout;
    let baseline_oid = fixture.run_git(&checkout, &["rev-parse", "HEAD"]).stdout;
    let baseline_refs = fixture.run_git(&checkout, &["show-ref"]).stdout;
    let baseline_reflog = fs::read(checkout.join(".git/logs/HEAD")).unwrap();
    fs::write(&metadata, b"not valid\n").unwrap();
    let malformed = fixture.run_butter(&checkout, &["up"]);
    assert!(!malformed.status.success());
    assert!(String::from_utf8_lossy(&malformed.stderr).contains("malformed"));
    assert_eq!(
        fixture
            .run_git(
                &checkout,
                &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"]
            )
            .stdout,
        baseline_head
    );
    assert_eq!(
        fixture.run_git(&checkout, &["rev-parse", "HEAD"]).stdout,
        baseline_oid
    );
    assert_eq!(
        fixture.run_git(&checkout, &["show-ref"]).stdout,
        baseline_refs
    );
    assert_eq!(
        fs::read(checkout.join(".git/logs/HEAD")).unwrap(),
        baseline_reflog
    );
    assert_eq!(fs::read(&metadata).unwrap(), b"not valid\n");
    assert!(!checkout.join(".git/butter-stacks.lock").exists());
    fs::write(&metadata, &valid).unwrap();
    fs::remove_file(&metadata).unwrap();
    fs::create_dir(&metadata).unwrap();
    let unavailable = fixture.run_butter(&checkout, &["up"]);
    assert!(!unavailable.status.success());
    assert!(String::from_utf8_lossy(&unavailable.stderr).contains("could not read"));
    assert_eq!(
        fixture
            .run_git(
                &checkout,
                &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"]
            )
            .stdout,
        baseline_head
    );
    assert_eq!(
        fixture.run_git(&checkout, &["rev-parse", "HEAD"]).stdout,
        baseline_oid
    );
    assert_eq!(
        fixture.run_git(&checkout, &["show-ref"]).stdout,
        baseline_refs
    );
    assert_eq!(
        fs::read(checkout.join(".git/logs/HEAD")).unwrap(),
        baseline_reflog
    );
    assert!(metadata.is_dir());
    assert!(!checkout.join(".git/butter-stacks.lock").exists());
    fs::remove_dir(&metadata).unwrap();
    fs::write(&metadata, &valid).unwrap();

    fixture.run_git(&checkout, &["checkout", "--quiet", "untracked"]);
    let head = fixture
        .run_git(
            &checkout,
            &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"],
        )
        .stdout;
    let refs = fixture.run_git(&checkout, &["show-ref"]).stdout;
    let reflog = fs::read(checkout.join(".git/logs/HEAD")).unwrap();
    let rejected = fixture.run_butter(&checkout, &["up"]);
    assert!(!rejected.status.success());
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("not tracked"));
    assert_eq!(
        fixture
            .run_git(
                &checkout,
                &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"]
            )
            .stdout,
        head
    );
    assert_eq!(fs::read(checkout.join(".git/logs/HEAD")).unwrap(), reflog);
    assert_eq!(fixture.run_git(&checkout, &["show-ref"]).stdout, refs);
    assert_eq!(fs::read(&metadata).unwrap(), valid);
    assert!(!checkout.join(".git/butter-stacks.lock").exists());

    fixture.run_git(&checkout, &["checkout", "--orphan", "unrelated-cutoff"]);
    commit_empty(&fixture, &checkout, "unrelated cutoff");
    let stale_oid = String::from_utf8(fixture.run_git(&checkout, &["rev-parse", "HEAD"]).stdout)
        .unwrap()
        .trim()
        .to_owned();
    fixture.run_git(&checkout, &["checkout", "--quiet", "trunk"]);
    let stale_cutoff = format!(
        "butter-stacks-v0\nrefs/heads/trunk\nrefs/heads/untracked\trefs/heads/trunk\t{stale_oid}\n",
    );
    fs::write(&metadata, &stale_cutoff).unwrap();
    let stale_refs = fixture.run_git(&checkout, &["show-ref"]).stdout;
    let stale_reflog = fs::read(checkout.join(".git/logs/HEAD")).unwrap();
    let stale = fixture.run_butter(&checkout, &["up"]);
    assert!(!stale.status.success());
    assert!(String::from_utf8_lossy(&stale.stderr).contains("stale"));
    assert_eq!(fs::read(&metadata).unwrap(), stale_cutoff.as_bytes());
    assert_eq!(
        fixture
            .run_git(
                &checkout,
                &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"]
            )
            .stdout,
        b"refs/heads/trunk\n"
    );
    assert_eq!(fixture.run_git(&checkout, &["show-ref"]).stdout, stale_refs);
    assert_eq!(
        fs::read(checkout.join(".git/logs/HEAD")).unwrap(),
        stale_reflog
    );
    assert!(!checkout.join(".git/butter-stacks.lock").exists());
    assert!(!checkout.join(".git/butter-stacks.lock").exists());
}

#[test]
fn nav_rejects_symbolic_current_and_destination_branches_without_rewriting_state() {
    let fixture = Fixture::new();
    let checkout = fixture.root.join("nav-symbolic-branches");
    fixture.create_checkout(&checkout);
    fixture.run_git(&checkout, &["checkout", "--quiet", "-b", "topic"]);
    commit_empty(&fixture, &checkout, "topic");
    fixture.run_git(
        &checkout,
        &["symbolic-ref", "refs/heads/topic-alias", "refs/heads/topic"],
    );
    fixture.run_git(&checkout, &["checkout", "--quiet", "trunk"]);
    assert!(
        fixture
            .run_butter(&checkout, &["init", "trunk"])
            .status
            .success()
    );
    assert!(
        fixture
            .run_butter(&checkout, &["track", "topic", "--parent", "trunk"])
            .status
            .success()
    );
    let metadata = checkout.join(".git/butter-stacks");
    let original = fs::read(&metadata).unwrap();
    let linked = fixture.root.join("symbolic-referent-linked");
    fixture.run_git(
        &checkout,
        &[
            "worktree",
            "add",
            "--quiet",
            linked.to_str().unwrap(),
            "topic",
        ],
    );
    let linked_reflog_path = PathBuf::from(
        String::from_utf8(
            fixture
                .run_git(
                    &linked,
                    &[
                        "rev-parse",
                        "--path-format=absolute",
                        "--git-path",
                        "logs/HEAD",
                    ],
                )
                .stdout,
        )
        .unwrap()
        .trim(),
    );
    let alias_ref_before = fixture
        .run_git(
            &checkout,
            &[
                "symbolic-ref",
                "--quiet",
                "--no-recurse",
                "refs/heads/topic-alias",
            ],
        )
        .stdout;
    let refs_before_alias = fixture.run_git(&checkout, &["show-ref"]).stdout;
    let linked_head_before_alias = fixture
        .run_git(
            &linked,
            &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"],
        )
        .stdout;
    let metadata_before_alias = fs::read(&metadata).unwrap();
    fixture.run_git(
        &checkout,
        &["symbolic-ref", "HEAD", "refs/heads/topic-alias"],
    );
    let source_reflog_before_alias = fs::read(checkout.join(".git/logs/HEAD")).unwrap();
    let linked_reflog_before_alias = fs::read(&linked_reflog_path).unwrap();
    let current_alias = fixture.run_butter(&checkout, &["up"]);
    assert!(!current_alias.status.success());
    assert!(String::from_utf8_lossy(&current_alias.stderr).contains("symbolic ref"));
    assert_eq!(
        fixture
            .run_git(
                &checkout,
                &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"]
            )
            .stdout,
        b"refs/heads/topic-alias\n"
    );
    assert_eq!(
        fixture
            .run_git(
                &checkout,
                &[
                    "symbolic-ref",
                    "--quiet",
                    "--no-recurse",
                    "refs/heads/topic-alias"
                ]
            )
            .stdout,
        alias_ref_before
    );
    assert_eq!(
        fixture.run_git(&checkout, &["show-ref"]).stdout,
        refs_before_alias
    );
    assert_eq!(
        fs::read(checkout.join(".git/logs/HEAD")).unwrap(),
        source_reflog_before_alias
    );
    assert_eq!(
        fixture
            .run_git(
                &linked,
                &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"]
            )
            .stdout,
        linked_head_before_alias
    );
    assert_eq!(
        fs::read(&linked_reflog_path).unwrap(),
        linked_reflog_before_alias
    );
    assert_eq!(fs::read(&metadata).unwrap(), metadata_before_alias);
    assert!(!checkout.join(".git/butter-stacks.lock").exists());
    fixture.run_git(&checkout, &["symbolic-ref", "HEAD", "refs/heads/trunk"]);

    let rewritten = String::from_utf8(original.clone())
        .unwrap()
        .replace("refs/heads/topic\t", "refs/heads/topic-alias\t");
    fs::write(&metadata, rewritten.as_bytes()).unwrap();
    let refs = fixture.run_git(&checkout, &["show-ref"]).stdout;
    let alias_ref_before_destination = fixture
        .run_git(
            &checkout,
            &[
                "symbolic-ref",
                "--quiet",
                "--no-recurse",
                "refs/heads/topic-alias",
            ],
        )
        .stdout;
    let source_reflog_before_destination = fs::read(checkout.join(".git/logs/HEAD")).unwrap();
    let linked_head_before_destination = fixture
        .run_git(
            &linked,
            &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"],
        )
        .stdout;
    let linked_reflog_before_destination = fs::read(&linked_reflog_path).unwrap();
    let destination_alias = fixture.run_butter(&checkout, &["up"]);
    assert!(!destination_alias.status.success());
    assert!(String::from_utf8_lossy(&destination_alias.stderr).contains("symbolic ref"));
    assert_eq!(fs::read(&metadata).unwrap(), rewritten.as_bytes());
    assert_eq!(fixture.run_git(&checkout, &["show-ref"]).stdout, refs);
    assert_eq!(
        fixture
            .run_git(
                &checkout,
                &[
                    "symbolic-ref",
                    "--quiet",
                    "--no-recurse",
                    "refs/heads/topic-alias",
                ],
            )
            .stdout,
        alias_ref_before_destination
    );
    assert_eq!(
        fixture
            .run_git(
                &checkout,
                &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"]
            )
            .stdout,
        b"refs/heads/trunk\n"
    );
    assert_eq!(
        fs::read(checkout.join(".git/logs/HEAD")).unwrap(),
        source_reflog_before_destination
    );
    assert_eq!(
        fixture
            .run_git(
                &linked,
                &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"]
            )
            .stdout,
        linked_head_before_destination
    );
    assert_eq!(
        fs::read(&linked_reflog_path).unwrap(),
        linked_reflog_before_destination
    );
    assert_eq!(fs::read(&metadata).unwrap(), rewritten.as_bytes());
    assert!(!checkout.join(".git/butter-stacks.lock").exists());
}

#[test]
fn nav_rejects_git_shorthand_branch_names_before_switching() {
    let fixture = Fixture::new();
    let checkout = fixture.root.join("nav-shorthand");
    fixture.create_checkout(&checkout);
    fixture.run_git(&checkout, &["checkout", "--quiet", "-b", "topic"]);
    commit_empty(&fixture, &checkout, "topic");
    fixture.run_git(&checkout, &["checkout", "--quiet", "trunk"]);
    assert!(
        fixture
            .run_butter(&checkout, &["init", "trunk"])
            .status
            .success()
    );
    assert!(
        fixture
            .run_butter(&checkout, &["track", "topic", "--parent", "trunk"])
            .status
            .success()
    );
    let metadata = checkout.join(".git/butter-stacks");
    let state = fs::read_to_string(&metadata).unwrap();
    for branch in ["-", "@"] {
        let reference = format!("refs/heads/{branch}");
        fixture.run_git(&checkout, &["update-ref", &reference, "refs/heads/topic"]);
        let replacement = state.replace("refs/heads/topic\t", &format!("{reference}\t"));
        fs::write(&metadata, replacement.as_bytes()).unwrap();
        let refs = fixture.run_git(&checkout, &["show-ref"]).stdout;
        let reflog = fs::read(checkout.join(".git/logs/HEAD")).unwrap();

        let rejected = fixture.run_butter(&checkout, &["up"]);

        assert!(!rejected.status.success(), "{branch}");
        assert!(
            String::from_utf8_lossy(&rejected.stderr).contains("shorthand"),
            "{branch} state={replacement:?}: {}",
            String::from_utf8_lossy(&rejected.stderr)
        );
        assert_eq!(fs::read(&metadata).unwrap(), replacement.as_bytes());
        assert_eq!(fixture.run_git(&checkout, &["show-ref"]).stdout, refs);
        assert_eq!(
            fixture
                .run_git(
                    &checkout,
                    &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"]
                )
                .stdout,
            b"refs/heads/trunk\n"
        );
        assert_eq!(
            fs::read(checkout.join(".git/logs/HEAD")).unwrap(),
            reflog,
            "{branch}"
        );
        fixture.run_git(&checkout, &["update-ref", "-d", &reference]);
    }
    fs::write(&metadata, state.as_bytes()).unwrap();
    assert!(!checkout.join(".git/butter-stacks.lock").exists());
}

#[test]
fn nav_checkout_refuses_an_occupied_branch_and_suggests_quoted_path() {
    let fixture = Fixture::new();
    let checkout = fixture.root.join("nav-checkout");
    fixture.create_checkout(&checkout);
    fixture.run_git(&checkout, &["branch", "topic"]);
    fixture.run_butter(&checkout, &["init", "trunk"]);
    let tracked = fixture.run_butter(&checkout, &["track", "topic", "--parent", "trunk"]);
    assert!(
        tracked.status.success(),
        "{}",
        String::from_utf8_lossy(&tracked.stderr)
    );
    fixture.run_git(&checkout, &["branch", "available", "trunk"]);
    assert!(
        fixture
            .run_butter(&checkout, &["track", "available", "--parent", "trunk"])
            .status
            .success()
    );
    let occupied = fixture.root.join("linked worktree's path");
    fixture.run_git(
        &checkout,
        &[
            "worktree",
            "add",
            "--quiet",
            occupied.to_str().unwrap(),
            "topic",
        ],
    );
    fixture.run_git(&checkout, &["worktree", "lock", occupied.to_str().unwrap()]);
    let second_occupied = fixture.root.join("second linked path");
    fixture.run_git(
        &checkout,
        &[
            "worktree",
            "add",
            "--force",
            "--quiet",
            second_occupied.to_str().unwrap(),
            "topic",
        ],
    );
    let metadata = fs::read(checkout.join(".git/butter-stacks")).unwrap();
    assert!(!checkout.join(".git/butter-stacks.lock").exists());
    let snapshot = get_navigation_snapshot(&fixture, &checkout);

    let output = fixture.run_butter(&checkout, &["up", "--stack", "topic"]);

    assert!(!output.status.success());
    let diagnostic = String::from_utf8_lossy(&output.stderr);
    assert!(diagnostic.contains("already checked out"), "{diagnostic}");
    for path in [&occupied, &second_occupied] {
        let path_text = path.to_str().unwrap();
        assert!(diagnostic.contains(path_text), "{diagnostic}");
        let bash_quoted = path_text.replace('\'', "'\\''");
        assert!(
            diagnostic.contains(&format!("Bash: cd -- '{bash_quoted}'")),
            "{diagnostic}"
        );
    }
    assert!(
        diagnostic.rfind(occupied.to_str().unwrap()).unwrap()
            < diagnostic.rfind(second_occupied.to_str().unwrap()).unwrap()
    );
    assert_eq!(
        fixture
            .run_git(
                &checkout,
                &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"]
            )
            .stdout,
        b"refs/heads/trunk\n"
    );
    assert_eq!(
        fixture
            .run_git(
                &occupied,
                &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"]
            )
            .stdout,
        b"refs/heads/topic\n"
    );
    assert_eq!(
        fixture
            .run_git(
                &second_occupied,
                &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"]
            )
            .stdout,
        b"refs/heads/topic\n"
    );
    assert_eq!(
        fs::read(checkout.join(".git/butter-stacks")).unwrap(),
        metadata
    );
    assert_eq!(get_navigation_snapshot(&fixture, &checkout), snapshot);
    assert!(!checkout.join(".git/butter-stacks.lock").exists());
}

#[cfg(windows)]
#[test]
fn nav_checkout_windows_bash_hint_round_trips() {
    let fixture = Fixture::new();
    let checkout = fixture.root.join("nav windows source");
    fixture.create_checkout(&checkout);
    fixture.run_git(&checkout, &["branch", "topic"]);
    assert!(
        fixture
            .run_butter(&checkout, &["init", "trunk"])
            .status
            .success()
    );
    assert!(
        fixture
            .run_butter(&checkout, &["track", "topic", "--parent", "trunk"])
            .status
            .success()
    );
    let occupied = fixture.root.join("linked worktree's path");
    fixture.run_git(
        &checkout,
        &[
            "worktree",
            "add",
            "--quiet",
            occupied.to_str().unwrap(),
            "topic",
        ],
    );
    let metadata = fs::read(checkout.join(".git/butter-stacks")).unwrap();
    let source_head = fixture
        .run_git(
            &checkout,
            &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"],
        )
        .stdout;
    let occupied_head = fixture
        .run_git(
            &occupied,
            &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"],
        )
        .stdout;

    let output = fixture.run_butter(&checkout, &["up"]);

    assert!(!output.status.success());
    let diagnostic = String::from_utf8_lossy(&output.stderr);
    let git_reported_paths = fixture
        .run_git(&checkout, &["worktree", "list", "--porcelain", "-z"])
        .stdout;
    let canonical_occupied = fs::canonicalize(&occupied).unwrap();
    let reported_path = git_reported_paths
        .split(|byte| *byte == 0)
        .filter_map(|field| field.strip_prefix(b"worktree "))
        .map(|path| {
            let path = std::str::from_utf8(path).expect("Git worktree path is UTF-8");
            (PathBuf::from(path), path.to_owned())
        })
        .find_map(|(path, spelling)| {
            fs::canonicalize(path)
                .ok()
                .filter(|canonical| canonical == &canonical_occupied)
                .map(|_| spelling)
        })
        .expect("Git reports the occupied fixture worktree path");
    let expected_hint = format!("Bash: cd -- '{}'", reported_path.replace('\'', "'\\''"));
    let hint_lines: Vec<_> = diagnostic
        .lines()
        .filter(|line| line.starts_with("Bash: cd -- "))
        .collect();
    assert_eq!(hint_lines, [expected_hint.as_str()], "{diagnostic}");
    assert_eq!(
        fixture
            .run_git(
                &checkout,
                &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"]
            )
            .stdout,
        source_head
    );
    assert_eq!(
        fixture
            .run_git(
                &occupied,
                &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"]
            )
            .stdout,
        occupied_head
    );
    assert_eq!(
        fs::read(checkout.join(".git/butter-stacks")).unwrap(),
        metadata
    );

    let bash = std::env::var_os("BUTTER_TEST_GIT_BASH")
        .expect("BUTTER_TEST_GIT_BASH must point to an absolute Git Bash executable");
    let bash_path = PathBuf::from(&bash);
    assert!(bash_path.is_absolute(), "Git Bash path must be absolute");
    assert!(bash_path.is_file(), "Git Bash executable must exist");
    let validated_command = format!("{} && pwd -W", &expected_hint["Bash: ".len()..]);
    let command = Command::new(bash_path)
        .args(["--noprofile", "--norc", "-c", &validated_command])
        .env_remove("BASH_ENV")
        .env_remove("ENV")
        .current_dir(&checkout)
        .output()
        .expect("run Git Bash hint");
    assert!(
        command.status.success(),
        "{}",
        String::from_utf8_lossy(&command.stderr)
    );
    let mut bash_path = String::from_utf8(command.stdout).expect("Git Bash pwd output is UTF-8");
    if bash_path.ends_with("\r\n") {
        bash_path.truncate(bash_path.len() - 2);
    } else if bash_path.ends_with('\n') {
        bash_path.pop();
    }
    assert_eq!(fs::canonicalize(bash_path).unwrap(), canonical_occupied);
}

#[cfg(unix)]
#[test]
fn nav_checkout_hints_when_source_root_has_invalid_bytes_or_carriage_return() {
    use std::os::unix::ffi::{OsStrExt, OsStringExt};

    for name in [
        std::ffi::OsString::from_vec(b"linked-\xff".to_vec()),
        std::ffi::OsString::from_vec(b"linked-\r".to_vec()),
    ] {
        let fixture = Fixture::new();
        let primary = fixture.root.join("nav-invalid-root-primary");
        fixture.create_checkout(&primary);
        fixture.run_git(&primary, &["branch", "topic"]);
        assert!(
            fixture
                .run_butter(&primary, &["init", "trunk"])
                .status
                .success()
        );
        assert!(
            fixture
                .run_butter(&primary, &["track", "topic", "--parent", "trunk"])
                .status
                .success()
        );
        let linked = fixture.root.join(name);
        let args = [
            OsStr::new("worktree"),
            OsStr::new("add"),
            OsStr::new("--quiet"),
            linked.as_os_str(),
            OsStr::new("topic"),
        ];
        let added = fixture.run_git_raw(&primary, &args);
        assert!(
            added.status.success(),
            "{}",
            String::from_utf8_lossy(&added.stderr)
        );
        assert_eq!(
            fixture
                .run_git(&linked, &["rev-parse", "--show-toplevel"])
                .stdout,
            linked
                .as_os_str()
                .as_bytes()
                .iter()
                .copied()
                .chain(std::iter::once(b'\n'))
                .collect::<Vec<_>>()
        );
        let head = fixture
            .run_git(
                &linked,
                &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"],
            )
            .stdout;
        let metadata = fs::read(primary.join(".git/butter-stacks")).unwrap();

        let output = fixture.run_butter(&linked, &["down"]);

        assert!(!output.status.success());
        let diagnostic = String::from_utf8_lossy(&output.stderr);
        assert!(diagnostic.contains("Git switch failed"), "{diagnostic}");
        assert!(
            diagnostic.contains(&primary.to_string_lossy().to_string()),
            "{diagnostic}"
        );
        assert!(
            diagnostic.contains(&format!("Bash: cd -- '{}'", primary.display())),
            "{diagnostic}"
        );
        assert_eq!(
            fixture
                .run_git(
                    &linked,
                    &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"]
                )
                .stdout,
            head
        );
        assert_eq!(
            fs::read(primary.join(".git/butter-stacks")).unwrap(),
            metadata
        );
    }
}

#[cfg(unix)]
#[test]
fn nav_checkout_omits_hint_when_git_root_mismatches_worktree_path() {
    let fixture = Fixture::new();
    let primary = fixture.root.join("nav-root-mismatch-primary");
    fixture.create_checkout(&primary);
    fixture.run_git(&primary, &["branch", "topic"]);
    assert!(
        fixture
            .run_butter(&primary, &["init", "trunk"])
            .status
            .success()
    );
    assert!(
        fixture
            .run_butter(&primary, &["track", "topic", "--parent", "trunk"])
            .status
            .success()
    );
    let linked = fixture.root.join("actual-container/recorded-linked");
    fs::create_dir_all(linked.parent().unwrap()).unwrap();
    fixture.run_git(
        &primary,
        &[
            "worktree",
            "add",
            "--quiet",
            linked.to_str().unwrap(),
            "topic",
        ],
    );
    fixture.run_git(&primary, &["config", "extensions.worktreeConfig", "true"]);
    fixture.run_git(
        &linked,
        &[
            "config",
            "--worktree",
            "core.worktree",
            linked.parent().unwrap().to_str().unwrap(),
        ],
    );
    assert_eq!(
        fixture
            .run_git(&linked, &["rev-parse", "--is-inside-work-tree"])
            .stdout,
        b"true\n"
    );
    assert_eq!(
        fixture
            .run_git(&linked, &["rev-parse", "--show-toplevel"])
            .stdout,
        format!("{}\n", linked.parent().unwrap().display()).as_bytes()
    );
    let head = fixture
        .run_git(
            &primary,
            &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"],
        )
        .stdout;
    let metadata = fs::read(primary.join(".git/butter-stacks")).unwrap();

    let output = fixture.run_butter(&primary, &["up"]);

    assert!(!output.status.success());
    let diagnostic = String::from_utf8_lossy(&output.stderr);
    assert!(diagnostic.contains("Git switch failed"), "{diagnostic}");
    assert!(!diagnostic.contains("Bash: cd --"), "{diagnostic}");
    assert_eq!(
        fixture
            .run_git(
                &primary,
                &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"]
            )
            .stdout,
        head
    );
    assert_eq!(
        fs::read(primary.join(".git/butter-stacks")).unwrap(),
        metadata
    );
}

#[cfg(unix)]
#[test]
fn nav_checkout_hints_through_relocated_symlinked_admin_directory() {
    use std::os::unix::fs::symlink;

    let fixture = Fixture::new();
    let primary = fixture.root.join("nav-admin-symlink-primary");
    fixture.create_checkout(&primary);
    fixture.run_git(&primary, &["branch", "topic"]);
    assert!(
        fixture
            .run_butter(&primary, &["init", "trunk"])
            .status
            .success()
    );
    assert!(
        fixture
            .run_butter(&primary, &["track", "topic", "--parent", "trunk"])
            .status
            .success()
    );
    let linked = fixture.root.join("nav-admin-symlink-linked");
    fixture.run_git(
        &primary,
        &[
            "worktree",
            "add",
            "--quiet",
            linked.to_str().unwrap(),
            "topic",
        ],
    );
    let relocated = fixture.root.join("relocated-admin");
    fs::rename(primary.join(".git/worktrees"), &relocated).unwrap();
    fs::write(
        relocated.join("nav-admin-symlink-linked/commondir"),
        format!("{}\n", primary.join(".git").display()),
    )
    .unwrap();
    symlink(&relocated, primary.join(".git/worktrees")).unwrap();
    assert_eq!(
        fixture
            .run_git(
                &linked,
                &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"]
            )
            .stdout,
        b"refs/heads/topic\n"
    );
    let head = fixture
        .run_git(
            &primary,
            &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"],
        )
        .stdout;
    let metadata = fs::read(primary.join(".git/butter-stacks")).unwrap();

    let output = fixture.run_butter(&primary, &["up"]);

    assert!(!output.status.success());
    let diagnostic = String::from_utf8_lossy(&output.stderr);
    assert!(diagnostic.contains("Git switch failed"), "{diagnostic}");
    assert!(
        diagnostic.contains(linked.to_str().unwrap()),
        "{diagnostic}"
    );
    assert!(
        diagnostic.contains(&format!("Bash: cd -- '{}'", linked.display())),
        "{diagnostic}"
    );
    assert_eq!(
        fixture
            .run_git(
                &primary,
                &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"]
            )
            .stdout,
        head
    );
    assert_eq!(
        fs::read(primary.join(".git/butter-stacks")).unwrap(),
        metadata
    );
}

#[cfg(unix)]
#[test]
fn nav_checkout_deduplicates_symlinked_worktree_spellings() {
    use std::os::unix::fs::symlink;

    let fixture = Fixture::new();
    let primary = fixture.root.join("nav-dedup-primary");
    fixture.create_checkout(&primary);
    fixture.run_git(&primary, &["branch", "topic"]);
    assert!(
        fixture
            .run_butter(&primary, &["init", "trunk"])
            .status
            .success()
    );
    assert!(
        fixture
            .run_butter(&primary, &["track", "topic", "--parent", "trunk"])
            .status
            .success()
    );
    let alias = fixture.root.join("nav-dedup-alias");
    fixture.run_git(
        &primary,
        &[
            "worktree",
            "add",
            "--quiet",
            alias.to_str().unwrap(),
            "topic",
        ],
    );
    fixture.run_git(&primary, &["worktree", "lock", alias.to_str().unwrap()]);
    let target = fixture.root.join("nav-dedup-live");
    fixture.run_git(
        &primary,
        &[
            "worktree",
            "add",
            "--force",
            "--quiet",
            target.to_str().unwrap(),
            "topic",
        ],
    );
    fs::remove_dir_all(&alias).unwrap();
    symlink(&target, &alias).unwrap();
    assert_eq!(
        alias.canonicalize().unwrap(),
        target.canonicalize().unwrap()
    );
    let head = fixture
        .run_git(
            &primary,
            &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"],
        )
        .stdout;
    let metadata = fs::read(primary.join(".git/butter-stacks")).unwrap();

    let output = fixture.run_butter(&primary, &["up"]);

    assert!(!output.status.success());
    let diagnostic = String::from_utf8_lossy(&output.stderr);
    assert!(diagnostic.contains("Git switch failed"), "{diagnostic}");
    let hints: Vec<_> = diagnostic
        .lines()
        .filter(|line| line.starts_with("Bash: cd -- "))
        .collect();
    assert!(hints.len() <= 1, "{diagnostic}");
    assert!(
        hints.is_empty()
            || hints[0] == format!("Bash: cd -- '{}'", target.display())
            || hints[0] == format!("Bash: cd -- '{}'", alias.display()),
        "{diagnostic}"
    );
    assert_eq!(
        fixture
            .run_git(
                &primary,
                &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"]
            )
            .stdout,
        head
    );
    assert_eq!(
        fs::read(primary.join(".git/butter-stacks")).unwrap(),
        metadata
    );
}

#[cfg(unix)]
#[test]
fn nav_checkout_escapes_control_worktree_path_without_shell_hint() {
    use std::os::unix::ffi::OsStrExt;

    let fixture = Fixture::new();
    let checkout = fixture.root.join("nav-control-path");
    fixture.create_checkout(&checkout);
    fixture.run_git(&checkout, &["branch", "topic"]);
    fixture.run_butter(&checkout, &["init", "trunk"]);
    assert!(
        fixture
            .run_butter(&checkout, &["track", "topic", "--parent", "trunk"])
            .status
            .success()
    );
    let occupied = fixture
        .root
        .join(std::ffi::OsStr::from_bytes(b"linked\x1bpath"));
    fixture.run_git(
        &checkout,
        &[
            "worktree",
            "add",
            "--quiet",
            occupied.to_str().unwrap(),
            "topic",
        ],
    );

    let output = fixture.run_butter(&checkout, &["up"]);

    assert!(!output.status.success());
    let diagnostic = String::from_utf8_lossy(&output.stderr);
    assert!(diagnostic.contains("\\x1b"), "{diagnostic}");
    assert!(!diagnostic.contains("Bash: cd --"), "{diagnostic}");
    assert_eq!(
        fixture
            .run_git(
                &checkout,
                &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"]
            )
            .stdout,
        b"refs/heads/trunk\n"
    );
}

#[cfg(unix)]
#[test]
fn nav_checkout_escapes_non_utf8_worktree_path_without_shell_hint() {
    use std::os::unix::ffi::{OsStrExt, OsStringExt};

    let fixture = Fixture::new();
    let checkout = fixture.root.join("nav-nonutf8-path");
    fixture.create_checkout(&checkout);
    fixture.run_git(&checkout, &["branch", "topic"]);
    assert!(
        fixture
            .run_butter(&checkout, &["init", "trunk"])
            .status
            .success()
    );
    assert!(
        fixture
            .run_butter(&checkout, &["track", "topic", "--parent", "trunk"])
            .status
            .success()
    );
    let raw_path = std::ffi::OsString::from_vec(b"linked-\xff-path".to_vec());
    let _occupied = fixture.root.join(&raw_path);
    let path_argument = std::ffi::CString::new(raw_path.as_bytes()).unwrap();
    let path_argument = std::ffi::OsStr::from_bytes(path_argument.as_bytes());
    let args = [
        std::ffi::OsStr::new("worktree"),
        std::ffi::OsStr::new("add"),
        std::ffi::OsStr::new("--quiet"),
        path_argument,
        std::ffi::OsStr::new("topic"),
    ];
    let added = fixture.run_git_raw(&checkout, &args);
    assert!(
        added.status.success(),
        "{}",
        String::from_utf8_lossy(&added.stderr)
    );

    let output = fixture.run_butter(&checkout, &["up"]);

    assert!(!output.status.success());
    let diagnostic = String::from_utf8_lossy(&output.stderr);
    assert!(diagnostic.contains("\\xff"), "{diagnostic}");
    assert!(!diagnostic.contains("Bash: cd --"), "{diagnostic}");
    assert_eq!(
        fixture
            .run_git(
                &checkout,
                &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"]
            )
            .stdout,
        b"refs/heads/trunk\n"
    );
}

#[test]
fn nav_checkout_carries_compatible_edits_and_preserves_file_conflicts() {
    for is_staged in [false, true] {
        let fixture = Fixture::new();
        let checkout = fixture.root.join(format!("nav-conflict-{is_staged}"));
        fixture.create_checkout(&checkout);
        fs::write(checkout.join("shared.txt"), "base\n").unwrap();
        fixture.run_git(&checkout, &["add", "shared.txt"]);
        commit_empty(&fixture, &checkout, "base shared");
        fixture.run_git(&checkout, &["checkout", "--quiet", "-b", "topic"]);
        fs::write(checkout.join("shared.txt"), "topic\n").unwrap();
        fixture.run_git(&checkout, &["add", "shared.txt"]);
        commit_empty(&fixture, &checkout, "topic shared");
        fixture.run_git(&checkout, &["checkout", "--quiet", "trunk"]);
        assert!(
            fixture
                .run_butter(&checkout, &["init", "trunk"])
                .status
                .success()
        );
        assert!(
            fixture
                .run_butter(&checkout, &["track", "topic", "--parent", "trunk"])
                .status
                .success()
        );
        fs::write(checkout.join("shared.txt"), "local edit\n").unwrap();
        if is_staged {
            fixture.run_git(&checkout, &["add", "shared.txt"]);
        }
        let head = fixture
            .run_git(
                &checkout,
                &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"],
            )
            .stdout;
        let index = fs::read(checkout.join(".git/index")).unwrap();
        let refs = fixture.run_git(&checkout, &["show-ref"]).stdout;
        let metadata = fs::read(checkout.join(".git/butter-stacks")).unwrap();

        let refused = fixture.run_butter(&checkout, &["up"]);

        assert!(!refused.status.success());
        let diagnostic = String::from_utf8_lossy(&refused.stderr);
        assert!(diagnostic.contains("Git switch failed"), "{diagnostic}");
        assert!(diagnostic.contains("would be overwritten"), "{diagnostic}");
        assert_eq!(
            fs::read(checkout.join("shared.txt")).unwrap(),
            b"local edit\n"
        );
        assert_eq!(fs::read(checkout.join(".git/index")).unwrap(), index);
        assert_eq!(
            fixture
                .run_git(
                    &checkout,
                    &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"]
                )
                .stdout,
            head
        );
        assert_eq!(fixture.run_git(&checkout, &["show-ref"]).stdout, refs);
        assert_eq!(
            fs::read(checkout.join(".git/butter-stacks")).unwrap(),
            metadata
        );

        fixture.run_git(&checkout, &["branch", "available", "trunk"]);
        let tracked_available =
            fixture.run_butter(&checkout, &["track", "available", "--parent", "trunk"]);
        assert!(
            tracked_available.status.success(),
            "{}",
            String::from_utf8_lossy(&tracked_available.stderr)
        );
        assert!(
            fixture
                .run_butter(&checkout, &["ls"])
                .stdout
                .windows(b"available".len())
                .any(|window| window == b"available")
        );
        let snapshot = get_navigation_snapshot(&fixture, &checkout);
        let switch = fixture.run_butter(&checkout, &["switch", "topic"]);

        assert!(!switch.status.success());
        let diagnostic = String::from_utf8_lossy(&switch.stderr);
        assert!(
            diagnostic
                .contains("checkout:\n\tshared.txt\nPlease commit your changes or stash them")
                && diagnostic
                    .contains("\nAborting\nHEAD is currently attached to `refs/heads/trunk`"),
            "{diagnostic}"
        );
        assert_eq!(get_navigation_snapshot(&fixture, &checkout), snapshot);

        let explicitly_refused = fixture.run_butter(&checkout, &["up", "--stack", "topic"]);

        assert!(!explicitly_refused.status.success());
        let diagnostic = String::from_utf8_lossy(&explicitly_refused.stderr);
        assert!(diagnostic.contains("Git switch failed"), "{diagnostic}");
        assert!(diagnostic.contains("would be overwritten"), "{diagnostic}");
        assert_eq!(
            fs::read(checkout.join("shared.txt")).unwrap(),
            b"local edit\n"
        );
        assert_eq!(get_navigation_snapshot(&fixture, &checkout), snapshot);
    }

    let fixture = Fixture::new();
    let checkout = fixture.root.join("nav-compatible-edit");
    fixture.create_checkout(&checkout);
    fs::write(checkout.join("safe.txt"), "base\n").unwrap();
    fixture.run_git(&checkout, &["add", "safe.txt"]);
    commit_empty(&fixture, &checkout, "base safe file");
    fixture.run_git(&checkout, &["checkout", "--quiet", "-b", "topic"]);
    commit_empty(&fixture, &checkout, "topic");
    fixture.run_git(&checkout, &["checkout", "--quiet", "trunk"]);
    assert!(
        fixture
            .run_butter(&checkout, &["init", "trunk"])
            .status
            .success()
    );
    assert!(
        fixture
            .run_butter(&checkout, &["track", "topic", "--parent", "trunk"])
            .status
            .success()
    );
    fs::write(checkout.join("safe.txt"), "carry me\n").unwrap();
    let moved = fixture.run_butter(&checkout, &["up"]);
    assert!(
        moved.status.success(),
        "{}",
        String::from_utf8_lossy(&moved.stderr)
    );
    assert_eq!(fs::read(checkout.join("safe.txt")).unwrap(), b"carry me\n");
    assert_eq!(
        fixture
            .run_git(
                &checkout,
                &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"]
            )
            .stdout,
        b"refs/heads/topic\n"
    );
}

#[test]
fn nav_checkout_preserves_untracked_and_ignored_collisions() {
    for is_ignored in [false, true] {
        let fixture = Fixture::new();
        let checkout = fixture.root.join(format!("nav-collision-{is_ignored}"));
        fixture.create_checkout(&checkout);
        if is_ignored {
            fs::write(checkout.join(".gitignore"), "collision.txt\n").unwrap();
            fixture.run_git(&checkout, &["add", ".gitignore"]);
            commit_empty(&fixture, &checkout, "ignore collision file");
        }
        fixture.run_git(&checkout, &["checkout", "--quiet", "-b", "topic"]);
        fs::write(checkout.join("collision.txt"), "tracked destination\n").unwrap();
        fixture.run_git(&checkout, &["add", "-f", "collision.txt"]);
        commit_empty(&fixture, &checkout, "destination collision");
        fixture.run_git(&checkout, &["checkout", "--quiet", "trunk"]);
        assert!(
            fixture
                .run_butter(&checkout, &["init", "trunk"])
                .status
                .success()
        );
        assert!(
            fixture
                .run_butter(&checkout, &["track", "topic", "--parent", "trunk"])
                .status
                .success()
        );
        fixture.run_git(&checkout, &["branch", "available", "trunk"]);
        assert!(
            fixture
                .run_butter(&checkout, &["track", "available", "--parent", "trunk"])
                .status
                .success()
        );
        fs::write(checkout.join("collision.txt"), "keep local file\n").unwrap();
        let index = fs::read(checkout.join(".git/index")).unwrap();
        let snapshot = get_navigation_snapshot(&fixture, &checkout);
        let refused = fixture.run_butter(&checkout, &["up", "--stack", "topic"]);
        assert!(!refused.status.success());
        assert_eq!(
            fs::read(checkout.join("collision.txt")).unwrap(),
            b"keep local file\n"
        );
        assert_eq!(fs::read(checkout.join(".git/index")).unwrap(), index);
        assert_eq!(get_navigation_snapshot(&fixture, &checkout), snapshot);
        assert_eq!(
            fixture
                .run_git(
                    &checkout,
                    &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"]
                )
                .stdout,
            b"refs/heads/trunk\n"
        );
    }
}

#[test]
fn nav_checkout_does_not_recurse_into_populated_submodules() {
    let fixture = Fixture::new();
    let source = fixture.root.join("submodule-source");
    fixture.create_checkout(&source);
    fs::write(source.join("payload.txt"), "first\n").unwrap();
    fixture.run_git(&source, &["add", "payload.txt"]);
    commit_empty(&fixture, &source, "first submodule state");
    let first = String::from_utf8(fixture.run_git(&source, &["rev-parse", "HEAD"]).stdout)
        .unwrap()
        .trim()
        .to_owned();
    fs::write(source.join("payload.txt"), "second\n").unwrap();
    fixture.run_git(&source, &["add", "payload.txt"]);
    commit_empty(&fixture, &source, "second submodule state");
    let second = String::from_utf8(fixture.run_git(&source, &["rev-parse", "HEAD"]).stdout)
        .unwrap()
        .trim()
        .to_owned();
    fixture.run_git(&source, &["checkout", "--quiet", "--detach", &first]);

    let checkout = fixture.root.join("nav-submodule-superproject");
    fixture.create_checkout(&checkout);
    fixture.run_git(
        &checkout,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            "--quiet",
            source.to_str().unwrap(),
            "module",
        ],
    );
    fixture.run_git(&checkout, &["add", "."]);
    commit_empty(&fixture, &checkout, "submodule at first");
    fixture.run_git(&checkout, &["checkout", "--quiet", "-b", "topic"]);
    fixture.run_git(&checkout.join("module"), &["checkout", "--quiet", &second]);
    fixture.run_git(&checkout, &["add", "module"]);
    commit_empty(&fixture, &checkout, "submodule at second");
    fixture.run_git(&checkout, &["checkout", "--quiet", "trunk"]);
    fixture.run_git(&checkout.join("module"), &["checkout", "--quiet", &first]);
    fixture.run_git(&checkout, &["config", "submodule.recurse", "true"]);
    assert!(
        fixture
            .run_butter(&checkout, &["init", "trunk"])
            .status
            .success()
    );
    assert!(
        fixture
            .run_butter(&checkout, &["track", "topic", "--parent", "trunk"])
            .status
            .success()
    );
    let submodule_head = fixture
        .run_git(&checkout.join("module"), &["rev-parse", "HEAD"])
        .stdout;
    assert_ne!(first, second);
    assert_eq!(submodule_head, format!("{first}\n").as_bytes());
    let submodule_file = fs::read(checkout.join("module/payload.txt")).unwrap();
    assert_eq!(submodule_file, b"first\n");
    assert_eq!(
        fixture
            .run_git(&checkout, &["ls-tree", "refs/heads/topic", "--", "module"])
            .stdout,
        format!("160000 commit {second}\tmodule\n").as_bytes()
    );
    let submodule_index = fixture
        .run_git(&checkout.join("module"), &["ls-files", "--stage"])
        .stdout;

    let switched = fixture.run_butter(&checkout, &["up"]);

    assert!(
        switched.status.success(),
        "{}",
        String::from_utf8_lossy(&switched.stderr)
    );
    assert_eq!(
        fixture
            .run_git(
                &checkout,
                &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"]
            )
            .stdout,
        b"refs/heads/topic\n"
    );
    let gitlink = fixture
        .run_git(&checkout, &["ls-files", "-s", "module"])
        .stdout;
    assert!(String::from_utf8_lossy(&gitlink).contains(&format!(" {second} 0\tmodule")));
    assert_eq!(
        fixture
            .run_git(&checkout.join("module"), &["rev-parse", "HEAD"])
            .stdout,
        submodule_head
    );
    assert_eq!(
        fs::read(checkout.join("module/payload.txt")).unwrap(),
        submodule_file
    );
    assert_eq!(
        fixture
            .run_git(&checkout.join("module"), &["ls-files", "--stage"])
            .stdout,
        submodule_index
    );
}

#[test]
fn nav_checkout_from_linked_worktree_keeps_primary_worktree_unchanged() {
    let fixture = Fixture::new();
    let checkout = fixture.root.join("nav-primary");
    fixture.create_checkout(&checkout);
    fixture.run_git(&checkout, &["checkout", "--quiet", "-b", "topic"]);
    commit_empty(&fixture, &checkout, "topic");
    fixture.run_git(&checkout, &["checkout", "--quiet", "-b", "leaf"]);
    commit_empty(&fixture, &checkout, "leaf");
    fixture.run_git(&checkout, &["checkout", "--quiet", "trunk"]);
    assert!(
        fixture
            .run_butter(&checkout, &["init", "trunk"])
            .status
            .success()
    );
    assert!(
        fixture
            .run_butter(
                &checkout,
                &["track", "leaf", "--parent", "topic", "--parent", "trunk"]
            )
            .status
            .success()
    );
    let linked = fixture.root.join("nav-linked");
    fixture.run_git(
        &checkout,
        &[
            "worktree",
            "add",
            "--quiet",
            linked.to_str().unwrap(),
            "topic",
        ],
    );
    let primary_head = fixture
        .run_git(
            &checkout,
            &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"],
        )
        .stdout;
    let metadata = fs::read(checkout.join(".git/butter-stacks")).unwrap();

    let moved = fixture.run_butter(&linked, &["up"]);

    assert!(
        moved.status.success(),
        "{}",
        String::from_utf8_lossy(&moved.stderr)
    );
    assert_eq!(
        fixture
            .run_git(
                &linked,
                &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"]
            )
            .stdout,
        b"refs/heads/leaf\n"
    );
    assert_eq!(
        fixture
            .run_git(
                &checkout,
                &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"]
            )
            .stdout,
        primary_head
    );
    assert_eq!(
        fs::read(checkout.join(".git/butter-stacks")).unwrap(),
        metadata
    );
}

#[test]
fn nav_checkout_does_not_hint_a_prunable_worktree() {
    let fixture = Fixture::new();
    let checkout = fixture.root.join("nav-prunable-primary");
    fixture.create_checkout(&checkout);
    fixture.run_git(&checkout, &["branch", "topic"]);
    assert!(
        fixture
            .run_butter(&checkout, &["init", "trunk"])
            .status
            .success()
    );
    assert!(
        fixture
            .run_butter(&checkout, &["track", "topic", "--parent", "trunk"])
            .status
            .success()
    );
    let stale = fixture.root.join("nav-prunable-linked");
    fixture.run_git(
        &checkout,
        &[
            "worktree",
            "add",
            "--quiet",
            stale.to_str().unwrap(),
            "topic",
        ],
    );
    fs::remove_dir_all(&stale).unwrap();

    let output = fixture.run_butter(&checkout, &["up"]);

    assert!(!output.status.success());
    let diagnostic = String::from_utf8_lossy(&output.stderr);
    assert!(diagnostic.contains("Git switch failed"), "{diagnostic}");
    assert!(!diagnostic.contains("Bash: cd --"), "{diagnostic}");
    assert_eq!(
        fixture
            .run_git(
                &checkout,
                &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"]
            )
            .stdout,
        b"refs/heads/trunk\n"
    );
}

#[cfg(unix)]
#[test]
fn nav_checkout_does_not_hint_a_stale_worktree_that_points_to_primary() {
    use std::os::unix::fs::symlink;

    let fixture = Fixture::new();
    let primary = fixture.root.join("nav-stale-primary");
    fixture.create_checkout(&primary);
    fixture.run_git(&primary, &["branch", "topic"]);
    assert!(
        fixture
            .run_butter(&primary, &["init", "trunk"])
            .status
            .success()
    );
    assert!(
        fixture
            .run_butter(&primary, &["track", "topic", "--parent", "trunk"])
            .status
            .success()
    );
    let source = fixture.root.join("nav-stale-source");
    fixture.run_git(
        &primary,
        &[
            "worktree",
            "add",
            "--quiet",
            source.to_str().unwrap(),
            "topic",
        ],
    );
    let stale = fixture.root.join("nav-stale-linked");
    fixture.run_git(
        &primary,
        &[
            "worktree",
            "add",
            "--force",
            "--quiet",
            stale.to_str().unwrap(),
            "trunk",
        ],
    );
    fixture.run_git(&primary, &["worktree", "lock", stale.to_str().unwrap()]);
    fs::remove_dir_all(&stale).unwrap();
    fs::create_dir(&stale).unwrap();
    symlink(
        fs::canonicalize(primary.join(".git")).unwrap(),
        stale.join(".git"),
    )
    .unwrap();

    let listing = fixture.run_git(&primary, &["worktree", "list", "--porcelain"]);
    let listing = String::from_utf8(listing.stdout).unwrap();
    assert!(listing.contains(&format!("worktree {}\n", primary.display())));
    assert!(listing.contains(&format!("worktree {}\n", source.display())));
    assert!(listing.contains(&format!("worktree {}\n", stale.display())));
    assert!(listing.contains("locked"));
    assert_eq!(
        fixture
            .run_git(&stale, &["rev-parse", "--show-toplevel"])
            .stdout,
        fs::canonicalize(&stale)
            .unwrap()
            .to_str()
            .unwrap()
            .as_bytes()
            .iter()
            .copied()
            .chain(std::iter::once(b'\n'))
            .collect::<Vec<_>>()
    );
    assert_eq!(
        fixture
            .run_git(&stale, &["rev-parse", "--absolute-git-dir"])
            .stdout,
        fixture
            .run_git(&primary, &["rev-parse", "--absolute-git-dir"])
            .stdout
    );

    let output = fixture.run_butter(&source, &["down"]);

    assert!(!output.status.success());
    let diagnostic = String::from_utf8_lossy(&output.stderr);
    assert!(diagnostic.contains("Git switch failed"), "{diagnostic}");
    assert!(
        diagnostic.contains(&primary.to_string_lossy().to_string()),
        "{diagnostic}"
    );
    assert!(
        !diagnostic.contains(&stale.to_string_lossy().to_string()),
        "{diagnostic}"
    );
    assert_eq!(
        fixture
            .run_git(
                &primary,
                &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"]
            )
            .stdout,
        b"refs/heads/trunk\n"
    );
    assert_eq!(
        fixture
            .run_git(
                &source,
                &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"]
            )
            .stdout,
        b"refs/heads/topic\n"
    );
    assert_eq!(
        fs::read_link(stale.join(".git")).unwrap(),
        fs::canonicalize(primary.join(".git")).unwrap()
    );
}

#[cfg(unix)]
#[test]
fn nav_checkout_hints_a_live_linked_worktree_with_a_symlinked_git_pointer() {
    use std::os::unix::fs::symlink;

    let fixture = Fixture::new();
    let primary = fixture.root.join("nav-symlink-pointer-primary");
    fixture.create_checkout(&primary);
    fixture.run_git(&primary, &["checkout", "--quiet", "-b", "topic"]);
    fixture.run_git(&primary, &["checkout", "--quiet", "trunk"]);
    assert!(
        fixture
            .run_butter(&primary, &["init", "trunk"])
            .status
            .success()
    );
    assert!(
        fixture
            .run_butter(&primary, &["track", "topic", "--parent", "trunk"])
            .status
            .success()
    );
    let linked = fixture.root.join("nav-symlink-pointer-linked");
    fixture.run_git(
        &primary,
        &[
            "worktree",
            "add",
            "--quiet",
            linked.to_str().unwrap(),
            "topic",
        ],
    );
    let git_pointer = fixture.root.join("linked-git-pointer");
    fs::rename(linked.join(".git"), &git_pointer).unwrap();
    symlink(&git_pointer, linked.join(".git")).unwrap();
    let pointer = fs::read_to_string(&git_pointer).unwrap();
    let private_git_dir = fixture
        .run_git(&linked, &["rev-parse", "--absolute-git-dir"])
        .stdout;
    let top_level = fixture
        .run_git(&linked, &["rev-parse", "--show-toplevel"])
        .stdout;
    assert_eq!(
        top_level,
        fs::canonicalize(&linked)
            .unwrap()
            .to_str()
            .unwrap()
            .as_bytes()
            .iter()
            .copied()
            .chain(std::iter::once(b'\n'))
            .collect::<Vec<_>>()
    );
    assert_eq!(
        fixture
            .run_git(
                &linked,
                &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"]
            )
            .stdout,
        b"refs/heads/topic\n"
    );

    let output = fixture.run_butter(&primary, &["up"]);

    assert!(!output.status.success());
    let diagnostic = String::from_utf8_lossy(&output.stderr);
    assert!(diagnostic.contains("Git switch failed"), "{diagnostic}");
    let path = linked.to_string_lossy();
    assert!(diagnostic.contains(path.as_ref()), "{diagnostic}");
    assert!(
        diagnostic.contains(&format!("Bash: cd -- '{}'", path.replace('\'', "'\\''"))),
        "{diagnostic}"
    );
    assert_eq!(
        fixture
            .run_git(
                &primary,
                &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"]
            )
            .stdout,
        b"refs/heads/trunk\n"
    );
    assert_eq!(
        fixture
            .run_git(
                &linked,
                &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"]
            )
            .stdout,
        b"refs/heads/topic\n"
    );
    assert_eq!(fs::read_to_string(&git_pointer).unwrap(), pointer);
    assert_eq!(
        fixture
            .run_git(&linked, &["rev-parse", "--absolute-git-dir"])
            .stdout,
        private_git_dir
    );
}

#[cfg(unix)]
#[test]
fn nav_checkout_does_not_hint_a_locked_path_replaced_by_a_file() {
    let fixture = Fixture::new();
    let checkout = fixture.root.join("nav-locked-file-primary");
    fixture.create_checkout(&checkout);
    fixture.run_git(&checkout, &["branch", "topic"]);
    assert!(
        fixture
            .run_butter(&checkout, &["init", "trunk"])
            .status
            .success()
    );
    assert!(
        fixture
            .run_butter(&checkout, &["track", "topic", "--parent", "trunk"])
            .status
            .success()
    );
    let stale = fixture.root.join("nav-locked-file-linked");
    fixture.run_git(
        &checkout,
        &[
            "worktree",
            "add",
            "--quiet",
            stale.to_str().unwrap(),
            "topic",
        ],
    );
    fixture.run_git(&checkout, &["worktree", "lock", stale.to_str().unwrap()]);
    fs::remove_dir_all(&stale).unwrap();
    fs::write(&stale, b"replacement").unwrap();

    let output = fixture.run_butter(&checkout, &["up"]);

    let diagnostic = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success());
    assert!(diagnostic.contains("Git switch failed"), "{diagnostic}");
    assert!(!diagnostic.contains("Bash: cd --"), "{diagnostic}");
}

#[cfg(unix)]
#[test]
fn nav_checkout_does_not_hint_a_locked_path_replaced_by_an_empty_directory() {
    let fixture = Fixture::new();
    let checkout = fixture.root.join("nav-locked-empty-primary");
    fixture.create_checkout(&checkout);
    fixture.run_git(&checkout, &["branch", "topic"]);
    assert!(
        fixture
            .run_butter(&checkout, &["init", "trunk"])
            .status
            .success()
    );
    assert!(
        fixture
            .run_butter(&checkout, &["track", "topic", "--parent", "trunk"])
            .status
            .success()
    );
    let stale = fixture.root.join("nav-locked-empty-linked");
    fixture.run_git(
        &checkout,
        &[
            "worktree",
            "add",
            "--quiet",
            stale.to_str().unwrap(),
            "topic",
        ],
    );
    fixture.run_git(&checkout, &["worktree", "lock", stale.to_str().unwrap()]);
    fs::remove_dir_all(&stale).unwrap();
    fs::create_dir(&stale).unwrap();

    let output = fixture.run_butter(&checkout, &["up"]);

    let diagnostic = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success());
    assert!(diagnostic.contains("Git switch failed"), "{diagnostic}");
    assert!(!diagnostic.contains("Bash: cd --"), "{diagnostic}");
}

#[cfg(unix)]
#[test]
fn nav_checkout_does_not_hint_a_locked_path_with_a_copied_worktree_pointer() {
    let fixture = Fixture::new();
    let source = fixture.root.join("nav-pointer-source");
    fixture.create_checkout(&source);
    fixture.run_git(&source, &["branch", "topic"]);
    assert!(
        fixture
            .run_butter(&source, &["init", "trunk"])
            .status
            .success()
    );
    assert!(
        fixture
            .run_butter(&source, &["track", "topic", "--parent", "trunk"])
            .status
            .success()
    );
    let stale = fixture.root.join("nav-pointer-stale");
    fixture.run_git(
        &source,
        &[
            "worktree",
            "add",
            "--quiet",
            stale.to_str().unwrap(),
            "topic",
        ],
    );
    fixture.run_git(&source, &["worktree", "lock", stale.to_str().unwrap()]);
    fs::remove_dir_all(&stale).unwrap();
    let destination = fixture.root.join("nav-pointer-destination");
    fixture.run_git(
        &source,
        &[
            "worktree",
            "add",
            "--force",
            "--quiet",
            destination.to_str().unwrap(),
            "topic",
        ],
    );
    let destination_admin = fs::read_to_string(destination.join(".git")).unwrap();
    fs::create_dir(&stale).unwrap();
    fs::write(stale.join(".git"), destination_admin).unwrap();
    let copied_pointer = fs::read_to_string(stale.join(".git")).unwrap();
    let source_head = fixture
        .run_git(
            &source,
            &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"],
        )
        .stdout;
    let destination_head = fixture
        .run_git(
            &destination,
            &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"],
        )
        .stdout;
    let metadata = fs::read(source.join(".git/butter-stacks")).unwrap();
    assert!(copied_pointer.contains("worktrees"));
    assert_eq!(
        fixture
            .run_git(
                &stale,
                &["rev-parse", "--path-format=absolute", "--show-toplevel"]
            )
            .stdout,
        fs::canonicalize(&stale)
            .unwrap()
            .to_str()
            .unwrap()
            .as_bytes()
            .iter()
            .copied()
            .chain(std::iter::once(b'\n'))
            .collect::<Vec<_>>()
    );
    assert_eq!(
        fixture
            .run_git(
                &destination,
                &["rev-parse", "--path-format=absolute", "--show-toplevel"]
            )
            .stdout,
        fs::canonicalize(&destination)
            .unwrap()
            .to_str()
            .unwrap()
            .as_bytes()
            .iter()
            .copied()
            .chain(std::iter::once(b'\n'))
            .collect::<Vec<_>>()
    );
    assert_ne!(stale, destination);
    assert_eq!(
        fixture
            .run_git(
                &stale,
                &["rev-parse", "--path-format=absolute", "--git-common-dir"]
            )
            .stdout,
        fixture
            .run_git(
                &destination,
                &["rev-parse", "--path-format=absolute", "--git-common-dir"]
            )
            .stdout
    );
    assert_eq!(
        fixture
            .run_git(&stale, &["rev-parse", "--absolute-git-dir"])
            .stdout,
        fixture
            .run_git(&destination, &["rev-parse", "--absolute-git-dir"])
            .stdout
    );
    assert_eq!(
        fixture
            .run_git(&stale, &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"])
            .stdout,
        b"refs/heads/topic\n"
    );

    let output = fixture.run_butter(&source, &["up"]);

    let diagnostic = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success());
    assert!(diagnostic.contains("Git switch failed"), "{diagnostic}");
    assert!(
        diagnostic
            .lines()
            .any(|line| line.contains("Branch is already checked out at")
                && line.contains("nav-pointer-destination")),
        "{diagnostic}"
    );
    assert!(
        !diagnostic
            .lines()
            .any(|line| line.contains("Branch is already checked out at")
                && line.contains("nav-pointer-stale")),
        "{diagnostic}"
    );
    assert_eq!(
        fs::read_to_string(stale.join(".git")).unwrap(),
        copied_pointer
    );
    assert_eq!(
        fixture
            .run_git(
                &source,
                &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"]
            )
            .stdout,
        source_head
    );
    assert_eq!(
        fixture
            .run_git(
                &destination,
                &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"]
            )
            .stdout,
        destination_head
    );
    assert_eq!(
        fs::read(source.join(".git/butter-stacks")).unwrap(),
        metadata
    );
}

#[cfg(unix)]
#[test]
fn nav_checkout_preserves_trailing_lf_path_in_escaped_hint() {
    use std::os::unix::ffi::{OsStrExt, OsStringExt};

    let fixture = Fixture::new();
    let checkout = fixture.root.join("nav-lf-primary");
    fixture.create_checkout(&checkout);
    fixture.run_git(&checkout, &["branch", "topic"]);
    assert!(
        fixture
            .run_butter(&checkout, &["init", "trunk"])
            .status
            .success()
    );
    assert!(
        fixture
            .run_butter(&checkout, &["track", "topic", "--parent", "trunk"])
            .status
            .success()
    );
    let name = std::ffi::OsString::from_vec(b"linked-lf-\n".to_vec());
    let linked = fixture.root.join(name);
    fixture.run_git(
        &checkout,
        &[
            "worktree",
            "add",
            "--quiet",
            linked.to_str().unwrap(),
            "topic",
        ],
    );

    let output = fixture.run_butter(&checkout, &["up"]);

    let diagnostic = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success());
    let prefix = linked.to_str().unwrap().strip_suffix('\n').unwrap();
    let expected = format!(
        "Branch is checked out at {prefix}\\x0a (path bytes escaped; no shell command provided)"
    );
    assert!(
        diagnostic.lines().any(|line| line == expected),
        "{diagnostic}"
    );
    assert!(!diagnostic.contains("Bash: cd --"), "{diagnostic}");
    assert!(linked.as_os_str().as_bytes().ends_with(b"\n"));
}

#[cfg(unix)]
#[test]
fn nav_checkout_fails_closed_when_current_root_cannot_be_identified() {
    use std::os::unix::fs::PermissionsExt;

    let fixture = Fixture::new();
    let checkout = fixture.root.join("nav-root-lookup");
    fixture.create_checkout(&checkout);
    fixture.run_git(&checkout, &["branch", "topic"]);
    assert!(
        fixture
            .run_butter(&checkout, &["init", "trunk"])
            .status
            .success()
    );
    assert!(
        fixture
            .run_butter(&checkout, &["track", "topic", "--parent", "trunk"])
            .status
            .success()
    );
    let linked = fixture.root.join("nav-root-occupied");
    fixture.run_git(
        &checkout,
        &[
            "worktree",
            "add",
            "--quiet",
            linked.to_str().unwrap(),
            "topic",
        ],
    );
    let shim_dir = fixture.root.join("root-lookup-git-shim");
    fs::create_dir(&shim_dir).unwrap();
    let real_git = std::env::split_paths(&fixture.path)
        .map(|directory| directory.join("git"))
        .find(|candidate| candidate.is_file())
        .unwrap();
    let shim = shim_dir.join("git");
    let script = format!(
        "#!/bin/sh\n\
         if [ \"$1\" = rev-parse ] && [ \"$2\" = --path-format=absolute ] && [ \"$3\" = --show-toplevel ]; then\n\
           printf 'root lookup unavailable\\n' >&2\n\
           exit 128\n\
         fi\n\
         exec {real_git} \"$@\"\n",
        real_git = shell_quote(real_git.as_os_str()),
    );
    let write_shim = Command::new("/bin/sh")
        .args(["-c", "printf '%s' \"$1\" > \"$2\"", "sh"])
        .arg(script)
        .arg(&shim)
        .output()
        .unwrap();
    assert!(
        write_shim.status.success(),
        "could not write Git shim: {}",
        String::from_utf8_lossy(&write_shim.stderr)
    );
    let mut permissions = fs::metadata(&shim).unwrap().permissions();
    permissions.set_mode(0o700);
    fs::set_permissions(&shim, permissions).unwrap();

    let output = fixture.run_butter_with_path(&checkout, &["up"], shim_dir.as_os_str());

    assert!(!output.status.success());
    let diagnostic = String::from_utf8_lossy(&output.stderr);
    assert!(diagnostic.contains("Git switch failed"), "{diagnostic}");
    assert!(
        diagnostic.contains("already used by worktree")
            || diagnostic.contains("already checked out at"),
        "{diagnostic}"
    );
    assert!(
        diagnostic.contains(linked.to_str().unwrap()),
        "{diagnostic}"
    );
    assert!(!diagnostic.contains("Bash: cd --"), "{diagnostic}");
    assert_eq!(
        fixture
            .run_git(
                &checkout,
                &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"]
            )
            .stdout,
        b"refs/heads/trunk\n"
    );
    assert_eq!(
        fixture
            .run_git(
                &linked,
                &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"]
            )
            .stdout,
        b"refs/heads/topic\n"
    );
}

#[test]
fn local_init_persists_and_reuses_the_selected_local_branch() {
    let fixture = Fixture::new();
    let checkout = fixture.root.join("init-checkout");
    fixture.create_checkout(&checkout);
    fixture.run_git(&checkout, &["branch", "release"]);
    let working_file = checkout.join("untouched.txt");
    fs::write(&working_file, "keep\n").expect("create fixture working file");
    let refs_before = fixture.run_git(&checkout, &["show-ref"]);
    let index_before = fs::read(checkout.join(".git/index")).expect("read fixture index");

    let first = fixture.run_butter(&checkout, &["init", "trunk"]);
    assert!(
        first.status.success(),
        "{}",
        String::from_utf8_lossy(&first.stderr)
    );
    let metadata = checkout.join(".git/butter-stacks");
    assert_eq!(
        fs::read_to_string(&metadata).unwrap(),
        "butter-stacks-v0\nrefs/heads/trunk\n"
    );

    let repeated = fixture.run_butter(&checkout, &["init", "trunk"]);
    assert!(
        repeated.status.success(),
        "{}",
        String::from_utf8_lossy(&repeated.stderr)
    );
    let rejected = fixture.run_butter(&checkout, &["init", "release"]);
    assert!(!rejected.status.success());
    assert_eq!(
        fs::read_to_string(metadata).unwrap(),
        "butter-stacks-v0\nrefs/heads/trunk\n"
    );
    assert_eq!(
        fixture.run_git(&checkout, &["show-ref"]).stdout,
        refs_before.stdout
    );
    assert_eq!(fs::read(checkout.join(".git/index")).unwrap(), index_before);
    assert_eq!(fs::read_to_string(working_file).unwrap(), "keep\n");
}

#[test]
fn git_requirement_guards_repository_commands_but_not_help_or_invalid_requests() {
    let fixture = Fixture::new();

    for args in [
        vec!["ls"],
        vec!["ls", "--long"],
        vec!["init"],
        vec!["init", "trunk"],
        vec!["track"],
        vec!["track", "feature", "--parent", "trunk"],
        vec!["create", "feature"],
        vec!["up"],
        vec!["down"],
        vec!["top"],
        vec!["bottom"],
    ] {
        let output = fixture.run_butter_without_git(&fixture.root, &args);
        assert!(!output.status.success(), "{args:?}");
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("Git 2.39 or newer is required"),
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(output.stdout.is_empty(), "{args:?}");
    }

    for (args, succeeds) in [
        (vec!["--help"], true),
        (vec!["-h"], true),
        (vec!["help"], true),
        (vec!["--version"], true),
        (vec!["-V"], true),
        (vec!["create", "--help"], true),
        (vec!["create", "-h"], true),
        (vec!["ls", "--help"], true),
        (vec!["ls", "-h"], true),
        (vec!["not-a-command"], false),
        (vec!["up", "extra"], false),
        (vec!["init", "trunk", "extra"], false),
        (vec!["create"], false),
        (vec!["create", "--invalid"], false),
    ] {
        let output = fixture.run_butter_without_git(&fixture.root, &args);
        assert_eq!(output.status.success(), succeeds, "{args:?}");
        if args[0] == "not-a-command" {
            let diagnostic = String::from_utf8_lossy(&output.stderr);
            assert!(diagnostic.starts_with("bs: "), "{diagnostic}");
            assert!(diagnostic.contains("unknown command"), "{diagnostic}");
        }
        assert!(!String::from_utf8_lossy(&output.stderr).contains("Git 2.39"));
    }
}

#[test]
fn ls_arguments_reject_invalid_requests_before_git() {
    let fixture = Fixture::new();

    for args in [
        vec!["ls", "--not-an-option"],
        vec!["ls", "branch"],
        vec!["ls", "-l", "-l"],
        vec!["ls", "-l", "--long"],
        vec!["ls", "--long", "--long"],
        vec!["ls", "--help", "--long"],
    ] {
        let output = fixture.run_butter_without_git(&fixture.root, &args);
        let diagnostic = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success(), "{args:?}");
        assert!(
            diagnostic.contains("invalid ls arguments"),
            "{args:?}: {diagnostic}"
        );
        assert!(!diagnostic.contains("Git 2.39"), "{args:?}: {diagnostic}");
        assert!(output.stdout.is_empty(), "{args:?}");
    }

    for args in [vec!["ls", "--help"], vec!["ls", "-h"]] {
        let output = fixture.run_butter_without_git(&fixture.root, &args);
        assert!(output.status.success(), "{args:?}");
        let help = String::from_utf8_lossy(&output.stdout);
        assert!(help.contains("Usage: bs ls [-l|--long]"), "{help}");
        assert!(help.contains("--long includes commit details"), "{help}");
    }
}

#[cfg(unix)]
#[test]
fn git_requirement_reports_unreadable_git_as_a_prerequisite_error() {
    let fixture = Fixture::new();
    let shim_dir = fixture.root.join("unreadable-git");
    fs::create_dir(&shim_dir).unwrap();
    fs::write(shim_dir.join("git"), "#!/bin/sh\nexit 0\n").unwrap();

    let output = fixture.run_butter_with_path(&fixture.root, &["ls"], shim_dir.as_os_str());

    let diagnostic = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success());
    assert!(
        diagnostic.contains("Git 2.39 or newer is required"),
        "{diagnostic}"
    );
    assert!(diagnostic.contains("PATH"), "{diagnostic}");
}

#[cfg(unix)]
#[test]
fn git_requirement_reports_unrecognized_version_safely() {
    use std::os::unix::fs::PermissionsExt;

    let fixture = Fixture::new();
    let shim_dir = fixture.root.join("malformed-git");
    fs::create_dir(&shim_dir).unwrap();
    let shim = shim_dir.join("git");
    fs::write(&shim, "#!/bin/sh\nprintf 'unexpected `version`\\n'\n").unwrap();
    let mut permissions = fs::metadata(&shim).unwrap().permissions();
    permissions.set_mode(0o700);
    fs::set_permissions(&shim, permissions).unwrap();

    let output = fixture.run_butter_with_path(&fixture.root, &["ls"], shim_dir.as_os_str());

    let diagnostic = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success());
    assert!(
        diagnostic.contains("could not determine Git version"),
        "{diagnostic}"
    );
    assert!(
        diagnostic.contains("unexpected \\x60version\\x60"),
        "{diagnostic}"
    );
    assert!(diagnostic.contains("PATH"), "{diagnostic}");
}

#[test]
fn local_init_rejects_revision_expressions_and_outside_worktrees() {
    let fixture = Fixture::new();
    let checkout = fixture.root.join("init-invalid");
    fixture.create_checkout(&checkout);
    for trunk in ["HEAD", "trunk~1", "missing"] {
        let output = fixture.run_butter(&checkout, &["init", trunk]);
        assert!(!output.status.success(), "{trunk}");
        assert!(!checkout.join(".git/butter-stacks").exists());
    }
    let outside = fixture.run_butter(&fixture.root, &["init", "trunk"]);
    assert!(!outside.status.success());
}

#[test]
fn local_init_rejects_bare_repositories_and_git_metadata_directories() {
    let fixture = Fixture::new();
    let checkout = fixture.root.join("init-not-worktree");
    fixture.create_checkout(&checkout);

    let metadata_output = fixture.run_butter(&checkout.join(".git"), &["init", "trunk"]);
    assert!(!metadata_output.status.success());
    assert!(
        String::from_utf8_lossy(&metadata_output.stderr).contains("not inside a Git working tree")
    );
    assert!(!checkout.join(".git/butter-stacks").exists());

    let bare = fixture.root.join("bare.git");
    fs::create_dir(&bare).expect("create bare repository");
    fixture.run_git(&bare, &["init", "--bare", "--quiet"]);
    fixture.run_git(
        &bare,
        &[
            "fetch",
            checkout.to_str().expect("UTF-8 fixture checkout"),
            "refs/heads/trunk:refs/heads/trunk",
        ],
    );
    let bare_trunk = fixture.run_git(&bare, &["show-ref", "--verify", "refs/heads/trunk"]);
    assert!(bare_trunk.status.success());
    let bare_output = fixture.run_butter(&bare, &["init", "trunk"]);
    assert!(!bare_output.status.success());
    assert!(String::from_utf8_lossy(&bare_output.stderr).contains("not inside a Git working tree"));
    assert!(!bare.join("butter-stacks").exists());
}

#[cfg(unix)]
#[test]
fn local_init_rejects_a_stale_trunk_ref_when_metadata_already_matches() {
    let fixture = Fixture::new();
    let checkout = fixture.root.join("init-stale-ref");
    fixture.create_checkout(&checkout);
    let old_oid = String::from_utf8(
        fixture
            .run_git(&checkout, &["rev-parse", "refs/heads/trunk"])
            .stdout,
    )
    .unwrap()
    .trim()
    .to_owned();
    fixture.run_git(
        &checkout,
        &[
            "-c",
            "user.name=Butter Tests",
            "-c",
            "user.email=butter-tests@example.invalid",
            "commit",
            "--allow-empty",
            "--quiet",
            "-m",
            "moved trunk tip",
        ],
    );
    let moved_oid = String::from_utf8(
        fixture
            .run_git(&checkout, &["rev-parse", "refs/heads/trunk"])
            .stdout,
    )
    .unwrap()
    .trim()
    .to_owned();
    fixture.run_git(&checkout, &["update-ref", "refs/heads/trunk", &old_oid]);
    let initial = fixture.run_butter(&checkout, &["init", "trunk"]);
    assert!(initial.status.success());
    let metadata_path = checkout.join(".git/butter-stacks");
    let original_metadata =
        fs::read(&metadata_path).expect("read initialized metadata before moving ref");

    let shim_dir = fixture.root.join("git-shim");
    fs::create_dir(&shim_dir).expect("create controlled PATH shim directory");
    let real_git = std::env::split_paths(&fixture.path)
        .map(|directory| directory.join("git"))
        .find(|candidate| candidate.is_file())
        .expect("find real Git executable in test PATH");
    let marker = fixture.root.join("git-shim-moved-ref");
    let script = format!(
        "#!/bin/sh\n\
         if [ \"$1\" = show-ref ] && [ \"$2\" = --verify ] && [ \"$3\" = --hash ] && [ \"$4\" = refs/heads/trunk ] && [ ! -e {marker} ]; then\n\
           output=$({real_git} \"$@\") || exit $?\n\
           printf '%s\\n' \"$output\"\n\
           {real_git} update-ref refs/heads/trunk {moved_oid} \"$output\" || exit $?\n\
           : > {marker}\n\
           exit 0\n\
         fi\n\
         exec {real_git} \"$@\"\n",
        marker = shell_quote(marker.as_os_str()),
        real_git = shell_quote(real_git.as_os_str()),
        moved_oid = shell_quote(OsStr::new(&moved_oid)),
    );
    let shim = shim_dir.join("git");
    fs::write(&shim, script).expect("write narrow Git PATH shim");
    let mut permissions = fs::metadata(&shim).unwrap().permissions();
    permissions.set_mode(0o700);
    fs::set_permissions(&shim, permissions).expect("make Git PATH shim executable");

    let raced = fixture.run_butter_with_path(&checkout, &["init", "trunk"], shim_dir.as_os_str());

    assert!(
        marker.exists(),
        "shim must move the trunk after first old-OID output"
    );
    assert!(!raced.status.success());
    assert!(String::from_utf8_lossy(&raced.stderr).contains("stale"));
    assert_eq!(fs::read(&metadata_path).unwrap(), original_metadata);
    let current_oid = fixture.run_git(&checkout, &["rev-parse", "refs/heads/trunk"]);
    assert_eq!(
        String::from_utf8(current_oid.stdout).unwrap().trim(),
        moved_oid
    );
}

#[cfg(unix)]
#[test]
fn local_track_same_trunk_init_preserves_populated_rows_and_detects_stale_trunk() {
    let fixture = Fixture::new();
    let checkout = fixture.root.join("track-populated-init");
    fixture.create_checkout(&checkout);
    fixture.run_git(&checkout, &["branch", "topic"]);
    fixture.run_git(
        &checkout,
        &[
            "-c",
            "user.name=Butter Tests",
            "-c",
            "user.email=butter-tests@example.invalid",
            "commit",
            "--allow-empty",
            "--quiet",
            "-m",
            "topic",
        ],
    );
    let cutoff = String::from_utf8(
        fixture
            .run_git(&checkout, &["merge-base", "topic", "trunk"])
            .stdout,
    )
    .unwrap()
    .trim()
    .to_owned();
    let topic_tip = String::from_utf8(fixture.run_git(&checkout, &["rev-parse", "topic"]).stdout)
        .unwrap()
        .trim()
        .to_owned();
    let metadata = checkout.join(".git/butter-stacks");
    let original = format!(
        "butter-stacks-v0\nrefs/heads/trunk\nrefs/heads/topic\trefs/heads/trunk\t{cutoff}\n"
    );
    fs::write(&metadata, &original).expect("write populated fixture metadata");

    let repeated = fixture.run_butter(&checkout, &["init", "trunk"]);
    assert!(repeated.status.success());
    assert_eq!(fs::read_to_string(&metadata).unwrap(), original);

    fixture.run_git(
        &checkout,
        &[
            "-c",
            "user.name=Butter Tests",
            "-c",
            "user.email=butter-tests@example.invalid",
            "commit",
            "--allow-empty",
            "--quiet",
            "-m",
            "moved trunk tip",
        ],
    );
    let moved_oid = String::from_utf8(fixture.run_git(&checkout, &["rev-parse", "trunk"]).stdout)
        .unwrap()
        .trim()
        .to_owned();
    fixture.run_git(&checkout, &["update-ref", "refs/heads/trunk", &cutoff]);

    let shim_dir = fixture.root.join("populated-init-git-shim");
    fs::create_dir(&shim_dir).expect("create controlled Git shim directory");
    let real_git = std::env::split_paths(&fixture.path)
        .map(|directory| directory.join("git"))
        .find(|candidate| candidate.is_file())
        .expect("find real Git executable in test PATH");
    let marker = fixture.root.join("populated-init-git-shim-marker");
    let script = format!(
        "#!/bin/sh\n\
         if [ \"$1\" = show-ref ] && [ \"$2\" = --verify ] && [ \"$3\" = --hash ] && [ \"$4\" = refs/heads/trunk ] && [ ! -e {marker} ]; then\n\
           output=$({real_git} \"$@\") || exit $?\n\
           printf '%s\\n' \"$output\"\n\
           {real_git} update-ref refs/heads/trunk {moved_oid} \"$output\" || exit $?\n\
           : > {marker}\n\
           exit 0\n\
         fi\n\
         exec {real_git} \"$@\"\n",
        marker = shell_quote(marker.as_os_str()),
        real_git = shell_quote(real_git.as_os_str()),
        moved_oid = shell_quote(OsStr::new(&moved_oid)),
    );
    let shim = shim_dir.join("git");
    fs::write(&shim, script).expect("write narrow Git PATH shim");
    let mut permissions = fs::metadata(&shim).unwrap().permissions();
    permissions.set_mode(0o700);
    fs::set_permissions(&shim, permissions).expect("make Git shim executable");

    let raced = fixture.run_butter_with_path(&checkout, &["init", "trunk"], shim_dir.as_os_str());

    assert!(
        marker.exists(),
        "shim must move trunk after observed old OID"
    );
    assert!(!raced.status.success());
    assert!(String::from_utf8_lossy(&raced.stderr).contains("stale"));
    assert_eq!(fs::read(&metadata).unwrap(), original.as_bytes());
    assert_eq!(
        String::from_utf8(
            fixture
                .run_git(&checkout, &["rev-parse", "refs/heads/trunk"])
                .stdout
        )
        .unwrap()
        .trim(),
        moved_oid
    );
    assert_eq!(
        String::from_utf8(
            fixture
                .run_git(&checkout, &["rev-parse", "refs/heads/topic"])
                .stdout
        )
        .unwrap()
        .trim(),
        topic_tip
    );
}

#[test]
fn local_init_ignores_inherited_git_common_dir_overrides() {
    const PROBE_MARKER: &str = "BUTTER_TEST_INIT_GIT_COMMON_DIR_PROBE";
    if std::env::var_os(PROBE_MARKER).is_some() {
        let fixture = Fixture::new();
        let checkout = fixture.root.join("checkout");
        fixture.create_checkout(&checkout);
        let initialized = Command::new(env!("CARGO_BIN_EXE_bs"))
            .args(["init", "trunk"])
            .current_dir(&checkout)
            .env("PATH", &fixture.path)
            .env("HOME", &fixture.home)
            .env("TMPDIR", &fixture.root)
            .output()
            .expect("run init with inherited Git selectors");
        assert!(initialized.status.success());
        assert!(checkout.join(".git/butter-stacks").is_file());
        return;
    }

    let fixture = Fixture::new();
    let unrelated = fixture.root.join("unrelated-common-dir");
    fs::create_dir(&unrelated).expect("create controlled Git common-dir override");
    for is_combined_override in [false, true] {
        let mut probe = Command::new(std::env::current_exe().expect("resolve test binary"));
        probe
            .args([
                "--exact",
                "local_init_ignores_inherited_git_common_dir_overrides",
                "--nocapture",
            ])
            .env_clear()
            .env("PATH", &fixture.path)
            .env("HOME", &fixture.home)
            .env("TMPDIR", &fixture.root)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env(PROBE_MARKER, "1")
            .env("GIT_COMMON_DIR", &unrelated);
        if is_combined_override {
            probe
                .env("GIT_DIR", &unrelated)
                .env("GIT_WORK_TREE", &unrelated)
                .env("GIT_INDEX_FILE", unrelated.join("index"));
        }
        let output = probe
            .output()
            .expect("run controlled inherited-Git-selector probe");
        assert!(
            output.status.success(),
            "probe failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    assert!(
        fs::read_dir(&unrelated).unwrap().next().is_none(),
        "unrelated common directory must remain unchanged"
    );
}

#[cfg(unix)]
#[test]
fn local_track_init_preserves_trailing_space_in_common_directory() {
    let fixture = Fixture::new();
    let checkout = fixture.root.join("checkout-with-separate-git-dir");
    fs::create_dir(&checkout).expect("create checkout");
    let common_dir = fixture.root.join("git common dir ");
    fixture.run_git(
        &checkout,
        &[
            "init",
            "--quiet",
            "--separate-git-dir",
            common_dir.to_str().expect("UTF-8 common directory"),
        ],
    );
    fixture.run_git(
        &checkout,
        &[
            "-c",
            "user.name=Butter Tests",
            "-c",
            "user.email=butter-tests@example.invalid",
            "commit",
            "--allow-empty",
            "--quiet",
            "-m",
            "fixture",
        ],
    );
    fixture.run_git(&checkout, &["branch", "-m", "trunk"]);

    let initialized = fixture.run_butter(&checkout, &["init", "trunk"]);

    assert!(
        initialized.status.success(),
        "{}",
        String::from_utf8_lossy(&initialized.stderr)
    );
    assert_eq!(
        fs::read_to_string(common_dir.join("butter-stacks")).unwrap(),
        "butter-stacks-v0\nrefs/heads/trunk\n"
    );
    fixture.run_git(&checkout, &["branch", "topic"]);
    let tracked = fixture.run_butter(&checkout, &["track", "topic", "--parent", "trunk"]);
    assert!(
        tracked.status.success(),
        "{}",
        String::from_utf8_lossy(&tracked.stderr)
    );
    assert_eq!(
        fs::read_to_string(common_dir.join("butter-stacks"))
            .unwrap()
            .lines()
            .count(),
        3
    );
    assert!(!fixture.root.join("git common dir/butter-stacks").exists());
}

#[test]
fn local_track_resolves_attached_branch_when_tag_has_the_same_short_name() {
    let fixture = Fixture::new();
    let checkout = fixture.root.join("branch-tag-name-collision");
    fixture.create_checkout(&checkout);
    fixture.run_git(&checkout, &["branch", "topic"]);
    fixture.run_git(&checkout, &["checkout", "--quiet", "topic"]);
    fixture.run_git(
        &checkout,
        &[
            "-c",
            "user.name=Butter Tests",
            "-c",
            "user.email=butter-tests@example.invalid",
            "tag",
            "-a",
            "topic",
            "-m",
            "same short tag name",
            "trunk",
        ],
    );
    fixture.run_butter(&checkout, &["init", "trunk"]);
    let trunk_oid = String::from_utf8(fixture.run_git(&checkout, &["rev-parse", "trunk"]).stdout)
        .unwrap()
        .trim()
        .to_owned();

    let tracked = fixture.run_butter(&checkout, &["track", "--parent", "trunk"]);

    assert!(
        tracked.status.success(),
        "{}",
        String::from_utf8_lossy(&tracked.stderr)
    );
    assert_eq!(
        fs::read_to_string(checkout.join(".git/butter-stacks")).unwrap(),
        format!(
            "butter-stacks-v0\nrefs/heads/trunk\nrefs/heads/topic\trefs/heads/trunk\t{trunk_oid}\n"
        )
    );
}

#[test]
fn local_track_rejects_annotated_tag_object_as_stored_cutoff() {
    let fixture = Fixture::new();
    let checkout = fixture.root.join("tag-object-cutoff");
    fixture.create_checkout(&checkout);
    fixture.run_git(&checkout, &["branch", "topic"]);
    fixture.run_git(&checkout, &["checkout", "--quiet", "topic"]);
    fixture.run_git(
        &checkout,
        &[
            "-c",
            "user.name=Butter Tests",
            "-c",
            "user.email=butter-tests@example.invalid",
            "commit",
            "--allow-empty",
            "--quiet",
            "-m",
            "topic",
        ],
    );
    fixture.run_butter(&checkout, &["init", "trunk"]);
    fixture.run_git(
        &checkout,
        &[
            "-c",
            "user.name=Butter Tests",
            "-c",
            "user.email=butter-tests@example.invalid",
            "tag",
            "-a",
            "cutoff-tag",
            "-m",
            "annotated cutoff object",
            "trunk",
        ],
    );
    let tag_oid = String::from_utf8(
        fixture
            .run_git(&checkout, &["rev-parse", "refs/tags/cutoff-tag"])
            .stdout,
    )
    .unwrap()
    .trim()
    .to_owned();
    let tag_type = String::from_utf8(
        fixture
            .run_git(&checkout, &["cat-file", "-t", &tag_oid])
            .stdout,
    )
    .unwrap()
    .trim()
    .to_owned();
    assert_eq!(tag_type, "tag");
    assert!(
        fixture
            .run_git(
                &checkout,
                &["cat-file", "-e", &format!("{tag_oid}^{{commit}}")],
            )
            .status
            .success()
    );
    assert!(
        fixture
            .run_git(
                &checkout,
                &["merge-base", "--is-ancestor", &tag_oid, "topic"],
            )
            .status
            .success()
    );
    let metadata = checkout.join(".git/butter-stacks");
    let invalid = format!(
        "butter-stacks-v0\nrefs/heads/trunk\nrefs/heads/topic\trefs/heads/trunk\t{tag_oid}\n"
    );
    fs::write(&metadata, &invalid).expect("write annotated-tag cutoff fixture");

    let rejected = fixture.run_butter(&checkout, &["track", "topic"]);

    assert!(!rejected.status.success());
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("not a commit"));
    assert_eq!(fs::read(&metadata).unwrap(), invalid.as_bytes());
}

#[test]
fn local_track_same_tip_accepts_a_distinct_tracked_parent() {
    let fixture = Fixture::new();
    let checkout = fixture.root.join("same-tip-parent");
    fixture.create_checkout(&checkout);
    let initialized = fixture.run_butter(&checkout, &["init", "trunk"]);
    assert!(
        initialized.status.success(),
        "{}",
        String::from_utf8_lossy(&initialized.stderr)
    );
    let trunk_oid = String::from_utf8(fixture.run_git(&checkout, &["rev-parse", "trunk"]).stdout)
        .unwrap()
        .trim()
        .to_owned();
    fixture.run_git(&checkout, &["branch", "parent"]);
    fixture.run_git(&checkout, &["checkout", "--quiet", "parent"]);
    fixture.run_git(
        &checkout,
        &[
            "-c",
            "user.name=Butter Tests",
            "-c",
            "user.email=butter-tests@example.invalid",
            "commit",
            "--allow-empty",
            "--quiet",
            "-m",
            "parent advance",
        ],
    );
    let parent_tracked = fixture.run_butter(&checkout, &["track", "parent", "--parent", "trunk"]);
    assert!(
        parent_tracked.status.success(),
        "{}",
        String::from_utf8_lossy(&parent_tracked.stderr)
    );
    fixture.run_git(&checkout, &["branch", "fresh"]);
    fixture.run_git(&checkout, &["branch", "decoy"]);
    fixture.run_git(&checkout, &["checkout", "--quiet", "fresh"]);
    let shared_oid = String::from_utf8(fixture.run_git(&checkout, &["rev-parse", "fresh"]).stdout)
        .unwrap()
        .trim()
        .to_owned();
    assert_eq!(
        String::from_utf8(fixture.run_git(&checkout, &["rev-parse", "parent"]).stdout)
            .unwrap()
            .trim(),
        shared_oid
    );
    assert_eq!(
        String::from_utf8(fixture.run_git(&checkout, &["rev-parse", "decoy"]).stdout)
            .unwrap()
            .trim(),
        shared_oid
    );
    let metadata = checkout.join(".git/butter-stacks");
    let before = fs::read(&metadata).unwrap();
    let index = checkout.join(".git/index");
    let worktree_file = checkout.join("dirty.txt");
    fs::write(&worktree_file, "unstaged worktree state\n").unwrap();
    fs::write(checkout.join("staged.txt"), "staged index state\n").unwrap();
    fixture.run_git(&checkout, &["add", "staged.txt"]);
    let refs_before = fixture.run_git(&checkout, &["show-ref"]).stdout;
    let head_ref_before = fixture
        .run_git(&checkout, &["symbolic-ref", "--quiet", "HEAD"])
        .stdout;
    let head_oid_before = fixture.run_git(&checkout, &["rev-parse", "HEAD"]).stdout;
    let reflog_before = fixture
        .run_git(&checkout, &["reflog", "--all", "--format=%H %gD"])
        .stdout;
    let objects_before = fixture
        .run_git(
            &checkout,
            &[
                "cat-file",
                "--batch-all-objects",
                "--batch-check=%(objectname)",
            ],
        )
        .stdout;
    let index_before = fs::read(&index).unwrap();
    let worktree_before = fs::read(&worktree_file).unwrap();
    let staged_worktree_before = fs::read(checkout.join("staged.txt")).unwrap();

    let tracked = fixture.run_butter(&checkout, &["track", "fresh", "--parent", "parent"]);

    assert!(
        tracked.status.success(),
        "{}",
        String::from_utf8_lossy(&tracked.stderr)
    );
    assert_eq!(
        fs::read_to_string(&metadata).unwrap(),
        format!(
            "butter-stacks-v0\nrefs/heads/trunk\nrefs/heads/fresh\trefs/heads/parent\t{shared_oid}\nrefs/heads/parent\trefs/heads/trunk\t{trunk_oid}\n"
        )
    );
    assert_ne!(fs::read(&metadata).unwrap(), before);
    assert_eq!(
        fixture.run_git(&checkout, &["show-ref"]).stdout,
        refs_before
    );
    assert_eq!(
        fixture
            .run_git(&checkout, &["symbolic-ref", "--quiet", "HEAD"])
            .stdout,
        head_ref_before
    );
    assert_eq!(
        fixture.run_git(&checkout, &["rev-parse", "HEAD"]).stdout,
        head_oid_before
    );
    assert_eq!(
        fixture
            .run_git(&checkout, &["reflog", "--all", "--format=%H %gD"])
            .stdout,
        reflog_before
    );
    assert_eq!(
        fixture
            .run_git(
                &checkout,
                &[
                    "cat-file",
                    "--batch-all-objects",
                    "--batch-check=%(objectname)"
                ],
            )
            .stdout,
        objects_before
    );
    assert_eq!(fs::read(index).unwrap(), index_before);
    assert_eq!(fs::read(worktree_file).unwrap(), worktree_before);
    assert_eq!(
        fs::read(checkout.join("staged.txt")).unwrap(),
        staged_worktree_before
    );
    assert!(!checkout.join(".git/butter-stacks.lock").exists());
}

#[test]
fn local_track_same_tip_rejects_invalid_choices_without_writing() {
    let fixture = Fixture::new();
    let cases = [
        (
            "self",
            vec!["track", "target", "--parent", "target"],
            "creates a cycle",
        ),
        (
            "cycle",
            vec![
                "track", "target", "--parent", "loop", "--parent", "target", "--parent", "trunk",
            ],
            "creates a cycle",
        ),
        (
            "incomplete",
            vec!["track", "target", "--parent", "lonely"],
            "must end at the trunk or an already tracked branch",
        ),
        (
            "non-ancestor",
            vec!["track", "target", "--parent", "unrelated"],
            "is not an ancestor",
        ),
        (
            "no-parent",
            vec!["track", "target"],
            "interactive selection requires a terminal",
        ),
    ];

    for (name, args, diagnostic) in cases {
        let checkout = fixture.root.join(format!("invalid-{name}"));
        fixture.create_checkout(&checkout);
        fixture.run_butter(&checkout, &["init", "trunk"]);
        for branch in ["target", "loop", "lonely"] {
            fixture.run_git(&checkout, &["branch", branch]);
        }
        if name == "non-ancestor" {
            fixture.run_git(&checkout, &["checkout", "--orphan", "unrelated"]);
            fixture.run_git(
                &checkout,
                &[
                    "-c",
                    "user.name=Butter Tests",
                    "-c",
                    "user.email=butter-tests@example.invalid",
                    "commit",
                    "--allow-empty",
                    "--quiet",
                    "-m",
                    "unrelated",
                ],
            );
        }
        fixture.run_git(&checkout, &["checkout", "--quiet", "target"]);
        let metadata = checkout.join(".git/butter-stacks");
        let metadata_before = fs::read(&metadata).unwrap();
        let refs_before = fixture.run_git(&checkout, &["show-ref"]).stdout;
        let head_ref_before = fixture
            .run_git(&checkout, &["symbolic-ref", "--quiet", "HEAD"])
            .stdout;
        let head_oid_before = fixture.run_git(&checkout, &["rev-parse", "HEAD"]).stdout;
        let reflog_before = fixture
            .run_git(&checkout, &["reflog", "--all", "--format=%H %gD"])
            .stdout;
        let index_before = fs::read(checkout.join(".git/index")).unwrap();
        let worktree_before = fixture
            .run_git(&checkout, &["status", "--porcelain"])
            .stdout;
        let objects_before = fixture
            .run_git(
                &checkout,
                &[
                    "cat-file",
                    "--batch-all-objects",
                    "--batch-check=%(objectname)",
                ],
            )
            .stdout;

        let rejected = fixture.run_butter(&checkout, &args);

        assert!(!rejected.status.success(), "{name}");
        assert!(
            String::from_utf8_lossy(&rejected.stderr).contains(diagnostic),
            "{name}: {}",
            String::from_utf8_lossy(&rejected.stderr)
        );
        assert_eq!(fs::read(&metadata).unwrap(), metadata_before, "{name}");
        assert_eq!(
            fixture.run_git(&checkout, &["show-ref"]).stdout,
            refs_before,
            "{name}"
        );
        assert_eq!(
            fixture
                .run_git(&checkout, &["symbolic-ref", "--quiet", "HEAD"])
                .stdout,
            head_ref_before,
            "{name}"
        );
        assert_eq!(
            fixture.run_git(&checkout, &["rev-parse", "HEAD"]).stdout,
            head_oid_before,
            "{name}"
        );
        assert_eq!(
            fixture
                .run_git(&checkout, &["reflog", "--all", "--format=%H %gD"])
                .stdout,
            reflog_before,
            "{name}"
        );
        assert_eq!(
            fs::read(checkout.join(".git/index")).unwrap(),
            index_before,
            "{name}"
        );
        assert_eq!(
            fixture
                .run_git(&checkout, &["status", "--porcelain"])
                .stdout,
            worktree_before,
            "{name}"
        );
        assert_eq!(
            fixture
                .run_git(
                    &checkout,
                    &[
                        "cat-file",
                        "--batch-all-objects",
                        "--batch-check=%(objectname)"
                    ],
                )
                .stdout,
            objects_before,
            "{name}"
        );
        assert!(!checkout.join(".git/butter-stacks.lock").exists(), "{name}");
    }
}

#[test]
fn local_track_same_tip_accepts_sha256_parent_and_cutoff() {
    let fixture = Fixture::new();
    let checkout = fixture.root.join("same-tip-sha256");
    fs::create_dir(&checkout).expect("create sha256 checkout");
    fixture.run_git(&checkout, &["init", "--quiet", "--object-format=sha256"]);
    fixture.run_git(
        &checkout,
        &[
            "-c",
            "user.name=Butter Tests",
            "-c",
            "user.email=butter-tests@example.invalid",
            "commit",
            "--allow-empty",
            "--quiet",
            "-m",
            "trunk",
        ],
    );
    fixture.run_git(&checkout, &["branch", "-m", "trunk"]);
    let trunk_oid = String::from_utf8(fixture.run_git(&checkout, &["rev-parse", "trunk"]).stdout)
        .unwrap()
        .trim()
        .to_owned();
    fixture.run_git(&checkout, &["branch", "parent"]);
    fixture.run_git(&checkout, &["checkout", "--quiet", "parent"]);
    fixture.run_git(
        &checkout,
        &[
            "-c",
            "user.name=Butter Tests",
            "-c",
            "user.email=butter-tests@example.invalid",
            "commit",
            "--allow-empty",
            "--quiet",
            "-m",
            "parent",
        ],
    );
    let setup = fixture.run_butter(&checkout, &["init", "trunk"]);
    assert!(
        setup.status.success(),
        "{}",
        String::from_utf8_lossy(&setup.stderr)
    );
    let setup = fixture.run_butter(&checkout, &["track", "parent", "--parent", "trunk"]);
    assert!(
        setup.status.success(),
        "{}",
        String::from_utf8_lossy(&setup.stderr)
    );
    fixture.run_git(&checkout, &["branch", "fresh"]);
    fixture.run_git(&checkout, &["checkout", "--quiet", "fresh"]);
    let shared_oid = String::from_utf8(fixture.run_git(&checkout, &["rev-parse", "fresh"]).stdout)
        .unwrap()
        .trim()
        .to_owned();

    let tracked = fixture.run_butter(&checkout, &["track", "fresh", "--parent", "parent"]);

    assert!(
        tracked.status.success(),
        "{}",
        String::from_utf8_lossy(&tracked.stderr)
    );
    assert_eq!(trunk_oid.len(), 64);
    assert_eq!(shared_oid.len(), 64);
    assert_eq!(
        fs::read_to_string(checkout.join(".git/butter-stacks")).unwrap(),
        format!(
            "butter-stacks-v0\nrefs/heads/trunk\nrefs/heads/fresh\trefs/heads/parent\t{shared_oid}\nrefs/heads/parent\trefs/heads/trunk\t{trunk_oid}\n"
        )
    );
}

#[test]
fn local_track_same_tip_accepts_complete_equal_tip_chain() {
    let fixture = Fixture::new();
    let checkout = fixture.root.join("same-tip-chain");
    fixture.create_checkout(&checkout);
    let setup = fixture.run_butter(&checkout, &["init", "trunk"]);
    assert!(
        setup.status.success(),
        "{}",
        String::from_utf8_lossy(&setup.stderr)
    );
    fixture.run_git(&checkout, &["branch", "topic"]);
    fixture.run_git(&checkout, &["branch", "same-tip"]);
    let tip = String::from_utf8(fixture.run_git(&checkout, &["rev-parse", "trunk"]).stdout)
        .unwrap()
        .trim()
        .to_owned();

    let tracked = fixture.run_butter(
        &checkout,
        &[
            "track", "topic", "--parent", "same-tip", "--parent", "trunk",
        ],
    );

    assert!(
        tracked.status.success(),
        "{}",
        String::from_utf8_lossy(&tracked.stderr)
    );
    assert_eq!(
        fs::read_to_string(checkout.join(".git/butter-stacks")).unwrap(),
        format!(
            "butter-stacks-v0\nrefs/heads/trunk\nrefs/heads/same-tip\trefs/heads/trunk\t{tip}\nrefs/heads/topic\trefs/heads/same-tip\t{tip}\n"
        )
    );
}

#[test]
fn local_track_explicit_chain_uses_cutoffs_and_shared_worktree_metadata() {
    let fixture = Fixture::new();
    let checkout = fixture.root.join("explicit-stack");
    fixture.create_checkout(&checkout);
    fixture.run_butter(&checkout, &["init", "trunk"]);
    fixture.run_git(&checkout, &["branch", "middle"]);
    fixture.run_git(&checkout, &["checkout", "--quiet", "middle"]);
    fixture.run_git(
        &checkout,
        &[
            "-c",
            "user.name=Butter Tests",
            "-c",
            "user.email=butter-tests@example.invalid",
            "commit",
            "--allow-empty",
            "--quiet",
            "-m",
            "middle",
        ],
    );
    let middle_oid = String::from_utf8(fixture.run_git(&checkout, &["rev-parse", "middle"]).stdout)
        .unwrap()
        .trim()
        .to_owned();
    fixture.run_git(&checkout, &["branch", "topic"]);
    fixture.run_git(&checkout, &["checkout", "--quiet", "topic"]);
    fixture.run_git(
        &checkout,
        &[
            "-c",
            "user.name=Butter Tests",
            "-c",
            "user.email=butter-tests@example.invalid",
            "commit",
            "--allow-empty",
            "--quiet",
            "-m",
            "topic",
        ],
    );
    fixture.run_git(&checkout, &["branch", "sibling", "topic"]);
    fixture.run_git(&checkout, &["checkout", "--quiet", "sibling"]);
    fixture.run_git(
        &checkout,
        &[
            "-c",
            "user.name=Butter Tests",
            "-c",
            "user.email=butter-tests@example.invalid",
            "commit",
            "--allow-empty",
            "--quiet",
            "-m",
            "sibling",
        ],
    );
    fixture.run_git(&checkout, &["checkout", "--quiet", "trunk"]);
    fixture.run_git(
        &checkout,
        &[
            "-c",
            "user.name=Butter Tests",
            "-c",
            "user.email=butter-tests@example.invalid",
            "commit",
            "--allow-empty",
            "--quiet",
            "-m",
            "independent trunk advance",
        ],
    );
    let trunk_oid = String::from_utf8(fixture.run_git(&checkout, &["rev-parse", "trunk"]).stdout)
        .unwrap()
        .trim()
        .to_owned();
    let trunk_merge_bases = String::from_utf8(
        fixture
            .run_git(&checkout, &["merge-base", "--all", "middle", "trunk"])
            .stdout,
    )
    .unwrap();
    let mut trunk_merge_bases = trunk_merge_bases.lines();
    let trunk_cutoff_oid = trunk_merge_bases.next().unwrap().to_owned();
    assert!(trunk_merge_bases.next().is_none());
    assert_ne!(trunk_oid, trunk_cutoff_oid);
    fixture.run_git(&checkout, &["checkout", "--quiet", "topic"]);
    let topic_oid = String::from_utf8(fixture.run_git(&checkout, &["rev-parse", "topic"]).stdout)
        .unwrap()
        .trim()
        .to_owned();
    let linked = fixture.root.join("middle-linked");
    fixture.run_git(
        &checkout,
        &[
            "worktree",
            "add",
            "--quiet",
            linked.to_str().expect("UTF-8 linked worktree path"),
            "middle",
        ],
    );
    let refs_before = fixture.run_git(&checkout, &["show-ref"]).stdout;
    let checkout_head_before = fixture
        .run_git(&checkout, &["symbolic-ref", "--quiet", "HEAD"])
        .stdout;
    let linked_head_before = fixture
        .run_git(&linked, &["symbolic-ref", "--quiet", "HEAD"])
        .stdout;
    let index_before = fs::read(checkout.join(".git/index")).unwrap();
    let working_file = checkout.join("unmodified-working-file.txt");
    fs::write(&working_file, "keep this file\n").unwrap();
    let working_bytes = fs::read(&working_file).unwrap();
    let metadata = checkout.join(".git/butter-stacks");
    let initial_metadata = fs::read(&metadata).unwrap();

    let short_chain = fixture.run_butter(&checkout, &["track", "topic", "--parent", "middle"]);
    assert!(!short_chain.status.success());
    assert_eq!(fs::read(&metadata).unwrap(), initial_metadata);
    let missing_target = fixture.run_butter(&checkout, &["track", "missing", "--parent", "trunk"]);
    assert!(!missing_target.status.success());
    assert_eq!(fs::read(&metadata).unwrap(), initial_metadata);

    let tracked = fixture.run_butter(
        &checkout,
        &["track", "--parent", "middle", "--parent", "trunk"],
    );

    assert!(
        tracked.status.success(),
        "{}",
        String::from_utf8_lossy(&tracked.stderr)
    );
    let expected = format!(
        "butter-stacks-v0\nrefs/heads/trunk\nrefs/heads/middle\trefs/heads/trunk\t{trunk_cutoff_oid}\nrefs/heads/topic\trefs/heads/middle\t{middle_oid}\n"
    );
    assert_eq!(fs::read_to_string(&metadata).unwrap(), expected);
    assert_eq!(
        fixture.run_git(&checkout, &["show-ref"]).stdout,
        refs_before
    );
    assert_eq!(fs::read(checkout.join(".git/index")).unwrap(), index_before);
    assert_eq!(fs::read(&working_file).unwrap(), working_bytes);
    assert_eq!(
        fixture
            .run_git(&checkout, &["symbolic-ref", "--quiet", "HEAD"])
            .stdout,
        checkout_head_before
    );
    assert_eq!(
        fixture
            .run_git(&linked, &["symbolic-ref", "--quiet", "HEAD"])
            .stdout,
        linked_head_before
    );
    assert_eq!(
        String::from_utf8(fixture.run_git(&checkout, &["rev-parse", "topic"]).stdout)
            .unwrap()
            .trim(),
        topic_oid
    );
    let linked_read = fixture.run_butter(&linked, &["track", "topic"]);
    assert!(linked_read.status.success());
    assert_eq!(fs::read_to_string(&metadata).unwrap(), expected);

    let redundant_parent = fixture.run_butter(
        &checkout,
        &[
            "track", "sibling", "--parent", "middle", "--parent", "trunk",
        ],
    );
    assert!(!redundant_parent.status.success());
    assert!(String::from_utf8_lossy(&redundant_parent.stderr).contains("below a tracked anchor"));
    assert_eq!(fs::read_to_string(&metadata).unwrap(), expected);
    let tracked_against_anchor =
        fixture.run_butter(&checkout, &["track", "sibling", "--parent", "topic"]);
    assert!(
        tracked_against_anchor.status.success(),
        "{}",
        String::from_utf8_lossy(&tracked_against_anchor.stderr)
    );
    let expected_with_sibling = format!(
        "butter-stacks-v0\nrefs/heads/trunk\nrefs/heads/middle\trefs/heads/trunk\t{trunk_cutoff_oid}\nrefs/heads/sibling\trefs/heads/topic\t{topic_oid}\nrefs/heads/topic\trefs/heads/middle\t{middle_oid}\n"
    );
    assert_eq!(
        fs::read_to_string(&metadata).unwrap(),
        expected_with_sibling
    );
    fixture.run_git(&checkout, &["branch", "independent", "trunk"]);
    let independent_root =
        fixture.run_butter(&checkout, &["track", "independent", "--parent", "trunk"]);
    assert!(
        independent_root.status.success(),
        "{}",
        String::from_utf8_lossy(&independent_root.stderr)
    );
    let expected_with_root = format!(
        "butter-stacks-v0\nrefs/heads/trunk\nrefs/heads/independent\trefs/heads/trunk\t{trunk_oid}\nrefs/heads/middle\trefs/heads/trunk\t{trunk_cutoff_oid}\nrefs/heads/sibling\trefs/heads/topic\t{topic_oid}\nrefs/heads/topic\trefs/heads/middle\t{middle_oid}\n"
    );
    assert_eq!(fs::read_to_string(&metadata).unwrap(), expected_with_root);

    fixture.run_git(
        &linked,
        &[
            "-c",
            "user.name=Butter Tests",
            "-c",
            "user.email=butter-tests@example.invalid",
            "commit",
            "--allow-empty",
            "--quiet",
            "-m",
            "advance parent independently",
        ],
    );
    let moved_middle = String::from_utf8(fixture.run_git(&linked, &["rev-parse", "middle"]).stdout)
        .unwrap()
        .trim()
        .to_owned();
    let refs_after_parent_move = fixture.run_git(&checkout, &["show-ref"]).stdout;
    let repeated = fixture.run_butter(&checkout, &["track", "topic"]);
    assert!(repeated.status.success());
    assert_eq!(fs::read_to_string(&metadata).unwrap(), expected_with_root);
    assert_ne!(moved_middle, middle_oid);
    assert_eq!(
        fixture.run_git(&checkout, &["show-ref"]).stdout,
        refs_after_parent_move
    );
}

#[test]
fn local_track_explicit_detached_and_equal_tip_trunk_are_supported() {
    let fixture = Fixture::new();
    let checkout = fixture.root.join("detached-equal-tip");
    fixture.create_checkout(&checkout);
    fixture.run_butter(&checkout, &["init", "trunk"]);
    fixture.run_git(&checkout, &["branch", "topic"]);
    fixture.run_git(&checkout, &["checkout", "--detach", "--quiet", "topic"]);
    let tip = String::from_utf8(fixture.run_git(&checkout, &["rev-parse", "topic"]).stdout)
        .unwrap()
        .trim()
        .to_owned();
    let refs_before = fixture.run_git(&checkout, &["show-ref"]).stdout;
    let head_before = fixture.run_git(&checkout, &["rev-parse", "HEAD"]).stdout;

    let tracked = fixture.run_butter(&checkout, &["track", "topic", "--parent", "trunk"]);

    assert!(
        tracked.status.success(),
        "{}",
        String::from_utf8_lossy(&tracked.stderr)
    );
    assert_eq!(
        fs::read_to_string(checkout.join(".git/butter-stacks")).unwrap(),
        format!("butter-stacks-v0\nrefs/heads/trunk\nrefs/heads/topic\trefs/heads/trunk\t{tip}\n")
    );
    assert_eq!(
        fixture.run_git(&checkout, &["show-ref"]).stdout,
        refs_before
    );
    assert_eq!(
        fixture.run_git(&checkout, &["rev-parse", "HEAD"]).stdout,
        head_before
    );
    let detached_default = fixture.run_butter(&checkout, &["track"]);
    assert!(!detached_default.status.success());
    assert!(String::from_utf8_lossy(&detached_default.stderr).contains("detached HEAD"));
}

#[test]
fn local_track_rejects_invalid_explicit_edges_without_writing() {
    let fixture = Fixture::new();
    let checkout = fixture.root.join("invalid-explicit-edges");
    fixture.create_checkout(&checkout);
    fixture.run_git(&checkout, &["branch", "topic"]);
    fixture.run_git(&checkout, &["branch", "same-tip"]);
    fixture.run_git(&checkout, &["checkout", "--orphan", "unrelated"]);
    fixture.run_git(
        &checkout,
        &[
            "-c",
            "user.name=Butter Tests",
            "-c",
            "user.email=butter-tests@example.invalid",
            "commit",
            "--allow-empty",
            "--quiet",
            "-m",
            "unrelated",
        ],
    );
    fixture.run_git(&checkout, &["checkout", "--quiet", "topic"]);
    fixture.run_butter(&checkout, &["init", "trunk"]);
    let metadata = checkout.join(".git/butter-stacks");
    let before = fs::read(&metadata).unwrap();

    for args in [
        vec!["track", "topic", "--parent"],
        vec!["track", "topic", "--parent", "topic"],
        vec!["track", "topic", "--parent", "unrelated"],
        vec!["track", "topic~1", "--parent", "trunk"],
        vec!["track", "topic", "--parent", "trunk", "--parent", "middle"],
        vec!["track", "topic", "--parent", "trunk", "--parent", "trunk"],
    ] {
        let output = fixture.run_butter(&checkout, &args);
        assert!(!output.status.success(), "{args:?}");
        assert_eq!(fs::read(&metadata).unwrap(), before, "{args:?}");
    }
    let trunk_noop = fixture.run_butter(&checkout, &["track", "trunk"]);
    assert!(trunk_noop.status.success());
    assert_eq!(fs::read(&metadata).unwrap(), before);
}

#[test]
fn local_track_refuses_malformed_and_stale_stored_rows_without_repair() {
    let fixture = Fixture::new();
    let checkout = fixture.root.join("invalid-stored-rows");
    fixture.create_checkout(&checkout);
    fixture.run_git(&checkout, &["branch", "topic"]);
    fixture.run_git(&checkout, &["branch", "middle"]);
    fixture.run_git(&checkout, &["branch", "other"]);
    fixture.run_git(&checkout, &["checkout", "--quiet", "other"]);
    fixture.run_git(
        &checkout,
        &[
            "-c",
            "user.name=Butter Tests",
            "-c",
            "user.email=butter-tests@example.invalid",
            "commit",
            "--allow-empty",
            "--quiet",
            "-m",
            "other",
        ],
    );
    fixture.run_butter(&checkout, &["init", "trunk"]);
    let trunk_oid = String::from_utf8(fixture.run_git(&checkout, &["rev-parse", "trunk"]).stdout)
        .unwrap()
        .trim()
        .to_owned();
    let other_oid = String::from_utf8(fixture.run_git(&checkout, &["rev-parse", "other"]).stdout)
        .unwrap()
        .trim()
        .to_owned();
    let metadata = checkout.join(".git/butter-stacks");
    for invalid in [
        "butter-stacks-v0\nrefs/heads/trunk\nmalformed\n".to_owned(),
        format!(
            "butter-stacks-v0\nrefs/heads/trunk\nrefs/heads/topic\trefs/heads/trunk\t{}\n",
            "0".repeat(trunk_oid.len())
        ),
        format!(
            "butter-stacks-v0\nrefs/heads/trunk\nrefs/heads/topic\trefs/heads/trunk\t{other_oid}\n"
        ),
        format!(
            "butter-stacks-v0\nrefs/heads/trunk\nrefs/heads/topic\trefs/heads/missing\t{trunk_oid}\n"
        ),
        format!(
            "butter-stacks-v0\nrefs/heads/trunk\nrefs/heads/middle\trefs/heads/trunk\t{trunk_oid}\nrefs/heads/topic\trefs/heads/middle\t{trunk_oid}\nrefs/heads/topic\trefs/heads/trunk\t{trunk_oid}\n"
        ),
        format!(
            "butter-stacks-v0\nrefs/heads/trunk\nrefs/heads/other\trefs/heads/topic\t{trunk_oid}\nrefs/heads/topic\trefs/heads/other\t{trunk_oid}\n"
        ),
    ] {
        fs::write(&metadata, &invalid).expect("write invalid fixture metadata");
        let rejected = fixture.run_butter(&checkout, &["track", "topic"]);
        assert!(!rejected.status.success());
        assert_eq!(fs::read_to_string(&metadata).unwrap(), invalid);
    }
}

#[test]
fn local_track_accepts_sha256_storage_cutoffs() {
    let fixture = Fixture::new();
    let checkout = fixture.root.join("sha256-checkout");
    fs::create_dir(&checkout).expect("create sha256 checkout");
    fixture.run_git(&checkout, &["init", "--quiet", "--object-format=sha256"]);
    fixture.run_git(
        &checkout,
        &[
            "-c",
            "user.name=Butter Tests",
            "-c",
            "user.email=butter-tests@example.invalid",
            "commit",
            "--allow-empty",
            "--quiet",
            "-m",
            "sha256 trunk",
        ],
    );
    fixture.run_git(&checkout, &["branch", "-m", "trunk"]);
    fixture.run_git(&checkout, &["branch", "topic"]);
    fixture.run_git(&checkout, &["checkout", "--quiet", "topic"]);
    fixture.run_git(
        &checkout,
        &[
            "-c",
            "user.name=Butter Tests",
            "-c",
            "user.email=butter-tests@example.invalid",
            "commit",
            "--allow-empty",
            "--quiet",
            "-m",
            "sha256 topic",
        ],
    );
    fixture.run_butter(&checkout, &["init", "trunk"]);

    let tracked = fixture.run_butter(&checkout, &["track", "topic", "--parent", "trunk"]);

    assert!(
        tracked.status.success(),
        "{}",
        String::from_utf8_lossy(&tracked.stderr)
    );
    let metadata = fs::read_to_string(checkout.join(".git/butter-stacks")).unwrap();
    let cutoff = metadata
        .lines()
        .nth(2)
        .unwrap()
        .rsplit('\t')
        .next()
        .unwrap();
    assert_eq!(cutoff.len(), 64);
    assert!(cutoff.bytes().all(|byte| byte.is_ascii_hexdigit()));
    assert_eq!(
        cutoff,
        String::from_utf8(fixture.run_git(&checkout, &["rev-parse", "trunk"]).stdout)
            .unwrap()
            .trim()
    );
}

#[test]
fn local_track_isolates_inherited_common_dir_from_a_second_repository() {
    let fixture = Fixture::new();
    let other = fixture.root.join("other-repository");
    fixture.create_checkout(&other);
    fixture.run_butter(&other, &["init", "trunk"]);
    let other_metadata = other.join(".git/butter-stacks");
    let other_bytes = fs::read(&other_metadata).unwrap();

    for is_combined_override in [false, true] {
        let checkout = fixture.root.join(if is_combined_override {
            "primary-combined"
        } else {
            "primary-common-only"
        });
        fixture.create_checkout(&checkout);
        fixture.run_git(&checkout, &["branch", "topic"]);
        fixture.run_butter(&checkout, &["init", "trunk"]);
        let common_dir = checkout.join(".git");
        let mut command = Command::new(env!("CARGO_BIN_EXE_bs"));
        command
            .args(["track", "topic", "--parent", "trunk"])
            .current_dir(&checkout)
            .env_clear()
            .env("PATH", &fixture.path)
            .env("HOME", &fixture.home)
            .env("TMPDIR", &fixture.root)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_COMMON_DIR", other.join(".git"));
        if is_combined_override {
            command
                .env("GIT_DIR", other.join(".git"))
                .env("GIT_WORK_TREE", &other)
                .env("GIT_INDEX_FILE", other.join(".git/index"));
        }
        let tracked = command.output().expect("run with controlled selectors");

        assert!(
            tracked.status.success(),
            "{}",
            String::from_utf8_lossy(&tracked.stderr)
        );
        assert_eq!(
            fs::read_to_string(common_dir.join("butter-stacks"))
                .unwrap()
                .lines()
                .count(),
            3
        );
        assert_eq!(fs::read(&other_metadata).unwrap(), other_bytes);
    }
}

#[cfg(unix)]
#[test]
fn local_track_refuses_a_selected_parent_ref_moved_during_tracking() {
    let fixture = Fixture::new();
    let checkout = fixture.root.join("stale-explicit-parent");
    fixture.create_checkout(&checkout);
    fixture.run_git(&checkout, &["branch", "middle"]);
    fixture.run_git(&checkout, &["checkout", "--quiet", "middle"]);
    fixture.run_git(
        &checkout,
        &[
            "-c",
            "user.name=Butter Tests",
            "-c",
            "user.email=butter-tests@example.invalid",
            "commit",
            "--allow-empty",
            "--quiet",
            "-m",
            "middle",
        ],
    );
    fixture.run_git(&checkout, &["branch", "topic"]);
    fixture.run_git(&checkout, &["checkout", "--quiet", "topic"]);
    fixture.run_git(
        &checkout,
        &[
            "-c",
            "user.name=Butter Tests",
            "-c",
            "user.email=butter-tests@example.invalid",
            "commit",
            "--allow-empty",
            "--quiet",
            "-m",
            "topic",
        ],
    );
    let middle_oid = String::from_utf8(fixture.run_git(&checkout, &["rev-parse", "middle"]).stdout)
        .unwrap()
        .trim()
        .to_owned();
    let trunk_oid = String::from_utf8(fixture.run_git(&checkout, &["rev-parse", "trunk"]).stdout)
        .unwrap()
        .trim()
        .to_owned();
    fixture.run_butter(&checkout, &["init", "trunk"]);
    let metadata = checkout.join(".git/butter-stacks");
    let before = fs::read(&metadata).unwrap();

    let shim_dir = fixture.root.join("stale-parent-git-shim");
    fs::create_dir(&shim_dir).expect("create controlled Git shim directory");
    let real_git = std::env::split_paths(&fixture.path)
        .map(|directory| directory.join("git"))
        .find(|candidate| candidate.is_file())
        .expect("find real Git executable in test PATH");
    let marker = fixture.root.join("stale-parent-git-shim-marker");
    let script = format!(
        "#!/bin/sh\n\
         if [ \"$1\" = show-ref ] && [ \"$2\" = --verify ] && [ \"$3\" = --hash ] && [ \"$4\" = refs/heads/middle ] && [ ! -e {marker} ]; then\n\
           output=$({real_git} \"$@\") || exit $?\n\
           printf '%s\\n' \"$output\"\n\
           {real_git} update-ref refs/heads/middle {trunk_oid} \"$output\" || exit $?\n\
           : > {marker}\n\
           exit 0\n\
         fi\n\
         exec {real_git} \"$@\"\n",
        marker = shell_quote(marker.as_os_str()),
        real_git = shell_quote(real_git.as_os_str()),
        trunk_oid = shell_quote(OsStr::new(&trunk_oid)),
    );
    let shim = shim_dir.join("git");
    fs::write(&shim, script).expect("write narrow Git PATH shim");
    let mut permissions = fs::metadata(&shim).unwrap().permissions();
    permissions.set_mode(0o700);
    fs::set_permissions(&shim, permissions).expect("make Git shim executable");

    let raced = fixture.run_butter_with_path(
        &checkout,
        &["track", "topic", "--parent", "middle", "--parent", "trunk"],
        shim_dir.as_os_str(),
    );

    assert!(
        marker.exists(),
        "shim must move selected parent after observation"
    );
    assert!(!raced.status.success());
    assert!(String::from_utf8_lossy(&raced.stderr).contains("stale"));
    assert_eq!(fs::read(&metadata).unwrap(), before);
    assert_eq!(
        String::from_utf8(
            fixture
                .run_git(&checkout, &["rev-parse", "refs/heads/middle"])
                .stdout
        )
        .unwrap()
        .trim(),
        trunk_oid
    );
    assert_ne!(middle_oid, trunk_oid);
}

#[test]
fn local_track_rejects_missing_and_multiple_trunk_merge_bases() {
    let fixture = Fixture::new();
    let checkout = fixture.root.join("no-merge-base");
    fixture.create_checkout(&checkout);
    fixture.run_git(&checkout, &["branch", "topic"]);
    fixture.run_git(&checkout, &["checkout", "--orphan", "unrelated"]);
    fixture.run_git(
        &checkout,
        &[
            "-c",
            "user.name=Butter Tests",
            "-c",
            "user.email=butter-tests@example.invalid",
            "commit",
            "--allow-empty",
            "--quiet",
            "-m",
            "unrelated trunk",
        ],
    );
    let unrelated_oid = String::from_utf8(
        fixture
            .run_git(&checkout, &["rev-parse", "unrelated"])
            .stdout,
    )
    .unwrap()
    .trim()
    .to_owned();
    fixture.run_git(
        &checkout,
        &["update-ref", "refs/heads/trunk", &unrelated_oid],
    );
    fixture.run_butter(&checkout, &["init", "trunk"]);
    let metadata = checkout.join(".git/butter-stacks");
    let before = fs::read(&metadata).unwrap();
    let rejected = fixture.run_butter(&checkout, &["track", "topic", "--parent", "trunk"]);
    assert!(!rejected.status.success());
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("exactly one merge base"));
    assert_eq!(fs::read(&metadata).unwrap(), before);

    let checkout = fixture.root.join("multiple-merge-bases");
    fixture.create_checkout(&checkout);
    fixture.run_git(&checkout, &["branch", "left"]);
    fixture.run_git(&checkout, &["checkout", "--quiet", "left"]);
    fixture.run_git(
        &checkout,
        &[
            "-c",
            "user.name=Butter Tests",
            "-c",
            "user.email=butter-tests@example.invalid",
            "commit",
            "--allow-empty",
            "--quiet",
            "-m",
            "left",
        ],
    );
    fixture.run_git(&checkout, &["branch", "left-tip"]);
    fixture.run_git(&checkout, &["checkout", "--quiet", "trunk"]);
    fixture.run_git(&checkout, &["branch", "right"]);
    fixture.run_git(&checkout, &["checkout", "--quiet", "right"]);
    fixture.run_git(
        &checkout,
        &[
            "-c",
            "user.name=Butter Tests",
            "-c",
            "user.email=butter-tests@example.invalid",
            "commit",
            "--allow-empty",
            "--quiet",
            "-m",
            "right",
        ],
    );
    fixture.run_git(&checkout, &["checkout", "--quiet", "left"]);
    fixture.run_git(
        &checkout,
        &[
            "-c",
            "user.name=Butter Tests",
            "-c",
            "user.email=butter-tests@example.invalid",
            "merge",
            "--no-ff",
            "--quiet",
            "-m",
            "left merges right",
            "right",
        ],
    );
    fixture.run_git(&checkout, &["checkout", "--quiet", "right"]);
    fixture.run_git(
        &checkout,
        &[
            "-c",
            "user.name=Butter Tests",
            "-c",
            "user.email=butter-tests@example.invalid",
            "merge",
            "--no-ff",
            "--quiet",
            "-m",
            "right merges original left",
            "left-tip",
        ],
    );
    let right_oid = String::from_utf8(fixture.run_git(&checkout, &["rev-parse", "right"]).stdout)
        .unwrap()
        .trim()
        .to_owned();
    fixture.run_git(&checkout, &["update-ref", "refs/heads/trunk", &right_oid]);
    let merge_bases = fixture.run_git(&checkout, &["merge-base", "--all", "left", "trunk"]);
    assert_eq!(
        String::from_utf8(merge_bases.stdout)
            .unwrap()
            .lines()
            .count(),
        2
    );
    fixture.run_butter(&checkout, &["init", "trunk"]);
    let metadata = checkout.join(".git/butter-stacks");
    let before = fs::read(&metadata).unwrap();
    let rejected = fixture.run_butter(&checkout, &["track", "left", "--parent", "trunk"]);
    assert!(!rejected.status.success());
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("exactly one merge base"));
    assert_eq!(fs::read(&metadata).unwrap(), before);
}

#[test]
fn local_track_reports_missing_setup_and_noninteractive_parent_syntax() {
    let fixture = Fixture::new();
    let checkout = fixture.root.join("track-diagnostics");
    fixture.create_checkout(&checkout);
    fixture.run_git(&checkout, &["branch", "topic"]);
    let not_initialized = fixture.run_butter(&checkout, &["track", "topic", "--parent", "trunk"]);
    assert!(!not_initialized.status.success());
    assert!(String::from_utf8_lossy(&not_initialized.stderr).contains("bs init <local-trunk>"));
    assert!(!checkout.join(".git/butter-stacks").exists());

    fixture.run_butter(&checkout, &["init", "trunk"]);
    let no_parents = fixture.run_butter(&checkout, &["track", "topic"]);
    assert!(!no_parents.status.success());
    assert!(String::from_utf8_lossy(&no_parents.stderr).contains("--parent <parent>"));
    assert_eq!(
        fs::read_to_string(checkout.join(".git/butter-stacks")).unwrap(),
        "butter-stacks-v0\nrefs/heads/trunk\n"
    );

    let outside = fixture.run_butter(&fixture.root, &["track", "topic", "--parent", "trunk"]);
    assert!(!outside.status.success());
    assert!(String::from_utf8_lossy(&outside.stderr).contains("not inside a Git working tree"));
}

#[cfg(unix)]
fn shell_quote(value: &OsStr) -> String {
    format!("'{}'", value.to_string_lossy().replace('\'', "'\\''"))
}

#[test]
fn local_init_refuses_malformed_metadata_and_existing_lock_without_removing_it() {
    let fixture = Fixture::new();
    let checkout = fixture.root.join("init-protected");
    fixture.create_checkout(&checkout);
    let metadata = checkout.join(".git/butter-stacks");
    fs::write(&metadata, "unexpected\npayload\n").expect("write malformed metadata");
    let malformed = fixture.run_butter(&checkout, &["init", "trunk"]);
    assert!(!malformed.status.success());
    assert_eq!(
        fs::read_to_string(&metadata).unwrap(),
        "unexpected\npayload\n"
    );

    fs::remove_file(&metadata).expect("remove controlled malformed metadata");
    let lock = checkout.join(".git/butter-stacks.lock");
    fs::create_dir(&lock).expect("create external init lock");
    let locked = fixture.run_butter(&checkout, &["init", "trunk"]);
    assert!(!locked.status.success());
    assert!(lock.is_dir());
    assert!(!metadata.exists());
}

#[test]
fn local_init_shares_metadata_with_linked_worktrees_and_requires_terminal_for_selection() {
    let fixture = Fixture::new();
    let checkout = fixture.root.join("init-primary");
    fixture.create_checkout(&checkout);
    let linked = fixture.root.join("init-linked");
    fixture.run_git(
        &checkout,
        &[
            "worktree",
            "add",
            "--detach",
            "--quiet",
            linked.to_str().unwrap(),
            "HEAD",
        ],
    );
    let first = fixture.run_butter(&checkout, &["init", "trunk"]);
    assert!(first.status.success());
    let second = fixture.run_butter(&linked, &["init", "trunk"]);
    assert!(second.status.success());
    assert_eq!(
        fs::read_to_string(checkout.join(".git/butter-stacks")).unwrap(),
        "butter-stacks-v0\nrefs/heads/trunk\n"
    );
    let no_tty = fixture.run_butter(&checkout, &["init"]);
    assert!(!no_tty.status.success());
    assert!(String::from_utf8_lossy(&no_tty.stderr).contains("bs init <local-trunk>"));
}

#[test]
fn fixture_uses_selected_temp_parent() {
    const PROBE_MARKER: &str = "BUTTER_TEST_TMPDIR_PROBE";
    let fixture = Fixture::new();
    if std::env::var_os(PROBE_MARKER).is_some() {
        let expected_parent =
            PathBuf::from(std::env::var_os("BUTTER_TEST_EXPECTED_PARENT").unwrap());
        assert_eq!(
            fixture.root.parent().unwrap(),
            expected_parent.canonicalize().unwrap()
        );
        #[cfg(unix)]
        assert_eq!(
            fs::metadata(&fixture.root).unwrap().permissions().mode() & 0o777,
            0o700
        );
        return;
    }

    let default_parent = fixture.root.join("default-parent");
    let override_parent = fixture.root.join("override-parent");
    fs::create_dir(&default_parent).expect("create default temp parent");
    fs::create_dir(&override_parent).expect("create override temp parent");

    for (temp_dir, override_dir, expected) in [
        (&default_parent, None, &default_parent),
        (&default_parent, Some(&override_parent), &override_parent),
    ] {
        let output = Command::new(std::env::current_exe().expect("resolve test binary"))
            .args([
                "--exact",
                "fixture_uses_selected_temp_parent",
                "--nocapture",
            ])
            .env_clear()
            .env("PATH", std::env::var_os("PATH").expect("test PATH"))
            .env("HOME", std::env::var_os("HOME").expect("test HOME"))
            .env("TMPDIR", temp_dir)
            .env("BUTTER_TEST_EXPECTED_PARENT", expected)
            .env("BUTTER_TEST_TMPDIR_PROBE", "1")
            .env_remove("BUTTER_TEST_TMPDIR")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_TERMINAL_PROMPT", "0")
            .envs(
                override_dir
                    .map(|path| [("BUTTER_TEST_TMPDIR", path)])
                    .into_iter()
                    .flatten(),
            )
            .output()
            .expect("run temp selection probe");
        assert!(
            output.status.success(),
            "temp parent probe failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

#[test]
fn ls_ignores_inherited_git_directory_override() {
    const PROBE_MARKER: &str = "BUTTER_TEST_GIT_DIR_PROBE";
    if std::env::var_os(PROBE_MARKER).is_some() {
        assert!(std::env::var_os("GIT_DIR").is_some());
        let fixture = Fixture::new();
        let checkout = fixture.root.join("checkout");
        fixture.create_checkout(&checkout);
        let output = fixture.run_butter(&checkout, &["ls"]);
        assert_no_tracked_stacks(&output);
        return;
    }

    let fixture = Fixture::new();
    let unrelated_git_dir = fixture.root.join("unrelated-git-dir");
    fs::create_dir(&unrelated_git_dir).expect("create controlled Git override path");
    let output = Command::new(std::env::current_exe().expect("resolve test binary"))
        .args([
            "--exact",
            "ls_ignores_inherited_git_directory_override",
            "--nocapture",
        ])
        .env_clear()
        .env("PATH", &fixture.path)
        .env("HOME", &fixture.home)
        .env("TMPDIR", &fixture.root)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env(PROBE_MARKER, "1")
        .env("GIT_DIR", &unrelated_git_dir)
        .output()
        .expect("run isolated inherited-Git-variable probe");
    assert!(
        output.status.success(),
        "probe failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn invalid_command_fails_with_a_diagnostic() {
    let fixture = Fixture::new();
    let output = fixture.run_butter(&fixture.root, &["not-a-command"]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("unknown command"));
}

#[test]
fn ls_finds_a_regular_checkout_from_a_nested_directory() {
    let fixture = Fixture::new();
    let checkout = fixture.root.join("checkout");
    fixture.create_checkout(&checkout);
    let nested = checkout.join("nested/deeper");
    fs::create_dir_all(&nested).expect("create nested directory");

    let output = fixture.run_butter(&nested, &["ls"]);

    assert_no_tracked_stacks(&output);
}

#[test]
fn ls_finds_a_linked_worktree() {
    let fixture = Fixture::new();
    let checkout = fixture.root.join("checkout");
    fixture.create_checkout(&checkout);
    let linked = fixture.root.join("linked");
    fixture.run_git(
        &checkout,
        &[
            "worktree",
            "add",
            "--detach",
            "--quiet",
            linked.to_str().expect("UTF-8 fixture path"),
            "HEAD",
        ],
    );

    let output = fixture.run_butter(&linked, &["ls"]);

    assert_no_tracked_stacks(&output);
}

#[test]
fn ls_fails_outside_a_checkout_and_inside_git_metadata() {
    let fixture = Fixture::new();
    let outside = fixture.root.join("outside");
    fs::create_dir(&outside).expect("create outside directory");
    let outside_output = fixture.run_butter(&outside, &["ls"]);
    assert!(!outside_output.status.success());
    assert!(outside_output.stdout.is_empty());
    assert!(
        String::from_utf8_lossy(&outside_output.stderr).contains("not inside a Git working tree")
    );

    let checkout = fixture.root.join("checkout");
    fixture.create_checkout(&checkout);
    let metadata_output = fixture.run_butter(&checkout.join(".git"), &["ls"]);
    assert!(!metadata_output.status.success());
    assert!(metadata_output.stdout.is_empty());
    assert!(
        String::from_utf8_lossy(&metadata_output.stderr).contains("not inside a Git working tree")
    );
}

#[test]
fn create_adds_and_checks_out_a_same_tip_stack_child() {
    let fixture = Fixture::new();
    let checkout = fixture.root.join("create-clean");
    fixture.create_checkout(&checkout);
    let trunk_oid = String::from_utf8(fixture.run_git(&checkout, &["rev-parse", "trunk"]).stdout)
        .unwrap()
        .trim()
        .to_owned();
    assert!(
        fixture
            .run_butter(&checkout, &["init", "trunk"])
            .status
            .success()
    );

    let output = fixture.run_butter(&checkout, &["create", "feature", "--no-interactive"]);

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        fixture
            .run_git(
                &checkout,
                &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"]
            )
            .stdout,
        b"refs/heads/feature\n"
    );
    assert_eq!(
        fixture.run_git(&checkout, &["rev-parse", "feature"]).stdout,
        format!("{trunk_oid}\n").as_bytes()
    );
    assert!(
        String::from_utf8_lossy(&fixture.run_butter(&checkout, &["ls"]).stdout).contains("feature")
    );
}

#[test]
fn create_serializes_exact_cutoffs_for_sha1_and_sha256_and_navigation() {
    for object_format in ["sha1", "sha256"] {
        let fixture = Fixture::new();
        let checkout = fixture
            .root
            .join(format!("create-exact-rows-{object_format}"));
        fs::create_dir(&checkout).unwrap();
        fixture.run_git(
            &checkout,
            &[
                "init",
                "--quiet",
                &format!("--object-format={object_format}"),
            ],
        );
        fixture.run_git(
            &checkout,
            &[
                "-c",
                "user.name=Butter Tests",
                "-c",
                "user.email=butter-tests@example.invalid",
                "commit",
                "--allow-empty",
                "--quiet",
                "-m",
                "base",
            ],
        );
        fixture.run_git(&checkout, &["branch", "-m", "trunk"]);
        fixture.run_butter(&checkout, &["init", "trunk"]);
        let trunk_before = fixture
            .run_git(&checkout, &["rev-parse", "refs/heads/trunk"])
            .stdout;
        let trunk_oid = String::from_utf8_lossy(&trunk_before).trim().to_owned();

        let root = fixture.run_butter(
            &checkout,
            &[
                "create",
                "root",
                "--no-interactive",
                "-m",
                "ignored clean message",
            ],
        );
        assert!(
            root.status.success(),
            "{}",
            String::from_utf8_lossy(&root.stderr)
        );
        assert_eq!(
            fixture.run_git(&checkout, &["rev-parse", "HEAD"]).stdout,
            trunk_before
        );
        assert_eq!(
            fixture
                .run_git(&checkout, &["rev-parse", "refs/heads/root"])
                .stdout,
            trunk_before
        );
        let child = fixture.run_butter(
            &checkout,
            &["create", "child", "--no-interactive", "-m", "also clean"],
        );
        assert!(
            child.status.success(),
            "{}",
            String::from_utf8_lossy(&child.stderr)
        );
        assert_eq!(
            fixture.run_git(&checkout, &["rev-parse", "HEAD"]).stdout,
            trunk_before
        );
        assert_eq!(
            fixture
                .run_git(&checkout, &["rev-parse", "refs/heads/trunk"])
                .stdout,
            trunk_before
        );
        assert_eq!(
            fixture
                .run_git(&checkout, &["rev-parse", "refs/heads/root"])
                .stdout,
            trunk_before
        );
        assert_eq!(
            fs::read(checkout.join(".git/butter-stacks")).unwrap(),
            format!(
                "butter-stacks-v0\nrefs/heads/trunk\n\
                 refs/heads/child\trefs/heads/root\t{trunk_oid}\n\
                 refs/heads/root\trefs/heads/trunk\t{trunk_oid}\n"
            )
            .as_bytes()
        );
        assert_eq!(
            fixture
                .run_git(&checkout, &["rev-parse", "--show-object-format=storage"])
                .stdout,
            format!("{object_format}\n").as_bytes()
        );
        let down = fixture.run_butter(&checkout, &["down"]);
        assert!(
            down.status.success(),
            "{}",
            String::from_utf8_lossy(&down.stderr)
        );
        assert_eq!(
            fixture
                .run_git(
                    &checkout,
                    &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"]
                )
                .stdout,
            b"refs/heads/root\n"
        );
        let up = fixture.run_butter(&checkout, &["up"]);
        assert!(
            up.status.success(),
            "{}",
            String::from_utf8_lossy(&up.stderr)
        );
        assert_eq!(
            fixture
                .run_git(
                    &checkout,
                    &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"]
                )
                .stdout,
            b"refs/heads/child\n"
        );
    }
}

#[test]
fn create_keep_and_update_commit_only_their_selected_tracked_changes() {
    let fixture = Fixture::new();
    let keep_checkout = fixture.root.join("create-keep-selection");
    fixture.create_checkout(&keep_checkout);
    fixture.run_git(&keep_checkout, &["config", "user.name", "Butter Tests"]);
    fixture.run_git(
        &keep_checkout,
        &["config", "user.email", "butter-tests@example.invalid"],
    );
    fixture.run_butter(&keep_checkout, &["init", "trunk"]);
    fs::write(keep_checkout.join(".gitignore"), "ignored.txt\n").unwrap();
    fs::write(keep_checkout.join("staged.txt"), b"base staged\n").unwrap();
    fs::write(keep_checkout.join("unstaged.txt"), b"base unstaged\n").unwrap();
    fixture.run_git(
        &keep_checkout,
        &["add", ".gitignore", "staged.txt", "unstaged.txt"],
    );
    commit_empty(&fixture, &keep_checkout, "keep base");
    fs::write(keep_checkout.join("staged.txt"), b"selected staged\n").unwrap();
    fixture.run_git(&keep_checkout, &["add", "staged.txt"]);
    fs::write(keep_checkout.join("unstaged.txt"), b"unselected worktree\n").unwrap();
    fs::write(keep_checkout.join("untracked.txt"), b"not selected\n").unwrap();
    fs::write(keep_checkout.join("ignored.txt"), b"ignored\n").unwrap();

    let keep = fixture.run_butter(
        &keep_checkout,
        &[
            "create",
            "keep-selection",
            "--no-interactive",
            "-m",
            "keep staged",
        ],
    );

    assert!(
        keep.status.success(),
        "{}",
        String::from_utf8_lossy(&keep.stderr)
    );
    assert_eq!(
        fixture
            .run_git(&keep_checkout, &["show", "HEAD:staged.txt"])
            .stdout,
        b"selected staged\n"
    );
    assert_eq!(
        fixture
            .run_git(&keep_checkout, &["show", "HEAD:unstaged.txt"])
            .stdout,
        b"base unstaged\n"
    );
    assert!(
        !fixture
            .run_git_output(&keep_checkout, &["cat-file", "-e", "HEAD:untracked.txt"])
            .status
            .success()
    );
    assert!(
        !fixture
            .run_git_output(&keep_checkout, &["cat-file", "-e", "HEAD:ignored.txt"])
            .status
            .success()
    );
    assert_eq!(
        fs::read(keep_checkout.join("unstaged.txt")).unwrap(),
        b"unselected worktree\n"
    );
    assert_eq!(
        fs::read(keep_checkout.join("untracked.txt")).unwrap(),
        b"not selected\n"
    );
    assert_eq!(
        fs::read(keep_checkout.join("ignored.txt")).unwrap(),
        b"ignored\n"
    );

    let update_checkout = fixture.root.join("create-update-selection");
    fixture.create_checkout(&update_checkout);
    fixture.run_git(&update_checkout, &["config", "user.name", "Butter Tests"]);
    fixture.run_git(
        &update_checkout,
        &["config", "user.email", "butter-tests@example.invalid"],
    );
    fixture.run_butter(&update_checkout, &["init", "trunk"]);
    fs::write(update_checkout.join(".gitignore"), "ignored.txt\n").unwrap();
    fs::write(update_checkout.join("tracked.txt"), b"base tracked\n").unwrap();
    fs::write(update_checkout.join("deleted.txt"), b"delete me\n").unwrap();
    fixture.run_git(
        &update_checkout,
        &["add", ".gitignore", "tracked.txt", "deleted.txt"],
    );
    commit_empty(&fixture, &update_checkout, "update base");
    let source = fixture
        .run_git(&update_checkout, &["rev-parse", "refs/heads/trunk"])
        .stdout;
    fs::write(update_checkout.join("tracked.txt"), b"updated tracked\n").unwrap();
    fs::remove_file(update_checkout.join("deleted.txt")).unwrap();
    fs::write(
        update_checkout.join("untracked.txt"),
        b"not selected by update\n",
    )
    .unwrap();
    fs::write(update_checkout.join("ignored.txt"), b"ignored\n").unwrap();

    let update = fixture.run_butter(
        &update_checkout,
        &[
            "create",
            "update-selection",
            "--no-interactive",
            "--update",
            "-m",
            "update tracked",
        ],
    );

    assert!(
        update.status.success(),
        "{}",
        String::from_utf8_lossy(&update.stderr)
    );
    assert_eq!(
        fixture
            .run_git(&update_checkout, &["show", "HEAD:tracked.txt"])
            .stdout,
        b"updated tracked\n"
    );
    assert!(
        !fixture
            .run_git_output(&update_checkout, &["cat-file", "-e", "HEAD:deleted.txt"])
            .status
            .success()
    );
    assert!(
        !fixture
            .run_git_output(&update_checkout, &["cat-file", "-e", "HEAD:untracked.txt"])
            .status
            .success()
    );
    assert!(
        !fixture
            .run_git_output(&update_checkout, &["cat-file", "-e", "HEAD:ignored.txt"])
            .status
            .success()
    );
    assert_eq!(
        fixture
            .run_git(&update_checkout, &["rev-parse", "refs/heads/trunk"])
            .stdout,
        source
    );
    assert_eq!(
        fs::read(update_checkout.join("untracked.txt")).unwrap(),
        b"not selected by update\n"
    );
    assert_eq!(
        fs::read(update_checkout.join("ignored.txt")).unwrap(),
        b"ignored\n"
    );
}

#[test]
fn create_allows_multiple_roots_and_a_same_tip_child_below_a_tracked_tip() {
    let fixture = Fixture::new();
    let checkout = fixture.root.join("create-multiple-roots");
    fixture.create_checkout(&checkout);
    fixture.run_butter(&checkout, &["init", "trunk"]);
    let trunk_oid = fixture.run_git(&checkout, &["rev-parse", "HEAD"]).stdout;

    for name in ["first", "second"] {
        fixture.run_git(&checkout, &["checkout", "--quiet", "trunk"]);
        let output = fixture.run_butter(&checkout, &["create", name, "--no-interactive"]);
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            fixture.run_git(&checkout, &["rev-parse", name]).stdout,
            trunk_oid
        );
    }
    fixture.run_git(&checkout, &["checkout", "--quiet", "first"]);

    let child = fixture.run_butter(&checkout, &["create", "first-child", "--no-interactive"]);

    assert!(
        child.status.success(),
        "{}",
        String::from_utf8_lossy(&child.stderr)
    );
    assert_eq!(
        fixture
            .run_git(&checkout, &["rev-parse", "first-child"])
            .stdout,
        trunk_oid
    );
    let listed = fixture.run_butter(&checkout, &["ls"]);
    assert!(
        listed.status.success(),
        "{}",
        String::from_utf8_lossy(&listed.stderr)
    );
    assert!(String::from_utf8_lossy(&listed.stdout).contains("first-child"));
    assert!(String::from_utf8_lossy(&listed.stdout).contains("second"));
}

#[test]
fn create_commits_staged_changes_on_a_detached_child() {
    let fixture = Fixture::new();
    let checkout = fixture.root.join("create-commit");
    fixture.create_checkout(&checkout);
    fixture.run_git(&checkout, &["config", "user.name", "Butter Tests"]);
    fixture.run_git(
        &checkout,
        &["config", "user.email", "butter-tests@example.invalid"],
    );
    fixture.run_butter(&checkout, &["init", "trunk"]);
    let parent = String::from_utf8(fixture.run_git(&checkout, &["rev-parse", "HEAD"]).stdout)
        .unwrap()
        .trim()
        .to_owned();
    fs::write(checkout.join("feature.txt"), "feature content\n").unwrap();
    fixture.run_git(&checkout, &["add", "feature.txt"]);

    let output = fixture.run_butter(&checkout, &["create", "feature", "-m", "feature commit"]);

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let commit = String::from_utf8(fixture.run_git(&checkout, &["rev-parse", "HEAD"]).stdout)
        .unwrap()
        .trim()
        .to_owned();
    assert_ne!(commit, parent);
    assert_eq!(
        fixture
            .run_git(&checkout, &["show", "-s", "--format=%P", "HEAD"])
            .stdout,
        format!("{parent}\n").as_bytes()
    );
    assert_eq!(
        fixture
            .run_git(&checkout, &["show", "-s", "--format=%s", "HEAD"])
            .stdout,
        b"feature commit\n"
    );
    assert_eq!(
        fs::read(checkout.join("feature.txt")).unwrap(),
        b"feature content\n"
    );
    assert_eq!(
        fixture
            .run_git(
                &checkout,
                &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"]
            )
            .stdout,
        b"refs/heads/feature\n"
    );
}

#[cfg(unix)]
#[test]
fn create_refuses_to_commit_if_post_checkout_hook_reattaches_head() {
    use std::os::unix::fs::PermissionsExt;

    for destination in ["trunk", "other"] {
        let fixture = Fixture::new();
        let checkout = fixture.root.join(format!("create-reattach-{destination}"));
        fixture.create_checkout(&checkout);
        fixture.run_git(&checkout, &["config", "user.name", "Butter Tests"]);
        fixture.run_git(
            &checkout,
            &["config", "user.email", "butter-tests@example.invalid"],
        );
        fixture.run_butter(&checkout, &["init", "trunk"]);
        fixture.run_git(&checkout, &["branch", "other"]);
        let trunk_before = fixture
            .run_git(&checkout, &["rev-parse", "refs/heads/trunk"])
            .stdout;
        let other_before = fixture
            .run_git(&checkout, &["rev-parse", "refs/heads/other"])
            .stdout;
        fs::write(checkout.join("staged.txt"), "staged\n").unwrap();
        fixture.run_git(&checkout, &["add", "staged.txt"]);
        let index_before = fs::read(checkout.join(".git/index")).unwrap();
        let metadata_before = fs::read(checkout.join(".git/butter-stacks")).unwrap();
        let hook_dir = fixture.root.join(format!("hooks-{destination}"));
        fs::create_dir(&hook_dir).unwrap();
        let hook = hook_dir.join("post-checkout");
        fs::write(
            &hook,
            format!("#!/bin/sh\n git symbolic-ref HEAD refs/heads/{destination}\n"),
        )
        .unwrap();
        fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
        fixture.run_git(
            &checkout,
            &["config", "core.hooksPath", hook_dir.to_str().unwrap()],
        );

        let output = fixture.run_butter(&checkout, &["create", "feature", "-m", "must not commit"]);

        assert!(!output.status.success(), "{destination}");
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("HEAD is not detached"),
            "{destination}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let failure = String::from_utf8_lossy(&output.stderr);
        assert!(failure.contains(&format!("HEAD attached to refs/heads/{destination}")));
        assert!(failure.contains("source refs/heads/trunk="));
        assert!(failure.contains("child refs/heads/feature="));
        assert!(failure.contains("metadata_saved=false"));
        assert_eq!(
            fixture
                .run_git(&checkout, &["rev-parse", "refs/heads/trunk"])
                .stdout,
            trunk_before
        );
        assert_eq!(
            fixture
                .run_git(&checkout, &["rev-parse", "refs/heads/other"])
                .stdout,
            other_before
        );
        assert_eq!(fs::read(checkout.join(".git/index")).unwrap(), index_before);
        assert_eq!(
            fs::read(checkout.join(".git/butter-stacks")).unwrap(),
            metadata_before
        );
        assert_eq!(fs::read(checkout.join("staged.txt")).unwrap(), b"staged\n");
        assert!(
            !fixture
                .run_git_output(
                    &checkout,
                    &["show-ref", "--verify", "--quiet", "refs/heads/feature"]
                )
                .status
                .success()
        );
        assert_eq!(
            fixture
                .run_git(
                    &checkout,
                    &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"]
                )
                .stdout,
            format!("refs/heads/{destination}\n").as_bytes()
        );
    }
}

#[cfg(unix)]
#[test]
fn create_validates_attached_source_after_fsmonitor_before_staging() {
    use std::os::unix::fs::PermissionsExt;

    let fixture = Fixture::new();
    let checkout = fixture.root.join("create-head-changed-by-fsmonitor");
    fixture.create_checkout(&checkout);
    fixture.run_butter(&checkout, &["init", "trunk"]);
    fixture.run_git(&checkout, &["branch", "winner"]);
    let refs_before = fixture.run_git(&checkout, &["show-ref"]).stdout;
    let metadata_before = fs::read(checkout.join(".git/butter-stacks")).unwrap();
    fs::write(checkout.join("new-untracked.txt"), b"must stay untracked\n").unwrap();

    let hook_dir = fixture.root.join("head-change-fsmonitor-hooks");
    fs::create_dir(&hook_dir).unwrap();
    let event = fixture.root.join("fsmonitor-head-changed");
    let monitor = hook_dir.join("fsmonitor");
    fs::write(
        &monitor,
        format!(
            "#!/bin/sh\n\
             if [ \"$1\" = version ]; then printf 'version 1\\n'; exit 0; fi\n\
             if [ ! -e '{}' ]; then git symbolic-ref HEAD refs/heads/winner && : > '{}'; fi\n\
             printf 'token\\0'\n",
            event.display(),
            event.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&monitor, fs::Permissions::from_mode(0o755)).unwrap();
    fixture.run_git(
        &checkout,
        &["config", "core.fsmonitor", monitor.to_str().unwrap()],
    );
    let index_before = fs::read(checkout.join(".git/index")).unwrap();

    let output = fixture.run_butter(
        &checkout,
        &[
            "create",
            "feature",
            "--no-interactive",
            "--all",
            "-m",
            "must not stage",
        ],
    );

    assert!(event.exists(), "FSMonitor did not run");
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("HEAD changed"));
    assert_eq!(
        fixture.run_git(&checkout, &["show-ref"]).stdout,
        refs_before
    );
    assert_eq!(fs::read(checkout.join(".git/index")).unwrap(), index_before);
    assert_eq!(
        fs::read(checkout.join(".git/butter-stacks")).unwrap(),
        metadata_before
    );
    assert_eq!(
        fs::read(checkout.join("new-untracked.txt")).unwrap(),
        b"must stay untracked\n"
    );
    assert_eq!(
        fixture
            .run_git(
                &checkout,
                &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"]
            )
            .stdout,
        b"refs/heads/winner\n"
    );
    assert!(
        !fixture
            .run_git_output(
                &checkout,
                &["show-ref", "--verify", "--quiet", "refs/heads/feature"]
            )
            .status
            .success()
    );
}

#[test]
fn create_no_message_update_uses_exact_staged_result_and_leaves_empty_index() {
    let fixture = Fixture::new();
    let checkout = fixture.root.join("create-empty-preview");
    fixture.create_checkout(&checkout);
    fixture.run_butter(&checkout, &["init", "trunk"]);
    fs::write(checkout.join("tracked.txt"), "initial\n").unwrap();
    fixture.run_git(&checkout, &["add", "tracked.txt"]);
    commit_empty(&fixture, &checkout, "tracked base");
    let parent = fixture.run_git(&checkout, &["rev-parse", "HEAD"]).stdout;
    fs::write(checkout.join("tracked.txt"), "staged edit\n").unwrap();
    fixture.run_git(&checkout, &["add", "tracked.txt"]);
    fs::write(checkout.join("tracked.txt"), "initial\n").unwrap();

    let output = fixture.run_butter(
        &checkout,
        &["create", "preview", "--no-interactive", "--update"],
    );

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        fixture.run_git(&checkout, &["rev-parse", "HEAD"]).stdout,
        parent
    );
    assert_eq!(
        fixture
            .run_git(&checkout, &["rev-parse", "refs/heads/preview"])
            .stdout,
        parent
    );
    assert_eq!(
        fixture
            .run_git(
                &checkout,
                &["diff-index", "--cached", "--quiet", "HEAD", "--"]
            )
            .status
            .code(),
        Some(0)
    );
}

#[test]
fn create_refuses_nonempty_no_message_preview_without_mutating_state() {
    let fixture = Fixture::new();
    let checkout = fixture.root.join("create-refuse-preview");
    fixture.create_checkout(&checkout);
    fixture.run_butter(&checkout, &["init", "trunk"]);
    fs::write(checkout.join("tracked.txt"), "initial\n").unwrap();
    fixture.run_git(&checkout, &["add", "tracked.txt"]);
    commit_empty(&fixture, &checkout, "tracked base");
    fs::write(checkout.join("tracked.txt"), "changed\n").unwrap();
    fixture.run_git(&checkout, &["add", "tracked.txt"]);
    let index_before = fs::read(checkout.join(".git/index")).unwrap();
    let metadata_before = fs::read(checkout.join(".git/butter-stacks")).unwrap();
    let refs_before = fixture.run_git(&checkout, &["show-ref"]).stdout;

    let head_before = fixture.run_git(&checkout, &["rev-parse", "HEAD"]).stdout;
    let worktree_before = fs::read(checkout.join("tracked.txt")).unwrap();
    let index_mtime = fs::metadata(checkout.join(".git/index"))
        .unwrap()
        .modified()
        .unwrap();

    let output = fixture.run_butter(
        &checkout,
        &["create", "preview", "--no-interactive", "--update"],
    );

    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("require -m"));
    assert_eq!(fs::read(checkout.join(".git/index")).unwrap(), index_before);
    assert_eq!(
        fs::metadata(checkout.join(".git/index"))
            .unwrap()
            .modified()
            .unwrap(),
        index_mtime
    );
    assert_eq!(
        fs::read(checkout.join(".git/butter-stacks")).unwrap(),
        metadata_before
    );
    assert_eq!(
        fixture.run_git(&checkout, &["show-ref"]).stdout,
        refs_before
    );
    assert_eq!(
        fixture.run_git(&checkout, &["rev-parse", "HEAD"]).stdout,
        head_before
    );
    assert_eq!(
        fs::read(checkout.join("tracked.txt")).unwrap(),
        worktree_before
    );
}

#[test]
fn create_detects_cached_changes_when_the_live_index_is_absent() {
    let fixture = Fixture::new();
    let checkout = fixture.root.join("create-absent-index-cached-diff");
    fixture.create_checkout(&checkout);
    fixture.run_butter(&checkout, &["init", "trunk"]);
    fs::write(checkout.join("tracked.txt"), "base\n").unwrap();
    fixture.run_git(&checkout, &["add", "tracked.txt"]);
    commit_empty(&fixture, &checkout, "tracked base");
    fs::remove_file(checkout.join(".git/index")).unwrap();
    let refs_before = fixture.run_git(&checkout, &["show-ref"]).stdout;
    let metadata_before = fs::read(checkout.join(".git/butter-stacks")).unwrap();

    let output = fixture.run_butter(&checkout, &["create", "feature", "--no-interactive"]);

    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("require -m"));
    assert!(!checkout.join(".git/index").exists());
    assert_eq!(
        fixture.run_git(&checkout, &["show-ref"]).stdout,
        refs_before
    );
    assert_eq!(
        fs::read(checkout.join(".git/butter-stacks")).unwrap(),
        metadata_before
    );
}

#[cfg(unix)]
#[test]
fn create_commits_paths_with_trailing_spaces_without_trimming_git_output() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    let fixture = Fixture::new();
    let checkout = fixture.root.join("create-trailing-space-path");
    fixture.create_checkout(&checkout);
    fixture.run_git(&checkout, &["config", "user.name", "Butter Tests"]);
    fixture.run_git(
        &checkout,
        &["config", "user.email", "butter-tests@example.invalid"],
    );
    fixture.run_butter(&checkout, &["init", "trunk"]);
    let path = checkout.join(OsStr::from_bytes(b"trailing name "));
    fs::write(&path, b"content\n").unwrap();
    fixture.run_git(&checkout, &["add", "--", "trailing name "]);

    let output = fixture.run_butter(&checkout, &["create", "feature", "-m", "space path"]);

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let listed = fixture.run_git(&checkout, &["ls-tree", "-r", "--name-only", "HEAD"]);
    assert!(listed.status.success());
    assert_eq!(listed.stdout, b"trailing name \n");
    assert_eq!(fs::read(path).unwrap(), b"content\n");
}

#[cfg(unix)]
#[test]
fn create_preserves_trailing_space_in_repository_root_path() {
    let fixture = Fixture::new();
    let checkout = fixture.root.join("repository ");
    fixture.create_checkout(&checkout);
    fixture.run_git(&checkout, &["config", "user.name", "Butter Tests"]);
    fixture.run_git(
        &checkout,
        &["config", "user.email", "butter-tests@example.invalid"],
    );
    fixture.run_butter(&checkout, &["init", "trunk"]);
    fs::write(checkout.join("new.txt"), b"repo root path\n").unwrap();

    let output = fixture.run_butter(
        &checkout,
        &[
            "create",
            "feature",
            "--no-interactive",
            "--all",
            "-m",
            "space root",
        ],
    );

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        fixture.run_git(&checkout, &["show", "HEAD:new.txt"]).stdout,
        b"repo root path\n"
    );
}

#[cfg(unix)]
#[test]
fn create_preserves_trailing_space_in_linked_worktree_admin_path() {
    let fixture = Fixture::new();
    let primary = fixture.root.join("primary");
    fixture.create_checkout(&primary);
    fixture.run_git(&primary, &["config", "user.name", "Butter Tests"]);
    fixture.run_git(
        &primary,
        &["config", "user.email", "butter-tests@example.invalid"],
    );
    fixture.run_butter(&primary, &["init", "trunk"]);
    fs::write(primary.join("tracked.txt"), b"tracked\n").unwrap();
    fixture.run_git(&primary, &["add", "--", "tracked.txt"]);
    commit_empty(&fixture, &primary, "tracked parent");
    fixture.run_butter(&primary, &["create", "child", "--no-interactive"]);
    fixture.run_git(&primary, &["switch", "--quiet", "trunk"]);
    let linked = fixture.root.join("linked ");
    fixture.run_git(
        &primary,
        &[
            "worktree",
            "add",
            "--quiet",
            linked.to_str().unwrap(),
            "child",
        ],
    );

    let admin_output = fixture.run_git(&linked, &["rev-parse", "--absolute-git-dir"]);
    let admin_text = String::from_utf8(admin_output.stdout).unwrap();
    let admin = PathBuf::from(admin_text.strip_suffix('\n').unwrap());
    let admin_name = admin.file_name().unwrap().to_string_lossy();
    let spaced_admin = admin.with_file_name(format!("{admin_name} "));
    fs::rename(&admin, &spaced_admin).unwrap();
    fs::write(
        linked.join(".git"),
        format!("gitdir: {}\n", spaced_admin.display()),
    )
    .unwrap();
    assert_eq!(
        fixture
            .run_git(&linked, &["rev-parse", "--absolute-git-dir"])
            .stdout,
        format!("{}\n", spaced_admin.display()).as_bytes()
    );
    fs::write(linked.join("new.txt"), b"linked worktree path\n").unwrap();

    let output = fixture.run_butter(
        &linked,
        &[
            "create",
            "nested",
            "--no-interactive",
            "--all",
            "-m",
            "space admin",
        ],
    );

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        fixture.run_git(&linked, &["show", "HEAD:new.txt"]).stdout,
        b"linked worktree path\n"
    );
}

#[cfg(unix)]
#[test]
fn create_rejected_detached_commit_reattaches_without_publishing_child() {
    use std::os::unix::fs::PermissionsExt;

    let fixture = Fixture::new();
    let checkout = fixture.root.join("create-rejected-commit");
    fixture.create_checkout(&checkout);
    fixture.run_git(&checkout, &["config", "user.name", "Butter Tests"]);
    fixture.run_git(
        &checkout,
        &["config", "user.email", "butter-tests@example.invalid"],
    );
    fixture.run_butter(&checkout, &["init", "trunk"]);
    let metadata_before = fs::read(checkout.join(".git/butter-stacks")).unwrap();
    fs::write(checkout.join("hooked.txt"), "staged\n").unwrap();
    fixture.run_git(&checkout, &["add", "hooked.txt"]);
    let index_before = fs::read(checkout.join(".git/index")).unwrap();
    let hook_dir = fixture.root.join("hooks");
    fs::create_dir(&hook_dir).unwrap();
    let marker = fixture.root.join("hook-state");
    let hook = hook_dir.join("pre-commit");
    fs::write(
        &hook,
        format!(
            "#!/bin/sh\n\
             git symbolic-ref --quiet --no-recurse HEAD > '{}.head' 2>/dev/null || echo detached > '{}.head'\n\
             git show-ref --verify --quiet refs/heads/feature && echo present > '{}.ref' || echo absent > '{}.ref'\n\
             exit 1\n",
            marker.display(), marker.display(), marker.display(), marker.display()
        ),
    ).unwrap();
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
    fixture.run_git(
        &checkout,
        &["config", "core.hooksPath", hook_dir.to_str().unwrap()],
    );

    let output = fixture.run_butter(&checkout, &["create", "feature", "-m", "will fail"]);

    assert!(!output.status.success());
    assert_eq!(
        fs::read(marker.with_extension("head")).unwrap(),
        b"detached\n"
    );
    assert_eq!(fs::read(marker.with_extension("ref")).unwrap(), b"absent\n");
    assert_eq!(
        fixture
            .run_git(
                &checkout,
                &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"]
            )
            .stdout,
        b"refs/heads/trunk\n"
    );
    assert!(
        !fixture
            .run_git_output(
                &checkout,
                &["show-ref", "--verify", "--quiet", "refs/heads/feature"]
            )
            .status
            .success()
    );
    assert!(index_before.starts_with(b"DIRC"));
    assert_eq!(
        fixture
            .run_git_output(
                &checkout,
                &[
                    "diff-index",
                    "--cached",
                    "--ita-invisible-in-index",
                    "--quiet",
                    "HEAD",
                    "--"
                ]
            )
            .status
            .code(),
        Some(1)
    );
    assert_eq!(
        fs::read(checkout.join(".git/butter-stacks")).unwrap(),
        metadata_before
    );
    assert_eq!(fs::read(checkout.join("hooked.txt")).unwrap(), b"staged\n");
}

#[cfg(unix)]
#[test]
fn create_commit_failure_diagnostics_report_hook_selected_rollback_head() {
    use std::os::unix::fs::PermissionsExt;

    for retarget_head in [false, true] {
        let fixture = Fixture::new();
        let checkout = fixture.root.join(if retarget_head {
            "create-rollback-retarget"
        } else {
            "create-commit-hook-reattached"
        });
        fixture.create_checkout(&checkout);
        fixture.run_git(&checkout, &["config", "user.name", "Butter Tests"]);
        fixture.run_git(
            &checkout,
            &["config", "user.email", "butter-tests@example.invalid"],
        );
        fixture.run_butter(&checkout, &["init", "trunk"]);
        let parent = fixture.run_git(&checkout, &["rev-parse", "HEAD"]).stdout;
        let parent_oid = String::from_utf8_lossy(&parent).trim().to_owned();
        if retarget_head {
            fixture.run_git(&checkout, &["branch", "alternate", "trunk"]);
        }
        let refs_before = fixture.run_git(&checkout, &["show-ref"]).stdout;
        fs::write(
            checkout.join("staged.txt"),
            b"staged before rejected commit\n",
        )
        .unwrap();
        fixture.run_git(&checkout, &["add", "staged.txt"]);
        let metadata_before = fs::read(checkout.join(".git/butter-stacks")).unwrap();
        let hooks = fixture.root.join(if retarget_head {
            "rollback-retarget-hooks"
        } else {
            "commit-hook-reattach-hooks"
        });
        fs::create_dir(&hooks).unwrap();
        let pre_commit = hooks.join("pre-commit");
        fs::write(
            &pre_commit,
            if retarget_head {
                "#!/bin/sh\nexit 1\n"
            } else {
                "#!/bin/sh\ngit symbolic-ref HEAD refs/heads/trunk\nexit 1\n"
            },
        )
        .unwrap();
        fs::set_permissions(&pre_commit, fs::Permissions::from_mode(0o755)).unwrap();
        if retarget_head {
            let post_checkout = hooks.join("post-checkout");
            fs::write(
                &post_checkout,
                "#!/bin/sh\n\
                 ref=$(git symbolic-ref --quiet --no-recurse HEAD 2>/dev/null || true)\n\
                 if [ \"$ref\" = refs/heads/trunk ]; then git symbolic-ref HEAD refs/heads/alternate; fi\n",
            )
            .unwrap();
            fs::set_permissions(&post_checkout, fs::Permissions::from_mode(0o755)).unwrap();
        }
        fixture.run_git(
            &checkout,
            &["config", "core.hooksPath", hooks.to_str().unwrap()],
        );

        let output =
            fixture.run_butter(&checkout, &["create", "rejected", "-m", "reject from hook"]);
        let error = String::from_utf8_lossy(&output.stderr);
        let expected_head = if retarget_head {
            "refs/heads/alternate"
        } else {
            "refs/heads/trunk"
        };

        assert!(!output.status.success());
        assert!(
            error.contains(&format!("HEAD attached to {expected_head} at {parent_oid}")),
            "{error}"
        );
        assert!(!error.contains("HEAD remains detached"), "{error}");
        assert!(
            !error.contains("returned to the original branch"),
            "{error}"
        );
        assert!(
            error.contains("child refs/heads/rejected=unverifiable (expected unavailable)"),
            "{error}"
        );
        assert!(error.contains("metadata_saved=false"), "{error}");
        assert_eq!(
            fixture
                .run_git(
                    &checkout,
                    &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"]
                )
                .stdout,
            format!("{expected_head}\n").as_bytes()
        );
        assert_eq!(
            fixture.run_git(&checkout, &["rev-parse", "HEAD"]).stdout,
            parent
        );
        assert_eq!(
            fixture.run_git(&checkout, &["show-ref"]).stdout,
            refs_before
        );
        assert_eq!(
            fixture
                .run_git(&checkout, &["rev-parse", "refs/heads/trunk"])
                .stdout,
            parent
        );
        if retarget_head {
            assert_eq!(
                fixture
                    .run_git(&checkout, &["rev-parse", "refs/heads/alternate"])
                    .stdout,
                parent
            );
        }
        assert_eq!(
            fixture.run_git(&checkout, &["show", ":staged.txt"]).stdout,
            b"staged before rejected commit\n"
        );
        assert_eq!(
            fs::read(checkout.join(".git/butter-stacks")).unwrap(),
            metadata_before
        );
        assert!(
            !fixture
                .run_git_output(
                    &checkout,
                    &["show-ref", "--verify", "--quiet", "refs/heads/rejected"]
                )
                .status
                .success()
        );
    }
}

#[cfg(unix)]
#[test]
fn create_initial_detach_failure_reports_hook_selected_head_without_stale_parent_claim() {
    use std::os::unix::fs::PermissionsExt;

    let fixture = Fixture::new();
    let checkout = fixture
        .root
        .join("create-detach-hook-selects-different-head");
    fixture.create_checkout(&checkout);
    fixture.run_git(&checkout, &["config", "user.name", "Butter Tests"]);
    fixture.run_git(
        &checkout,
        &["config", "user.email", "butter-tests@example.invalid"],
    );
    fixture.run_butter(&checkout, &["init", "trunk"]);
    commit_empty(&fixture, &checkout, "source parent");
    let parent = fixture.run_git(&checkout, &["rev-parse", "HEAD"]).stdout;
    let parent_oid = String::from_utf8_lossy(&parent).trim().to_owned();
    fixture.run_git(&checkout, &["switch", "--quiet", "-c", "alternate"]);
    commit_empty(&fixture, &checkout, "different alternate");
    let alternate = fixture.run_git(&checkout, &["rev-parse", "HEAD"]).stdout;
    let alternate_oid = String::from_utf8_lossy(&alternate).trim().to_owned();
    assert_ne!(parent_oid, alternate_oid);
    fixture.run_git(&checkout, &["switch", "--quiet", "trunk"]);
    let refs_before = fixture.run_git(&checkout, &["show-ref"]).stdout;
    fs::write(checkout.join("staged.txt"), b"staged detach bytes\n").unwrap();
    fixture.run_git(&checkout, &["add", "staged.txt"]);
    let metadata_before = fs::read(checkout.join(".git/butter-stacks")).unwrap();
    let hooks = fixture.root.join("different-head-detach-hooks");
    fs::create_dir(&hooks).unwrap();
    let post_checkout = hooks.join("post-checkout");
    fs::write(
        &post_checkout,
        "#!/bin/sh\n\
         ref=$(git symbolic-ref --quiet --no-recurse HEAD 2>/dev/null || true)\n\
         if [ -z \"$ref\" ]; then exit 1; fi\n\
         if [ \"$ref\" = refs/heads/trunk ]; then\n\
           git symbolic-ref HEAD refs/heads/alternate\n\
           exit 1\n\
         fi\n\
         exit 0\n",
    )
    .unwrap();
    fs::set_permissions(&post_checkout, fs::Permissions::from_mode(0o755)).unwrap();
    fixture.run_git(
        &checkout,
        &["config", "core.hooksPath", hooks.to_str().unwrap()],
    );

    let output = fixture.run_butter(
        &checkout,
        &["create", "topic", "-m", "topic", "--no-interactive"],
    );
    let error = String::from_utf8_lossy(&output.stderr);

    assert!(!output.status.success(), "{output:?}");
    assert!(
        error.contains(&format!(
            "HEAD attached to refs/heads/alternate at {alternate_oid}"
        )),
        "{error}"
    );
    assert!(
        !error.contains(&format!(
            "could not detach safely at the original parent (HEAD is {parent_oid})"
        )),
        "{error}"
    );
    assert!(error.contains("metadata_saved=false"), "{error}");
    assert_eq!(
        fixture
            .run_git(
                &checkout,
                &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"]
            )
            .stdout,
        b"refs/heads/alternate\n"
    );
    assert_eq!(
        fixture.run_git(&checkout, &["rev-parse", "HEAD"]).stdout,
        alternate
    );
    assert_eq!(
        fixture.run_git(&checkout, &["show-ref"]).stdout,
        refs_before
    );
    assert_eq!(
        fixture.run_git(&checkout, &["show", ":staged.txt"]).stdout,
        b"staged detach bytes\n"
    );
    assert_eq!(
        fs::read(checkout.join("staged.txt")).unwrap(),
        b"staged detach bytes\n"
    );
    assert_eq!(
        fs::read(checkout.join(".git/butter-stacks")).unwrap(),
        metadata_before
    );
    assert!(
        !fixture
            .run_git_output(
                &checkout,
                &["show-ref", "--verify", "--quiet", "refs/heads/topic"]
            )
            .status
            .success()
    );
}

#[cfg(unix)]
#[test]
fn create_rejected_commit_does_not_claim_hook_selected_head_was_created() {
    use std::os::unix::fs::PermissionsExt;

    let fixture = Fixture::new();
    let checkout = fixture
        .root
        .join("create-commit-hook-selects-different-head");
    fixture.create_checkout(&checkout);
    fixture.run_git(&checkout, &["config", "user.name", "Butter Tests"]);
    fixture.run_git(
        &checkout,
        &["config", "user.email", "butter-tests@example.invalid"],
    );
    fixture.run_butter(&checkout, &["init", "trunk"]);
    commit_empty(&fixture, &checkout, "source parent");
    let parent = fixture.run_git(&checkout, &["rev-parse", "HEAD"]).stdout;
    let parent_oid = String::from_utf8_lossy(&parent).trim().to_owned();
    fixture.run_git(&checkout, &["switch", "--quiet", "-c", "alternate"]);
    commit_empty(&fixture, &checkout, "different alternate");
    let alternate = fixture.run_git(&checkout, &["rev-parse", "HEAD"]).stdout;
    let alternate_oid = String::from_utf8_lossy(&alternate).trim().to_owned();
    assert_ne!(parent_oid, alternate_oid);
    fixture.run_git(&checkout, &["switch", "--quiet", "trunk"]);
    let refs_before = fixture.run_git(&checkout, &["show-ref"]).stdout;
    fs::write(checkout.join("staged.txt"), b"staged rejected bytes\n").unwrap();
    fixture.run_git(&checkout, &["add", "staged.txt"]);
    let metadata_before = fs::read(checkout.join(".git/butter-stacks")).unwrap();
    let hooks = fixture.root.join("different-head-commit-hooks");
    fs::create_dir(&hooks).unwrap();
    let pre_commit = hooks.join("pre-commit");
    fs::write(
        &pre_commit,
        "#!/bin/sh\ngit symbolic-ref HEAD refs/heads/alternate\nexit 1\n",
    )
    .unwrap();
    fs::set_permissions(&pre_commit, fs::Permissions::from_mode(0o755)).unwrap();
    fixture.run_git(
        &checkout,
        &["config", "core.hooksPath", hooks.to_str().unwrap()],
    );

    let output = fixture.run_butter(
        &checkout,
        &["create", "topic", "-m", "topic", "--no-interactive"],
    );
    let error = String::from_utf8_lossy(&output.stderr);

    assert!(!output.status.success(), "{output:?}");
    assert!(
        error.contains(&format!(
            "HEAD attached to refs/heads/alternate at {alternate_oid}"
        )),
        "{error}"
    );
    assert!(
        !error.contains(&format!("moving detached HEAD to {alternate_oid}")),
        "{error}"
    );
    assert!(
        !error.contains(&format!("Git created commit {alternate_oid}")),
        "{error}"
    );
    assert!(error.contains("metadata_saved=false"), "{error}");
    assert_eq!(
        fixture
            .run_git(
                &checkout,
                &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"]
            )
            .stdout,
        b"refs/heads/alternate\n"
    );
    assert_eq!(
        fixture.run_git(&checkout, &["rev-parse", "HEAD"]).stdout,
        alternate
    );
    assert_eq!(
        fixture.run_git(&checkout, &["show-ref"]).stdout,
        refs_before
    );
    assert_eq!(
        fixture.run_git(&checkout, &["show", ":staged.txt"]).stdout,
        b"staged rejected bytes\n"
    );
    assert_eq!(
        fs::read(checkout.join("staged.txt")).unwrap(),
        b"staged rejected bytes\n"
    );
    assert_eq!(
        fs::read(checkout.join(".git/butter-stacks")).unwrap(),
        metadata_before
    );
    assert!(
        !fixture
            .run_git_output(
                &checkout,
                &["show-ref", "--verify", "--quiet", "refs/heads/topic"]
            )
            .status
            .success()
    );
}

#[cfg(unix)]
#[test]
fn create_successful_commit_with_parent_head_readback_does_not_run_failure_rollback() {
    use std::os::unix::fs::PermissionsExt;

    let fixture = Fixture::new();
    let checkout = fixture
        .root
        .join("create-successful-commit-parent-readback");
    fixture.create_checkout(&checkout);
    fixture.run_git(&checkout, &["config", "user.name", "Butter Tests"]);
    fixture.run_git(
        &checkout,
        &["config", "user.email", "butter-tests@example.invalid"],
    );
    fixture.run_butter(&checkout, &["init", "trunk"]);
    commit_empty(&fixture, &checkout, "readback parent");
    let parent = fixture.run_git(&checkout, &["rev-parse", "HEAD"]).stdout;
    let parent_oid = String::from_utf8_lossy(&parent).trim().to_owned();
    let refs_before = fixture.run_git(&checkout, &["show-ref"]).stdout;
    fs::write(checkout.join("staged.txt"), b"readback staged bytes\n").unwrap();
    fixture.run_git(&checkout, &["add", "staged.txt"]);
    let staged = fixture
        .run_git(&checkout, &["rev-parse", ":staged.txt"])
        .stdout;
    let metadata_before = fs::read(checkout.join(".git/butter-stacks")).unwrap();
    let hooks = fixture.root.join("successful-readback-hooks");
    fs::create_dir(&hooks).unwrap();
    let post_commit = hooks.join("post-commit");
    let created_commit = fixture.root.join("created-commit-from-post-hook");
    fs::write(
        &post_commit,
        format!(
            "#!/bin/sh\n\
             set -eu\n\
             git rev-parse HEAD > '{}'\n\
             git update-ref --no-deref HEAD \"$(git rev-parse HEAD^)\"\n",
            created_commit.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&post_commit, fs::Permissions::from_mode(0o755)).unwrap();
    fixture.run_git(
        &checkout,
        &["config", "core.hooksPath", hooks.to_str().unwrap()],
    );

    let output = fixture.run_butter(
        &checkout,
        &[
            "create",
            "topic",
            "-m",
            "readback commit",
            "--no-interactive",
        ],
    );
    let error = String::from_utf8_lossy(&output.stderr);

    assert!(!output.status.success(), "{output:?}");
    assert!(
        error
            .contains("Git commit command succeeded, but the resulting HEAD could not be verified"),
        "{error}"
    );
    assert!(!error.contains("Git commit failed"), "{error}");
    assert!(
        !error.contains("switch back to the source branch"),
        "{error}"
    );
    let created = fs::read_to_string(&created_commit).unwrap();
    let created = created.trim();
    assert_ne!(created, parent_oid);
    assert_eq!(
        fixture
            .run_git(&checkout, &["rev-parse", &format!("{created}^")])
            .stdout,
        parent
    );
    assert_eq!(
        fixture
            .run_git(&checkout, &["rev-parse", &format!("{created}:staged.txt")])
            .stdout,
        staged
    );
    assert_eq!(
        fixture
            .run_git_output(
                &checkout,
                &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"]
            )
            .status
            .code(),
        Some(1),
        "HEAD must remain detached; successful commit must not enter the failure rollback"
    );
    assert_eq!(
        fixture.run_git(&checkout, &["rev-parse", "HEAD"]).stdout,
        parent
    );
    assert_eq!(
        fixture.run_git(&checkout, &["show-ref"]).stdout,
        refs_before
    );
    assert_eq!(
        fixture
            .run_git(&checkout, &["rev-parse", ":staged.txt"])
            .stdout,
        staged
    );
    assert_eq!(
        fs::read(checkout.join("staged.txt")).unwrap(),
        b"readback staged bytes\n"
    );
    assert_eq!(
        fs::read(checkout.join(".git/butter-stacks")).unwrap(),
        metadata_before
    );
    assert!(
        fixture
            .run_git(&checkout, &["reflog", "--format=%H", "HEAD"])
            .stdout
            .split(|byte| *byte == b'\n')
            .any(|line| line == created.as_bytes()),
        "created commit must remain accessible in HEAD reflog"
    );
    assert!(
        !fixture
            .run_git_output(
                &checkout,
                &["show-ref", "--verify", "--quiet", "refs/heads/topic"]
            )
            .status
            .success()
    );
}

#[cfg(unix)]
#[test]
fn create_reports_attached_head_when_rollback_post_checkout_hook_fails() {
    use std::os::unix::fs::PermissionsExt;

    let mut fixture = Fixture::new();
    let checkout = fixture.root.join("create-rollback-hook-failure");
    fixture.create_checkout(&checkout);
    fixture.run_git(&checkout, &["config", "user.name", "Butter Tests"]);
    fixture.run_git(
        &checkout,
        &["config", "user.email", "butter-tests@example.invalid"],
    );
    fixture.run_butter(&checkout, &["init", "trunk"]);
    let parent = fixture.run_git(&checkout, &["rev-parse", "HEAD"]).stdout;
    let parent_oid = String::from_utf8_lossy(&parent).trim().to_owned();
    fs::write(checkout.join("staged.txt"), b"staged rollback bytes\n").unwrap();
    fixture.run_git(&checkout, &["add", "staged.txt"]);
    let staged_entries_before = fixture
        .run_git(&checkout, &["ls-files", "--stage", "-z"])
        .stdout;
    let metadata_before = fs::read(checkout.join(".git/butter-stacks")).unwrap();
    let refs_before = fixture.run_git(&checkout, &["show-ref"]).stdout;
    let hooks = fixture.root.join("rollback-hook-failure-hooks");
    fs::create_dir(&hooks).unwrap();
    let pre_commit = hooks.join("pre-commit");
    fs::write(&pre_commit, "#!/bin/sh\nexit 1\n").unwrap();
    fs::set_permissions(&pre_commit, fs::Permissions::from_mode(0o755)).unwrap();
    let rollback_hook = hooks.join("post-checkout");
    let rollback_event = fixture.root.join("rollback-post-checkout-event");
    fs::write(
        &rollback_hook,
        format!(
            "#!/bin/sh\n\
             ref=$(git symbolic-ref --quiet --no-recurse HEAD 2>/dev/null || true)\n\
             if [ \"$ref\" = refs/heads/trunk ]; then echo ran >> '{}'; exit 1; fi\n\
             exit 0\n",
            rollback_event.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&rollback_hook, fs::Permissions::from_mode(0o755)).unwrap();
    fixture.run_git(
        &checkout,
        &["config", "core.hooksPath", hooks.to_str().unwrap()],
    );
    let real_git = std::env::split_paths(&fixture.path)
        .map(|directory| directory.join("git"))
        .find(|path| path.is_file())
        .expect("find real fixture Git executable");
    let wrapper_dir = fixture.root.join("switch-status-wrapper");
    fs::create_dir(&wrapper_dir).unwrap();
    let switch_status = fixture.root.join("rollback-switch-status");
    let wrapper = wrapper_dir.join("git");
    fs::write(
        &wrapper,
        format!(
            "#!/bin/sh\n\
             if [ \"$1\" = switch ]; then\n\
               for arg do if [ \"$arg\" = trunk ]; then '{}' \"$@\"; status=$?; echo \"$status\" > '{}'; exit \"$status\"; fi; done\n\
             fi\n\
             exec '{}' \"$@\"\n",
            real_git.display(),
            switch_status.display(),
            real_git.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o755)).unwrap();
    fixture.path = std::env::join_paths(
        std::iter::once(wrapper_dir).chain(std::env::split_paths(&fixture.path)),
    )
    .unwrap();

    let output =
        fixture.run_butter_bounded(&checkout, &["create", "rejected", "-m", "reject commit"]);
    let error = String::from_utf8_lossy(&output.stderr);

    assert!(!output.status.success(), "{output:?}");
    assert_eq!(fs::read_to_string(&switch_status).unwrap().trim(), "1");
    assert_eq!(
        fs::read_to_string(&rollback_event).unwrap().lines().count(),
        1
    );
    assert!(
        error.contains("non-forcing switch back to the source branch failed"),
        "{error}"
    );
    assert!(
        error.contains(&format!(
            "HEAD attached to refs/heads/trunk at {parent_oid}"
        )),
        "{error}"
    );
    assert!(!error.contains("HEAD remains detached"), "{error}");
    assert!(
        !error.contains("returned to the original branch"),
        "{error}"
    );
    assert!(error.contains("metadata_saved=false"), "{error}");
    assert_eq!(
        fixture
            .run_git(
                &checkout,
                &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"]
            )
            .stdout,
        b"refs/heads/trunk\n"
    );
    assert_eq!(
        fixture.run_git(&checkout, &["rev-parse", "HEAD"]).stdout,
        parent
    );
    assert_eq!(
        fixture.run_git(&checkout, &["show-ref"]).stdout,
        refs_before
    );
    assert_eq!(
        fixture
            .run_git(&checkout, &["ls-files", "--stage", "-z"])
            .stdout,
        staged_entries_before
    );
    assert_eq!(
        fixture
            .run_git_output(
                &checkout,
                &["diff-index", "--cached", "--quiet", "HEAD", "--"]
            )
            .status
            .code(),
        Some(1)
    );
    assert_eq!(
        fixture.run_git(&checkout, &["show", ":staged.txt"]).stdout,
        b"staged rollback bytes\n"
    );
    assert_eq!(
        fs::read(checkout.join(".git/butter-stacks")).unwrap(),
        metadata_before
    );
    assert!(
        !fixture
            .run_git_output(
                &checkout,
                &["show-ref", "--verify", "--quiet", "refs/heads/rejected"]
            )
            .status
            .success()
    );
    assert!(!checkout.join(".git/index.lock").exists());
}

#[cfg(unix)]
#[test]
fn create_preserves_staged_and_unstaged_changes_made_by_rejecting_hook() {
    use std::os::unix::fs::PermissionsExt;

    let fixture = Fixture::new();
    let checkout = fixture.root.join("create-hook-edits");
    fixture.create_checkout(&checkout);
    fixture.run_git(&checkout, &["config", "user.name", "Butter Tests"]);
    fixture.run_git(
        &checkout,
        &["config", "user.email", "butter-tests@example.invalid"],
    );
    fixture.run_butter(&checkout, &["init", "trunk"]);
    fs::write(checkout.join("staged.txt"), b"original staged\n").unwrap();
    fs::write(checkout.join("unstaged.txt"), b"original unstaged\n").unwrap();
    fixture.run_git(&checkout, &["add", "staged.txt", "unstaged.txt"]);
    commit_empty(&fixture, &checkout, "base");
    fs::write(checkout.join("staged.txt"), b"staged before commit\n").unwrap();
    fs::write(checkout.join("unstaged.txt"), b"unstaged before commit\n").unwrap();
    fixture.run_git(&checkout, &["add", "staged.txt"]);
    let hooks = fixture.root.join("reject-with-edits-hooks");
    fs::create_dir(&hooks).unwrap();
    let hook = hooks.join("pre-commit");
    fs::write(
        &hook,
        "#!/bin/sh\n\
         printf 'hook staged edit\\n' > staged.txt\n\
         git add staged.txt\n\
         printf 'hook unstaged edit\\n' > unstaged.txt\n\
         exit 1\n",
    )
    .unwrap();
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
    fixture.run_git(
        &checkout,
        &["config", "core.hooksPath", hooks.to_str().unwrap()],
    );
    let metadata_before = fs::read(checkout.join(".git/butter-stacks")).unwrap();

    let output = fixture.run_butter(&checkout, &["create", "rejected", "-m", "reject"]);

    assert!(!output.status.success());
    assert_eq!(
        fixture
            .run_git(
                &checkout,
                &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"]
            )
            .stdout,
        b"refs/heads/trunk\n"
    );
    assert_eq!(
        fixture.run_git(&checkout, &["show", ":staged.txt"]).stdout,
        b"hook staged edit\n"
    );
    assert_eq!(
        fixture
            .run_git_output(
                &checkout,
                &[
                    "diff-index",
                    "--cached",
                    "--ita-invisible-in-index",
                    "--quiet",
                    "HEAD",
                    "--"
                ]
            )
            .status
            .code(),
        Some(1)
    );
    assert_eq!(
        fs::read(checkout.join("staged.txt")).unwrap(),
        b"hook staged edit\n"
    );
    assert_eq!(
        fs::read(checkout.join("unstaged.txt")).unwrap(),
        b"hook unstaged edit\n"
    );
    assert_eq!(
        fs::read(checkout.join(".git/butter-stacks")).unwrap(),
        metadata_before
    );
    assert!(
        !fixture
            .run_git_output(
                &checkout,
                &["show-ref", "--verify", "--quiet", "refs/heads/rejected"]
            )
            .status
            .success()
    );
}

#[cfg(unix)]
#[test]
fn create_does_not_force_rollback_when_rejecting_hook_occupies_original_parent() {
    use std::os::unix::fs::PermissionsExt;

    let fixture = Fixture::new();
    let checkout = fixture.root.join("create-occupied-parent-rollback");
    fixture.create_checkout(&checkout);
    fixture.run_git(&checkout, &["config", "user.name", "Butter Tests"]);
    fixture.run_git(
        &checkout,
        &["config", "user.email", "butter-tests@example.invalid"],
    );
    fixture.run_butter(&checkout, &["init", "trunk"]);
    fs::write(checkout.join("staged.txt"), b"staged edit\n").unwrap();
    fixture.run_git(&checkout, &["add", "staged.txt"]);
    let parent = fixture.run_git(&checkout, &["rev-parse", "HEAD"]).stdout;
    let metadata_before = fs::read(checkout.join(".git/butter-stacks")).unwrap();
    let linked = fixture.root.join("rollback-parent-linked");
    let hook_dir = fixture.root.join("occupied-parent-hooks");
    fs::create_dir(&hook_dir).unwrap();
    let post_checkout = hook_dir.join("post-checkout");
    fs::write(
        &post_checkout,
        format!(
            "#!/bin/sh\n\
             ref=$(git symbolic-ref --quiet --no-recurse HEAD 2>/dev/null || true)\n\
             if [ -z \"$ref\" ] && [ ! -e '{}/occupied' ]; then\n\
               git worktree add --quiet '{}' trunk || exit 2\n\
               : > '{}/occupied'\n\
             fi\n",
            hook_dir.display(),
            linked.display(),
            hook_dir.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&post_checkout, fs::Permissions::from_mode(0o755)).unwrap();
    let pre_commit = hook_dir.join("pre-commit");
    fs::write(&pre_commit, "#!/bin/sh\nexit 1\n").unwrap();
    fs::set_permissions(&pre_commit, fs::Permissions::from_mode(0o755)).unwrap();
    fixture.run_git(
        &checkout,
        &["config", "core.hooksPath", hook_dir.to_str().unwrap()],
    );

    let output = fixture.run_butter(&checkout, &["create", "not-created", "-m", "reject"]);
    let error = String::from_utf8_lossy(&output.stderr);

    assert!(!output.status.success());
    assert!(error.contains("HEAD detached at "), "{error}");
    assert!(error.contains("metadata_saved=false"));
    assert_eq!(
        fixture.run_git(&linked, &["rev-parse", "HEAD"]).stdout,
        parent
    );
    assert_eq!(
        fixture
            .run_git(
                &linked,
                &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"]
            )
            .stdout,
        b"refs/heads/trunk\n"
    );
    assert_eq!(
        fixture
            .run_git_output(
                &checkout,
                &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"]
            )
            .status
            .code(),
        Some(1)
    );
    assert_eq!(
        fixture.run_git(&checkout, &["rev-parse", "HEAD"]).stdout,
        parent
    );
    assert_eq!(
        fixture.run_git(&checkout, &["show", ":staged.txt"]).stdout,
        b"staged edit\n"
    );
    assert_eq!(
        fixture
            .run_git_output(
                &checkout,
                &["diff-index", "--cached", "--quiet", "HEAD", "--"]
            )
            .status
            .code(),
        Some(1)
    );
    assert_eq!(
        fs::read(checkout.join(".git/butter-stacks")).unwrap(),
        metadata_before
    );
    assert_eq!(
        fs::read(checkout.join("staged.txt")).unwrap(),
        b"staged edit\n"
    );
    assert!(
        !fixture
            .run_git_output(
                &checkout,
                &["show-ref", "--verify", "--quiet", "refs/heads/not-created"]
            )
            .status
            .success()
    );
}

#[test]
fn create_help_does_not_require_git() {
    let fixture = Fixture::new();

    let output = fixture.run_butter_without_git(&fixture.root, &["create", "--help"]);

    assert!(output.status.success());
    assert!(String::from_utf8_lossy(&output.stdout).contains("bs create"));
}

#[cfg(unix)]
#[test]
fn create_preview_never_calls_fsmonitor_while_holding_live_index_lock() {
    use std::os::unix::fs::PermissionsExt;

    let fixture = Fixture::new();
    let checkout = fixture.root.join("create-fsmonitor");
    fixture.create_checkout(&checkout);
    fixture.run_butter(&checkout, &["init", "trunk"]);
    fs::write(checkout.join("tracked.txt"), "base\n").unwrap();
    fixture.run_git(&checkout, &["add", "tracked.txt"]);
    commit_empty(&fixture, &checkout, "base tracked file");
    let parent_oid =
        String::from_utf8_lossy(&fixture.run_git(&checkout, &["rev-parse", "HEAD"]).stdout)
            .trim()
            .to_owned();
    let event_log = fixture.root.join("hook-events");
    let hooks = fixture.root.join("hooks");
    fs::create_dir(&hooks).unwrap();
    let monitor = hooks.join("fsmonitor");
    fs::write(
        &monitor,
        format!(
            "#!/bin/sh\n\
             if [ \"$1\" = version ]; then printf 'version 1\\n'; exit 0; fi\n\
             if [ -e '{}/.git/index.lock' ]; then echo fsmonitor-locked >> '{}'; else echo fsmonitor-unlocked >> '{}'; fi\n\
             printf 'token\\0'\n",
            checkout.display(), event_log.display(), event_log.display()
        ),
    ).unwrap();
    fs::set_permissions(&monitor, fs::Permissions::from_mode(0o755)).unwrap();
    let publication = hooks.join("reference-transaction");
    fs::write(
        &publication,
        format!(
            "#!/bin/sh\n\
             if [ \"$1\" = prepared ]; then while read old new ref; do if [ \"$ref\" = refs/heads/preview ]; then printf 'child-prepared:%s:%s:%s\\n' \"$old\" \"$new\" \"$ref\" >> '{}'; fi; done; fi\n",
            event_log.display()
        ),
    ).unwrap();
    fs::set_permissions(&publication, fs::Permissions::from_mode(0o755)).unwrap();
    fixture.run_git(
        &checkout,
        &["config", "core.fsmonitor", monitor.to_str().unwrap()],
    );
    fixture.run_git(
        &checkout,
        &["config", "core.hooksPath", hooks.to_str().unwrap()],
    );
    let control = fixture.run_git_output(
        &checkout,
        &["diff-index", "--cached", "--quiet", "HEAD", "--"],
    );
    assert!(control.status.success());
    assert!(
        fs::read_to_string(&event_log)
            .unwrap_or_default()
            .contains("fsmonitor-unlocked"),
        "control read did not prove the configured FSMonitor hook ran"
    );
    fs::write(checkout.join(".git/index.lock"), b"manual test lock").unwrap();
    let locked_control = fixture.run_git_output(
        &checkout,
        &["diff-index", "--cached", "--quiet", "HEAD", "--"],
    );
    assert!(locked_control.status.success());
    fs::remove_file(checkout.join(".git/index.lock")).unwrap();
    assert!(
        fs::read_to_string(&event_log)
            .unwrap()
            .contains("fsmonitor-locked")
    );

    fs::write(checkout.join("tracked.txt"), "staged edit\n").unwrap();
    fixture.run_git(&checkout, &["add", "tracked.txt"]);
    fs::write(checkout.join("tracked.txt"), "base\n").unwrap();
    assert_eq!(
        fixture
            .run_git_output(
                &checkout,
                &["diff-index", "--cached", "--quiet", "HEAD", "--"]
            )
            .status
            .code(),
        Some(1),
        "control must begin with an actual staged difference"
    );
    fs::write(&event_log, "").unwrap();

    let output = fixture.run_butter(
        &checkout,
        &["create", "preview", "--no-interactive", "--update"],
    );

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let events = fs::read_to_string(&event_log).unwrap();
    let expected_marker = format!(
        "child-prepared:{}:{}:refs/heads/preview\n",
        "0".repeat(parent_oid.len()),
        parent_oid
    );
    let prepared = events.find("child-prepared:").expect("publication marker");
    assert_eq!(events.matches("child-prepared:").count(), 1);
    assert_eq!(
        events[prepared..]
            .split('\n')
            .next()
            .map(|line| format!("{line}\n"))
            .unwrap(),
        expected_marker
    );
    assert!(
        !events[..prepared].contains("fsmonitor-locked"),
        "FSMonitor observed Butter's live index lock before ref publication: {events}"
    );
    assert_eq!(
        fixture
            .run_git_output(
                &checkout,
                &[
                    "diff-index",
                    "--cached",
                    "--ita-invisible-in-index",
                    "--quiet",
                    "HEAD",
                    "--"
                ]
            )
            .status
            .code(),
        Some(0)
    );
    assert_eq!(
        fixture.run_git(&checkout, &["rev-parse", "HEAD"]).stdout,
        format!("{parent_oid}\n").as_bytes()
    );
    assert_eq!(
        fixture
            .run_git(
                &checkout,
                &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"]
            )
            .stdout,
        b"refs/heads/preview\n"
    );
    assert_eq!(
        fixture
            .run_git(&checkout, &["rev-parse", "refs/heads/preview"])
            .stdout,
        format!("{parent_oid}\n").as_bytes()
    );
    assert!(!checkout.join(".git/index.lock").exists());
}

#[test]
fn create_empty_update_keeps_a_preexisting_index_lock_and_winner_bytes() {
    let fixture = Fixture::new();
    let checkout = fixture.root.join("create-existing-index-lock");
    fixture.create_checkout(&checkout);
    fixture.run_butter(&checkout, &["init", "trunk"]);
    fs::write(checkout.join("tracked.txt"), "base\n").unwrap();
    fixture.run_git(&checkout, &["add", "tracked.txt"]);
    commit_empty(&fixture, &checkout, "base");
    fs::write(checkout.join("tracked.txt"), "staged\n").unwrap();
    fixture.run_git(&checkout, &["add", "tracked.txt"]);
    fs::write(checkout.join("tracked.txt"), "base\n").unwrap();
    let index_before = fs::read(checkout.join(".git/index")).unwrap();
    let metadata_before = fs::read(checkout.join(".git/butter-stacks")).unwrap();
    let lock_path = checkout.join(".git/index.lock");
    fs::write(&lock_path, b"lock owner bytes").unwrap();

    let output = fixture.run_butter(
        &checkout,
        &["create", "preview", "--no-interactive", "--update"],
    );

    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("index lock"));
    assert_eq!(fs::read(&lock_path).unwrap(), b"lock owner bytes");
    assert_eq!(fs::read(checkout.join(".git/index")).unwrap(), index_before);
    assert_eq!(
        fs::read(checkout.join(".git/butter-stacks")).unwrap(),
        metadata_before
    );
    assert!(
        !fixture
            .run_git_output(
                &checkout,
                &["show-ref", "--verify", "--quiet", "refs/heads/preview"]
            )
            .status
            .success()
    );
}

#[test]
fn create_empty_update_in_linked_worktree_only_replaces_that_worktrees_index() {
    let fixture = Fixture::new();
    let checkout = fixture.root.join("create-linked-primary");
    fixture.create_checkout(&checkout);
    fixture.run_butter(&checkout, &["init", "trunk"]);
    fixture.run_git(&checkout, &["checkout", "--quiet", "-b", "other"]);
    let linked = fixture.root.join("create-linked-child");
    fixture.run_git(
        &checkout,
        &[
            "worktree",
            "add",
            "--quiet",
            linked.to_str().unwrap(),
            "trunk",
        ],
    );
    fs::write(linked.join("tracked.txt"), "base\n").unwrap();
    fixture.run_git(&linked, &["add", "tracked.txt"]);
    commit_empty(&fixture, &linked, "linked base");
    let primary_index_path = checkout.join(".git/index");
    let primary_before = fs::read(&primary_index_path).unwrap();
    fs::write(linked.join("tracked.txt"), "staged edit\n").unwrap();
    fixture.run_git(&linked, &["add", "tracked.txt"]);
    fs::write(linked.join("tracked.txt"), "base\n").unwrap();

    let output = fixture.run_butter(
        &linked,
        &["create", "preview", "--no-interactive", "--update"],
    );

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(fs::read(&primary_index_path).unwrap(), primary_before);
    assert_eq!(
        fixture
            .run_git_output(
                &linked,
                &["diff-index", "--cached", "--quiet", "HEAD", "--"]
            )
            .status
            .code(),
        Some(0)
    );
    assert_eq!(
        fixture
            .run_git(
                &linked,
                &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"]
            )
            .stdout,
        b"refs/heads/preview\n"
    );
    let primary_list = fixture.run_butter(&checkout, &["ls"]);
    assert!(primary_list.status.success());
    assert!(String::from_utf8_lossy(&primary_list.stdout).contains("preview"));
}

#[test]
fn create_empty_update_with_absent_index_keeps_it_absent_until_checkout() {
    let fixture = Fixture::new();
    let checkout = fixture.root.join("create-absent-index");
    fixture.create_checkout(&checkout);
    fixture.run_butter(&checkout, &["init", "trunk"]);
    commit_empty(&fixture, &checkout, "empty parent");
    fs::remove_file(checkout.join(".git/index")).unwrap();
    let metadata = checkout.join(".git/butter-stacks");
    let events = fixture.root.join("index-presence");
    let hooks = fixture.root.join("hooks");
    fs::create_dir(&hooks).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let hook = hooks.join("reference-transaction");
        fs::write(
            &hook,
            format!(
                "#!/bin/sh\nif [ \"$1\" = prepared ]; then while read old new ref; do if [ \"$ref\" = refs/heads/preview ]; then test -e '{}/.git/index' && echo present > '{}' || echo absent > '{}'; fi; done; fi\n",
                checkout.display(), events.display(), events.display()
            ),
        ).unwrap();
        fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
        fixture.run_git(
            &checkout,
            &["config", "core.hooksPath", hooks.to_str().unwrap()],
        );
    }
    fs::write(checkout.join("untracked.txt"), "not staged\n").unwrap();

    let output = fixture.run_butter(
        &checkout,
        &["create", "preview", "--no-interactive", "--update"],
    );

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    #[cfg(unix)]
    assert_eq!(fs::read(&events).unwrap(), b"absent\n");
    assert!(metadata.exists());
    assert_eq!(
        fixture
            .run_git_output(
                &checkout,
                &[
                    "diff-index",
                    "--cached",
                    "--ita-invisible-in-index",
                    "--quiet",
                    "HEAD",
                    "--"
                ]
            )
            .status
            .code(),
        Some(0)
    );
    assert_eq!(
        fs::read(checkout.join("untracked.txt")).unwrap(),
        b"not staged\n"
    );
}

#[cfg(unix)]
#[test]
fn create_drains_noisy_reference_transaction_hook_and_checks_commit_acknowledgment() {
    use std::os::unix::fs::PermissionsExt;

    let fixture = Fixture::new();
    let checkout = fixture.root.join("create-noisy-ref-hook");
    fixture.create_checkout(&checkout);
    fixture.run_butter(&checkout, &["init", "trunk"]);
    let parent = fixture.run_git(&checkout, &["rev-parse", "HEAD"]).stdout;
    let parent_oid = String::from_utf8_lossy(&parent).trim().to_owned();
    let hooks = fixture.root.join("noisy-ref-hooks");
    fs::create_dir(&hooks).unwrap();
    let hook = hooks.join("reference-transaction");
    fs::write(
        &hook,
        "#!/bin/sh\n\
         if [ \"$1\" = prepared ]; then\n\
           head -c 262144 /dev/zero | tr '\\000' x\n\
           head -c 262144 /dev/zero | tr '\\000' y >&2\n\
         fi\n",
    )
    .unwrap();
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
    fixture.run_git(
        &checkout,
        &["config", "core.hooksPath", hooks.to_str().unwrap()],
    );

    let output = fixture.run_butter_bounded(&checkout, &["create", "preview", "--no-interactive"]);

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        fixture
            .run_git(
                &checkout,
                &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"]
            )
            .stdout,
        b"refs/heads/preview\n"
    );
    assert_eq!(
        fixture
            .run_git(&checkout, &["rev-parse", "refs/heads/trunk"])
            .stdout,
        parent
    );
    assert_eq!(
        fixture
            .run_git(&checkout, &["rev-parse", "refs/heads/preview"])
            .stdout,
        parent
    );
    assert_eq!(
        fs::read(checkout.join(".git/butter-stacks")).unwrap(),
        format!(
            "butter-stacks-v0\nrefs/heads/trunk\n\
             refs/heads/preview\trefs/heads/trunk\t{parent_oid}\n"
        )
        .as_bytes()
    );
    assert!(!checkout.join(".git/refs/heads/preview.lock").exists());
    assert!(!checkout.join(".git/butter-stacks.lock").exists());
}

#[cfg(unix)]
#[test]
fn create_reports_aborted_ref_transaction_without_publishing_or_saving_metadata() {
    use std::os::unix::fs::PermissionsExt;

    let fixture = Fixture::new();
    let checkout = fixture.root.join("create-aborted-ref-transaction");
    fixture.create_checkout(&checkout);
    fixture.run_butter(&checkout, &["init", "trunk"]);
    let parent = fixture.run_git(&checkout, &["rev-parse", "HEAD"]).stdout;
    let metadata = fs::read(checkout.join(".git/butter-stacks")).unwrap();
    let hooks = fixture.root.join("abort-ref-hooks");
    fs::create_dir(&hooks).unwrap();
    let hook = hooks.join("reference-transaction");
    fs::write(
        &hook,
        "#!/bin/sh\nif [ \"$1\" = prepared ]; then exit 1; fi\n",
    )
    .unwrap();
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
    fixture.run_git(
        &checkout,
        &["config", "core.hooksPath", hooks.to_str().unwrap()],
    );

    let output = fixture.run_butter(&checkout, &["create", "preview", "--no-interactive"]);
    let error = String::from_utf8_lossy(&output.stderr);

    assert!(!output.status.success());
    assert!(error.contains("prepare acknowledgment") || error.contains("prepare:"));
    assert!(error.contains("metadata_saved=false"));
    assert!(error.contains("HEAD attached to refs/heads/trunk"));
    assert_eq!(
        fixture
            .run_git(&checkout, &["rev-parse", "refs/heads/trunk"])
            .stdout,
        parent
    );
    assert!(
        !fixture
            .run_git_output(
                &checkout,
                &["show-ref", "--verify", "--quiet", "refs/heads/preview"]
            )
            .status
            .success()
    );
    assert_eq!(
        fs::read(checkout.join(".git/butter-stacks")).unwrap(),
        metadata
    );
}

#[cfg(unix)]
#[test]
fn color_create_keeps_verification_advice_and_observed_refs_plain() {
    let f = repair::setup();
    let oid = repair::git(&f, &["rev-parse", "HEAD"]);
    let hook = f.root.join("repo/.git/hooks/post-checkout");
    fs::write(&hook, "#!/bin/sh\ngit symbolic-ref HEAD refs/heads/trunk\n").unwrap();
    fs::set_permissions(hook, fs::Permissions::from_mode(0o755)).unwrap();

    let error = f.terminal_error(&["create", "topic", "--no-interactive"]);

    let problem = "checkout/ref verification failed";
    let context = format!(
        "; preserve current HEAD and refs; HEAD attached to refs/heads/trunk at {oid}; \
         source refs/heads/trunk={oid} (expected {oid}); child refs/heads/topic={oid} (expected {oid}); metadata_saved=false\n"
    );
    assert_eq!(strip_color(&error), format!("bs: {problem}{context}"));
    assert_eq!(error, format!("{}{context}", expected_problem(31, problem)));
}

#[cfg(unix)]
#[test]
fn color_create_aborts_unexpected_prepare_acknowledgment_with_bounded_ref_cleanup() {
    let mut fixture = Fixture::new();
    let checkout = fixture.root.join("repo");
    fixture.create_checkout(&checkout);
    fixture.run_butter(&checkout, &["init", "trunk"]);
    let parent = fixture.run_git(&checkout, &["rev-parse", "HEAD"]).stdout;
    let refs_before = fixture.run_git(&checkout, &["show-ref"]).stdout;
    let index_before = fs::read(checkout.join(".git/index")).unwrap();
    let metadata_before = fs::read(checkout.join(".git/butter-stacks")).unwrap();
    fixture.wrap_git(
        r#"if [ "$1" = update-ref ] && [ "$2" = --stdin ]; then
    real-git "$@" | sed -u 's/^prepare: ok$/prepare: unexpected `bs abort`/'
    exit $?
fi"#,
    );

    let args = ["create", "preview", "--no-interactive"];
    let output = fixture.run_butter_bounded(&checkout, &args);
    let error = String::from_utf8_lossy(&output.stderr);
    let colored = fixture.terminal_error(&args);

    assert_eq!(strip_color(&colored), error);
    let problem = expected_problem(31, "Git returned unexpected prepare acknowledgment");
    assert!(
        colored.starts_with(&format!("{problem}: prepare: unexpected `bs abort`; HEAD ")),
        "{colored:?}"
    );

    assert!(!output.status.success(), "{output:?}");
    assert_ne!(
        output.status.code(),
        Some(124),
        "bounded command timed out: {error}"
    );
    assert!(
        error.contains("unexpected prepare acknowledgment"),
        "{error}"
    );
    assert!(error.contains("metadata_saved=false"), "{error}");
    assert!(
        error.contains("HEAD attached to refs/heads/trunk"),
        "{error}"
    );
    assert_eq!(
        fixture.run_git(&checkout, &["show-ref"]).stdout,
        refs_before
    );
    assert_eq!(
        fixture
            .run_git(&checkout, &["rev-parse", "refs/heads/trunk"])
            .stdout,
        parent
    );
    assert_eq!(fs::read(checkout.join(".git/index")).unwrap(), index_before);
    assert_eq!(
        fs::read(checkout.join(".git/butter-stacks")).unwrap(),
        metadata_before
    );
    assert!(!checkout.join(".git/index.lock").exists());
    assert!(!checkout.join(".git/refs/heads/preview.lock").exists());
    assert!(!checkout.join(".git/butter-stacks.lock").exists());
    assert!(
        !fixture
            .run_git_output(
                &checkout,
                &["show-ref", "--verify", "--quiet", "refs/heads/preview"]
            )
            .status
            .success()
    );
}

#[cfg(unix)]
#[test]
fn create_all_installs_an_empty_candidate_from_an_absent_live_index_before_publish() {
    use std::os::unix::fs::PermissionsExt;

    let fixture = Fixture::new();
    let checkout = fixture.root.join("create-absent-index-present-candidate");
    fixture.create_checkout(&checkout);
    fixture.run_butter(&checkout, &["init", "trunk"]);
    fs::write(checkout.join("tracked.txt"), b"tracked parent\n").unwrap();
    fixture.run_git(&checkout, &["add", "--", "tracked.txt"]);
    commit_empty(&fixture, &checkout, "tracked parent");
    let parent = fixture.run_git(&checkout, &["rev-parse", "HEAD"]).stdout;
    fs::remove_file(checkout.join(".git/index")).unwrap();
    let hook_dir = fixture.root.join("absent-index-hooks");
    fs::create_dir(&hook_dir).unwrap();
    let event = fixture.root.join("absent-index-event");
    let index = checkout.join(".git/index");
    let hook = hook_dir.join("reference-transaction");
    fs::write(
        &hook,
        format!(
            "#!/bin/sh\n\
             if [ \"$1\" = prepared ]; then\n\
               while read old new ref; do\n\
                 if [ \"$ref\" = refs/heads/preview ]; then\n\
                   if [ -f '{}' ] && git diff-index --cached --quiet '{}' -- && git ls-files --error-unmatch -- tracked.txt >/dev/null 2>&1; then echo present-empty > '{}'; else echo absent-or-dirty > '{}'; fi\n\
                 fi\n\
               done\n\
             fi\n",
            index.display(),
            String::from_utf8_lossy(&parent).trim(),
            event.display(),
            event.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
    fixture.run_git(
        &checkout,
        &["config", "core.hooksPath", hook_dir.to_str().unwrap()],
    );

    let output = fixture.run_butter(
        &checkout,
        &["create", "preview", "--no-interactive", "--all"],
    );

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(fs::read(&event).unwrap(), b"present-empty\n");
    assert_eq!(
        fixture
            .run_git(&checkout, &["rev-parse", "refs/heads/preview"])
            .stdout,
        parent
    );
    assert_eq!(
        fixture
            .run_git(&checkout, &["rev-parse", "refs/heads/trunk"])
            .stdout,
        parent
    );
    assert_eq!(
        fixture
            .run_git_output(
                &checkout,
                &["diff-index", "--cached", "--quiet", "HEAD", "--"]
            )
            .status
            .code(),
        Some(0)
    );
}

#[test]
fn create_no_message_all_uses_exact_staged_result_when_worktree_matches_head() {
    let fixture = Fixture::new();
    let checkout = fixture.root.join("create-all-empty-preview");
    fixture.create_checkout(&checkout);
    fixture.run_butter(&checkout, &["init", "trunk"]);
    fs::write(checkout.join("tracked.txt"), "base\n").unwrap();
    fixture.run_git(&checkout, &["add", "tracked.txt"]);
    commit_empty(&fixture, &checkout, "tracked base");
    let parent = fixture.run_git(&checkout, &["rev-parse", "HEAD"]).stdout;
    fs::write(checkout.join("tracked.txt"), "staged edit\n").unwrap();
    fixture.run_git(&checkout, &["add", "tracked.txt"]);
    fs::write(checkout.join("tracked.txt"), "base\n").unwrap();

    let output = fixture.run_butter(
        &checkout,
        &["create", "preview", "--no-interactive", "--all"],
    );

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        fixture.run_git(&checkout, &["rev-parse", "HEAD"]).stdout,
        parent
    );
    assert_eq!(
        fixture
            .run_git_output(
                &checkout,
                &["diff-index", "--cached", "--quiet", "HEAD", "--"]
            )
            .status
            .code(),
        Some(0)
    );
}

#[cfg(unix)]
#[test]
fn create_preserves_detached_commit_when_child_ref_is_won_late() {
    use std::os::unix::fs::PermissionsExt;

    let fixture = Fixture::new();
    let checkout = fixture.root.join("create-late-ref-winner");
    fixture.create_checkout(&checkout);
    fixture.run_git(&checkout, &["config", "user.name", "Butter Tests"]);
    fixture.run_git(
        &checkout,
        &["config", "user.email", "butter-tests@example.invalid"],
    );
    fixture.run_butter(&checkout, &["init", "trunk"]);
    let parent = fixture.run_git(&checkout, &["rev-parse", "HEAD"]).stdout;
    fs::write(checkout.join("feature.txt"), "feature\n").unwrap();
    fixture.run_git(&checkout, &["add", "feature.txt"]);
    let hooks = fixture.root.join("late-hooks");
    fs::create_dir(&hooks).unwrap();
    let post_commit = hooks.join("post-commit");
    fs::write(
        &post_commit,
        format!(
            "#!/bin/sh\ngit branch feature '{}'\n",
            String::from_utf8_lossy(&parent).trim()
        ),
    )
    .unwrap();
    fs::set_permissions(&post_commit, fs::Permissions::from_mode(0o755)).unwrap();
    fixture.run_git(
        &checkout,
        &["config", "core.hooksPath", hooks.to_str().unwrap()],
    );

    let output = fixture.run_butter(&checkout, &["create", "feature", "-m", "feature"]);

    assert!(!output.status.success());
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(error.contains("HEAD detached at "));
    assert!(error.contains("metadata_saved=false"));
    let detached = fixture.run_git(&checkout, &["rev-parse", "HEAD"]).stdout;
    assert_ne!(detached, parent);
    assert_eq!(
        fixture
            .run_git(&checkout, &["show", "-s", "--format=%P", "HEAD"])
            .stdout,
        parent
    );
    assert_eq!(
        fixture
            .run_git(&checkout, &["rev-parse", "refs/heads/feature"])
            .stdout,
        parent
    );
    assert_eq!(
        fixture
            .run_git_output(
                &checkout,
                &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"]
            )
            .status
            .code(),
        Some(1)
    );
    assert_eq!(
        fixture
            .run_git_output(
                &checkout,
                &["diff-tree", "--no-commit-id", "--name-only", "-r", "HEAD"]
            )
            .stdout,
        b"feature.txt\n"
    );
}

#[cfg(unix)]
#[test]
fn create_preserves_late_dangling_child_and_same_oid_symbolic_source_winners() {
    use std::os::unix::fs::PermissionsExt;

    for mutation in ["dangling-child", "symbolic-source"] {
        let fixture = Fixture::new();
        let checkout = fixture.root.join(format!("create-late-{mutation}"));
        fixture.create_checkout(&checkout);
        fixture.run_git(&checkout, &["config", "user.name", "Butter Tests"]);
        fixture.run_git(
            &checkout,
            &["config", "user.email", "butter-tests@example.invalid"],
        );
        fixture.run_butter(&checkout, &["init", "trunk"]);
        let parent = fixture.run_git(&checkout, &["rev-parse", "HEAD"]).stdout;
        fs::write(checkout.join("commit.txt"), b"will remain detached\n").unwrap();
        fixture.run_git(&checkout, &["add", "commit.txt"]);
        let hooks = fixture.root.join(format!("late-{mutation}-hooks"));
        fs::create_dir(&hooks).unwrap();
        let hook = hooks.join("post-commit");
        let script = if mutation == "dangling-child" {
            "#!/bin/sh\ngit symbolic-ref refs/heads/feature refs/heads/missing\n"
        } else {
            "#!/bin/sh\n\
             git branch alternate \"$(git rev-parse HEAD^)\" || exit 1\n\
             git update-ref -d refs/heads/trunk || exit 1\n\
             git symbolic-ref refs/heads/trunk refs/heads/alternate\n"
        };
        fs::write(&hook, script).unwrap();
        fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
        fixture.run_git(
            &checkout,
            &["config", "core.hooksPath", hooks.to_str().unwrap()],
        );
        let metadata_before = fs::read(checkout.join(".git/butter-stacks")).unwrap();

        let output = fixture.run_butter(&checkout, &["create", "feature", "-m", "late race"]);
        let error = String::from_utf8_lossy(&output.stderr);
        let detached = fixture.run_git(&checkout, &["rev-parse", "HEAD"]).stdout;

        assert!(!output.status.success(), "{mutation}: {error}");
        assert_ne!(detached, parent);
        assert_eq!(
            fixture
                .run_git(&checkout, &["show", "-s", "--format=%P", "HEAD"])
                .stdout,
            parent
        );
        assert_eq!(
            fixture
                .run_git_output(
                    &checkout,
                    &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"]
                )
                .status
                .code(),
            Some(1)
        );
        assert!(error.contains("HEAD detached at "));
        assert!(error.contains("metadata_saved=false"));
        assert_eq!(
            fs::read(checkout.join(".git/butter-stacks")).unwrap(),
            metadata_before
        );
        if mutation == "dangling-child" {
            assert_eq!(
                fixture
                    .run_git(
                        &checkout,
                        &[
                            "symbolic-ref",
                            "--quiet",
                            "--no-recurse",
                            "refs/heads/feature"
                        ]
                    )
                    .stdout,
                b"refs/heads/missing\n"
            );
            assert!(
                !fixture
                    .run_git_output(&checkout, &["rev-parse", "--verify", "refs/heads/feature"])
                    .status
                    .success()
            );
            assert_eq!(
                fixture
                    .run_git(&checkout, &["rev-parse", "refs/heads/trunk"])
                    .stdout,
                parent
            );
        } else {
            assert_eq!(
                fixture
                    .run_git(
                        &checkout,
                        &[
                            "symbolic-ref",
                            "--quiet",
                            "--no-recurse",
                            "refs/heads/trunk"
                        ]
                    )
                    .stdout,
                b"refs/heads/alternate\n"
            );
            assert_eq!(
                fixture
                    .run_git(&checkout, &["rev-parse", "refs/heads/alternate"])
                    .stdout,
                parent
            );
            assert_eq!(
                fixture
                    .run_git(&checkout, &["rev-parse", "refs/heads/trunk"])
                    .stdout,
                parent
            );
            assert!(error.contains("source ref `refs/heads/trunk` became symbolic"));
        }
    }
}

#[cfg(unix)]
#[test]
fn create_keeps_published_branch_and_metadata_winner_after_post_checkout_race() {
    use std::os::unix::fs::PermissionsExt;

    let fixture = Fixture::new();
    let checkout = fixture.root.join("create-metadata-winner");
    fixture.create_checkout(&checkout);
    fixture.run_butter(&checkout, &["init", "trunk"]);
    let metadata = checkout.join(".git/butter-stacks");
    let hooks = fixture.root.join("metadata-hooks");
    fs::create_dir(&hooks).unwrap();
    let hook = hooks.join("post-checkout");
    let winner = b"metadata winner bytes\n";
    fs::write(
        &hook,
        format!(
            "#!/bin/sh\n\
             ref=$(git symbolic-ref --quiet --no-recurse HEAD 2>/dev/null || true)\n\
             if [ \"$ref\" = refs/heads/feature ]; then printf 'metadata winner bytes\\n' > '{}'; fi\n",
            metadata.display()
        ),
    ).unwrap();
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
    fixture.run_git(
        &checkout,
        &["config", "core.hooksPath", hooks.to_str().unwrap()],
    );

    let output = fixture.run_butter(&checkout, &["create", "feature", "--no-interactive"]);

    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("metadata was not saved"));
    assert_eq!(fs::read(&metadata).unwrap(), winner);
    assert_eq!(
        fixture
            .run_git(
                &checkout,
                &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"]
            )
            .stdout,
        b"refs/heads/feature\n"
    );
    assert_eq!(
        fixture.run_git(&checkout, &["rev-parse", "feature"]).stdout,
        fixture.run_git(&checkout, &["rev-parse", "trunk"]).stdout
    );
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(
        error.contains("HEAD attached to refs/heads/feature"),
        "{error}"
    );
    assert!(error.contains("metadata_saved=false"));
}

#[cfg(unix)]
#[test]
fn create_preserves_metadata_winner_after_real_commit_and_checkout() {
    use std::os::unix::fs::PermissionsExt;

    let fixture = Fixture::new();
    let checkout = fixture.root.join("create-committed-metadata-winner");
    fixture.create_checkout(&checkout);
    fixture.run_git(&checkout, &["config", "user.name", "Butter Tests"]);
    fixture.run_git(
        &checkout,
        &["config", "user.email", "butter-tests@example.invalid"],
    );
    fixture.run_butter(&checkout, &["init", "trunk"]);
    let parent = fixture.run_git(&checkout, &["rev-parse", "HEAD"]).stdout;
    fs::write(checkout.join("committed.txt"), b"committed content\n").unwrap();
    fixture.run_git(&checkout, &["add", "committed.txt"]);
    let metadata = checkout.join(".git/butter-stacks");
    let winner = b"external metadata winner\n";
    let hooks = fixture.root.join("committed-metadata-hooks");
    fs::create_dir(&hooks).unwrap();
    let hook = hooks.join("post-checkout");
    fs::write(
        &hook,
        format!(
            "#!/bin/sh\n\
             if [ \"$(git symbolic-ref --quiet --no-recurse HEAD 2>/dev/null || true)\" = refs/heads/feature ]; then printf 'external metadata winner\\n' > '{}'; fi\n",
            metadata.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
    fixture.run_git(
        &checkout,
        &["config", "core.hooksPath", hooks.to_str().unwrap()],
    );

    let output = fixture.run_butter(&checkout, &["create", "feature", "-m", "saved commit"]);
    let error = String::from_utf8_lossy(&output.stderr);
    let child = fixture
        .run_git(&checkout, &["rev-parse", "refs/heads/feature"])
        .stdout;

    assert!(!output.status.success());
    assert!(error.contains("metadata_saved=false"));
    assert!(error.contains("HEAD attached to refs/heads/feature"));
    assert_eq!(fs::read(&metadata).unwrap(), winner);
    assert_eq!(
        fixture
            .run_git(
                &checkout,
                &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"]
            )
            .stdout,
        b"refs/heads/feature\n"
    );
    assert_ne!(child, parent);
    assert_eq!(
        fixture.run_git(&checkout, &["rev-parse", "HEAD"]).stdout,
        child
    );
    assert_eq!(
        fixture
            .run_git(&checkout, &["rev-parse", "refs/heads/trunk"])
            .stdout,
        parent
    );
    assert_eq!(
        fixture
            .run_git(&checkout, &["show", "-s", "--format=%P", "HEAD"])
            .stdout,
        parent
    );
    assert_eq!(
        fixture
            .run_git(&checkout, &["show", "-s", "--format=%s", "HEAD"])
            .stdout,
        b"saved commit\n"
    );
    assert_eq!(
        fixture
            .run_git(&checkout, &["show", "HEAD:committed.txt"])
            .stdout,
        b"committed content\n"
    );
    assert_eq!(
        fixture
            .run_git_output(
                &checkout,
                &["diff-index", "--cached", "--quiet", "HEAD", "--"]
            )
            .status
            .code(),
        Some(0)
    );
}

#[cfg(unix)]
#[test]
fn create_revalidates_existing_metadata_graph_after_lock_acquisition() {
    assert_create_rejects_stale_graph(false);
}

#[cfg(unix)]
#[test]
fn create_revalidates_existing_metadata_graph_after_temporary_metadata_sync() {
    assert_create_rejects_stale_graph(true);
}

#[cfg(unix)]
fn assert_create_rejects_stale_graph(should_wait_for_temp: bool) {
    let fixture = Fixture::new();
    let checkout = fixture.root.join("create-stale-metadata-graph");
    fixture.create_checkout(&checkout);
    fixture.run_git(&checkout, &["config", "user.name", "Butter Tests"]);
    fixture.run_git(
        &checkout,
        &["config", "user.email", "butter-tests@example.invalid"],
    );
    fixture.run_butter(&checkout, &["init", "trunk"]);
    let trunk = fixture.run_git(&checkout, &["rev-parse", "HEAD"]).stdout;
    fixture.run_git(&checkout, &["branch", "prior"]);
    fixture.run_git(&checkout, &["switch", "--quiet", "prior"]);
    fixture.run_git(
        &checkout,
        &[
            "-c",
            "user.name=Butter Tests",
            "-c",
            "user.email=butter-tests@example.invalid",
            "commit",
            "--allow-empty",
            "--quiet",
            "-m",
            "prior child",
        ],
    );
    fixture.run_git(&checkout, &["switch", "--quiet", "trunk"]);
    let tracked = fixture.run_butter(&checkout, &["track", "prior", "--parent", "trunk"]);
    assert!(
        tracked.status.success(),
        "{}",
        String::from_utf8_lossy(&tracked.stderr)
    );
    let metadata_path = checkout.join(".git/butter-stacks");
    let metadata_before = fs::read(&metadata_path).unwrap();
    let wrapper_dir = fixture.root.join("git-wrapper");
    fs::create_dir(&wrapper_dir).unwrap();
    let wrapper = wrapper_dir.join("git");
    let winner = fixture.root.join("unrelated-commit");
    let event = fixture.root.join("metadata-lock-seen");
    let temp_check = if should_wait_for_temp {
        r#"[ -s ".git/.butter-stacks-$PPID.tmp" ]"#
    } else {
        "true"
    };
    let real_git = std::env::split_paths(&fixture.path)
        .map(|directory| directory.join("git"))
        .find(|candidate| candidate.is_file())
        .expect("fixture PATH contains real Git");
    install_executable(
        &wrapper,
        &format!(
            "#!/bin/sh\n\
             if [ -d '{}/.git/butter-stacks.lock' ] && {temp_check} && [ \"$1\" = rev-parse ] && [ \"$2\" = --show-object-format=storage ] && [ ! -e '{}' ]; then\n\
               : > '{}'\n\
               tree=$('{}' rev-parse HEAD^{{tree}}) || exit 1\n\
               commit=$(printf 'unrelated\\n' | '{}' commit-tree \"$tree\") || exit 1\n\
               printf '%s\\n' \"$commit\" > '{}'\n\
               '{}' update-ref refs/heads/prior \"$commit\" || exit 1\n\
             fi\n\
             exec '{}' \"$@\"\n",
            checkout.display(),
            event.display(),
            event.display(),
            real_git.display(),
            real_git.display(),
            winner.display(),
            real_git.display(),
            real_git.display()
        ),
        0o755,
    );
    let mut path = wrapper_dir.as_os_str().to_owned();
    path.push(":");
    path.push(&fixture.path);

    let output =
        fixture.run_butter_with_path(&checkout, &["create", "feature", "--no-interactive"], &path);
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(
        event.exists(),
        "mutation wrapper did not observe metadata lock: {error}"
    );
    let winner_oid = fs::read_to_string(&winner).unwrap();

    assert!(!output.status.success());
    assert!(error.contains("stale tracked stacks metadata"));
    assert!(
        error.contains("HEAD attached to refs/heads/feature"),
        "stderr: {error}"
    );
    assert!(error.contains("metadata_saved=false"));
    assert_eq!(fs::read(&metadata_path).unwrap(), metadata_before);
    assert_eq!(
        fixture
            .run_git(&checkout, &["rev-parse", "refs/heads/trunk"])
            .stdout,
        trunk
    );
    assert_eq!(
        fixture
            .run_git(&checkout, &["rev-parse", "refs/heads/prior"])
            .stdout,
        winner_oid.as_bytes()
    );
    assert_eq!(
        fixture
            .run_git(&checkout, &["rev-parse", "refs/heads/feature"])
            .stdout,
        trunk
    );
    assert_eq!(
        fixture
            .run_git(
                &checkout,
                &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"]
            )
            .stdout,
        b"refs/heads/feature\n"
    );
}

#[cfg(unix)]
#[test]
fn create_failed_detach_post_checkout_hook_safely_reattaches() {
    use std::os::unix::fs::PermissionsExt;

    let fixture = Fixture::new();
    let checkout = fixture.root.join("create-failed-detach");
    fixture.create_checkout(&checkout);
    fixture.run_git(&checkout, &["config", "user.name", "Butter Tests"]);
    fixture.run_git(
        &checkout,
        &["config", "user.email", "butter-tests@example.invalid"],
    );
    fixture.run_butter(&checkout, &["init", "trunk"]);
    fs::write(checkout.join("staged.txt"), "staged\n").unwrap();
    fixture.run_git(&checkout, &["add", "staged.txt"]);
    let index_before = fs::read(checkout.join(".git/index")).unwrap();
    let hooks = fixture.root.join("detach-hooks");
    fs::create_dir(&hooks).unwrap();
    let hook = hooks.join("post-checkout");
    fs::write(
        &hook,
        "#!/bin/sh\ngit symbolic-ref --quiet HEAD >/dev/null 2>&1 || exit 1\n",
    )
    .unwrap();
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
    fixture.run_git(
        &checkout,
        &["config", "core.hooksPath", hooks.to_str().unwrap()],
    );

    let output = fixture.run_butter(&checkout, &["create", "feature", "-m", "feature"]);

    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr)
            .contains("non-forcing switch back to the source branch exited successfully")
    );
    assert_eq!(
        fixture
            .run_git(
                &checkout,
                &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"]
            )
            .stdout,
        b"refs/heads/trunk\n"
    );
    assert!(
        !fixture
            .run_git_output(
                &checkout,
                &["show-ref", "--verify", "--quiet", "refs/heads/feature"]
            )
            .status
            .success()
    );
    assert_eq!(fs::read(checkout.join(".git/index")).unwrap(), index_before);
}

#[test]
fn create_short_cluster_commits_selected_changes_like_split_flags() {
    for (args, message, files) in [
        (
            &["api", "-a", "-m", "Add API"][..],
            "Add API",
            "new\ntracked",
        ),
        (&["api", "-am", "Add API"], "Add API", "new\ntracked"),
        (&["-u", "-m", "help", "api"], "help", "tracked"),
        (&["-um", "help", "api"], "help", "tracked"),
    ] {
        let f = repair::setup();
        let repo = f.root.join("repo");
        fs::write(repo.join("tracked"), "before").unwrap();
        repair::git(&f, &["add", "tracked"]);
        commit_empty(&f, &repo, "base");
        fs::write(repo.join("tracked"), "after").unwrap();
        fs::write(repo.join("new"), "new").unwrap();

        repair::bs(&f, &[&["create"][..], args].concat());

        assert_eq!(repair::git(&f, &["branch", "--show-current"]), "api");
        assert_eq!(repair::git(&f, &["show", "HEAD:tracked"]), "after");
        assert_eq!(repair::git(&f, &["log", "-1", "--format=%B"]), message);
        assert_eq!(repair::git(&f, &["ls-tree", "--name-only", "HEAD"]), files);
    }
}

#[test]
fn create_all_commits_untracked_nonignored_files_but_not_ignored_files() {
    let fixture = Fixture::new();
    let checkout = fixture.root.join("create-all-files");
    fixture.create_checkout(&checkout);
    fixture.run_git(&checkout, &["config", "user.name", "Butter Tests"]);
    fixture.run_git(
        &checkout,
        &["config", "user.email", "butter-tests@example.invalid"],
    );
    fixture.run_butter(&checkout, &["init", "trunk"]);
    fs::write(checkout.join(".gitignore"), "ignored.txt\n").unwrap();
    fs::write(checkout.join("new.txt"), "included\n").unwrap();
    fs::write(checkout.join("ignored.txt"), "ignored\n").unwrap();

    let output = fixture.run_butter(
        &checkout,
        &["create", "all-files", "--all", "-m", "all files"],
    );

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        fixture
            .run_git(&checkout, &["show", "--format=", "--name-only", "HEAD"])
            .stdout,
        b".gitignore\nnew.txt\n"
    );
    assert_eq!(
        fs::read(checkout.join("ignored.txt")).unwrap(),
        b"ignored\n"
    );
}

#[test]
fn create_update_ignores_untracked_without_message_but_all_refuses_without_mutation() {
    let fixture = Fixture::new();
    let checkout = fixture.root.join("create-untracked-preview");
    fixture.create_checkout(&checkout);
    fixture.run_butter(&checkout, &["init", "trunk"]);
    fs::create_dir(checkout.join("nested")).unwrap();
    fs::write(checkout.join("tracked.txt"), b"tracked base\n").unwrap();
    fixture.run_git(&checkout, &["add", "tracked.txt"]);
    commit_empty(&fixture, &checkout, "tracked base");
    let parent = fixture.run_git(&checkout, &["rev-parse", "HEAD"]).stdout;
    fs::write(checkout.join("outside.txt"), b"untracked root\n").unwrap();
    fs::write(checkout.join("nested/inside.txt"), b"untracked nested\n").unwrap();

    let keep = fixture.run_butter(&checkout, &["create", "keep", "--no-interactive"]);
    assert!(
        keep.status.success(),
        "{}",
        String::from_utf8_lossy(&keep.stderr)
    );
    assert_eq!(
        fixture
            .run_git(&checkout, &["rev-parse", "refs/heads/keep"])
            .stdout,
        parent
    );
    fixture.run_git(&checkout, &["switch", "--quiet", "trunk"]);
    let update = fixture.run_butter(
        &checkout,
        &["create", "update-only", "--no-interactive", "--update"],
    );
    assert!(
        update.status.success(),
        "{}",
        String::from_utf8_lossy(&update.stderr)
    );
    assert_eq!(
        fixture
            .run_git(&checkout, &["rev-parse", "refs/heads/update-only"])
            .stdout,
        parent
    );
    assert_eq!(
        fixture
            .run_git_output(
                &checkout,
                &["diff-index", "--cached", "--quiet", "HEAD", "--"]
            )
            .status
            .code(),
        Some(0)
    );
    assert_eq!(
        fs::read(checkout.join("outside.txt")).unwrap(),
        b"untracked root\n"
    );
    fixture.run_git(&checkout, &["switch", "--quiet", "trunk"]);

    let index_before = fs::read(checkout.join(".git/index")).unwrap();
    let metadata_before = fs::read(checkout.join(".git/butter-stacks")).unwrap();
    let refs_before = fixture.run_git(&checkout, &["show-ref"]).stdout;
    let refused = fixture.run_butter(
        &checkout,
        &["create", "all-without-message", "--no-interactive", "--all"],
    );

    assert!(!refused.status.success());
    assert!(String::from_utf8_lossy(&refused.stderr).contains("require -m"));
    assert_eq!(fs::read(checkout.join(".git/index")).unwrap(), index_before);
    assert_eq!(
        fs::read(checkout.join(".git/butter-stacks")).unwrap(),
        metadata_before
    );
    assert_eq!(
        fixture.run_git(&checkout, &["show-ref"]).stdout,
        refs_before
    );
    assert_eq!(
        fixture.run_git(&checkout, &["rev-parse", "HEAD"]).stdout,
        parent
    );
    assert_eq!(
        fs::read(checkout.join("outside.txt")).unwrap(),
        b"untracked root\n"
    );
    assert_eq!(
        fs::read(checkout.join("nested/inside.txt")).unwrap(),
        b"untracked nested\n"
    );
}

#[test]
fn create_all_stages_repo_wide_when_invoked_from_nested_directory() {
    let fixture = Fixture::new();
    let checkout = fixture.root.join("create-nested-all");
    fixture.create_checkout(&checkout);
    fixture.run_git(&checkout, &["config", "user.name", "Butter Tests"]);
    fixture.run_git(
        &checkout,
        &["config", "user.email", "butter-tests@example.invalid"],
    );
    fixture.run_butter(&checkout, &["init", "trunk"]);
    fs::create_dir(checkout.join("nested")).unwrap();
    fs::write(checkout.join("root.txt"), b"repo root\n").unwrap();
    fs::write(checkout.join("nested/inner.txt"), b"nested caller\n").unwrap();

    let output = fixture.run_butter(
        &checkout.join("nested"),
        &[
            "create",
            "repo-wide",
            "--no-interactive",
            "--all",
            "-m",
            "repo wide stage",
        ],
    );

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        fixture
            .run_git(&checkout, &["show", "--format=", "--name-only", "HEAD"])
            .stdout,
        b"nested/inner.txt\nroot.txt\n"
    );
    assert_eq!(
        fixture
            .run_git(&checkout, &["show", "HEAD:root.txt"])
            .stdout,
        b"repo root\n"
    );
    assert_eq!(
        fixture
            .run_git(&checkout, &["show", "HEAD:nested/inner.txt"])
            .stdout,
        b"nested caller\n"
    );
}

#[test]
fn create_ignores_intent_to_add_as_a_commit_candidate() {
    let fixture = Fixture::new();
    let checkout = fixture.root.join("create-intent-to-add");
    fixture.create_checkout(&checkout);
    fixture.run_butter(&checkout, &["init", "trunk"]);
    let parent = fixture.run_git(&checkout, &["rev-parse", "HEAD"]).stdout;
    fs::write(checkout.join("intent.txt"), b"not committable yet\n").unwrap();
    fixture.run_git(&checkout, &["add", "--intent-to-add", "intent.txt"]);

    let output = fixture.run_butter(&checkout, &["create", "intent", "--no-interactive"]);

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        fixture.run_git(&checkout, &["rev-parse", "HEAD"]).stdout,
        parent
    );
    assert_eq!(
        fixture
            .run_git(&checkout, &["rev-parse", "refs/heads/intent"])
            .stdout,
        parent
    );
    assert_eq!(
        fixture
            .run_git_output(
                &checkout,
                &[
                    "diff-index",
                    "--cached",
                    "--ita-invisible-in-index",
                    "--quiet",
                    "HEAD",
                    "--"
                ]
            )
            .status
            .code(),
        Some(0)
    );
    assert_eq!(
        fs::read(checkout.join("intent.txt")).unwrap(),
        b"not committable yet\n"
    );
}

#[cfg(unix)]
#[test]
fn create_requires_message_and_commits_exact_gitlink_change_when_submodule_diff_is_hidden() {
    let fixture = Fixture::new();
    let submodule = fixture.root.join("gitlink-source");
    fixture.create_checkout(&submodule);
    fixture.run_git(&submodule, &["config", "user.name", "Butter Tests"]);
    fixture.run_git(
        &submodule,
        &["config", "user.email", "butter-tests@example.invalid"],
    );
    fs::write(submodule.join("payload.txt"), b"first\n").unwrap();
    fixture.run_git(&submodule, &["add", "payload.txt"]);
    commit_empty(&fixture, &submodule, "first submodule commit");
    let first =
        String::from_utf8_lossy(&fixture.run_git(&submodule, &["rev-parse", "HEAD"]).stdout)
            .trim()
            .to_owned();
    fs::write(submodule.join("payload.txt"), b"second\n").unwrap();
    fixture.run_git(&submodule, &["add", "payload.txt"]);
    commit_empty(&fixture, &submodule, "second submodule commit");
    let second =
        String::from_utf8_lossy(&fixture.run_git(&submodule, &["rev-parse", "HEAD"]).stdout)
            .trim()
            .to_owned();

    let checkout = fixture.root.join("create-gitlink");
    fixture.create_checkout(&checkout);
    fixture.run_git(&checkout, &["config", "user.name", "Butter Tests"]);
    fixture.run_git(
        &checkout,
        &["config", "user.email", "butter-tests@example.invalid"],
    );
    fixture.run_butter(&checkout, &["init", "trunk"]);
    fixture.run_git(
        &checkout,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            "--quiet",
            submodule.to_str().unwrap(),
            "module",
        ],
    );
    fixture.run_git(&checkout, &["config", "submodule.module.ignore", "all"]);
    fixture.run_git(
        &checkout,
        &["-C", "module", "checkout", "--quiet", "--detach", &first],
    );
    let base_gitlink_entry = format!("160000,{first},module");
    fixture.run_git(
        &checkout,
        &["update-index", "--add", "--cacheinfo", &base_gitlink_entry],
    );
    commit_empty(&fixture, &checkout, "submodule at first");
    fixture.run_git(
        &checkout,
        &["-C", "module", "checkout", "--quiet", "--detach", &second],
    );
    let gitlink_entry = format!("160000,{second},module");
    fixture.run_git(
        &checkout,
        &["update-index", "--add", "--cacheinfo", &gitlink_entry],
    );
    let index_before = fs::read(checkout.join(".git/index")).unwrap();
    let refs_before = fixture.run_git(&checkout, &["show-ref"]).stdout;
    let metadata_before = fs::read(checkout.join(".git/butter-stacks")).unwrap();
    assert_eq!(
        fixture
            .run_git_output(
                &checkout,
                &[
                    "diff-index",
                    "--cached",
                    "--quiet",
                    "--ignore-submodules=all",
                    "HEAD",
                    "--"
                ]
            )
            .status
            .code(),
        Some(0)
    );
    assert_eq!(
        fixture
            .run_git_output(
                &checkout,
                &[
                    "diff-index",
                    "--cached",
                    "--quiet",
                    "--ignore-submodules=none",
                    "HEAD",
                    "--"
                ]
            )
            .status
            .code(),
        Some(1),
        "fixture must have an actual staged gitlink change: index={} tree={}",
        String::from_utf8_lossy(
            &fixture
                .run_git(&checkout, &["ls-files", "--stage", "--", "module"])
                .stdout
        ),
        String::from_utf8_lossy(
            &fixture
                .run_git(&checkout, &["ls-tree", "HEAD", "module"])
                .stdout
        )
    );

    let refused = fixture.run_butter(
        &checkout,
        &["create", "without-message", "--no-interactive", "--update"],
    );
    assert!(!refused.status.success());
    assert!(String::from_utf8_lossy(&refused.stderr).contains("require -m"));
    assert_eq!(fs::read(checkout.join(".git/index")).unwrap(), index_before);
    assert_eq!(
        fixture.run_git(&checkout, &["show-ref"]).stdout,
        refs_before
    );
    assert_eq!(
        fs::read(checkout.join(".git/butter-stacks")).unwrap(),
        metadata_before
    );

    let committed = fixture.run_butter(
        &checkout,
        &[
            "create",
            "with-message",
            "--no-interactive",
            "--update",
            "-m",
            "gitlink update",
        ],
    );
    assert!(
        committed.status.success(),
        "{}",
        String::from_utf8_lossy(&committed.stderr)
    );
    assert_eq!(
        fixture
            .run_git(&checkout, &["ls-tree", "HEAD", "module"])
            .stdout,
        format!("160000 commit {second}\tmodule\n").as_bytes()
    );
    assert_eq!(
        fixture
            .run_git(&checkout, &["show", "-s", "--format=%s", "HEAD"])
            .stdout,
        b"gitlink update\n"
    );
    assert_ne!(first, second);
}

#[cfg(unix)]
#[test]
fn create_split_index_preview_keeps_live_shared_bases_readable() {
    use std::os::unix::fs::PermissionsExt;

    let mut fixture = Fixture::new();
    let checkout = fixture.root.join("create-split-index");
    fixture.create_checkout(&checkout);
    fixture.run_butter(&checkout, &["init", "trunk"]);
    fs::write(checkout.join("tracked.txt"), "base\n").unwrap();
    fixture.run_git(&checkout, &["add", "tracked.txt"]);
    commit_empty(&fixture, &checkout, "split-index base");
    let parent = fixture.run_git(&checkout, &["rev-parse", "HEAD"]).stdout;
    fixture.run_git(&checkout, &["config", "core.splitIndex", "true"]);
    fixture.run_git(&checkout, &["update-index", "--split-index"]);
    fixture.run_git(&checkout, &["config", "splitIndex.maxPercentChange", "0"]);
    fixture.run_git(
        &checkout,
        &["config", "splitIndex.sharedIndexExpire", "now"],
    );
    let get_shared_index_path = |fixture: &Fixture| {
        let output = fixture.run_git(&checkout, &["rev-parse", "--shared-index-path"]);
        let path = PathBuf::from(String::from_utf8_lossy(&output.stdout).trim());
        if path.is_absolute() {
            path
        } else {
            checkout.join(path)
        }
    };
    let initial_live_base = get_shared_index_path(&fixture);
    assert!(
        initial_live_base.is_file(),
        "no real live shared-index base"
    );
    let original_path = std::env::split_paths(&fixture.path)
        .map(|directory| directory.join("git"))
        .find(|path| path.is_file())
        .expect("find real fixture Git executable");
    let wrapper_dir = fixture.root.join("split-index-git-wrapper");
    let captured_bases = fixture.root.join("captured-shared-bases");
    fs::create_dir(&wrapper_dir).unwrap();
    fs::create_dir(&captured_bases).unwrap();
    let shared_log = fixture.root.join("alternate-shared-index-paths");
    fs::write(&shared_log, "").unwrap();
    let wrapper = wrapper_dir.join("git");
    let script = format!(
        "#!/bin/sh\n\
         case \"${{GIT_INDEX_FILE-}}\" in *'.butter-create-'*)\n\
           for arg do\n\
             if [ \"$arg\" = add ]; then\n\
               '{}' \"$@\"\n\
               status=$?\n\
               shared=$('{}' rev-parse --shared-index-path 2>/dev/null || true)\n\
               if [ -n \"$shared\" ] && [ -f \"$shared\" ]; then\n\
                 count=$(wc -l < '{}')\n\
                 count=$((count + 1))\n\
                 cp \"$shared\" '{}/base-'\"$count\"\n\
                 printf '%s\\n' \"$shared\" >> '{}'\n\
               fi\n\
               exit \"$status\"\n\
             fi\n\
           done;;\n\
         esac\n\
         exec '{}' \"$@\"\n",
        original_path.display(),
        original_path.display(),
        shared_log.display(),
        captured_bases.display(),
        shared_log.display(),
        original_path.display()
    );
    let write_wrapper = Command::new("/bin/sh")
        .args(["-c", "printf '%s' \"$1\" > \"$2\"", "sh"])
        .arg(script)
        .arg(&wrapper)
        .output()
        .unwrap();
    assert!(
        write_wrapper.status.success(),
        "could not write Git wrapper: {}",
        String::from_utf8_lossy(&write_wrapper.stderr)
    );
    fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o755)).unwrap();
    fixture.path = std::env::join_paths(
        std::iter::once(wrapper_dir).chain(std::env::split_paths(&fixture.path)),
    )
    .unwrap();

    let live_index_before_refusal = fs::read(checkout.join(".git/index")).unwrap();
    let live_base_before_refusal = fs::read(&initial_live_base).unwrap();
    let refs_before_refusal = fixture.run_git(&checkout, &["show-ref"]).stdout;
    let metadata_before_refusal = fs::read(checkout.join(".git/butter-stacks")).unwrap();
    fs::write(checkout.join("tracked.txt"), "refusal candidate\n").unwrap();

    let refused = fixture.run_butter(
        &checkout,
        &["create", "preview", "--no-interactive", "--update"],
    );
    assert!(!refused.status.success());
    assert!(String::from_utf8_lossy(&refused.stderr).contains("require -m"));
    assert_eq!(
        fs::read(checkout.join(".git/index")).unwrap(),
        live_index_before_refusal
    );
    assert!(
        fixture.run_git(&checkout, &["show", ":tracked.txt"]).stdout == b"base\n",
        "refusal changed live staged blob"
    );
    assert_eq!(
        fs::read(&initial_live_base).unwrap(),
        live_base_before_refusal
    );
    assert_eq!(get_shared_index_path(&fixture), initial_live_base);
    assert_eq!(
        fixture.run_git(&checkout, &["show-ref"]).stdout,
        refs_before_refusal
    );
    assert_eq!(
        fs::read(checkout.join(".git/butter-stacks")).unwrap(),
        metadata_before_refusal
    );
    assert_eq!(
        fixture
            .run_git_output(
                &checkout,
                &["diff-index", "--cached", "--quiet", "HEAD", "--"]
            )
            .status
            .code(),
        Some(0)
    );
    let first_alt_path = fs::read_to_string(&shared_log).unwrap();
    let first_alt_path = PathBuf::from(first_alt_path.trim());
    assert_ne!(
        first_alt_path.file_name(),
        initial_live_base.file_name(),
        "alternate staging did not reference a new shared base"
    );
    let first_captured_base = captured_bases.join("base-1");
    assert!(
        first_captured_base.is_file(),
        "alternate shared base was not captured"
    );
    assert_ne!(
        fs::read(&first_captured_base).unwrap(),
        live_base_before_refusal,
        "alternate add did not write a different shared-index base"
    );

    fixture.run_git(&checkout, &["update-index", "--no-split-index"]);
    fs::write(checkout.join("tracked.txt"), "staged source base\n").unwrap();
    fixture.run_git(&checkout, &["add", "tracked.txt"]);
    fixture.run_git(
        &checkout,
        &["config", "splitIndex.sharedIndexExpire", "never"],
    );
    fixture.run_git(&checkout, &["update-index", "--split-index"]);
    fixture.run_git(
        &checkout,
        &["config", "splitIndex.sharedIndexExpire", "now"],
    );
    let live_base_before_success = get_shared_index_path(&fixture);
    assert!(live_base_before_success.is_file());
    let live_base_bytes_before_success = fs::read(&live_base_before_success).unwrap();
    fs::write(checkout.join("tracked.txt"), "base\n").unwrap();
    assert_eq!(
        fixture
            .run_git_output(
                &checkout,
                &["diff-index", "--cached", "--quiet", "HEAD", "--"]
            )
            .status
            .code(),
        Some(1),
        "success fixture must start with a staged difference"
    );
    let refs_before_success = fixture.run_git(&checkout, &["show-ref"]).stdout;
    let metadata_before_success = fs::read(checkout.join(".git/butter-stacks")).unwrap();
    assert_eq!(
        refs_before_success,
        format!(
            "{} refs/heads/trunk\n",
            String::from_utf8_lossy(&parent).trim()
        )
        .as_bytes()
    );

    let output = fixture.run_butter(
        &checkout,
        &["create", "preview", "--no-interactive", "--update"],
    );

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let captured_paths = fs::read_to_string(&shared_log).unwrap();
    assert_eq!(captured_paths.lines().count(), 2);
    let second_alt_path = PathBuf::from(captured_paths.lines().nth(1).unwrap());
    assert_ne!(
        second_alt_path.file_name(),
        live_base_before_success.file_name()
    );
    let second_captured_base = captured_bases.join("base-2");
    assert!(second_captured_base.is_file());
    assert_ne!(
        fs::read(&second_captured_base).unwrap(),
        live_base_bytes_before_success
    );
    assert_eq!(
        fixture.run_git(&checkout, &["show-ref"]).stdout,
        format!(
            "{} refs/heads/preview\n{} refs/heads/trunk\n",
            String::from_utf8_lossy(&parent).trim(),
            String::from_utf8_lossy(&parent).trim()
        )
        .as_bytes()
    );
    assert_eq!(
        fixture
            .run_git(
                &checkout,
                &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"]
            )
            .stdout,
        b"refs/heads/preview\n"
    );
    assert_eq!(
        fixture.run_git(&checkout, &["rev-parse", "HEAD"]).stdout,
        parent
    );
    assert_eq!(
        fixture
            .run_git(&checkout, &["rev-parse", "refs/heads/trunk"])
            .stdout,
        parent
    );
    assert_eq!(
        fixture
            .run_git_output(
                &checkout,
                &["diff-index", "--cached", "--quiet", "HEAD", "--"]
            )
            .status
            .code(),
        Some(0)
    );
    let resulting_base = get_shared_index_path(&fixture);
    assert!(
        resulting_base.is_file(),
        "installed live index references no readable shared base"
    );
    assert_eq!(
        fixture.run_git(&checkout, &["show", ":tracked.txt"]).stdout,
        b"base\n"
    );
    assert_eq!(
        fs::read(checkout.join(".git/butter-stacks")).unwrap(),
        format!(
            "butter-stacks-v0\nrefs/heads/trunk\n\
             refs/heads/preview\trefs/heads/trunk\t{}\n",
            String::from_utf8_lossy(&parent).trim()
        )
        .as_bytes()
    );
    assert_ne!(
        fs::read(checkout.join(".git/butter-stacks")).unwrap(),
        metadata_before_success
    );
    assert!(
        fixture
            .run_git(&checkout, &["ls-files", "--stage"])
            .stdout
            .windows(b"tracked.txt".len())
            .any(|part| part == b"tracked.txt")
    );
}

#[cfg(unix)]
#[test]
fn create_update_preview_preserves_index_timestamp_for_racy_cache_detection() {
    use std::{
        fs::OpenOptions,
        time::{Duration, UNIX_EPOCH},
    };

    let fixture = Fixture::new();
    let checkout = fixture.root.join("create-racy-index");
    fixture.create_checkout(&checkout);
    fixture.run_butter(&checkout, &["init", "trunk"]);
    fixture.run_git(&checkout, &["config", "core.trustctime", "false"]);
    fs::write(checkout.join("tracked.txt"), "baseline\n").unwrap();
    fixture.run_git(&checkout, &["add", "tracked.txt"]);
    commit_empty(&fixture, &checkout, "base");
    let parent = fixture.run_git(&checkout, &["rev-parse", "HEAD"]).stdout;
    let common_time = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    fs::write(checkout.join("tracked.txt"), "staged!!\n").unwrap();
    fs::File::options()
        .write(true)
        .open(checkout.join("tracked.txt"))
        .unwrap()
        .set_modified(common_time)
        .unwrap();
    fixture.run_git(&checkout, &["add", "tracked.txt"]);
    OpenOptions::new()
        .read(true)
        .write(true)
        .open(checkout.join(".git/index"))
        .unwrap()
        .set_modified(common_time)
        .unwrap();
    fs::write(checkout.join("tracked.txt"), "baseline\n").unwrap();
    fs::File::options()
        .write(true)
        .open(checkout.join("tracked.txt"))
        .unwrap()
        .set_modified(common_time)
        .unwrap();

    let fresh_index = fixture.root.join("fresh-index");
    fs::copy(checkout.join(".git/index"), &fresh_index).unwrap();
    let git = |args: &[&str]| {
        Command::new("git")
            .args(args)
            .current_dir(&checkout)
            .env_clear()
            .env("PATH", &fixture.path)
            .env("HOME", &fixture.home)
            .env("TMPDIR", &fixture.root)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_INDEX_FILE", &fresh_index)
            .output()
            .unwrap()
    };
    let add = git(&["-c", "splitIndex.sharedIndexExpire=never", "add", "-u"]);
    assert!(
        add.status.success(),
        "{}",
        String::from_utf8_lossy(&add.stderr)
    );
    let fresh_diff = git(&[
        "diff-index",
        "--cached",
        "--quiet",
        "--no-ext-diff",
        "--no-textconv",
        "--ignore-submodules=none",
        "--ita-invisible-in-index",
        String::from_utf8_lossy(&parent).trim(),
        "--",
    ]);
    assert_eq!(
        fresh_diff.status.code(),
        Some(1),
        "fresh timestamp should expose the racy cache miss"
    );

    let output = fixture.run_butter(
        &checkout,
        &["create", "preview", "--no-interactive", "--update"],
    );

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        fixture
            .run_git_output(
                &checkout,
                &["diff-index", "--cached", "--quiet", "HEAD", "--"]
            )
            .status
            .code(),
        Some(0)
    );
    assert_eq!(
        fs::read(checkout.join("tracked.txt")).unwrap(),
        b"baseline\n"
    );
}

#[cfg(unix)]
#[test]
fn create_refuses_symlinked_or_dangling_live_index_without_touching_target() {
    use std::os::unix::fs::symlink;

    for dangling in [false, true] {
        let fixture = Fixture::new();
        let checkout = fixture.root.join(if dangling {
            "create-dangling-index"
        } else {
            "create-symlink-index"
        });
        fixture.create_checkout(&checkout);
        fixture.run_butter(&checkout, &["init", "trunk"]);
        let index = checkout.join(".git/index");
        let target = checkout.join(".git/index-target");
        let original = fs::read(&index).unwrap();
        fs::rename(&index, &target).unwrap();
        if dangling {
            symlink(checkout.join(".git/missing-index"), &index).unwrap();
        } else {
            symlink(&target, &index).unwrap();
        }
        let refs_before = fixture.run_git(&checkout, &["show-ref"]).stdout;
        let metadata_before = fs::read(checkout.join(".git/butter-stacks")).unwrap();

        let output = fixture.run_butter(
            &checkout,
            &["create", "feature", "--no-interactive", "--update"],
        );

        assert!(
            !output.status.success(),
            "dangling={dangling}: stdout={} stderr={}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(
            fs::symlink_metadata(&index)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(fs::read(&target).unwrap(), original);
        assert_eq!(
            fixture.run_git(&checkout, &["show-ref"]).stdout,
            refs_before
        );
        assert_eq!(
            fs::read(checkout.join(".git/butter-stacks")).unwrap(),
            metadata_before
        );
    }
}

#[test]
fn create_refuses_direct_symbolic_dangling_and_namespace_ref_collisions() {
    let fixture = Fixture::new();
    let checkout = fixture.root.join("create-ref-collisions");
    fixture.create_checkout(&checkout);
    fixture.run_butter(&checkout, &["init", "trunk"]);
    fixture.run_git(&checkout, &["branch", "packed-target"]);
    fixture.run_git(&checkout, &["pack-refs", "--all", "--prune"]);
    fixture.run_git(
        &checkout,
        &[
            "symbolic-ref",
            "refs/heads/alias",
            "refs/heads/packed-target",
        ],
    );
    fixture.run_git(
        &checkout,
        &["symbolic-ref", "refs/heads/dangling", "refs/heads/missing"],
    );
    fixture.run_git(&checkout, &["branch", "namespace/child"]);
    let metadata = fs::read(checkout.join(".git/butter-stacks")).unwrap();
    let refs = fixture.run_git(&checkout, &["show-ref"]).stdout;
    let index = fs::read(checkout.join(".git/index")).unwrap();
    let head = fixture
        .run_git(
            &checkout,
            &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"],
        )
        .stdout;

    for name in ["packed-target", "alias", "dangling", "namespace"] {
        let output = fixture.run_butter(&checkout, &["create", name, "--no-interactive"]);
        assert!(!output.status.success(), "{name}");
        assert_eq!(
            fixture.run_git(&checkout, &["show-ref"]).stdout,
            refs,
            "{name}"
        );
        assert_eq!(
            fs::read(checkout.join(".git/index")).unwrap(),
            index,
            "{name}"
        );
        assert_eq!(
            fs::read(checkout.join(".git/butter-stacks")).unwrap(),
            metadata,
            "{name}"
        );
        assert_eq!(
            fixture
                .run_git(
                    &checkout,
                    &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"]
                )
                .stdout,
            head,
            "{name}"
        );
    }
}

#[test]
fn create_rejects_malformed_duplicate_and_conflicting_arguments_without_mutation() {
    let fixture = Fixture::new();
    let checkout = fixture.root.join("create-invalid-arguments");
    fixture.create_checkout(&checkout);
    fixture.run_butter(&checkout, &["init", "trunk"]);
    fs::write(checkout.join("tracked.txt"), b"staged bytes\n").unwrap();
    fixture.run_git(&checkout, &["add", "tracked.txt"]);
    fs::write(checkout.join("tracked.txt"), b"worktree bytes\n").unwrap();
    fs::write(checkout.join("untracked.txt"), b"untouched untracked\n").unwrap();
    let head_before = fixture.run_git(&checkout, &["rev-parse", "HEAD"]).stdout;
    let refs_before = fixture.run_git(&checkout, &["show-ref"]).stdout;
    let index_before = fs::read(checkout.join(".git/index")).unwrap();
    let metadata_before = fs::read(checkout.join(".git/butter-stacks")).unwrap();
    let tracked_before = fs::read(checkout.join("tracked.txt")).unwrap();
    let untracked_before = fs::read(checkout.join("untracked.txt")).unwrap();
    let cases: [(&[&str], &str); 5] = [
        (
            &["create", "bad..name", "--no-interactive"],
            "not a valid local branch name",
        ),
        (
            &[
                "create",
                "duplicate",
                "--no-interactive",
                "--no-interactive",
            ],
            "duplicate --no-interactive",
        ),
        (
            &[
                "create",
                "conflicting",
                "--all",
                "--update",
                "--no-interactive",
            ],
            "mutually exclusive",
        ),
        (
            &["create", "first", "second", "--no-interactive"],
            "only one branch",
        ),
        (
            &["create", "duplicate-message", "-m", "first", "-m", "second"],
            "only one -m",
        ),
    ];

    for (args, diagnostic) in cases {
        let output = fixture.run_butter(&checkout, args);
        let error = String::from_utf8_lossy(&output.stderr);

        assert!(!output.status.success(), "{args:?}: {output:?}");
        assert!(error.contains(diagnostic), "{args:?}: {error}");
        assert_eq!(
            fixture.run_git(&checkout, &["show-ref"]).stdout,
            refs_before
        );
        assert_eq!(
            fixture.run_git(&checkout, &["rev-parse", "HEAD"]).stdout,
            head_before
        );
        assert_eq!(fs::read(checkout.join(".git/index")).unwrap(), index_before);
        assert_eq!(
            fs::read(checkout.join(".git/butter-stacks")).unwrap(),
            metadata_before
        );
        assert_eq!(
            fs::read(checkout.join("tracked.txt")).unwrap(),
            tracked_before
        );
        assert_eq!(
            fs::read(checkout.join("untracked.txt")).unwrap(),
            untracked_before
        );
    }
}

#[test]
fn create_refuses_detached_untracked_and_active_operation_sources() {
    let fixture = Fixture::new();
    let checkout = fixture.root.join("create-invalid-sources");
    fixture.create_checkout(&checkout);
    fixture.run_git(&checkout, &["config", "user.name", "Butter Tests"]);
    fixture.run_git(
        &checkout,
        &["config", "user.email", "butter-tests@example.invalid"],
    );
    fixture.run_butter(&checkout, &["init", "trunk"]);
    let root = fixture.run_butter(&checkout, &["create", "root", "--no-interactive"]);
    assert!(
        root.status.success(),
        "{}",
        String::from_utf8_lossy(&root.stderr)
    );
    let child = fixture.run_butter(&checkout, &["create", "child", "--no-interactive"]);
    assert!(
        child.status.success(),
        "{}",
        String::from_utf8_lossy(&child.stderr)
    );

    fixture.run_git(&checkout, &["switch", "--quiet", "-c", "untracked"]);
    let untracked = fixture.run_butter(&checkout, &["create", "blocked", "--no-interactive"]);
    assert!(!untracked.status.success());
    assert!(String::from_utf8_lossy(&untracked.stderr).contains("not tracked"));

    fixture.run_git(&checkout, &["switch", "--quiet", "--detach", "trunk"]);
    let detached = fixture.run_butter(&checkout, &["create", "blocked", "--no-interactive"]);
    assert!(!detached.status.success());
    assert!(String::from_utf8_lossy(&detached.stderr).contains("detached HEAD"));
    fixture.run_git(&checkout, &["switch", "--quiet", "trunk"]);

    let metadata_before = fs::read(checkout.join(".git/butter-stacks")).unwrap();
    fs::write(checkout.join("conflict.txt"), b"base\n").unwrap();
    fixture.run_git(&checkout, &["add", "conflict.txt"]);
    commit_empty(&fixture, &checkout, "base conflict file");
    fixture.run_git(&checkout, &["switch", "--quiet", "-c", "side"]);
    fs::write(checkout.join("conflict.txt"), b"side\n").unwrap();
    fixture.run_git(&checkout, &["add", "conflict.txt"]);
    commit_empty(&fixture, &checkout, "side conflict");
    fixture.run_git(&checkout, &["switch", "--quiet", "trunk"]);
    fs::write(checkout.join("conflict.txt"), b"trunk\n").unwrap();
    fixture.run_git(&checkout, &["add", "conflict.txt"]);
    commit_empty(&fixture, &checkout, "trunk conflict");
    let merge = fixture.run_git_output(&checkout, &["merge", "--no-commit", "side"]);
    assert!(
        !merge.status.success(),
        "merge unexpectedly succeeded: {}",
        String::from_utf8_lossy(&merge.stderr)
    );
    assert!(
        checkout.join(".git/MERGE_HEAD").exists(),
        "no merge marker; merge stderr={}",
        String::from_utf8_lossy(&merge.stderr)
    );
    let operation_index = fs::read(checkout.join(".git/index")).unwrap();
    let operation_refs = fixture.run_git(&checkout, &["show-ref"]).stdout;

    let during_operation =
        fixture.run_butter(&checkout, &["create", "blocked", "--no-interactive"]);

    assert!(!during_operation.status.success());
    assert!(String::from_utf8_lossy(&during_operation.stderr).contains("operation is in progress"));
    assert_eq!(
        fs::read(checkout.join(".git/index")).unwrap(),
        operation_index
    );
    assert_eq!(
        fixture.run_git(&checkout, &["show-ref"]).stdout,
        operation_refs
    );
    assert_eq!(
        fs::read(checkout.join(".git/butter-stacks")).unwrap(),
        metadata_before
    );
    assert!(
        !fixture
            .run_git_output(
                &checkout,
                &["show-ref", "--verify", "--quiet", "refs/heads/blocked"]
            )
            .status
            .success()
    );
}

#[test]
fn create_refuses_existing_metadata_lock_before_branch_or_index_changes() {
    let fixture = Fixture::new();
    let checkout = fixture.root.join("create-metadata-lock");
    fixture.create_checkout(&checkout);
    fixture.run_butter(&checkout, &["init", "trunk"]);
    let index = fs::read(checkout.join(".git/index")).unwrap();
    let metadata = fs::read(checkout.join(".git/butter-stacks")).unwrap();
    let lock = checkout.join(".git/butter-stacks.lock");
    fs::create_dir(&lock).unwrap();
    fs::write(lock.join("owner"), b"untouched").unwrap();

    let output = fixture.run_butter(&checkout, &["create", "feature", "--no-interactive"]);

    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("metadata update is in progress"));
    assert_eq!(fs::read(lock.join("owner")).unwrap(), b"untouched");
    assert_eq!(fs::read(checkout.join(".git/index")).unwrap(), index);
    assert_eq!(
        fs::read(checkout.join(".git/butter-stacks")).unwrap(),
        metadata
    );
    assert!(
        !fixture
            .run_git_output(
                &checkout,
                &["show-ref", "--verify", "--quiet", "refs/heads/feature"]
            )
            .status
            .success()
    );
}

#[cfg(unix)]
#[test]
fn create_no_message_preview_runs_one_staging_add_process() {
    use std::os::unix::fs::PermissionsExt;

    let mut fixture = Fixture::new();
    let checkout = fixture.root.join("create-one-add");
    fixture.create_checkout(&checkout);
    fixture.run_butter(&checkout, &["init", "trunk"]);
    fs::write(checkout.join("tracked.txt"), "base\n").unwrap();
    fixture.run_git(&checkout, &["add", "tracked.txt"]);
    commit_empty(&fixture, &checkout, "base");
    fs::write(checkout.join("tracked.txt"), "staged\n").unwrap();
    fixture.run_git(&checkout, &["add", "tracked.txt"]);
    fs::write(checkout.join("tracked.txt"), "base\n").unwrap();
    let original_path = std::env::split_paths(&fixture.path)
        .map(|directory| directory.join("git"))
        .find(|path| path.is_file())
        .expect("find fixture Git executable");
    let wrapper_dir = fixture.root.join("git-wrapper");
    fs::create_dir(&wrapper_dir).unwrap();
    let add_log = fixture.root.join("add-count");
    let wrapper = wrapper_dir.join("git");
    fs::write(
        &wrapper,
        format!(
            "#!/bin/sh\n\
             case \"$GIT_INDEX_FILE\" in *'.butter-create-'*) for arg do if [ \"$arg\" = add ]; then echo add >> '{}'; break; fi; done;; esac\n\
             exec '{}' \"$@\"\n",
            add_log.display(), original_path.display()
        ),
    ).unwrap();
    fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o755)).unwrap();
    fixture.path = std::env::join_paths(
        std::iter::once(wrapper_dir).chain(std::env::split_paths(&fixture.path)),
    )
    .unwrap();

    let output = fixture.run_butter(
        &checkout,
        &["create", "preview", "--no-interactive", "--update"],
    );

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(fs::read_to_string(add_log).unwrap().lines().count(), 1);
}

#[cfg(unix)]
#[test]
fn create_preserves_independent_live_index_winner_during_alternate_preview() {
    use std::os::unix::fs::PermissionsExt;

    let mut fixture = Fixture::new();
    let checkout = fixture.root.join("create-live-index-winner");
    fixture.create_checkout(&checkout);
    fixture.run_butter(&checkout, &["init", "trunk"]);
    fixture.run_git(&checkout, &["config", "user.name", "Butter Tests"]);
    fixture.run_git(
        &checkout,
        &["config", "user.email", "butter-tests@example.invalid"],
    );
    fs::write(checkout.join("tracked.txt"), b"base\n").unwrap();
    fixture.run_git(&checkout, &["add", "tracked.txt"]);
    commit_empty(&fixture, &checkout, "live-index winner base");
    let parent = fixture.run_git(&checkout, &["rev-parse", "HEAD"]).stdout;
    fs::write(checkout.join("tracked.txt"), b"staged source bytes\n").unwrap();
    fixture.run_git(&checkout, &["add", "tracked.txt"]);
    fs::write(checkout.join("tracked.txt"), b"base\n").unwrap();
    let original_index = fs::read(checkout.join(".git/index")).unwrap();
    let metadata_before = fs::read(checkout.join(".git/butter-stacks")).unwrap();
    let refs_before = fixture.run_git(&checkout, &["show-ref"]).stdout;
    let winner_index = fixture.root.join("winner-index-bytes");
    let candidate_blob = fixture.root.join("alternate-candidate-blob");
    let winner_blob = fixture.root.join("live-winner-blob");
    let winner_event = fixture.root.join("live-winner-event");
    let real_git = std::env::split_paths(&fixture.path)
        .map(|directory| directory.join("git"))
        .find(|path| path.is_file())
        .expect("find real fixture Git executable");
    let wrapper_dir = fixture.root.join("live-winner-wrapper");
    fs::create_dir(&wrapper_dir).unwrap();
    let wrapper = wrapper_dir.join("git");
    fs::write(
        &wrapper,
        format!(
            "#!/bin/sh\n\
             case \"${{GIT_INDEX_FILE-}}\" in *'.butter-create-'*)\n\
               for arg do\n\
                 if [ \"$arg\" = add ]; then\n\
                   '{}' \"$@\"\n\
                   status=$?\n\
                   '{}' rev-parse :tracked.txt > '{}'\n\
                   printf 'independent index winner\\n' > '{}/tracked.txt'\n\
                   env -u GIT_INDEX_FILE '{}' add -- tracked.txt\n\
                   winner_status=$?\n\
                   '{}' show :tracked.txt > '{}'\n\
                   cp '{}/.git/index' '{}'\n\
                   printf '%s\\n' \"$winner_status\" > '{}'\n\
                   printf 'candidate=%s winner=' \"$(cat '{}')\" >> '{}'\n\
                   '{}' rev-parse :tracked.txt >> '{}'\n\
                   printf 'base\\n' > '{}/tracked.txt'\n\
                   exit \"$status\"\n\
                 fi\n\
               done;;\n\
             esac\n\
             exec '{}' \"$@\"\n",
            real_git.display(),
            real_git.display(),
            candidate_blob.display(),
            checkout.display(),
            real_git.display(),
            real_git.display(),
            winner_blob.display(),
            checkout.display(),
            winner_index.display(),
            winner_event.display(),
            candidate_blob.display(),
            winner_event.display(),
            real_git.display(),
            winner_event.display(),
            checkout.display(),
            real_git.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o755)).unwrap();
    fixture.path = std::env::join_paths(
        std::iter::once(wrapper_dir).chain(std::env::split_paths(&fixture.path)),
    )
    .unwrap();

    let output = fixture.run_butter(
        &checkout,
        &["create", "preview", "--no-interactive", "--update"],
    );

    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("index changed during staging preview"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let winner_event_contents = fs::read_to_string(&winner_event).unwrap();
    assert!(winner_event_contents.starts_with("0\ncandidate="));
    let alternate_oid = String::from_utf8_lossy(&fs::read(&candidate_blob).unwrap())
        .trim()
        .to_owned();
    let winning_oid = String::from_utf8_lossy(&fs::read(&winner_blob).unwrap())
        .trim()
        .to_owned();
    assert_ne!(alternate_oid, winning_oid);
    assert_eq!(
        fs::read(checkout.join(".git/index")).unwrap(),
        fs::read(winner_index).unwrap()
    );
    assert_ne!(
        fs::read(checkout.join(".git/index")).unwrap(),
        original_index
    );
    assert_eq!(
        fixture.run_git(&checkout, &["show", ":tracked.txt"]).stdout,
        b"independent index winner\n"
    );
    assert_eq!(fs::read(checkout.join("tracked.txt")).unwrap(), b"base\n");
    assert_eq!(
        fixture.run_git(&checkout, &["rev-parse", "HEAD"]).stdout,
        parent
    );
    assert_eq!(
        fixture.run_git(&checkout, &["show-ref"]).stdout,
        refs_before
    );
    assert_eq!(
        fs::read(checkout.join(".git/butter-stacks")).unwrap(),
        metadata_before
    );
    assert_eq!(
        fixture
            .run_git_output(
                &checkout,
                &["diff-index", "--cached", "--quiet", "HEAD", "--"]
            )
            .status
            .code(),
        Some(1)
    );
    assert!(!checkout.join(".git/index.lock").exists());
    assert!(!checkout.join(".git/butter-stacks.lock").exists());
    assert!(
        !fixture
            .run_git_output(
                &checkout,
                &["show-ref", "--verify", "--quiet", "refs/heads/preview"]
            )
            .status
            .success()
    );
}

#[cfg(unix)]
#[test]
fn create_no_message_preview_installs_one_real_clean_filter_result() {
    use std::{
        os::unix::fs::PermissionsExt,
        time::{Duration, UNIX_EPOCH},
    };

    let mut fixture = Fixture::new();
    let checkout = fixture.root.join("create-filter-preview");
    fixture.create_checkout(&checkout);
    fixture.run_butter(&checkout, &["init", "trunk"]);
    fs::write(
        checkout.join(".gitattributes"),
        "tracked.txt filter=counted\n",
    )
    .unwrap();
    fs::write(checkout.join("tracked.txt"), b"base\n").unwrap();
    fixture.run_git(&checkout, &["add", ".gitattributes", "tracked.txt"]);
    commit_empty(&fixture, &checkout, "clean filter base");
    let parent = fixture.run_git(&checkout, &["rev-parse", "HEAD"]).stdout;

    let clean_filter = fixture.root.join("clean-filter.sh");
    let filter_calls = fixture.root.join("clean-filter-calls");
    let stage_filter_calls = fixture.root.join("stage-clean-filter-calls");
    let add_count = fixture.root.join("stage-add-count");
    let add_processes = fixture.root.join("stage-add-processes");
    let candidate_oid = fixture.root.join("candidate-index-oid");
    fs::write(&filter_calls, "").unwrap();
    fs::write(&stage_filter_calls, "").unwrap();
    fs::write(&add_count, "0\n").unwrap();
    fs::write(&add_processes, "").unwrap();
    fs::write(
        &clean_filter,
        "#!/bin/sh\n\
         number=$1\n\
         log=$2\n\
         printf '%s\\n' \"$number\" >> \"$log\"\n\
         if [ \"$number\" = 1 ]; then cat; else cat >/dev/null; printf 'clean-pass-%s\\n' \"$number\"; fi\n",
    )
    .unwrap();
    fs::set_permissions(&clean_filter, fs::Permissions::from_mode(0o755)).unwrap();

    let controls = [
        fixture.root.join("filter-control-one"),
        fixture.root.join("filter-control-two"),
    ];
    for (index, control) in controls.iter().enumerate() {
        fixture.run_git(
            &checkout,
            &[
                "clone",
                "--quiet",
                "--no-hardlinks",
                checkout.to_str().unwrap(),
                control.to_str().unwrap(),
            ],
        );
        fixture.run_git(control, &["config", "core.trustctime", "false"]);
        fixture.run_git(
            control,
            &[
                "config",
                "filter.counted.clean",
                &format!(
                    "{} {} {}",
                    clean_filter.display(),
                    index + 1,
                    filter_calls.display()
                ),
            ],
        );
        fixture.run_git(control, &["config", "filter.counted.smudge", "cat"]);
        fixture.run_git(control, &["config", "filter.counted.required", "true"]);
        fs::File::options()
            .write(true)
            .open(control.join("tracked.txt"))
            .unwrap()
            .set_modified(UNIX_EPOCH + Duration::from_secs(1_700_000_000))
            .unwrap();
    }
    assert_eq!(
        fs::read(controls[0].join("tracked.txt")).unwrap(),
        fs::read(controls[1].join("tracked.txt")).unwrap()
    );

    let real_git = std::env::split_paths(&fixture.path)
        .map(|directory| directory.join("git"))
        .find(|path| path.is_file())
        .expect("find real fixture Git executable");
    let wrapper_dir = fixture.root.join("filter-git-wrapper");
    fs::create_dir(&wrapper_dir).unwrap();
    let wrapper = wrapper_dir.join("git");
    fs::write(
        &wrapper,
        format!(
            "#!/bin/sh\n\
             for arg do\n\
               if [ \"$arg\" = add ]; then\n\
                 number=$(cat '{}')\n\
                 number=$((number + 1))\n\
                 printf '%s\\n' \"$number\" > '{}'\n\
                 printf '%s %s\\n' \"$number\" \"${{GIT_INDEX_FILE-<live-index>}}\" >> '{}'\n\
             '{}' -c \"filter.counted.clean={} $number {}\" \"$@\"\n\
                 status=$?\n\
                 case \"${{GIT_INDEX_FILE-}}\" in *'.butter-create-'*) '{}' rev-parse :tracked.txt > '{}';; esac\n\
                 exit \"$status\"\n\
               fi\n\
             done\n\
             exec '{}' \"$@\"\n",
            add_count.display(),
            add_count.display(),
            add_processes.display(),
            real_git.display(),
            clean_filter.display(),
            stage_filter_calls.display(),
            real_git.display(),
            candidate_oid.display(),
            real_git.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o755)).unwrap();
    fixture.path = std::env::join_paths(
        std::iter::once(wrapper_dir).chain(std::env::split_paths(&fixture.path)),
    )
    .unwrap();

    for control in &controls {
        fixture.run_git(control, &["config", "core.trustctime", "false"]);
        fixture.run_git(control, &["add", "--renormalize", "-u"]);
    }
    let first_control_blob = fixture
        .run_git(&controls[0], &["show", ":tracked.txt"])
        .stdout;
    let second_control_blob = fixture
        .run_git(&controls[1], &["show", ":tracked.txt"])
        .stdout;
    assert_eq!(first_control_blob, b"base\n");
    assert_eq!(second_control_blob, b"clean-pass-2\n");
    assert_ne!(first_control_blob, second_control_blob);
    assert_eq!(
        fs::read_to_string(&add_processes).unwrap().lines().count(),
        2,
        "the two real-Git controls must run two distinct add processes"
    );

    fixture.run_git(
        &checkout,
        &[
            "config",
            "filter.counted.clean",
            &format!("{} 0 {}", clean_filter.display(), filter_calls.display()),
        ],
    );
    fixture.run_git(&checkout, &["config", "filter.counted.smudge", "cat"]);
    fixture.run_git(&checkout, &["config", "filter.counted.required", "true"]);
    fs::write(checkout.join("tracked.txt"), b"staged source bytes\n").unwrap();
    fixture.run_git(&checkout, &["add", "tracked.txt"]);
    assert_eq!(
        fixture.run_git(&checkout, &["show", ":tracked.txt"]).stdout,
        b"clean-pass-3\n"
    );
    fs::write(checkout.join("tracked.txt"), b"base\n").unwrap();
    fs::write(&add_count, "0\n").unwrap();
    fs::write(&add_processes, "").unwrap();
    fs::write(&filter_calls, "").unwrap();
    fs::write(&stage_filter_calls, "").unwrap();
    fs::write(&candidate_oid, "").unwrap();

    let hooks = fixture.root.join("filter-reference-hooks");
    fs::create_dir(&hooks).unwrap();
    let prepared_event = fixture.root.join("filter-prepared-result");
    let reference_hook = hooks.join("reference-transaction");
    fs::write(
        &reference_hook,
        format!(
            "#!/bin/sh\n\
             if [ \"$1\" = prepared ]; then\n\
               while read old new ref; do\n\
                 if [ \"$ref\" = refs/heads/preview ]; then\n\
                   expected=$(cat '{}')\n\
                   actual=$(git rev-parse :tracked.txt)\n\
                   git diff-index --cached --quiet HEAD --\n\
                   status=$?\n\
                   printf '%s %s %s\\n' \"$expected\" \"$actual\" \"$status\" > '{}'\n\
                 fi\n\
               done\n\
             fi\n",
            candidate_oid.display(),
            prepared_event.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&reference_hook, fs::Permissions::from_mode(0o755)).unwrap();
    fixture.run_git(
        &checkout,
        &["config", "core.hooksPath", hooks.to_str().unwrap()],
    );

    let output = fixture.run_butter(
        &checkout,
        &["create", "preview", "--no-interactive", "--update"],
    );

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let add_process = fs::read_to_string(&add_processes).unwrap();
    let add_fields = add_process.split_whitespace().collect::<Vec<_>>();
    assert_eq!(
        add_fields.len(),
        2,
        "expected one alternate-index add: {add_process}"
    );
    assert_eq!(add_fields[0], "1");
    assert!(add_fields[1].contains(".butter-create-"), "{add_process}");
    let candidate_oid = String::from_utf8_lossy(&fs::read(&candidate_oid).unwrap())
        .trim()
        .to_owned();
    let prepared = fs::read_to_string(&prepared_event).unwrap();
    let prepared_fields = prepared.split_whitespace().collect::<Vec<_>>();
    assert_eq!(prepared_fields.len(), 3);
    assert_eq!(prepared_fields[0], candidate_oid);
    assert_eq!(prepared_fields[1], candidate_oid);
    assert_eq!(prepared_fields[2], "0");
    let filter_passes = fs::read_to_string(&stage_filter_calls).unwrap();
    assert!(
        !filter_passes.trim().is_empty(),
        "real configured clean filter was not invoked for the candidate"
    );
    assert!(
        filter_passes.lines().all(|number| number == "1"),
        "one git add process may invoke the filter multiple times, but every staging invocation must receive that pass number: {filter_passes}"
    );
    assert_eq!(
        fixture
            .run_git_output(
                &checkout,
                &["diff-index", "--cached", "--quiet", "HEAD", "--"]
            )
            .status
            .code(),
        Some(0)
    );
    assert_eq!(
        fixture
            .run_git(
                &checkout,
                &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"]
            )
            .stdout,
        b"refs/heads/preview\n"
    );
    assert_eq!(
        fixture.run_git(&checkout, &["rev-parse", "HEAD"]).stdout,
        parent
    );
    assert_eq!(
        fixture.run_git(&checkout, &["show", ":tracked.txt"]).stdout,
        b"base\n"
    );
    assert_eq!(fs::read(checkout.join("tracked.txt")).unwrap(), b"base\n");
}
