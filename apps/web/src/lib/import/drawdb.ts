/**
 * DrawDB (drawdb.app) JSON importer.
 *
 * DrawDB exports a diagram as JSON: `tables[]` (each with `fields[]`,
 * `indices[]`), `relationships[]` (foreign keys, referencing tables/fields by
 * index), `enums[]`, and a `database` discriminator. We translate that into
 * CREATE TABLE / ALTER TABLE / CREATE INDEX DDL for the matching dialect and
 * let the Rust parser take it from there.
 *
 * The format has drifted across DrawDB versions; this reads the common
 * id/index-based shape defensively and tolerates missing optional fields.
 */
import type { Dialect } from "@db-tabula/shared-types";
import { ImportError, type ImportResult } from "./types";

interface DrawdbField {
  name: string;
  type: string;
  size?: number | string;
  notNull?: boolean;
  primary?: boolean;
  unique?: boolean;
  increment?: boolean;
  default?: string;
  comment?: string;
  check?: string;
  /** Inline enum values (for DrawDB "ENUM" column type). */
  values?: string[];
}

interface DrawdbIndex {
  name?: string;
  fields: string[];
  unique?: boolean;
}

interface DrawdbTable {
  id?: number;
  name: string;
  fields: DrawdbField[];
  indices?: DrawdbIndex[];
  comment?: string;
}

interface DrawdbRelationship {
  name?: string;
  startTableId?: number;
  startFieldId?: number;
  endTableId?: number;
  endFieldId?: number;
  deleteConstraint?: string;
  updateConstraint?: string;
}

interface DrawdbEnum {
  name: string;
  values: string[] | { name: string }[];
}

interface DrawdbDoc {
  tables?: DrawdbTable[];
  relationships?: DrawdbRelationship[];
  enums?: DrawdbEnum[];
  database?: string;
  /** DrawDB export format version (present in newer exports). */
  version?: number | string;
}

const DB_TO_DIALECT: Record<string, Dialect> = {
  postgresql: "postgres",
  postgres: "postgres",
  mysql: "mysql",
  mariadb: "mysql",
  sqlite: "sqlite",
  mssql: "mssql",
  transactsql: "mssql",
  sqlserver: "mssql",
  generic: "postgres",
};

function quote(id: string): string {
  return `"${id.replace(/"/g, '""')}"`;
}

function referentialAction(action?: string): string | null {
  switch ((action ?? "").toLowerCase().replace(/\s+/g, "")) {
    case "cascade":
      return "CASCADE";
    case "setnull":
      return "SET NULL";
    case "setdefault":
      return "SET DEFAULT";
    case "restrict":
      return "RESTRICT";
    case "noaction":
      return "NO ACTION";
    default:
      return null;
  }
}

/** Normalise enum values: DrawDB stores them as string[] or {name:string}[]. */
function enumValues(raw: string[] | { name: string }[]): string[] {
  return raw.map((v) => (typeof v === "string" ? v : v.name));
}

/**
 * Render a field's SQL type token, handling auto-increment dialect differences.
 * Returns the type token; callers may need to append additional keywords (e.g.
 * AUTO_INCREMENT for MySQL — done separately to keep column-parts logic clean).
 */
function fieldType(field: DrawdbField, dialect: Dialect): string {
  const raw = (field.type ?? "TEXT").toUpperCase();

  // Auto-increment: map to dialect-specific serial types
  if (field.increment) {
    if (dialect === "postgres") {
      return raw === "BIGINT" ? "BIGSERIAL" : "SERIAL";
    }
    if (dialect === "mssql") {
      // IDENTITY(1,1) appended inline as part of the type token
      return `${raw} IDENTITY(1,1)`;
    }
    // sqlite: INTEGER PRIMARY KEY without AUTOINCREMENT keyword (added at PK)
    // mysql: AUTO_INCREMENT appended after NOT NULL (handled in column parts)
  }

  const size = field.size;
  if (size !== undefined && size !== "") {
    const sizeStr = String(size);
    if (
      /^(VAR)?CHAR|CHARACTER|NVARCHAR|NCHAR|DECIMAL|NUMERIC|BIT|FLOAT|DOUBLE PRECISION|REAL$/.test(
        raw,
      )
    ) {
      return `${raw}(${sizeStr})`;
    }
  }
  return raw;
}

/** Resolve a table by DrawDB `id`, falling back to array position. */
function resolveTable(tables: DrawdbTable[], id: number | undefined): DrawdbTable | undefined {
  if (id === undefined) return undefined;
  return tables.find((t) => t.id === id) ?? tables[id];
}

