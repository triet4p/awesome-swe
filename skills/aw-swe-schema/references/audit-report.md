# Audit report JSON output

Source of truth: `crates/swe-app/src/audit.rs`
(`AuditReport`), inner types in
`crates/swe-check/src/coupling.rs` (`CouplingReport`,
`CouplingOutcome`, `CouplingUndefined`, `ModuleCoupling`,
`FileFanout`) and `crates/swe-check/src/seam/change_surface.rs`
(`ChangeSurfaceReport`, `ChangeSurfaceOutcome`,
`ChangeSurfaceUndefined`, `ChangeKindCounts`), rendered to
JSON by `crates/swe-cli/src/audit.rs` (`report_json`).

The audit is report-only: it produces **no findings, no
counters, and no verdict**, and never changes a `check` or
`doctor` outcome. Boundaries/topology are read at base only;
the use case and seam are read at the caller-supplied
approved scope commit. A metric with no declared boundary,
no complete graph, no use case, or no approved seam is
`undefined` with a reason — never a fabricated zero; an
observed zero is a number inside an `observed` report. Only
input that cannot be resolved at all (repository, base,
head, or an explicitly requested approved scope manifest)
is an error for the caller to reject (audit exits `2` on
such input; a produced report exits `0`).

Unknown-field semantics: this is serialize-only output
built by the CLI renderer; there is no input parsing and no
`deny_unknown_fields`. The JSON envelope renames the report
fields: `base`/`head` carry `base_oid`/`head_oid`, and a
constant `report_only: true` marks the envelope.

### AuditReport (JSON envelope)

| Field | Type | Required | Constraints | Semantics |
|---|---|---|---|---|
| `report_only` | boolean | Yes | Always `true` | Marks the envelope as measurement-only |
| `base` | string | Yes | Full commit OID | Resolved base (`base_oid` in the Rust type) |
| `head` | string | Yes | Full commit OID | Resolved head (`head_oid`) |
| `coupling` | CouplingOutcome[] | Yes | Exactly two entries, Python first then Cargo, always both | One coupling outcome per graph kind |
| `change_surface` | ChangeSurfaceOutcome | Yes | — | Change surface for the approved use case, when one was requested |

### CouplingOutcome (observed)

| Field | Type | Required | Constraints | Semantics |
|---|---|---|---|---|
| `graph` | enum | Yes | `python` \| `cargo` | Graph kind measured |
| `state` | string | Yes | `observed` | Measured outcome marker |
| `modules` | ModuleCoupling[] | Yes | Boundary-name order | One row per declared boundary |
| `histogram` | map string → integer | Yes | Keys are fan-out values rendered as strings | Fan-out value → number of files with that fan-out (zero included when indexed) |
| `top` | FileFanout[] | Yes | At most 20 rows; fan-out descending, then path ascending | Highest fan-out files |

### ModuleCoupling

| Field | Type | Required | Constraints | Semantics |
|---|---|---|---|---|
| `boundary` | string | Yes | Declared boundary name | Module boundary |
| `ca` | integer | Yes | `>= 0` | Distinct outside source nodes with a direct edge in |
| `ce` | integer | Yes | `>= 0` | Distinct outside target nodes directly depended on |
| `fan_in` | integer | Yes | Identical to `ca` | Fan-in, reported under both names |
| `instability` | number \| null | Yes | `ce / (ca + ce)`; null when both counts are zero | Coupling instability |

### FileFanout

| Field | Type | Required | Constraints | Semantics |
|---|---|---|---|---|
| `file` | string | Yes | Repository-relative path | Source file |
| `fan_out` | integer | Yes | `>= 0` | Distinct direct target nodes declared from this file, internal targets included |

### CouplingOutcome (undefined)

| Field | Type | Required | Constraints | Semantics |
|---|---|---|---|---|
| `graph` | enum | Yes | `python` \| `cargo` | Graph kind that is undefined |
| `state` | string | Yes | `undefined` | Undefined outcome marker |
| `reason` | string | Yes | Human-readable reason rendered from the undefined kind | Why no number is reported |

Undefined kinds: `MissingBoundary` (no declared boundary),
`PartialGraph` (incomplete sample), `UnclassifiedNode`
(node in no/several boundaries), `UndeclaredBoundary`,
`EdgeEndpointNotIndexed`, `InvalidInput`.

### ChangeSurfaceOutcome (observed)

| Field | Type | Required | Constraints | Semantics |
|---|---|---|---|---|
| `state` | string | Yes | `observed` | Measured outcome marker |
| `uc` | string | Yes | Matches the approved seam | Use case measured |
| `touched_paths` | string[] | Yes | Distinct, ascending; both ends of renames/copies, deletions included | Every distinct touched path |
| `touched_count` | integer | Yes | `== touched_paths.len()` | Number of distinct touched paths |
| `entry_count` | integer | Yes | — | Diff entries supplied (renames/copies count once) |
| `by_kind` | ChangeKindCounts | Yes | See below | Entry counts by diff kind |
| `inside_seam` | integer | Yes | — | Touched paths matching `allow`, no `deny`, not excluded |
| `denied` | integer | Yes | Deny wins over allow | Touched paths matching a `deny` glob, not excluded |
| `outside_seam` | integer | Yes | — | Touched paths matching no `allow`, neither excluded nor denied |
| `excluded` | integer | Yes | Still counted in `touched_count` | Touched paths removed by an `exclude` glob |

### ChangeKindCounts

| Field | Type | Required | Constraints | Semantics |
|---|---|---|---|---|
| `added` | integer | Yes | `>= 0` | Added entries |
| `deleted` | integer | Yes | `>= 0` | Deleted entries |
| `modified` | integer | Yes | `>= 0` | Modified entries |
| `renamed` | integer | Yes | `>= 0` | Renamed entries |
| `copied` | integer | Yes | `>= 0` | Copied entries |
| `type_changed` | integer | Yes | `>= 0` | Type-changed entries |

Every supplied entry is counted once, so the fields sum to
`entry_count`.

### ChangeSurfaceOutcome (undefined)

| Field | Type | Required | Constraints | Semantics |
|---|---|---|---|---|
| `state` | string | Yes | `undefined` | Undefined outcome marker |
| `reason` | string | Yes | Human-readable reason rendered from the undefined kind | Why no number is reported |

Undefined kinds: `MissingUc`, `MissingSeam`,
`SeamUcMismatch`, `InvalidSeam`, `UnresolvedDiff`,
`InvalidInput`.

## Worked example

```json
{
  "report_only": true,
  "base": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
  "head": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
  "coupling": [
    {
      "graph": "python",
      "state": "observed",
      "modules": [
        { "boundary": "alpha", "ca": 0, "ce": 1, "fan_in": 0, "instability": 1.0 }
      ],
      "histogram": { "0": 1, "1": 1 },
      "top": [{ "file": "src/a1.py", "fan_out": 1 }]
    },
    { "graph": "cargo", "state": "undefined", "reason": "[Cargo] no declared boundary for coupling" }
  ],
  "change_surface": { "state": "undefined", "reason": "no use case declared for change surface" }
}
```
