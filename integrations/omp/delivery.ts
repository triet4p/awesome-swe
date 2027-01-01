import {
  CallerCorrelation,
  type CallerAssignmentRecord,
  type CallerBindingRecord,
  type CallerBindingView,
  type CallerRecordDisposition,
  type CallerRecordSnapshot,
  type RuntimeActorIdentity,
  readOmpSessionIdentity,
  sameRuntimeIdentity,
  toRuntimeActorIdentity,
} from "./correlation";
import {
  CAPABILITY_VIEW,
  consentRecordCovers,
  copyFeedback,
  copyIdentity,
  DELIVERY_OUTCOMES,
  DELIVERY_SCHEMA,
  dedupeKey,
  feedbackFingerprint,
  type DeliveryCapabilities,
  type DeliveryChannel,
  type DeliveryChannelPort,
  type DeliveryConsentRecord,
  type DeliveryConsentSource,
  type DeliveryCounts,
  type DeliveryObservation,
  type DeliveryOutcome,
  type DeliveryPayload,
  type DeliveryPlan,
  type DeliveryReceipt,
  type DeliveryReceiptPending,
  type DeliveryReceiptRejected,
  type DeliveryRequest,
  type DeliveryResult,
  type DeliveryRole,
  type DeliveryRouterOptions,
  type DeliverySourceLabel,
  type DeliveryTarget,
  isRecord,
  samePlan,
  validFeedback,
  validFeedbackBinding,
  validIdentifier,
  validIdentity,
  validNextTurn,
  validTarget,
} from "./delivery-contract";
import { sameFeedbackBinding } from "./feedback";

export {
  DELIVERY_SCHEMA,
  DeliveryConsents,
  deliveryCapabilities,
  feedbackFingerprint,
} from "./delivery-contract";
export type {
  DeliveryCapabilities,
  DeliveryChannel,
  DeliveryChannelPort,
  DeliveryConsentGrant,
  DeliveryConsentRecord,
  DeliveryConsentSource,
  DeliveryCounts,
  DeliveryObservation,
  DeliveryOutcome,
  DeliveryPayload,
  DeliveryPlan,
  DeliveryReceipt,
  DeliveryReceiptPending,
  DeliveryReceiptRejected,
  DeliveryRequest,
  DeliveryResult,
  DeliveryRole,
  DeliveryRouterOptions,
  DeliverySourceLabel,
  DeliveryTarget,
} from "./delivery-contract";

interface BindingReadEntry {
  record: CallerBindingRecord;
  disposition: CallerRecordDisposition;
}

interface BindingRead {
  snapshot: CallerRecordSnapshot;
  entries: readonly BindingReadEntry[];
  active: CallerBindingView | undefined;
  state(bindingId: string): "assigned" | "handed_off" | undefined;
}

interface StoredReceipt {
  request: DeliveryRequest;
  plan: DeliveryPlan | undefined;
  rejectedOutcome: DeliveryOutcome | undefined;
}

type Evaluation =
  | { ok: true; plan: DeliveryPlan }
  | { ok: false; outcome: DeliveryOutcome };

type ChannelChoice =
  | { ok: true; channel: DeliveryChannel }
  | { ok: false; outcome: DeliveryOutcome };

function asAssignment(value: unknown): CallerAssignmentRecord | undefined {
  if (!isRecord(value) || value.type !== "assignment") return undefined;
  if (
    !validIdentifier(value.recordId) || !validIdentifier(value.bindingId) ||
    !validIdentifier(value.workId) || !validIdentifier(value.attemptId) ||
    !validIdentifier(value.boundaryId) ||
    typeof value.sequence !== "number" || !Number.isSafeInteger(value.sequence) ||
    value.sequence <= 0 ||
    typeof value.revision !== "number" || !Number.isSafeInteger(value.revision) ||
    value.revision <= 0 ||
    !validIdentity(value.caller) || !validIdentity(value.actor) ||
    (value.scopeRef !== undefined && !validIdentifier(value.scopeRef)) ||
    (value.candidateRef !== undefined && !validIdentifier(value.candidateRef))
  ) return undefined;
  return value as unknown as CallerAssignmentRecord;
}

