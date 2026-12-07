#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::{
    ffi::OsStr,
    fs, io,
    path::{Path, PathBuf},
    process::{Command, Output},
    sync::atomic::{AtomicUsize, Ordering},
};

static NEXT_FIXTURE: AtomicUsize = AtomicUsize::new(0);

struct Fixture {
    root: PathBuf,
    home: PathBuf,
    path: std::ffi::OsString,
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

    fn run_butter_without_git(&self, cwd: &Path, args: &[&str]) -> Output {
        let path = self.root.join("empty-bin");
        fs::create_dir_all(&path).expect("create empty PATH directory");
        self.run_butter_with_path(cwd, args, path.as_os_str())
    }

    fn run_butter_with_path(&self, cwd: &Path, args: &[&str], path: &OsStr) -> Output {
        assert!(cwd.starts_with(&self.root));
        Command::new(env!("CARGO_BIN_EXE_butter"))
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
            .expect("run butter with isolated environment")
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
    assert!(String::from_utf8_lossy(&renamed.stderr).contains("refs/heads/alpha"));
    assert_eq!(fs::read(&metadata).unwrap(), cycle.as_bytes());
}

#[test]
fn ls_rejects_an_unreachable_saved_cutoff_without_writing() {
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
    assert!(rejected.stdout.is_empty());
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

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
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
    let help = fixture.run_butter_without_git(&fixture.root, &["--help"]);
    assert!(help.status.success());
    let help_text = String::from_utf8_lossy(&help.stdout);
    assert!(help_text.contains("ls"));
    assert!(help_text.contains("init [<local-trunk>]"));
    assert!(help_text.contains("track [<branch>]"));
    assert!(help_text.contains("--version"));

    let version = fixture.run_butter_without_git(&fixture.root, &["--version"]);
    assert!(version.status.success());
    assert!(String::from_utf8_lossy(&version.stdout).contains(env!("CARGO_PKG_VERSION")));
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
    let trunk_reflog_before_ambiguity = fs::read(checkout.join(".git/logs/HEAD")).unwrap();
    for command in ["up", "top", "bottom"] {
        let ambiguous = fixture.run_butter(&checkout, &[command]);
        assert!(!ambiguous.status.success(), "{command}");
        let diagnostic = String::from_utf8_lossy(&ambiguous.stderr);
        assert!(diagnostic.contains("refs/heads/a/root"), "{diagnostic}");
        assert!(diagnostic.contains("refs/heads/z/root"), "{diagnostic}");
        assert!(
            diagnostic.find("refs/heads/a/root").unwrap()
                < diagnostic.find("refs/heads/z/root").unwrap()
        );
        assert_eq!(
            fs::read(checkout.join(".git/logs/HEAD")).unwrap(),
            trunk_reflog_before_ambiguity
        );
        assert!(diagnostic.contains("butter ls") && diagnostic.contains("git switch"));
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
    let help = fixture.run_butter_without_git(&fixture.root, &["--help"]);
    assert!(help.status.success());
    let text = String::from_utf8_lossy(&help.stdout);
    for command in ["up", "down", "top", "bottom"] {
        assert!(text.contains(command));
    }
    let extra = fixture.run_butter_without_git(&fixture.root, &["up", "extra"]);
    assert!(!extra.status.success());
    assert!(String::from_utf8_lossy(&extra.stderr).contains("unknown command"));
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
    assert!(String::from_utf8_lossy(&missing.stderr).contains("butter init"));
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

    let output = fixture.run_butter(&checkout, &["up"]);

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
        fs::write(checkout.join("collision.txt"), "keep local file\n").unwrap();
        let index = fs::read(checkout.join(".git/index")).unwrap();
        let refused = fixture.run_butter(&checkout, &["up"]);
        assert!(!refused.status.success());
        assert_eq!(
            fs::read(checkout.join("collision.txt")).unwrap(),
            b"keep local file\n"
        );
        assert_eq!(fs::read(checkout.join(".git/index")).unwrap(), index);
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
    fs::write(
        &shim,
        format!(
            "#!/bin/sh\n\
             if [ \"$1\" = rev-parse ] && [ \"$2\" = --path-format=absolute ] && [ \"$3\" = --show-toplevel ]; then\n\
               printf 'root lookup unavailable\\n' >&2\n\
               exit 128\n\
             fi\n\
             exec {real_git} \"$@\"\n",
            real_git = shell_quote(real_git.as_os_str()),
        ),
    )
    .unwrap();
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
        vec!["init"],
        vec!["init", "trunk"],
        vec!["track"],
        vec!["track", "feature", "--parent", "trunk"],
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

    for args in [
        vec!["--help"],
        vec!["--version"],
        vec!["not-a-command"],
        vec!["up", "extra"],
        vec!["init", "trunk", "extra"],
    ] {
        let output = fixture.run_butter_without_git(&fixture.root, &args);
        assert_eq!(
            output.status.success(),
            args[0] != "not-a-command" && args[0] != "up" && args.len() != 3
        );
        if args[0] == "not-a-command" {
            assert!(String::from_utf8_lossy(&output.stderr).contains("unknown command"));
        }
        assert!(!String::from_utf8_lossy(&output.stderr).contains("Git 2.39"));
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
        let initialized = Command::new(env!("CARGO_BIN_EXE_butter"))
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
            "occupied",
            vec!["track", "target", "--parent", "occupied"],
            "already has a child",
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
        for branch in ["target", "occupied", "loop", "lonely", "occupant"] {
            fixture.run_git(&checkout, &["branch", branch]);
        }
        if name == "occupied" {
            let setup = fixture.run_butter(
                &checkout,
                &[
                    "track", "occupant", "--parent", "occupied", "--parent", "trunk",
                ],
            );
            assert!(
                setup.status.success(),
                "{}",
                String::from_utf8_lossy(&setup.stderr)
            );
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

    let fork = fixture.run_butter(
        &checkout,
        &[
            "track", "sibling", "--parent", "middle", "--parent", "trunk",
        ],
    );
    assert!(!fork.status.success());
    assert!(String::from_utf8_lossy(&fork.stderr).contains("already has a child"));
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
            "butter-stacks-v0\nrefs/heads/trunk\nrefs/heads/middle\trefs/heads/trunk\t{trunk_oid}\nrefs/heads/other\trefs/heads/middle\t{trunk_oid}\nrefs/heads/topic\trefs/heads/middle\t{trunk_oid}\n"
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
        let mut command = Command::new(env!("CARGO_BIN_EXE_butter"));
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
    assert!(String::from_utf8_lossy(&not_initialized.stderr).contains("butter init <local-trunk>"));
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
    assert!(String::from_utf8_lossy(&no_tty.stderr).contains("butter init <local-trunk>"));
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
