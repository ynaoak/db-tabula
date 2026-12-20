import { useT } from "../i18n";
import { useSchemaStore } from "../stores/use-schema-store";
import { AiFindingList } from "./AiFindingList";
import { AiProgress } from "./AiProgress";

/**
 * The AI panel's result area: the error, the structured review findings, the
 * raw/Markdown result, or the mode's hint — whichever applies.
 */
export function AiResultView() {
  const t = useT();
  const mode = useSchemaStore((s) => s.aiMode);
  const error = useSchemaStore((s) => s.aiError);
  const result = useSchemaStore((s) => s.aiResult);
  const findings = useSchemaStore((s) => s.aiFindings);
  const rawFallback = useSchemaStore((s) => s.aiRawFallback);
  const setResult = useSchemaStore((s) => s.setAiResult);
  const running = useSchemaStore((s) => s.aiStatus === "running");

  if (error) {
    return (
      <div className="px-3 py-2 text-xs text-red-400 font-mono whitespace-pre-wrap">{error}</div>
    );
  }
  if (running) {
    return (
      <div className="p-3">
        <AiProgress fallback={<IdleHint mode={mode} />} />
      </div>
    );
  }
  if (findings) return <AiFindingList findings={findings} />;
  if (result) {
    return (
      <>
        {rawFallback && (
          <div
            data-testid="ai-raw-note"
            className="px-3 py-1.5 text-[11px] text-amber-400 border-b border-gray-800"
          >
            {t.aiPanel.reviewRawNote}
          </div>
        )}
        <div className="flex flex-col h-full">
          <textarea
            data-testid="ai-result"
            value={result}
            onChange={(e) => setResult(e.target.value)}
            spellCheck={false}
            className="flex-1 min-h-0 w-full resize-none bg-transparent p-3 text-xs font-mono
                       text-gray-300 leading-relaxed focus:outline-none"
          />
          <div className="px-3 py-1 text-[11px] text-gray-500 border-t border-gray-800">
            {t.aiPanel.resultEditableHint}
          </div>
        </div>
      </>
    );
  }
  return <IdleHint mode={mode} />;
}

function IdleHint({ mode }: { mode: string }) {
  const t = useT();
  return (
    <div className="flex items-center justify-center h-full text-gray-600 text-sm px-4 text-center">
      {mode === "generate" ? t.aiPanel.generateHint : t.aiPanel.reviewHint}
    </div>
  );
}
