use crate::{CliResult, Diagnostic, terminal::Color, warning};
use std::{fmt::Write, io::IsTerminal};
use unicode_width::UnicodeWidthStr;

pub(super) const ALIASES: [&str; 3] = ["help", "--help", "-h"];
pub(super) const INDEX_TOPICS: [&str; 3] = ["--all", "-a", "all"];

const COMMAND_ALIASES: &[(&str, &[&str])] = &[
    ("create", &["c"]),
    ("track", &["tr"]),
    ("untrack", &["ut"]),
    ("ls", &["l"]),
    ("switch", &["sw", "co"]),
    ("up", &["u"]),
    ("down", &["d"]),
    ("top", &["t"]),
    ("bottom", &["b"]),
    ("modify", &["m"]),
    ("absorb", &["ab"]),
    ("delete", &["dl"]),
    ("fold", &["f"]),
    ("squash", &["sq"]),
    ("rename", &["rn"]),
    ("move", &["mv"]),
    ("reorder", &["ro"]),
    ("restack", &["r"]),
    ("sync", &["y"]),
    ("continue", &["cn"]),
    ("submit", &["s"]),
    ("upgrade", &["update"]),
];

pub(super) fn resolve_alias(word: &str) -> Option<&'static str> {
    COMMAND_ALIASES
        .iter()
        .find_map(|&(name, aliases)| aliases.contains(&word).then_some(name))
}

fn aliases_for(name: &str) -> &'static [&'static str] {
    COMMAND_ALIASES
        .iter()
        .find_map(|&(command, aliases)| (command == name).then_some(aliases))
        .unwrap_or_default()
}

const INTRO: &str = "Butter Stacks helps you review and land Git branches one layer at a time.";

const EVERYDAY: &[&str] = &[
    "init", "create", "track", "ls", "switch", "up", "down", "modify", "restack", "sync", "submit",
];

struct Command {
    name: &'static str,
    summary: &'static str,
    arguments: &'static [&'static str],
    purpose: &'static str,
    details: &'static str,
    examples: &'static str,
}

const STACK: &[&str] = &["[--stack <root-branch>]"];
const BRANCH: &[&str] = &["[-b|--branch <branch>]"];
const GUIDE: Command = Command {
    name: "guide",
    summary: "Practice stacking in a separate repository",
    arguments: &[
        "[intro | fixup] [--dry-run]",
        "--next [--dry-run]",
        "--list",
    ],
    purpose: "Practice stacking in a separate local repository. No GitHub needed.",
    details: "  intro  Build a stack and compare bs modify with git commit --amend
         followed by bs restack. Bundled and the default.
  fixup  Use Git fixups and autosquash to revise an earlier commit
         without switching branches. Build the matching companion from
         source and place bs-education beside bs:
  https://github.com/parkerholladay/butter-stacks/blob/main/education/README.md

Start either guide anywhere with Git 2.39+. Change to the printed
directory and follow the instructions. Repeat the same launch command
to find that directory or review your progress at its root.

  --list     Browse guides offline without Git or bs-education. Use alone.
  --next     Check progress at the practice root and prepare the next
             edit when ready. Omit the guide name.
  --dry-run  Preview setup or the next step without making changes.
             May come before or after the guide name or --next.",
    examples: "bs guide --list

Start one guide:
  bs guide intro
  bs guide fixup

At its practice root:
  bs guide --next --dry-run
  bs guide --next",
};

