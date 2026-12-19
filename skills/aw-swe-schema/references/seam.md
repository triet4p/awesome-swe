# Seam TOML (`.swe/seams/<uc>.toml`)

Source of truth: `crates/swe-model/src/seam.rs` (`Seam`,
`DerivedFrom`); checked by
`crates/swe-app/src/seam_check.rs`. The seam is stored under
`.swe/seams/<uc>.toml` and must name the same use case as the
approved scope manifest.

Unknown-field semantics: `deny_unknown_fields` on both
structs — any extra key is rejected. Optional fields
(`deny`, `exclude`, `derived_from`) default empty/absent and
are omitted on serialize when empty.

Judgement order: `exclude` removes a path from the seam
check before anything else (it only skips the seam check; it
grants nothing and the path is still judged by scope);
`deny` wins over `allow`; a path matching no `allow` glob is
outside the seam. Widening a seam — an `allow` glob not
covered by any baseline `allow`, a baseline `deny` no longer
covered, or an `exclude` not covered by any baseline
`exclude` — needs a scope extension, never a silent seam edit.

### Seam

| Field | Type | Required | Constraints | Semantics |
|---|---|---|---|---|
| `uc` | string | Yes | Must match the scope manifest `uc` and the seam file name | Use-case slug this seam belongs to |
| `allow` | string[] | Yes | Non-empty; portable globs (scope glob rules) | Globs a change may touch under this seam |
| `deny` | string[] | No (default `[]`, omitted when empty) | Portable globs | Globs that always block under this seam, even when `allow` matches |
| `exclude` | string[] | No (default `[]`, omitted when empty) | Portable globs | Globs removed from the seam check before `deny`/`allow`; exclusion is explicit per pattern, never inferred |
| `derived_from` | DerivedFrom | No | See `DerivedFrom` | Derivation provenance, present only when derived from a reference diff |

### DerivedFrom

| Field | Type | Required | Constraints | Semantics |
|---|---|---|---|---|
| `base` | string | Yes | Full commit OID | Resolved base endpoint of the reference range |
| `head` | string | Yes | Full commit OID | Resolved head endpoint of the reference range |

Derivation produces a draft only: `derived_from` is evidence
of where a proposal came from, grants no authority, and
never substitutes for approval of the seam itself.

## Worked example

```toml
uc = "schema-skill"

allow = ["skills/aw-swe-schema/**"]
deny = ["schema/*.json"]
exclude = ["skills/aw-swe-schema/references/generated.md"]

[derived_from]
base = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
head = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"
```
