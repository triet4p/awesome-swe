import type {
  CallerBindingView,
  RuntimeActorIdentity,
} from "./correlation";
import type {
  DeliveryChannel,
  DeliveryOutcome,
  DeliveryRole,
  DeliverySourceLabel,
} from "./delivery";
import type {
  FeedbackActual,
  FeedbackActionKind,
  FeedbackBinding,
  FeedbackClass,
  FeedbackGap,
  FeedbackItem,
  FeedbackLane,
  FeedbackObligationState,
  FeedbackOrigin,
  FeedbackProjection,
  FeedbackRequested,
} from "./feedback";
import type { GuidanceInput } from "./guidance-contract";
import type {
  CapabilityName,
  CapabilityReadiness,
  HandshakeState,
  InstallationState,
  LoadState,
  SessionCapabilitySnapshot,
} from "./session";

export const FEEDBACK_VIEW_SCHEMA = "aw-swe-feedback-view/1";
export const STATUS_KEY = "aw-swe-status";

export const STATUS_VIEWS = [
  "status",
  "findings",
  "explain",
  "coverage",
  "report",
  "config",
] as const;

export type StatusViewName = typeof STATUS_VIEWS[number];

export type FeedbackItemState =
  | "blocked"
  | "incomplete"
  | "coverage_loss"
  | "gap"
  | "pending_review"
  | "unmeasured"
  | "advisory"
  | "resolved"
  | "skipped";

export const FEEDBACK_ITEM_STATES: readonly FeedbackItemState[] = [
  "blocked",
  "incomplete",
  "coverage_loss",
  "gap",
  "pending_review",
  "unmeasured",
  "advisory",
  "resolved",
  "skipped",
];

export type FeedbackItemKind =
  | "finding"
  | "gap"
  | "pending"
  | "advisory"
  | "resolved"
  | "skipped";

export type StatusHealth =
  | "blocked"
  | "gap"
  | "incomplete"
  | "coverage_loss"
  | "pending_review"
  | "unmeasured"
  | "advisory"
  | "resolved"
  | "skipped"
  | "empty"
  | "stale"
  | "unavailable";

export type StatusConfigFieldState =
  | "configured"
  | "missing"
  | "not_absolute";

export type FeedbackProvenance =
  | "cold"
  | "reuse"
  | "join"
  | "miss_gap"
  | "none";

export type StatusGapSource =
  | "feedback_item"
  | "feedback_plan"
  | "caller"
  | "environment";

export interface StatusActor {
  session_id: string;
  actor_id: string;
  actor_kind: "main" | "sub";
  actor_name: string;
  depth: number;
  parent_id?: string;
}

export interface StatusScope {
  view: string;
  repo_key: string | null;
  session_id: string | null;
  source: DeliverySourceLabel;
}

export interface StatusEntitlement {
  entitled: boolean;
  outcome: DeliveryOutcome | "identity_unavailable" | "feedback_unavailable" | "invalid_input";
  role?: DeliveryRole;
  channel?: DeliveryChannel;
  source: DeliverySourceLabel;
}

export interface StatusCounts {
  total: number;
  by_state: Record<FeedbackItemState, number>;
  measured: number;
  unmeasured: number;
  blockers: number;
  findings: number;
  gaps: number;
  feedback_gaps: number;
  environment_gaps: number;
  caller_blockers: number;
  coverage_loss: number;
  pending: number;
  pending_review: number;
  advisory: number;
  resolved: number;
  skipped: number;
  stale: number;
}

export interface StatusBatchObservation {
  outcome?: "ok" | "unavailable" | "unknown" | "error";
  event_count?: number;
  conflict_count?: number;
  view?: string;
  head_oid?: string;
  index_oid?: string;
  entry_count?: number;
}

export interface StatusQueue {
  tool_intents: number;
  tool_results: number;
  unobserved_intents: number;
  capability_incomplete: string[];
  caller_records: {
    applied: number;
    pending: number;
    stale: number;
    rejected: number;
  };
  batch: StatusBatchObservation | null;
  stop_observed: boolean;
  shutdown_observed: boolean;
}

export interface StatusObservation extends StatusQueue {
  records_seen: number;
  last_status: string | null;
}

export interface StatusConnection {
  installed: InstallationState;
  loaded: LoadState;
  load_reason?: string;
  handshake: HandshakeState;
  repo_key: string | null;
  session_id: string | null;
  view: string;
  capabilities: Record<CapabilityName, CapabilityReadiness>;
}

export interface StatusGapEntry {
  source: StatusGapSource;
  reason_code: string;
  scope: string;
  next_step: string;
  blocker: boolean;
  obligation_id?: string;
  action_id?: string;
}

export interface ProjectedFeedbackItem {
  obligation_id: string;
  action_id: string;
  consumer: string;
  consumer_needs_action: boolean;
  state: FeedbackItemState;
  kind: FeedbackItemKind;
  reason: string;
  source: {
    rule_id: string;
    version: number;
    locator: string;
  };
  scope: string[];
  requested: FeedbackRequested;
  actual: FeedbackActual | null;
  measured: boolean;
  origin: FeedbackOrigin | null;
  gap: FeedbackGap | null;
  next_step: string | null;
}

export interface StatusConfigSource {
  key: string;
  source: "environment";
  present: boolean;
  effective: StatusConfigFieldState;
}

export interface StatusConfigView {
  schema: typeof FEEDBACK_VIEW_SCHEMA;
  read_only: true;
  sources: StatusConfigSource[];
  effective: {
    config: "available" | "missing" | "not_absolute";
    observer_enabled: boolean;
  };
  capability: {
    installed: InstallationState;
    loaded: LoadState;
    handshake: HandshakeState;
    view: string;
  };
  fixes: string[];
}