function pendingHandoffApplies(
  assignment: CallerAssignmentRecord,
  pending: Record<string, unknown>,
): boolean {
  if (pending.type !== "handoff") return false;
  if (!validIdentity(pending.caller) || !validIdentity(pending.actor)) return false;
  if (
    pending.bindingId !== assignment.bindingId ||
    pending.revision !== assignment.revision ||
    pending.workId !== assignment.workId ||
    pending.attemptId !== assignment.attemptId ||
    pending.boundaryId !== assignment.boundaryId ||
    !sameRuntimeIdentity(pending.caller, assignment.caller) ||
    !sameRuntimeIdentity(pending.actor, assignment.actor)
  ) return false;
  if (pending.scopeRef !== undefined &&
    pending.scopeRef !== assignment.scopeRef) return false;
  if (pending.candidateRef !== undefined &&
    pending.candidateRef !== assignment.candidateRef) return false;
  return typeof pending.sequence === "number" &&
    typeof assignment.sequence === "number" &&
    pending.sequence > assignment.sequence;
}

function viewOf(record: CallerAssignmentRecord): CallerBindingView {
  return {
    recordId: record.recordId,
    bindingId: record.bindingId,
    revision: record.revision,
    workId: record.workId,
    attemptId: record.attemptId,
    boundaryId: record.boundaryId,
    ...(record.scopeRef === undefined ? {} : { scopeRef: record.scopeRef }),
    ...(record.candidateRef === undefined
      ? {}
      : { candidateRef: record.candidateRef }),
  };
}

function refsMatchTarget(
  binding: CallerBindingView,
  target: DeliveryTarget,
): boolean {
  return (target.scopeRef === undefined || binding.scopeRef === target.scopeRef) &&
    (target.candidateRef === undefined ||
      binding.candidateRef === target.candidateRef);
}

function recordMatchesTarget(
  record: CallerAssignmentRecord,
  target: DeliveryTarget,
): boolean {
  return record.workId === target.workId &&
    record.attemptId === target.attemptId &&
    (target.scopeRef === undefined || record.scopeRef === target.scopeRef) &&
    (target.candidateRef === undefined ||
      record.candidateRef === target.candidateRef);
}

function recordMatchesShared(
  record: CallerAssignmentRecord,
  target: DeliveryTarget,
): boolean {
  return target.candidateRef !== undefined &&
    record.candidateRef === target.candidateRef &&
    (target.scopeRef === undefined || record.scopeRef === target.scopeRef);
}

function bindingMatchesShared(
  binding: CallerBindingView,
  target: DeliveryTarget,
): boolean {
  return target.candidateRef !== undefined &&
    binding.candidateRef === target.candidateRef &&
    (target.scopeRef === undefined || binding.scopeRef === target.scopeRef);
}

function hasIdentityDrift(
  records: readonly unknown[],
  actor: RuntimeActorIdentity,
): boolean {
  for (const record of records) {
    if (!isRecord(record)) continue;
    for (const field of [record.actor, record.caller]) {
      if (isRecord(field) && field.actorId === actor.actorId &&
        validIdentity(field) && !sameRuntimeIdentity(field, actor)) return true;
    }
  }
  return false;
}

function pickOwnerRecord(
  records: readonly CallerAssignmentRecord[],
  target: DeliveryTarget,
): CallerAssignmentRecord {
  return [...records].sort((left, right) => {
    const leftTarget = recordMatchesTarget(left, target) ? 1 : 0;
    const rightTarget = recordMatchesTarget(right, target) ? 1 : 0;
    if (leftTarget !== rightTarget) return rightTarget - leftTarget;
    if (left.revision !== right.revision) return right.revision - left.revision;
    return left.bindingId < right.bindingId ? -1
      : left.bindingId > right.bindingId ? 1 : 0;
  })[0];
}

export class DeliveryRouter {
  private readonly source: DeliveryRouterOptions["callerSource"];
  private readonly consentSource: DeliveryConsentSource;
  private readonly channels: DeliveryChannelPort;
  private readonly sourceLabel: DeliverySourceLabel;
  private readonly correlation = new CallerCorrelation();
  private readonly appliedHandoffs = new Set<string>();
  private readonly receipts = new WeakMap<DeliveryReceipt, StoredReceipt>();
  private readonly delivered = new Set<string>();
  private readonly inflight = new Map<string, Promise<void>>();
  private readonly outcomes = Object.fromEntries(
    DELIVERY_OUTCOMES.map((outcome) => [outcome, 0]),
  ) as Record<DeliveryOutcome, number>;
  private forwardCalls = 0;

