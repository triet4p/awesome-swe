# Receipt JSON and verify report

Source of truth: `crates/swe-app/src/receipt/types.rs`
(`Receipt`, `ScopeRefRecord`, `Entry`, `VerifyReport`,
`Finding`), produced and checked in
`crates/swe-app/src/receipt/snapshot.rs` (capture/candidate
verify) and `crates/swe-app/src/receipt/checkpoint.rs`
(checkpoint phases). Input context:
`receipt-context.md` in this skill folder.

Exact version strings: receipt `schema` is
`aw-swe-receipt-v1` with `kind` `candidate`; verify report
`schema` is `aw-swe-receipt-verify-v1`. The candidate digest
is SHA-256 over the domain prefix
`aw-swe-receipt-candidate-v1\0` followed by the compact JSON
payload (fixed field order, paths sorted, `null` for absent
modes/hashes).

Unknown-field semantics: `Receipt`, `ScopeRefRecord`, and
`Entry` are `deny_unknown_fields`. `VerifyReport` and its
`Finding` are serialize-only output — consumers read the
fields below; optional fields are omitted when absent
(`skip_serializing_if`).

Exit codes (verify): `0` pass, `1` mismatch, `2` incomplete
(unreadable inputs; the check set is never narrowed to report
green). The review phase reports machine verdict and reviewer
disposition as separate fields; neither substitutes for the
other.

### Receipt

| Field | Type | Required | Constraints | Semantics |
|---|---|---|---|---|
| `schema` | string | Yes | Exactly `aw-swe-receipt-v1` | Receipt schema version |
| `kind` | string | Yes | `candidate` | Envelope kind produced by capture |
| `view` | enum | Yes | `worktree` \| `index` \| `head` | Observed view the snapshot was taken over |
| `work_id` | string | Yes | — | Work identity bound at capture |
| `attempt_id` | string | Yes | — | Attempt identity bound at capture |
| `repo_id` | string | Yes | — | Repository identity |
| `base_oid` | string | Yes | Full commit OID | Base the delta is measured from |
| `target_ref` | string | Yes | — | Target ref recorded at capture |
| `expected_head_oid` | string | No | Full OID when present; omitted when absent | Caller expectation carried from the context |
| `head_oid` | string | Yes | Full commit OID | Resolved head the view was observed at |
| `scope_ref` | ScopeRefRecord | Yes | See `ScopeRefRecord` | Scope binding with manifest digest |
| `foreign_allow` | string[] | Yes | Exact paths declared `foreign_paths` in the context | Caller-declared foreign delta allowance |
| `inventory` | Entry[] | Yes | — | In-scope delta entries against the base tree |
| `foreign` | Entry[] | Yes | — | Out-of-scope delta entries, listed distinctly from the candidate inventory |
| `staged_foreign` | Entry[] | No (default `[]`) | From the index surface whatever the capture view was | Out-of-scope delta already staged at capture; checkpoint phases bind preserved staging against this record only |
| `candidate_digest` | string | Yes | SHA-256 hex (64 lowercase hex) | Domain-separated digest of the payload |

### ScopeRefRecord

| Field | Type | Required | Constraints | Semantics |
|---|---|---|---|---|
| `task` | string | Yes | Safe task slug | Scope manifest task |
| `oid` | string | Yes | Full commit OID | Commit the manifest was read at |
| `digest` | string | Yes | SHA-256 hex | SHA-256 of the manifest bytes read at that OID |

### Entry

| Field | Type | Required | Constraints | Semantics |
|---|---|---|---|---|
| `path` | string | Yes | Repo-relative, `/` separators | Delta path |
| `status` | string | Yes | — | Delta status against the base tree |
| `base_mode` | string \| null | Yes | Null when absent at base | Base tree mode |
| `base_sha256` | string \| null | Yes | Null when absent at base | SHA-256 of the base blob bytes |
| `mode` | string \| null | Yes | Null on deletion (tombstone) | Observed mode; a deletion is a tombstone with null `mode`/`sha256` |
| `sha256` | string \| null | Yes | Null on deletion (tombstone) | SHA-256 of the observed content bytes |
| `allowed` | boolean | No (default `false`, omitted when false) | — | Path is inside the approved scope |
| `forbidden` | boolean | No (default `false`, omitted when false) | — | Path matches a scope `forbid` glob |

### VerifyReport

| Field | Type | Required | Constraints | Semantics |
|---|---|---|---|---|
| `schema` | string | Yes | Exactly `aw-swe-receipt-verify-v1` | Verify report schema version |
| `phase` | string | Yes | `candidate` \| `review` \| `pre-checkpoint` \| `post-checkpoint` | Phase that was verified |
| `verdict` | string | Yes | `pass` \| `mismatch` \| `incomplete` | Overall outcome; exit `0`/`1`/`2` respectively |
| `view` | string | Yes | `worktree` \| `index` \| `head` | View that was recaptured |
| `candidate_digest` | string | Yes | SHA-256 hex | Digest of the recaptured candidate |
| `machine_verdict` | string | No | `pass` \| `blocked` \| `incomplete` when present | Review-phase machine verdict, reported separately from disposition |
| `reviewer_disposition` | string | No | `pass` \| `fail` \| `changes_requested` when present | Review-phase reviewer disposition, reported separately from the machine verdict |
| `assessment_id` | string | No | — | Assessment identity bound by the review phase |
| `findings` | Finding[] | Yes | — | Field-by-field binding findings |
| `incomplete_reason` | string | No | Present when verdict is `incomplete` | Why verification could not complete |
| `incomplete_detail` | string | No | Present when verdict is `incomplete` | Detail for the incomplete reason |

### Finding (verify)

| Field | Type | Required | Constraints | Semantics |
|---|---|---|---|---|
| `code` | string | Yes | Stable machine-readable code | What kind of mismatch this is |
| `path` | string | No | Omitted when absent | Repo-relative path the finding locates, when applicable |
| `detail` | string | Yes | — | Human-readable explanation |

## Worked example

```json
{
  "schema": "aw-swe-receipt-v1",
  "kind": "candidate",
  "view": "head",
  "work_id": "R9.S1.T03",
  "attempt_id": "1",
  "repo_id": "triet4p/awesome-swe",
  "base_oid": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
  "target_ref": "main",
  "head_oid": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
  "scope_ref": {
    "task": "R9.S1.T03",
    "oid": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
    "digest": "0000000000000000000000000000000000000000000000000000000000000000"
  },
  "foreign_allow": [],
  "inventory": [
    {
      "path": "skills/aw-swe-schema/SKILL.md",
      "status": "added",
      "base_mode": null,
      "base_sha256": null,
      "mode": "100644",
      "sha256": "1111111111111111111111111111111111111111111111111111111111111111",
      "allowed": true
    }
  ],
  "foreign": [],
  "staged_foreign": [],
  "candidate_digest": "2222222222222222222222222222222222222222222222222222222222222222"
}
```
