import {
  type BatchClient,
  type BatchOutcome,
  createBatchClient,
} from "./batch-client";
import {
  processEnvironment,
  readTrustedObserverConfig,
  type TrustedObserverConfig,
} from "./config";
import {
  type EventKind,
  MAX_BATCH_EVENTS,
  type ObservationEnvelope,
  OBSERVER_PROTOCOL,
} from "./protocol";

export type OmpEventName =
  | "session_start"
  | "session_switch"
  | "session_stop"
  | "session_shutdown"
  | "turn_start"
  | "turn_end"
  | "tool_call"
  | "tool_execution_start"
  | "tool_execution_end";

export interface OmpContext {
  agent?: { kind?: unknown; id?: unknown };
  sessionManager?: { getSessionId?: () => unknown };
}

export interface OmpExtensionApi {
  on(
    event: OmpEventName,
    handler: (event: unknown, context: OmpContext) => void,
  ): void;
}

export interface StatusRecord {
  status:
    | "extension_loaded"
    | "session_started"
    | "session_switched"
    | "capability_incomplete"
    | "engine_ready"
    | "batch_result"
    | "tool_intent"
    | "tool_started"
    | "tool_result"
    | "unobserved_intents"
    | "session_stop_observed"
    | "session_shutdown_observed"
    | "hook_unavailable";
  tool_class?: "edit" | "write" | "shell" | "other";
  outcome?: "ok" | "unavailable" | "error" | "unknown";
  count?: number;
  event_count?: number;
  conflict_count?: number;
  reason?: string;
}

export interface ObserverOptions {
  environment?: Record<string, string | undefined>;
  sendBatch?: (
    envelopes: readonly ObservationEnvelope[],
  ) => Promise<BatchOutcome>;
  report?: (record: StatusRecord) => void;
  rootId?: (root: string) => Promise<string>;
}

export interface ObserverHandle {
  whenIdle(): Promise<void>;
}

interface SessionIdentity {
  sessionId: string;
  actorId: string;
  actorKind: "main" | "sub";
}

interface PendingTool {
  toolClass: StatusRecord["tool_class"];
}

interface QueuedSignal {
  kind: EventKind;
  generation: number;
  reason: "tool_result" | "tool_result_unobserved";
}

const MAX_PENDING_TOOLS = MAX_BATCH_EVENTS;
const PRODUCER = "aw-swe-omp-observer";
const LIMITATIONS = [
  "caller_binding_unavailable",
  "native_snapshot_unavailable",
  "tool_result_not_encoded",
  "wait_state_unavailable",
];

