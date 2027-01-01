# Shadow plan report JSON (`plan --json`)

Source of truth: `schema/plan-v1.schema.json` and
`crates/swe-report/src/plan.rs` (`PlanReport`, `PlanView`, `ActualView`).
This is a separate surface: `schema/preview-v1.schema.json` belongs to
`preview`, and `schema/context.schema.json`, `schema/result.schema.json`,
`schema/observer-v1.schema.json`, and check/receipt v1 formats remain
unchanged. Never reinterpret a check verdict, preview explanation, or
receipt as a plan report.

**Version and major-version policy:** the top-level `schema` is the
exact string `aw-swe-plan/1` (major `1`), and an optional execution
shadow's `schema` is `aw-swe-plan-actual/1`. A consumer must reject an
unrecognized major before interpreting any field; a missing required
field is never treated as an older or newer compatible shape.

**Unknown-field policy:** every defined object has
`additionalProperties: false` — unknown properties are rejected,
including a `verdict` or `pass` field outside the bounded execution
shadow. Optional forward-compatible additions belong only in
`extensions`, a map with at most 16 keys matching
`^[a-z0-9][a-z0-9._-]{0,63}$`; unknown extension keys are ignored by
v1 consumers.

`--json` writes one report object to stdout; fixed, filtered
diagnostics go to stderr. Exit `0` means a plan was formed or read —
never a code pass, coverage claim, or approval. With `--execute`, exit
`0` is an execution-shadow `pass` on the exact boundary only, `1` is
`blocked`, and `2` is `incomplete` or a usage error (no report emitted
on a usage error). `actual.authority` is always
`execution_shadow_only`: never review, integration, or merge authority.

## Root (`PlanReport`)

| Field | Type | Required | Constraints | Semantics |
|---|---|---|---|---|
| `schema` | string | Yes | `aw-swe-plan/1` | Versioned schema identifier and major version |
| `plan_id` | string | Yes | Non-empty | Deterministic digest of boundary, bound candidate, and planned actions; contains no absolute paths or content |
| `boundary` | string | Yes | `read_only`, `trigger`, `deadline`, `handoff` | Caller-owned boundary at which obligations are evaluated |
| `candidate` | object | Yes | See `Candidate` | Exact bound identities; no absolute paths or content |
| `plan` | object | Yes | See `Plan` | Pre-run obligations, actions, gaps, and required completeness |
| `actual` | object | No | See `Actual` | Present only with `--execute`; execution shadow on the exact boundary |
| `extensions` | object | No | See unknown-field policy | Optional additive data ignored by v1 consumers |

## Candidate (`CandidateView`)

| Field | Type | Required | Constraints | Semantics |
|---|---|---|---|---|
| `view` | string | Yes | `local`, `base_head` | Local reference view or bound full-OID pair |
| `base_oid` | string or null | Yes | Full lowercase OID or null | Required non-null for `base_head`; never derived from head |
| `head_oid` | string or null | Yes | Full lowercase OID or null | Required non-null for `base_head`; proposal, never approval |

## Plan (`PlanView`)

| Field | Type | Required | Semantics |
|---|---|---|---|
| `obligations` | array of `Obligation` | Yes | Pre-execution ledger rows: `obligation_id`, `rule_id`, `version`, `source`, `class` (`required`/`advisory`), `consumer`, `deadline`, `state` (`selected`/`skipped_not_applicable`/`gap`/`undetermined`), `reasons` |
| `actions` | array of `ActionRow` | Yes | `action_id`, `obligation_ids`, `action` (`run`/`skip`/`defer`/`report_gap`/`guide`/`request_review`), `required`, `boundary`, `scope`, `reason`, `prerequisites` |
| `gaps` | array of `Gap` | Yes | `reason_code`, `scope`, `next_step`; unresolved facts never become a skip or pass |
| `required_complete` | boolean | Yes | False when a required obligation is a gap or authority conflicts remain; blocks execution shadow pass |

## Actual (`ActualView`)

