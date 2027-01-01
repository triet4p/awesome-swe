import { type OmpExtensionApi, registerOmpObserver } from "./observer";

export { registerOmpObserver } from "./observer";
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

export default function ompObserverExtension(api: unknown): void {
  registerOmpObserver(api as OmpExtensionApi);
}
