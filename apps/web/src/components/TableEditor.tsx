import { useEffect, useMemo, useState } from "react";
import { useT } from "../i18n";
import { type DraftColumn, applyTableEdit, blankDraft, draftsOf } from "../lib/table-draft";
import { useSchemaStore } from "../stores/use-schema-store";

interface Props {
  /** Name of the table being edited. */
  tableName: string;
  onClose: () => void;
}

/**
 * Inline table/column editor. Rendered as an HTML overlay above the ER diagram.
 * Edits are applied by rebuilding the schema and re-emitting it to the input
 * dialect (the SQL editor stays the source of truth).
 */
export function TableEditor({ tableName, onClose }: Props) {
  const schema = useSchemaStore((s) => s.schema);
  const applySchemaEdit = useSchemaStore((s) => s.applySchemaEdit);
  const t = useT();

  const table = useMemo(
    () => schema?.tables.find((t) => t.name === tableName),
    [schema, tableName],
  );

  const [name, setName] = useState(tableName);
  const [tableComment, setTableComment] = useState(table?.comment ?? "");
  const [columns, setColumns] = useState<DraftColumn[]>(() => (table ? draftsOf(table) : []));

  useEffect(() => {
    const handleKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") onClose();
    };
    window.addEventListener("keydown", handleKeyDown);
    return () => window.removeEventListener("keydown", handleKeyDown);
  }, [onClose]);

  if (!schema || !table) return null;

  const updateColumn = (i: number, patch: Partial<DraftColumn>) =>
    setColumns((cols) => cols.map((c, j) => (j === i ? { ...c, ...patch } : c)));

  const addColumn = () => setColumns((cols) => [...cols, blankDraft(cols.length)]);

  const removeColumn = (i: number) => setColumns((cols) => cols.filter((_, j) => j !== i));

  const apply = async () => {
    await applySchemaEdit(
      applyTableEdit(schema, table, { from: tableName, name, comment: tableComment, columns }),
    );
    onClose();
  };

  return (
    <div className="absolute top-12 left-2 z-10 w-96 max-h-[80%] overflow-auto rounded-lg border border-gray-700 bg-gray-900/95 shadow-2xl backdrop-blur">
      <div className="flex items-center justify-between px-3 py-2 border-b border-gray-800">
        <span className="text-xs font-semibold uppercase tracking-wider text-gray-400">
          {t.tableEditor.title}
        </span>
        <button
          type="button"
          onClick={onClose}
          className="text-gray-500 hover:text-gray-200 text-sm"
          title={t.tableEditor.close}
        >
          ✕
        </button>
      </div>

      <div className="p-3 space-y-3">
        <label className="block">
          <span className="text-[10px] uppercase tracking-wider text-gray-500">
            {t.tableEditor.tableName}
          </span>
          <input
            value={name}
            onChange={(e) => setName(e.target.value)}
            className="mt-0.5 w-full bg-gray-800 text-gray-100 text-sm rounded px-2 py-1 border border-gray-700 focus:outline-none focus:border-brand-500"
          />
        </label>

        <label className="block">
          <span className="text-[10px] uppercase tracking-wider text-gray-500">
            {t.tableEditor.tableComment}
          </span>
          <input
            value={tableComment}
            onChange={(e) => setTableComment(e.target.value)}
            placeholder={t.tableEditor.tableCommentPlaceholder}
            className="mt-0.5 w-full bg-gray-800 text-gray-400 text-xs rounded px-2 py-1 border border-gray-700 focus:outline-none focus:border-brand-500 italic"
          />
        </label>

        <div className="space-y-1.5">
          <div className="grid grid-cols-[1fr_1fr_auto_auto_auto] gap-1 text-[10px] uppercase tracking-wider text-gray-500 px-0.5">
            <span>{t.tableEditor.name}</span>
            <span>{t.tableEditor.type}</span>
            <span title={t.tableEditor.nullableTitle}>{t.tableEditor.nullable}</span>
            <span title={t.tableEditor.pkTitle}>{t.tableEditor.pk}</span>
            <span />
          </div>
          {columns.map((c, i) => (
            <div key={c.id} className="space-y-0.5">
              <div className="grid grid-cols-[1fr_1fr_auto_auto_auto] gap-1 items-center">
                <input
                  value={c.name}
                  onChange={(e) => updateColumn(i, { name: e.target.value })}
                  className="bg-gray-800 text-gray-100 text-xs rounded px-1.5 py-1 border border-gray-700 focus:outline-none focus:border-brand-500 font-mono"
                />
                <input
                  value={c.type}
                  onChange={(e) => updateColumn(i, { type: e.target.value })}
                  className="bg-gray-800 text-gray-300 text-xs rounded px-1.5 py-1 border border-gray-700 focus:outline-none focus:border-brand-500 font-mono"
                />
                <input
                  type="checkbox"
                  checked={c.nullable}
                  onChange={(e) => updateColumn(i, { nullable: e.target.checked })}
                  className="justify-self-center"
                  title={t.tableEditor.nullableTitle}
                />
                <input
                  type="checkbox"
                  checked={c.pk}
                  onChange={(e) =>
                    updateColumn(i, {
                      pk: e.target.checked,
                      nullable: e.target.checked ? false : c.nullable,
                    })
                  }
                  className="justify-self-center"
                  title={t.tableEditor.pkTitle}
                />
                <button
                  type="button"
                  onClick={() => removeColumn(i)}
                  className="text-gray-600 hover:text-red-400 text-xs px-1"
                  title={t.tableEditor.removeColumn}
                >
                  ✕
                </button>
              </div>
              <input
                value={c.comment}
                onChange={(e) => updateColumn(i, { comment: e.target.value })}
                placeholder={t.tableEditor.columnCommentPlaceholder}
                className="w-full bg-gray-800/60 text-gray-500 text-[10px] italic rounded px-1.5 py-0.5 border border-gray-800 focus:outline-none focus:border-brand-500"
              />
            </div>
          ))}
          <button
            type="button"
            onClick={addColumn}
            className="text-xs text-brand-400 hover:text-brand-300 mt-1"
          >
            {t.tableEditor.addColumn}
          </button>
        </div>

        <div className="flex items-center gap-2 pt-1">
          <button
            type="button"
            onClick={apply}
            className="px-3 py-1 text-xs font-medium rounded bg-brand-700 hover:bg-brand-600 text-white transition-colors"
          >
            {t.tableEditor.apply}
          </button>
          <button
            type="button"
            onClick={onClose}
            className="px-3 py-1 text-xs font-medium rounded bg-gray-800 hover:bg-gray-700 text-gray-300 border border-gray-700 transition-colors"
          >
            {t.tableEditor.cancel}
          </button>
          <span className="text-[10px] text-gray-600">{t.tableEditor.note}</span>
        </div>
      </div>
    </div>
  );
}