export function registerOmpObserver(
  api: OmpExtensionApi,
  options: ObserverOptions = {},
): ObserverHandle {
  const environment = options.environment ?? processEnvironment();
  const configResult = readTrustedObserverConfig(environment);
  const config = configResult.ok ? configResult.config : undefined;
  const client = config ? createBatchClient(config) : undefined;
  const sendBatch = options.sendBatch ?? client?.send.bind(client);
  const report = options.report ?? defaultReport;
  const makeRootId = options.rootId ?? rootIdentifier;

  let identity: SessionIdentity | undefined;
  let rootIdPromise: Promise<string | undefined> | undefined;
  let activeTurn: number | undefined;
  let sequence = 0;
  let batchSequence = 0;
  let pendingTools = new Map<string, PendingTool>();
  let pendingOverflow = 0;
  let queuedSignals: QueuedSignal[] = [];
  let queuedOverflow = 0;
  let tail: Promise<void> = Promise.resolve();

  report({ status: "extension_loaded" });
  if (!configResult.ok) {
    report({
      status: "capability_incomplete",
      outcome: "unavailable",
      reason: configResult.reason,
    });
  }

  function schedule(
    send: () => Promise<BatchOutcome>,
    eventCount: number,
  ): void {
    tail = tail
      .then(async () => {
        const outcome = await send();
        report({
          status: outcome.ok ? "batch_result" : "capability_incomplete",
          outcome: outcome.ok
            ? (outcome.summary.freshlyReconciled &&
                outcome.summary.conflictCount === 0
              ? "ok"
              : "unknown")
            : "unavailable",
          event_count: eventCount,
          conflict_count: outcome.ok
            ? outcome.summary.conflictCount
            : undefined,
          reason: outcome.ok ? undefined : outcome.reason,
        });
      })
      .catch(() => {
        report({
          status: "capability_incomplete",
          outcome: "error",
          reason: "adapter_error",
        });
      });
  }

  function scheduleProbe(): void {
    if (!config || !sendBatch) return;
    schedule(() => sendBatch([]), 0);
  }

  function activateSession(
    context: OmpContext,
    status: "session_started" | "session_switched",
  ): void {
    const next = readIdentity(context);
    if (!next) {
      const unobserved = pendingTools.size + pendingOverflow +
        queuedSignals.length + queuedOverflow;
      if (unobserved > 0) {
        report({
          status: "unobserved_intents",
          outcome: "unknown",
          count: unobserved,
        });
      }
      identity = undefined;
      rootIdPromise = undefined;
      pendingTools.clear();
      pendingOverflow = 0;
      queuedSignals = [];
      queuedOverflow = 0;
      activeTurn = undefined;
      report({
        status: "capability_incomplete",
        outcome: "unavailable",
        reason: "omp_identity_unavailable",
      });
      return;
    }
    if (identity && !sameIdentity(identity, next)) {
      const unobserved = pendingTools.size + pendingOverflow;
      if (unobserved > 0) {
        report({
          status: "unobserved_intents",
          outcome: "unknown",
          count: unobserved,
        });
        if (activeTurn !== undefined) {
          queueSignal({
            kind: "reconcile_required",
            generation: activeTurn,
            reason: "tool_result_unobserved",
          });
        }
      }
      pendingTools.clear();
      pendingOverflow = 0;
      activeTurn = undefined;
      flushQueued();
      sequence = 0;
      batchSequence = 0;
    }
    identity = next;
    rootIdPromise = config
      ? makeRootId(config.root).catch(() => undefined)
      : undefined;
    report({ status, outcome: config ? "ok" : "unavailable" });
    scheduleProbe();
  }

  function onToolCall(event: unknown, context: OmpContext): void {
    if (!matchesCurrentIdentity(context, identity)) {
      report({
        status: "capability_incomplete",
        outcome: "unknown",
        reason: "omp_identity_unavailable",
      });
      return;
    }
    const record = asRecord(event);
    const callId = nonEmptyString(record?.toolCallId);
    const toolName = nonEmptyString(record?.toolName);
    if (!callId || !toolName) {
      report({
        status: "capability_incomplete",
        outcome: "unknown",
        reason: "tool_intent_unavailable",
      });
      return;
    }
    if (pendingTools.size >= MAX_PENDING_TOOLS && !pendingTools.has(callId)) {
      pendingOverflow = Math.min(pendingOverflow + 1, MAX_PENDING_TOOLS);
    } else {
      pendingTools.set(callId, { toolClass: classifyTool(toolName) });
    }
    report({
      status: "tool_intent",
      tool_class: classifyTool(toolName),
      outcome: "unknown",
    });
  }

  function onToolStart(event: unknown, context: OmpContext): void {
    if (!matchesCurrentIdentity(context, identity)) return;
    const record = asRecord(event);
    const callId = nonEmptyString(record?.toolCallId);
    const toolName = nonEmptyString(record?.toolName);
    if (!callId || !toolName) {
      report({
        status: "capability_incomplete",
        outcome: "unknown",
        reason: "tool_start_unavailable",
      });
      return;
    }

    report({
      status: "tool_started",
      tool_class: classifyTool(toolName),
      outcome: "ok",
    });
  }

  function onToolEnd(event: unknown, context: OmpContext): void {
    if (!matchesCurrentIdentity(context, identity)) {
      report({
        status: "capability_incomplete",
        outcome: "unknown",
        reason: "omp_identity_unavailable",
      });
      return;
    }
    const record = asRecord(event);
    const callId = nonEmptyString(record?.toolCallId);
    const toolName = nonEmptyString(record?.toolName);
    if (!callId || !toolName || typeof record?.isError !== "boolean") {
      report({
        status: "capability_incomplete",
        outcome: "unknown",
        reason: "tool_result_unavailable",
      });
      return;
    }
    const pending = pendingTools.get(callId);
    pendingTools.delete(callId);
    if (!pending) {
      report({
        status: "capability_incomplete",
        outcome: "unknown",
        reason: "tool_intent_unavailable",
      });
    }
    if (activeTurn === undefined) {
      report({
        status: "tool_result",
        tool_class: classifyTool(toolName),
        outcome: record.isError ? "error" : "unknown",
      });
      report({
        status: "capability_incomplete",
        outcome: "unknown",
        reason: "turn_generation_unavailable",
      });
      return;
    }
    const toolClass = pending?.toolClass ?? classifyTool(toolName);
    queueSignal({
      kind: resultKind(toolName, record.isError),
      generation: activeTurn,
      reason: "tool_result",
    });
    report({
      status: "tool_result",
      tool_class: toolClass,
      outcome: record.isError ? "error" : "unknown",
    });
  }

  function flushTurn(event: unknown): void {
    const record = asRecord(event);
    const turnIndex = safeCounter(record?.turnIndex);
    const generation = turnIndex ?? activeTurn;
    if (generation === undefined) {
      report({
        status: "capability_incomplete",
        outcome: "unknown",
        reason: "turn_generation_unavailable",
      });
      pendingTools.clear();
      pendingOverflow = 0;
      queuedSignals = [];
      queuedOverflow = 0;
      activeTurn = undefined;
      return;
    }

    let unobserved = pendingOverflow;
    for (const _pending of pendingTools.values()) {
      queueSignal({
        kind: "reconcile_required",
        generation,
        reason: "tool_result_unobserved",
      });
      unobserved += 1;
    }
    if (pendingOverflow > 0) {
      queueSignal({
        kind: "reconcile_required",
        generation,
        reason: "tool_result_unobserved",
      });
    }
    pendingTools.clear();
    pendingOverflow = 0;
    if (unobserved > 0) {
      report({
        status: "unobserved_intents",
        outcome: "unknown",
        count: unobserved,
      });
    }
    activeTurn = undefined;
    flushQueued();
  }

  function queueSignal(signal: QueuedSignal): void {
    if (queuedSignals.length < MAX_BATCH_EVENTS - 1) {
      queuedSignals.push(signal);
    } else {
      queuedOverflow = Math.min(queuedOverflow + 1, Number.MAX_SAFE_INTEGER);
    }
  }

  function flushQueued(): void {
    const capturedIdentity = identity;
    const signals = queuedSignals;
    queuedSignals = [];
    if (signals.length === 0 && queuedOverflow === 0) return;
    if (!capturedIdentity || !config || !sendBatch || !rootIdPromise) {
      report({
        status: "capability_incomplete",
        outcome: "unavailable",
        reason: "trusted_engine_or_identity_unavailable",
      });
      queuedOverflow = 0;
      return;
    }
    if (queuedOverflow > 0) {
      const lastSignal = signals.at(-1);
      const overflowCount = queuedOverflow;
      queuedOverflow = 0;
      if (!lastSignal) {
        report({
          status: "capability_incomplete",
          outcome: "unknown",
          reason: "overflow_generation_unavailable",
        });
        return;
      }
      report({
        status: "capability_incomplete",
        outcome: "unknown",
        count: overflowCount,
        reason: "batch_event_limit",
      });
      signals.push({
        kind: "reconcile_required",
        generation: lastSignal.generation,
        reason: "tool_result_unobserved",
      });
    }

    const capturedRootId = rootIdPromise;
    const capturedBatch = ++batchSequence;
    const firstSequence = sequence + 1;
    sequence += signals.length;
    schedule(async () => {
      const worktreeId = await capturedRootId;
      if (!worktreeId) return { ok: false, reason: "invalid_engine_response" };
      const envelopes = signals.map((signal, index) =>
        createEnvelope(
          capturedIdentity,
          worktreeId,
          signal,
          firstSequence + index,
          capturedBatch,
        )
      );
      return sendBatch(envelopes);
    }, signals.length);
  }

  function observeStop(
    status: "session_stop_observed" | "session_shutdown_observed",
  ): void {
    const count = pendingTools.size + pendingOverflow;
    if (count > 0) {
      report({ status: "unobserved_intents", outcome: "unknown", count });
    }
    if (activeTurn !== undefined && count > 0) {
      queueSignal({
        kind: "reconcile_required",
        generation: activeTurn,
        reason: "tool_result_unobserved",
      });
    }
    pendingTools.clear();
    pendingOverflow = 0;
    if (queuedSignals.length > 0 || queuedOverflow > 0) flushQueued();
    report({ status, outcome: "ok" });
  }

  function register(
    event: OmpEventName,
    handler: (event: unknown, context: OmpContext) => void,
  ): void {
    try {
      api.on(event, handler);
    } catch {
      report({
        status: "hook_unavailable",
        outcome: "unavailable",
        reason: event,
      });
    }
  }

  register(
    "session_start",
    (_event, context) => activateSession(context, "session_started"),
  );
  register(
    "session_switch",
    (_event, context) => activateSession(context, "session_switched"),
  );
  register("turn_start", (event, context) => {
    if (!matchesCurrentIdentity(context, identity)) {
      report({
        status: "capability_incomplete",
        outcome: "unknown",
        reason: "omp_identity_unavailable",
      });
      return;
    }
    const turnIndex = safeCounter(asRecord(event)?.turnIndex);
    activeTurn = turnIndex;
    if (turnIndex === undefined) {
      report({
        status: "capability_incomplete",
        outcome: "unknown",
        reason: "turn_generation_unavailable",
      });
    }
  });
  register("tool_call", onToolCall);
  register("tool_execution_start", onToolStart);
  register("tool_execution_end", onToolEnd);
  register("turn_end", (event, context) => {
    if (!matchesCurrentIdentity(context, identity)) {
      report({
        status: "capability_incomplete",
        outcome: "unknown",
        reason: "omp_identity_unavailable",
      });
      return;
    }
    flushTurn(event);
  });
  register("session_stop", (_event, context) => {
    if (matchesCurrentIdentity(context, identity)) {
      observeStop("session_stop_observed");
    }
  });
  register("session_shutdown", (_event, context) => {
    if (matchesCurrentIdentity(context, identity)) {
      observeStop("session_shutdown_observed");
    }
  });

  return { whenIdle: () => tail };
}

