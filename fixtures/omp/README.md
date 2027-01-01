# OMP opt-in acceptance fixture and runbook

One canonical launcher (`fixtures/omp/replay.ps1`) and one filtered-metadata
report for the opt-in OMP integration acceptance. The same directory works
from a source checkout and from an extracted release ZIP: paths are resolved
from the launcher location (`<root>/fixtures/omp` -> `<root>`), the binary is
always an explicit caller argument, and no runtime or aw-swe install is
performed. The launcher never uses `PATH` to locate `aw-swe`, never captures
transcripts/prompts, and writes its fixtures, mirrored inputs, cargo build
output and report only under the caller scratch root; the source checkout or
ZIP extraction is not written to by the launcher (Cargo may use its own host
`CARGO_HOME` cache). The Rust `observer_batch` case is source-coupled and is
not candidate-binary evidence; see Replay mode below. The `fixtures/planner/`
fixture is a pattern reference only; no planner replay matrix, runner profile,
output or M1 live record is copied here.

Nothing in this directory changes product code, v1 `check`/report, the
required `aw-swe-gate`, Git hooks, receipts or agent authority.

## Modes and layers

| Mode | Layer | What it runs | What it requires |
|---|---|---|---|
| `Replay` | `replay` | Deterministic lower layer over the repository Bun suites, the scratch install-lifecycle script, and a source-coupled Rust `observer_batch` crate test (not candidate-binary evidence). Builds its own Git fixture and source/test mirrors under `-Scratch`. | `-Binary` (candidate `aw-swe.exe`), `pwsh`, Git, Bun, Ruff, and the shipped suites/inputs listed below; Cargo plus the Rust workspace inputs only for the source-coupled crate test. No OMP needed. |
| `Headless` | `live` | Live OMP over RPC: capability states, isolated-profile install lifecycle, headless `/swe` views, RPC UI bridge parity, and (when a profile is staged) one prompt turn for guidance/stop. | `-Binary`, `-Omp <path>`, Windows x64, Git, and an under-scratch profile. No TTY needed. |
| `Tui` | `live` | Same automated live capability/lifecycle probes, plus an interactive console OMP session driven by the operator with the fixture probe extension and a headless baseline for projection parity. | Everything in `Headless` plus an interactive console TTY. |

`Replay` results are never accepted as `Tui`/`Headless` evidence. Every report
carries `mode`, `layer`, per-case `channel`, and a verdict drawn from the same
taxonomy. `Tui` is never run without a TTY; `Headless` never requires one.

## Filtered metadata and verdicts

The launcher writes `<Scratch>/omp-acceptance-report.json`
(`aw-swe-omp-acceptance-report/1`) and prints a short console summary with the
report path relative to the current directory. Only filtered metadata is
emitted: case ids, criterion ids, channels, verdicts, reason codes, counts,
digests/OIDs/versions and explained boundaries. Absolute paths, canary
tokens, raw stdout/stderr, prompts and transcripts are not stored.

Before writing, the report bytes and structure are scanned for:

- synthetic canary tokens (`SYNTHETIC-CANARY...`),
- drive-letter and UNC absolute paths (including the scratch, repository,
  binary, OMP and profile roots),
- forbidden raw-output keys (`stdout`, `stderr`, `raw_output`, `raw_log`,
  `transcript`, `prompt_text`, `argv`).

A failed scan replaces the report with a minimal `setup_error` report and
exits `2`; a leak is never a pass.

| Run verdict | Exit | Meaning |
|---|---|---|
| `pass` | `0` | Every planned case for the mode ran and matched its oracle; no case failed, setup-errored or stayed unmeasured. |
| `fail` | `1` | At least one case ran and violated its oracle. |
| `setup_error` | `2` | A precondition was missing or a case could not start (binary missing/unrecognized, OMP missing, TTY missing for `Tui`, profile outside `-Scratch`, missing test/input payload, OMP RPC unavailable). Filtered metadata is still written; never a pass. |
| `unmeasured` | `3` | No failures, but one or more required cases could not be measured (for example an authenticated profile was not staged, a turn was not confirmed, the operator journey was incomplete, or the real caller-source/child channel leg is manual). Never a pass. |

