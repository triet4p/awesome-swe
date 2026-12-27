import type { TrustedObserverConfig } from "./config";
import { processEnvironment } from "./config";
import {
  type BatchResultSummary,
  encodeBatch,
  MAX_OUTPUT_BYTES,
  type ObservationEnvelope,
  parseBatchResult,
} from "./protocol";

export type BatchFailure =
  | "engine_unavailable"
  | "batch_limit"
  | "engine_timeout"
  | "engine_failed"
  | "engine_output_limit"
  | "invalid_engine_response";

export type BatchOutcome =
  | { ok: true; summary: BatchResultSummary }
  | { ok: false; reason: BatchFailure };

export interface BatchClient {
  send(envelopes: readonly ObservationEnvelope[]): Promise<BatchOutcome>;
}

interface FileSink {
  write(data: Uint8Array): number;
  end(): void;
}

interface SpawnedProcess {
  stdin: FileSink;
  stdout: ReadableStream<Uint8Array>;
  stderr: ReadableStream<Uint8Array>;
  exited: Promise<number>;
  kill(): void;
}

interface SpawnOptions {
  stdin: "pipe";
  stdout: "pipe";
  stderr: "pipe";
  cwd: string;
  env: Record<string, string>;
}

type Spawn = (command: string[], options: SpawnOptions) => SpawnedProcess;

const PROCESS_TIMEOUT_MS = 30_000;
const MAX_STDERR_BYTES = 32 * 1_024;

export function createBatchClient(
  config: TrustedObserverConfig,
  spawn?: Spawn,
): BatchClient {
  return {
    async send(envelopes) {
      const encoded = encodeBatch(envelopes);
      if (!encoded.ok) return { ok: false, reason: "batch_limit" };

      const run = spawn ?? bunSpawn();
      if (!run) return { ok: false, reason: "engine_unavailable" };

      let child: SpawnedProcess;
      try {
        child = run(
          [config.binary, "observer", "batch", "--root", config.root],
          {
            stdin: "pipe",
            stdout: "pipe",
            stderr: "pipe",
            cwd: config.root,
            env: childEnvironment(),
          },
        );
      } catch {
        return { ok: false, reason: "engine_unavailable" };
      }

      let timedOut = false;
      const timeout = setTimeout(() => {
        timedOut = true;
        child.kill();
      }, PROCESS_TIMEOUT_MS);

      try {
        const stdoutPromise = readBounded(child.stdout, MAX_OUTPUT_BYTES);
        const stderrPromise = drainBounded(child.stderr, MAX_STDERR_BYTES);
        const exitPromise = child.exited;
        child.stdin.write(encoded.bytes);
        child.stdin.end();
        const [stdout, _stderrWithinLimit, exitCode] = await Promise.all([
          stdoutPromise,
          stderrPromise,
          exitPromise,
        ]);
        if (timedOut) return { ok: false, reason: "engine_timeout" };
        if (!stdout.ok || !_stderrWithinLimit) {
          child.kill();
          return { ok: false, reason: "engine_output_limit" };
        }
        if (exitCode !== 0) return { ok: false, reason: "engine_failed" };
        const summary = parseBatchResult(stdout.bytes);
        if (!summary || summary.eventCount !== envelopes.length) {
          return { ok: false, reason: "invalid_engine_response" };
        }
        return { ok: true, summary };
      } catch {
        child.kill();
        return timedOut
          ? { ok: false, reason: "engine_timeout" }
          : { ok: false, reason: "engine_failed" };
      } finally {
        clearTimeout(timeout);
      }
    },
  };
}

function bunSpawn(): Spawn | undefined {
  const runtime =
    (globalThis as typeof globalThis & { Bun?: { spawn: Spawn } }).Bun;
  return runtime?.spawn.bind(runtime);
}

function childEnvironment(): Record<string, string> {
  const host = processEnvironment();
  const environment: Record<string, string> = {};
  const path = host.PATH ?? host.Path;
  if (path) environment.PATH = path;
  for (const key of ["SystemRoot", "SYSTEMROOT", "WINDIR", "TEMP", "TMP"]) {
    const value = host[key];
    if (value) environment[key] = value;
  }
  return environment;
}

async function readBounded(
  stream: ReadableStream<Uint8Array>,
  limit: number,
): Promise<{ ok: true; bytes: Uint8Array } | { ok: false }> {
  const reader = stream.getReader();
  const chunks: Uint8Array[] = [];
  let length = 0;
  while (true) {
    const { done, value } = await reader.read();
    if (done) break;
    if (!value) continue;
    length += value.byteLength;
    if (length > limit) {
      await reader.cancel();
      return { ok: false };
    }
    chunks.push(value);
  }
  const bytes = new Uint8Array(length);
  let offset = 0;
  for (const chunk of chunks) {
    bytes.set(chunk, offset);
    offset += chunk.byteLength;
  }
  return { ok: true, bytes };
}

async function drainBounded(
  stream: ReadableStream<Uint8Array>,
  limit: number,
): Promise<boolean> {
  const reader = stream.getReader();
  let length = 0;
  while (true) {
    const { done, value } = await reader.read();
    if (done) return true;
    if (!value) continue;
    length += value.byteLength;
    if (length > limit) {
      await reader.cancel();
      return false;
    }
  }
}
