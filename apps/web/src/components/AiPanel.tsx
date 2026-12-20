import { useEffect, useState } from "react";
import { useI18n } from "../i18n";
import type { AiMode } from "../stores/use-schema-store";
import { useSchemaStore } from "../stores/use-schema-store";
import { toast } from "../stores/use-toast-store";
import { AiChatView } from "./AiChatView";
import { findingsToText } from "./AiFindingList";
import { AiResultView } from "./AiResultView";
import { AiSettings } from "./AiSettings";

/**
 * AI assistant panel. Two modes:
 *  - **Generate** — natural language → DDL for the current dialect, with a
 *    one-click "apply to editor".
 *  - **Review** — the model critiques the parsed schema, building on the
 *    deterministic lint findings.
 *
 * The backend (Claude API key, or a local OpenAI-compatible model) is chosen in
 * the settings drawer.
 */
export function AiPanel() {
  const aiSettings = useSchemaStore((s) => s.aiSettings);
  const initAi = useSchemaStore((s) => s.initAi);
  const mode = useSchemaStore((s) => s.aiMode);
  const setMode = useSchemaStore((s) => s.setAiMode);
  const prompt = useSchemaStore((s) => s.aiPrompt);
  const setPrompt = useSchemaStore((s) => s.setAiPrompt);
  const result = useSchemaStore((s) => s.aiResult);
  const status = useSchemaStore((s) => s.aiStatus);
  const runAi = useSchemaStore((s) => s.runAi);
  const cancelAi = useSchemaStore((s) => s.cancelAi);
  const applyGeneratedDdl = useSchemaStore((s) => s.applyGeneratedDdl);
  const dialect = useSchemaStore((s) => s.dialect);
  const { t, lang } = useI18n();
  const findings = useSchemaStore((s) => s.aiFindings);
  const [showSettings, setShowSettings] = useState(false);
  const [copied, setCopied] = useState(false);

  useEffect(() => {
    if (!aiSettings) void initAi();
  }, [aiSettings, initAi]);

  const running = status === "running";

  const copyResult = () => {
    const text = findings ? findingsToText(findings) : result;
    if (!text) return;
    navigator.clipboard.writeText(text).then(
      () => {
        setCopied(true);
        setTimeout(() => setCopied(false), 2000);
      },
      () => toast.error(t.common.copyFailed),
    );
  };

  return (
    <div className="flex flex-col h-full">
      {/* Toolbar */}
      <div className="flex items-center gap-1 px-3 py-2 border-b border-gray-800 bg-gray-900">
        <span className="text-xs font-medium text-gray-400 uppercase tracking-wider mr-1">
          {t.aiPanel.title}
        </span>
        {(["generate", "review", "chat"] as AiMode[]).map((m) => (
          <button
            key={m}
            type="button"
            data-testid={`ai-mode-${m}`}
            onClick={() => setMode(m)}
            className={`text-xs px-2 py-0.5 rounded font-medium transition-colors ${
              mode === m ? "bg-brand-700 text-white" : "text-gray-400 hover:text-gray-200"
            }`}
          >
            {m === "generate"
              ? t.aiPanel.generate
              : m === "review"
                ? t.aiPanel.review
                : t.aiPanel.chat}
          </button>
        ))}
        <button
          type="button"
          data-testid="ai-settings-toggle"
          onClick={() => setShowSettings((v) => !v)}
          className={`ml-auto text-xs px-2 py-1 rounded font-medium transition-colors ${
            showSettings ? "bg-brand-700 text-white" : "text-gray-400 hover:text-gray-200"
          }`}
        >
          {t.aiPanel.settings}
        </button>
      </div>

      {showSettings ? (
        <div className="flex-1 overflow-auto">
          <AiSettings />
        </div>
      ) : mode === "chat" ? (
        <AiChatView />
      ) : (
        <div className="flex-1 overflow-hidden flex flex-col">
          {mode === "generate" && (
            <div className="border-b border-gray-800">
              <textarea
                data-testid="ai-prompt"
                value={prompt}
                onChange={(e) => setPrompt(e.target.value)}
                placeholder={t.aiPanel.promptPlaceholder(dialect)}
                spellCheck={false}
                className="w-full h-24 bg-gray-950 text-gray-300 text-xs px-3 py-2 resize-none
                           focus:outline-none border-0"
              />
            </div>
          )}

          <div className="flex items-center gap-2 px-3 py-2 border-b border-gray-800">
            <button
              type="button"
              data-testid="ai-run"
              onClick={() => void runAi(lang)}
              disabled={running}
              className="px-2 py-1 text-xs font-medium rounded bg-brand-700 hover:bg-brand-600
                         disabled:opacity-40 text-white transition-colors focus:outline-none"
            >
              {running
                ? t.aiPanel.running
                : mode === "generate"
                  ? t.aiPanel.generate
                  : t.aiPanel.review}
            </button>
            {running && (
              <button
                type="button"
                data-testid="ai-cancel"
                onClick={cancelAi}
                className="px-2 py-1 text-xs font-medium rounded bg-gray-800 hover:bg-gray-700
                           text-gray-300 border border-gray-700 transition-colors focus:outline-none"
              >
                {t.aiPanel.cancel}
              </button>
            )}
            {mode === "generate" && result && !running && (
              <button
                type="button"
                data-testid="ai-apply"
                onClick={() => void applyGeneratedDdl()}
                className="px-2 py-1 text-xs font-medium rounded bg-emerald-700 hover:bg-emerald-600
                           text-white transition-colors focus:outline-none"
              >
                {t.aiPanel.apply}
              </button>
            )}
            {(result || (findings && findings.length > 0)) && !running && (
              <button
                type="button"
                onClick={copyResult}
                className="ml-auto text-xs text-gray-500 hover:text-gray-300 transition-colors"
              >
                {copied ? t.common.copied : t.aiPanel.copy}
              </button>
            )}
          </div>

          <div className="flex-1 overflow-auto">
            <AiResultView />
          </div>
        </div>
      )}
    </div>
  );
}
