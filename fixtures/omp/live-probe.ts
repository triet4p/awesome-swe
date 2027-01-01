// Fixture-owned OMP extension used only by the live acceptance modes.
// It wires the real opt-in OMP integration against deterministic,
// fixture-owned caller/consent/feedback ports and writes filtered metadata to
// the sink file named by AW_SWE_LIVE_SINK. It never captures prompts,
// transcripts, tool output, or source, and it never claims a CAS source: the
// ports are labelled trusted_file_replay exactly like the repository default.
import { createHash } from "node:crypto";
import { appendFileSync } from "node:fs";
import type {
  CallerBindingRecord,
  CallerRecordSource,
  RuntimeActorIdentity,
} from "../../integrations/omp/correlation";
import { DeliveryConsents } from "../../integrations/omp/delivery";
import {
  FEEDBACK_SCHEMA,
  type FeedbackBinding,
  type FeedbackItem,
  type FeedbackProjection,
} from "../../integrations/omp/feedback";
import type { GuidanceReport } from "../../integrations/omp/guidance";
import {
  registerOmpExtension,
  type OmpExtensionHandle,
} from "../../integrations/omp/index";
import type { StatusReport } from "../../integrations/omp/status";

const SINK = process.env.AW_SWE_LIVE_SINK;
const CANDIDATE: FeedbackBinding = {
  view: "base_head",
  base_oid: "1".repeat(40),
  head_oid: "2".repeat(40),
};

function emit(entry: Record<string, unknown>): void {
  if (!SINK) return;
  try {
    appendFileSync(SINK, JSON.stringify(entry) + "\n", "utf8");
  } catch {
    // A missing sink makes the launcher report unmeasured, never pass.
  }
}

function sha256(text: string): string {
  return createHash("sha256").update(text, "utf8").digest("hex");
}

function stableStringify(value: unknown): string {
  if (value === null || typeof value !== "object") return JSON.stringify(value);
  if (Array.isArray(value)) {
    return "[" + value.map((entry) => stableStringify(entry)).join(",") + "]";
  }
  const record = value as Record<string, unknown>;
  const keys = Object.keys(record).sort();
  return "{" + keys
    .map((key) => JSON.stringify(key) + ":" + stableStringify(record[key]))
    .join(",") + "}";
}

function feedbackItem(
  suffix: string,
  overrides: Partial<FeedbackItem>,
): FeedbackItem {
  return {
    obligation_id: `OB-${suffix}`,
    action_id: `ACT-${suffix}`,
    consumer: `consumer-${suffix.toLowerCase()}`,
    consumer_needs_action: true,
    reason: "advisory_guidance",
    source: {
      rule_id: `DEP-${suffix}`,
      version: 1,
      locator: `rules/${suffix.toLowerCase()}.toml`,
    },
    scope: ["scope-live/src/app.py"],
    requested: {
      action: "guide",
      lane: "delegated",
      required: false,
      class: "advisory",
      obligation_state: "selected",
    },
    actual: null,
    origin: null,
    gap: null,
    next_step: "review_guidance",
    ...overrides,
  };
}

const ITEMS: FeedbackItem[] = [
  feedbackItem("GUIDE", {}),
  feedbackItem("GAP", {
    reason: "admission_gap",
    consumer_needs_action: true,
    source: {
      rule_id: "DEP-GAP",
      version: 1,
      locator: "rules/gap.toml",
    },
    requested: {
      action: "run",
      lane: "delegated",
      required: true,
      class: "required",
      obligation_state: "selected",
    },
    origin: "miss_gap",
    gap: {
      reason_code: "admission_gap",
      scope: "ACT-GAP",
      next_step: "bind_required_runner_tool",
    },
    next_step: "bind_required_runner_tool",
  }),
  feedbackItem("REVIEW", {
    reason: "pending_review",
    source: {
      rule_id: "DEP-REVIEW",
      version: 1,
      locator: "rules/review.toml",
    },
    requested: {
      action: "request_review",
      lane: "delegated",
      required: false,
      class: "advisory",
      obligation_state: "selected",
    },
    next_step: "review_proposal",
  }),
  feedbackItem("RESOLVED", {
    consumer_needs_action: false,
    reason: "measured",
    source: {
      rule_id: "DEP-RESOLVED",
      version: 1,
      locator: "rules/resolved.toml",
    },
    requested: {
      action: "run",
      lane: "native",
      required: true,
      class: "required",
      obligation_state: "selected",
    },
    actual: { status: "pass", coverage: "discharged", reason: "measured" },
    origin: "ran",
    next_step: null,
  }),
];

