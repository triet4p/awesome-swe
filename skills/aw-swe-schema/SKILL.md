---
name: aw-swe-schema
description: Use when writing or validating any aw-swe file format — plugin manifests and rule records, receipt contexts and records, scope manifests, seams, policy, exceptions, or the JSON reports aw-swe emits — to find the exact fields, types, constraints, and a worked example for that surface.
---

# aw-swe schema — the field reference for every aw-swe file format

Non-binding guidance: this skill describes formats; the code and
`schema/*.json` files named in each reference are the authority.
Find your surface in the map, open that one reference, and copy
its worked example shape instead of guessing field names.

## Reference map

| Surface | Reference |
|---|---|
| Plugin manifest (`plugin.toml`) | `references/plugin-manifest.md` |
| Rule-record TOML (catalog records) | `references/rule-record.md` |
| Plugin context JSON (host → plugin) | `references/plugin-context.md` |
| Plugin result JSON (plugin → host) | `references/plugin-result.md` |
| Receipt context JSON (caller-approved input) | `references/receipt-context.md` |
| Receipt JSON and verify report | `references/receipt.md` |
| Evidence, review, and protected-review records | `references/review-records.md` |
| Scope manifest TOML (`.swe/scope/<task>.toml`) | `references/scope-manifest.md` |
| Seam TOML (`.swe/seams/<uc>.toml`) | `references/seam.md` |
| Policy TOML (`.swe/policy.toml`) | `references/policy.md` |
| Exception grants (`.swe/exceptions.toml`) | `references/exceptions.md` |
| Doctor counters input and doctor/coverage reports | `references/doctor-counters.md` |
| Preview report JSON (`preview --json`) | `references/preview-report.md` |
| Check report JSON (`check --json`) | `references/check-report.md` |
| Audit report JSON (`audit --json`) | `references/audit-report.md` |
| Catalog init report (`catalog init --json`) | `references/catalog-report.md` |
| Catalog lock artifact (`aw-swe.lock`) | `references/aw-swe-lock.md` |
| Declared gates manifest (`gates.toml`, gate execution) | `references/gates-manifest.md` |
| Skills bundle manifest and install marker | `references/skills-marker.md` |

## How each reference is organized

Every reference gives, per struct or section, a field table
(name, type, required or optional, constraints including enum
values, and semantics), the unknown-field rule for that format,
and at least one valid worked example. Nested structs get
their own heading and table. When a format has an exact
version string, the reference states it verbatim.

Start from the lane you are running: `plugin test` and
protected checks read the four plugin references first;
`receipt capture`/`verify` read the three receipt references;
`scope init`/`scope check` read scope-manifest, seam, and
policy; `doctor` reads doctor-counters and exceptions.
