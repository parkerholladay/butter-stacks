---
id: fixup
description: Use Git fixups and autosquash to revise an earlier layer.
commands: [modify, absorb, restack]
techniques: [commit --fixup, rebase --autosquash, rebase --update-refs]
related: [intro]
---

## start

You're on web when a reviewer asks for sorted search results.
Stay on web and use Git fixups and autosquash to correct api.
These are ordinary Git branches, not tracked by Butter Stacks.
In the practice folder, find web (display) above api (search)
above main. Note the three commit IDs for later.

```sh
git log --oneline --decorate --graph --all
```

Ask Butter Stacks to prepare the sorting change.

```sh
bs guide --next
```

## prepare

Stay on web. The next step adds sorting to the search function in
api.js without staging it. First check the stack and the clean worktree.

```sh
git log --oneline --decorate --graph --all
git status
```

To prepare the edit, run:

```sh
bs guide --next
```

## unstaged

Review the edit on web. Look for `.sort()` after the filter in api.js.

```sh
git diff -- api.js
```

Stage just that file, then check your progress.

```sh
git add api.js
bs guide --next
```

## staged

Check the whole index. Only the sorting change should be staged.

```sh
git diff --cached
```

Target the commit at the tip of api. Git copies its subject into a new
`fixup!` commit on web so autosquash can find the target later. The api
branch won't move yet.

```sh
git commit --fixup=api
bs guide --next
```

## committed

Find the `fixup!` commit above the display commit. Check which other
branches point into the range you're about to rewrite.

```sh
git log --oneline --decorate --graph --all
```

Rebase web from main to include the search commit. `--autosquash`
folds the fixup into its target. `--update-refs` moves api to the
rewritten search commit. It can also move unrelated local branches
pointing at rewritten commits, except those checked out in other
worktrees.

Review the initial todo in this order:

`pick` the search commit
`fixup` the sorting change
`update-ref refs/heads/api` to keep the display out of api
`pick` the display commit

If it matches, save and close the editor to proceed.
If not, cancel: clear the entire initial todo, then save and close.
Closing it unchanged runs the rebase.

```sh
git rebase -i --autosquash --update-refs main
```

Only after the rebase succeeds, check both tips:

```sh
bs guide --next
```

## complete

The fix is on api. You're still on web. Compare the new tips with the
original IDs: main stayed put, api changed and web was replayed on top.
Look for two commits above main, no separate fixup and only web.js in
the difference between api and web.

```sh
git log --oneline --decorate --graph --all
git show api:api.js
git diff --name-only api web
```

Shortcut: Next time, `git rebase -i main` is enough if both
`rebase.autoSquash` and `rebase.updateRefs` are enabled.
The explicit flags work without changing either setting.

Here, `git commit --fixup=api` named the target explicitly. On a stack
tracked by Butter Stacks, you have other options:

On api, `bs modify` amends the tip and restacks its descendants.
From web, `bs absorb --dry-run` previews how staged edits match
commits on web or its tracked ancestors.

If you amend api alone with Git, web still builds on the previous api
tip. You need that cutoff to replay just the display commit. On a
tracked stack, `bs restack` uses the saved cutoff.

Revisit: Run `bs guide fixup` to see this recap at the practice root.
Restart: Leave the folder, move it aside to keep your work, then run
`bs guide fixup` again.
