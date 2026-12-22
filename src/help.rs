use crate::{CliResult, Diagnostic, warning};
use std::fmt::Write;

pub(super) const ALIASES: [&str; 3] = ["help", "--help", "-h"];
pub(super) const INDEX_TOPICS: [&str; 2] = ["--all", "all"];

const QUICK_REFERENCE: &str = "Usage: bs <COMMAND>

Butter Stacks helps you review and land Git branches one layer at a time.

Start a stack
  bs init [<local-trunk>]      Set the local trunk
  bs create <branch>           Add a branch above the current one
  bs track [<branch>]          Adopt a branch; optionally use --parent <parent>

Explore
  bs ls                        See tracked stacks
  bs trunk                     Print the configured trunk
  bs parent / bs children      Print saved neighbors
  bs info                      Show relationships and branch commits
  bs switch [<branch>]         Pick a tracked branch or trunk by menu or name
  bs switch --trunk            Jump directly to the configured trunk
  bs up / bs down              Switch to a child or parent
  bs top / bs bottom           Jump to a tip or the first branch above trunk

Update and publish
  bs modify                    Amend this branch and restack its descendants
  bs pop                       Remove this tip and keep its work staged
  bs fold                      Join this branch to its parent, keeping commits
  bs squash                    Combine this branch's own commits into one
  bs rename [<new-name>]       Rename this branch and keep its stack links
  bs move [<destination>]      Move a branch and its descendants
  bs reorder                   Edit the order from trunk to this branch
  bs restack                   Rebase branches onto their parents
  bs sync                      Update trunk and restack the selected stack
  bs submit                    Publish GitHub PRs through the current branch

  bs help --all                Browse all commands and global options
  bs help <command>            Read details and examples, e.g. bs help submit";

struct Command {
    name: &'static str,
    arguments: &'static [&'static str],
    purpose: &'static str,
    details: &'static str,
    examples: &'static str,
}

