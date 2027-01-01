import { mkdirSync, mkdtempSync, rmSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import {
  sameRuntimeIdentity,
  type CallerAssignmentRecord,
  type CallerBindingRecord,
  type CallerHandoffRecord,
  type CallerRecordSource,
  type RuntimeActorIdentity,
} from "../../correlation";
import {
  createDeliveryRouter,
  DeliveryConsents,
  type DeliveryCapabilities,
  type DeliveryChannelPort,
  type DeliveryConsentGrant,
  type DeliveryObservation,
  type DeliveryPayload,
  type DeliveryRequest,
  type DeliveryRouter,
  type DeliveryTarget,
} from "../../delivery";
import {
  FEEDBACK_SCHEMA,
  type FeedbackBinding,
  type FeedbackProjection,
} from "../../feedback";
import type { TrustedFileCallerSource } from "../../file-caller-source";
import type {
  CapabilityReadiness,
  SessionCapabilitySnapshot,
} from "../../session";

export const workspaceRoot = fileURLToPath(new URL("../../../../", import.meta.url));
export const REPO = "wt-fixture-root";
export const VIEW = "worktree";
export const BASE = "1".repeat(40);
export const HEAD = "2".repeat(40);
export const CANDIDATE: FeedbackBinding = {
  view: "base_head",
  base_oid: BASE,
  head_oid: HEAD,
};
export const CANARY_B = "SYNTHETIC-CANARY-SIBLING-B-DELTA";
export const CANARY_A1 = "SYNTHETIC-CANARY-OLD-A1-DELTA";

export const main: RuntimeActorIdentity = {
  sessionId: "session-main",
  actorId: "main-agent",
  actorKind: "main",
  actorName: "main",
  depth: 0,
};

export function sub(
  id: string,
  parent: RuntimeActorIdentity,
  name = "worker",
): RuntimeActorIdentity {
  return {
    sessionId: `session-${id}`,
    actorId: id,
    actorKind: "sub",
    actorName: name,
    depth: parent.depth + 1,
    parentId: parent.actorId,
  };
}

export const workerA = sub("worker-a", main);
export const workerB = sub("worker-b", main);
export const workerA2 = sub("worker-a2", main);
export const nested = sub("nested-worker", workerA);

export function contextFor(identity: RuntimeActorIdentity) {
  return {
    agent: {
      kind: identity.actorKind,
      id: identity.actorId,
      name: identity.actorName,
      depth: identity.depth,
      parentId: identity.parentId,
    },
    sessionManager: { getSessionId: () => identity.sessionId },
  };
}

export function mutableSessionContext(identity: RuntimeActorIdentity) {
  let sessionId = identity.sessionId;
  return {
    context: {
      agent: {
        kind: identity.actorKind,
        id: identity.actorId,
        name: identity.actorName,
        depth: identity.depth,
        parentId: identity.parentId,
      },
      sessionManager: { getSessionId: () => sessionId },
    },
    setSession(id: string) {
      sessionId = id;
    },
  };
}

export function capabilitiesFor(
  identity: RuntimeActorIdentity,
  overrides: Partial<DeliveryCapabilities> = {},
): DeliveryCapabilities {
  return {
    repoKey: REPO,
    sessionId: identity.sessionId,
    view: VIEW,
    nextTurn: {
      state: "not_ready",
      reason: "next_turn_semantics_unverified",
    },
    installed: "unknown",
    loaded: "loaded",
    ...overrides,
  };
}

export function observationFor(
  identity: RuntimeActorIdentity,
  overrides: Partial<DeliveryCapabilities> = {},
  context = contextFor(identity),
  candidate: FeedbackBinding = CANDIDATE,
): DeliveryObservation {
  return {
    context,
    capabilities: capabilitiesFor(identity, overrides),
    candidate,
  };
}

export function makeAssignment(options: {
  recordId: string;
  sequence: number;
  bindingId: string;
  revision: number;
  workId: string;
  attemptId: string;
  actor: RuntimeActorIdentity;
  caller?: RuntimeActorIdentity;
  boundaryId?: string;
  scopeRef?: string;
  candidateRef?: string;
}): CallerAssignmentRecord {
  return {
    type: "assignment",
    recordId: options.recordId,
    sequence: options.sequence,
    bindingId: options.bindingId,
    revision: options.revision,
    workId: options.workId,
    attemptId: options.attemptId,
    caller: options.caller ?? main,
    actor: options.actor,
    boundaryId: options.boundaryId ?? "boundary-1",
    ...(options.scopeRef === undefined ? {} : { scopeRef: options.scopeRef }),
    ...(options.candidateRef === undefined
      ? {}
      : { candidateRef: options.candidateRef }),
  };
}

export function makeHandoff(
  assigned: CallerAssignmentRecord,
  recordId: string,
  sequence: number,
): CallerHandoffRecord {
  return { ...assigned, type: "handoff", recordId, sequence };
}

export function bindingFor(
  actor: RuntimeActorIdentity,
  overrides: Partial<Parameters<typeof makeAssignment>[0]> = {},
): CallerAssignmentRecord {
  const workId = overrides.workId ?? "work-a";
  return makeAssignment({
    recordId: "record-a",
    sequence: 1,
    bindingId: "bind-a",
    revision: 1,
    workId,
    attemptId: "attempt-1",
    actor,
    ...overrides,
  });
}

export function targetFor(
  workId: string,
  attemptId: string,
  extra: Partial<DeliveryTarget> = {},
): DeliveryTarget {
  return { repoKey: REPO, view: VIEW, workId, attemptId, ...extra };
}

export function feedbackFor(
  marker: string,
  binding: FeedbackBinding = CANDIDATE,
): FeedbackProjection {
  return {
    schema: FEEDBACK_SCHEMA,
    binding: { ...binding },
    consumer_needs_action: true,
    items: [{
      obligation_id: `OB-${marker}`,
      action_id: "ACT-1",
      consumer: `consumer-${marker}`,
      consumer_needs_action: true,
      reason: "review_guidance",
      source: { rule_id: "DEP-001", version: 1, locator: "rules/dep.toml" },
      scope: ["src/a.ts"],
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
    }],
    gaps: [],
  };
}

export function requestFor(
  marker: string,
  workId = "work-a",
  attemptId = "attempt-1",
  extra: Partial<DeliveryTarget> = {},
  binding: FeedbackBinding = CANDIDATE,
): DeliveryRequest {
  return {
    feedback: feedbackFor(marker, binding),
    target: targetFor(workId, attemptId, extra),
  };
}

export function memorySource(
  initialRecords: readonly CallerBindingRecord[],
  initialIdentities: readonly RuntimeActorIdentity[],
) {
  let records = [...initialRecords];
  let identities = [...initialIdentities];
  const source: CallerRecordSource = {
    readFor(actor) {
      return {
        records: [...records],
        observedIdentities: [...identities, actor].filter((identity, index, all) =>
          all.findIndex((other) => sameRuntimeIdentity(other, identity)) === index
        ),
      };
    },
  };
  return {
    source,
    addRecord(record: CallerBindingRecord) {
      records = [...records, record];
    },
    addIdentity(identity: RuntimeActorIdentity) {
      if (!identities.some((value) => sameRuntimeIdentity(value, identity))) {
        identities = [...identities, identity];
      }
    },
    setRecords(next: readonly CallerBindingRecord[]) {
      records = [...next];
    },
  };
}

export function harness() {
  const deliveries: DeliveryPayload[] = [];
  const wakes: DeliveryPayload[] = [];
  const channels: DeliveryChannelPort = {
    report(payload) {
      deliveries.push(payload);
    },
    nextTurn(payload) {
      wakes.push(payload);
    },
  };
  return { channels, deliveries, wakes };
}

export function grantReport(
  consents: DeliveryConsents,
  consentId: string,
  recipient: RuntimeActorIdentity,
  extra: Partial<DeliveryConsentGrant> = {},
) {
  return consents.grant({
    consentId,
    recipient,
    channel: "report",
    repoKey: REPO,
    view: VIEW,
    ...extra,
  });
}

export function activeSetup(actor: RuntimeActorIdentity = workerA) {
  const records = [makeAssignment({
    recordId: "record-a",
    sequence: 1,
    bindingId: "bind-a",
    revision: 1,
    workId: "work-a",
    attemptId: "attempt-1",
    actor,
    scopeRef: "scope-ref-1",
    candidateRef: "candidate-ref-1",
  })];
  const source = memorySource(records, [main, actor]);
  const consents = new DeliveryConsents();
  grantReport(consents, "consent-a", actor);
  const channels = harness();
  const router = createDeliveryRouter({
    callerSource: source.source,
    consentSource: consents,
    channels: channels.channels,
  });
  return { source, consents, channels, router, actor };
}

export function fullCapabilities(
  nextTurn: CapabilityReadiness,
): SessionCapabilitySnapshot {
  const notReady: CapabilityReadiness = { state: "not_ready", reason: "unused" };
  const ready: CapabilityReadiness = { state: "ready", reason: "ready" };
  return {
    installed: "unknown",
    loaded: "loaded",
    handshake: "compatible",
    repo_key: REPO,
    session_id: workerA.sessionId,
    view: VIEW,
    capabilities: {
      observer_batch: ready,
      planner: notReady,
      prepare: ready,
      identity: ready,
      ui_status: notReady,
      ui_notify: notReady,
      command: ready,
      next_turn: nextTurn,
      stop: ready,
      shutdown: ready,
      rpc: ready,
    },
  };
}

export async function withScratch(
  run: (scratch: string) => void | Promise<void>,
): Promise<void> {
  const temporaryRoot = join(workspaceRoot, ".tmp");
  mkdirSync(temporaryRoot, { recursive: true });
  const scratch = mkdtempSync(join(temporaryRoot, "omp-delivery-test-"));
  try {
    await run(scratch);
  } finally {
    rmSync(scratch, { recursive: true, force: true });
  }
}

export function observeFileStatus(
  store: TrustedFileCallerSource,
  identity: RuntimeActorIdentity,
): void {
  store.observeRuntimeStatus({
    status: "session_started",
    outcome: "unavailable",
    session_id: identity.sessionId,
    actor_id: identity.actorId,
    actor_kind: identity.actorKind,
    actor_name: identity.actorName,
    actor_depth: identity.depth,
    ...(identity.parentId === undefined ? {} : { parent_id: identity.parentId }),
  });
}

export function pendingReceipt(
  receipt: ReturnType<DeliveryRouter["receive"]>,
) {
  if (receipt.status !== "pending") {
    throw new Error(`expected pending receipt, got ${receipt.outcome}`);
  }
  return receipt;
}

export function rejectedOutcome(
  receipt: ReturnType<DeliveryRouter["receive"]>,
): string {
  if (receipt.status !== "rejected") {
    throw new Error("expected rejected receipt");
  }
  return receipt.outcome;
}