Case verdicts use the same four names. A live `Tui`/`Headless` run normally
ends `unmeasured` (`3`) until the manual evidence below exists, because
`live-delivery-routing-channel` is not automated by the launcher.

## Replay mode

### Prerequisites

- `-Binary`: the candidate `aw-swe.exe` chosen by the owner/operator (built
  from the candidate with `cargo build -p swe-cli`). Provenance: path, SHA-256
  and `--version` line are recorded in the report.
- `-Scratch`: disposable directory outside `fixtures/omp` (use ignored
  workspace `.tmp/`). The launcher builds `<Scratch>/fixture-repo`,
  `<Scratch>/replay-workspace`, `<Scratch>/rust-workspace` (scratch mirror of
  the crate workspace for the Rust leg) and `<Scratch>/cargo-target` (its
  `CARGO_TARGET_DIR`). All launcher/Cargo/test writes stay under `-Scratch`;
  the source checkout or ZIP extraction is not written to by the launcher
  (Cargo itself may read/write its host `CARGO_HOME` cache outside the repo).
- Tools on the host: `pwsh` 7, Git, Bun (for the TS suites), Ruff (resolved
  from `AW_SWE_FEEDBACK_RUNNER` or `PATH`), and Cargo for the source-coupled
  Rust leg (without Cargo that leg is `unmeasured`, not `setup_error`).
- Shipped inputs in the tree/extraction for the 11 candidate-binary cases:
  `integrations/omp/**` including `tests/**`, `fixtures/omp/**`,
  `.swe/policy.toml`, `tools/python-floor.lock`, `tools/ruff.lock`, and the
  stable `install.ps1` copy used only for the hash-preservation assertion of
  the lifecycle check. Missing inputs are `setup_error`, never silently
  skipped.
- Inputs for the source-coupled Rust leg (all required for it to run; without
  any of them it is `unmeasured` with `rust_sources_unavailable`):
  `Cargo.toml`, `Cargo.lock`, `rust-toolchain.toml`, `crates/**` (workspace
  including `crates/swe-cli` and test target `observer_batch`), `xtask/**`
  (workspace member manifest), `rules/**`, `skills/**`, `schema/**`,
  `tools/**`, and `fixtures/**` (compile-time `include_str!` inputs and test
  fixtures). `.cargo/` is copied when present. The leg also requires `-Binary`
  under the source/extraction root; otherwise it is `unmeasured`
  (`rust_leg_requires_source_tree_binary`).

### Exact command

From the repo or extraction root:

```powershell
pwsh -NoProfile -File fixtures/omp/replay.ps1 `
  -Binary target/debug/aw-swe.exe `
  -Scratch .tmp/omp-replay `
  -Mode Replay
```

From an extracted ZIP use the extracted paths (`$extract/aw-swe.exe` and
`$extract/fixtures/omp/replay.ps1`) and a scratch under `.tmp/`.

### Harness self-test

```powershell
pwsh -NoProfile -File fixtures/omp/replay.ps1 `
  -Binary target/debug/aw-swe.exe `
  -Scratch .tmp/omp-selftest `
  -Mode Replay -SelfTest
```

Runs without any suite or binary probe (it still requires the standard
arguments and writes only `self-test-leak-report.json` under `-Scratch`),
prints `SELFTEST=pass` and exits `0` only when both harness guards hold:
a report whose actual case rows do not match `planned_cases` (simulated
dropped row, and zero planned) is `setup_error`/exit `2` with
`planned_case_count_mismatch`; and a report containing a synthetic canary is
replaced by the minimal `setup_error`/`redaction_scan_failed` fallback with
the console summary reporting `VERDICT=setup_error` (never `VERDICT=pass`).
Any guard failure prints `SELFTEST=fail` and exits `2`.