const GROUPS: &[(&str, &[Command])] = &[
    (
        "Start a stack",
        &[
            Command {
                name: "init",
                summary: "Set the local trunk",
                arguments: &["[<local-trunk>]", "-- <local-trunk>"],
                purpose: "Set the local trunk for this repository.",
                details: "Choose an existing local branch. Omit it to pick in a terminal.
Use -- before a branch named help. An existing trunk cannot be replaced.",
                examples: "bs init main\n  bs init -- help",
            },
            Command {
                name: "create",
                summary: "Add a branch above the current one",
                arguments: &[
                    "[<branch>] [-m <message>] [-a|--all | -u|--update]
                 [--no-verify] [--dry-run] [--explain[=deep] | --no-explain]",
                    "[--no-verify] [--dry-run]
                 [--explain[=deep] | --no-explain] -- <branch>",
                ],
                purpose: "Create and switch to a child of trunk or a tracked branch.",
                details: "Omit the branch name to enter it at a prompt, even with --dry-run.
Non-interactive use requires a name. On the command line, use --
before a branch named help.
Switch to the child before committing staged changes, then track it.
With nothing staged, the child stays at the parent's tip.

  -m <message>      Set the commit message instead of opening an editor.
  -a, --all         Stage all changes, including new files.
  -u, --update      Stage tracked changes only, not new files.
  --no-verify       Skip pre-commit and commit-msg only if creating a commit.
  --dry-run         Preview the branch, staging and commit files without
                    saving setup or changes. No -m, editor or hooks needed.

Use at most one staging flag. Without one, choose in a terminal if there
are unstaged changes; otherwise keep the current index. Supply -m to commit
with --no-interactive. Combine -a or -u with -m as -am or -um. Put the
message in a separate argument.

Git explanations:
  --explain         Show equivalent Git commands, branch tips and tracking.
  --explain=deep    Add Git internals and commands to inspect the repository.
  --no-explain      Skip the explanation for this invocation.

Explanations require bs-education beside bs. Choose at most one option
to override education.explain (default: off).
Creation still runs unless you pass --dry-run to explain the plan instead.
Explanations appear on stderr after normal output, even with --quiet.
If the explanation is unavailable, bs warns instead. The result and exit status
are unchanged. Don't undo or retry just for the explanation.",
                examples: "bs create api --dry-run\n  bs create api -am \"Add API\"\n  bs create web -um \"Update web\"\n  bs create -- help",
            },
            Command {
                name: "track",
                summary: "Adopt a local branch or repair its tracking",
                arguments: &[
                    "[<branch>] [--parent <parent> ...] [--dry-run]",
                    "--refresh [<branch>] [--dry-run]",
                    "[--dry-run] -- <branch>",
                ],
                purpose: "Adopt a local branch or repair tracked links.",
                details: "Defaults to the current branch. No branches move.
Use -- before a branch named help.
Press Enter to accept the suggested parent or choose another.

  --parent <parent>  Name the immediate parent. Repeat toward trunk to
                     adopt a chain, or give one to correct a tracked link.
                     For adoption, omit to choose in a terminal.
  --refresh          Save current local tips and repair stale cutoffs on
                     the path to the branch and below it using saved parents.
                     Do not use with --parent.
  --dry-run          Preview parents, cutoffs and tip refreshes without saving.

After a Git rewrite, inspect bs ls --long before using --refresh.
On a healthy stack, refresh records tips without changing valid cutoffs.",
                examples: "bs track api --parent main\n  bs track --refresh api --dry-run",
            },
            Command {
                name: "untrack",
                summary: "Stop tracking without deleting branches",
                arguments: &[
                    "[<branch>] [--dry-run]",
                    "--missing [--dry-run]",
                    "[--dry-run] -- <branch>",
                ],
                purpose: "Remove tracking without deleting local branches.",
                details: "Defaults to the current branch. Choose a tracked leaf with no saved
children. Use -- before a branch named help.

  --dry-run  Preview the same selection without writing.
  --missing  Remove all missing local branches from tracking, leaf first.
             Works from any checkout. Live descendants block the batch.

Missing does not mean merged. Restore missing branches from verified Git
history to keep their relationships, or deliberately untrack leaves first.",
                examples: "bs untrack api --dry-run\n  bs untrack -- help\n  bs untrack --missing --dry-run\n  bs untrack --missing",
            },
        ],
    ),
    (
        "Explore",
        &[
            Command {
                name: "ls",
                summary: "See tracked stacks as a tree",
                arguments: &["[-l|--long]"],
                purpose: "List tracked stacks as a tree.",
                details:
                    "The default view is compact. --long includes commit details for known ranges.
Both views use verified rebase cutoffs without changing tracking.

Missing branches and unresolved stale cutoffs produce diagnostics and a
nonzero exit. Restore missing branches from verified Git history or, if no
live descendants remain, preview cleanup with bs untrack --missing --dry-run.",
                examples: "bs ls\n  bs ls -l",
            },
            Command {
                name: "trunk",
                summary: "Print the configured trunk",
                arguments: &[],
                purpose: "Print the saved trunk name without switching branches.",
                details: "Works even with detached HEAD or an untracked current branch.
Prints one plain name without checking whether the branch still exists.
Requires initialized stack metadata.",
                examples: "bs trunk",
            },
            Command {
                name: "parent",
                summary: "Print the saved parent",
                arguments: BRANCH,
                purpose: "Print the saved direct parent without switching branches.",
                details: "Defaults to the current branch. Use -b or --branch with a short name
to select trunk or a tracked branch, including when HEAD is detached.
Prints one plain name, even if missing locally. Trunk prints nothing
and succeeds. An untracked target is an error.",
                examples: "bs parent\n  bs parent -b web",
            },
            Command {
                name: "children",
                summary: "Print the direct children",
                arguments: BRANCH,
                purpose: "Print saved direct children without switching branches.",
                details: "Defaults to the current branch. Use -b or --branch with a short name
to select trunk or a tracked branch, including when HEAD is detached.
Prints one plain name per line in sorted order, even if missing locally.
A leaf prints nothing and succeeds. An untracked target is an error.",
                examples: "bs children\n  bs children --branch api",
            },
            Command {
                name: "info",
                summary: "Show relationships, restack status and commits",
                arguments: BRANCH,
                purpose: "Show saved relationships, restack status and branch commits.",
                details: "Defaults to the current branch. Use -b or --branch with a short name
to select trunk or a tracked branch, including when HEAD is detached.
Compare the parent's tip with the saved cutoff. List commits since that
cutoff in topological order, children before parents. Empty ranges
show (none). Trunk has no range or restack status. An unknown target,
missing branch on the selected path or stale selected cutoff fails
without printing a summary.",
                examples: "bs info\n  bs info --branch api",
            },
            Command {
                name: "switch",
                summary: "Pick a tracked branch or trunk by menu or name",
                arguments: &["[<branch>]", "--stack", "--trunk", "-t", "-- <branch>"],
                purpose: "Switch to a tracked branch or trunk.",
                details: "Type to search all local tracked branches and trunk, or use the arrow
keys. You can start on an untracked branch, but not with detached HEAD.
To skip the menu, give an exact local name or use --trunk. Use -- before help.

  -t, --trunk  Jump to the configured trunk without prompting.
  --stack      Limit the menu to the current branch, its ancestors and
               descendants. From trunk, show all stacks. Requires a tracked
               branch or trunk.

Choose only one of --trunk, --stack or a branch name.",
                examples: "bs switch\n  bs switch --stack\n  bs switch -t\n  bs switch web\n  bs switch -- help",
            },
            Command {
                name: "up",
                summary: "Switch to a child branch",
                arguments: STACK,
                purpose: "Switch to a child of the current branch.",
                details: "Choose at a fork in a terminal. From trunk only, use --stack to name
the child directly.",
                examples: "bs up\n  bs up --stack api",
            },
            Command {
                name: "down",
                summary: "Switch to the parent branch",
                arguments: &[],
                purpose: "Switch to the saved parent.",
                details: "Move one level toward trunk. At trunk, stay there.",
                examples: "bs down",
            },
            Command {
                name: "top",
                summary: "Jump to a tip of the stack",
                arguments: STACK,
                purpose: "Follow children to a tip of the stack.",
                details: "Choose at each fork in a terminal. From trunk only, use --stack to
name the first child. Later forks can still require a choice.",
                examples: "bs top\n  bs top --stack api",
            },
            Command {
                name: "bottom",
                summary: "Jump to the first branch above trunk",
                arguments: STACK,
                purpose: "Switch to the first branch above trunk.",
                details: "Follow the current branch's parents. From trunk, choose a root at a
fork in a terminal or name it with --stack (trunk only).",
                examples: "bs bottom\n  bs bottom --stack api",
            },
        ],
    ),
    (
        "Update a stack",
        &[
            Command {
                name: "modify",
                summary: "Amend this branch and restack its descendants",
                arguments: &["[-c|--commit] [-a|--all | -u|--update]
                 [-m|--message <message> | -n|--no-edit | --edit]
                 [--no-verify] [--dry-run]"],
                purpose: "Amend the current tracked branch and restack only its descendants.",
                details: "Amend the last commit, even for a message-only change. On a branch
with no commits of its own, use --commit. Trunk cannot be modified.

  -c, --commit       Make a new commit instead. Requires staged changes.
  -a, --all          Stage all changes, including new non-ignored files.
  -u, --update       Stage tracked changes only, including deletions.
  -m, --message <message>  Supply the commit message.
  -n, --no-edit      Keep the existing message when amending.
  --edit             Open the Git editor when amending (interactive default).
  --no-verify        Skip pre-commit and commit-msg for this commit only,
                     not hooks during replay.
  --dry-run          Preview staging, commit and replay without writing.
                     No message, editor or hooks needed.

In a terminal, choose staging if needed and use the Git editor by default.
In non-interactive mode, staging defaults to the current index. Supply -m
or, for an amend, -n. Combine short flags with m last and a separate message.

If tracked edits remain, the commit stays but descendant replay stops.
Commit or stash the edits before running bs restack (which includes ancestors).
For rebase conflicts, resolve and stage, then use bs continue, or use
bs abort to cancel only the current rebase.",
                examples: "bs modify --dry-run\n  bs modify -n\n  bs modify -cam \"Add validation\"",
            },
            Command {
                name: "absorb",
                summary: "Fold staged edits into the commits they fix",
                arguments: &["[-a|--all | -u|--update] [-f|--force] [--dry-run]"],
                purpose: "Match staged edits to commits on this tracked branch and its ancestors.",
                details: "Skip ambiguous edits and trunk commits. Rewritten commits retain
authors and messages but lose signatures.
To select hunks, run git add -p first and keep the current index.
With unstaged changes, choose staging in a terminal even for previews.
Otherwise the default is the current index.

  -a, --all     Stage all changes, including new non-ignored files.
  -u, --update  Stage tracked changes, including deletions.
  -f, --force   Skip rewrite confirmation only (default: No).
                Required for non-interactive writes.
  --dry-run     Preview matches, skips and replay without writing.

To include new files, even those already staged, use -a or choose
Stage all changes. This branch must have its own commit to receive them.
They go into its last commit. Unmatched staged edits stay staged.

Replay affected descendants, including forks. A conflict on another arm
leaves that arm in place and keeps successful rewrites. No rebase is
paused. Save remaining edits and run bs restack from the reported branch.",
                examples: "bs absorb --dry-run\n  bs absorb\n  bs absorb -uf",
            },
            Command {
                name: "pop",
                summary: "Remove this tip and keep its work staged",
                arguments: &["[--dry-run]"],
                purpose: "Remove the current tracked leaf and return to its parent.",
                details: "Keep the index and files intact. The entire layer becomes staged
relative to the unchanged parent, including any existing staged edits.
The parent can be trunk. If it moved, run bs restack first.

  --dry-run   Preview the switch, tracking removal and local deletion.

Remote branches and PRs stay unchanged. If HEAD reflog recovery is
uncertain, a warning shows how to recreate the branch before pruning.",
                examples: "bs pop --dry-run\n  bs pop",
            },
            Command {
                name: "delete",
                summary: "Delete a local branch and restack its descendants",
                arguments: &[
                    "[<branch>] [--upstack] [-f|--force] [--dry-run]",
                    "[--upstack] [-f|--force] [--dry-run] -- <branch>",
                ],
                purpose: "Delete a tracked local branch (default: current), never trunk.",
                details: "Move its children to its parent and restack only its descendants.
Return to the starting branch unless deleted, then to the target's parent.
Remote branches and PRs stay unchanged.

  --upstack    Delete all descendants too, across forks, without replay.
  -f, --force  Allow loss of unmerged commits. Other safeguards still apply.
  --dry-run    Preview checkout, tracking, deletion and replay without writes.

Even in previews, each selected tip must equal its saved cutoff or be
reachable from the target's surviving parent or local trunk unless forced.
For conflicts, resolve and stage, then use bs continue. Use bs abort to
cancel only the active rebase, not the deletion or new parent links.

Use bs pop to keep a tip's work staged or bs untrack to keep the branch.",
                examples: "bs delete --dry-run\n  bs delete api --upstack --force --dry-run\n  bs delete -- help",
            },
            Command {
                name: "fold",
                summary: "Join this branch to its parent, keeping commits",
                arguments: &["[-k|--keep] [--dry-run]"],
                purpose: "Combine this branch with its parent and preserve their commits.",
                details: "Advance the parent to this tip and delete the current local branch.
Neither branch can be trunk. If the parent moved, restack first.

  -k, --keep   Keep the current branch and delete its local parent instead.
  --dry-run    Preview the local deletion and replays without writing.

Restack descendants of both branches and finish on the surviving branch.
Remote branches and PRs stay unchanged. For conflicts, resolve and stage,
then use bs continue. Use bs abort to cancel only the active rebase,
not the fold.",
                examples: "bs fold --keep --dry-run\n  bs fold --keep",
            },
            Command {
                name: "squash",
                summary: "Combine this branch's own commits into one",
                arguments: &[
                    "[-m|--message <message> | -n|--no-edit | --edit] [--no-verify] [--dry-run]",
                ],
                purpose: "Combine this branch's own commits into one and restack its descendants.",
                details: "Start on a tracked branch with at least two linear commits of its own.
Keep the oldest commit's author and the final tree. Leave siblings and
the parent unchanged.

  -m, --message <message>  Supply a new message as a separate argument.
  -n, --no-edit            Keep the oldest commit's message.
  --edit                   Edit that message in Git (interactive default).
  --no-verify              Skip pre-commit and commit-msg for the squash
                           commit only, not hooks during replay.
  --dry-run                Preview without writes, hooks or an editor.

Choose at most one message option. In non-interactive mode, supply -m
or -n unless previewing. For conflicts, resolve and stage, then use
bs continue. Use bs abort to cancel only the active rebase, not the squash.",
                examples: "bs squash --dry-run\n  bs squash -m \"Add web interface\"",
            },
            Command {
                name: "rename",
                summary: "Rename this branch and keep its stack links",
                arguments: &[
                    "[<new-name>] [-f|--force] [--dry-run]",
                    "[-f|--force] [--dry-run] -- <new-name>",
                ],
                purpose: "Rename the current tracked branch locally without replaying commits.",
                details: "Trunk cannot be renamed. Give an exact new Git branch name or edit
the current name in a terminal. Use -- before a literal name of help.
The same name does nothing. Child links follow; replay cutoffs stay put.

  -f, --force  Acknowledge a PR last seen open for either name.
               Never overwrite a branch or existing branch settings.
  --dry-run    Preview the rename and stack links without writing.

Git keeps the upstream. Remote branches and PRs do not move. Preview
the next publish with bs submit --dry-run; it may create a PR or update
one for the new name. If Git moves but saving fails, follow the recovery
instructions before continuing.",
                examples: "bs rename api-v2 --dry-run\n  bs rename api-v2\n  bs rename -- help",
            },
            Command {
                name: "move",
                summary: "Move a branch and its descendants",
                arguments: &["[<destination>] [-s|--source <branch>] [--dry-run]"],
                purpose: "Move a tracked branch and its descendants onto a local branch.",
                details: "Start clean. Choose trunk or a tracked branch outside the source subtree.
Omit the destination to pick interactively, or use bs move -- help for
a branch named help. The same parent restacks against its latest local tip.

  -s, --source <branch>  Move this branch instead of the current one.
                         Trunk cannot be moved.
  --dry-run              Preview links, ranges and checkout without saving.
                         Git may still encounter conflicts.

Return to the starting branch after replay. Resolve and stage conflicts,
then run bs continue, or use bs abort to return without undoing the new
parent or completed replays.",
                examples: "bs move\n  bs move main -s web --dry-run\n  bs move --source web main",
            },
            Command {
                name: "reorder",
                summary: "Edit the order from trunk to this branch",
                arguments: &["[--dry-run]"],
                purpose: "Reorder the current tracked path in your Git editor.",
                details: "Start clean, off trunk. Move whole lines, tip first, keeping each branch
once. Clear the list or leave it unchanged to cancel. Side branches keep
their parents. Restack the whole affected stack and finish on the new tip.

  --dry-run  Edit and preview links, ranges and checkout without saving.
             Git may still encounter conflicts during execution.

Both modes need the editor; omit --no-interactive.
Resolve and stage conflicts, then run bs continue. Use bs abort to return
to the starting branch, keeping the new order and completed replays.",
                examples: "bs reorder --dry-run\n  bs reorder",
            },
            Command {
                name: "restack",
                summary: "Rebase branches onto their parents",
                arguments: &["[--stack <root-branch>] [--dry-run]"],
                purpose: "Rebase branches onto their saved parents.",
                details: "Start clean. By default, rebase the path to the current tracked branch
and its descendants. From trunk only, --stack is required and selects
the whole stack rooted at that branch.

  --dry-run  Show cutoff repairs, replay ranges and parents without rebasing
             or updating tracking. Conflicts cannot be predicted.

After git rebase --update-refs, verified cutoff repairs are saved before
replay. Success records missing local tips even on aligned branches.
If verification fails, inspect bs ls --long before using bs track --refresh.

If a rebase stops, resolve and stage conflicts, then run bs continue.",
                examples: "bs restack --dry-run\n  bs restack --stack api",
            },
            Command {
                name: "sync",
                summary: "Update trunk and restack the selected stack",
                arguments: &["[--stack <root-branch>] [--dry-run]"],
                purpose: "Update trunk and restack the selected stack.",
                details: "Start clean. Fetch and fast-forward trunk, untrack landed branches
and restack surviving layers, including sibling branches.
Sync saves verified rebase cutoff repairs even when no replay is needed.

If the starting branch landed, switch to trunk. If another worktree
holds an up-to-date trunk, return to the starting branch if unchanged
and safe; otherwise stay on the current branch.

Review eligible local branches for deletion (default: keep) after sync,
the final bs continue or a successful bs abort. Non-interactive runs
keep them. Remote branches are never deleted.

From trunk only, --stack is required to select a stack root.

  --dry-run  Fetch into temporary storage and preview trunk, checkout, tracking,
             replay and cleanup candidates without prompting or writing
             refs. Verification may require authenticated GitHub CLI reads.",
                examples: "bs sync --dry-run\n  bs sync --stack api",
            },
            Command {
                name: "continue",
                summary: "Resume a rebase after resolving conflicts",
                arguments: &[],
                purpose: "Resume a paused rebase after resolving conflicts.",
                details: "For modify, delete, fold, squash, move, reorder, restack or sync,
stage the resolutions with git add first.

For a partially landed sync, the final bs continue automatically
completes checkout and offers local branch cleanup (default: keep).",
                examples: "git add api.rs\n  bs continue",
            },
            Command {
                name: "abort",
                summary: "Cancel only the current restack rebase",
                arguments: &[],
                purpose: "Cancel only the current restack rebase.",
                details: "This does not undo a deletion, a fold, a modify or squash commit,
saved parent links or completed replays.

For a partially landed sync, bs abort automatically completes checkout
and offers local branch cleanup (default: keep).
Aborting does not undo confirmed landings. Retry unfinished arms
from trunk with the printed bs restack --stack commands.",
                examples: "bs abort",
            },
        ],
    ),
    (
        "Publish",
        &[Command {
            name: "submit",
            summary: "Publish GitHub PRs through the current branch",
            arguments: &["[--stack] [--no-verify] [--no-web] [--dry-run]"],
            purpose: "Push branches and publish GitHub pull requests.",
            details: "By default, publish the path through the current tracked branch.
Authenticate the GitHub CLI (gh) first. bs uses trunk's upstream.
The remote defaults to origin and the base branch to trunk's local name.
bs saves verified cutoff repairs for selected layers before pushing.
Each push uses --set-upstream to set or replace the branch's upstream,
even when up to date. Pushes and tracking changes survive later failures.

  --stack      Include descendants of the current branch.
  --no-verify  Skip the local pre-push hook for each push. Lease and
               GitHub checks still apply.
  --no-web     Skip opening the browser. Successful interactive submits
               open the current branch's PR or, with --stack, the last
               published tip.
  --dry-run    Preview with authenticated reads, without pushing or writing.",
            examples: "bs submit --dry-run\n  bs submit --stack",
        }],
    ),
    (
        "Maintenance, shell and help",
        &[
            Command {
                name: "config",
                summary: "Read or save global Butter Stacks preferences",
                arguments: &[
                    "education.explain [off|standard|deep]",
                    "--unset education.explain",
                    "--list",
                ],
                purpose: "Read or save the default Git explanation depth for bs create.",
                details: "Omit the value to print the current depth. Only the global Git setting
butter-stacks.explain is used. No repository is needed.

  off       Skip explanations (default).
  standard  Show equivalent Git commands, branch tips and tracking.
  deep      Add Git internals and commands to inspect the repository.

Explanations require bs-education beside bs. Override this preference per
invocation with --explain, --explain=deep or --no-explain on bs create.
If the setting is invalid or unreadable, queries fail but bs create treats
it as off.

  --unset  Remove the setting if present, restoring the default.
  --list   Print the effective preference as education.explain=<value>.",
                examples: "bs config education.explain standard\n  bs config education.explain",
            },
            Command {
                name: "upgrade",
                summary: "Update Butter Stacks to the latest stable release",
                arguments: &["[--check] [--version <version>]"],
                purpose: "Update Butter Stacks to the latest stable release.",
                details: "Use curl to check GitHub releases. Only installer-managed copies
can update in place. For package installs, use your package manager.

  --check              Show installed and target versions without installing.
  --version <version>  Choose X.Y.Z or vX.Y.Z, even for a downgrade.",
                examples: "bs upgrade --check\n  bs upgrade\n  bs upgrade --version v1.2.3",
            },
            Command {
                name: "uninstall",
                summary: "Remove the installer-managed copy of Butter Stacks",
                arguments: &["[--yes]"],
                purpose: "Remove the running installer-managed copy of Butter Stacks.",
                details: "Requires a matching .bs-install receipt. Review the plan on stderr
even with --quiet, then confirm (default: No). For package installs,
use your package manager.

Exact completion loaders may be shared; reinstall them for other copies.
Only literal PATH entries for this executable are eligible for removal.
Directories stay on PATH. Git data is untouched.

  --yes  Skip confirmation. Required without a terminal or with --no-interactive.",
                examples: "bs uninstall\n  bs uninstall --yes",
            },
            Command {
                name: "completion",
                summary: "Install shell completion or print the script",
                arguments: &["[<shell>] [--print]"],
                purpose: "Install shell completion or print the script.",
                details: "Choose bash, zsh, fish or powershell. Omit the shell to choose
interactively. A shell is required with --no-interactive or when
stdin or stderr isn't a terminal.

By default, install a loader in .bashrc, .zshrc,
fish/completions/bs.fish or $PROFILE.CurrentUserAllHosts (PowerShell 7.3+).
Open a new session after installation.

  --print  Write the script to stdout without editing your configuration.",
                examples: "bs completion\n  bs completion bash --print",
            },
            Command {
                name: "help",
                summary: "Read usage and examples for a command",
                arguments: &["[<command>]", "--all", "-a", "all"],
                purpose: "Show the quick reference, a command page or the full index.",
                details: "With no topic, bs help shows the same quick reference as bs.
Use --all, -a, or all for the full index. For details on one command,
put help, -h or --help before or after its name or alias.
Long help pages open in your pager in an interactive terminal.",
                examples: "bs help --all\n  bs help submit\n  bs submit -h",
            },
        ],
    ),
];

fn commands() -> impl Iterator<Item = &'static Command> {
    std::iter::once(&GUIDE).chain(GROUPS.iter().flat_map(|(_, group)| group.iter()))
}

