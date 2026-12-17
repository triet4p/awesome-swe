---
name: agent-workflow
description: Portable coordination entry for assigning work under explicit scope, criteria, route, and authority. Use when a caller must hand work to a capability (planner, worker, evidence reviewer, operator, or advisor), choose Light vs Full gates, recognize completions, or decide what evidence is sufficient — without depending on a particular runtime, home directory, or provider. This is the single coordination entry; role detail lives in its references and is disclosed progressively per capability.
---

# Agent workflow — portable contract (coordination entry)

This skill is the one default entry for coordinating assigned work. It
defines only the portable contract: identity, scope, criteria, route,
authority bounds, evidence references, state transitions, and completion
conditions. The owner decision that this contract implements is recorded
in [`docs/research/85-agent-workflow-decision.md`](../../../docs/research/85-agent-workflow-decision.md);
that document owns the integration direction and is not restated or
changed here.

Boundaries:

- This layer owns scope, criteria, identity, capability, authority
  bounds, and gate/transition conditions. It does not own any runtime's
  lifecycle, selectors, concurrency, retry, or timeout choices, and it
  never stores machine-specific paths.
- Deterministic predicates belong to the `aw-swe` binary (see
  "Where deterministic checks plug in" below). This skill selects when a
  check runs at an assigned boundary; it does not reimplement the check
  or keep a second manual checklist for it.
- A runtime adapter may map these capabilities onto its own roles and
  message channels. The adapter does not copy this policy, and routing
  to a role never grants authority by itself.
- There is exactly one coordination entry: this skill. When guidance is
  split per capability, the caller hands each capability only its slice
  of this contract (progressive disclosure). A worker-facing slice does
  not load orchestration, reviewer, or operator policy, and a split-off
  worker entry is never a second workflow.

## Common input

Every assignment is a record with these fields, supplied by the caller
through ordinary file references in the checkout:

| Field | Meaning |
|---|---|
| `work_id` | Portable identity of the work item. |
| `attempt_id` | Identity of the current attempt; a replacement attempt gets a new value and the old one stops being current. |
| `capability` | The one capability being assigned (see [`references/roles.md`](./references/roles.md)). |
| scope | Explicit repository/worktree/ref, or an explicit output root for non-project work. Never inferred from cwd, home, or ancestors. |
| `criteria` | Criterion IDs, each with an observable requirement (a command, fixture, or checkable property — not a restatement of intent). |
| `route` + gates assigned | `Light` or `Full`, plus any explicitly assigned review/checkpoint gate. The route is assigned by the caller; a capability never chooses or changes its own route. |
| `authority` | The specific actions and bounds granted, if any. **Defaults to none**: an assignment with no `authority` entry grants no action beyond receiving the work and returning its result. |
| `evidence_refs` | References to evidence already produced or required, resolvable from the checkout (repository-relative paths, plus a digest where the bytes matter). |

Additional fields by situation:

- Project `Full` work also carries a caller-trusted `repo_id`,
  `base_oid`, `target_ref`, the approved scope reference, and the
  expected tip at freeze. Any Git-write authority must additionally name
  the repository, Git directory, worktree, target ref, and staging
  ownership.
- A review assignment adds `assessment_id` (cycle/round), the criterion
  set under assessment, and the candidate identity being assessed.
- An advisor assignment adds `consultation_id` and the consent scope
  (see `references/roles.md`).

Portable identity uses `work_id`/`attempt_id` only. Runtime agent/job
IDs, URIs, provider choices, and execution selectors belong to the
caller's runtime channel and are never fields of this contract.

## Common output and state transitions

Every capability returns the identity it received (`work_id`,
`attempt_id`, and `assessment_id`/`consultation_id` when assigned),
plus `state`, `outcome`, and `evidence_refs`; it adds findings or a
blocker, and `next_action`, when either applies.

Meaningful transitions are reported as events, at minimum:

