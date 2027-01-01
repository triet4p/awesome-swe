import type { BatchOutcome } from "./batch-client";
import type { OmpSessionIdentity } from "./correlation";

export const CAPABILITY_VIEW = "worktree" as const;
export type CapabilityView = typeof CAPABILITY_VIEW;

export type InstallationState = "present" | "absent" | "unknown";
export type LoadState = "loaded" | "not_loaded";
export type HandshakeState =
  | "compatible"
  | "incompatible"
  | "unavailable"
  | "unknown";
export type CapabilityState = "ready" | "not_ready";

export type CapabilityName =
  | "observer_batch"
  | "planner"
  | "prepare"
  | "identity"
  | "ui_status"
  | "ui_notify"
  | "command"
  | "next_turn"
  | "stop"
  | "shutdown"
  | "rpc";

export interface CapabilityReadiness {
  state: CapabilityState;
  reason: string;
}

export interface CapabilityKey {
  repo_key: string;
  session_id: string;
  view: CapabilityView;
}

export interface SessionCapabilitySnapshot {
  installed: InstallationState;
  loaded: LoadState;
  load_reason?: string;
  handshake: HandshakeState;
  repo_key?: string;
  session_id?: string;
  view: CapabilityView;
  capabilities: Record<CapabilityName, CapabilityReadiness>;
}

export interface SessionCapabilitiesOptions {
  installation?: InstallationState;
}

export interface ObserverCapabilityTarget {
  identity: OmpSessionIdentity;
  rootIdPromise: Promise<string | undefined>;
  activation: number;
}

type SurfaceCapabilityName = Exclude<CapabilityName, "observer_batch" | "planner">;

interface EngineObservation {
  handshake: HandshakeState;
  reason?: string;
  freshlyReconciled: boolean;
  conflictCount: number;
}

interface ActiveSession {
  sessionId: string;
  context: unknown;
  api: unknown;
  registeredHooks: ReadonlySet<string>;
  prepareObserved: boolean;
  repoResolved: boolean;
  repoKey?: string;
  observation: EngineObservation;
}

export function capabilityKey(
  repoKey: string,
  sessionId: string,
  view: CapabilityView = CAPABILITY_VIEW,
): CapabilityKey {
  return { repo_key: repoKey, session_id: sessionId, view };
}

function sameCapabilityKey(
  left: CapabilityKey,
  right: CapabilityKey,
): boolean {
  return left.repo_key === right.repo_key &&
    left.session_id === right.session_id &&
    left.view === right.view;
}

function ready(): CapabilityReadiness {
  return { state: "ready", reason: "ready" };
}

function notReady(reason: string): CapabilityReadiness {
  return { state: "not_ready", reason };
}

function pendingObservation(): EngineObservation {
  return { handshake: "unknown", freshlyReconciled: false, conflictCount: 0 };
}

function observationFromOutcome(outcome: BatchOutcome): EngineObservation {
  if (!outcome.ok) {
    return {
      handshake: outcome.reason === "invalid_engine_response"
        ? "incompatible"
        : "unavailable",
      reason: outcome.reason,
      freshlyReconciled: false,
      conflictCount: 0,
    };
  }
  const conflictCount = outcome.summary.conflictCount;
  return {
    handshake: "compatible",
    reason: outcome.summary.freshlyReconciled
      ? conflictCount > 0 ? "conflict_requires_reconciliation" : undefined
      : "reconciliation_incomplete",
    freshlyReconciled: outcome.summary.freshlyReconciled,
    conflictCount,
  };
}

function readSurface(
  active: ActiveSession | undefined,
  inactiveReason: string,
): Record<SurfaceCapabilityName, CapabilityReadiness> {
  if (!active) {
    return {
      prepare: notReady(inactiveReason),
      identity: notReady(inactiveReason),
      ui_status: notReady(inactiveReason),
      ui_notify: notReady(inactiveReason),
      command: notReady(inactiveReason),
      next_turn: notReady(inactiveReason),
      stop: notReady(inactiveReason),
      shutdown: notReady(inactiveReason),
      rpc: notReady(inactiveReason),
    };
  }
  const context = asRecord(active.context);
  const api = asRecord(active.api);
  const ui = asRecord(context?.ui);
  const hasUI = context?.hasUI;
  const mode = context?.mode;
  return {
    prepare: active.prepareObserved
      ? ready()
      : notReady(
        active.registeredHooks.has("before_agent_start")
          ? "prepare_hook_unobserved"
          : "prepare_hook_unavailable",
      ),
    identity: ready(),
    ui_status: uiReadiness(hasUI, ui, "setStatus"),
    ui_notify: uiReadiness(hasUI, ui, "notify"),
    command: typeof api?.registerCommand === "function"
      ? ready()
      : notReady("command_api_missing"),
    next_turn: typeof api?.sendMessage === "function"
      ? notReady("next_turn_semantics_unverified")
      : notReady("next_turn_api_missing"),
    stop: active.registeredHooks.has("session_stop")
      ? ready()
      : notReady("stop_hook_unavailable"),
    shutdown: active.registeredHooks.has("session_shutdown")
      ? ready()
      : notReady("shutdown_hook_unavailable"),
    rpc: mode === "rpc"
      ? ready()
      : typeof mode === "string"
      ? notReady("mode_not_rpc")
      : notReady("mode_unconfirmed"),
  };
}

function uiReadiness(
  hasUI: unknown,
  ui: Record<string, unknown> | undefined,
  method: "setStatus" | "notify",
): CapabilityReadiness {
  if (hasUI !== true) {
    return notReady(
      hasUI === false ? "no_ui_mode" : "ui_presence_unconfirmed",
    );
  }
  return typeof ui?.[method] === "function"
    ? ready()
    : notReady("ui_api_missing");
}

