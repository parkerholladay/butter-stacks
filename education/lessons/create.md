Git equivalent from {parent} with the same staging (no need to rerun):

    git switch -c {branch}{commit}

HEAD now points to {branch}. {result}
Git remembers where each branch points, not which branch you built on.
Butter Stacks tracks {parent} as the parent and saves its tip as the cutoff:

    {cutoff}

If the parent moves, Butter Stacks can replay just the commits after that cutoff.