const STACK: &[&str] = &["[--stack <root-branch>]"];
const BRANCH: &[&str] = &["[-b|--branch <branch>]"];
const GROUPS: &[(&str, &[Command])] = &[
    (
        "Start a stack",
        &[
            Command {
                name: "init",
                arguments: &["[<local-trunk>]", "-- <local-trunk>"],
                purpose: "Set the local trunk for this repository.",
                details: "Choose an existing local branch. Omit it to pick in a terminal.
Use -- before a branch named help. An existing trunk cannot be replaced.",
                examples: "bs init main\n  bs init -- help",
            },
            Command {
                name: "create",
                arguments: &[
                    "<branch> [-m <message>] [-a|--all | -u|--update] [--no-verify] [--dry-run]",
                    "[--no-verify] [--dry-run] -- <branch>",
                ],
                purpose: "Create and switch to a child of trunk or a tracked branch.",
                details: "Give a new branch name. Use -- before a branch named help.
Switch to the child before committing staged changes, then track it.
With nothing staged, the child stays at the parent's tip.

  -m <message>      Set the commit message instead of opening an editor.
  -a, --all         Stage all changes, including new files.
  -u, --update      Stage tracked changes only, not new files.
  --no-verify       Skip pre-commit and commit-msg only if creating a commit.
  --dry-run         Preview the branch, staging and commit files without
                    saving setup or changes. No -m, editor or hooks needed.

Without a staging flag, choose in a terminal or keep the current index
when non-interactive. Supply -m to commit with --no-interactive.
Use at most one staging flag.
Combine -a or -u with -m as -am or -um. Put the message in a separate argument.",
                examples: "bs create api --dry-run\n  bs create api -am \"Add API\"\n  bs create web -um \"Update web\"\n  bs create -- help",
            },
            Command {
                name: "track",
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
  --refresh          Repair stale cutoffs on the path to the branch and
                     below it using saved parents. Do not use with --parent.
  --dry-run          Preview parents and cutoffs without saving setup or
                     tracking changes.",
                examples: "bs track api --parent main\n  bs track --refresh api --dry-run",
            },
            Command {
                name: "untrack",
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
                arguments: &["[-l|--long]"],
                purpose: "List tracked stacks as a tree.",
                details:
                    "The default view is compact. --long includes commit details for known ranges.
Missing branches and stale cutoffs produce diagnostics and a nonzero exit.

Listing never changes tracking. Restore missing branches from verified Git
history or, if no live descendants remain, preview cleanup with
bs untrack --missing --dry-run.",
                examples: "bs ls\n  bs ls -l",
            },
            Command {
                name: "trunk",
                arguments: &[],
                purpose: "Print the saved trunk name without switching branches.",
                details: "Works even with detached HEAD or an untracked current branch.
Prints one plain name without checking whether the branch still exists.
Requires initialized stack metadata.",
                examples: "bs trunk",
            },
            Command {
                name: "parent",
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
                arguments: STACK,
                purpose: "Switch to a child of the current branch.",
                details: "Choose at a fork in a terminal. From trunk only, use --stack to name
the child directly.",
                examples: "bs up\n  bs up --stack api",
            },
            Command {
                name: "down",
                arguments: &[],
                purpose: "Switch to the saved parent.",
                details: "Move one level toward trunk. At trunk, stay there.",
                examples: "bs down",
            },
            Command {
                name: "top",
                arguments: STACK,
                purpose: "Follow children to a tip of the stack.",
                details: "Choose at each fork in a terminal. From trunk only, use --stack to
name the first child. Later forks can still require a choice.",
                examples: "bs top\n  bs top --stack api",
            },
            Command {
                name: "bottom",
                arguments: STACK,
                purpose: "Switch to the first branch above trunk.",
                details: "Follow the current branch's parents. From trunk, choose a root at a
fork in a terminal or name it with --stack (trunk only).",
                examples: "bs bottom\n  bs bottom --stack api",
            },
        ],
    ),
    (
        "Update and recover",
        &[
            Command {
                name: "modify",
                arguments: &[
                    "[-c|--commit] [-a|--all | -u|--update] [-m|--message <message> | -n|--no-edit | --edit] [--no-verify] [--dry-run]",
                ],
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
                name: "pop",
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
                name: "fold",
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
                arguments: &["[--stack <root-branch>] [--dry-run]"],
                purpose: "Rebase branches onto their saved parents.",
                details: "Start clean. By default, rebase the path to the current tracked branch
and its descendants. From trunk only, --stack is required and selects
the whole stack rooted at that branch.

  --dry-run  Show replay ranges and parents in order without rebasing
             or updating tracking. Conflicts cannot be predicted.

If a rebase stops, resolve and stage conflicts, then run bs continue.",
                examples: "bs restack --dry-run\n  bs restack --stack api",
            },
            Command {
                name: "sync",
                arguments: &["[--stack <root-branch>] [--dry-run]"],
                purpose: "Update trunk and restack the selected stack.",
                details: "Start clean. Fetch and fast-forward trunk, then refresh its
remote-tracking ref. Stop tracking confirmed landings. After a successful
sync, review eligible local branches and delete them together (default: No).
Keep them without a prompt when non-interactive. Never delete remote branches.
If nothing landed and the root lacks current trunk, restack the whole
stack, including siblings.
From trunk only, --stack is required to select a stack root.

  --dry-run  Fetch into temporary storage and preview trunk, tracking,
             replay and cleanup candidates without prompting or writing
             refs. Verification may require authenticated GitHub CLI reads.",
                examples: "bs sync --dry-run\n  bs sync --stack api",
            },
            Command {
                name: "continue",
                arguments: &[],
                purpose: "Resume a paused rebase after resolving conflicts.",
                details: "For modify, fold, squash, move, reorder, restack or sync, stage the
resolutions with git add first.",
                examples: "git add api.rs\n  bs continue",
            },
            Command {
                name: "abort",
                arguments: &[],
                purpose: "Cancel only the current restack rebase.",
                details: "This does not undo a fold, a modify or squash commit, moved or
reordered links, or completed replays.",
                examples: "bs abort",
            },
        ],
    ),
    (
        "Publish",
        &[Command {
            name: "submit",
            arguments: &["[--stack] [--no-verify] [--dry-run]"],
            purpose: "Push branches and publish GitHub pull requests.",
            details: "By default, publish the path through the current tracked branch.
Authenticate the GitHub CLI (gh) first. bs uses trunk's upstream.
The remote defaults to origin and the base branch to trunk's local name.
Each push uses --set-upstream to set or replace the branch's upstream,
even when up to date. Pushes and tracking changes survive later failures.

  --stack      Include descendants of the current branch.
  --no-verify  Skip the local pre-push hook for each push. Lease and
               GitHub checks still apply.
  --dry-run    Preview with authenticated reads, without pushing or writing.",
            examples: "bs submit --dry-run\n  bs submit --stack",
        }],
    ),
    (
        "Maintenance, shell and help",
        &[
            Command {
                name: "upgrade",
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
                arguments: &["<bash|zsh|fish|powershell> [--print]"],
                purpose: "Install shell completion or print the script.",
                details: "Choose a shell. By default, install a loader in .bashrc, .zshrc,
fish/completions/bs.fish or $PROFILE.CurrentUserAllHosts (PowerShell 7.3+).
Open a new session after installation.

  --print  Write the script to stdout without editing your configuration.",
                examples: "bs completion zsh\n  bs completion bash --print",
            },
            Command {
                name: "help",
                arguments: &["[<command>]", "--all", "all"],
                purpose: "Show the quick reference, a command page or the full index.",
                details: "With no topic, bs help shows the same quick reference as bs.
Use --all or all for the full index. For details on one command,
put help, -h or --help before or after its name.",
                examples: "bs help --all\n  bs help submit\n  bs submit -h",
            },
        ],
    ),
];

fn commands() -> impl Iterator<Item = &'static Command> {
    GROUPS.iter().flat_map(|(_, group)| group.iter())
}

