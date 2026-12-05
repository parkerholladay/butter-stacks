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
fn help_and_version_work_without_git() {
    let fixture = Fixture::new();
    let help = fixture.run_butter_without_git(&fixture.root, &["--help"]);
    assert!(help.status.success());
    let help_text = String::from_utf8_lossy(&help.stdout);
    assert!(help_text.contains("ls"));
    assert!(help_text.contains("init [<local-trunk>]"));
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

    for args in [vec!["ls"], vec!["init"], vec!["init", "trunk"]] {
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
