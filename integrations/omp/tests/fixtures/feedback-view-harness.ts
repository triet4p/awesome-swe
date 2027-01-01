import { expect } from "bun:test";
import { join } from "node:path";
import type {
  CallerBindingRecord,
  RuntimeActorIdentity,
} from "../../correlation";
import { DeliveryConsents } from "../../delivery";
import {
  FEEDBACK_SCHEMA,
  type FeedbackBinding,
  type FeedbackItem,
  type FeedbackProjection,
  type FeedbackRequested,
} from "../../feedback";
import type {
  OmpContext,
  OmpEventName,
} from "../../observer";
import type {
  CapabilityReadiness,
  SessionCapabilitySnapshot,
} from "../../session";
import {
  createStatusPresenter,
  type StatusExtensionApi,
  type StatusInput,
  type StatusReport,
  type StatusSource,
} from "../../status";
import {
  CANDIDATE,
  contextFor,
  REPO,
  workerA,
  workspaceRoot,
} from "./delivery-harness";
import {
  assignmentFor,
  grantFor,
  snapshotFor as baseSnapshotFor,
  sourceWith,
} from "./guidance-harness";

export const READY: CapabilityReadiness = {
  state: "ready",
  reason: "ready",
};
export const NOT_READY: CapabilityReadiness = {
  state: "not_ready",
  reason: "not_ready",
};
export const ENV = {
  AW_SWE_OBSERVER_BINARY: join(workspaceRoot, "target", "debug", "aw-swe.exe"),
  AW_SWE_OBSERVER_ROOT: join(workspaceRoot, "integrations", "omp"),
};
export const CANARY = "SYNTHETIC-CANARY-FEEDBACK-VIEW";

export function capabilitySnapshotFor(
  actor: RuntimeActorIdentity,
  ui: boolean,
): SessionCapabilitySnapshot {
  const base = baseSnapshotFor(actor);
  return {
    ...base,
    capabilities: {
      ...base.capabilities,
      ui_status: ui ? READY : { state: "not_ready", reason: "no_ui_mode" },
      ui_notify: ui ? READY : { state: "not_ready", reason: "no_ui_mode" },
    },
  };
}

export interface UiCalls {
  statuses: Array<{ key: string; text: string | undefined }>;
  notifies: Array<{ message: string; type: string | undefined }>;
}

export function uiContext(actor: RuntimeActorIdentity): {
  context: OmpContext;
  calls: UiCalls;
} {
  const calls: UiCalls = { statuses: [], notifies: [] };
  const context: OmpContext = {
    ...contextFor(actor),
    hasUI: true,
    mode: "rpc",
    ui: {
      setStatus(key: string, text: string | undefined) {
        calls.statuses.push({ key, text });
      },
      notify(message: string, type?: string) {
        calls.notifies.push({ message, type });
      },
    },
  };
  return { context, calls };
}

export function headlessContext(actor: RuntimeActorIdentity): OmpContext {
  return { ...contextFor(actor), hasUI: false, mode: "rpc" };
}

export function requested(
  overrides: Partial<FeedbackRequested> = {},
): FeedbackRequested {
  return {
    action: "run",
    lane: "native",
    required: true,
    class: "required",
    obligation_state: "selected",
    ...overrides,
  };
}

export function item(
  marker: string,
  overrides: Partial<FeedbackItem> = {},
): FeedbackItem {
  return {
    obligation_id: `OB-${marker}`,
    action_id: `ACT-${marker}`,
    consumer: `consumer-${marker}`,
    consumer_needs_action: true,
    reason: "review_guidance",
    source: {
      rule_id: `DEP-${marker}`,
      version: 1,
      locator: `rules/${marker.toLowerCase()}.toml`,
    },
    scope: [`scope-a/src/${marker.toLowerCase()}.ts`],
    requested: requested(),
    actual: null,
    origin: null,
    gap: null,
    next_step: "run_with_explicit_grant",
    ...overrides,
  };
}

