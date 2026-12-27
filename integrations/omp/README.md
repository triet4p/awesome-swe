# Opt-in OMP observer

This directory contains a passive OMP extension reference for the read-only
`aw-swe observer batch` endpoint. It is not installed automatically, does not
read project settings as authority, and does not change OMP hooks or CI.

## Configure and load explicitly

The caller/profile must provide absolute paths from outside the candidate
repository:

- `AW_SWE_OBSERVER_BINARY` — the trusted `aw-swe` executable.
- `AW_SWE_OBSERVER_ROOT` — the trusted root that the Rust observer may inspect.

The extension never falls back to `ctx.cwd`, a repo file, project `.omp`
configuration, or `PATH` to select either value. `PATH` is inherited only by the
child process so the Rust observer can locate Git. Use one trusted root for a
session; restart with a new externally selected root when changing worktrees.

Load the file only when explicitly opted in:

```powershell
$Profile = Join-Path $PWD '.tmp\omp-observer-profile'
New-Item -ItemType Directory -Force $Profile | Out-Null
$env:PI_CODING_AGENT_DIR = $Profile
$env:AW_SWE_OBSERVER_BINARY = (Resolve-Path .\target\debug\aw-swe.exe).Path
$env:AW_SWE_OBSERVER_ROOT = (Resolve-Path .\.tmp\omp-observer-fixture).Path
omp --no-session --no-rules --no-context-files --no-skills --no-extensions `
  --extension (Resolve-Path .\integrations\omp\index.ts).Path
```

This example uses an isolated OMP data directory and avoids saving a session.
Omit `--extension` to disable the adapter; clear the three process environment
variables after the pilot. The extension writes only filtered status metadata to
stderr; it does not emit tool arguments, command output, prompts, transcript
messages, file contents, paths, or secrets.

## Observed behavior and limits

The factory uses OMP's `session_start`, `session_switch`, `turn_start`,
`turn_end`, `tool_call`, `tool_execution_start`, `tool_execution_end`,
`before_subagent_spawn`, `session_stop`, and `session_shutdown` events. A
pre-execution `tool_call` and `before_subagent_spawn` are intent only. A
post-execution `tool_execution_end` is the observed result signal; no `result`
or `args` content is read. Signals are batched at turn/session boundaries and
passed as bounded JSONL to one trusted binary invocation per batch (plus an
empty startup probe), never one process per tool event.

By default there is no caller source, so envelopes omit `caller_binding`, contain
no path hints, and mark the producer snapshot missing. A separately trusted
extension may pass an explicit `CallerRecordSource` to
`registerOmpObserver(api, { callerSource })`. The source supplies structured
assignment and handoff records plus runtime identity observations obtained
through its trusted channel, separately from the records themselves. The adapter consumes records only in an exact observed caller or target runtime,
when both full caller and target identities are present in those trusted
observations and the target's observed parent matches the caller. A record's
claimed peer identity alone is insufficient; missing proof remains
unknown/degraded. In caller context, a handoff is applied only after a matching
active assignment was consumed in an earlier source read; the status separates
observed context identity from target identity. The source does not obtain
assignment from project settings,
`before_subagent_spawn`, prompt text, `agent_end`, or `session_stop`.
Duplicate records are idempotent; a replaced revision makes its late handoff
stale; a handoff arriving before its assignment is held until the matching
assignment arrives. Missing, ambiguous, malformed, or unavailable source data
stays unknown/degraded. The Rust endpoint freshly reconciles the externally
configured root. Wait state is not reported by this adapter or the current batch
response; an intent with no matching completion remains unknown and requests
reconciliation. `session_stop` handlers return nothing, so they do not veto or
continue the session. Missing engine, hook, identity, or generation capability
is reported incomplete rather than filled with a synthetic identity.

The TypeScript side contains no Git plumbing, verifier, plugin runner, assignment
creation, message, spawn, staging, or workflow-control logic. It only correlates
records supplied by a trusted caller. The adapter is observational and can add
status logging and bounded process latency, but it does not change tool
behavior.
