import {
  BINARY_ENV,
  ROOT_ENV,
  processEnvironment,
  readTrustedObserverConfig,
} from "./config";
import {
  CallerCorrelation,
  type CallerBindingView,
  type CallerRecordSource,
  type RuntimeActorIdentity,
  readOmpSessionIdentity,
  toRuntimeActorIdentity,
} from "./correlation";
import {
  createDeliveryRouter,
  deliveryCapabilities,
  type DeliveryChannelPort,
  type DeliveryConsentSource,
  type DeliveryObservation,
  type DeliverySourceLabel,
  type DeliveryTarget,
} from "./delivery";
import {
  feedbackFingerprint,
  validFeedback,
  validFeedbackBinding,
  validIdentifier,
} from "./delivery-contract";
import type { GuidanceTargetInput } from "./guidance-contract";
import { asRecord } from "./observation";
import type {
  OmpContext,
  OmpExtensionApi,
  StatusRecord,
} from "./observer";
import type { SessionCapabilitySnapshot } from "./session";
import {
  FEEDBACK_VIEW_SCHEMA,
  STATUS_KEY,
  STATUS_VIEWS,
  type StatusBlockerInput,
  type StatusConfigFieldState,
  type StatusConfigInput,
  type StatusEntitlement,
  type StatusInput,
  type StatusPresentation,
  type StatusProjection,
  type StatusReport,
  type StatusSource,
  type StatusUiPresentation,
  type StatusViewName,
} from "./status-contract";
import { projectFeedbackStatus } from "./status-project";
import { applyStatusRecord, createStatusObservation } from "./status-record";
import {
  copyObservation,
  safeStatusToken,
  statusActorFrom,
} from "./status-projection";
import { renderStatusLine, renderViewText } from "./status-render";

export * from "./status-contract";
export { projectFeedbackStatus } from "./status-project";
export { applyStatusRecord, createStatusObservation } from "./status-record";
export { renderStatusLine, renderViewText } from "./status-render";

export interface StatusExtensionApi extends OmpExtensionApi {
  registerCommand?(
    name: string,
    options: {
      description?: string;
      handler: (args: string, context: OmpContext) => Promise<void> | void;
    },
  ): void;
}

export interface StatusOptions {
  callerSource?: CallerRecordSource;
  consentSource: DeliveryConsentSource;
  feedbackSource?: StatusSource;
  capabilityState: () => SessionCapabilitySnapshot;
  environment?: Record<string, string | undefined>;
  report?: (report: StatusReport) => void;
  sourceLabel?: DeliverySourceLabel;
}

export type StatusWiringOptions = Omit<StatusOptions, "capabilityState">;

export interface StatusHandleCounts {
  presentations: number;
  refreshes: number;
  stops: number;
  uiPresented: number;
  headlessReports: number;
}

export interface StatusHandle {
  observe(record: StatusRecord): void;
  present(
    view: StatusViewName,
    query: string | undefined,
    context: OmpContext,
    options?: { stop?: boolean },
  ): StatusPresentation;
  command(args: string, context: OmpContext): StatusPresentation;
  stop(context: OmpContext): StatusPresentation;
  refresh(context: OmpContext): void;
  counts(): StatusHandleCounts;
  commandRegistered: boolean;
}

function readLiveBinding(
  source: CallerRecordSource | undefined,
  actor: RuntimeActorIdentity,
): { binding?: CallerBindingView; sourceUnavailable?: boolean } {
  if (!source) return {};
  let snapshot;
  try {
    snapshot = source.readFor(actor);
    if (
      !snapshot || !Array.isArray(snapshot.records) ||
      !Array.isArray(snapshot.observedIdentities)
    ) return { sourceUnavailable: true };
  } catch {
    return { sourceUnavailable: true };
  }
  const correlation = new CallerCorrelation();
  correlation.beginRead();
  for (const record of snapshot.records) {
    correlation.accept(record, actor, snapshot.observedIdentities);
  }
  const binding = correlation.activeBindingFor(actor);
  return binding === undefined ? {} : { binding };
}

