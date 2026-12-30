# Butter Stacks education companion

`bs-education` supplies the [`fixup` guide](../CLI.md#guide) and optional
[branch creation explanations](../CLI.md#create). It runs no Git commands,
reads no repository, uses no network and saves no history. For `fixup` it
receives only the topic and step. Explanations can include branch names
and commit IDs, not commit messages or file lists.

## Using the companion

The standard installer doesn't include `bs-education`. Build from the root
of a trusted Butter Stacks checkout with the
[pinned Rust toolchain](../CONTRIBUTING.md#local-setup).

If `bs guide --list` doesn't include `fixup`, [build both binaries](#trying-both-binaries-locally).
Otherwise, use a checkout matching your installed `bs`:

```sh
cargo build --locked --release --manifest-path education/Cargo.toml --target-dir education/target
```

Copy `education/target/release/bs-education` beside the actual `bs` executable
(`bs-education.exe` beside `bs.exe` on Windows). Use a regular executable,
not a symlink. `bs` doesn't search `PATH` or download the companion.

## Trying both binaries locally

From a checkout that includes `fixup`, build both binaries side by side
without installing them:

```sh
cargo build --locked --target-dir target
cargo build --locked --manifest-path education/Cargo.toml --target-dir target
```

From that same root, prepend the build directory to `PATH` **in this
shell only**. This keeps `bs` pointing to the pair after you change
directories. Choose one:

- POSIX shells: `export PATH="$PWD/target/debug:$PATH"`
- Fish: `set -gx PATH "$PWD/target/debug" $PATH`
- PowerShell: `$env:PATH = (Join-Path $PWD 'target/debug') + [IO.Path]::PathSeparator + $env:PATH`

## Verify the setup

With Git 2.39+, run `bs guide fixup --dry-run` to check the companion
without creating or changing a practice repository. To start for real,
run `bs guide fixup`, enter the printed directory and follow the lesson.

If a lesson is unavailable, check the companion's location, executable
permissions and version. `fixup` stops before setup or editing. A missing
explanation only warns: check the original `bs create` result and exit
status. Don't repeat completed work to get an explanation.

[Write, render and test lessons](CONTRIBUTING.md).
