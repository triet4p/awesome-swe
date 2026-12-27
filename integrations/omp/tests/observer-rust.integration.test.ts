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
        actor: { actor_id: "main-agent", role: "main" },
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
