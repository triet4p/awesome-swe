import {
  type CallerBindingView,
  callerEnvelopeFields,
  type OmpSessionIdentity,
} from "./correlation";
import {
  type EventKind,
  OBSERVER_PROTOCOL,
  type ObservationEnvelope,
} from "./protocol";

export interface QueuedSignal {
  kind: EventKind;
  generation: number;
  reason: "tool_result" | "tool_result_unobserved";
  callerBinding?: CallerBindingView;
}

const PRODUCER = "aw-swe-omp-observer";
const LIMITATIONS = [
  "caller_binding_unavailable",
  "native_snapshot_unavailable",
  "tool_result_not_encoded",
  "wait_state_unavailable",
];

export function safeCounter(value: unknown): number | undefined {
  return typeof value === "number" && Number.isSafeInteger(value) && value >= 0
    ? value
    : undefined;
}

export function nonEmptyString(value: unknown): string | undefined {
  return typeof value === "string" && value.length > 0 ? value : undefined;
}

export function asRecord(
  value: unknown,
): Record<string, unknown> | undefined {
  return typeof value === "object" && value !== null && !Array.isArray(value)
    ? value as Record<string, unknown>
    : undefined;
}

export function classifyTool(
  name: string,
): "edit" | "write" | "shell" | "other" {
  if (name === "edit" || name === "apply_patch") return "edit";
  if (name === "write") return "write";
  if (name === "bash") return "shell";
  return "other";
}

export function resultKind(toolName: string, isError: boolean): EventKind {
  if (
    !isError &&
    (toolName === "edit" || toolName === "write" || toolName === "apply_patch")
  ) {
    return "files_changed";
  }
  if (!isError && toolName === "bash") return "worktree_changed";
  return "reconcile_required";
}

export function createEnvelope(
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

export async function rootIdentifier(root: string): Promise<string> {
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
