---
name: aw-swe-scope
description: Use when creating a scope manifest a later check can trust, or judging a head against an approved manifest — the manifest is read at the approved ref, never the candidate copy.
---

# aw-swe scope — approved manifest, then judgement

Non-binding guidance: no gate or verdict comes from this file;
`aw-swe scope init --help`, `aw-swe scope check --help`, and
`aw-swe scope seam derive --help` are the authority for flags/exits.

## Order: init -> approve -> check

1. `scope init` creates `.swe/scope/<task>.toml` in the worktree and
   never overwrites an existing manifest (a repeat exits `2`).
   Set `base` deliberately: it is resolved to a full OID and stored.
2. Review that manifest and **commit it**; the commit is the
   approved ref later callers supply. Init alone approves nothing.
3. `scope check --task <id> --scope-ref <approved-oid>` judges a
   head against the manifest read **at that approved commit** —
   never from the candidate head or the worktree. The resolved base
   must match the manifest base or the result is incomplete (`2`).
   Standalone scope check never runs Ruff; do not expect lint there.

```sh
aw-swe scope init --task <id> --base "$base" --plan <path> --section <heading> --allow <glob> --forbid <glob>
aw-swe scope check --task <id> --scope-ref <approved-oid> --head "$H" --json; echo "exit=$?"
aw-swe scope seam derive --uc <slug> --from "$B..$H"
```

A candidate that edits its own copy of the manifest grants itself
nothing. A stale manifest (e.g. its hashed plan section changed) is
incomplete, not a pass.

Manifest and seam fields: `../aw-swe-schema/references/scope-manifest.md`,
`../aw-swe-schema/references/seam.md`.

## Seam drafts are not approvals

- `scope seam derive --uc <slug> --from <B>..<H>` only **drafts** a
  new seam file (never overwrites): directories touched by fewer
  than three files stay exact, three or more collapse to `dir/**`,
  and endpoint OIDs are recorded as provenance. Derivation grants
  no approval and activates nothing.
- A seam becomes an approval only when an approver tightens the
  draft and commits it at the approved ref a caller supplies.
  Opening a seam beyond its baseline additionally needs a reasoned
  extension record in the approved manifest; tightening needs none.
- A declared use case whose seam is missing or unreadable at the
  approved ref is incomplete (`2`) — never a pass, never a silently
  disabled leg.
