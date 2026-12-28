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
  CallerBindingObserver,
  callerEnvelopeFields,
  type CallerBindingRecord,
  type CallerBindingSourceObservation,
  type CallerBindingView,
  type CallerRecordDisposition,
  type CallerRecordSource,
  type OmpIdentityContext,
  type OmpSessionIdentity,
  readOmpSessionIdentity,
  toRuntimeActorIdentity,
} from "./correlation";
import {
  extractViewEvidence,
  type EventKind, MAX_BATCH_EVENTS,
  OBSERVER_PROTOCOL,
  type ObservationEnvelope,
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
  | "tool_execution_end"
  | "before_subagent_spawn";

export type OmpContext = OmpIdentityContext;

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
    | "spawn_intent_observed"
    | "caller_record"
    | "hook_unavailable";
  tool_class?: "edit" | "write" | "shell" | "other";
  outcome?: "ok" | "unavailable" | "error" | "unknown";
  count?: number;
  event_count?: number;
  conflict_count?: number;
  head_oid?: string;
  index_oid?: string;
  view?: string;
  entries_sha256?: string;
  entry_count?: number;
  reason?: string;
  session_id?: string;
  actor_id?: string;
  target_session_id?: string;
  target_actor_id?: string;
  actor_kind?: "main" | "sub";
  actor_name?: string;
  actor_depth?: number;
  parent_id?: string;
  spawn_key_present?: boolean;
  caller_event?: CallerBindingRecord["type"];
  caller_disposition?: CallerRecordDisposition;
  caller_record_id?: string;
  caller_bound_event_count?: number;
  binding_revision?: number;
  work_id?: string;
  attempt_id?: string;
  boundary_id?: string;
  scope_ref?: string;
  candidate_ref?: string;
}

export interface ObserverOptions {
  callerSource?: CallerRecordSource;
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

interface PendingTool {
  toolClass: StatusRecord["tool_class"];
}

interface QueuedSignal {
  kind: EventKind;
  generation: number;
  reason: "tool_result" | "tool_result_unobserved";
  callerBinding?: CallerBindingView;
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

  let identity: OmpSessionIdentity | undefined;
  let activeCallerBinding: CallerBindingView | undefined;
  let rootIdPromise: Promise<string | undefined> | undefined;
  let activeTurn: number | undefined;
  let sequence = 0;
  let batchSequence = 0;
  let pendingTools = new Map<string, PendingTool>();
  let pendingOverflow = 0;
  let queuedSignals: QueuedSignal[] = [];
  let queuedOverflow = 0;
  let tail: Promise<void> = Promise.resolve();
  const callerBindingObserver = new CallerBindingObserver(
    options.callerSource,
    (result: CallerBindingSourceObservation) => {
      if (result.type === "read_failed" || result.type === "invalid_record") {
        report({
          status: "capability_incomplete",
          outcome: "unknown",
          reason: result.type === "read_failed"
            ? "caller_source_error"
            : "caller_record_invalid",
        });
        return;
      }
      const { record, disposition, observedActor } = result;
      const applied = disposition === "applied";
      report({
        status: applied ? "caller_record" : "capability_incomplete",
        outcome: applied ? "ok" : "unknown",
        reason: applied ? undefined : `caller_${disposition}`,
        session_id: observedActor.sessionId,
        actor_id: observedActor.actorId,
        actor_kind: observedActor.actorKind,
        actor_name: observedActor.actorName,
        actor_depth: observedActor.depth,
        parent_id: observedActor.parentId,
        target_session_id: record.actor.sessionId,
        target_actor_id: record.actor.actorId,
        caller_event: record.type,
        caller_disposition: disposition,
        caller_record_id: record.recordId,
        binding_revision: record.revision,
        work_id: record.workId,
        attempt_id: record.attemptId,
        boundary_id: record.boundaryId,
        scope_ref: record.scopeRef,
        candidate_ref: record.candidateRef,
      });
    },
  );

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
    batchIdentity?: OmpSessionIdentity,
    callerBoundEventCount = 0,
  ): void {
    const batchContext = batchIdentity
      ? {
        session_id: batchIdentity.sessionId,
        actor_id: batchIdentity.actorId,
        actor_kind: batchIdentity.actorKind,
        actor_name: batchIdentity.actorName,
        actor_depth: batchIdentity.depth,
        parent_id: batchIdentity.parentId,
      }
      : {};
    tail = tail
      .then(async () => {
        const outcome = await send();
        const viewEvidence = outcome.ok ? extractViewEvidence(outcome.summary) : {};
        report({
          status: outcome.ok ? "batch_result" : "capability_incomplete",
          outcome: outcome.ok
            ? (outcome.summary.freshlyReconciled &&
                outcome.summary.conflictCount === 0
              ? "ok"
              : "unknown")
            : "unavailable",
          ...batchContext,
          event_count: eventCount,
          caller_bound_event_count: callerBoundEventCount,
          conflict_count: outcome.ok
            ? outcome.summary.conflictCount
            : undefined,
          ...viewEvidence,
          reason: outcome.ok ? undefined : outcome.reason,
        });
      })
      .catch(() => {
        report({
          status: "capability_incomplete",
          outcome: "error",
          ...batchContext,
          event_count: eventCount,
          caller_bound_event_count: callerBoundEventCount,
          reason: "adapter_error",
        });
      });
  }

