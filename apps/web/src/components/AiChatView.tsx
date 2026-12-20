import { useState } from "react";
import { useT } from "../i18n";
import { useSchemaStore } from "../stores/use-schema-store";
import { AiProgress } from "./AiProgress";

/** Q&A chat about the current schema (chat mode). */
export function AiChatView() {
  const chat = useSchemaStore((s) => s.aiChat);
  const status = useSchemaStore((s) => s.aiStatus);
  const error = useSchemaStore((s) => s.aiError);
  const sendChat = useSchemaStore((s) => s.sendChat);
  const clearAiChat = useSchemaStore((s) => s.clearAiChat);
  const t = useT();
  const [draft, setDraft] = useState("");
  const running = status === "running";

  const send = () => {
    const text = draft.trim();
    if (!text || running) return;
    setDraft("");
    void sendChat(text);
  };

  return (
    <div className="flex-1 overflow-hidden flex flex-col">
      <div className="flex-1 overflow-auto p-3 space-y-3" data-testid="ai-chat-log">
        {chat.length === 0 && !running ? (
          <div className="flex items-center justify-center h-full text-gray-600 text-sm px-4 text-center">
            {t.aiPanel.chatHint}
          </div>
        ) : (
          chat.map((m, i) => (
            <div
              key={m.id ?? i}
              data-testid={`ai-chat-${m.role}`}
              className={m.role === "user" ? "text-right" : "text-left"}
            >
              <div
                className={`inline-block max-w-[90%] rounded px-2.5 py-1.5 text-xs whitespace-pre-wrap text-left ${
                  m.role === "user" ? "bg-brand-700/40 text-gray-100" : "bg-gray-800 text-gray-200"
                }`}
              >
                {m.content}
              </div>
            </div>
          ))
        )}
        {running && (
          <AiProgress fallback={<div className="text-xs text-gray-500">{t.aiPanel.running}</div>} />
        )}
        {error && <div className="text-xs text-red-400 font-mono">{error}</div>}
      </div>

      <div className="border-t border-gray-800 p-2 flex items-end gap-2">
        <textarea
          data-testid="ai-chat-input"
          value={draft}
          onChange={(e) => setDraft(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter" && !e.shiftKey) {
              e.preventDefault();
              send();
            }
          }}
          placeholder={t.aiPanel.chatPlaceholder}
          spellCheck={false}
          rows={2}
          className="flex-1 bg-gray-950 text-gray-300 text-xs px-2 py-1.5 resize-none rounded
                     border border-gray-800 focus:outline-none focus:border-brand-500"
        />
        <button
          type="button"
          data-testid="ai-chat-send"
          onClick={send}
          disabled={running || !draft.trim()}
          className="px-2 py-1 text-xs font-medium rounded bg-brand-700 hover:bg-brand-600
                     disabled:opacity-40 text-white transition-colors focus:outline-none"
        >
          {t.aiPanel.send}
        </button>
        {chat.length > 0 && (
          <button
            type="button"
            onClick={clearAiChat}
            className="text-xs text-gray-500 hover:text-gray-300 transition-colors"
          >
            {t.aiPanel.clear}
          </button>
        )}
      </div>
    </div>
  );
}
