/**
 * Prisma schema importer.
 *
 * Parses the common subset of a `schema.prisma` — `datasource` (for the
 * provider/dialect), `enum` blocks, and `model` blocks with scalar fields,
 * field/block attributes (`@id`, `@unique`, `@default`, `@relation`, `@@id`,
 * `@@unique`, `@@index`, `@@map`) — and emits dialect-correct DDL. Relation
 * fields become FOREIGN KEY constraints; the Rust parser canonicalises types.
 *
 * Out of scope (ignored, not errors): polymorphic/implicit m-n relations,
 * `@db.*` native overrides beyond length, views, and composite types.
 */
import type { Dialect } from "@db-tabula/shared-types";
import { ImportError, type ImportResult } from "./types";

interface PrismaField {
  name: string;
  type: string;
  nullable: boolean;
  list: boolean;
  attrs: string;
}

interface PrismaModel {
  name: string;
  table: string;
  fields: PrismaField[];
}

const PROVIDER_TO_DIALECT: Record<string, Dialect> = {
  postgresql: "postgres",
  postgres: "postgres",
  mysql: "mysql",
  sqlite: "sqlite",
  sqlserver: "mssql",
  cockroachdb: "postgres",
};

/** Strip `// …` line comments without touching string contents (best-effort). */
function stripComments(src: string): string {
  return src
    .split("\n")
    .map((line) => {
      const i = line.indexOf("//");
      return i >= 0 ? line.slice(0, i) : line;
    })
    .join("\n");
}

function findBlocks(src: string, keyword: string): { name: string; body: string }[] {
  const re = new RegExp(`${keyword}\\s+(\\w+)\\s*\\{([\\s\\S]*?)\\}`, "g");
  const out: { name: string; body: string }[] = [];
  for (const m of src.matchAll(re)) out.push({ name: m[1], body: m[2] });
  return out;
}

function detectDialect(src: string): Dialect {
  const ds = findBlocks(src, "datasource")[0];
  if (ds) {
    const m = ds.body.match(/provider\s*=\s*"(\w+)"/);
    if (m) return PROVIDER_TO_DIALECT[m[1].toLowerCase()] ?? "postgres";
  }
  return "postgres";
}

function parseField(line: string): PrismaField | null {
  const trimmed = line.trim();
  if (!trimmed || trimmed.startsWith("@@") || trimmed.startsWith("//")) return null;
  const m = trimmed.match(/^(\w+)\s+(\w+)(\[\])?(\?)?\s*(.*)$/);
  if (!m) return null;
  return {
    name: m[1],
    type: m[2],
    list: !!m[3],
    nullable: !!m[4],
    attrs: m[5] ?? "",
  };
}

// ─── type + default mapping ──────────────────────────────────────────────────

function scalarType(field: PrismaField, dialect: Dialect): string {
  // Honour `@db.VarChar(n)` / `@db.Char(n)` length overrides.
  const dbLen = field.attrs.match(/@db\.(VarChar|Char)\((\d+)\)/i);
  if (dbLen) return `${dbLen[1].toUpperCase() === "CHAR" ? "CHAR" : "VARCHAR"}(${dbLen[2]})`;

  switch (field.type) {
    case "Int":
      return dialect === "sqlite" ? "INTEGER" : "INTEGER";
    case "BigInt":
      return "BIGINT";
    case "Float":
      return dialect === "mysql" ? "DOUBLE" : "DOUBLE PRECISION";
    case "Decimal":
      return "DECIMAL(65,30)";
    case "Boolean":
      return dialect === "mssql" ? "BIT" : dialect === "sqlite" ? "INTEGER" : "BOOLEAN";
    case "String":
      return dialect === "mysql" ? "VARCHAR(191)" : dialect === "mssql" ? "NVARCHAR(1000)" : "TEXT";
    case "DateTime":
      return dialect === "mysql"
        ? "DATETIME(3)"
        : dialect === "mssql"
          ? "DATETIME2"
          : "TIMESTAMP(3)";
    case "Json":
      return dialect === "postgres" ? "JSONB" : dialect === "mysql" ? "JSON" : "TEXT";
    case "Bytes":
      return dialect === "mysql" ? "BLOB" : dialect === "mssql" ? "VARBINARY(MAX)" : "BYTEA";
    default:
      return field.type; // enum or unknown — emitted as-is
  }
}

