export const FEEDBACK_SCHEMA = "aw-swe-feedback/1";
export const FEEDBACK_PLAN_SCHEMA = "aw-swe-plan/1";
export const FEEDBACK_PLAN_VERIFICATION_SCHEMA =
  "aw-swe-plan-verification/1";

const PLAN_ACTUAL_SCHEMA = "aw-swe-plan-actual/1";
const VERIFICATION_ACTUAL_SCHEMA = "aw-swe-plan-actual-verification/1";

export type FeedbackInputSchema =
  | typeof FEEDBACK_PLAN_SCHEMA
  | typeof FEEDBACK_PLAN_VERIFICATION_SCHEMA;

export type FeedbackActionKind =
  | "run"
  | "skip"
  | "defer"
  | "report_gap"
  | "guide"
  | "request_review";

export type FeedbackLane =
  | "internal"
  | "native"
  | "external"
  | "delegated"
  | "unadapted";

export type FeedbackClass = "required" | "advisory";
export type FeedbackObligationState =
  | "selected"
  | "skipped_not_applicable"
  | "gap"
  | "undetermined";
export type FeedbackExecutionStatus = "pass" | "blocked" | "incomplete";
export type FeedbackCoverage = "discharged" | "not_discharged";
export type FeedbackOrigin = "ran" | "reused" | "joined" | "miss_gap";

const ACTION_KINDS: Record<string, true> = {
  run: true,
  skip: true,
  defer: true,
  report_gap: true,
  guide: true,
  request_review: true,
};
const LANES: Record<string, true> = {
  internal: true,
  native: true,
  external: true,
  delegated: true,
  unadapted: true,
};
const CLASSES: Record<string, true> = { required: true, advisory: true };
const OBLIGATION_STATES: Record<string, true> = {
  selected: true,
  skipped_not_applicable: true,
  gap: true,
  undetermined: true,
};
const EXECUTION_STATUSES: Record<string, true> = {
  pass: true,
  blocked: true,
  incomplete: true,
};
const COVERAGE_STATES: Record<string, true> = {
  discharged: true,
  not_discharged: true,
};
const ORIGINS: Record<string, true> = {
  ran: true,
  reused: true,
  joined: true,
  miss_gap: true,
};

export interface FeedbackBinding {
  view: string;
  base_oid: string | null;
  head_oid: string | null;
}

export interface FeedbackSource {
  rule_id: string;
  version: number;
  locator: string;
}

export interface FeedbackRequested {
  action: FeedbackActionKind;
  lane: FeedbackLane;
  required: boolean;
  class: FeedbackClass;
  obligation_state: FeedbackObligationState;
}

export interface FeedbackActual {
  status: FeedbackExecutionStatus;
  coverage: FeedbackCoverage;
  reason: string;
}

export interface FeedbackGap {
  reason_code: string;
  scope: string;
  next_step: string;
}

export interface FeedbackItem {
  obligation_id: string;
  action_id: string;
  consumer: string;
  consumer_needs_action: boolean;
  reason: string;
  source: FeedbackSource;
  scope: string[];
  requested: FeedbackRequested;
  actual: FeedbackActual | null;
  origin: FeedbackOrigin | null;
  gap: FeedbackGap | null;
  next_step: string | null;
}

export interface FeedbackProjection {
  schema: typeof FEEDBACK_SCHEMA;
  binding: FeedbackBinding;
  consumer_needs_action: boolean;
  items: FeedbackItem[];
  gaps: FeedbackGap[];
}

export type FeedbackRejection =
  | "invalid_report"
  | "unsupported_schema"
  | "binding_mismatch";

export type FeedbackProjectionResult =
  | { ok: true; feedback: FeedbackProjection }
  | { ok: false; reason: FeedbackRejection; field?: string };

export function sameFeedbackBinding(
  left: FeedbackBinding,
  right: FeedbackBinding,
): boolean {
  return left.view === right.view &&
    left.base_oid === right.base_oid &&
    left.head_oid === right.head_oid;
}

