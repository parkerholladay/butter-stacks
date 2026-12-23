# Butter Stacks command reference

Use `bs` to manage local Git stacks and publish GitHub pull requests.
Run `bs help` for a quick reference or `bs help --all` for the full command list.
`bs submit help` explains how to publish; `bs submit --dry-run` previews
what would change without publishing.

Some `--dry-run` previews use temporary local copies of Git data outside your
repository; `bs` removes them afterward and warns if cleanup fails.

- [Global options](#global-options)
- [Help and version](#help-and-version)
- [Upgrade](#upgrade)
- [Uninstall](#uninstall)
- [Set up and build a stack](#set-up-and-build-a-stack)
- [Inspect and navigate](#inspect-and-navigate)
- [Restack and recover](#restack-and-recover)
- [Sync and submit](#sync-and-submit)
- [Shell completion](#shell-completion)

## Concepts

- **Trunk** is the local base branch, such as `main`. Each direct child of
  trunk is the **root** of a separate stack.
- **Stack** means a root and all its descendants. It can fork: in the example
  below, `mobile` and `web` share a **parent**, `api`, but form separate arms.
  A **tip** has no children.
- **Layer** means the work a branch adds to its parent. A saved commit called
  the **cutoff** marks where that work starts, even if you later amend the
  parent. **Restacking** replays layers onto their updated parents.

```text
main ── api ── web ── ui
           └── mobile
```

From `web`, these commands have different scopes:

| Command | Branches considered |
| --- | --- |
| `bs submit` | `api`, `web` |
| `bs submit --stack` | `api`, `web`, `ui` |
| `bs modify` | Commit on `web`, then replay `ui` |
| `bs pop` | Refuse because `web` has a child; from `ui`, return to `web` with the layer staged |
| `bs fold` | Combine `web` and `api`, then restack both `ui` and `mobile` |
| `bs squash` | Replace `web`'s own commits with one, then replay only `ui` |
| `bs move main` | Move `web` onto `main`, then replay `ui` onto `web` |
| `bs rename site` | Rename `web` locally and update the saved parent of `ui` |
| `bs reorder` | Edit `api` and `web`; replay the stack including `mobile` and `ui` |
| `bs restack` | `api`, `web`, `ui` |
| `bs sync` | Updates `main` and its remote-tracking ref, checks for landings and restacks the whole `api` stack (including `mobile`) if behind |

Repository commands require Git 2.39 or newer and a checkout. `bs` shares
tracking data across linked worktrees. Prompts require both standard input and
standard error to be terminals. In usage lines, brackets mark optional arguments;
replace names in angle brackets with your own values.

## Global options

Unless noted, use these with any command, before or after its name or between complete
arguments. Keep each option separate and use it only once (`-q` and `--quiet`
are the same option). Don't put `-q` in a cluster, put a flag between an
option and its value, or put global options after the literal `--` separator.
Command options such as `--dry-run` still go **after** the command.

| Option | Purpose | Default |
| --- | --- | --- |
| `-q`, `--quiet` | Hide routine success and no-op messages, including navigation, installation, Git commit summaries and PR results | Show progress as it happens |
| `--no-interactive` | Skip Butter Stacks prompts and the commit editor, even in a terminal | Prompt when needed if stdin and stderr are terminals |
| `--no-color` | Disable `bs` colors and bold text, including selection prompt colors, without disabling clickable PR links | Style listings, previews, PR results and diagnostics on supported terminals; use the prompt library's default colors |
| `--no-verify` | Skip `pre-commit`, `commit-msg`, or `pre-push` Git hooks. Available only for `create`, `modify`, `squash`, and `submit` | Off |

Quiet mode still shows prompts, warnings, recovery steps, help, version,
listings, query results, completion scripts and all previews. On failure, check stderr for
the error and confirmed progress. Both `bs create -q` and `bs modify -q`
use `git commit --quiet`; hooks still run. These flags don't control arbitrary external programs'
prompts, colors or output.

`bs` checks stdout and stderr separately. Redirected output stays plain.
Terminal styling requires a nonempty `TERM` other than `dumb` and, on
Windows, ANSI support. A nonempty `NO_COLOR` disables styling; setting it
even to an empty string disables prompt colors.

In diagnostics, yellow marks warnings and problems you can correct, red
marks failures or uncertain state, and cyan marks suggested commands.
Bold text distinguishes command references, preview actions and the current
branch. Missing branches and an unknown PR head are marked in yellow.

For unattended use, initialize explicitly, give `track` a `--parent` for
new tracking, and use `bs switch <branch>` or `bs switch --trunk` to navigate directly.
Without a staging flag, unattended `create` and `modify` keep the index
as is. Supply `-m` to commit or `-n` to reuse the message when amending.
Previews need neither.

```sh
bs --no-interactive init main
# With changes staged:
bs -q create api --no-interactive -m "Add API"
bs --no-color ls
```

## Help and version

| Root invocation | Purpose | Default |
| --- | --- | --- |
| `bs`, `bs help`, `bs -h`, `bs --help` | Show the everyday workflow | Quick reference |
| `bs -V`, `bs --version` | Print the installed version | Only when requested |

### `help`

Choose the quick reference, the full command list grouped by workflow, or
help for one command. Help and version work outside a checkout without Git.
They do not run the command or prompt for setup.

| Argument or option | Purpose | Default |
| --- | --- | --- |
| `--all`, `all` | List every public command and its options | Quick reference |
| `<command>` | Show one command's usage and examples, including `help` itself | Quick reference |
| `-h`, `--help` | After `bs help`, show the help command's own page | Off |

Use `help`, `-h`, or `--help` **before or after** a command name, with no
other arguments except global options. All three prefixes also accept `all` or `--all`.

```sh
bs help --all
bs -h all
bs help submit
bs submit help
bs submit --help
```

**A branch named `help`:** `bs create help` opens a help page. Global options
no longer disambiguate a branch: `bs create help --no-interactive` now shows
help too. Use `bs create --no-interactive -- help` to create it unattended.
Use `bs create -- help`, `bs init -- help`, `bs track -- help`,
`bs untrack -- help`, `bs switch -- help`, `bs rename -- help` or `bs move -- help` to pass a single
literal branch name. These forms still validate the name. With more arguments,
`bs track help --parent main` already treats `help` as a branch. Values such as
`-m help`, `--parent help`, `bs info -b help` and `bs up --stack help` also stay literal.
For a preview, put `--dry-run` before `--`, as in `bs create --dry-run -- help`.

## Upgrade

`bs upgrade [--check] [--version <version>]`

Update the running copy of Butter Stacks to the latest stable GitHub release.
If your version is current or newer, nothing changes. Only `bs upgrade`
checks for releases. It needs `curl` on `PATH`, not Git or a checkout.

| Option | Purpose | Default |
| --- | --- | --- |
| `--check` | Show installed and target versions, even with `--quiet`. A successful lookup exits 0 without downloading the archive or changing files. | Install an available update |
| `--version <version>` | Select an exact stable release (`X.Y.Z` or `vX.Y.Z`), **including a downgrade** | Latest stable, never downgrade |
| `-h`, `--help` | Show usage without a release lookup | Off |

```sh
bs upgrade --check
bs upgrade
bs upgrade --version v1.2.3 --check
```

In-place updates require a matching `.bs-install` receipt from the
[installer](README.md#installing). `bs` verifies the archive against
`SHA256SUMS` and checks the new binary's version before replacement.
For Cargo, Homebrew or manual installs, use your original installation
method. You can still run `bs upgrade --check`.

## Uninstall

`bs uninstall [--yes]`

Remove the running `bs` executable and its matching `.bs-install` receipt.
No Git checkout or network access is needed. If `bs` can't verify the
installation, it refuses to make changes. For Cargo, Homebrew or manual
installs, use your original installation method instead.

| Option | Purpose | Default |
| --- | --- | --- |
| `--yes` | Confirm removal without prompting. Required with `--no-interactive` or when stdin or stderr isn't a terminal. | Ask for confirmation (default: No) |
| `-h`, `--help` | Show usage without uninstalling | Off |

Run `bs uninstall` to review the plan. Press Enter to decline or type `y`
or `yes` to proceed. For unattended removal, run `bs uninstall --yes`.
The plan appears on stderr even with `--yes` or `--quiet`.

Before removing the executable, `bs` cleans up these user settings:

- Exact loader lines installed by [`bs completion`](#shell-completion) for
  Bash, Zsh, Fish and PowerShell. Other copies can share these loaders.
  Run `bs completion <shell>` with a remaining copy to restore completion.
- Only literal entries for the **full executable path** that also appear in
  the current `PATH`, in supported shell startup lines or the Windows user
  `Path`. The installer adds a **directory**, so that entry stays. Review
  it manually if you no longer need it. System `PATH` is never changed.

Directories, other installations and Git data stay intact. If `bs` can't
safely edit a profile or tell whether a line stands alone, it leaves the
affected settings untouched. Follow the manual cleanup guidance on stderr.

By default, `bs` reports completed steps on stdout as it goes. With `--quiet`,
it reports them only on failure, on stderr. If removal stops partway through,
check stderr for remaining paths and recovery steps. On Windows, you may
need to delete a locked file after `bs` exits.

## Set up and build a stack

### `init`

`bs init [<local-trunk>]` or `bs init -- <local-trunk>`

Record an existing local branch as trunk without switching to it. Repeating
the same setup preserves tracked branches. You can't use `bs init` to
replace an existing trunk.

| Argument or option | Purpose | Default |
| --- | --- | --- |
| `<local-trunk>` | Name a local branch pointing to a commit | Choose in a terminal; required otherwise |
| `-- <local-trunk>` | Pass a literal trunk name | Off |
| `-h`, `--help` | Show usage instead of initializing | Off |

```sh
bs init main
```

### `create`

```text
bs create <branch> [-m <message>] [-a | -u] [--no-verify] [--dry-run]
bs create [--no-verify] [--dry-run] -- <branch>
```

Start on trunk or a tracked branch. `bs create` stages your selection, creates
the child at the parent's tip and switches to it before committing. Git hooks
and the editor see the new branch during the commit. With nothing staged,
there's no empty commit. Butter Stacks verifies the result before tracking
the child. Existing children keep their parent.

If checkout fails, a hook rejects the commit or you cancel the editor,
Butter Stacks tries to return to the parent and remove the unchanged child
without discarding staged or unstaged edits. If it can't verify that cleanup
is safe, or tracking fails, inspect `git status`, `git reflog` and `bs ls`
before retrying.

| Argument or option | Purpose | Default |
| --- | --- | --- |
| `<branch>` | Name the new local branch | Required |
| `-- <branch>` | Pass a literal branch name | Off |
| `-m <message>` | Supply the commit message | Git editor interactively; required for a commit otherwise |
| `-a`, `--all` | Stage all changes, including new non-ignored files | No automatic staging |
| `-u`, `--update` | Stage tracked changes, including deletions | No automatic staging |
| `--no-verify` | Skip `pre-commit` and `commit-msg` if creating a commit | Off |
| `--dry-run` | Preview the child, parent, files to stage and final files to commit | Create the branch and commit staged changes |
| `-h`, `--help` | Show usage instead of creating a branch | Off |

Choose at most one staging flag. Without one, you'll get a staging prompt
if you have unstaged changes and a terminal. Otherwise, the index stays
as is. Interactive creation can prompt for initialization. For scripts,
initialize first.

Use `-am "Add API"` for `-a -m "Add API"` or `-um "Update API"` for
`-u -m "Update API"`. Keep `m` last and pass the message as a separate argument.

Previews use the same choices but don't save setup or change your branch,
index or files. You don't need `-m`, even with `--no-interactive`. Previews
skip the editor and commit hooks. If staging needs an external clean filter,
the preview stops rather than running it.

```sh
# From main, with the API changes already staged:
bs create api --dry-run --no-interactive
bs create api -m "Add the API" --no-interactive
bs create web
```

### `track`

```text
bs track [<branch>] [--parent <parent> ...] [--dry-run]
bs track --refresh [<branch>] [--dry-run]
bs track [--dry-run] -- <branch>
```

Adopt existing local branches or repair tracking data. Neither operation
switches branches or rewrites commits.

| Argument or option | Purpose | Default |
| --- | --- | --- |
| `<branch>` | Select the branch to adopt or repair | Current branch; name one if detached |
| `-- <branch>` | Pass a literal branch name | Off |
| `--parent <parent>` | Name the immediate parent; repeat toward trunk when adopting a chain | Choose interactively; required for new tracking without a terminal |
| `--refresh` | Repair stale cutoffs using saved parents on the path to the branch and in its descendants | Off; cannot combine with `--parent` |
| `--dry-run` | Show proposed parents and cutoffs, including repairs, without saving setup or tracking changes | Save changes |
| `-h`, `--help` | Show usage instead of updating tracking | Off |

End an explicit chain at trunk or an already tracked branch. A non-trunk
parent must be an ancestor of its child or point to the same commit. Trunk
must have a single merge base with its child. Interactive adoption can prompt
for initialization; `--refresh` needs existing tracking.

From the tip, run `bs track` and press Enter to accept each suggested parent or
choose another.

```sh
# Adopt existing branches in one step, starting at the tip.
bs track ui --parent web --parent api --parent main
bs track mobile --parent api
```

For an already tracked branch, use one `--parent` to correct its link to a
tracked branch or trunk. After rewriting history outside Butter Stacks,
inspect `bs ls --long` before refreshing stale cutoffs. Repair requires
linear replacement ranges and doesn't change sibling arms.

```sh
bs track web --refresh --dry-run
bs track web --refresh
```

### `untrack`

```text
bs untrack [<branch>] [--dry-run]
bs untrack --missing [--dry-run]
bs untrack [--dry-run] -- <branch>
```

Remove local tracking without deleting branches, moving commits, changing
files, or contacting a remote. The default target is the current branch.
Choose a tracked leaf: even a missing child counts as a saved child.
You can't untrack trunk or a branch in use by another worktree.

| Option | Purpose | Default |
| --- | --- | --- |
| `--dry-run` | Preview the branches in removal order without writing | Apply |
| `--missing` | Select all missing local branches across all stacks, leaf first | One live leaf |
| `-h`, `--help` | Show usage instead of changing tracking | Off |

Missing doesn't mean merged. Restore missing branches from verified Git
history to keep their relationships. If any missing branch has a live
descendant, the entire batch stops. You can deliberately untrack live
leaves first, one at a time. If a missing child also blocks that, restore
the missing branches first. Batch cleanup works even from an untracked
branch or detached HEAD and does nothing if no branches are missing.

```sh
bs untrack api --dry-run
bs untrack -- help
bs untrack --missing --dry-run
bs untrack --missing
bs ls -l
```

## Inspect and navigate

### `ls`

`bs ls [-l|--long]`

Show saved relationships without changing the checkout. The filled marker
identifies the branch checked out here. With no tracking data or no stacks,
`bs ls` reports `No tracked stacks.`

Both `bs ls` views and the `bs switch` picker show `(needs restack)` when
a branch's valid saved cutoff differs from its direct parent's current tip.
After you amend a parent, only its direct children get new hints. Switch
to a marked branch and run `bs restack --dry-run` to preview the stack.
Sometimes only the saved cutoff needs updating, not the commits.

Missing branches and stale cutoffs produce diagnostics on stderr and
a nonzero exit. The graph omits entirely missing subtrees and marks missing
ancestors of live branches with `×`. `--long` omits uncertain ranges. Resolve
missing branches before refreshing stale cutoffs. Listing never repairs
tracking automatically.

| Option | Purpose | Default |
| --- | --- | --- |
| `-l`, `--long` | Include commit details for each saved range | Compact branch view |
| `-h`, `--help` | Show usage instead of listing stacks | Off |

```sh
bs ls -l
```

### Branch information

Inspect local stack data without switching branches, prompting, fetching or
repairing metadata. Run inside an initialized checkout. Missing metadata,
an invalid graph or an unknown target gives a nonzero exit and a diagnostic
on stderr, with no query output.

| Usage | Result |
| --- | --- |
| `bs trunk` | Configured trunk, even on an untracked branch or detached HEAD |
| `bs parent [-b\|--branch <branch>]` | Direct parent; no output for trunk |
| `bs children [-b\|--branch <branch>]` | Direct children sorted by name; no output for a leaf |
| `bs info [-b\|--branch <branch>]` | Branch, trunk, parent, direct children, restack status and commits |

`parent`, `children` and `info` default to the current branch. To inspect
another branch or work with detached HEAD, use `-b <branch>` or
`--branch <branch>` once with the short name of trunk or a tracked branch.
Use a separate value, not a positional argument or revision expression.
`trunk` takes no selector.

The first three commands print saved names, one plain name per line.
An empty result succeeds. Names do not prove that local branches still
exist or that cutoffs are fresh.

`info` checks the selected local branch and its ancestors. A missing branch
on that path or an unreachable or missing selected cutoff fails without a
partial summary. If the direct parent's tip differs from the saved cutoff,
`Needs restack: yes` appears. Commit IDs and subjects still show the range
from that cutoff (exclusive) to the selected tip, as in `bs ls --long`.
Empty relationships and ranges show `(none)`. For trunk, restack status
and commits are not applicable.

```sh
bs trunk
bs parent
bs children -b api
bs info --branch api
```

### `switch`

`bs switch [<branch>]`, `bs switch --stack`, `bs switch --trunk` or `bs switch -- <branch>`

Jump to a tracked local branch or trunk. The picker shows the compact
`bs ls` graph, up to ten choices at a time. Type to search branch names
in a flat list, or clear the search to restore the graph. Use the arrow
keys to move `❯`, then press Enter to switch or Esc to cancel. `◉` marks
the current branch. The menu starts on the current branch,
or on trunk if you start on an untracked branch. Choosing the current
branch leaves you there. Detached HEAD is not supported.

| Argument or option | Purpose | Default |
| --- | --- | --- |
| `<branch>` | Switch directly by exact local name | Pick from trunk and all tracked branches that exist locally |
| `-t`, `--trunk` | Switch directly to the configured local trunk without prompting. Cannot be combined with `--stack` or a branch name | Off |
| `-- <branch>` | Pass a literal name, including `help` | Off |
| `--stack` | Limit the menu to the current tracked branch, its ancestors and all its descendants. From trunk, show all stacks. Not available from an untracked branch or with a branch name | Off |
| `-h`, `--help` | Show usage instead of switching | Off |

```sh
bs switch
bs switch --stack
bs switch -t
bs --no-interactive switch web
bs switch -- help
```

### `up`

`bs up [--stack <root-branch>]`

Switch to a direct child. At a tip, stay there. From trunk, a child is a
stack root.

| Option | Purpose | Default |
| --- | --- | --- |
| `--stack <root-branch>` | From trunk only, select a specific root | Follow the only child or prompt at a fork |
| `-h`, `--help` | Show usage instead of switching | Off |

```sh
# From main:
bs up --stack api
```

### `down`

`bs down`

Switch to the saved parent. From a stack root this goes to trunk; on trunk
it leaves you there.

| Option | Purpose | Default |
| --- | --- | --- |
| `-h`, `--help` | Show usage instead of switching | Off |

```sh
bs down
```

### `top`

`bs top [--stack <root-branch>]`

Follow children to a tip, resolving every fork before switching once.
Selecting a root does not choose an arm within that stack.

| Option | Purpose | Default |
| --- | --- | --- |
| `--stack <root-branch>` | From trunk only, begin at this root | Follow the current branch's children; prompt at forks |
| `-h`, `--help` | Show usage instead of switching | Off |

```sh
# From web, switch directly to ui.
bs top
```

### `bottom`

`bs bottom [--stack <root-branch>]`

Switch to the first branch above trunk, not to trunk itself.

| Option | Purpose | Default |
| --- | --- | --- |
| `--stack <root-branch>` | From trunk only, switch to this root | Current stack's root; from trunk, use the only root or prompt |
| `-h`, `--help` | Show usage instead of switching | Off |

```sh
# From ui, return to api.
bs bottom
```

Navigation never guesses between choices without a terminal or with
`--no-interactive`. From trunk, `up`, `top` and `bottom` accept
`--stack <root-branch>`. Use `bs switch web` to pick an arm directly.
If another worktree holds the destination, `bs`
can suggest a `cd` command instead of switching here.

## Restack and recover

### `modify`

```text
bs modify [-c|--commit] [-a|--all | -u|--update] [-m|--message <message> | -n|--no-edit | --edit] [--no-verify] [--dry-run]
```

Amend the last commit on the current tracked branch, replay only its
descendants, then return to the starting branch. You can amend just the
message. If this layer has no commit of its own, use `--commit` to make
the first one. You can't modify trunk.

| Option | Purpose | Default |
| --- | --- | --- |
| `-c`, `--commit` | Append a new commit; requires a staged change after staging selection | Amend the last commit |
| `-a`, `--all` | Stage all changes, including new non-ignored files | No automatic staging |
| `-u`, `--update` | Stage tracked changes, including deletions | No automatic staging |
| `-m`, `--message <message>` | Set the commit message instead of opening the editor | Git editor interactively; required otherwise unless amending with `-n` |
| `-n`, `--no-edit` | Keep the existing message when amending | Off |
| `--edit` | Open the Git editor when amending | On interactively unless `-m` or `-n` is given |
| `--no-verify` | Skip `pre-commit` and `commit-msg` for the amend or new commit, not descendant replay | Off |
| `--dry-run` | Preview staging, commit and descendant replay without changing files, index, branches or tracking | Apply the changes |
| `-h`, `--help` | Show usage instead of modifying the branch | Off |

Choose at most one staging flag. Without one, choose in a terminal if
there are unstaged changes; otherwise keep the current index. Choose at
most one message option. In non-interactive mode use `-m` or, for an amend,
`-n`. Combine short options with `m` last and the message in a separate
argument. A preview needs no message and skips the editor and hooks.
It can't predict rebase conflicts.

```sh
# On web, preview and amend with staged fixes, keeping the message:
bs modify -n --dry-run
bs modify -n
# Or stage all changes and make a new commit:
bs modify -cam "Add validation"
```

If tracked edits remain after committing, `bs` keeps your commit. On a
branch with descendants it stops before replay rather than stashing your
edits. Commit or stash them and preview `bs restack --dry-run` before
running `bs restack`: it also includes the path to the current branch.
For a rebase conflict, use `bs continue` or `bs abort` as described below.

### `pop`

`bs pop [--dry-run]`

Remove the current tracked leaf and return to its saved parent, which can
be trunk. For example, from `ui`, `bs pop` points HEAD at `web`, removes
tracking for `ui`, then deletes the local `ui` branch. It doesn't move
`web`, remove branch configuration, contact a remote or change any PR.

| Option | Purpose | Default |
| --- | --- | --- |
| `--dry-run` | Preview the switch, tracking removal and deletion without writing | Perform the pop |
| `-h`, `--help` | Show usage instead of popping | Off |

The index and files stay intact. `git diff --cached` now compares the same
index to `web`, so it shows the net effect of **all** `ui` commits plus
your existing staged edits. Unstaged edits and untracked files stay put.
An empty leaf works too.

Finish any Git operation and resolve unmerged entries first. Neither
branch may be in use in another worktree. Even missing children count
until you remove their tracking. If the parent moved from the saved
cutoff, run `bs restack` first.

To recover the branch, find its old tip with `git reflog show HEAD` and
run `git branch ui <old-tip>`. This does not restore tracking. If reflog
recovery is uncertain, `bs pop` warns even with `--quiet` and proceeds
without prompting. Save the printed command and recreate the branch
before Git prunes unreachable commits. If a step fails, check `git status`,
`git branch -vv` and `bs ls --long` before doing anything else: you may
already be on the parent, with `ui` still present but no longer tracked.

### `fold`

`bs fold [-k|--keep] [--dry-run]`

Combine the current tracked branch with its parent **without rewriting
their commits**. The parent must be a tracked branch, not trunk, and its
tip must match the current branch's replay cutoff. If the parent moved,
restack first.

| Option | Purpose | Default |
| --- | --- | --- |
| `-k`, `--keep` | Keep the current name and delete the local parent branch | Advance the parent to the current tip and delete the current local branch |
| `--dry-run` | Preview the surviving name, local deletion and replays without writing | Perform the fold |
| `-h`, `--help` | Show usage instead of folding | Off |

From `web`, `bs fold` leaves you on `api`. To stay on `web` and remove
`api` instead, preview with `bs fold --keep --dry-run`, then run
`bs fold --keep`. Either way, `ui` and `mobile` become children of the
surviving branch. Both arms are restacked. Remote branches and PRs stay
unchanged.

`bs fold` leaves the deleted branch's Git configuration in place. If you
reuse its name, check the upstream before pushing: Git may still use the
old one.

Git replacement refs or a nonempty legacy graft file can hide the true
commit ancestry. If either is present, `bs fold` refuses to run, even
with `--dry-run`.

### `squash`

`bs squash [-m|--message <message> | -n|--no-edit | --edit] [--no-verify] [--dry-run]`

Replace two or more linear commits belonging to the current tracked branch
with one commit on its replay cutoff. Keep the oldest commit's author and
the final tree. From `web`, this restacks `ui` and returns to `web` without
changing `api`, `mobile`, remote branches or PRs.

Git replacement refs or a nonempty legacy graft file can hide the true
commit ancestry. If either is present, `bs squash` refuses to run, even
with `--dry-run`.

| Option | Purpose | Default |
| --- | --- | --- |
| `-m`, `--message <message>` | Supply a new message as a separate argument | Edit the oldest message interactively |
| `-n`, `--no-edit` | Reuse the oldest commit's message unchanged | Off |
| `--edit` | Open Git's editor with the oldest message | On interactively unless `-m` or `-n` is given |
| `--no-verify` | Skip `pre-commit` and `commit-msg` for the squash commit, not descendant replay | Off |
| `--dry-run` | Preview the squash and replays without writing, running hooks or opening the editor | Perform the squash |
| `-h`, `--help` | Show usage instead of squashing | Off |

Choose at most one message option. Non-interactive execution requires
`-m` or `-n`; previews need neither.

```sh
bs squash --dry-run
bs squash -m "Add web interface"
```

### `rename`

```text
bs rename [<new-name>] [-f|--force] [--dry-run]
bs rename [-f|--force] [--dry-run] -- <new-name>
```

Rename the current tracked branch, not trunk. Stay on the same commit with
the same staged and unstaged work. Saved child links follow the rename,
even for missing children. Replay cutoffs don't change: if you amended
`api` in Git, its children may still need `bs restack` after the rename.

| Argument or option | Purpose | Default |
| --- | --- | --- |
| `<new-name>` | Exact local Git branch name, without shorthand expansion. The same name does nothing | Edit the current name interactively, even for previews; required in scripts |
| `-f`, `--force` | Acknowledge cached open PRs, never overwrite a branch, saved name or branch settings | Stop before writing if either name was last seen with an open PR |
| `--dry-run` | Preview the rename and stack links without writing or requiring PR acknowledgement | Perform the rename |
| `--` | Treat the following name literally, as in `bs rename -- help` | Off |
| `-h`, `--help` | Show usage instead of renaming | Off |

```sh
bs rename api-v2 --dry-run
bs rename api-v2
```

This works offline. The local reflog and Git upstream follow the branch.
Remote branches, PRs and cached observations stay under their original
names. Cached PRs for the same GitHub repository can be stale or missing;
`bs rename` never checks live PRs. Run `bs submit --dry-run` before
publishing: submit may create a new PR or update one for the destination.
A successful submit push sets the upstream.

Git and the stack file are separate writes. If Git moves the branch but
the old stack file remains, check refs and branch settings before using
the suggested inverse rename. If the state is uncertain, stop and inspect
`git status`, `git branch -vv`, `git reflog` and `bs ls` before changing anything.

### `move`

`bs move [<destination>] [-s|--source <branch>] [--dry-run]`

Change the source's parent and replay just the source and its descendants,
parent first. Each branch keeps its own work, not the old parent's commits.
Choosing the same parent restacks against its latest local tip. Nothing is
fetched or published. Start on a local branch; with an explicit source you
can start on trunk or an untracked branch.

| Argument or option | Purpose | Default |
| --- | --- | --- |
| `<destination>` | Local name of trunk or a tracked branch outside the source subtree, not a revision | Pick interactively (Esc cancels); required without prompts |
| `-s`, `--source <branch>` | Choose the tracked branch to move; cannot be trunk | Current branch |
| `--dry-run` | Preview parent changes, replay ranges, cutoff updates and final checkout without saving; Git may still encounter conflicts | Save the new parent and replay locally |
| `--` | Treat the following destination as a literal name, as in `bs move -- help` | Off |
| `-h`, `--help` | Show usage instead of moving a branch | Off |

```sh
# From web, leave api and mobile alone.
bs move main --dry-run
bs move main
# From another branch, move web and ui back under api.
bs move --source web api
```

Success returns to your starting branch. If replay stops, resolve and stage,
then run `bs continue`, or use `bs abort` to return with the new parent and
completed replays intact. Retry with the same explicit source and destination.

If the source and destination diverged after sharing commits in the source's
replay range, `bs move` stops before saving the new parent. Otherwise, after
a conflict and `bs abort`, a retry couldn't tell which shared commits to
replay. Reconcile the shared history first.

### `reorder`

`bs reorder [--dry-run]`

Start on a tracked branch above trunk with a clean checkout. Git's editor
opens a temporary file listing the path to trunk, **tip first**. Move whole
lines, keeping every branch exactly once. Trunk is a comment, not a layer.
Clear the list or leave it unchanged to cancel. `--no-interactive` is not
supported because even previews need the editor.

| Option | Purpose | Default |
| --- | --- | --- |
| `--dry-run` | Preview parent changes, replay ranges, cutoff updates and final checkout without saving; conflicts and new commit IDs are unknown | Save the order and restack locally |
| `-h`, `--help` | Show usage without opening the editor | Off |

For example, from `web`, put `api` above `web` in the file. Butter Stacks
saves `main → web → api` and each branch's original replay boundary together
before rebasing. Side branches keep their parents: `ui` stays on `web`,
`mobile` stays on `api`. Only this stack is replayed. Success, including
after `bs continue`, leaves you on `api`.

`bs abort` returns to `web` but keeps the new order and completed replays.
To finish this example later, run `git switch web` then `bs restack`.
Starting at the new root covers both arms even if another worktree has
`main` checked out.

### `restack`

`bs restack [--stack <root-branch>] [--dry-run]`

Rebase each selected branch onto its saved parent, bottom up, then return
to the starting branch. This rewrites local history without fetching or
pushing. Run from a fork to include all its arms.

| Option | Purpose | Default |
| --- | --- | --- |
| `--stack <root-branch>` | Select a whole stack from trunk | Required on trunk; elsewhere omit it to select the path through the current branch and all its descendants |
| `--dry-run` | Show replay order, commit ranges, target parents and cutoff updates without changing the checkout or tracking | Apply the restack |
| `-h`, `--help` | Show usage instead of rebasing | Off |

Before `fold`, `squash`, `move`, `reorder`, `restack` or `sync`, finish any
Git operation and commit or stash tracked changes. Move aside files that
would be overwritten. Replay ranges must be linear.
A preview shows the effective `cutoff..tip` for
each replay. It can't predict new commit IDs or guarantee that checkouts
and rebases will succeed.

```sh
# From main, restack both arms.
bs restack --stack api --dry-run
bs restack --stack api
```

### `continue`

`bs continue`

Resume a rebase paused by `modify`, `fold`, `squash`, `move`, `reorder`,
`restack` or `sync`. Resolve conflicts and stage the resolutions first.
Repeat for any further conflicts as `bs continue` works through the
remaining layers.

| Option | Purpose | Default |
| --- | --- | --- |
| `-h`, `--help` | Show usage instead of resuming | Off |

```sh
git status
# After resolving conflicts in README.md:
git add README.md
bs continue
```

### `abort`

`bs abort`

Cancel **only the current rebase** and return to the starting branch.
Completed layers stay restacked. This does not undo a fold, a commit made
by `modify` or `squash`, links saved by `move` or `reorder`, or trunk updates
or tracking changes made by `sync`. Save unrelated edits before aborting.

| Option | Purpose | Default |
| --- | --- | --- |
| `-h`, `--help` | Show usage instead of aborting | Off |

```sh
bs abort
bs ls -l
```

To finish later, restack the unfinished branches. If `bs continue` can't
resume a rebase, inspect `git status` and handle any outstanding Git
operation first. Use `bs track --refresh` only for stale cutoffs.

## Sync and submit

Both commands use trunk's configured upstream. If unset, the remote defaults
to `origin` and the branch name defaults to the local trunk name.

### `sync`

`bs sync [--stack <root-branch>] [--dry-run]`

Fetch upstream trunk and fast-forward local trunk without resetting divergent
local work. Refresh the upstream remote-tracking ref (for example, `origin/main`)
even when local trunk is already current. `bs sync` checks the selected stack
from the root outward, including sibling arms. **If nothing has landed**, it
restacks the whole selected stack unless the root already contains current
trunk. Other stacks are left alone.

| Option | Purpose | Default |
| --- | --- | --- |
| `--stack <root-branch>` | Select a stack from trunk | Required on trunk; elsewhere omit it to check the current stack |
| `--dry-run` | Preview trunk and remote-tracking updates, landed branches, new parents, replay order and local cleanup candidates without prompting | Apply the sync |
| `-h`, `--help` | Show usage instead of syncing | Off |

Git history identifies tips already in trunk. On GitHub.com, verifying a
merged PR may also require an authenticated GitHub CLI (`gh`), for example
after a squash merge. `bs sync` first looks for a merged PR targeting
trunk. If none exists, it checks the same head branch across all bases,
including former stack parents. A single same-repository PR must match the
local tip exactly, and its merge commit must be in fetched trunk history.
Ambiguous or unverifiable results stop the sync.

`bs sync` stops tracking confirmed landed layers, attaches the first survivors
to trunk and restacks their descendants with them. It does not push.

After a successful sync, review the count and names of local branches you can
delete together. Only branches confirmed landed in this stack during this sync
qualify, including verified squash merges. **The default is to keep them.**
Cancelling cleanup keeps the branches and leaves the completed sync intact.
Type `y` or `yes` to delete the listed branches. The review and prompt appear
on stderr even with `--quiet`. With `--no-interactive` or if stdin or stderr
isn't a terminal, `bs` keeps the branches without prompting.

`bs` skips branches in use by any worktree and rechecks local tips before
deletion. It uses Git's forced local branch deletion because a squash merge
doesn't preserve the original commits on trunk. It never deletes trunk or
remote branches. If a deletion fails, `bs` reports why and tries the remaining
branches. The completed sync stands. A stopped sync or a later `bs continue`
doesn't offer cleanup.

The preview still contacts upstream and may read GitHub, but leaves your
refs, `FETCH_HEAD` and tracking untouched.
It can't guarantee a conflict-free replay. A real sync can fast-forward
trunk and refresh its remote-tracking ref before a later landing check fails.

```sh
# From web, check the whole api stack.
bs sync --dry-run
bs sync
bs ls
```

### `submit`

`bs submit [--stack] [--no-verify] [--dry-run]`

Publish one GitHub PR per selected layer, starting at the root. Each PR
targets its parent; the root targets remote trunk. Start on a tracked
non-trunk branch with commits to publish. Finish outstanding Git operations
and restack if a child is missing its non-trunk parent's commits.

| Option | Purpose | Default |
| --- | --- | --- |
| `--stack` | Also publish all descendants of the current branch; takes **no value** | Root through current branch only |
| `--no-verify` | Skip the local `pre-push` hook for every selected branch, including `--stack` descendants; lease checks still apply | Off |
| `--dry-run` | Preview pushes and PR actions and check navigation comments using authenticated reads | Publish immediately |
| `-h`, `--help` | Show usage without contacting GitHub | Off |

Even previews require authenticated `gh` access to GitHub.com and a
non-mirror remote with exactly one push URL matching the fetch repository.
To publish, you also need Git push access.

```sh
# From api, preview both arms, then publish them.
bs submit --stack --dry-run
bs submit --stack
```

The preview header normally names the push remote. After the header, the
preview lists each branch and planned action, including the PR number for
existing PRs:

```text
api: #42 (retargeted)
web: (created)
```

By default, publication announces the initial checks, shows each successful
push and PR action, then announces the navigation comment updates:

```text
Checking stack and existing PRs…
api: #42 (retargeted)
web: #43 (created)
Updating stack navigation comments…
```

In both modes, PR numbers are clickable in terminals that support links.
Narrow terminals shorten the dry-run header and replace the middle of long
branch names with `…`. PR numbers and statuses stay intact even if they wrap.
Piped or redirected output keeps full names and uses full PR URLs on
publication (e.g. `https://github.com/org/repo/pull/42`), numbers in previews.

`updated` means the local tip differed from the PR head, including after a
rebase. A PR can be both updated and retargeted. An unchanged head and base
show as `up to date`; `head unknown` means the comparison was unavailable.
Navigation comment changes don't affect these statuses. If a quiet submission
fails, stderr includes full names and URLs for completed PR steps and reports
confirmed comment writes.

Each push uses `--set-upstream` (`-u`) to ask Git to set or replace the
branch's upstream with the same-named branch on trunk's remote (default
`origin`), even when already up to date. A later failure doesn't undo
successful pushes or upstream changes. `--dry-run` writes nothing.

`bs submit` pushes with `--force-with-lease` and `--force-if-includes`,
creates PRs using tip commit subjects or retargets existing PRs, and maintains
stack navigation comments. Comments follow `bs ls` order: children appear
above their parents, with connectors showing forks. `← current` marks the
PR hosting the comment. Other open PRs can appear in the navigation
without being published. If publication stops partway through, inspect any
remote changes, resolve the problem, and rerun the same command.

## Shell completion

### `completion`

`bs completion <shell> [--print]`

Install a loader for command, option, and branch suggestions. Put `bs` on
your `PATH`, run the installer once, and start a new shell.
For `parent`, `children` and `info`, completion suggests trunk and live
tracked branches only after `-b` or `--branch`.
For `switch`, completion suggests trunk and live tracked branches, but
no branch names after `--stack`, `--trunk`, `-t` or a destination.
For `move`, completion suggests tracked sources and excludes the source
and its descendants from destination choices.
For `rename`, completion suggests flags and only the current tracked
branch name (never trunk). To fix a typo, type `bs rename feat/` and
press Tab to fill in a name like `feat/fxi-login`, then edit it before
pressing Enter. For a branch named `help`, type `bs rename -- he` and press Tab.
For `untrack`, completion suggests live tracked leaves available here,
not branch names after `--missing`.

| Argument or option | Purpose | Default |
| --- | --- | --- |
| `<shell>` | Choose `bash`, `zsh`, `fish`, or `powershell` | Required |
| `--print` | Print the script without editing configuration | Install in the selected shell's configuration |
| `-h`, `--help` | Show usage instead of installing | Off |

```sh
bs completion bash        # ~/.bashrc
bs completion zsh         # ${ZDOTDIR:-$HOME}/.zshrc
bs completion fish        # ${XDG_CONFIG_HOME:-$HOME/.config}/fish/completions/bs.fish
bs completion powershell  # $PROFILE.CurrentUserAllHosts
```

PowerShell installation needs `pwsh` 7.3 or newer on `PATH` to find the
profile. Printing the script does not. We recommend PowerShell 7.7+ because
older versions can report an error when no suggestions match.

```sh
bs completion powershell --print
```
