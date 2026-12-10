# Changelog

## [Unreleased]

### Added

- Added `aw-swe check --changed <base> [--head <head>] [--json]`, which
  checks the Python files changed between two commits. The built-in
  `SUP-001` rule blocks broad suppressions (such as a bare `# noqa`)
  added or changed in the diff, and a required native Ruff `0.11.13`
  run over the changed files (`F401` and `RUF100`) reports unused
  imports and stale suppressions alongside it. The command exits with
  code `0` when the change passes, `1` when a finding blocks it, and
  `2` when it cannot complete (for example when the pinned Ruff is
  missing or a different version is on `PATH`) or is invoked
  incorrectly.
- Added `cargo xtask release-check pilot`, which builds `aw-swe` from
  the checkout and verifies the tracked `SUP-001` pilot cases from
  real commits against direct native Ruff runs. It exits with code
  `0` only when every case ran and matched.