/** Translate a `@default(...)` argument into a SQL default, or null to omit. */
function defaultClause(attrs: string): string | null {
  const m = attrs.match(/@default\(([^)]*)\)/);
  if (!m) return null;
  const arg = m[1].trim();
  if (arg === "autoincrement()") return null; // handled via identity/serial
  if (arg === "now()") return "CURRENT_TIMESTAMP";
  if (arg === "true" || arg === "false") return arg.toUpperCase();
  if (/^-?\d+(\.\d+)?$/.test(arg)) return arg;
  const str = arg.match(/^"([\s\S]*)"$/);
  if (str) return `'${str[1].replace(/'/g, "''")}'`;
  if (arg.startsWith("dbgenerated(")) {
    const inner = arg.match(/dbgenerated\("([\s\S]*)"\)/);
    return inner ? inner[1] : null;
  }
  return null; // uuid(), cuid(), enum value, etc. — no portable SQL default
}

/** Emit the auto-increment / identity clause for an `@id @default(autoincrement())`. */
function autoIncrementType(dialect: Dialect): string {
  switch (dialect) {
    case "postgres":
      return "SERIAL";
    case "mysql":
      return "INTEGER AUTO_INCREMENT";
    case "mssql":
      return "INTEGER IDENTITY(1,1)";
    case "sqlite":
      return "INTEGER";
    default:
      return "SERIAL";
  }
}

function quote(id: string): string {
  return `"${id.replace(/"/g, '""')}"`;
}

function mapName(attrs: string, fallback: string): string {
  const m = attrs.match(/@(?:@)?map\("([^"]+)"\)/);
  return m ? m[1] : fallback;
}

function relationAction(attrs: string, kind: "onDelete" | "onUpdate"): string | null {
  const m = attrs.match(new RegExp(`${kind}:\\s*(\\w+)`));
  if (!m) return null;
  switch (m[1]) {
    case "Cascade":
      return "CASCADE";
    case "SetNull":
      return "SET NULL";
    case "SetDefault":
      return "SET DEFAULT";
    case "Restrict":
      return "RESTRICT";
    case "NoAction":
      return "NO ACTION";
    default:
      return null;
  }
}

function bracketList(src: string): string[] {
  const inner = src.match(/\[([^\]]*)\]/);
  if (!inner) return [];
  return inner[1]
    .split(",")
    .map((s) => s.trim())
    .filter(Boolean);
}

// ─── main ────────────────────────────────────────────────────────────────────