export interface StatusView {
  scope: StatusScope;
  connection: StatusConnection;
  health: StatusHealth;
  counts: StatusCounts;
  queue: StatusQueue;
  entitlement: StatusEntitlement;
  environment_gaps: StatusGapEntry[];
  config_effective: StatusConfigView["effective"];
  limits: string[];
}

export interface FindingsView {
  health: StatusHealth;
  counts: StatusCounts;
  groups: Record<FeedbackItemState, ProjectedFeedbackItem[]>;
  limits: string[];
}

export interface ExplainView {
  query: string | null;
  found: boolean;
  matches: ProjectedFeedbackItem[];
  limits: string[];
}

export interface CoverageItem {
  obligation_id: string;
  action_id: string;
  action: FeedbackActionKind;
  lane: FeedbackLane;
  required: boolean;
  class: FeedbackClass;
  obligation_state: FeedbackObligationState;
  state: FeedbackItemState;
  measured: boolean;
  actual: FeedbackActual | null;
  coverage: "discharged" | "not_discharged" | "unmeasured" | "not_applicable";
  origin: FeedbackOrigin | null;
  provenance: FeedbackProvenance;
  gap: FeedbackGap | null;
  next_step: string | null;
}

export interface CoverageView {
  items: CoverageItem[];
  counts: {
    requested: number;
    measured: number;
    unmeasured: number;
    discharged: number;
    not_discharged: number;
    not_applicable: number;
    gaps: number;
    provenance: Record<FeedbackProvenance, number>;
  };
  limits: string[];
}

export interface ReportEvidence {
  obligation_id: string;
  action_id: string;
  rule_id: string;
  version: number;
  locator: string;
  state: FeedbackItemState;
  actual: FeedbackActual | null;
  origin: FeedbackOrigin | null;
  scope: string[];
  gap: FeedbackGap | null;
  next_step: string | null;
}

export interface ReportView {
  candidate: FeedbackBinding | null;
  boundary_id: string | null;
  source: DeliverySourceLabel;
  health: StatusHealth;
  counts: StatusCounts;
  evidence: ReportEvidence[];
  gaps: StatusGapEntry[];
  limits: string[];
}

export type StopMeaning =
  | "clear"
  | "resolved"
  | "skipped"
  | "advisory"
  | "blocked"
  | "gap"
  | "pending"
  | "stale"
  | "unavailable";

export interface StopEntry {
  kind: "blocker" | "gap" | "pending" | "advisory" | "coverage_loss";
  source: StatusGapSource;
  obligation_id?: string;
  action_id?: string;
  reason_code: string;
  scope?: string;
  next_step?: string;
}

export interface StopProjection {
  requested: boolean;
  allowed: true;
  decision: "allow";
  meaning: StopMeaning;
  blockers: StopEntry[];
  gaps: StopEntry[];
  pending: StopEntry[];
  coverage_loss: StopEntry[];
  advisory: StopEntry[];
  resolved: string[];
  skipped: string[];
  stale: boolean;
  feedback_available: boolean;
}

export interface FeedbackViewState {
  actor: StatusActor | null;
  scope: StatusScope;
  candidate: FeedbackBinding | null;
  binding: CallerBindingView | null;
  entitlement: StatusEntitlement;
  health: StatusHealth;
  counts: StatusCounts;
  queue: StatusQueue;
  observations: StatusObservation;
  feedback_available: boolean;
  feedback_fingerprint: string | null;
  consumer_needs_action: boolean | null;
  items: ProjectedFeedbackItem[];
  gaps: StatusGapEntry[];
  limits: string[];
}

export interface StatusProjection {
  schema: typeof FEEDBACK_VIEW_SCHEMA;
  view: StatusViewName;
  query: string | null;
  state: FeedbackViewState;
  connection: StatusConnection;
  views: {
    status: StatusView;
    findings: FindingsView;
    explain: ExplainView;
    coverage: CoverageView;
    report: ReportView;
  };
  config: StatusConfigView;
  stop: StopProjection;
}

export interface StatusUiPresentation {
  ready: boolean;
  presented: boolean;
  status_presented: boolean;
  notify_reason?: string;
  status_reason?: string;
}

export interface StatusReport {
  schema: typeof FEEDBACK_VIEW_SCHEMA;
  view: StatusViewName;
  query: string | null;
  projection: StatusProjection;
  text: string;
  ui: StatusUiPresentation;
}

export type StatusPresentation = StatusReport;

export interface StatusBlockerInput {
  reason_code: string;
  scope?: string;
  next_step?: string;
}

export interface StatusInput extends GuidanceInput {
  blockers?: readonly StatusBlockerInput[];
}

export interface StatusSource {
  readFor(actor: RuntimeActorIdentity): StatusInput | undefined;
}

export interface StatusConfigInput {
  binary: StatusConfigFieldState;
  root: StatusConfigFieldState;
  config: "available" | "missing" | "not_absolute";
}

export interface StatusProjectionInput {
  view: StatusViewName;
  query: string | null;
  actor: StatusActor | null;
  snapshot: SessionCapabilitySnapshot;
  observation: StatusObservation;
  entitlement: StatusEntitlement;
  binding: CallerBindingView | null;
  feedback: FeedbackProjection | null;
  feedbackFingerprint: string | null;
  blockers: readonly StatusBlockerInput[];
  stopRequested: boolean;
  config: StatusConfigInput;
  limits: readonly string[];
}

