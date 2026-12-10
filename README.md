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

## Layout

- `crates/swe-model/` — shared model library crate.
