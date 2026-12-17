# Evidence, routes, and checkpoint

This reference detail-completes the entry skill
([`../SKILL.md`](../SKILL.md)): how evidence binds to a candidate, the
invariants of the Light and Full routes, when deterministic `aw-swe`
surfaces plug in, and the conditions under which work is complete.
Capability limits are in [`roles.md`](./roles.md).

## Three different verdicts

Keep these outcomes distinct; none converts into another:

- **Machine verdict** — the observed result of a deterministic surface
  (`pass`/`blocked`/`incomplete`; for `check` and `scope check`, exit
  `0`/`1`/`2`). It is evidence about a predicate over a named input
  pair or manifest. Exit `0` alone is never a reviewer PASS.
- **Reviewer disposition** — `pass`, `changes_requested`, or `fail`
  in the reviewer's own assessment record, bound to the exact
  candidate and evidence set examined.
- **Checkpoint outcome** — the fresh operator's record that the exact
  frozen candidate was committed under the assigned grant. A missing
  or mismatched checkpoint after PASS is `commit_pending`.

Required evidence comes from the assignment and the approved scope,
never from a result's self-declared fields. Missing or unreadable
required input is `incomplete`: report it and stop, do not narrow the
set, substitute a different surface's verdict, or report green.

## Binding evidence to a candidate

An evidence reference is usable only when it resolves from a clean
checkout and binds to the candidate it judges:

1. The reference names the criterion ID it addresses and the observed
   result (command or fixture, and its exit/verdict where the surface
   has one), plus a report pointer with a digest of the report bytes
   where the bytes matter. A pointer without its digest does not bind.
2. The candidate identity in the evidence matches the assignment:
   `work_id`, `attempt_id`, and — for project Full work — the approved
   scope reference, `base_oid`, and `target_ref` the caller assigned.
3. A review assessment additionally binds `assessment_id`
   (cycle/round), the criterion set under assessment, and the exact
   evidence set examined. Reusing a PASS for a different attempt,
   cycle/round, criterion set, candidate, or evidence set is invalid;
   changing candidate or evidence bytes after PASS invalidates it.
4. Evidence produced for a different base/head pair, scope manifest,
   or candidate is not evidence for this assignment, however green it
   was there.

