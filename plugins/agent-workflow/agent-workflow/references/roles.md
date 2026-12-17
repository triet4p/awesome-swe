# Roles and authority limits

This reference defines the capabilities of the portable contract, the
output each owes, and the authority each must never assume. The entry
skill ([`../SKILL.md`](../SKILL.md)) owns identity, transitions, and
route choice; this file owns who may do what. Each capability receives
only its own slice of the contract (progressive disclosure): being
assigned one capability grants no knowledge obligation — and no
authority — for the others.

General rules for every capability:

- Authority defaults to none. An assignment grants only the actions
  its `authority` field names, inside the assigned scope, bound to the
  explicit repository/worktree/ref or output root.
- Routing grants nothing: role selection implies no Git action, no
  commit, no push, no advisor dispatch, and no gate outcome.
- No capability promotes another capability's result: a worker cannot
  turn a machine verdict into a review PASS, an evaluator cannot
  checkpoint its own assessment, and nobody completes another
  capability's gate.
- Portable records carry `work_id`/`attempt_id` (and
  `assessment_id`/`consultation_id` where assigned). Runtime agent/job
  IDs, URIs, and provider or execution selectors stay with the
  caller's runtime channel; the caller, not the record, vouches for
  the runtime identity behind a result.
- When an action would exceed the grant, the capability refuses it or
  reports `blocked` with a `next_action` — it never falls back to a
  broader role.

## Caller / coordinator

Owns assignment and status. It assigns scope, route, criteria, and
gates inside the owner's authority; checks returned identity against
the assignment in force; accepts or rejects gate outcomes; updates
plan/status records; and invalidates replaced or cancelled attempts.

Limits:

- Must not convert a machine verdict (exit code, check report) into a
  reviewer PASS, and must not treat readiness or progress as
  completion.
- Must not execute the Full checkpoint itself: after a matching PASS,
  checkpointing belongs to a fresh operator (below).
- Must not grant Git, push, or advisor authority implicitly through
  routing choices; each grant is explicit and bounded.
- Must not pass a stale, duplicate, or out-of-scope result (wrong
  attempt, cycle/round, scope, base/ref, or candidate) as the current
  assignment's outcome.

## Planner

Creates plan structure: scope, acceptance criteria, milestones, and
gate boundaries, within the owner's instructions.

Limits:

- Does not execute the plan's work and does not verify its own plan
  as evidence.
- Must not change criteria that were already approved; a criterion
  change is a new assignment decision by the caller/owner, recorded
  as such.
- Plan/status records carry outcomes and links only, never execution
  logs or supervision state.

## Worker

Changes one concern inside the assigned scope, verifies it with the
surfaces the assignment names, and records evidence and delta for
handoff. A worker may commit only when the assignment explicitly
grants it (Light route, verified scope, after PASS when a review was
assigned). A Full-route worker never commits.

Limits:

- Must not edit the reviewer's assessment or any review record, and
  must not change its own route, criteria, or gates.
- Must not widen scope, criteria, or evidence requirements on its own;
  a missing prerequisite is reported as incomplete/blocked, not
  worked around by narrowing the required set.
- Must not take Git actions (stage, commit, push, move refs) without
  an explicit grant naming repository, Git directory, worktree,
  target ref, and staging ownership. Recognized completion of the
  worker's concern confers no Git authority by itself.
- Must not act as its own evidence reviewer and must not checkpoint
  its own candidate.
- On handoff it freezes the submitted source (no further edits to the
  candidate under assessment) and reports corrections as a delta
  against that candidate.

## Evidence reviewer

Independently assesses whether the frozen candidate and its evidence
satisfy the assigned criterion set. The reviewer is read-only on the
source and on the worker's records, and owns its assessment record:
`assessment_id` (cycle/round), criterion set, candidate identity,
evidence set examined, disposition (`pass`, `changes_requested`, or
`fail`), and findings. A reviewer PASS is a disposition about the
exact candidate and evidence set assessed; any later change to either
invalidates it.

Limits:

- Must not edit the candidate, the worker's summary, or any source
  under assessment, and must not fix findings instead of reporting
  them.
- Must not accept a candidate or evidence set bound to a different
  attempt, cycle/round, scope, base/ref, or criterion set than the one
  assigned; mismatch is reported, never silently re-bound.
- Must not treat a machine verdict as its own disposition, and must
  not erase an assigned machine blocker/incomplete by passing.
- An optional Light review, once assigned, is binding like a required
  one: actionable defects or unverified criteria are not a PASS.
- The evaluator of a candidate must not also execute that candidate's
  checkpoint.

Deep review is a different capability: it is assigned separately, only
for cross-task or systemic risk, and its result never substitutes for
the per-candidate evidence assessment unless the assignment says so.

## Operator

Executes one explicitly assigned mode. The mode is part of the
assignment, and modes do not bleed into each other:

- **facts** — read-only collection of repository, ref, or environment
  facts for the caller. Grants no Git action.
- **procedure** — runs a named procedure (build, test, install, or
  similar) inside its stated bounds. Grants no Git action unless the
  procedure assignment says so explicitly.
- **git** — performs the specific Git action the assignment names,
  under an explicit grant (repository, Git directory, worktree,
  target ref, staging ownership). Hooks, signing, and history-safety
  rules always apply; no amend, rewrite, or bypass.
- **checkpoint** — for Full work only: a fresh executor, distinct
  from the worker and from the evidence reviewer/evaluator, commits
  the exact frozen candidate after a matching PASS, at the agreed
  boundary. The checkpoint record binds the PASS, the candidate, the
  base/ref, and the observed commit chain.

Limits (all modes):

- Must not approve its own work as a review, and must not edit source
  to make a gate pass (checkpoint mode edits no source at all).
- Must not push unless push is separately and explicitly granted.
- Must not accept a PASS bound to a different candidate, attempt,
  cycle/round, base, or ref than the frozen snapshot in hand; a
  mismatched or missing checkpoint after PASS is `commit_pending`,
  reported to the caller, never downgraded or retried under a
  different route.
- Facts and routing modes confer no Git authority whatsoever.

## Advisor

Gives bounded advice on one consultation inside an explicit consent
scope. The assignment carries a `consultation_id`, the question, the
evidence considered, and the consent scope (topic and bounds the
advice may cover).

Limits:

- **Consent-gated dispatch**: no advisor is assigned before explicit
  consent covers that consultation. An assignment arriving without a
  consent scope is refused (returned as not accepted, with the missing
  consent named as the blocker/next action) — advice is never
  solicited first and consented afterwards.
- Advice is neither evidence nor a gate outcome nor execution
  authority. The caller decides whether to try advice; the worker
  independently verifies any advice it uses and records the observed
  result.
- The advisor does not execute, does not edit records, and does not
  widen the consultation on its own; out-of-scope questions are
  returned as such.
- Reviewers and checkpoint-only operators do not request advisors.

## Separation invariants (summary)

1. Worker ≠ reviewer for the same candidate; reviewer is read-only
   and owns only its assessment.
2. Evaluator ≠ checkpoint executor; the Full checkpoint executor is a
   fresh operator acting only after a matching PASS.
3. Coordinator ≠ checkpoint executor for Full, and coordinator ≠
   reviewer: it accepts gates, it does not manufacture them.
4. Machine verdict ≠ reviewer disposition ≠ checkpoint outcome; no
   layer converts one into another.
5. Routing/selection ≠ authority: Git, push, and advisor actions each
   need their own explicit, bounded grant.
