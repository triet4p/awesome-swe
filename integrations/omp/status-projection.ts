import type { CallerBindingView, RuntimeActorIdentity } from "./correlation";
import type { DeliverySourceLabel } from "./delivery";
import type {
  FeedbackActual, FeedbackBinding, FeedbackGap, FeedbackItem,
  FeedbackOrigin, FeedbackProjection, FeedbackRequested,
} from "./feedback";
import type {
  CapabilityName, CapabilityReadiness, HandshakeState,
  InstallationState, LoadState, SessionCapabilitySnapshot,
} from "./session";
import {
  FEEDBACK_ITEM_STATES,
  FEEDBACK_VIEW_SCHEMA,
  type CoverageItem,
  type CoverageView,
  type ExplainView,
  type FeedbackItemKind,
  type FeedbackItemState,
  type FeedbackProvenance,
  type FeedbackViewState,
  type FindingsView,
  type ProjectedFeedbackItem,
  type ReportEvidence,
  type ReportView,
  type StatusActor,
  type StatusBatchObservation,
  type StatusConfigFieldState,
  type StatusConfigInput,
  type StatusConfigSource,
  type StatusConfigView,
  type StatusConnection,
  type StatusCounts,
  type StatusEntitlement,
  type StatusGapEntry,
  type StatusGapSource,
  type StatusHealth,
  type StatusObservation,
  type StatusProjection,
  type StatusProjectionInput,
  type StatusQueue,
  type StatusScope,
  type StatusView,
  type StopEntry,
  type StopMeaning,
  type StopProjection,
} from "./status-contract";

const SAFE_TOKEN = /^[A-Za-z0-9._:-]+$/;
const SAFE_ID = /^[A-Za-z0-9._:/-]+$/;
const SAFE_PATH = /^[A-Za-z0-9._/-]+$/;
const SAFE_OID = /^(?:[0-9a-f]{40}|[0-9a-f]{64})$/;

const STALE_OUTCOMES: readonly string[] = [
  "stale", "candidate_mismatch", "closed", "revoked",
];

export { safeToken as safeStatusToken };

const BLOCKER_GAP_REASONS: readonly string[] = [
  "blocked_on_boundary",
  "permission_not_granted",
  "read_only_boundary",
];

export function safeToken(
  value: unknown,
  maxLength = 64,
): string | undefined {
  if (typeof value !== "string") return undefined;
  if (value.length === 0 || value.length > maxLength) return undefined;
  return SAFE_TOKEN.test(value) ? value : undefined;
}

function safeIdentifier(value: unknown, maxLength = 128): string | undefined {
  if (typeof value !== "string") return undefined;
  if (value.length === 0 || value.length > maxLength) return undefined;
  if (value.includes("..")) return undefined;
  return SAFE_ID.test(value) ? value : undefined;
}

function safePathOrToken(value: unknown, maxLength = 160): string | undefined {
  if (typeof value !== "string") return undefined;
  if (value.length === 0 || value.length > maxLength) return undefined;
  if (value.startsWith("/") || value.includes("\\") || value.includes("..")) {
    return undefined;
  }
  if (value.includes(":") && !SAFE_TOKEN.test(value)) return undefined;
  return SAFE_PATH.test(value) || SAFE_TOKEN.test(value) ? value : undefined;
}

export function safeOid(value: unknown): string | undefined {
  return typeof value === "string" && SAFE_OID.test(value) ? value : undefined;
}

export function safeCount(
  value: unknown,
  max = Number.MAX_SAFE_INTEGER,
): number | undefined {
  return typeof value === "number" && Number.isSafeInteger(value) &&
      value >= 0 && value <= max
    ? value
    : undefined;
}

export function safeReason(value: unknown): string | undefined {
  return safeToken(value, 128);
}

export function statusActorFrom(
  actor: RuntimeActorIdentity | null,
): StatusActor | null {
  if (actor === null) return null;
  return copyActor(actor);
}

function copyActor(actor: RuntimeActorIdentity): StatusActor {
  const copied: StatusActor = {
    session_id: safeIdentifier(actor.sessionId) ?? "filtered",
    actor_id: safeIdentifier(actor.actorId) ?? "filtered",
    actor_kind: actor.actorKind === "sub" ? "sub" : "main",
    actor_name: safeToken(actor.actorName, 128) ?? "filtered",
    depth: safeCount(actor.depth, 1024) ?? 0,
  };
  if (actor.parentId !== undefined) {
    copied.parent_id = safeIdentifier(actor.parentId) ?? "filtered";
  }
  return copied;
}

