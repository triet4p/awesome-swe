import { describe, expect, it } from "bun:test";
import { createBatchClient } from "../batch-client";
import type { ObservationEnvelope } from "../protocol";

const testRoot = new URL("./", import.meta.url).pathname;
const config = { binary: `${testRoot}aw-swe-test`, root: testRoot };

function envelope(): ObservationEnvelope {
  return {
    protocol: "aw-swe-observer/1",
    message_type: "observation",
    request_id: "batch-session-1",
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
    delivery: { delivery_id: "delivery-1", attempt: 1 },
    event: {
      event_id: "event-1",
      sequence: 1,
      generation: 1,
      kind: "files_changed",
      path_hints: [],
      completeness: "missing",
    },
    snapshot: {
      generation: 1,
      state: "missing",
      unavailable_reason: "native_snapshot_unavailable",
    },
  };
}

function stream(bytes: Uint8Array): ReadableStream<Uint8Array> {
  return new ReadableStream({
    start(controller) {
      if (bytes.byteLength > 0) controller.enqueue(bytes);
      controller.close();
    },
  });
}

describe("OMP batch client process boundary", () => {
  it("sends the exact bounded batch to the configured binary and root", async () => {
    const responseBytes = new TextEncoder().encode(JSON.stringify({
      protocol: "aw-swe-observer-batch/1",
      message_type: "observer_batch_result",
      flush: true,
      git_observation_status: "freshly_reconciled",
      events: [{ intent: "files_changed", delivery_result: "recorded" }],
    }));
    const written: Uint8Array[] = [];
    let ended = false;
    let argv: string[] = [];
    let cwd = "";
    const client = createBatchClient(config, (command, options) => {
      argv = command;
      cwd = options.cwd;
      return {
        stdin: {
          write: (bytes) => {
            written.push(bytes.slice());
            return bytes.byteLength;
          },
          end: () => {
            ended = true;
          },
        },
        stdout: stream(responseBytes),
        stderr: stream(new Uint8Array()),
        exited: Promise.resolve(0),
        kill: () => undefined,
      };
    });

    const outcome = await client.send([envelope()]);
    const request = new TextDecoder().decode(written[0]);
    expect(argv).toEqual([
      config.binary,
      "observer",
      "batch",
      "--root",
      config.root,
    ]);
    expect(cwd).toBe(config.root);
    expect(ended).toBe(true);
    expect(request.split("\n")).toHaveLength(3);
    expect(JSON.parse(request.split("\n")[1])).toEqual(envelope());
    expect(outcome).toEqual({
      ok: true,
      summary: { eventCount: 1, freshlyReconciled: true, conflictCount: 0 },
    });
  });

  it("does not expose raw engine stderr as an adapter result", async () => {
    const client = createBatchClient(config, () => ({
      stdin: { write: () => 0, end: () => undefined },
      stdout: stream(new Uint8Array()),
      stderr: stream(new TextEncoder().encode("PRIVATE_ENGINE_DIAGNOSTIC")),
      exited: Promise.resolve(2),
      kill: () => undefined,
    }));
    const outcome = await client.send([]);
    expect(outcome).toEqual({ ok: false, reason: "engine_failed" });
    expect(JSON.stringify(outcome)).not.toContain("PRIVATE_ENGINE_DIAGNOSTIC");
  });
});
