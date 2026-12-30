# Butter Stacks command reference

`bs help` lists everyday workflows, `bs help --all` lists all commands and
`bs help <command>` gives syntax, options and examples.

- [Global options](#global-options)
- [Help and version](#help-and-version)
- [Preferences](#preferences)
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
  A **stack tip** is a branch with no children. A **branch tip** is the commit
  a branch points to.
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
| `bs absorb` | Rewrite matching commits on `api` or `web` and replay affected descendants, including `mobile` if `api` changes |
| `bs pop` | Refuse because `web` has a child; from `ui`, return to `web` with the layer staged |
| `bs delete` | Delete `web` and replay `ui` onto `api`; add `--upstack` to delete `ui` too |
| `bs fold` | Combine `web` and `api`, then restack both `ui` and `mobile` |
| `bs squash` | Replace `web`'s own commits with one, then replay only `ui` |
| `bs move main` | Move `web` onto `main`, then replay `ui` onto `web` |
| `bs rename site` | Rename `web` locally and update the saved parent of `ui` |
| `bs reorder` | Edit `api` and `web`; replay the stack including `mobile` and `ui` |
| `bs restack` | `api`, `web`, `ui` |
| `bs sync` | Update `main` and its remote-tracking ref; check the entire `api` stack, including `mobile`, for landings and replay |

Repository commands require a checkout and Git 2.39+. Linked worktrees share
tracking data. Some `--dry-run` previews copy Git data outside the repository;
`bs` removes those copies afterward and warns if cleanup fails.

## Global options

Use each global option once, standalone, before or after the command name
or between complete arguments. Don't cluster `-q`, separate an option from
its value or put flags after `--`. Command options follow the command.

| Option | Purpose | Default |
| --- | --- | --- |
| `-q`, `--quiet` | Hide routine success and no-op messages, including navigation, installation, Git commit summaries and PR results | Show progress as it happens |
| `--no-interactive` | Skip Butter Stacks prompts, the commit editor, paging and the browser | Interactive when stdin and stderr are terminals |
| `--no-pager` | Print reports directly without changing prompts or colors | Page help, `ls` and `info` when they don't fit in an interactive terminal |
| `--no-color` | Disable `bs` colors and bold text, including selection prompt colors, without disabling clickable PR links | Style help headings, listings, previews, PR results and diagnostics on supported terminals; use the prompt library's default colors |

Quiet mode still shows prompts, warnings, recovery steps, help, version,
guide lessons, create explanations, listings, query results, completion scripts and all previews.
Failures and confirmed progress go to stderr on error. Quiet `create` and `modify` use
`git commit --quiet` without skipping hooks. Global flags don't control
arbitrary external programs' prompts, colors or output.

`bs` checks stdout and stderr separately. Redirected output stays plain.
Terminal styling requires a nonempty `TERM` other than `dumb` and, on
Windows, ANSI support. A nonempty `NO_COLOR` disables styling; setting it
even to an empty string disables prompt colors.

In diagnostics, yellow marks warnings and problems you can correct, red
marks failures or uncertain state, and cyan marks suggested commands.
Bold text distinguishes command references, preview actions and the current
branch. Missing branches and an unknown PR head are marked in yellow.

**Unattended** means `--no-interactive` or nonterminal stdin or stderr.
Initialize explicitly, specify parents for new tracking and use direct
destinations where navigation would prompt.

### Paging

Help, `bs ls` and `bs info` open in a pager when they don't fit in your
terminal. `bs` prints directly with `--no-pager`, when unattended, when stdout
is redirected or on unsupported terminals. Neither `--quiet` nor `--no-color`
disables paging. Redirected help overviews remain unwrapped.

**Configuration:** The first setting wins: `GIT_PAGER`, Git's global
`core.pager` (not the repository's), then `PAGER`. Empty or whitespace-only
values and `cat` disable paging. With none set, `bs` tries `less`,
then `more` with plain text, then prints directly. For the pager only, `bs`
sets `LESS=FRX` and `LV=-c` if unset.

Use an executable on `PATH` or an absolute path (Windows: `.exe` or `.com`
only). `PATH` lookup skips relative entries and the current directory.
Quote spaces with single or double quotes. Arguments are literal; no shell runs.

**Recovery:** If a configured pager can't start, `bs` warns and prints
directly. If it fails later, rerun with `--no-pager`. Quitting early preserves
diagnostics and exit status.

## Help and version

| Invocation | Result |
| --- | --- |
| `bs`, `bs help`, `bs -h`, `bs --help` | Everyday commands grouped by workflow |
| `bs help --all`, `bs help -a`, `bs help all` | Same layout, every public command and global options |
| `bs help <command>`, `bs <command> help` | One command's full page, including `bs help --help` for help itself |
| `bs -V`, `bs --version` | Installed version |

Substitute `-h` or `--help` for `help` before or after a command or before
`all` or `--all`.
Only global options may accompany a topic request. Help and version need
neither Git nor a checkout, never run the command and never prompt for setup.

**Literal names.** `init`, `create`, `track`, `untrack`, `switch`, `delete`, `rename`
and `move` accept `--` followed by one validated name. For example,
`bs create help --no-interactive` shows help; `bs create --no-interactive -- help`
creates the branch. Put preview flags first: `bs create --dry-run -- help`.
With additional command arguments (`bs track help --parent main`) or as an
option value (`-m help`, `-b help`, `bs up --stack help`), `help` is already literal.

### Command aliases

Aliases work wherever a command name is accepted, including help and shell
completion. Branch names and option values stay literal.

| Command | Alias |
| --- | --- |
| `absorb` | `ab` |
| `bottom` | `b` |
| `continue` | `cn` |
| `create` | `c` |
| `delete` | `dl` |
| `down` | `d` |
| `fold` | `f` |
| `ls` | `l` |
| `modify` | `m` |
| `move` | `mv` |
| `rename` | `rn` |
| `reorder` | `ro` |
| `restack` | `r` |
| `squash` | `sq` |
| `submit` | `s` |
| `switch` | `sw`, `co` |
| `sync` | `y` |
| `top` | `t` |
| `track` | `tr` |
| `untrack` | `ut` |
| `up` | `u` |
| `upgrade` | `update` |

## Set up and build a stack

### `guide`

```text
bs guide --list
bs guide [intro | fixup] [--dry-run]
bs guide --next [--dry-run]
```

Practice in a separate repository with Git 2.39+. No GitHub account needed.
`bs guide --list` works offline without Git or the companion. Use it on
its own, apart from global options.

| Topic | Exercise | Requirements |
| --- | --- | --- |
| `intro` (default) | Build a stack and compare automatic and manual restacking after an amend. | Bundled with `bs` |
| `fixup` | Use Git fixups and autosquash to revise `api` from `web` in a ready-made `main → api → web` stack without Butter Stacks tracking. | Matching [education companion](education/README.md#using-the-companion) beside `bs`. No `intro` required. |

Launch either guide from anywhere. Change to the printed directory and
run `bs guide --next` there after each step. If both guides exist and
you're outside both practice roots, `--next` stops rather than guessing.
Run `bs guide intro` or `bs guide fixup` to find the directory, or at its
root to review progress (including the final `fixup` recap). `bs guide`
alone always selects `intro`. To preview an existing guide from outside,
add `--dry-run` to its launch command. Follow the printed navigation and
continue at the practice root with `bs guide --next --dry-run`.

Omit the topic with `--next`. Use each option once. `--dry-run` can come
before or after the topic or `--next`.

| Option | Purpose | Default |
| --- | --- | --- |
| `--next` | Check progress at the practice root and prepare one unstaged edit when ready. Repeat to see instructions for a pending edit, even if staged. | Set up or revisit the lesson without preparing an edit |
| `--dry-run` | Preview setup or the requested step without writing | Create the repository if needed or carry out the requested step |

**Practice directories.** Find `butter-stacks/hello-bs` (`intro`) and
`butter-stacks/fixup` under:

- Linux: absolute `$XDG_DATA_HOME`, default `$HOME/.local/share`
- macOS: `$HOME/Library/Application Support`
- Windows: `%LOCALAPPDATA%`

Setup creates a starter commit on `main`, sets a fictional local identity,
points Git at an empty hooks directory and disables commit signing and
global ignore and attributes files in this repository.

**Safeguards and recovery.** Use a clean shell without Git repository,
index or injected config overrides. Your commands use ordinary Git settings.
The guide won't adopt an occupied folder, nest inside a checkout or replace
unexpected edits. If the companion can't supply `fixup`, `bs` stops before
setup or editing.

- In either guide, extra refs such as stashes and tags stop progress
  checks. Inspect `git show-ref` and preserve your work.
- For unexpected files, check `git status` and inspect the practice
  directory for hidden entries and empty directories Git may not list.

**In `fixup`:**

- Stay on `web`. The guide expects only the `main`, `api` and `web` branches.
- Before rebasing, check `git log --oneline --decorate --graph --all`.
  `--update-refs` can move other local branches pointing at rewritten
  commits, except branches checked out in other worktrees.
- If a rebase stops, check `git status` and finish or abort it in Git
  before resuming.
- For unexpected history, inspect the graph and commit subjects. For a
  content mismatch, use the suggested `git show` command to inspect the
  committed file, not just your working copy.
- If `api` stayed on the old commit, compare both tips and inspect
  `git show web^:api.js` before considering a repair. `api` must point to
  the corrected parent of `web`. The guide won't move it for you.

To restart either guide without losing work, leave its directory, move
that directory aside and repeat the launch command.

### `init`

`bs init [<local-trunk>]` or `bs init -- <local-trunk>`

Record a local branch pointing to a commit as trunk without switching.
Choose interactively or supply the name (required unattended). Repeating
setup preserves tracking; `init` cannot replace trunk.

### Shared staging rules

For `create`, `modify` and `absorb`, choose at most one staging flag, even
in a preview:

| Selection | Effect |
| --- | --- |
| Neither (default) | Prompt if interactive with unstaged changes; otherwise keep the index as is |
| `-a`, `--all` | Stage all changes, including new non-ignored files |
| `-u`, `--update` | Stage tracked changes, including deletions |

For `create` and `modify`, put `m` last in short clusters (`-am "Add API"`,
`-um "Update API"`) and pass the message separately. Previews skip the
editor and commit hooks, require no message and leave setup, branches,
index and files unchanged.

### `create`

```text
bs create [<branch>] [-m <message>] [-a|--all | -u|--update]
          [--no-verify] [--dry-run] [--explain[=deep] | --no-explain]
bs create [--no-verify] [--dry-run]
          [--explain[=deep] | --no-explain] -- <branch>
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
| `<branch>` | Name the new local branch. Prompt input is literal, including `help`. | Prompt before setup or staging, even for previews; required unattended |
| `-m <message>` | Supply the commit message | Git editor interactively; required for a commit otherwise |
| `--no-verify` | Skip `pre-commit` and `commit-msg` if creating a commit | Off |
| `--dry-run` | Preview the child, parent, files to stage and final files to commit | Create the branch and commit staged changes |
| `--explain` | Show the equivalent Git commands, how branch tips change and what Butter Stacks tracks | [Global preference](#config), otherwise off |
| `--explain=deep` | Add Git internals and commands to inspect the repository | Same |
| `--no-explain` | Skip the explanation for this invocation | Same |

Interactive creation can prompt for initialization. Previews stop rather
than run an external clean filter needed for staging.

**Git explanations.** Choose at most one explanation option to override the
saved preference. `bs create api --explain` creates the branch and explains
the result. `bs create api --dry-run --explain=deep` explains the plan
without making changes. Explanations appear on stderr after normal output
and recovery advice, even with `--quiet`.

**Requirements.** Explanations require the separately installed
[education companion](education/README.md#using-the-companion) beside the
`bs` executable. Butter Stacks neither searches `PATH` nor downloads it.

Explanations don't support some valid Git branch names, including non-ASCII
names such as `café`. If a requested explanation is unavailable, `bs` warns
without changing the result or exit status.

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
| `--parent <parent>` | Name the immediate parent; repeat toward trunk when adopting a chain | Choose interactively; required for unattended adoption |
| `--refresh` | Record current local tips and repair stale cutoffs using saved parents on the path to the branch and in its descendants | Off; cannot combine with `--parent` |
| `--dry-run` | Show proposed parents, cutoffs and tip refreshes without saving setup or tracking changes | Save changes |

End an explicit chain at trunk or an already tracked branch. A non-trunk
parent must be an ancestor of its child or point to the same commit. Trunk
must have a single merge base with its child. Interactive adoption can prompt
for initialization and suggests each parent. `--refresh` needs existing tracking.

```sh
# Adopt existing branches in one step, starting at the tip.
bs track ui --parent web --parent api --parent main
```

For an already tracked branch, use one `--parent` to correct its link to a
tracked branch or trunk. If `bs ls --long` reports stale cutoffs after a
rewrite, inspect the history before using `bs track --refresh`. This explicit
repair requires linear replacement ranges and doesn't change sibling arms.
Valid cutoffs stay intact. Even on a healthy stack, `--refresh` saves
missing or changed tips for [future rebase checks](#restack). If saving
tips fails, completed cutoff updates stand. Fix the reported problem and
repeat the refresh.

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

Missing doesn't mean merged. Restore missing branches from verified Git
history to keep their relationships. If any missing branch has a live
descendant, the entire batch stops. You can deliberately untrack live
leaves first, one at a time. If a missing child also blocks that, restore
the missing branches first. Batch cleanup works even from an untracked
branch or detached HEAD and does nothing if no branches are missing.

## Inspect and navigate

### `ls`

`bs ls [-l|--long]`

Show the compact graph of saved relationships (`◉` marks the current branch)
or `No tracked stacks.` if empty or uninitialized. `-l`, `--long` adds
commit details for each known range.

Both `bs ls` views and the `bs switch` picker show `(needs restack)` when
a branch's valid saved cutoff differs from its direct parent's current tip.
After you amend a parent, only its direct children get new hints. Switch
to a marked branch and run `bs restack --dry-run` to preview the stack.
Sometimes only the saved cutoff needs updating, not the commits.

After a [verified native rebase](#restack), both views use the new cutoffs
without saving them. Missing branches and unresolved stale cutoffs produce
diagnostics on stderr and a nonzero exit. The graph omits entirely missing
subtrees and marks missing ancestors of live branches with `×`. `--long`
omits uncertain ranges. Resolve missing branches before refreshing stale cutoffs.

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
from that cutoff (exclusive) to the selected tip in topological order,
children before parents, as in `bs ls --long`.
Empty relationships and ranges show `(none)`. For trunk, restack status
and commits are not applicable.

### Navigation

| Usage | Destination |
| --- | --- |
| `bs switch` | Pick from trunk and live tracked branches |
| `bs switch [--] <branch>` | Exact local name of trunk or a tracked branch |
| `bs switch -t`, `bs switch --trunk` | Trunk, without prompting |
| `bs switch --stack` | Pick from the current branch, its ancestors and descendants; all stacks from trunk; unavailable on untracked branches |
| `bs up [--stack <root-branch>]` | Direct child (a root from trunk); stay on a tip |
| `bs down` | Saved parent (trunk from a root); stay on trunk |
| `bs top [--stack <root-branch>]` | Follow children to a tip, resolving all forks before switching once |
| `bs bottom [--stack <root-branch>]` | Current stack's root, not trunk |

`switch` forms are mutually exclusive and require an attached HEAD. The
picker starts on the current branch (trunk if untracked); reselecting the
current branch does nothing. The picker shows up to ten choices at a time.
Searching branch names replaces the compact graph with a flat list;
clearing the search restores the graph.

`up`, `top` and `bottom` accept `--stack <root-branch>` **only from trunk**.
Otherwise they follow the only choice or prompt at forks, never guessing
unattended. A root doesn't select an arm; use `bs switch <branch>` for that.
If another worktree holds the destination, `bs` can suggest `cd` instead.

## Restack and recover

For **`fold`, `squash`, `move`, `reorder`, `restack` and `sync`**, finish Git
operations, commit or stash tracked changes and move aside files that would
be overwritten. Replay ranges must be linear. Previews show effective
`cutoff..tip` ranges, not new commit IDs or guaranteed checkout/rebase success.
`absorb`, `delete`, `fold` and `squash` reject replacement refs and nonempty
legacy graft files, even in previews.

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
| `-m`, `--message <message>` | Set the commit message instead of opening the editor | Git editor interactively; required otherwise unless amending with `-n` |
| `-n`, `--no-edit` | Keep the existing message when amending | Off |
| `--edit` | Open the Git editor when amending | On interactively unless `-m` or `-n` is given |
| `--no-verify` | Skip `pre-commit` and `commit-msg` for the amend or new commit, not descendant replay | Off |
| `--dry-run` | Preview staging, commit and descendant replay without changing files, index, branches or tracking | Apply the changes |

Use the [shared staging rules](#shared-staging-rules) and at most
one message option. `bs modify -cam "Add validation"` stages all changes
and appends a commit. Previews can't predict conflicts.

If tracked edits remain after committing, `bs` keeps your commit. On a
branch with descendants it stops before replay rather than stashing your
edits. Commit or stash them and preview `bs restack --dry-run` before
running `bs restack`: it also includes the path to the current branch.
For a rebase conflict, use `bs continue` or `bs abort` as described below.

### `absorb`

`bs absorb [-a|--all | -u|--update] [-f|--force] [--dry-run]`

Match staged edits to the commits that last changed those lines on the
current tracked branch or its tracked ancestors, never trunk. Replay
affected descendants across forks. Rewritten commits retain authors and
messages but lose signatures. No editor or commit hooks run.

| Option | Purpose | Default |
| --- | --- | --- |
| `-f`, `--force` | Skip rewrite confirmation only; required for unattended writes | Ask before rewriting (default: No) |
| `--dry-run` | Show staging, matches, skips and replay order without confirmation or writes | Apply the confirmed plan locally |

**Prerequisites:** Finish Git operations, free affected branches in other
worktrees and repair stale tracking. Replay ranges must be linear.
If a branch on the current path lacks its non-trunk parent's latest
commit, run `bs restack` first. An advance of trunk alone doesn't require it.

**Staging:** Follow the [shared staging rules](#shared-staging-rules).
Short flags combine (`-uf`). To select hunks, run `git add -p` first and
keep the current index. To include new files, **even those already staged**,
use `-a` or choose **Stage all changes**. They go into the current branch's
last commit. If it has none of its own, `bs` refuses to amend its parent.
In both preview and execution, `bs` stops if verifying staging would
require an external clean filter or if a file/directory swap would displace
an unmatched path.

**Matching:** The same commit must have last changed every replaced or
deleted line in a hunk, or both lines around an insertion (one at a file
edge). `bs` skips ambiguous and trunk-only hunks, detected renames, mode
changes and submodule changes. For existing files it skips symlinks,
files marked `-diff` or assigned a named diff driver, and changes without
text hunks (such as binary edits). Skipped staged edits stay staged;
unstaged edits stay in your files. With no matches, nothing changes.

**Recovery:** A replay failure on the path to the current branch stops
before staging or moving branches. A conflict on another arm leaves the
conflicting branch and its descendants in place. This includes paths
changed on both sides that use a binary or custom merge driver.
Successful rewrites stand; no rebase is paused. Save remaining edits,
switch to the reported branch and run `bs restack`. It won't replay
inherited commits twice.

If updating local branches fails, check `git status` for completed staging
and compare `git branch -vv` and `bs ls --long` with the reported tips
before retrying.

### `pop`

`bs pop [--dry-run]`

Point HEAD at the saved parent (possibly trunk), untrack the current tracked leaf,
then delete its local branch. `--dry-run` previews those steps. The parent,
branch configuration, index and files stay intact; no remote or PR changes.
The staged diff now includes **all** leaf commits plus existing staged edits.
Empty leaves work too.

Finish any Git operation and resolve unmerged entries first. Neither
branch may be in use in another worktree. Even missing children count
until you remove their tracking. If the parent moved from the saved
cutoff, run `bs restack` first.

**Recovery:** Find the tip with `git reflog show HEAD`; `git branch <name> <old-tip>`
restores the branch, not tracking. If reflog recovery is uncertain, `bs`
warns even with `--quiet` and proceeds without prompting. Save the printed
command and restore before pruning. On failure check `git status`,
`git branch -vv` and `bs ls --long`: HEAD may already be on the parent
with the leaf untracked but not deleted.

### `delete`

```text
bs delete [<branch>] [--upstack] [-f|--force] [--dry-run]
bs delete [--upstack] [-f|--force] [--dry-run] -- <branch>
```

Delete a tracked local branch without confirmation. Reparent its direct
children to its parent and restack only its descendants, parent first.
Trunk cannot be deleted.

| Argument or option | Purpose | Default |
| --- | --- | --- |
| `<branch>` | Tracked branch to delete, from any attached local branch | Current branch |
| `--upstack` | Delete all descendants across forks without replay | Preserve and restack descendants |
| `-f`, `--force` | Allow loss of unmerged commits | Require local proof for every selected branch |
| `--dry-run` | Preview checkout, tracking changes, deletions, replay ranges and final branch | Apply changes |

**Safeguards.** Each selected tip must equal its saved cutoff or be reachable
from the target's surviving parent or local trunk. A PR or a parent being
deleted isn't proof. Previews enforce the same checks; use `--force --dry-run`
to preview unproven deletions. Force bypasses only the merge requirement.

Finish active Git operations first. Switching branches or replaying descendants
requires a clean index and working tree for tracked files.

**Result.** Return to the starting branch unless deleted, then to the target's
parent. Branch configuration, remotes and PRs stay intact. Use `bs pop` to
keep a tip's work staged or `bs untrack` to keep the local branch.

**Recovery.** Tracking changes precede local branch deletion. If deletion
fails, inspect `git branch -vv` and `bs ls --long` before repairing links.
Restore a deleted branch before pruning with `git branch <name> <old-tip>`
using the commit printed on deletion (unless `--quiet`). This doesn't
restore tracking.

`bs abort` preserves deletions, updated parent links and completed replays.
Preview `bs restack --dry-run` from each unfinished arm before retrying.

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

Remaining children of either branch attach to the survivor and restack. You end on the
survivor. Remotes and PRs stay unchanged. The deleted name retains its Git
configuration; check the upstream before reusing it.

### `squash`

`bs squash [-m|--message <message> | -n|--no-edit | --edit] [--no-verify] [--dry-run]`

Replace two or more linear commits belonging to the current tracked branch
with one commit on its replay cutoff. Keep the oldest commit's author and
the final tree. From `web`, this restacks `ui` and returns to `web` without
changing `api`, `mobile`, remote branches or PRs.

| Option | Purpose | Default |
| --- | --- | --- |
| `-m`, `--message <message>` | Supply a new message as a separate argument | Edit the oldest message interactively |
| `-n`, `--no-edit` | Reuse the oldest commit's message unchanged | Off |
| `--edit` | Open Git's editor with the oldest message | On interactively unless `-m` or `-n` is given |
| `--no-verify` | Skip `pre-commit` and `commit-msg` for the squash commit, not descendant replay | Off |
| `--dry-run` | Preview the squash and replays without writing, running hooks or opening the editor | Perform the squash |

Choose at most one message option. Non-interactive execution requires
`-m` or `-n`; previews need neither.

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

```text
bs move [<destination>] [-s|--source <branch>] [--dry-run]
bs move [-s|--source <branch>] [--dry-run] -- <destination>
```

Change the source's parent and replay just the source and its descendants,
parent first. Each branch keeps its own work, not the old parent's commits.
Choosing the same parent restacks against its latest local tip. Nothing is
fetched or published. Start on a local branch; with an explicit source you
can start on trunk or an untracked branch.

| Argument or option | Purpose | Default |
| --- | --- | --- |
| `<destination>` | Local name of trunk or a tracked branch outside the source subtree, not a revision | Pick interactively or cancel; required without prompts |
| `-s`, `--source <branch>` | Choose the tracked branch to move; cannot be trunk | Current branch |
| `--dry-run` | Preview parent changes, replay ranges, cutoff updates and final checkout without saving; Git may still encounter conflicts | Save the new parent and replay locally |

Success returns to your starting branch. If replay stops, resolve and stage,
then run `bs continue`, or use `bs abort` to return with the new parent and
completed replays intact. Retry with the same explicit source and destination.

If the source and destination diverged after sharing commits in the source's
replay range, `bs move` stops before saving the new parent. Otherwise, after
a conflict and `bs abort`, a retry couldn't tell which shared commits to
replay. Reconcile the shared history first.

### `reorder`

`bs reorder [--dry-run]`

Start on a tracked branch above trunk. Git's editor
opens a temporary file listing the path to trunk, **tip first**. Move whole
lines, keeping every branch exactly once. Trunk is a comment, not a layer.
Clear the list or leave it unchanged to cancel. `--no-interactive` is not
supported because even previews need the editor.

`--dry-run` previews parents, replay ranges, cutoffs and final checkout
instead of saving the order and restacking locally.

From `web`, putting `api` above `web` saves `main → web → api` together
with each branch's original replay boundary before rebasing. Only this stack
is replayed; `ui` stays on `web` and `mobile` on `api`. Success, including
after `bs continue`, leaves you on the edited path's new tip (`api`).

`bs abort` returns to `web` but keeps the new order and completed replays.
To finish this example later, run `git switch web` then `bs restack`.
Starting at the new root covers both arms even if another worktree has
`main` checked out.

### `restack`

`bs restack [--stack <root-branch>] [--dry-run]`

Rebase each selected branch onto its saved parent, bottom up, then return
to the starting branch. This rewrites local history without fetching or
pushing. If you amend only the parent, the child's old cutoff stays valid,
so only the child's own commits replay.

| Option | Purpose | Default |
| --- | --- | --- |
| `--stack <root-branch>` | Select a whole stack from trunk | Required on trunk; elsewhere omit it to select the path through the current branch and all its descendants |
| `--dry-run` | Show replay order, commit ranges, target parents and cutoff updates without changing the checkout or tracking | Apply the restack |

**Native Git rewrites.** Inspect `git log --oneline --decorate --graph --all`
first. `--update-refs` can also move unrelated local branches pointing at
rewritten commits, except branches checked out in other worktrees.

Practice the Git rewrite in a separate repository with [`bs guide fixup`](#guide).

In a linear tracked stack `main → api → web` with `main` as trunk, running
`git rebase -i --autosquash --update-refs main` from `web` includes both
layers. Afterwards, `bs restack` can repair stale cutoffs between tracked
branches. It checks recorded branch tips, branch and HEAD reflogs, and
linear history before and after the rewrite. It saves selected repairs
together before replay and skips branches that already line up.

**Forks.** Restack from the fork to include all arms. If moving a shared
ancestor or updating its cutoff could prevent verification of another arm,
`bs` stops before writing and asks you to restack from the fork.

**Recorded tips.** A successful restack fills in missing branch tips in the
selected scope even if nothing moves. Adding commits alone doesn't replace
recorded tips. On older stacks, run `bs track --refresh` before rewriting
to record current tips.

**Recovery.** If `bs` can't verify the rewrite, inspect `bs ls --long`
and preview repairs with `bs track --refresh --dry-run`.

### `continue`

`bs continue`

Resume a rebase paused by `modify`, `delete`, `fold`, `squash`, `move`, `reorder`,
`restack` or `sync`. Resolve conflicts and stage the resolutions first.
Repeat for any further conflicts as `bs continue` works through the
remaining layers. If `bs continue` can't resume a rebase, inspect `git status`
and handle any outstanding Git operation first. Refreshing tracking cannot
resume an interrupted replay.

For a partially landed [sync](#sync), the final `bs continue` automatically
completes checkout and offers local branch cleanup (default: keep).

### `abort`

`bs abort`

Cancel **only the current rebase** and normally return to the starting branch
(the target's parent if `delete` removed it). Save unrelated edits before aborting.
Completed layers stay restacked. This does not undo a deletion or reparenting,
a fold, a commit made by `modify` or `squash`, links saved by `move` or
`reorder`, or trunk updates or tracking changes made by `sync`.

For a partially landed [sync](#sync), `bs abort` does **not** undo confirmed
landings. It automatically completes checkout and offers local branch cleanup
(default: keep).

To finish later, follow the printed retry instructions.

## Sync and submit

Both commands use trunk's configured upstream. If unset, the remote defaults
to `origin` and the branch name defaults to the local trunk name.
Both recognize [verified native rebases](#restack). Previews show selected
cutoff repairs without saving them. If verification fails, inspect
`bs ls --long` before using `bs track --refresh`.

### `sync`

`bs sync [--stack <root-branch>] [--dry-run]`

Start with the [replay prerequisites](#restack-and-recover). Sync checks
one whole stack, including sibling arms, root first. It never pushes.

| Option | Purpose | Default |
| --- | --- | --- |
| `--stack <root-branch>` | Select a stack from trunk | Required on trunk; elsewhere omit it to check the current stack |
| `--dry-run` | Preview trunk and remote-tracking updates, checkout, landed branches, new parents, replay order and local cleanup candidates without prompting | Apply the sync |

**Trunk.** Fetch and fast-forward local trunk without resetting divergent
work. If trunk needs a fast-forward, free it in other worktrees first.
Refresh the remote-tracking ref even if trunk is current. Both updates
survive later verification failures. Previews fetch into temporary storage
and may read GitHub but leave refs, `FETCH_HEAD` and tracking untouched.

**Landings.** Git history confirms tips in trunk. On GitHub.com, verifying
merges (e.g. squash merges) may require authenticated `gh`. `bs` looks for
a merged PR targeting trunk, then, if absent, the same head across all bases
including former parents. A single same-repository PR must match the exact
local tip with its merge commit in fetched trunk. Ambiguous or unverifiable
results stop sync.

After landing and replay checks, sync saves verified cutoff repairs for
the whole selected stack, even without a replay. When branches land, it
saves surviving repairs together with the tracking changes below.

- **All landed:** Switch to trunk before untracking the stack, even unattended.
  If another worktree holds an up-to-date trunk, remain on the current branch
  instead. A blocked switch stops sync before untracking.
- **Some landed:** Untrack landed layers, attach the first survivors to trunk
  and restack them and their descendants. Return to the starting branch if it
  survived; otherwise switch to trunk. If another worktree holds an up-to-date
  trunk, return to the unchanged starting branch if safe, or stay on the
  checked-out survivor.
- **None landed:** Restack the whole stack only if the root lacks current trunk.

**Local cleanup (default: keep).** After checkout, interactive runs show the
count and names of eligible branches on stderr even with `--quiet`. Answer
`y` or `yes` to delete the batch. Unattended runs keep all branches.

Only newly confirmed landings in this stack qualify, including verified
squash merges. `bs` skips missing, changed, symbolic or newly tracked refs
and branches checked out in any worktree. It rechecks tips before force-deleting
local branches to accommodate squash merges. It never deletes trunk or remote
branches. `bs` reports cancellations and individual deletion failures without
undoing sync. If a deletion fails, cleanup continues with the rest of the batch.

**Recovery.** After a conflict in a partially landed sync, the final `bs continue`
or a successful `bs abort` automatically completes checkout and offers cleanup
once, using the original confirmed tips without fetching or querying GitHub again.
After abort, retry unfinished arms **from trunk** with the printed
`bs restack --stack` commands, even if you deleted the landed branches.

### `submit`

`bs submit [--stack] [--no-verify] [--no-web] [--dry-run]`

Publish one GitHub PR per selected layer, starting at the root. Each PR
targets its parent; the root targets remote trunk. Start on a tracked
non-trunk branch with commits to publish. Finish outstanding Git operations
and restack if a child is missing its non-trunk parent's commits.

| Option | Purpose | Default |
| --- | --- | --- |
| `--stack` | Also publish all descendants of the current branch; takes **no value** | Root through current branch only |
| `--no-verify` | Skip the local `pre-push` hook for every selected branch, including descendants; lease and GitHub checks still apply | Off |
| `--no-web` | Skip opening the browser | Open the last published PR after a successful interactive submit |
| `--dry-run` | Preview pushes and PR actions and check navigation comments using authenticated reads | Publish immediately |

**Access.** Even read-only previews require authenticated `gh` on GitHub.com
and a non-mirror remote with exactly one push URL matching the fetch repository.
Publishing additionally requires Git push access.

**Publication order.** By default, `bs` announces initial checks, reports
each layer's push and PR action, then announces comment updates.
After planning PRs and before the first push, `bs` saves verified cutoff
repairs only for selected layers. These repairs survive a failed push.

1. **For each layer**, push with `--force-with-lease`, `--force-if-includes` and
   `--set-upstream` (`-u`). Each push sets or replaces the upstream with the
   same-named branch on trunk's remote, even when up to date. Then create
   or retarget its PR as needed. New titles use tip commit subjects.
2. **Update navigation comments** in `bs ls` order, children above parents
   with fork connectors. `← current` marks the host PR. Other open PRs can
   appear without being published.
3. **Open the last published PR** in the browser, even if up to date: the
   current branch's PR by default or the last published tip with `--stack`.
   Previews and unattended runs skip this; `--quiet` and redirected stdout
   don't. Browser failures produce a warning with the URL on stderr without
   failing submission.

**Results.** Previews normally name the push remote and list planned actions
per branch, with numbers for existing PRs only. Comment changes don't affect
PR status.

| Status | Meaning |
| --- | --- |
| `created` | New PR |
| `updated` | Local tip differed from the PR head, including after rebase |
| `retargeted` | Base changed; may also be `updated` |
| `up to date` | Head and base unchanged |
| `head unknown` | Head comparison unavailable |

Both modes link PR numbers on supported terminals. Narrow terminals shorten
the preview header and elide long names with `…`, preserving numbers and
statuses. Redirected output keeps full names, with PR URLs on publication
and numbers in previews.

**Partial failure.** Successful pushes and upstream changes stand. Even with
`--quiet`, stderr reports completed PR steps with full names and URLs and
confirmed comment writes. Inspect remote changes, fix the issue and rerun
the same command.

## Preferences

### `config`

```text
bs config education.explain [off|standard|deep]
bs config --unset education.explain
bs config --list
```

Set the default explanation depth for [`bs create`](#create).
`bs config` works outside a repository and uses only
`butter-stacks.explain` in `git config --global`, never repository settings.

- Omit the value to print the effective depth (default: `off`).
- Pass `off`, `standard` or `deep` to replace the saved value.
- `--unset` restores the default and succeeds if the setting is absent.
- `--list` prints `education.explain=<value>` including the default.

`--quiet` hides confirmations, not query results. If the saved value is
invalid, queries fail until you replace or unset it. `bs create` treats an
invalid or unreadable preference as `off`. An explicit explanation option
skips the lookup and doesn't change the saved preference.

## Shell completion

### `completion`

`bs completion [<shell>] [--print]`

With `bs` on `PATH`, choose a shell interactively or specify it directly
(required unattended). Install the loader once, then start a new shell.

`--print` writes the script to stdout without editing configuration.
Redirecting stdout alone still allows interactive selection:

```sh
bs completion --print > completion.sh
```

| `<shell>` | Default installation target |
| --- | --- |
| `bash` | `~/.bashrc` |
| `zsh` | `${ZDOTDIR:-$HOME}/.zshrc` |
| `fish` | `${XDG_CONFIG_HOME:-$HOME/.config}/fish/completions/bs.fish` |
| `powershell` | `$PROFILE.CurrentUserAllHosts` |

PowerShell installation needs `pwsh` 7.3 or newer on `PATH` to find the
profile. Printing the script does not. We recommend PowerShell 7.7+ because
older versions can report an error when no suggestions match.

Alongside commands and options, completion suggests branches by context:

| Command | Branch suggestions |
| --- | --- |
| `parent`, `children`, `info` | Trunk and live tracked branches only after `-b` or `--branch` |
| `switch` | Trunk and live tracked branches; none after `--stack`, `--trunk`, `-t` or a destination |
| `move` | Tracked sources; destinations exclude the source and its descendants |
| `rename` | Current tracked name only, never trunk; `bs rename -- he` completes the literal name `help` |
| `untrack` | Live tracked leaves available here; none after `--missing` |
| `delete` | Live tracked branches available here, including parents but not trunk |

## Upgrade

`bs upgrade [--check] [--version <version>]`

Update the running copy of Butter Stacks to the latest stable GitHub release.
If your version is current or newer, nothing changes. Only `bs upgrade`
checks for releases. It needs `curl` on `PATH`, not Git or a checkout.

| Option | Purpose | Default |
| --- | --- | --- |
| `--check` | Show installed and target versions, even with `--quiet`. A successful lookup exits 0 without downloading the archive or changing files. | Install an available update |
| `--version <version>` | Select an exact stable release (`X.Y.Z` or `vX.Y.Z`), **including a downgrade** | Latest stable, never downgrade |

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

The plan appears on stderr even with `--quiet` or `--yes`. Confirm with `y`
or `yes` (default **No**). `--yes` skips confirmation and is required unattended.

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
