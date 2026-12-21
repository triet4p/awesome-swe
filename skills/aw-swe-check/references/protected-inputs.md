# Protected inputs (`check --protected-inputs`)

Non-binding guidance; `aw-swe --help` is the authority. Full rules
live in the binary's protected lane — this file only names the
invariants a caller must not weaken.

Report and review-record fields:
`../aw-swe-schema/references/check-report.md` and
`../aw-swe-schema/references/review-records.md`. Lock format and
verification: `../aw-swe-schema/references/aw-swe-lock.md`;
declared gates: `../aw-swe-schema/references/gates-manifest.md`.

## Exact pair, trusted base

- B and H are an exact pair of full commit OIDs (40 hex digits, or
  64 in a SHA-256 repository), supplied by a trusted caller. Refs,
  short OIDs, a defaulted `HEAD`, and worktree contents are not
  accepted as substitutes; an unresolvable OID is incomplete (`2`).
- Bindings and pinned tool versions are read at **B**; checks run
  over the **H** snapshot. Each protected input changed between B
  and H is a `CFG-001` finding.
- The candidate therefore cannot relax its own gate: a policy, pin,
  or plugin changed only at H has no effect on its own check, and no
  head, worktree, or embedded copy substitutes for a missing or
  invalid B input. Plugins declared at the base run under their
  declared timeouts.

```sh
aw-swe check --changed "$B" --head "$H" --protected-inputs --json; echo "exit=$?"
```

Set `base` to the trusted full OID before verifying; never verify
against a floating ref in this lane.

## Lock and gates at the base

- When B carries `aw-swe.lock`, it is the only Ruff pin source and
  its catalog digest is recomputed from B's committed blobs; a
  malformed or version-less lock is incomplete naming
  `aw-swe.lock`, never a fallback to `tools/ruff.lock`. No lock at
  B means the legacy pin and no `lock` report section.
- `--gates` (only with `--protected-inputs`) runs the `gates.toml`
  declared at B over a clean H snapshot. It executes
  candidate-influenced code: isolated runner, no credentials, no
  network. A missing/unclassifiable gate is incomplete (`2`), a
  failed gate blocks (`1`); without `--gates` nothing runs.

## Reviews never waive

- `--protected-review-stdin` requires `--protected-inputs`; given
  alone it is a usage error.
- An approved protected-review record leaves the change visible as
  an advisory `CFG-001` finding and never waives any other finding.
- Unreadable review bytes are incomplete (`2`), not a pass.
