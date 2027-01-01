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
} from "./observer";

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
}

export interface OmpExtensionHandle {
  observer: ObserverHandle;
  guidance: GuidanceHandle;
}

const NO_CONSENTS: DeliveryConsentSource = { readFor: () => [] };

export function registerOmpExtension(
  api: OmpExtensionApi,
  options: OmpExtensionOptions = {},
): OmpExtensionHandle {
  const observer = registerOmpObserver(api, options.observer);
  const guidance = registerOmpGuidance(api, {
    consentSource: NO_CONSENTS,
    ...options.guidance,
    capabilityState: () => observer.capabilityState(),
  });
  return { observer, guidance };
}

export default function ompObserverExtension(api: unknown): void {
  registerOmpExtension(api as OmpExtensionApi);
}