export function copyBinding(binding: CallerBindingView | null): CallerBindingView | null {
  if (!binding) return null;
  const copied: CallerBindingView = {
    recordId: safeIdentifier(binding.recordId) ?? "filtered",
    bindingId: safeIdentifier(binding.bindingId) ?? "filtered",
    revision: safeCount(binding.revision) ?? 0,
    workId: safeIdentifier(binding.workId) ?? "filtered",
    attemptId: safeIdentifier(binding.attemptId) ?? "filtered",
    boundaryId: safeIdentifier(binding.boundaryId) ?? "filtered",
  };
  if (binding.scopeRef !== undefined) {
    copied.scopeRef = safeIdentifier(binding.scopeRef) ?? "filtered";
  }
  if (binding.candidateRef !== undefined) {
    copied.candidateRef = safeIdentifier(binding.candidateRef) ?? "filtered";
  }
  return copied;
}

export function copyCandidate(binding: FeedbackBinding | null): FeedbackBinding | null {
  if (!binding) return null;
  const base = binding.base_oid === null ? null : safeOid(binding.base_oid);
  const head = binding.head_oid === null ? null : safeOid(binding.head_oid);
  if (binding.view === "local") {
    if (binding.base_oid !== null || binding.head_oid !== null) return null;
    return { view: "local", base_oid: null, head_oid: null };
  }
  if (binding.view !== "base_head" || base === null || head === null) {
    return null;
  }
  return { view: "base_head", base_oid: base, head_oid: head };
}

function copyRequested(requested: FeedbackRequested): FeedbackRequested {
  return {
    action: requested.action,
    lane: requested.lane,
    required: requested.required === true,
    class: requested.class,
    obligation_state: requested.obligation_state,
  };
}

function copyActual(actual: FeedbackActual | null): FeedbackActual | null {
  if (!actual) return null;
  return {
    status: actual.status,
    coverage: actual.coverage,
    reason: safeReason(actual.reason) ?? "filtered",
  };
}

export function copyGap(gap: FeedbackGap | null): FeedbackGap | null {
  if (!gap) return null;
  return {
    reason_code: safeToken(gap.reason_code, 128) ?? "filtered",
    scope: safeToken(gap.scope, 128) ?? "filtered",
    next_step: safeToken(gap.next_step, 128) ?? "filtered",
  };
}

export function isBlockerGap(reasonCode: string): boolean {
  return BLOCKER_GAP_REASONS.includes(reasonCode);
}

function classifyItem(item: FeedbackItem): {
  state: FeedbackItemState;
  kind: FeedbackItemKind;
} {
  if (
    item.requested.obligation_state === "skipped_not_applicable" &&
    item.actual === null && item.gap === null && !item.consumer_needs_action
  ) {
    return { state: "skipped", kind: "skipped" };
  }
  if (item.actual !== null) {
    if (item.actual.status === "blocked") {
      return { state: "blocked", kind: "finding" };
    }
    if (item.actual.status === "incomplete") {
      return { state: "incomplete", kind: "finding" };
    }
    if (item.actual.coverage === "not_discharged") {
      return { state: "coverage_loss", kind: "gap" };
    }
    if (
      item.gap !== null || item.origin === "miss_gap" ||
      item.requested.obligation_state === "gap"
    ) {
      return { state: "gap", kind: "gap" };
    }
    return { state: "resolved", kind: "resolved" };
  }
  if (
    item.gap !== null || item.origin === "miss_gap" ||
    item.requested.obligation_state === "gap"
  ) {
    return { state: "gap", kind: "gap" };
  }
  if (item.requested.action === "request_review") {
    return { state: "pending_review", kind: "pending" };
  }
  if (
    item.requested.class === "advisory" || item.requested.action === "guide"
  ) {
    return { state: "advisory", kind: "advisory" };
  }
  return { state: "unmeasured", kind: "pending" };
}

