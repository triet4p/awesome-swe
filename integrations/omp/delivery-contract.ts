import { createHash } from "node:crypto";
import {
  type CallerBindingView,
  type CallerRecordSource,
  type OmpIdentityContext,
  type RuntimeActorIdentity,
  sameRuntimeIdentity,
} from "./correlation";
import {
  FEEDBACK_SCHEMA,
  type FeedbackBinding,
  type FeedbackProjection,
} from "./feedback";
import {
  CAPABILITY_VIEW,
  type CapabilityReadiness,
  type InstallationState,
  type LoadState,
  type SessionCapabilitySnapshot,
} from "./session";

export const DELIVERY_SCHEMA = "aw-swe-delivery/1";

export type DeliveryChannel = "report" | "next_turn";
/** `trusted_file_replay` is the only wired caller source; the repo has no CAS. */
export type DeliverySourceLabel = "trusted_file_replay" | "cas";
export type DeliveryRole = "actor" | "owner";

export type DeliveryOutcome =
  | "delivered" | "owner_run" | "duplicate_suppressed" | "closed" | "stale"
  | "revoked" | "consent_missing" | "binding_missing" | "binding_mismatch"
  | "candidate_mismatch" | "repo_mismatch" | "view_mismatch"
  | "identity_unavailable" | "identity_mismatch" | "channel_unverified"
  | "channel_unavailable" | "channel_failed" | "source_unavailable"
  | "unavailable" | "invalid_request";

export const DELIVERY_OUTCOMES: readonly DeliveryOutcome[] = [
  "delivered", "owner_run", "duplicate_suppressed", "closed", "stale",
  "revoked", "consent_missing", "binding_missing", "binding_mismatch",
  "candidate_mismatch", "repo_mismatch", "view_mismatch",
  "identity_unavailable", "identity_mismatch", "channel_unverified",
  "channel_unavailable", "channel_failed", "source_unavailable",
  "unavailable", "invalid_request",
];

/**
 * Session-scoped capability fields the router trusts. Build it from
 * `SessionCapabilitySnapshot` with `deliveryCapabilities` so repository,
 * session, view, and next-turn readiness are the same observations tracked by
 * the session capability model.
 */
export interface DeliveryCapabilities {
  repoKey: string | undefined;
  sessionId: string | undefined;
  view: string;
  nextTurn: CapabilityReadiness;
  installed?: InstallationState;
  loaded?: LoadState;
}

export function deliveryCapabilities(
  snapshot: SessionCapabilitySnapshot,
): DeliveryCapabilities {
  return {
    repoKey: snapshot.repo_key,
    sessionId: snapshot.session_id,
    view: snapshot.view,
    nextTurn: snapshot.capabilities.next_turn,
    installed: snapshot.installed,
    loaded: snapshot.loaded,
  };
}

/** One trusted reading of the runtime identity, candidate, and capabilities. */
export interface DeliveryObservation {
  context: OmpIdentityContext;
  capabilities: DeliveryCapabilities;
  candidate: FeedbackBinding;
}

export interface DeliveryTarget {
  repoKey: string;
  view: string;
  workId: string;
  attemptId: string;
  scopeRef?: string;
  candidateRef?: string;
}

export interface DeliveryRequest {
  /** Projected, filtered planner feedback (`aw-swe-feedback/1`). */
  feedback: FeedbackProjection;
  target: DeliveryTarget;
}

export interface DeliveryConsentGrant {
  consentId: string;
  recipient: RuntimeActorIdentity;
  channel: DeliveryChannel;
  repoKey: string;
  view: string;
  scopeRef?: string;
  candidateRef?: string;
}

export interface DeliveryConsentRecord {
  grant: DeliveryConsentGrant;
  state: "active" | "revoked";
}

/** Consent is per recipient, channel, repository/view, and optional scope. */
export interface DeliveryConsentSource {
  readFor(recipient: RuntimeActorIdentity): readonly DeliveryConsentRecord[];
}

export interface DeliveryPlan {
  fingerprint: string;
  recipient: RuntimeActorIdentity;
  role: DeliveryRole;
  binding: CallerBindingView;
  channel: DeliveryChannel;
  outcome: "delivered" | "owner_run";
}

