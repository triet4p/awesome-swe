import { describe, expect, it } from "bun:test";
import { join } from "node:path";
import { DeliveryConsents } from "../delivery";
import type { FeedbackBinding, FeedbackItem } from "../feedback";
import type { StatusRecord } from "../observer";
import {
  registerOmpStatus, renderStatusLine, STATUS_KEY,
  type StatusInput, type StatusReport,
} from "../status";
import { registerOmpExtension } from "../index";
import {
  contextFor, workerA, workerB, workspaceRoot,
} from "./fixtures/delivery-harness";
import {
  assignmentFor, grantFor, sourceWith,
} from "./fixtures/guidance-harness";
import {
  apiHarness, assertNoCanary, CANDIDATE, CANARY,
  capabilitySnapshotFor, ENV, feedbackOf, fire, headlessContext,
  item, mutableStatusSource, READY, requested, statusSetup,
  uiContext,
} from "./fixtures/feedback-view-harness";

describe("OMP feedback view projection", () => {
  it("presents the same projection in UI and headless on the same candidate for candidate, missing-tool, and pending-PR cases", () => {
    const cases: Array<{
      name: string;
      items: FeedbackItem[];
      expectedState: string;
      expectedHealth: string;
    }> = [
      {
        name: "candidate",
        items: [item("A", {
          requested: requested({
            action: "guide",
            lane: "delegated",
            required: false,
            class: "advisory",
          }),
          next_step: "review_guidance",
        })],
        expectedState: "advisory",
        expectedHealth: "advisory",
      },
      {
        name: "missing-tool",
        items: [item("T", {
          reason: "admission_gap",
          origin: "miss_gap",
          gap: {
            reason_code: "admission_gap",
            scope: "ACT-T",
            next_step: "bind_required_runner_tool",
          },
          next_step: "bind_required_runner_tool",
        })],
        expectedState: "gap",
        expectedHealth: "gap",
      },
      {
        name: "pending-pr",
        items: [item("PR", {
          reason: "pending_review",
          requested: requested({
            action: "request_review",
            lane: "delegated",
            required: false,
            class: "advisory",
          }),
          next_step: "review_proposal",
        })],
        expectedState: "pending_review",
        expectedHealth: "pending_review",
      },
    ];
    for (const testCase of cases) {
      const input: StatusInput = {
        feedback: feedbackOf(testCase.items),
        candidate: { ...CANDIDATE },
      };
      const uiSetup = statusSetup({
        actor: workerA,
        input,
        snapshot: capabilitySnapshotFor(workerA, true),
      });
      const headlessSetup = statusSetup({
        actor: workerA,
        input,
        snapshot: capabilitySnapshotFor(workerA, false),
      });
      const ui = uiContext(workerA);
      const headless = headlessContext(workerA);
      const uiResult = uiSetup.handle.present(
        "findings",
        undefined,
        ui.context,
      );
      const headlessResult = headlessSetup.handle.present(
        "findings",
        undefined,
        headless,
      );
      expect(uiResult.projection.state).toEqual(
        headlessResult.projection.state,
      );
      expect(uiResult.projection.views.findings).toEqual(
        headlessResult.projection.views.findings,
      );
      expect(uiResult.projection.views.explain).toEqual(
        headlessResult.projection.views.explain,
      );
      expect(uiResult.projection.views.coverage).toEqual(
        headlessResult.projection.views.coverage,
      );
      expect(uiResult.projection.views.report).toEqual(
        headlessResult.projection.views.report,
      );
      expect(uiResult.projection.config).toEqual(
        headlessResult.projection.config,
      );
      expect(uiResult.projection.stop).toEqual(headlessResult.projection.stop);
      expect(uiResult.text).toBe(headlessResult.text);
      expect(uiResult.projection.state.candidate).toEqual(CANDIDATE);
      expect(uiResult.projection.state.items).toHaveLength(1);
      expect(uiResult.projection.state.items[0].state).toBe(
        testCase.expectedState,
      );
      expect(uiResult.projection.state.health).toBe(testCase.expectedHealth);
      expect(uiResult.projection.views.findings.groups[
        testCase.expectedState as keyof typeof uiResult.projection.views.findings.groups
      ]).toHaveLength(1);

      expect(ui.calls.statuses).toHaveLength(1);
      expect(ui.calls.statuses[0].key).toBe(STATUS_KEY);
      expect(ui.calls.statuses[0].text).toBe(
        renderStatusLine(uiResult.projection),
      );
      expect(ui.calls.notifies).toHaveLength(1);
      expect(ui.calls.notifies[0].message).toBe(uiResult.text);
      expect(uiResult.ui.ready).toBe(true);
      expect(uiResult.ui.presented).toBe(true);
      expect(uiResult.ui.status_presented).toBe(true);
      expect(uiResult.ui.notify_reason).toBeUndefined();

      expect(headlessSetup.reports).toHaveLength(1);
      expect(headlessSetup.reports[0]).toEqual(headlessResult);
      expect(headlessResult.ui.presented).toBe(false);
      expect(headlessResult.ui.status_presented).toBe(false);
      expect(headlessResult.ui.notify_reason).toBe("no_ui_mode");
      expect(headlessResult.ui.status_reason).toBe("no_ui_mode");
      expect(headlessResult.text).not.toMatch(/\bclean\b|\bok\b/i);

      const uiStatus = uiSetup.handle.present(
        "status",
        undefined,
        ui.context,
      );
      const headlessStatus = headlessSetup.handle.present(
        "status",
        undefined,
        headless,
      );
      expect(uiStatus.projection.state).toEqual(
        headlessStatus.projection.state,
      );
      expect(renderStatusLine(uiStatus.projection)).toBe(
        renderStatusLine(headlessStatus.projection),
      );
      expect(uiStatus.projection.views.status.health).toBe(
        headlessStatus.projection.views.status.health,
      );
    }
  });

  it("keeps stale, resolved, and coverage-loss states distinct and unfaked", () => {
    const setup = statusSetup({
      actor: workerA,
      snapshot: capabilitySnapshotFor(workerA, true),
      input: {
        feedback: feedbackOf([
          item("R", {
            consumer_needs_action: false,
            actual: {
              status: "pass",
              coverage: "discharged",
              reason: "observed_clean",
            },
            origin: "reused",
            next_step: null,
          }),
          item("C", {
            actual: {
              status: "pass",
              coverage: "not_discharged",
              reason: "coverage_not_discharged",
            },
            origin: "ran",
            gap: {
              reason_code: "coverage_not_discharged",
              scope: "ACT-C",
              next_step: "complete_required_coverage",
            },
            next_step: "complete_required_coverage",
          }),
        ]),
        candidate: { ...CANDIDATE },
      },
    });
    const ui = uiContext(workerA);
    const result = setup.handle.present("findings", undefined, ui.context);
    expect(result.projection.state.counts.resolved).toBe(1);
    expect(result.projection.state.counts.coverage_loss).toBe(1);
    expect(result.projection.state.health).toBe("coverage_loss");
    expect(result.projection.views.findings.groups.resolved).toHaveLength(1);
    expect(result.projection.views.findings.groups.resolved[0].state).toBe(
      "resolved",
    );
    expect(result.projection.views.findings.groups.coverage_loss)
      .toHaveLength(1);
    expect(result.projection.views.findings.groups.coverage_loss[0].state)
      .toBe("coverage_loss");
    const coverage = result.projection.views.coverage;
    expect(coverage.counts.measured).toBe(2);
    expect(coverage.counts.discharged).toBe(1);
    expect(coverage.counts.not_discharged).toBe(1);
    expect(coverage.counts.provenance.reuse).toBe(1);
    expect(coverage.counts.provenance.cold).toBe(1);
    expect(
      result.projection.views.report.evidence.map((entry) => entry.state),
    ).toEqual(["resolved", "coverage_loss"]);
    const line = renderStatusLine(result.projection);
    expect(line).toContain("health=coverage_loss");
    expect(line).toContain("coverage-loss=1");
    expect(line).toContain("resolved=1");
    expect(line).not.toMatch(/\bclean\b|\bok\b/i);

    const otherCandidate: FeedbackBinding = {
      view: "base_head",
      base_oid: "3".repeat(40),
      head_oid: "4".repeat(40),
    };
    const staleSetup = statusSetup({
      actor: workerA,
      snapshot: capabilitySnapshotFor(workerA, true),
      input: {
        feedback: feedbackOf([item("S", { reason: CANARY })], CANDIDATE),
        candidate: otherCandidate,
      },
    });
    const stale = staleSetup.handle.present(
      "findings",
      undefined,
      uiContext(workerA).context,
    );
    expect(stale.projection.state.entitlement.entitled).toBe(false);
    expect(stale.projection.state.entitlement.outcome).toBe(
      "candidate_mismatch",
    );
    expect(stale.projection.state.health).toBe("stale");
    expect(stale.projection.state.counts.stale).toBe(1);
    expect(stale.projection.state.items).toHaveLength(0);
    expect(stale.projection.stop.meaning).toBe("stale");
    expect(stale.projection.stop.allowed).toBe(true);
    expect(renderStatusLine(stale.projection)).toContain("health=stale");
    assertNoCanary(stale.projection, "stale projection");
    assertNoCanary(stale.text, "stale text");
    assertNoCanary(stale.projection.views.status, "stale status view");
  });

  it("allows stop and preserves pending, gaps, and caller-reported blockers without blocking or waking", async () => {
    const feedback = feedbackOf([
      item("T", {
        reason: "admission_gap",
        origin: "miss_gap",
        gap: {
          reason_code: "admission_gap",
          scope: "ACT-T",
          next_step: "bind_required_runner_tool",
        },
        next_step: "bind_required_runner_tool",
      }),
      item("PR", {
        reason: "pending_review",
        requested: requested({
          action: "request_review",
          lane: "delegated",
          required: false,
          class: "advisory",
        }),
        next_step: "review_proposal",
      }),
      item("U"),
      item("B", {
        reason: "observed_blocked",
        actual: {
          status: "blocked",
          coverage: "discharged",
          reason: "observed_blocked",
        },
        next_step: "address_findings",
      }),
      item("A", {
        reason: "advisory_guidance",
        requested: requested({
          action: "guide",
          lane: "delegated",
          required: false,
          class: "advisory",
        }),
        next_step: "review_guidance",
      }),
      item("R", {
        consumer_needs_action: false,
        actual: {
          status: "pass",
          coverage: "discharged",
          reason: "observed_clean",
        },
        next_step: null,
      }),
    ]);
    const input: StatusInput = {
      feedback,
      candidate: { ...CANDIDATE },
      blockers: [{
        reason_code: "blocked_on_boundary",
        scope: "scope-a",
        next_step: "resolve_required_incomplete",
      }],
    };
    const setup = statusSetup({
      actor: workerA,
      snapshot: capabilitySnapshotFor(workerA, true),
      input,
    });
    const harness = apiHarness(true);
    const handle = registerOmpStatus(harness.api, {
      callerSource: setup.source.source,
      consentSource: setup.consents,
      feedbackSource: setup.feedbackSource,
      capabilityState: () => setup.snapshotHolder.current,
      environment: ENV,
      report: (report) => setup.reports.push(report),
    });
    expect(handle.commandRegistered).toBe(true);
    expect(harness.commands.has("swe")).toBe(true);
    const ui = uiContext(workerA);
    const stopResults = fire(
      harness.handlers,
      "session_stop",
      { type: "session_stop" },
      ui.context,
    );
    expect(stopResults.every((result) => result === undefined)).toBe(true);
    expect(harness.wakeCalls()).toBe(0);
    expect(setup.reports).toHaveLength(1);
    const stop = setup.reports[0];
    expect(stop.projection.stop.requested).toBe(true);
    expect(stop.projection.stop.allowed).toBe(true);
    expect(stop.projection.stop.decision).toBe("allow");
    expect(stop.projection.stop.meaning).toBe("blocked");
    expect(stop.projection.stop.blockers.map((entry) => entry.reason_code))
      .toEqual(expect.arrayContaining([
        "observed_blocked",
        "blocked_on_boundary",
      ]));
    expect(stop.projection.stop.gaps.map((entry) => entry.reason_code))
      .toEqual(expect.arrayContaining([
        "admission_gap",
        "blocked_on_boundary",
      ]));
    expect(stop.projection.stop.pending.map((entry) => entry.reason_code))
      .toEqual(expect.arrayContaining(["pending_review", "unmeasured"]));
    expect(stop.projection.stop.advisory.map((entry) => entry.reason_code))
      .toContain("review_guidance");
    expect(stop.projection.stop.resolved).toContain("OB-R");
    expect(stop.ui.presented).toBe(true);
    expect(stop.ui.status_presented).toBe(true);
    expect(ui.calls.statuses).toHaveLength(1);
    expect(ui.calls.notifies).toHaveLength(1);
    expect(ui.calls.notifies[0].message).toContain("blocked_on_boundary");
    expect(ui.calls.notifies[0].message).toContain("unmeasured");

    const command = harness.commands.get("swe");
    if (!command) throw new Error("swe command not registered");
    await command.handler("status", ui.context);
    const after = setup.reports[setup.reports.length - 1];
    expect(after.view).toBe("status");
    expect(after.projection.state.counts).toEqual(
      stop.projection.state.counts,
    );
    expect(after.projection.state.gaps).toEqual(stop.projection.state.gaps);
    expect(after.projection.state.health).toBe("blocked");
    expect(after.projection.stop.requested).toBe(false);

    setup.consents.revoke("consent-a");
    const revokedStop = fire(
      harness.handlers,
      "session_stop",
      { type: "session_stop" },
      ui.context,
    );
    expect(revokedStop.every((result) => result === undefined)).toBe(true);
    const staleStop = setup.reports[setup.reports.length - 1];
    expect(staleStop.projection.stop.allowed).toBe(true);
    expect(staleStop.projection.stop.meaning).toBe("stale");
    expect(staleStop.projection.state.items).toHaveLength(0);
  });

  it("presents config read-only from filtered sources and effective values", () => {
    const canaryEnvironment = {
      AW_SWE_OBSERVER_BINARY: join(workspaceRoot, CANARY, "aw-swe.exe"),
      AW_SWE_OBSERVER_ROOT: join(workspaceRoot, CANARY, "repo"),
    };
    const before = { ...canaryEnvironment };
    const configured = statusSetup({
      actor: workerA,
      snapshot: capabilitySnapshotFor(workerA, false),
      input: { feedback: feedbackOf([]), candidate: { ...CANDIDATE } },
      environment: canaryEnvironment,
    });
    const report = configured.handle.present(
      "config",
      undefined,
      headlessContext(workerA),
    );
    expect(report.projection.config.read_only).toBe(true);
    expect(report.projection.config.sources).toEqual([
      {
        key: "AW_SWE_OBSERVER_BINARY",
        source: "environment",
        present: true,
        effective: "configured",
      },
      {
        key: "AW_SWE_OBSERVER_ROOT",
        source: "environment",
        present: true,
        effective: "configured",
      },
    ]);
    expect(report.projection.config.effective).toEqual({
      config: "available",
      observer_enabled: true,
    });
    expect(report.projection.config.fixes).toEqual([]);
    expect(report.projection.config.capability).toEqual({
      installed: "unknown",
      loaded: "loaded",
      handshake: "compatible",
      view: "worktree",
    });
    expect(report.text).toContain("read_only=true");
    expect(canaryEnvironment).toEqual(before);
    assertNoCanary(report.projection, "config projection");
    assertNoCanary(report.text, "config text");
    assertNoCanary(configured.reports, "config reports");

    const missing = statusSetup({
      actor: workerA,
      snapshot: capabilitySnapshotFor(workerA, false),
      input: { feedback: feedbackOf([]), candidate: { ...CANDIDATE } },
      environment: {},
    });
    const missingReport = missing.handle.present(
      "config",
      undefined,
      headlessContext(workerA),
    );
    expect(missingReport.projection.config.effective).toEqual({
      config: "missing",
      observer_enabled: false,
    });
    expect(missingReport.projection.config.sources.every((source) =>
      !source.present && source.effective === "missing"
    )).toBe(true);
    expect(missingReport.projection.config.fixes.length).toBeGreaterThan(0);
    expect(
      missingReport.projection.views.status.environment_gaps
        .map((gap) => gap.reason_code),
    ).toContain("trusted_config_missing");

    const relative = statusSetup({
      actor: workerA,
      snapshot: capabilitySnapshotFor(workerA, false),
      input: { feedback: feedbackOf([]), candidate: { ...CANDIDATE } },
      environment: {
        AW_SWE_OBSERVER_BINARY: "relative/aw-swe",
        AW_SWE_OBSERVER_ROOT: join(workspaceRoot, "integrations", "omp"),
      },
    });
    const relativeReport = relative.handle.present(
      "config",
      undefined,
      headlessContext(workerA),
    );
    expect(relativeReport.projection.config.effective).toEqual({
      config: "not_absolute",
      observer_enabled: false,
    });
    expect(relativeReport.projection.config.sources).toEqual([
      {
        key: "AW_SWE_OBSERVER_BINARY",
        source: "environment",
        present: true,
        effective: "not_absolute",
      },
      {
        key: "AW_SWE_OBSERVER_ROOT",
        source: "environment",
        present: true,
        effective: "configured",
      },
    ]);
    expect(
      relativeReport.projection.views.status.environment_gaps
        .map((gap) => gap.reason_code),
    ).toContain("trusted_config_not_absolute");
  });

  it("gates presentation by live binding and consent and keeps sibling canaries out of UI and headless output", () => {
    const siblingCanaryItem = item("B", {
      obligation_id: `OB-${CANARY}`,
      action_id: `ACT-${CANARY}`,
      consumer: CANARY,
      reason: CANARY,
      scope: [`scope-b/${CANARY}.ts`],
      source: {
        rule_id: CANARY,
        version: 1,
        locator: `rules/${CANARY}.toml`,
      },
      next_step: "review_guidance",
    });
    const siblingRecords = [assignmentFor(workerB, "b", {
      workId: "work-b",
      attemptId: "attempt-1",
      scopeRef: "scope-b",
      candidateRef: "candidate-b",
    })];
    const sibling = statusSetup({
      actor: workerA,
      records: siblingRecords,
      snapshot: capabilitySnapshotFor(workerA, true),
      input: {
        feedback: feedbackOf([siblingCanaryItem], { ...CANDIDATE }),
        candidate: { ...CANDIDATE },
      },
    });
    const ui = uiContext(workerA);
    const uiResult = sibling.handle.present("findings", undefined, ui.context);
    expect(uiResult.projection.state.entitlement.entitled).toBe(false);
    expect(uiResult.projection.state.items).toHaveLength(0);
    expect(uiResult.projection.state.entitlement.outcome).toBe(
      "binding_missing",
    );
    expect(uiResult.projection.state.health).toBe("unavailable");
    assertNoCanary(uiResult.projection, "sibling projection");
    assertNoCanary(uiResult.text, "sibling ui text");
    assertNoCanary(ui.calls, "sibling ui calls");
    assertNoCanary(sibling.reports, "sibling headless report");
    const headlessResult = sibling.handle.present(
      "findings",
      undefined,
      headlessContext(workerA),
    );
    assertNoCanary(headlessResult.projection, "sibling headless projection");
    assertNoCanary(headlessResult.text, "sibling headless text");

    const live = statusSetup({
      actor: workerA,
      snapshot: capabilitySnapshotFor(workerA, true),
      input: {
        feedback: feedbackOf([item("A")], { ...CANDIDATE }),
        candidate: { ...CANDIDATE },
      },
    });
    live.handle.observe({
      status: "capability_incomplete",
      reason: "SYNTHETIC CANARY RECORD DO NOT EMIT",
    } as StatusRecord);
    live.handle.observe({
      status: "batch_result",
      outcome: "ok",
      event_count: 1,
      conflict_count: 0,
      extra: CANARY,
    } as unknown as StatusRecord);
    const before = live.handle.present("findings", undefined, ui.context);
    expect(before.projection.state.entitlement.entitled).toBe(true);
    expect(before.projection.state.items).toHaveLength(1);
    expect(before.projection.state.observations.capability_incomplete).toEqual([
      "filtered",
    ]);
    expect(before.projection.state.observations.batch?.event_count).toBe(1);
    assertNoCanary(before.projection, "observed projection");
    assertNoCanary(before.text, "observed text");

    live.consents.revoke("consent-a");
    const revoked = live.handle.present("findings", undefined, ui.context);
    expect(revoked.projection.state.entitlement.entitled).toBe(false);
    expect(revoked.projection.state.entitlement.outcome).toBe("revoked");
    expect(revoked.projection.state.health).toBe("stale");
    expect(revoked.projection.state.items).toHaveLength(0);
    expect(revoked.projection.stop.meaning).toBe("stale");

    live.feedbackSource.set({
      feedback: feedbackOf([item("A")], { ...CANDIDATE }),
      candidate: {
        view: "base_head",
        base_oid: "5".repeat(40),
        head_oid: "6".repeat(40),
      },
    });
    const switched = live.handle.present("findings", undefined, ui.context);
    expect(switched.projection.state.entitlement.outcome).toBe(
      "candidate_mismatch",
    );
    expect(switched.projection.state.health).toBe("stale");
    expect(switched.projection.state.items).toHaveLength(0);

    const noConsent = statusSetup({
      actor: workerA,
      consents: new DeliveryConsents(),
      snapshot: capabilitySnapshotFor(workerA, false),
      input: {
        feedback: feedbackOf([item("A")], { ...CANDIDATE }),
        candidate: { ...CANDIDATE },
      },
    });
    const denied = noConsent.handle.present(
      "findings",
      undefined,
      headlessContext(workerA),
    );
    expect(denied.projection.state.entitlement.outcome).toBe(
      "consent_missing",
    );
    expect(denied.projection.state.items).toHaveLength(0);
    expect(denied.projection.state.health).toBe("unavailable");
    expect(denied.projection.stop.meaning).toBe("unavailable");
  });

  it("registers the swe command only when registerCommand exists and routes views through one projection", async () => {
    const setup = statusSetup({
      actor: workerA,
      snapshot: capabilitySnapshotFor(workerA, true),
      input: {
        feedback: feedbackOf([item("A")], { ...CANDIDATE }),
        candidate: { ...CANDIDATE },
      },
    });
    const without = apiHarness(false);
    const noCommandHandle = registerOmpStatus(without.api, {
      callerSource: setup.source.source,
      consentSource: setup.consents,
      feedbackSource: setup.feedbackSource,
      capabilityState: () => setup.snapshotHolder.current,
      environment: ENV,
      report: (report) => setup.reports.push(report),
    });
    expect(noCommandHandle.commandRegistered).toBe(false);
    expect(without.commands.size).toBe(0);
    expect(without.handlers.get("session_start")?.length).toBe(1);
    expect(without.handlers.get("session_switch")?.length).toBe(1);
    expect(without.handlers.get("session_stop")?.length).toBe(1);

    const withCommand = apiHarness(true);
    const handle = registerOmpStatus(withCommand.api, {
      callerSource: setup.source.source,
      consentSource: setup.consents,
      feedbackSource: setup.feedbackSource,
      capabilityState: () => setup.snapshotHolder.current,
      environment: ENV,
      report: (report) => setup.reports.push(report),
    });
    expect(handle.commandRegistered).toBe(true);
    const command = withCommand.commands.get("swe");
    if (!command) throw new Error("swe command not registered");
    expect(typeof command.description).toBe("string");
    const ui = uiContext(workerA);
    const findings = await command.handler("findings", ui.context);
    expect(findings).toBeUndefined();
    expect(setup.reports[setup.reports.length - 1].view).toBe("findings");
    const explain = await command.handler("explain DEP-A", ui.context);
    expect(explain).toBeUndefined();
    const explained = setup.reports[setup.reports.length - 1];
    expect(explained.view).toBe("explain");
    expect(explained.query).toBe("DEP-A");
    expect(explained.projection.views.explain.found).toBe(true);
    expect(explained.projection.views.explain.matches).toHaveLength(1);
    const filteredQuery = await command.handler(
      `explain ${CANARY} WITH SPACES`,
      ui.context,
    );
    expect(filteredQuery).toBeUndefined();
    const filtered = setup.reports[setup.reports.length - 1];
    expect(filtered.query).toBeNull();
    expect(filtered.projection.views.explain.found).toBe(false);
    expect(filtered.projection.views.explain.limits).toContain(
      "explain_query_filtered",
    );
    assertNoCanary(filtered.projection, "filtered explain projection");
    assertNoCanary(filtered.text, "filtered explain text");
    await command.handler("report", ui.context);
    expect(setup.reports[setup.reports.length - 1].view).toBe("report");
    await command.handler("bogus", ui.context);
    const unknown = setup.reports[setup.reports.length - 1];
    expect(unknown.view).toBe("status");
    expect(unknown.projection.state.limits).toContain("unknown_view");
    await command.handler("", ui.context);
    expect(setup.reports[setup.reports.length - 1].view).toBe("status");
    expect(ui.calls.statuses.length).toBeGreaterThanOrEqual(5);
    expect(ui.calls.notifies.length).toBeGreaterThanOrEqual(5);
    expect(ui.calls.statuses.every((entry) =>
      entry.key === STATUS_KEY && typeof entry.text === "string"
    )).toBe(true);
  });

  it("wires observer StatusRecords into the status projection through the extension factory", async () => {
    const actor = workerA;
    const assignment = assignmentFor(actor, "a", {
      workId: "work-a",
      attemptId: "attempt-1",
      scopeRef: "scope-a",
      candidateRef: "candidate-a",
    });
    const source = sourceWith(actor, [assignment]);
    const consents = new DeliveryConsents();
    grantFor(consents, "consent-a", actor);
    const feedbackSource = mutableStatusSource({
      feedback: feedbackOf([item("A")], { ...CANDIDATE }),
      candidate: { ...CANDIDATE },
    });
    const harness = apiHarness(true);
    const statusReports: StatusReport[] = [];
    const extension = registerOmpExtension(harness.api, {
      observer: {
        environment: ENV,
        rootId: async () => "wt-fixture-root",
        sendBatch: async (envelopes) => ({
          ok: true,
          summary: {
            eventCount: envelopes.length,
            freshlyReconciled: true,
            conflictCount: 0,
          },
        }),
        report: () => {},
      },
      guidance: {
        callerSource: source.source,
        consentSource: consents,
      },
      status: {
        callerSource: source.source,
        consentSource: consents,
        feedbackSource,
        environment: ENV,
        report: (report) => statusReports.push(report),
      },
    });
    const context = contextFor(actor);
    fire(harness.handlers, "session_start", { type: "session_start" }, context);
    await extension.observer.whenIdle();
    const command = harness.commands.get("swe");
    if (!command) throw new Error("swe command not registered");
    await command.handler("status", context);
    expect(statusReports).toHaveLength(1);
    const report = statusReports[0];
    expect(report.projection.state.observations.records_seen)
      .toBeGreaterThanOrEqual(3);
    expect(report.projection.state.observations.last_status).toBe(
      "session_capability",
    );
    expect(report.projection.state.observations.batch).toMatchObject({
      outcome: "ok",
      event_count: 0,
      conflict_count: 0,
    });
    expect(
      report.projection.views.status.connection.capabilities.observer_batch,
    ).toEqual(READY);
    expect(report.projection.state.entitlement.entitled).toBe(true);
    expect(report.projection.state.items).toHaveLength(1);
    expect(report.projection.config.read_only).toBe(true);
    expect(report.ui.presented).toBe(false);
    expect(report.ui.notify_reason).toBe("ui_presence_unconfirmed");
  });
});