export function feedbackOf(
  items: readonly FeedbackItem[],
  binding: FeedbackBinding = CANDIDATE,
  gaps: FeedbackProjection["gaps"] = [],
): FeedbackProjection {
  return {
    schema: FEEDBACK_SCHEMA,
    binding: { ...binding },
    consumer_needs_action:
      items.some((entry) => entry.consumer_needs_action) || gaps.length > 0,
    items: [...items],
    gaps: [...gaps],
  };
}

export function mutableStatusSource(initial: StatusInput): StatusSource & {
  set(input: StatusInput): void;
} {
  let current: StatusInput = initial;
  return {
    readFor: () => current,
    set(input: StatusInput) {
      current = input;
    },
  };
}

export function statusSetup(options: {
  actor?: RuntimeActorIdentity;
  records?: readonly CallerBindingRecord[];
  consents?: DeliveryConsents;
  input?: StatusInput;
  snapshot?: SessionCapabilitySnapshot;
  environment?: Record<string, string | undefined>;
} = {}) {
  const actor = options.actor ?? workerA;
  const assignment = assignmentFor(actor, "a", {
    workId: "work-a",
    attemptId: "attempt-1",
    scopeRef: "scope-a",
    candidateRef: "candidate-a",
  });
  const records = options.records ?? [assignment];
  const source = sourceWith(actor, records);
  const consents = options.consents ?? new DeliveryConsents();
  if (options.consents === undefined) {
    grantFor(consents, "consent-a", actor);
  }
  const input = options.input ?? {
    feedback: feedbackOf([item("A")]),
    candidate: CANDIDATE,
  };
  const feedbackSource = mutableStatusSource(input);
  const snapshotHolder = {
    current: options.snapshot ?? capabilitySnapshotFor(actor, false),
  };
  const reports: StatusReport[] = [];
  const handle = createStatusPresenter({
    callerSource: source.source,
    consentSource: consents,
    feedbackSource,
    capabilityState: () => snapshotHolder.current,
    environment: options.environment ?? ENV,
    report: (report) => reports.push(report),
  });
  return {
    actor,
    source,
    consents,
    feedbackSource,
    snapshotHolder,
    reports,
    handle,
  };
}

export function fire(
  handlers: Map<
    string,
    Array<(event: unknown, context: OmpContext) => unknown>
  >,
  event: OmpEventName | string,
  payload: unknown,
  context: OmpContext,
): unknown[] {
  const results: unknown[] = [];
  for (const handler of handlers.get(event) ?? []) {
    results.push(handler(payload, context));
  }
  return results;
}

export function apiHarness(includeCommand: boolean) {
  const handlers = new Map<
    string,
    Array<(event: unknown, context: OmpContext) => unknown>
  >();
  const commands = new Map<string, {
    description?: string;
    handler: (args: string, context: OmpContext) => Promise<void> | void;
  }>();
  let wakeCalls = 0;
  const api = {
    on(
      event: string,
      handler: (event: unknown, context: OmpContext) => unknown,
    ) {
      const list = handlers.get(event) ?? [];
      list.push(handler);
      handlers.set(event, list);
    },
    ...(includeCommand
      ? {
        registerCommand(
          name: string,
          command: {
            description?: string;
            handler: (
              args: string,
              context: OmpContext,
            ) => Promise<void> | void;
          },
        ) {
          commands.set(name, command);
        },
      }
      : {}),
    sendMessage() {
      wakeCalls += 1;
    },
  } as unknown as StatusExtensionApi;
  return {
    api,
    handlers,
    commands,
    wakeCalls: () => wakeCalls,
  };
}

export function assertNoCanary(value: unknown, label: string): void {
  const serialized = typeof value === "string"
    ? value
    : JSON.stringify(value);
  expect(serialized.includes(CANARY), `${label} leaked canary`).toBe(false);
}

export { CANDIDATE, REPO, workerA };
