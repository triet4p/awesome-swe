# Rule-record TOML

Source of truth: `crates/swe-registry/src/record.rs`
(`RuleRecord`, `Applies`, `Binding`, `Fixtures`, and the enums
`Kind`, `VerdictKind`, `Status`, `Precedence`). One record is
one TOML document, conventionally `rules/<ID>.toml` in a
catalog or inside a plugin directory.

Unknown-field semantics: unlike the closed formats, unknown
keys (root or nested) are walked separately and reported as
`unknown-key` **warnings** that never mask other errors; the
record is still parsed. Missing or mistyped required fields
are errors. Optional fields are `consumer` and
`superseded_by` (root `#[serde(default)]`), `Applies.exclude`,
`Binding.gate`, and each `Fixtures` side.

### RuleRecord

| Field | Type | Required | Constraints | Semantics |
|---|---|---|---|---|
| `id` | string | Yes | Non-empty after trimming | Catalog rule identifier |
| `version` | integer | Yes | `>= 1` | Record version |
| `kind` | enum | Yes | `hard` \| `advisory` \| `protocol` \| `skill` | Rule kind; implies the expected `verdict` (below) |
| `claim` | string | Yes | Non-empty after trimming | The claim the rule checks |
| `trigger` | string[] | Yes | — | Trigger tokens (e.g. languages) that activate the rule |
| `applies` | table | Yes | See `Applies` | Path patterns the rule applies to |
| `verifier` | string | Yes | Non-empty after trimming | Verifier kind that evaluates the record (e.g. `plugin`) |
| `predicate` | string | Yes | Non-empty after trimming | Human/machine statement of what counts as a violation |
| `binding` | table | Yes | See `Binding` | Gate binding: required flag and severity |
| `precedence` | enum | Yes | `default` \| `project` \| `floor` (ordered `floor > project > default`) | Precedence tier when records collide |
| `verdict` | enum | Yes | `code` \| `artifact` \| `consumer`; must equal the verdict implied by `kind` (`kind-verdict-mismatch` otherwise) | What a verdict is judged on |
| `consumer` | string | No | Non-empty when `kind = "protocol"` (`protocol-no-consumer` otherwise) | Consuming surface for protocol rules |
| `bypass` | string[] | Yes | — | Known ways the check can be bypassed |
| `fixtures` | table | Yes | See `Fixtures`; any supplied path inside `fixtures/<id>/` (`missing-fixture` otherwise) | Red/green fixture paths |
| `evidence` | string[] | Yes | — | Evidence kinds the rule can produce |
| `status` | enum | Yes | `draft` \| `active` \| `deprecated` \| `dead` | Lifecycle state in the catalog |
| `owner` | string | Yes | Non-empty after trimming | Owning team/person |
| `superseded_by` | string | No | — | Replacement record id, when retired |

Cross-field rules: `id`, `claim`, `verifier`, `predicate`,
`owner`, and `binding.severity` must be non-empty; an
`advisory` record must not have a blocking binding (required
or `error` severity) — that is also a `kind-verdict-mismatch`.

### Applies

| Field | Type | Required | Constraints | Semantics |
|---|---|---|---|---|
| `include` | string[] | Yes | Non-empty | Path patterns the rule applies to |
| `exclude` | string[] | No (default empty) | — | Path patterns removed from `include` |

### Binding

| Field | Type | Required | Constraints | Semantics |
|---|---|---|---|---|
| `gate` | string | No | Absent or empty reads as none | Gate (e.g. `pre-push`) that binds the rule |
| `required` | boolean | Yes | — | Whether a bound run must complete |
| `severity` | string | Yes | `error` \| `warning` \| `advisory` | Severity of findings; `error` or `required` makes the binding blocking |

### Fixtures

| Field | Type | Required | Constraints | Semantics |
|---|---|---|---|---|
| `red` | string | No | Inside `fixtures/<id>/`: relative POSIX path strictly under that prefix, no `.`/`..`/empty segments | Fixture tree/path where the rule must fire; an `active` record must supply both sides (doctor enforces) |
| `green` | string | No | Same constraint as `red` | Fixture tree/path where the rule must not fire |

## Worked example

From `plugins/acme-tools/rules/LOCAL-001.toml`:

```toml
id = "LOCAL-001"
version = 1
kind = "hard"
claim = "tool name must be unique in the repository"
trigger = ["python"]
applies = { include = ["acme/tools/**"], exclude = [] }
verifier = "plugin"
predicate = "every @tool(name=...) declaration under acme/tools/** is collected repository-wide, including unchanged files; a name declared more than once is a finding naming every declaration site"
binding = { gate = "pre-push", required = true, severity = "error" }
precedence = "project"
verdict = "code"
bypass = [
  "renaming but still colliding after normalization",
  "declaring the duplicate only in a file the change did not touch",
]
fixtures = { red = "fixtures/LOCAL-001/red", green = "fixtures/LOCAL-001/green" }
evidence = []
status = "active"
owner = "acme-tools"
```