| Field | Type | Required | Semantics |
|---|---|---|---|
| `schema` | string | Yes | Exact `aw-swe-plan-actual/1` |
| `status` | string | Yes | `pass`, `blocked`, or `incomplete` on the exact boundary |
| `boundary`, `base_oid`, `head_oid` | string / OID | Yes | Must match the bound plan; a mismatch is `incomplete`, never pass |
| `authority` | string | Yes | Always `execution_shadow_only` |
| `runner` | object | Yes | `name`, `version`, `digest` (optional), `process_count`, `materialized_count`; filtered caller-bound runner identity |
| `executed` | array of `Executed` | Yes | `action_id`, `status`, `coverage` (`discharged`/`not_discharged`), `tool`, `targets`, fixed `reason`; pass requires all executed rows `pass` and `discharged` |
| `findings` | array of `Finding` | Yes | Filtered `rule_id`, `severity`, `path`, `reason_code`; pass never carries findings |
| `required_incomplete` | array of strings | Yes | Required action IDs without discharged observation; pass requires an empty list |
| `reasons` | array of strings | Yes | Fixed filtered reason codes such as `missing_runner_spec`, `required_gap`, `digest_bound`, or `observed_clean` |

## Caller-owned runner spec (`aw-swe-plan-runner/1`)

The `--execute` flag is a request only, never a grant. A caller supplies
`--runner-spec <file>` from outside `--root` with:

```json
{
  "schema": "aw-swe-plan-runner/1",
  "boundary": "handoff",
  "base": "<full-base-oid>",
  "head": "<full-head-oid>",
  "runner": {
    "executable": "<absolute path outside --root>",
    "argv": ["-I", "<caller-owned script>"],
    "version": "1.0.0",
    "digest": "<optional sha256 hex>"
  },
  "permissions": { "native": true, "external": false, "model": false },
  "scopes": [{
    "rule_id": "CFG-002",
    "verifier": "native:ruff:pin",
    "tool_version": "0.11.13",
    "granularity": "file_local",
    "narrowing_proof": "unproven",
    "consumer_coverage_proof": "unproven",
    "widening": "none",
    "targets": ["src/app.py"]
  }],
  "batch": { "dirty_paths": ["src/app.py"] },
  "scratch": "<absolute path outside --root>",
  "external": {
    "contracts": [{
      "name": "caller-gate",
      "kind": "declared_gate",
      "revision": "<full-base-oid>",
      "digest": "<sha256 of the trusted contract file>",
      "contract_path": "<absolute path outside --root>",
      "argv": ["<absolute permitted executable>", "--version"],
      "applies": ["src/app.py"],
      "declared_rules": ["CFG-002"],
      "delegate": "host_bound_trusted",
      "timeout_millis": 60000,
      "output_cap_bytes": 262144
    }],
    "permitted": [{
      "name": "caller-gate",
      "kind": "declared_gate",
      "executable": "<absolute path outside --root>",
      "digest": "<sha256 of the contract file>",
      "executable_digest": "<sha256 of the executable>",
      "base_oid": "<full-base-oid>"
    }]
  }
}
```

Exact boundary/base/head binding is mandatory. `runner.executable`,
`scratch`, and the tool root containing the executable must resolve
outside `--root`; candidate `PATH` and cwd are never used.
`permissions.model` must be false, and at least one of `native` or
`external` must be true; `native` gates internal and native lanes,
`external` gates external/plugin lanes, and delegated or unadapted lanes
cannot be executed. Optional `scopes` bind caller-owned verifier
evidence to a `rule_id` or a zero-based `obligation_index` for domain
obligations; malformed or unknown targets are rejected. An optional
`batch` of `dirty_paths` supplies the caller batch required by a
`handoff` boundary; without it handoff reports a gap with zero spawns.
An optional digest is checked against the executable bytes before any
measurement. Native discovery must resolve to the exact absolute
executable named by `runner.executable` (or its declared digest); a
different file in the same tool directory is refused with
`digest_mismatch` and zero spawns. An optional `external` grant supplies
caller-owned trusted contract bytes (`contract_path` plus `digest`) and
a permitted invocation list (`executable` plus `executable_digest`,
bound to the same `base_oid`); it requires `permissions.external: true`
and is verified outside `--root` before admission. Rules named in
`declared_rules` are bound to the `external` lane; if `permissions.external`
is false, that lane refuses with `permission_not_granted` and zero
spawns. Execution invokes internal predicate measurements, native
admission/run, and external admission/run; `actual` rows and discharge
come only from those measured results, never from caller-echoed rows.
`blocked` means a required action was measured and produced a finding;
`incomplete` means a required action lacks a discharged observation,
including a `pass` row with `not_discharged` coverage. A failed bound
head-content or diff extraction populates unchecked `missing_targets`,
reports the fixed `bound_content_extraction_gap` reason, and yields
`incomplete`; a genuine deletion-only hunk is not an extraction failure.
