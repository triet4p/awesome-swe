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
- Added `aw-swe doctor --exceptions <file> --exceptions-ref <ref>`,
  which validates exception grants in a caller-chosen snapshot as
  data only: grant shape, active-rule/approval/target references,
  and expiry are checked per record (`invalid-grant-shape`,
  `invalid-grant-reference`, `stale-grant`, exit `1`), valid data
  earns a `grant-data-valid` note, and an unresolvable snapshot
  exits `2`. Doctor now also replays the new active `SUP-002`
  grant-data rule from its red/green fixtures. Valid grant data is
  never a disposition: it does not accept the grant, suppress a
  finding, or change `check` results or counters.
- Added the active `CFG-002` pin rule and the single Ruff pin in
  `tools/ruff.lock`, which the adapter reads as `RUFF_VERSION`. The
  existing required Ruff run is now attributed to `CFG-002`: when
  the Ruff first on `PATH` probes as a different version, the
  report carries a `CFG-002` finding naming the expected and
  observed versions, the run stays required but not completed with
  no native exit or findings, and the check exits `2` with no
  fallback to a later Ruff; a missing Ruff still exits `2` without
  claiming a mismatch. Doctor replays the pin fixtures through the
  same check path with explicit `PATH` entries, using the real
  wrong-version Ruff from `AW_SWE_TEST_WRONG_RUFF` for the red
  side, and exits `2` when that replay prerequisite is missing.