export interface DeliveryReceiptPending {
  readonly status: "pending";
  readonly fingerprint: string;
  readonly source: DeliverySourceLabel;
  readonly plan: DeliveryPlan;
}

export interface DeliveryReceiptRejected {
  readonly status: "rejected";
  readonly fingerprint: string;
  readonly source: DeliverySourceLabel;
  readonly outcome: DeliveryOutcome;
}

export type DeliveryReceipt = DeliveryReceiptPending | DeliveryReceiptRejected;

export interface DeliveryResult {
  outcome: DeliveryOutcome;
  fingerprint: string;
  source: DeliverySourceLabel;
  recipient?: RuntimeActorIdentity;
  role?: DeliveryRole;
  binding?: CallerBindingView;
  channel?: DeliveryChannel;
}

export interface DeliveryPayload {
  schema: typeof DELIVERY_SCHEMA;
  fingerprint: string;
  channel: DeliveryChannel;
  recipient: RuntimeActorIdentity;
  role: DeliveryRole;
  binding: CallerBindingView;
  target: DeliveryTarget;
  candidate: FeedbackBinding;
  feedback: FeedbackProjection;
  source: DeliverySourceLabel;
}

export interface DeliveryChannelPort {
  report(payload: DeliveryPayload): void | Promise<void>;
  nextTurn?: (payload: DeliveryPayload) => void | Promise<void>;
}

export interface DeliveryRouterOptions {
  callerSource?: CallerRecordSource;
  consentSource: DeliveryConsentSource;
  channels: DeliveryChannelPort;
  /** Defaults to `trusted_file_replay`: the repository has no CAS source. */
  sourceLabel?: DeliverySourceLabel;
}

export interface DeliveryCounts {
  forwardCalls: number;
  delivered: number;
  ownerRun: number;
  duplicateSuppressed: number;
  outcomes: Record<DeliveryOutcome, number>;
}

export function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

export function validIdentifier(value: unknown): value is string {
  return typeof value === "string" && value.length > 0 &&
    [...value].length <= 128 && !/[\u0000-\u001f\u007f]/.test(value);
}

function validOidOrNull(value: unknown): value is string | null {
  return value === null ||
    (typeof value === "string" && (value.length === 40 || value.length === 64) &&
      /^[0-9a-f]+$/.test(value));
}

export function validFeedbackBinding(value: unknown): value is FeedbackBinding {
  if (!isRecord(value)) return false;
  if (value.view !== "local" && value.view !== "base_head") return false;
  if (!validOidOrNull(value.base_oid) || !validOidOrNull(value.head_oid)) return false;
  return value.view === "base_head"
    ? typeof value.base_oid === "string" && typeof value.head_oid === "string"
    : value.base_oid === null && value.head_oid === null;
}

export function validIdentity(value: unknown): value is RuntimeActorIdentity {
  return isRecord(value) && validIdentifier(value.sessionId) &&
    validIdentifier(value.actorId) &&
    (value.actorKind === "main" || value.actorKind === "sub") &&
    validIdentifier(value.actorName) &&
    typeof value.depth === "number" && Number.isSafeInteger(value.depth) &&
    value.depth >= 0 &&
    (value.parentId === undefined || validIdentifier(value.parentId));
}

export function copyIdentity(
  identity: RuntimeActorIdentity,
): RuntimeActorIdentity {
  return {
    sessionId: identity.sessionId,
    actorId: identity.actorId,
    actorKind: identity.actorKind,
    actorName: identity.actorName,
    depth: identity.depth,
    ...(identity.parentId === undefined ? {} : { parentId: identity.parentId }),
  };
}

export function validTarget(value: unknown): value is DeliveryTarget {
  return isRecord(value) && validIdentifier(value.repoKey) &&
    validIdentifier(value.view) && validIdentifier(value.workId) &&
    validIdentifier(value.attemptId) &&
    (value.scopeRef === undefined || validIdentifier(value.scopeRef)) &&
    (value.candidateRef === undefined || validIdentifier(value.candidateRef));
}

