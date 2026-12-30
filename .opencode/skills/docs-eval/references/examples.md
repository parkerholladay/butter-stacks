# Editorial examples

Adapted excerpts, not specifications.

## What earns a place?

### `absorb` scope

**Before** — Unlike `modify`, `absorb` rewrites multiple commits. If publishing fails…

**After** — Match staged edits to the commits that last changed those lines
on the current tracked branch or its tracked ancestors, never trunk.
Replay affected descendants across forks.

Recovery: “If updating local branches fails…”

**Why** — Siblings might move. Nothing gets pushed.

### Ignored `PAGER`?

**Before** — Paging reserves one prompt row.

**After** — Replace with:

> First wins: `GIT_PAGER`, global (not repository) `core.pager`, then `PAGER`.
> If the configured pager won't start, `bs` warns and prints directly.
> If it fails later, rerun with `--no-pager`.

**Why** — Counting rows won't reveal overrides or recover output.

### Rename `café`?

**Before** — `create`: Invalid names stop creation. Avoid non-ASCII names.

**After** — Delete both. Lesson limits: `café` is valid, but `--explain`
doesn't support non-ASCII names.

**Why** — Only lesson readers need another name.

### Keep push history?

**Before** — `bs` remembers each branch's last successful push.

**After** — Submission failures: Successful pushes and upstream changes stand.

If a later workflow reconciles divergence: “Compare both histories with the last successful push.”

**Why** — A baseline helps identify local work, not decide what to retry.

## Where does it belong?

### If it's outside quick help, does it belong in the README?

**Before** — New to stacking? Distribute fixes with `bs absorb`.

**After** — In the README quick start: “Practice stacking with `bs guide`
in a separate repository. No GitHub needed.” Leave `absorb` to the
reference. Keep both out of everyday `bs help`.

**Why** — Beginners need somewhere to practice before they have a stack
to fix. They won't need onboarding every day.

### Simpler shell installation?

| Surface | **Before** | **After** |
| --- | --- | --- |
| README | Installation paths | With `bs` on `PATH`, run `bs completion`, choose your shell and restart it. |
| Reference | `bs completion bash --print` | Shell required unattended. `bs completion --print > completion.sh` still allows selection, saving only the script without editing configuration. |
| Help | Required unattended | Choose interactively or specify a shell (required with `--no-interactive` or nonterminal stdin or stderr). |

**Why** — Beginners skip startup files. Only the reference defines
“unattended”; help readers need to predict prompts.

### When is the cutoff visible?

**Before** — Welcome! Cutoff: saved commit. Cleanup: `cd ..`.

**After** — Second review:

> `bs modify` restacked `web` automatically. After `git commit --amend`,
> `web` still builds on the previous `api` commit. That saved cutoff marks
> where `web` branched. Only work after it belongs to `web`, so only the
> display commit needs replaying. Preview with `bs restack --dry-run`.

At completion: “Save work and leave before removing this directory.”

**Why** — The stale child explains why only one commit moves. Cleanup can wait.

### Lessons first?

**Before** — `bs create login --explain`. Staging options below.

**After**

1. README: `bs create login` switches to a child and commits staged changes.
   Nothing staged? No empty commit.
2. Help: Choose at most one staging flag: `-a` (all) or `-u` (tracked).
3. Lessons: Install `bs-education` beside `bs`.
   `bs create login --explain` creates the branch.
   Add `--dry-run` to preview instead.

**Why** — No companion needed to start. Previews protect staged work.

### Why deep mode?

**Before** — `--explain=deep` — More detail.

**After** — `--explain=deep` — Add Git internals and commands to inspect the repository.

Deep lesson: “`git update-ref --stdin` created `refs/heads/login` only
if absent. That's a pointer, not a commit.”

**Why** — Readers can choose inspection without knowing ref transactions.

## How to phrase it?

### Consolidate `create` prompting?

**Before** — `bs` prompts before setup or staging, even with `--dry-run`.
Enter `help` literally.

| Argument | Purpose | Default |
| --- | --- | --- |
| `<branch>` | Name the new local branch | Prompt interactively; required otherwise |

**After**

| Argument | Purpose | Default |
| --- | --- | --- |
| `<branch>` | Name the branch. At the prompt enter `help` literally; on the CLI use `bs create -- help`. | Prompt before setup or staging, even for previews; required unattended |

**Why** — Readers won't type `-- help` into the prompt.

### Cut which browser paragraph?

**Before** — `bs help submit`: “Interactive success opens a PR.”
Then “`--no-web` — Skip opening the browser.” Reference default: Off.

**After** — Merge in help:

```text
--no-web  Skip opening the browser. Successful interactive submits
          open the current branch's PR or, with --stack, the last
          published tip.
```

