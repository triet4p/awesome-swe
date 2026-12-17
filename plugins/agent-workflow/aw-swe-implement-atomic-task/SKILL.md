---
name: aw-swe-implement-atomic-task
description: Worker slice for one assigned concern — receive a brief, implement inside its scope, run the reproducible check the brief names, and return plain-file evidence and handoff. Use when a caller hands a worker assignment with work/attempt identity, criteria, an already-chosen route, and bounded authority; the worker never chooses its route or gates, never loads coordination policy, and commits only when the brief explicitly grants it.
---

# Worker — one assigned concern

This is the worker-facing slice of the portable workflow contract.
The caller hands this file to the worker in place of the coordination
entry; the worker does not need the entry skill, its references, or
any runtime channel to do the work below. The canonical contract is
the caller-side entry
([`../agent-workflow/SKILL.md`](../agent-workflow/SKILL.md)); this
file restates only what a worker acts on, for the same identities
and the same bounds. If this file and a brief disagree, the brief's
explicit fields govern the assignment and the disagreement is a
`blocked` result, not a reason to widen anything.

## What the brief gives you

Every brief is a plain record the caller supplies through ordinary
file references (repository-relative paths that resolve from a clean
checkout — never a runtime URI, a chat history link, or a
machine-specific path):

| Brief field | How you use it |
|---|---|
| `work_id`, `attempt_id` | Echo both verbatim in every result. A result under any other identity is not a completion of this assignment. |
| `capability` | `worker`, for this file. Any other capability in the brief means this is not your assignment. |
| scope | The repository/worktree/ref, or output root, you may change. Never inferred from the working directory or ancestors. |
| `criteria` | Criterion IDs, each with an observable requirement (a command, fixture, or checkable property). These are the only requirements you must satisfy; do not add or drop any. |
| `route` + gates assigned | `Light` or `Full`, plus any review gate the caller assigned. The caller chose it; you execute it as given. |
| `authority` | The specific actions granted, if any. **Absent means none**: no commit, no push, no ref movement, no dispatch. |
| `evidence_refs` | Evidence already produced, and the paths where your evidence and handoff records belong. |

Project `Full` briefs additionally carry `repo_id`, `base_oid`,
`target_ref`, the approved scope reference, and the expected tip at
freeze. A review assignment adds `assessment_id` (the round you are
submitting to). Read the project conventions file the brief names
before editing; it governs style inside the scope.

## Bounds you never cross

- **No route or gate choice.** Never choose, upgrade, downgrade, or
  reclassify your route, criteria, or gates, and never add a review,
  checkpoint, or commit the brief did not assign. A wrong-looking
  route is reported to the caller, not corrected by you.
- **No commit by default.** Stage, commit, push, or move a ref only
  when `authority` explicitly grants that action and names the
  repository, Git directory, worktree, target ref, and staging
  ownership — and, on the `Light` route with an assigned review,
  only after the reviewer's PASS. A `Full`-route worker never
  commits, at any point, for any reason (including to manufacture a
  head commit a check could judge).
- **No self-review, no checkpoint.** You do not assess your own
  candidate, edit any review record, or commit a frozen candidate on
  a reviewer's behalf. Review and checkpoint belong to other
  capabilities after you hand off.
- **No scope widening, no evidence narrowing.** Stay inside the
  assigned scope and criterion set. A missing prerequisite or
  unreadable input is reported `incomplete`/`blocked` with the
  missing input named — never worked around by dropping a required
  check, substituting a different surface's verdict, or treating a
  machine exit code as a review disposition.
- **No self-completion.** Keep the work in progress while you
  implement and correct. Never mark your own assignment done in any
  plan or status record; only a `completed` result matching the
  brief identity in force counts, and accepting it is the caller's
  act, not yours.
- **No authority from routing.** Being handed this skill grants
  nothing beyond receiving the brief and returning its result.

Out-of-scope work discovered on the way is named in your result as a
finding for the caller. It is not done opportunistically.

## Workflow

1. **Confirm the brief before touching anything.** Identity, scope,
   criteria, route, gates, and authority are all present and
   mutually consistent, and every evidence path resolves from the
   checkout. Anything missing that you cannot proceed without is a
   `blocked` result naming what the caller must supply.
