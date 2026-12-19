# Scope manifest TOML (`.swe/scope/<task>.toml`)

Source of truth: `crates/swe-policy/src/scope/manifest.rs`
(`ScopeManifest`, `ScopeExtension`, `validate` /
`validate_structure` / `literal_prefix_exists`) and
`crates/swe-policy/src/scope/glob.rs` (glob rules). The
manifest lives at `.swe/scope/<task>.toml`; that literal path
is the bootstrap path below.

Unknown-field semantics: `deny_unknown_fields` on both
structs — any extra key is rejected at parse. Optional
fields (`criteria`, `uc`, `extension`) default empty/absent
and are omitted when empty on serialize.

Base-existence rule: `validate` (used at init time only,
never at check time) requires every `allow`/`forbid` glob to
match at least one path existing at base, with two
exceptions:

- **Bootstrap literal**: the `allow` entry exactly equal to
  `.swe/scope/<task>.toml` is exempt, because creating the
  manifest brings it into being.
- **Literal-prefix exception**: a glob that matches nothing
  yet still passes when it has at least one wildcard-bearing
  segment (`*` is the only wildcard; `**` counts), its
  literal prefix (the static segments before the first
  wildcard-bearing segment) is non-empty, and some existing
  base path equals that prefix or lies under it
  (`prefix + "/"`). Example: with `src/a.rs` at base,
  `src/*.py` passes. Patterns with no wildcard segment
  (exact paths) get **no** exception, and wildcard-leading
  patterns (`**/*.py`, `*.py`, empty prefix) get **no**
  exception. The rule is symmetric for `allow` and `forbid`;
  failure is still `ScopeError::UselessGlob`.

### ScopeManifest

| Field | Type | Required | Constraints | Semantics |
|---|---|---|---|---|
| `task` | string | Yes | Safe token: starts alphanumeric, then ASCII alphanumeric/`_`/`-` | Task slug; also names the manifest file |
| `base` | string | Yes | Full commit OID, lowercase hex, 40 or 64 chars | Base commit the scope is measured from |
| `created_at` | string | Yes | RFC 3339 UTC (`...Z` or `+00:00`, valid calendar date/time) | Creation timestamp |
| `plan` | string | Yes | Valid repo-relative POSIX path | Plan file the scope was taken from |
| `section` | string | Yes | One non-empty heading; no newline | Plan section heading |
| `plan_hash` | string | Yes | 64 lowercase hex chars | SHA-256 of the plan section bytes |
| `allow` | string[] | Yes | Non-empty; each a valid portable glob | Globs a change may touch |
| `forbid` | string[] | Yes | Non-empty (`EmptyForbid` otherwise); each a valid portable glob | Globs that always block |
| `criteria` | string[] | No (default `[]`) | Each non-empty, no control chars | Criterion ids bound to this scope |
| `uc` | string | No | Safe token when present | Use-case slug; requires a checked seam to ever pass |
| `extension` | ScopeExtension[] | No (default `[]`; serialized as `[[extension]]`) | See `ScopeExtension` | Append-only approved extensions; appending never rewrites `allow` |

### ScopeExtension

| Field | Type | Required | Constraints | Semantics |
|---|---|---|---|---|
| `paths` | string[] | Yes | Non-empty; each a valid portable glob | Globs this extension approves |
| `reason` | string | Yes | Non-empty after trimming | Why the extension was approved |
| `approved_by` | string | Yes | Non-empty after trimming | Who approved the extension |
| `at` | string | Yes | RFC 3339 UTC | When the extension was approved |

Glob rules (shared with seams): portable POSIX paths,
case-sensitive; `*` within a segment, `**` as a whole
segment crossing directories. Invalid patterns or paths
never match. More than two extensions produces a
non-blocking `TooManyExtensions` warning.

## Worked example

```toml
task = "R9.S1.T03"
base = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
created_at = "2026-12-19T00:00:00Z"
plan = "docs/plan/R9.S1.md"
section = "R9.S1.T03 — Skill bundle aw-swe-schema"
plan_hash = "0000000000000000000000000000000000000000000000000000000000000000"
allow = [".swe/scope/R9.S1.T03.toml", "skills/aw-swe-schema/**"]
forbid = ["schema/*.json"]
criteria = ["C1", "C2"]

[[extension]]
paths = ["docs/guide.md"]
reason = "skill counts must be updated with the new bundle"
approved_by = "main"
at = "2026-12-19T01:00:00Z"
```