pub(super) fn names() -> impl Iterator<Item = &'static str> {
    commands().map(|command| command.name)
}

pub(super) fn completion_names() -> impl Iterator<Item = &'static str> {
    names().chain(
        COMMAND_ALIASES
            .iter()
            .flat_map(|&(_, aliases)| aliases.iter().copied()),
    )
}

fn write_wrapped(out: &mut String, text: &str, indent: usize, width: usize) {
    let mut column = indent;
    for word in text.split_whitespace() {
        let cells = word.width();
        if column > indent {
            if column + 1 + cells > width {
                write!(out, "\n{:indent$}", "").unwrap();
                column = indent;
            } else {
                out.push(' ');
                column += 1;
            }
        }
        out.push_str(word);
        column += cells;
    }
}

fn write_row(out: &mut String, label: &str, description: &str, width: usize) {
    const DESCRIPTION_COLUMN: usize = 21;
    write!(out, "\n  {label}").unwrap();
    let column = 2 + label.width();
    let indent = if width < DESCRIPTION_COLUMN + 40 || column >= DESCRIPTION_COLUMN {
        out.push_str("\n    ");
        4
    } else {
        let gap = DESCRIPTION_COLUMN - column;
        write!(out, "{:gap$}", "").unwrap();
        DESCRIPTION_COLUMN
    };
    write_wrapped(out, description, indent, width);
}

