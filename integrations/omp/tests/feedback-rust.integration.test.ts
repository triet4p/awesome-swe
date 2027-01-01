import { describe, expect, it } from "bun:test";
import {
  chmodSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { join } from "node:path";
import {
  FEEDBACK_SCHEMA,
  type FeedbackBinding,
  type FeedbackItem,
  type FeedbackProjection,
  projectFeedback,
} from "../feedback";
import {
  CANARY,
  PREVIEW_SCHEMA,
  type RawActual,
  type RawPlanReport,
  type RawPreview,
  buildFixture,
  buildScopes,
  callerConfig,
  readFixture,
  sha256File,
  spawn,
  workspaceRoot,
  writeCanaryLaunchers,
} from "./fixtures/feedback-harness";

const PLAN_SCHEMA = "aw-swe-plan/1";
const PLAN_VERIFICATION_SCHEMA = "aw-swe-plan-verification/1";
const PLAN_ACTUAL_SCHEMA = "aw-swe-plan-actual/1";
const VERIFICATION_ACTUAL_SCHEMA = "aw-swe-plan-actual-verification/1";

function project(report: unknown, binding: FeedbackBinding): FeedbackProjection {
  const result = projectFeedback(report, binding);
  if (!result.ok) {
    throw new Error(
      `projectFeedback rejected report: ${result.reason} (${result.field ?? "root"})`,
    );
  }
  return result.feedback;
}

function itemFor(feedback: FeedbackProjection, ruleId: string): FeedbackItem {
  const item = feedback.items.find((row) => row.source.rule_id === ruleId);
  if (!item) throw new Error(`projection has no item for rule ${ruleId}`);
  return item;
}

function actualOf(report: RawPlanReport): RawActual {
  if (!report.actual) throw new Error("report missing actual");
  return report.actual;
}

function expectNoCanary(text: string, label: string): void {
  expect(text.includes(CANARY), `${label} leaked the canary`).toBe(false);
}

const config = callerConfig();
mkdirSync(join(workspaceRoot, ".tmp"), { recursive: true });
const scratch = mkdtempSync(join(workspaceRoot, ".tmp", "omp-feedback-rust-"));
const canary = writeCanaryLaunchers(scratch);
const fixture = config.rootOverride !== undefined
  ? readFixture(config.rootOverride)
  : buildFixture(config.binary, scratch);
const { root, base, head } = fixture;
const binding: FeedbackBinding = { view: "base_head", base_oid: base, head_oid: head };

const aw = (args: string[]) => spawn(config.binary, args, canary.env);
const planArgs = (extra: string[]): string[] => [
  "plan",
  "--root",
  root,
  "--base",
  base,
  "--head",
  head,
  "--boundary",
  "deadline",
  ...extra,
];

const previewRun = aw(["preview", "--root", root, "--base", base, "--head", head, "--json"]);
if (previewRun.code !== 0 || previewRun.stderr !== "") {
  throw new Error(`preview failed: ${previewRun.stderr}`);
}
const previewReport = JSON.parse(previewRun.stdout) as RawPreview;
if (previewReport.schema !== PREVIEW_SCHEMA) {
  throw new Error(`preview emitted unexpected schema ${previewReport.schema}`);
}
expectNoCanary(previewRun.stdout, "preview stdout");
expectNoCanary(previewRun.stderr, "preview stderr");

const noRunRun = aw(planArgs(["--json"]));
if (noRunRun.code !== 0) {
  throw new Error(`no-run plan failed: ${noRunRun.stderr}`);
}
const noRunReport = JSON.parse(noRunRun.stdout) as RawPlanReport;
expectNoCanary(noRunRun.stdout, "no-run plan stdout");
expectNoCanary(noRunRun.stderr, "no-run plan stderr");

const runnerScratch = join(scratch, "runner-scratch");
mkdirSync(runnerScratch, { recursive: true });
const validSpecPath = join(scratch, "runner.json");
writeFileSync(
  validSpecPath,
  JSON.stringify({
    schema: "aw-swe-plan-runner/1",
    boundary: "deadline",
    base,
    head,
    runner: {
      executable: config.runner,
      version: "0.11.13",
      digest: sha256File(config.runner),
    },
    permissions: { native: true, external: false, model: false },
    scopes: buildScopes(noRunReport, previewReport),
    scratch: runnerScratch,
  }),
);

const missingToolScratch = join(scratch, "missing-tool-scratch");
mkdirSync(missingToolScratch, { recursive: true });
const missingToolDir = join(scratch, "missing-tool");
mkdirSync(missingToolDir, { recursive: true });
const dummyTool = join(
  missingToolDir,
  process.platform === "win32" ? "runner.exe" : "runner",
);
writeFileSync(dummyTool, "not a ruff binary\n");
if (process.platform !== "win32") chmodSync(dummyTool, 0o755);
const missingSpecPath = join(scratch, "runner-missing.json");
writeFileSync(
  missingSpecPath,
  JSON.stringify({
    schema: "aw-swe-plan-runner/1",
    boundary: "deadline",
    base,
    head,
    runner: { executable: dummyTool, version: "0.11.13" },
    permissions: { native: true, external: false, model: false },
    scopes: buildScopes(noRunReport, previewReport),
    scratch: missingToolScratch,
  }),
);

const coldRun = aw(planArgs([
  "--execute",
  "--runner-spec",
  validSpecPath,
  "--json",
]));
const coldReport = JSON.parse(coldRun.stdout) as RawPlanReport;
const markerAfterCold = existsSync(canary.marker);

const missingToolRun = aw(planArgs([
  "--execute",
  "--runner-spec",
  missingSpecPath,
  "--json",
]));
const missingToolReport = JSON.parse(missingToolRun.stdout) as RawPlanReport;
const markerAfterMissingTool = existsSync(canary.marker);

const stateDir = join(scratch, `state-${CANARY}`);
mkdirSync(stateDir);
const optInFirstRun = aw(planArgs([
  "--execute",
  "--runner-spec",
  validSpecPath,
  "--verification-state",
  stateDir,
  "--json",
]));
const optInFirstReport = JSON.parse(optInFirstRun.stdout) as RawPlanReport;
const optInSecondRun = aw(planArgs([
  "--execute",
  "--runner-spec",
  validSpecPath,
  "--verification-state",
  stateDir,
  "--json",
]));
const optInSecondReport = JSON.parse(optInSecondRun.stdout) as RawPlanReport;
const markerAfterOptIn = existsSync(canary.marker);
rmSync(stateDir, { recursive: true, force: true });

const missingGrantState = join(scratch, "state-missing-grant");
mkdirSync(missingGrantState);
const missingGrantRun = aw(planArgs([
  "--execute",
  "--verification-state",
  missingGrantState,
  "--json",
]));
const missingGrantReport = JSON.parse(missingGrantRun.stdout) as RawPlanReport;
const missingGrantStateEntries = readdirSync(missingGrantState);
const markerAfterMissingGrant = existsSync(canary.marker);

describe("headless Rust planner feedback projection", () => {
  it("projects a no-run report as gaps without measurements", () => {
    expect(noRunReport.schema).toBe(PLAN_SCHEMA);
    expect(noRunReport).not.toHaveProperty("actual");
    expect(noRunReport).not.toHaveProperty("feedback");
    const feedback = project(noRunReport, binding);
    expect(feedback.schema).toBe(FEEDBACK_SCHEMA);
    expect(feedback.binding).toEqual(binding);
    expect(feedback.consumer_needs_action).toBe(true);
    expect(feedback.items.length).toBe(noRunReport.plan.obligations.length);

    const cfg = itemFor(feedback, "CFG-002");
    expect(cfg.requested.action).toBe("report_gap");
    expect(cfg.requested.class).toBe("required");
    expect(cfg.actual).toBeNull();
    expect(cfg.origin).toBeNull();
    expect(cfg.gap).not.toBeNull();
    expect(cfg.gap?.next_step).toBe("grant_and_bind_execution_adapter");
    expect(cfg.next_step).toBe(cfg.gap?.next_step);
    expect(cfg.consumer_needs_action).toBe(true);

    const skipped = itemFor(feedback, "SCP-001");
    expect(skipped.requested.action).toBe("skip");
    expect(skipped.requested.obligation_state).toBe("skipped_not_applicable");
    expect(skipped.consumer_needs_action).toBe(false);
    expect(skipped.actual).toBeNull();
    expect(skipped.origin).toBeNull();
    expect(skipped.gap).toBeNull();
    expect(skipped.next_step).toBeNull();

    const advisory = itemFor(feedback, "DEP-004");
    expect(advisory.requested.class).toBe("advisory");
    expect(advisory.requested.action).toBe("report_gap");
    expect(advisory.gap).toEqual({
      reason_code: "missing_or_ambiguous_timing",
      scope: "ob-005-DEP-004:1/report_gap",
      next_step: "grant_and_bind_execution_adapter",
    });
    expect(advisory.consumer_needs_action).toBe(true);

    const projectedGaps = [
      ...feedback.items.flatMap((item) => item.gap ? [item.gap] : []),
      ...feedback.gaps,
    ];
    for (const gap of noRunReport.plan.gaps ?? []) {
      expect(projectedGaps).toContainEqual({
        reason_code: gap.reason_code,
        scope: gap.scope,
        next_step: gap.next_step,
      });
    }
    expect(projectedGaps.length)
      .toBeGreaterThanOrEqual((noRunReport.plan.gaps ?? []).length);
  }, 60_000);

  it("projects cold actual results and separates expected-red, missing tool, and coverage gaps", () => {
    expect(coldRun.code).toBe(2);
    expect(markerAfterCold).toBe(false);
    expectNoCanary(coldRun.stdout, "cold plan stdout");
    expectNoCanary(coldRun.stderr, "cold plan stderr");
    const coldActual = actualOf(coldReport);
    expect(coldReport.schema).toBe(PLAN_SCHEMA);
    expect(coldActual.schema).toBe(PLAN_ACTUAL_SCHEMA);
    expect(coldActual).not.toHaveProperty("verification_state");
    expect(coldActual).not.toHaveProperty("provenance");
    expect(coldReport).not.toHaveProperty("extensions");

    const cold = project(coldReport, binding);
    const red = itemFor(cold, "CFG-002");
    expect(red.requested).toEqual({
      action: "run",
      lane: "native",
      required: true,
      class: "required",
      obligation_state: "selected",
    });
    expect(red.actual).toEqual({
      status: "blocked",
      coverage: "discharged",
      reason: "observed_blocked",
    });
    expect(red.origin).toBe("ran");
    expect(red.gap).toBeNull();
    expect(red.next_step).toBe("address_findings");
    expect(red.consumer_needs_action).toBe(true);

    expect(missingToolRun.code).toBe(2);
    expect(markerAfterMissingTool).toBe(false);
    expectNoCanary(missingToolRun.stdout, "missing-tool plan stdout");
    expect(missingToolReport.schema).toBe(PLAN_SCHEMA);
    const missing = itemFor(project(missingToolReport, binding), "CFG-002");
    expect(missing.actual).toEqual({
      status: "incomplete",
      coverage: "not_discharged",
      reason: "required_incomplete",
    });
    expect(missing.origin).toBe("ran");
    expect(missing.gap).toEqual({
      reason_code: "required_incomplete",
      scope: "ob-002-CFG-002:1/run",
      next_step: "resolve_required_incomplete",
    });
    expect(missing.next_step).toBe("resolve_required_incomplete");
    expect(missing.consumer_needs_action).toBe(true);
    expect(missing.actual?.status).not.toBe(red.actual?.status);
    expect(missing.actual?.coverage).not.toBe(red.actual?.coverage);
    expect(missing.gap).not.toBeNull();
    expect(red.gap).toBeNull();

    const coverage = itemFor(cold, "SUP-001");
    expect(coverage.actual).toEqual({
      status: "pass",
      coverage: "not_discharged",
      reason: "coverage_not_discharged",
    });
    expect(coverage.gap).toEqual({
      reason_code: "coverage_not_discharged",
      scope: "ob-012-SUP-001:1/run",
      next_step: "complete_required_coverage",
    });
    expect(coverage.consumer_needs_action).toBe(true);

    const guide = itemFor(cold, "DEP-004");
    expect(guide.requested.action).toBe("guide");
    expect(guide.requested.lane).toBe("delegated");
    expect(guide.requested.required).toBe(false);
    expect(guide.requested.class).toBe("advisory");
    expect(guide.actual).toBeNull();
    expect(guide.origin).toBeNull();
    expect(guide.gap).toBeNull();
    expect(guide.consumer_needs_action).toBe(true);
    expect(guide.next_step).toBe("review_guidance");

    const reviewReport = structuredClone(coldReport);
    const guideAction = reviewReport.plan.actions.find((row) => row.action === "guide");
    if (!guideAction) throw new Error("cold report missing guide action");
    guideAction.action = "request_review";
    guideAction.action_id = guideAction.action_id.replace("/guide", "/request_review");
    guideAction.reason = "base_authority_review";
    const review = itemFor(project(reviewReport, binding), "DEP-004");
    expect(review.requested.action).toBe("request_review");
    expect(review.consumer_needs_action).toBe(true);
    expect(review.actual).toBeNull();
    expect(review.origin).toBeNull();
    expect(review.next_step).toBe("review_proposal");
  }, 120_000);

  it("projects opt-in provenance on the same input and keeps cold behavior default", () => {
    expect(optInFirstRun.code).toBe(2);
    expect(optInSecondRun.code).toBe(2);
    expect(markerAfterOptIn).toBe(false);
    const firstActual = actualOf(optInFirstReport);
    const secondActual = actualOf(optInSecondReport);
    expect(optInFirstReport.schema).toBe(PLAN_VERIFICATION_SCHEMA);
    expect(firstActual.schema).toBe(VERIFICATION_ACTUAL_SCHEMA);
    expect(optInSecondReport.schema).toBe(PLAN_VERIFICATION_SCHEMA);
    expect(secondActual.schema).toBe(VERIFICATION_ACTUAL_SCHEMA);
    expect((firstActual.provenance ?? []).some((row) => row.origin === "ran")).toBe(true);
    const secondOrigins = (secondActual.provenance ?? []).map((row) => row.origin);
    expect(secondOrigins).toContain("reused");
    expect(secondOrigins).not.toContain("ran");
    expect(firstActual.runner.process_count).toBeGreaterThan(0);
    expect(secondActual.runner.process_count).toBe(0);
    expect(firstActual.executed).toEqual(actualOf(coldReport).executed);
    expect(firstActual.findings).toEqual(actualOf(coldReport).findings);
    expect(secondActual.executed).toEqual(actualOf(coldReport).executed);
    expect(secondActual.findings).toEqual(actualOf(coldReport).findings);

    const coldFeedback = project(coldReport, binding);
    const firstFeedback = project(optInFirstReport, binding);
    const secondFeedback = project(optInSecondReport, binding);
    expect(firstFeedback).toEqual(coldFeedback);
    const expectedSecondItems = firstFeedback.items.map((item) =>
      item.source.rule_id === "CFG-002" ? { ...item, origin: "reused" as const } : item
    );
    expect(secondFeedback.items).toEqual(expectedSecondItems);
    expect(secondFeedback.gaps).toEqual(firstFeedback.gaps);

    const joinedReport = structuredClone(optInSecondReport);
    const joinedActual = joinedReport.actual;
    if (!joinedActual?.provenance?.[0]) throw new Error("provenance missing");
    joinedActual.provenance[0].origin = "joined";
    expect(itemFor(project(joinedReport, binding), "CFG-002").origin).toBe("joined");

    const actionKeyedReport = structuredClone(optInSecondReport);
    const actionKeyedActual = actionKeyedReport.actual;
    const cfgExecuted = actionKeyedActual?.executed.find(
      (row) => row.action_id.includes("CFG-002"),
    );
    if (!actionKeyedActual?.provenance?.[0] || !cfgExecuted) {
      throw new Error("provenance or executed row missing");
    }
    actionKeyedActual.provenance[0].action_id = cfgExecuted.action_id;
    expect(itemFor(project(actionKeyedReport, binding), "CFG-002").origin).toBe("reused");

    expectNoCanary(JSON.stringify(secondFeedback), "projection with state");
    expect(JSON.stringify(secondFeedback).includes(stateDir)).toBe(false);
  }, 180_000);

  it("rejects wrong schema, wrong candidate, and malformed input reports", () => {
    expect(projectFeedback({ ...noRunReport, schema: "aw-swe-plan/2" }, binding)).toEqual({
      ok: false,
      reason: "unsupported_schema",
      field: "schema",
    });
    const feedbackInput = projectFeedback({ ...coldReport, schema: FEEDBACK_SCHEMA }, binding);
    expect(feedbackInput.ok).toBe(false);
    if (!feedbackInput.ok) expect(feedbackInput.reason).toBe("unsupported_schema");

    const wrongCandidate = structuredClone(noRunReport);
    if (!wrongCandidate.candidate) throw new Error("candidate missing");
    wrongCandidate.candidate.head_oid = "f".repeat(40);
    const candidateResult = projectFeedback(wrongCandidate, binding);
    expect(candidateResult.ok).toBe(false);
    if (!candidateResult.ok) expect(candidateResult.reason).toBe("binding_mismatch");

    const wrongActual = structuredClone(coldReport);
    if (!wrongActual.actual) throw new Error("actual missing");
    wrongActual.actual.head_oid = "0".repeat(40);
    const actualResult = projectFeedback(wrongActual, binding);
    expect(actualResult.ok).toBe(false);
    if (!actualResult.ok) expect(actualResult.reason).toBe("binding_mismatch");

    const wrongExpected = projectFeedback(noRunReport, {
      view: "local",
      base_oid: null,
      head_oid: null,
    });
    expect(wrongExpected.ok).toBe(false);
    if (!wrongExpected.ok) expect(wrongExpected.reason).toBe("binding_mismatch");

    const invalidActual = structuredClone(coldReport);
    if (!invalidActual.actual) throw new Error("actual missing");
    invalidActual.actual.schema = "aw-swe-plan-actual/2";
    const invalidActualResult = projectFeedback(invalidActual, binding);
    expect(invalidActualResult.ok).toBe(false);
    if (!invalidActualResult.ok) expect(invalidActualResult.reason).toBe("invalid_report");

    const invalidAction = structuredClone(coldReport);
    invalidAction.plan.actions[0].action = "execute";
    const invalidActionResult = projectFeedback(invalidAction, binding);
    expect(invalidActionResult.ok).toBe(false);
    if (!invalidActionResult.ok) expect(invalidActionResult.reason).toBe("invalid_report");

    const missingGaps = structuredClone(noRunReport);
    delete missingGaps.plan.gaps;
    const missingGapsResult = projectFeedback(missingGaps, binding);
    expect(missingGapsResult.ok).toBe(false);
    if (!missingGapsResult.ok) expect(missingGapsResult.reason).toBe("invalid_report");

    const emptyInput = projectFeedback({}, binding);
    expect(emptyInput.ok).toBe(false);
    if (!emptyInput.ok) expect(emptyInput.reason).toBe("unsupported_schema");
  }, 60_000);

  it("keeps canaries out of projected feedback and preserves missing-grant gaps with zero spawn", () => {
    expect(missingGrantRun.code).toBe(2);
    expect(markerAfterMissingGrant).toBe(false);
    expect(missingGrantStateEntries).toEqual([]);
    expect(missingGrantRun.stderr).toContain("missing_runner_spec");
    expectNoCanary(missingGrantRun.stdout, "missing-grant plan stdout");
    expectNoCanary(missingGrantRun.stderr, "missing-grant plan stderr");
    const grantActual = actualOf(missingGrantReport);
    expect(missingGrantReport.schema).toBe(PLAN_VERIFICATION_SCHEMA);
    expect(grantActual.status).toBe("incomplete");
    expect(grantActual.executed).toEqual([]);
    expect(grantActual.provenance).toEqual([]);
    expect(grantActual.runner.process_count).toBe(0);

    const missingGrant = project(missingGrantReport, binding);
    expect(missingGrant.consumer_needs_action).toBe(true);
    const requiredGaps = missingGrant.items.filter(
      (item) => item.requested.required && item.requested.action === "report_gap",
    );
    expect(requiredGaps.length).toBeGreaterThan(0);
    for (const item of requiredGaps) {
      expect(item.actual).toBeNull();
      expect(item.origin).toBe("miss_gap");
      expect(item.gap).not.toBeNull();
      expect(item.next_step).toBe(item.gap?.next_step);
      expect(item.consumer_needs_action).toBe(true);
    }
    const cfg = itemFor(missingGrant, "CFG-002");
    expect(cfg.gap?.reason_code).toBe("missing_or_ambiguous_timing");
    expect(cfg.next_step).toBe("grant_and_bind_execution_adapter");
    const advisory = itemFor(missingGrant, "DEP-004");
    expect(advisory.gap).toEqual({
      reason_code: "missing_runner_spec",
      scope: "ob-005-DEP-004:1/report_gap",
      next_step: "grant_and_bind_execution_adapter",
    });
    expectNoCanary(JSON.stringify(missingGrant), "missing-grant projection");

    const injected = structuredClone(optInSecondReport);
    const injectedActual = injected.actual;
    if (!injectedActual) throw new Error("injected actual missing");
    injected.plan_id = CANARY;
    injectedActual.grant_id = CANARY;
    injectedActual.runner.name = CANARY;
    injectedActual.runner.version = CANARY;
    injectedActual.runner.digest = CANARY;
    if (!injectedActual.verification_state) throw new Error("state missing");
    injectedActual.verification_state.state_root = join(scratch, CANARY);
    for (const row of injectedActual.provenance ?? []) {
      row.detail = CANARY;
      row.original_run_ref = CANARY;
      row.identity_hash = CANARY;
      row.record_digest = CANARY;
      row.tool = CANARY;
      row.invoked_processes = 7;
    }
    for (const row of injectedActual.executed) {
      row.tool = CANARY;
      row.tool_version = CANARY;
      row.selection = CANARY;
      row.stage = CANARY;
      row.targets = [CANARY];
    }
    injectedActual.findings.push({
      rule_id: CANARY,
      severity: CANARY,
      path: CANARY,
      reason_code: CANARY,
    });
    for (const row of injected.plan.obligations) {
      row.deadline = CANARY;
      row.reasons = [CANARY];
    }
    for (const row of injected.plan.actions) {
      row.tool = CANARY;
      row.tool_version = CANARY;
      row.selection = CANARY;
      row.stage = CANARY;
      row.boundary = CANARY;
      row.prerequisites = [CANARY];
      row.targets = [CANARY];
    }
    const projected = project(injected, binding);
    expectNoCanary(JSON.stringify(projected), "projected feedback");
    expect(Object.keys(projected).sort()).toEqual([
      "binding",
      "consumer_needs_action",
      "gaps",
      "items",
      "schema",
    ]);
    expect(Object.keys(projected.items[0]).sort()).toEqual([
      "action_id",
      "actual",
      "consumer",
      "consumer_needs_action",
      "gap",
      "next_step",
      "obligation_id",
      "origin",
      "reason",
      "requested",
      "scope",
      "source",
    ]);
  }, 120_000);
});