export function importPrisma(source: string): ImportResult {
  const src = stripComments(source);
  const dialect = detectDialect(src);
  const enumBlocks = findBlocks(src, "enum");
  const rawModels = findBlocks(src, "model");
  if (rawModels.length === 0) {
    throw new ImportError("No `model` blocks found — is this a Prisma schema?");
  }

  const models: PrismaModel[] = rawModels.map((b) => {
    const fields = b.body
      .split("\n")
      .map(parseField)
      .filter((f): f is PrismaField => f !== null);
    return { name: b.name, table: mapTableName(b.body, b.name), fields };
  });
  const modelNames = new Set(models.map((m) => m.name));

  const statements: string[] = [];

  // Enums (PostgreSQL only; elsewhere the column type degrades to native text).
  if (dialect === "postgres") {
    for (const e of enumBlocks) {
      const values = e.body
        .split("\n")
        .map((l) => l.trim())
        .filter((l) => l && !l.startsWith("@") && !l.startsWith("//"))
        .map((v) => v.split(/\s+/)[0]);
      if (values.length) {
        statements.push(
          `CREATE TYPE ${quote(e.name)} AS ENUM (${values.map((v) => `'${v}'`).join(", ")});`,
        );
      }
    }
  }

  const fkStatements: string[] = [];

  for (const model of models) {
    const lines: string[] = [];
    const pkCols: string[] = [];

    for (const field of model.fields) {
      // Relation field (type is another model): emit an FK, not a column.
      if (modelNames.has(field.type)) {
        if (/@relation\(/.test(field.attrs) && /fields:\s*\[/.test(field.attrs)) {
          const fkCols = bracketList(field.attrs.match(/fields:\s*(\[[^\]]*\])/)?.[1] ?? "");
          const refCols = bracketList(field.attrs.match(/references:\s*(\[[^\]]*\])/)?.[1] ?? "");
          const refModel = models.find((m) => m.name === field.type);
          if (fkCols.length && refCols.length && refModel) {
            const clauses = [
              `ALTER TABLE ${quote(model.table)} ADD CONSTRAINT ${quote(`fk_${model.table}_${fkCols.join("_")}`)}`,
              `FOREIGN KEY (${fkCols.map(quote).join(", ")}) REFERENCES ${quote(refModel.table)} (${refCols.map(quote).join(", ")})`,
            ];
            const onDelete = relationAction(field.attrs, "onDelete");
            const onUpdate = relationAction(field.attrs, "onUpdate");
            if (onDelete) clauses.push(`ON DELETE ${onDelete}`);
            if (onUpdate) clauses.push(`ON UPDATE ${onUpdate}`);
            fkStatements.push(`${clauses.join(" ")};`);
          }
        }
        continue; // virtual relation side — no column
      }

      // Scalar / enum list columns (Postgres arrays); other dialects: skip lists.
      if (field.list && dialect !== "postgres") continue;

      const col = mapName(field.attrs, field.name);
      const isAuto = /@id\b/.test(field.attrs) && /@default\(autoincrement\(\)\)/.test(field.attrs);
      let type = isAuto ? autoIncrementType(dialect) : scalarType(field, dialect);
      if (field.list && dialect === "postgres") type += "[]";

      const parts = [quote(col), type];
      if (!field.nullable && !field.list) parts.push("NOT NULL");
      if (/@unique\b/.test(field.attrs)) parts.push("UNIQUE");
      const def = defaultClause(field.attrs);
      if (def && !isAuto) parts.push(`DEFAULT ${def}`);
      lines.push(`  ${parts.join(" ")}`);

      if (/@id\b/.test(field.attrs)) pkCols.push(quote(col));
    }

    // Block-level @@id([..]) composite primary key.
    const compositePk = bodyBlockList(rawModels, model.name, "@@id");
    const pk = compositePk.length ? compositePk.map(quote) : pkCols;
    if (pk.length) lines.push(`  PRIMARY KEY (${pk.join(", ")})`);

    statements.push(`CREATE TABLE ${quote(model.table)} (\n${lines.join(",\n")}\n);`);

    // Block-level @@unique / @@index.
    for (const cols of bodyBlockLists(rawModels, model.name, "@@unique")) {
      statements.push(
        `CREATE UNIQUE INDEX ${quote(`uq_${model.table}_${cols.join("_")}`)} ON ${quote(model.table)} (${cols.map(quote).join(", ")});`,
      );
    }
    for (const cols of bodyBlockLists(rawModels, model.name, "@@index")) {
      statements.push(
        `CREATE INDEX ${quote(`idx_${model.table}_${cols.join("_")}`)} ON ${quote(model.table)} (${cols.map(quote).join(", ")});`,
      );
    }
  }

  statements.push(...fkStatements);
  return { sql: `${statements.join("\n\n")}\n`, dialect, format: "prisma" };
}

function mapTableName(body: string, fallback: string): string {
  const m = body.match(/@@map\("([^"]+)"\)/);
  return m ? m[1] : fallback;
}

/** First `@@attr([...])` column list in the model body (e.g. composite PK). */
function bodyBlockList(
  rawModels: { name: string; body: string }[],
  modelName: string,
  attr: string,
): string[] {
  const lists = bodyBlockLists(rawModels, modelName, attr);
  return lists[0] ?? [];
}

/** All `@@attr([...])` column lists in the model body. */
function bodyBlockLists(
  rawModels: { name: string; body: string }[],
  modelName: string,
  attr: string,
): string[][] {
  const model = rawModels.find((m) => m.name === modelName);
  if (!model) return [];
  const out: string[][] = [];
  const re = new RegExp(`${attr}\\(\\s*\\[([^\\]]*)\\]`, "g");
  for (const m of model.body.matchAll(re)) {
    out.push(
      m[1]
        .split(",")
        .map((s) => s.trim())
        .filter(Boolean),
    );
  }
  return out;
}
