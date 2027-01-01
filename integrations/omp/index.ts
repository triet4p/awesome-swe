import type { DeliveryConsentSource } from "./delivery";
import {
  type GuidanceHandle,
  type GuidanceWiringOptions,
  registerOmpGuidance,
} from "./guidance";
import {
  type OmpExtensionApi,
  type ObserverHandle,
  type ObserverOptions,
  registerOmpObserver,
  type StatusRecord,
} from "./observer";
import {
  type StatusHandle,
  type StatusWiringOptions,
  registerOmpStatus,
} from "./status";

export { registerOmpObserver } from "./observer";
export {
  createGuidanceInjector,
  DEFAULT_GUIDANCE_POLICY,
  GENERIC_GUIDANCE_TEXT,
  GUIDANCE_CUSTOM_TYPE,
  GUIDANCE_SCHEMA,
  registerOmpGuidance,
  renderScopedGuidance,
  selectGenericItems,
  selectScopedItems,
} from "./guidance";
export type {
  GuidanceActorKind,
  GuidanceChannelMessage,
  GuidanceCondition,
  GuidanceConfirmation,
  GuidanceConfirmOutcome,
  GuidanceCounts,
  GuidanceDecision,
  GuidanceHandle,
  GuidanceInput,
  GuidanceKind,
  GuidanceNotPrepared,
  GuidanceOptions,
  GuidancePolicy,
  GuidancePrepared,
  GuidancePrepareOutcome,
  GuidanceReport,
  GuidanceSource,
  GuidanceTargetInput,
  GuidanceWiringOptions,
} from "./guidance";
export type {
  CallerAssignmentRecord,
  CallerBindingRecord,
  CallerBindingView,
  CallerHandoffRecord,
  CallerRecordDisposition,
  CallerRecordSnapshot,
  CallerRecordSource,
  RuntimeActorIdentity,
} from "./correlation";
export type {
  ObserverHandle,
  ObserverOptions,
  OmpEventName,
  OmpExtensionApi,
  StatusRecord,
} from "./observer";
export type {
  CapabilityKey,
  CapabilityName,
  CapabilityReadiness,
  CapabilityState,
  CapabilityView,
  HandshakeState,
  InstallationState,
  LoadState,
  SessionCapabilitySnapshot,
} from "./session";
export {
  FEEDBACK_PLAN_SCHEMA,
  FEEDBACK_PLAN_VERIFICATION_SCHEMA,
  FEEDBACK_SCHEMA,
  projectFeedback,
  sameFeedbackBinding,
} from "./feedback";
export {
  createDeliveryRouter,
  DeliveryConsents,
  DELIVERY_SCHEMA,
  deliveryCapabilities,
  feedbackFingerprint,
} from "./delivery";
export type {
  DeliveryCapabilities,
  DeliveryChannel,
  DeliveryChannelPort,
  DeliveryConsentGrant,
  DeliveryConsentRecord,
  DeliveryConsentSource,
  DeliveryCounts,
  DeliveryObservation,
  DeliveryOutcome,
  DeliveryPayload,
  DeliveryPlan,
  DeliveryReceipt,
  DeliveryRequest,
  DeliveryResult,
  DeliveryRole,
  DeliveryRouterOptions,
  DeliverySourceLabel,
  DeliveryTarget,
} from "./delivery";
export {
  createStatusPresenter,
  FEEDBACK_VIEW_SCHEMA,
  projectFeedbackStatus,
  registerOmpStatus,
  renderStatusLine,
  renderViewText,
  STATUS_KEY,
  STATUS_VIEWS,
} from "./status";
export type {
  CoverageItem,
  CoverageView,
  ExplainView,
  FeedbackItemKind,
  FeedbackItemState,
  FeedbackProvenance,
  FeedbackViewState,
  FindingsView,
  ProjectedFeedbackItem,
  ReportEvidence,
  ReportView,
  StatusActor,
  StatusBlockerInput,
  StatusConfigFieldState,
  StatusConfigInput,
  StatusConfigSource,
  StatusConfigView,
  StatusConnection,
  StatusCounts,
  StatusEntitlement,
  StatusExtensionApi,
  StatusGapEntry,
  StatusGapSource,
  StatusHandle,
  StatusHandleCounts,
  StatusHealth,
  StatusInput,
  StatusObservation,
  StatusOptions,
  StatusPresentation,
  StatusProjection,
  StatusProjectionInput,
  StatusQueue,
  StatusReport,
  StatusScope,
  StatusSource,
  StatusUiPresentation,
  StatusView,
  StatusViewName,
  StatusWiringOptions,
  StopEntry,
  StopMeaning,
  StopProjection,
} from "./status";
export type {
  FeedbackActionKind,
  FeedbackActual,
  FeedbackBinding,
  FeedbackClass,
  FeedbackCoverage,
  FeedbackExecutionStatus,
  FeedbackGap,
  FeedbackInputSchema,
  FeedbackItem,
  FeedbackLane,
  FeedbackObligationState,
  FeedbackOrigin,
  FeedbackProjection,
  FeedbackProjectionResult,
  FeedbackRejection,
  FeedbackRequested,
  FeedbackSource,
} from "./feedback";

export interface OmpExtensionOptions {
  observer?: ObserverOptions;
  guidance?: GuidanceWiringOptions;
  status?: StatusWiringOptions;
}

export interface OmpExtensionHandle {
  observer: ObserverHandle;
  guidance: GuidanceHandle;
  status: StatusHandle;
}

const NO_CONSENTS: DeliveryConsentSource = { readFor: () => [] };

export function registerOmpExtension(
  api: OmpExtensionApi,
  options: OmpExtensionOptions = {},
): OmpExtensionHandle {
  let statusHandle: StatusHandle | undefined;
  const pendingRecords: StatusRecord[] = [];
  const userReport = options.observer?.report;
  const observer = registerOmpObserver(api, {
    ...options.observer,
    report: (record) => {
      if (statusHandle) statusHandle.observe(record);
      else pendingRecords.push(record);
      if (userReport) userReport(record);
      else console.error(`[aw-swe-omp-observer] ${JSON.stringify(record)}`);
    },
  });
  const status = registerOmpStatus(api, {
    consentSource: NO_CONSENTS,
    ...options.status,
    capabilityState: () => observer.capabilityState(),
  });
  statusHandle = status;
  for (const record of pendingRecords) status.observe(record);
  pendingRecords.length = 0;
  const guidance = registerOmpGuidance(api, {
    consentSource: NO_CONSENTS,
    ...options.guidance,
    capabilityState: () => observer.capabilityState(),
  });
  return { observer, guidance, status };
}

export default function ompObserverExtension(api: unknown): void {
  registerOmpExtension(api as OmpExtensionApi);
}
