import { type ReactNode, useEffect, useRef, useState, useSyncExternalStore } from "react";
import { useT } from "../i18n";
import { browserGenerationState, subscribeBrowserModel } from "../lib/ai/browser-llm";
import { describeGeneration, previewStream } from "../lib/ai/browser-llm-utils";
import { useSchemaStore } from "../stores/use-schema-store";

/** Material Symbols "progress_activity" (viewBox 0 -960 960 960). */
const SPINNER_PATH =
  "M480-80q-82 0-155-31.5t-127.5-86Q143-252 111.5-325T80-480q0-83 31.5-155.5t86-127Q252-817 325-848.5T480-880q17 0 28.5 11.5T520-840q0 17-11.5 28.5T480-800q-133 0-226.5 93.5T160-480q0 133 93.5 226.5T480-160q133 0 226.5-93.5T800-480q0-17 11.5-28.5T840-520q17 0 28.5 11.5T880-480q0 82-31.5 155t-86 127.5q-54.5 54.5-127 86T480-80Z";

/** Re-render once a second while mounted so elapsed time ticks before the first token. */
function useNow(intervalMs = 1000): number {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    const id = setInterval(() => setNow(Date.now()), intervalMs);
    return () => clearInterval(id);
  }, [intervalMs]);
  return now;
}

/**
 * Live progress of the in-browser model: prompt processing / token counter /
 * speed / elapsed time, the chunk position of a multi-chunk review, and a
 * streaming preview of the text. Renders `fallback` for any other provider or
 * when no generation is running.
 */
export function AiProgress({ fallback = null }: { fallback?: ReactNode }) {
  const t = useT();
  const provider = useSchemaStore((s) => s.aiSettings?.provider);
  const gen = useSyncExternalStore(subscribeBrowserModel, browserGenerationState);
  const now = useNow();
  const previewRef = useRef<HTMLPreElement>(null);
  const text = gen?.text ?? "";

  // biome-ignore lint/correctness/useExhaustiveDependencies: scroll whenever the text grows
  useEffect(() => {
    const el = previewRef.current;
    if (el) el.scrollTop = el.scrollHeight;
  }, [text]);

  if (provider !== "browser" || !gen) return <>{fallback}</>;

  const d = describeGeneration(gen, now);
  const sec = d.elapsedSec.toFixed(0);
  const preview = previewStream(text);
  const status =
    d.phase === "prefill"
      ? t.aiPanel.progressPrefill(d.promptTokens, sec)
      : t.aiPanel.progressGenerating(
          d.tokens,
          d.tokensPerSec === null ? "–" : d.tokensPerSec.toFixed(1),
          sec,
        );

  return (
    <div data-testid="ai-progress" className="space-y-2">
      <div className="flex items-center gap-1.5 text-[11px] text-gray-500">
        <svg
          viewBox="0 -960 960 960"
          className="w-3.5 h-3.5 shrink-0 fill-current text-brand-400 animate-spin"
          aria-hidden="true"
        >
          <path d={SPINNER_PATH} />
        </svg>
        <span>
          {gen.chunk && (
            <span className="text-brand-400">
              {t.aiPanel.progressChunk(gen.chunk.index, gen.chunk.total)} ·{" "}
            </span>
          )}
          {status}
        </span>
      </div>
      {(preview.text || preview.thinking) && (
        <pre
          ref={previewRef}
          data-testid="ai-progress-preview"
          className="max-h-[8.5rem] overflow-auto rounded bg-gray-950 border border-gray-800 px-2 py-1.5
                     text-[11px] font-mono leading-relaxed text-gray-400 whitespace-pre-wrap"
        >
          {preview.text}
          {preview.thinking && (
            <span className="text-gray-600 italic">{t.aiPanel.progressThinking}</span>
          )}
        </pre>
      )}
    </div>
  );
}
