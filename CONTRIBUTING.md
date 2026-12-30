# Contributing

## Local setup

1. Install [`rustup`](https://rustup.rs) 1.28.2 or newer.
2. Install the checkout-pinned toolchain with `rustup toolchain install --no-self-update`.
3. Initialize local checks with `./scripts/setup.sh`.

Before offline checks, run `cargo fetch --locked`.

### Adding and running Rust tests

Test parsing, validation and planning cases in unit tests beside the code.
Use real Git for representative CLI workflows. Test no-write and recovery
guarantees independently: check what stayed unchanged or where work resumed.

Start in [tests/cli.rs](tests/cli.rs) and follow the command module.
Keep scenario-specific helpers there. The first [switch test](tests/cli/switch.rs)
uses the shared [harness](tests/cli/harness.rs): `setup()` initializes a repo
with an isolated home and Git configuration, `add_layer` creates and tracks
each branch, then the test runs `bs switch` and checks the current branch.

- Build only the history you need. Use Git for prerequisite commits and
  `bs` for tracking. For an existing chain, use one command like
  `bs track leaf --parent middle --parent trunk`. Exercise the actual command
  under test.
- `bs` expects success and returns stdout. `reject` expects failure and
  returns stderr. `reject_without_changes` also compares local navigation
  snapshots. They record untracked paths, not their contents or ignored
  files. Check those and remote state separately when relevant.
- On Unix, use `install_executable` for fixture scripts to avoid sharing an
  open writer with concurrent tests. [Submit tests](tests/cli/submit.rs)
  build the test-only Rust `gh` on demand through Cargo. Pseudo-terminal
  tests need `python3` on `PATH`.

From the repo root, run a focused unit test, a command module or the default
suite. See [Shell completion](#shell-completion) for opt-in tests.

```sh
cargo test --locked --offline --bin bs has_unique_mapping
cargo test --locked --offline --test cli restack::
cargo test --locked --offline
```

### Shell completion

Use Bash, Zsh, Fish and PowerShell 7.7+ (`pwsh`) for the full completion
suite. Installation still supports PowerShell 7.3+, but older versions can
[throw when no suggestions match](https://github.com/PowerShell/PowerShell/pull/27398).

```sh
cargo test --locked --offline --test cli completion -- --include-ignored
```

On Linux with `/bin/bash`, GNU coreutils, GNU tar and `flock`, you can prepare
the full suite without changing your profile or installing system packages:

```sh
shell_bin=$(./scripts/setup-test-shells.sh) &&
  PATH="$shell_bin:$PATH" POWERSHELL_TELEMETRY_OPTOUT=1 \
  cargo test --locked --offline --test cli completion -- --include-ignored
```

The helper probes Fish, Zsh with `zpty` and PowerShell in an isolated home.
It prints one private directory containing only the missing or incompatible
shells. If all are installed, it needs no APT or network access.

On **Ubuntu 22.04 amd64 only**, the fallback uses `apt-get download` and
`dpkg-deb` with already configured, authenticated APT sources and current
package lists. It checks package identity and SHA256 before extraction.
The pins are Jammy Fish `3.3.1+ds-3` (Universe, no Ubuntu Pro credentials),
Zsh `5.8.1-1` and Microsoft PowerShell `7.7.1-1.deb`. Runtime libraries must
already be present. If unavailable, put compatible shells on `PATH` instead.

The test-only cache is `${XDG_CACHE_HOME:-$HOME/.cache}/butter-stacks/test-shells`.
Use a user-owned absolute cache path without symlinks, colons or control
characters. The helper checks cached contents before reuse. To rebuild, move
the cache aside when no tests are running and rerun the helper. Setup errors
go to stderr and return nonzero. Neither setup nor downloads run in `cargo test`.

Use completions with locally built `bs` by running the following in the repo root:

```sh
cargo build
export PATH="$PWD/target/debug:$PATH"
source <(bs completion bash --print)
```

### Practice guides

See [Writing guides](education/CONTRIBUTING.md#writing-guides) for the
lesson format and focused tests. For `fixup`, also test both binaries
together as described below.

### Education companion

For `--explain` changes, start with [Writing explanations](education/CONTRIBUTING.md#writing-explanations)
and the [companion tests](education/CONTRIBUTING.md#testing).
To check `bs` and `bs-education` together, use Python 3.11+ and the pinned
Rust toolchain. From the repo root, fetch both crates' dependencies:

```sh
cargo fetch --locked
cargo fetch --locked --manifest-path education/Cargo.toml
```

On Unix, run the focused CLI explanation tests:

```sh
cargo test --locked --offline --test cli explain
```

On all platforms, keep the default target directories. The Python suite
copies both binaries from `target/debug` and `education/target/debug`
into a temporary directory.

```sh
cargo build --locked --offline
cargo build --locked --offline --manifest-path education/Cargo.toml
python3 -B -m unittest discover -s tests -p test_education.py -v
```

### Installer, upgrade, uninstall and release tests

From the repo root with Python 3.11+ and the pinned Rust toolchain, run:

```sh
python3 -B -m unittest discover -s tests -p test_installer.py -v
cargo build --locked --offline
python3 -B -m unittest discover -s tests -p test_upgrade.py -v
python3 -B -m unittest discover -s tests -p test_uninstall.py -v
python3 -B -m unittest discover -s tests -p test_release_publisher.py -v
```

On Windows, use `python` instead of `python3`. The installer tests run
`powershell.exe` (Windows PowerShell 5.1) on Windows and `sh` on Linux and
macOS. They serve releases on loopback and install into temporary homes.
Upgrade tests run a temporary copy of the debug build with a simulated `curl`.
Uninstall tests use disposable installations and isolated shell settings.
Set `ARCHIVE` to test a native release archive instead of the installer fixture
or debug build. Publisher tests simulate GitHub without publishing.

## Install options

The [one-liners](README.md#installing) run scripts from the latest
[GitHub release](https://github.com/parkerholladay/butter-stacks/releases). To
review first, download `install.sh` or `install.ps1`. Both check `SHA256SUMS`
and the binary version before updating.

- Linux and macOS: `sh`, `curl`, `tar` and either `sha256sum` or `shasum`.
  Default directory: `$HOME/.local/bin`.
- Windows: Use PowerShell (`pwsh`) or Windows PowerShell 5.1. The latter
  requires .NET Framework 4.7.2+ to read ZIP entry attributes.
  Default directory: `%LOCALAPPDATA%\Butter Stacks\bin`.

Use any of these options with the downloaded script. Replace `1.2.3` with
a published version or omit the version option for the latest release.

```sh
sh install.sh --version 1.2.3 --install-dir "$HOME/tools" --non-interactive
```

```powershell
.\install.ps1 -Version 1.2.3 -InstallDir "$HOME\tools" -NonInteractive
```

Keep `.bs-install` beside `bs` for [`bs upgrade`](CLI.md#upgrade),
[`bs uninstall`](CLI.md#uninstall) or updates via the installer. Replacing an
unmanaged or modified binary requires confirmation, as does updating `PATH`.
Unattended installs won't do either. Choose a different directory to avoid
conflicts and add it to `PATH` yourself.

After a `PATH` change, open a new terminal. On Windows you may need to sign
out and back in. If `bs --version` shows the wrong version, check `command -v bs`
or `Get-Command bs` and put the install directory first on `PATH`.

**Manual download:** Verify your release archive against `SHA256SUMS`, extract
it and copy `bs` (`bs.exe` on Windows) to a directory on `PATH`.

**Cargo:** Set `TAG` to a published release tag, then run:

```sh
cargo install --locked --git https://github.com/parkerholladay/butter-stacks --tag "$TAG" butter-stacks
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

GitHub Actions passes each packaged archive to the installer, upgrade and
uninstall tests via `ARCHIVE` before upload. Relevant PRs run Linux (x86-64
and ARM64) and Windows x86-64; release builds also run Apple Silicon macOS.
Linux runs the publisher tests. The publisher includes `install.sh` and
`install.ps1` from the tested commit alongside the four archives and lists
all six files in `SHA256SUMS`. Don't edit the tag or
draft while CI runs.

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
