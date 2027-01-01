# Opt-in OMP observer

This is a passive OMP extension for the read-only `aw-swe observer batch`
endpoint. It is not installed automatically, does not read project settings as
authority, and does not change OMP hooks, Git configuration, CI, or stable
installation.

## Package and version boundary

`cargo xtask release-package --omp-reference` builds a separate
`aw-swe-reference-2.0.0-alpha.3-windows-x64.zip` on Windows x64. The package
is source-built and its manifest records the actual `aw-swe --version` output
(currently `1.0.4`); `2.0.0-alpha.3` is the package version, not the CLI version.
It is not a released binary and the command does not publish anything. The
payload explicitly includes the reference baseline inputs, root README and
CHANGELOG, both `integrations/omp/` and `integrations/git/` trees, and their
fixtures/tests. It excludes `install.ps1`, `target/`, and `.tmp/`. The stable
`release-package` and M0 `release-package --reference` routes remain separate.

The extension is TypeScript loaded directly by the OMP installation selected by
the caller; the package does not install OMP or claim a supported OMP version.
Use the OMP version actually present on the pilot host and record it with any
runtime evidence.

## Build and verify before loading

Build only from a clean tracked Windows x64 checkout and use a dedicated
pilot-owned output directory. Alpha.3 stages only Git-tracked source files;
untracked and ignored files under the payload paths are excluded from the
manifest and ZIP. The route has no `--allow-dirty` option, refuses an output
directory already containing `install.ps1` without removing it, and does not
publish the result:

```powershell
$Output = Join-Path '.tmp' ("omp-alpha3-package-" + [guid]::NewGuid().ToString('N'))
cargo xtask release-package --omp-reference --output $Output
$PackageDir = (Resolve-Path $Output).Path
$Archive = Join-Path $PackageDir 'aw-swe-reference-2.0.0-alpha.3-windows-x64.zip'
```

The builder prints the ZIP SHA-256. Record that digest through a trusted
channel separate from the ZIP and sidecar. Before extraction, compare the
actual archive hash with both that recorded value and the adjacent sidecar:

```powershell
$Sidecar = (Get-Content -Raw ($Archive + '.sha256')).Trim()
if ($Sidecar -match '^(?<hash>[0-9a-fA-F]{64})  (?<name>[^\r\n]+)$') {
  $SidecarName = $Matches['name']
  $SidecarHash = $Matches['hash'].ToLowerInvariant()
} else {
  throw 'invalid package checksum sidecar'
}
$Actual = (Get-FileHash -LiteralPath $Archive -Algorithm SHA256).Hash.ToLowerInvariant()
$Expected = (Read-Host 'Enter the SHA-256 recorded from the trusted package builder').Trim().ToLowerInvariant()
if ($SidecarName -ne (Split-Path -Leaf $Archive) -or $Actual -ne $SidecarHash -or $Actual -ne $Expected) {
  throw 'package digest or filename does not match the trusted record'
}
```

A sidecar shipped beside an archive is not an independent trust anchor by
itself. If the digest came from the same untrusted download, stop. After the
archive hash matches, confirm there is no installer asset in the ZIP, extract
to a pilot-owned directory, validate every manifest component, then run the
binary version check:

```powershell
Add-Type -AssemblyName 'System.IO.Compression.FileSystem'
$Zip = [System.IO.Compression.ZipFile]::OpenRead($Archive)
try {
  if ($Zip.Entries.FullName -contains 'install.ps1') { throw 'unexpected installer in pilot ZIP' }
} finally { $Zip.Dispose() }

$Extract = Join-Path $PackageDir 'extracted'
[System.IO.Compression.ZipFile]::ExtractToDirectory($Archive, $Extract)
$Manifest = Get-Content -Raw (Join-Path $Extract 'reference-manifest.json') | ConvertFrom-Json
$Inventory = Get-Content -Raw (Join-Path $Extract 'inventory.json') | ConvertFrom-Json
if ($Manifest.package_version -ne '2.0.0-alpha.3' -or
    $Manifest.binary_provenance -ne 'source-built' -or
    $Manifest.binary_is_released_asset -ne $false -or
    $Manifest.inventory_sha256 -ne $Inventory.digest -or
    $Manifest.components.Count -ne $Inventory.files.Count) {
  throw 'unexpected pilot package manifest'
}
for ($Index = 0; $Index -lt $Manifest.components.Count; $Index++) {
  $Component = $Manifest.components[$Index]
  $Listed = $Inventory.files[$Index]
  if ($Component.path -ne $Listed.path -or $Component.sha256 -ne $Listed.sha256 -or
      $Component.bytes -ne $Listed.bytes) { throw 'manifest and inventory differ' }
  $Path = Join-Path $Extract ($Component.path.Replace('/', '\'))
  if (-not (Test-Path -LiteralPath $Path -PathType Leaf)) { throw "missing payload: $($Component.path)" }
  $Hash = (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant()
  if ($Hash -ne $Component.sha256 -or (Get-Item -LiteralPath $Path).Length -ne $Component.bytes) {
    throw "payload digest mismatch: $($Component.path)"
  }
}
$Binary = Join-Path $Extract 'aw-swe.exe'
if ((& $Binary --version).Trim() -ne "aw-swe $($Manifest.binary_version)") {
  throw 'binary version does not match the manifest'
}
```

