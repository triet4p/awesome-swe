export interface RuntimeActorIdentity {
  sessionId: string;
  actorId: string;
  actorKind: "main" | "sub";
  actorName: string;
  depth: number;
  parentId?: string;
}

export interface OmpSessionIdentity {
  sessionId: string;
  actorId: string;
  actorKind: "main" | "sub";
  actorName?: string;
  depth?: number;
  parentId?: string;
}

export interface OmpIdentityContext {
  agent?: {
    kind?: unknown;
    id?: unknown;
    name?: unknown;
    depth?: unknown;
    parentId?: unknown;
  };
  sessionManager?: { getSessionId?: () => unknown };
}

interface CallerRecordBase {
  recordId: string;
  sequence: number;
  bindingId: string;
  revision: number;
  workId: string;
  attemptId: string;
  caller: RuntimeActorIdentity;
  actor: RuntimeActorIdentity;
  boundaryId: string;
  scopeRef?: string;
  candidateRef?: string;
}

export interface CallerAssignmentRecord extends CallerRecordBase {
  type: "assignment";
}

export interface CallerHandoffRecord extends CallerRecordBase {
  type: "handoff";
}

export type CallerBindingRecord =
  | CallerAssignmentRecord
  | CallerHandoffRecord;

export interface CallerRecordSnapshot {
  records: readonly CallerBindingRecord[];
  /** Identities observed by the trusted runtime channel, not claimed by records. */
  observedIdentities: readonly RuntimeActorIdentity[];
}

export interface CallerRecordSource {
  readFor(actor: RuntimeActorIdentity): CallerRecordSnapshot;
}

export type CallerRecordDisposition =
  | "applied"
  | "assignment_not_observed"
  | "duplicate"
  | "stale"
  | "pending"
  | "conflict"
  | "not_for_actor"
  | "unverified_identity"
  | "invalid"
  | "limit_reached";

export interface CallerBindingView {
  recordId: string;
  bindingId: string;
  revision: number;
  workId: string;
  attemptId: string;
  boundaryId: string;
  scopeRef?: string;
  candidateRef?: string;
}

interface AssignmentState extends CallerAssignmentRecord {
  handoff?: CallerHandoffRecord;
  acceptedReadGeneration: number;
}

const MAX_CALLER_RECORDS = 256;

export class CallerCorrelation {
  private readonly seen = new Map<string, string>();
  private readonly activeAttempt = new Map<
    string,
    { revision: number; attemptId: string }
  >();
  private readonly assignments = new Map<string, AssignmentState>();
  private readonly pendingHandoffs = new Map<string, CallerHandoffRecord>();
  private readGeneration = 0;
  private exhausted = false;

  beginRead(): void {
    this.readGeneration += 1;
  }

  accept(
    record: CallerBindingRecord,
    observedActor: RuntimeActorIdentity,
    observedIdentities: readonly RuntimeActorIdentity[],
  ): CallerRecordDisposition {
    if (this.exhausted) return "limit_reached";
    if (!validRecord(record)) return "invalid";
    const isCallerContext = sameRuntimeIdentity(record.caller, observedActor);
    const isTargetContext = sameRuntimeIdentity(record.actor, observedActor);
    if (!isCallerContext && !isTargetContext) return "not_for_actor";
    if (
      !observedIdentities.some((identity) =>
        validIdentity(identity) &&
        sameRuntimeIdentity(identity, record.caller)
      ) ||
      !observedIdentities.some((identity) =>
        validIdentity(identity) &&
        sameRuntimeIdentity(identity, record.actor)
      )
    ) {
      return "unverified_identity";
    }
    if (record.type === "handoff" && isCallerContext) {
      const assignment = this.assignments.get(record.bindingId);
      if (
        !assignment ||
        assignment.acceptedReadGeneration >= this.readGeneration
      ) {
        return "assignment_not_observed";
      }
    }
    if (
      record.actor.parentId !== record.caller.actorId ||
      record.actor.sessionId === record.caller.sessionId
    ) {
      return "invalid";
    }

    const signature = recordSignature(record);
    const previous = this.seen.get(record.recordId);
    if (previous !== undefined) {
      return previous === signature ? "duplicate" : "conflict";
    }
    if (this.seen.size >= MAX_CALLER_RECORDS) {
      this.exhausted = true;
      return "limit_reached";
    }
    this.seen.set(record.recordId, signature);

    if (record.type === "assignment") return this.acceptAssignment(record);
    return this.acceptHandoff(record);
  }

