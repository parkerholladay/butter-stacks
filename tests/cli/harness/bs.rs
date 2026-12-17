use super::{Fixture, get_navigation_snapshot};
use std::ffi::OsStr;
use std::{fs, path::Path, process::Output};

impl Fixture {
    pub(crate) fn run_butter(&self, cwd: &Path, args: &[&str]) -> Output {
        self.run_butter_with_path(cwd, args, &self.path)
    }

    #[cfg(unix)]
    pub(crate) fn run_butter_bounded(&self, cwd: &Path, args: &[&str]) -> Output {
        self.run_command(
            self.noninteractive_command("timeout", cwd)
                .args(["--signal=TERM", "--kill-after=2s", "10s"])
                .arg(env!("CARGO_BIN_EXE_bs"))
                .args(args),
        )
    }

    pub(crate) fn run_butter_without_git(&self, cwd: &Path, args: &[&str]) -> Output {
        let path = self.root.join("empty-bin");
        fs::create_dir_all(&path).expect("create empty PATH directory");
        self.run_butter_with_path(cwd, args, path.as_os_str())
    }

    pub(crate) fn run_butter_with_path(&self, cwd: &Path, args: &[&str], path: &OsStr) -> Output {
        self.run_command(
            self.noninteractive_command(env!("CARGO_BIN_EXE_bs"), cwd)
                .env("PATH", path)
                .args(args),
        )
    }
}

pub(crate) fn bs(f: &Fixture, args: &[&str]) -> String {
    let output = f.run_butter(&f.root.join("repo"), args);
    assert!(
        output.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

pub(crate) fn reject(f: &Fixture, args: &[&str]) -> String {
    let output = f.run_butter(&f.root.join("repo"), args);
    assert!(!output.status.success(), "{args:?}");
    String::from_utf8(output.stderr).unwrap()
}

pub(crate) fn reject_without_changes(f: &Fixture, args: &[&str]) -> String {
    let repo = f.root.join("repo");
    let before = get_navigation_snapshot(f, &repo);
    let output = f.run_butter(&repo, args);
    assert!(!output.status.success(), "{args:?}");
    assert_eq!(get_navigation_snapshot(f, &repo), before);
    String::from_utf8(output.stderr).unwrap()
}
