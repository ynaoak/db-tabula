/**
 * Main-thread client for the in-browser LLM worker.
 *
 * Lazily spawns ONE dedicated worker (never on the UI thread's critical path),
 * tracks load state in a tiny external store so the settings UI and the
 * provider share it, and bridges AbortSignal → worker interrupt.
 */
import { proxy, wrap } from "comlink";
import type { LlmWorkerApi } from "../../workers/llm.worker";
// @ts-ignore — Vite injects the correct worker type
import LlmWorkerClass from "../../workers/llm.worker?worker";
import type {
  GenerationChunk,
  GenerationState,
  LlmGenerateRequest,
  LlmGenerationProgress,
  LlmLoadProgress,
} from "./browser-llm-utils";
import { BROWSER_MODEL_PRESETS, type BrowserModelFamily } from "./types";

/** Snapshot of the in-browser model lifecycle. */
export interface BrowserModelState {
  status: "idle" | "loading" | "ready" | "error";
  modelId: string | null;
  progress: LlmLoadProgress | null;
  error: string | null;
}

let state: BrowserModelState = { status: "idle", modelId: null, progress: null, error: null };
const listeners = new Set<() => void>();

function setState(next: BrowserModelState): void {
  state = next;
  for (const l of listeners) l();
}

/** Current state snapshot (stable reference until it changes). */
export function browserModelState(): BrowserModelState {
  return state;
}

/** Subscribe to state changes (for `useSyncExternalStore`). Returns unsubscribe. */
export function subscribeBrowserModel(listener: () => void): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

let generation: GenerationState | null = null;
let chunkContext: GenerationChunk | undefined;

function setGeneration(next: GenerationState | null): void {
  generation = next;
  for (const l of listeners) l();
}

/** Live generation snapshot, or null when idle (stable reference until it changes). */
export function browserGenerationState(): GenerationState | null {
  return generation;
}

/**
 * Tag generations with their position in a multi-chunk review (or clear it with
 * `undefined`). Applies to the running generation and to the ones that follow.
 */
export function setGenerationChunk(chunk: GenerationChunk | undefined): void {
  chunkContext = chunk;
  if (generation) setGeneration({ ...generation, chunk });
}

let worker: Worker | null = null;
let client: ReturnType<typeof wrap<LlmWorkerApi>> | null = null;

function getClient(): ReturnType<typeof wrap<LlmWorkerApi>> {
  if (!client) {
    worker = new LlmWorkerClass() as Worker;
    client = wrap<LlmWorkerApi>(worker);
  }
  return client;
}

/** True when the browser exposes WebGPU and a usable adapter exists. */
export async function isWebGpuAvailable(): Promise<boolean> {
  const gpu = (navigator as Navigator & { gpu?: { requestAdapter(): Promise<unknown | null> } })
    .gpu;
  if (!gpu) return false;
  try {
    return (await gpu.requestAdapter()) !== null;
  } catch {
    return false;
  }
}

/**
 * Download (or read from the browser cache) and initialise `modelId`.
 * Must be called from an explicit user action — it can fetch >1 GB.
 */
export async function loadBrowserModel(
  modelId: string,
  onProgress?: (p: LlmLoadProgress) => void,
): Promise<void> {
  if (state.status === "ready" && state.modelId === modelId) return;
  setState({ status: "loading", modelId, progress: null, error: null });
  const family: BrowserModelFamily =
    BROWSER_MODEL_PRESETS.find((p) => p.id === modelId)?.family ?? "qwen3_5";
  try {
    await getClient().load(
      modelId,
      family,
      proxy((p: LlmLoadProgress) => {
        setState({ ...state, progress: p });
        onProgress?.(p);
      }),
    );
    setState({ status: "ready", modelId, progress: null, error: null });
  } catch (err) {
    const error = err instanceof Error ? err.message : String(err);
    setState({ status: "error", modelId, progress: null, error });
    throw err;
  }
}

/** Run one completion in the worker; aborts the generation if `signal` fires. */
export async function generateInBrowser(
  req: LlmGenerateRequest,
  signal?: AbortSignal,
): Promise<string> {
  if (signal?.aborted) throw new DOMException("Aborted", "AbortError");
  const api = getClient();
  const onAbort = () => void api.abort();
  signal?.addEventListener("abort", onAbort, { once: true });
  const startedAt = Date.now();
  const initial: GenerationState = {
    phase: "prefill",
    promptTokens: 0,
    tokens: 0,
    startedAt,
    firstTokenAt: null,
    text: "",
    chunk: chunkContext,
  };
  setGeneration(initial);
  // Late events (after finish/abort) must not resurrect the state.
  let active = true;
  const onProgress = proxy((p: LlmGenerationProgress) => {
    if (!active || !generation || generation.startedAt !== startedAt) return;
    setGeneration({
      ...generation,
      phase: p.phase,
      promptTokens: p.promptTokens,
      tokens: p.tokens,
      text: p.text,
      firstTokenAt: generation.firstTokenAt ?? (p.phase === "generating" ? Date.now() : null),
    });
  });
  try {
    const text = await api.generate(req, onProgress);
    if (signal?.aborted) throw new DOMException("Aborted", "AbortError");
    return text;
  } finally {
    active = false;
    signal?.removeEventListener("abort", onAbort);
    if (generation?.startedAt === startedAt) setGeneration(null);
  }
}
