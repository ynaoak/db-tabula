import type { CanonicalType, Column, Schema, Table } from "@db-tabula/shared-types";

/** A column as the table editor holds it while it is being edited. */
export interface DraftColumn {
  /** Client-side identity, stable across adds/removes so React keeps each
   *  row's DOM (and its focus / IME composition) attached to the same column. */
  id: string;
  name: string;
  type: string; // free-text native type (e.g. "varchar(255)")
  nullable: boolean;
  pk: boolean;
  comment: string;
  original?: Column; // present for existing columns
}

let draftIdSeq = 0;
/** Monotonic id for a draft row — never persisted, only a React key. */
const nextDraftId = () => `draft-${++draftIdSeq}`;

/** The table's columns as drafts. */
export function draftsOf(table: Table): DraftColumn[] {
  const pk = new Set(table.primaryKey?.columns ?? []);
  return table.columns.map((c) => ({
    id: nextDraftId(),
    name: c.name,
    type: c.nativeType,
    nullable: c.nullable,
    pk: pk.has(c.name),
    comment: c.comment ?? "",
    original: c,
  }));
}

/** A new, empty column, numbered after the `existing` ones. */
export function blankDraft(existing: number): DraftColumn {
  return {
    id: nextDraftId(),
    name: `column_${existing + 1}`,
    type: "text",
    nullable: true,
    pk: false,
    comment: "",
  };
}

/** The edit, applied to the table and the schema around it. */
export interface TableEdit {
  /** The table's name before the edit. */
  from: string;
  name: string;
  comment: string;
  columns: DraftColumn[];
}

/**
 * `schema` with the edited table in place of `table`. Unnamed draft columns
 * are dropped; the primary key follows the `pk` boxes; and a rename carries
 * over to every foreign key and reference that pointed at the old name.
 */
export function applyTableEdit(schema: Schema, table: Table, edit: TableEdit): Schema {
  const named = edit.columns.filter((c) => c.name.trim() !== "");
  const pkCols = named.filter((c) => c.pk).map((c) => c.name);
  const updatedTable: Table = {
    ...table,
    name: edit.name,
    columns: named.map(buildColumn),
    primaryKey: pkCols.length > 0 ? { columns: pkCols, name: table.primaryKey?.name } : undefined,
    comment: edit.comment.trim() || undefined,
  };
  const renamed = edit.name !== edit.from;
  const rename = (n: string) => (n === edit.from ? edit.name : n);

  return {
    ...schema,
    tables: schema.tables.map((t) => {
      const next = t === table ? updatedTable : t;
      // Keep inbound FKs valid if the table was renamed.
      if (!renamed || next.foreignKeys.length === 0) return next;
      return {
        ...next,
        foreignKeys: next.foreignKeys.map((fk) => ({ ...fk, refTable: rename(fk.refTable) })),
      };
    }),
    references: renamed
      ? schema.references.map((r) => ({
          ...r,
          fromTable: rename(r.fromTable),
          toTable: rename(r.toTable),
        }))
      : schema.references,
  };
}

/** Build an IR column from a draft, preserving the original when the type is
 * unchanged so auto-increment/generated metadata survives. */
function buildColumn(c: DraftColumn): Column {
  const comment = c.comment.trim() || undefined;
  if (c.original && c.type === c.original.nativeType) {
    return { ...c.original, name: c.name, nullable: c.nullable, comment };
  }
  const canonicalType: CanonicalType = { kind: "custom", raw: c.type };
  return {
    name: c.name,
    canonicalType,
    nativeType: c.type,
    nullable: c.nullable,
    isAutoIncrement: c.original?.isAutoIncrement ?? false,
    generated: c.original?.generated,
    comment,
  };
}
