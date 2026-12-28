# Butter Stacks education companion

`bs-education` renders a lesson from a successful `bs create` result. Build
it separately; installing `bs` doesn't require it, and `bs` doesn't call it
yet. The example uses invented IDs. Run from `education/`:

```sh
cargo fetch --locked
cargo build --locked --offline
./target/debug/bs-education <<'JSON'
{
  "command": "create",
  "depth": "deep",
  "outcome": "committed",
  "parent": "api",
  "branch": "web",
  "parent_oid": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
  "branch_oid": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"
}
JSON
```

For a branch without a commit, set `outcome` to `branch_only` and use the
same ID for both tips. Run `cargo test --locked --offline` for executable
examples, including invalid input.

## Process contract

Pass no arguments. Send one UTF-8 JSON object on stdin, then close it.
The limit is 4096 bytes including whitespace. All seven fields are required
exactly once, all are strings, and no other fields are accepted.

- `command`: `create` only. Supply successful results, never previews.
- `depth`: `standard` explains the Git equivalent, pointers and tracking;
  `deep` adds the guarded creation sequence and read-only inspection commands.
- `parent` and `branch`: distinct short local names, neither a directory
  prefix of the other. Use printable non-space ASCII Git branch names only,
  excluding `@`, `HEAD` and leading dashes. This deliberately supports a
  subset of Git names. Commands quote names for POSIX shells.
- `parent_oid`: the parent's tip at creation (the saved cutoff).
  `branch_oid`: the resulting child tip. Both must be full nonzero lowercase
  hexadecimal Git IDs of the same length (40 for SHA-1 or 64 for SHA-256).
- `outcome`: `branch_only` requires equal IDs; `committed` requires different
  IDs. The caller verifies history; the renderer only checks the supplied facts.

Send only these facts, never raw arguments, messages, credentials or diagnostics.
On success, stdout contains plain text from embedded Markdown and stderr is
empty. Invalid input returns nonzero with a generic diagnostic on stderr and
no lesson. The companion runs no commands, reads no repository, uses no
network and saves no history.
