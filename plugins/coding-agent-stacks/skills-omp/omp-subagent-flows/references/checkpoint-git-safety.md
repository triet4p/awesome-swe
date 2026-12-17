# Full-Route Exact-Snapshot Checkpoint & Git Safety Protocol

This protocol applies only when executing a required checkpoint on the **Full route** (or an explicitly declared shared atomic batch boundary). It is executed solely by a fresh, non-blocking explicit `operator` subagent after matching evidence PASS.

---

## 1. Checkpoint Delegation Criteria

1. Main accepts only matching reviewer `PASS` references tied to the exact base, approved tree/diff snapshot, scope, and explicitly assigned repository/ref. A missing, stale, mismatched, or uncertain reference is not authorization. Resolve ownership or obtain fresh review; do not broaden scope. Main does not run Git, change refs, or write checkpoint records.
2. Assign a fresh async, non-blocking explicit `operator` a checkpoint-only task; only `operator` may execute checkpoints. Give it:
   - Reviewer PASS reference and reviewer-owned manifest with `snapshot_sha256`.
   - Exact repository/git-dir, worktree, `-C` root, target branch/ref, and expected base SHA.
   - Approved scope and exact checkpoint-record path under the assigned repository's `artifacts/`: `artifacts/sprint-<N>/checkpoints/` for sprint work or `artifacts/<task-id>/checkpoints/` for standalone work.
   - The executor changes no source, approves no review, and never pushes.

---

## 2. Pre-Commit Isolation & Ownership Checks

3. The executor verifies the explicit repository and target ref/base, real index, worktree, and ownership before committing:
   - Freeze/check additions, deletions, mode changes, and exact approved content against the review reference.
   - A path is eligible only if wholly task-owned, current worktree content exactly matches reviewed content, and neither index nor worktree contains unrelated user hunks. A path list is not ownership proof.
   - If mixed ownership, base/content drift, or an uncertain snapshot cannot be safely separated, stop with `commit_pending`; request ownership resolution or fresh evidence review. Never infer a repository from cwd or use an ancestor/home repository.

---

## 3. Scoped Commit Execution

4. Use the runtime-required selective commit tool from the assigned repository, honoring identity, signing and hooks. If no tool is mandated, use scoped Git porcelain only. Verify the exact owned changes and preservation of unrelated staging before committing. If the executor cannot isolate or capture the approved changes, stop as `commit_pending`; never bypass the runtime, force-add, blanket-stage or rewrite user state.

## 4. Post-Commit Verification

5. Immediately verify:
   - Target ref and expected parent/base commit SHA.
   - Committed paths and content against the approved snapshot.
   - Post-commit `git diff --cached` and `git status`. Remaining staged changes must contain only the user's intended staged changes and no reversion of committed task paths.
   - The executor writes these observations and the PASS reference in its own checkpoint record; a byte-for-byte index comparison does not replace semantic staging checks.
6. A hook/signing/identity rejection, failed commit, changed base/ref, mismatch with the reviewed snapshot, unexpected staged diff, or uncertain result leaves the task `commit_pending`. Do not bypass the failure or discard user state. Resolve ownership/cause and retry only while the same approved snapshot and expected base/ref remain valid; changed content requires fresh evidence PASS.
7. Main decides success only after matching that report to its authorization and records a concise status/reference in the plan; Main never writes the checkpoint record.
8. Required docs belong in the frozen snapshot. Later content changes require current review and a separate authorized checkpoint, never amend.
9. If the approved snapshot exceeds the commit budget in `~/.agents/rules/git.md`, land it as a stack of scoped commits (coherent sub-concerns, bottom-up, same authorization), each verified against the approved snapshot; the single checkpoint record covers the whole stack. After the last commit, follow `~/.agents/rules/git.md` to verify the actual final tip and parent order. Record the verified chain and cumulative diff against the approved base; stop as `commit_pending` on mismatch.

---

## 5. Batch & Project Boundaries

- **Atomic batch exception:** A shared atomic batch must be declared and approved as one checkpoint boundary before implementation. Every included task still gets a separate PASS; after the batch's last PASS, one frozen snapshot containing only the batch's approved changes is checkpointed before any task outside it. Never combine unreviewed work or delay independent tasks for convenience.
- **Missing repository authorization:** An actual project task without an explicitly assigned/authorized repository remains `commit_pending`; do not create/init a repository or commit a home/ancestor repository. Only work explicitly classified as non-project in its plan/assignment avoids a project checkpoint; it uses its assigned output root.
- **Corrections after checkpoint:** Reopen without resetting review counts. Reuse a live worker or replace an ended one with handoff/history; apply `evidence-review-cycle.md` for remaining rounds, Main's conditional third-round authority or owner escalation. Obtain current evidence PASS and create a separate checkpoint on top of the earlier commit through a fresh explicit `operator` executor. Never amend/rewrite an earlier checkpoint.
