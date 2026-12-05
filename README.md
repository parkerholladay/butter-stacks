# Butter Stacks

## Developer setup

1. Install [`rustup`](https://rustup.rs) - 1.28.2 or newer
1. Run `rustup toolchain install --no-self-update`
1. Run `./scripts/setup.sh`

The toolchain pin includes `rustfmt` and `clippy`. Setup verifies the Rustup
capability and checkout-selected toolchain without implicitly installing a
toolchain, then configures Git hooks to run formatting, Clippy, and tests
before each commit.

## Installing

Download the prebuilt archive for your system from
[GitHub Releases](https://github.com/parkerholladay/butter-stacks/releases):

- Linux x86-64: `x86_64-unknown-linux-musl.tar.gz`
- Apple Silicon macOS: `aarch64-apple-darwin.tar.gz`
- Windows x86-64: `x86_64-pc-windows-msvc.zip`

Verify the archive against `SHA256SUMS`, extract it, and copy `butter` (or
`butter.exe` on Windows) to a directory on your `PATH`. Verify the installation
with `butter --version`. Git is still required for commands that operate on a
Git repository.

Alternatively, install a published version from its Git tag with Cargo:

```sh
cargo install --locked --git https://github.com/parkerholladay/butter-stacks --tag v0.1.0 butter
```

## License

Butter is licensed under the [Mozilla Public License 2.0](LICENSE).
