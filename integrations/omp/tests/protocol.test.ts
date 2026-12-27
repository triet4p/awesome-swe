import { describe, expect, it } from "bun:test";
import {
  BATCH_PROTOCOL,
  encodeBatch,
  MAX_BATCH_EVENTS,
  MAX_OUTPUT_BYTES,
  type ObservationEnvelope,
  parseBatchResult,
} from "../protocol";

function envelope(sequence: number): ObservationEnvelope {
  return {
    protocol: "aw-swe-observer/1",
    message_type: "observation",
    request_id: `batch-session-${sequence}`,
    producer_id: "aw-swe-omp-observer",
    capabilities: {
      required: ["observer.events.v1"],
      optional: [],
      readiness: "degraded",
      limitations: ["native_snapshot_unavailable"],
    },
    context: {
      context_id: "session-123",
      worktree: { worktree_id: "wt-test", view: "worktree" },
    },
    session: {
      session_id: "session-123",
      actor: { actor_id: "main-agent", role: "main" },
    },
    delivery: { delivery_id: `delivery-${sequence}`, attempt: 1 },
    event: {
      event_id: `event-${sequence}`,
      sequence,
      generation: 4,
      kind: "reconcile_required",
      path_hints: [],
      completeness: "missing",
    },
    snapshot: {
      generation: 4,
      state: "missing",
      unavailable_reason: "native_snapshot_unavailable",
    },
  };
}

describe("aw-swe observer batch protocol", () => {
  it("encodes one header and exact envelope bytes as newline-delimited JSON", () => {
    const message = envelope(1);
    const encoded = encodeBatch([message]);
    expect(encoded.ok).toBe(true);
    if (!encoded.ok) return;

    const lines = new TextDecoder().decode(encoded.bytes).split("\n");
    expect(JSON.parse(lines[0])).toEqual({
      protocol: BATCH_PROTOCOL,
      message_type: "batch",
      flush: true,
    });
    expect(JSON.parse(lines[1])).toEqual(message);
    expect(lines[2]).toBe("");
    expect(encoded.bytes.byteLength).toBe(
      new TextEncoder().encode(`${lines[0]}\n${lines[1]}\n`).byteLength,
    );
  });

  it("rejects a batch beyond the Rust event cap before spawning the binary", () => {
    const result = encodeBatch(
      Array.from(
        { length: MAX_BATCH_EVENTS + 1 },
        (_, index) => envelope(index + 1),
      ),
    );
    expect(result).toEqual({ ok: false, reason: "event_limit" });
  });

  it("accepts only a bounded versioned Rust response", () => {
    const response = new TextEncoder().encode(JSON.stringify({
      protocol: BATCH_PROTOCOL,
      message_type: "observer_batch_result",
      flush: true,
      git_observation_status: "freshly_reconciled",
      events: [{ intent: "reconcile_required", delivery_result: "recorded" }],
    }));
    expect(parseBatchResult(response)).toEqual({
      eventCount: 1,
      freshlyReconciled: true,
      conflictCount: 0,
    });
    expect(parseBatchResult(new Uint8Array(MAX_OUTPUT_BYTES + 1)))
      .toBeUndefined();
    expect(parseBatchResult(new TextEncoder().encode("{}"))).toBeUndefined();
  });
});
