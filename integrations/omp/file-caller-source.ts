import {
  appendFileSync,
  lstatSync,
  mkdirSync,
  readFileSync,
  realpathSync,
} from "node:fs";
import { isAbsolute, join, relative, resolve, sep } from "node:path";
import type {
  CallerAssignmentRecord,
  CallerBindingRecord,
  CallerHandoffRecord,
  CallerRecordSource,
  RuntimeActorIdentity,
} from "./correlation";
import type { StatusRecord } from "./observer";

const MAX_FILE_BYTES = 1_048_576;
const MAX_RECORDS = 256;
const RECORDS_FILE = "caller-records.jsonl";
const IDENTITIES_FILE = "runtime-identities.jsonl";

export interface TrustedFileCallerSource {
  source: CallerRecordSource;
  observeRuntimeStatus(record: StatusRecord): void;
}

/**
 * Reads caller-authored binding records from a separately selected trusted
 * directory. Runtime identity rows are written only from OMP lifecycle status
 * observed by the loaded extension.
 */
export function createTrustedFileCallerSource(
  callerRoot: string,
  observerRoot: string,
): TrustedFileCallerSource {
  if (!isAbsolute(callerRoot) || !isAbsolute(observerRoot)) {
    throw new Error("caller_source_paths_not_absolute");
  }
  const selectedCallerRoot = resolve(callerRoot);
  const selectedObserverRoot = realpathSync(resolve(observerRoot));
  if (rootsOverlap(selectedCallerRoot, selectedObserverRoot)) {
    throw new Error("caller_source_root_overlaps_observer_root");
  }
  mkdirSync(selectedCallerRoot, { recursive: true });
  const trustedRoot = realpathSync(selectedCallerRoot);
  if (rootsOverlap(trustedRoot, selectedObserverRoot)) {
    throw new Error("caller_source_root_overlaps_observer_root");
  }

  const recordsPath = join(trustedRoot, RECORDS_FILE);
  const identitiesPath = join(trustedRoot, IDENTITIES_FILE);

  function readRecords(): CallerBindingRecord[] {
    const values = readJsonLines(recordsPath, "caller_records");
    if (values.length > MAX_RECORDS) throw new Error("caller_record_limit");
    const records: CallerBindingRecord[] = [];
    for (const value of values) {
      const record = parseRecord(value);
      if (!record) throw new Error("caller_record_invalid");
      records.push(record);
    }
    return records;
  }

  function readIdentities(): RuntimeActorIdentity[] {
    const values = readJsonLines(identitiesPath, "runtime_identities");
    if (values.length > MAX_RECORDS) throw new Error("runtime_identity_limit");
    const identities = new Map<string, RuntimeActorIdentity>();
    for (const value of values) {
      const identity = parseIdentity(value);
      if (!identity) throw new Error("runtime_identity_invalid");
      const key = identityKey(identity);
      const previous = identities.get(key);
      if (previous && !sameIdentity(previous, identity)) {
        throw new Error("runtime_identity_conflict");
      }
      identities.set(key, identity);
    }
    return [...identities.values()];
  }

  const source: CallerRecordSource = {
    readFor(actor) {
      if (!parseIdentity(actor)) throw new Error("runtime_identity_invalid");
      const identities = new Map(
        readIdentities().map((identity) => [identityKey(identity), identity]),
      );
      const key = identityKey(actor);
      const previous = identities.get(key);
      if (previous && !sameIdentity(previous, actor)) {
        throw new Error("runtime_identity_conflict");
      }
      identities.set(key, actor);
      return { records: readRecords(), observedIdentities: [...identities.values()] };
    },
  };

  return {
    source,
    observeRuntimeStatus(record) {
      if (
        record.status !== "session_started" &&
        record.status !== "session_switched"
      ) return;
      const identity = parseIdentity({
        sessionId: record.session_id,
        actorId: record.actor_id,
        actorKind: record.actor_kind,
        actorName: record.actor_name,
        depth: record.actor_depth,
        parentId: record.parent_id,
      });
      if (!identity) return;

      const identities = readIdentities();
      const previous = identities.find((value) =>
        identityKey(value) === identityKey(identity)
      );
      if (previous) {
        if (!sameIdentity(previous, identity)) {
          throw new Error("runtime_identity_conflict");
        }
        return;
      }
      if (identities.length >= MAX_RECORDS) {
        throw new Error("runtime_identity_limit");
      }
      const current = readUtf8File(identitiesPath, "runtime_identities");
      const line = `${JSON.stringify(identity)}\n`;
      const separator = current && !current.endsWith("\n") ? "\n" : "";
      if (new TextEncoder().encode(current + separator + line).byteLength > MAX_FILE_BYTES) {
        throw new Error("runtime_identity_limit");
      }
      appendFileSync(identitiesPath, `${separator}${line}`, { encoding: "utf8" });
    },
  };
}

function readJsonLines(path: string, label: string): unknown[] {
  const text = readUtf8File(path, label);
  if (!text) return [];
  const values: unknown[] = [];
  for (const line of text.split(/\r?\n/)) {
    if (line.length === 0) continue;
    try {
      values.push(JSON.parse(line) as unknown);
    } catch {
      throw new Error(`${label}_invalid`);
    }
  }
  return values;
}

