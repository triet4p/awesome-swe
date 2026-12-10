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

## Internal tooling (`cargo xtask`)

The workspace includes an internal tooling binary, run from the repository
root through the `xtask` Cargo alias defined in `.cargo/config.toml` inside
this checkout:

```powershell
cargo xtask
cargo xtask --help
```

The alias applies inside the checkout (from the root or a subdirectory of
the repository); Cargo does not load it from outside the checkout, so run
these commands from the repository root.

With no arguments, or with exactly one `--help` argument, `cargo xtask`
prints usage to stdout, writes nothing to stderr, and exits with code 0.

Any other input — an unknown subcommand or option, extra arguments, or a
release suite such as `release-check` — writes a diagnostic naming the
unsupported input plus usage to stderr, writes nothing to stdout, and exits
with code 2. Release suites are not implemented yet, so for example
`cargo xtask release-check r1` exits with code 2 and does not report success.

## Layout

- `crates/swe-model/` — shared model library crate.
- `crates/swe-cli/` — `aw-swe` binary package (not yet implemented).
- `docs/` — documentation.
- `skills/` — empty placeholder directory.
- `rules/` — empty placeholder directory.
- `fixtures/` — empty placeholder directory.
- `plugins/` — empty placeholder directory.
