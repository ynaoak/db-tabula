/**
 * Pure helpers shared by the in-browser LLM worker and its main-thread client.
 * Kept free of worker / DOM / transformers.js imports so they are unit-testable.
 */

/** Aggregated model-download progress reported to the UI. */
export interface LlmLoadProgress {
  loadedBytes: number;
  totalBytes: number;
  /** File currently being fetched (last one that reported progress). */
  file: string;
}

/** A single chat turn passed to the worker. */
export interface LlmChatMessage {
  role: "system" | "user" | "assistant";
  content: string;
}

/** Request for one non-streaming completion. */
export interface LlmGenerateRequest {
  system: string;
  messages: LlmChatMessage[];
  maxTokens: number;
}

/** Hard cap on output tokens for the in-browser provider. */
export const BROWSER_MAX_TOKENS = 1024;

/**
 * Remove Qwen3-style reasoning blocks from model output. Handles complete
 * `<think>…</think>` blocks, an orphan closing tag (the chat template can
 * pre-open the block in the prompt), and an unterminated block (output cut off
 * mid-thought).
 */
export function stripThinking(text: string): string {
  let out = text.replace(/<think>[\s\S]*?<\/think>/g, "");
  const orphanClose = out.indexOf("</think>");
  if (orphanClose !== -1) out = out.slice(orphanClose + "</think>".length);
  const unterminated = out.indexOf("<think>");
  if (unterminated !== -1) out = out.slice(0, unterminated);
  return out.trim();
}

function isRecord(v: unknown): v is Record<string, unknown> {
  return typeof v === "object" && v !== null;
}

/** Accumulates transformers.js `progress_callback` events into overall bytes. */
export interface ProgressAggregator {
  /** Feed one raw event; returns new aggregate progress, or null if the event carried no byte info. */
  update(event: unknown): LlmLoadProgress | null;
}

/**
 * Build an aggregator over per-file download events. Each file reports
 * `{status:"progress", file, loaded, total}`; `{status:"done", file}` marks a
 * file complete. Totals only grow as new files are discovered, so the percentage
 * can dip when a large file starts — acceptable for a progress bar.
 */
export function createProgressAggregator(): ProgressAggregator {
  const files = new Map<string, { loaded: number; total: number }>();
  return {
    update(event) {
      if (!isRecord(event) || typeof event.file !== "string") return null;
      const file = event.file;
      if (event.status === "progress" && typeof event.loaded === "number") {
        const total = typeof event.total === "number" ? event.total : event.loaded;
        files.set(file, { loaded: event.loaded, total });
      } else if (event.status === "done") {
        const prev = files.get(file);
        if (prev) files.set(file, { loaded: prev.total, total: prev.total });
      } else {
        return null;
      }
      let loadedBytes = 0;
      let totalBytes = 0;
      for (const f of files.values()) {
        loadedBytes += f.loaded;
        totalBytes += f.total;
      }
      return { loadedBytes, totalBytes, file };
    },
  };
}

/** Download fraction in [0,1]; 0 when the total is not known yet. */
export function progressFraction(p: Pick<LlmLoadProgress, "loadedBytes" | "totalBytes">): number {
  if (p.totalBytes <= 0) return 0;
  return Math.min(1, Math.max(0, p.loadedBytes / p.totalBytes));
}

/** Minimum gap between progress events the worker sends (~10/s). */
export const PROGRESS_INTERVAL_MS = 100;

/** Phase of one in-browser generation. */
export type GenerationPhase = "prefill" | "generating";

/** Progress event the worker streams to the main thread during `generate`. */
export interface LlmGenerationProgress {
  phase: GenerationPhase;
  /** Tokens generated so far (0 during prefill). */
  tokens: number;
  /** Prompt length in tokens (known once the prompt is tokenised). */
  promptTokens: number;
  /** Raw text streamed so far (may still contain `<think>` blocks). */
  text: string;
}

/** Position of the current generation within a multi-chunk review. */
export interface GenerationChunk {
  index: number;
  total: number;
}

/** Live state of the generation currently running in the worker. */
export interface GenerationState {
  phase: GenerationPhase;
  promptTokens: number;
  tokens: number;
  /** `Date.now()` when the request was sent. */
  startedAt: number;
  /** `Date.now()` when the first token was reported; null while prefilling. */
  firstTokenAt: number | null;
  text: string;
  chunk?: GenerationChunk;
}

/** Derived numbers the progress UI shows. */
export interface GenerationSummary {
  phase: GenerationPhase;
  promptTokens: number;
  tokens: number;
  elapsedSec: number;
  /** Decode speed measured from the first token; null until measurable. */
  tokensPerSec: number | null;
}

/** Derive display numbers from a generation snapshot at time `now` (ms). */
export function describeGeneration(gen: GenerationState, now: number): GenerationSummary {
  const elapsedSec = Math.max(0, (now - gen.startedAt) / 1000);
  let tokensPerSec: number | null = null;
  if (gen.firstTokenAt !== null && gen.tokens > 0) {
    const decodeSec = (now - gen.firstTokenAt) / 1000;
    if (decodeSec > 0) tokensPerSec = gen.tokens / decodeSec;
  }
  return {
    phase: gen.phase,
    promptTokens: gen.promptTokens,
    tokens: gen.tokens,
    elapsedSec,
    tokensPerSec,
  };
}

/**
 * Rate limiter as a pure decision function: returns true when an event at
 * `now` (ms) may be sent, i.e. `force` is set or `intervalMs` has elapsed since
 * the last permitted one. Stateful only through the closure.
 */
export function createThrottle(intervalMs: number): (now: number, force?: boolean) => boolean {
  let last = Number.NEGATIVE_INFINITY;
  return (now, force = false) => {
    if (!force && now - last < intervalMs) return false;
    last = now;
    return true;
  };
}

/** Streamed text prepared for the live preview. */
export interface StreamPreview {
  /** Visible text with reasoning removed. */
  text: string;
  /** The model is inside an unterminated `<think>` block. */
  thinking: boolean;
}

/**
 * Like {@link stripThinking} but for partial, still-growing text: an
 * unterminated `<think>` hides its content and reports `thinking`.
 */
export function previewStream(raw: string): StreamPreview {
  const closed = raw.replace(/<think>[\s\S]*?<\/think>/g, "");
  const orphan = closed.indexOf("</think>");
  const afterOrphan = orphan === -1 ? closed : closed.slice(orphan + "</think>".length);
  const open = afterOrphan.indexOf("<think>");
  const thinking = open !== -1;
  const visible = thinking ? afterOrphan.slice(0, open) : afterOrphan;
  return { text: visible.trimStart(), thinking };
}
