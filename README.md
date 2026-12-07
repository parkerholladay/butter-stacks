# Butter Stacks

Butter helps you manage local branch stacks with regular Git.

Repository commands require Git 2.39 or newer.

## Quick start

From a Git checkout where `trunk` and `feature` are existing local branches,
check out `trunk`, then initialize and track `feature`:

```sh
butter init trunk
butter track feature --parent trunk
butter ls
butter up # Switch to `feature`
```

`butter ls` displays the tracked relationship without switching branches:

```text
◯ feature
◉ trunk
```

The filled marker identifies the branch checked out in this worktree. Run
`butter ls` again after `butter up` to see it move to `feature`.

### Create a branch

From `trunk` or a tracked stack tip, create and switch to a child branch. Any
staged changes are committed on the new branch.

```sh
butter create feature/login
```

## Navigating a stack

| Command     | Destination              |
| ----------- | ------------------------ |
| `butter up`     | Child branch             |
| `butter down`   | Parent branch            |
| `butter top`    | Stack tip                |
| `butter bottom` | First branch above trunk |

If the destination is checked out elsewhere, Butter can suggest a `cd` command.

## Installing

Download the prebuilt archive for your system from
[GitHub Releases](https://github.com/parkerholladay/butter-stacks/releases):

- Linux x86-64
- Apple Silicon macOS
- Windows x86-64

Verify the archive against `SHA256SUMS`, extract it, and copy `butter` (or
`butter.exe` on Windows) to a directory on your `PATH`. Verify the installation
with `butter --version`. Git is required for commands that operate on a
repository.

Alternatively, set `TAG` to a published GitHub release tag and install with Cargo:

```sh
cargo install --locked --git https://github.com/parkerholladay/butter-stacks --tag "$TAG" butter
```

See [Contributing](CONTRIBUTING.md) for developer setup.

## License

Butter is licensed under the [Mozilla Public License 2.0](LICENSE).
