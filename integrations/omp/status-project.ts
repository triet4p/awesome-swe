import {
  FEEDBACK_VIEW_SCHEMA,
  type FeedbackViewState,
  type FindingsView,
  type StatusCounts,
  type StatusEntitlement,
  type StatusGapEntry,
  type StatusProjection,
  type StatusProjectionInput,
  type StatusScope,
  type StatusView,
} from "./status-contract";
import {
  buildConfigView,
  buildCoverageView,
  buildExplainView,
  buildReportView,
  buildStopProjection,
  copyBinding,
  copyCandidate,
  copyGap,
  copyObservation,
  emptyGroups,
  emptyStateCounts,
  environmentGaps,
  healthFor,
  isBlockerGap,
  observationFrom,
  projectConnection,
  projectItem,
  safeToken,
  sanitizeQuery,
} from "./status-projection";

export function projectFeedbackStatus(
  input: StatusProjectionInput,
): StatusProjection {
  const snapshot = input.snapshot;
  const connection = projectConnection(snapshot);
  const config = buildConfigView(input.config, snapshot);
  const entitled = input.entitlement.entitled === true;
  const feedback = entitled ? input.feedback : null;
  const entitlement: StatusEntitlement = {
    entitled,
    outcome: input.entitlement.outcome,
    source: input.entitlement.source,
    ...(input.entitlement.role === undefined
      ? {}
      : { role: input.entitlement.role }),
    ...(input.entitlement.channel === undefined
      ? {}
      : { channel: input.entitlement.channel }),
  };
  const binding = entitled ? copyBinding(input.binding) : null;
  const candidate = feedback === null ? null : copyCandidate(feedback.binding);
  const items = feedback === null
    ? []
    : feedback.items.map((item) => projectItem(item));
  const feedbackGaps: StatusGapEntry[] = [];
  for (const item of items) {
    if (item.gap === null) continue;
    feedbackGaps.push({
      source: "feedback_item",
      reason_code: item.gap.reason_code,
      scope: item.gap.scope,
      next_step: item.gap.next_step,
      blocker: isBlockerGap(item.gap.reason_code),
      obligation_id: item.obligation_id,
      action_id: item.action_id,
    });
  }
  if (feedback !== null) {
    for (const gap of feedback.gaps) {
      const copied = copyGap(gap);
      if (!copied) continue;
      feedbackGaps.push({
        source: "feedback_plan",
        ...copied,
        blocker: isBlockerGap(copied.reason_code),
      });
    }
  }
  const callerBlockers: StatusGapEntry[] = entitled
    ? input.blockers.map((blocker) => ({
      source: "caller" as const,
      reason_code: safeToken(blocker.reason_code, 128) ?? "filtered",
      scope: safeToken(blocker.scope ?? "caller_boundary", 128) ?? "filtered",
      next_step: safeToken(blocker.next_step ?? "resolve_required_incomplete", 128) ??
        "filtered",
      blocker: true,
    }))
    : [];
  const envGaps = environmentGaps(input, connection);
  const gaps: StatusGapEntry[] = [
    ...feedbackGaps,
    ...callerBlockers,
    ...envGaps,
  ];
  const byState = emptyStateCounts();
  for (const item of items) byState[item.state] += 1;
  const measured = items.filter((item) => item.measured).length;
  const blockers = byState.blocked + callerBlockers.length +
    feedbackGaps.filter((gap) => gap.blocker).length;
  const counts: StatusCounts = {
    total: items.length,
    by_state: byState,
    measured,
    unmeasured: items.length - measured,
    blockers,
    findings: byState.blocked + byState.incomplete,
    gaps: gaps.length,
    feedback_gaps: feedbackGaps.length,
    environment_gaps: envGaps.length,
    caller_blockers: callerBlockers.length,
    coverage_loss: byState.coverage_loss,
    pending: byState.unmeasured + byState.pending_review + byState.incomplete,
    pending_review: byState.pending_review,
    advisory: byState.advisory,
    resolved: byState.resolved,
    skipped: byState.skipped,
    stale: 0,
  };
  const health = healthFor(entitlement, counts);
  counts.stale = health === "stale" ? 1 : 0;
  const observation = copyObservation(input.observation);
  const limits = [...input.limits];
  if (!entitled) limits.push(`feedback_not_presented:${entitlement.outcome}`);
  if (feedback === null && entitled) limits.push("feedback_not_available");
  const scope: StatusScope = {
    view: safeToken(snapshot.view) ?? "filtered",
    repo_key: connection.repo_key,
    session_id: connection.session_id,
    source: entitlement.source,
  };
  const actor = input.actor === null ? null : { ...input.actor };
  const state: FeedbackViewState = {
    actor,
    scope,
    candidate,
    binding,
    entitlement,
    health,
    counts,
    queue: observationFrom(observation),
    observations: observation,
    feedback_available: feedback !== null,
    feedback_fingerprint: feedback === null
      ? null
      : safeToken(input.feedbackFingerprint, 128) ?? null,
    consumer_needs_action: feedback === null
      ? null
      : feedback.consumer_needs_action === true,
    items,
    gaps,
    limits,
  };
  const groups = emptyGroups();
  for (const item of items) groups[item.state].push(item);
  const sanitizedQuery = sanitizeQuery(input.query);
  const views = {
    status: {
      scope,
      connection,
      health,
      counts,
      queue: state.queue,
      entitlement,
      environment_gaps: envGaps,
      config_effective: config.effective,
      limits: [...limits],
    } satisfies StatusView,
    findings: {
      health,
      counts,
      groups,
      limits: [...limits],
    } satisfies FindingsView,
    explain: buildExplainView(state, input.query),
    coverage: buildCoverageView(state),
    report: buildReportView(state),
  };
  return {
    schema: FEEDBACK_VIEW_SCHEMA,
    view: input.view,
    query: sanitizedQuery.query,
    state,
    connection,
    views,
    config,
    stop: buildStopProjection(state, input.stopRequested),
  };
}

