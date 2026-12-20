/**
 * AI-assistant provider abstraction.
 *
 * db-tabula talks to an LLM through a small, swappable provider interface so
 * the same features (NL→DDL, schema review) work across deployment modes:
 *
 *  - `claude` — bring-your-own Anthropic API key, called directly from the
 *    browser. Works on the hosted web app with no backend.
 *  - `local` — a local OpenAI-compatible / Ollama endpoint (e.g. the desktop
 *    app talking to a model on `localhost`). Works offline.
 *  - `browser` — a Qwen3.5 / Gemma 4 model run entirely in the browser on WebGPU
 *    (transformers.js in a Web Worker). Downloaded once on explicit request,
 *    then fully offline; the schema never leaves the browser.
 *
 * Future providers (a subscriber-hosted endpoint, an installed `claude` /
 * `codex` CLI bridge) implement the same {@link AiProvider} interface and slot
 * into the registry without touching feature code.
 */

/** Which backend the assistant talks to. */
export type AiProviderKind = "claude" | "local" | "browser";

/** A single chat message exchanged with the model. */
export interface AiMessage {
  role: "system" | "user" | "assistant";
  content: string;
  /** Stable identity for list rendering (e.g. React keys in the chat log).
   * Optional because one-off completion requests (generate/review) build
   * throwaway messages that are never rendered as a list. */
  id?: string;
}

/** Persisted, per-provider configuration. */
export interface AiSettings {
  /** The active provider. */
  provider: AiProviderKind;
  /** Anthropic API key (only used by the `claude` provider). */
  claudeApiKey: string;
  /** Anthropic model id. */
  claudeModel: string;
  /** Base URL of the local OpenAI-compatible server (only used by `local`). */
  localBaseUrl: string;
  /** Local model name. */
  localModel: string;
  /** Hugging Face model id for the in-browser provider (only used by `browser`). */
  browserModel: string;
}

/** Model architecture family; picks the transformers.js class and session set. */
export type BrowserModelFamily = "qwen3_5" | "gemma4";

/** A selectable in-browser model. */
export interface BrowserModelPreset {
  id: string;
  label: string;
  family: BrowserModelFamily;
  /** Approximate one-time download of the q4f16 weights, in MB (GPUs without
   * `shader-f16` load the q4 variant instead, roughly 10-15% larger). */
  approxDownloadMB: number;
}

/** In-browser models offered in settings (Apache-2.0, ONNX, q4f16 / q4). */
export const BROWSER_MODEL_PRESETS: BrowserModelPreset[] = [
  {
    id: "onnx-community/Qwen3.5-4B-ONNX",
    label: "Qwen3.5 4B (recommended)",
    family: "qwen3_5",
    approxDownloadMB: 3000,
  },
  {
    id: "onnx-community/gemma-4-E4B-it-ONNX",
    label: "Gemma 4 E4B (larger, higher quality)",
    family: "gemma4",
    approxDownloadMB: 5200,
  },
];

/** The in-browser model new projects start with. */
export const DEFAULT_BROWSER_MODEL = BROWSER_MODEL_PRESETS[0].id;

/** A suggested Ollama model tag for the `local` provider. */
export interface LocalModelPreset {
  id: string;
  /** Short, hedged hint shown next to the tag (sizes are approximate). */
  note: string;
}

/** Ollama models offered as quick picks (free text is still allowed). */
export const LOCAL_MODEL_PRESETS: LocalModelPreset[] = [
  { id: "qwen3.6:27b", note: "High quality, approx. 17-18 GB download; 32 GB RAM or 24 GB VRAM" },
  { id: "qwen3.5:9b", note: "Balanced, approx. 6.6 GB download; 16 GB RAM" },
  { id: "gemma4:26b", note: "Large Gemma 4, approx. 16 GB download" },
  { id: "gemma4:12b", note: "Mid-size Gemma 4, approx. 7.7 GB download" },
];

/** The recommended default settings a new project starts from. */
export const DEFAULT_AI_SETTINGS: AiSettings = {
  provider: "claude",
  claudeApiKey: "",
  claudeModel: "claude-opus-4-8",
  // Ollama's OpenAI-compatible endpoint; works with LM Studio etc. too.
  localBaseUrl: "http://localhost:11434/v1",
  localModel: "qwen3.5:9b",
  browserModel: DEFAULT_BROWSER_MODEL,
};

/** Options for a single completion request. */
export interface AiCompletionOptions {
  system: string;
  messages: AiMessage[];
  /** Upper bound on output tokens. */
  maxTokens?: number;
  /** Abort signal so the UI can cancel an in-flight request. */
  signal?: AbortSignal;
}

/** A chat-completion backend. Implementations are pure network adapters. */
export interface AiProvider {
  readonly kind: AiProviderKind;
  /** Human-readable label for the UI. */
  readonly label: string;
  /** Run one completion and return the assistant's text. */
  complete(options: AiCompletionOptions): Promise<string>;
  /** Whether the current settings are sufficient to make a request. */
  isConfigured(settings: AiSettings): boolean;
}

/** Raised when a provider call fails; carries a user-facing message. */
export class AiError extends Error {
  constructor(message: string) {
    super(message);
    this.name = "AiError";
  }
}
