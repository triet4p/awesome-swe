import {
  FEEDBACK_ITEM_STATES,
  type ProjectedFeedbackItem,
  type StatusCounts,
  type StatusGapEntry,
  type StatusProjection,
  type StatusViewName,
  type StopEntry,
} from "./status-contract";

function countLine(counts: StatusCounts): string {
  return `total=${counts.total} measured=${counts.measured} unmeasured=${counts.unmeasured} blockers=${counts.blockers} findings=${counts.findings} gaps=${counts.gaps} feedback_gaps=${counts.feedback_gaps} environment_gaps=${counts.environment_gaps} coverage_loss=${counts.coverage_loss} pending_review=${counts.pending_review} advisory=${counts.advisory} resolved=${counts.resolved} skipped=${counts.skipped}`;
}

function renderGapLine(gap: StatusGapEntry): string {
  const ref = [
    gap.obligation_id === undefined ? "" : ` obligation=${gap.obligation_id}`,
    gap.action_id === undefined ? "" : ` action=${gap.action_id}`,
  ].join("");
  return `- [${gap.source}${gap.blocker ? ":blocker" : ""}] reason=${gap.reason_code} scope=${gap.scope} next_step=${gap.next_step}${ref}`;
}

function renderItemLine(item: ProjectedFeedbackItem): string {
  const actual = item.actual === null
    ? "unmeasured"
    : `${item.actual.status}/${item.actual.coverage}(${item.actual.reason})`;
  const gap = item.gap === null
    ? "none"
    : `${item.gap.reason_code}@${item.gap.scope}(${item.gap.next_step})`;
  return `- [${item.state}:${item.kind}] obligation=${item.obligation_id} action=${item.action_id} class=${item.requested.class} requested=${item.requested.action}/${item.requested.lane}/${item.requested.obligation_state} rule=${item.source.rule_id}@v${item.source.version} locator=${item.source.locator} scope=${item.scope.join(",") || "none"} actual=${actual} origin=${item.origin ?? "none"} gap=${gap} next_step=${item.next_step ?? "none"}`;
}

export { safeToken as safeStatusToken };

export function renderStatusLine(projection: StatusProjection): string {
  const state = projection.state;
  const counts = state.counts;
  return [
    "aw-swe",
    `view=${projection.view}`,
    `repo=${state.scope.repo_key ?? "repo-pending"}`,
    `health=${state.health}`,
    `blockers=${counts.blockers}`,
    `gaps=${counts.gaps}`,
    `pending=${counts.pending}`,
    `coverage-loss=${counts.coverage_loss}`,
    `pending-review=${counts.pending_review}`,
    `advisory=${counts.advisory}`,
    `resolved=${counts.resolved}`,
    state.entitlement.entitled
      ? `access=entitled:${state.entitlement.role ?? "unknown"}`
      : `access=${state.entitlement.outcome}`,
  ].join(" · ");
}

