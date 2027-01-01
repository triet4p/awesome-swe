import { describe, expect, it } from "bun:test";
import type { CallerAssignmentRecord, CallerRecordSource } from "../correlation";
import {
  type OmpContext,
  type OmpEventName,
  registerOmpObserver,
  type StatusRecord,
} from "../observer";
import { type ObservationEnvelope, parseBatchResult } from "../protocol";

const context: OmpContext = {
  agent: { id: "main-agent", kind: "main" },
  sessionManager: { getSessionId: () => "session-123" },
};
const testRoot = new URL("./", import.meta.url).pathname;

function harness(
  environment: Record<string, string | undefined> = {
    AW_SWE_OBSERVER_BINARY: `${testRoot}aw-swe-test`,
    AW_SWE_OBSERVER_ROOT: testRoot,
  },
  callerSource?: CallerRecordSource,
) {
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
      callerSource,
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
    expect(handlers.has("before_subagent_spawn")).toBe(true);
    fire(handlers, "before_subagent_spawn", {
      type: "before_subagent_spawn",
      spawnKey: "spawn-intent-only",
    });
    expect(reports.some((record) =>
      record.status === "spawn_intent_observed" &&
      record.outcome === "unknown" &&
      record.reason === "spawn_intent_only" &&
      record.spawn_key_present
    )).toBe(true);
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

  it("emits caller binding only for an exact observed worker identity", async () => {
    const caller = {
      sessionId: "main-session",
      actorId: "main-agent",
      actorKind: "main" as const,
      actorName: "main",
      depth: 0,
    };
    const worker: OmpContext = {
      agent: {
        id: "worker-a",
        kind: "sub",
        name: "task",
        depth: 1,
        parentId: caller.actorId,
      },
      sessionManager: { getSessionId: () => "worker-session" },
    };
    const assignment: CallerAssignmentRecord = {
      type: "assignment",
      recordId: "caller-record-1",
      sequence: 1,
      bindingId: "binding-1",
      revision: 1,
      workId: "work-1",
      attemptId: "attempt-1",
      caller,
      actor: {
        sessionId: "worker-session",
        actorId: "worker-a",
        actorKind: "sub",
        actorName: "task",
        depth: 1,
        parentId: caller.actorId,
      },
      boundaryId: "fixture-boundary",
      scopeRef: "scope-ref-1",
      candidateRef: "candidate-ref-1",
    };
    let callerProofAvailable = false;
    const callerSource: CallerRecordSource = {
      readFor: (actor) => ({
        records: actor.sessionId === "worker-session" ? [assignment] : [],
        observedIdentities: callerProofAvailable
          ? [caller, assignment.actor]
          : [assignment.actor],
      }),
    };
    const { handlers, reports, batches, handle } = harness(undefined, callerSource);

    fire(handlers, "session_start", { type: "session_start" }, worker);
    expect(reports).toContainEqual(expect.objectContaining({
      status: "capability_incomplete",
      reason: "caller_unverified_identity",
      caller_disposition: "unverified_identity",
      session_id: "worker-session",
      actor_id: "worker-a",
    }));

    fire(handlers, "turn_start", { turnIndex: 2 }, worker);
    fire(handlers, "tool_call", {
      toolCallId: "unbound-edit",
      toolName: "edit",
      input: { content: "PRIVATE_BINDING_MARKER" },
    }, worker);
    fire(handlers, "tool_execution_end", {
      toolCallId: "unbound-edit",
      toolName: "edit",
      isError: false,
      result: { content: "PRIVATE_BINDING_MARKER" },
    }, worker);
    fire(handlers, "turn_end", { turnIndex: 2 }, worker);
    await handle.whenIdle();

    expect(batches[1][0].caller_binding).toBeUndefined();
    expect(reports).toContainEqual(expect.objectContaining({
      status: "batch_result",
      outcome: "ok",
      session_id: "worker-session",
      actor_id: "worker-a",
      event_count: 1,
      caller_bound_event_count: 0,
      conflict_count: 0,
    }));

    callerProofAvailable = true;
    fire(handlers, "turn_start", { turnIndex: 3 }, worker);
    fire(handlers, "tool_call", {
      toolCallId: "bound-edit",
      toolName: "edit",
      input: { content: "PRIVATE_BINDING_MARKER" },
    }, worker);
    fire(handlers, "tool_execution_end", {
      toolCallId: "bound-edit",
      toolName: "edit",
      isError: false,
      result: { content: "PRIVATE_BINDING_MARKER" },
    }, worker);
    fire(handlers, "turn_end", { turnIndex: 3 }, worker);
    await handle.whenIdle();

    expect(batches[2][0].caller_binding).toEqual({
      work_id: "work-1",
      attempt_id: "attempt-1",
    });
    expect(reports).toContainEqual(expect.objectContaining({
      status: "caller_record",
      session_id: "worker-session",
      actor_id: "worker-a",
      caller_event: "assignment",
      caller_disposition: "applied",
      work_id: "work-1",
      attempt_id: "attempt-1",
    }));
    expect(reports).toContainEqual(expect.objectContaining({
      status: "batch_result",
      outcome: "ok",
      session_id: "worker-session",
      actor_id: "worker-a",
      event_count: 1,
      caller_bound_event_count: 1,
      conflict_count: 0,
    }));
    expect(batches[2][0].extensions).toEqual({
      omp: {
        actor_name: "task",
        depth: 1,
        parent_agent_id: "main-agent",
      },
      caller: {
        record_id: "caller-record-1",
        binding_id: "binding-1",
        revision: 1,
        boundary_id: "fixture-boundary",
        scope_ref: "scope-ref-1",
        candidate_ref: "candidate-ref-1",
      },
    });
    expect(JSON.stringify(batches)).not.toContain("PRIVATE_BINDING_MARKER");
  });

  it("emits primary view evidence from parsed batch stdout in batch_result status", async () => {
    const fixture = await Bun.file(
      new URL("./fixtures/observer-batch-result.json", import.meta.url),
    ).text();
    const handlers = new Map<
      OmpEventName,
      (event: unknown, context: OmpContext) => void
    >();
    const reports: StatusRecord[] = [];
    const handle = registerOmpObserver(
      { on: (event, handler) => handlers.set(event, handler) },
      {
        environment: {
          AW_SWE_OBSERVER_BINARY: `${testRoot}aw-swe-test`,
          AW_SWE_OBSERVER_ROOT: testRoot,
        },
        rootId: async () => "wt-test-fingerprint",
        sendBatch: async () => {
          const summary = parseBatchResult(new TextEncoder().encode(fixture));
          return summary
            ? { ok: true, summary }
            : { ok: false, reason: "invalid_engine_response" };
        },
        report: (record) => reports.push(record),
      },
    );

    fire(handlers, "session_start", { type: "session_start" });
    fire(handlers, "turn_start", { turnIndex: 1 });
    fire(handlers, "tool_call", {
      toolCallId: "edit-evidence",
      toolName: "edit",
      input: { content: "PRIVATE_EVIDENCE_CONTENT" },
    });
    fire(handlers, "tool_execution_end", {
      toolCallId: "edit-evidence",
      toolName: "edit",
      isError: false,
      result: { content: "PRIVATE_EVIDENCE_RESULT" },
    });
    fire(handlers, "turn_end", { turnIndex: 1 });
    await handle.whenIdle();

    const batches = reports.filter((record) => record.status === "batch_result");
    expect(batches.length).toBeGreaterThan(1);
    const batch = batches.at(-1);
    expect(batch).toEqual(expect.objectContaining({
      status: "batch_result",
      outcome: "ok",
      event_count: 1,
      conflict_count: 0,
      head_oid: "3f9a71c4e0b28d5a67c91e4b02f8d3a5c6e7b901",
      index_oid: "b4e2d8a019c3f756e2b04a9d81c7f3e250a6d813",
      view: "worktree",
      entries_sha256:
        "sha256:943812cf9929db3b6dfe79e14dff968092dcc644ce7121f23e4cff17ade3e1fb",
      entry_count: 3,
    }));
    const serialized = JSON.stringify(reports);
    expect(serialized).not.toContain("PRIVATE_EVIDENCE");
    expect(serialized).not.toContain("root_fingerprint");
    expect(serialized).not.toContain("reconciliation_reasons");
    expect(serialized).not.toContain("undefined");
  });

  it("does not emit malformed or secret-like batch metadata into status", async () => {
    const fixture = await Bun.file(
      new URL("./fixtures/observer-batch-malformed.json", import.meta.url),
    ).text();
    const handlers = new Map<
      OmpEventName,
      (event: unknown, context: OmpContext) => void
    >();
    const reports: StatusRecord[] = [];
    const handle = registerOmpObserver(
      { on: (event, handler) => handlers.set(event, handler) },
      {
        environment: {
          AW_SWE_OBSERVER_BINARY: `${testRoot}aw-swe-test`,
          AW_SWE_OBSERVER_ROOT: testRoot,
        },
        rootId: async () => "wt-test-fingerprint",
        sendBatch: async () => {
          const summary = parseBatchResult(new TextEncoder().encode(fixture));
          return summary
            ? { ok: true, summary }
            : { ok: false, reason: "invalid_engine_response" };
        },
        report: (record) => reports.push(record),
      },
    );

    fire(handlers, "session_start", { type: "session_start" });
    fire(handlers, "turn_start", { turnIndex: 1 });
    fire(handlers, "tool_call", {
      toolCallId: "edit-malformed",
      toolName: "edit",
      input: { content: "PRIVATE_EVIDENCE_CONTENT" },
    });
    fire(handlers, "tool_execution_end", {
      toolCallId: "edit-malformed",
      toolName: "edit",
      isError: false,
    });
    fire(handlers, "turn_end", { turnIndex: 1 });
    await handle.whenIdle();

    const batch = reports
      .filter((record) => record.status === "batch_result")
      .at(-1);
    expect(batch).toEqual(expect.objectContaining({
      status: "batch_result",
      outcome: "ok",
      head_oid: "3f9a71c4e0b28d5a67c91e4b02f8d3a5c6e7b901",
      view: "worktree",
      entry_count: 3,
    }));
    expect(batch).toBeDefined();
    if (!batch) return;
    for (const key of ["index_oid", "entries_sha256"]) {
      expect(key in batch).toBe(false);
    }
    const serialized = JSON.stringify(reports);
    for (const sentinel of [
      "PRIVATE_INDEX_TOKEN_DO_NOT_EMIT",
      "PRIVATE_FILE_CONTENT_LINE_1",
      "PRIVATE_SECRET_VALUE",
      "PRIVATE_RAW_DIAGNOSTIC",
      "PRIVATE_EVIDENCE_CONTENT",
    ]) expect(serialized).not.toContain(sentinel);
    expect(serialized).not.toContain("\\n");
  });

  it("omits view evidence fields when batch stdout has no Git view metadata", async () => {
    const handlers = new Map<
      OmpEventName,
      (event: unknown, context: OmpContext) => void
    >();
    const reports: StatusRecord[] = [];
    const handle = registerOmpObserver(
      { on: (event, handler) => handlers.set(event, handler) },
      {
        environment: {
          AW_SWE_OBSERVER_BINARY: `${testRoot}aw-swe-test`,
          AW_SWE_OBSERVER_ROOT: testRoot,
        },
        rootId: async () => "wt-test-fingerprint",
        sendBatch: async (envelopes) => ({
          ok: true,
          summary: {
            eventCount: envelopes.length,
            freshlyReconciled: true,
            conflictCount: 0,
          },
        }),
        report: (record) => reports.push(record),
      },
    );

    fire(handlers, "session_start", { type: "session_start" });
    await handle.whenIdle();

    const batch = reports.find((record) => record.status === "batch_result");
    expect(batch).toEqual(expect.objectContaining({
      status: "batch_result",
      outcome: "ok",
      event_count: 0,
      conflict_count: 0,
    }));
    expect(batch).toBeDefined();
    if (!batch) return;
    for (const key of [
      "head_oid",
      "index_oid",
      "view",
      "entries_sha256",
      "entry_count",
    ]) {
      expect(key in batch).toBe(false);
    }
    expect(JSON.stringify(batch)).not.toContain("undefined");
  });

  it("reports installed, loaded, and per-session readiness without promoting observer ack", async () => {
    const handlers = new Map<
      OmpEventName,
      (event: unknown, context: OmpContext) => void
    >();
    const reports: StatusRecord[] = [];
    let root = "wt-root-a";
    const handle = registerOmpObserver(
      { on: (event, handler) => handlers.set(event, handler) },
      {
        environment: {
          AW_SWE_OBSERVER_BINARY: `${testRoot}aw-swe-test`,
          AW_SWE_OBSERVER_ROOT: testRoot,
        },
        installation: "present",
        rootId: async () => root,
        sendBatch: async (envelopes) => ({
          ok: true,
          summary: {
            eventCount: envelopes.length,
            freshlyReconciled: true,
            conflictCount: 0,
          },
        }),
        report: (record) => reports.push(record),
      },
    );
    expect(handle.capabilityState()).toEqual(expect.objectContaining({
      installed: "present",
      loaded: "loaded",
      handshake: "unknown",
      capabilities: expect.objectContaining({
        observer_batch: { state: "not_ready", reason: "session_inactive" },
        planner: {
          state: "not_ready",
          reason: "planner_capability_unavailable",
        },
      }),
    }));

    fire(handlers, "session_start", { type: "session_start" });
    expect(handle.capabilityState().capabilities.observer_batch.state).toBe(
      "not_ready",
    );
    await handle.whenIdle();
    const ready = handle.capabilityState();
    expect(ready).toEqual(expect.objectContaining({
      installed: "present",
      loaded: "loaded",
      handshake: "compatible",
      repo_key: "wt-root-a",
      session_id: "session-123",
      view: "worktree",
    }));
    expect(ready.capabilities.observer_batch).toEqual({
      state: "ready",
      reason: "ready",
    });
    expect(ready.capabilities.planner).toEqual({
      state: "not_ready",
      reason: "planner_capability_unavailable",
    });
    expect(reports.some((record) =>
      record.status === "session_capability" &&
      record.handshake === "compatible"
    )).toBe(true);

    root = "wt-root-b";
    fire(
      handlers,
      "session_switch",
      { type: "session_switch" },
      {
        agent: { id: "main-agent", kind: "main" },
        sessionManager: { getSessionId: () => "session-456" },
      },
    );
    expect(handle.capabilityState().session_id).toBe("session-456");
    expect(handle.capabilityState().capabilities.observer_batch.state).toBe(
      "not_ready",
    );
    await handle.whenIdle();
    expect(handle.capabilityState()).toEqual(expect.objectContaining({
      repo_key: "wt-root-b",
      session_id: "session-456",
      handshake: "compatible",
    }));
  });

  it("applies caller-context handoff only after an earlier assignment read", async () => {
    const caller: RuntimeActorIdentity = {
      sessionId: "session-123",
      actorId: "main-agent",
      actorKind: "main",
      actorName: "main",
      depth: 0,
    };
    const target: RuntimeActorIdentity = {
      sessionId: "worker-session",
      actorId: "worker-a",
      actorKind: "sub",
      actorName: "task",
      depth: 1,
      parentId: caller.actorId,
    };
    const assigned: CallerAssignmentRecord = {
      type: "assignment",
      recordId: "caller-assignment",
      sequence: 1,
      bindingId: "caller-binding",
      revision: 1,
      workId: "work-1",
      attemptId: "attempt-1",
      caller,
      actor: target,
      boundaryId: "fixture-boundary",
    };
    const terminal = {
      ...assigned,
      type: "handoff" as const,
      recordId: "caller-handoff",
      sequence: 2,
    };
    let records: CallerBindingRecord[] = [assigned];
    const callerSource: CallerRecordSource = {
      readFor: () => ({
        records,
        observedIdentities: [caller, target],
      }),
    };
    const mainContext: OmpContext = {
      agent: {
        id: caller.actorId,
        kind: caller.actorKind,
        name: caller.actorName,
        depth: caller.depth,
      },
      sessionManager: { getSessionId: () => caller.sessionId },
    };
    const { handlers, reports, handle } = harness(undefined, callerSource);

    fire(handlers, "session_start", { type: "session_start" }, mainContext);
    expect(reports).toContainEqual(expect.objectContaining({
      status: "caller_record",
      caller_event: "assignment",
      caller_disposition: "applied",
      session_id: caller.sessionId,
      actor_id: caller.actorId,
      target_session_id: target.sessionId,
      target_actor_id: target.actorId,
    }));
    fire(handlers, "tool_call", {
      toolCallId: "handoff-write",
      toolName: "bash",
    }, mainContext);
    records = [assigned, terminal];
    fire(handlers, "tool_execution_end", {
      toolCallId: "handoff-write",
      toolName: "bash",
      isError: false,
    }, mainContext);
    expect(reports).toContainEqual(expect.objectContaining({
      status: "caller_record",
      caller_event: "handoff",
      caller_disposition: "applied",
      session_id: caller.sessionId,
      actor_id: caller.actorId,
      target_session_id: target.sessionId,
      target_actor_id: target.actorId,
    }));
    await handle.whenIdle();
  });
});
