import type { Column, ForeignKey, Index, Table } from "@db-tabula/shared-types";
import { useState } from "react";
import { useT } from "../i18n";
import { useSchemaStore } from "../stores/use-schema-store";

interface TableCardProps {
  table: Table;
}

export function TableCard({ table }: TableCardProps) {
  const [expanded, setExpanded] = useState(true);
  const t = useT();
  const columnPiiFlags = useSchemaStore((s) => s.columnPiiFlags);
  const togglePiiFlag = useSchemaStore((s) => s.togglePiiFlag);
  const piiCols = new Set(columnPiiFlags[table.name] ?? []);

  return (
    <div
      data-testid="table-card"
      data-table-name={table.name}
      className="rounded-lg border border-gray-700 bg-gray-900 overflow-hidden text-sm"
    >
      {/* Table header */}
      <button
        type="button"
        onClick={() => setExpanded((v) => !v)}
        className="w-full flex items-center justify-between px-3 py-2 bg-gray-800
                   hover:bg-gray-750 text-left transition-colors"
      >
        <div className="flex items-center gap-2">
          <span className="text-brand-400 font-mono text-xs">{t.tableCard.table}</span>
          <span className="font-semibold text-gray-100">
            {table.schema ? (
              <>
                <span className="text-gray-500">{table.schema}.</span>
                {table.name}
              </>
            ) : (
              table.name
            )}
          </span>
        </div>
        <div className="flex items-center gap-2 text-gray-500">
          <span className="text-xs">{t.tableCard.cols(table.columns.length)}</span>
          {table.foreignKeys.length > 0 && (
            <span className="text-xs text-blue-400">
              {t.tableCard.fk(table.foreignKeys.length)}
            </span>
          )}
          <svg
            aria-hidden="true"
            className={`w-3.5 h-3.5 transition-transform ${expanded ? "rotate-180" : ""}`}
            viewBox="0 0 20 20"
            fill="currentColor"
          >
            <path
              fillRule="evenodd"
              d="M5.23 7.21a.75.75 0 011.06.02L10 11.168l3.71-3.938a.75.75 0 111.08 1.04l-4.25 4.5a.75.75 0 01-1.08 0l-4.25-4.5a.75.75 0 01.02-1.06z"
              clipRule="evenodd"
            />
          </svg>
        </div>
      </button>

      {/* Table comment */}
      {table.comment && (
        <div className="px-3 py-1 bg-gray-800/50 border-b border-gray-800">
          <span className="text-xs italic text-gray-500">{table.comment}</span>
        </div>
      )}

      {/* Columns */}
      {expanded && (
        <div className="divide-y divide-gray-800">
          {table.columns.map((col: Column) => {
            const isPK = table.primaryKey?.columns.includes(col.name);
            const isFK = table.foreignKeys.some((fk: ForeignKey) => fk.columns.includes(col.name));
            const isPii = piiCols.has(col.name);
            return (
              <div key={col.name} className="group flex flex-col px-3 py-1.5 hover:bg-gray-800/50">
                <div className="flex items-center gap-2">
                  {/* PK / FK indicators */}
                  <div className="w-6 flex gap-0.5">
                    {isPK && (
                      <span title={t.tableCard.pkTitle} className="text-yellow-400 text-xs">
                        ⚿
                      </span>
                    )}
                    {isFK && !isPK && (
                      <span title={t.tableCard.fkTitle} className="text-blue-400 text-xs">
                        ↗
                      </span>
                    )}
                  </div>

                  {/* Column name */}
                  <span
                    className={`font-mono flex-1 ${isPK ? "text-yellow-300" : "text-gray-200"}`}
                  >
                    {col.name}
                  </span>

                  {/* PII badge + toggle */}
                  {isPii && (
                    <span className="text-[10px] font-semibold text-red-300 bg-red-950/60 px-1 py-0.5 rounded">
                      {t.tableCard.pii}
                    </span>
                  )}
                  <button
                    type="button"
                    onClick={() => togglePiiFlag(table.name, col.name)}
                    title={t.tableCard.togglePii}
                    className={`text-[10px] px-1 py-0.5 rounded opacity-0 group-hover:opacity-100 focus-visible:opacity-100 transition-opacity ${
                      isPii
                        ? "text-red-400 hover:text-red-300"
                        : "text-gray-600 hover:text-gray-400"
                    }`}
                  >
                    {isPii ? "−PII" : "+PII"}
                  </button>

                  {/* Type badge */}
                  <span className="font-mono text-xs text-emerald-400 bg-emerald-950/50 px-1.5 py-0.5 rounded">
                    {col.nativeType}
                  </span>

                  {/* Nullable indicator */}
                  {!col.nullable && (
                    <span className="text-xs text-gray-500" title={t.tableCard.notNull}>
                      NN
                    </span>
                  )}
                  {col.isAutoIncrement && (
                    <span className="text-xs text-purple-400" title={t.tableCard.autoIncrement}>
                      AI
                    </span>
                  )}
                </div>

                {/* Column comment */}
                {col.comment && (
                  <div className="pl-8 pt-0.5">
                    <span className="text-[10px] italic text-gray-600">{col.comment}</span>
                  </div>
                )}
              </div>
            );
          })}

          {/* Indexes summary */}
          {table.indexes.length > 0 && (
            <div className="px-3 py-1.5 bg-gray-800/30">
              <span className="text-xs text-gray-500">
                {table.indexes.filter((i: Index) => i.unique).length > 0 &&
                  `${t.tableCard.unique(table.indexes.filter((i: Index) => i.unique).length)} · `}
                {table.indexes.filter((i: Index) => !i.unique).length > 0 &&
                  t.tableCard.index(table.indexes.filter((i: Index) => !i.unique).length)}
              </span>
            </div>
          )}
        </div>
      )}
    </div>
  );
}

// Utility — not used in JSX directly but exported for future use