function reject(
  reason: FeedbackRejection,
  field?: string,
): FeedbackProjectionResult {
  return field === undefined
    ? { ok: false, reason }
    : { ok: false, reason, field };
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function isNullableOid(value: unknown): value is string | null {
  return value === null ||
    (typeof value === "string" &&
      (value.length === 40 || value.length === 64) &&
      /^[0-9a-f]+$/.test(value));
}

function isSafeToken(text: string, maxLength = 64): boolean {
  return text.length > 0 && text.length <= maxLength &&
    /^[A-Za-z0-9._:-]+$/.test(text);
}

function isSafePath(text: string, maxLength = 160): boolean {
  return text.length > 0 && text.length <= maxLength &&
    !text.startsWith("/") &&
    !text.includes("\\") &&
    !text.includes("..") &&
    !text.includes(":") &&
    /^[A-Za-z0-9._/-]+$/.test(text);
}

function isSafeId(text: string): boolean {
  return text.length > 0 && text.length <= 128 &&
    !text.includes("..") &&
    /^[A-Za-z0-9._:/-]+$/.test(text);
}

function filteredToken(text: string, maxLength = 64): string {
  return isSafeToken(text, maxLength) ? text : "filtered";
}


function readBinding(value: unknown): FeedbackBinding | undefined {
  if (!isRecord(value)) return undefined;
  if (value.view !== "local" && value.view !== "base_head") return undefined;
  if (!isNullableOid(value.base_oid) || !isNullableOid(value.head_oid)) {
    return undefined;
  }
  if (value.view === "base_head") {
    if (typeof value.base_oid !== "string" || typeof value.head_oid !== "string") {
      return undefined;
    }
  } else if (value.base_oid !== null || value.head_oid !== null) {
    return undefined;
  }
  return {
    view: value.view,
    base_oid: value.base_oid,
    head_oid: value.head_oid,
  };
}

interface ObligationInput {
  obligation_id: string;
  rule_id: string;
  version: number;
  source: string;
  class: FeedbackClass;
  consumer: string;
  state: FeedbackObligationState;
}

interface ActionInput {
  action_id: string;
  obligation_ids: string[];
  action: FeedbackActionKind;
  lane: FeedbackLane;
  required: boolean;
  reason: string;
  scope: string[];
}

interface ExecutedInput {
  status: FeedbackExecutionStatus;
  coverage: FeedbackCoverage;
  reason: string;
}

interface ProvenanceInput {
  action_id: string;
  origin: FeedbackOrigin;
}

interface ActualInput {
  executed: Map<string, ExecutedInput>;
  provenance: ProvenanceInput[];
  required_incomplete: Set<string>;
  reasons: string[];
}

function readObligations(value: unknown): ObligationInput[] | undefined {
  if (!Array.isArray(value)) return undefined;
  const rows: ObligationInput[] = [];
  for (const row of value) {
    if (!isRecord(row)) return undefined;
    if (typeof row.obligation_id !== "string" || !isSafeId(row.obligation_id)) {
      return undefined;
    }
    if (typeof row.rule_id !== "string" || typeof row.source !== "string") {
      return undefined;
    }
    if (
      typeof row.version !== "number" || !Number.isInteger(row.version) ||
      row.version < 0
    ) {
      return undefined;
    }
    if (typeof row.class !== "string" || CLASSES[row.class] !== true) {
      return undefined;
    }
    if (typeof row.consumer !== "string") return undefined;
    if (typeof row.state !== "string" || OBLIGATION_STATES[row.state] !== true) {
      return undefined;
    }
    rows.push({
      obligation_id: row.obligation_id,
      rule_id: filteredToken(row.rule_id),
      version: row.version,
      source: isSafePath(row.source) || isSafeToken(row.source)
        ? row.source
        : "filtered_locator",
      class: row.class as FeedbackClass,
      consumer: filteredToken(row.consumer),
      state: row.state as FeedbackObligationState,
    });
  }
  return rows;
}

function readActions(value: unknown): ActionInput[] | undefined {
  if (!Array.isArray(value)) return undefined;
  const rows: ActionInput[] = [];
  for (const row of value) {
    if (!isRecord(row)) return undefined;
    if (typeof row.action_id !== "string" || !isSafeId(row.action_id)) {
      return undefined;
    }
    if (
      !Array.isArray(row.obligation_ids) || row.obligation_ids.length === 0 ||
      !row.obligation_ids.every((id) =>
        typeof id === "string" && isSafeId(id)
      )
    ) {
      return undefined;
    }
    if (typeof row.action !== "string" || ACTION_KINDS[row.action] !== true) {
      return undefined;
    }
    if (typeof row.lane !== "string" || LANES[row.lane] !== true) {
      return undefined;
    }
    if (typeof row.required !== "boolean" || typeof row.reason !== "string") {
      return undefined;
    }
    if (!Array.isArray(row.scope)) return undefined;
    const scope: string[] = [];
    for (const item of row.scope) {
      if (typeof item !== "string") return undefined;
      scope.push(
        isSafePath(item) || isSafeToken(item, 160) ? item : "filtered",
      );
    }
    rows.push({
      action_id: row.action_id,
      obligation_ids: row.obligation_ids as string[],
      action: row.action as FeedbackActionKind,
      lane: row.lane as FeedbackLane,
      required: row.required,
      reason: filteredToken(row.reason),
      scope,
    });
  }
  return rows;
}

function readGaps(value: unknown): FeedbackGap[] | undefined {
  if (!Array.isArray(value)) return undefined;
  const gaps: FeedbackGap[] = [];
  for (const row of value) {
    if (!isRecord(row)) return undefined;
    if (
      typeof row.reason_code !== "string" ||
      typeof row.scope !== "string" ||
      typeof row.next_step !== "string"
    ) {
      return undefined;
    }
    gaps.push({
      reason_code: filteredToken(row.reason_code),
      scope: filteredToken(row.scope),
      next_step: filteredToken(row.next_step),
    });
  }
  return gaps;
}

function readExecuted(value: unknown): Map<string, ExecutedInput> | undefined {
  if (!Array.isArray(value)) return undefined;
  const executed = new Map<string, ExecutedInput>();
  for (const row of value) {
    if (!isRecord(row)) return undefined;
    if (typeof row.action_id !== "string" || !isSafeId(row.action_id)) {
      return undefined;
    }
    if (
      typeof row.status !== "string" ||
      EXECUTION_STATUSES[row.status] !== true ||
      typeof row.coverage !== "string" ||
      COVERAGE_STATES[row.coverage] !== true ||
      typeof row.reason !== "string"
    ) {
      return undefined;
    }
    if (executed.has(row.action_id)) return undefined;
    executed.set(row.action_id, {
      status: row.status as FeedbackExecutionStatus,
      coverage: row.coverage as FeedbackCoverage,
      reason: filteredToken(row.reason),
    });
  }
  return executed;
}

function readProvenance(value: unknown): ProvenanceInput[] | undefined {
  if (!Array.isArray(value)) return undefined;
  const rows: ProvenanceInput[] = [];
  for (const row of value) {
    if (!isRecord(row)) return undefined;
    if (typeof row.action_id !== "string" || !isSafeId(row.action_id)) {
      return undefined;
    }
    if (typeof row.origin !== "string" || ORIGINS[row.origin] !== true) {
      return undefined;
    }
    rows.push({
      action_id: row.action_id,
      origin: row.origin as FeedbackOrigin,
    });
  }
  return rows;
}

function readStringList(value: unknown): string[] | undefined {
  if (!Array.isArray(value)) return undefined;
  const rows: string[] = [];
  for (const item of value) {
    if (typeof item !== "string") return undefined;
    rows.push(item);
  }
  return rows;
}

function readActual(
  raw: unknown,
  schema: FeedbackInputSchema,
  expected: FeedbackBinding,
): { ok: true; actual: ActualInput | null } | { ok: false; result: FeedbackProjectionResult } {
  if (schema === FEEDBACK_PLAN_SCHEMA && (raw === undefined || raw === null)) {
    return {
      ok: true,
      actual: {
        executed: new Map(),
        provenance: [],
        required_incomplete: new Set(),
        reasons: [],
      },
    };
  }
  if (!isRecord(raw)) {
    return { ok: false, result: reject("invalid_report", "actual") };
  }
  const expectedActualSchema = schema === FEEDBACK_PLAN_SCHEMA
    ? PLAN_ACTUAL_SCHEMA
    : VERIFICATION_ACTUAL_SCHEMA;
  if (raw.schema !== expectedActualSchema) {
    return { ok: false, result: reject("invalid_report", "actual.schema") };
  }
  if (!isNullableOid(raw.base_oid) || !isNullableOid(raw.head_oid)) {
    return { ok: false, result: reject("invalid_report", "actual.base_oid") };
  }
  if (raw.base_oid !== expected.base_oid || raw.head_oid !== expected.head_oid) {
    return { ok: false, result: reject("binding_mismatch", "actual") };
  }
  if (
    typeof raw.status !== "string" ||
    EXECUTION_STATUSES[raw.status] !== true ||
    !Array.isArray(raw.findings)
  ) {
    return { ok: false, result: reject("invalid_report", "actual.status") };
  }
  const executed = readExecuted(raw.executed);
  if (!executed) {
    return { ok: false, result: reject("invalid_report", "actual.executed") };
  }
  const reasons = readStringList(raw.reasons);
  if (!reasons) {
    return { ok: false, result: reject("invalid_report", "actual.reasons") };
  }
  const required = readStringList(raw.required_incomplete);
  if (!required || !required.every(isSafeId)) {
    return {
      ok: false,
      result: reject("invalid_report", "actual.required_incomplete"),
    };
  }
  const provenance: ProvenanceInput[] = [];
  if (schema === FEEDBACK_PLAN_VERIFICATION_SCHEMA) {
    const state = raw.verification_state;
    if (!isRecord(state) || state.enabled !== true) {
      return {
        ok: false,
        result: reject("invalid_report", "actual.verification_state"),
      };
    }
    const read = readProvenance(raw.provenance);
    if (!read) {
      return { ok: false, result: reject("invalid_report", "actual.provenance") };
    }
    provenance.push(...read);
  } else if (Array.isArray(raw.provenance)) {
    return {
      ok: false,
      result: reject("invalid_report", "actual.provenance"),
    };
  }
  return {
    ok: true,
    actual: {
      executed,
      provenance,
      required_incomplete: new Set(required),
      reasons: reasons.filter((reason) => reason.length > 0),
    },
  };
}

function missGapReason(actual: ActualInput, actionId: string): string {
  const reason = actual.reasons.find((item) =>
    item !== "required_incomplete" &&
    item !== "digest_bound" &&
    item !== "blocked_on_boundary" &&
    item !== "observed_clean"
  );
  if (reason !== undefined) return filteredToken(reason);
  return actual.required_incomplete.has(actionId)
    ? "required_incomplete"
    : "measurement_gap";
}

function missGapNextStep(reasonCode: string): string {
  if (reasonCode === "admission_gap") return "bind_required_runner_tool";
  if (reasonCode === "ledger_unresolved") return "resolve_ledger_unresolved";
  if (
    reasonCode === "impact_gap" ||
    reasonCode === "missing_verifier_scope" ||
    reasonCode === "registered_targets_unavailable"
  ) {
    return "resolve_impact_gap";
  }
  if (
    reasonCode === "permission_not_granted" ||
    reasonCode === "missing_runner_spec" ||
    reasonCode === "missing_execution_grant" ||
    reasonCode === "stale_execution_grant" ||
    reasonCode === "unadapted_required_lane" ||
    reasonCode === "missing_or_ambiguous_timing" ||
    reasonCode === "missing_wake_owner" ||
    reasonCode === "invalid_wake_boundary" ||
    reasonCode === "unsupported_wake" ||
    reasonCode === "read_only_boundary" ||
    reasonCode === "handoff_requires_batch" ||
    reasonCode === "missing_snapshot" ||
    reasonCode === "snapshot_unavailable" ||
    reasonCode === "snapshot_mismatch" ||
    reasonCode === "boundary_identity_mismatch" ||
    reasonCode === "batch_content_mismatch" ||
    reasonCode === "ledger_identity_mismatch"
  ) {
    return "grant_and_bind_execution_adapter";
  }
  return "resolve_required_incomplete";
}

function consumerNeedsAction(
  action: ActionInput,
  obligation: ObligationInput,
  actual: FeedbackActual | null,
  origin: FeedbackOrigin | null,
  gap: FeedbackGap | null,
): boolean {
  if (gap !== null || origin === "miss_gap") return true;
  if (
    action.action === "guide" ||
    action.action === "request_review" ||
    action.action === "report_gap"
  ) {
    return true;
  }
  if (obligation.state === "gap" || obligation.state === "undetermined") {
    return true;
  }
  if (action.action !== "run") return false;
  if (actual === null) return true;
  return actual.status !== "pass" || actual.coverage !== "discharged";
}

function nextStepFor(
  action: ActionInput,
  actual: FeedbackActual | null,
  gap: FeedbackGap | null,
  needsAction: boolean,
): string | null {
  if (gap !== null) return gap.next_step;
  if (!needsAction) return null;
  if (action.action === "guide") return "review_guidance";
  if (action.action === "request_review") return "review_proposal";
  if (actual?.status === "blocked") return "address_findings";
  if (actual?.status === "pass" && actual.coverage === "not_discharged") {
    return "complete_required_coverage";
  }
  if (action.action === "run") return "run_with_explicit_grant";
  if (action.action === "report_gap") return "grant_and_bind_execution_adapter";
  return null;
}

/**
 * Project one engine plan or verification report into the minimal, versioned
 * `aw-swe-feedback/1` data shape bound to the caller's current candidate.
 *
 * The function is pure: it reads only the supplied report, never the
 * verification state directory, receipts, or the candidate tree, and it
 * performs no recipient routing or guidance delivery. Input reports whose
 * schema is not `aw-swe-plan/1` or `aw-swe-plan-verification/1`, or whose
 * candidate/actual binding differs from `expected`, are rejected.
 */
export function projectFeedback(
  report: unknown,
  expected: FeedbackBinding,
): FeedbackProjectionResult {
  if (!isRecord(report)) return reject("invalid_report", "report");
  if (
    report.schema !== FEEDBACK_PLAN_SCHEMA &&
    report.schema !== FEEDBACK_PLAN_VERIFICATION_SCHEMA
  ) {
    return reject("unsupported_schema", "schema");
  }
  const schema = report.schema;
  const candidate = readBinding(report.candidate);
  if (!candidate) return reject("invalid_report", "candidate");
  if (!sameFeedbackBinding(candidate, expected)) {
    return reject("binding_mismatch", "candidate");
  }
  const plan = report.plan;
  if (!isRecord(plan)) return reject("invalid_report", "plan");
  const obligations = readObligations(plan.obligations);
  if (!obligations) return reject("invalid_report", "plan.obligations");
  const actions = readActions(plan.actions);
  if (!actions) return reject("invalid_report", "plan.actions");
  const planGaps = readGaps(plan.gaps);
  if (!planGaps) return reject("invalid_report", "plan.gaps");
  if (schema === FEEDBACK_PLAN_VERIFICATION_SCHEMA) {
    if (
      typeof report.boundary !== "string" ||
      !isRecord(report.actual) ||
      report.actual.boundary !== report.boundary
    ) {
      return reject("invalid_report", "actual.boundary");
    }
  }
  const actualResult = readActual(report.actual, schema, expected);
  if (!actualResult.ok) return actualResult.result;
  const actualInput = actualResult.actual;
  const hasActual = actualInput !== null &&
    (schema === FEEDBACK_PLAN_VERIFICATION_SCHEMA ||
      (report.actual !== undefined && report.actual !== null));

  const obligationIds = new Set(
    obligations.map((obligation) => obligation.obligation_id),
  );
  if (obligationIds.size !== obligations.length) {
    return reject("invalid_report", "plan.obligations");
  }
  const actionByObligation = new Map<string, ActionInput>();
  const actionIds = new Set<string>();
  for (const action of actions) {
    if (actionIds.has(action.action_id)) {
      return reject("invalid_report", "plan.actions");
    }
    actionIds.add(action.action_id);
    for (const id of action.obligation_ids) {
      if (!obligationIds.has(id) || actionByObligation.has(id)) {
        return reject("invalid_report", "plan.actions");
      }
      actionByObligation.set(id, action);
    }
  }
  if (actionByObligation.size !== obligations.length) {
    return reject("invalid_report", "plan.actions");
  }

  const provenanceByKey = new Map<string, FeedbackOrigin>();
  for (const row of actualInput?.provenance ?? []) {
    if (provenanceByKey.has(row.action_id)) {
      return reject("invalid_report", "actual.provenance");
    }
    provenanceByKey.set(row.action_id, row.origin);
  }

  const remainingGaps = [...planGaps];
  const items: FeedbackItem[] = [];
  for (let index = 0; index < obligations.length; index += 1) {
    const obligation = obligations[index];
    const action = actionByObligation.get(obligation.obligation_id);
    if (!action) return reject("invalid_report", "plan.actions");

    const gapIndex = remainingGaps.findIndex((gap) =>
      gap.scope === obligation.obligation_id ||
      gap.scope === action.action_id ||
      gap.scope === `obligation-${index}`
    );
    let gap = gapIndex >= 0
      ? remainingGaps.splice(gapIndex, 1)[0]
      : null;

    const executed = actualInput?.executed.get(action.action_id);
    const actual: FeedbackActual | null = executed
      ? {
        status: executed.status,
        coverage: executed.coverage,
        reason: executed.reason,
      }
      : null;

    const provenanceOrigin = provenanceByKey.get(action.action_id) ??
      provenanceByKey.get(obligation.obligation_id);
    let origin: FeedbackOrigin | null;
    if (provenanceOrigin !== undefined) {
      origin = provenanceOrigin;
    } else if (actual !== null) {
      origin = "ran";
    } else if (
      hasActual &&
      (action.action === "run" || action.action === "report_gap")
    ) {
      origin = "miss_gap";
    } else {
      origin = null;
    }

    if (gap === null && actualInput !== null && origin === "miss_gap") {
      const reasonCode = missGapReason(actualInput, action.action_id);
      gap = {
        reason_code: reasonCode,
        scope: action.action_id,
        next_step: missGapNextStep(reasonCode),
      };
    } else if (gap === null && actual?.status === "incomplete") {
      gap = {
        reason_code: actual.reason,
        scope: action.action_id,
        next_step: "resolve_required_incomplete",
      };
    } else if (
      gap === null && actual?.status === "pass" &&
      actual.coverage === "not_discharged"
    ) {
      gap = {
        reason_code: "coverage_not_discharged",
        scope: action.action_id,
        next_step: "complete_required_coverage",
      };
    } else if (gap === null && action.action === "report_gap") {
      const reasonCode = action.reason === "filtered"
        ? "report_gap"
        : action.reason;
      gap = {
        reason_code: reasonCode,
        scope: action.action_id,
        next_step: missGapNextStep(reasonCode),
      };
    }

    const needsAction = consumerNeedsAction(
      action,
      obligation,
      actual,
      origin,
      gap,
    );
    items.push({
      obligation_id: obligation.obligation_id,
      action_id: action.action_id,
      consumer: obligation.consumer,
      consumer_needs_action: needsAction,
      reason: action.reason,
      source: {
        rule_id: obligation.rule_id,
        version: obligation.version,
        locator: obligation.source,
      },
      scope: action.scope,
      requested: {
        action: action.action,
        lane: action.lane,
        required: action.required,
        class: obligation.class,
        obligation_state: obligation.state,
      },
      actual,
      origin,
      gap,
      next_step: nextStepFor(action, actual, gap, needsAction),
    });
  }

  return {
    ok: true,
    feedback: {
      schema: FEEDBACK_SCHEMA,
      binding: {
        view: candidate.view,
        base_oid: candidate.base_oid,
        head_oid: candidate.head_oid,
      },
      consumer_needs_action: items.some((item) => item.consumer_needs_action) ||
        remainingGaps.length > 0,
      items,
      gaps: remainingGaps,
    },
  };
}