### Replay cases and oracles

The Git fixture commits fixed-identity/fixed-date `base` then `head` commits
with the binary's `catalog init --only <subset>` over copied catalog inputs;
base/head OIDs and input/tree digests bind the evidence.

| Case | Criterion | Suite / script | Oracle |
|---|---|---|---|
| `capability-session-state` | M5-E1 | `integrations/omp/tests/session.test.ts` | exit 0; 0 fail; pass == 5; ran == 5 |
| `capability-observer-ack` | M5-E1 | `integrations/omp/tests/observer.test.ts` | exit 0; 0 fail; pass == 11; ran == 11 |
| `capability-observer-wire` | M5-E1 | `batch-client.test.ts`, `protocol.test.ts` | exit 0; 0 fail; pass == 11; ran == 11 |
| `feedback-planner-projection` | M5-E2 | `feedback-rust.integration.test.ts` with `-Binary`, fixture root and Ruff | exit 0; 0 fail; pass == 5; ran == 5 |
| `preview-consumer-contract` | M5-E2 | `preview-rust.integration.test.ts` with `-Binary` and fixture root | exit 0; 0 fail; pass == 3; ran == 3 |
| `delivery-correlation` | M5-E3 | `correlation.test.ts` | exit 0; 0 fail; pass == 8; ran == 8 |
| `delivery-caller-source` | M5-E3 | `file-caller-source.test.ts` | exit 0; 0 fail; pass == 4; ran == 4 |
| `delivery-delta-routing` | M5-E3 | `delivery.test.ts` (includes `delivery-routing-cases.ts`) | exit 0; 0 fail; pass == 19; ran == 19 |
| `guidance-prepare-confirm` | M5-E2 | `guidance.test.ts` | exit 0; 0 fail; pass == 12; ran == 12 |
| `presentation-parity-stop` | M5-E4 | `feedback-view.test.ts` | exit 0; 0 fail; pass == 7; ran == 7 |
| `install-lifecycle-scratch` | M5-E1 | `integrations/omp/tests/install-lifecycle.ps1` (mirrored copy) | exit 0; `ALL n CHECKS PASSED` with `n >= 654`; no failed assertion |
| `capability-observer-batch-rust` | M5-E1 | `cargo test -p swe-cli --test observer_batch --locked` on a scratch mirror of the crate workspace, `CARGO_TARGET_DIR=<Scratch>/cargo-target` | **Source-coupled crate test; not candidate-binary evidence** (channel `replay_cargo_source_coupled`, metrics `source_coupled=true`, `candidate_binary_evidence=false`). Compiles the mirrored crate sources and tests the freshly compiled source binary, not the `-Binary` artifact. Oracle: exit 0; 0 failed; passed == 3; requires Cargo, the Rust workspace inputs and `-Binary` under the source tree; otherwise `unmeasured` (`rust_sources_unavailable`, `cargo_unavailable`, `rust_leg_requires_source_tree_binary`). A pass is counted in Replay totals but is never credited as evidence about the candidate binary. |

The suites cover the criterion families distilled from the implementation
checks: installed/loaded/ready and planner never ready from an observer ack;
feedback projection (no-run, cold actual, expected-red/missing-tool/coverage
gaps, provenance, missing grant); routing outcomes closed/stale/revoked/
`owner_run`, duplicate suppression and sibling canaries; prepare/confirm
guidance honesty and abandonment; one status projection for UI/headless,
read-only config, stale/resolved/coverage-loss separation and stop
preservation; ownership-checked preview/install/upgrade/conflict/rollback/
uninstall in scratch.

### Negative control (never green)

