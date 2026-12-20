import { useEffect, useRef, useState } from "react";
import { useT } from "../i18n";
import { isDestructive } from "../lib/diff-utils";
import { downloadText } from "../lib/download";
import { listSnapshots, loadSnapshot } from "../lib/persistence";
import { DIFF_DIALECTS, type DiffDialect, useSchemaStore } from "../stores/use-schema-store";
import { DiffOpList } from "./DiffOpList";
import { MigrationHistory, SaveMigration } from "./MigrationHistory";

/**
 * Schema diff view: compares the parsed schema (current) against a "target"
 * SQL you paste in, and shows the structured op list + migration SQL with
 * destructive changes flagged in red. Includes a migration history panel.
 */
export function DiffPanel() {
  const {
    schema,
    compareSql,
    diffDialect,
    diffResult,
    migrationSql,
    diffError,
    migrationHistory,
    setCompareSql,
    setDiffDialect,
    computeDiff,
  } = useSchemaStore();
  const t = useT();

  const [snapshots, setSnapshots] = useState<string[]>([]);
  const [showHistory, setShowHistory] = useState(false);
  const fileRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    void listSnapshots().then(setSnapshots);
  }, []);

  const loadFromSnapshot = async (name: string) => {
    if (!name) return;
    const session = await loadSnapshot(name);
    if (session?.inputSql) setCompareSql(session.inputSql);
  };

  const loadFromFile = async (file: File) => {
    const text = await file.text();
    setCompareSql(text);
  };

  const destructiveCount = diffResult?.ops.filter(isDestructive).length ?? 0;

  return (
    <div className="flex flex-col h-full">
      {/* Toolbar */}
      <div className="flex items-center gap-2 px-3 py-2 border-b border-gray-800 bg-gray-900 flex-wrap">
        <span className="text-xs font-medium text-gray-400 uppercase tracking-wider">
          {t.diffPanel.title}
        </span>
        <select
          data-testid="diff-dialect-select"
          value={diffDialect}
          onChange={(e) => setDiffDialect(e.target.value as DiffDialect)}
          className="bg-gray-800 text-gray-200 text-xs rounded px-2 py-1 border border-gray-700
                     focus:outline-none focus:border-brand-500 cursor-pointer"
        >
          {DIFF_DIALECTS.map((d) => (
            <option key={d.value} value={d.value}>
              {d.label}
            </option>
          ))}
        </select>
        <button
          type="button"
          data-testid="diff-compare"
          onClick={computeDiff}
          disabled={!schema}
          className="px-2 py-1 text-xs font-medium rounded bg-brand-700 hover:bg-brand-600
                     disabled:opacity-40 text-white transition-colors focus:outline-none"
        >
          {t.diffPanel.compare}
        </button>
        {destructiveCount > 0 && (
          <span className="text-xs text-red-400 font-mono">
            {t.diffPanel.destructive(destructiveCount)}
          </span>
        )}
        <span className="ml-auto flex items-center gap-1.5">
          {migrationSql && (
            <>
              <SaveMigration />
              <button
                type="button"
                data-testid="diff-copy-sql"
                onClick={() => navigator.clipboard.writeText(migrationSql)}
                className="text-xs text-gray-500 hover:text-gray-300 transition-colors"
                title={t.diffPanel.copySqlTitle}
              >
                {t.diffPanel.copySql}
              </button>
              <button
                type="button"
                data-testid="diff-download-sql"
                onClick={() => downloadText(migrationSql, "migration.sql")}
                className="text-xs text-gray-500 hover:text-gray-300 transition-colors"
                title={t.diffPanel.downloadSqlTitle}
              >
                {t.diffPanel.downloadSql}
              </button>
            </>
          )}
          <button
            type="button"
            onClick={() => setShowHistory((v) => !v)}
            className={`text-xs transition-colors ${showHistory ? "text-brand-400" : "text-gray-500 hover:text-gray-300"}`}
            title={t.diffPanel.historyTitle}
          >
            {t.diffPanel.history}
            {migrationHistory.length > 0 ? ` (${migrationHistory.length})` : ""}
          </button>
        </span>
      </div>

      {showHistory && <MigrationHistory />}

      {/* Target source helpers */}
      <div className="flex items-center gap-2 px-3 py-1.5 border-b border-gray-800 bg-gray-950">
        {/* Load from snapshot */}
        {snapshots.length > 0 && (
          <select
            data-testid="diff-snapshot-select"
            defaultValue=""
            onChange={(e) => {
              void loadFromSnapshot(e.target.value);
              e.target.value = "";
            }}
            className="bg-gray-800 text-gray-200 text-xs rounded px-2 py-0.5 border border-gray-700
                       focus:outline-none focus:border-brand-500 cursor-pointer"
            title={t.diffPanel.loadSnapshot}
          >
            <option value="" disabled>
              {t.diffPanel.loadSnapshot}
            </option>
            {snapshots.map((s) => (
              <option key={s} value={s}>
                {s}
              </option>
            ))}
          </select>
        )}
        {/* Load from .sql file */}
        <input
          ref={fileRef}
          type="file"
          accept=".sql,.ddl,text/plain"
          className="hidden"
          data-testid="diff-file-input"
          onChange={(e) => {
            const f = e.target.files?.[0];
            if (f) void loadFromFile(f);
          }}
        />
        <button
          type="button"
          data-testid="diff-load-file"
          onClick={() => fileRef.current?.click()}
          className="text-xs text-gray-500 hover:text-gray-300 transition-colors"
        >
          {t.diffPanel.loadFile}
        </button>
      </div>

      <div className="flex-1 overflow-hidden flex flex-col">
        {/* Target SQL input */}
        <div className="border-b border-gray-800">
          <div className="px-3 py-1 text-[10px] text-gray-500 uppercase tracking-wider">
            {t.diffPanel.targetLabel}
          </div>
          <textarea
            data-testid="diff-target"
            value={compareSql}
            onChange={(e) => setCompareSql(e.target.value)}
            placeholder={t.diffPanel.targetPlaceholder}
            spellCheck={false}
            className="w-full h-24 bg-gray-950 text-gray-300 text-xs font-mono px-3 py-2
                       resize-none focus:outline-none border-0"
          />
        </div>

        {diffError && (
          <div className="px-3 py-2 text-xs text-red-400 font-mono border-b border-gray-800">
            {diffError}
          </div>
        )}

        <DiffOpList />
      </div>
    </div>
  );
}
