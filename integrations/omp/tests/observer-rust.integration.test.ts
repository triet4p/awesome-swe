import { describe, expect, it } from "bun:test";
import { createBatchClient } from "../batch-client";
import { processEnvironment, readTrustedObserverConfig } from "../config";
import type { ObservationEnvelope } from "../protocol";

const config = readTrustedObserverConfig(processEnvironment());

describe("OMP to Rust observer protocol", () => {
  if (!config.ok) {
    it.skip("uses the caller-configured observer binary and root", () => {});
    return;
  }

  it("sends a v1 envelope over bounded JSONL and receives a fresh Git reconciliation", async () => {
    const envelope: ObservationEnvelope = {
      protocol: "aw-swe-observer/1",
      message_type: "observation",
      request_id: "pilot-batch-1",
      producer_id: "aw-swe-omp-observer",
      capabilities: {
        required: ["observer.events.v1"],
        optional: [],
        readiness: "degraded",
        limitations: ["native_snapshot_unavailable"],
      },
      context: {
        context_id: "pilot-session-1",
        worktree: { worktree_id: "wt-pilot-fixture", view: "worktree" },
      },
      session: {
        session_id: "pilot-session-1",
        actor: { actor_id: "worker-a", role: "sub" },
      },
      caller_binding: { work_id: "work-1", attempt_id: "attempt-1" },
      extensions: {
        omp: {
          actor_name: "task",
          depth: 1,
          parent_agent_id: "main-agent",
        },
        caller: {
          record_id: "caller-record-1",
          binding_id: "binding-1",
          revision: 1,
          boundary_id: "pilot-fixture",
          scope_ref: "scope-ref-1",
          candidate_ref: "candidate-ref-1",
        },
      },
      delivery: { delivery_id: "pilot-delivery-1", attempt: 1 },
      event: {
        event_id: "pilot-event-1",
        sequence: 1,
        generation: 1,
        kind: "reconcile_required",
        path_hints: [],
        completeness: "missing",
      },
      snapshot: {
        generation: 1,
        state: "missing",
        unavailable_reason: "native_snapshot_unavailable",
      },
    };

    const outcome = await createBatchClient(config.config).send([envelope]);
    expect(outcome.ok).toBe(true);
    if (!outcome.ok) return;
    expect(outcome.summary).toEqual({
      eventCount: 1,
      freshlyReconciled: true,
      conflictCount: 0,
    });
  });
});