function readUtf8File(path: string, label: string): string {
  let bytes: Buffer;
  try {
    const metadata = lstatSync(path);
    if (metadata.isSymbolicLink() || !metadata.isFile()) {
      throw new Error(`${label}_not_regular_file`);
    }
    if (metadata.size > MAX_FILE_BYTES) throw new Error(`${label}_limit`);
    bytes = readFileSync(path);
  } catch (error) {
    if (isNotFound(error)) return "";
    throw error instanceof Error ? error : new Error(`${label}_unavailable`);
  }
  if (bytes.byteLength > MAX_FILE_BYTES) throw new Error(`${label}_limit`);
  try {
    return new TextDecoder("utf-8", { fatal: true }).decode(bytes);
  } catch {
    throw new Error(`${label}_invalid_utf8`);
  }
}

function parseRecord(value: unknown): CallerBindingRecord | undefined {
  const record = asObject(value);
  if (!record || (record.type !== "assignment" && record.type !== "handoff")) {
    return undefined;
  }
  if (!hasOnlyKeys(record, [
    "type",
    "recordId",
    "sequence",
    "bindingId",
    "revision",
    "workId",
    "attemptId",
    "caller",
    "actor",
    "boundaryId",
    "scopeRef",
    "candidateRef",
  ])) return undefined;

  const caller = parseIdentity(record.caller);
  const actor = parseIdentity(record.actor);
  if (
    !caller || !actor ||
    !validIdentifier(record.recordId) ||
    !positiveInteger(record.sequence) ||
    !validIdentifier(record.bindingId) ||
    !positiveInteger(record.revision) ||
    !validIdentifier(record.workId) ||
    !validIdentifier(record.attemptId) ||
    !validIdentifier(record.boundaryId) ||
    (record.scopeRef !== undefined && !validIdentifier(record.scopeRef)) ||
    (record.candidateRef !== undefined && !validIdentifier(record.candidateRef))
  ) return undefined;

  const common = {
    recordId: record.recordId,
    sequence: record.sequence,
    bindingId: record.bindingId,
    revision: record.revision,
    workId: record.workId,
    attemptId: record.attemptId,
    caller,
    actor,
    boundaryId: record.boundaryId,
    ...(record.scopeRef === undefined ? {} : { scopeRef: record.scopeRef }),
    ...(record.candidateRef === undefined
      ? {}
      : { candidateRef: record.candidateRef }),
  };
  return record.type === "assignment"
    ? { ...common, type: "assignment" } satisfies CallerAssignmentRecord
    : { ...common, type: "handoff" } satisfies CallerHandoffRecord;
}

function parseIdentity(value: unknown): RuntimeActorIdentity | undefined {
  const identity = asObject(value);
  if (!identity || !hasOnlyKeys(identity, [
    "sessionId",
    "actorId",
    "actorKind",
    "actorName",
    "depth",
    "parentId",
  ])) return undefined;
  if (
    !validIdentifier(identity.sessionId) ||
    !validIdentifier(identity.actorId) ||
    (identity.actorKind !== "main" && identity.actorKind !== "sub") ||
    !validIdentifier(identity.actorName) ||
    typeof identity.depth !== "number" ||
    !Number.isSafeInteger(identity.depth) ||
    identity.depth < 0 ||
    (identity.parentId !== undefined && !validIdentifier(identity.parentId))
  ) return undefined;
  return {
    sessionId: identity.sessionId,
    actorId: identity.actorId,
    actorKind: identity.actorKind,
    actorName: identity.actorName,
    depth: identity.depth,
    ...(identity.parentId === undefined ? {} : { parentId: identity.parentId }),
  };
}

function asObject(value: unknown): Record<string, unknown> | undefined {
  return typeof value === "object" && value !== null && !Array.isArray(value)
    ? value as Record<string, unknown>
    : undefined;
}

function hasOnlyKeys(record: Record<string, unknown>, allowed: readonly string[]): boolean {
  return Object.keys(record).every((key) => allowed.includes(key));
}

function validIdentifier(value: unknown): value is string {
  return typeof value === "string" && value.length > 0 &&
    [...value].length <= 128 && !/[\u0000-\u001f\u007f]/.test(value);
}

function positiveInteger(value: unknown): value is number {
  return typeof value === "number" && Number.isSafeInteger(value) && value > 0;
}

function identityKey(identity: RuntimeActorIdentity): string {
  return `${identity.sessionId}\0${identity.actorId}`;
}

function sameIdentity(
  left: RuntimeActorIdentity,
  right: RuntimeActorIdentity,
): boolean {
  return left.sessionId === right.sessionId && left.actorId === right.actorId &&
    left.actorKind === right.actorKind && left.actorName === right.actorName &&
    left.depth === right.depth && left.parentId === right.parentId;
}

function rootsOverlap(left: string, right: string): boolean {
  return containsPath(left, right) || containsPath(right, left);
}

function containsPath(parent: string, candidate: string): boolean {
  const path = relative(parent, candidate);
  return path === "" ||
    (!isAbsolute(path) && path !== ".." && !path.startsWith(`..${sep}`));
}

function isNotFound(error: unknown): boolean {
  return typeof error === "object" && error !== null &&
    "code" in error && error.code === "ENOENT";
}
