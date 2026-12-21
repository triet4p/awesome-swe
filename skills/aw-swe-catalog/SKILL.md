---
name: aw-swe-catalog
description: Use when linting or replaying a rule catalog, or reporting coupling and change-surface metrics — audit metrics never gate, and undefined metrics still exit 0.
---

# aw-swe catalog — doctor judges; audit only reports

Non-binding guidance: no gate or verdict comes from this file;
`aw-swe doctor --help` and `aw-swe audit --help` are the authority
for flags and exit codes.

## doctor: lint and replay a snapshot

`doctor` lints a catalog snapshot (default: current directory as
product root holding `rules/` and `fixtures/`) and replays every
active rule's red/green fixtures through the same bindings as
`check`. The snapshot is only read, never modified. Exits: `0`
only notes/warnings; `1` lint, fixture, transition, or grant
errors; `2` a required replay could not complete — `2` outranks
`1`. Set `base` deliberately for the coverage pair below.

```sh
aw-swe doctor --catalog <root> --json; echo "exit=$?"
aw-swe doctor --coverage --changed "$base" --head "$H" --json; echo "exit=$?"
```

## doctor --coverage: gaps never pass

With `--coverage`, declared floor coverage is evaluated over one
pair instead of replaying fixtures; bindings are read at the base.
Exit `0` only when every declared axis is covered; any axis gap
or incomplete mandatory session is `2` — a gap is never a pass.
Catalog lint errors are `1`; `2` takes precedence.

`doctor` also verifies `aw-swe.lock` beside the snapshot and
reports it as a structured `lock` result (`matched` / `mismatch` /
`not_pinned` / `invalid` with diagnostic codes `lock-mismatch` /
`lock-invalid`); `catalog init` writes that lock on a
conflict-free run only.

Field tables: `../aw-swe-schema/references/doctor-counters.md`,
`../aw-swe-schema/references/exceptions.md`,
`../aw-swe-schema/references/policy.md`, and
`../aw-swe-schema/references/audit-report.md`; lock format:
`../aw-swe-schema/references/aw-swe-lock.md`.

## audit: report-only metrics, no threshold

`audit --metrics` reports module coupling, file fan-out, and
change surface per use case, separated into observed vs
`undefined` with a reason. A missing fact is undefined, never a
fabricated zero: no declared boundary or incomplete graph makes
coupling undefined; instability alone is undefined when
`ca + ce` is zero. Undefined coupling is an acceptable report.

```sh
aw-swe audit --metrics --changed "$base" --head "$H" --json; echo "exit=$?"
```

Audit never gates: metric values never decide the exit code and
never change a check or doctor outcome; `0` whenever metrics are
reported, undefined included (`2` only for usage/unresolvable
inputs). Scope inputs, when given, are read at the approved ref,
never the candidate — see the `aw-swe-scope` skill.
