---
name: aw-swe-receipt
description: Use when freezing an exact candidate snapshot or binding machine evidence, a reviewer disposition, and a checkpoint to one candidate digest — a machine verdict is never a reviewer PASS.
---

# aw-swe receipt — freeze the candidate, bind the phases

Non-binding guidance: no gate or verdict comes from this file;
`aw-swe receipt capture --help` and `aw-swe receipt verify --help`
are the authority for flags and exit codes.

## Capture one observed view

`receipt capture` freezes the delta between the approved base in a
caller-supplied context and one observed view — raw worktree bytes
(`--view worktree`), staged blob bytes actually in the index
(`--view index`), or blobs in a head tree (`--view head`). Output
is one versioned JSON receipt with a domain-separated candidate
digest; in-scope entries and foreign delta are listed distinctly.
Capture stages nothing, commits nothing, and moves no ref.

```sh
aw-swe receipt capture --context <approved-context.json> --view head --head <oid>
aw-swe receipt verify --context <context.json> --receipt <receipt.json> --phase candidate; echo "exit=$?"
```

Keep the context and receipt files outside the worktree (or
ignored), or they appear as foreign delta themselves. Expected
values are never taken from the receipt being produced.

Field tables: `../aw-swe-schema/references/receipt-context.md`,
`../aw-swe-schema/references/receipt.md`, and
`../aw-swe-schema/references/review-records.md`.

## Verify the phases in order

Verify recaptures the receipt's view under a fresh context: first
the receipt's own digest, then field-by-field binding (attempt,
base, tip, scope commit, manifest digest, foreign allowance) —
a stale receipt replayed into a new context is a mismatch. Phases
run `candidate -> review -> pre-checkpoint -> post-checkpoint`;
per-phase required inputs are in `references/phases.md` in this
skill folder. Verify never writes to the repository.

## What a receipt is not

- A machine verdict is not a reviewer PASS: the review phase
  reports machine evidence and reviewer disposition as separate
  fields, and neither erases the other.
- A receipt grants no Git authority and manufactures no records:
  it never stages, commits, moves a ref, or certifies an operator
  grant. Reviewer and operator records remain their own.
- Exits: `0` binds, `1` mismatch, `2` incomplete (unreadable
  inputs, missing evidence/review/operator expectation). Relay
  the JSON diagnostic, not just the code.
