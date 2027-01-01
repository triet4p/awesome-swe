import { describe, expect, it } from "bun:test";
import {
  createDeliveryRouter,
  DeliveryConsents,
  deliveryCapabilities,
  feedbackFingerprint,
  type DeliveryObservation,
  type DeliveryRequest,
} from "../delivery";
import {
  projectFeedback,
  type FeedbackBinding,
} from "../feedback";
import {
  activeSetup,
  BASE,
  bindingFor,
  CANDIDATE,
  CANARY_A1,
  CANARY_B,
  contextFor,
  fullCapabilities,
  grantReport,
  harness,
  HEAD,
  main,
  makeAssignment,
  memorySource,
  nested,
  observationFor,
  pendingReceipt,
  rejectedOutcome,
  REPO,
  requestFor,
  sub,
  targetFor,
  VIEW,
  workerA,
  workerA2,
  workerB,
} from "./fixtures/delivery-harness";

describe("delivery routing cases", () => {
  it("uses next_turn only when the session capability reports proven non-triggering semantics", async () => {
    const snapshot = fullCapabilities({
      state: "not_ready",
      reason: "next_turn_semantics_unverified",
    });
    const capabilities = deliveryCapabilities(snapshot);
    expect(capabilities).toMatchObject({
      repoKey: REPO,
      sessionId: workerA.sessionId,
      view: VIEW,
    });
    expect(capabilities.nextTurn.state).toBe("not_ready");

    const records = [bindingFor(workerA)];
    const source = memorySource(records, [main, workerA]);
    const consents = new DeliveryConsents();
    consents.grant({
      consentId: "consent-next",
      recipient: workerA,
      channel: "next_turn",
      repoKey: REPO,
      view: VIEW,
    });
    const channels = harness();
    const router = createDeliveryRouter({
      callerSource: source.source,
      consentSource: consents,
      channels: channels.channels,
    });
    const t01Obs: DeliveryObservation = {
      context: contextFor(workerA),
      capabilities,
      candidate: CANDIDATE,
    };
    expect(rejectedOutcome(router.receive(
      requestFor("next-turn-unverified", "work-a", "attempt-1"),
      t01Obs,
    ))).toBe("channel_unverified");
    expect(channels.wakes).toHaveLength(0);
    expect(rejectedOutcome(router.receive(
      requestFor("next-turn-uncertain", "work-a", "attempt-1"),
      observationFor(workerA, {
        nextTurn: { state: "ready", reason: "next_turn_semantics_unverified" },
      }),
    ))).toBe("channel_unverified");

    const provenObs = observationFor(workerA, {
      nextTurn: { state: "ready", reason: "ready" },
    });
    const proven = pendingReceipt(router.receive(
      requestFor("next-turn-proven", "work-a", "attempt-1"),
      provenObs,
    ));
    expect(proven.plan.channel).toBe("next_turn");
    expect((await router.forward(proven, provenObs)).outcome).toBe("delivered");
    expect(channels.wakes).toHaveLength(1);
    expect(channels.wakes[0].channel).toBe("next_turn");
    expect(channels.deliveries).toHaveLength(0);
  });

  it("routes shared-candidate deltas only to active bindings with matching scope and to the caller", async () => {
    const records = [
      bindingFor(workerA, {
        workId: "work-shared",
        scopeRef: "scope-a",
        candidateRef: "candidate-shared",
      }),
      bindingFor(workerB, {
        recordId: "record-b",
        bindingId: "bind-b",
        workId: "work-shared",
        scopeRef: "scope-a",
        candidateRef: "candidate-shared",
      }),
    ];
    const source = memorySource(records, [main, workerA, workerB]);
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
    const request = requestFor("shared-delta", "work-shared", "attempt-1", {
      scopeRef: "scope-a",
      candidateRef: "candidate-shared",
    });
    const receiptA = pendingReceipt(router.receive(request, obsA));
    const receiptB = pendingReceipt(router.receive(request, obsB));
    expect(receiptA.plan.role).toBe("actor");
    expect(receiptB.plan.role).toBe("actor");
    expect((await router.forward(receiptA, obsA)).outcome).toBe("delivered");
    expect((await router.forward(receiptB, obsB)).outcome).toBe("delivered");
    expect(channels.deliveries).toHaveLength(2);
    expect(channels.deliveries.map((payload) => payload.recipient.actorId).sort())
      .toEqual(["worker-a", "worker-b"]);

    const owner = pendingReceipt(router.receive(request, obsMain));
    expect(owner.plan.role).toBe("owner");
    expect((await router.forward(owner, obsMain)).outcome).toBe("owner_run");
    expect(rejectedOutcome(router.receive(
      requestFor("shared-wrong-scope", "work-shared", "attempt-1", {
        scopeRef: "scope-other",
        candidateRef: "candidate-shared",
      }),
      obsA,
    ))).toBe("candidate_mismatch");
    expect(rejectedOutcome(router.receive(
      requestFor("shared-outsider", "work-shared", "attempt-1", {
        scopeRef: "scope-a",
        candidateRef: "candidate-shared",
      }),
      observationFor(sub("outsider", main)),
    ))).toBe("binding_missing");
  });

  it("rejects non-caller shared-candidate siblings and keeps caller owner_run", async () => {
    const records = [
      bindingFor(workerA, {
        scopeRef: "scope-a",
        candidateRef: "candidate-shared",
      }),
      bindingFor(workerB, {
        recordId: "record-b",
        bindingId: "bind-b",
        workId: "work-b",
        scopeRef: "scope-b",
        candidateRef: "candidate-shared",
      }),
    ];
    const source = memorySource(records, [main, workerA, workerB]);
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
    const obsB = observationFor(workerB);
    const obsMain = observationFor(main);
    expect(rejectedOutcome(router.receive(
      requestFor("shared-a-scoped", "work-a", "attempt-1", {
        scopeRef: "scope-a",
        candidateRef: "candidate-shared",
      }),
      obsB,
    ))).toBe("binding_mismatch");
    expect(rejectedOutcome(router.receive(
      requestFor("shared-candidate-wide", "work-a", "attempt-1", {
        candidateRef: "candidate-shared",
      }),
      obsB,
    ))).toBe("binding_missing");
    expect(channels.deliveries).toHaveLength(0);
    expect(router.counts()).toMatchObject({
      forwardCalls: 0,
      delivered: 0,
      ownerRun: 0,
      duplicateSuppressed: 0,
    });
    const owner = pendingReceipt(router.receive(
      requestFor("shared-owner", "work-a", "attempt-1", {
        candidateRef: "candidate-shared",
      }),
      obsMain,
    ));
    expect(owner.plan).toMatchObject({ role: "owner", outcome: "owner_run" });
    expect((await router.forward(owner, obsMain)).outcome).toBe("owner_run");
    expect(channels.deliveries).toHaveLength(1);
    expect(channels.deliveries[0].recipient).toEqual(main);
  });

  it("keeps same-candidateRef sibling canaries on their caller-only channels", async () => {
    const leadB = sub("lead-b", main);
    const siblingB = sub("worker-b-sibling", leadB);
    const records = [
      bindingFor(workerA, {
        scopeRef: "scope-a",
        candidateRef: "candidate-shared",
      }),
      bindingFor(leadB, {
        recordId: "record-lead",
        bindingId: "bind-lead",
        workId: "work-lead",
        scopeRef: "scope-b",
        candidateRef: "candidate-shared",
      }),
      bindingFor(siblingB, {
        recordId: "record-b",
        bindingId: "bind-b",
        workId: "work-b",
        scopeRef: "scope-b",
        candidateRef: "candidate-shared",
        caller: leadB,
      }),
    ];
    const source = memorySource(
      records,
      [main, workerA, leadB, siblingB],
    );
    const consents = new DeliveryConsents();
    grantReport(consents, "consent-a", workerA);
    grantReport(consents, "consent-b", siblingB);
    grantReport(consents, "consent-lead", leadB);
    grantReport(consents, "consent-main", main);
    const channels = harness();
    const router = createDeliveryRouter({
      callerSource: source.source,
      consentSource: consents,
      channels: channels.channels,
    });
    const deltaA = requestFor(
      `sibling-a-${CANARY_A1}`,
      "work-a",
      "attempt-1",
      { candidateRef: "candidate-shared" },
    );
    const obsB = observationFor(siblingB);
    const obsA = observationFor(workerA);
    const obsLead = observationFor(leadB);
    const obsMain = observationFor(main);

    expect(rejectedOutcome(router.receive(deltaA, obsB)))
      .toBe("binding_missing");
    expect(channels.deliveries).toHaveLength(0);
    expect(router.counts()).toMatchObject({
      forwardCalls: 0,
      delivered: 0,
      ownerRun: 0,
      duplicateSuppressed: 0,
    });

    const ownA = pendingReceipt(router.receive(deltaA, obsA));
    expect((await router.forward(ownA, obsA)).outcome).toBe("delivered");
    const ownerA = pendingReceipt(router.receive(deltaA, obsMain));
    expect(ownerA.plan).toMatchObject({ role: "owner", outcome: "owner_run" });
    expect((await router.forward(ownerA, obsMain)).outcome).toBe("owner_run");
    expect(channels.deliveries).toHaveLength(2);
    expect(JSON.stringify(channels.deliveries)).toContain(CANARY_A1);
    expect(JSON.stringify(channels.deliveries)).not.toContain(CANARY_B);

    const deltaB = requestFor(
      `sibling-b-${CANARY_B}`,
      "work-b",
      "attempt-1",
      { scopeRef: "scope-b", candidateRef: "candidate-shared" },
    );
    const ownB = pendingReceipt(router.receive(deltaB, obsB));
    expect((await router.forward(ownB, obsB)).outcome).toBe("delivered");
    const ownerB = pendingReceipt(router.receive(deltaB, obsLead));
    expect(ownerB.plan).toMatchObject({ role: "owner", outcome: "owner_run" });
    expect((await router.forward(ownerB, obsLead)).outcome).toBe("owner_run");
    expect(channels.deliveries).toHaveLength(4);
    expect(channels.deliveries.map((payload) => payload.recipient.actorId))
      .toEqual(["worker-a", "main-agent", siblingB.actorId, leadB.actorId]);
    expect(JSON.stringify(channels.deliveries[0])).toContain(CANARY_A1);
    expect(JSON.stringify(channels.deliveries[1])).toContain(CANARY_A1);
    expect(JSON.stringify(channels.deliveries[2])).toContain(CANARY_B);
    expect(JSON.stringify(channels.deliveries[3])).toContain(CANARY_B);
    expect(JSON.stringify(channels.deliveries[0])).not.toContain(CANARY_B);
    expect(JSON.stringify(channels.deliveries[1])).not.toContain(CANARY_B);
    expect(router.counts()).toMatchObject({
      forwardCalls: 4,
      delivered: 2,
      ownerRun: 2,
      duplicateSuppressed: 0,
    });
  });

  it("does not send an old shared-candidate attempt delta to its replacement attempt", async () => {
    const records = [
      bindingFor(workerA, {
        workId: "work-shared",
        attemptId: "attempt-1",
        scopeRef: "scope-a",
        candidateRef: "candidate-shared",
      }),
      bindingFor(workerA2, {
        recordId: "record-a2",
        sequence: 2,
        bindingId: "bind-a2",
        revision: 2,
        workId: "work-shared",
        attemptId: "attempt-2",
        scopeRef: "scope-a",
        candidateRef: "candidate-shared",
      }),
    ];
    const source = memorySource(records, [main, workerA, workerA2]);
    const consents = new DeliveryConsents();
    grantReport(consents, "consent-a", workerA);
    grantReport(consents, "consent-a2", workerA2);
    const channels = harness();
    const router = createDeliveryRouter({
      callerSource: source.source,
      consentSource: consents,
      channels: channels.channels,
    });
    const obsA2 = observationFor(workerA2);
    expect(rejectedOutcome(router.receive(
      requestFor("old-shared-attempt", "work-shared", "attempt-1", {
        scopeRef: "scope-a",
        candidateRef: "candidate-shared",
      }),
      obsA2,
    ))).toBe("stale");
    const current = pendingReceipt(router.receive(
      requestFor("new-shared-attempt", "work-shared", "attempt-2", {
        scopeRef: "scope-a",
        candidateRef: "candidate-shared",
      }),
      obsA2,
    ));
    expect((await router.forward(current, obsA2)).outcome).toBe("delivered");
    expect(channels.deliveries).toHaveLength(1);
    expect(channels.deliveries[0].recipient).toEqual(workerA2);
  });

  it("isolates sibling canaries, ignores consumer labels for routing, and fails closed on missing bindings", async () => {
    const records = [
      bindingFor(workerA),
      bindingFor(workerB, {
        recordId: "record-b",
        bindingId: "bind-b",
        workId: "work-b",
      }),
    ];
    const source = memorySource(records, [main, workerA, workerB, workerA2]);
    const consents = new DeliveryConsents();
    grantReport(consents, "consent-a", workerA);
    grantReport(consents, "consent-b", workerB);
    grantReport(consents, "consent-a2", workerA2);
    const channels = harness();
    const router = createDeliveryRouter({
      callerSource: source.source,
      consentSource: consents,
      channels: channels.channels,
    });
    const obsA = observationFor(workerA);
    const obsB = observationFor(workerB);
    const obsA2 = observationFor(workerA2);
    const canaryDelta = requestFor("sibling-b-" + CANARY_B, "work-b", "attempt-1");
    canaryDelta.feedback.items[0].consumer = `consumer-${CANARY_B}`;
    const crossA = router.receive(canaryDelta, obsA);
    expect(rejectedOutcome(crossA)).toBe("binding_mismatch");
    const crossA2 = router.receive(canaryDelta, obsA2);
    expect(rejectedOutcome(crossA2)).toBe("binding_missing");
    expect(channels.deliveries).toHaveLength(0);
    expect(JSON.stringify([crossA, crossA2])).not.toContain(CANARY_B);

    const ownB = pendingReceipt(router.receive(canaryDelta, obsB));
    const resultB = await router.forward(ownB, obsB);
    expect(resultB.outcome).toBe("delivered");
    expect(channels.deliveries).toHaveLength(1);
    expect(JSON.stringify(channels.deliveries[0])).toContain(CANARY_B);
    expect(JSON.stringify(resultB)).not.toContain(CANARY_B);
    expect(JSON.stringify(ownB)).not.toContain(CANARY_B);

    const consumerDriven = requestFor("consumer-label-check", "work-a", "attempt-1");
    consumerDriven.feedback.items[0].consumer = "consumer-SYNTHETIC-CANARY-LABEL";
    const ownedA = pendingReceipt(router.receive(consumerDriven, obsA));
    expect(ownedA.plan.recipient).toEqual(workerA);
    expect((await router.forward(ownedA, obsA)).outcome).toBe("delivered");

    const missingSource = createDeliveryRouter({
      consentSource: consents,
      channels: channels.channels,
    });
    expect(rejectedOutcome(missingSource.receive(
      requestFor("missing-binding", "work-a", "attempt-1"),
      obsA,
    ))).toBe("binding_missing");
  });

  it("handles nested callers, parent drift, and owner fallback without sibling fallback", async () => {
    const records = [makeAssignment({
      recordId: "record-n",
      sequence: 1,
      bindingId: "bind-n",
      revision: 1,
      workId: "work-n",
      attemptId: "attempt-1",
      actor: nested,
      caller: workerA,
      scopeRef: "scope-n",
      candidateRef: "candidate-n",
    })];
    const source = memorySource(records, [main, workerA, nested]);
    const consents = new DeliveryConsents();
    grantReport(consents, "consent-n", nested);
    grantReport(consents, "consent-a", workerA);
    grantReport(consents, "consent-a2", workerA2);
    const channels = harness();
    const router = createDeliveryRouter({
      callerSource: source.source,
      consentSource: consents,
      channels: channels.channels,
    });
    const obsN = observationFor(nested);
    const request = requestFor("nested-delta", "work-n", "attempt-1", {
      scopeRef: "scope-n",
      candidateRef: "candidate-n",
    });
    const nestedReceipt = pendingReceipt(router.receive(request, obsN));
    expect(nestedReceipt.plan.role).toBe("actor");
    expect((await router.forward(nestedReceipt, obsN)).outcome).toBe("delivered");
    const parentReceipt = pendingReceipt(
      router.receive(request, observationFor(workerA)),
    );
    expect(parentReceipt.plan.role).toBe("owner");
    expect((await router.forward(parentReceipt, observationFor(workerA))).outcome)
      .toBe("owner_run");
    expect(rejectedOutcome(router.receive(request, observationFor(workerA2))))
      .toBe("binding_missing");

    const driftObs = observationFor(nested);
    const driftReceipt = pendingReceipt(router.receive(
      requestFor("nested-drift", "work-n", "attempt-1", {
        scopeRef: "scope-n",
        candidateRef: "candidate-n",
      }),
      driftObs,
    ));
    (driftObs.context.agent as Record<string, unknown>).parentId = "worker-other";
    expect((await router.forward(driftReceipt, driftObs)).outcome)
      .toBe("identity_mismatch");
    expect(channels.deliveries).toHaveLength(2);
  });

  it("consumes the projected feedback shape and rejects candidate mismatches", async () => {
    const report = {
      schema: "aw-swe-plan/1",
      candidate: { view: "base_head", base_oid: BASE, head_oid: HEAD },
      plan: {
        obligations: [{
          obligation_id: "OB-1",
          rule_id: "DEP-001",
          version: 1,
          source: "rules/dep.toml",
          class: "advisory",
          consumer: "caller",
          state: "selected",
        }],
        actions: [{
          action_id: "ACT-1",
          obligation_ids: ["OB-1"],
          action: "guide",
          lane: "delegated",
          required: false,
          reason: "review_guidance",
          scope: ["src/a.ts"],
        }],
        gaps: [],
      },
    };
    const projected = projectFeedback(report, CANDIDATE);
    if (!projected.ok) throw new Error("expected projected feedback");
    const { router, channels } = activeSetup();
    const observation = observationFor(workerA);
    const request: DeliveryRequest = {
      feedback: projected.feedback,
      target: targetFor("work-a", "attempt-1", {
        scopeRef: "scope-ref-1",
        candidateRef: "candidate-ref-1",
      }),
    };
    const receipt = pendingReceipt(router.receive(request, observation));
    expect(receipt.fingerprint).toBe(feedbackFingerprint(projected.feedback));
    expect((await router.forward(receipt, observation)).outcome).toBe("delivered");
    expect(channels.deliveries[0].feedback).toEqual(projected.feedback);

    const otherCandidate: FeedbackBinding = {
      view: "base_head",
      base_oid: BASE,
      head_oid: "4".repeat(40),
    };
    expect(rejectedOutcome(router.receive(
      {
        feedback: { ...request.feedback, binding: otherCandidate },
        target: request.target,
      },
      observation,
    ))).toBe("candidate_mismatch");
  });
});