function validTargetInput(
  target: GuidanceTargetInput | undefined,
): GuidanceTargetInput | undefined {
  if (
    !target || !validIdentifier(target.workId) ||
    !validIdentifier(target.attemptId)
  ) return undefined;
  if (
    target.scopeRef !== undefined && !validIdentifier(target.scopeRef)
  ) return undefined;
  if (
    target.candidateRef !== undefined &&
    !validIdentifier(target.candidateRef)
  ) return undefined;
  return {
    workId: target.workId,
    attemptId: target.attemptId,
    ...(target.scopeRef === undefined ? {} : { scopeRef: target.scopeRef }),
    ...(target.candidateRef === undefined
      ? {}
      : { candidateRef: target.candidateRef }),
  };
}

function targetFrom(
  snapshot: SessionCapabilitySnapshot,
  fields: GuidanceTargetInput,
): DeliveryTarget {
  return {
    repoKey: typeof snapshot.repo_key === "string" ? snapshot.repo_key : "",
    view: snapshot.view,
    workId: fields.workId,
    attemptId: fields.attemptId,
    ...(fields.scopeRef === undefined ? {} : { scopeRef: fields.scopeRef }),
    ...(fields.candidateRef === undefined
      ? {}
      : { candidateRef: fields.candidateRef }),
  };
}

function configFieldState(
  environment: Record<string, string | undefined>,
  key: string,
  otherKey: string,
): StatusConfigFieldState {
  const value = environment[key];
  if (typeof value !== "string" || value.length === 0) return "missing";
  return readTrustedObserverConfig({
    [key]: value,
    [otherKey]: "/",
  }).ok
    ? "configured"
    : "not_absolute";
}

function readConfigInput(
  environment: Record<string, string | undefined>,
): StatusConfigInput {
  const binary = configFieldState(environment, BINARY_ENV, ROOT_ENV);
  const root = configFieldState(environment, ROOT_ENV, BINARY_ENV);
  const config = binary === "configured" && root === "configured"
    ? "available"
    : binary === "missing" || root === "missing"
    ? "missing"
    : "not_absolute";
  return { binary, root, config };
}

function uiUnavailableReason(
  hasUI: unknown,
  capabilityReason: string,
): string {
  if (hasUI !== true) {
    return hasUI === false ? "no_ui_mode" : "ui_presence_unconfirmed";
  }
  return safeStatusToken(capabilityReason) ?? "filtered";
}

function presentUi(
  context: OmpContext,
  snapshot: SessionCapabilitySnapshot,
  projection: StatusProjection,
  statusOnly: boolean,
): StatusUiPresentation {
  const ui = asRecord(context.ui);
  const rawHasUI = context.hasUI;
  const hasUI = rawHasUI === true;
  const statusCap = snapshot.capabilities.ui_status;
  const notifyCap = snapshot.capabilities.ui_notify;
  const statusReady = hasUI && statusCap.state === "ready" &&
    typeof ui?.setStatus === "function";
  const notifyReady = hasUI && notifyCap.state === "ready" &&
    typeof ui?.notify === "function";
  const info: StatusUiPresentation = {
    ready: statusReady || notifyReady,
    presented: false,
    status_presented: false,
  };
  if (!notifyReady) {
    info.notify_reason = uiUnavailableReason(rawHasUI, notifyCap.reason);
  }
  if (!statusReady) {
    info.status_reason = uiUnavailableReason(rawHasUI, statusCap.reason);
  }
  if (statusReady) {
    try {
      (ui?.setStatus as (key: string, text: string | undefined) => void).call(
        ui,
        STATUS_KEY,
        renderStatusLine(projection),
      );
      info.status_presented = true;
    } catch {
      info.status_reason = "ui_call_failed";
    }
  }
  if (statusOnly || !notifyReady) return info;
  const warning = projection.state.health === "blocked" ||
    projection.state.health === "gap" ||
    projection.state.health === "coverage_loss" ||
    projection.state.health === "stale" ||
    projection.state.health === "unavailable";
  try {
    (ui?.notify as (
      message: string,
      type?: "info" | "warning" | "error",
    ) => void).call(
      ui,
      renderViewText(projection, projection.view),
      warning ? "warning" : "info",
    );
    info.presented = true;
  } catch {
    info.notify_reason = "ui_call_failed";
  }
  return info;
}

