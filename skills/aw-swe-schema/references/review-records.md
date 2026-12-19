# Evidence, review, and protected-review records

Source of truth: `crates/swe-app/src/receipt/bindings.rs`
(`EvidenceRecord`, `ReviewRecord`, `ReportPointer`, schemas
`aw-swe-receipt-evidence-v1` / `aw-swe-receipt-review-v1`)
and `crates/swe-app/src/protected_review.rs` (the
protected-inputs review record read from stdin,
`schema_version: 1`).

Exact version strings: evidence record `schema` is
`aw-swe-receipt-evidence-v1`; review record `schema` is
`aw-swe-receipt-review-v1`. Digests are computed over the
matching domain prefixes (`aw-swe-receipt-evidence-v1\0`,
`aw-swe-receipt-review-v1\0`, and the evidence-set prefix
`aw-swe-receipt-evidence-set-v1\0`) plus compact JSON.

Unknown-field semantics: `EvidenceRecord`, `ReviewRecord`,
and `ReportPointer` are `deny_unknown_fields`. The
protected-review stdin record rejects unknown fields as a
decline (see below). No record carries an authority field:
a record never grants stage/commit/checkpoint authority, and
existence of a referenced file proves nothing about its
author — the caller matches identities on a trusted channel.

### EvidenceRecord

| Field | Type | Required | Constraints | Semantics |
|---|---|---|---|---|
| `schema` | string | Yes | Exactly `aw-swe-receipt-evidence-v1` | Evidence record schema version |
| `kind` | string | Yes | `evidence` | Record kind |
| `work_id` | string | Yes | — | Work identity |
| `attempt_id` | string | Yes | — | Attempt identity within the work |
| `criterion_id` | string | Yes | — | Criterion this machine check covers |
| `check` | string | Yes | — | Machine check name |
| `candidate_digest` | string | Yes | SHA-256 hex | Candidate digest the outcome is bound to |
| `machine_verdict` | string | Yes | `pass` \| `blocked` \| `incomplete` | Machine outcome; must agree with `exit_code` when both present (`pass` ⇔ exit `0`) |
| `exit_code` | integer | No | Omitted when absent | Exit code of the recorded check run |
| `command` | string | No | Omitted when absent | Command that produced the evidence |
| `report` | ReportPointer | Yes | See `ReportPointer` | Pointer to the exact report bytes |
| `evidence_digest` | string | Yes | SHA-256 hex | Domain-separated digest of this record |

### ReviewRecord

| Field | Type | Required | Constraints | Semantics |
|---|---|---|---|---|
| `schema` | string | Yes | Exactly `aw-swe-receipt-review-v1` | Review record schema version |
| `kind` | string | Yes | `review` | Record kind |
| `work_id` | string | Yes | — | Work identity |
| `attempt_id` | string | Yes | — | Worker attempt identity reviewed |
| `assessment_id` | string | Yes | — | Assessment (cycle/round) identity |
| `reviewer_id` | string | Yes | — | Reviewer identity as recorded; only the caller can match it to a sender |
| `criterion_set` | string[] | Yes | — | Criterion set the review binds |
| `candidate_digest` | string | Yes | SHA-256 hex | Candidate digest reviewed |
| `evidence_digest` | string | Yes | SHA-256 hex | Digest of the exact evidence set reviewed |
| `disposition` | string | Yes | `pass` \| `fail` \| `changes_requested` | Reviewer disposition; distinct from any machine verdict |
| `report` | ReportPointer | No | Omitted when absent | Pointer to the review report bytes |
| `review_digest` | string | Yes | SHA-256 hex | Domain-separated digest of this record |

### ReportPointer

| Field | Type | Required | Constraints | Semantics |
|---|---|---|---|---|
| `path` | string | Yes | Portable POSIX-relative path under the artifact root | Where the exact report bytes live |
| `sha256` | string | Yes | SHA-256 hex of the exact bytes | Digest binding; the pointer never substitutes for it |

### Protected-review stdin record

One JSON object supplied over a byte channel (stdin) to a
protected check. Fields are validated in the order listed;
an unknown field is a decline (`UnknownField`), missing or
mistyped fields decline, and undecodable bytes are a channel
error (incomplete), never an approval. There is no authority
field and no self-claim trust: the caller establishes who the
reviewer is.

| Field | Type | Required | Constraints | Semantics |
|---|---|---|---|---|
| `schema_version` | integer | Yes | Exactly `1` (the only supported version) | Record schema version |
| `base` | string | Yes | Full commit OID (40 or 64 hex), equal to the evaluated base (case-insensitive) | Base the review approves |
| `head` | string | Yes | Full commit OID (40 or 64 hex), equal to the evaluated head (case-insensitive) | Head the review approves |
| `paths` | string[] | Yes | Non-empty, no duplicates; set exactly equal to the protected-drift set | Protected paths this review approves |
| `review_id` | string | Yes | Non-empty, not whitespace-only | Review identity, reported when approved |
| `reviewer` | string | Yes | Non-empty, not whitespace-only | Reviewer identity as recorded |
| `disposition` | string | Yes | Exactly `approved` to approve; any other value (e.g. `pending`, `rejected`) declines | Explicit approval disposition |

Decline reasons include `MissingField`, `InvalidField`,
`UnknownField`, `UnsupportedSchemaVersion`, `InvalidOid`,
`StaleBase`, `StaleHead`, `EmptyPaths`, `DuplicatePaths`,
`PathsMismatch`, `MissingReviewId`, `MissingReviewer`, and
`DispositionNotApproved`.

## Worked example

```json
{
  "schema": "aw-swe-receipt-evidence-v1",
  "kind": "evidence",
  "work_id": "R9.S1.T03",
  "attempt_id": "1",
  "criterion_id": "C3",
  "check": "skills-content",
  "candidate_digest": "2222222222222222222222222222222222222222222222222222222222222222",
  "machine_verdict": "pass",
  "exit_code": 0,
  "command": "cargo xtask release-check skills-content",
  "report": {
    "path": "artifacts/sprint-R9.S1/R9.S1.T03-attempt1-summary.md",
    "sha256": "3333333333333333333333333333333333333333333333333333333333333333"
  },
  "evidence_digest": "4444444444444444444444444444444444444444444444444444444444444444"
}
```

Protected-review stdin record:

```json
{
  "schema_version": 1,
  "base": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
  "head": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
  "paths": ["rules/SUP-001.toml"],
  "review_id": "review-123",
  "reviewer": "reviewer-name",
  "disposition": "approved"
}
```