  constructor(options: DeliveryRouterOptions) {
    if (!isRecord(options)) throw new Error("delivery_options_invalid");
    this.source = options.callerSource;
    this.consentSource = options.consentSource;
    this.channels = options.channels;
    this.sourceLabel = options.sourceLabel ?? "trusted_file_replay";
    if (this.sourceLabel !== "trusted_file_replay" && this.sourceLabel !== "cas") {
      throw new Error("delivery_source_label_invalid");
    }
  }

  /**
   * Validate a delta against the current observation and reserve nothing.
   * Receipt never delivers, never marks a dedupe key, and never mutates bindings.
   */
  receive(
    request: DeliveryRequest,
    observation: DeliveryObservation,
  ): DeliveryReceipt {
    const normalized = this.normalizeRequest(request);
    if (!normalized) {
      const receipt: DeliveryReceiptRejected = {
        status: "rejected",
        fingerprint: "",
        source: this.sourceLabel,
        outcome: "invalid_request",
      };
      this.receipts.set(receipt, {
        request: request as DeliveryRequest,
        plan: undefined,
        rejectedOutcome: "invalid_request",
      });
      return receipt;
    }
    const fingerprint = feedbackFingerprint(normalized.feedback);
    const evaluation = this.evaluate(normalized, observation);
    if (!evaluation.ok) {
      const receipt: DeliveryReceiptRejected = {
        status: "rejected",
        fingerprint,
        source: this.sourceLabel,
        outcome: evaluation.outcome,
      };
      this.receipts.set(receipt, {
        request: normalized,
        plan: undefined,
        rejectedOutcome: evaluation.outcome,
      });
      return receipt;
    }
    const receipt: DeliveryReceiptPending = {
      status: "pending",
      fingerprint,
      source: this.sourceLabel,
      plan: evaluation.plan,
    };
    this.receipts.set(receipt, {
      request: normalized,
      plan: evaluation.plan,
      rejectedOutcome: undefined,
    });
    return receipt;
  }

  /**
   * Revalidate identity, binding, candidate, consent, and channel from fresh
   * observations, then send only if the plan is unchanged and new to the
   * fingerprint + recipient + attempt key.
   */
  async forward(
    receipt: DeliveryReceipt,
    observation: DeliveryObservation,
  ): Promise<DeliveryResult> {
    this.forwardCalls += 1;
    const stored = this.receipts.get(receipt);
    if (!stored) {
      return this.finish({
        outcome: "invalid_request",
        fingerprint: "",
        source: this.sourceLabel,
      });
    }
    if (stored.rejectedOutcome !== undefined) {
      return this.finish({
        outcome: stored.rejectedOutcome,
        fingerprint: receipt.fingerprint,
        source: this.sourceLabel,
      });
    }
    const receiptPlan = stored.plan;
    if (!receiptPlan) {
      return this.finish({
        outcome: "invalid_request",
        fingerprint: receipt.fingerprint,
        source: this.sourceLabel,
      });
    }
    const evaluation = this.evaluate(stored.request, observation);
    if (!evaluation.ok) {
      return this.finish({
        outcome: evaluation.outcome,
        fingerprint: receiptPlan.fingerprint,
        source: this.sourceLabel,
      });
    }
    const plan = evaluation.plan;
    const meta = {
      fingerprint: plan.fingerprint,
      source: this.sourceLabel,
      recipient: plan.recipient,
      role: plan.role,
      binding: plan.binding,
      channel: plan.channel,
    };
    if (!samePlan(receiptPlan, plan)) {
      return this.finish({ outcome: "stale", ...meta });
    }
    const key = dedupeKey(plan);
    const queued = this.inflight.get(key) ?? Promise.resolve();
    const { promise: gate, resolve: release } = Promise.withResolvers<void>();
    const tail = queued.then(() => gate, () => gate);
    this.inflight.set(key, tail);
    await queued.catch(() => undefined);
    try {
      if (this.delivered.has(key)) {
        return this.finish({ outcome: "duplicate_suppressed", ...meta });
      }
      const payload: DeliveryPayload = {
        schema: DELIVERY_SCHEMA,
        fingerprint: plan.fingerprint,
        channel: plan.channel,
        recipient: copyIdentity(plan.recipient),
        role: plan.role,
        binding: plan.binding,
        target: { ...stored.request.target },
        candidate: { ...stored.request.feedback.binding },
        feedback: copyFeedback(stored.request.feedback),
        source: this.sourceLabel,
      };
      const send = plan.channel === "next_turn"
        ? this.channels.nextTurn
        : this.channels.report;
      if (typeof send !== "function") {
        return this.finish({ outcome: "channel_unavailable", ...meta });
      }
      try {
        await send.call(this.channels, payload);
      } catch {
        return this.finish({ outcome: "channel_failed", ...meta });
      }
      this.delivered.add(key);
      return this.finish({ outcome: plan.outcome, ...meta });
    } finally {
      release();
      if (this.inflight.get(key) === tail) this.inflight.delete(key);
    }
  }

