import { describe, expect, it } from "bun:test";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import "./delivery-routing-cases";
import {
  sameRuntimeIdentity,
  type CallerRecordSource,
} from "../correlation";
import {
  createDeliveryRouter,
  DELIVERY_SCHEMA,
  DeliveryConsents,
  feedbackFingerprint,
  type DeliveryChannelPort,
  type DeliveryObservation,
  type DeliveryOutcome,
  type DeliveryPayload,
} from "../delivery";
import { createTrustedFileCallerSource } from "../file-caller-source";
import {
  activeSetup,
  BASE,
  bindingFor,
  CANARY_A1,
  CANARY_B,
  grantReport,
  harness,
  main,
  makeAssignment,
  makeHandoff,
  memorySource,
  mutableSessionContext,
  observationFor,
  observeFileStatus,
  pendingReceipt,
  rejectedOutcome,
  REPO,
  requestFor,
  sub,
  VIEW,
  withScratch,
  workerA,
  workerA2,
  workerB,
} from "./fixtures/delivery-harness";

describe("delivery routing", () => {
  it("validates receipt and forward, dedupes by fingerprint + recipient + attempt, and counts honestly", async () => {
    const { router, channels, source, consents } = activeSetup();
    const request = requestFor("delta-1", "work-a", "attempt-1", {
      scopeRef: "scope-ref-1",
      candidateRef: "candidate-ref-1",
    });
    const observation = observationFor(workerA);
    const receipt = pendingReceipt(router.receive(request, observation));
    expect(receipt.source).toBe("trusted_file_replay");
    expect(receipt.plan).toMatchObject({
      role: "actor",
      channel: "report",
      outcome: "delivered",
    });
    expect(receipt.fingerprint).toBe(feedbackFingerprint(request.feedback));
    expect(router.counts()).toMatchObject({
      forwardCalls: 0,
      delivered: 0,
      duplicateSuppressed: 0,
    });
    expect(channels.deliveries).toHaveLength(0);

    const first = await router.forward(receipt, observation);
    expect(first).toMatchObject({
      outcome: "delivered",
      source: "trusted_file_replay",
    });
    expect(channels.deliveries).toHaveLength(1);
    expect(channels.wakes).toHaveLength(0);
    expect(channels.deliveries[0]).toMatchObject({
      schema: DELIVERY_SCHEMA,
      source: "trusted_file_replay",
      channel: "report",
      recipient: workerA,
      role: "actor",
    });
    expect(channels.deliveries[0].feedback).toEqual(request.feedback);

    expect((await router.forward(receipt, observation)).outcome)
      .toBe("duplicate_suppressed");
    const duplicateEvent = pendingReceipt(router.receive(request, observation));
    expect((await router.forward(duplicateEvent, observation)).outcome)
      .toBe("duplicate_suppressed");
    expect(channels.deliveries).toHaveLength(1);
    expect(router.counts()).toMatchObject({
      forwardCalls: 3,
      delivered: 1,
      duplicateSuppressed: 2,
    });

    const newDelta = pendingReceipt(router.receive(
      requestFor("delta-2", "work-a", "attempt-1", {
        scopeRef: "scope-ref-1",
        candidateRef: "candidate-ref-1",
      }),
      observation,
    ));
    expect((await router.forward(newDelta, observation)).outcome).toBe("delivered");
    expect(channels.deliveries).toHaveLength(2);
    expect(feedbackFingerprint(request.feedback))
      .not.toBe(feedbackFingerprint(requestFor("delta-2").feedback));

    source.addRecord(makeAssignment({
      recordId: "record-a-attempt-2",
      sequence: 2,
      bindingId: "bind-a-attempt-2",
      revision: 2,
      workId: "work-a",
      attemptId: "attempt-2",
      actor: workerA,
      scopeRef: "scope-ref-1",
      candidateRef: "candidate-ref-1",
    }));
    const nextAttempt = pendingReceipt(router.receive(
      requestFor("delta-2", "work-a", "attempt-2", {
        scopeRef: "scope-ref-1",
        candidateRef: "candidate-ref-1",
      }),
      observation,
    ));
    expect((await router.forward(nextAttempt, observation)).outcome).toBe("delivered");
    expect(channels.deliveries).toHaveLength(3);
    expect(router.counts()).toMatchObject({
      forwardCalls: 5,
      delivered: 3,
    });
    expect(consents.readFor(workerA)).toHaveLength(1);
  });

  it("rejects an old attempt after a same-role replacement without crossing to the new actor", async () => {
    const first = makeAssignment({
      recordId: "record-a1",
      sequence: 1,
      bindingId: "bind-a1",
      revision: 1,
      workId: "work-a",
      attemptId: "attempt-1",
      actor: workerA,
      scopeRef: "scope-ref-1",
      candidateRef: "candidate-ref-1",
    });
    const b = makeAssignment({
      recordId: "record-b",
      sequence: 1,
      bindingId: "bind-b",
      revision: 1,
      workId: "work-b",
      attemptId: "attempt-1",
      actor: workerB,
      scopeRef: "scope-ref-b",
      candidateRef: "candidate-ref-b",
    });
    const source = memorySource([first, b], [main, workerA, workerB, workerA2]);
    const consents = new DeliveryConsents();
    grantReport(consents, "consent-a1", workerA, { scopeRef: "scope-ref-1" });
    grantReport(consents, "consent-b", workerB, { scopeRef: "scope-ref-b" });
    grantReport(consents, "consent-a2", workerA2, { scopeRef: "scope-ref-1" });
    const channels = harness();
    const router = createDeliveryRouter({
      callerSource: source.source,
      consentSource: consents,
      channels: channels.channels,
    });
    const obsA1 = observationFor(workerA);
    const obsA2 = observationFor(workerA2);
    const obsB = observationFor(workerB);
    const reqA1 = requestFor("canary-old-a1-" + CANARY_A1, "work-a", "attempt-1", {
      scopeRef: "scope-ref-1",
      candidateRef: "candidate-ref-1",
    });
    const reqB = requestFor("canary-b-" + CANARY_B, "work-b", "attempt-1", {
      scopeRef: "scope-ref-b",
      candidateRef: "candidate-ref-b",
    });
    const receiptA1 = pendingReceipt(router.receive(reqA1, obsA1));
    const receiptB = pendingReceipt(router.receive(reqB, obsB));

    source.addRecord(makeHandoff(first, "handoff-a1", 2));
    source.addRecord(makeAssignment({
      recordId: "record-a2",
      sequence: 3,
      bindingId: "bind-a2",
      revision: 2,
      workId: "work-a",
      attemptId: "attempt-2",
      actor: workerA2,
      scopeRef: "scope-ref-1",
      candidateRef: "candidate-ref-1",
    }));

    expect((await router.forward(receiptA1, obsA1)).outcome).toBe("stale");
    expect((await router.forward(receiptA1, obsA2)).outcome).toBe("stale");
    expect((await router.forward(receiptB, obsB)).outcome).toBe("delivered");
    const reqA2 = pendingReceipt(router.receive(
      requestFor("canary-new-a2", "work-a", "attempt-2", {
        scopeRef: "scope-ref-1",
        candidateRef: "candidate-ref-1",
      }),
      obsA2,
    ));
    expect((await router.forward(reqA2, obsA2)).outcome).toBe("delivered");

    expect(channels.deliveries).toHaveLength(2);
    expect(channels.deliveries[0].recipient).toEqual(workerB);
    expect(channels.deliveries[0].feedback.items[0].consumer).toContain(CANARY_B);
    expect(channels.deliveries[1].recipient).toEqual(workerA2);
    const aPayloads = channels.deliveries.filter((payload) =>
      sameRuntimeIdentity(payload.recipient, workerA) ||
      sameRuntimeIdentity(payload.recipient, workerA2)
    );
    expect(aPayloads).toHaveLength(1);
    expect(JSON.stringify(aPayloads)).not.toContain(CANARY_A1);
    expect(JSON.stringify(aPayloads)).not.toContain(CANARY_B);
    for (const payload of channels.deliveries) {
      expect(JSON.stringify(payload)).not.toContain(CANARY_A1);
    }
    expect(router.counts().outcomes).toMatchObject({ stale: 2, delivered: 2 });
    expect(router.counts().outcomes.closed).toBe(0);
  });

  it("closes a cancelled child, leaves the owner run active, never reopens it, and requires caller rights", async () => {
    const a = bindingFor(workerA);
    const b = bindingFor(workerB, {
      recordId: "record-b",
      bindingId: "bind-b",
      workId: "work-b",
    });
    const source = memorySource([a, b], [main, workerA, workerB]);
    const consents = new DeliveryConsents();
    grantReport(consents, "consent-a", workerA);
    grantReport(consents, "consent-b", workerB);
    grantReport(consents, "consent-main", main);
    const channels = harness();
    const router = createDeliveryRouter({
      callerSource: source.source,
      consentSource: consents,
      channels: channels.channels,
    });
    const obsA = observationFor(workerA);
    const obsB = observationFor(workerB);
    const obsMain = observationFor(main);
    const reqA = requestFor("child-a", "work-a", "attempt-1");
    const receiptA = pendingReceipt(router.receive(reqA, obsA));
    const receiptB = pendingReceipt(
      router.receive(requestFor("child-b", "work-b", "attempt-1"), obsB),
    );
    source.addRecord(makeHandoff(a, "handoff-a", 2));

    expect((await router.forward(receiptA, obsA)).outcome).toBe("closed");
    expect((await router.forward(receiptB, obsB)).outcome).toBe("delivered");
    expect(channels.deliveries).toHaveLength(1);
    expect(channels.deliveries[0].recipient).toEqual(workerB);

    const owner = pendingReceipt(router.receive(reqA, obsMain));
    expect(owner.plan.role).toBe("owner");
    const ownerResult = await router.forward(owner, obsMain);
    expect(ownerResult).toMatchObject({ outcome: "owner_run", role: "owner" });
    expect(channels.deliveries).toHaveLength(2);
    expect(channels.deliveries[1]).toMatchObject({
      recipient: main,
      role: "owner",
    });

    expect((await router.forward(
      pendingReceipt(router.receive(
        requestFor("child-a-late", "work-a", "attempt-1"),
        obsMain,
      )),
      obsMain,
    )).outcome).toBe("owner_run");
    expect(rejectedOutcome(
      router.receive(requestFor("child-a-after", "work-a", "attempt-1"), obsA),
    )).toBe("closed");
    expect(rejectedOutcome(
      router.receive(
        requestFor("child-a-unrelated", "work-a", "attempt-1"),
        observationFor(sub("unrelated", main)),
      ),
    )).toBe("binding_missing");
    expect(router.counts().outcomes).toMatchObject({
      closed: 1,
      delivered: 1,
      owner_run: 2,
    });
    expect(channels.wakes).toHaveLength(0);
  });

  it("treats a late terminal after replacement as stale and keeps the new attempt deliverable", async () => {
    const first = bindingFor(workerA, {
      recordId: "record-a1",
      bindingId: "bind-a1",
    });
    const replacement = makeAssignment({
      recordId: "record-a2",
      sequence: 2,
      bindingId: "bind-a2",
      revision: 2,
      workId: "work-a",
      attemptId: "attempt-2",
      actor: workerA2,
    });
    const source = memorySource(
      [first, replacement, makeHandoff(first, "handoff-a1-late", 5)],
      [main, workerA, workerA2],
    );
    const consents = new DeliveryConsents();
    grantReport(consents, "consent-a1", workerA);
    grantReport(consents, "consent-a2", workerA2);
    const channels = harness();
    const router = createDeliveryRouter({
      callerSource: source.source,
      consentSource: consents,
      channels: channels.channels,
    });
    const obsA1 = observationFor(workerA);
    const obsA2 = observationFor(workerA2);
    const newAttempt = pendingReceipt(router.receive(
      requestFor("new-attempt-delta", "work-a", "attempt-2"),
      obsA2,
    ));
    expect((await router.forward(newAttempt, obsA2)).outcome).toBe("delivered");
    const oldAttempt = router.receive(
      requestFor("old-attempt-delta", "work-a", "attempt-1"),
      obsA1,
    );
    expect(rejectedOutcome(oldAttempt)).toBe("stale");
    expect((await router.forward(oldAttempt, obsA1)).outcome).toBe("stale");
    const secondNew = pendingReceipt(router.receive(
      requestFor("new-attempt-delta-2", "work-a", "attempt-2"),
      obsA2,
    ));
    expect((await router.forward(secondNew, obsA2)).outcome).toBe("delivered");
    expect(channels.deliveries).toHaveLength(2);
    expect(router.counts().outcomes.stale).toBe(1);
  });

  it("handles reversed terminal records in both directions and duplicate terminal events", async () => {
    const assigned = bindingFor(workerA, {
      recordId: "record-a",
      sequence: 2,
    });
    const reversedSource = memorySource(
      [makeHandoff(assigned, "handoff-a", 1), assigned],
      [main, workerA],
    );
    const consents = new DeliveryConsents();
    grantReport(consents, "consent-a", workerA);
    const channels = harness();
    const router = createDeliveryRouter({
      callerSource: reversedSource.source,
      consentSource: consents,
      channels: channels.channels,
    });
    const obsA = observationFor(workerA);
    const oldTerminal = pendingReceipt(router.receive(
      requestFor("reversed-old", "work-a", "attempt-1"),
      obsA,
    ));
    expect((await router.forward(oldTerminal, obsA)).outcome).toBe("delivered");

    const closing = bindingFor(workerB, {
      recordId: "record-c",
      bindingId: "bind-c",
      workId: "work-c",
    });
    const closingSource = memorySource(
      [makeHandoff(closing, "handoff-c", 2), closing],
      [main, workerB],
    );
    const closingConsents = new DeliveryConsents();
    grantReport(closingConsents, "consent-b", workerB);
    const closingChannels = harness();
    const closingRouter = createDeliveryRouter({
      callerSource: closingSource.source,
      consentSource: closingConsents,
      channels: closingChannels.channels,
    });
    const obsB = observationFor(workerB);
    const reversedClose = closingRouter.receive(
      requestFor("reversed-close", "work-c", "attempt-1"),
      obsB,
    );
    expect(rejectedOutcome(reversedClose)).toBe("closed");
    expect((await closingRouter.forward(reversedClose, obsB)).outcome)
      .toBe("closed");
    expect((await closingRouter.forward(
      closingRouter.receive(
        requestFor("duplicate-close", "work-c", "attempt-1"),
        obsB,
      ),
      obsB,
    )).outcome).toBe("closed");
    expect(closingChannels.deliveries).toHaveLength(0);
    expect(closingRouter.counts().outcomes.closed).toBe(2);
  });

  it("delays a caller-context terminal until a prior assignment read and keeps owner rights", async () => {
    const assigned = bindingFor(workerA);
    const source = memorySource(
      [assigned, makeHandoff(assigned, "handoff-a", 2)],
      [main, workerA],
    );
    const consents = new DeliveryConsents();
    grantReport(consents, "consent-main", main);
    grantReport(consents, "consent-a", workerA);
    const channels = harness();
    const router = createDeliveryRouter({
      callerSource: source.source,
      consentSource: consents,
      channels: channels.channels,
    });
    const obsMain = observationFor(main);
    const obsA = observationFor(workerA);
    const request = requestFor("owner-delta", "work-a", "attempt-1");
    const receipt = pendingReceipt(router.receive(request, obsMain));
    expect(receipt.plan.role).toBe("owner");
    expect((await router.forward(receipt, obsMain)).outcome).toBe("owner_run");
    expect(channels.deliveries).toHaveLength(1);
    expect(channels.deliveries[0].recipient).toEqual(main);
    expect(rejectedOutcome(router.receive(request, obsA))).toBe("closed");
  });

  it("fails closed when parent, session, candidate, repo, view, consent, or revision changes mid-flight", async () => {
    const cases: Array<{
      expected: DeliveryOutcome;
      mutate: (
        setup: ReturnType<typeof activeSetup>,
        observation: DeliveryObservation,
      ) => void;
    }> = [
      {
        expected: "identity_mismatch",
        mutate: (_setup, observation) => {
          (observation.context.agent as Record<string, unknown>).parentId =
            "other-parent";
        },
      },
      {
        expected: "stale",
        mutate: (_setup, observation) => {
          observation.context.sessionManager = {
            getSessionId: () => "session-other",
          };
        },
      },
      {
        expected: "candidate_mismatch",
        mutate: (_setup, observation) => {
          observation.candidate = {
            view: "base_head",
            base_oid: BASE,
            head_oid: "4".repeat(40),
          };
        },
      },
      {
        expected: "repo_mismatch",
        mutate: (_setup, observation) => {
          observation.capabilities.repoKey = "wt-other-root";
        },
      },
      {
        expected: "view_mismatch",
        mutate: (_setup, observation) => {
          observation.capabilities.view = "index";
        },
      },
      {
        expected: "revoked",
        mutate: (setup) => {
          setup.consents.revoke("consent-a");
        },
      },
      {
        expected: "stale",
        mutate: (setup) => {
          setup.source.addRecord(makeAssignment({
            recordId: "record-a-rev2",
            sequence: 2,
            bindingId: "bind-a-rev2",
            revision: 2,
            workId: "work-a",
            attemptId: "attempt-1",
            actor: workerA,
            scopeRef: "scope-ref-1",
            candidateRef: "candidate-ref-1",
          }));
        },
      },
    ];
    for (const scenario of cases) {
      const setup = activeSetup();
      const observation = observationFor(workerA);
      const request = requestFor("drift-delta", "work-a", "attempt-1", {
        scopeRef: "scope-ref-1",
        candidateRef: "candidate-ref-1",
      });
      const receipt = pendingReceipt(setup.router.receive(request, observation));
      scenario.mutate(setup, observation);
      expect(await setup.router.forward(receipt, observation))
        .toMatchObject({ outcome: scenario.expected });
      expect(setup.channels.deliveries).toHaveLength(0);
    }

    const sessionSetup = activeSetup();
    const mutable = mutableSessionContext(workerA);
    const sessionObs = observationFor(workerA, {}, mutable.context);
    const sessionReceipt = pendingReceipt(sessionSetup.router.receive(
      requestFor("mutable-session", "work-a", "attempt-1", {
        scopeRef: "scope-ref-1",
        candidateRef: "candidate-ref-1",
      }),
      sessionObs,
    ));
    mutable.setSession("session-other");
    expect((await sessionSetup.router.forward(sessionReceipt, sessionObs)).outcome)
      .toBe("stale");
    expect(sessionSetup.channels.deliveries).toHaveLength(0);

    const absentSetup = activeSetup();
    const absent = absentSetup.router.receive(
      requestFor("capability-absent", "work-a", "attempt-1", {
        scopeRef: "scope-ref-1",
        candidateRef: "candidate-ref-1",
      }),
      observationFor(workerA, { installed: "absent" }),
    );
    expect(rejectedOutcome(absent)).toBe("unavailable");
  });

  it("distinguishes missing consent, revoked consent, and unverified next-turn channels", async () => {
    const records = [bindingFor(workerA, {
      scopeRef: "scope-ref-1",
      candidateRef: "candidate-ref-1",
    })];
    const source = memorySource(records, [main, workerA]);
    const consents = new DeliveryConsents();
    const channels = harness();
    const router = createDeliveryRouter({
      callerSource: source.source,
      consentSource: consents,
      channels: channels.channels,
    });
    const observation = observationFor(workerA);
    const request = requestFor("consent-delta", "work-a", "attempt-1", {
      scopeRef: "scope-ref-1",
      candidateRef: "candidate-ref-1",
    });
    const missing = router.receive(request, observation);
    expect(rejectedOutcome(missing)).toBe("consent_missing");
    expect((await router.forward(missing, observation)).outcome)
      .toBe("consent_missing");

    consents.grant({
      consentId: "consent-next",
      recipient: workerA,
      channel: "next_turn",
      repoKey: REPO,
      view: VIEW,
      scopeRef: "scope-ref-1",
      candidateRef: "candidate-ref-1",
    });
    expect(rejectedOutcome(router.receive(request, observation)))
      .toBe("channel_unverified");
    expect(channels.wakes).toHaveLength(0);
    expect(channels.deliveries).toHaveLength(0);

    const provenObs = observationFor(workerA, {
      nextTurn: { state: "ready", reason: "ready" },
    });
    const noPort = createDeliveryRouter({
      callerSource: source.source,
      consentSource: consents,
      channels: { report() {} },
    });
    expect(rejectedOutcome(noPort.receive(request, provenObs)))
      .toBe("channel_unavailable");

    grantReport(consents, "consent-report", workerA, {
      scopeRef: "scope-ref-1",
      candidateRef: "candidate-ref-1",
    });
    const fallback = pendingReceipt(router.receive(request, observation));
    expect(fallback.plan.channel).toBe("report");
    expect((await router.forward(fallback, observation)).outcome).toBe("delivered");
    expect(channels.deliveries).toHaveLength(1);
    expect(channels.wakes).toHaveLength(0);

    consents.revoke("consent-report");
    consents.revoke("consent-next");
    expect(rejectedOutcome(router.receive(request, observation))).toBe("revoked");
    consents.grant({
      consentId: "consent-wrong-repo",
      recipient: workerA,
      channel: "report",
      repoKey: "wt-wrong-root",
      view: VIEW,
    });
    expect(rejectedOutcome(router.receive(
      requestFor("wrong-repo-consent", "work-a", "attempt-1", {
        scopeRef: "scope-ref-1",
        candidateRef: "candidate-ref-1",
      }),
      observation,
    ))).toBe("revoked");
  });

  it("labels trusted-file replay, never mutates caller records, and fails closed on source errors", async () => {
    await withScratch(async (scratch) => {
      const observerRoot = join(scratch, "checkout");
      const callerRoot = join(scratch, "trusted-caller");
      mkdirSync(observerRoot, { recursive: true });
      const store = createTrustedFileCallerSource(callerRoot, observerRoot);
      observeFileStatus(store, main);
      observeFileStatus(store, workerA);
      const recordsPath = join(callerRoot, "caller-records.jsonl");
      writeFileSync(
        recordsPath,
        `${JSON.stringify(bindingFor(workerA))}\n`,
        "utf8",
      );
      const before = readFileSync(recordsPath);
      const consents = new DeliveryConsents();
      grantReport(consents, "consent-a", workerA);
      const channels = harness();
      const router = createDeliveryRouter({
        callerSource: store.source,
        consentSource: consents,
        channels: channels.channels,
      });
      const observation = observationFor(workerA);
      const request = requestFor("replay-delta", "work-a", "attempt-1");
      const receipt = pendingReceipt(router.receive(request, observation));
      expect(receipt.source).toBe("trusted_file_replay");
      const result = await router.forward(receipt, observation);
      expect(result).toMatchObject({
        outcome: "delivered",
        source: "trusted_file_replay",
      });
      expect(channels.deliveries[0].source).toBe("trusted_file_replay");
      expect(channels.deliveries[0].source).not.toBe("cas");
      expect(readFileSync(recordsPath).equals(before)).toBe(true);

      const replay = createDeliveryRouter({
        callerSource: store.source,
        consentSource: consents,
        channels: channels.channels,
      });
      const replayReceipt = pendingReceipt(replay.receive(request, observation));
      expect(replayReceipt.fingerprint).toBe(receipt.fingerprint);
      expect((await replay.forward(replayReceipt, observation)))
        .toMatchObject({ outcome: "delivered", source: "trusted_file_replay" });
    });

    const throwingSource: CallerRecordSource = {
      readFor() {
        throw new Error("source down");
      },
    };
    const consents = new DeliveryConsents();
    grantReport(consents, "consent-a", workerA);
    const broken = createDeliveryRouter({
      callerSource: throwingSource,
      consentSource: consents,
      channels: harness().channels,
    });
    expect(rejectedOutcome(broken.receive(
      requestFor("source-down", "work-a", "attempt-1"),
      observationFor(workerA),
    ))).toBe("source_unavailable");
  });

  it("handles channel failures without marking delivery and suppresses concurrent duplicates via a channel barrier", async () => {
    const records = [bindingFor(workerA)];
    const source = memorySource(records, [main, workerA]);
    const consents = new DeliveryConsents();
    grantReport(consents, "consent-a", workerA);
    let fail = true;
    const deliveries: DeliveryPayload[] = [];
    const channels: DeliveryChannelPort = {
      report(payload) {
        if (fail) throw new Error("channel down");
        deliveries.push(payload);
      },
    };
    const router = createDeliveryRouter({
      callerSource: source.source,
      consentSource: consents,
      channels,
    });
    const observation = observationFor(workerA);
    const receipt = pendingReceipt(router.receive(
      requestFor("channel-delta", "work-a", "attempt-1"),
      observation,
    ));
    expect((await router.forward(receipt, observation)).outcome)
      .toBe("channel_failed");
    expect(router.counts().delivered).toBe(0);
    expect(deliveries).toHaveLength(0);
    fail = false;
    expect((await router.forward(receipt, observation)).outcome).toBe("delivered");
    expect(router.counts().delivered).toBe(1);
    expect(deliveries).toHaveLength(1);

    const barrier = Promise.withResolvers<void>();
    const entered = Promise.withResolvers<void>();
    const barrierDeliveries: DeliveryPayload[] = [];
    const barrierRouter = createDeliveryRouter({
      callerSource: source.source,
      consentSource: consents,
      channels: {
        async report(payload) {
          barrierDeliveries.push(payload);
          entered.resolve();
          await barrier.promise;
        },
      },
    });
    const barrierRequest = requestFor("barrier-delta", "work-a", "attempt-1");
    const first = pendingReceipt(barrierRouter.receive(barrierRequest, observation));
    const second = pendingReceipt(barrierRouter.receive(barrierRequest, observation));
    const firstForward = barrierRouter.forward(first, observation);
    await entered.promise;
    const secondForward = barrierRouter.forward(second, observation);
    barrier.resolve();
    const outcomes = (await Promise.all([firstForward, secondForward]))
      .map((result) => result.outcome).sort();
    expect(outcomes).toEqual(["delivered", "duplicate_suppressed"]);
    expect(barrierDeliveries).toHaveLength(1);
    expect(barrierRouter.counts()).toMatchObject({
      delivered: 1,
      duplicateSuppressed: 1,
    });
  });

  it("validates consent records and does not count a prepared receipt as delivered", async () => {
    const consents = new DeliveryConsents();
    expect(() => consents.grant({
      consentId: "bad-channel",
      recipient: workerA,
      channel: "ui" as unknown as "report",
      repoKey: REPO,
      view: VIEW,
    })).toThrow("consent_invalid");
    grantReport(consents, "consent-a", workerA);
    expect(() => grantReport(consents, "consent-a", workerA))
      .toThrow("consent_conflict");
    expect(consents.readFor({ ...workerA, sessionId: "session-other" })).toEqual([]);
    expect(consents.readFor(workerA)).toHaveLength(1);
    expect(consents.revoke("missing-consent")).toBe(false);
    expect(consents.revokeRecipient(workerA)).toBe(1);
    expect(consents.readFor(workerA)[0].state).toBe("revoked");

    const { router, channels } = activeSetup();
    const receipt = pendingReceipt(router.receive(
      requestFor("prepared-only", "work-a", "attempt-1", {
        scopeRef: "scope-ref-1",
        candidateRef: "candidate-ref-1",
      }),
      observationFor(workerA),
    ));
    expect(receipt.fingerprint).toHaveLength(64);
    expect(channels.deliveries).toHaveLength(0);
    expect(router.counts()).toMatchObject({ delivered: 0, forwardCalls: 0 });
  });
});
