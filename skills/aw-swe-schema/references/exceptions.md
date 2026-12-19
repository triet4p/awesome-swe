# Exception grants (`.swe/exceptions.toml`)

Source of truth: `crates/swe-registry/src/doctor/grant.rs`
(TOML shape parse: `Grant`, `GrantExpiry`, `parse_grants`)
and `crates/swe-policy/src/exceptions.rs` (reference/expiry
validation: `validate_grants`, `GrantIssue`). A grant is
data only: validation never records a disposition and never
accepts a grant, and the existence of an approval file
proves nothing about who approved it.

File shape: a root table holding `grants = [ {…}, … ]`
written as `[[grants]]` array-of-tables (the singular
`grant` key is also accepted at parse). Unknown root keys
are not read. Shape problems yield one
`invalid-grant-shape` diagnostic per problem and no `Grant`
for that record; other records still parse.

Unknown-field semantics: there is no `deny_unknown_fields`
struct — the TOML is walked per field. Every field below
must be present with the right type, or the record is
shape-invalid. Extra keys inside a grant table are not
read by the shape parser.

### grants[] (Grant)

| Field | Type | Required | Constraints | Semantics |
|---|---|---|---|---|
| `rule` | string | Yes | Must name an **active** catalog record (`invalid-grant-reference` on `rule` otherwise) | Rule id this grant excepts |
| `target` | string | Yes | Exact repo-relative POSIX path; inside the rule's `applies.include` and outside its `applies.exclude`; a regular file in the snapshot | The one file excepted |
| `rationale` | string | Yes | Present string (shape only) | Why the exception is granted |
| `expiry` | string | Yes | `YYYY-MM-DD` (valid through the end of that UTC day) or `YYYY-MM-DDTHH:MM:SS` with `Z`/`±HH:MM` offset (expires at that instant); unparseable = shape error | When the grant stops being valid |
| `approval` | string | Yes | Exact repo-relative POSIX path naming a regular file in the snapshot | Reference to the approval record; data only, never proof of approval |

Validation outcomes per grant index, located by field
(`rule` | `target` | `approval` | `expiry`):

| Code | Field | Meaning |
|---|---|---|
| `invalid-grant-shape` | any | Missing/mistyped field or unparseable expiry at parse time |
| `invalid-grant-reference` | `rule` | Rule absent from the catalog or not `active` |
| `invalid-grant-reference` | `target` | Not an exact path, outside the rule's scope, or not a regular file |
| `stale-grant` | `target` | Target no longer exists in the snapshot |
| `invalid-grant-reference` | `approval` | Not an exact path, missing, or not a regular file in the snapshot |
| `stale-grant` | `expiry` | `now >= valid-until` (end of expiry UTC day for a bare date, the instant for a timestamp) |

One bad grant never hides another's problems; a grant with
no problems is data-valid only (`GrantOutcome.valid` indexes).

## Worked example

```toml
[[grants]]
rule = "SUP-001"
target = "src/example.py"
rationale = "legacy suppression retained during migration"
expiry = "2099-12-31"
approval = "reviews/example-approval.md"

[[grants]]
rule = "SUP-001"
target = "src/other.py"
rationale = "timestamp form expires at the instant"
expiry = "2030-01-01T00:00:00+00:00"
approval = "reviews/other-approval.md"
```
