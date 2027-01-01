# Planner replay fixtures (cold and opt-in verification state)

Self-contained fixture family and launcher for replaying the headless
`aw-swe plan` shadow against an independent cold reference. Without
`-VerificationState` the launcher runs the canonical M3 cold matrix with zero
state IO. With `-VerificationState` it adds the reuse/join matrix against a
caller-chosen state directory under `-Scratch`, while keeping the M3 cases,
`Invoke-ColdReference`, and the independent expected oracle unchanged. Use the
same directory and launcher from a source checkout or from an extracted
release ZIP; no build tree, `cargo`, `PATH` lookup, or candidate configuration
is required.

## Inputs (all caller-owned, outside the candidate head)

- `-Binary <path>`: explicit `aw-swe` executable to evaluate.
- `-Scratch <dir>`: disposable directory outside this fixture directory
  (for example `.tmp/planner-reference` from a workspace root). Every Git
  fixture, caller grant, canary marker, and cold-reference output is created
  here; the source tree and ZIP extraction directory stay read-only.
- `-RunnerSpec <path>`: caller-owned JSON profile
  (`aw-swe-planner-replay-runner/1`, see `runner-profile.example.json`)
  binding absolute `ruff`, `pyright`, and `powershell` executables with
  their versions and optional SHA-256 digests. The launcher computes the
  per-case `aw-swe-plan-runner/1` grants from this profile and the frozen
  `matrix.json`; it never builds another binary or derives scope from
  planner output.

```powershell
& ./fixtures/planner/replay.ps1 `
  -Binary <aw-swe-executable> `
  -Scratch .tmp/planner-reference `
  -RunnerSpec <caller-runner-profile.json>
```

For the opt-in reuse/join matrix (same inputs plus `-VerificationState`):

```powershell
& ./fixtures/planner/replay.ps1 `
  -Binary <aw-swe-executable> `
  -Scratch .tmp/verification-reference `
  -RunnerSpec <caller-runner-profile.json> `
  -VerificationState
```

The state root is always `<Scratch>/verification-state` with one subdirectory
per verification case; nothing outside `-Scratch` is read or written. The
`verification_cases` and `verification_profiles` sections of `matrix.json`
define cold/seed/warm, disabled, reset, base/runner/dependency/permission
drift, forged/corrupt record faults, concurrent pair, and late/stale publish
cases. `tools/verification-fault.ps1` provides bounded lease handshakes and
scoped state fault injection; explicit timeout failures are setup errors,
never passes.

## What the launcher does

1. For each row of `matrix.json`, creates a fresh Git repository under
   `<Scratch>/cases/<case-id>/repo`, commits the trusted base `B` (copied
   from `base/` plus the embedded catalog initialized by `-Binary`), applies
   the case's declared head `H`, and commits `H`. All Git operations stay
   inside that scratch repository with scrubbed `GIT_*` environment and
   fixed commit identity/dates.
2. Runs `plan` (pre-run ledger) and, where the case grants execution,
   `plan --execute --runner-spec <grant>` separately on the exact `B`/`H`
   pair with a canary-prefixed child `PATH`. The grant, contract bytes,
   tool root, and scratch all resolve outside the fixture repository.
3. Runs an independent cold reference in a separate cwd and empty Pyright
   cache directory: Pyright on the whole B-declared type root, Ruff on the
   declared targets, rename-end offered-file extraction, and the caller's
   declared gate when permitted. The reference reads only the fixture and
   the frozen matrix, never planner output.
4. Normalizes obligations, actions, actual rows, findings, gaps, counts,
   reference diagnostics, canary scans, and before/after policy/config/reference
   digests, then compares every row against the matrix expectations.

## Output

- `<Scratch>/replay-ledger.json` and `replay-ledger.md`: aggregated verdict,
  per-case normalized rows, mismatches, intentional gap flags, expected-red
  flags, and explained invocation differences.
- `<Scratch>/outputs/<case-id>.json`: full per-case ledger including exact
  `B`/`H` OIDs, fixture diff, exit codes, normalized plan/reference, counts,
  and invariants.

Exit `0` means every matrix row matched with no unexplained mismatch;
`1` means one or more case oracles failed; `2` indicates a harness setup
error (`verdict: setup_error`, distinct setup-error output; setup failures are
never counted as a pass). An expected-red case is an oracle result, not an
arbitrary failure; the launcher fails on missing required inputs outside
intentional gap variants, unexpected plan/reference outcomes, or unexplained
mismatches.

With `-VerificationState`, the launcher additionally writes
`<Scratch>/verification-summary.json`: one allowlisted metadata summary
(case IDs, committed OIDs, tool digests, step origins/counts, reference
counts, mismatch row IDs, and explained invocation deltas). Scratch ledgers,
raw argv/stdout/stderr, absolute paths, and M3 evidence are not included in
that summary.

`tools/gate-probe.ps1` and `tools/sentinel-child.ps1` are copied into
caller scratch on each run; they write durable marker files there to prove
whether a declared gate or an unapproved head proposal was spawned.

## Runner supply, extracted binary, and rollback

The ZIP carries no test runner, release installer, or host configuration.
Supply `-Binary` as the absolute path of `aw-swe.exe` extracted from the
owner-authorized planner or verification reference ZIP (or from this
checkout when working in source); never resolve it from `PATH` or rebuild
it. The verification reference ZIP carries only the extracted `aw-swe.exe`
and these cold/verification fixtures; it ships no pre-existing state.
Supply `-RunnerSpec` as a caller-owned profile declaring absolute `ruff`,
`pyright`, and `powershell` executables outside the candidate head; the
launcher derives bounded per-case grants from that profile and the frozen
`matrix.json`.

Every Git fixture, grant, canary marker, and ledger is created under
`-Scratch`, which must be outside this launcher directory and outside any
user repository. Optimization is off by default: omitting
`-VerificationState` runs the cold matrix with zero state IO, while
`-VerificationState` writes only `<Scratch>/verification-state`. Cleanup
is scoped to deleting that state directory (or all of `-Scratch`) and the
ZIP extraction directory, never a user repository, receipt, or other
caller work. The launcher does not install anything, change `PATH`,
edit a shell profile, write daily `.swe/` configuration, or modify a user
repository. To roll back, delete the scoped state or `-Scratch` directory
and the ZIP extraction directory; omit `--execute` to stop the execution
shadow and keep the read-only `plan` lane. `preview`, `observer`, `plugin`,
`check`, and `receipt` v1 keep their existing flags and authority.
