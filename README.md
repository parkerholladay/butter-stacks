<h1 align="center">
  <img alt="Butter Stacks" height="300" src="./butter-stacks.svg" />
</h1>

Butter Stacks helps you manage local branch stacks with regular Git.

Repository commands require Git 2.39 or newer.

Run `bs help` for everyday commands and aliases like `bs sw` for `bs switch`.
Use `bs help --all` for all commands or `bs help sw` for one command.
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

Run [`bs guide`](CLI.md#guide) to practice building a stack and revising
an earlier layer in a separate repository. No GitHub needed. Browse available
guides with `bs guide --list`.

### Use an existing checkout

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

Run `bs create` without a name to enter it at a prompt.

## Navigating a stack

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
not an arm. If the destination is checked out elsewhere, `bs` can suggest
a `cd` command.

## Restacking

| Command       | Action                                                        |
| ------------- | ------------------------------------------------------------- |
| `bs restack`  | Rebase each selected branch onto its parent, bottom up        |
| `bs sync`     | Update trunk, check for landed branches and restack as needed |
| `bs continue` | Resume after staging conflict resolutions                     |
| `bs abort`    | Cancel only the current rebase                                |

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

`bs sync` updates trunk and checks the entire stack for landed branches.
Once `api` lands, syncing from `web` restacks both `web` and `mobile` onto
trunk, then `ui` onto `web`.

Landed branches are untracked but kept locally by default. If your starting
branch landed, [`bs sync`](CLI.md#sync) normally switches to trunk.

Before folding in fixups, inspect `git log --oneline --decorate --graph --all`.
Git's `--update-refs` can also move unrelated local branches pointing at
rewritten commits, except branches checked out in other worktrees.

For a linear stack `main → api → web` with `main` as trunk, run
`git rebase -i --autosquash --update-refs main` from `web`. Then `bs restack` can
[repair tracking](CLI.md#restack) without replaying branches that already line up.

**Recovery:** Aborting doesn't undo completed restacks. See
[Restack and recover](CLI.md#restack-and-recover) for details.

## Shell completion

With `bs` on your `PATH`, run `bs completion` and choose Bash, Zsh, Fish or
PowerShell. Start a new shell after installation.

To specify a shell directly or manage your own configuration:

```sh
bs completion bash
bs completion bash --print
```

See [Shell completion](CLI.md#shell-completion) for installation locations
and requirements.

## License

Butter Stacks is licensed under the [Mozilla Public License 2.0](LICENSE).
