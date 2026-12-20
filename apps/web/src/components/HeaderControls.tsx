import type { Dialect, Schema } from "@db-tabula/shared-types";
import { useT } from "../i18n";

/**
 * The header's controls. Each is rendered twice — once in the wide bar, once
 * inside the narrow-screen menu (see `Header`) — so they live here, once.
 */

const DIALECTS: { value: Dialect; label: string; phase?: number }[] = [
  { value: "postgres", label: "PostgreSQL" },
  { value: "mysql", label: "MySQL" },
  { value: "sqlite", label: "SQLite" },
  { value: "mssql", label: "SQL Server" },
  { value: "dbml", label: "DBML" },
  { value: "tabula", label: "Tabula DSL" },
];

const BUTTON = `text-xs px-2 py-1 rounded bg-gray-800 hover:bg-gray-700 text-gray-300
  border border-gray-700 transition-colors whitespace-nowrap`;

/** Table / enum / warning counts, and the parse time. */
export function StatsChip({
  schema,
  elapsedMs,
  timingClassName,
}: {
  schema: Schema;
  elapsedMs: number | null;
  /** Where the parse time shows (the wide bar hides it below `xl`). */
  timingClassName?: string;
}) {
  const t = useT();
  return (
    <span
      data-testid="stats-chip"
      className="inline-flex items-center whitespace-nowrap rounded-full border border-gray-700
        bg-gray-800/60 px-2.5 py-0.5 text-[11px] font-mono text-gray-400"
    >
      {t.header.tables(schema.tables.length)}
      {schema.enums.length > 0 && `, ${t.header.enums(schema.enums.length)}`}
      {schema.warnings.length > 0 && (
        <span className="text-yellow-500">&nbsp;· {t.header.warnings(schema.warnings.length)}</span>
      )}
      {elapsedMs != null && (
        <span className={timingClassName}>&nbsp;· {elapsedMs.toFixed(1)}ms</span>
      )}
    </span>
  );
}

export function DialectSelect({
  value,
  onChange,
}: {
  value: Dialect;
  onChange: (d: Dialect) => void;
}) {
  return (
    <select
      data-testid="dialect-select"
      value={value}
      onChange={(e) => onChange(e.target.value as Dialect)}
      className="shrink-0 bg-gray-800 text-gray-200 text-sm rounded px-2 py-1 border border-gray-700
        focus:outline-none focus:border-brand-500 cursor-pointer"
    >
      {DIALECTS.map((d) => (
        <option key={d.value} value={d.value} disabled={d.phase !== undefined && d.phase > 2}>
          {d.label}
          {d.phase !== undefined && d.phase > 2 ? ` (Phase ${d.phase})` : ""}
        </option>
      ))}
    </select>
  );
}

export function ShareButton({ copied, onClick }: { copied: boolean; onClick: () => void }) {
  const t = useT();
  return (
    <button
      type="button"
      data-testid="share-button"
      onClick={onClick}
      className={BUTTON}
      title={t.header.shareTitle}
    >
      {copied ? t.header.shareCopied : t.header.share}
    </button>
  );
}

/**
 * Save-as-snapshot, plus one select that loads (`load:<name>`) or deletes
 * (`del:<name>`) a saved one. The snapshots themselves are in IndexedDB.
 */
export function SnapshotControls({
  savedLabel,
  snapshots,
  onSave,
  onAction,
}: {
  savedLabel: string | null;
  snapshots: string[];
  onSave: () => void;
  onAction: (value: string) => void;
}) {
  const t = useT();
  return (
    <div className="flex items-center gap-1">
      {savedLabel && (
        <span
          data-testid="auto-save-indicator"
          className="hidden xl:inline whitespace-nowrap text-[10px] text-gray-600 font-mono"
        >
          {savedLabel}
        </span>
      )}
      <button
        type="button"
        data-testid="save-project-button"
        onClick={onSave}
        className={BUTTON}
        title={t.header.saveTitle}
      >
        {t.header.save}
      </button>
      <select
        value=""
        onChange={(e) => {
          const action = e.target.value;
          e.target.value = "";
          onAction(action);
        }}
        disabled={snapshots.length === 0}
        className="bg-gray-800 text-gray-200 text-xs rounded px-2 py-1 border border-gray-700
          focus:outline-none focus:border-brand-500 cursor-pointer disabled:opacity-40"
        title={t.header.snapshotSelectTitle}
      >
        <option value="">
          {snapshots.length ? t.header.snapshots(snapshots.length) : t.header.noSnapshots}
        </option>
        {snapshots.length > 0 && (
          <optgroup label={t.header.load}>
            {snapshots.map((n) => (
              <option key={`load:${n}`} value={`load:${n}`}>
                {n}
              </option>
            ))}
          </optgroup>
        )}
        {snapshots.length > 0 && (
          <optgroup label={t.header.delete}>
            {snapshots.map((n) => (
              <option key={`del:${n}`} value={`del:${n}`}>
                ✕ {n}
              </option>
            ))}
          </optgroup>
        )}
      </select>
    </div>
  );
}