export function projectItem(item: FeedbackItem): ProjectedFeedbackItem {
  const { state, kind } = classifyItem(item);
  return {
    obligation_id: safeIdentifier(item.obligation_id) ?? "filtered",
    action_id: safeIdentifier(item.action_id) ?? "filtered",
    consumer: safeToken(item.consumer, 128) ?? "filtered",
    consumer_needs_action: item.consumer_needs_action === true,
    state,
    kind,
    reason: safeToken(item.reason, 128) ?? "filtered",
    source: {
      rule_id: safeToken(item.source.rule_id, 128) ?? "filtered",
      version: safeCount(item.source.version) ?? 0,
      locator: safePathOrToken(item.source.locator) ?? "filtered",
    },
    scope: item.scope.map((entry) => safePathOrToken(entry) ?? "filtered"),
    requested: copyRequested(item.requested),
    actual: copyActual(item.actual),
    measured: item.actual !== null,
    origin: item.origin,
    gap: copyGap(item.gap),
    next_step: item.next_step === null
      ? null
      : safeToken(item.next_step, 128) ?? "filtered",
  };
}

export function emptyStateCounts(): Record<FeedbackItemState, number> {
  return Object.fromEntries(
    FEEDBACK_ITEM_STATES.map((state) => [state, 0]),
  ) as Record<FeedbackItemState, number>;
}

export function projectConnection(
  snapshot: SessionCapabilitySnapshot,
): StatusConnection {
  const capabilities = {} as Record<CapabilityName, CapabilityReadiness>;
  for (const [name, readiness] of Object.entries(snapshot.capabilities)) {
    capabilities[name as CapabilityName] = {
      state: readiness.state === "ready" ? "ready" : "not_ready",
      reason: safeReason(readiness.reason) ?? "filtered",
    };
  }
  const connection: StatusConnection = {
    installed: snapshot.installed === "present" || snapshot.installed === "absent"
      ? snapshot.installed
      : "unknown",
    loaded: snapshot.loaded === "loaded" ? "loaded" : "not_loaded",
    handshake: snapshot.handshake === "compatible" ||
        snapshot.handshake === "incompatible" ||
        snapshot.handshake === "unavailable"
      ? snapshot.handshake
      : "unknown",
    repo_key: safeIdentifier(snapshot.repo_key, 160) ?? null,
    session_id: safeIdentifier(snapshot.session_id) ?? null,
    view: safeToken(snapshot.view) ?? "filtered",
    capabilities,
  };
  if (snapshot.load_reason !== undefined) {
    connection.load_reason = safeReason(snapshot.load_reason) ?? "filtered";
  }
  return connection;
}

export function buildConfigView(
  config: StatusConfigInput,
  snapshot: SessionCapabilitySnapshot,
): StatusConfigView {
  const sources: StatusConfigSource[] = [
    {
      key: "AW_SWE_OBSERVER_BINARY",
      source: "environment",
      present: config.binary !== "missing",
      effective: config.binary,
    },
    {
      key: "AW_SWE_OBSERVER_ROOT",
      source: "environment",
      present: config.root !== "missing",
      effective: config.root,
    },
  ];
  const fixes: string[] = [];
  if (config.config === "missing") {
    fixes.push(
      "set AW_SWE_OBSERVER_BINARY and AW_SWE_OBSERVER_ROOT to absolute paths",
    );
  } else if (config.config === "not_absolute") {
    fixes.push(
      "set AW_SWE_OBSERVER_BINARY and AW_SWE_OBSERVER_ROOT to absolute paths",
    );
  }
  return {
    schema: FEEDBACK_VIEW_SCHEMA,
    read_only: true,
    sources,
    effective: {
      config: config.config,
      observer_enabled: config.config === "available",
    },
    capability: {
      installed: snapshot.installed === "present" ||
          snapshot.installed === "absent"
        ? snapshot.installed
        : "unknown",
      loaded: snapshot.loaded === "loaded" ? "loaded" : "not_loaded",
      handshake: snapshot.handshake === "compatible" ||
          snapshot.handshake === "incompatible" ||
          snapshot.handshake === "unavailable"
        ? snapshot.handshake
        : "unknown",
      view: safeToken(snapshot.view) ?? "filtered",
    },
    fixes,
  };
}

