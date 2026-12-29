import { describe, expect, it } from "bun:test";
import { existsSync, statSync } from "node:fs";
import { isAbsolute, join } from "node:path";

const PREVIEW_SCHEMA = "aw-swe-preview/1";
const REQUIRED_TOP = ["schema", "explanation"];
const REQUIRED_EXPLANATION = [
  "mode",
  "base_oid",
  "head_oid",
  "grounding",
  "changed_paths",
  "python_targets",
  "protected_proposals",
  "profile_proposals",
  "grants_protected_gate",
  "inventory",
  "planned_axes",
  "mixed_packages",
  "undetermined",
  "conflicts",
  "rejected_proposals",
  "limits",
  "suggested_profile",
  "suggested_profile_reason",
  "default_profile_in_use",
  "profile_state",
  "profile_declared",
  "profile_diagnostic",
];
const PROFILES = ["lightweight", "balanced", "strict"];
const PROFILE_STATES = ["suggested", "declared", "invalid"];

type PreviewOutput = { code: number; stdout: string; stderr: string };

function callerConfig(): { binary: string; root: string } {
  const binary = process.env.AW_SWE_PREVIEW_BINARY;
  const root = process.env.AW_SWE_PREVIEW_ROOT;
  if (!binary || !root) {
    throw new Error(
      "preview-rust integration requires caller-specified AW_SWE_PREVIEW_BINARY and AW_SWE_PREVIEW_ROOT",
    );
  }
  if (!isAbsolute(binary) || !isAbsolute(root)) {
    throw new Error("AW_SWE_PREVIEW_BINARY and AW_SWE_PREVIEW_ROOT must be absolute paths");
  }
  if (!existsSync(binary) || !statSync(binary).isFile()) {
    throw new Error(`preview binary does not exist: ${binary}`);
  }
  if (!existsSync(root) || !statSync(root).isDirectory()) {
    throw new Error(`preview fixture root does not exist: ${root}`);
  }
  return { binary, root };
}

function runBinary(binary: string, root: string, args: string[]): PreviewOutput {
  const result = Bun.spawnSync({
    cmd: [binary, "preview", "--root", root, ...args],
    stdout: "pipe",
    stderr: "pipe",
  });
  return {
    code: result.exitCode,
    stdout: new TextDecoder().decode(result.stdout),
    stderr: new TextDecoder().decode(result.stderr),
  };
}

function gitOid(root: string, rev: string): string {
  const result = Bun.spawnSync({
    cmd: ["git", "-C", root, "rev-parse", rev],
    stdout: "pipe",
    stderr: "pipe",
  });
  if (result.exitCode !== 0) {
    throw new Error(
      `fixture ${root} cannot resolve ${rev}: ${new TextDecoder().decode(result.stderr)}`,
    );
  }
  const oid = new TextDecoder().decode(result.stdout).trim();
  if (!/^[0-9a-f]{40}$|^[0-9a-f]{64}$/.test(oid)) {
    throw new Error(`fixture ${root} resolved ${rev} to a non-full OID: ${oid}`);
  }
  return oid;
}

function assertContractShape(output: PreviewOutput): Record<string, any> {
  expect(output.code).toBe(0);
  expect(output.stderr).toBe("");
  expect(output.stdout).not.toContain('"verdict"');
  expect(output.stdout).not.toContain("verdict:");
  const report = JSON.parse(output.stdout.trim());
  for (const key of REQUIRED_TOP) expect(report).toHaveProperty(key);
  expect(report.schema).toBe(PREVIEW_SCHEMA);
  for (const key of REQUIRED_EXPLANATION) expect(report.explanation).toHaveProperty(key);
  expect(report.explanation.grants_protected_gate).toBe(false);
  expect(PROFILES).toContain(report.explanation.suggested_profile);
  expect(typeof report.explanation.suggested_profile_reason).toBe("string");
  expect(PROFILES).toContain(report.explanation.default_profile_in_use);
  expect(PROFILE_STATES).toContain(report.explanation.profile_state);
  expect(report.explanation.profile_declared === null || PROFILES.includes(report.explanation.profile_declared)).toBe(true);
  expect(report.explanation.profile_diagnostic === null || typeof report.explanation.profile_diagnostic === "string").toBe(true);
  for (const row of report.explanation.inventory) {
    const step = row.next_step;
    expect(typeof step).toBe("string");
    if (row.state === "gap" || row.state === "undetermined") {
      expect(step.trim().length).toBeGreaterThan(0);
    }
  }
  expect(report).not.toHaveProperty("verdict");
  return report;
}

