# Policy TOML (`.swe/policy.toml`)

Source of truth: `crates/swe-policy/src/python_floor.rs`,
`rust_floor.rs`, `java_floor.rs`, `cpp_floor.rs`,
`edge_policy.rs`, `change_hygiene.rs`, and
`schema_description.rs` (one parser per subsection). Every
subsection is read **only at base** from the base snapshot.

Common semantics for all subsections: absent subsection =
disabled (`Ok(None)`), never an error. Present but malformed
or invalid (unknown or duplicate keys, missing fields,
invalid paths/ids) = error, reported incomplete — a present
subsection is never silently ignored. Inside a subsection
every key is checked strictly (`deny_unknown_fields` on the
raw structs); other top-level keys belong to the wider
policy format and are ignored by each subsection parser.
Paths are exact repo-relative paths unless a table says
otherwise; pin paths referenced by a subsection must exist
at base like any other declared path.

### python_floor (+ stage)

| Field | Type | Required | Constraints | Semantics |
|---|---|---|---|---|
| `python_floor.import_root` | string | Yes | Exact repo-relative path (no glob) | Root indexing Python modules |
| `python_floor.type_root` | string | Yes | Exact repo-relative path | Root the typed gate runs over |
| `python_floor.workflow` | string | Yes | Under `.github/workflows/` | Workflow file holding the stage step |
| `python_floor.job` | string | Yes | — | Workflow job id holding the stage step |
| `python_floor.step` | string | Yes | — | Step id whose `run` must equal the expected command |
| `python_floor.stage.id` | string | Yes | — | Stage identifier, bound by the declared paths and command |
| `python_floor.stage.paths` | string[] | Yes | Exact repo-relative paths, in command order | Collection paths of the single declared stage |

### rust_floor (+ stage)

| Field | Type | Required | Constraints | Semantics |
|---|---|---|---|---|
| `rust_floor.graph_roots` | string[] | Yes | Exact paths, no globs | Crate roots of the dependency graph |
| `rust_floor.workflow` | string | Yes | Under `.github/workflows/` | Workflow file holding the stage step |
| `rust_floor.job` | string | Yes | — | Workflow job id |
| `rust_floor.step` | string | Yes | — | Step id whose `run` must equal the expected command |
| `rust_floor.features` | string[] | Yes | — | Cargo features the stage run selects |
| `rust_floor.target` | string | No (default absent) | — | Cargo target triple when pinned |
| `rust_floor.stage.id` | string | Yes | — | Stage identifier |

### java_floor (+ graph/slice, stage)

| Field | Type | Required | Constraints | Semantics |
|---|---|---|---|---|
| `java_floor.project` | string | Yes | Exact repo-relative path | Project root |
| `java_floor.profiles` | string[] | Yes | — | Maven/Gradle profiles the stage selects |
| `java_floor.pin_lock` | string | Yes | Exact path (e.g. `tools/java-floor.lock`) | Toolchain pin lockfile path |
| `java_floor.workflow` | string | Yes | Under `.github/workflows/` | Workflow file holding the stage step |
| `java_floor.job` | string | Yes | — | Workflow job id |
| `java_floor.step` | string | Yes | — | Step id |
| `java_floor.graph.source_roots` | string[] | Yes | Exact paths | Source roots of the module graph |
| `java_floor.graph.slice` | table[] | Yes | Array of tables; see rows below | Declared module slices |
| `java_floor.graph.slice[].name` | string | Yes | Unique slice name | Slice (module boundary) name |
| `java_floor.graph.slice[].packages` | string[] | Yes | — | Packages belonging to the slice |
| `java_floor.stage.id` | string | Yes | — | Stage identifier |

### cpp_floor (+ unit, stage)

| Field | Type | Required | Constraints | Semantics |
|---|---|---|---|---|
| `cpp_floor.project` | string | Yes | Exact repo-relative path | Project root |
| `cpp_floor.recipe` | string | Yes | Exact path | Build recipe path |
| `cpp_floor.pin_lock` | string | Yes | Exact path (e.g. `tools/cpp-floor.lock`) | Toolchain pin lockfile path |
| `cpp_floor.style_file` | string | Yes | Exact path | clang-format style file path |
| `cpp_floor.tidy_config` | string | Yes | Exact path | clang-tidy config path |
| `cpp_floor.workflow` | string | Yes | Under `.github/workflows/` | Workflow file holding the stage step |
| `cpp_floor.job` | string | Yes | — | Workflow job id |
| `cpp_floor.step` | string | Yes | — | Step id |
| `cpp_floor.unit` | table[] | Yes | Array of tables; see rows below | Declared translation units |
| `cpp_floor.unit[].id` | string | Yes | Unique unit id | Unit identifier |
| `cpp_floor.unit[].directories` | string[] | Yes | Exact directory paths | Directories the unit covers |
| `cpp_floor.stage.id` | string | Yes | — | Stage identifier |