Reference default: “Open the last published PR after a successful interactive submit.”
Keep publication details: last published tip with `--stack`, even up to date;
`--quiet` and redirected stdout don't suppress opening. Browser failure warns
with the URL on stderr without failing submission. README unchanged.

**Why** — Readers can prevent unwanted tabs and avoid needless retries.

### Where does `sync` leave me?

**Before** — Switch to trunk or back. Review deletions.

**After**

| Landed | `bs sync` |
| --- | --- |
| All | Switches to trunk before untracking. Stays put if another worktree holds up-to-date trunk. |
| Some | Untracks landed layers, attaches the first survivors to trunk and restacks their subtrees. Returns to the starting branch if it survived; otherwise switches to trunk. |
| None | Restacks the whole stack only if the root lacks current trunk. |

**Partial landing exception.** If the starting branch landed and another
worktree holds up-to-date trunk, `bs` returns to the starting branch if
unchanged and safe; otherwise it stays on the checked-out survivor.

**Local cleanup (default: keep).** After checkout, interactive runs offer
to delete eligible landed branches locally. Unattended runs keep them
without prompting.

**Why** — Readers can predict their next checkout without searching **Local cleanup** or **Recovery**.

### Who switches branches?

**Before** — Finish checkout. Local cleanup (default: No).

**After** — After a partially landed sync, the final `bs continue` automatically
completes checkout. Only interactive runs offer local cleanup (default: keep).

**Why** — No manual switch needed; branches survive by default.

### Alias lookup

**Before** — Under `upgrade` alone: Alternate name: `bs update`.

**After** — Move `upgrade` → `update` into the exhaustive reference table,
alphabetized by canonical command. In `bs help co`, keep canonical usage
(`Usage: bs switch [<branch>]`) followed by all aliases (`Aliases: sw, co`).

**Why** — Readers can verify a remembered shortcut or discover every spelling.

### Add parentheses?

**Before** — Both narrow overviews:

```text
Start a stack
  bs create     c
    Add a branch above the current one
  bs track      tr
    Adopt a local branch or repair its
    tracking
```

**After** — No change. Keep workflow groups, primary short aliases, no arguments.

**Why** — Alignment already distinguishes shortcuts from arguments.

## What's missing?

### Who saves repairs?

**Before** — `bs restack` repairs stale cutoffs.

**After** — Previews show proposed repairs without saving them. Branch tip: commit.
Stack tip: branch without children.

| Command | Without preview |
| --- | --- |
| `ls` | Uses verified cutoffs without saving. |
| `track --refresh` | Repairs stale cutoffs on the selected path and its descendants, then records missing or changed tips there even if all cutoffs were valid. Completed cutoff updates stand if saving tips fails. |
| `restack` | Saves selected verified repairs before replay; success fills missing tips even without replay. |
| `sync` | After landing and replay checks, saves verified repairs for the whole selected stack, even without landings or replay. Saves surviving repairs with landing changes. |
| `submit` | After PR planning, `bs` saves selected verified repairs before pushing. They survive failed pushes. |

If verification fails, inspect `bs ls --long`, then preview explicit repairs
with `bs track --refresh --dry-run`.

**Why** — Listing won't change tracking. A failed refresh or submission
can still leave repairs in place.

### Repeat safeguards?

**Before** — `bs help absorb`: Keep authors and messages. Shared restrictions omit `absorb`.

**After** — In help too: “Rewritten commits retain authors and messages but
lose signatures.” Add `absorb` to shared restrictions on replacement refs
and nonempty graft files, including previews.

**Why** — Help readers risk losing signatures; replacement refs prevent even a preview.

### What survives abort?

**Before** — `bs abort` undoes sync.

**After** — Under **Recovery** for partial landings:

> `bs abort` cancels only the current rebase. Confirmed landings stand.
> The final `bs continue` or successful `bs abort` automatically completes
> checkout. Interactive runs offer local cleanup once using the originally
> confirmed tips. Unattended runs keep the branches without prompting.
>
> After abort, retry unfinished arms **from trunk** with the printed
> `bs restack --stack` commands.

**Why** — Recovery can leave you on a survivor, where `--stack` won't work.

### Stale usage?

**Before** — The old diagnostic and test required `bs completion <shell>`.

**After** — `bs completion [<shell>] [--print]`

> Specify bash, zsh, fish or powershell when running non-interactively.
> See `bs help completion`.

Test interactive selection and unattended rejection with optional-shell
usage and actionable advice, not exact prose.

**Why** — Script authors learn what's missing without ruling out interactive selection.

### Follow `guide` setup previews?

**Before** — Nothing created. Run `cd hello-bs`, then `bs init main`.

**After** — Stop at “Would create the practice directory and initialize `main`.
No changes made.”

**Why** — If `cd` fails, `bs init` could change the original checkout.