- `ready_for_review` — the worker's candidate and evidence are frozen
  and submitted for an assigned review. Readiness is **not** completion
  and **not** a PASS.
- `blocked` — progress cannot continue under the assigned scope,
  criteria, or authority; the record names the blocker and next action.
- `completed` — the capability finished its assigned concern and
  reports its outcome and evidence.

Recognition rules (caller side):

1. Only a `completed` result whose `work_id` and `attempt_id` match the
   assignment currently in force is recognized as completion. Progress
   and `ready_for_review` never count as completion.
2. A result is also checked against its assignment scope: a completion,
   PASS, or checkpoint bound to a different attempt, assessment
   cycle/round, scope, base/ref, or candidate than the one currently
   assigned is not recognized for this assignment.
3. The caller invalidates an attempt when it is replaced or cancelled,
   and ignores duplicate, stale, or out-of-scope events. Replacing an
   agent never resets an assessment count (rounds count assessed
   candidates, not messages).
4. On pause, replacement, or ownership transfer, the outgoing
   capability leaves a separate handoff record (what remains, evidence
   delta, what was ruled out, next step). The handoff is not repeated
   into plan/status records.
5. Content changes after a PASS invalidate that PASS for the changed
   candidate; a correction is a new candidate needing its own current
   assessment within the assigned allowance.

## Authority defaults to none

- Routing, role selection, and assignment grant nothing by themselves:
  no Git action, no commit, no push, no advisor dispatch, no review
  gate, and no checkpoint follow from being routed.
- Each privileged action needs its own explicit grant naming the
  action and its bound (repository/worktree/ref/output root, and for
  Git: Git directory, target ref, staging ownership). Missing grant
  information is never filled by inference or fallback to a broader
  role.
- Authority is exercised only inside the assigned scope and criteria.
  Everything outside the grant is refused or reported as a blocker,
  never silently widened.

## Route choice

- **Light** (default for a small concern): narrow verification, then
  handoff. Light adds no review, checkpoint, or commit by itself. A
  Light review, once explicitly assigned, is binding. A Light commit
  happens only when explicitly granted, only inside the verified scope,
  and only after a PASS when a review was assigned.
- **Full** (material contract/risk, a trusted base/head pair, or an
  owner requirement): the worker verifies and freezes its candidate,
  an independent evidence reviewer assesses it, and only a matching
  PASS lets a fresh operator checkpoint the exact frozen candidate at
  the agreed boundary. If the checkpoint is missing or mismatched
  after PASS, the result is `commit_pending` — the route is never
  quietly downgraded to Light, and the worker never commits.

Full detail, including who may do what at each boundary, is in
[`references/evidence-and-checkpoint.md`](./references/evidence-and-checkpoint.md);
capability limits are in [`references/roles.md`](./references/roles.md).

## Where deterministic checks plug in

The skill calls existing `aw-swe` surfaces at the assigned boundaries
instead of judging by prose. Only surfaces that exist in the binary are
listed as runnable; anything else is named as a planned interface and
must not be invoked as if it existed.

| Surface (exists today) | Plugs in at | What it can and cannot prove |
|---|---|---|
| `aw-swe scope init` / `aw-swe scope check`, and `check --scope-task <task> --scope-ref <approved-oid>` | Assignment approval and scope-staleness judgement at the caller-named approved commit. | Proves the candidate judges against the approved scope manifest read at that commit. It does not freeze an uncommitted candidate. |
| `aw-swe check --changed <B> --head <H> --protected-inputs --json` | Only when a valid full-OID base/head pair `B`/`H` already exists and the criterion assigns it. | Runs trusted policy/plugins from `B` over the whole `H` tree. It cannot judge a dirty candidate, and a missing `H` is reported incomplete — never faked, and never a reason to force a worker commit. |
| `aw-swe skills install [--source <dir>]` / `aw-swe skills status` | Bundle installation into a home the operator controls, and drift judgement afterwards. | Proves the installed files match the last install's recorded inventory. It does not prove the intended source pack or that any role was loaded. |
| `aw-swe receipt capture --context <approved-context.json> --view worktree\|index\|head [--head <oid>]` / `aw-swe receipt verify --context <approved-context.json> --receipt <file> --phase candidate\|review\|pre-checkpoint\|post-checkpoint` | Candidate freeze/recapture, evidence+review binding, and checkpoint reconciliation — the canonical freeze/verification carrier for new assignments from this entry; the caller supplies the approved context (and, for review/checkpoint phases, the artifact root). | Binds candidate, evidence, review, and checkpoint observations by digest to that caller-supplied context. It manufactures none of the reviewer or operator records it binds. It is read-only: it stages, commits, and moves nothing, certifies no operator grant, and its machine verdict is never a reviewer disposition. |

