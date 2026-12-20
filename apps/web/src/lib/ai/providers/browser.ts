import { browserModelState, generateInBrowser } from "../browser-llm";
/**
 * In-browser provider — runs a Qwen3.5 / Gemma 4 model on WebGPU inside a Web
 * Worker (see `browser-llm.ts`). No network calls at inference time and the
 * schema never leaves the browser. The model must be downloaded explicitly from
 * AI settings first, so nothing large is ever fetched implicitly.
 */
import { BROWSER_MAX_TOKENS } from "../browser-llm-utils";
import { type AiCompletionOptions, AiError, type AiProvider, type AiSettings } from "../types";

export function createBrowserProvider(settings: AiSettings): AiProvider {
  return {
    kind: "browser",
    label: "In-browser model (WebGPU)",

    isConfigured: (s: AiSettings) => s.browserModel.trim().length > 0,

    async complete({ system, messages, maxTokens, signal }: AiCompletionOptions): Promise<string> {
      const modelId = settings.browserModel.trim();
      const st = browserModelState();
      if (st.status !== "ready" || st.modelId !== modelId) {
        throw new AiError(
          "The in-browser model is not loaded. Open AI settings and click “Download & load model” first.",
        );
      }
      let text: string;
      try {
        text = await generateInBrowser(
          {
            system,
            messages: messages.map(({ role, content }) => ({ role, content })),
            maxTokens: Math.min(maxTokens ?? BROWSER_MAX_TOKENS, BROWSER_MAX_TOKENS),
          },
          signal,
        );
      } catch (err) {
        if (err instanceof DOMException && err.name === "AbortError") throw err;
        throw new AiError(
          `In-browser model error: ${err instanceof Error ? err.message : String(err)}`,
        );
      }
      const out = text.trim();
      if (!out) throw new AiError("The in-browser model returned an empty response.");
      return out;
    },
  };
}
