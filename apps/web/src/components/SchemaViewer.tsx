import type { EnumType, Table, Warning } from "@db-tabula/shared-types";
import { useState } from "react";
import { useT } from "../i18n";
import { useSchemaStore } from "../stores/use-schema-store";
import { TableCard } from "./TableCard";

export function SchemaViewer() {
  const { schema, status, error } = useSchemaStore();
  const t = useT();
  const [query, setQuery] = useState("");

  const q = query.trim().toLowerCase();
  const filteredTables = schema
    ? schema.tables.filter(
        (tbl: Table) =>
          !q ||
          tbl.name.toLowerCase().includes(q) ||
          tbl.columns.some((c) => c.name.toLowerCase().includes(q)),
      )
    : [];
  const filteredEnums = schema
    ? schema.enums.filter((e: EnumType) => !q || e.name.toLowerCase().includes(q))
    : [];
  const hasResults = filteredTables.length > 0 || filteredEnums.length > 0;

  return (
    <div data-testid="schema-viewer" className="flex flex-col h-full">
      {/* Toolbar */}
      <div className="flex items-center justify-between px-3 py-1.5 bg-gray-900 border-b border-gray-800">
        <span className="text-xs text-gray-500 font-mono uppercase tracking-wider">
          {t.schemaViewer.schema}
        </span>
        {schema && (
          <span className="text-xs text-gray-600 font-mono">
            {t.schemaViewer.relations(schema.references.length)}
          </span>
        )}
      </div>

      {/* Search bar — only visible when schema is loaded */}
      {schema && (
        <div className="px-3 py-1.5 bg-gray-900 border-b border-gray-800">
          <div className="relative">
            <svg
              aria-hidden="true"
              className="absolute left-2 top-1/2 -translate-y-1/2 w-3 h-3 text-gray-500 pointer-events-none"
              viewBox="0 0 16 16"
              fill="none"
            >
              <circle cx="6.5" cy="6.5" r="4.5" stroke="currentColor" strokeWidth="1.5" />
              <path
                d="M10 10l3.5 3.5"
                stroke="currentColor"
                strokeWidth="1.5"
                strokeLinecap="round"
              />
            </svg>
            <input
              data-testid="search-input"
              type="text"
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              placeholder={t.schemaViewer.searchPlaceholder}
              className="w-full bg-gray-800 text-gray-200 text-xs font-mono rounded pl-6 pr-6 py-1
                         border border-gray-700 focus:outline-none focus:border-brand-500
                         placeholder:text-gray-600"
            />
            {query && (
              <button
                type="button"
                onClick={() => setQuery("")}
                aria-label="Clear search"
                className="absolute right-2 top-1/2 -translate-y-1/2 text-gray-500 hover:text-gray-300"
              >
                ✕
              </button>
            )}
          </div>
          {q && (
            <p className="text-[10px] text-gray-600 mt-1 font-mono">
              {t.schemaViewer.searchCount(filteredTables.length + filteredEnums.length)}
            </p>
          )}
        </div>
      )}

      <div className="flex-1 overflow-y-auto p-3 space-y-3">
        {/* Error state */}
        {status === "error" && error && (
          <div className="rounded-lg border border-red-800 bg-red-950/50 p-3 text-sm text-red-300 font-mono whitespace-pre-wrap">
            {error}
          </div>
        )}

        {/* Empty / idle state */}
        {!schema && status !== "error" && (
          <div className="flex flex-col items-center justify-center h-64 text-gray-600 gap-3">
            <svg
              aria-hidden="true"
              className="w-12 h-12 opacity-40"
              viewBox="0 0 24 24"
              fill="none"
            >
              <rect x="3" y="3" width="18" height="4" rx="1" fill="currentColor" />
              <rect x="3" y="10" width="18" height="4" rx="1" fill="currentColor" opacity="0.6" />
              <rect x="3" y="17" width="11" height="4" rx="1" fill="currentColor" opacity="0.3" />
            </svg>
            <p className="text-sm">{t.schemaViewer.emptyTitle}</p>
            <p className="text-xs text-gray-700">{t.schemaViewer.emptyHint}</p>
          </div>
        )}

        {/* No results from search */}
        {schema && q && !hasResults && (
          <div className="flex items-center justify-center h-24 text-gray-600 text-sm">
            {t.schemaViewer.noResults}
          </div>
        )}

        {/* Enum types */}
        {schema && filteredEnums.length > 0 && (
          <div>
            <p className="text-xs text-gray-500 font-mono uppercase tracking-wider mb-2 px-1">
              {t.schemaViewer.enums}
            </p>
            <div className="space-y-1.5">
              {filteredEnums.map((e: EnumType) => (
                <div
                  key={e.name}
                  className="rounded border border-gray-700 bg-gray-900 px-3 py-2 text-sm"
                >
                  <div className="flex items-center gap-2 mb-1">
                    <span className="text-purple-400 font-mono text-xs">ENUM</span>
                    <span className="font-semibold text-gray-100">{e.name}</span>
                  </div>
                  <div className="flex flex-wrap gap-1">
                    {e.values.map((v: string) => (
                      <span
                        key={v}
                        className="text-xs font-mono text-purple-300 bg-purple-950/50 px-1.5 py-0.5 rounded"
                      >
                        {v}
                      </span>
                    ))}
                  </div>
                </div>
              ))}
            </div>
          </div>
        )}

        {/* Tables */}
        {schema && filteredTables.length > 0 && (
          <div>
            {filteredEnums.length > 0 && (
              <p className="text-xs text-gray-500 font-mono uppercase tracking-wider mb-2 px-1 mt-4">
                {t.schemaViewer.tables}
              </p>
            )}
            <div className="space-y-2">
              {filteredTables.map((table: Table) => (
                <TableCard key={`${table.schema ?? ""}.${table.name}`} table={table} />
              ))}
            </div>
          </div>
        )}

        {/* Warnings */}
        {schema && schema.warnings.length > 0 && (
          <div className="rounded-lg border border-yellow-800 bg-yellow-950/30 p-3 space-y-1">
            <p className="text-xs text-yellow-500 font-mono uppercase tracking-wider mb-2">
              {t.schemaViewer.warnings(schema.warnings.length)}
            </p>
            {schema.warnings.map((w: Warning) => (
              <div
                key={`${w.location ?? ""}|${w.message}`}
                className="text-xs text-yellow-300/80 font-mono"
              >
                {w.location && <span className="text-yellow-500 mr-1">[{w.location}]</span>}
                {w.message}
              </div>
            ))}
          </div>
        )}
      </div>
    </div>
  );
}
