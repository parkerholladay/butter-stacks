
On execution, Butter Stacks would use `git update-ref --stdin` to create
the child only if absent, then switch. A branch is a name for a commit;
creating that name doesn't copy files or duplicate history.

Inspect the starting point with `git show-ref --verify {parent_ref}`.