  counts(): DeliveryCounts {
    return {
      forwardCalls: this.forwardCalls,
      delivered: this.outcomes.delivered,
      ownerRun: this.outcomes.owner_run,
      duplicateSuppressed: this.outcomes.duplicate_suppressed,
      outcomes: { ...this.outcomes },
    };
  }

  private finish(result: DeliveryResult): DeliveryResult {
    this.outcomes[result.outcome] += 1;
    return result;
  }

  private normalizeRequest(request: DeliveryRequest): DeliveryRequest | undefined {
    if (!isRecord(request)) return undefined;
    if (!validFeedback(request.feedback) || !validTarget(request.target)) {
      return undefined;
    }
    return {
      feedback: copyFeedback(request.feedback),
      target: { ...request.target },
    };
  }

  private readBindings(
    actor: RuntimeActorIdentity,
  ): BindingRead | { failure: DeliveryOutcome } {
    if (!this.source) return { failure: "binding_missing" };
    let snapshot: CallerRecordSnapshot;
    try {
      snapshot = this.source.readFor(actor);
      if (!snapshot || !Array.isArray(snapshot.records) ||
        !Array.isArray(snapshot.observedIdentities)) {
        return { failure: "source_unavailable" };
      }
    } catch {
      return { failure: "source_unavailable" };
    }
    this.correlation.beginRead();
    const entries: BindingReadEntry[] = [];
    for (const record of snapshot.records) {
      const disposition = this.correlation.accept(
        record,
        actor,
        snapshot.observedIdentities,
      );
      entries.push({ record, disposition });
      if (disposition === "applied" && isRecord(record) &&
        record.type === "handoff" && validIdentifier(record.bindingId)) {
        this.appliedHandoffs.add(record.bindingId);
      }
    }
    for (let index = 0; index < entries.length; index += 1) {
      const entry = entries[index];
      if (entry.disposition !== "applied") continue;
      const assignment = asAssignment(entry.record);
      if (!assignment) continue;
      for (let earlier = 0; earlier < index; earlier += 1) {
        const prior = entries[earlier];
        if (prior.disposition !== "pending" || !isRecord(prior.record)) continue;
        if (pendingHandoffApplies(assignment, prior.record)) {
          this.appliedHandoffs.add(assignment.bindingId);
        }
      }
    }
    return {
      snapshot,
      entries,
      active: this.correlation.activeBindingFor(actor),
      state: (bindingId) => this.correlation.bindingState(bindingId),
    };
  }

  private selectChannel(
    actor: RuntimeActorIdentity,
    target: DeliveryTarget,
    capabilities: DeliveryCapabilities,
  ): ChannelChoice {
    let records: readonly DeliveryConsentRecord[];
    try {
      records = this.consentSource.readFor(actor);
      if (!Array.isArray(records)) return { ok: false, outcome: "source_unavailable" };
    } catch {
      return { ok: false, outcome: "source_unavailable" };
    }
    const applicable = records.filter((record) =>
      consentRecordCovers(record, actor, target)
    );
    const active = applicable.filter((record) => record.state === "active");
    const revoked = applicable.filter((record) => record.state === "revoked");
    const proven = validNextTurn(capabilities.nextTurn) &&
      capabilities.nextTurn.state === "ready" &&
      capabilities.nextTurn.reason === "ready";
    if (proven && typeof this.channels.nextTurn === "function" &&
      active.some((record) => record.grant.channel === "next_turn")) {
      return { ok: true, channel: "next_turn" };
    }
    if (typeof this.channels.report === "function" &&
      active.some((record) => record.grant.channel === "report")) {
      return { ok: true, channel: "report" };
    }
    if (active.some((record) => record.grant.channel === "next_turn")) {
      return {
        ok: false,
        outcome: proven ? "channel_unavailable" : "channel_unverified",
      };
    }
    if (revoked.length > 0) return { ok: false, outcome: "revoked" };
    return { ok: false, outcome: "consent_missing" };
  }