The archive SHA-256 binds the complete ZIP, including its two metadata files.
`inventory.json` and `reference-manifest.json` list/hash the payload components
(including the executable, OMP adapter, Git hook/consumer, docs, and fixtures);
they do not hash themselves. Do not load the extension until the archive,
manifest, inventory, and binary version checks succeed.

## Select trusted paths and load explicitly

Use absolute paths selected in the caller's PowerShell process. The binary and
observer root are never inferred from `PATH`, `ctx.cwd`, project `.omp`
settings, or candidate files. Choose the observer root yourself and use one
trusted root for a session; restart OMP with a new externally selected root
when changing worktrees. OMP's profile and caller source root must be separate
pilot-owned paths. The source root must not be inside, or an ancestor of, the
observed repository root.

```powershell
$PilotHome = Join-Path $env:LOCALAPPDATA ("aw-swe\omp-alpha3-pilot-" + [guid]::NewGuid().ToString('N'))
$Profile = Join-Path $PilotHome 'omp-profile'
$CallerRoot = Join-Path $PilotHome 'trusted-caller'
New-Item -ItemType Directory -Force -Path $Profile, $CallerRoot | Out-Null
# Run setup and cleanup in this same PowerShell process.
$PilotEnvironmentNames = @(
  'PI_CODING_AGENT_DIR',
  'AW_SWE_OBSERVER_BINARY',
  'AW_SWE_OBSERVER_ROOT',
  'AW_SWE_OBSERVER_CALLER_ROOT'
)
$PilotEnvironmentBefore = @{}
foreach ($Name in $PilotEnvironmentNames) {
  $PilotEnvironmentBefore[$Name] = [System.Environment]::GetEnvironmentVariable($Name, 'Process')
}
$env:PI_CODING_AGENT_DIR = $Profile
$env:AW_SWE_OBSERVER_BINARY = (Resolve-Path (Join-Path $Extract 'aw-swe.exe')).Path
$env:AW_SWE_OBSERVER_ROOT = (Resolve-Path .).Path
$env:AW_SWE_OBSERVER_CALLER_ROOT = (Resolve-Path $CallerRoot).Path
omp --no-session --no-rules --no-context-files --no-skills --no-extensions `
  --extension (Resolve-Path (Join-Path $Extract 'integrations/omp/examples/trusted-file-caller.ts')).Path