fn stdout_columns() -> Option<u16> {
    std::io::stdout()
        .is_terminal()
        .then(crate::terminal::stdout_size)
        .flatten()
        .map(|(columns, _)| columns)
}

fn layout_width(columns: Option<u16>) -> usize {
    usize::from(columns.filter(|&n| n > 0).unwrap_or(u16::MAX))
}

const FIXUP_REQUIREMENT: &str = "fixup requires bs-education beside bs.";
const FIXUP_SETUP: &str = "See bs help guide for setup.";

pub(super) fn render_guides(color: Color) -> String {
    let width = layout_width(stdout_columns());
    let mut page = color.stdout_logo();
    page.push_str("Usage: bs guide [<topic>]\n\n");
    page.push_str(&color.bold("Available guides"));
    for guide in crate::guide::catalog::GUIDES {
        write_row(&mut page, guide.id, guide.description, width);
    }
    page.push_str("\n\n");
    let availability = format!("Default: intro (bundled). {FIXUP_REQUIREMENT}");
    write_wrapped(&mut page, &availability, 0, width);
    if availability.width() + 1 + FIXUP_SETUP.width() <= width {
        write!(page, " {FIXUP_SETUP}").unwrap();
    } else {
        page.push('\n');
        write_wrapped(&mut page, FIXUP_SETUP, 0, width);
    }
    page
}

