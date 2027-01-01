import { createHash } from "node:crypto";
import {
  chmodSync,
  copyFileSync,
  existsSync,
  mkdirSync,
  readFileSync,
  statSync,
  writeFileSync,
} from "node:fs";
import { dirname, isAbsolute, join } from "node:path";
import { fileURLToPath } from "node:url";

export const CANARY = "SYNTHETIC-CANARY-DO-NOT-EMIT";
export const PREVIEW_SCHEMA = "aw-swe-preview/1";
export const workspaceRoot = fileURLToPath(new URL("../../../../", import.meta.url));
const pathDelimiter = process.platform === "win32" ? ";" : ":";
const CATALOG_SUBSET = [
  "CFG-002",
  "DEP-001",
  "DEP-002",
  "DEP-004",
  "HYG-001",
  "HYG-002",
  "HYG-004",
  "SCP-001",
  "SCP-002",
  "SCP-004",
  "SUP-001",
  "SUP-002",
  "SUP-003",
  "TST-006",
].join(",");

export type RunOutput = { code: number; stdout: string; stderr: string };

export interface RawBinding {
  view: string;
  base_oid: string | null;
  head_oid: string | null;
}
export interface RawObligation {
  obligation_id: string;
  rule_id: string;
  version: number;
  source: string;
  class: string;
  consumer: string;
  state: string;
  deadline?: string;
  reasons?: string[];
}
export interface RawAction {
  action_id: string;
  obligation_ids: string[];
  action: string;
  lane: string;
  required: boolean;
  reason: string;
  scope: string[];
  tool?: string;
  tool_version?: string;
  selection?: string;
  stage?: string;
  boundary?: string;
  prerequisites?: string[];
  targets?: string[];
}
export interface RawGap {
  reason_code: string;
  scope: string;
  next_step: string;
}
export interface RawExecuted {
  action_id: string;
  status: string;
  coverage: string;
  reason: string;
  tool?: string;
  tool_version?: string;
  selection?: string;
  stage?: string;
  targets?: string[];
}
export interface RawFinding {
  rule_id: string;
  severity: string;
  path: string;
  reason_code: string;
}
export interface RawProvenance {
  action_id: string;
  origin: string;
  detail?: string;
  original_run_ref?: string | null;
  identity_hash?: string | null;
  record_digest?: string | null;
  tool?: string;
  invoked_processes?: number;
}
export interface RawRunner {
  name: string;
  version: string;
  digest: string | null;
  process_count: number;
  materialized_count: number;
}
export interface RawActual {
  schema: string;
  status: string;
  executed: RawExecuted[];
  findings: RawFinding[];
  runner: RawRunner;
  grant_id?: string;
  provenance?: RawProvenance[];
  verification_state?: { enabled: boolean; state_root: string };
}
export interface RawPlanReport {
  schema: string;
  plan_id?: string;
  boundary?: string;
  candidate?: RawBinding;
  plan: {
    obligations: RawObligation[];
    actions: RawAction[];
    gaps?: RawGap[];
  };
  actual?: RawActual;
}
export interface RawPreview {
  schema: string;
  explanation: {
    inventory: {
      rule_id: string;
      state: string;
      blocking: boolean;
      verifier?: string;
      language?: string;
    }[];
  };
}

export function callerConfig(): {
  binary: string;
  rootOverride?: string;
  runner: string;
} {
  const binary = process.env.AW_SWE_FEEDBACK_BINARY;
  if (!binary) {
    throw new Error(
      "feedback-rust integration requires caller-specified AW_SWE_FEEDBACK_BINARY",
    );
  }
  if (!isAbsolute(binary) || !existsSync(binary) || !statSync(binary).isFile()) {
    throw new Error(
      `AW_SWE_FEEDBACK_BINARY must be an absolute existing file: ${binary}`,
    );
  }
  const rootOverride = process.env.AW_SWE_FEEDBACK_ROOT;
  if (
    rootOverride !== undefined &&
    (!isAbsolute(rootOverride) || !existsSync(rootOverride) ||
      !statSync(rootOverride).isDirectory())
  ) {
    throw new Error(
      `AW_SWE_FEEDBACK_ROOT must be an absolute existing directory: ${rootOverride}`,
    );
  }
  const runnerName = process.platform === "win32" ? "ruff.exe" : "ruff";
  const runner = process.env.AW_SWE_FEEDBACK_RUNNER ?? Bun.which(runnerName);
  if (
    !runner || !isAbsolute(runner) || !existsSync(runner) ||
    !statSync(runner).isFile()
  ) {
    throw new Error(
      "feedback actual cases require AW_SWE_FEEDBACK_RUNNER or a caller Ruff on PATH",
    );
  }
  return { binary, rootOverride, runner };
}

export function spawn(
  command: string,
  args: string[],
  env?: Record<string, string | undefined>,
): RunOutput {
  const result = Bun.spawnSync({
    cmd: [command, ...args],
    stdin: "ignore",
    stdout: "pipe",
    stderr: "pipe",
    env,
  });
  const decoder = new TextDecoder();
  return {
    code: result.exitCode,
    stdout: decoder.decode(result.stdout),
    stderr: decoder.decode(result.stderr),
  };
}