  activeBindingFor(
    observedActor: RuntimeActorIdentity,
  ): CallerBindingView | undefined {
    const matches: AssignmentState[] = [];
    for (const assignment of this.assignments.values()) {
      const active = this.activeAttempt.get(assignment.workId);
      if (
        active?.revision === assignment.revision &&
        active.attemptId === assignment.attemptId &&
        !assignment.handoff &&
        sameRuntimeIdentity(assignment.actor, observedActor)
      ) {
        matches.push(assignment);
      }
    }
    if (matches.length !== 1) return undefined;
    const assignment = matches[0];
    return {
      recordId: assignment.recordId,
      bindingId: assignment.bindingId,
      revision: assignment.revision,
      workId: assignment.workId,
      attemptId: assignment.attemptId,
      boundaryId: assignment.boundaryId,
      scopeRef: assignment.scopeRef,
      candidateRef: assignment.candidateRef,
    };
  }

  bindingState(bindingId: string): "assigned" | "handed_off" | undefined {
    const assignment = this.assignments.get(bindingId);
    if (!assignment) return undefined;
    const active = this.activeAttempt.get(assignment.workId);
    if (
      active?.revision !== assignment.revision ||
      active.attemptId !== assignment.attemptId
    ) {
      return undefined;
    }
    return assignment.handoff ? "handed_off" : "assigned";
  }

  private acceptAssignment(
    record: CallerAssignmentRecord,
  ): CallerRecordDisposition {
    const active = this.activeAttempt.get(record.workId);
    if (active && record.revision < active.revision) return "stale";
    if (
      active && record.revision === active.revision &&
      record.attemptId !== active.attemptId
    ) {
      return "conflict";
    }

    const existing = this.assignments.get(record.bindingId);
    if (existing) {
      return sameAssignment(existing, record) ? "duplicate" : "conflict";
    }

    if (!active || record.revision > active.revision) {
      this.activeAttempt.set(record.workId, {
        revision: record.revision,
        attemptId: record.attemptId,
      });
    }

    const assignment: AssignmentState = {
      ...record,
      acceptedReadGeneration: this.readGeneration,
    };
    this.assignments.set(record.bindingId, assignment);
    const pending = this.pendingHandoffs.get(record.bindingId);
    if (pending) {
      this.pendingHandoffs.delete(record.bindingId);
      if (matchesHandoff(assignment, pending) && pending.sequence > record.sequence) {
        assignment.handoff = pending;
      }
    }
    return "applied";
  }

  private acceptHandoff(
    record: CallerHandoffRecord,
  ): CallerRecordDisposition {
    const active = this.activeAttempt.get(record.workId);
    if (active && record.revision < active.revision) return "stale";

    const assignment = this.assignments.get(record.bindingId);
    if (!assignment) {
      if (this.pendingHandoffs.has(record.bindingId)) return "conflict";
      this.pendingHandoffs.set(record.bindingId, record);
      return "pending";
    }
    if (!matchesHandoff(assignment, record)) return "conflict";
    if (
      active?.revision !== assignment.revision ||
      active.attemptId !== assignment.attemptId
    ) {
      return "stale";
    }
    if (record.sequence <= assignment.sequence) return "stale";
    if (assignment.handoff) return "duplicate";
    assignment.handoff = record;
    return "applied";
  }
}

