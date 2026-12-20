/**
 * Anthropic Claude provider — bring-your-own-key, called directly from the
 * browser via the Messages API. Requires the
 * `anthropic-dangerous-direct-browser-access` header to bypass the SDK's
 * browser guard (we use raw `fetch`, not the SDK, to keep the bundle small).
 *
 * The API key lives only in the user's browser (IndexedDB) and is sent solely
 * to `api.anthropic.com` — never to db-tabula.
 */
import { type AiCompletionOptions, AiError, type AiProvider, type AiSettings } from "../types";

const ENDPOINT = "https://api.anthropic.com/v1/messages";
const API_VERSION = "2023-06-01";

export function createClaudeProvider(settings: AiSettings): AiProvider {
  return {
    kind: "claude",
    label: "Claude API (key)",

    isConfigured: (s: AiSettings) => s.claudeApiKey.trim().length > 0,

    async complete({ system, messages, maxTokens, signal }: AiCompletionOptions): Promise<string> {
      if (!settings.claudeApiKey.trim()) {
        throw new AiError("Set your Anthropic API key in AI settings.");
      }

      let res: Response;
      try {
        res = await fetch(ENDPOINT, {
          method: "POST",
          signal,
          headers: {
            "content-type": "application/json",
            "x-api-key": settings.claudeApiKey.trim(),
            "anthropic-version": API_VERSION,
            "anthropic-dangerous-direct-browser-access": "true",
          },
          body: JSON.stringify({
            model: settings.claudeModel,
            max_tokens: maxTokens ?? 4096,
            system,
            messages: messages.map((m) => ({ role: m.role, content: m.content })),
          }),
        });
      } catch (err) {
        if (err instanceof DOMException && err.name === "AbortError") throw err;
        throw new AiError("Could not reach the Claude API. Check your network connection.");
      }

      if (!res.ok) {
        const detail = await safeErrorMessage(res);
        throw new AiError(`Claude API error (${res.status}): ${detail}`);
      }

      const data = (await res.json()) as {
        content?: Array<{ type: string; text?: string }>;
      };
      const text = (data.content ?? [])
        .filter((b) => b.type === "text" && typeof b.text === "string")
        .map((b) => b.text)
        .join("")
        .trim();
      if (!text) throw new AiError("Claude returned an empty response.");
      return text;
    },
  };
}

async function safeErrorMessage(res: Response): Promise<string> {
  try {
    const body = (await res.json()) as { error?: { message?: string } };
    return body.error?.message ?? res.statusText;
  } catch {
    return res.statusText;
  }
}