export function copyObservation(
  observation: StatusObservation,
): StatusObservation {
  return {
    records_seen: observation.records_seen,
    last_status: observation.last_status === null
      ? null
      : safeToken(observation.last_status, 128) ?? "filtered",
    tool_intents: safeCount(observation.tool_intents) ?? 0,
    tool_results: safeCount(observation.tool_results) ?? 0,
    unobserved_intents: safeCount(observation.unobserved_intents) ?? 0,
    capability_incomplete: observation.capability_incomplete.map((reason) =>
      safeReason(reason) ?? "filtered"
    ),
    caller_records: {
      applied: safeCount(observation.caller_records.applied) ?? 0,
      pending: safeCount(observation.caller_records.pending) ?? 0,
      stale: safeCount(observation.caller_records.stale) ?? 0,
      rejected: safeCount(observation.caller_records.rejected) ?? 0,
    },
    batch: observation.batch === null
      ? null
      : {
        ...(observation.batch.outcome === undefined
          ? {}
          : { outcome: observation.batch.outcome }),
        ...(observation.batch.event_count === undefined
          ? {}
          : { event_count: safeCount(observation.batch.event_count) ?? 0 }),
        ...(observation.batch.conflict_count === undefined
          ? {}
          : { conflict_count: safeCount(observation.batch.conflict_count) ?? 0 }),
        ...(observation.batch.view === undefined
          ? {}
          : { view: safeToken(observation.batch.view) ?? "filtered" }),
        ...(observation.batch.head_oid === undefined
          ? {}
          : { head_oid: safeOid(observation.batch.head_oid) ?? "filtered" }),
        ...(observation.batch.index_oid === undefined
          ? {}
          : { index_oid: safeOid(observation.batch.index_oid) ?? "filtered" }),
        ...(observation.batch.entry_count === undefined
          ? {}
          : { entry_count: safeCount(observation.batch.entry_count) ?? 0 }),
      },
    stop_observed: observation.stop_observed === true,
    shutdown_observed: observation.shutdown_observed === true,
  };
}

export function observationFrom(observation: StatusObservation): StatusQueue {
  return {
    tool_intents: observation.tool_intents,
    tool_results: observation.tool_results,
    unobserved_intents: observation.unobserved_intents,
    capability_incomplete: [...observation.capability_incomplete],
    caller_records: { ...observation.caller_records },
    batch: observation.batch === null ? null : { ...observation.batch },
    stop_observed: observation.stop_observed,
    shutdown_observed: observation.shutdown_observed,
  };
}

function addEnvironmentGap(
  gaps: StatusGapEntry[],
  gap: StatusGapEntry,
): void {
  if (
    gaps.some((entry) =>
      entry.source === gap.source &&
      entry.reason_code === gap.reason_code &&
      entry.scope === gap.scope
    )
  ) return;
  gaps.push(gap);
}

export function environmentGaps(
  input: StatusProjectionInput,
  connection: StatusConnection,
): StatusGapEntry[] {
  const gaps: StatusGapEntry[] = [];
  const snapshot = input.snapshot;
  if (input.config.config === "missing") {
    addEnvironmentGap(gaps, {
      source: "environment",
      reason_code: "trusted_config_missing",
      scope: "observer_config",
      next_step: "configure_observer_environment",
      blocker: false,
    });
  } else if (input.config.config === "not_absolute") {
    addEnvironmentGap(gaps, {
      source: "environment",
      reason_code: "trusted_config_not_absolute",
      scope: "observer_config",
      next_step: "configure_observer_environment",
      blocker: false,
    });
  }
  if (connection.loaded !== "loaded") {
    addEnvironmentGap(gaps, {
      source: "environment",
      reason_code: connection.load_reason ?? "extension_not_loaded",
      scope: "capability",
      next_step: "verify_extension_installation",
      blocker: false,
    });
  }
  if (connection.installed === "absent") {
    addEnvironmentGap(gaps, {
      source: "environment",
      reason_code: "installation_absent",
      scope: "capability",
      next_step: "verify_extension_installation",
      blocker: false,
    });
  }
  for (
    const [name, readiness] of Object.entries(connection.capabilities) as
      [CapabilityName, CapabilityReadiness][]
  ) {
    if (readiness.state === "ready") continue;
    if (name !== "observer_batch" && name !== "prepare") continue;
    addEnvironmentGap(gaps, {
      source: "environment",
      reason_code: readiness.reason,
      scope: name,
      next_step: "verify_session_capability",
      blocker: false,
    });
  }
  if (!input.entitlement.entitled) {
    addEnvironmentGap(gaps, {
      source: "environment",
      reason_code: `feedback_${input.entitlement.outcome}`,
      scope: "feedback_access",
      next_step: "verify_binding_and_consent",
      blocker: false,
    });
  }
  for (const reason of input.observation.capability_incomplete) {
    addEnvironmentGap(gaps, {
      source: "environment",
      reason_code: reason,
      scope: "observation",
      next_step: "reconcile_subsequent_turn",
      blocker: false,
    });
  }
  return gaps;
}