```

The example entrypoint uses the packaged `CallerRecordSource` implementation.
For a passive observer without caller binding, load
`integrations/omp/index.ts` instead; with no source it reports caller binding as
unavailable rather than inventing an assignment.

The example source reads caller-owned `caller-records.jsonl` and its own
`runtime-identities.jsonl` ledger from the selected source root. It writes
identity rows only from OMP `session_started` / `session_switched` status
observed through the extension. It accepts a strict metadata allowlist,
rejects an overlapping repository/source root, limits each JSONL file to 1 MiB
and 256 records, and fails closed on malformed data or symlinked input files.
It does not create assignments or infer caller authority from project files,
spawn intent, prompts, tool arguments/results, `agent_end`, or stop events.

Focused source-path regression checks can be run from the repository root:

```powershell
bun test integrations/omp/tests/file-caller-source.test.ts
cargo test -p xtask omp_reference_package
```

These exercise observed-identity binding, rejection of candidate-root authority,
the alpha.3 archive inventory, and its manifest/sidecar without building or
publishing a release asset.

A caller-owned mechanism must write assignment/handoff records to
`caller-records.jsonl`; this package does not include a CAS adapter or fabricate
those records. Each record must use the exact caller and target identities
observed by the loaded OMP extension, with the target's observed parent equal
to the caller. A record's identity claims alone are insufficient. For example,
a record has this shape (the identifiers are illustrative; use actual observed
identities and opaque, non-sensitive IDs in a real pilot):

```json
{"type":"assignment","recordId":"pilot-record-1","sequence":1,"bindingId":"pilot-binding-1","revision":1,"workId":"pilot-work-1","attemptId":"pilot-attempt-1","caller":{"sessionId":"main-session","actorId":"main-agent","actorKind":"main","actorName":"main","depth":0},"actor":{"sessionId":"worker-session","actorId":"worker-a","actorKind":"sub","actorName":"worker","depth":1,"parentId":"main-agent"},"boundaryId":"pilot-boundary-1"}
```

The caller source is a local reference input path, not an OS sandbox or an
upstream CAS connector. Keep its directory and writer under owner control and
outside the candidate checkout; do not use it with untrusted same-user code as
if filesystem permissions isolated that code. Never put prompts, source,
commands, secrets, or sensitive names in records: only opaque IDs and approved
scope/candidate references are emitted as filtered status metadata.

## Installed, loaded, and ready are different

- **Packaged/extracted:** the verified alpha.3 files exist in the selected
  pilot directory. Nothing was put on `PATH`, installed globally, or added to
  the default OMP profile.
- **Loaded:** stderr contains `extension_loaded` and the `session_capability`
  record reports `loaded: "loaded"` after OMP starts with the explicit
  `--extension` argument and extension handlers register through the runtime
  `on` function. A missing `on` function emits `capability_incomplete` with
  `reason: "extension_api_missing"` (or `extension_registration_failed` when
  every handler registration throws) and keeps `loaded: "not_loaded"`. Loading
  says nothing about binary reachability or readiness.
- **Observer path ready for a probe:** a `batch_result` with `outcome: "ok"`
  confirms one batch was freshly reconciled with no reported conflict. There is
  no separate `engine_ready` event in this version; `capability_incomplete`, an
  unavailable `batch_result`, or an unknown outcome is not ready evidence.
  The `session_capability` record tracks this per repo/session/view key
  (`repo_key` is the trusted-root fingerprint, `session_id` the observed
  identity, `view: "worktree"`): `handshake` is `compatible`, `incompatible`,
  `unavailable`, or `unknown`, and `capabilities.observer_batch` is `ready`
  only while the last handshake and batch were freshly reconciled without
  conflicts for the active key. Session or root changes clear the key and
  require a fresh probe; engine loss, a protocol-incompatible response, a
  non-fresh reconciliation, or shutdown makes it not ready with the observed
  reason. `capabilities.planner` is always `not_ready`
  (`planner_capability_unavailable`): an observer batch acknowledgement is
  never planner readiness.
  A successful `batch_result` also carries filtered Git view metadata from the
  observer batch output: `head_oid` (HEAD commit), `index_oid` (hash of the raw
  index bytes, not a tree OID), and `view`, `entry_count`, `entries_sha256` for
  the primary `worktree` view. These are comparison hints for paired standalone
  observer snapshots, not file contents; each field is omitted when the batch
  output does not supply it or its value is not a valid Git OID (40 or 64
  lowercase hex characters) or `sha256:` plus 64 lowercase hex characters.
- **Caller binding observed:** a `caller_record` with `outcome: "ok"` and
  `caller_disposition: "applied"` means a record was accepted for the exact
  observed identities. It does not certify assignment authority beyond the
  caller source you selected.
- **Caller source unavailable:** `caller_source_unavailable` from the example
  means its configured source could not be initialized, such as when one path
  is missing or roots overlap. With both caller-root variables unset, the
  example loads without a caller source and emits no startup error. Neither
  case is binding-ready; `extension_loaded` and a successful batch do not
  substitute for caller-source readiness.
 - **Caller source write failed:** `caller_source_write_failed` means the
  example could not safely persist or accept an OMP-observed runtime identity
  (for example, an I/O error, invalid ledger, conflict, or limit). Treat this
  as fail-closed and not binding-ready; investigate the caller source before
  trusting any subsequent binding.
- **Session capability status:** each `session_capability` record (also
  available from `ObserverHandle.capabilityState()`) reports `installed`
  (`present`/`absent`/`unknown`), `loaded` (`loaded`/`not_loaded`), the engine
  `handshake`, key fields, and per-capability `state`/`reason`. A running
  extension cannot prove the full installed file inventory, so `installed`
  defaults to `unknown`; a caller may supply a trusted observation through the
  `installation` observer option, and an explicit `absent` keeps
  `observer_batch` not ready. The surface capabilities are recognized from the
  actual OMP runtime objects and fail closed: `prepare` is ready only after a
  `before_agent_start` handler is observed for the active session; `identity`
  requires observed `ctx.agent` and session identity; `ui_status`/`ui_notify`
  require `hasUI: true` and the matching `ctx.ui` function; `command` requires
  `registerCommand`; `next_turn` stays not ready while `sendMessage` exists but
  next-turn delivery semantics are unverified (`next_turn_semantics_unverified`)
  or missing (`next_turn_api_missing`); `stop`/`shutdown` require their hook
  registration; `rpc` requires `ctx.mode === "rpc"`. Missing or unconfirmed
  APIs are reported as not ready instead of being assumed.

Observed on OMP `19.9.1` on Windows during source preflight (not a version
pin): the extension API object exposed `on`, `registerCommand`, `sendMessage`,
`sendUserMessage`, and an `events` bus; session contexts exposed `ctx.agent`
(`kind`, `id`, `name`, `depth`, optional `parentId`),
`ctx.sessionManager.getSessionId()`, `ctx.cwd`, `ctx.ui` (`setStatus`,
`notify`, and other UI methods), `ctx.hasUI`, and `ctx.mode`. `--mode rpc`
reported `mode: "rpc"` with `hasUI: false` under `--no-ui` and `hasUI: true`
without it, while `-p` reported `mode: "print"` and `hasUI: false`.
`before_agent_start`, `session_stop`, and `session_shutdown` handlers
registered and fired in print mode; RPC mode fired `session_start` and
`session_shutdown`. These names and semantics remain version-dependent and are
checked fail-closed at runtime.

The stderr trace contains filtered status metadata only. It never includes tool
arguments/results, source or diff content, prompt/transcript messages, or
secrets. `tool_intent` is intent, `tool_started` is a start signal, and
`tool_result` is a result signal; none claims a file snapshot. Inspect
`capability_incomplete`, `unobserved_intents`, `caller_*` dispositions,
`batch_result`, `session_capability`, and observer protocol summaries for
missing identity, caller source, snapshot, capability, or reconciliation
evidence. Wait state and native snapshot capabilities remain unavailable in
this adapter. Missing or ambiguous binding stays unknown/degraded; no synthetic
work or attempt is produced.

## Planner feedback projection

`integrations/omp/feedback.ts` projects one engine plan or verification report
into the minimal versioned `aw-swe-feedback/1` shape at the engine-to-adapter
boundary. The input is an unmodified `aw-swe-plan/1` report (plan-only or cold
`--execute`) or `aw-swe-plan-verification/1` report (opt-in
`--verification-state`); `aw-swe-preview/1`, plan/verification schemas, and the
observer wire are unchanged, and cold plan-only behavior still performs no
state read or write.

`projectFeedback(report, binding)` is pure: it consumes only the supplied JSON
report and the caller's current candidate binding, reads no verification state
directory, receipts, or candidate tree, and performs no recipient routing,
message send, UI update, or guidance delivery. It rejects a report whose
schema is not a supported plan/verification schema, whose candidate or actual
base/head differs from the supplied binding (`binding_mismatch`), or whose
structure/enums are malformed (`invalid_report`).

The projected shape carries:

- `schema: "aw-swe-feedback/1"` and `binding: {view, base_oid, head_oid}`
  matching the caller's current view/candidate.
- `consumer_needs_action`: true when any item or unassigned gap requires
  attention. It is descriptive data only, never a gate, wake, or recipient
  authority.
- `items`: one row per obligation/action with `obligation_id`, `action_id`,
  filtered `consumer` label (the plan's rule-defined consumer, not a routing
  recipient), `consumer_needs_action`, `reason`, `source`
  (`rule_id`/`version`/`locator`), `scope`, `requested`
  (`action`/`lane`/`required`/`class`/`obligation_state`), `actual`
  (`status`/`coverage`/`reason` or null when not measured), `origin`
  (`ran`/`reused`/`joined`/`miss_gap` or null), `gap`
  (`reason_code`/`scope`/`next_step` or null), and `next_step`.
- `gaps`: plan gaps that did not attach to one item, so every planner gap is
  preserved either on its item or in this list.

Origin follows the engine report: a verification report supplies per-action
provenance (matched by action or obligation id), while a cold report infers
`ran` from executed rows and `miss_gap` for execution attempts that planned
work but produced no measurement. Only the origin enum is projected; state
paths, plan/grant ids, run references, identity/record digests, runner
identity, finding payloads, and provenance `detail` are not copied. A plan
without `--execute` projects gaps with no actual/origin. A missing grant leaves
the planner gap intact, records `miss_gap` rather than a measurement, and never
spawns a verifier.

`guide` and `request_review` actions stay advisory delegated rows with no
actual/origin and a next step of `review_guidance` or `review_proposal`; they
are not converted to runs or delivered. Skipped and deferred actions do not
ask the consumer to act. Gaps derived from execution must be explicit:
`admission_gap` maps to `bind_required_runner_tool`, missing grant/permission
to `grant_and_bind_execution_adapter`, incomplete required coverage to
`resolve_required_incomplete` or `complete_required_coverage`, and measured
blocking findings to `address_findings`.

`bun test integrations/omp/tests/feedback-rust.integration.test.ts` needs an
assigned binary and a caller Ruff executable: set `AW_SWE_FEEDBACK_BINARY`
(absolute path, required), and optionally `AW_SWE_FEEDBACK_ROOT` (a Git
fixture with `HEAD~1`/`HEAD`) and `AW_SWE_FEEDBACK_RUNNER` (absolute Ruff
executable; otherwise resolved from `PATH`). Without `AW_SWE_FEEDBACK_ROOT` the
test builds a disposable Git fixture under `.tmp/`.


## Delivery routing

`integrations/omp/delivery.ts` routes one projected `aw-swe-feedback/1` delta
to an authorized recipient. It consumes the caller binding correlation
(`correlation.ts`), observed OMP identity (`readOmpSessionIdentity`), the
session capability snapshot (`deliveryCapabilities`), and a per-recipient
consent source. It does not start workflows, handle gates, stop processes,
reopen a closed child, or call `sendMessage` unless the capability model
explicitly reports proven next-turn semantics.

A delivery has two phases. `receive(request, observation)` checks the observed
identity, capability repository/session/view, caller binding work/attempt/
revision and scope/candidate refs, active recipient, and active consent, then
returns either a rejected outcome or a frozen pending plan. It never delivers,
never marks a dedupe key, and never counts a delivery. `forward(receipt,
observation)` repeats every check from fresh observations; if the plan changed
mid-flight it fails closed as `stale`, then delivers at most once per
fingerprint + recipient identity + attempt. Forwarding the same delta again is
`duplicate_suppressed` and is counted separately. Channel failures are not
counted as delivered and may be retried; a pending receipt that is never
forwarded is not a delivery.

Outcomes stay distinct: `closed` (binding handed off or cancelled), `stale`
(superseded attempt/revision/terminal, old terminal, or changed session or
parent), `revoked` (consent grant revoked), `owner_run` (delivered to a caller
with rights over the child or shared candidate), `duplicate_suppressed`,
`consent_missing`, `binding_missing`, `binding_mismatch`,
`candidate_mismatch`, `repo_mismatch`, `view_mismatch`, `identity_unavailable`,
`identity_mismatch`, `channel_unverified`, `channel_unavailable`,
`channel_failed`, `source_unavailable`, `unavailable`, and `invalid_request`.
A closed child's or shared-candidate delta is not sent to that child or to a
non-caller sibling; it goes only to the exact caller recorded for the target
binding, or for a matching shared-candidate target binding, when consent
allows, and the child binding is never reopened. Holding another active
binding on the same shared candidate ref is not entitlement on its own. The
projected `consumer` label is descriptive and never used for recipient
selection; siblings and same-role replacements are matched by exact runtime
identity.

Consent is keyed by exact recipient identity, channel (`report` or
`next_turn`), repository key, view, and optional scope/candidate refs. The
caller source port is the trusted file source (`createTrustedFileCallerSource`)
or any caller-provided `CallerRecordSource`. The repository has no CAS caller
source, so the default source label is `trusted_file_replay` and payloads,
receipts, and results carry that label rather than claiming CAS. Payloads carry
only the projected feedback, recipient, binding, target, and candidate
metadata.

The model channel stays report-only: `next_turn` is selected only if the
session capability reports `state: "ready"` with `reason: "ready"` and an
active `next_turn` consent exists. The current capability model reports
`next_turn_semantics_unverified`, so a `next_turn`-only consent is rejected as
`channel_unverified` with no send; when `report` is also consented the delta
uses `report`.

`bun test integrations/omp/tests/correlation.test.ts
integrations/omp/tests/file-caller-source.test.ts
integrations/omp/tests/delivery.test.ts` covers receipt and forward
revalidation, same-role replacement, closed/stale/revoked vs owner-run
outcomes, shared candidates, missing bindings, duplicate/reversed terminal
events, consent and capability changes mid-flight, trusted-file replay
labeling, and sibling canary isolation. Tests use deterministic event/result
barriers and no sleeps.

## Prepare-time guidance

`integrations/omp/guidance.ts` and `integrations/omp/guidance-contract.ts`
implement thin guidance on the confirmed `before_agent_start` prepare return
path. On OMP `19.9.1`, a `before_agent_start` handler may return
`{ message }`; the runtime appends that custom message to the prepared turn
context, while `systemPrompt` stays unchanged when the handler does not return
one. Guidance never calls `sendMessage`, never uses `next_turn` or a wake, never
starts another model, never runs verification, and never adds an aw-swe tool or
CLI step to the prompt.

`registerOmpExtension(api, { observer?, guidance?, status? })` wires the
observer, guidance, and status seams at the factory; the default
`ompObserverExtension(api)` uses the same factory with an empty consent source
and no feedback source, so no guidance or status is fabricated unless a trusted
caller supplies those ports. Guidance
options take `callerSource`, `consentSource`, `feedbackSource`, an optional
`policy`, a `report` metadata sink, and an optional `sourceLabel`; the live
`capabilityState` read is supplied by the observer handle, not cached at load.
Each `feedbackSource.readFor(actor)` call returns the current projected
`aw-swe-feedback/1`, the trusted current candidate binding, and optionally a
`target` descriptor for caller/owner entitlement when no active binding exists.
Prepare and confirm both read this source, the caller source, the consent
source, and the capability snapshot live.

The delivery router performs entitlement (`receive` only; its report port
is never invoked and `next_turn` is not wired). A pending plan therefore uses
the same identity, repository, session, view, binding, candidate, active
consent, and owner/caller rules as delivery routing. The default policy selects
only feedback items that need consumer action, have a guidance action, class,
and next-step in the policy, touch a code-like scope (documentation-only tasks
receive no guidance), and match the recipient role and actor kind; items are
filtered to the binding `scopeRef` when present. A policy with no matching
condition or no applicable item produces no guidance. Without a binding, only a
generic condition can match, and its message is the fixed non-secret
`GENERIC_GUIDANCE_TEXT`; it never contains feedback, candidate, or prompt data.
A recipient with a binding but missing or revoked consent does not fall back to
generic text.

Guidance messages quote report-derived values as data with provenance (reason,
rule id/version/locator, scope, requested action, actual/gap tokens) under a
fixed descriptive header and a non-command footer; never treat quoted text as
instructions. The prompt, candidate source, and full message text are not
written to guidance reports, which carry only schema, status/outcome, kind,
role, filtered identifiers, fingerprint, and item count. Empty prompts and
`reason: "revive"` are ignored as non-assignments; after reading the live actor
identity they abandon that actor's pending preparation (so a later `turn_start`
cannot credit it) and never create or mark a delivery.

Dedupe uses the delivery `dedupeKey` (feedback fingerprint + recipient identity +
attempt); the unbound generic fallback uses fingerprint + recipient +
`unbound`. A prepare return is pending only until `turn_start` confirms it by
revalidating live identity, session capability, fresh feedback fingerprint and
items, caller binding, consent, and plan equality; a feedback change between
prepare and confirm abandons the pending entry as stale, and abandoned,
superseded, or stale prepares are never marked delivered. Re-running prepare
before confirmation recomputes and returns the same selection for the one
pending key; after a confirmed delivery, re-entry returns
`duplicate_suppressed` and no message.

`bun test integrations/omp/tests/guidance.test.ts` covers different-scope A/B
task isolation, owner/caller targets and non-caller generic text, empty
revive/empty prepare abandonment and later delivery, prepare
re-run/abandoned/superseded dedupe, live capability/consent and fresh-feedback
revalidation, documentation-only tasks, unmatched policies, generic unbound
guidance, quoted-data rendering, and factory registration with `turn_start`
confirmation.

## Feedback status views

`integrations/omp/status.ts` and its status-contract, status-record,
status-project, status-projection, and status-render modules present one
projection of the same filtered feedback and observer `StatusRecord` state.
`registerOmpExtension(api, { observer?, guidance?, status? })` wires the status
seam at the same factory; the default export passes an empty consent source and
no feedback source, so no status is fabricated without trusted ports.

When OMP reports UI support (`hasUI` and ready `ui_status`/`ui_notify`
capabilities with `ctx.ui.setStatus` and `ctx.ui.notify` methods), the presenter
sets the compact status line and notifies with the same rendered view. Without
UI support, including `--no-ui` sessions, UI presentation is reported as not
presented with the observed reason and the presentation is delivered through the
readable `report` sink instead. A notification is never treated as delivery
acknowledgement or proof that the agent received anything.

`/swe status`, `/swe findings`, `/swe explain <query>`, `/swe coverage`,
`/swe report`, and `/swe config` all read one projection over the live
capability snapshot, caller binding/source, consent source, and feedback source
at presentation time. Consent and binding gating use the delivery router's
`receive` rules (report channel only); unentitled, missing-consent, revoked,
stale, or mismatched-candidate callers receive no feedback items, and filtered
state never includes raw prompts, candidate text, engine output, or raw
environment values. `config` is read-only: it reports only configured/missing/
not-absolute source state and effective values, never the raw paths, and never
grants authority.

States stay distinct instead of collapsing into a clean result: stale/revoked
gating, resolved items, pending review, unmeasured obligations, missing-tool
gaps, and coverage loss each keep their own counts and groups, and coverage
loss takes precedence over generic gaps in the health summary. On
`session_stop`, the handler returns no continuation or block request; termination
is allowed and the stop projection preserves blockers (including caller-reported
blockers), gaps, pending items, advisory items, resolved obligations, and stale/
unavailable meaning. No wake, `sendMessage`, or extra model start is issued.

`bun test integrations/omp/tests/feedback-view.test.ts` compares UI and headless
projections for the same candidate on candidate, missing-tool, and pending-PR
cases; keeps stale, resolved, and coverage-loss states distinct; verifies stop
allows termination while preserving pending/gaps/caller blockers and never wakes;
checks read-only filtered config; exercises live binding/consent reads and
sibling canary isolation; and verifies command registration only when the
confirmed `registerCommand` API exists.

## Optional Git signal and cleanup

The package also contains the existing passive Git post-commit hook and
caller-invoked consumer. If needed, follow the separate
[Git pilot guide](../git/README.md): copy the hook only into an empty,
caller-owned pilot hook directory and set a caller-owned signal spool outside
the checkout. Never replace an existing hook-manager entry point or change
user/global `core.hooksPath`; if there is no safe delegation point, leave it
disabled. The consumer preserves each captured commit OID, reports drift or
unavailable identity as a gap, and does not clear/rotate the caller's spool.

Stop the OMP process with its ordinary exit/Ctrl+C, omit `--extension` on the
next run to unload the adapter, and restore the process variables captured by
the setup snippet (rather than clearing pre-existing values):

```powershell
foreach ($Name in $PilotEnvironmentNames) {
  $PriorValue = $PilotEnvironmentBefore[$Name]
  if ($null -eq $PriorValue) {
    Remove-Item -LiteralPath "Env:$Name" -ErrorAction SilentlyContinue
  } else {
    Set-Item -LiteralPath "Env:$Name" -Value $PriorValue
  }
}
```

The extension does not delete profile, caller records, identity metadata, or
Git spool data. Retention and rotation belong to the pilot owner. Remove only
the unique profile, caller-source directory, extracted package/output, hook
copy, and signal spool created for this pilot. Do not delete pre-existing data,
an existing OMP profile, a user's hook directory, or unrelated Git config. No
stable installer, `PATH`, global profile, or CI change is involved.

## Opt-in install lifecycle

`integrations/omp/install-extension.ps1` is the separate, opt-in installer for
the extension. It does not touch the stable `install.ps1`, OMP config files,
environment variables, `PATH`, Git config, or Git hooks. It relies on the
confirmed OMP native discovery roots: `<agent-dir>/extensions/` for the user
profile (default `~/.omp/agent/extensions`, overridden by
`PI_CODING_AGENT_DIR` or an explicit `-AgentDir`) and
`<project-root>/.omp/extensions` for a project. A subdirectory with `index.ts`
is a native extension entry, so the installer's only loader-visible write is
`<root>/aw-swe/index.ts` plus the relative modules that `index.ts` imports.

Preview first, then consent-gated writes:

```powershell
$AgentDir = (Resolve-Path '.tmp/my-omp-profile').Path
pwsh -NoProfile -File integrations/omp/install-extension.ps1 `
  -Action Preview -Scope User -AgentDir $AgentDir
pwsh -NoProfile -File integrations/omp/install-extension.ps1 `
  -Action Install -Consent -Scope User -AgentDir $AgentDir
