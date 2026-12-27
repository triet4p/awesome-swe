import { describe, expect, it } from "bun:test";
import {
  type OmpContext,
  type OmpEventName,
  registerOmpObserver,
  type StatusRecord,
} from "../observer";
import type { ObservationEnvelope } from "../protocol";

const context: OmpContext = {
  agent: { id: "main-agent", kind: "main" },
  sessionManager: { getSessionId: () => "session-123" },
};
const testRoot = new URL("./", import.meta.url).pathname;

function harness(environment: Record<string, string | undefined> = {
  AW_SWE_OBSERVER_BINARY: `${testRoot}aw-swe-test`,
  AW_SWE_OBSERVER_ROOT: testRoot,
}) {
  const handlers = new Map<
    OmpEventName,
    (event: unknown, context: OmpContext) => void
  >();
  const reports: StatusRecord[] = [];
  const batches: ObservationEnvelope[][] = [];
  const handle = registerOmpObserver(
    { on: (event, handler) => handlers.set(event, handler) },
    {
      environment,
      rootId: async () => "wt-test-fingerprint",
      sendBatch: async (envelopes) => {
        batches.push([...envelopes]);
        return {
          ok: true,
          summary: {
            eventCount: envelopes.length,
            freshlyReconciled: true,
            conflictCount: 0,
          },
        };
      },
      report: (record) => reports.push(record),
    },
  );
  return { handlers, reports, batches, handle };
}

function fire(
  handlers: Map<OmpEventName, (event: unknown, context: OmpContext) => void>,
  name: OmpEventName,
  event: unknown,
  ctx = context,
): void {
  const handler = handlers.get(name);
  if (!handler) throw new Error(`missing OMP event handler: ${name}`);
  expect(handler(event, ctx)).toBeUndefined();
}