function readIdentity(context: OmpContext): SessionIdentity | undefined {
  try {
    const sessionId = context.sessionManager?.getSessionId?.();
    const actorId = context.agent?.id;
    const actorKind = context.agent?.kind;
    if (
      typeof sessionId !== "string" || !validIdentifier(sessionId) ||
      typeof actorId !== "string" || !validIdentifier(actorId) ||
      (actorKind !== "main" && actorKind !== "sub")
    ) {
      return undefined;
    }
    return { sessionId, actorId, actorKind };
  } catch {
    return undefined;
  }
}

function matchesCurrentIdentity(
  context: OmpContext,
  current: SessionIdentity | undefined,
): boolean {
  const observed = readIdentity(context);
  return !!observed && !!current && sameIdentity(observed, current);
}

function sameIdentity(left: SessionIdentity, right: SessionIdentity): boolean {
  return left.sessionId === right.sessionId && left.actorId === right.actorId &&
    left.actorKind === right.actorKind;
}

function validIdentifier(value: string): boolean {
  return value.length > 0 && [...value].length <= 128 &&
    !/[\u0000-\u001f\u007f]/.test(value);
}

function safeCounter(value: unknown): number | undefined {
  return typeof value === "number" && Number.isSafeInteger(value) && value >= 0
    ? value
    : undefined;
}

