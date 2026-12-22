#[path = "harness/bs.rs"]
mod bs;
#[cfg(unix)]
#[path = "harness/executable.rs"]
mod executable;
#[path = "harness/fixture.rs"]
mod fixture;
#[path = "harness/git.rs"]
mod git;
#[path = "harness/stack.rs"]
mod stack;
#[cfg(unix)]
#[path = "harness/terminal.rs"]
mod terminal;

pub(super) use bs::{bs, reject, reject_without_changes};
#[cfg(unix)]
pub(super) use executable::install_executable;
pub(super) use fixture::Fixture;
pub(super) use git::{commit_empty, git, oid};
pub(super) use stack::{
    NavigationSnapshot, add_chain, add_layer, get_navigation_snapshot, setup, setup_with_user,
};
#[cfg(unix)]
pub(super) use terminal::{Terminal, expected_problem, strip_color};
