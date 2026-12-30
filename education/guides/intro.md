---
id: intro
description: Build a stack and revise an earlier layer.
commands: [create, modify, restack]
techniques: [staging, commit --amend]
related: []
---

## welcome

Hello, world! Welcome to Butter Stacks.

## resume

`bs guide` can find this folder again. Enter it now:

## return

Continue inside this folder.

## init

Build catalog search in two layers: the search function on api and a
display on web. Set main as the trunk first.

```sh
bs init main
```

## search

Add search on api above main. The -a flag stages everything, so check
that only api.js appears before creating the branch.

```sh
git status
bs create api -am "Search the catalog"
```

## web

Add the display as a child of api. Check that only web.js is new.
Look for ◉ web (current) above api above main, then go down to review api.

```sh
git status
bs create web -am "Show search results"
bs ls
bs down
```

## down

Find ◉ web above its parent api above main. Go down to review api.

```sh
bs ls
bs down
```

## switch

Return to the lesson branch.

## sort

Review 1: sort the results. The -u flag stages tracked changes and -n
keeps the commit message. `bs modify` amends api and restacks web for you.
You'll return to api. Look for web above the revised api.

```sh
git diff HEAD -- api.js
bs modify -u -n
bs ls --long
```

## empty

Review 2: ignore empty queries. This time, amend api with Git alone.
The amendment replaces the api commit. The display commit on web
still builds on the previous api commit.

```sh
git diff HEAD -- api.js
git add api.js
git commit --amend --no-edit
```

## restack

Look for web **(needs restack)** in `bs ls`, then find web in the preview.
The saved cutoff is the previous api commit. Only the work after it
belongs to web.
Then run `bs restack` to rebase web onto the new api, replaying only
the display commit. Switch to web to see the result.

```sh
bs ls
bs restack --dry-run
bs restack
bs up
```

## up

The child is aligned. Go up to see both fixes on web.

```sh
bs up
```

## next

```sh
bs guide --next
```

## complete

Both fixes reached web with one display commit.
Use `bs modify` to amend a layer and restack its children together.
After `git commit --amend`, use `bs restack` to bring them up to date.
Look for web above api without the **(needs restack)** marker.
Only the display commit belongs to web.

```sh
bs ls --long
```

In a configured GitHub project, `bs submit` from web would publish two PRs:
api → main, then web → api. From api it excludes web unless you use --stack.
Even `bs submit --dry-run` needs authenticated gh and a remote.
Here, read about publishing without contacting GitHub:

```sh
bs help submit
```

Save any work you want to keep. When you're finished, run `cd ..`,
then remove the `hello-bs` directory.