export type CallerBindingSourceObservation =
  | { type: "read_failed" }
  | { type: "invalid_record" }
  | {
    type: "record";
    record: CallerBindingRecord;
    disposition: CallerRecordDisposition;
    observedActor: RuntimeActorIdentity;
  };

export class CallerBindingObserver {
  private readonly correlation = new CallerCorrelation();

  constructor(
    private readonly source: CallerRecordSource | undefined,
    private readonly observe: (result: CallerBindingSourceObservation) => void,
  ) {}

  current(actor: RuntimeActorIdentity): CallerBindingView | undefined {
    if (!this.source) return undefined;
    let snapshot: CallerRecordSnapshot;
    try {
      snapshot = this.source.readFor(actor);
      if (
        !snapshot || !Array.isArray(snapshot.records) ||
        !Array.isArray(snapshot.observedIdentities)
      ) {
        throw new Error("caller_snapshot_invalid");
      }
    } catch {
      this.observe({ type: "read_failed" });
      return undefined;
    }
    this.correlation.beginRead();
    for (const record of snapshot.records) {
      const disposition = this.correlation.accept(
        record,
        actor,
        snapshot.observedIdentities,
      );
      if (disposition === "not_for_actor" || disposition === "duplicate") {
        continue;
      }
      if (disposition === "invalid") {
        this.observe({ type: "invalid_record" });
        continue;
      }
      this.observe({ type: "record", record, disposition, observedActor: actor });
    }
    return this.correlation.activeBindingFor(actor);
  }
}

export function readOmpSessionIdentity(
  context: OmpIdentityContext,
): OmpSessionIdentity | undefined {
  try {
    const sessionId = context.sessionManager?.getSessionId?.();
    const actorId = context.agent?.id;
    const actorKind = context.agent?.kind;
    const actorName = context.agent?.name;
    const depth = context.agent?.depth;
    const parentId = context.agent?.parentId;
    if (
      typeof sessionId !== "string" || !validIdentifier(sessionId) ||
      typeof actorId !== "string" || !validIdentifier(actorId) ||
      (actorKind !== "main" && actorKind !== "sub")
    ) {
      return undefined;
    }
    return {
      sessionId,
      actorId,
      actorKind,
      actorName: typeof actorName === "string" && validIdentifier(actorName)
        ? actorName
        : undefined,
      depth: typeof depth === "number" && Number.isSafeInteger(depth) && depth >= 0
        ? depth
        : undefined,
      parentId: typeof parentId === "string" && validIdentifier(parentId)
        ? parentId
        : undefined,
    };
  } catch {
    return undefined;
  }
}

export function toRuntimeActorIdentity(identity: {
  sessionId: string;
  actorId: string;
  actorKind: "main" | "sub";
  actorName?: string;
  depth?: number;
  parentId?: string;
}): RuntimeActorIdentity | undefined {
  if (!identity.actorName || identity.depth === undefined) return undefined;
  return {
    sessionId: identity.sessionId,
    actorId: identity.actorId,
    actorKind: identity.actorKind,
    actorName: identity.actorName,
    depth: identity.depth,
    parentId: identity.parentId,
  };
}

export function callerEnvelopeFields(
  identity: {
    actorId: string;
    actorName?: string;
    depth?: number;
    parentId?: string;
  },
  binding: CallerBindingView,
) {
  return {
    caller_binding: {
      work_id: binding.workId,
      attempt_id: binding.attemptId,
    },
    extensions: {
      omp: {
        actor_name: identity.actorName ?? identity.actorId,
        depth: identity.depth ?? 0,
        parent_agent_id: identity.parentId,
      },
      caller: {
        record_id: binding.recordId,
        binding_id: binding.bindingId,
        revision: binding.revision,
        boundary_id: binding.boundaryId,
        scope_ref: binding.scopeRef,
        candidate_ref: binding.candidateRef,
      },
    },
  };
}

