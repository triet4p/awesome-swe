import {
  CallerCorrelation,
  type CallerBindingView,
  type CallerRecordSource,
  type OmpIdentityContext,
  type RuntimeActorIdentity,
  readOmpSessionIdentity,
  sameRuntimeIdentity,
  toRuntimeActorIdentity,
} from "./correlation";
import {
  createDeliveryRouter,
  type DeliveryChannelPort,
  type DeliveryObservation,
  type DeliveryOutcome,
  type DeliveryPlan,
  type DeliveryRequest,
  type DeliveryRole,
  type DeliveryTarget,
  deliveryCapabilities,
} from "./delivery";
import {
  dedupeKey,
  feedbackFingerprint,
  samePlan,
  validFeedback,
  validFeedbackBinding,
  validIdentifier,
} from "./delivery-contract";
import {
  actorIdentityKey,
  DEFAULT_GUIDANCE_POLICY,
  GENERIC_GUIDANCE_TEXT,
  GUIDANCE_CUSTOM_TYPE,
  GUIDANCE_PREPARE_OUTCOMES,
  GUIDANCE_SCHEMA,
  liveSessionReady,
  renderScopedGuidance,
  reportId,
  selectGenericItems,
  selectScopedItems,
  type GuidanceChannelMessage,
  type GuidanceConfirmOutcome,
  type GuidanceConfirmation,
  type GuidanceCounts,
  type GuidanceDecision,
  type GuidanceHandle,
  type GuidanceInput,
  type GuidanceKind,
  type GuidanceNotPrepared,
  type GuidanceOptions,
  type GuidancePolicy,
  type GuidancePrepareOutcome,
  type GuidanceReport,
  type GuidanceTargetInput,
} from "./guidance-contract";
import { asRecord } from "./observation";
import type { OmpExtensionApi } from "./observer";
import type { SessionCapabilitySnapshot } from "./session";

export * from "./guidance-contract";

interface ScopedPending {
  kind: "scoped";
  key: string;
  fingerprint: string;
  recipient: RuntimeActorIdentity;
  plan: DeliveryPlan;
  request: DeliveryRequest;
  items: number;
}

interface GenericPending {
  kind: "generic";
  key: string;
  fingerprint: string;
  recipient: RuntimeActorIdentity;
  items: number;
}

type PendingGuidance = ScopedPending | GenericPending;

function readLiveBinding(
  source: CallerRecordSource | undefined,
  actor: RuntimeActorIdentity,
): { binding?: CallerBindingView; sourceUnavailable?: boolean } {
  if (!source) return {};
  let snapshot;
  try {
    snapshot = source.readFor(actor);
    if (
      !snapshot || !Array.isArray(snapshot.records) ||
      !Array.isArray(snapshot.observedIdentities)
    ) return { sourceUnavailable: true };
  } catch {
    return { sourceUnavailable: true };
  }
  const correlation = new CallerCorrelation();
  correlation.beginRead();
  for (const record of snapshot.records) {
    correlation.accept(record, actor, snapshot.observedIdentities);
  }
  const binding = correlation.activeBindingFor(actor);
  return binding === undefined ? {} : { binding };
}

function scopedTarget(
  snapshot: SessionCapabilitySnapshot,
  fields: GuidanceTargetInput,
): DeliveryTarget {
  return {
    repoKey: snapshot.repo_key ?? "",
    view: snapshot.view,
    workId: fields.workId,
    attemptId: fields.attemptId,
    ...(fields.scopeRef === undefined ? {} : { scopeRef: fields.scopeRef }),
    ...(fields.candidateRef === undefined
      ? {}
      : { candidateRef: fields.candidateRef }),
  };
}

function validTargetInput(
  target: GuidanceTargetInput | undefined,
): GuidanceTargetInput | undefined {
  if (!target || !validIdentifier(target.workId) ||
    !validIdentifier(target.attemptId)) return undefined;
  if (target.scopeRef !== undefined && !validIdentifier(target.scopeRef)) {
    return undefined;
  }
  if (
    target.candidateRef !== undefined && !validIdentifier(target.candidateRef)
  ) return undefined;
  return {
    workId: target.workId,
    attemptId: target.attemptId,
    ...(target.scopeRef === undefined ? {} : { scopeRef: target.scopeRef }),
    ...(target.candidateRef === undefined
      ? {}
      : { candidateRef: target.candidateRef }),
  };
}