```powershell
# missing engine
pwsh -NoProfile -File fixtures/omp/replay.ps1 `
  -Binary .tmp/omp-negative/missing-aw-swe.exe `
  -Scratch .tmp/omp-replay-neg-missing -Mode Replay
$LASTEXITCODE   # 2, report verdict setup_error, reason binary_missing

# incompatible engine (an executable that is not aw-swe)
Copy-Item (Join-Path $env:SystemRoot 'System32\where.exe') .tmp/omp-negative/incompatible-engine.exe
pwsh -NoProfile -File fixtures/omp/replay.ps1 `
  -Binary .tmp/omp-negative/incompatible-engine.exe `
  -Scratch .tmp/omp-replay-neg-incompatible -Mode Replay
$LASTEXITCODE   # 2, report verdict setup_error, reason binary_version_unrecognized

# omitted live precondition (no -Omp, or no console TTY for Tui)
pwsh -NoProfile -File fixtures/omp/replay.ps1 `
  -Binary target/debug/aw-swe.exe `
  -Scratch .tmp/omp-replay-neg-live -Mode Tui
$LASTEXITCODE   # 2, report verdict setup_error (omp_argument_missing / tty_required_for_tui)
```

Every negative control writes filtered metadata with `verdict: setup_error`
and exits non-zero; none produces `pass`.

## Live modes (`Tui` and `Headless`)

### Required conditions

- Windows x64 host with `pwsh` 7 and Git.
- Operator-chosen candidate `$bin = <root>/aw-swe.exe` (`--version` must
  start with `aw-swe <version>`).
- Operator-chosen OMP runtime `-Omp <path>` (`omp --version` recorded; OMP
  `19.9.1` is the version observed during source preflight, not a pin).
  OMP must support `--mode rpc` (and RPC UI bridge for `Headless` parity) and
  `--extension` / default profile extension discovery. If no RPC `ready`
  frame arrives the case is `setup_error` (`rpc_probe_unavailable`), never a
  pass.
- An under-scratch profile: the launcher only accepts `-Profile` or
  `PI_CODING_AGENT_DIR` when the directory resolves inside `-Scratch`
  (`profile_outside_sandbox` otherwise). Without either, it creates a fresh
  fixture-owned `<Scratch>/live-profile` (`kind: fixture_isolated`,
  `authenticated_staged: false`). The install-lifecycle case always uses a
  separate fresh `<Scratch>/isolated-profile`, because write/uninstall must
  never be rehearsed on a daily or authenticated profile.
- `Tui` additionally requires an interactive console TTY; redirected stdin or
  stdout fails the precondition (`tty_required_for_tui`, exit `2`).
- For `Headless` guidance/stop confirmation, stage an owner-approved
  authenticated profile copy under `-Scratch` yourself and pass it with
  `-Profile` (the launcher never copies credentials or writes outside
  `-Scratch`). Without a staged profile, prompt-turn cases are `unmeasured`
  (`authenticated_profile_not_staged`).

Both live modes launch OMP with the fixture probe extension
(`fixtures/omp/live-probe.ts`) as the only explicit extension and with the
sink under `-Scratch`. `Headless` drives OMP over `--mode rpc`; `Tui` starts
the interactive console session and waits for the operator to exit it. The
probe uses synthetic fixture-owned caller/feedback/consent ports labelled
`trusted_file_replay`; it never claims a CAS source and never writes raw
output, prompts or transcripts.

### Exact commands T10 runs from the extracted ZIP

```powershell
$extract = (Resolve-Path '.tmp/omp-acceptance/extracted').Path
$bin = Join-Path $extract 'aw-swe.exe'
$replay = Join-Path $extract 'fixtures\omp\replay.ps1'
$omp = (Get-Command omp).Source   # operator-confirmed runtime path

# optional: operator stages an allowed authenticated profile copy under scratch
# New-Item -ItemType Directory -Path .tmp/omp-acceptance -Force
# Copy-Item -Recurse -LiteralPath <owner-approved-profile-copy> -Destination .tmp/omp-acceptance\profile

# TUI leg (needs a console TTY; interactive journey is operator-driven)
pwsh -NoProfile -File $replay -Binary $bin -Scratch .tmp/omp-acceptance `
  -Mode Tui -Omp $omp
