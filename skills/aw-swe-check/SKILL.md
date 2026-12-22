---
name: aw-swe-check
description: Use when verifying a committed change against committed policy with `aw-swe check` — exit 2 means incomplete (not measured), never a pass and never a tool failure to hide by dropping inputs.
---

# aw-swe check — verify a committed range

Non-binding guidance: no gate, finding, or verdict comes from this
file; `aw-swe check --help` is the authority for flags and exit codes.

## Choose B and H first

Set `base` and `head` deliberately. The changed set is exactly
`base..head` resolved to commits: no implicit merge-base, and
`main`, `HEAD^`, or `HEAD` must never be assumed as the obvious
base. Only committed history between the two commits is compared;
staged, unstaged, and untracked bytes are invisible to this lane.
`--head` defaults to `HEAD` only where the reference says so.

## Run and keep the evidence

```sh
aw-swe check --changed "$B" --head "$H" --json; echo "exit=$?"
```

Prefer `--json` when a caller consumes the result: one object with
the verdict, resolved `base`/`head`, `findings[]`, and `runs[]`
(plus `reason` when incomplete). Relay the whole object, not just
the exit code. Capture stdout and the exit code separately.

Honest exits for this lane: `0` pass; `1` every required run
completed and something blocked — report the findings, do not call
the tool broken; `2` incomplete (missing or wrong-version tool,
unresolvable input, stale scope) and outranks `1`. Never "fix" a
`2` by dropping a required run, an input, or a pin: propagate it as
not-measured. Invalid usage writes a diagnostic to stderr and no
report; do not parse that prose as a result.

Report fields: `../aw-swe-schema/references/check-report.md`
(lock section: `../aw-swe-schema/references/aw-swe-lock.md`; gates
section: `../aw-swe-schema/references/gates-manifest.md`).

## Variants

- Protected inputs (`--protected-inputs`): see
  `references/protected-inputs.md` in this skill folder.
- Declared gates (`--protected-inputs --gates`, opt-in): runs the
  `gates.toml` declared at the base over the head snapshot — trusted
  code on an isolated runner only (no credentials, no network); see
  `../aw-swe-schema/references/gates-manifest.md`.
- Scope pair (`--scope-task` with `--scope-ref`): the manifest is
  read at the caller-supplied approved ref, never from the
  candidate; defer to the `aw-swe-scope` skill for how that ref is
  created and judged. A candidate that edits its own manifest copy
  grants itself nothing.