### edge_policy.python / edge_policy.cargo

| Field | Type | Required | Constraints | Semantics |
|---|---|---|---|---|
| `edge_policy.python` | table | No | At least one of `python`/`cargo` must be present when `[edge_policy]` exists | Python boundary declaration |
| `edge_policy.python.import_root` | string | Yes (when `python` present) | Exact repo-relative path | Root indexing Python modules |
| `edge_policy.python.boundaries` | map string → string[] | Yes | Selectors must be well-formed, keys declared | Boundary name → member selectors |
| `edge_policy.python.allow` | pair[] | Yes | Each entry exactly 2 items `[from, to]`; both endpoints declared boundaries | Directed edges allowed across boundaries |
| `edge_policy.python.deny` | pair[] | Yes | Each entry exactly 2 items; must not overlap `allow` | Directed edges denied across boundaries |
| `edge_policy.cargo` | table | No | As for `python` | Cargo boundary declaration |
| `edge_policy.cargo.boundaries` | map string → string[] | Yes (when `cargo` present) | Selectors well-formed | Boundary name → member selectors |
| `edge_policy.cargo.allow` | pair[] | Yes | Exactly-2 pairs, endpoints declared | Allowed directed boundary edges |
| `edge_policy.cargo.deny` | pair[] | Yes | Exactly-2 pairs; no overlap with `allow` | Denied directed boundary edges |

### change_hygiene (+ absolute_forms, deployment_allow)

All list fields default empty; a present subsection that
declares nothing at all is an error ("omit it to disable
hygiene"). Malformed or duplicate ids, vague glob/wildcard
allows, invalid paths or producers, unbound detector ids,
and missing cross-bindings are errors.

| Field | Type | Required | Constraints | Semantics |
|---|---|---|---|---|
| `change_hygiene.absolute_forms` | table[] | No (default `[]`) | Array of tables; see rows below | Absolute-path forms forbidden in tracked content |
| `change_hygiene.absolute_forms[].id` | string | Yes | Unique, well-formed id | Form identifier detectors bind to |
| `change_hygiene.absolute_forms[].paths` | string[] | Yes | Exact paths | Paths scanned for this form |
| `change_hygiene.absolute_forms[].prefix` | string | Yes | Absolute-form prefix literal | The forbidden absolute prefix |
| `change_hygiene.deployment_allow` | table[] | No (default `[]`) | Array of tables; see rows below | Exact deployment literals allowed despite a form match |
| `change_hygiene.deployment_allow[].form` | string | Yes | Must name a declared `absolute_forms[].id` | Form this allowance applies to |
| `change_hygiene.deployment_allow[].path` | string | Yes | Exact path, no wildcard | The one path allowed |
| `change_hygiene.deployment_allow[].literal` | string | Yes | Exact literal | The one literal allowed on that path |
| `change_hygiene.tracked_deny` | string[] | No (default `[]`) | Exact paths | Tracked paths that must never be committed |
| `change_hygiene.shipped_paths` | string[] | No (default `[]`) | Exact paths | Paths shipped in release artifacts |
| `change_hygiene.secret_paths` | string[] | No (default `[]`) | Exact paths | Paths scanned for secrets |
| `change_hygiene.secret_rule_ids` | string[] | No (default `[]`) | Detector ids bound by the catalog | Secret-detector rule ids |

### schema_description

| Field | Type | Required | Constraints | Semantics |
|---|---|---|---|---|
| `schema_description.paths` | string[] | Yes | Non-empty; no duplicates; each one exact `.json` file path | JSON schema files whose descriptions are checked |

Pin paths a subsection references (for example
`tools/ruff.lock`, `tools/java-floor.lock`,
`tools/cpp-floor.lock`) are tool-owned pin formats; this
policy file only names their paths.

## Worked example

Combined example declaring three subsections (each is
independent; absent ones stay disabled):

```toml
[python_floor]
import_root = "src"
type_root = "src"
workflow = ".github/workflows/ci.yml"
job = "python"
step = "pyright"

[python_floor.stage]
id = "python-floor"
paths = ["src"]

[rust_floor]
graph_roots = ["crates/example"]
workflow = ".github/workflows/ci.yml"
job = "rust"
step = "clippy"
features = []

[rust_floor.stage]
id = "rust-floor"

[schema_description]
paths = ["schema/context.schema.json", "schema/result.schema.json"]
```
