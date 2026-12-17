use super::Fixture;
#[cfg(unix)]
use std::ffi::OsStr;
use std::{fs, path::Path, process::Output};

impl Fixture {
    pub(crate) fn run_git(&self, cwd: &Path, args: &[&str]) -> Output {
        let output = self.run_git_output(cwd, args);
        assert!(
            output.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&output.stderr)
        );
        output
    }

    pub(crate) fn run_git_output(&self, cwd: &Path, args: &[&str]) -> Output {
        self.run_command(self.noninteractive_command("git", cwd).args(args))
    }

    #[cfg(unix)]
    pub(crate) fn run_git_raw(&self, cwd: &Path, args: &[&OsStr]) -> Output {
        self.run_command(self.noninteractive_command("git", cwd).args(args))
    }

    pub(crate) fn create_checkout(&self, path: &Path) {
        fs::create_dir(path).expect("create checkout");
        self.run_git(path, &["init", "--quiet"]);
        commit_empty(self, path, "fixture");
        self.run_git(path, &["branch", "-m", "trunk"]);
    }
}

pub(crate) fn commit_empty(fixture: &Fixture, checkout: &Path, message: &str) {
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

pub(crate) fn git(f: &Fixture, args: &[&str]) -> String {
    String::from_utf8(f.run_git(&f.root.join("repo"), args).stdout)
        .unwrap()
        .trim_end()
        .to_owned()
}

pub(crate) fn oid(f: &Fixture, name: &str) -> String {
    git(f, &["rev-parse", name])
}