export function importDrawdb(jsonText: string): ImportResult {
  let doc: DrawdbDoc;
  try {
    doc = JSON.parse(jsonText) as DrawdbDoc;
  } catch {
    throw new ImportError("Not valid JSON.");
  }
  if (!doc || !Array.isArray(doc.tables) || doc.tables.length === 0) {
    throw new ImportError("No `tables` found — is this a DrawDB export?");
  }

  const dialect = DB_TO_DIALECT[(doc.database ?? "generic").toLowerCase()] ?? "postgres";
  const statements: string[] = [];

  // ── Enum types ────────────────────────────────────────────────────────────
  // PostgreSQL: CREATE TYPE … AS ENUM.
  // Other dialects: we'll emit CHECK constraints on the individual columns
  // (collected here for later lookup).
  const enumMap = new Map<string, string[]>(); // name → values[]
  for (const e of doc.enums ?? []) {
    if (!e.name) continue;
    const vals = Array.isArray(e.values) ? enumValues(e.values) : [];
    if (vals.length === 0) continue;
    enumMap.set(e.name.toUpperCase(), vals);
    if (dialect === "postgres") {
      const quoted = vals.map((v) => `'${v.replace(/'/g, "''")}'`).join(", ");
      statements.push(`CREATE TYPE ${quote(e.name)} AS ENUM (${quoted});`);
    }
  }

  // ── Tables ────────────────────────────────────────────────────────────────
  for (const table of doc.tables) {
    const lines: string[] = [];
    const pkCols = table.fields.filter((f) => f.primary).map((f) => quote(f.name));

    for (const field of table.fields) {
      const type = fieldType(field, dialect);
      const parts: string[] = [quote(field.name), type];

      if (field.notNull || field.primary) parts.push("NOT NULL");
      if (field.unique && !field.primary) parts.push("UNIQUE");

      // AUTO_INCREMENT keyword (MySQL only — PG uses SERIAL, MSSQL IDENTITY).
      if (field.increment && dialect === "mysql") {
        parts.push("AUTO_INCREMENT");
      }

      if (field.default !== undefined && field.default !== "") {
        parts.push(`DEFAULT ${field.default}`);
      }

      // Inline ENUM columns (DrawDB stores values on the field for non-PG enums)
      const inlineEnumVals: string[] =
        field.type?.toUpperCase() === "ENUM" && Array.isArray(field.values)
          ? field.values
          : (enumMap.get((field.type ?? "").toUpperCase()) ?? []);

      if (inlineEnumVals.length > 0 && dialect !== "postgres") {
        const quoted = inlineEnumVals.map((v) => `'${v.replace(/'/g, "''")}'`).join(", ");
        parts.push(`CHECK (${quote(field.name)} IN (${quoted}))`);
      }

      // Explicit CHECK constraint on the field
      if (field.check?.trim()) {
        parts.push(`CHECK (${field.check.trim()})`);
      }

      lines.push(`  ${parts.join(" ")}`);
    }

    if (pkCols.length) {
      // SQLite AUTOINCREMENT requires INTEGER PRIMARY KEY AUTOINCREMENT syntax.
      if (
        dialect === "sqlite" &&
        pkCols.length === 1 &&
        table.fields.find((f) => f.primary && f.increment)
      ) {
        lines.push(`  PRIMARY KEY (${pkCols[0]}) -- AUTOINCREMENT`);
      } else {
        lines.push(`  PRIMARY KEY (${pkCols.join(", ")})`);
      }
    }

    let tableStmt = `CREATE TABLE ${quote(table.name)} (\n${lines.join(",\n")}\n);`;
    if (table.comment) {
      tableStmt = `-- ${table.comment.replace(/\n/g, "\n-- ")}\n${tableStmt}`;
    }
    statements.push(tableStmt);

    for (const idx of table.indices ?? []) {
      if (!idx.fields?.length) continue;
      const cols = idx.fields.map(quote).join(", ");
      const name = quote(idx.name ?? `idx_${table.name}_${idx.fields.join("_")}`);
      statements.push(
        `CREATE ${idx.unique ? "UNIQUE " : ""}INDEX ${name} ON ${quote(table.name)} (${cols});`,
      );
    }
  }

  // ── Foreign keys ──────────────────────────────────────────────────────────
  // Emitted as ALTER TABLE so they can reference tables defined later.
  for (const rel of doc.relationships ?? []) {
    const child = resolveTable(doc.tables, rel.startTableId);
    const parent = resolveTable(doc.tables, rel.endTableId);
    if (!child || !parent) continue;
    const childField = child.fields[rel.startFieldId ?? -1];
    const parentField = parent.fields[rel.endFieldId ?? -1];
    if (!childField || !parentField) continue;
    const constraintName = quote(rel.name ?? `fk_${child.name}_${childField.name}`);
    const clauses = [
      `ALTER TABLE ${quote(child.name)} ADD CONSTRAINT ${constraintName}`,
      `FOREIGN KEY (${quote(childField.name)}) REFERENCES ${quote(parent.name)} (${quote(parentField.name)})`,
    ];
    const onDelete = referentialAction(rel.deleteConstraint);
    const onUpdate = referentialAction(rel.updateConstraint);
    if (onDelete) clauses.push(`ON DELETE ${onDelete}`);
    if (onUpdate) clauses.push(`ON UPDATE ${onUpdate}`);
    statements.push(`${clauses.join(" ")};`);
  }

  return { sql: `${statements.join("\n\n")}\n`, dialect, format: "drawdb" };
}