fn render_index(show_all: bool, color: Color, columns: Option<u16>) -> String {
    let width = layout_width(columns);
    let mut index = String::from("Usage: bs <COMMAND>\n\n");
    write_wrapped(&mut index, INTRO, 0, width);
    for (heading, group) in GROUPS {
        let visible = group
            .iter()
            .filter(|cmd| show_all || EVERYDAY.contains(&cmd.name));
        for (i, command) in visible.enumerate() {
            if i == 0 {
                write!(index, "\n\n{}", color.bold(heading)).unwrap();
            }
            let mut label = format!("bs {}", command.name);
            if command.name != "upgrade"
                && let Some(alias) = aliases_for(command.name).first()
            {
                label = format!("{label:14}{alias}");
            }
            write_row(&mut index, &label, command.summary, width);
        }
    }
    write!(index, "\n\n{}", color.bold("Learn Git with Butter Stacks")).unwrap();
    write_row(&mut index, "bs guide", GUIDE.summary, width);
    write_row(
        &mut index,
        "bs guide --list",
        "Browse available guides",
        width,
    );
    index.push_str("\n\n  ");
    write_wrapped(
        &mut index,
        "See bs help create for optional Git explanations with --explain.",
        2,
        width,
    );

    let footer: &[(&str, &str)] = if show_all {
        &[
            ("-q, --quiet", "Hide routine success output"),
            (
                "--no-interactive",
                "Skip prompts, the commit editor, paging and the browser",
            ),
            ("--no-color", "Disable colors and bold text"),
            ("--no-pager", "Print help, ls and info without paging"),
            ("-h, --help", "Show help"),
            ("-V, --version", "Print the installed version"),
        ]
    } else {
        &[
            ("bs help --all", "Browse all commands and global options"),
            (
                "bs help <command>",
                "Read usage and examples, e.g. bs help submit",
            ),
        ]
    };
    let heading = if show_all { "Global options" } else { "Help" };
    write!(index, "\n\n{}", color.bold(heading)).unwrap();
    for (label, description) in footer {
        write_row(&mut index, label, description, width);
    }
    index
}