export function healthFor(
  entitlement: StatusEntitlement,
  counts: StatusCounts,
): StatusHealth {
  if (!entitlement.entitled) {
    return STALE_OUTCOMES.includes(entitlement.outcome)
      ? "stale"
      : "unavailable";
  }
  if (counts.blockers > 0) return "blocked";
  if (counts.by_state.incomplete > 0) return "incomplete";
  if (counts.by_state.coverage_loss > 0) return "coverage_loss";
  if (counts.gaps > 0) return "gap";
  if (counts.by_state.pending_review > 0) return "pending_review";
  if (counts.by_state.unmeasured > 0) return "unmeasured";
  if (counts.by_state.advisory > 0) return "advisory";
  if (counts.by_state.resolved > 0) return "resolved";
  if (counts.by_state.skipped > 0) return "skipped";
  return "empty";
}

export function sanitizeQuery(query: string | null): {
  query: string | null;
  filtered: boolean;
} {
  if (query === null) return { query: null, filtered: false };
  const trimmed = query.trim();
  const safe = safeIdentifier(trimmed, 160);
  return safe === undefined
    ? { query: null, filtered: true }
    : { query: safe, filtered: false };
}

export function emptyGroups(): Record<FeedbackItemState, ProjectedFeedbackItem[]> {
  return Object.fromEntries(
    FEEDBACK_ITEM_STATES.map((state) => [state, []]),
  ) as Record<FeedbackItemState, ProjectedFeedbackItem[]>;
}

function provenanceFor(origin: FeedbackOrigin | null): FeedbackProvenance {
  if (origin === "ran") return "cold";
  if (origin === "reused") return "reuse";
  if (origin === "joined") return "join";
  if (origin === "miss_gap") return "miss_gap";
  return "none";
}

export function buildExplainView(
  state: FeedbackViewState,
  query: string | null,
): ExplainView {
  const sanitized = sanitizeQuery(query);
  const limits = [...state.limits];
  limits.push("graph_cycle_evidence_not_in_feedback");
  if (query !== null && sanitized.filtered) {
    limits.push("explain_query_filtered");
  }
  if (sanitized.query === null) {
    limits.push("explain_query_missing");
    return { query: null, found: false, matches: [], limits };
  }
  const target = sanitized.query;
  const matches = state.items.filter((item) =>
    item.obligation_id === target || item.action_id === target ||
    item.source.rule_id === target
  );
  return {
    query: target,
    found: matches.length > 0,
    matches,
    limits,
  };
}

export function buildCoverageView(state: FeedbackViewState): CoverageView {
  const counts: CoverageView["counts"] = {
    requested: state.items.length,
    measured: 0,
    unmeasured: 0,
    discharged: 0,
    not_discharged: 0,
    not_applicable: 0,
    gaps: state.counts.feedback_gaps,
    provenance: {
      cold: 0,
      reuse: 0,
      join: 0,
      miss_gap: 0,
      none: 0,
    },
  };
  const items: CoverageItem[] = state.items.map((item) => {
    const provenance = provenanceFor(item.origin);
    counts.provenance[provenance] += 1;
    let coverage: CoverageItem["coverage"];
    if (item.requested.obligation_state === "skipped_not_applicable") {
      coverage = "not_applicable";
      counts.not_applicable += 1;
    } else if (item.actual === null) {
      coverage = "unmeasured";
      counts.unmeasured += 1;
    } else {
      coverage = item.actual.coverage;
      if (coverage === "discharged") counts.discharged += 1;
      else counts.not_discharged += 1;
    }
    if (item.measured) counts.measured += 1;
    return {
      obligation_id: item.obligation_id,
      action_id: item.action_id,
      action: item.requested.action,
      lane: item.requested.lane,
      required: item.requested.required,
      class: item.requested.class,
      obligation_state: item.requested.obligation_state,
      state: item.state,
      measured: item.measured,
      actual: item.actual,
      coverage,
      origin: item.origin,
      provenance,
      gap: item.gap,
      next_step: item.next_step,
    };
  });
  const limits = [...state.limits];
  if (state.items.length === 0) limits.push("no_coverage_rows");
  return { items, counts, limits };
}