  function scheduleProbe(): void {
    if (!config || !sendBatch) return;
    schedule(() => sendBatch([]), 0);
  }

  function syncCallerRecords(context: OmpContext): void {
    const observed = readOmpSessionIdentity(context);
    const runtimeActor = observed ? toRuntimeActorIdentity(observed) : undefined;
    activeCallerBinding = runtimeActor && observed && identity &&
        sameIdentity(observed, identity)
      ? callerBindingObserver.current(runtimeActor)
      : undefined;
  }

  function observeSpawnIntent(event: unknown, context: OmpContext): void {
    if (!matchesCurrentIdentity(context, identity)) {
      report({
        status: "capability_incomplete",
        outcome: "unknown",
        reason: "omp_identity_unavailable",
      });
      return;
    }
    syncCallerRecords(context);
    report({
      status: "spawn_intent_observed",
      outcome: "unknown",
      reason: "spawn_intent_only",
      spawn_key_present: nonEmptyString(asRecord(event)?.spawnKey) !== undefined,
    });
  }

  function activateSession(
    context: OmpContext,
    status: "session_started" | "session_switched",
  ): void {
    const next = readOmpSessionIdentity(context);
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
    syncCallerRecords(context);
    rootIdPromise = config
      ? makeRootId(config.root).catch(() => undefined)
      : undefined;
    report({
      status,
      outcome: config ? "ok" : "unavailable",
      session_id: next.sessionId,
      actor_id: next.actorId,
      actor_kind: next.actorKind,
      actor_name: next.actorName,
      actor_depth: next.depth,
      parent_id: next.parentId,
    });
    scheduleProbe();
  }

  function onToolCall(event: unknown, context: OmpContext): void {
    syncCallerRecords(context);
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
    syncCallerRecords(context);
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
    syncCallerRecords(context);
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

  function flushTurn(event: unknown, context: OmpContext): void {
    syncCallerRecords(context);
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
      queuedSignals.push({ ...signal, callerBinding: activeCallerBinding });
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
    }, signals.length, capturedIdentity,
    signals.reduce(
      (count, signal) => count + (signal.callerBinding ? 1 : 0),
      0,
    ));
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
  register("before_subagent_spawn", observeSpawnIntent);
  register("turn_end", (event, context) => {
    if (!matchesCurrentIdentity(context, identity)) {
      report({
        status: "capability_incomplete",
        outcome: "unknown",
        reason: "omp_identity_unavailable",
      });
      return;
    }
    flushTurn(event, context);
  });
  register("session_stop", (_event, context) => {
    if (matchesCurrentIdentity(context, identity)) {
      syncCallerRecords(context);
      observeStop("session_stop_observed");
    }
  });
  register("session_shutdown", (_event, context) => {
    if (matchesCurrentIdentity(context, identity)) {
      syncCallerRecords(context);
      observeStop("session_shutdown_observed");
    }
  });

  return { whenIdle: () => tail };
}

function matchesCurrentIdentity(
  context: OmpContext,
  current: OmpSessionIdentity | undefined,
): boolean {
  const observed = readOmpSessionIdentity(context);
  return !!observed && !!current && sameIdentity(observed, current);
}

function sameIdentity(left: OmpSessionIdentity, right: OmpSessionIdentity): boolean {
  return left.sessionId === right.sessionId && left.actorId === right.actorId &&
    left.actorKind === right.actorKind && left.actorName === right.actorName &&
    left.depth === right.depth && left.parentId === right.parentId;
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
  identity: OmpSessionIdentity,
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
      limitations: signal.callerBinding
        ? LIMITATIONS.filter((reason) => reason !== "caller_binding_unavailable")
        : LIMITATIONS,
    },
    context: {
      context_id: identity.sessionId,
      worktree: { worktree_id: worktreeId, view: "worktree" },
    },
    session: {
      session_id: identity.sessionId,
      actor: { actor_id: identity.actorId, role: identity.actorKind },
    },
    ...(signal.callerBinding
      ? callerEnvelopeFields(identity, signal.callerBinding)
      : {}),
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
