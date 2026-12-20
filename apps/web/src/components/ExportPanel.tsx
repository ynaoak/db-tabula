import type { Dialect } from "@db-tabula/shared-types";
import { useState } from "react";
import { useT } from "../i18n";
import { downloadPdf, downloadPng, downloadSvg } from "../lib/diagram-export";
import { getCoreWorker } from "../lib/worker-client";
import { useSchemaStore } from "../stores/use-schema-store";
import { toast } from "../stores/use-toast-store";

const EXPORT_DIALECTS: { value: Dialect; label: string; disabled?: boolean }[] = [
  { value: "postgres", label: "PostgreSQL" },
  { value: "mysql", label: "MySQL" },
  { value: "sqlite", label: "SQLite" },
  { value: "mssql", label: "SQL Server" },
  { value: "dbml", label: "DBML" },
  { value: "atlas", label: "Atlas HCL" },
  { value: "tabula", label: "Tabula DSL" },
  { value: "json-schema", label: "JSON Schema" },
  { value: "markdown", label: "Markdown" },
  { value: "yaml", label: "YAML" },
  { value: "typescript", label: "TypeScript" },
  { value: "go", label: "Go" },
  { value: "python", label: "Python" },
  { value: "rust", label: "Rust" },
  { value: "php", label: "PHP" },
  { value: "ruby", label: "Ruby" },
  { value: "moonbit", label: "MoonBit" },
  { value: "csharp", label: "C#" },
  { value: "java", label: "Java" },
  { value: "kotlin", label: "Kotlin" },
  { value: "swift", label: "Swift" },
  { value: "dart", label: "Dart" },
  { value: "elixir", label: "Elixir" },
  { value: "scala", label: "Scala" },
  { value: "cpp", label: "C++" },
  { value: "protobuf", label: "Protocol Buffers" },
  { value: "graphql", label: "GraphQL" },
  { value: "prisma", label: "Prisma" },
  { value: "openapi", label: "OpenAPI" },
];

export function ExportPanel() {
  const {
    schema,
    exportDialect,
    exportSql,
    exportWarnings,
    dialect,
    setExportDialect,
    exportToDialect,
  } = useSchemaStore();
  const t = useT();
  const [copied, setCopied] = useState(false);

  const availableDialects = EXPORT_DIALECTS.filter((d) => !d.disabled && d.value !== dialect);

  const copySql = () => {
    if (!exportSql) return;
    navigator.clipboard.writeText(exportSql).then(
      () => {
        setCopied(true);
        setTimeout(() => setCopied(false), 2000);
      },
      () => toast.error(t.common.copyFailed),
    );
  };

  /** Fetch the ER layout, then hand it to a diagram exporter (SVG/PNG/PDF). */
  const exportDiagram = async (kind: "svg" | "png" | "pdf") => {
    if (!schema) return;
    try {
      const layout = await getCoreWorker().layout(schema);
      if (kind === "svg") downloadSvg(layout);
      else if (kind === "png") await downloadPng(layout);
      else await downloadPdf(layout);
    } catch (err) {
      console.error("diagram export failed", err);
    }
  };

  return (
    <div className="flex flex-col h-full">
      {/* Toolbar */}
      <div className="flex items-center gap-2 px-3 py-2 border-b border-gray-800 bg-gray-900">
        <span className="text-xs font-medium text-gray-400 uppercase tracking-wider">
          {t.exportPanel.convertTo}
        </span>
        <select
          data-testid="export-dialect-select"
          value={exportDialect}
          onChange={(e) => setExportDialect(e.target.value as Dialect)}
          className="bg-gray-800 text-gray-200 text-xs rounded px-2 py-1 border border-gray-700
                     focus:outline-none focus:border-brand-500 cursor-pointer"
        >
          {availableDialects.map((d) => (
            <option key={d.value} value={d.value}>
              {d.label}
            </option>
          ))}
        </select>
        <button
          type="button"
          data-testid="export-button"
          onClick={exportToDialect}
          disabled={!schema}
          className="flex items-center gap-1 px-2 py-1 text-xs font-medium rounded
                     bg-brand-700 hover:bg-brand-600 disabled:opacity-40 text-white
                     transition-colors duration-150 focus:outline-none"
        >
          <svg aria-hidden="true" className="w-3.5 h-3.5" viewBox="0 0 20 20" fill="currentColor">
            <path
              fillRule="evenodd"
              d="M3 17a1 1 0 011-1h12a1 1 0 110 2H4a1 1 0 01-1-1zm3.293-7.707a1 1 0 011.414 0L9 10.586V3a1 1 0 112 0v7.586l1.293-1.293a1 1 0 111.414 1.414l-3 3a1 1 0 01-1.414 0l-3-3a1 1 0 010-1.414z"
              clipRule="evenodd"
            />
          </svg>
          {t.exportPanel.export}
        </button>
        {exportWarnings > 0 && (
          <span className="text-xs text-yellow-400 font-mono">
            {t.exportPanel.warnings(exportWarnings)}
          </span>
        )}
        {/* Diagram image export (SVG / PNG / PDF). */}
        <span className="ml-auto flex items-center gap-1.5">
          <span className="text-[10px] text-gray-500 uppercase tracking-wider">
            {t.exportPanel.diagram}
          </span>
          {(["svg", "png", "pdf"] as const).map((kind) => (
            <button
              type="button"
              key={kind}
              onClick={() => exportDiagram(kind)}
              disabled={!schema}
              className="px-1.5 py-0.5 text-[11px] font-medium rounded bg-gray-800 hover:bg-gray-700
                         text-gray-300 border border-gray-700 disabled:opacity-40 transition-colors"
              title={t.exportPanel.diagramTitle(kind.toUpperCase())}
            >
              {kind.toUpperCase()}
            </button>
          ))}
        </span>
        {exportSql && (
          <button
            type="button"
            onClick={copySql}
            className="text-xs text-gray-500 hover:text-gray-300 transition-colors"
            title={t.exportPanel.copyTitle}
          >
            {copied ? t.common.copied : t.exportPanel.copy}
          </button>
        )}
      </div>

      {/* Output */}
      <div className="flex-1 overflow-auto">
        {!schema ? (
          <div className="flex items-center justify-center h-full text-gray-600 text-sm">
            {t.exportPanel.parseFirst}
          </div>
        ) : !exportSql ? (
          <div className="flex items-center justify-center h-full text-gray-600 text-sm">
            {t.exportPanel.clickExport}
          </div>
        ) : (
          <pre
            data-testid="export-output"
            className="p-4 text-xs font-mono text-gray-300 whitespace-pre-wrap leading-relaxed"
          >
            {exportSql}
          </pre>
        )}
      </div>
    </div>
  );
}
