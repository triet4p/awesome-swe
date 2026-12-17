# OMP runtime adapter — mapping only

This file maps the portable contract in [`../SKILL.md`](../SKILL.md)
onto the mechanisms an OMP runtime session actually provides: named
roles, spawned agents, asynchronous messages and final results,
timers, and runtime references to transcripts and job output. It owns
no portable policy. Capability limits stay in
[`roles.md`](./roles.md), evidence binding and gate conditions stay
in [`evidence-and-checkpoint.md`](./evidence-and-checkpoint.md); where
a runtime translation below would contradict those files, the
translation is rejected and the mismatch is reported to the caller.

Explicitly not here: review policy, Git and checkpoint safety rules,
receipt schema, deterministic check surfaces,
concurrency/retry/timeout choices, and any install or configuration
file. This adapter requires no particular role pack to be installed;
whatever roles the caller has configured in its runtime is the
caller's configuration (§5).

## Role and capability mapping

The caller configures one named runtime role per capability. Example
labels seen in runtime role discovery are shown for orientation only;
the binding (§2), not the label, decides what a result may be
translated as.

| Portable capability | OMP side |
|---|---|
| Caller / coordinator | The dispatching agent/session itself. It owns assignment, the binding table (§2), and acceptance; it is not spawned per assignment. |
| Planner | A caller-configured named planning role (example label: `plan`). |
| Worker | A caller-configured named worker role (example label: `worker`). |
| Evidence reviewer | A caller-configured named reviewer role (example label: `evidence-reviewer`). |
| Operator | A caller-configured named operator role (example label: `operator`), spawned fresh for each mode-bound assignment (§6). |
| Advisor | A caller-configured named advisor role (example label: `advisor`), only inside the consent scope the assignment carries. |

Any other runtime role maps to a portable capability only when the
caller explicitly assigns that capability under it. Being routed to a
named role grants nothing by itself (see `roles.md`).

## Identity: dispatch, job/agent, work

1. Before spawning, the caller writes the portable record
   (`work_id`, `attempt_id`, plus `assessment_id` or
   `consultation_id` where assigned) into the brief handed to the
   agent. The agent echoes this identity in every result.
2. Spawning (a task/dispatch call) makes the runtime allocate its own
   job/agent identity for that instance. The adapter records a
   caller-side binding: runtime handle ↔ portable identity,
   capability, and, where relevant, operator mode or assessment
   identity. The binding lives only in the caller's runtime channel.
3. On return, a result carries both its runtime handle and the echoed
   portable identity. Translation proceeds only when the handle is
   bound, the two identities agree, and the attempt is the one in
   force. An unbound handle or a mismatch is flagged to the caller,
   never silently re-bound.
4. Replacement or cancellation invalidates the old binding; a new
   attempt is a new binding under a new portable `attempt_id`.
   Runtime handles never replace `work_id`/`attempt_id` in any
   portable record.

## Async events and de-duplication at the boundary

Runtime delivery is asynchronous and may repeat or arrive late. The
adapter is the single point that turns runtime messages into portable
events, and it advances the caller at most once per binding:

| Runtime signal | Portable translation |
|---|---|
| Intermediate progress, including a reply to a progress prompt | Progress only; no state transition. |
| `ready_for_review` message | The portable readiness event for that binding — not completion, not a PASS. |
| `blocked` message or result | The portable blocked event, carrying the blocker and next action from the record. |
| Final `completed` result | A candidate completion, translated only if the §2 checks pass. |
| Timer or liveness expiry | No transition (§7). |

De-duplication and staleness rules:

- The first accepted terminal translation for a binding wins. A
  repeated delivery of the same completed result under the same
  binding is acknowledged as a duplicate and dropped; it does not
  advance the caller a second time.
- A completed result whose `attempt_id` is no longer in force (the
  attempt was replaced, cancelled, or already completed), or whose
  assessment identity does not match the binding, is stale: flagged
  and ignored for the current assignment.
- Any signal arriving after a terminal translation for its binding
  (late progress, a second readiness, a replayed completion) is
  ignored for state purposes.
- A signal from an unbound runtime handle is not translated at all.

## Artifact and history references

- Portable references are repository-relative paths (with a digest
  where the bytes matter, per the entry skill). Runtime references —
  agent output handles, history/session transcript handles, job or
  spill output files — exist only on the runtime side.
- Translation means materializing the evidence at the path the
  assignment names in its `evidence_refs`, then pointing the portable
  reference there. The runtime handle may be kept in the caller's
  binding/trace for provenance, but no portable consumer ever needs
  it to resolve the evidence.
- A transcript or history handle is an investigation aid for the
  caller, not an evidence reference. A result whose evidence exists
  only behind a runtime handle has no resolving portable reference
  until it is materialized at the named path; the adapter flags that
  gap instead of translating the handle itself.

## Discovery and override (caller-configured)

- Which named role serves each capability, and any override of that
  choice for one dispatch, are caller configuration, recorded in the
  caller's binding. This file prescribes no configuration file.
- Discovery is the runtime's own role enumeration at dispatch time.
  Installed skill files, or a clean skills-status result, do not
  prove a role is discovered or loadable; role discovery is checked
  itself, separately from skills. (In isolated-home trials, role
  discovery held exactly the named role files while skills
  install/status ran as a separate mechanism, and no role was
  executed by that check.)
- If the configured role is not discoverable, the adapter stops at
  the caller and reports the gap explicitly: capability, configured
  role name, and that no spawn occurred. It never falls back to a
  different role — in particular never to a broader-privilege one.
  Reconfiguring the mapping is a new caller decision and a new
  binding, not an adapter substitution.

## Operator modes at the boundary

The mode is part of the assignment and of the binding. A result
translates only when its mode matches both the binding and the gate
the caller is satisfying; a mismatch is rejected at the boundary,
never reinterpreted under another mode.

| Mode | Result may be translated as |
|---|---|
| `facts` | A read-only collection result. A facts result claiming writes or other actions is rejected. |
| `procedure` | The outcome of the named procedure, inside its assigned bounds. |
| `git` | The outcome of the specific named Git action. Its safety conditions live in `roles.md` and `evidence-and-checkpoint.md`, not here. |
| `checkpoint` | A checkpoint outcome bound to its matching PASS and candidate. Its conditions likewise live in those references, not here. |

Each mode-bound assignment is a fresh operator spawn, so a result
from one mode's binding can never satisfy another mode's gate.

## Watchdog (optional lifecycle supplement)

Timers, progress prompts, and job-liveness checks are optional
lifecycle aids: they may prompt for progress or surface a
wedged/no-event slot to the caller. They never translate into
completion, blocked, or a PASS by themselves. Completion events
(§3) are the primary signal, with or without a watchdog. When a
terminal translation is accepted, the caller cancels or invalidates
any outstanding timer for that binding so a late expiry cannot revive
a finished attempt.