function validFeedbackItem(value: unknown): boolean {
  if (!isRecord(value) || !isRecord(value.source) ||
    !isRecord(value.requested) || !Array.isArray(value.scope)) return false;
  if (
    typeof value.obligation_id !== "string" ||
    typeof value.action_id !== "string" ||
    typeof value.consumer !== "string" ||
    typeof value.consumer_needs_action !== "boolean" ||
    typeof value.reason !== "string" ||
    !value.scope.every((entry) => typeof entry === "string") ||
    typeof value.source.rule_id !== "string" ||
    typeof value.source.version !== "number" ||
    typeof value.source.locator !== "string" ||
    typeof value.requested.action !== "string" ||
    typeof value.requested.lane !== "string" ||
    typeof value.requested.required !== "boolean" ||
    typeof value.requested.class !== "string" ||
    typeof value.requested.obligation_state !== "string"
  ) return false;
  if (value.actual !== null && (!isRecord(value.actual) ||
    typeof value.actual.status !== "string" ||
    typeof value.actual.coverage !== "string" ||
    typeof value.actual.reason !== "string")) return false;
  if (value.gap !== null && (!isRecord(value.gap) ||
    typeof value.gap.reason_code !== "string" ||
    typeof value.gap.scope !== "string" ||
    typeof value.gap.next_step !== "string")) return false;
  if (value.origin !== null && typeof value.origin !== "string") return false;
  return value.next_step === null || typeof value.next_step === "string";
}

export function validFeedback(value: unknown): value is FeedbackProjection {
  if (!isRecord(value) || value.schema !== FEEDBACK_SCHEMA) return false;
  if (!validFeedbackBinding(value.binding)) return false;
  if (typeof value.consumer_needs_action !== "boolean") return false;
  if (!Array.isArray(value.items) || !Array.isArray(value.gaps)) return false;
  if (!value.items.every(validFeedbackItem)) return false;
  return value.gaps.every((gap) =>
    isRecord(gap) && typeof gap.reason_code === "string" &&
    typeof gap.scope === "string" && typeof gap.next_step === "string"
  );
}

export function copyFeedback(
  feedback: FeedbackProjection,
): FeedbackProjection {
  return JSON.parse(JSON.stringify(feedback)) as FeedbackProjection;
}

export function validNextTurn(value: unknown): boolean {
  return isRecord(value) &&
    (value.state === "ready" || value.state === "not_ready") &&
    typeof value.reason === "string";
}

export function samePlan(left: DeliveryPlan, right: DeliveryPlan): boolean {
  return left.fingerprint === right.fingerprint &&
    sameRuntimeIdentity(left.recipient, right.recipient) &&
    left.role === right.role && left.channel === right.channel &&
    left.outcome === right.outcome &&
    left.binding.recordId === right.binding.recordId &&
    left.binding.bindingId === right.binding.bindingId &&
    left.binding.revision === right.binding.revision &&
    left.binding.workId === right.binding.workId &&
    left.binding.attemptId === right.binding.attemptId &&
    left.binding.boundaryId === right.binding.boundaryId &&
    left.binding.scopeRef === right.binding.scopeRef &&
    left.binding.candidateRef === right.binding.candidateRef;
}

function identityKey(identity: RuntimeActorIdentity): string {
  return JSON.stringify([
    identity.sessionId, identity.actorId, identity.actorKind,
    identity.actorName, identity.depth, identity.parentId ?? null,
  ]);
}

/** Deterministic content fingerprint of a projected feedback delta. */
export function feedbackFingerprint(feedback: FeedbackProjection): string {
  const canonical = JSON.stringify([
    feedback.schema, feedback.binding.view, feedback.binding.base_oid,
    feedback.binding.head_oid, feedback.consumer_needs_action,
    feedback.items.map((item) => [
      item.obligation_id, item.action_id, item.consumer,
      item.consumer_needs_action, item.reason,
      [item.source.rule_id, item.source.version, item.source.locator],
      item.scope,
      [item.requested.action, item.requested.lane, item.requested.required,
        item.requested.class, item.requested.obligation_state],
      item.actual === null
        ? null
        : [item.actual.status, item.actual.coverage, item.actual.reason],
      item.origin,
      item.gap === null
        ? null
        : [item.gap.reason_code, item.gap.scope, item.gap.next_step],
      item.next_step,
    ]),
    feedback.gaps.map((gap) => [gap.reason_code, gap.scope, gap.next_step]),
  ]);
  return createHash("sha256").update(canonical, "utf8").digest("hex");
}

export function dedupeKey(plan: DeliveryPlan): string {
  return JSON.stringify([
    plan.fingerprint, identityKey(plan.recipient), plan.binding.attemptId,
  ]);
}