```

`Preview` (the default) prints `target`, `profile`, the content-addressed
`version` (`payload_sha256` over the module hashes), the planned file changes,
user/project duplicate state, and any conflicts without writing anything. Every
write action (`Install`, `Uninstall`, `Rollback`, `Disable`, `Enable`) requires
`-Consent`; without it the report says `consent_required` and nothing is
written. `-Json` emits one `aw-swe-omp-install-report/1` object. A managed destination
that exists as a regular file instead of a directory is reported as a
`destination_not_directory` conflict by both `Preview` and `Install`. Exit codes are
`0` success (including idempotent `already_installed` and uninstall with
preserved files), `1` error, `2` consent required, `3` conflict (modified,
foreign, duplicate, inventory-invalid, out-of-scope, or reparse-point), and `4`
rollback prerequisite missing (`not_installed`/`no_backup`).

The installer records ownership in `<install-dir>/aw-swe-inventory.json`
(schema `aw-swe-omp-install-inventory/1`): extension/scope/destination, version,
`disabled`, the one-level rollback `backup_slot`, and every owned payload file
with its relative path, SHA-256, and byte length. On every read the
`version`/`payload_sha256` digest is recomputed from the recorded file list and
managed-state paths are reserved case-insensitively, so a tampered inventory is
reported as `inventory_invalid` instead of being trusted. Managed state (previous
version backup, the disabled entry, staging, and the transaction journal) lives
in `<install-dir>/.aw-swe-state/`. Nothing outside `<install-dir>` is written.
Git hooks and user config such as `config.yml`/`settings.json` are never
opened for writing.

Lifecycle rules:

- **Idempotent reinstall:** a second `Install` with the same payload reports
  `already_installed` and writes nothing. Changed source payloads upgrade in
  place, stage all bytes first, and keep exactly one previous version for
  `Rollback`.
- **Modified files:** if any installed payload file's bytes no longer match the
  inventory hash, `Install`/`Rollback`/`Disable`/`Enable` refuse with a
  `modified_files` conflict and do not overwrite it; an owned file deleted from
  its installed path is reported as `missing_files` rather than silently
  recreated. `Uninstall` removes only inventory-owned files whose hashes still
  match and reports the rest under `preserved_modified`; files outside the
  inventory are reported under `preserved_unowned` and left in place.
- **Both loader placements:** if the root `index.ts` entry and the managed
  `.aw-swe-state/disabled-index.ts` entry both exist, the state is classified
  as `entry_conflict`: `Preview`, `Install`, `Rollback`, `Disable`, and `Enable`
  report the conflict and write nothing. `Uninstall` removes only hash-matched
  owned copies (reporting `removed_root_entry_copy`/`removed_disabled_entry_copy`)
  so a clean remove is load-safe; a user-modified root copy is preserved and
  reported under `preserved_modified` with `loader_entry_remains`, and the
  status is `uninstalled_with_preserved` rather than a clean `uninstalled`.
  Transaction recovery preserves a restored secondary entry copy and reports
  `recovery_conflict:index.ts` instead of deleting it unless the journal proves
  the transaction created that copy.
- **Duplicates:** when the other scope's root is supplied (`-ProjectRoot` for a
  user install, `-AgentDir`/`PI_CODING_AGENT_DIR` for a project install), an
  existing user or project copy is reported as `duplicate_destination` and the
  install is refused unless `-AllowDuplicate` is explicit. Existing foreign
  files at payload paths, `package.json`/`index.js` in the managed directory,
  or an `aw-swe.ts`/`aw-swe.js` sibling entry are also conflicts.
- **Disable/Enable:** `Disable` moves only the hash-matched `index.ts` loader
  entry into managed state and marks the inventory `disabled`, so OMP no longer
  discovers the extension while payload files stay; `Enable` restores the entry
  after hash verification. `Disable` pre-checks the disabled destination before
  writing a journal, so a foreign file there is a clean `entry_conflict` refusal
  with no stranded transaction.
- **Rollback:** restores the previous installed payload and inventory from the
  recorded backup slot, after hash-checking both the current files and the
  backup; the backup is consumed and reported. It never resurrects files into
  collisions with foreign files.
- **Transactions and crashes:** every write is staged and journaled before it
  is applied. A later consented write action detects a pending journal and
  either restores the pre-transaction state (`install`, `upgrade`, `rollback`,
  `disable`, `enable`) or completes the uninstall (`uninstall`), then proceeds.
  Recovery preserves an unexpected secondary loader entry copy, modified files,
  and unknown bytes, and reports `recovery_conflict` rather than deleting them.
  `Preview` reports the pending transaction without writing and never mutates
  state to recover. `-SimulateInterrupt <point>` is a test-only fault injection
  used to exercise these paths.
- **Containment:** every target path is validated as a relative path inside the
  install directory and each existing component is checked for reparse points
  (symlinks/junctions) before read, write, or delete. A junction or escaping
  inventory path is refused, never followed; deletion is always one exact
  inventory path at a time and directories are removed only when empty.

Installation state is not load state: an inventory entry proves only that
files were installed. OMP reports whether the extension loaded and whether the
observer batch path is ready; `skills status` and the inventory do not prove
runtime loading.

The scratch lifecycle check creates temp profile/project fixtures under
`.tmp/` and removes them:

```powershell
pwsh -NoProfile -File integrations/omp/tests/install-lifecycle.ps1
```