  private isClosed(read: BindingRead, record: CallerAssignmentRecord): boolean {
    if (this.appliedHandoffs.has(record.bindingId)) return true;
    return read.state(record.bindingId) === "handed_off";
  }

  private assignmentStatus(
    read: BindingRead,
    record: CallerAssignmentRecord,
    allAssignments: readonly CallerAssignmentRecord[],
  ): "active" | "closed" | "stale" {
    const superseded = allAssignments.some((other) =>
      other.workId === record.workId && other.revision > record.revision
    );
    if (superseded) return "stale";
    if (this.isClosed(read, record)) return "closed";
    return read.state(record.bindingId) === "assigned" ? "active" : "stale";
  }

  private evaluate(
    request: DeliveryRequest,
    observation: DeliveryObservation,
  ): Evaluation {
    const fail = (outcome: DeliveryOutcome): Evaluation => ({ ok: false, outcome });
    if (!isRecord(observation)) return fail("invalid_request");
    const capabilities = observation.capabilities;
    if (
      !isRecord(capabilities) || !validFeedbackBinding(observation.candidate) ||
      typeof capabilities.view !== "string" ||
      !validNextTurn(capabilities.nextTurn) ||
      (capabilities.repoKey !== undefined && !validIdentifier(capabilities.repoKey)) ||
      (capabilities.sessionId !== undefined &&
        !validIdentifier(capabilities.sessionId)) ||
      (capabilities.installed !== undefined && capabilities.installed !== "present" &&
        capabilities.installed !== "absent" && capabilities.installed !== "unknown") ||
      (capabilities.loaded !== undefined && capabilities.loaded !== "loaded" &&
        capabilities.loaded !== "not_loaded")
    ) return fail("invalid_request");
    if (!sameFeedbackBinding(request.feedback.binding, observation.candidate)) {
      return fail("candidate_mismatch");
    }
    const observed = readOmpSessionIdentity(observation.context);
    if (!observed) return fail("identity_unavailable");
    const actor = toRuntimeActorIdentity(observed);
    if (!actor) return fail("identity_unavailable");
    if (!validIdentifier(capabilities.repoKey)) return fail("unavailable");
    if (!validIdentifier(capabilities.sessionId)) return fail("unavailable");
    if (capabilities.installed === "absent") return fail("unavailable");
    if (capabilities.loaded === "not_loaded") return fail("unavailable");
    if (capabilities.sessionId !== actor.sessionId) return fail("stale");
    if (request.target.repoKey !== capabilities.repoKey) return fail("repo_mismatch");
    if (request.target.view !== CAPABILITY_VIEW ||
      capabilities.view !== CAPABILITY_VIEW) return fail("view_mismatch");

    const read = this.readBindings(actor);
    if ("failure" in read) return fail(read.failure);
    const trusted = read.snapshot.observedIdentities.some((identity) =>
      validIdentity(identity) && sameRuntimeIdentity(identity, actor)
    );
    if (!trusted || hasIdentityDrift(read.snapshot.records, actor)) {
      return fail("identity_mismatch");
    }

    const allAssignments: CallerAssignmentRecord[] = [];
    for (const value of read.snapshot.records) {
      const assignment = asAssignment(value);
      if (assignment) allAssignments.push(assignment);
    }
    const fingerprint = feedbackFingerprint(request.feedback);
    const target = request.target;
    const attemptAssignments = allAssignments.filter((record) =>
      record.workId === target.workId && record.attemptId === target.attemptId
    );
    const attemptSuperseded = attemptAssignments.length > 0 &&
      attemptAssignments.every((record) =>
        allAssignments.some((other) =>
          other.workId === record.workId && other.revision > record.revision
        )
      );
    if (attemptSuperseded) return fail("stale");

    if (read.active) {
      const binding = read.active;
      const record = allAssignments.find((value) =>
        value.bindingId === binding.bindingId && value.recordId === binding.recordId
      );
      if (!record) return fail("binding_missing");
      let role: DeliveryRole;
      let planned: "delivered" | "owner_run";
      if (binding.workId === target.workId) {
        if (binding.attemptId !== target.attemptId) return fail("stale");
        if (!refsMatchTarget(binding, target)) return fail("candidate_mismatch");
        role = "actor";
        planned = "delivered";
      } else if (bindingMatchesShared(binding, target)) {
        const targetAssignments = allAssignments.filter((record) =>
          recordMatchesTarget(record, target)
        );
        const sharedAssignments = allAssignments.filter((record) =>
          recordMatchesShared(record, target)
        );
        const basis = targetAssignments.length > 0
          ? targetAssignments
          : sharedAssignments;
        const ownerRecords = basis.filter((record) =>
          sameRuntimeIdentity(record.caller, actor)
        );
        if (ownerRecords.length === 0) return fail("binding_missing");
        if (targetAssignments.length > 0 && targetAssignments.every((record) =>
          this.assignmentStatus(read, record, allAssignments) === "stale"
        )) {
          return fail("stale");
        }
        if (targetAssignments.length === 0 && sharedAssignments.length > 0 &&
          sharedAssignments.every((record) =>
            this.assignmentStatus(read, record, allAssignments) === "stale"
          )) {
          return fail("stale");
        }
        role = "owner";
        planned = "owner_run";
      } else {
        return fail("binding_mismatch");
      }
      const channel = this.selectChannel(actor, target, capabilities);
      if (!channel.ok) return fail(channel.outcome);
      return {
        ok: true,
        plan: {
          fingerprint,
          recipient: copyIdentity(actor),
          role,
          binding,
          channel: channel.channel,
          outcome: planned,
        },
      };
    }

    const actorAssignments = allAssignments.filter((record) =>
      sameRuntimeIdentity(record.actor, actor)
    );
    const actorRelevant = actorAssignments.filter((record) =>
      recordMatchesTarget(record, target) || recordMatchesShared(record, target)
    );
    if (actorRelevant.length > 0) {
      if (actorRelevant.some((record) =>
        this.assignmentStatus(read, record, allAssignments) === "closed"
      )) {
        return fail("closed");
      }
      return fail("stale");
    }
    if (actorAssignments.some((record) =>
      record.workId === target.workId && record.attemptId === target.attemptId
    )) {
      return fail("candidate_mismatch");
    }
    if (actorAssignments.some((record) =>
      this.assignmentStatus(read, record, allAssignments) === "closed"
    )) {
      return fail("closed");
    }
    if (actorAssignments.some((record) => record.workId === target.workId)) {
      return fail("stale");
    }

    const targetAssignments = allAssignments.filter((record) =>
      recordMatchesTarget(record, target)
    );
    const sharedAssignments = allAssignments.filter((record) =>
      recordMatchesShared(record, target)
    );
    const basis = targetAssignments.length > 0 ? targetAssignments : sharedAssignments;
    const ownerRecords = basis.filter((record) =>
      sameRuntimeIdentity(record.caller, actor)
    );
    if (ownerRecords.length > 0) {
      if (targetAssignments.length > 0 && targetAssignments.every((record) =>
        this.assignmentStatus(read, record, allAssignments) === "stale")) {
        return fail("stale");
      }
      if (targetAssignments.length === 0 && sharedAssignments.length > 0 &&
        sharedAssignments.every((record) =>
          this.assignmentStatus(read, record, allAssignments) === "stale")) {
        return fail("stale");
      }
      const record = pickOwnerRecord(ownerRecords, target);
      const channel = this.selectChannel(actor, target, capabilities);
      if (!channel.ok) return fail(channel.outcome);
      return {
        ok: true,
        plan: {
          fingerprint,
          recipient: copyIdentity(actor),
          role: "owner",
          binding: viewOf(record),
          channel: channel.channel,
          outcome: "owner_run",
        },
      };
    }
    if (basis.length === 0 && allAssignments.some((record) =>
      record.workId === target.workId && record.attemptId === target.attemptId &&
      sameRuntimeIdentity(record.caller, actor)
    )) {
      return fail("candidate_mismatch");
    }
    return fail("binding_missing");
  }
}

export function createDeliveryRouter(
  options: DeliveryRouterOptions,
): DeliveryRouter {
  return new DeliveryRouter(options);
}
