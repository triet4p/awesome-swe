# Declared gates manifest (`gates.toml`) and gate execution

Source of truth: `crates/swe-app/src/gates.rs` (manifest parsing,
resolution, classification) and `crates/swe-app/src/gate_spawn.rs`
(bounded spawn and capture). The per-gate outcome recorded in the
check report is the `GateResult` shape documented in the
check-report reference in this folder.

> **Trust warning.** Gates run code the checked change influences:
> the manifest is declared at the base, but each gate executes over
> the head snapshot. Run `--gates` only on an isolated, disposable
> runner with no credentials and no network access. The runner
> injects no secrets of its own.

## Opt-in

Gates run only when the caller passes
`check --protected-inputs --gates`. The mere existence of
`gates.toml` never triggers execution, and `--gates` without
`--protected-inputs` is a usage error (exit `2`). Without
`--gates`, behavior and the report are unchanged (no `gates`
section at all).

The manifest is read at the **base** commit through the protected
snapshot — never from the head tree or the worktree. A manifest
missing or invalid at the base makes the check incomplete (exit
`2`) naming `gates.toml`, with an empty `gates` section. Once
committed, `gates.toml` is a protected input: editing it between
base and head is a `CFG-001` finding like other protected files.

### Manifest

The top-level `gates.toml` table:

| Field | Type | Required | Constraints | Semantics |
|---|---|---|---|---|
| `schema` | integer | Yes | Must be `1`; any other value is rejected | Manifest format version |
| `gates` | gate entry[] | Yes | At least one `[[gates]]` entry; ids unique | Declared gates, in declaration order |

Unknown top-level or per-gate fields are rejected: any parse or
validation error fails the whole manifest closed (incomplete
naming `gates.toml`), never a partially honored manifest.

### Gate entry

Each `[[gates]]` entry:

| Field | Type | Required | Constraints | Semantics |
|---|---|---|---|---|
| `id` | string | Yes | Non-empty; ASCII letters/digits plus `-`, `_`, `.`; unique within the manifest | Stable gate identifier recorded in the report |
| `argv` | string[] | Yes | Non-empty; direct array, never a shell command line | Program and arguments; `argv[0]` resolution rules below |
| `timeout_secs` | integer | No | `>= 1` when present; values above the hard ceiling of 600 are clamped to it | Per-gate execution bound (probe included for Ruff gates); default 300 |
| `env` | string[] | No | Each name a valid environment variable name (letter or `_`, then letters/digits/`_`) | Names of caller environment variables this gate may inherit; values never appear in the manifest or the report |
| `expect_exit` | integer[] | No | Non-empty; each `0`–`255` | Exit codes classified as pass; default `[0]` |

## Execution semantics

- **Snapshot and cwd.** Each gate runs in a freshly materialized
  copy of the head snapshot (never the dirty checkout), with its
  working directory at the snapshot root. Gates cannot mutate each
  other's trees, and nothing installs dependencies implicitly.
- **Program resolution (PATH exclusion).** A bare `argv[0]` name is
  resolved through the caller's `PATH` with the snapshot directory
  excluded, so a candidate-planted `./tool`-style binary is never
  run: a relative path-like `argv[0]` is refused
  (`invalid_argv0`), and an absolute `argv[0]` must name a file
  outside the snapshot. A program that cannot be found is
  `missing_binary`.
- **Environment allowlist.** The gate environment is cleared except
  for the variables named in the gate's `env` list, inherited from
  the caller environment, plus `PATH` (always inherited for
  resolution, filtered to absolute entries outside the snapshot;
  on Windows `PATHEXT` is likewise inherited as a resolution
  variable). No credential is injected by the runner.
- **Bounded capture and scrub.** Stdout and stderr are drained
  under a retained cap of 64 KiB per stream (`output_truncated`
  records overflow), so a flooding gate cannot grow memory.
  Raw output never enters the report. Only `output_sha256` is
  recorded: the sha256 hex of the minimally scrubbed capture
  (stdout followed by stderr, each capped), where scrubbing decodes
  lossily as UTF-8, replaces absolute snapshot-root paths in either
  separator style with `<root>`, and normalizes CR line endings to
  LF. `output_sha256` is present only when the gate process
  actually ran; it is `null` when the gate never started (missing
  or invalid program, pin mismatch).
- **Timeout.** On deadline the whole process tree is killed. A
  timed-out gate is incomplete (`timeout`), never a pass.
- **Ruff pin tie-in.** When a gate's `argv[0]` basename is `ruff`
  (`.exe` stripped, case-insensitive) and the base carries
  `aw-swe.lock`, the resolved executable's version is probed
  before the gate runs and must equal `[tools.ruff] version` from
  the lock at the base (no fallback; see the aw-swe-lock
  reference). A mismatch — or a present-but-unusable lock — is an
  incomplete gate (`pin_mismatch`) naming the gate with the
  expected and observed versions. Other tools are not pinned in
  this schema version.

## Exit classification

| Observed outcome | Gate status | `reason_code` | Check effect |
|---|---|---|---|
| Exit code in `expect_exit` | `pass` | `ok` | None |
| Exit `1` not in `expect_exit` | `failed` | `exit_failed` | Blocks (verdict `1`) |
| Any other exit (including unexpected `0`, or `>= 2` not expected), or killed by signal with no exit | `incomplete` | `unclassified_exit` | Incomplete (verdict `2`) |
| Deadline exceeded; process tree killed | `incomplete` | `timeout` | Incomplete (verdict `2`) |
| Program not found on the filtered PATH | `incomplete` | `missing_binary` | Incomplete (verdict `2`) |
| Program found but could not be started | `incomplete` | `spawn_failed` | Incomplete (verdict `2`) |
| Relative/`./` program, or program inside the snapshot | `incomplete` | `invalid_argv0` | Incomplete (verdict `2`) |
| Head snapshot could not be materialized | `incomplete` | `snapshot_failed` | Incomplete (verdict `2`) |
| Ruff gate version disagrees with the lock at base | `incomplete` | `pin_mismatch` | Incomplete (verdict `2`) |

Incomplete outranks blocked at the check level, but a measured
blocker is never hidden: findings, runs, and failed gates already
recorded stay in the report. Overall incompleteness reasons naming
the gate ride the existing report `reason` channel; a failed gate
adds no reason — the block comes from the gates section itself.
There is no repeatability claim in this schema version: each gate
runs once and the report records what was observed.

## Worked example

Manifest (from the gate-runner fixtures) declaring one Ruff gate and one
stub-style gate:

```toml
schema = 1

[[gates]]
id = "lint"
argv = ["ruff", "check", "."]
timeout_secs = 120
expect_exit = [0]

[[gates]]
id = "stub"
argv = ["python", "-c", "import os; print('RAW-MARKER'); print(os.getcwd())"]
timeout_secs = 30
```

For the stub gate, the scrubbed stdout is
`RAW-MARKER\n<root>\n` (the printed snapshot path replaced), so
the recorded report entry is:

```json
{
  "id": "stub",
  "status": "pass",
  "exit": 0,
  "reason_code": "ok",
  "output_sha256": "bb279f98589b86db978eb2ce98161e7043ede518ac3c8c37c3dc3310a852d560",
  "output_truncated": false,
  "duration_ms": 42
}
```

The raw marker text and the snapshot path appear nowhere in the
report; `duration_ms` is the only field expected to differ
between identical runs. A `ruff` gate whose executable reports a
different version than the lock at the base never runs: its entry
is `incomplete` / `pin_mismatch` with `exit: null` and
`output_sha256: null`.