The native receipt interface has shipped (see "Deterministic plug-in
points") and is, for new assignments from the repo entry point, the
canonical carrier of these bindings: the caller supplies the
approved context and these bindings are carried in receipt records.
The candidate manifest is the fallback/rollback carrier only,
invoked when receipt capture/verify is incomplete or unproven and
always with a fresh review and snapshot on the current candidate.
The contract requirements above do not change across carriers; a
PASS made under either carrier never transfers to changed bytes.

## Light route invariants

- Default for a small, contained concern: narrow verification of the
  assigned criteria, then handoff. No review, checkpoint, or commit is
  added by the route itself.
- The worker completes when its `completed` result matches the
  assignment in force and every assigned criterion has resolving
  evidence. Acceptance of that completion grants no further action.
- A Light commit exists only when explicitly granted for the exact
  verified scope (repository, Git directory, worktree, target ref,
  staging ownership), and only after a PASS if a review was assigned.
  Without that grant the worker performs no Git action at all — no
  staging, committing, or ref movement — even though its completion is
  recognized.
- A Light review, once assigned, is binding: actionable defects or
  unverified criteria block acceptance exactly as in Full.
- No mandatory record beyond the assignment's evidence references is
  invented for Light work; a reproducible check plus its observed
  result is the evidence.

## Full route invariants

- For material contract/risk work, a trusted base/head pair, or an
  owner requirement. Sequence per task, never batched across tasks:
  worker implements and verifies → candidate freezes → independent
  evidence reviewer assesses → fresh operator checkpoints the exact
  frozen candidate → caller reconciles the three verdicts.
- The Full worker never commits. Committing the candidate before the
  checkpoint is a route violation, not a shortcut to obtain a head
  commit for protected checks.
- Review binds the frozen candidate and evidence set by identity
  (attempt, cycle/round, criterion set, scope, base/ref). A PASS for
  any other binding is refused by both coordinator and operator.
- The checkpoint executor is a fresh operator, distinct from worker
  and reviewer/evaluator, acting only after a matching PASS, under an
  explicit Git grant, editing no source. It does not approve the
  review and does not push without a separate grant.
- After PASS, a missing, mismatched, or failed checkpoint is
  `commit_pending`. It is never cured by downgrading to Light,
  reusing the PASS for a corrected candidate, or treating the
  reviewer's report as the checkpoint record.
- Two assessment rounds are the default allowance; rounds count
  assessed candidates, not messages, and agent replacement never
  resets the count. A third round requires the caller's explicit,
  evidence-based authorization; exhausting the allowance without PASS
  stops for the owner rather than passing on stale evidence.
- No timer, heartbeat, or requirement that worker and reviewer be
  alive simultaneously belongs to this portable layer; the reviewer
  works on the frozen candidate, and liveness/watchdog concerns are
  the runtime's.

Content changes after PASS invalidate it. A correction is a new
candidate (new freeze, new assessment within the assigned allowance),
committed — when authorized — as its own new commit, never by amending
a checkpoint.

## Deterministic plug-in points

Surfaces are called at the boundary the assignment names. The binary
owns the algorithms; this contract owns when they run and what their
verdicts may be used for.

Existing surfaces (runnable today):

- **Scope approval** — `aw-swe scope init --task <id> --base <ref>
  --plan <path> --section <heading> --allow <glob>... --forbid
  <glob>...` creates the manifest in the worktree; the caller commits
  it to create the approved reference later checks judge against.
  `aw-swe scope check --task <id> --scope-ref <approved-oid>` and
  `check --scope-task <task> --scope-ref <approved-oid>` read the
  manifest at that approved commit, never from the candidate, and
  report incomplete (exit `2`) when the resolved base does not match
  the manifest base. Scope approval proves scope membership; it does
  not freeze an uncommitted candidate.
- **Protected pair check** — `aw-swe check --changed <B> --head <H>
  --protected-inputs --json` requires full-OID `B` and `H`, reads
  bindings and plugins at `B`, and judges the whole `H` tree; each
  changed protected input is a finding, and `--protected-review-stdin`
  carries a review record for protected changes only — it is not a
  task PASS. Plug it in only when a valid pair already exists and a
  criterion assigns it. If a criterion requires the protected pair
  before PASS and no valid head exists yet, report incomplete to the
  caller; do not fabricate a head, do not force the Full worker to
  commit, and do not reuse a protected report from another pair. A
  post-checkpoint run never repairs evidence already reviewed.
- **Bundle install/status** — `aw-swe skills install [--source
  <dir>]` installs an explicit local bundle (or the embedded default)
  into the destination the binary resolves, writing the inventory
  marker last; `aw-swe skills status` rehashes marker-listed files
  and reports matched/edited/missing. Status proves only that the
  last install's inventory still matches; it does not prove the
  intended source pack, nor that any role was loaded.

Receipt surfaces (the canonical freeze/verification carrier for new
assignments from the repo entry point; the caller supplies the
approved context):
`aw-swe receipt capture --context <approved-context.json> --view
worktree|index|head [--head <oid>]` freezes the candidate delta for
the named view, keeping in-scope inventory separate from declared
foreign delta, and `aw-swe receipt verify --context
<approved-context.json> --receipt <file> --phase
candidate|review|pre-checkpoint|post-checkpoint` re-checks that
candidate and, at the later phases, binds required evidence plus the
reviewer disposition (review), the staged view (pre-checkpoint), or
the tip/parent-chain/partition/cumulative/leftover observations
(post-checkpoint) to the same context. Contract-level requirements
these records discharge; on the rollback path the manifest carrier
must discharge the same requirements with a fresh review:

- A candidate record binds work/attempt identity, trusted repo/base/
  ref and expected tip, the caller-approved scope reference, and a
  path-relative inventory (add/modify/delete, mode, byte digest or
  tombstone) covering untracked in-scope paths, not only tracked
  files. Recapture detects byte/mode drift and out-of-scope change.
- An evidence record binds the candidate digest, criterion ID, check
  kind, observed result, and report pointer plus digest; the required
  set comes from the assignment, not the record.
- A review record binds reviewer identity (vouched for by the caller
  outside the record), `assessment_id`, criterion set, candidate
  digest, and the digest of the evidence set examined — mutation of
  evidence after PASS breaks the binding.
- A checkpoint observation binds the operator expectation carried in
  the context (grant vouched for by the caller outside the record;
  the verifier certifies no grant), review and candidate digests,
  base/ref, observed tip and parent chain, and the staged/post-commit
  byte/mode/path comparison against the reviewed candidate. Foreign
  staging preservation binds the staged foreign record frozen from
  the index at capture time — a worktree-only foreign change is
  never reported as lost staging — and after checkpoint the leftover
  staged delta must be exactly the declared foreign staging, with
  nothing remaining beyond it.
- Exit semantics as implemented: `0` the phase's predicates hold,
  `1` determined mismatch/blocker (including a non-pass reviewer
  disposition), `2` incomplete (unreadable inputs, missing required
  evidence, reviewer record, operator expectation, checkpoint head,
  or protected report). No phase emits a reviewer decision, a grant,
  or a commit, and verify never writes to the repository. Hashes
  bind bytes; they do not authenticate senders or confer authority.

For a new assignment from the repo entry point, receipt output is
the canonical carrier: the assignment supplies the approved context
(and the artifact root where the phase needs it) and the phases run
candidate → evidence → review → checkpoint. Reviewer and operator
records and dispositions remain their own; the receipt binds them
by digest and manufactures none of them. Only when receipt
capture/verify is incomplete or unproven does the assignment fall
back to the manifest carrier (rollback path), and then only with a
fresh review and snapshot on the current candidate — never a
grandfathered PASS on changed bytes, and never a parallel
hand-entered manifest beside a receipt. Live-home deployment of
this entry is a separate owner-permissioned step afterward;
nothing here installs into or rewrites a live home.

## Completion conditions

Work is complete for its capability when:

1. Identity matches the assignment in force (including
   `assessment_id`/`consultation_id` where assigned); stale,
   duplicate, or out-of-scope results are not completions.
2. Every assigned criterion has resolving, candidate-bound evidence
   showing the observed result.
3. Each assigned deterministic surface ran at its boundary, or its
   absence is reported as incomplete with the missing input named.
4. Gate outcomes came from their owners: reviewer disposition from
   the reviewer, checkpoint from a fresh operator after a matching
   PASS, machine verdicts treated only as evidence.
5. Authority limits held throughout: no ungranted Git action, no
   advisor dispatch without consent, no route self-change, no
   evidence set narrowed to reach green.
6. Findings/blockers and `next_action` are explicit whenever the
   outcome is not a clean pass.

## Refusal shapes

Refusals are ordinary results, not failures of form: return the
received identity, `state: blocked` (or the capability's refusal
outcome), the missing or mismatched item named precisely (grant,
consent, binding field, evidence, or valid head), and the
`next_action` that would unblock it. Do not substitute a broader role,
a different route, or a self-issued grant to get past a refusal.
