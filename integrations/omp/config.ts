export interface TrustedObserverConfig {
  binary: string;
  root: string;
}

export type ConfigResult =
  | { ok: true; config: TrustedObserverConfig }
  | {
    ok: false;
    reason: "trusted_config_missing" | "trusted_config_not_absolute";
  };

export const BINARY_ENV = "AW_SWE_OBSERVER_BINARY";
export const ROOT_ENV = "AW_SWE_OBSERVER_ROOT";

export function readTrustedObserverConfig(
  environment: Record<string, string | undefined>,
): ConfigResult {
  const binary = environment[BINARY_ENV];
  const root = environment[ROOT_ENV];
  if (!binary || !root) return { ok: false, reason: "trusted_config_missing" };
  if (!isAbsolutePath(binary) || !isAbsolutePath(root)) {
    return { ok: false, reason: "trusted_config_not_absolute" };
  }
  return { ok: true, config: { binary, root } };
}

export function processEnvironment(): Record<string, string | undefined> {
  const host = globalThis as typeof globalThis & {
    process?: { env?: Record<string, string | undefined> };
  };
  return host.process?.env ?? {};
}

function isAbsolutePath(value: string): boolean {
  return value.startsWith("/") || /^[A-Za-z]:[\\/]/.test(value) ||
    value.startsWith("\\\\");
}
