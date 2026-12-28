
How Butter Stacks actually created the branch
--------------------------------------------

Instead of `git switch -c`, Butter Stacks used `git update-ref --stdin`
to create the child at the cutoff only if the ref didn't already exist.
It rechecked HEAD and the parent tip before committing the ref transaction,
then switched to the child. Committing a ref transaction publishes a pointer;
it doesn't make a Git commit.

Inspect it yourself
-------------------

    git symbolic-ref HEAD
    git show-ref --verify {parent_ref} {branch_ref}

The first command names the checked-out branch. The second shows the current
parent and child tips, in that order. Compare them with the saved cutoff.
