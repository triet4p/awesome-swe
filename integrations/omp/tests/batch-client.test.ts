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

  it("retains primary view evidence from engine stdout without exposing the raw response", async () => {
    const fixture = await Bun.file(
      new URL("./fixtures/observer-batch-result.json", import.meta.url),
    ).text();
    const client = createBatchClient(config, () => ({
      stdin: { write: () => 0, end: () => undefined },
      stdout: stream(new TextEncoder().encode(fixture)),
      stderr: stream(new Uint8Array()),
      exited: Promise.resolve(0),
      kill: () => undefined,
    }));

    const outcome = await client.send([envelope()]);
    expect(outcome).toEqual({
      ok: true,
      summary: {
        eventCount: 1,
        freshlyReconciled: true,
        conflictCount: 0,
        head_oid: "3f9a71c4e0b28d5a67c91e4b02f8d3a5c6e7b901",
        index_oid: "b4e2d8a019c3f756e2b04a9d81c7f3e250a6d813",
        view: "worktree",
        entries_sha256:
          "sha256:943812cf9929db3b6dfe79e14dff968092dcc644ce7121f23e4cff17ade3e1fb",
        entry_count: 3,
      },
    });
    const serialized = JSON.stringify(outcome);
    expect(serialized).not.toContain("root_fingerprint");
    expect(serialized).not.toContain("reconciliation_reasons");
    expect(serialized).not.toContain("sha256:c36ab699");
  });

  it("drops malformed or secret-like view metadata before returning a summary", async () => {
    const fixture = await Bun.file(
      new URL("./fixtures/observer-batch-malformed.json", import.meta.url),
    ).text();
    const client = createBatchClient(config, () => ({
      stdin: { write: () => 0, end: () => undefined },
      stdout: stream(new TextEncoder().encode(fixture)),
      stderr: stream(new Uint8Array()),
      exited: Promise.resolve(0),
      kill: () => undefined,
    }));

    const outcome = await client.send([envelope()]);
    expect(outcome).toEqual({
      ok: true,
      summary: {
        eventCount: 1,
        freshlyReconciled: true,
        conflictCount: 0,
        head_oid: "3f9a71c4e0b28d5a67c91e4b02f8d3a5c6e7b901",
        view: "worktree",
        entry_count: 3,
      },
    });
    const serialized = JSON.stringify(outcome);
    for (const sentinel of [
      "PRIVATE_INDEX_TOKEN_DO_NOT_EMIT",
      "PRIVATE_FILE_CONTENT_LINE_1",
      "PRIVATE_SECRET_VALUE",
      "PRIVATE_RAW_DIAGNOSTIC",
    ]) expect(serialized).not.toContain(sentinel);
  });
});