fn render_topic(name: &str) -> CliResult<String> {
    let name = resolve_alias(name).unwrap_or(name);
    let command = commands()
        .find(|command| command.name == name)
        .ok_or_else(|| {
            warning(format!("unknown command `{name}`"))
                .text("; run ")
                .command("bs help --all")
                .text(" for commands")
        })?;
    let mut page = format!("Usage: bs {name}");
    if let Some((first, rest)) = command.arguments.split_first() {
        write!(page, " {first}").unwrap();
        for arguments in rest {
            write!(page, "\n       bs {name} {arguments}").unwrap();
        }
    }
    match aliases_for(name) {
        [] => {}
        [alias] => write!(page, "\n\nAlias: {alias}").unwrap(),
        aliases => write!(page, "\n\nAliases: {}", aliases.join(", ")).unwrap(),
    }
    write!(
        page,
        "\n\n{}\n\n{}\n\nGlobal options (bs help --all):\n  -q, --quiet; --no-interactive; --no-color; --no-pager\n\nExamples:\n  {}",
        command.purpose, command.details, command.examples
    )
    .unwrap();
    for (index, guide) in crate::guide::catalog::GUIDES
        .iter()
        .filter(|guide| guide.commands.contains(&name))
        .enumerate()
    {
        if index == 0 {
            page.push_str("\n\nPractice:");
        }
        write!(page, "\n  {}", guide.listing()).unwrap();
        if guide.id == "fixup" {
            write!(page, "\n    {FIXUP_REQUIREMENT} {FIXUP_SETUP}").unwrap();
        }
    }
    Ok(page)
}

