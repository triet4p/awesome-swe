import { type OmpExtensionApi, registerOmpObserver } from "./observer";

export { registerOmpObserver } from "./observer";
export type {
  ObserverHandle,
  ObserverOptions,
  OmpEventName,
  OmpExtensionApi,
  StatusRecord,
} from "./observer";

export default function ompObserverExtension(api: unknown): void {
  registerOmpObserver(api as OmpExtensionApi);
}