function assertTextMatches(output: PreviewOutput, report: Record<string, any>): void {
  expect(output.code).toBe(0);
  expect(output.stderr).toBe("");
  const lines = output.stdout.split("\n");
  expect(lines[0]).toBe(`schema: ${report.schema}`);
  expect(lines).toContain(`mode: ${report.explanation.mode}`);
  expect(lines).toContain(`facts: ${report.explanation.grounding.replaceAll("_", "-")}`);
  expect(lines).toContain(
    `grants_protected_gate: ${report.explanation.grants_protected_gate}`,
  );
  for (const key of [
    "suggested_profile",
    "suggested_profile_reason",
    "default_profile_in_use",
    "profile_state",
  ]) {
    expect(lines).toContain(`${key}: ${report.explanation[key]}`);
  }
  for (const key of ["profile_declared", "profile_diagnostic"]) {
    const value = report.explanation[key];
    expect(lines).toContain(`${key}: ${value === null ? "none" : value}`);
  }
  for (const row of report.explanation.inventory) {
    expect(
      lines.some((line) =>
        line.startsWith(`  ${row.rule_id} v${row.version} status=${row.status}`),
      ),
    ).toBe(true);
    expect(lines).toContain(`    next_step: ${row.next_step === "" ? "none" : row.next_step}`);
  }
  expect(output.stdout).not.toContain("verdict:");
}

describe("headless Rust preview consumer contract", () => {
  const config = callerConfig();

  it("emits versioned local JSON and consistent text over the caller fixture", () => {
    const json = runBinary(config.binary, config.root, ["--json"]);
    const report = assertContractShape(json);
    expect(report.explanation.mode).toBe("local");
    expect(report.explanation.base_oid).toBeNull();
    expect(report.explanation.head_oid).toBeNull();
    assertTextMatches(runBinary(config.binary, config.root, []), report);
  }, 60_000);

  it("emits base/head JSON and consistent text for a full OID pair", () => {
    const base = gitOid(config.root, "HEAD~1");
    const head = gitOid(config.root, "HEAD");
    const args = ["--base", base, "--head", head];
    const report = assertContractShape(runBinary(config.binary, config.root, [...args, "--json"]));
    expect(report.explanation.mode).toBe("base_head");
    expect(report.explanation.base_oid).toBe(base);
    expect(report.explanation.head_oid).toBe(head);
    expect(report.explanation.grants_protected_gate).toBe(false);
    assertTextMatches(runBinary(config.binary, config.root, args), report);
  }, 60_000);

  it("rejects incomplete pairs, arbitrary refs, and missing roots with exit 2", () => {
    const head = gitOid(config.root, "HEAD");
    const base = gitOid(config.root, "HEAD~1");
    for (const args of [
      ["--head", head],
      ["--base", base],
      ["--base", "main", "--head", head],
      ["--base", base, "--head", "HEAD"],
    ]) {
      const output = runBinary(config.binary, config.root, args);
      expect(output.code).toBe(2);
      expect(output.stdout).toBe("");
      expect(output.stderr.trim().length).toBeGreaterThan(0);
    }
    const missing = runBinary(config.binary, join(config.root, "absent-fixture-root"), []);
    expect(missing.code).toBe(2);
    expect(missing.stdout).toBe("");
    expect(missing.stderr.trim().length).toBeGreaterThan(0);
  }, 60_000);
});