pub(super) fn render(args: &[String], color: Color) -> CliResult<Option<String>> {
    let is_help = |word: &String| ALIASES.contains(&word.as_str());
    let index = |show_all| {
        let mut page = color.stdout_logo();
        page.push_str(&render_index(show_all, color, stdout_columns()));
        page
    };
    let page = match args {
        [] => index(false),
        [word] if is_help(word) => index(false),
        [prefix, topic] if is_help(prefix) && INDEX_TOPICS.contains(&topic.as_str()) => index(true),
        [command, suffix] if is_help(suffix) && command == "help" => render_topic(command)?,
        [prefix, topic] if is_help(prefix) => render_topic(topic)?,
        [command, suffix] if is_help(suffix) => render_topic(command)?,
        [prefix, ..] if is_help(prefix) => {
            return Err(Diagnostic::usage("bs help [<command> | --all | -a | all]"));
        }
        _ => return Ok(None),
    };
    Ok(Some(page))
}

#[cfg(test)]
mod tests {
    fn render(args: &[String]) -> super::CliResult<Option<String>> {
        super::render(args, super::Color(false))
    }

    include!("../scripts/build/commands.rs");

    fn get_help(topic: &str) -> String {
        render(&["help".into(), topic.into()]).unwrap().unwrap()
    }

    #[test]
    fn submit_help_discloses_upstream_replacement_and_partial_effects() {
        let page = get_help("submit");

        assert!(!page.to_ascii_lowercase().contains("cache"), "{page}");
        for text in [
            "--set-upstream",
            "replace",
            "later",
            "without pushing or writing",
        ] {
            assert!(page.contains(text), "{page}");
        }
    }

    #[test]
    fn sync_help_explains_optional_local_cleanup() {
        let page = get_help("sync");

        for text in [
            "switch to trunk",
            "up-to-date trunk",
            "eligible local branches",
            "default: keep",
            "Non-interactive",
            "cleanup candidates",
            "final bs continue",
            "successful bs abort",
        ] {
            assert!(page.contains(text), "{page}");
        }
        for command in ["continue", "abort"] {
            let page = get_help(command);

            for text in [
                "partially landed sync",
                &format!("bs {command} automatically"),
                "checkout",
                "local branch cleanup",
                "default: keep",
            ] {
                assert!(page.contains(text), "{page}");
            }
        }
        let page = get_help("abort");

        for text in [
            "does not undo confirmed landings",
            "from trunk",
            "bs restack --stack",
        ] {
            assert!(page.contains(text), "{page}");
        }
    }

    #[test]
    fn wraps_both_create_usage_forms_within_80_columns() {
        let page = get_help("create");

        let usage = page.split_once("\n\n").unwrap().0;

        assert_eq!(
            usage,
            "Usage: bs create [<branch>] [-m <message>] [-a|--all | -u|--update]
                 [--no-verify] [--dry-run] [--explain[=deep] | --no-explain]
       bs create [--no-verify] [--dry-run]
                 [--explain[=deep] | --no-explain] -- <branch>"
        );
        assert!(usage.lines().all(|line| line.len() <= 80));
    }

    #[test]
    fn create_help_explains_short_cluster_messages() {
        let help = get_help("create");

        assert!(help.contains("Switch to the child before committing"));
        assert!(help.contains("-am \"Add API\""));
        assert!(help.contains("-um"));
        assert!(help.contains("separate argument"));
    }

    #[test]
    fn wraps_modify_usage_within_80_columns() {
        let page = get_help("modify");

        let usage = page.split_once("\n\n").unwrap().0;

        assert_eq!(
            usage,
            "Usage: bs modify [-c|--commit] [-a|--all | -u|--update]
                 [-m|--message <message> | -n|--no-edit | --edit]
                 [--no-verify] [--dry-run]"
        );
        assert!(usage.lines().all(|line| line.len() <= 80));
    }

    #[test]
    fn modify_help_explains_commit_and_replay_choices() {
        let page = get_help("modify");

        for text in [
            "Amend",
            "descendants",
            "--commit",
            "--message",
            "--no-edit",
            "--edit",
            "--all",
            "--update",
            "-cam",
            "non-interactive",
            "bs continue",
            "bs abort",
        ] {
            assert!(page.contains(text), "{text}: {page}");
        }
    }

    #[test]
    fn distinguishes_combining_branches_from_combining_commits() {
        let fold = get_help("fold");
        let squash = get_help("squash");

        for text in ["--keep", "parent", "preserve", "trunk"] {
            assert!(fold.contains(text), "{text}: {fold}");
        }
        for text in [
            "oldest",
            "--message",
            "--no-edit",
            "--edit",
            "non-interactive",
        ] {
            assert!(squash.contains(text), "{text}: {squash}");
        }
        for page in [fold, squash] {
            for text in ["descendants", "bs continue", "bs abort"] {
                assert!(page.contains(text), "{text}: {page}");
            }
        }
    }

