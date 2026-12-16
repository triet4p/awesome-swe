---
name: aw-swe-cli
description: Use when choosing an aw-swe lane or base/head pair, drafting versus approving a seam, or reporting a result — pick the lane by intent, keep drafts distinct from approvals, and preserve findings, diagnostics, and runs[] from JSON reports.
---

# AW-SWE CLI — choosing the lane, the pair, and the evidence

Non-binding guidance: this file creates no gate, finding, counter, or
verdict. It teaches an agent to invoke and report the `aw-swe` binary
correctly; the binary, at the exact spellings in `aw-swe --help`, is
the authority. The generated index of every lane, flag, and exit code
is `docs/cli.md` in this repository; worked examples and trust
guidance live in `README.md` under "Command-line binary (`aw-swe
check`)". If either source is absent from your checkout, that is a
missing input to report — never a licence to guess flags. No other
skill file is required to use this guide.

This file is deliberately **not** in the binary's embedded default
skills bundle (that bundle is the six rule-shaped files installed by
a bare `aw-swe skills install`). Install this guide only through an
explicit local bundle that names it (see "Installing this guide"
below); its absence from an isolated home is expected, not drift.

## Trigger

You must run `aw-swe`, choose between its lanes, pick a base/head
pair, or relay its result to a caller — and a wrong lane, pair, or
summary would silently change what was actually verified.

## Choosing a lane

Pick by intent first, then read that lane's exact spelling in
`docs/cli.md` or `aw-swe --help`. Never borrow flags or exit-code
meanings from a neighbouring lane.

| Intent | Lane | Decides | Never does |
|---|---|---|---|
| Verify a change against committed policy | `check` | Pass / blocked / incomplete for the committed range | Judge uncommitted worktree bytes |
| Create a scope manifest a later check can trust | `scope init` | Writes one new manifest in the worktree | Approve anything by itself; approval exists only once the manifest is committed at the ref a caller supplies |
| Judge a head against an approved manifest | `scope check` | Scope (and seam, when declared) verdict | Run Ruff — standalone scope check never runs the native lint |
| Draft a seam from a range | `scope seam derive` | Writes a new seam draft | Approve, activate, or widen anything |
| Lint a catalog snapshot and replay fixtures | `doctor` | Catalog lint/fixture verdict over a snapshot | Modify the snapshot it judges |
| Report metrics | `audit` | Observed or `undefined` metrics | Gate: values never decide an exit code, and `undefined` still exits `0` |
| Test a plugin as its author | `plugin test` | Author-check validity on fixture-local scenarios | Sandbox the plugin — it runs as trusted local code |
| Install a skills bundle | `skills install` | Copies a named bundle, then writes the marker last | Fall back from a bad explicit source to the embedded default |
| Report drift from the last install | `skills status` | matched / edited / missing per marker-listed path | Write, reinstall, or judge files outside the marker |

## Choosing B and H (the base/head pair)

- **Plain lanes.** Set both ends explicitly. The changed set is
  exactly `base..head` resolved to commits — there is no implicit
  merge-base, and `main`, `HEAD^`, or `HEAD` must never be assumed as
  "the obvious base". Only committed history between the two commits
  is compared; staged, unstaged, and untracked changes are invisible.
  `--head` defaults to `HEAD` only where the reference says so.
- **Protected lane (`--protected-inputs`).** B and H are an exact
  pair of full commit OIDs (40 hex digits, or 64 in a SHA-256
  repository), supplied by a trusted caller. Refs, short OIDs, a
  defaulted `HEAD`, and worktree contents are not accepted as
  substitutes; an unresolvable OID is incomplete (`2`). Bindings and
  the pinned tool versions are read at **B**; checks run over the
  **H** snapshot; each protected input changed between B and H is a
  `CFG-001` finding. The candidate therefore cannot relax its own
  gate: a policy, pin, or plugin changed only at H has no effect on
  its own check, and no head/worktree/embedded copy is a fallback for
  a missing or invalid B input.
- **Approved inputs.** A scope manifest and seam are read at the
  caller-supplied approved ref, never from the candidate head or the
  worktree, and the resolved base must match the manifest base or the
  result is incomplete (`2`). A candidate that edits its own copy of
  the manifest or seam grants itself nothing.
- **Reviews.** An approved protected-review record leaves the change
  visible as an advisory `CFG-001` finding and never waives any other
  finding; unreadable review bytes are incomplete (`2`).

## Seam draft versus approval

- `scope seam derive` only **drafts**: it creates a new seam file
  (never overwrites), keeps directories touched by fewer than three
  files exact, collapses three or more to `dir/**`, and records the
  range endpoint OIDs as provenance. Derivation grants no approval
  and activates nothing, and changes neither the use case, the scope,
  nor any approval state.
- A seam becomes an **approval** only when an approver tightens the
  draft and commits it into the approved snapshot a caller supplies
  as the scope ref; only then can it judge a candidate. Opening a
  seam beyond its baseline additionally needs a reasoned extension
  record in the approved manifest covering that opening; tightening
  needs nothing.
- A declared use case whose seam is missing or unreadable at the
  approved ref is incomplete (`2`) — never a pass, and never a
  silently disabled leg.

## Keeping the evidence

- Prefer `--json` when a caller will consume the result: one object
  carrying the verdict, resolved `base`/`head`, `findings[]`, and
  `runs[]` (plus `reason` when incomplete). Relay the whole object —
  do not reduce it to the exit code. Findings keep rule, location,
  severity, and message; advisory findings are visible but never
  block on their own.
- `runs[]` is part of the result, not decoration: each entry names
  the tool, whether it is required, its status (`completed`,
  `missing_tool`, `version_mismatch`, `failed`), the rules and
  targets it covered (and any `requested`/`unsupported` split), the
  observed version, and the native exit when there was one. A
  required run that did not complete is why a result can be `2` while
  completed runs still report real findings — keep both halves.
- Exit codes belong to the lane that produced them; do not merge
  them into one suite code. For `check`/`scope check`, `1` means
  every required run completed and something blocked — report the
  findings, do not call the tool broken. `2` means incomplete
  (missing or wrong-version tool, unresolvable input, stale scope)
  and outranks `1`; never "fix" a `2` by dropping a required run, an
  input, or the pin — propagate it as not-measured. `audit` exits
  `0` whenever it reports metrics, `undefined` included. `skills
  status` uses `1` for drift found, which is its own code, not a
  check verdict. Invalid usage writes a diagnostic to stderr and no
  report at all; do not parse that prose as a result.
- Capture stdout and the exit code separately (a pipe can hide one
  behind the other), and save the JSON before summarising it.

## Installing this guide

`aw-swe skills install --source <dir>` installs exactly the local
bundle in `<dir>` — a `bundle.json` version and inventory plus the
payload files — into the home resolved from `HOME`, then
`USERPROFILE`, writing the `.aw-swe-skills.json` marker last. An
explicit source never falls back to the embedded default bundle, and
a missing or invalid one installs nothing. Use an isolated home for
trials; never test an install against a real home directory.

## Verify

Set `B` and `H` deliberately (full OIDs for the protected lane), run
from inside the target repository, and keep the JSON and exit code:

```sh
B=<intended-base> H=<intended-head>
aw-swe check --changed "$B" --head "$H" --json; echo "exit=$?"
aw-swe check --changed "$B" --head "$H" --protected-inputs --json; echo "exit=$?"
aw-swe scope seam derive --uc <slug> --from "$B..$H"; echo "exit=$?"
aw-swe skills status; echo "exit=$?"
```