export function renderViewText(
  projection: StatusProjection,
  view: StatusViewName,
): string {
  if (view === "config") {
    const lines = [
      "aw-swe config",
      "read_only=true",
      ...projection.config.sources.map((source) =>
        `- key=${source.key} source=${source.source} present=${source.present} effective=${source.effective}`
      ),
      `effective config=${projection.config.effective.config} observer_enabled=${projection.config.effective.observer_enabled}`,
      `capability installed=${projection.config.capability.installed} loaded=${projection.config.capability.loaded} handshake=${projection.config.capability.handshake} view=${projection.config.capability.view}`,
      projection.config.fixes.length === 0
        ? "fixes: none"
        : `fixes: ${projection.config.fixes.join("; ")}`,
      `limits: ${projection.state.limits.length === 0 ? "none" : projection.state.limits.join(",")}`,
    ];
    return lines.join("\n");
  }
  const state = projection.state;
  if (view === "status") {
    const status = projection.views.status;
    const caps = status.connection.capabilities;
    const lines = [
      "aw-swe status",
      `scope view=${status.scope.view} repo_key=${status.scope.repo_key ?? "none"} session=${status.scope.session_id ?? "none"} source=${status.scope.source}`,
      `access entitled=${state.entitlement.entitled} outcome=${state.entitlement.outcome} role=${state.entitlement.role ?? "none"} channel=${state.entitlement.channel ?? "none"}`,
      `connection installed=${status.connection.installed} loaded=${status.connection.loaded} handshake=${status.connection.handshake} observer_batch=${caps.observer_batch.state}:${caps.observer_batch.reason} prepare=${caps.prepare.state}:${caps.prepare.reason} ui_status=${caps.ui_status.state}:${caps.ui_status.reason} ui_notify=${caps.ui_notify.state}:${caps.ui_notify.reason} command=${caps.command.state}:${caps.command.reason} rpc=${caps.rpc.state}:${caps.rpc.reason}`,
      `health=${state.health}`,
      countLine(state.counts),
      `queue tool_intents=${state.queue.tool_intents} tool_results=${state.queue.tool_results} unobserved_intents=${state.queue.unobserved_intents} caller_records=applied:${state.queue.caller_records.applied},pending:${state.queue.caller_records.pending},stale:${state.queue.caller_records.stale},rejected:${state.queue.caller_records.rejected}`,
      `feedback available=${state.feedback_available} fingerprint=${state.feedback_fingerprint ?? "none"} consumer_needs_action=${state.consumer_needs_action ?? "none"}`,
      status.environment_gaps.length === 0
        ? "environment_gaps: none"
        : [
          "environment_gaps:",
          ...status.environment_gaps.map(renderGapLine),
        ].join("\n"),
      `limits: ${state.limits.length === 0 ? "none" : state.limits.join(",")}`,
    ];
    if (projection.stop.requested) {
      const stop = projection.stop;
      lines.push(
        `stop allowed=${stop.allowed} decision=${stop.decision} meaning=${stop.meaning}`,
      );
      const groups: Array<[string, StopEntry[]]> = [
        ["blockers", stop.blockers],
        ["gaps", stop.gaps],
        ["pending", stop.pending],
        ["coverage_loss", stop.coverage_loss],
        ["advisory", stop.advisory],
      ];
      for (const [label, entries] of groups) {
        if (entries.length === 0) continue;
        lines.push(
          `stop_${label}: ${
            entries.map((entry) =>
              `${entry.reason_code}@${entry.scope ?? "none"}`
            ).join(", ")
          }`,
        );
      }
    }
    return lines.join("\n");
  }
  if (view === "findings") {
    const findings = projection.views.findings;
    const lines = [
      "aw-swe findings",
      `health=${findings.health}`,
      countLine(findings.counts),
    ];
    for (const itemState of FEEDBACK_ITEM_STATES) {
      const group = findings.groups[itemState];
      if (group.length === 0) continue;
      lines.push(`${itemState} (${group.length}):`);
      for (const item of group) lines.push(renderItemLine(item));
    }
    if (findings.counts.total === 0) lines.push("items: none");
    lines.push(
      `limits: ${findings.limits.length === 0 ? "none" : findings.limits.join(",")}`,
    );
    return lines.join("\n");
  }
  if (view === "explain") {
    const explain = projection.views.explain;
    const lines = [
      "aw-swe explain",
      `query=${explain.query ?? "none"} found=${explain.found}`,
    ];
    for (const item of explain.matches) lines.push(renderItemLine(item));
    if (!explain.found) lines.push("matches: none");
    lines.push(
      `limits: ${explain.limits.length === 0 ? "none" : explain.limits.join(",")}`,
    );
    return lines.join("\n");
  }
  if (view === "coverage") {
    const coverage = projection.views.coverage;
    const lines = [
      "aw-swe coverage",
      `requested=${coverage.counts.requested} measured=${coverage.counts.measured} unmeasured=${coverage.counts.unmeasured} discharged=${coverage.counts.discharged} not_discharged=${coverage.counts.not_discharged} not_applicable=${coverage.counts.not_applicable} gaps=${coverage.counts.gaps}`,
      `provenance cold=${coverage.counts.provenance.cold} reuse=${coverage.counts.provenance.reuse} join=${coverage.counts.provenance.join} miss_gap=${coverage.counts.provenance.miss_gap} none=${coverage.counts.provenance.none}`,
    ];
    for (const item of coverage.items) {
      const actual = item.actual === null
        ? "unmeasured"
        : `${item.actual.status}/${item.actual.coverage}`;
      lines.push(
        `- obligation=${item.obligation_id} action=${item.action_id} requested=${item.action}/${item.lane}/required:${item.required}/class:${item.class}/state:${item.obligation_state} coverage_state=${item.state} measured=${item.measured} actual=${actual} coverage=${item.coverage} provenance=${item.provenance} origin=${item.origin ?? "none"} gap=${item.gap === null ? "none" : `${item.gap.reason_code}@${item.gap.scope}`} next_step=${item.next_step ?? "none"}`,
      );
    }
    if (coverage.items.length === 0) lines.push("rows: none");
    lines.push(
      `limits: ${coverage.limits.length === 0 ? "none" : coverage.limits.join(",")}`,
    );
    return lines.join("\n");
  }
  const report = projection.views.report;
  const candidate = report.candidate === null
    ? "none"
    : `${report.candidate.view}:${report.candidate.base_oid ?? "none"}:${report.candidate.head_oid ?? "none"}`;
  const lines = [
    "aw-swe report",
    `candidate=${candidate} boundary=${report.boundary_id ?? "none"} source=${report.source}`,
    `health=${report.health}`,
    countLine(report.counts),
  ];
  if (report.evidence.length === 0) lines.push("evidence: none");
  for (const entry of report.evidence) {
    const actual = entry.actual === null
      ? "unmeasured"
      : `${entry.actual.status}/${entry.actual.coverage}(${entry.actual.reason})`;
    lines.push(
      `- evidence obligation=${entry.obligation_id} action=${entry.action_id} rule=${entry.rule_id}@v${entry.version} locator=${entry.locator} state=${entry.state} actual=${actual} origin=${entry.origin ?? "none"} scope=${entry.scope.join(",") || "none"} next_step=${entry.next_step ?? "none"}`,
    );
  }
  if (report.gaps.length > 0) {
    lines.push("gaps:");
    for (const gap of report.gaps) lines.push(renderGapLine(gap));
  }
  lines.push(
    `limits: ${report.limits.length === 0 ? "none" : report.limits.join(",")}`,
  );
  return lines.join("\n");
}
