import { useEffect, useState } from "react";
import { useT } from "../i18n";
import { CATEGORY_LABELS, type SchemaTemplate, TEMPLATES } from "../lib/templates";
import { useSchemaStore } from "../stores/use-schema-store";

const CATEGORIES = [
  "all",
  "auth",
  "blog",
  "ecommerce",
  "task",
  "analytics",
  "social",
  "saas",
] as const;

type Filter = (typeof CATEGORIES)[number];

export function TemplateLibrary({ onClose }: { onClose: () => void }) {
  const { setDialect, setInputSql, parse } = useSchemaStore();
  const t = useT();
  const [filter, setFilter] = useState<Filter>("all");
  const [preview, setPreview] = useState<SchemaTemplate | null>(null);

  useEffect(() => {
    const handleKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") onClose();
    };
    window.addEventListener("keydown", handleKeyDown);
    return () => window.removeEventListener("keydown", handleKeyDown);
  }, [onClose]);

  const visible = filter === "all" ? TEMPLATES : TEMPLATES.filter((tp) => tp.category === filter);

  const applyTemplate = (tp: SchemaTemplate) => {
    setDialect(tp.dialect);
    setInputSql(tp.sql);
    void parse();
    onClose();
  };

  return (
    // biome-ignore lint/a11y/useKeyWithClickEvents: modal backdrop uses click-outside pattern
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/60 p-4"
      onClick={onClose}
    >
      {/* biome-ignore lint/a11y/useKeyWithClickEvents: stop propagation from modal content */}
      <div
        className="w-full max-w-4xl max-h-[80vh] flex flex-col rounded-lg border border-gray-700
                   bg-gray-900 shadow-xl"
        onClick={(e) => e.stopPropagation()}
      >
        {/* Header */}
        <div className="flex items-center justify-between border-b border-gray-800 px-4 py-2.5">
          <div>
            <h2 className="text-sm font-semibold text-gray-100">{t.templates.title}</h2>
            <p className="text-xs text-gray-500 mt-0.5">{t.templates.hint}</p>
          </div>
          <button
            type="button"
            onClick={onClose}
            className="text-gray-500 hover:text-gray-300 text-lg leading-none"
            aria-label={t.templates.close}
          >
            ×
          </button>
        </div>

        {/* Category filter */}
        <div className="flex gap-1 flex-wrap px-4 py-2 border-b border-gray-800 bg-gray-900/60">
          {CATEGORIES.map((cat) => (
            <button
              key={cat}
              type="button"
              onClick={() => setFilter(cat)}
              className={`text-xs px-2 py-0.5 rounded font-medium transition-colors ${
                filter === cat
                  ? "bg-brand-700 text-white"
                  : "text-gray-400 hover:text-gray-200 hover:bg-gray-800"
              }`}
            >
              {cat === "all" ? t.templates.all : CATEGORY_LABELS[cat]}
            </button>
          ))}
        </div>

        {/* Content: card grid + optional SQL preview */}
        <div className="flex flex-1 overflow-hidden">
          {/* Template cards */}
          <div className="w-72 flex-shrink-0 overflow-y-auto border-r border-gray-800 p-3 space-y-2">
            {visible.map((tp) => (
              <button
                key={tp.id}
                type="button"
                onClick={() => setPreview(tp)}
                className={`w-full text-left rounded-lg border px-3 py-2 transition-colors ${
                  preview?.id === tp.id
                    ? "border-brand-600 bg-brand-900/30 text-gray-100"
                    : "border-gray-700 bg-gray-800/50 text-gray-300 hover:border-gray-600"
                }`}
              >
                <div className="flex items-start justify-between gap-2">
                  <span className="text-xs font-semibold">{tp.name}</span>
                  <span className="text-[10px] text-gray-500 uppercase font-mono flex-shrink-0">
                    {CATEGORY_LABELS[tp.category]}
                  </span>
                </div>
                <p className="text-[11px] text-gray-500 mt-0.5 leading-snug">{tp.description}</p>
              </button>
            ))}
            {visible.length === 0 && (
              <p className="text-xs text-gray-600 text-center py-8">{t.templates.noResults}</p>
            )}
          </div>

          {/* SQL preview */}
          <div className="flex-1 flex flex-col overflow-hidden">
            {preview ? (
              <>
                <div className="flex items-center justify-between px-4 py-2 border-b border-gray-800">
                  <div>
                    <span className="text-sm font-semibold text-gray-100">{preview.name}</span>
                    <span className="ml-2 text-xs text-gray-500 font-mono uppercase">
                      {preview.dialect}
                    </span>
                  </div>
                  <button
                    type="button"
                    onClick={() => applyTemplate(preview)}
                    className="text-xs px-3 py-1.5 rounded bg-brand-700 hover:bg-brand-600
                               text-white font-medium transition-colors"
                  >
                    {t.templates.use}
                  </button>
                </div>
                <pre
                  className="flex-1 overflow-auto p-4 text-xs font-mono text-gray-300
                                whitespace-pre-wrap leading-relaxed"
                >
                  {preview.sql}
                </pre>
              </>
            ) : (
              <div className="flex items-center justify-center h-full text-sm text-gray-600">
                {t.templates.selectHint}
              </div>
            )}
          </div>
        </div>
      </div>
    </div>
  );
}