export function createGuidanceInjector(
  options: GuidanceOptions,
): GuidanceHandle {
  const policy: GuidancePolicy = options.policy ?? DEFAULT_GUIDANCE_POLICY;
  const report = options.report ?? (() => {});
  const channels: DeliveryChannelPort = {
    report() {
      throw new Error("guidance_report_channel_not_used");
    },
  };
  const router = createDeliveryRouter({
    callerSource: options.callerSource,
    consentSource: options.consentSource,
    channels,
    sourceLabel: options.sourceLabel ?? "trusted_file_replay",
  });
  const delivered = new Set<string>();
  const pending = new Map<string, PendingGuidance>();
  const prepareOutcomes = Object.fromEntries(
    GUIDANCE_PREPARE_OUTCOMES.map((outcome) => [outcome, 0]),
  ) as Record<GuidancePrepareOutcome, number>;
  const confirmOutcomes: Record<GuidanceConfirmOutcome, number> = {
    delivered: 0,
    abandoned: 0,
    none: 0,
  };
  let prepares = 0;

  function emit(
    status: GuidanceReport["status"],
    outcome: GuidanceReport["outcome"],
    fields: {
      deliveryOutcome?: DeliveryOutcome;
      kind?: GuidanceKind;
      role?: DeliveryRole;
      recipient?: RuntimeActorIdentity;
      workId?: string;
      attemptId?: string;
      scopeRef?: string;
      candidateRef?: string;
      fingerprint?: string;
      itemCount?: number;
    } = {},
  ): void {
    const fieldsToReport = {
      status,
      outcome,
      delivery_outcome: fields.deliveryOutcome,
      kind: fields.kind,
      role: fields.role,
      session_id: reportId(fields.recipient?.sessionId),
      actor_id: reportId(fields.recipient?.actorId),
      work_id: reportId(fields.workId),
      attempt_id: reportId(fields.attemptId),
      scope_ref: reportId(fields.scopeRef),
      candidate_ref: reportId(fields.candidateRef),
      fingerprint: reportId(fields.fingerprint),
      item_count: fields.itemCount,
    };
    report({
      schema: GUIDANCE_SCHEMA,
      ...Object.fromEntries(
        Object.entries(fieldsToReport).filter(([, value]) => value !== undefined),
      ),
    } as GuidanceReport);
  }

  function notPrepared(
    outcome: GuidanceNotPrepared["outcome"],
    details: { key?: string; deliveryOutcome?: DeliveryOutcome } = {},
  ): GuidanceNotPrepared {
    prepareOutcomes[outcome] += 1;
    emit("suppressed", outcome, details);
    return { outcome, ...details };
  }

  function pendingReportFields(entry: PendingGuidance) {
    if (entry.kind === "scoped") {
      return {
        kind: entry.kind,
        role: entry.plan.role,
        recipient: entry.recipient,
        workId: entry.plan.binding.workId,
        attemptId: entry.plan.binding.attemptId,
        scopeRef: entry.plan.binding.scopeRef,
        candidateRef: entry.plan.binding.candidateRef,
        fingerprint: entry.fingerprint,
        itemCount: entry.items,
      };
    }
    return {
      kind: entry.kind,
      recipient: entry.recipient,
      fingerprint: entry.fingerprint,
      itemCount: entry.items,
    };
  }

  function dropPending(key: string | undefined): void {
    if (key === undefined) return;
    const entry = pending.get(key);
    if (!entry) return;
    pending.delete(key);
    confirmOutcomes.abandoned += 1;
    emit("abandoned", "abandoned", pendingReportFields(entry));
  }

  function discardPending(actor: RuntimeActorIdentity | undefined): void {
    if (actor) dropPending(actorIdentityKey(actor));
    else abandon();
  }

  function confirmFailure(
    entry: PendingGuidance,
    deliveryOutcome: DeliveryOutcome | undefined,
  ): GuidanceConfirmation {
    confirmOutcomes.abandoned += 1;
    emit("abandoned", "abandoned", {
      ...pendingReportFields(entry),
      deliveryOutcome,
    });
    return {
      outcome: "abandoned",
      key: entry.key,
      ...(deliveryOutcome === undefined ? {} : { deliveryOutcome }),
    };
  }

  function genericDecision(
    input: GuidanceInput,
    actor: RuntimeActorIdentity,
  ): GuidanceDecision {
    const currentKey = actorIdentityKey(actor);
    const matches = selectGenericItems(input.feedback, policy, actor.actorKind);
    if (matches.length === 0) {
      dropPending(currentKey);
      return notPrepared("no_applicable_condition");
    }
    const fingerprint = feedbackFingerprint(input.feedback);
    const key = JSON.stringify([fingerprint, currentKey, "unbound"]);
    if (delivered.has(key)) {
      dropPending(currentKey);
      return notPrepared("duplicate_suppressed", { key });
    }
    const previous = pending.get(currentKey);
    if (previous && (previous.key !== key || previous.kind !== "generic")) {
      dropPending(currentKey);
    }
    const entry: GenericPending = {
      kind: "generic",
      key,
      fingerprint,
      recipient: actor,
      items: matches.length,
    };
    pending.set(currentKey, entry);
    prepareOutcomes.prepared += 1;
    emit("prepared", "prepared", pendingReportFields(entry));
    return {
      outcome: "prepared",
      key,
      kind: "generic",
      fingerprint,
      recipient: actor,
      items: matches.length,
      message: {
        customType: GUIDANCE_CUSTOM_TYPE,
        content: GENERIC_GUIDANCE_TEXT,
        display: false,
        attribution: "agent",
      },
    };
  }

  function prepare(
    event: unknown,
    context: OmpIdentityContext,
  ): GuidanceDecision {
    prepares += 1;
    const record = asRecord(event);
    const reason = typeof record?.reason === "string" ? record.reason : undefined;
    const prompt = typeof record?.prompt === "string" ? record.prompt : "";
    const observed = readOmpSessionIdentity(context);
    const actor = observed ? toRuntimeActorIdentity(observed) : undefined;
    if (reason === "revive") {
      discardPending(actor);
      return notPrepared("revive_ignored");
    }
    if (prompt.trim().length === 0) {
      discardPending(actor);
      return notPrepared("empty_prompt_ignored");
    }
    if (!options.feedbackSource) {
      discardPending(actor);
      return notPrepared("no_input");
    }
    if (!actor) {
      abandon();
      return notPrepared("identity_unavailable");
    }
    const snapshot = options.capabilityState();
    if (!liveSessionReady(snapshot, actor.sessionId)) {
      dropPending(actorIdentityKey(actor));
      return notPrepared("session_unavailable");
    }
    let input: GuidanceInput | undefined;
    try {
      input = options.feedbackSource.readFor(actor);
    } catch {
      input = undefined;
    }
    if (
      !input || !validFeedback(input.feedback) ||
      !validFeedbackBinding(input.candidate)
    ) {
      dropPending(actorIdentityKey(actor));
      return notPrepared("no_input");
    }
    const bindingRead = readLiveBinding(options.callerSource, actor);
    if (bindingRead.sourceUnavailable) {
      dropPending(actorIdentityKey(actor));
      return notPrepared("t03_rejected", {
        deliveryOutcome: "source_unavailable",
      });
    }
    let targetFields: GuidanceTargetInput | undefined;
    if (bindingRead.binding) {
      targetFields = bindingRead.binding;
    } else if (input.target !== undefined) {
      targetFields = validTargetInput(input.target);
      if (!targetFields) {
        dropPending(actorIdentityKey(actor));
        return notPrepared("no_input");
      }
    } else {
      return genericDecision(input, actor);
    }
    const request: DeliveryRequest = {
      feedback: input.feedback,
      target: scopedTarget(snapshot, targetFields),
    };
    const observation: DeliveryObservation = {
      context,
      capabilities: deliveryCapabilities(snapshot),
      candidate: input.candidate,
    };
    const receipt = router.receive(request, observation);
    if (receipt.status !== "pending") {
      if (receipt.outcome === "binding_missing") {
        return genericDecision(input, actor);
      }
      dropPending(actorIdentityKey(actor));
      return notPrepared("t03_rejected", {
        deliveryOutcome: receipt.outcome,
        key: receipt.fingerprint,
      });
    }
    const plan = receipt.plan;
    const key = dedupeKey(plan);
    if (delivered.has(key)) {
      dropPending(actorIdentityKey(actor));
      return notPrepared("duplicate_suppressed", { key });
    }
    const items = selectScopedItems(
      input.feedback,
      policy,
      plan.role,
      actor.actorKind,
      plan.binding.scopeRef,
    );
    if (items.length === 0) {
      dropPending(actorIdentityKey(actor));
      return notPrepared("no_applicable_condition", { key });
    }
    const currentKey = actorIdentityKey(actor);
    const previous = pending.get(currentKey);
    if (
      previous &&
      (previous.key !== key || previous.kind !== "scoped" ||
        !samePlan(previous.plan, plan))
    ) dropPending(currentKey);
    const entry: ScopedPending = {
      kind: "scoped",
      key,
      fingerprint: plan.fingerprint,
      recipient: actor,
      plan,
      request,
      items: items.length,
    };
    pending.set(currentKey, entry);
    prepareOutcomes.prepared += 1;
    emit("prepared", "prepared", pendingReportFields(entry));
    return {
      outcome: "prepared",
      key,
      kind: "scoped",
      fingerprint: plan.fingerprint,
      recipient: actor,
      role: plan.role,
      binding: plan.binding,
      items: items.length,
      message: {
        customType: GUIDANCE_CUSTOM_TYPE,
        content: renderScopedGuidance(plan, input.feedback.binding, items),
        display: false,
        attribution: "agent",
      },
    };
  }

  function confirm(context: OmpIdentityContext): GuidanceConfirmation {
    const observed = readOmpSessionIdentity(context);
    const actor = observed ? toRuntimeActorIdentity(observed) : undefined;
    if (!actor) {
      confirmOutcomes.none += 1;
      return { outcome: "none" };
    }
    const currentKey = actorIdentityKey(actor);
    const entry = pending.get(currentKey);
    if (!entry) {
      confirmOutcomes.none += 1;
      return { outcome: "none" };
    }
    pending.delete(currentKey);
    if (!sameRuntimeIdentity(entry.recipient, actor)) {
      return confirmFailure(entry, undefined);
    }
    const snapshot = options.capabilityState();
    if (!liveSessionReady(snapshot, actor.sessionId)) {
      return confirmFailure(entry, "unavailable");
    }
    let input: GuidanceInput | undefined;
    try {
      input = options.feedbackSource?.readFor(actor);
    } catch {
      input = undefined;
    }
    if (
      !input || !validFeedback(input.feedback) ||
      !validFeedbackBinding(input.candidate)
    ) {
      return confirmFailure(entry, "stale");
    }
    if (feedbackFingerprint(input.feedback) !== entry.fingerprint) {
      return confirmFailure(entry, "stale");
    }
    if (entry.kind === "generic") {
      const bindingRead = readLiveBinding(options.callerSource, actor);
      if (bindingRead.sourceUnavailable) {
        return confirmFailure(entry, "source_unavailable");
      }
      if (bindingRead.binding || input.target !== undefined) {
        return confirmFailure(entry, "stale");
      }
      const matches = selectGenericItems(
        input.feedback,
        policy,
        actor.actorKind,
      );
      if (matches.length === 0) return confirmFailure(entry, "stale");
    } else {
      const observation: DeliveryObservation = {
        context,
        capabilities: deliveryCapabilities(snapshot),
        candidate: input.candidate,
      };
      const receipt = router.receive(entry.request, observation);
      if (receipt.status !== "pending") {
        return confirmFailure(entry, receipt.outcome);
      }
      if (
        !samePlan(entry.plan, receipt.plan) ||
        dedupeKey(receipt.plan) !== entry.key
      ) return confirmFailure(entry, "stale");
    }
    if (delivered.has(entry.key)) {
      confirmOutcomes.none += 1;
      return { outcome: "none", key: entry.key };
    }
    delivered.add(entry.key);
    confirmOutcomes.delivered += 1;
    emit("delivered", "delivered", pendingReportFields(entry));
    return { outcome: "delivered", key: entry.key };
  }

  function beforeAgentStart(
    event: unknown,
    context: OmpIdentityContext,
  ): { message: GuidanceChannelMessage } | undefined {
    const decision = prepare(event, context);
    return decision.outcome === "prepared"
      ? { message: decision.message }
      : undefined;
  }

  function abandon(): void {
    for (const key of [...pending.keys()]) dropPending(key);
  }

  function counts(): GuidanceCounts {
    return {
      prepares,
      prepared: prepareOutcomes.prepared,
      delivered: confirmOutcomes.delivered,
      abandoned: confirmOutcomes.abandoned,
      duplicateSuppressed: prepareOutcomes.duplicate_suppressed,
      ignored: prepareOutcomes.revive_ignored +
        prepareOutcomes.empty_prompt_ignored,
      noGuidance: prepareOutcomes.no_input +
        prepareOutcomes.no_applicable_condition +
        prepareOutcomes.session_unavailable +
        prepareOutcomes.identity_unavailable,
      rejected: prepareOutcomes.t03_rejected,
      prepareOutcomes: { ...prepareOutcomes },
      confirmOutcomes: { ...confirmOutcomes },
    };
  }

  return {
    prepare,
    confirm,
    beforeAgentStart,
    abandon,
    counts,
    deliveredKeys: () => [...delivered],
    pendingKeys: () => [...pending.keys()],
  };
}

export function registerOmpGuidance(
  api: OmpExtensionApi,
  options: GuidanceOptions,
): GuidanceHandle {
  const handle = createGuidanceInjector(options);
  api.on("before_agent_start", (event, context) =>
    handle.beforeAgentStart(event, context));
  api.on("turn_start", (_event, context) => {
    handle.confirm(context);
  });
  const abandon = () => handle.abandon();
  api.on("session_start", abandon);
  api.on("session_switch", abandon);
  api.on("session_stop", abandon);
  api.on("session_shutdown", abandon);
  return handle;
}
