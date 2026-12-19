# Receipt context JSON (caller-approved input)

Source of truth: `crates/swe-app/src/receipt/types.rs`
(`Context`, `ScopeRef`, `RequiredEvidence`, `View`;
`CONTEXT_SCHEMA`). The context is caller-supplied: every
expected value a verify trusts comes from here, supplied
independently of the receipt being produced.

Exact version string: `version` must be
`aw-swe-receipt-context-v1`.

Unknown-field semantics: `deny_unknown_fields` — any key
outside the tables below is rejected. Optional fields carry
serde defaults (absent = empty/none/false) as noted per row.

### Context

| Field | Type | Required | Constraints | Semantics |
|---|---|---|---|---|
| `version` | string | Yes | Exactly `aw-swe-receipt-context-v1` | Context schema version |
| `work_id` | string | Yes | — | Work identity the receipt binds |
| `attempt_id` | string | Yes | — | Attempt identity within the work |
| `repo_id` | string | Yes | — | Repository identity, e.g. `owner/repo` |
| `base_oid` | string | Yes | Full commit OID (40 or 64 hex) | Approved base the delta is measured from |
| `target_ref` | string | Yes | — | Ref the checkpoint phases expect to move |
| `expected_head_oid` | string | No | Full commit OID when present | Head OID the caller expects; absent = unconstrained |
| `scope` | ScopeRef | Yes | See `ScopeRef` | Approved scope manifest reference |
| `foreign_paths` | string[] | No (default `[]`) | Exact repo-relative paths | Out-of-scope delta the caller declares; reported distinctly, never part of the candidate inventory |
| `view` | enum | No | `worktree` \| `index` \| `head` | Observed view for the phase; absent defaults per command |
| `criteria` | string[] | No (default `[]`) | — | Criterion set a review must bind |
| `required_evidence` | RequiredEvidence[] | No (default `[]`) | See `RequiredEvidence` | Machine checks whose evidence the review phase requires; taken from this caller list, never from the records being verified |
| `reviewer_id` | string | No | — | Reviewer identity expected for the review phase |
| `assessment_id` | string | No | — | Assessment (cycle/round) identity expected |
| `operator_id` | string | No | — | Operator identity expected for checkpoint phases; the value is an expectation, never proof of sender |
| `checkpoint_partitions` | string[][] | No (default `[]`, omitted when empty) | One inner list per commit, in commit order | Ordered stack partitions the operator may commit; empty declares the derived single-commit expectation |
| `expected_tip_oid` | string | No | Full commit OID when present | Tip the target ref must resolve to after checkpoint commits |
| `expected_review_digest` | string | No | SHA-256 hex when present | Review-record digest the checkpoint phases must bind |
| `protected_required` | boolean | No (default `false`, omitted when false) | — | Whether a protected-inputs report bound to the exact base/head pair is required (enforced post-checkpoint) |
| `protected_report_sha256` | string | No | SHA-256 hex of the exact report bytes when present | Protected report digest the caller accepts |

### ScopeRef

| Field | Type | Required | Constraints | Semantics |
|---|---|---|---|---|
| `task` | string | Yes | Safe task slug | Scope manifest task |
| `oid` | string | Yes | Full commit OID (40 or 64 hex) | Commit at which the manifest is read |

### RequiredEvidence

| Field | Type | Required | Constraints | Semantics |
|---|---|---|---|---|
| `criterion_id` | string | Yes | — | Criterion this check covers |
| `check` | string | Yes | — | Machine check name whose evidence is required |

### View

| Value | Semantics |
|---|---|
| `worktree` | Raw worktree bytes |
| `index` | Staged blob bytes actually in the index |
| `head` | Blobs in a head tree |

## Worked example

```json
{
  "version": "aw-swe-receipt-context-v1",
  "work_id": "R9.S1.T03",
  "attempt_id": "1",
  "repo_id": "triet4p/awesome-swe",
  "base_oid": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
  "target_ref": "main",
  "scope": {
    "task": "R9.S1.T03",
    "oid": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
  },
  "view": "head",
  "criteria": ["C1", "C2", "C3", "C4"],
  "required_evidence": [
    { "criterion_id": "C3", "check": "skills-content" }
  ],
  "reviewer_id": "reviewer-1",
  "assessment_id": "assessment-1"
}
```
