import { describe, expect, it } from "bun:test";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import {
  CallerBindingObserver,
  type CallerAssignmentRecord,
  type RuntimeActorIdentity,
} from "../correlation";
import { createTrustedFileCallerSource } from "../file-caller-source";

const workspaceRoot = fileURLToPath(new URL("../../../", import.meta.url));

function withScratch(run: (scratch: string) => void): void {
  const temporaryRoot = join(workspaceRoot, ".tmp");
  mkdirSync(temporaryRoot, { recursive: true });
  const scratch = mkdtempSync(join(temporaryRoot, "omp-caller-source-test-"));
  try {
    run(scratch);
  } finally {
    rmSync(scratch, { recursive: true, force: true });
  }
}

const caller: RuntimeActorIdentity = {
  sessionId: "session-main",
  actorId: "main-agent",
  actorKind: "main",
  actorName: "main",
  depth: 0,
};

const worker: RuntimeActorIdentity = {
  sessionId: "session-worker",
  actorId: "worker-a",
  actorKind: "sub",
  actorName: "worker",
  depth: 1,
  parentId: caller.actorId,
};

function assignment(actor: RuntimeActorIdentity): CallerAssignmentRecord {
  return {
    type: "assignment",
    recordId: "record-1",
    sequence: 1,
    bindingId: "binding-1",
    revision: 1,
    workId: "work-1",
    attemptId: "attempt-1",
    caller,
    actor,
    boundaryId: "boundary-1",
  };
}

describe("trusted file caller source", () => {
  it("binds only records whose caller and target were observed by OMP", () => {
    withScratch((scratch) => {
      const observerRoot = join(scratch, "checkout");
      const callerRoot = join(scratch, "trusted-caller");
      mkdirSync(observerRoot, { recursive: true });
      const store = createTrustedFileCallerSource(callerRoot, observerRoot);
      store.observeRuntimeStatus({
        status: "session_started",
        outcome: "unavailable",
        session_id: caller.sessionId,
        actor_id: caller.actorId,
        actor_kind: caller.actorKind,
        actor_name: caller.actorName,
        actor_depth: caller.depth,
      });
      store.observeRuntimeStatus({
        status: "session_started",
        outcome: "unavailable",
        session_id: worker.sessionId,
        actor_id: worker.actorId,
        actor_kind: worker.actorKind,
        actor_name: worker.actorName,
        actor_depth: worker.depth,
        parent_id: worker.parentId,
      });
      writeFileSync(
        join(callerRoot, "caller-records.jsonl"),
        `${JSON.stringify(assignment(worker))}\n`,
        "utf8",
      );

      const observations: unknown[] = [];
      const binding = new CallerBindingObserver(store.source, (value) => {
        observations.push(value);
      }).current(worker);
      expect(binding).toMatchObject({
        workId: "work-1",
        attemptId: "attempt-1",
        boundaryId: "boundary-1",
      });
      expect(observations).toContainEqual(expect.objectContaining({
        type: "record",
        disposition: "applied",
      }));
    });
  });

  it("rejects caller roots inside or above the observed candidate checkout", () => {
    withScratch((scratch) => {
      const observerRoot = join(scratch, "checkout");
      const candidateControlledRoot = join(observerRoot, ".aw-swe-caller");
      mkdirSync(observerRoot, { recursive: true });
      expect(() =>
        createTrustedFileCallerSource(candidateControlledRoot, observerRoot)
      ).toThrow("caller_source_root_overlaps_observer_root");
      expect(() =>
        createTrustedFileCallerSource(scratch, observerRoot)
      ).toThrow("caller_source_root_overlaps_observer_root");
    });
  });

  it("fails closed on extra candidate-controlled record fields", () => {
    withScratch((scratch) => {
      const observerRoot = join(scratch, "checkout");
      const callerRoot = join(scratch, "trusted-caller");
      mkdirSync(observerRoot, { recursive: true });
      const store = createTrustedFileCallerSource(callerRoot, observerRoot);
      store.observeRuntimeStatus({
        status: "session_started",
        outcome: "unavailable",
        session_id: caller.sessionId,
        actor_id: caller.actorId,
        actor_kind: caller.actorKind,
        actor_name: caller.actorName,
        actor_depth: caller.depth,
      });
      const marker = "PRIVATE_CANDIDATE_CONTENT";
      writeFileSync(
        join(callerRoot, "caller-records.jsonl"),
        `${JSON.stringify({ ...assignment(worker), prompt: marker })}\n`,
        "utf8",
      );

      let error = "";
      try {
        store.source.readFor(caller);
      } catch (caught) {
        error = caught instanceof Error ? caught.message : "unknown";
      }
      expect(error).toBe("caller_record_invalid");
      expect(error).not.toContain(marker);
    });
  });

  it("does not accept target identities claimed only by caller records", () => {
    withScratch((scratch) => {
      const observerRoot = join(scratch, "checkout");
      const callerRoot = join(scratch, "trusted-caller");
      mkdirSync(observerRoot, { recursive: true });
      const store = createTrustedFileCallerSource(callerRoot, observerRoot);
      store.observeRuntimeStatus({
        status: "session_started",
        outcome: "unavailable",
        session_id: caller.sessionId,
        actor_id: caller.actorId,
        actor_kind: caller.actorKind,
        actor_name: caller.actorName,
        actor_depth: caller.depth,
      });
      const unobservedWorker = { ...worker, actorId: "unobserved-agent" };
      writeFileSync(
        join(callerRoot, "caller-records.jsonl"),
        `${JSON.stringify(assignment(unobservedWorker))}\n`,
        "utf8",
      );

      const observations: unknown[] = [];
      const binding = new CallerBindingObserver(store.source, (value) => {
        observations.push(value);
      }).current(caller);
      expect(binding).toBeUndefined();
      expect(observations).toContainEqual(expect.objectContaining({
        type: "record",
        disposition: "unverified_identity",
      }));
    });
  });
});
