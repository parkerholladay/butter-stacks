# Butter Stacks

## Developer setup

1. Install [`rustup`](https://rustup.rs) - 1.28.2 or newer
1. Run `rustup toolchain install --no-self-update`
1. Run `./scripts/setup.sh`

The toolchain pin includes `rustfmt` and `clippy`. Setup verifies the Rustup
capability and checkout-selected toolchain without implicitly installing a
toolchain, then configures Git hooks to run formatting, Clippy, and tests
before each commit.

## License

Butter is licensed under the [Mozilla Public License 2.0](LICENSE).
