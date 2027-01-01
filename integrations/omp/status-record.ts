import type { StatusRecord } from "./observer";
import type {
  StatusBatchObservation,
  StatusObservation,
} from "./status-contract";
import {
  copyObservation,
  safeCount,
  safeOid,
  safeReason,
  safeToken,
} from "./status-projection";

export function createStatusObservation(): StatusObservation {
  return {
    records_seen: 0,
    last_status: null,
    tool_intents: 0,
    tool_results: 0,
    unobserved_intents: 0,
    capability_incomplete: [],
    caller_records: { applied: 0, pending: 0, stale: 0, rejected: 0 },
    batch: null,
    stop_observed: false,
    shutdown_observed: false,
  };
}

const RECORDED_STATUSES: readonly StatusRecord["status"][] = [
  "extension_loaded",
  "session_started",
  "session_switched",
  "capability_incomplete",
  "engine_ready",
  "batch_result",
  "tool_intent",
  "tool_started",
  "tool_result",
  "unobserved_intents",
  "session_stop_observed",
  "session_shutdown_observed",
  "spawn_intent_observed",
  "caller_record",
  "session_capability",
  "hook_unavailable",
];

const CALLER_DISPOSITIONS = ["applied", "pending", "stale", "rejected"] as const;
const CALLER_REJECTED_DISPOSITIONS = [
  "duplicate",
  "conflict",
  "not_for_actor",
  "unverified_identity",
  "invalid",
  "limit_reached",
  "assignment_not_observed",
];

function recordCallerDisposition(
  counters: StatusObservation["caller_records"],
  disposition: string | undefined,
): void {
  if (disposition === "applied") counters.applied += 1;
  else if (disposition === "pending") counters.pending += 1;
  else if (disposition === "stale") counters.stale += 1;
  else if (
    disposition !== undefined &&
    CALLER_REJECTED_DISPOSITIONS.includes(disposition)
  ) counters.rejected += 1;
}

function applyCapabilityIncomplete(
  observation: StatusObservation,
  reason: string,
): void {
  if (
    observation.capability_incomplete.length < 32 &&
    !observation.capability_incomplete.includes(reason)
  ) {
    observation.capability_incomplete.push(reason);
  }
  if (!reason.startsWith("caller_")) return;
  const disposition = reason.slice("caller_".length);
  if (
    (CALLER_DISPOSITIONS as readonly string[]).includes(disposition) ||
    CALLER_REJECTED_DISPOSITIONS.includes(disposition)
  ) {
    recordCallerDisposition(
      observation.caller_records,
      (CALLER_DISPOSITIONS as readonly string[]).includes(disposition)
        ? disposition
        : "rejected",
    );
  }
}

export function applyStatusRecord(
  current: StatusObservation,
  value: unknown,
): StatusObservation {
  if (typeof value !== "object" || value === null || Array.isArray(value)) {
    return current;
  }
  const record = value as Record<string, unknown>;
  if (
    typeof record.status !== "string" ||
    !(RECORDED_STATUSES as readonly string[]).includes(record.status)
  ) return current;
  const status = record.status as StatusRecord["status"];
  const observation = copyObservation(current);
  observation.records_seen = Math.min(
    observation.records_seen + 1,
    Number.MAX_SAFE_INTEGER,
  );
  observation.last_status = status;
  if (status === "tool_intent") {
    observation.tool_intents = Math.min(
      observation.tool_intents + 1,
      Number.MAX_SAFE_INTEGER,
    );
  } else if (status === "tool_result") {
    observation.tool_results = Math.min(
      observation.tool_results + 1,
      Number.MAX_SAFE_INTEGER,
    );
  } else if (status === "unobserved_intents") {
    const count = safeCount(record.count, 1024) ?? 0;
    observation.unobserved_intents = Math.min(
      observation.unobserved_intents + count,
      1024,
    );
  } else if (status === "capability_incomplete") {
    applyCapabilityIncomplete(
      observation,
      safeReason(record.reason) ?? "filtered",
    );
  } else if (status === "caller_record") {
    recordCallerDisposition(
      observation.caller_records,
      safeToken(record.caller_disposition, 128),
    );
  } else if (status === "batch_result") {
    const batch: StatusBatchObservation = {};
    if (
      record.outcome === "ok" || record.outcome === "unavailable" ||
      record.outcome === "unknown" || record.outcome === "error"
    ) batch.outcome = record.outcome;
    if (safeCount(record.event_count) !== undefined) {
      batch.event_count = safeCount(record.event_count);
    }
    if (safeCount(record.conflict_count) !== undefined) {
      batch.conflict_count = safeCount(record.conflict_count);
    }
    if (safeToken(record.view) !== undefined) batch.view = safeToken(record.view);
    if (safeOid(record.head_oid) !== undefined) {
      batch.head_oid = safeOid(record.head_oid);
    }
    if (safeOid(record.index_oid) !== undefined) {
      batch.index_oid = safeOid(record.index_oid);
    }
    if (safeCount(record.entry_count) !== undefined) {
      batch.entry_count = safeCount(record.entry_count);
    }
    observation.batch = batch;
  } else if (status === "session_stop_observed") {
    observation.stop_observed = true;
  } else if (status === "session_shutdown_observed") {
    observation.shutdown_observed = true;
  }
  return observation;
}

