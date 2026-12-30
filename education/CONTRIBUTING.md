# Contributing to Butter Stacks education

Use the [checkout-pinned Rust toolchain](../CONTRIBUTING.md#local-setup).

## Writing guides

The root build validates every guide and embeds the catalog in `bs`.
It also embeds [intro.md](guides/intro.md) for `bs guide`. Only the
companion embeds the [fixup lesson](guides/fixup.md). Both builds use
the [same step compiler](../scripts/build/steps.rs). Neither binary
reads Markdown at runtime.

- Keep the YAML fields shown in the introduction. Match `id` to the
  filename stem and keep `description` to one nonempty line. Use lowercase,
  hyphen-separated IDs (up to 32 characters) for guides and commands.
  Keep entries unique within each list.
- Map `commands` to canonical help names for core learning goals only.
  List only Git techniques actually taught under `techniques`. Use nonempty
  single-line names such as `commit --amend`. `related` links to other
  implemented guides by ID.
- Use each `## step-id` once. Write plain paragraphs with single backticks
  around command references. Put suggestions in fenced `sh` blocks, one
  command per line. Separate prose paragraphs with a blank line.
  Switching between prose and commands adds a gap automatically.
  For intro edits put the goal before the commands: only the
  goal appears before preparation. For fixup, keep the `prepare` step
  accurate for previews and reviews that leave the files untouched.
- Use `**text**` to draw attention to a warning in prose.
  It appears in yellow when color is enabled, not in bold. Enclose only
  plain text on one line, without padding, nesting or italics.

Rust selects steps, prepares files and checks progress. Displayed commands
never execute automatically. New guides require Rust support.

From the **repo root**, [fetch both crates' dependencies](../CONTRIBUTING.md#education-companion)
before running the focused guide tests offline:

```sh
cargo test --locked --offline --test guide_catalog
cargo test --locked --offline --test cli guide::
cargo test --locked --offline --manifest-path education/Cargo.toml --test guide
```

For `fixup`, also [build and test both binaries together](../CONTRIBUTING.md#education-companion).

## Writing explanations

The `bs-education` companion renders `--explain` lessons. It has its own
`Cargo.toml` and `Cargo.lock`. Run companion commands from **`education/`**.

Start with the outcome. For example, suppose `bs create web` committed
staged work on a new child of `api`. What moved, and what stayed put?

- **Standard:** [create.md](lessons/create.md) shows the Git equivalent.
  In [src/main.rs](src/main.rs), `render_workflow` fills `{branch}` with
  `'web'`, `{commit}` with the commit command and `{result}` with
  [committed.md](lessons/committed.md). Its `{tip}` is the verified child
  commit. Only `web` advanced. Butter Stacks records `api` as the parent
  and saves its starting tip as `{cutoff}` for later replays.
- **Deep:** append [deep.md](lessons/deep.md) to explain how the ref
  transaction created the branch before the commit. Show how to inspect
  `HEAD` and both tips without repeating the operation.

Edit Markdown for wording. Rust embeds it at compile time, so rebuild
after edits (`cargo run` below does this). Change Rust for new placeholders,
lesson selection or validation. `render_workflow` uses separate templates
for previews; `render_stop` combines the confirmed progress with recovery
guidance.

Teach only what the caller confirmed. A staging choice doesn't prove
`git add` ran. A failed commit doesn't prove the child was removed. Point
readers to the original diagnostic before suggesting changes. Keep private
inputs such as messages and filenames out of requests and lessons.

### Rendering a lesson independently

Try the committed example with invented IDs. No Git repository is needed.

```sh
cargo run --locked --quiet -- --render <<'JSON'
{
  "command": "create",
  "depth": "deep",
  "outcome": "committed",
  "staging": "update",
  "staging_result": "live",
  "no_verify": false,
  "parent": "api",
  "branch": "web",
  "parent_oid": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
  "branch_oid": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"
}
JSON
```

Expect a JSON object with a `lesson` string. Change `depth` to `standard`
to compare the shorter explanation. For plain text, use
`cargo run --locked --quiet` with the same heredoc, omitting `staging`,
`staging_result` and `no_verify`. Plain mode accepts only `branch_only`
and `committed`.

### Testing

Choose coverage for the change:

- [tests/create.rs](tests/create.rs): lesson content, quoting, both modes
  and invalid requests.
- [tests/cli/explain.rs](../tests/cli/explain.rs): preferences, facts sent
  by `bs` and missing, invalid or stalled companions.
- [tests/cli.rs](../tests/cli.rs): facts captured when branch creation or
  switching fails.
- [tests/test_education.py](../tests/test_education.py): both real binaries,
  including previews, staged work and recovery diagnostics.

Run the companion CI checks:

```sh
cargo fetch --locked
cargo fmt --all -- --check
cargo clippy --locked --offline --all-targets -- -D warnings
cargo test --locked --offline
```

Then [test both binaries from the repo root](../CONTRIBUTING.md#education-companion).
Read the full lessons at both depths. Check command order, quoted names,
tips and cutoff against the facts. Can you tell what was planned, what
finished and what to inspect before retrying?

## Process contract

### Requests

Send one UTF-8 JSON object on stdin, then close stdin. The limit is 4096
bytes including whitespace. No duplicate keys, nulls or unknown fields.
Never send raw arguments, messages, filenames, URLs, credentials, Git
output or diagnostics.

**Guide (`--guide`):** Send only `{"guide":"fixup","state":"staged"}`,
substituting the current state: `start`, `prepare`, `unstaged`, `staged`,
`committed` or `complete`. The companion selects the corresponding
step. It receives no repository data or paths.

**Create (`--render` or no arguments):**

| Required field | Accepted values |
| --- | --- |
| `command` | `create` |
| `depth` | `standard` or `deep` |
| `outcome` | One of the strings below |
| `staging` (`--render` only) | `keep`, `all` or `update` |
| `no_verify` (`--render` only) | Boolean, relevant only to commits |

All fields except `no_verify` are strings. With no arguments, send only
the common fields and the branch names and IDs for a successful outcome.

### Outcomes

| `outcome` | Confirmed facts | `branch_oid` |
| --- | --- | --- |
| `branch_only` | Tracked child without a commit | Required, equal to `parent_oid` |
| `committed` | Tracked child with a commit | Required, different from `parent_oid` |
| `plan_branch` / `plan_commit` | Preview without / with a planned commit | Omit |
| `failed` / `plan_failed` | Early stop during execution / preview | Omit |
| `publish_failed` | Child creation unconfirmed | Omit |
| `switch_failed` | Child created, verification or switch failed | Omit |
| `commit_failed` | Switched, new commit unverified | Omit |
| `tracking_failed` | Child verified, recording failed | Required |
| `cleanup_failed` | Tracking recorded, temporary cleanup failed | Required |

### Branches and commit IDs

Include `parent`, `branch` and `parent_oid` together. Only `failed` and
`plan_failed` may omit the entire group.

- `parent` and `branch`: distinct short local Git branch names, neither
  a directory prefix of the other. Use printable non-space ASCII only,
  excluding `@`, `HEAD` and leading dashes. Commands quote names for
  POSIX shells.
- `parent_oid`: starting parent tip (the cutoff if tracking succeeds).
  `branch_oid`: verified child tip. Use full, nonzero lowercase hexadecimal
  IDs of the same length (40 for SHA-1 or 64 for SHA-256). The caller
  verifies history; the companion checks only the supplied facts.

### Staging and cleanup

`staging` records the selection, not execution. Send `staging_result` only
for confirmed progress with `all` or `update`, never for previews:

- `live`: `git add` succeeded on the live index, not necessarily changing it.
- `alternate_only`: it succeeded on a temporary index but installation
  wasn't confirmed (`failed` only).
- `alternate_ready`: temporary staging finished with nothing to commit.
  This doesn't prove index bytes were replaced. The renderer rejects
  `commit_failed` and any child tip different from the parent. It accepts
  `failed` here, but `bs` sets `alternate_ready` only just before trying
  to create the child.

Send `cleanup` only for observed child cleanup after `switch_failed` or
`commit_failed`: `removed` for confirmed removal or `incomplete` otherwise.
Omission makes no rollback claim.

### Responses

**Companion:** On success, exit 0 with empty stderr. Write plain text to
stdout in standalone mode. With `--render` or `--guide`, write one JSON object
`{"lesson":"..."}` with no duplicate or extra fields, at most 32 KiB
encoded. Reject invalid input, unsupported arguments or oversized JSON
responses with a nonzero exit, a generic diagnostic on stderr and no lesson.

**Caller:** `bs` runs `bs-education` with a cleared environment
in the executable directory. It discards companion stderr and allows two
seconds for the exchange, including exit. It requires success and a valid
response with nonblank UTF-8 lesson text, LF as the only control character
and no bidirectional controls.

- `--render`: print the explanation or a warning on stderr without changing
  the command result.
- `--guide`: require the lesson before creating the practice repository or
  preparing an edit. Display it on stdout, treating backticks as references,
  `**text**` as attention and two leading spaces as a suggested command.
  Never run lesson text.