Receipt exits are `0` when the phase's predicates hold, `1` on a
determined mismatch or blocker (including a non-pass reviewer
disposition at the review phase), and `2` incomplete when required
input is missing or unreadable (context, required evidence, reviewer
record, operator expectation, checkpoint head, or protected report).
The review phase reports the machine verdict and the reviewer
disposition as separate fields; neither stands in for the other.
For new assignments from this entry point, receipt capture/verify
is the canonical freeze and verification carrier (candidate →
evidence → review → checkpoint phases). The reviewer and the
operator keep their own records and dispositions; a receipt never
manufactures them. The candidate manifest is a fallback/rollback
carrier only: invoke it when receipt capture/verify is incomplete
or unproven, never as a parallel hand-entered record beside a
receipt, and only with a fresh review and snapshot on the current
candidate — a PASS made under either carrier is never
grandfathered onto changed bytes. The approved scope manifest
read at the scope commit remains a canonical input that the
receipt binds; it is not the candidate carrier.

Machine verdicts (`pass`/`blocked`/`incomplete`, exit `0`/`1`/`2`) are
evidence about a predicate; they are never a reviewer disposition and
never a checkpoint. Missing or unreadable required input is
`incomplete`, not a pass, and the required set is never narrowed to
make a run green.

## Completion conditions

A capability's result is complete when all of these hold:

1. The returned identity matches the assignment in force (rule 1–2
   above) and the outcome addresses every assigned criterion ID.
2. Each criterion's evidence reference resolves from the checkout and
   shows the observed result, not only the intended check.
3. No assigned deterministic surface was skipped, and no required
   result was replaced by a different surface's verdict.
4. Findings/blockers and `next_action` are stated when the outcome is
   not a clean pass; a `blocked` completion names what the caller must
   supply or decide.
5. Route gates assigned to the capability were discharged by their
   owners: reviewer PASS by the reviewer, checkpoint by a fresh
   operator after a matching PASS. Nobody completes another
   capability's gate.

## Never rules

- Never promote a machine verdict, a progress report, or a readiness
  event into a reviewer PASS or a completion.
- Never let the evaluator of a Full candidate also execute its
  checkpoint; the checkpoint executor is a fresh operator.
- Never dispatch an advisor outside an explicit consent scope.
- Never treat routing or role selection as Git, push, or advisor
  authority.
- Never create a second coordination workflow beside this entry, and
  never store runtime selectors or machine paths in portable records.
- Never require a hand-entered parallel candidate manifest for a new
  assignment, and never grandfather a PASS from the manifest carrier
  (or any carrier) onto a changed candidate.

## References

- [`references/roles.md`](./references/roles.md) — capabilities,
  outputs, and authority limits per role.
- [`references/evidence-and-checkpoint.md`](./references/evidence-and-checkpoint.md)
  — evidence binding, Light/Full invariants, checkpoint conditions,
  and plug-in points in detail.
- [`references/omp.md`](./references/omp.md) — mapping of this
  contract onto OMP runtime roles, events, and references (adapter
  only; no policy of its own).