describe("OMP observer adapter", () => {
  it("separates tool intent from executed results and flushes one metadata-only batch per turn", async () => {
    const { handlers, reports, batches, handle } = harness();
    fire(handlers, "session_start", { type: "session_start" });
    fire(handlers, "turn_start", { turnIndex: 7 });

    fire(handlers, "tool_call", {
      toolCallId: "edit-1",
      toolName: "edit",
      input: { path: "a.txt", content: "PRIVATE_SOURCE_MARKER" },
    });
    fire(handlers, "tool_execution_start", {
      toolCallId: "edit-1",
      toolName: "edit",
      args: { content: "PRIVATE_ARGUMENT_MARKER" },
    });
    fire(handlers, "tool_execution_end", {
      toolCallId: "edit-1",
      toolName: "edit",
      isError: false,
      result: { content: "PRIVATE_RESULT_MARKER" },
    });

    fire(handlers, "tool_call", {
      toolCallId: "edit-2",
      toolName: "edit",
      input: { content: "PRIVATE_SOURCE_MARKER" },
    });
    fire(handlers, "tool_execution_start", {
      toolCallId: "edit-2",
      toolName: "edit",
      args: {},
    });
    fire(handlers, "tool_execution_end", {
      toolCallId: "edit-2",
      toolName: "edit",
      isError: false,
      result: "PRIVATE_RESULT_MARKER",
    });
    fire(handlers, "tool_call", {
      toolCallId: "shell-1",
      toolName: "bash",
      input: { command: "PRIVATE_COMMAND_MARKER" },
    });
    fire(handlers, "tool_execution_start", {
      toolCallId: "shell-1",
      toolName: "bash",
      args: { command: "PRIVATE_COMMAND_MARKER" },
    });
    fire(handlers, "tool_execution_end", {
      toolCallId: "shell-1",
      toolName: "bash",
      isError: false,
      result: "PRIVATE_STDOUT_MARKER",
    });

    fire(handlers, "turn_end", { turnIndex: 7 });
    await handle.whenIdle();

    expect(batches.map((batch) => batch.length)).toEqual([0, 3]);
    const events = batches[1];
    expect(events.map((envelope) => envelope.event.kind)).toEqual([
      "files_changed",
      "files_changed",
      "worktree_changed",
    ]);
    expect(events.map((envelope) => envelope.event.sequence)).toEqual([
      1,
      2,
      3,
    ]);
    expect(events.every((envelope) => envelope.event.generation === 7)).toBe(
      true,
    );
    expect(events.every((envelope) => envelope.event.path_hints.length === 0))
      .toBe(true);
    expect(events.every((envelope) => envelope.snapshot.state === "missing"))
      .toBe(true);
    expect(events[0].session).toEqual({
      session_id: "session-123",
      actor: { actor_id: "main-agent", role: "main" },
    });
    expect("caller_binding" in events[0]).toBe(false);
    expect(JSON.stringify({ events, reports })).not.toContain("PRIVATE_");
    expect(reports.filter((record) => record.status === "tool_intent"))
      .toHaveLength(3);
    expect(reports.filter((record) => record.status === "tool_result"))
      .toHaveLength(3);
    expect(handlers.has("session_stop")).toBe(true);
    expect(handlers.has("agent_end" as OmpEventName)).toBe(false);
    expect(handlers.has("before_subagent_spawn" as OmpEventName)).toBe(false);
    fire(handlers, "session_stop", { type: "session_stop" });
    expect(reports.some((record) => record.status === "session_stop_observed"))
      .toBe(true);
  });

  it("marks an intent without a result as unknown instead of claiming execution or wait", async () => {
    const { handlers, reports, batches, handle } = harness();
    fire(handlers, "session_start", { type: "session_start" });
    fire(handlers, "turn_start", { turnIndex: 2 });
    fire(handlers, "tool_call", {
      toolCallId: "pending-1",
      toolName: "bash",
      input: { command: "PRIVATE_COMMAND_MARKER" },
    });
    fire(handlers, "turn_end", { turnIndex: 2 });
    await handle.whenIdle();

    expect(batches[1]).toHaveLength(1);
    expect(batches[1][0].event.kind).toBe("reconcile_required");
    expect(batches[1][0].snapshot.unavailable_reason).toBe(
      "tool_result_unobserved",
    );
    expect(
      reports.some((record) =>
        record.status === "unobserved_intents" && record.count === 1
      ),
    ).toBe(true);
    expect(JSON.stringify({ batches, reports })).not.toContain(
      "PRIVATE_COMMAND_MARKER",
    );
  });

  it("does not infer a binary or root from the OMP working directory", async () => {
    const { handlers, reports, batches, handle } = harness({});
    fire(handlers, "session_start", { type: "session_start" });
    fire(handlers, "turn_start", { turnIndex: 1 });
    fire(handlers, "tool_call", {
      toolCallId: "edit-1",
      toolName: "edit",
      input: {},
    });
    fire(handlers, "tool_execution_end", {
      toolCallId: "edit-1",
      toolName: "edit",
      isError: false,
    });
    fire(handlers, "turn_end", { turnIndex: 1 });
    await handle.whenIdle();

    expect(batches).toHaveLength(0);
    expect(
      reports.some((record) =>
        record.status === "capability_incomplete" &&
        record.reason === "trusted_config_missing"
      ),
    ).toBe(true);
    expect(
      reports.some((record) =>
        record.reason === "trusted_engine_or_identity_unavailable"
      ),
    ).toBe(true);
  });

  it("caps a turn batch and reports the omitted event count", async () => {
    const { handlers, reports, batches, handle } = harness();
    fire(handlers, "session_start", { type: "session_start" });
    fire(handlers, "turn_start", { turnIndex: 4 });
    for (let index = 0; index < 130; index += 1) {
      const callId = `edit-${index}`;
      fire(handlers, "tool_call", {
        toolCallId: callId,
        toolName: "edit",
        input: {},
      });
      fire(handlers, "tool_execution_end", {
        toolCallId: callId,
        toolName: "edit",
        isError: false,
      });
    }
    fire(handlers, "turn_end", { turnIndex: 4 });
    await handle.whenIdle();

    expect(batches[1]).toHaveLength(128);
    expect(batches[1].at(-1)?.event.kind).toBe("reconcile_required");
    expect(reports.some((record) =>
      record.status === "capability_incomplete" &&
      record.reason === "batch_event_limit" &&
      record.count === 3
    )).toBe(true);
  });

  it("treats a failed tool execution as reconciliation, not a file-change claim", async () => {
    const { handlers, reports, batches, handle } = harness();
    fire(handlers, "session_start", { type: "session_start" });
    fire(handlers, "turn_start", { turnIndex: 5 });
    fire(handlers, "tool_call", {
      toolCallId: "failed-edit",
      toolName: "edit",
      input: {},
    });
    fire(handlers, "tool_execution_end", {
      toolCallId: "failed-edit",
      toolName: "edit",
      isError: true,
      result: { content: "PRIVATE_ERROR_DETAIL" },
    });
    fire(handlers, "turn_end", { turnIndex: 5 });
    await handle.whenIdle();

    expect(batches[1][0].event.kind).toBe("reconcile_required");
    expect(
      reports.some((record) =>
        record.status === "tool_result" && record.outcome === "error"
      ),
    ).toBe(true);
    expect(JSON.stringify({ batches, reports })).not.toContain(
      "PRIVATE_ERROR_DETAIL",
    );
  });
});
