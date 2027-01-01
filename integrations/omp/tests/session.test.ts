import { describe, expect, it } from "bun:test";
import type { BatchOutcome } from "../batch-client";
import {
  type OmpContext,
  type OmpEventName,
  type OmpExtensionApi,
  registerOmpObserver,
  type StatusRecord,
} from "../observer";
import type { ObservationEnvelope } from "../protocol";

const testRoot = new URL("./", import.meta.url).pathname;
const environment = {
  AW_SWE_OBSERVER_BINARY: `${testRoot}aw-swe-test`,
  AW_SWE_OBSERVER_ROOT: testRoot,
};
const mainContext: OmpContext = {
  agent: { id: "main-agent", kind: "main", name: "main", depth: 0 },
  sessionManager: { getSessionId: () => "session-123" },
};

type Handler = (event: unknown, context: OmpContext) => void;

interface HarnessOptions {
  environment?: Record<string, string | undefined>;
  installation?: "present" | "absent" | "unknown";
  rootId?: (root: string) => Promise<string>;
  sendBatch?: (
    envelopes: readonly ObservationEnvelope[],
  ) => Promise<BatchOutcome>;
  extraApi?: Record<string, unknown>;
  failingEvents?: readonly OmpEventName[];
  omitOn?: boolean;
  onThrows?: boolean;
}

function harness(options: HarnessOptions = {}) {
  const handlers = new Map<OmpEventName, Handler>();
  const reports: StatusRecord[] = [];
  const on = (event: OmpEventName, handler: Handler): void => {
    if (options.onThrows || options.failingEvents?.includes(event)) {
      throw new Error("unsupported hook");
    }
    handlers.set(event, handler);
  };
  const api = options.omitOn
    ? { ...options.extraApi }
    : { ...options.extraApi, on };
  const handle = registerOmpObserver(api as unknown as OmpExtensionApi, {
    environment: options.environment ?? environment,
    installation: options.installation,
    rootId: options.rootId ?? (async () => "wt-test-root"),
    sendBatch: options.sendBatch ??
      (async (envelopes) => ({
        ok: true,
        summary: {
          eventCount: envelopes.length,
          freshlyReconciled: true,
          conflictCount: 0,
        },
      })),
    report: (record) => reports.push(record),
  });
  return { handlers, reports, handle };
}

function fire(
  handlers: Map<OmpEventName, Handler>,
  name: OmpEventName,
  event: unknown,
  context: OmpContext = mainContext,
): void {
  const handler = handlers.get(name);
  if (!handler) throw new Error(`missing OMP event handler: ${name}`);
  handler(event, context);
}

function okOutcome(eventCount: number, conflictCount = 0): BatchOutcome {
  return {
    ok: true,
    summary: {
      eventCount,
      freshlyReconciled: true,
      conflictCount,
    },
  };
}

