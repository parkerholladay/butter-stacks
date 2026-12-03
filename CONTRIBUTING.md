# Contributing

## Pull requests and commits

Pull requests targeting `main` must pass the required **Conventional PR title**
and **Rust checks** CI checks. Use a Conventional Commit title, for example:

- `feat: add stack list`
- `fix(cli): handle missing repo`
- `feat(cli)!: change sync defaults` for a breaking change

Squash-merge pull requests into `main`. Use the pull request title as the squash
commit subject. Repository administrators: enable only squash merging, set
**Pull request title** as the default squash commit message, and require both
**Conventional PR title** and **Rust checks** status checks for `main`.

Do not override the squash subject with a non-conventional subject: the pull
request title check validates the title, not an edited final squash subject.

## Local checks

Initialize the checkout's pre-commit checks with:

```sh
./scripts/setup.sh
```

The tracked hook runs formatting, Clippy, and tests before each commit. It
configures this checkout only; it does not install tools or change global Git
settings.
