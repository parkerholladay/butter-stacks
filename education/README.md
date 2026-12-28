# Butter Stacks education companion

Use `bs create --explain` to see the equivalent Git commands, how the
branch tips change and what Butter Stacks tracks. `--explain=deep` adds
Git internals and commands to inspect your repository.

## Using the companion

The standard installer doesn't include `bs-education`. Check `bs help create`
for `--explain`. If it's missing, [try both binaries locally](#trying-both-binaries-locally).

To add the companion, use a trusted Butter Stacks checkout matching your
installed `bs`. With the [pinned Rust toolchain](../CONTRIBUTING.md#local-setup),
run from the checkout root:

```sh
cargo build --locked --release --manifest-path education/Cargo.toml
```

Copy `education/target/release/bs-education` beside the actual `bs` executable.
On Windows, copy `bs-education.exe` beside `bs.exe`. Use a regular executable
file, not a symlink. `bs` doesn't search `PATH` or download the companion.

In an initialized Butter Stacks repository, start on trunk or a tracked
branch. If `web` already exists, choose an unused name. Preview the plan:

```sh
bs create web --dry-run --explain
```

Without `--dry-run`, `bs create` **executes** and explains the actual outcome.
The lesson appears on stderr after normal output and recovery advice.
See [`bs create` behavior and overrides](../CLI.md#create) and
[global explanation preferences](../CLI.md#config).

The companion receives branch names and commit IDs, not messages or file
lists. It runs no Git commands, reads no repository, uses no network and
saves no history.

**If you get a warning**, check the original diagnostic and exit status
before retrying. A missing lesson doesn't change either the result or the
exit status. Don't repeat a completed operation to get a lesson.

- `bs-education not found`: check the filename and location beside `bs`.
- `bs-education could not provide an explanation`: check that the file is
  executable and matches `bs`. Some valid Git names, including non-ASCII
  names like `café`, can't be explained.

## Trying both binaries locally

With the pinned Rust toolchain, build both binaries side by side from the
root of a trusted Butter Stacks checkout. No installation is needed.

```sh
cargo build --locked
cargo build --locked --manifest-path education/Cargo.toml --target-dir target
```

Start on trunk or a tracked branch and replace `web` if it's already in use.
In a fresh checkout, run the preview interactively and select trunk when
prompted. The preview won't save that choice.

```sh
./target/debug/bs create web --dry-run --explain=deep
```

## Contributing

[Write, render and test lessons](CONTRIBUTING.md).