# with staged authenticated profile:
pwsh -NoProfile -File $replay -Binary $bin -Scratch .tmp/omp-acceptance `
  -Mode Tui -Omp $omp -Profile .tmp/omp-acceptance\profile

# Headless leg (no TTY)
pwsh -NoProfile -File $replay -Binary $bin -Scratch .tmp/omp-acceptance `
  -Mode Headless -Omp $omp
# with staged authenticated profile:
pwsh -NoProfile -File $replay -Binary $bin -Scratch .tmp/omp-acceptance `
  -Mode Headless -Omp $omp -Profile .tmp/omp-acceptance\profile
```

`-TurnTimeoutSeconds` (default 120) bounds the headless prompt turn. The
`Tui` interactive session safety timeout is 15 minutes.

### Interactive TUI journey (operator checklist)

`Tui` launches OMP interactively with the fixture probe extension
(`fixtures/omp/live-probe.ts`, explicit `--extension`, `--no-extensions`),
`PI_CODING_AGENT_DIR` set to the under-scratch profile, `AW_SWE_OBSERVER_*`
pointing at the candidate binary and the fixture repo, and
`AW_SWE_LIVE_SINK` under `-Scratch`. The probe wires the real integration with
fixture-owned synthetic caller/feedback/consent ports labelled
`trusted_file_replay` (never CAS) and records filtered metadata only. No
prompt or transcript is captured. The launcher itself sends no prompt.

In the TUI session:

1. Submit a normal request of your choice (for example the refresh-token
   style request used in the acceptance journey). Never paste real secrets;
   the probe never records the prompt text.
2. Wait for the response; run `/swe status`, `/swe findings`,
   `/swe explain DEP-001`, `/swe coverage`, `/swe report`, `/swe config`.
3. Ask a short question and let the turn settle (OMP emits `session_stop`
   when the main-agent turn settles).
4. Stop/finish the session and exit OMP.

The launcher then evaluates the sink: guidance prepared before delivery and
only counted delivered after `turn_start`, six views presented in the real
TUI with projection digests equal to the headless baseline, and the stop
report allowing termination while preserving blockers, gaps, pending,
advisory and resolved counts. Missing steps are `unmeasured`
(`operator_journey_incomplete` / `stop_not_confirmed`), never pass.

### Automated live cases and oracles

