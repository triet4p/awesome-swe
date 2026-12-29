# Preview report JSON (`preview --json`)

Source of truth: `schema/preview-v1.schema.json` and
`crates/swe-report/src/preview.rs` (`PreviewReport`,
`ExplanationView`, `RowView`, `AxisView`). This is a separate
surface: `schema/context.schema.json` and
`schema/result.schema.json` belong to plugins, and
`schema/observer-v1.schema.json` belongs to the observer. Never
reuse or reinterpret those schemas as a preview report.

**Version and major-version policy:** the top-level `schema` is
the exact string `aw-swe-preview/1` (major `1`). A consumer must
reject an unrecognized major before interpreting any field; a
missing required field is never silently treated as an older or
newer compatible shape.

**Unknown-field policy:** every defined object has
`additionalProperties: false` — unknown properties are rejected,
including a `verdict` or `pass` field. Optional forward-compatible
additions belong only in `extensions`, a map whose keys match
`^[a-z0-9][a-z0-9._-]{0,63}$` (at most 16 keys). Unknown
extension keys are ignored by v1 consumers.

`--json` writes one report object to stdout; all diagnostics go
to stderr. Exit `0` means a read-only preview was emitted, never
a `check` pass, blocked/incomplete verdict, coverage claim, or
approval. Exit `2` covers usage errors, missing or unreadable
`--root`, an incomplete `--base`/`--head` pair, refs or short
OIDs, unresolvable full OIDs, and output formatting failure; no
report is emitted on exit `2`.

## Root (`PreviewReport`)

| Field | Type | Required | Constraints | Semantics |
|---|---|---|---|---|
| `schema` | string | Yes | `aw-swe-preview/1` | Versioned schema identifier and major version |
| `explanation` | object | Yes | See `Explanation` | Caller-mapped selection and authority explanation |
| `extensions` | object | No | See unknown-field policy | Optional additive data ignored by v1 consumers |

## Explanation (`ExplanationView`)

| Field | Type | Required | Constraints | Semantics |
|---|---|---|---|---|
| `mode` | string | Yes | `local` \| `base_head` | Authority mode; local never grants protected obligations |
| `base_oid` | string \| null | Yes | Full OID or null | Base commit OID, only in `base_head` mode |
| `head_oid` | string \| null | Yes | Full OID or null | Head proposal OID, never an approval |
| `grounding` | string | Yes | `real_empty` \| `missing_data` | Whether an observed empty fact set is real or unsupported by data |
| `changed_paths` | string[] | Yes | — | Filtered paths from the resolved pair |
| `python_targets` | string[] | Yes | — | Planned Python targets, never covered evidence |
| `protected_proposals` | string[] | Yes | — | Head proposals touching protected inputs |
| `profile_proposals` | string[] | Yes | — | Head proposals touching local profile config |
| `grants_protected_gate` | boolean | Yes | `false` | Preview never grants or lifts a gate |
| `inventory` | Row[] | Yes | See `Row` | Complete rule inventory, including skipped, gap, and undetermined rows |
| `planned_axes` | Axis[] | Yes | See `Axis` | Planned per-floor `requested`/`gaps`, never covered claims |
| `mixed_packages` | string[] | Yes | — | Detected package roots and languages from local discovery; an empty list is an unknown count (not zero) when `undetermined` carries `mixed package inventory could not be discovered` |
| `undetermined` | string[] | Yes | — | Deduplicated reasons for undetermined rows |
| `conflicts` | string[] | Yes | — | Competing same-authority locators and reasons; no winner |
| `rejected_proposals` | string[] | Yes | — | Filtered locators and reasons for rejected head/local proposals |
| `limits` | string[] | Yes | — | Read-only boundary statement |
| `suggested_profile` | string | No (additive) | `lightweight` \| `balanced` \| `strict` | Profile suggested from discovery facts; distinct from `default_profile_in_use` and `profile_declared` |
| `suggested_profile_reason` | string | No (additive) | — | Filtered reason for the suggestion, including why `.swe/config.toml` did not supply a profile when absent |
| `default_profile_in_use` | string | No (additive) | `lightweight` \| `balanced` \| `strict` | Existing default profile already in use; preview intent never replaces it |
| `profile_state` | string | No (additive) | `suggested` \| `declared` \| `invalid` | Local `.swe/config.toml` state: absent/unset profile, valid declared profile, or explicit misdeclared/unreadable config |
| `profile_declared` | string \| null | No (additive) | Profile token or null | Declared local profile; null when absent or invalid |
| `profile_diagnostic` | string \| null | No (additive) | Sanitized text or null | Diagnostic for invalid local config (also listed in `undetermined`); never raw TOML or arbitrary values |

## Row (`RowView`)

| Field | Type | Required | Constraints | Semantics |
|---|---|---|---|---|
| `rule_id` | string | Yes | Non-empty | Catalog rule identifier |
| `version` | integer | Yes | `0..=18446744073709551615`, exact raw lexeme | Record version; integer-valued JSON numbers are validated from their raw lexeme (`1.0` keeps version `1`, `9007199254740993.0` keeps its exact value, lossy forms such as `1.00000000000000001` are rejected) |
| `status` | string | Yes | `draft` \| `active` \| `deprecated` \| `dead` | Lifecycle status |
| `owner` | string | Yes | — | Owning team/person |
| `superseded_by` | string \| null | Yes | — | Replacement record id when retired |
| `logical_role` | string | Yes | `deterministic` \| `native` \| `heuristic` \| `semantic` \| `procedural_skill` \| `protocol` | Derived logical role |
| `verifier` | string | Yes | — | Verifier named by the record |
| `language` | string | Yes | — | Declared language axis |
| `state` | string | Yes | `selected` \| `skipped_not_applicable` \| `gap` \| `undetermined` | Planned selection state |
| `blocking` | boolean | Yes | — | Whether the record has a blocking binding and an actionable state |
| `reasons` | string[] | Yes | — | Filtered, human-readable reasons |
| `locator` | string \| null | Yes | — | Filtered source locator |
| `next_step` | string | Conditional | Non-empty for `gap`/`undetermined`; optional otherwise (`""` = no action) | Actionable recovery step; required and non-empty for `gap` and `undetermined` rows by both Draft7 `allOf`/`if`/`then` and the v1 validator |

## Axis (`AxisView`)

| Field | Type | Required | Constraints | Semantics |
|---|---|---|---|---|
| `language` | string | Yes | — | Declared floor language |
| `rule_id` | string | Yes | — | Rule associated with the axis |
| `verifier` | string | Yes | — | Verifier associated with the axis |
| `requested` | string[] | Yes | — | Planned requested targets |
| `gaps` | string[] | Yes | — | Planned gaps, never covered evidence |
| `state` | string | Yes | Same as `Row.state` | Planned axis state |

Plain text carries the same `schema` line, mode, grounding,
profile fields, inventory rows, reasons, `next_step`, and limit;
text spells states with hyphens (`skipped-not-applicable`) where
JSON uses snake_case (`skipped_not_applicable`), and prints `none`
for an empty `next_step` or a null optional profile field.
`mixed_packages` is populated from local discovery as well as from
observed base/head changes. Positive and malformed examples live
under `crates/swe-cli/tests/preview_examples/`.