export function sameRuntimeIdentity(
  left: RuntimeActorIdentity,
  right: RuntimeActorIdentity,
): boolean {
  return left.sessionId === right.sessionId && left.actorId === right.actorId &&
    left.actorKind === right.actorKind && left.actorName === right.actorName &&
    left.depth === right.depth && left.parentId === right.parentId;
}

function sameAssignment(
  left: CallerRecordBase,
  right: CallerRecordBase,
): boolean {
  return sameAssignmentCore(left, right) && left.scopeRef === right.scopeRef &&
    left.candidateRef === right.candidateRef;
}

function matchesHandoff(
  assignment: CallerAssignmentRecord,
  handoff: CallerHandoffRecord,
): boolean {
  return sameAssignmentCore(assignment, handoff) &&
    (handoff.scopeRef === undefined ||
      handoff.scopeRef === assignment.scopeRef) &&
    (handoff.candidateRef === undefined ||
      handoff.candidateRef === assignment.candidateRef);
}

function sameAssignmentCore(
  left: CallerRecordBase,
  right: CallerRecordBase,
): boolean {
  return left.bindingId === right.bindingId && left.revision === right.revision &&
    left.workId === right.workId && left.attemptId === right.attemptId &&
    left.boundaryId === right.boundaryId &&
    sameRuntimeIdentity(left.caller, right.caller) &&
    sameRuntimeIdentity(left.actor, right.actor);
}

function recordSignature(record: CallerBindingRecord): string {
  return JSON.stringify([
    record.type,
    record.recordId,
    record.sequence,
    record.bindingId,
    record.revision,
    record.workId,
    record.attemptId,
    [
      record.caller.sessionId,
      record.caller.actorId,
      record.caller.actorKind,
      record.caller.actorName,
      record.caller.depth,
      record.caller.parentId,
    ],
    [
      record.actor.sessionId,
      record.actor.actorId,
      record.actor.actorKind,
      record.actor.actorName,
      record.actor.depth,
      record.actor.parentId,
    ],
    record.boundaryId,
    record.scopeRef,
    record.candidateRef,
  ]);
}

function validRecord(value: unknown): value is CallerBindingRecord {
  if (typeof value !== "object" || value === null || Array.isArray(value)) {
    return false;
  }
  const record = value as Record<string, unknown>;
  return (record.type === "assignment" || record.type === "handoff") &&
    validIdentifier(record.recordId) &&
    typeof record.sequence === "number" &&
    Number.isSafeInteger(record.sequence) && record.sequence > 0 &&
    validIdentifier(record.bindingId) && typeof record.revision === "number" &&
    Number.isSafeInteger(record.revision) && record.revision > 0 &&
    validIdentifier(record.workId) && validIdentifier(record.attemptId) &&
    validIdentity(record.caller) && validIdentity(record.actor) &&
    validIdentifier(record.boundaryId) &&
    (record.scopeRef === undefined || validIdentifier(record.scopeRef)) &&
    (record.candidateRef === undefined || validIdentifier(record.candidateRef));
}

function validIdentity(value: unknown): value is RuntimeActorIdentity {
  if (typeof value !== "object" || value === null || Array.isArray(value)) {
    return false;
  }
  const identity = value as Record<string, unknown>;
  return validIdentifier(identity.sessionId) && validIdentifier(identity.actorId) &&
    (identity.actorKind === "main" || identity.actorKind === "sub") &&
    validIdentifier(identity.actorName) &&
    typeof identity.depth === "number" && Number.isSafeInteger(identity.depth) &&
    identity.depth >= 0 &&
    (identity.parentId === undefined || validIdentifier(identity.parentId));
}

function validIdentifier(value: unknown): value is string {
  return typeof value === "string" && value.length > 0 &&
    [...value].length <= 128 && !/[\u0000-\u001f\u007f]/.test(value);
}