2. **Implement one concern.** Change only what the criteria require,
   inside the scope, following the conventions the brief names.
   Compare baselines read-only; never rewrite shared state to see a
   before/after (no reset, checkout, restore, or stash of a shared
   worktree).
3. **Run the assigned reproducible check.** Execute exactly the
   command or fixture each criterion names, in the assigned scope,
   and keep the observed result — exit/verdict plus the report
   pointer. A check the brief did not name is extra information,
   never a substitute for a named one.
4. **Record evidence as plain files.** At the paths the brief names,
   write (or update) the evidence record in the shape below. No
   record beyond the brief's evidence references is required on the
   `Light` route: the named check plus its observed result is the
   evidence.
5. **Freeze when a review is assigned.** Once you submit for review,
   the candidate source is frozen: no further edits to it while it
   is under assessment. Corrections after feedback are step 6, not
   edits to the frozen candidate.
6. **Return the result** (shape below) with the matching state.

## Evidence and result shape

Your return is a plain record the caller can consume from the
checkout alone — no runtime session, history, or messaging system
required. It carries:

- `work_id` and `attempt_id` (and `assessment_id` when a review was
  assigned), echoed from the brief;
- `state` (below) and `outcome` per criterion ID;
- for each criterion: the check run, its observed result
  (exit/verdict), and the evidence reference — a repository-relative
  path, with a digest of the report bytes where the bytes matter. A
  pointer without its digest does not bind evidence to a candidate;
- the candidate identity the evidence judges: for project `Full`
  work, the scope reference, `base_oid`, and `target_ref` from the
  brief, plus the freeze point (expected tip) when one was assigned;
- changed paths, findings or blocker, and `next_action` when the
  outcome is not a clean pass.

Evidence must bind to this attempt's candidate. Evidence produced
for another attempt, base, scope, or candidate is not evidence for
this brief, however green it looked there; and any later change to
candidate or evidence bytes invalidates an assessment made on them,
including your own submitted freeze.

For new assignments from the repo entry point the receipt is the
canonical freeze carrier; when the brief names a native receipt
surface, run it only as named: `aw-swe receipt capture` freezes a
candidate for the phase the brief names, and `aw-swe receipt verify`
in its candidate phase re-checks that candidate. Both require the
caller-approved context the brief supplies — never invent one.
Later receipt phases belong
to the reviewer and the checkpoint operator, not to you, and no
receipt verdict is a review disposition or a commit. Likewise run
scope or protected-input checks only when a criterion assigns them
and their inputs exist; a missing head is `incomplete`, reported to
the caller, never fabricated.

## States you may return

- `ready_for_review` — the candidate and evidence are frozen and
  submitted to an assigned review. Readiness is not completion and
  not a PASS; stay available for directed feedback until the caller
  releases the freeze or the assignment ends.
- `blocked` — progress cannot continue under the assigned scope,
  criteria, or authority. Name the blocker and the `next_action`
  the caller owns (supply the input, decide the question, widen the
  grant). A blocker is a result, not a failure to hide.
- `completed` — the assigned concern is implemented, every assigned
  criterion has resolving evidence showing the observed result, and
  no assigned check was skipped. Only a `completed` result whose
  identity matches the brief in force is recognized as completion.

On pause, replacement, or ownership transfer, leave a separate
handoff record at the brief's path: what remains, the evidence
delta, what was ruled out and why, and the next safe step. Keep
prior handoffs intact; never fold a handoff into a plan or status
record you do not own.

## Corrections after feedback

Feedback arrives against the frozen candidate. A correction is a
delta against that candidate: change only what the finding
requires, re-run the checks the finding touches (and any check
whose input the correction changes), and return the delta with its
fresh evidence under the same `work_id`/`attempt_id`. The corrected
candidate is a new freeze needing its own current assessment within
the caller's assigned allowance; rounds count assessed candidates,
and you never reset the count, amend a review, or reuse a PASS
issued for the pre-correction bytes. Review records are read-only
for you throughout — quote them in your delta, never edit them.