describe("session-scoped OMP capability state", () => {
  it("invalidates observer readiness on engine loss and never promotes planner", async () => {
    const outcomes: BatchOutcome[] = [
      okOutcome(0),
      { ok: false, reason: "engine_unavailable" },
      { ok: false, reason: "invalid_engine_response" },
      {
        ok: true,
        summary: {
          eventCount: 1,
          freshlyReconciled: false,
          conflictCount: 0,
        },
      },
      okOutcome(1, 1),
      okOutcome(1),
    ];
    let call = 0;
    const { handlers, handle } = harness({
      sendBatch: async () =>
        outcomes[call++] ?? outcomes[outcomes.length - 1],
    });
    const turn = async (index: number): Promise<void> => {
      fire(handlers, "turn_start", { turnIndex: index });
      fire(handlers, "tool_call", {
        toolCallId: `edit-${index}`,
        toolName: "edit",
        input: {},
      });
      fire(handlers, "tool_execution_end", {
        toolCallId: `edit-${index}`,
        toolName: "edit",
        isError: false,
      });
      fire(handlers, "turn_end", { turnIndex: index });
      await handle.whenIdle();
    };

    fire(handlers, "session_start", { type: "session_start" });
    await handle.whenIdle();
    expect(handle.capabilityState().capabilities.observer_batch).toEqual({
      state: "ready",
      reason: "ready",
    });
    expect(handle.capabilityState().capabilities.planner).toEqual({
      state: "not_ready",
      reason: "planner_capability_unavailable",
    });

    await turn(1);
    expect(handle.capabilityState().handshake).toBe("unavailable");
    expect(handle.capabilityState().capabilities.observer_batch).toEqual({
      state: "not_ready",
      reason: "engine_unavailable",
    });

    await turn(2);
    expect(handle.capabilityState().handshake).toBe("incompatible");
    expect(handle.capabilityState().capabilities.observer_batch).toEqual({
      state: "not_ready",
      reason: "invalid_engine_response",
    });

    await turn(3);
    expect(handle.capabilityState().handshake).toBe("compatible");
    expect(handle.capabilityState().capabilities.observer_batch).toEqual({
      state: "not_ready",
      reason: "reconciliation_incomplete",
    });

    await turn(4);
    expect(handle.capabilityState().capabilities.observer_batch).toEqual({
      state: "not_ready",
      reason: "conflict_requires_reconciliation",
    });

    await turn(5);
    expect(handle.capabilityState().capabilities.observer_batch).toEqual({
      state: "ready",
      reason: "ready",
    });
    expect(handle.capabilityState().capabilities.planner).toEqual({
      state: "not_ready",
      reason: "planner_capability_unavailable",
    });
  });

  it("recognizes the observed OMP surface fail-closed", async () => {
    const uiContext: OmpContext = {
      agent: { id: "main-agent", kind: "main", name: "main", depth: 0 },
      sessionManager: { getSessionId: () => "session-ui" },
      ui: {
        setStatus: () => undefined,
        notify: () => undefined,
      },
      hasUI: true,
      mode: "tui",
    };
    const { handlers, handle } = harness({
      extraApi: {
        registerCommand: () => undefined,
        sendMessage: () => undefined,
      },
    });
    fire(handlers, "session_start", { type: "session_start" }, uiContext);
    await handle.whenIdle();
    const surface = handle.capabilityState().capabilities;
    expect(surface.identity).toEqual({ state: "ready", reason: "ready" });
    expect(surface.ui_status).toEqual({ state: "ready", reason: "ready" });
    expect(surface.ui_notify).toEqual({ state: "ready", reason: "ready" });
    expect(surface.command).toEqual({ state: "ready", reason: "ready" });
    expect(surface.next_turn).toEqual({
      state: "not_ready",
      reason: "next_turn_semantics_unverified",
    });
    expect(surface.prepare).toEqual({
      state: "not_ready",
      reason: "prepare_hook_unobserved",
    });
    expect(surface.stop).toEqual({ state: "ready", reason: "ready" });
    expect(surface.shutdown).toEqual({ state: "ready", reason: "ready" });
    expect(surface.rpc).toEqual({ state: "not_ready", reason: "mode_not_rpc" });

    fire(
      handlers,
      "before_agent_start",
      { type: "before_agent_start" },
      uiContext,
    );
    expect(handle.capabilityState().capabilities.prepare).toEqual({
      state: "ready",
      reason: "ready",
    });

    const noUiContext: OmpContext = {
      ...uiContext,
      sessionManager: { getSessionId: () => "session-rpc" },
      hasUI: false,
      mode: "rpc",
    };
    const minimal = harness();
    fire(
      minimal.handlers,
      "session_start",
      { type: "session_start" },
      noUiContext,
    );
    await minimal.handle.whenIdle();
    const rpc = minimal.handle.capabilityState().capabilities;
    expect(rpc.ui_status).toEqual({
      state: "not_ready",
      reason: "no_ui_mode",
    });
    expect(rpc.ui_notify).toEqual({
      state: "not_ready",
      reason: "no_ui_mode",
    });
    expect(rpc.rpc).toEqual({ state: "ready", reason: "ready" });
    expect(rpc.command).toEqual({
      state: "not_ready",
      reason: "command_api_missing",
    });
    expect(rpc.next_turn).toEqual({
      state: "not_ready",
      reason: "next_turn_api_missing",
    });

    const partial = harness({ failingEvents: ["session_stop"] });
    fire(partial.handlers, "session_start", { type: "session_start" });
    await partial.handle.whenIdle();
    const hooks = partial.handle.capabilityState().capabilities;
    expect(hooks.stop).toEqual({
      state: "not_ready",
      reason: "stop_hook_unavailable",
    });
    expect(hooks.shutdown).toEqual({ state: "ready", reason: "ready" });
  });

  it("keeps installation, load, and readiness independent", async () => {
    const absent = harness({ installation: "absent" });
    expect(absent.handle.capabilityState()).toEqual(
      expect.objectContaining({
        installed: "absent",
        loaded: "loaded",
        handshake: "unknown",
      }),
    );
    expect(absent.handle.capabilityState().capabilities.observer_batch).toEqual({
      state: "not_ready",
      reason: "installation_absent",
    });
    fire(absent.handlers, "session_start", { type: "session_start" });
    await absent.handle.whenIdle();
    expect(absent.handle.capabilityState()).toEqual(
      expect.objectContaining({
        installed: "absent",
        loaded: "loaded",
        handshake: "compatible",
      }),
    );
    expect(absent.handle.capabilityState().capabilities.observer_batch).toEqual({
      state: "not_ready",
      reason: "installation_absent",
    });
    expect(absent.handle.capabilityState().capabilities.planner.state).toBe(
      "not_ready",
    );

    const unconfigured = harness({ environment: {} });
    expect(unconfigured.handle.capabilityState()).toEqual(
      expect.objectContaining({
        installed: "unknown",
        loaded: "loaded",
      }),
    );
    fire(unconfigured.handlers, "session_start", { type: "session_start" });
    await unconfigured.handle.whenIdle();
    expect(
      unconfigured.handle.capabilityState().capabilities.observer_batch,
    ).toEqual({
      state: "not_ready",
      reason: "trusted_config_missing",
    });
    expect(
      unconfigured.reports.some((record) =>
        record.status === "session_capability"
      ),
    ).toBe(true);

    const unresolved = harness({
      rootId: async () => {
        throw new Error("root unavailable");
      },
    });
    fire(unresolved.handlers, "session_start", { type: "session_start" });
    await unresolved.handle.whenIdle();
    expect(unresolved.handle.capabilityState().repo_key).toBeUndefined();
    expect(
      unresolved.handle.capabilityState().capabilities.observer_batch,
    ).toEqual({
      state: "not_ready",
      reason: "repo_identity_unavailable",
    });

    const missingApi = harness({ omitOn: true });
    expect(missingApi.handle.capabilityState()).toEqual(
      expect.objectContaining({
        loaded: "not_loaded",
        load_reason: "extension_api_missing",
      }),
    );
    expect(
      missingApi.handle.capabilityState().capabilities.observer_batch,
    ).toEqual({
      state: "not_ready",
      reason: "extension_not_loaded",
    });
    expect(
      missingApi.reports.some((record) =>
        record.status === "extension_loaded"
      ),
    ).toBe(false);
    expect(missingApi.reports).toContainEqual(
      expect.objectContaining({
        status: "capability_incomplete",
        outcome: "unavailable",
        reason: "extension_api_missing",
      }),
    );

    const rejectedApi = harness({ onThrows: true });
    expect(rejectedApi.handle.capabilityState()).toEqual(
      expect.objectContaining({
        loaded: "not_loaded",
        load_reason: "extension_registration_failed",
      }),
    );
    expect(
      rejectedApi.reports.some((record) =>
        record.status === "extension_loaded"
      ),
    ).toBe(false);
  });

  it("ignores stale engine results after session re-activation", async () => {
    const call3Started = Promise.withResolvers<void>();
    const stale = Promise.withResolvers<BatchOutcome>();
    const newProbe = Promise.withResolvers<BatchOutcome>();
    let call = 0;
    const { handlers, handle } = harness({
      sendBatch: (envelopes) => {
        call += 1;
        if (call === 1) return Promise.resolve(okOutcome(envelopes.length));
        if (call === 2) return stale.promise;
        call3Started.resolve();
        return newProbe.promise;
      },
    });
    fire(handlers, "session_start", { type: "session_start" });
    await handle.whenIdle();
    expect(handle.capabilityState().capabilities.observer_batch.state).toBe(
      "ready",
    );

    fire(handlers, "turn_start", { turnIndex: 1 });
    fire(handlers, "tool_call", {
      toolCallId: "stale-edit",
      toolName: "edit",
    });
    fire(handlers, "tool_execution_end", {
      toolCallId: "stale-edit",
      toolName: "edit",
      isError: false,
    });
    fire(handlers, "turn_end", { turnIndex: 1 });
    fire(
      handlers,
      "session_switch",
      { type: "session_switch" },
      mainContext,
    );
    stale.resolve(okOutcome(1));
    await call3Started.promise;
    const mid = handle.capabilityState();
    expect(mid.session_id).toBe("session-123");
    expect(mid.handshake).toBe("unknown");
    expect(mid.capabilities.observer_batch.state).toBe("not_ready");

    newProbe.resolve(okOutcome(0));
    await handle.whenIdle();
    const settled = handle.capabilityState();
    expect(settled.session_id).toBe("session-123");
    expect(settled.handshake).toBe("compatible");
    expect(settled.capabilities.observer_batch).toEqual({
      state: "ready",
      reason: "ready",
    });
  });

  it("invalidates session capability on shutdown", async () => {
    const { handlers, handle, reports } = harness();
    fire(handlers, "session_start", { type: "session_start" });
    await handle.whenIdle();
    expect(handle.capabilityState().capabilities.observer_batch.state).toBe(
      "ready",
    );
    fire(handlers, "session_shutdown", { type: "session_shutdown" });
    const state = handle.capabilityState();
    expect(state).toEqual(
      expect.objectContaining({
        loaded: "loaded",
        handshake: "unknown",
      }),
    );
    expect(state.session_id).toBeUndefined();
    expect(state.capabilities.observer_batch).toEqual({
      state: "not_ready",
      reason: "session_shutdown",
    });
    expect(
      reports.some((record) =>
        record.status === "session_capability" &&
        record.capabilities?.observer_batch.reason === "session_shutdown"
      ),
    ).toBe(true);
  });
});
