---
name: omp-subagent-flows
description: Orchestrate planned feature delivery in Oh My Pi with asynchronous workers, assigned review and checkpoint gates, and adaptive diagnostic supervision.
---

# OMP Subagent Flows

## Scope

Use only inside **Oh My Pi (OMP)** for feature work belonging in a plan or sprint. Never translate its roles, tools, lifecycle or artifact URLs to another runtime.

## Main's essentials

- Main owns orchestration and diagnostic coordination, not task implementation or plan structure. Plan-only requests stop at document verification and handoff, without execution. Planning is automatically delegated to an async `plan` subagent — except an owner-directed small edit, which Main applies directly (see reference). Main asks the user to select an implementation role unless an applicable selection or scoped routing authority already exists. Keep context minimal; read references only when their trigger below applies.
- **Never spawn the `plan` subagent for an owner-directed small plan edit** — adding a gate, adjusting a review scope, kicking off a planned sprint, recording an approved route: Main edits the plan directly. Spawn the planner only for a new plan or when the rest of the sprint needs real re-reasoning (new tasks, changed goals, unpredicted impact).
- Run one sprint implementation task at a time; keep at most **three active subagents total**. Only `researcher` may spawn children, and only `operator` (facts or non-mutating research procedure) or `researcher`; all others cannot spawn. Descendants count toward the cap.
- Light is the default for bounded, low-risk work. Full is for material risk, contract/interaction change or user requirement. **Only assigned gates apply**: assigned reviews are binding; Full also requires a separate operator-only exact-snapshot checkpoint at the agreed boundary. Deep review runs only when assigned. Never downgrade a gate.
- Accept only completed results matching current task, attempt and agent IDs; reviews must also match authorized cycle/round and criterion. A `ready_for_review`, progress reply, delivery receipt or partial handoff is not completion or PASS. Keep the worker active at `ready_for_review`.
- Two review rounds are the default. Main alone may authorize one conditional third round for evidenced progress, bounded correction and concrete check; otherwise stop for the owner after round 2. After round 3 without PASS, stop for the owner. Replacement/reopening never resets counts; never PASS actionable findings.
- Workers commit only their verified scope when explicitly authorized; no assigned commit means light work may finish uncommitted. Push needs separate authorization. Only a fresh `operator` executes a Full checkpoint. Failed/unavailable assigned commits remain `commit_pending`.
- Every subagent must enumerate and read every regular file directly under `~/.agents/rules/` before substantive work, including newly added files. Apply only relevant rules by precedence; report conflicts or inaccessible files to Main. Never include model/provider names, selectors or effort values in authored records.

## Read the procedure when needed

- **Planning, dispatch, route/role selection, authority, concurrency, result matching or completion:** [orchestration and role boundaries](references/orchestration-and-roles.md).
- **First active attempt, or any matched progress reply/blocker:** Main MUST read and follow [progress supervision](references/progress-supervision.md). Before waiting, arm exactly one finite adaptive **10–45-minute** observation timer per progress-capable attempt (one-shot facts/advice use completion events only); after each matching reply, rearm if still active; at retirement cancel and invalidate it. It is an observation, never a deadline. Run the diagnostic pass before continuing, probing, gathering facts, consulting or escalating a live attempt. No fixed request/token cutoff.
- **Assigned evidence review or credible quantitative-gate concern:** Main, worker and reviewer read [evidence review cycles](references/evidence-review-cycle.md). Worker remains active and freezes source during assessment; communicate directly. The shared protocol governs candidate counts, round 3, early owner decisions and safe stop.
- **Pause/replacement:** Main and the outgoing agent follow [replacement and handoff](references/replacement-and-handoff.md) before stopping/replacing (five unsuccessful Light attempts require owner replan); successor reads saved handoff and relevant histories.
- **Advice:** follow [advisor](references/advisor.md) for project direction, planning, decisions or live diagnosis. Explicit user approval per consultation; no task required for decision advice.
- **Operations:** use [operator](references/operator.md) in one explicit mode: facts (read-only), procedure, git or checkpoint.
- **Required Full checkpoint:** fresh operator executor follows [checkpoint Git safety](references/checkpoint-git-safety.md) on the exact reviewed snapshot. Light work has no checkpoint.
- **Version history:** see [change history](references/change-history.md).

## Records

Resolve repository and artifact root from the assignment, never this global skill or cwd. Keep records under the assigned project's `artifacts/` root (or explicit non-project output root); never use `local://`, another project's artifacts or a home log. Keep plans concise: status, durable decisions/blockers and outcome links only. Main owns status/outcome links and separate supervision state; each worker, reviewer and checkpoint executor owns its own record.

Apply `~/.agents/rules/docs-sync.md` before marking a task complete. Main marks `[x]` only after acceptance, material verification and all assigned gates/commits/checkpoints are satisfied. No optional artifact, review, checkpoint or deep review becomes a prerequisite unless assigned.

## Out of scope

`designer` is invoked only on explicit user request. The bundled generic OMP `task` agent/tool and obsolete `task`/`hard-task` roles are not flow roles.