    #[test]
    fn explains_switch_picker_filter_and_literal_destination() {
        let page = get_help("switch");

        for text in [
            "bs switch --stack",
            "bs switch --trunk",
            "-t, --trunk",
            "ancestors",
            "descendants",
            "trunk",
            "bs switch -- help",
        ] {
            assert!(page.contains(text), "{page}");
        }
        assert!(!page.contains("--stack <"));
    }

    #[test]
    fn explains_leaf_first_recovery_and_read_only_inspection() {
        let untrack = get_help("untrack");
        let ls = get_help("ls");

        for text in [
            "current branch",
            "leaf",
            "bs untrack --missing --dry-run",
            "bs untrack -- help",
            "Restore",
        ] {
            assert!(untrack.contains(text), "{untrack}");
        }
        assert!(ls.contains("bs untrack --missing --dry-run"));
        assert!(ls.contains("stale"));
    }

    #[test]
    fn lists_preview_only_on_supported_command_forms() {
        for command in TOPICS {
            let page = render(&["help".into(), command.into()]).unwrap().unwrap();
            let supports_preview = matches!(
                command,
                "guide"
                    | "create"
                    | "track"
                    | "untrack"
                    | "modify"
                    | "absorb"
                    | "fold"
                    | "pop"
                    | "delete"
                    | "squash"
                    | "rename"
                    | "move"
                    | "reorder"
                    | "restack"
                    | "sync"
                    | "submit"
            );
            let usage_block = page.split_once("\n\n").unwrap().0;
            let forms = usage_block.strip_prefix("Usage: bs ").unwrap();
            for usage in forms.split("\n       bs ") {
                assert_eq!(
                    usage.contains("[--dry-run]"),
                    supports_preview && usage != "guide --list",
                    "{usage}"
                );
                assert_eq!(usage.split_whitespace().next(), Some(command), "{usage}");
            }
            if supports_preview {
                assert!(page.contains("\n  --dry-run "), "{page}");
            }
        }
    }

    #[test]
    fn routes_every_public_topic_in_both_alias_orders_including_help_itself() {
        assert_eq!(super::names().collect::<Vec<_>>(), TOPICS);
        for topic in TOPICS {
            let expected = render(&["help".into(), topic.into()]).unwrap().unwrap();

            assert!(
                expected.starts_with(&format!("Usage: bs {topic}")),
                "{topic}"
            );
            assert!(expected.contains("\nExamples:\n"), "{topic}");
            for alias in ["help", "--help", "-h"] {
                for words in [[alias, topic], [topic, alias]] {
                    let page = render(&words.map(String::from)).unwrap();

                    assert_eq!(page.as_deref(), Some(expected.as_str()), "{words:?}");
                }
            }
        }
    }

    #[test]
    fn wraps_indexes_without_losing_words_or_changing_the_description_column() {
        for show_all in [false, true] {
            let render = |width| super::render_index(show_all, super::Color(false), width);
            let wide = render(None);

            assert_eq!(wide, render(Some(0)));
            assert_eq!(wide, render(Some(120)));
            assert_eq!(wide, render(Some(80)));
            for width in [1, 40, 60, 61] {
                let page = render(Some(width));

                assert!(page.split_whitespace().eq(wide.split_whitespace()));
                if width >= 40 {
                    assert!(page.lines().all(|line| line.len() <= usize::from(width)));
                }
            }
            let page = render(Some(61));
            let column = page
                .lines()
                .find_map(|line| line.find("Set the local trunk"))
                .unwrap();
            assert!(page.contains(&format!("repair its\n{:column$}tracking", "")));
            assert!(render(Some(60)).contains("  bs init\n    Set the local trunk"));
        }
    }

    #[test]
    fn distinguishes_quick_reference_from_both_index_spellings() {
        let quick = render(&[]).unwrap().unwrap();
        let index = render(&["help".into(), "--all".into()]).unwrap().unwrap();

        assert!(quick.contains("\nStart a stack\n"));
        assert!(!quick.contains("\nGlobal options\n"));
        assert!(index.contains("\nGlobal options\n"));
        for alias in ["help", "--help", "-h"] {
            assert_eq!(render(&[alias.into()]).unwrap().unwrap(), quick);
            for topic in ["all", "--all", "-a"] {
                let page = render(&[alias.into(), topic.into()]).unwrap().unwrap();

                assert_eq!(page, index, "{alias} {topic}");
            }
        }
    }

    #[test]
    fn leaves_literal_branches_values_and_extra_command_arguments_to_dispatch() {
        for words in [
            ["create", "--", "help"],
            ["move", "--", "help"],
            ["rename", "--", "help"],
            ["create", "-m", "help"],
            ["up", "--stack", "help"],
            ["submit", "--stack", "help"],
            ["create", "--help", "name"],
            ["down", "help", "extra"],
        ] {
            let page = render(&words.map(String::from)).unwrap();

            assert_eq!(page, None, "{words:?}");
        }
    }

    #[test]
    fn distinguishes_unknown_topics_from_malformed_help_requests() {
        for (words, topic) in [
            (["help", "missing"], "missing"),
            (["missing", "--help"], "missing"),
            (["help", "-all"], "-all"),
            (["-h", "__complete"], "__complete"),
        ] {
            let error = render(&words.map(String::from)).unwrap_err();

            assert_eq!(
                error.to_string(),
                format!("unknown command `{topic}`; run `bs help --all` for commands")
            );
        }
        for words in [["-h", "ls", "extra"], ["help", "all", "submit"]] {
            let error = render(&words.map(String::from)).unwrap_err();

            assert_eq!(
                error.to_string(),
                "Usage: bs help [<command> | --all | -a | all]"
            );
        }
    }
}
