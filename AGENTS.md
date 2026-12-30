# Butter Stacks

Use **Butter Stacks** (never shortened) for the product and `bs` for the CLI
in docs, examples, help, messages and generated content. Build a fast, Git-first
stacking CLI. Local stacks must work with ordinary Git branches and commits,
without GitHub authentication, a paid account or a hosted service. Keep GitHub
integration for PR publishing and verification, not local branch management.

## Start each task with a workflow and an observable result

For example, after a developer amends a parent in Git, restacking should replay
only the child's own commits onto the new parent. Use Graphite and Charcoal as
usability references. If a restriction or guarantee makes common work harder,
name the user problem that justifies it.

- **Trust Git history.** Git is the source of truth. Track the intended parent
  branch separately from the saved cutoff commit that bounds the next replay.
- **Use native Git safeguards.** Add checks only for concrete risks of loss or error.
- **Keep metadata rebuildable** from local branches and explicit user choices.
  Never guess which commits belong to a branch.
- **Support ordinary work.** Edits, builds and plain Git amendments should
  not make a repository unusable.
- **Cooperate with Git.** Respect active operations and branches checked out in
  other worktrees. Don't assume arbitrary concurrent filesystem changes.
- **Preserve work and favor recovery.** Report what completed, where the
  operation stopped and what the user can do next.

## When adding or changing a command, flag or positional argument

Review every surface, but change only those affected. Update docs, suggestions
and tests together. A simpler workflow may need less documentation.

When reviewing user-facing CLI behavior or documentation, use `docs-eval`
if available.

| Surface | Purpose |
| --- | --- |
| [README.md](README.md) | Introduce Butter Stacks, installation, core concepts and everyday workflows. Help newcomers get started; link to the reference for exceptions and detailed recovery. |
| [CLI.md](CLI.md) | Make every command, argument, option, default, restriction and user-visible behavior easy to look up. Include safeguards and recovery steps. |
| `bs help` | Group everyday commands by workflow. Omit specialist commands and argument permutations. |
| `bs help --all` | Expand coverage, not depth. Use the `bs help` layout with one concise entry per public command. |
| `bs help <command>` | Give enough to use the command without opening the reference: usage, options, examples, consequential defaults and non-obvious behavior. |
| `bs completion` | Context-aware, offline completions in every supported shell. See [CONTRIBUTING.md](CONTRIBUTING.md#shell-completion) for the full test run. |

**Make every detail earn its place.** Assume Git and CLI familiarity. Explain
what affects decisions, expectations or recovery. Leave routine validation
and internal mechanics to diagnostics and tests unless users need to plan
for them. Follow comparable commands and reuse established terminology.

- Lead with the workflow, defaults and expected result. Distinguish what
  `bs` does automatically from what the developer must do.
- Show syntax in usage lines. Prefer existing argument and option tables
  for defaults and conditional restrictions. Use labels, lists or decision
  tables when they make alternatives easier to scan.
- Explain shared rules once. Keep exceptions, safeguards and recovery with
  the command responsible. Elsewhere, explain only the consequences that
  matter there. Use `CLI.md` examples only to clarify non-obvious behavior or scope.
- In tutorials and guided output, present steps in execution order. Explain
  why each matters and what to look for. Introduce terms and cleanup
  instructions when they become relevant.

**Review the result, not just the diff.** Read affected sections and rendered
help or lessons in full. Check them against implementation and tests.
Rewrite rather than append; cut misplaced, redundant or obsolete prose
without losing safeguards.

Implementation and passing checks aren't **Done**. The change must be merged
and available to customers.

## Use color to highlight the problem and the next step

- **Choose by recovery, not exit code.** Use yellow for warnings and fixable
  stops (missing branches, stale tracking, conflicts), red for unexpected
  failures or uncertain state. Apply that color only to `bs:` and the problem
  phrase. Keep context, progress, routine success and raw external output plain.
- **Distinguish advice from references.** Use cyan for suggested `bs`, `git`
  and `gh` commands, including arguments. Show failed or referenced commands
  in bold using the terminal's default foreground, not white. Mark commands
  at the source; never infer them from external text.
- **Keep meaning clear without color.** Bold the current branch in its lane
  color and dry-run action labels in the default foreground. Use yellow for
  missing markers and `head unknown`.
- **Check stdout and stderr separately.** Style only supported terminals
  with a nonempty `TERM` other than `dumb`. `--no-color` and nonempty
  `NO_COLOR` disable styling, including bold. Empty `NO_COLOR` disables
  prompt colors only. Keep PR links independent. Never style redirected
  output or completion data. Test terminal and plain output, including
  redirecting just one stream.

## Treat Git subprocesses as expensive

- **Minimize Git calls.** Every Git invocation starts a new process. Prefer
  batch queries over repeated individual lookups, especially inside loops over
  branches, commits or files.
- **Reuse what we already know.** Pass resolved information between helpers
  while it remains valid rather than independently rediscovering it in each
  helper.
- **Respect state changes.** Revalidate when an operation may have invalidated
  earlier observations. Never sacrifice correctness or recovery guarantees for
  performance.
- **Consider scaling.** Ask how many Git calls a workflow requires with 1, 10
  and 100 tracked branches.

## Keep tests fast and representative

- **Test pure logic directly.** Prefer unit tests for parsing, validation,
  planning, formatting and other deterministic behavior that doesn't require
  a Git repository.
- **Use real Git where it matters.** Preserve integration coverage for Git
  behavior, CLI workflows, state changes and recovery.
- **Keep fixtures minimal.** Create only the branches, commits, worktrees and
  remotes required by the behavior under test.
- **Avoid redundant setup.** Prefer lightweight fixture helpers over exercising
  unrelated CLI workflows as prerequisites. Preserve test isolation.
- **Avoid duplicating coverage.** Exercise permutations and edge cases at the
  lowest appropriate test level rather than repeating entire integration
  workflows.

## When a new workflow writes state

Add a per-command `--dry-run` if it stages files, creates or rewrites commits,
creates, moves or deletes branches, changes stack relationships or replay
cutoffs, or updates remote branches or PRs. Exempt `bs init`, branch navigation
and shell completion installation.

Use the same plan for preview and execution. Show changes in order and say
what Git can't verify. Test that both successful and failed previews leave
local and remote state unchanged.

## Education mode (coming soon)

Teach developers the "secret" Git sauce behind `bs` so they understand what it
does on their behalf and can reproduce the underlying Git workflows without
relying on the tool.

- `--explain` would **still execute**. Only in combination with a supported
  `--dry-run` would it explain a plan without writes. Label planned steps
  separately from commands actually run.
- Explain meaningful Git commands in order and why each matters. Label
  alternatives as such. Explain tracking, recovery, cascading across branches
  and PR publishing separately from what Git alone does.
- Teach `rebase.autoSquash` and `rebase.updateRefs` without changing them.
  Preserve the selected replay range and leave unrelated refs untouched
  even with those defaults enabled.
- Keep explanations opt-in and on stderr. Redact sensitive arguments, omit
  routine plumbing and add no Git calls or changes to the operation.

Source: [Butter Stacks project brief](https://linear.app/hollacraft/project/butter-stacks-0c24a2b65140).
