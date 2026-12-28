import { describe, expect, it } from "bun:test";
import {
  CallerCorrelation,
  type CallerAssignmentRecord,
  type CallerHandoffRecord,
  type CallerBindingRecord,
  type RuntimeActorIdentity,
} from "../correlation";

const caller: RuntimeActorIdentity = {
  sessionId: "main-session",
  actorId: "main-agent",
  actorKind: "main",
  actorName: "main",
  depth: 0,
};

const workerA: RuntimeActorIdentity = {
  sessionId: "worker-a-session",
  actorId: "worker-a",
  actorKind: "sub",
  actorName: "task",
  depth: 1,
  parentId: caller.actorId,
};

const workerB: RuntimeActorIdentity = {
  sessionId: "worker-b-session",
  actorId: "worker-b",
  actorKind: "sub",
  actorName: "task",
  depth: 1,
  parentId: caller.actorId,
};

const trustedIdentities = [caller, workerA, workerB];

function acceptRecord(
  correlation: CallerCorrelation,
  record: CallerBindingRecord,
  observedActor: RuntimeActorIdentity,
  observedIdentities: readonly RuntimeActorIdentity[] = trustedIdentities,
) {
  return correlation.accept(record, observedActor, observedIdentities);
}

function assignment(
  bindingId: string,
  workId: string,
  attemptId: string,
  revision: number,
  actor: RuntimeActorIdentity,
  sequence: number,
): CallerAssignmentRecord {
  return {
    type: "assignment",
    recordId: `assign-${bindingId}`,
    sequence,
    bindingId,
    revision,
    workId,
    attemptId,
    caller,
    actor,
    boundaryId: "fixture-boundary",
    scopeRef: "scope-ref-1",
    candidateRef: "candidate-ref-1",
  };
}

function handoff(
  assigned: CallerAssignmentRecord,
  sequence: number,
): CallerHandoffRecord {
  return {
    ...assigned,
    type: "handoff",
    recordId: `handoff-${assigned.bindingId}`,
    sequence,
  };
}

