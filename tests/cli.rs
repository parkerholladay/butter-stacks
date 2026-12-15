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
        vec!["init", "trunk", "extra"],
    ] {
        let output = fixture.run_butter_without_git(&fixture.root, &args);
        assert_eq!(
            output.status.success(),
            args[0] != "not-a-command" && args.len() != 3
        );
        if args[0] == "not-a-command" {
            assert!(String::from_utf8_lossy(&output.stderr).contains("unknown command"));
        }
        assert!(!String::from_utf8_lossy(&output.stderr).contains("Git 2.39"));
    }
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
