/**
 * Singleton Comlink wrapper around the core Web Worker.
 * Import `coreWorker` anywhere in the UI to call WASM functions
 * without blocking the main thread.
 */
import { wrap } from "comlink";
import type { CoreWorkerApi } from "../workers/core.worker";

// Vite's ?worker syntax — this creates a proper ES-module worker
// eslint-disable-next-line @typescript-eslint/ban-ts-comment
// @ts-ignore — Vite injects the correct worker type
import CoreWorkerClass from "../workers/core.worker?worker";

let _worker: Worker | null = null;
let _client: ReturnType<typeof wrap<CoreWorkerApi>> | null = null;

export function getCoreWorker(): ReturnType<typeof wrap<CoreWorkerApi>> {
  if (!_client) {
    _worker = new CoreWorkerClass() as Worker;
    _client = wrap<CoreWorkerApi>(_worker);
  }
  return _client;
}

/** Pre-warm the WASM module in the background. Call during app init. */
export function warmUpWorker() {
  getCoreWorker()
    .ping()
    .catch((err: unknown) => {
      console.error("WASM worker failed to initialise:", err);
      // Lazy-import to avoid a circular dep at module load time.
      import("../stores/use-toast-store").then(({ toast }) => {
        toast.error("The schema engine failed to start. Try reloading the page.");
      });
    });
}
