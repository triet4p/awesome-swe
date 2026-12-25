# Doctor counters input and doctor/coverage reports

Source of truth: `crates/swe-model/src/counters.rs`
(`Evaluation`, `EvaluationOutcome`, `DispositionEvidence`,
`RuleCounters`), `crates/swe-app/src/registry.rs`
(`DoctorOutcome`, `FixtureReplay`), and
`crates/swe-app/src/coverage.rs` (`CoverageReport`,
`CoverageRow`, `CoverageLanguage`, `CoverageStatus`).
Diagnostics inside these reports are the registry
`Diagnostic` shape (`code`, `severity`
`error|warning|note`, optional `rule_id`, optional `path`,
`message`).

Unknown-field semantics: `Evaluation`, `EvaluationOutcome`,
`DispositionEvidence`, and `RuleCounters` are plain serde
structs with no `deny_unknown_fields`; unknown keys in the
counters input are ignored. Optional disposition counters
on `RuleCounters` are omitted from serialization unless
evidenced — core counters always serialize.

### Evaluation (doctor `--counters` input)

The input file is a JSON **array** of `Evaluation` values.

| Field | Type | Required | Constraints | Semantics |
|---|---|---|---|---|
| `rule_id` | string | Yes | — | Rule that was evaluated |
| `project` | string | Yes | — | Project the evaluation ran in |
| `rule_version` | string | Yes | — | Rule version evaluated |
| `outcome` | EvaluationOutcome | Yes | See `EvaluationOutcome` | How that unit ended; derives retirement evidence for transitions |

### EvaluationOutcome

Externally tagged JSON (`serde` default), snake_case variant
names:

| Value | Type | Semantics |
|---|---|---|
| `not_applicable` | unit | The rule does not apply to this unit |
| `incomplete` | unit | Applies, but did not complete (skipped, timed out, …) |
| `completed` | object `{ "fired": <u64> }` | Completed; `fired` findings observed pre-downgrade |

### RuleCounters

| Field | Type | Required | Constraints | Semantics |
|---|---|---|---|---|
| `rule_id` | string | Yes | — | Rule id |
| `project` | string | Yes | — | Project |
| `rule_version` | string | Yes | — | Rule version |
| `applicable` | integer | Yes | `>= 0` | Units the rule applied to |
| `executed` | integer | Yes | `>= 0` | Units that completed |
| `fired` | integer | Yes | `>= 0` | Findings counted (pre-downgrade) |
| `suppressed` | integer | No (omitted when absent) | Only from consumer-supplied `DispositionEvidence` | Disposition counter: suppressed |
| `fixed` | integer | No (omitted when absent) | Only when evidenced | Disposition counter: fixed |
| `false_pos` | integer | No (omitted when absent) | Only when evidenced | Disposition counter: false positives |
| `baseline` | integer | No (omitted when absent) | Only when evidenced | Disposition counter: baselined |

### DoctorOutcome (`doctor --json`)

| Field | Type | Required | Constraints | Semantics |
|---|---|---|---|---|
| `diagnostics` | Diagnostic[] | Yes | — | Catalog lint, replay, transition, and grant diagnostics |
| `replays` | FixtureReplay[] | Yes | — | One row per active legacy-profile record replayed |
| `lock` | LockResult | Yes | See Lock result; `expected_digest`/`actual_digest` omitted when not applicable | Verification of `aw-swe.lock` beside the catalog snapshot, computed from the snapshot files themselves (never from fixture replay) |
| `exit_code` | integer | Yes | `0` clean \| `1` any error diagnostic (including a lock mismatch/invalid) \| `2` a required replay could not complete (e.g. below-minimum pinned Ruff) or an exceptions snapshot could not be resolved/read | Derived process exit code |

### Lock result

The structured `lock` result on `DoctorOutcome`. Status meanings:
`matched` (snapshot inventory digest equals the lock digest),
`mismatch` (digests differ), `invalid` (the lock is unreadable,
malformed, or missing its `[catalog] digest`), and `not_pinned`
(the snapshot carries no lock at all — a structured note only, with
no diagnostic and no exit-code change). On `mismatch`/`invalid`,
doctor additionally emits one error diagnostic — code
`lock-mismatch` / `lock-invalid`, path `aw-swe.lock`, message
naming the expected and actual digests where applicable — which
drives the non-zero exit. These diagnostic codes are the lock
findings' counter identity in doctor output: lock verification
emits no `RuleCounters` rows. The lock format and digest
definition are in the `aw-swe-lock.md` reference.

| Field | Type | Required | Constraints | Semantics |
|---|---|---|---|---|
| `status` | string | Yes | `matched` \| `mismatch` \| `not_pinned` \| `invalid` | Lock verification outcome for the snapshot |
| `expected_digest` | string | No (omitted when not applicable) | Hex digest | Catalog digest recorded in the lock |
| `actual_digest` | string | No (omitted when not applicable) | Hex digest | Catalog digest recomputed from the snapshot's `rules/*.toml` inventory |
| `snapshot_source` | string | Yes | `directory` \| `ref`; `directory` for the current directory-based doctor API | Which snapshot the lock was verified against |

### FixtureReplay

| Field | Type | Required | Constraints | Semantics |
|---|---|---|---|---|
| `rule_id` | string | Yes | — | Record replayed |
| `verifier` | string | Yes | — | Verifier kind that replayed it |
| `red_complete` | boolean | Yes | — | Red fixture replay completed |
| `red_fired` | boolean | Yes | — | Red fixture fired the rule |
| `green_complete` | boolean | Yes | — | Green fixture replay completed |
| `green_fired` | boolean | Yes | — | Green fixture fired the rule (must be false to prove promotion) |

### CoverageReport (`doctor --coverage --json`)

| Field | Type | Required | Constraints | Semantics |
|---|---|---|---|---|
| `base` | string | No (null when unresolved) | — | Resolved base OID from the mandatory check session |
| `head` | string | No (null when unresolved) | — | Resolved head OID |
| `rows` | CoverageRow[] | Yes | Only declared languages contribute rows | Per-language/axis coverage evidence |
| `diagnostics` | Diagnostic[] | Yes | Full-profile catalog lint diagnostics | Catalog problems beside the rows |
| `exit_code` | integer | Yes | `2` when any row is a gap or the mandatory session did not complete, else `1` on catalog-lint errors, else `0` | Derived process exit code |

### CoverageRow

| Field | Type | Required | Constraints | Semantics |
|---|---|---|---|---|
| `language` | enum | Yes | `python` \| `rust` \| `java` \| `cpp` | Floor language this row measures |
| `rule_id` | string | Yes | — | Catalog rule bound to this axis |
| `verifier` | string | Yes | — | Verifier kind for the axis |
| `status` | enum | Yes | `covered` \| `gap` | `covered` only when binding, extraction, and the observed run all completed |
| `requested` | string[] | Yes | — | Targets/evidence requested for this axis |
| `covered` | string[] | Yes | — | Targets the observed run actually covered |
| `gaps` | string[] | Yes | Non-empty when `status` is `gap` | Why the remainder is a gap |

## Worked example

Counters input (`doctor --counters counters.json`):

```json
[
  { "rule_id": "SUP-001", "project": "example", "rule_version": "1",
    "outcome": { "completed": { "fired": 2 } } },
  { "rule_id": "SUP-003", "project": "example", "rule_version": "1",
    "outcome": "not_applicable" }
]
```

Rule counters row (disposition counters absent):

```json
{ "rule_id": "SUP-001", "project": "example", "rule_version": "1",
  "applicable": 3, "executed": 3, "fired": 2 }
```
