import { describe, expect, it } from "bun:test";
import {
  BATCH_PROTOCOL,
  encodeBatch,
  MAX_BATCH_EVENTS,
  MAX_OUTPUT_BYTES,
  type ObservationEnvelope,
  parseBatchResult,
} from "../protocol";

function envelope(sequence: number): ObservationEnvelope {
  return {
    protocol: "aw-swe-observer/1",
    message_type: "observation",
    request_id: `batch-session-${sequence}`,
    producer_id: "aw-swe-omp-observer",
    capabilities: {
      required: ["observer.events.v1"],
      optional: [],
      readiness: "degraded",
      limitations: ["native_snapshot_unavailable"],
    },
    context: {
      context_id: "session-123",
      worktree: { worktree_id: "wt-test", view: "worktree" },
    },
    session: {
      session_id: "session-123",
      actor: { actor_id: "main-agent", role: "main" },
    },
    delivery: { delivery_id: `delivery-${sequence}`, attempt: 1 },
    event: {
      event_id: `event-${sequence}`,
      sequence,
      generation: 4,
      kind: "reconcile_required",
      path_hints: [],
      completeness: "missing",
    },
    snapshot: {
      generation: 4,
      state: "missing",
      unavailable_reason: "native_snapshot_unavailable",
    },
  };
}

