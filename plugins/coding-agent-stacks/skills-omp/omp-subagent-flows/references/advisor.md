# Main-brokered advice

Main alone dispatches the named read-only advisor. Obtain explicit user approval for each consultation, including repeats. A direct user request naming this consultation counts; silence, urgency, worker interest and routing authority do not. State scope, consultation_id, question, evidence, Main's current view and whether advice is a blocker or accelerator. Never expose model metadata.

## Decision (no worker required)

Before dispatch or during planning, Main may ask about project direction, scope, sequencing, architecture or a concrete decision. Supply consultation_id, approval reference, scope (project, plan, sprint or decision), constraints, alternatives if known, one question and a bounded evidence pack (owner goals, cited plan excerpts or source pointers). No task_id, attempt_id, worker, prior failure or operator is required. Never invent identifiers. Planning advice does not authorize execution.

## Live diagnostic

For an implementation blocker, also bind task_id, attempt_id, worker runtime ID, criterion, blocker, tried hypotheses/results and one actionable question. Main can initiate after two stuck passes without a safe next step or act on an earlier qualified request. Interest alone is not a request. Reuse current evidence with cited excerpts; if a fact is missing, Main obtains it via operator facts mode before dispatch. Resolve consultation before review. No advisor offers to reviewers or Git/checkpoint executors.

## Result

Accept only a completed result matching consultation, runtime identity, scope and any live attempt. Discard stale, replaced or revoked requests. Advisor reads only supplied scope and returns a recommendation with evidence, uncertainty, alternatives and a next check, or a specific gap via its result channel. Main handles missing facts; no peer writes or automatic redispatch. Advice grants no authority, replaces no evidence and changes no gates. The worker independently verifies any applied advice. Record only durable approved decisions in plans.
