# Plugin manifest (`plugin.toml`)

Source of truth: `crates/swe-verifier/src/manifest.rs`
(`PluginManifest`, `parse_manifest`, `validate_manifest`), read
by the host from the base snapshot before any plugin code is
considered. Protocol: the host accepts exactly protocol
major `1` (`PROTOCOL_MAJOR` in `crates/swe-verifier/src/wire.rs`).

Unknown-field semantics: the field set is closed. Any key
outside the seven below is an error diagnostic
(`manifest-unknown-field`); a structurally unreadable document
yields no manifest at all (`manifest-invalid`). There are no
optional fields. A manifest with any error diagnostic must
never be acted on.

### PluginManifest

| Field | Type | Required | Constraints | Semantics |
|---|---|---|---|---|
| `name` | string | Yes | ≤64 chars; lowercase ASCII letters, digits, `-`; starts and ends alphanumeric | Plugin name; the middle segment of every namespaced rule id `local/<name>/<rule>` |
| `version` | string | Yes | Non-empty; ASCII alphanumeric plus `.` `-` `+`; must not start or end with `.` `-` `+` | Free-form dotted plugin release version |
| `protocol` | integer | Yes | Exactly `1` | Protocol major; any other value is `plugin-protocol-unsupported` |
| `command` | string[] | Yes | Non-empty argv; every element non-empty after trimming | Interpreter and entrypoint argv, resolved by the host from the base snapshot (never from the candidate tree) |
| `rules` | string[] | Yes | Each a valid relative pattern (no leading `/`, no `\`, no `:`, no empty or `..` segment); no duplicates | Rule-record paths shipped by the plugin, relative to the plugin directory |
| `applies` | string[] | Yes | Non-empty; each a valid relative pattern as for `rules` | Changed-path patterns; only matching changed paths are offered to this plugin |
| `timeout_ms` | integer | Yes | `> 0` | Per-run wall-clock budget in milliseconds; the child is killed at the deadline |

## Worked example

The sample plugin shipped in this repository
(`plugins/acme-tools/plugin.toml`):

```toml
name = "acme-tools"
version = "0.1.0"
protocol = 1
command = ["python", "checks.py"]
rules = [
  "rules/LOCAL-001.toml",
  "rules/LOCAL-002.toml",
  "rules/LOCAL-003.toml",
]
applies = ["acme/tools/**", "docs/tools.md"]
timeout_ms = 3000
```
