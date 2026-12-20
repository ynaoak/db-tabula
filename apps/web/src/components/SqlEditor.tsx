import MonacoEditor from "@monaco-editor/react";
import { useState } from "react";
// Side-effect import: points @monaco-editor/react at the bundled Monaco
// (no CDN) — must run before the first <MonacoEditor> mounts.
import "../lib/monaco-setup";
import { useT } from "../i18n";
import { isFormattableDialect, useSchemaStore } from "../stores/use-schema-store";
import { DbmlEditor } from "./DbmlEditor";
import { EditorLoading } from "./EditorLoading";

type InputMode = "sql" | "dbml";

export function SqlEditor() {
  const { inputSql, setInputSql, parse, status, formatInputSql, dialect } = useSchemaStore();
  const t = useT();
  const [mode, setMode] = useState<InputMode>("sql");

  return (
    <div data-testid="sql-editor" className="flex flex-col h-full">
      {/* Toolbar */}
      <div className="flex items-center justify-between px-3 py-1.5 bg-gray-900 border-b border-gray-800">
        {/* Mode tabs */}
        <div className="flex items-center gap-0.5">
          <button
            type="button"
            data-testid="input-mode-sql"
            onClick={() => setMode("sql")}
            className={`text-xs px-2 py-0.5 rounded font-medium transition-colors ${
              mode === "sql" ? "bg-brand-700 text-white" : "text-gray-400 hover:text-gray-200"
            }`}
          >
            {t.sqlEditor.modeSql}
          </button>
          <button
            type="button"
            data-testid="input-mode-dbml"
            onClick={() => setMode("dbml")}
            className={`text-xs px-2 py-0.5 rounded font-medium transition-colors ${
              mode === "dbml" ? "bg-brand-700 text-white" : "text-gray-400 hover:text-gray-200"
            }`}
          >
            {t.sqlEditor.modeDbml}
          </button>
        </div>
        {mode === "sql" && (
          <div className="flex items-center gap-3">
            <button
              type="button"
              data-testid="format-sql"
              onClick={() => formatInputSql()}
              // The pane holds the source for whatever the input dialect is,
              // and the formatter is textual — pointing it at DBML or Tabula
              // collapses the document, so it is only offered for SQL.
              disabled={!inputSql.trim() || !isFormattableDialect(dialect)}
              title={
                isFormattableDialect(dialect)
                  ? t.sqlEditor.formatTitle
                  : t.sqlEditor.formatUnavailable
              }
              className="text-xs px-2 py-0.5 rounded font-medium text-gray-400 transition-colors hover:text-gray-200 hover:bg-gray-800 disabled:opacity-40 disabled:hover:bg-transparent disabled:hover:text-gray-400"
            >
              {t.sqlEditor.format}
            </button>
            <span className="text-xs text-gray-600">{t.sqlEditor.hint}</span>
          </div>
        )}
      </div>

      {/* Keep both editors mounted so state is preserved on tab switch. */}
      <div className={`flex-1 overflow-hidden ${mode === "sql" ? "" : "hidden"}`}>
        <MonacoEditor
          height="100%"
          language="sql"
          theme="vs-dark"
          loading={<EditorLoading />}
          value={inputSql}
          onChange={(val) => setInputSql(val ?? "")}
          options={{
            fontSize: 13,
            fontFamily: "'JetBrains Mono', 'Fira Code', monospace",
            fontLigatures: true,
            minimap: { enabled: false },
            scrollBeyondLastLine: false,
            padding: { top: 12, bottom: 12 },
            lineNumbers: "on",
            renderLineHighlight: "gutter",
            bracketPairColorization: { enabled: true },
            automaticLayout: true,
            wordWrap: "on",
            tabSize: 2,
          }}
          onMount={(editor, monaco) => {
            editor.addCommand(monaco.KeyMod.CtrlCmd | monaco.KeyCode.Enter, () => {
              if (status !== "parsing") parse();
            });
            // Shift+Alt+F is the format shortcut every editor uses, and
            // Monaco's own binding does nothing here — it has no SQL
            // formatter registered, so without this the key is dead.
            editor.addCommand(monaco.KeyMod.Shift | monaco.KeyMod.Alt | monaco.KeyCode.KeyF, () =>
              formatInputSql(),
            );
          }}
        />
      </div>
      <div className={`flex-1 overflow-hidden ${mode === "dbml" ? "" : "hidden"}`}>
        <DbmlEditor />
      </div>
    </div>
  );
}
