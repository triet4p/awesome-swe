# Receipt phases — required inputs per phase

Non-binding guidance; `aw-swe --help` is the authority. Run the
phases in order; each phase binds to the same frozen candidate
digest, so a later phase never re-freezes a newer snapshot.

Field tables: `../aw-swe-schema/references/receipt-context.md`,
`../aw-swe-schema/references/receipt.md`, and
`../aw-swe-schema/references/review-records.md`.

## candidate

- Inputs: fresh approved context + frozen receipt.
- The receipt is checked against its own digest, then bound field
  by field to the context (attempt, base, tip, scope commit and
  manifest digest, foreign allowance) before any recapture.
- The candidate phase stops there: recapture compares the view
  entry by entry. A stale receipt is a mismatch, never a pass.

## review

- Additionally requires every context-declared machine evidence
  record (`--evidence`, repeatable) and one reviewer record
  (`--review`) under `--artifact-root`.
- Every required run must be present; each evidence report pointer
  must match the exact bytes under the artifact root; the review
  record must bind candidate digest, criterion set, evidence-set
  digest, expected reviewer and assessment, and a pass disposition.
- Without `--review` the phase reports missing-review even when
  every machine check passed. Machine evidence never creates a
  reviewer record; a reviewer pass never erases a machine blocker.

## pre-checkpoint

- Reconciles the staged view against the frozen candidate (staged
  bytes/mode/path) and requires declared foreign staging preserved
  in the index, bound to the record frozen at capture time. A
  worktree-only foreign change is never reported as lost staging.

## post-checkpoint

- Reconciles the target ref tip, the linear parent chain from base
  through the frozen head, each operator commit against its
  assigned partition (or the derived single commit), the cumulative
  tree delta against the candidate, and leftover staged delta —
  which must be exactly the declared foreign staging.
- When the context requires a protected report, only bytes hashing
  to the declared digest for the exact observed pair with a pass
  verdict are accepted; another head or tampered bytes never pass.

Set `base` from the approved context before verifying; relay the
whole JSON diagnostic and the exit code (`0` binds, `1` mismatch,
`2` incomplete) for whichever phase ran.
