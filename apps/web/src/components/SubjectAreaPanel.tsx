import { useEffect, useRef, useState } from "react";
import { useT } from "../i18n";
import { nextColor } from "../lib/area-colors";
import { useSchemaStore } from "../stores/use-schema-store";
import { ConfirmDialog } from "./ConfirmDialog";

export function SubjectAreaPanel() {
  const schema = useSchemaStore((s) => s.schema);
  const subjectAreas = useSchemaStore((s) => s.subjectAreas);
  const addSubjectArea = useSchemaStore((s) => s.addSubjectArea);
  const updateSubjectArea = useSchemaStore((s) => s.updateSubjectArea);
  const deleteSubjectArea = useSchemaStore((s) => s.deleteSubjectArea);
  const addTableToSubjectArea = useSchemaStore((s) => s.addTableToSubjectArea);
  const removeTableFromSubjectArea = useSchemaStore((s) => s.removeTableFromSubjectArea);
  const t = useT();

  const [editingName, setEditingName] = useState<string | null>(null);
  const [draftName, setDraftName] = useState("");
  const [deleteTarget, setDeleteTarget] = useState<string | null>(null);
  const renameInputRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    if (editingName) renameInputRef.current?.focus();
  }, [editingName]);

  const allTableNames = schema?.tables.map((t) => t.name) ?? [];
  const assignedTables = new Set(subjectAreas.flatMap((a) => a.tables));

  const handleAdd = () => {
    const color = nextColor(subjectAreas.map((a) => a.color ?? ""));
    const name = `Area ${subjectAreas.length + 1}`;
    addSubjectArea(name, color);
    setEditingName(name);
    setDraftName(name);
  };

  const handleRename = (oldName: string) => {
    const trimmed = draftName.trim();
    if (!trimmed || trimmed === oldName) {
      setEditingName(null);
      return;
    }
    // Update the name by replacing the whole area.
    updateSubjectArea(oldName, { name: trimmed });
    setEditingName(null);
  };

  return (
    <div className="flex flex-col h-full">
      {/* Header */}
      <div className="flex items-center justify-between px-3 py-1.5 bg-gray-900 border-b border-gray-800">
        <span className="text-xs text-gray-500 font-mono uppercase tracking-wider">
          {t.subjectArea.title}
        </span>
        <button
          type="button"
          onClick={handleAdd}
          disabled={!schema}
          className="text-xs px-2 py-0.5 rounded bg-gray-800 hover:bg-gray-700 text-gray-300
                     border border-gray-700 transition-colors disabled:opacity-40"
        >
          {t.subjectArea.add}
        </button>
      </div>

      <div className="flex-1 overflow-y-auto p-2 space-y-2">
        {subjectAreas.length === 0 && (
          <p className="text-xs text-gray-600 text-center py-6 px-3">{t.subjectArea.empty}</p>
        )}

        {subjectAreas.map((area) => {
          const unassigned = allTableNames.filter((n) => !assignedTables.has(n));
          const availableToAdd = unassigned.concat(
            allTableNames.filter((n) => !area.tables.includes(n) && assignedTables.has(n)),
          );

          return (
            <div
              key={area.name}
              className="rounded border border-gray-700 bg-gray-900 overflow-hidden"
              style={{ borderLeftColor: area.color ?? "#3b82f6", borderLeftWidth: 3 }}
            >
              {/* Area header row */}
              <div className="flex items-center gap-2 px-2 py-1.5">
                {/* Color picker */}
                <input
                  type="color"
                  value={area.color ?? "#3b82f6"}
                  onChange={(e) => updateSubjectArea(area.name, { color: e.target.value })}
                  className="w-5 h-5 rounded cursor-pointer border-0 bg-transparent p-0"
                  title="Pick area color"
                />

                {/* Name (click to edit) */}
                {editingName === area.name ? (
                  <input
                    ref={renameInputRef}
                    value={draftName}
                    onChange={(e) => setDraftName(e.target.value)}
                    onBlur={() => handleRename(area.name)}
                    onKeyDown={(e) => {
                      if (e.key === "Enter") handleRename(area.name);
                      if (e.key === "Escape") setEditingName(null);
                    }}
                    className="flex-1 bg-gray-800 text-gray-100 text-xs rounded px-1.5 py-0.5
                               border border-brand-500 focus:outline-none"
                  />
                ) : (
                  <button
                    type="button"
                    className="flex-1 text-left text-xs font-medium text-gray-200 hover:text-white truncate"
                    onClick={() => {
                      setEditingName(area.name);
                      setDraftName(area.name);
                    }}
                  >
                    {area.name}
                  </button>
                )}

                {/* Delete area */}
                <button
                  type="button"
                  onClick={() => setDeleteTarget(area.name)}
                  className="text-gray-600 hover:text-red-400 transition-colors text-xs"
                  title={t.subjectArea.delete}
                >
                  ✕
                </button>
              </div>

              {/* Tables in this area */}
              {area.tables.length > 0 && (
                <div className="border-t border-gray-800 px-2 py-1 flex flex-wrap gap-1">
                  {area.tables.map((tbl) => (
                    <span
                      key={tbl}
                      className="inline-flex items-center gap-1 text-[10px] font-mono
                                 bg-gray-800 text-gray-300 px-1.5 py-0.5 rounded"
                    >
                      {tbl}
                      <button
                        type="button"
                        onClick={() => removeTableFromSubjectArea(area.name, tbl)}
                        className="text-gray-600 hover:text-red-400 leading-none"
                        title={t.subjectArea.removeTable}
                      >
                        ×
                      </button>
                    </span>
                  ))}
                </div>
              )}

              {/* Add table dropdown */}
              {availableToAdd.length > 0 && (
                <div className="border-t border-gray-800 px-2 py-1">
                  <select
                    value=""
                    onChange={(e) => {
                      if (e.target.value) addTableToSubjectArea(area.name, e.target.value);
                      e.target.value = "";
                    }}
                    className="w-full bg-gray-800 text-gray-400 text-[10px] rounded px-1.5 py-0.5
                               border border-gray-700 focus:outline-none cursor-pointer"
                  >
                    <option value="">{t.subjectArea.addTable}</option>
                    {availableToAdd.map((n) => (
                      <option key={n} value={n}>
                        {n}
                      </option>
                    ))}
                  </select>
                </div>
              )}
            </div>
          );
        })}
      </div>

      {deleteTarget && (
        <ConfirmDialog
          title={t.subjectArea.deleteConfirmTitle}
          body={t.subjectArea.deleteConfirmBody(deleteTarget)}
          danger
          onConfirm={() => {
            deleteSubjectArea(deleteTarget);
            setDeleteTarget(null);
          }}
          onCancel={() => setDeleteTarget(null)}
        />
      )}
    </div>
  );
}