| Case | Criterion | Channel | Oracle |
|---|---|---|---|
| `live-capability-states` | M5-E1 | RPC startup probe | Explicit `--extension`: ready frame, `extension_loaded`, `loaded`, `handshake=compatible`, `observer_batch=ready`, `batch_result=ok`, planner always `not_ready`/`planner_capability_unavailable`; `--no-extensions`: zero extension events; missing engine and incompatible engine (copied `where.exe`): extension loads but observer is not ready and planner is not promoted. |
| `live-install-lifecycle-isolated-profile` | M5-E1 | installer scratch + RPC startup | Baseline fresh profile: no extension events. `Preview`: exit 0, `writes_performed=false`, profile tree digest unchanged. `Install -Consent`: writes inventory + entry. Installed with `--no-extensions`: no extension events (installed != loaded). Default discovery: `extension_loaded`, `loaded`, `handshake=compatible`, `observer_batch=ready`, `batch_result=ok`, planner not ready. `Uninstall -Consent`: removes owned files, install dir/inventory absent. Fresh session after uninstall: no extension events. Profile sentinel and fixture Git hook sentinel unchanged. |
| `live-guidance-honesty` | M5-E2 | RPC probe (Headless) / interactive TTY (Tui) | Prepared report precedes delivery; delivered report exists only with a `turn_start` confirmation (`hook.guidance.delivered >= 1`); no delivery counted from prepare alone. No completed turn → `unmeasured` (`authenticated_profile_not_staged`, `turn_not_confirmed`, `operator_journey_incomplete`). |
| `live-delivery-routing-channel` | M5-E3 | operator journey | Launcher reports `unmeasured` (`real_caller_source_and_child_channel_required`): no CAS adapter/source exists in the repository and real child spawn/cancel requires a model turn. Never replaced by Replay or a mock. Operator oracles for T10: old attempt is `stale` after replacement, replacement receives only its own delta, a closed child delta routes only to the entitled caller (`owner_run`), revoked consent rejects (`revoked`), and a sibling canary never appears in UI, payload, report or state. |
| `live-presentation-parity` | M5-E4 | RPC probe + RPC UI bridge (Headless) / interactive TTY (Tui) | Six `/swe` views invoke no agent turn (`agentInvoked=false`, status `completed`); headless reports `ui.presented=false` with `no_ui_mode`; RPC UI bridge emits `extension_ui_request` frames with `setStatus` and `notify` and marks UI presented; TUI marks UI presented; normalized projection digest matches the headless baseline for every view. |
| `live-stop-preservation` | M5-E4 | RPC probe (Headless) / interactive TTY (Tui) | Stop report has `allowed=true`, `decision=allow`, preserves blockers, gaps, pending, advisory and resolved counts from the pre-stop status report, and never blocks, continues or wakes. Missing stop evidence is `unmeasured` (`stop_not_confirmed` / `operator_journey_incomplete`); a violating stop report is `fail`. |

The live probe extension and launcher are also the fixtures T10 uses for the
remaining manual journey legs that cannot be automated without a model turn:

- **TUI/Headless with CAS off (local flow):** install the extension into the
  isolated profile (or use the explicit `--extension` entry), start a normal
  OMP session, give a normal user prompt for a small code change, verify the
  agent never calls `aw-swe` to operate the flow, observe `/swe` views and
  stop; `guidance` stays generic/unbound when no caller binding exists.
- **TUI/Headless with CAS on:** not wired in this repository (there is no CAS
  adapter); record the missing source/consent condition as `unmeasured`, never
  substitute a mock. The trusted-file/in-memory ports are labelled
  `trusted_file_replay`, not CAS.
- **Main + A/B, cancel/replace, closed child, sibling canary:** requires a
  real model turn and real caller source; record the operator observation
  against the `live-delivery-routing-channel` oracle. The launcher never
  promotes this row to pass.
- **Independent CLI/Git fallback:** with the extension disabled/removed or a
  capability missing, run `& $bin preview --root $root --json` on the fixture
  pair and the v1 `check` smoke on the fixture as in the existing guide
  (`integrations/omp/README.md`); compare before/after disable and uninstall.
- **Config/hook preservation:** compare the isolated profile sentinel, the
  fixture Git hook, user config and neighbor files before/after the lifecycle
  steps; the launcher reports its own sentinel hashes in the lifecycle case.

## What Replay does NOT prove

- No live OMP process is started: extension discovery/loading, default
  profile loading, `extension_loaded`, `session_capability`, `batch_result`,
  RPC/UI-bridge frames and `session_stop`/`session_shutdown` behavior are not
  exercised.
- No interactive console TUI, TTY rendering, slash-command presentation in
  the TUI, or real subagent UI propagation is exercised.
- No model/provider turn, authenticated profile, real child spawn/cancel/
  replace, `task` tool channel, or `next_turn` delivery semantics is
  exercised.
- No CAS caller source exists in the repository; Replay uses the trusted-file
  suite contracts and never certifies CAS.
- The Rust `observer_batch` case compiles a mirrored copy of crate sources and
  exercises the binary built by Cargo, not the passed `-Binary`; it is
  source-coupled and its verdict is not candidate-binary evidence.
- Replay does not verify ZIP extraction, manifest/inventory digests, or host
  packaging conditions; those belong to the packaging and ZIP acceptance
  tasks.

