# awesome-swe

## Prerequisites

Install Rustup, then set up the pinned toolchain from the repository root
(network access may be needed for this one-time setup):

```powershell
rustup toolchain install 1.100.0
rustup component add rustfmt clippy --toolchain 1.100.0
```

The pin in `rust-toolchain.toml` selects Rust `1.100.0` with the `rustfmt`
and `clippy` components. A linker and native build tools suitable for the
host platform must also be available.

## Build and checks

From the repository root:

```powershell
cargo build --workspace
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace --locked --offline
```

After the toolchain is installed, builds and tests can run offline with
`--offline`. No dependencies are required at this stage.

## Command-line binary

The workspace also builds the `aw-swe` binary from the `swe-cli` package:

```powershell
cargo build --package swe-cli --bin aw-swe
cargo run --quiet --package swe-cli --bin aw-swe --
```

Checking is not implemented yet. For every invocation, including with no
arguments, `aw-swe` writes a diagnostic to stderr stating that checking is
not implemented and no verdict was produced, writes nothing to stdout, and
exits with code 2. It does not run any checks.

## Layout

- `crates/swe-model/` — shared model library crate.
- `crates/swe-cli/` — `aw-swe` binary package (not yet implemented).
