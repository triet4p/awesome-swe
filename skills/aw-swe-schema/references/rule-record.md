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

## Authoring guidance for preview and release

`aw-swe preview` explains what a catalog **plans** to do from the
single base authority; a row in the inventory is never evidence
that a predicate ran, a target was covered, or a gate passed.

- **Ownership:** give every record a stable `id`, an explicit
  `owner`, and a `version`. Declare the narrow `claim`, the
  `predicate`, the intended `consumer`, and the known `bypass`
  routes before promoting it. A path match alone identifies a
  candidate, not an enforceable claim.
- **Near-miss and red/green fixtures:** supply a red fixture that
  fires on the real violation, a green near-miss that looks
  similar but is valid (for example a specific suppression code
  next to a bare `# noqa`, or a `# noqa` inside a string literal),
  and cases for missing tools/inputs and bypasses. Replay both
  sides with the same bindings before promoting; `doctor` checks
  the record contract, and preview only reports planned targets.
- **Empty and unsupported:** distinguish a real empty set from
  missing data (`grounding` in preview). An adapter that does not
  support a layout reports `unsupported` with the exact missing
  target set and limit; never narrow the requested set silently
  or claim an empty set is covered.
- **Non-activation:** `skipped-not-applicable` needs a grounded
  reason. A docs-only or out-of-scope change must not activate a
  file-local detector; `advisory`, `protocol`, and procedural
  skills never create a blocking finding or turn into a hard gate
  because a path matched. A semantic or procedural role without
  an observing detector stays `undetermined` with neutral
  guidance, not a fabricated pass or failure.
- **Version replacement and deprecation:** change `version` and
  set `superseded_by` when replacing semantics or triggers; mark
  retired records `deprecated` or `dead` and re-run their
  replay/impact decision. Do not reuse a version for different
  semantics, and do not let a local or head copy lower the
  effective base obligations.
- **Provenance:** keep effective base catalog, lock, policy, and
  pin sources distinct from local or head proposals. Preview
  reports filtered locators, revisions, precedence, conflicts,
  and rejected proposals so a reader can trace which authority
  produced each decision; neither preview nor local config
  self-grants a protected gate.
- **Rollback:** promotion to a hard gate requires an owner
  decision, evidence, and a documented rollback path. Keep the
  original finding and any separate disposition; to roll back,
  restore the prior catalog record/version and committed lock
  (or disable the gate through the approved owner boundary),
  never by hiding findings with a local override or by editing
  a preview report.
