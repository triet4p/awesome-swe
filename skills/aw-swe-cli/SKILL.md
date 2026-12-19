---
name: aw-swe-cli
description: Use when aw-swe is the known tool but the lane is unclear — route by intent to exactly one domain skill; skip this router when the lane is already clear.
---

# aw-swe — choose the lane

Non-binding guidance: this file creates no gate, finding, or verdict.
`aw-swe --help` (and `docs/cli.md` where present) is the authority for
exact spellings; never guess flags from a neighbouring lane.

| Intent | Skill | Lane |
|---|---|---|
| Verify a committed change against committed policy | `aw-swe-check` | `check` |
| Create or judge a scope manifest; draft a seam | `aw-swe-scope` | `scope init/check`, `scope seam derive` |
| Freeze a candidate; bind review/checkpoint evidence | `aw-swe-receipt` | `receipt capture/verify` |
| Lint/replay a catalog; report coverage or metrics | `aw-swe-catalog` | `doctor`, `audit` |
| Test a plugin as its author | `aw-swe-plugin` | `plugin test` |
| Install a skills bundle; report install drift | `aw-swe-skills-distribution` | `skills install/status` |

Field tables live in the `aw-swe-schema` reference skill, not a lane:
see `../aw-swe-schema/SKILL.md` for its reference map.

Set the base/head pair deliberately in the chosen lane; never assume
`main` or `HEAD` is the intended base. Relay the whole `--json` object
and that lane's own exit code — never merge lanes into one suite code,
and never treat one lane's pass as another lane's evidence.
