import {
  registerOmpObserver,
  type OmpExtensionApi,
  type StatusRecord,
} from "../index.ts";
import {
  createTrustedFileCallerSource,
  type TrustedFileCallerSource,
} from "../file-caller-source.ts";

function writeStatus(record: StatusRecord, source?: TrustedFileCallerSource): void {
  if (source) {
    try {
      source.observeRuntimeStatus(record);
    } catch {
      console.error("[aw-swe-omp-observer] caller_source_write_failed");
    }
  }
  console.error(`[aw-swe-omp-observer] ${JSON.stringify(record)}`);
}

export default function trustedFileCallerExtension(api: unknown): void {
  const callerRoot = process.env.AW_SWE_OBSERVER_CALLER_ROOT;
  const observerRoot = process.env.AW_SWE_OBSERVER_ROOT;
  let source: TrustedFileCallerSource | undefined;
  if (callerRoot || observerRoot) {
    try {
      if (!callerRoot || !observerRoot) {
        throw new Error("caller_source_paths_missing");
      }
      source = createTrustedFileCallerSource(callerRoot, observerRoot);
    } catch {
      console.error("[aw-swe-omp-observer] caller_source_unavailable");
    }
  }
  registerOmpObserver(api as OmpExtensionApi, {
    callerSource: source?.source,
    report: (record) => writeStatus(record, source),
  });
}