pub(super) fn names() -> impl Iterator<Item = &'static str> {
    commands().map(|command| command.name)
}

fn render_index() -> String {
    let mut index = String::from("Usage: bs <COMMAND>\n\nButter Stacks commands and options");
    for (heading, group) in GROUPS {
        write!(index, "\n\n{heading}").unwrap();
        for command in *group {
            write!(index, "\n  {:12}{}", command.name, command.purpose).unwrap();
            for arguments in command.arguments {
                write!(index, "\n    bs {} {arguments}", command.name).unwrap();
            }
        }
    }
    index.push_str(
        "\n\nGlobal options (once each, before or after the command, before --)
  -q, --quiet       Hide routine success output, not prompts, previews,
                    requested data, warnings or recovery instructions.
  --no-interactive  Skip prompts and the commit editor. Give explicit choices.
  --no-color        Disable bs colors and bold text, including prompt colors.
                    PR links and external programs are unaffected.

Listings, previews, PR results and diagnostics use color on supported
terminals only. Each stream needs a nonempty TERM other than dumb.
A nonempty NO_COLOR disables styling. Prompts use their own defaults;
even an empty NO_COLOR disables prompt colors.

  -h, --help     Same as help, including all and --all
  -V, --version  Show the installed version (bs --version)

Put help, -h or --help before or after a command for details and examples.
Use -- before a literal branch named help with init, create, track, untrack,
switch, rename or move.",
    );
    index
}

fn render_topic(name: &str) -> CliResult<String> {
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
    write!(
        page,
        "\n\n{}\n\n{}\n\nGlobal options: -q, --quiet; --no-interactive; --no-color (see bs help --all).\n\nExamples:\n  {}",
        command.purpose, command.details, command.examples
    )
    .unwrap();
    Ok(page)
}

pub(super) fn render(args: &[String]) -> CliResult<Option<String>> {
    let is_help = |word: &String| ALIASES.contains(&word.as_str());
    let page = match args {
        [] => QUICK_REFERENCE.to_owned(),
        [word] if is_help(word) => QUICK_REFERENCE.to_owned(),
        [prefix, topic] if is_help(prefix) && INDEX_TOPICS.contains(&topic.as_str()) => {
            render_index()
        }
        [command, suffix] if is_help(suffix) && command == "help" => render_topic(command)?,
        [prefix, topic] if is_help(prefix) => render_topic(topic)?,
        [command, suffix] if is_help(suffix) => render_topic(command)?,
        [prefix, ..] if is_help(prefix) => {
            return Err(Diagnostic::usage("bs help [<command> | --all | all]"));
        }
        _ => return Ok(None),
    };
    Ok(Some(page))
}

#[cfg(test)]
mod tests {
    use super::render;

    const TOPICS: [&str; 30] = [
        "init",
        "create",
        "track",
        "untrack",
        "ls",
        "trunk",
        "parent",
        "children",
        "info",
        "switch",
        "up",
        "down",
        "top",
        "bottom",
        "modify",
        "pop",
        "fold",
        "squash",
        "rename",
        "move",
        "reorder",
        "restack",
        "sync",
        "continue",
        "abort",
        "submit",
        "upgrade",
        "uninstall",
        "completion",
        "help",
    ];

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
            "eligible local branches",
            "default: No",
            "non-interactive",
            "cleanup candidates",
        ] {
            assert!(page.contains(text), "{page}");
        }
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
        let full = render(&["help".into(), "--all".into()]).unwrap().unwrap();

        for command in TOPICS {
            let page = render(&["help".into(), command.into()]).unwrap().unwrap();
            let supports_preview = matches!(
                command,
                "create"
                    | "track"
                    | "untrack"
                    | "modify"
                    | "fold"
                    | "pop"
                    | "squash"
                    | "rename"
                    | "move"
                    | "reorder"
                    | "restack"
                    | "sync"
                    | "submit"
            );
            for usage in page.lines().take_while(|line| !line.is_empty()) {
                let usage = usage.trim().trim_start_matches("Usage: ");
                assert_eq!(usage.contains("[--dry-run]"), supports_preview, "{usage}");
                assert!(
                    full.lines().any(|line| line.trim() == usage)
                        || usage == format!("bs {command}")
                );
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
    fn distinguishes_quick_reference_from_both_index_spellings() {
        let quick = render(&[]).unwrap().unwrap();
        let index = render(&["help".into(), "--all".into()]).unwrap().unwrap();

        assert!(quick.contains("\nStart a stack\n"));
        assert!(!quick.contains("Butter Stacks commands and options"));
        assert!(index.contains("Butter Stacks commands and options"));
        for alias in ["help", "--help", "-h"] {
            assert_eq!(render(&[alias.into()]).unwrap().unwrap(), quick);
            for topic in ["all", "--all"] {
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
                "Usage: bs help [<command> | --all | all]"
            );
        }
    }
}
