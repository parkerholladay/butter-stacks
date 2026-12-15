# Contributing

## Local setup

1. Install [`rustup`](https://rustup.rs) 1.28.2 or newer.
2. Install the checkout-pinned toolchain with `rustup toolchain install --no-self-update`.
3. Initialize local checks with `./scripts/setup.sh`.

Before offline checks, run `cargo fetch --locked`.

### Shell completion

With Bash, Zsh, Fish and PowerShell 7.3+ (`pwsh`) installed, run the full
completion tests with
`cargo test --locked --offline --test cli completion -- --include-ignored`.

Use completions with locally built `bs` by running the following in the repo root:

```sh
cargo build
export PATH="$PWD/target/debug:$PATH"
source <(bs completion bash --print)
```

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

## Preparing a release

1. Install `release-plz` 0.4.3
1. From a clean local `main`, run `git pull --ff-only --tags origin main`
1. Run `./scripts/prepare-release.sh`
   1. Review the local commit:
      1. Manifest,
      1. Lockfile
      1. Changelog
   1. Keep the release entry directly below `Unreleased`
1. Preparation is local. On the generated `release-plz-v<version>` branch,
   run `bs init main` only if tracking is not initialized. Then run the
   printed commands, reviewing the dry run before submitting:

   ```sh
   bs track --parent main
   bs submit --dry-run
   bs submit
   ```

1. Verify the PR targets `main` and uses the printed commit subject
   `chore(release): v<version>` as its title. Keep only one release PR open
   at a time, with one commit. Follow the squash-merge and CI rules above.

GitHub Actions tests the Linux, macOS, and Windows archives before publishing.
Don't edit the tag or draft while CI runs.

### Recovery

- **When to rerun:** The publisher briefly retries reads if a new draft isn't
  visible by ID or in the release list. If verification stops, inspect both
  views read-only. Use **Re-run all jobs** only if neither a tag nor a release
  exists, or the tag resolves to the tested commit and both views show the
  same unique empty draft with the expected tag, name and changelog notes.
- **When to stop:** If a tag has no release, a draft has assets, or publishing
  is uncertain, ambiguous or inconsistent, don't retry. The owner must use
  read-only GitHub views to verify
  the tag target, release visibility and notes, and all asset digests against
  the tested commit and archives. Never move a tag or publish an incomplete or
  unverified release.