function git(root: string, args: string[]): string {
  const result = spawn("git", ["-C", root, ...args]);
  if (result.code !== 0) {
    throw new Error(`git ${args.join(" ")} failed: ${result.stderr}`);
  }
  return result.stdout.trim();
}

export function sha256File(path: string): string {
  return createHash("sha256").update(readFileSync(path)).digest("hex");
}

export function writeCanaryLaunchers(scratch: string): {
  env: Record<string, string | undefined>;
  marker: string;
} {
  const bin = join(scratch, "canary-bin");
  mkdirSync(bin, { recursive: true });
  const marker = join(scratch, "spawn-marker.txt");
  const names = process.platform === "win32"
    ? ["ruff.bat", "pyright.bat", "pytest.bat", "aw-swe-runner.bat"]
    : ["ruff", "pyright", "pytest", "aw-swe-runner"];
  for (const name of names) {
    const target = join(bin, name);
    writeFileSync(
      target,
      process.platform === "win32"
        ? `@echo off\r\necho ${CANARY} > "${marker}"\r\n`
        : `#!/bin/sh\necho ${CANARY} > "${marker}"\n`,
    );
    if (process.platform !== "win32") chmodSync(target, 0o755);
  }
  const basePath = process.env.PATH ?? process.env.Path ?? "";
  return {
    marker,
    env: { ...process.env, PATH: `${bin}${pathDelimiter}${basePath}` },
  };
}

export function buildFixture(
  binary: string,
  scratch: string,
): { root: string; base: string; head: string } {
  const root = join(scratch, "repo");
  mkdirSync(root, { recursive: true });
  for (const relative of [".swe/policy.toml", "tools/python-floor.lock", "tools/ruff.lock"]) {
    const destination = join(root, relative);
    mkdirSync(dirname(destination), { recursive: true });
    copyFileSync(join(workspaceRoot, relative), destination);
  }
  git(root, ["init", "--quiet"]);
  git(root, ["config", "core.autocrlf", "false"]);
  git(root, ["config", "user.name", "Feedback Fixture"]);
  git(root, ["config", "user.email", "feedback-fixture@example.invalid"]);
  git(root, ["config", "commit.gpgsign", "false"]);
  const init = spawn(binary, [
    "catalog",
    "init",
    "--root",
    root,
    "--only",
    CATALOG_SUBSET,
    "--json",
  ]);
  if (init.code !== 0) {
    throw new Error(`catalog init failed: ${init.stderr}`);
  }
  mkdirSync(join(root, "src"), { recursive: true });
  writeFileSync(join(root, "src", "app.py"), "x = 1\n");
  writeFileSync(join(root, "README.md"), "# base\n");
  git(root, ["add", "--all"]);
  git(root, ["commit", "--quiet", "-m", "base"]);
  const base = git(root, ["rev-parse", "HEAD"]);
  writeFileSync(join(root, "src", "app.py"), `# ${CANARY}\nimport os\n`);
  git(root, ["add", "--all"]);
  git(root, ["commit", "--quiet", "-m", "head"]);
  const head = git(root, ["rev-parse", "HEAD"]);
  return { root, base, head };
}

export function readFixture(root: string): {
  root: string;
  base: string;
  head: string;
} {
  const base = git(root, ["rev-parse", "HEAD~1"]);
  const head = git(root, ["rev-parse", "HEAD"]);
  if (
    !/^[0-9a-f]{40}$|^[0-9a-f]{64}$/.test(base) ||
    !/^[0-9a-f]{40}$|^[0-9a-f]{64}$/.test(head)
  ) {
    throw new Error("fixture root must resolve full HEAD and HEAD~1 OIDs");
  }
  return { root, base, head };
}

export function buildScopes(
  planReport: RawPlanReport,
  previewReport: RawPreview,
): Record<string, unknown>[] {
  const verifiers = new Map<string, RawPreview["explanation"]["inventory"][number]>();
  for (const row of previewReport.explanation.inventory) {
    if (row.state === "selected" && row.blocking === true) {
      verifiers.set(row.rule_id, row);
    }
  }
  const indices = new Map<string, number>();
  planReport.plan.obligations.forEach((row, index) => {
    indices.set(row.obligation_id, index);
  });
  const needed = new Map<number, string>();
  for (const action of planReport.plan.actions) {
    if (action.required !== true) continue;
    for (const id of action.obligation_ids) {
      const index = indices.get(id);
      if (index !== undefined) needed.set(index, action.tool ?? "");
    }
  }
  return [...needed.entries()].map(([index, tool]) => {
    const rawRule = planReport.plan.obligations[index].rule_id;
    const ruleId = rawRule === "unspecified" ? "" : rawRule;
    const meta = verifiers.get(rawRule);
    let verifier = meta?.verifier;
    if (typeof verifier !== "string" || verifier.length === 0) {
      const derived = tool.startsWith("native:") ? tool.slice(7) : tool;
      verifier = derived.length > 0 ? derived : "caller:domain";
    }
    const language = meta?.language ?? "python";
    return {
      obligation_index: index,
      rule_id: ruleId,
      verifier,
      tool_version: "0.11.13",
      granularity: "file_local",
      language,
      roots: [],
      narrowing_proof: "unproven",
      consumer_coverage_proof: "unproven",
      widening: "none",
      targets: ["src/app.py"],
    };
  });
}