describe("aw-swe observer batch protocol", () => {
  it("encodes one header and exact envelope bytes as newline-delimited JSON", () => {
    const message = envelope(1);
    const encoded = encodeBatch([message]);
    expect(encoded.ok).toBe(true);
    if (!encoded.ok) return;

    const lines = new TextDecoder().decode(encoded.bytes).split("\n");
    expect(JSON.parse(lines[0])).toEqual({
      protocol: BATCH_PROTOCOL,
      message_type: "batch",
      flush: true,
    });
    expect(JSON.parse(lines[1])).toEqual(message);
    expect(lines[2]).toBe("");
    expect(encoded.bytes.byteLength).toBe(
      new TextEncoder().encode(`${lines[0]}\n${lines[1]}\n`).byteLength,
    );
  });

  it("rejects a batch beyond the Rust event cap before spawning the binary", () => {
    const result = encodeBatch(
      Array.from(
        { length: MAX_BATCH_EVENTS + 1 },
        (_, index) => envelope(index + 1),
      ),
    );
    expect(result).toEqual({ ok: false, reason: "event_limit" });
  });

  it("accepts only a bounded versioned Rust response", () => {
    const response = new TextEncoder().encode(JSON.stringify({
      protocol: BATCH_PROTOCOL,
      message_type: "observer_batch_result",
      flush: true,
      git_observation_status: "freshly_reconciled",
      events: [{ intent: "reconcile_required", delivery_result: "recorded" }],
    }));
    expect(parseBatchResult(response)).toEqual({
      eventCount: 1,
      freshlyReconciled: true,
      conflictCount: 0,
    });
    expect(parseBatchResult(new Uint8Array(MAX_OUTPUT_BYTES + 1)))
      .toBeUndefined();
    expect(parseBatchResult(new TextEncoder().encode("{}"))).toBeUndefined();
  });

  it("retains primary worktree view evidence from a realistic Rust batch result", async () => {
    const fixture = await Bun.file(
      new URL("./fixtures/observer-batch-result.json", import.meta.url),
    ).text();
    const summary = parseBatchResult(new TextEncoder().encode(fixture));
    expect(summary).toEqual({
      eventCount: 1,
      freshlyReconciled: true,
      conflictCount: 0,
      head_oid: "3f9a71c4e0b28d5a67c91e4b02f8d3a5c6e7b901",
      index_oid: "b4e2d8a019c3f756e2b04a9d81c7f3e250a6d813",
      view: "worktree",
      entries_sha256:
        "sha256:943812cf9929db3b6dfe79e14dff968092dcc644ce7121f23e4cff17ade3e1fb",
      entry_count: 3,
    });
    expect(JSON.stringify(summary)).not.toContain("root_fingerprint");
    expect(JSON.stringify(summary)).not.toContain("reconciliation_reasons");
  });

  it("leaves view evidence absent when the batch output omits or malforms it", () => {
    const bytes = (payload: Record<string, unknown>) =>
      new TextEncoder().encode(JSON.stringify({
        protocol: BATCH_PROTOCOL,
        message_type: "observer_batch_result",
        flush: true,
        git_observation_status: "freshly_reconciled",
        events: [{ intent: "reconcile_required", delivery_result: "recorded" }],
        ...payload,
      }));
    const absentKeys = [
      "head_oid",
      "index_oid",
      "view",
      "entries_sha256",
      "entry_count",
    ];

    const noGit = parseBatchResult(bytes({}));
    expect(noGit).toEqual({
      eventCount: 1,
      freshlyReconciled: true,
      conflictCount: 0,
    });
    if (!noGit) return;
    for (const key of absentKeys) expect(key in noGit).toBe(false);

    const partialView = parseBatchResult(bytes({
      git: {
        head_oid: 123,
        index_oid: "b4e2d8a019c3f756e2b04a9d81c7f3e250a6d813",
        views: [
          { view: "head", entry_count: 2, entries_sha256: "sha256:head" },
          { view: "worktree", entry_count: "3", entries_sha256: null },
        ],
      },
    }));
    expect(partialView).toEqual({
      eventCount: 1,
      freshlyReconciled: true,
      conflictCount: 0,
      index_oid: "b4e2d8a019c3f756e2b04a9d81c7f3e250a6d813",
      view: "worktree",
    });
    if (!partialView) return;
    for (const key of ["head_oid", "entries_sha256", "entry_count"]) {
      expect(key in partialView).toBe(false);
    }
    expect(JSON.stringify(partialView)).not.toContain("undefined");
  });

  it("drops malformed or secret-like OID and digest strings field by field", async () => {
    const fixture = await Bun.file(
      new URL("./fixtures/observer-batch-malformed.json", import.meta.url),
    ).text();
    const summary = parseBatchResult(new TextEncoder().encode(fixture));
    expect(summary).toEqual({
      eventCount: 1,
      freshlyReconciled: true,
      conflictCount: 0,
      head_oid: "3f9a71c4e0b28d5a67c91e4b02f8d3a5c6e7b901",
      view: "worktree",
      entry_count: 3,
    });
    const serialized = JSON.stringify(summary);
    for (const sentinel of [
      "PRIVATE_INDEX_TOKEN_DO_NOT_EMIT",
      "PRIVATE_FILE_CONTENT_LINE_1",
      "PRIVATE_SECRET_VALUE",
      "PRIVATE_RAW_DIAGNOSTIC",
    ]) expect(serialized).not.toContain(sentinel);
  });

  it("rejects uppercase, wrong-length, non-hex, and newline-suffixed metadata", () => {
    const validOid = "3f9a71c4e0b28d5a67c91e4b02f8d3a5c6e7b901";
    const validDigest =
      "sha256:943812cf9929db3b6dfe79e14dff968092dcc644ce7121f23e4cff17ade3e1fb";
    const invalidOids = [
      validOid.toUpperCase(),
      validOid.slice(0, 39),
      `${validOid}\n`,
      "g".repeat(40),
      "PRIVATE_SECRET_VALUE\nWITH_CONTROL_CHAR",
    ];
    const invalidDigests = [
      validDigest.toUpperCase(),
      validDigest.slice(0, -1),
      `${validDigest}\n`,
      `sha256:${"g".repeat(64)}`,
      "PRIVATE_FILE_CONTENT_LINE_1\nPRIVATE_SECRET_VALUE",
    ];
    const bytes = (headOid: string, indexOid: string, digest: string) =>
      new TextEncoder().encode(JSON.stringify({
        protocol: BATCH_PROTOCOL,
        message_type: "observer_batch_result",
        flush: true,
        git_observation_status: "freshly_reconciled",
        git: {
          head_oid: headOid,
          index_oid: indexOid,
          views: [
            { view: "worktree", entry_count: 1, entries_sha256: digest },
          ],
        },
        events: [{ intent: "reconcile_required", delivery_result: "recorded" }],
      }));

    for (const invalid of invalidOids) {
      const summary = parseBatchResult(bytes(invalid, validOid, validDigest));
      expect(summary?.head_oid).toBeUndefined();
      expect(summary?.index_oid).toBe(validOid);
      expect(summary?.entries_sha256).toBe(validDigest);
    }
    for (const invalid of invalidDigests) {
      const summary = parseBatchResult(bytes(validOid, validOid, invalid));
      expect(summary?.head_oid).toBe(validOid);
      expect(summary?.index_oid).toBe(validOid);
      expect(summary?.entries_sha256).toBeUndefined();
      expect(JSON.stringify(summary)).not.toContain("PRIVATE_");
    }
    const sha256Oid = "a".repeat(64);
    expect(parseBatchResult(bytes(sha256Oid, sha256Oid, validDigest)))
      .toEqual(expect.objectContaining({
        head_oid: sha256Oid,
        index_oid: sha256Oid,
        entries_sha256: validDigest,
      }));
  });
});