describe("caller binding correlation", () => {
  it("matches exact runtime identities and accepts independent handoffs out of order", () => {
    const correlation = new CallerCorrelation();
    const assignmentA = assignment("bind-a", "work-shared", "attempt-1", 1, workerA, 1);
    const assignmentB = assignment("bind-b", "work-shared", "attempt-1", 1, workerB, 2);

    expect(acceptRecord(correlation, assignmentA, workerA)).toBe("applied");
    expect(acceptRecord(correlation, assignmentB, workerB)).toBe("applied");
    expect(correlation.activeBindingFor(workerA)).toMatchObject({
      workId: "work-shared",
      attemptId: "attempt-1",
      scopeRef: "scope-ref-1",
      candidateRef: "candidate-ref-1",
    });
    expect(correlation.activeBindingFor({ ...workerA, sessionId: "other-session" }))
      .toBeUndefined();

    expect(acceptRecord(correlation, handoff(assignmentB, 3), workerB))
      .toBe("applied");
    expect(acceptRecord(correlation, handoff(assignmentA, 4), workerA))
      .toBe("applied");
    expect(correlation.bindingState("bind-a")).toBe("handed_off");
    expect(correlation.bindingState("bind-b")).toBe("handed_off");
    expect(correlation.activeBindingFor(workerA)).toBeUndefined();
    expect(correlation.activeBindingFor(workerB)).toBeUndefined();
  });

  it("requires exact observed caller and target identities", () => {
    const unverified = new CallerCorrelation();
    const assigned = assignment("bind-a", "work-a", "attempt-1", 1, workerA, 1);

    expect(acceptRecord(unverified, assigned, workerA, [workerA]))
      .toBe("unverified_identity");
    expect(unverified.activeBindingFor(workerA)).toBeUndefined();

    const callerCorrelation = new CallerCorrelation();
    callerCorrelation.beginRead();
    expect(acceptRecord(callerCorrelation, assigned, caller)).toBe("applied");
    expect(callerCorrelation.activeBindingFor(caller)).toBeUndefined();
    callerCorrelation.beginRead();
    expect(acceptRecord(callerCorrelation, handoff(assigned, 2), caller))
      .toBe("applied");
    expect(callerCorrelation.bindingState("bind-a")).toBe("handed_off");
  });

  it("does not apply a caller handoff before a prior assignment read", () => {
    const correlation = new CallerCorrelation();
    const assigned = assignment("bind-a", "work-a", "attempt-1", 1, workerA, 1);

    correlation.beginRead();
    expect(acceptRecord(correlation, assigned, caller)).toBe("applied");
    expect(acceptRecord(correlation, handoff(assigned, 2), caller))
      .toBe("assignment_not_observed");
    correlation.beginRead();
    expect(acceptRecord(correlation, handoff(assigned, 2), caller))
      .toBe("applied");
    expect(correlation.bindingState("bind-a")).toBe("handed_off");
  });

  it("allows handoffs to omit assigned optional refs but rejects conflicting refs", () => {
    const correlation = new CallerCorrelation();
    const assigned = assignment("bind-a", "work-a", "attempt-1", 1, workerA, 1);
    const fullHandoff = handoff(assigned, 2);
    const { scopeRef: _scopeRef, candidateRef: _candidateRef, ...withoutRefs } =
      fullHandoff;

    expect(acceptRecord(correlation, assigned, workerA)).toBe("applied");
    expect(acceptRecord(correlation, withoutRefs, workerA)).toBe("applied");

    const scopeConflict = assignment("bind-scope", "work-scope", "attempt-1", 1, workerA, 3);
    const candidateConflict = assignment("bind-candidate", "work-candidate", "attempt-1", 1, workerA, 4);
    expect(acceptRecord(correlation, scopeConflict, workerA)).toBe("applied");
    expect(acceptRecord(correlation, {
      ...handoff(scopeConflict, 5),
      scopeRef: "different-scope",
    }, workerA)).toBe("conflict");
    expect(acceptRecord(correlation, candidateConflict, workerA)).toBe("applied");
    expect(acceptRecord(correlation, {
      ...handoff(candidateConflict, 6),
      candidateRef: "different-candidate",
    }, workerA)).toBe("conflict");
  });

  it("holds a reordered terminal until its exact assignment arrives", () => {
    const correlation = new CallerCorrelation();
    const assigned = assignment("bind-a", "work-a", "attempt-1", 1, workerA, 10);

    expect(acceptRecord(correlation, handoff(assigned, 11), workerA))
      .toBe("pending");
    expect(acceptRecord(correlation, assigned, workerA)).toBe("applied");
    expect(correlation.bindingState("bind-a")).toBe("handed_off");
    expect(correlation.activeBindingFor(workerA)).toBeUndefined();
  });

  it("rejects a replaced attempt's late handoff as stale", () => {
    const correlation = new CallerCorrelation();
    const first = assignment("bind-old", "work-a", "attempt-1", 1, workerA, 1);
    const replacement = assignment("bind-new", "work-a", "attempt-2", 2, workerB, 2);

    expect(acceptRecord(correlation, first, workerA)).toBe("applied");
    expect(acceptRecord(correlation, replacement, workerB)).toBe("applied");
    expect(acceptRecord(correlation, handoff(first, 3), workerA)).toBe("stale");
    expect(correlation.bindingState("bind-old")).toBeUndefined();
    expect(correlation.activeBindingFor(workerB)?.attemptId).toBe("attempt-2");
  });

  it("degrades malformed caller records to unknown", () => {
    const correlation = new CallerCorrelation();

    expect(acceptRecord(
      correlation,
      null as unknown as CallerAssignmentRecord,
      workerA,
    )).toBe("invalid");
  });

  it("deduplicates repeated caller records and rejects conflicting identity claims", () => {
    const correlation = new CallerCorrelation();
    const assigned = assignment("bind-a", "work-a", "attempt-1", 1, workerA, 1);

    expect(acceptRecord(correlation, assigned, workerA)).toBe("applied");
    expect(acceptRecord(correlation, assigned, workerA)).toBe("duplicate");
    expect(acceptRecord(correlation, {
      ...assigned,
      attemptId: "attempt-other",
    }, workerA)).toBe("conflict");
    expect(
      acceptRecord(
        correlation,
        assignment("bind-bad-parent", "work-b", "attempt-1", 1, {
          ...workerA,
          parentId: "unobserved-parent",
        }, 2),
        { ...workerA, parentId: "unobserved-parent" },
        [caller, { ...workerA, parentId: "unobserved-parent" }],
      ),
    ).toBe("invalid");
  });
});
