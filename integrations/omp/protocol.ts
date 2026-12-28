export const OBSERVER_PROTOCOL = "aw-swe-observer/1";
export const BATCH_PROTOCOL = "aw-swe-observer-batch/1";
export const MAX_MESSAGE_BYTES = 1_048_576;
export const MAX_BATCH_BYTES = 4 * 1_024 * 1_024;
export const MAX_BATCH_EVENTS = 128;
export const MAX_OUTPUT_BYTES = 1_048_576;

export type EventKind =
  | "files_changed"
  | "worktree_changed"
  | "reconcile_required";
export type SnapshotState = "missing" | "stale";

export interface ObservationEnvelope {
  protocol: typeof OBSERVER_PROTOCOL;
  message_type: "observation";
  request_id: string;
  producer_id: string;
  capabilities: {
    required: ["observer.events.v1"];
    optional: string[];
    readiness: "degraded";
    limitations: string[];
  };
  context: {
    context_id: string;
    worktree: { worktree_id: string; view: "worktree" };
  };
  session: {
    session_id: string;
    actor: { actor_id: string; role: "main" | "sub" };
  };
  caller_binding?: { work_id: string; attempt_id: string };
  extensions?: {
    omp?: {
      actor_name: string;
      depth: number;
      parent_agent_id?: string;
    };
    caller?: {
      record_id: string;
      binding_id: string;
      revision: number;
      boundary_id: string;
      scope_ref?: string;
      candidate_ref?: string;
    };
  };
  delivery: { delivery_id: string; attempt: 1 };
  event: {
    event_id: string;
    sequence: number;
    generation: number;
    kind: EventKind;
    path_hints: [];
    completeness: "missing";
  };
  snapshot: {
    generation: number;
    state: SnapshotState;
    unavailable_reason: string;
  };
}

export interface BatchViewEvidence {
  head_oid?: string;
  index_oid?: string;
  view?: string;
  entries_sha256?: string;
  entry_count?: number;
}

export interface BatchResultSummary extends BatchViewEvidence {
  eventCount: number;
  freshlyReconciled: boolean;
  conflictCount: number;
}

export function extractViewEvidence(
  summary: BatchResultSummary,
): BatchViewEvidence {
  const evidence: BatchViewEvidence = {};
  if (summary.head_oid !== undefined) evidence.head_oid = summary.head_oid;
  if (summary.index_oid !== undefined) evidence.index_oid = summary.index_oid;
  if (summary.view !== undefined) evidence.view = summary.view;
  if (summary.entries_sha256 !== undefined) {
    evidence.entries_sha256 = summary.entries_sha256;
  }
  if (summary.entry_count !== undefined) {
    evidence.entry_count = summary.entry_count;
  }
  return evidence;
}

export type EncodeResult =
  | { ok: true; bytes: Uint8Array }
  | {
    ok: false;
    reason:
      | "event_limit"
      | "message_limit"
      | "batch_limit"
      | "serialization_failed";
  };

const encoder = new TextEncoder();
const LOWER_HEX = /^[0-9a-f]+$/;
const DIGEST_PREFIX = "sha256:";

export function encodeBatch(
  envelopes: readonly ObservationEnvelope[],
): EncodeResult {
  if (envelopes.length > MAX_BATCH_EVENTS) {
    return { ok: false, reason: "event_limit" };
  }

  const segments: Uint8Array[] = [
    encoder.encode(
      `${
        JSON.stringify({
          protocol: BATCH_PROTOCOL,
          message_type: "batch",
          flush: true,
        })
      }\n`,
    ),
  ];
  let byteCount = segments[0].byteLength;

  try {
    for (const envelope of envelopes) {
      const line = encoder.encode(JSON.stringify(envelope));
      if (line.byteLength > MAX_MESSAGE_BYTES) {
        return { ok: false, reason: "message_limit" };
      }
      byteCount += line.byteLength + 1;
      if (byteCount > MAX_BATCH_BYTES) {
        return { ok: false, reason: "batch_limit" };
      }
      segments.push(line, encoder.encode("\n"));
    }
  } catch {
    return { ok: false, reason: "serialization_failed" };
  }

  if (byteCount > MAX_BATCH_BYTES) return { ok: false, reason: "batch_limit" };
  const bytes = new Uint8Array(byteCount);
  let offset = 0;
  for (const segment of segments) {
    bytes.set(segment, offset);
    offset += segment.byteLength;
  }
  return { ok: true, bytes };
}

export function parseBatchResult(
  bytes: Uint8Array,
): BatchResultSummary | undefined {
  if (bytes.byteLength > MAX_OUTPUT_BYTES) return undefined;
  try {
    const value: unknown = JSON.parse(new TextDecoder().decode(bytes));
    if (!isRecord(value)) return undefined;
    if (
      value.protocol !== BATCH_PROTOCOL ||
      value.message_type !== "observer_batch_result" ||
      value.flush !== true ||
      !Array.isArray(value.events) ||
      value.events.length > MAX_BATCH_EVENTS
    ) {
      return undefined;
    }
    let conflictCount = 0;
    for (const event of value.events) {
      if (!isRecord(event) || typeof event.delivery_result !== "string") {
        return undefined;
      }
      if (event.delivery_result === "conflict_requires_reconciliation") {
        conflictCount += 1;
      } else if (
        event.delivery_result !== "recorded" &&
        event.delivery_result !== "duplicate"
      ) return undefined;
    }
    const summary: BatchResultSummary = {
      eventCount: value.events.length,
      freshlyReconciled: value.git_observation_status === "freshly_reconciled",
      conflictCount,
    };
    const git = isRecord(value.git) ? value.git : undefined;
    if (typeof git?.head_oid === "string" && isGitOid(git.head_oid)) {
      summary.head_oid = git.head_oid;
    }
    if (typeof git?.index_oid === "string" && isGitOid(git.index_oid)) {
      summary.index_oid = git.index_oid;
    }
    const views: readonly unknown[] | undefined = Array.isArray(git?.views)
      ? git.views
      : undefined;
    const primaryView = views?.find(
      (candidate) => isRecord(candidate) && candidate.view === "worktree",
    );
    if (isRecord(primaryView)) {
      if (typeof primaryView.view === "string") {
        summary.view = primaryView.view;
      }
      if (
        typeof primaryView.entries_sha256 === "string" &&
        isEntriesDigest(primaryView.entries_sha256)
      ) {
        summary.entries_sha256 = primaryView.entries_sha256;
      }
      if (
        typeof primaryView.entry_count === "number" &&
        Number.isInteger(primaryView.entry_count) &&
        primaryView.entry_count >= 0
      ) {
        summary.entry_count = primaryView.entry_count;
      }
    }
    return summary;
  } catch {
    return undefined;
  }
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function isGitOid(value: string): boolean {
  return (
    (value.length === 40 || value.length === 64) && LOWER_HEX.test(value)
  );
}

function isEntriesDigest(value: string): boolean {
  return (
    value.startsWith(DIGEST_PREFIX) &&
    value.length === DIGEST_PREFIX.length + 64 &&
    LOWER_HEX.test(value.slice(DIGEST_PREFIX.length))
  );
}