const FEEDBACK: FeedbackProjection = {
  schema: FEEDBACK_SCHEMA,
  binding: { ...CANDIDATE },
  consumer_needs_action: true,
  items: ITEMS,
  gaps: [],
};

const consents = new DeliveryConsents();
const granted = new Map<string, string>();

function ensureGrant(
  actor: RuntimeActorIdentity,
  repoKey: string,
  view: string,
): void {
  const key = [
    actor.sessionId,
    actor.actorId,
    actor.actorKind,
    repoKey,
    view,
  ].join("|");
  if (granted.has(key)) return;
  try {
    const consentId = `consent-live-${granted.size + 1}`;
    consents.grant({
      consentId,
      recipient: actor,
      channel: "report",
      repoKey,
      view,
      scopeRef: "scope-live",
      candidateRef: "candidate-live",
    });
    granted.set(key, consentId);
  } catch {
    // Duplicate or invalid fixture grant leaves the case unentitled (fail
    // closed), never silently entitled.
  }
}

function assignmentFor(actor: RuntimeActorIdentity): CallerBindingRecord {
  return {
    type: "assignment",
    recordId: "record-live",
    sequence: 1,
    bindingId: "bind-live",
    revision: 1,
    workId: "work-live",
    attemptId: "attempt-live",
    caller: actor,
    actor,
    boundaryId: "boundary-live",
    scopeRef: "scope-live",
    candidateRef: "candidate-live",
  };
}

let handle: OmpExtensionHandle | undefined;

function readFeedback(actor: RuntimeActorIdentity): boolean {
  const snapshot = handle?.observer.capabilityState();
  if (!snapshot || !snapshot.repo_key) return false;
  ensureGrant(actor, snapshot.repo_key, snapshot.view);
  return true;
}

const callerSource: CallerRecordSource = {
  readFor: (actor) => ({
    records: [assignmentFor(actor)],
    observedIdentities: [actor],
  }),
};

const guidanceSource = {
  readFor: (actor: RuntimeActorIdentity) =>
    readFeedback(actor)
      ? { feedback: FEEDBACK, candidate: { ...CANDIDATE } }
      : undefined,
};

const statusSource = {
  readFor: (actor: RuntimeActorIdentity) =>
    readFeedback(actor)
      ? {
        feedback: FEEDBACK,
        candidate: { ...CANDIDATE },
        blockers: [{
          reason_code: "blocked_on_boundary",
          scope: "scope-live",
          next_step: "caller_boundary",
        }],
      }
      : undefined,
};

function filterObserver(record: Record<string, unknown>): Record<string, unknown> {
  const out: Record<string, unknown> = {};
  const keys = [
    "status",
    "outcome",
    "reason",
    "installed",
    "loaded",
    "handshake",
    "view",
    "session_id",
    "actor_id",
    "actor_kind",
    "actor_name",
    "actor_depth",
    "event_count",
    "conflict_count",
    "caller_bound_event_count",
    "head_oid",
    "index_oid",
    "entry_count",
    "entries_sha256",
  ];
  for (const key of keys) {
    if (record[key] !== undefined) out[key] = record[key];
  }
  const capabilities = record.capabilities;
  if (capabilities && typeof capabilities === "object") {
    const filtered: Record<string, unknown> = {};
    for (const [name, value] of Object.entries(
      capabilities as Record<string, unknown>,
    )) {
      if (value && typeof value === "object") {
        const entry = value as Record<string, unknown>;
        filtered[name] = { state: entry.state, reason: entry.reason };
      }
    }
    out.capabilities = filtered;
  }
  return out;
}

function filterGuidance(record: GuidanceReport): Record<string, unknown> {
  const out: Record<string, unknown> = {};
  for (
    const key of [
      "schema",
      "status",
      "outcome",
      "delivery_outcome",
      "kind",
      "role",
      "session_id",
      "actor_id",
      "work_id",
      "attempt_id",
      "scope_ref",
      "candidate_ref",
      "fingerprint",
      "item_count",
    ] as const
  ) {
    const value = (record as Record<string, unknown>)[key];
    if (value !== undefined) out[key] = value;
  }
  return out;
}

