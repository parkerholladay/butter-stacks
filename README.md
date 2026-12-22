# Butter Stacks

Butter Stacks helps you manage local branch stacks with regular Git.

Repository commands require Git 2.39 or newer.

Run `bs help` for a quick reference or `bs help --all` for the full command list.
See the [CLI reference](CLI.md) for examples and recovery steps, including
[global options](CLI.md#global-options) for unattended use.

## Installing

**Linux (x86-64 or ARM64) or Apple Silicon macOS**
```sh
curl -fsSL https://github.com/parkerholladay/butter-stacks/releases/latest/download/install.sh | sh
```

**Windows x86-64 (PowerShell 5.1+)**
```powershell
& ([scriptblock]::Create((Invoke-RestMethod 'https://github.com/parkerholladay/butter-stacks/releases/latest/download/install.ps1')))
```

Verify with `bs --version`. To check for updates, run
[`bs upgrade --check`](CLI.md#upgrade). To review and remove an installer-managed
copy, run [`bs uninstall`](CLI.md#uninstall).

[Install options, manual downloads and Cargo](CONTRIBUTING.md#install-options)

## Quick start

From a Git checkout where `trunk` and `feature` are existing local branches,
check out `trunk`, then initialize and track `feature`:

```sh
bs init trunk
bs track feature --parent trunk
bs ls
bs up # Switch to `feature`
```

`bs ls` displays the tracked relationship without switching branches:

```text
◯ feature
◉ trunk
```

The filled marker identifies the branch checked out in this worktree. Run
`bs ls` again after `bs up` to see it move to `feature`.

[Ready to publish?](CLI.md#sync-and-submit) Run `bs sync` to update trunk, then
`bs submit --dry-run` to preview changes before publishing with `bs submit`.

### Create a branch

From `trunk` or any tracked branch, create and switch to a child branch. Any
staged changes are committed on the new branch. Existing children stay put.

```sh
bs create login
```

## Navigating a stack

Inspect a branch without switching: `bs info` shows its relationships,
restack status and commits. For just the saved names, use `bs trunk`,
`bs parent` or `bs children`. Try `bs children -b api` to see a fork.

Run `bs switch` to search all tracked branches and trunk, or jump directly
with `bs switch web`. Use `bs switch --stack` to narrow the menu to the
current branch, its ancestors and its descendants.

| Command     | Destination              |
| ----------- | ------------------------ |
| `bs up`     | Child branch             |
| `bs down`   | Parent branch            |
| `bs top`    | Stack tip                |
| `bs bottom` | First branch above trunk |

At a fork, `bs up` and `bs top` ask which child to follow in interactive mode.
`bs top` resolves all choices before switching once. From trunk, `bs up`,
`bs top` and `bs bottom` accept `--stack <root-branch>` to select a stack,
not an arm. If the destination is
checked out elsewhere, `bs` can suggest a `cd` command.

## Restacking

| Command       | Action                                            |
| ------------- | ------------------------------------------------- |
| `bs restack`  | Rebase each branch onto its parent, bottom up     |
| `bs pop`      | Remove a tip and keep its work staged on its parent |
| `bs fold`     | Join this branch to its parent, keeping commits   |
| `bs squash`   | Combine this branch's own commits into one        |
| `bs move`     | Move a branch and its descendants to a new parent |
| `bs reorder`  | Edit the current path in Git's editor and restack |
| `bs continue` | Resume after staging conflict resolutions         |
| `bs abort`    | Cancel only the current rebase                    |

Consider this forked stack:

```text
main ── api ── web ── ui
           └── mobile
```

With a fix staged on `web`, `bs modify -n` amends its last commit, keeps
the message, replays only `ui` and returns to `web`. Use `bs modify -c`
to add a commit instead.

From `web`, `bs restack` visits `api`, `web`, then `ui`, leaving `mobile` alone.
Run it from `api` to include both arms.

`bs sync` updates trunk and its remote-tracking ref, then checks the selected
stack for landings. Even if nothing lands, syncing from `web` restacks both
arms when `api` is behind trunk. Other stacks stay put. Once `api` lands,
syncing from `web` restacks both surviving arms onto trunk, then `ui` onto
`web`. `bs sync` stops tracking landed branches but keeps them locally by
default. After a successful sync, you can review and delete eligible branches
together.

## Shell completion

With `bs` on your `PATH`, run the command for your shell once:

```sh
bs completion bash  # ~/.bashrc
bs completion zsh   # ${ZDOTDIR:-$HOME}/.zshrc
bs completion fish  # ${XDG_CONFIG_HOME:-$HOME/.config}/fish/completions/bs.fish
bs completion powershell  # PowerShell 7.3+: $PROFILE.CurrentUserAllHosts
```

If you manage your own configuration, add `--print` to the command to print
the script without installing it.

## License

Butter Stacks is licensed under the [Mozilla Public License 2.0](LICENSE).
