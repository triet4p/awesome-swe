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

### Pinned Ruff (needed to run checks)

`aw-swe check` and the pilot gate run Ruff natively, and only Ruff
`0.11.13` is accepted. Install exactly that version into an environment
you control (for example a Python virtual environment), and put the
directory containing the `ruff` executable (`ruff.exe` on Windows) on
`PATH` for the session. Python is only needed to install Ruff this way;
it is not used at lint time.

```powershell
python -m venv .tmp/ruff-pilot
& ./.tmp/ruff-pilot/Scripts/python.exe -m pip install "ruff==0.11.13"
$env:PATH = "$(Resolve-Path .tmp/ruff-pilot/Scripts);$env:PATH"
ruff --version
```

The last command must print `ruff 0.11.13` in the same session that
runs the check. On Unix, use the environment's `bin` directory instead
of `Scripts`, with your shell's `PATH` syntax. The virtual-environment
path above is only an example: any directory you control works, as long
as it provides `ruff` `0.11.13` on `PATH`.

If a check exits with code `2` and the report shows the Ruff run as
`missing_tool` (no executable was found on `PATH`) or
`version_mismatch` (the `ruff` first on `PATH` is not `0.11.13`), fix
the install/`PATH` and re-run rather than looking for another copy:
`aw-swe` uses the `ruff` found on `PATH`, and does not install Ruff or
fall back to a different version. Make sure the directory holding
`ruff` `0.11.13` comes before any other Ruff on `PATH`, confirm with
`ruff --version`, and re-run.

## Build and checks

From the repository root:

```powershell
cargo build --workspace
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace --locked --offline
```

After the toolchain is installed, builds and tests can run offline with
`--offline`. Running `aw-swe check` or the pilot gate additionally
requires Git and the pinned Ruff above on `PATH`.

## Command-line binary (`aw-swe check`)

The workspace builds the `aw-swe` binary from the `swe-cli` package:

```powershell
cargo build --package swe-cli --bin aw-swe
cargo run --quiet --package swe-cli --bin aw-swe -- check --changed <base> --json
```

Usage: `aw-swe check --changed <base> [--head <head>] [--json]`. Run it
from inside the Git repository you want to check. `--changed <base>` is
a required commit ref and `--head <head>` defaults to `HEAD`. Both refs
are resolved to commits and the two trees are compared directly; there
is no implicit merge-base, so pass the ref you want as the base if you
need merge-base semantics. Only committed history between the two
commits is checked — staged, unstaged, and untracked worktree changes
are not included.

The check covers the regular Python files changed between the two
commits. The built-in pilot rule `SUP-001` (`rules/SUP-001.toml`)
blocks broad Python lint suppressions added or changed in the diff: a
bare `# noqa` with no rule codes, wildcard forms such as
`# noqa: ALL`, and file-wide forms including `# ruff: noqa` and
`# flake8: noqa`. Its message asks you to remove the underlying cause
or narrow the suppression to specific rule codes on that line. A
suppression that names specific codes, such as `# noqa: F401`, is not
blocked by `SUP-001` itself.

Once a lintable snapshot exists, the required Ruff run always
executes, even when `SUP-001` already found blockers. It runs the
pinned Ruff over the head version of the changed Python files with
`--select F401,RUF100`, targeting Python 3.10 and isolated from
repository configuration, so an unused import or a suppression that
Ruff itself rejects as stale is reported as a native finding alongside
any `SUP-001` finding. Nothing outside the changed Python files is
linted, and `check` does not modify the checked worktree. This pilot
covers only that suppression rule and the Ruff run described here.

By default the report is plain text: the verdict, the resolved base
and head commits, each finding (`path:line:column`, severity, rule,
message), and each tool run (status, whether it is required, its
rules and targets, and its version and native exit code when observed).
With `--json` it prints one JSON object with `verdict`, `base`, `head`,
`findings[]`, and `runs[]` instead. Invalid usage prints a diagnostic
and the usage line to stderr, writes no report, and exits with code 2.

Exit statuses:

- `0` — pass: every required run completed and nothing blocked the change.
- `1` — blocked: every required run completed, but a finding blocks the change (a `SUP-001` finding and/or a native Ruff diagnostic such as `F401` or `RUF100`).
- `2` — incomplete: the check could not complete, for example because Ruff is missing or is not `0.11.13`, a ref cannot be resolved, no changed Python files were found, or the snapshot could not be read. The report records the reason and never reports a pass. Invalid usage also exits `2`, as described above.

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

`cargo xtask release-check pilot` runs the pilot suite. It builds
`aw-swe` from this checkout, creates real commits in a scratch
repository from the tracked `fixtures/SUP-001/` cases, runs
`aw-swe check` on each case, and compares every report against a
direct native Ruff invocation on the same commits. It exits with code
`0` only when every case ran and matched; a failed case, a missing
precondition such as Git or the pinned Ruff, or another infrastructure
failure exits non-zero and is reported, never skipped. Run it from the
repository root with the pinned Ruff on `PATH`:

```powershell
cargo xtask release-check pilot
```

Any other input — an unknown subcommand or suite (for example
`cargo xtask release-check r1`), or extra arguments — writes a
diagnostic naming the unsupported input plus usage to stderr, writes
nothing to stdout, and exits with code 2. It does not report success.

## Layout

- `crates/swe-cli/` — `aw-swe` binary package (`aw-swe check`).
- `crates/` — the other workspace crates behind the check: the Git changed-set, the built-in suppression predicate, the pinned-Ruff adapter, and the report model and formatters.
- `xtask/` — internal tooling binary (`cargo xtask release-check pilot`).
- `rules/SUP-001.toml` — the pilot suppression rule embedded by the built-in check.
- `fixtures/SUP-001/` — tracked pilot cases that the release-check suite turns into real commits.
- `docs/` — documentation.
- `skills/` — empty placeholder directory.
- `plugins/` — empty placeholder directory.