All listed boundaries are reported as `unmeasured` in live modes and are
never backfilled from Replay, a mock, or a synthetic event.

## Rollback: dropping the opt-in returns to cold

The integration is additive and opt-in. Dropping it leaves the baseline
unchanged:

- Remove the extension from the isolated profile with the opt-in installer:
  `pwsh -NoProfile -File integrations/omp/install-extension.ps1 -Action Uninstall -Scope User -AgentDir <isolated-profile> -Consent -Json`.
  Only hash-matched inventory-owned files are removed; modified/unowned files
  and out-of-inventory config are preserved and reported.
- Do not start OMP with `--extension integrations/omp/index.ts` and do not
  install into the daily profile; without an installed/loaded extension there
  are no observer batches, guidance, status views or delivery channels.
- Delete the disposable scratch directory (`.tmp/omp-*`); profiles, fixtures,
  mirrored inputs, `cargo-target` and the report live only there.
- No product, authority, v1 `check`/report, required gate, Git hook or receipt
  changed; CLI/Git and v1 smoke checks keep working without the extension.
  Re-run them after uninstall to confirm the cold baseline.

## Packaging note for the ZIP lane

Live `Tui`/`Headless` modes from an extracted ZIP need: `aw-swe.exe`,
`integrations/omp/**` (entry modules plus `install-extension*.ps1`),
`fixtures/omp/**`, and the guide.

Replay from an extracted ZIP requires, in addition to `aw-swe.exe` and
`fixtures/omp/**`:

- `integrations/omp/**` including the shipped test files
  `tests/observer.test.ts`, `tests/session.test.ts`, `tests/batch-client.test.ts`,
  `tests/protocol.test.ts`, `tests/feedback-rust.integration.test.ts`,
  `tests/preview-rust.integration.test.ts`, `tests/correlation.test.ts`,
  `tests/file-caller-source.test.ts`, `tests/delivery.test.ts`,
  `tests/delivery-routing-cases.ts`, `tests/guidance.test.ts`,
  `tests/feedback-view.test.ts`, `tests/install-lifecycle.ps1` (and the test
  fixtures/modules they import);
- `.swe/policy.toml`, `tools/python-floor.lock`, `tools/ruff.lock`;
- a stable `install.ps1` copy at the extraction root (lifecycle hash
  assertion);
- host tools `pwsh` 7, Git, Bun, and Ruff (or `AW_SWE_FEEDBACK_RUNNER`).

With those inputs, Replay runs 11 candidate-binary cases plus the
source-coupled Rust leg. **ZIP Replay without the Rust crate workspace inputs
(or without Cargo, or with `-Binary` outside the extraction root) ends
`unmeasured` / exit `3` (11 pass + 1 unmeasured, reason
`rust_sources_unavailable`, `cargo_unavailable` or
`rust_leg_requires_source_tree_binary`), never `pass`.** This is a fail-safe
outcome, not a setup error; T10 must either accept exit 3 for a binary-only
ZIP or T08 must include the crate workspace.

For ZIP Replay to reach `pass` / exit `0`, the extraction must additionally
contain the Rust workspace inputs read at build/test time: `Cargo.toml`,
`Cargo.lock`, `rust-toolchain.toml`, `crates/**` (all workspace crates,
including `crates/swe-cli` and its `tests/observer_batch.rs`), `xtask/**`,
`rules/**`, `skills/**`, `schema/**`, `tools/**`, `fixtures/**`, and optional
`.cargo/**`; the host must have Cargo; and `aw-swe.exe` must sit under the
extraction root. That leg is source-coupled (Cargo compiles the mirrored
sources into `<Scratch>/cargo-target`); it is not candidate-binary evidence
even when it passes. A binary-only ZIP is therefore the smaller inventory,
at the cost of Replay ending `unmeasured` exit 3 from the extraction; live
`Tui`/`Headless` modes are unaffected either way.