export function buildReportView(state: FeedbackViewState): ReportView {
  const limits = [...state.limits];
  limits.push("raw_report_and_engine_output_excluded");
  if (state.binding === null) {
    limits.push("boundary_unavailable_without_binding");
  }
  return {
    candidate: state.candidate === null ? null : { ...state.candidate },
    boundary_id: state.binding?.boundaryId ?? null,
    source: state.scope.source,
    health: state.health,
    counts: state.counts,
    evidence: state.items.map((item) => ({
      obligation_id: item.obligation_id,
      action_id: item.action_id,
      rule_id: item.source.rule_id,
      version: item.source.version,
      locator: item.source.locator,
      state: item.state,
      actual: item.actual,
      origin: item.origin,
      scope: [...item.scope],
      gap: item.gap,
      next_step: item.next_step,
    })),
    gaps: state.gaps.map((gap) => ({ ...gap })),
    limits,
  };
}

function entryFromGap(
  gap: StatusGapEntry,
  kind: StopEntry["kind"],
): StopEntry {
  return {
    kind,
    source: gap.source,
    ...(gap.obligation_id === undefined
      ? {}
      : { obligation_id: gap.obligation_id }),
    ...(gap.action_id === undefined ? {} : { action_id: gap.action_id }),
    reason_code: gap.reason_code,
    scope: gap.scope,
    next_step: gap.next_step,
  };
}

export function buildStopProjection(
  state: FeedbackViewState,
  requested: boolean,
): StopProjection {
  const blockers: StopEntry[] = [];
  const pending: StopEntry[] = [];
  const coverageLoss: StopEntry[] = [];
  const advisory: StopEntry[] = [];
  const resolved: string[] = [];
  const skipped: string[] = [];
  for (const item of state.items) {
    const base: StopEntry = {
      kind: "pending",
      source: "feedback",
      obligation_id: item.obligation_id,
      action_id: item.action_id,
      reason_code: item.actual?.reason ?? item.next_step ?? item.state,
      scope: item.scope.join(","),
      ...(item.next_step === null ? {} : { next_step: item.next_step }),
    };
    if (item.state === "blocked") {
      blockers.push({
        ...base,
        kind: "blocker",
        reason_code: item.actual?.reason ?? "blocked",
      });
    } else if (item.state === "incomplete") {
      pending.push(base);
    } else if (item.state === "coverage_loss") {
      const entry: StopEntry = {
        ...base,
        kind: "coverage_loss",
        reason_code: item.gap?.reason_code ?? "coverage_not_discharged",
        ...(item.gap === null ? {} : { scope: item.gap.scope }),
        ...(item.gap === null ? {} : { next_step: item.gap.next_step }),
      };
      coverageLoss.push(entry);
    } else if (item.state === "pending_review" || item.state === "unmeasured") {
      pending.push({
        ...base,
        kind: "pending",
        reason_code: item.state,
      });
    } else if (item.state === "advisory") {
      advisory.push({
        ...base,
        kind: "advisory",
        reason_code: item.next_step ?? item.reason,
      });
    } else if (item.state === "resolved") {
      resolved.push(item.obligation_id);
    } else if (item.state === "skipped") {
      skipped.push(item.obligation_id);
    }
  }
  const gapEntries = state.gaps.map((gap) =>
    entryFromGap(gap, gap.blocker || gap.source === "caller" ? "blocker" : "gap")
  );
  for (const gap of state.gaps) {
    if (gap.blocker || gap.source === "caller") {
      blockers.push(entryFromGap(gap, "blocker"));
    }
  }
  if (state.observations.unobserved_intents > 0) {
    pending.push({
      kind: "pending",
      source: "environment",
      reason_code: "tool_result_unobserved",
      scope: "observation",
      next_step: "reconcile_subsequent_turn",
    });
  }
  let meaning: StopMeaning;
  if (!state.entitlement.entitled) {
    meaning = STALE_OUTCOMES.includes(state.entitlement.outcome)
      ? "stale"
      : "unavailable";
  } else if (blockers.length > 0) {
    meaning = "blocked";
  } else if (gapEntries.length > 0 || coverageLoss.length > 0) {
    meaning = "gap";
  } else if (pending.length > 0) {
    meaning = "pending";
  } else if (advisory.length > 0) {
    meaning = "advisory";
  } else if (resolved.length > 0) {
    meaning = "resolved";
  } else if (skipped.length > 0) {
    meaning = "skipped";
  } else {
    meaning = "clear";
  }
  return {
    requested,
    allowed: true,
    decision: "allow",
    meaning,
    blockers,
    gaps: gapEntries,
    pending,
    coverage_loss: coverageLoss,
    advisory,
    resolved,
    skipped,
    stale: meaning === "stale",
    feedback_available: state.feedback_available,
  };
}