function asRecord(value: unknown): Record<string, unknown> | undefined {
  return typeof value === "object" && value !== null && !Array.isArray(value)
    ? value as Record<string, unknown>
    : undefined;
}

export async function recordEngineObservation(
  capabilities: SessionCapabilities,
  target: ObserverCapabilityTarget,
  outcome: BatchOutcome,
): Promise<void> {
  if (capabilities.activationId() !== target.activation) return;
  const repoKey = await target.rootIdPromise;
  if (capabilities.activationId() !== target.activation) return;
  if (!capabilities.setRepoKey(target.identity, repoKey)) return;
  if (repoKey === undefined) return;
  capabilities.recordEngineOutcome(
    capabilityKey(repoKey, target.identity.sessionId),
    outcome,
  );
}

export class SessionCapabilities {
  private readonly installed: InstallationState;
  private loaded: LoadState = "not_loaded";
  private loadReason?: string;
  private configReason?: string;
  private active?: ActiveSession;
  private key?: CapabilityKey;
  private inactiveReason = "session_inactive";
  private activation = 0;

  constructor(options: SessionCapabilitiesOptions = {}) {
    this.installed = options.installation ?? "unknown";
  }

  setConfig(reason?: string): void {
    this.configReason = reason;
  }

  markLoaded(): void {
    this.loaded = "loaded";
    this.loadReason = undefined;
  }

  markLoadFailed(reason: string): void {
    this.loaded = "not_loaded";
    this.loadReason = reason;
  }

  activationId(): number {
    return this.activation;
  }

  activate(
    identity: OmpSessionIdentity | undefined,
    context: unknown,
    api: unknown,
    registeredHooks: ReadonlySet<string>,
  ): void {
    this.activation += 1;
    if (!identity) {
      this.active = undefined;
      this.key = undefined;
      this.inactiveReason = "omp_identity_unavailable";
      return;
    }
    this.active = {
      sessionId: identity.sessionId,
      context,
      api,
      registeredHooks,
      prepareObserved: false,
      repoResolved: false,
      repoKey: undefined,
      observation: pendingObservation(),
    };
    this.key = undefined;
    this.inactiveReason = "session_inactive";
  }

  setRepoKey(
    identity: OmpSessionIdentity,
    repoKey: string | undefined,
  ): boolean {
    const active = this.active;
    if (!active || active.sessionId !== identity.sessionId) return false;
    active.repoResolved = true;
    if (repoKey === undefined) {
      if (active.repoKey !== undefined || this.key !== undefined) {
        active.observation = pendingObservation();
        this.key = undefined;
      }
      active.repoKey = undefined;
      return true;
    }
    const nextKey = capabilityKey(repoKey, identity.sessionId);
    if (this.key && !sameCapabilityKey(this.key, nextKey)) {
      active.observation = pendingObservation();
    }
    active.repoKey = repoKey;
    this.key = nextKey;
    return true;
  }

  recordEngineOutcome(key: CapabilityKey, outcome: BatchOutcome): boolean {
    if (!this.key || !sameCapabilityKey(this.key, key)) return false;
    if (!this.active) return false;
    this.active.observation = observationFromOutcome(outcome);
    return true;
  }

  recordEngineFailure(sessionId: string, reason: string): boolean {
    const active = this.active;
    if (!active || active.sessionId !== sessionId) return false;
    active.observation = {
      handshake: "unavailable",
      reason,
      freshlyReconciled: false,
      conflictCount: 0,
    };
    return true;
  }

  markPrepareObserved(sessionId: string): boolean {
    const active = this.active;
    if (!active || active.sessionId !== sessionId) return false;
    active.prepareObserved = true;
    return true;
  }

  deactivate(reason: string): void {
    this.activation += 1;
    this.active = undefined;
    this.key = undefined;
    this.inactiveReason = reason;
  }

  snapshot(): SessionCapabilitySnapshot {
    const active = this.active;
    const snapshot: SessionCapabilitySnapshot = {
      installed: this.installed,
      loaded: this.loaded,
      handshake: active?.observation.handshake ?? "unknown",
      view: CAPABILITY_VIEW,
      capabilities: {
        observer_batch: this.observerCapability(),
        planner: notReady("planner_capability_unavailable"),
        ...readSurface(active, this.inactiveReason),
      },
    };
    if (this.loadReason !== undefined) snapshot.load_reason = this.loadReason;
    if (active?.repoKey !== undefined) snapshot.repo_key = active.repoKey;
    if (active !== undefined) snapshot.session_id = active.sessionId;
    return snapshot;
  }

  private observerCapability(): CapabilityReadiness {
    if (this.loaded !== "loaded") return notReady("extension_not_loaded");
    if (this.configReason !== undefined) return notReady(this.configReason);
    if (this.installed === "absent") return notReady("installation_absent");
    const active = this.active;
    if (!active) return notReady(this.inactiveReason);
    if (!active.repoResolved) return notReady("repo_identity_pending");
    if (active.repoKey === undefined || !this.key) {
      return notReady("repo_identity_unavailable");
    }
    const observation = active.observation;
    if (observation.handshake === "unknown") {
      return notReady(observation.reason ?? "handshake_pending");
    }
    if (observation.handshake === "incompatible") {
      return notReady(observation.reason ?? "engine_protocol_incompatible");
    }
    if (observation.handshake === "unavailable") {
      return notReady(observation.reason ?? "engine_unavailable");
    }
    if (!observation.freshlyReconciled) {
      return notReady(observation.reason ?? "reconciliation_incomplete");
    }
    if (observation.conflictCount > 0) {
      return notReady("conflict_requires_reconciliation");
    }
    return ready();
  }
}
