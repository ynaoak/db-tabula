import { useState } from "react";
import { useT } from "../i18n";
import { downloadText } from "../lib/download";
import { useSchemaStore } from "../stores/use-schema-store";
import { toast } from "../stores/use-toast-store";
import { ConfirmDialog } from "./ConfirmDialog";

/**
 * The saved-migration drawer under the diff toolbar: each saved migration with
 * its op counts, expandable to its SQL, and copy / download / delete (deleting
 * after a confirmation).
 */
export function MigrationHistory() {
  const migrationHistory = useSchemaStore((s) => s.migrationHistory);
  const removeMigration = useSchemaStore((s) => s.removeMigration);
  const t = useT();
  const [expandedHistoryId, setExpandedHistoryId] = useState<string | null>(null);
  const [copiedHistoryId, setCopiedHistoryId] = useState<string | null>(null);
  const [deleteTarget, setDeleteTarget] = useState<{ id: string; name: string } | null>(null);

  const handleCopyHistorySql = (id: string, sql: string) => {
    navigator.clipboard.writeText(sql).then(
      () => {
        setCopiedHistoryId(id);
        setTimeout(() => setCopiedHistoryId((cur) => (cur === id ? null : cur)), 2000);
      },
      () => toast.error(t.common.copyFailed),
    );
  };

  return (
    <>
      <div className="border-b border-gray-800 bg-gray-950 max-h-48 overflow-auto">
        {migrationHistory.length === 0 ? (
          <p className="text-xs text-gray-600 px-3 py-3">{t.diffPanel.historyEmpty}</p>
        ) : (
          <ul className="divide-y divide-gray-800/60">
            {migrationHistory.map((rec) => {
              const expanded = expandedHistoryId === rec.id;
              return (
                <li key={rec.id} className="group">
                  <div className="flex items-center gap-2 px-3 py-1.5 hover:bg-gray-900">
                    <button
                      type="button"
                      onClick={() => setExpandedHistoryId(expanded ? null : rec.id)}
                      className="flex-1 min-w-0 text-left"
                      aria-expanded={expanded}
                    >
                      <p className="text-xs text-gray-300 truncate">{rec.name}</p>
                      <p className="text-[10px] text-gray-600">
                        {rec.dialect.toUpperCase()} · {t.diffPanel.historyOps(rec.opCount)}
                        {rec.destructiveCount > 0 && (
                          <span className="text-red-500 ml-1">
                            · {t.diffPanel.historyDestructive(rec.destructiveCount)}
                          </span>
                        )}
                        {" · "}
                        {new Date(rec.savedAt).toLocaleString()}
                      </p>
                    </button>
                    <button
                      type="button"
                      onClick={() => handleCopyHistorySql(rec.id, rec.sql)}
                      className="text-[10px] text-gray-600 hover:text-gray-300 opacity-0 group-hover:opacity-100 focus-visible:opacity-100 transition-opacity"
                      title={t.diffPanel.copySqlTitle}
                    >
                      {copiedHistoryId === rec.id
                        ? t.diffPanel.historyCopied
                        : t.diffPanel.historyCopy}
                    </button>
                    <button
                      type="button"
                      onClick={() => downloadText(rec.sql, `${rec.name.replace(/\s+/g, "_")}.sql`)}
                      className="text-[10px] text-gray-600 hover:text-gray-300 opacity-0 group-hover:opacity-100 focus-visible:opacity-100 transition-opacity"
                      title={t.diffPanel.downloadSqlTitle}
                    >
                      ↓
                    </button>
                    <button
                      type="button"
                      onClick={() => setDeleteTarget({ id: rec.id, name: rec.name })}
                      className="text-[10px] text-gray-600 hover:text-red-400 opacity-0 group-hover:opacity-100 focus-visible:opacity-100 transition-opacity"
                      title={t.diffPanel.historyDelete}
                    >
                      ✕
                    </button>
                  </div>
                  {expanded && (
                    <pre className="text-[10px] font-mono text-gray-400 bg-gray-900 px-3 py-2 max-h-40 overflow-auto whitespace-pre-wrap leading-relaxed border-t border-gray-800/60">
                      {rec.sql}
                    </pre>
                  )}
                </li>
              );
            })}
          </ul>
        )}
      </div>
      {deleteTarget && (
        <ConfirmDialog
          title={t.diffPanel.historyDeleteConfirmTitle}
          body={t.diffPanel.historyDeleteConfirmBody(deleteTarget.name)}
          danger
          onConfirm={() => {
            void removeMigration(deleteTarget.id);
            setDeleteTarget(null);
          }}
          onCancel={() => setDeleteTarget(null)}
        />
      )}
    </>
  );
}

/**
 * Save the current migration to the history, under an optional name asked for
 * inline, with a brief confirmation once saved.
 */
export function SaveMigration() {
  const saveCurrentMigration = useSchemaStore((s) => s.saveCurrentMigration);
  const t = useT();
  const [saveLabel, setSaveLabel] = useState("");
  const [showSaveInput, setShowSaveInput] = useState(false);
  const [savedFlash, setSavedFlash] = useState(false);

  const handleSave = async () => {
    await saveCurrentMigration(saveLabel || undefined);
    setSaveLabel("");
    setShowSaveInput(false);
    setSavedFlash(true);
    setTimeout(() => setSavedFlash(false), 2000);
  };

  return savedFlash ? (
    <span className="text-xs text-emerald-400">{t.diffPanel.historySaved}</span>
  ) : showSaveInput ? (
    <span className="flex items-center gap-1">
      <input
        value={saveLabel}
        onChange={(e) => setSaveLabel(e.target.value)}
        placeholder={t.diffPanel.historyNamePlaceholder}
        onKeyDown={(e) => {
          if (e.key === "Enter") void handleSave();
          if (e.key === "Escape") setShowSaveInput(false);
        }}
        className="bg-gray-800 text-gray-200 text-xs rounded px-1.5 py-0.5 border border-gray-700 focus:outline-none focus:border-brand-500 w-36"
        // biome-ignore lint/a11y/noAutofocus: intentional focus on save input
        autoFocus
      />
      <button
        type="button"
        onClick={() => void handleSave()}
        className="text-xs text-emerald-400 hover:text-emerald-300"
      >
        {t.diffPanel.historySaveConfirm}
      </button>
      <button
        type="button"
        onClick={() => setShowSaveInput(false)}
        className="text-xs text-gray-500 hover:text-gray-300"
      >
        ✕
      </button>
    </span>
  ) : (
    <button
      type="button"
      data-testid="diff-save-history"
      onClick={() => setShowSaveInput(true)}
      className="text-xs text-gray-500 hover:text-gray-300 transition-colors"
      title={t.diffPanel.historySaveTitle}
    >
      {t.diffPanel.historySave}
    </button>
  );
}
