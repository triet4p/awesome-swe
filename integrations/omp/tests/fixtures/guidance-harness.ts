import type {
  CallerBindingRecord,
  CallerRecordSource,
  RuntimeActorIdentity,
} from "../../correlation";
import {
  DeliveryConsents,
  type DeliveryConsentGrant,
} from "../../delivery";
import {
  FEEDBACK_SCHEMA,
  type FeedbackBinding,
  type FeedbackItem,
  type FeedbackProjection,
  type FeedbackRequested,
} from "../../feedback";
import {
  createGuidanceInjector,
  type GuidanceHandle,
  type GuidanceInput,
  type GuidanceOptions,
  type GuidancePolicy,
  type GuidanceReport,
  type GuidanceSource,
} from "../../guidance";
import type {
  CapabilityReadiness,
  SessionCapabilitySnapshot,
} from "../../session";
import {
  CANDIDATE,
  grantReport,
  main,
  makeAssignment,
  memorySource,
  REPO,
  VIEW,
  workerA,
  workerB,
} from "./delivery-harness";

export { CANDIDATE, main, workerA, workerB };

const READY: CapabilityReadiness = { state: "ready", reason: "ready" };
const NOT_READY: CapabilityReadiness = {
  state: "not_ready",
  reason: "unused",
};

export function snapshotFor(
  identity: RuntimeActorIdentity,
  overrides: Partial<SessionCapabilitySnapshot> = {},
): SessionCapabilitySnapshot {
  return {
    installed: "unknown",
    loaded: "loaded",
    handshake: "compatible",
    repo_key: REPO,
    session_id: identity.sessionId,
    view: VIEW,
    capabilities: {
      observer_batch: READY,
      planner: NOT_READY,
      prepare: READY,
      identity: READY,
      ui_status: NOT_READY,
      ui_notify: NOT_READY,
      command: READY,
      next_turn: {
        state: "not_ready",
        reason: "next_turn_semantics_unverified",
      },
      stop: READY,
      shutdown: READY,
      rpc: READY,
    },
    ...overrides,
  };
}

export function requested(
  overrides: Partial<FeedbackRequested> = {},
): FeedbackRequested {
  return {
    action: "guide",
    lane: "delegated",
    required: false,
    class: "advisory",
    obligation_state: "selected",
    ...overrides,
  };
}

export function guidanceItem(
  marker: string,
  overrides: Partial<FeedbackItem> = {},
): FeedbackItem {
  return {
    obligation_id: `OB-${marker}`,
    action_id: `ACT-${marker}`,
    consumer: `consumer-${marker}`,
    consumer_needs_action: true,
    reason: "advisory_guidance",
    source: {
      rule_id: `DEP-${marker}`,
      version: 1,
      locator: `rules/${marker.toLowerCase()}.toml`,
    },
    scope: [`scope-${marker.toLowerCase()}/src/file.ts`],
    requested: requested(),
    actual: null,
    origin: null,
    gap: null,
    next_step: "review_guidance",
    ...overrides,
  };
}

export function guidanceFeedback(
  items: readonly FeedbackItem[],
  binding: FeedbackBinding = CANDIDATE,
): FeedbackProjection {
  return {
    schema: FEEDBACK_SCHEMA,
    binding: { ...binding },
    consumer_needs_action: items.some((item) => item.consumer_needs_action),
    items: [...items],
    gaps: [],
  };
}

export function assignmentFor(
  actor: RuntimeActorIdentity,
  marker: string,
  options: {
    workId?: string;
    attemptId?: string;
    scopeRef?: string;
    candidateRef?: string;
  } = {},
) {
  return makeAssignment({
    recordId: `record-${marker}`,
    sequence: 1,
    bindingId: `bind-${marker}`,
    revision: 1,
    workId: options.workId ?? `work-${marker}`,
    attemptId: options.attemptId ?? `attempt-${marker}`,
    actor,
    scopeRef: options.scopeRef ?? `scope-${marker}`,
    candidateRef: options.candidateRef ?? `candidate-${marker}`,
  });
}

export function sourceWith(
  actor: RuntimeActorIdentity,
  records: readonly CallerBindingRecord[],
) {
  return memorySource(records, [main, actor]);
}

export function grantFor(
  consents: DeliveryConsents,
  consentId: string,
  recipient: RuntimeActorIdentity,
  extra: Partial<DeliveryConsentGrant> = {},
) {
  return grantReport(consents, consentId, recipient, extra);
}

export function mutableGuidanceSource(
  initial: GuidanceInput | undefined,
): GuidanceSource & { set(input: GuidanceInput | undefined): void } {
  let current = initial;
  return {
    readFor: () => current,
    set(input) {
      current = input;
    },
  };
}

export function guidanceSetup(options: {
  actor?: RuntimeActorIdentity;
  assignment?: ReturnType<typeof assignmentFor>;
  records?: readonly CallerBindingRecord[];
  consents?: DeliveryConsents;
  input?: GuidanceInput;
  source?: CallerRecordSource;
  guidanceSource?: GuidanceSource;
  snapshot?: SessionCapabilitySnapshot;
  policy?: GuidancePolicy;
  useCallerSource?: boolean;
} = {}) {
  const actor = options.actor ?? workerA;
  const assignment = options.assignment ??
    assignmentFor(actor, "a", {
      workId: "work-a",
      attemptId: "attempt-a",
      scopeRef: "scope-a",
      candidateRef: "candidate-a",
    });
  const records = options.records ?? [assignment];
  const source = options.source ?? sourceWith(actor, records).source;
  const consents = options.consents ?? new DeliveryConsents();
  if (options.consents === undefined) {
    grantFor(consents, "consent-a", actor);
  }
  const feedbackSource = options.guidanceSource ??
    mutableGuidanceSource(options.input);
  const snapshotHolder = {
    current: options.snapshot ?? snapshotFor(actor),
  };
  const reports: GuidanceReport[] = [];
  const injectorOptions: GuidanceOptions = {
    ...(options.useCallerSource === false ? {} : { callerSource: source }),
    consentSource: consents,
    feedbackSource,
    capabilityState: () => snapshotHolder.current,
    ...(options.policy === undefined ? {} : { policy: options.policy }),
    report: (record) => reports.push(record),
  };
  const injector: GuidanceHandle = createGuidanceInjector(injectorOptions);
  return {
    actor,
    assignment,
    source,
    consents,
    feedbackSource,
    snapshotHolder,
    reports,
    injector,
  };
}
