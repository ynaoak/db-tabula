import { useEffect, useRef, useState } from "react";
import { useT } from "../i18n";
import type { ImportFormat } from "../lib/import";
import { useSchemaStore } from "../stores/use-schema-store";

/**
 * Modal for importing an external schema (DrawDB JSON or a Prisma schema).
 * Accepts pasted text or a chosen file; the format auto-detects but can be
 * forced. On import the store converts to DDL, loads it, and parses.
 */
export function ImportDialog({ onClose }: { onClose: () => void }) {
  const importFromText = useSchemaStore((s) => s.importFromText);
  const t = useT();
  const [text, setText] = useState("");
  const [format, setFormat] = useState<"auto" | ImportFormat>("auto");
  const fileRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    const handleKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") onClose();
    };
    window.addEventListener("keydown", handleKeyDown);
    return () => window.removeEventListener("keydown", handleKeyDown);
  }, [onClose]);

  const onFile = async (file: File) => {
    const content = await file.text();
    setText(content);
    if (file.name.endsWith(".prisma")) setFormat("prisma");
    else if (file.name.endsWith(".hcl")) setFormat("atlas-hcl");
    else if (file.name.endsWith(".json") || file.name.endsWith(".ddb")) setFormat("drawdb");
  };

  const doImport = async () => {
    if (!text.trim()) return;
    await importFromText(text, format === "auto" ? undefined : format);
    onClose();
  };

  return (
    // Click-outside-to-close is a pointer affordance only; the keyboard paths
    // are the Escape listener above and the × button below, so the backdrop is
    // presentational and needs no key handler of its own.
    // biome-ignore lint/a11y/useKeyWithClickEvents: Escape and × cover keyboard.
    <div
      role="presentation"
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/60 p-4"
      data-testid="import-dialog"
      onClick={(e) => {
        if (e.target === e.currentTarget) onClose();
      }}
    >
      <div className="w-full max-w-2xl rounded-lg border border-gray-700 bg-gray-900 shadow-xl">
        <div className="flex items-center justify-between border-b border-gray-800 px-4 py-2.5">
          <h2 className="text-sm font-semibold text-gray-100">{t.importDialog.title}</h2>
          <button
            type="button"
            onClick={onClose}
            className="text-gray-500 hover:text-gray-300 text-lg leading-none"
            aria-label={t.importDialog.close}
          >
            ×
          </button>
        </div>

        <div className="p-4 space-y-3">
          <p className="text-xs text-gray-500">{t.importDialog.hint}</p>

          <div className="flex items-center gap-2">
            <select
              data-testid="import-format"
              value={format}
              onChange={(e) => setFormat(e.target.value as "auto" | ImportFormat)}
              className="bg-gray-800 text-gray-200 text-xs rounded px-2 py-1 border border-gray-700
                         focus:outline-none focus:border-brand-500 cursor-pointer"
            >
              <option value="auto">{t.importDialog.auto}</option>
              <option value="drawdb">DrawDB JSON</option>
              <option value="prisma">Prisma schema</option>
              <option value="atlas-hcl">Atlas HCL</option>
            </select>

            <input
              ref={fileRef}
              type="file"
              accept=".json,.ddb,.prisma,.hcl,application/json,text/plain"
              className="hidden"
              data-testid="import-file"
              onChange={(e) => {
                const f = e.target.files?.[0];
                if (f) void onFile(f);
              }}
            />
            <button
              type="button"
              onClick={() => fileRef.current?.click()}
              className="text-xs px-2 py-1 rounded bg-gray-800 hover:bg-gray-700 text-gray-300
                         border border-gray-700 transition-colors"
            >
              {t.importDialog.chooseFile}
            </button>
          </div>

          <textarea
            data-testid="import-text"
            value={text}
            onChange={(e) => setText(e.target.value)}
            placeholder={t.importDialog.placeholder}
            spellCheck={false}
            className="w-full h-56 bg-gray-950 text-gray-300 text-xs font-mono px-3 py-2 rounded
                       border border-gray-800 resize-none focus:outline-none focus:border-brand-500"
          />
        </div>

        <div className="flex items-center justify-end gap-2 border-t border-gray-800 px-4 py-2.5">
          <button
            type="button"
            onClick={onClose}
            className="text-xs px-3 py-1.5 rounded text-gray-400 hover:text-gray-200 transition-colors"
          >
            {t.importDialog.cancel}
          </button>
          <button
            type="button"
            data-testid="import-confirm"
            onClick={doImport}
            disabled={!text.trim()}
            className="text-xs px-3 py-1.5 rounded bg-brand-700 hover:bg-brand-600 disabled:opacity-40
                       text-white font-medium transition-colors"
          >
            {t.importDialog.import}
          </button>
        </div>
      </div>
    </div>
  );
}