function grantCovers(
  grant: DeliveryConsentGrant,
  recipient: RuntimeActorIdentity,
  target: DeliveryTarget,
): boolean {
  if (!sameRuntimeIdentity(grant.recipient, recipient)) return false;
  if (grant.repoKey !== target.repoKey || grant.view !== target.view) return false;
  if (grant.scopeRef !== undefined &&
    (target.scopeRef === undefined || grant.scopeRef !== target.scopeRef)) return false;
  if (grant.candidateRef !== undefined &&
    (target.candidateRef === undefined ||
      grant.candidateRef !== target.candidateRef)) return false;
  return true;
}

/** Validates one untrusted consent record against the recipient and target. */
export function consentRecordCovers(
  record: unknown,
  recipient: RuntimeActorIdentity,
  target: DeliveryTarget,
): record is DeliveryConsentRecord {
  if (!isRecord(record) || !isRecord(record.grant)) return false;
  const grant = record.grant;
  if (!validIdentity(grant.recipient) || !validIdentifier(grant.repoKey) ||
    !validIdentifier(grant.view) ||
    (grant.channel !== "report" && grant.channel !== "next_turn") ||
    (record.state !== "active" && record.state !== "revoked")) return false;
  return grantCovers(grant as DeliveryConsentGrant, recipient, target);
}

export class DeliveryConsents implements DeliveryConsentSource {
  private readonly records = new Map<string, DeliveryConsentRecord>();

  grant(input: DeliveryConsentGrant): DeliveryConsentGrant {
    if (
      !isRecord(input) || !validIdentifier(input.consentId) ||
      !validIdentity(input.recipient) ||
      (input.channel !== "report" && input.channel !== "next_turn") ||
      !validIdentifier(input.repoKey) || !validIdentifier(input.view) ||
      (input.scopeRef !== undefined && !validIdentifier(input.scopeRef)) ||
      (input.candidateRef !== undefined && !validIdentifier(input.candidateRef))
    ) throw new Error("consent_invalid");
    if (this.records.has(input.consentId)) throw new Error("consent_conflict");
    const grant: DeliveryConsentGrant = {
      consentId: input.consentId,
      recipient: copyIdentity(input.recipient),
      channel: input.channel,
      repoKey: input.repoKey,
      view: input.view,
      ...(input.scopeRef === undefined ? {} : { scopeRef: input.scopeRef }),
      ...(input.candidateRef === undefined ? {} : { candidateRef: input.candidateRef }),
    };
    this.records.set(grant.consentId, { grant, state: "active" });
    return { ...grant, recipient: copyIdentity(grant.recipient) };
  }

  revoke(consentId: string): boolean {
    const record = this.records.get(consentId);
    if (!record) return false;
    record.state = "revoked";
    return true;
  }

  revokeRecipient(recipient: RuntimeActorIdentity): number {
    let count = 0;
    for (const record of this.records.values()) {
      if (record.state === "active" &&
        sameRuntimeIdentity(record.grant.recipient, recipient)) {
        record.state = "revoked";
        count += 1;
      }
    }
    return count;
  }

  readFor(recipient: RuntimeActorIdentity): readonly DeliveryConsentRecord[] {
    const result: DeliveryConsentRecord[] = [];
    for (const record of this.records.values()) {
      if (!sameRuntimeIdentity(record.grant.recipient, recipient)) continue;
      result.push({
        grant: { ...record.grant, recipient: copyIdentity(record.grant.recipient) },
        state: record.state,
      });
    }
    return result;
  }

  appliesTo(
    record: DeliveryConsentRecord,
    recipient: RuntimeActorIdentity,
    target: DeliveryTarget,
  ): boolean {
    if (!isRecord(record) || !isRecord(record.grant)) return false;
    const grant = record.grant;
    if (!validIdentity(grant.recipient) || !validIdentifier(grant.repoKey) ||
      !validIdentifier(grant.view) ||
      (grant.channel !== "report" && grant.channel !== "next_turn") ||
      (record.state !== "active" && record.state !== "revoked")) return false;
    return grantCovers(grant as DeliveryConsentGrant, recipient, target);
  }
}

export { CAPABILITY_VIEW };
export type { CallerBindingView };