function filterStatus(report: StatusReport): Record<string, unknown> {
  const projection = report.projection;
  const state = projection.state;
  const stop = projection.stop;
  const stable = {
    view: report.view,
    query: report.query,
    health: state.health,
    counts: state.counts,
    entitlement: state.entitlement,
    binding: state.binding,
    candidate: state.candidate,
    items: state.items.map((item) => ({
      obligation_id: item.obligation_id,
      action_id: item.action_id,
      state: item.state,
      kind: item.kind,
      consumer_needs_action: item.consumer_needs_action,
      measured: item.measured,
      actual: item.actual,
      gap: item.gap,
      next_step: item.next_step,
    })),
    gaps: state.gaps,
    config_effective: projection.config.effective,
    config_sources: projection.config.sources,
    feedback_available: state.feedback_available,
    consumer_needs_action: state.consumer_needs_action,
  };
  return {
    view: report.view,
    query: report.query,
    health: state.health,
    counts: state.counts,
    entitlement: state.entitlement,
    binding: state.binding,
    candidate: state.candidate,
    ui: report.ui,
    feedback_available: state.feedback_available,
    items: stable.items,
    gaps: state.gaps.map((gap) => ({
      reason_code: gap.reason_code,
      blocker: gap.blocker,
      source: gap.source,
      next_step: gap.next_step,
    })),
    stop: {
      requested: stop.requested,
      allowed: stop.allowed,
      decision: stop.decision,
      meaning: stop.meaning,
      blocker_count: stop.blockers.length,
      gap_count: stop.gaps.length,
      pending_count: stop.pending.length,
      coverage_loss_count: stop.coverage_loss.length,
      advisory_count: stop.advisory.length,
      resolved_count: stop.resolved.length,
      skipped_count: stop.skipped.length,
      stale: stop.stale,
      feedback_available: stop.feedback_available,
    },
    parity_sha256: sha256(stableStringify(stable)),
    text_sha256: sha256(report.text ?? ""),
  };
}

function guidanceSummary(): Record<string, number> | null {
  if (!handle) return null;
  const counts = handle.guidance.counts();
  return {
    prepares: counts.prepares,
    prepared: counts.prepared,
    delivered: counts.delivered,
    abandoned: counts.abandoned,
    duplicate_suppressed: counts.duplicateSuppressed,
    ignored: counts.ignored,
    no_guidance: counts.noGuidance,
    rejected: counts.rejected,
  };
}

function statusSummary(): Record<string, unknown> | null {
  if (!handle) return null;
  return { ...handle.status.counts() };
}

export default function liveProbeExtension(api: unknown): void {
  emit({
    kind: "probe",
    event: "loaded",
    ports: "trusted_fixture_ports",
    source_label: "trusted_file_replay",
  });
  handle = registerOmpExtension(api as never, {
    observer: {
      report: (record) =>
        emit({ kind: "observer", record: filterObserver(record) }),
    },
    guidance: {
      callerSource,
      consentSource: consents,
      feedbackSource: guidanceSource,
      report: (record) =>
        emit({ kind: "guidance", record: filterGuidance(record) }),
    },
    status: {
      callerSource,
      consentSource: consents,
      feedbackSource: statusSource,
      report: (report) =>
        emit({ kind: "status", record: filterStatus(report) }),
    },
  });
  const registrar = api as {
    on?: (event: string, handler: () => unknown) => void;
  };
  if (typeof registrar.on === "function") {
    registrar.on("turn_start", () => {
      queueMicrotask(() =>
        emit({
          kind: "hook",
          hook: "turn_start",
          guidance: guidanceSummary(),
          status: statusSummary(),
        })
      );
      return undefined;
    });
    registrar.on("session_stop", () => {
      queueMicrotask(() =>
        emit({
          kind: "hook",
          hook: "session_stop",
          guidance: guidanceSummary(),
          status: statusSummary(),
        })
      );
      // Never block, continue, or wake on stop.
      return undefined;
    });
  }
}