function nonEmptyString(value: unknown): string | undefined {
  return typeof value === "string" && value.length > 0 ? value : undefined;
}

function asRecord(value: unknown): Record<string, unknown> | undefined {
  return typeof value === "object" && value !== null && !Array.isArray(value)
    ? value as Record<string, unknown>
    : undefined;
}

function classifyTool(name: string): StatusRecord["tool_class"] {
  if (name === "edit" || name === "apply_patch") return "edit";
  if (name === "write") return "write";
  if (name === "bash") return "shell";
  return "other";
}

function resultKind(toolName: string, isError: boolean): EventKind {
  if (
    !isError &&
    (toolName === "edit" || toolName === "write" || toolName === "apply_patch")
  ) {
    return "files_changed";
  }
  if (!isError && toolName === "bash") return "worktree_changed";
  return "reconcile_required";
}

function createEnvelope(
  identity: SessionIdentity,
  worktreeId: string,
  signal: QueuedSignal,
  sequence: number,
  batchSequence: number,
): ObservationEnvelope {
  const eventId = `evt-${identity.sessionId}-${sequence}`;
  const batchId = `batch-${identity.sessionId}-${batchSequence}`;
  return {
    protocol: OBSERVER_PROTOCOL,
    message_type: "observation",
    request_id: batchId,
    producer_id: PRODUCER,
    capabilities: {
      required: ["observer.events.v1"],
      optional: [],
      readiness: "degraded",
      limitations: LIMITATIONS,
    },
    context: {
      context_id: identity.sessionId,
      worktree: { worktree_id: worktreeId, view: "worktree" },
    },
    session: {
      session_id: identity.sessionId,
      actor: { actor_id: identity.actorId, role: identity.actorKind },
    },
    delivery: {
      delivery_id: `delivery-${identity.sessionId}-${sequence}`,
      attempt: 1,
    },
    event: {
      event_id: eventId,
      sequence,
      generation: signal.generation,
      kind: signal.kind,
      path_hints: [],
      completeness: "missing",
    },
    snapshot: {
      generation: signal.generation,
      state: "missing",
      unavailable_reason: signal.reason === "tool_result_unobserved"
        ? "tool_result_unobserved"
        : "native_snapshot_unavailable",
    },
  };
}

async function rootIdentifier(root: string): Promise<string> {
  const digest = await globalThis.crypto.subtle.digest(
    "SHA-256",
    new TextEncoder().encode(root),
  );
  const hex = Array.from(
    new Uint8Array(digest),
    (byte) => byte.toString(16).padStart(2, "0"),
  ).join("");
  return `wt-${hex}`;
}

function defaultReport(record: StatusRecord): void {
  console.error(`[aw-swe-omp-observer] ${JSON.stringify(record)}`);
}