export function createStatusPresenter(options: StatusOptions): StatusHandle {
  const sourceLabel: DeliverySourceLabel = options.sourceLabel === "cas"
    ? "cas"
    : "trusted_file_replay";
  const reportSink = options.report ??
    ((report: StatusReport) => {
      console.error(`[aw-swe-omp-status] ${JSON.stringify(report)}`);
    });
  let observed = createStatusObservation();
  const counters: StatusHandleCounts = {
    presentations: 0,
    refreshes: 0,
    stops: 0,
    uiPresented: 0,
    headlessReports: 0,
  };

  function readActor(context: OmpContext): RuntimeActorIdentity | undefined {
    const identity = readOmpSessionIdentity(context);
    return identity ? toRuntimeActorIdentity(identity) : undefined;
  }

  function readInput(
    actor: RuntimeActorIdentity | undefined,
  ): StatusInput | undefined {
    if (!actor || !options.feedbackSource) return undefined;
    try {
      const input = options.feedbackSource.readFor(actor);
      return input && typeof input === "object" ? input : undefined;
    } catch {
      return undefined;
    }
  }

  function renderPresentation(
    view: StatusViewName,
    query: string | undefined,
    context: OmpContext,
    mode: "present" | "refresh" | "stop",
    extraLimits: readonly string[] = [],
  ): StatusPresentation {
    const snapshot = options.capabilityState();
    const observation = copyObservation(observed);
    const actorIdentity = readActor(context);
    const environment = options.environment ?? processEnvironment();
    const config = readConfigInput(environment);
    const limits = [...extraLimits];
    let feedback = null;
    let fingerprint: string | null = null;
    let binding = null;
    let entitlement: StatusEntitlement = {
      entitled: false,
      outcome: actorIdentity
        ? "feedback_unavailable"
        : "identity_unavailable",
      source: sourceLabel,
    };
    const input = readInput(actorIdentity);
    if (actorIdentity && input) {
      if (
        !validFeedback(input.feedback) ||
        !validFeedbackBinding(input.candidate)
      ) {
        entitlement = {
          entitled: false,
          outcome: "invalid_input",
          source: sourceLabel,
        };
        limits.push("feedback_invalid");
      } else {
        fingerprint = feedbackFingerprint(input.feedback);
        const live = readLiveBinding(options.callerSource, actorIdentity);
        if (live.sourceUnavailable) {
          entitlement = {
            entitled: false,
            outcome: "source_unavailable",
            source: sourceLabel,
          };
          limits.push("caller_source_unavailable");
        } else {
          let targetFields: GuidanceTargetInput | undefined;
          if (live.binding) targetFields = live.binding;
          else if (input.target !== undefined) {
            targetFields = validTargetInput(input.target);
          }
          if (!targetFields) {
            entitlement = {
              entitled: false,
              outcome: "binding_missing",
              source: sourceLabel,
            };
          } else {
            const channels: DeliveryChannelPort = {
              report() {
                throw new Error("status_report_channel_not_used");
              },
            };
            const router = createDeliveryRouter({
              ...(options.callerSource === undefined
                ? {}
                : { callerSource: options.callerSource }),
              consentSource: options.consentSource,
              channels,
              sourceLabel,
            });
            const observationInput: DeliveryObservation = {
              context,
              capabilities: deliveryCapabilities(snapshot),
              candidate: input.candidate,
            };
            const receipt = router.receive({
              feedback: input.feedback,
              target: targetFrom(snapshot, targetFields),
            }, observationInput);
            if (receipt.status === "pending") {
              entitlement = {
                entitled: true,
                outcome: receipt.plan.outcome,
                role: receipt.plan.role,
                channel: receipt.plan.channel,
                source: sourceLabel,
              };
              feedback = input.feedback;
              binding = receipt.plan.binding;
            } else {
              entitlement = {
                entitled: false,
                outcome: receipt.outcome,
                source: sourceLabel,
              };
            }
          }
        }
      }
    }
    const blockers: readonly StatusBlockerInput[] =
      entitlement.entitled && input && Array.isArray(input.blockers)
        ? input.blockers
        : [];
    const projection = projectFeedbackStatus({
      view,
      query: query ?? null,
      actor: statusActorFrom(actorIdentity ?? null),
      snapshot,
      observation,
      entitlement,
      binding,
      feedback,
      feedbackFingerprint: fingerprint,
      blockers,
      stopRequested: mode === "stop",
      config,
      limits,
    });
    const text = renderViewText(projection, view);
    const ui = presentUi(context, snapshot, projection, mode === "refresh");
    const report: StatusReport = {
      schema: FEEDBACK_VIEW_SCHEMA,
      view,
      query: projection.query,
      projection,
      text,
      ui,
    };
    if (mode === "refresh") {
      counters.refreshes += 1;
      return report;
    }
    if (mode === "stop") counters.stops += 1;
    else counters.presentations += 1;
    counters.headlessReports += 1;
    if (ui.presented || ui.status_presented) counters.uiPresented += 1;
    reportSink(report);
    return report;
  }

  function present(
    view: StatusViewName,
    query: string | undefined,
    context: OmpContext,
    options: { stop?: boolean } = {},
  ): StatusPresentation {
    return renderPresentation(
      view,
      query,
      context,
      options.stop === true ? "stop" : "present",
    );
  }

  function command(args: string, context: OmpContext): StatusPresentation {
    const tokens = typeof args === "string"
      ? args.trim().split(/\s+/).filter((token) => token.length > 0)
      : [];
    const head = tokens[0]?.toLowerCase();
    if (head === undefined) {
      return renderPresentation("status", undefined, context, "present");
    }
    if ((STATUS_VIEWS as readonly string[]).includes(head)) {
      const query = tokens.slice(1).join(" ");
      return renderPresentation(
        head as StatusViewName,
        query.length === 0 ? undefined : query,
        context,
        "present",
      );
    }
    return renderPresentation(
      "status",
      undefined,
      context,
      "present",
      ["unknown_view"],
    );
  }

  function stop(context: OmpContext): StatusPresentation {
    return renderPresentation("status", undefined, context, "stop");
  }

  function refresh(context: OmpContext): void {
    renderPresentation("status", undefined, context, "refresh");
  }

  return {
    observe(record: StatusRecord): void {
      observed = applyStatusRecord(observed, record);
    },
    present,
    command,
    stop,
    refresh,
    counts: () => ({ ...counters }),
    commandRegistered: false,
  };
}

export function registerOmpStatus(
  api: StatusExtensionApi,
  options: StatusOptions,
): StatusHandle {
  const presenter = createStatusPresenter(options);
  if (typeof asRecord(api)?.on === "function") {
    api.on("session_start", (_event, context) => {
      presenter.refresh(context);
    });
    api.on("session_switch", (_event, context) => {
      presenter.refresh(context);
    });
    api.on("session_stop", (_event, context) => {
      presenter.stop(context);
    });
  }
  const commandRegistrar = asRecord(api)?.registerCommand;
  let commandRegistered = false;
  if (typeof commandRegistrar === "function") {
    (commandRegistrar as (
      name: string,
      commandOptions: {
        description?: string;
        handler: (args: string, context: OmpContext) => Promise<void> | void;
      },
    ) => void).call(api, "swe", {
      description: "Inspect aw-swe planner feedback state",
      handler: async (args: string, context: OmpContext) => {
        presenter.command(args, context);
      },
    });
    commandRegistered = true;
  }
  return { ...presenter, commandRegistered };
}
