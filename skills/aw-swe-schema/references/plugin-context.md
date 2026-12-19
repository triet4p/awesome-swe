# Plugin context JSON (host → plugin)

Source of truth: `crates/swe-verifier/src/wire.rs`
(`PluginContext`, `ChangedFile`, `ChangedStatus`,
`PluginPolicy`, `PluginFileInfo`), built by
`build_context` in
`crates/swe-app/src/protected_inputs/plugin_lifecycle.rs` and
sent by `spawn_turn` in
`crates/swe-app/src/protected_inputs/plugin_spawn.rs`.
Machine-readable twin: `schema/context.schema.json` in this
repository (the schema ships as-is; this page does not copy it).

Unknown-field semantics: unknown fields are **ignored** (no
`deny_unknown_fields`), so a newer host can add context fields
an older plugin does not read yet. All fields below are
required in the object the host writes.

Invocation contract: the host spawns the manifest `command`
argv (argv[0] resolved as a bundle path or a bare interpreter
from host `PATH` entries outside the candidate tree), writes
exactly one JSON object to the child's **stdin**, sets the
child's working directory to `repo` — in a protected check a
host-materialized copy of the head scenario tree, in
`plugin test` a scratch copy of the fixture tree — removes
`PYTHONPATH` from the environment, reads one JSON result
object from **stdout**, treats **stderr** as log lines
(surfaced as warnings), and kills and reaps the child at the
manifest `timeout_ms` deadline.

### PluginContext

| Field | Type | Required | Constraints | Semantics |
|---|---|---|---|---|
| `protocol` | integer | Yes | `1` (host writes the current major) | Protocol major |
| `repo` | string | Yes | Absolute path as written by the host | Repository/scenario tree the plugin reads its files from |
| `base` | string | Yes | — | Base commit the changed set is measured from |
| `changed` | ChangedFile[] | Yes | — | Changed paths between base and head, rename-aware |
| `policy` | PluginPolicy | Yes | — | Host policy view offered to the plugin |
| `files` | map string → PluginFileInfo | Yes | Keys are the offered paths | Index of paths matching the plugin `applies` patterns; the plugin still reads contents itself |

### ChangedFile

| Field | Type | Required | Constraints | Semantics |
|---|---|---|---|---|
| `status` | enum | Yes | `A` \| `C` \| `D` \| `M` \| `R` \| `T` \| `U` (see `ChangedStatus`) | Git name-status letter for this change |
| `path` | string | Yes | Repository-relative | Path at head (the source path for deletions) |
| `old_path` | string \| null | Yes (present exactly for renames/copies) | — | Repository-relative path at base for renames/copies; null otherwise |

### ChangedStatus

| Value | Meaning |
|---|---|
| `A` | Added |
| `C` | Copied |
| `D` | Deleted |
| `M` | Modified |
| `R` | Renamed |
| `T` | Type-changed |
| `U` | Unmerged |

### PluginPolicy

| Field | Type | Required | Constraints | Semantics |
|---|---|---|---|---|
| `bindings` | map string → string | Yes | Keys are namespaced rule ids `local/<plugin>/<rule>` | Rule id → gate that binds it; gate vocabularies stay host-owned. Only declared rules with a non-empty `gate` appear |

### PluginFileInfo

| Field | Type | Required | Constraints | Semantics |
|---|---|---|---|---|
| `lang` | string | Yes | — | Detected language name, e.g. `python` |
| `size` | integer | Yes | `>= 0` | Content size in bytes |
| `hash` | string | Yes | Host-computed SHA-256 hex of the content | Content hash of the offered file |
| `imports` | string[] | Yes | — | Import/module names detected in the file |

## Worked example

```json
{
  "protocol": 1,
  "repo": "/path/to/scenario-tree",
  "base": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
  "changed": [
    { "status": "M", "path": "acme/tools/checks.py", "old_path": null }
  ],
  "policy": { "bindings": { "local/acme-tools/LOCAL-001": "pre-push" } },
  "files": {
    "acme/tools/checks.py": {
      "lang": "python",
      "size": 42,
      "hash": "0000000000000000000000000000000000000000000000000000000000000000",
      "imports": []
    }
  }
}
```
