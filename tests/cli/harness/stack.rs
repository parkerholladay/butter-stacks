use super::{Fixture, bs, commit_empty, git};
use std::{fs, path::Path};

pub(crate) fn setup() -> Fixture {
    setup_with_user("Butter Tests")
}

pub(crate) fn setup_with_user(name: &str) -> Fixture {
    let f = Fixture::new();
    f.create_checkout(&f.root.join("repo"));
    git(&f, &["config", "user.name", name]);
    git(&f, &["config", "user.email", "test@example.invalid"]);
    bs(&f, &["init", "trunk"]);
    f
}

pub(crate) fn add_layer(f: &Fixture, branch: &str, parent: &str) {
    git(f, &["checkout", "-b", branch, parent]);
    commit_empty(f, &f.root.join("repo"), &format!("work on {branch}"));
    bs(f, &["track", branch, "--parent", parent]);
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct NavigationSnapshot {
    head: Vec<u8>,
    reflog: Vec<u8>,
    pub(crate) refs: Vec<u8>,
    index: Vec<u8>,
    pub(crate) metadata: Vec<u8>,
    worktree_diff: Vec<u8>,
    untracked_paths: Vec<u8>,
    has_lock: bool,
}

pub(crate) fn get_navigation_snapshot(fixture: &Fixture, checkout: &Path) -> NavigationSnapshot {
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
