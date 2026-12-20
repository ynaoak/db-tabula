/**
 * Local-model provider — talks to any OpenAI-compatible chat-completions
 * endpoint on the user's machine (Ollama's `/v1`, LM Studio, llama.cpp's
 * server, …). This is the desktop / offline path: no API key, no data leaving
 * the machine.
 *
 * The local server must allow the app's origin via CORS (for Ollama, set
 * `OLLAMA_ORIGINS`). When it doesn't, the fetch fails and we surface a hint.
 */
import { type AiCompletionOptions, AiError, type AiProvider, type AiSettings } from "../types";

export function createLocalProvider(settings: AiSettings): AiProvider {
  return {
    kind: "local",
    label: "Local model (Ollama / OpenAI-compatible)",

    isConfigured: (s: AiSettings) =>
      s.localBaseUrl.trim().length > 0 && s.localModel.trim().length > 0,

    async complete({ system, messages, maxTokens, signal }: AiCompletionOptions): Promise<string> {
      const base = settings.localBaseUrl.trim().replace(/\/+$/, "");
      if (!base || !settings.localModel.trim()) {
        throw new AiError("Set the local model URL and name in AI settings.");
      }

      let res: Response;
      try {
        res = await fetch(`${base}/chat/completions`, {
          method: "POST",
          signal,
          headers: { "content-type": "application/json" },
          body: JSON.stringify({
            model: settings.localModel,
            max_tokens: maxTokens ?? 4096,
            messages: [{ role: "system", content: system }, ...messages],
          }),
        });
      } catch (err) {
        if (err instanceof DOMException && err.name === "AbortError") throw err;
        throw new AiError(
          `Could not reach the local model at ${base}. Is the server running, and does it allow this origin (CORS)?`,
        );
      }

      if (!res.ok) {
        throw new AiError(`Local model error (${res.status}): ${res.statusText}`);
      }

      const data = (await res.json()) as {
        choices?: Array<{ message?: { content?: string } }>;
      };
      const text = (data.choices?.[0]?.message?.content ?? "").trim();
      if (!text) throw new AiError("The local model returned an empty response.");
      return text;
    },
  };
}
