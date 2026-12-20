/**
 * Atlas HCL → PostgreSQL DDL importer.
 *
 * Parses the HCL format emitted by our own Atlas HCL emitter (and standard
 * `atlas schema inspect --format hcl` output) and converts it to PostgreSQL
 * DDL, which is then fed to the Rust parser for full IR canonicalisation.
 *
 * Supported blocks: schema (ignored), enum, table (column, primary_key, index,
 * foreign_key, check).
 */
import { ImportError, type ImportResult } from "./types";

// ─── Internal AST ──────────────────────────────────────────────────────────

interface HclBlock {
  type: string;
  names: string[];
  body: string;
}

interface HclColumn {
  name: string;
  attrType: string;
  nullable: boolean;
  autoIncrement: boolean;
  defaultRaw: string | null;
  comment: string | null;
}

interface HclIndex {
  name: string;
  columns: string[];
  unique: boolean;
  where: string | null;
}

interface HclFK {
  name: string;
  columns: string[];
  refTable: string;
  refColumns: string[];
  onDelete: string | null;
  onUpdate: string | null;
}

interface HclCheck {
  name: string;
  expr: string;
}

interface HclTable {
  name: string;
  columns: HclColumn[];
  pk: string[] | null;
  indexes: HclIndex[];
  foreignKeys: HclFK[];
  checks: HclCheck[];
  comment: string | null;
}

// ─── Block extractor ────────────────────────────────────────────────────────

/**
 * Pull out all top-level (or nested) HCL blocks from `src`.
 * Each block is `word ("name"*) { body }`.
 */
function extractBlocks(src: string): HclBlock[] {
  const blocks: HclBlock[] = [];
  let pos = 0;
  const n = src.length;

  while (pos < n) {
    const ch = src[pos];

    // Skip whitespace.
    if (/\s/.test(ch)) {
      pos++;
      continue;
    }

    // Skip line comments (# or //).
    if (ch === "#" || (ch === "/" && src[pos + 1] === "/")) {
      while (pos < n && src[pos] !== "\n") pos++;
      continue;
    }

    // Try to match a block header: word ("name")* {
    const rest = src.slice(pos);
    const m = rest.match(/^(\w+)((?:\s+"[^"]*")*)\s*\{/);
    if (!m) {
      // Attribute line or stray text — skip to end of line.
      while (pos < n && src[pos] !== "\n") pos++;
      continue;
    }

    const type = m[1];
    const names = [...m[2].matchAll(/"([^"]*)"/g)].map((nm) => nm[1]);
    pos += m[0].length; // advance past opening `{`

    // Scan for the matching `}`, respecting nesting.
    let depth = 1;
    const bodyStart = pos;
    while (pos < n && depth > 0) {
      const c = src[pos];
      // Skip strings so braces inside them are not counted.
      if (c === '"') {
        pos++;
        while (pos < n && src[pos] !== '"') {
          if (src[pos] === "\\") pos++;
          pos++;
        }
        pos++; // closing "
        continue;
      }
      if (c === "{") depth++;
      else if (c === "}") depth--;
      pos++;
    }

    const body = src.slice(bodyStart, pos - 1);
    blocks.push({ type, names, body });
  }

  return blocks;
}

// ─── Attribute helpers ──────────────────────────────────────────────────────

function attrBool(body: string, key: string): boolean | null {
  const m = body.match(new RegExp(`\\b${key}\\s*=\\s*(true|false)`));
  return m ? m[1] === "true" : null;
}

function attrStr(body: string, key: string): string | null {
  const m = body.match(new RegExp(`\\b${key}\\s*=\\s*"((?:[^"\\\\]|\\\\.)*)"`));
  return m ? m[1].replace(/\\"/g, '"') : null;
}

/**
 * Parse a bracketed list like `[column.id, column.email]` and return the
 * bare references: `["id", "email"]` (strips the `column.` prefix).
 */
function parseBracketedCols(raw: string): string[] {
  const inner = raw.match(/\[(.*?)\]/s)?.[1] ?? "";
  return inner
    .split(",")
    .map((s) =>
      s
        .trim()
        .replace(/^column\.\s*/, "")
        .replace(/^"(.*)"$/, "$1"),
    )
    .filter(Boolean);
}

/**
 * Parse `ref_columns = [table.users.column.id]` → `{table: "users", cols: ["id"]}`.
 */
function parseRefCols(raw: string): { table: string; cols: string[] } {
  const inner = raw.match(/\[(.*?)\]/s)?.[1] ?? "";
  const refs = inner
    .split(",")
    .map((s) => s.trim())
    .filter(Boolean);
  // Each ref: `table.tablename.column.colname`
  const table = refs[0]?.match(/^table\.([\w"]+)\.column\./)?.[1]?.replace(/^"|"$/g, "") ?? "";
  const cols = refs.map((r) => r.match(/\.column\.([\w"]+)$/)?.[1]?.replace(/^"|"$/g, "") ?? r);
  return { table, cols };
}

function attrRawValue(body: string, key: string): string | null {
  const m = body.match(new RegExp(`\\b${key}\\s*=\\s*(\\[[^\\]]*\\]|[^\\n]+)`));
  return m ? m[1].trim() : null;
}

// ─── Type conversion ────────────────────────────────────────────────────────

/** Map an Atlas HCL type expression to a PostgreSQL type string. */
function atlasToPgType(t: string, autoIncrement: boolean): string {
  const lower = t.toLowerCase().trim();

  if (autoIncrement) {
    if (lower === "int" || lower === "integer") return "SERIAL";
    if (lower === "bigint") return "BIGSERIAL";
    if (lower === "smallint") return "SMALLSERIAL";
  }

  if (lower === "int" || lower === "integer") return "INTEGER";
  if (lower === "bigint") return "BIGINT";
  if (lower === "smallint") return "SMALLINT";
  if (lower === "float") return "REAL";
  if (lower === "double") return "DOUBLE PRECISION";
  if (lower === "boolean" || lower === "bool") return "BOOLEAN";
  if (lower === "text") return "TEXT";
  if (lower === "varchar") return "TEXT";
  if (lower === "json") return "JSON";
  if (lower === "jsonb") return "JSONB";
  if (lower === "uuid") return "UUID";
  if (lower === "date") return "DATE";
  if (lower === "time") return "TIME";
  if (lower === "timetz") return "TIMETZ";
  if (lower === "timestamp") return "TIMESTAMP";
  if (lower === "timestamptz") return "TIMESTAMPTZ";
  if (lower === "binary") return "BYTEA";
  if (lower === "decimal" || lower === "numeric") return "NUMERIC";

  // varchar(N) / decimal(p,s)
  const varcharM = t.match(/^varchar\((\d+)\)$/i);
  if (varcharM) return `VARCHAR(${varcharM[1]})`;

  const charM = t.match(/^char\((\d+)\)$/i);
  if (charM) return `CHAR(${charM[1]})`;

  const decM = t.match(/^(?:decimal|numeric)\((\d+),\s*(\d+)\)$/i);
  if (decM) return `NUMERIC(${decM[1]}, ${decM[2]})`;

  // enum.typename  →  "typename"
  const enumM = t.match(/^enum\.([\w"]+)$/i);
  if (enumM) return `"${enumM[1].replace(/^"|"$/g, "")}"`;

  // sql("raw type")  →  raw type
  const sqlM = t.match(/^sql\("(.*)"\)$/);
  if (sqlM) return sqlM[1];

  // Pass through unknown types.
  return t.toUpperCase();
}

/** Convert an Atlas referential-action token to SQL. */
function refAction(token: string): string {
  switch (token.toUpperCase()) {
    case "CASCADE":
      return "CASCADE";
    case "SET_NULL":
      return "SET NULL";
    case "SET_DEFAULT":
      return "SET DEFAULT";
    case "RESTRICT":
      return "RESTRICT";
    case "NO_ACTION":
      return "NO ACTION";
    default:
      return token;
  }
}

/** Convert an Atlas default value to a SQL DEFAULT expression. */
function atlasToPgDefault(raw: string): string {
  // Quoted string  →  single-quoted literal
  const strM = raw.match(/^"((?:[^"\\]|\\.)*)"$/);
  if (strM) return `'${strM[1].replace(/\\"/g, '"').replace(/'/g, "''")}'`;

  // sql("expr")  →  expr
  const sqlM = raw.match(/^sql\("(.*)"\)$/);
  if (sqlM) return sqlM[1];

  // Booleans
  if (raw.toLowerCase() === "true") return "TRUE";
  if (raw.toLowerCase() === "false") return "FALSE";

  // Numeric literal — pass through.
  return raw;
}

// ─── Block converters ────────────────────────────────────────────────────────

function convertEnum(b: HclBlock): string {
  const name = b.names[0];
  if (!name) throw new ImportError("enum block has no name");

  const valuesRaw = attrRawValue(b.body, "values") ?? "[]";
  const values = [...valuesRaw.matchAll(/"([^"]*)"/g)].map((m) => m[1]);
  const valueList = values.map((v) => `'${v.replace(/'/g, "''")}'`).join(", ");
  return `CREATE TYPE "${name}" AS ENUM (${valueList});`;
}

function parseColumn(b: HclBlock): HclColumn {
  const name = b.names[0] ?? "";
  const typeRaw = attrRawValue(b.body, "type")?.trim() ?? "text";
  const nullable = attrBool(b.body, "null") ?? true;
  const autoIncrement = attrBool(b.body, "auto_increment") ?? false;
  const defaultRaw = attrRawValue(b.body, "default");
  const comment = attrStr(b.body, "comment");
  return { name, attrType: typeRaw, nullable, autoIncrement, defaultRaw, comment };
}

function parsePK(b: HclBlock): string[] {
  const raw = attrRawValue(b.body, "columns") ?? "[]";
  return parseBracketedCols(raw);
}

function parseIndex(b: HclBlock, fallbackName: string): HclIndex {
  const name = b.names[0] ?? fallbackName;
  const raw = attrRawValue(b.body, "columns") ?? "[]";
  const unique = attrBool(b.body, "unique") ?? false;
  const where = attrStr(b.body, "where");
  return { name, columns: parseBracketedCols(raw), unique, where };
}

function parseFK(b: HclBlock, fallbackName: string): HclFK {
  const name = b.names[0] ?? fallbackName;
  const colsRaw = attrRawValue(b.body, "columns") ?? "[]";
  const refRaw = attrRawValue(b.body, "ref_columns") ?? "[]";
  const { table: refTable, cols: refColumns } = parseRefCols(refRaw);

  const onDeleteRaw = attrRawValue(b.body, "on_delete");
  const onUpdateRaw = attrRawValue(b.body, "on_update");
  return {
    name,
    columns: parseBracketedCols(colsRaw),
    refTable,
    refColumns,
    onDelete: onDeleteRaw ? refAction(onDeleteRaw.trim()) : null,
    onUpdate: onUpdateRaw ? refAction(onUpdateRaw.trim()) : null,
  };
}

function parseCheck(b: HclBlock, fallbackName: string): HclCheck {
  return {
    name: b.names[0] ?? fallbackName,
    expr: attrStr(b.body, "expr") ?? "",
  };
}

function convertTable(tableBlock: HclBlock): { ddl: string; postDdl: string[] } {
  const tableName = tableBlock.names[0] ?? "";
  const subBlocks = extractBlocks(tableBlock.body);

  const hclTable: HclTable = {
    name: tableName,
    columns: [],
    pk: null,
    indexes: [],
    foreignKeys: [],
    checks: [],
    comment: attrStr(tableBlock.body, "comment"),
  };

  let idxCounter = 0;
  let fkCounter = 0;
  let ckCounter = 0;

  for (const b of subBlocks) {
    switch (b.type) {
      case "column":
        hclTable.columns.push(parseColumn(b));
        break;
      case "primary_key":
        hclTable.pk = parsePK(b);
        break;
      case "index":
        hclTable.indexes.push(parseIndex(b, `${tableName}_idx_${idxCounter++}`));
        break;
      case "foreign_key":
        hclTable.foreignKeys.push(parseFK(b, `${tableName}_fk_${fkCounter++}`));
        break;
      case "check":
        hclTable.checks.push(parseCheck(b, `${tableName}_chk_${ckCounter++}`));
        break;
    }
  }

  const ddl = emitCreateTable(hclTable);
  const postDdl = emitPostDdl(hclTable);
  return { ddl, postDdl };
}

// ─── SQL emitters ────────────────────────────────────────────────────────────

function q(name: string): string {
  return `"${name.replace(/"/g, '""')}"`;
}

function emitCreateTable(t: HclTable): string {
  const lines: string[] = [];

  for (const col of t.columns) {
    const inPk = t.pk?.includes(col.name) ?? false;
    const pgType = atlasToPgType(col.attrType, col.autoIncrement);
    let colDef = `  ${q(col.name)} ${pgType}`;
    if (!col.nullable && !inPk) colDef += " NOT NULL";
    if (col.defaultRaw !== null && !col.autoIncrement) {
      colDef += ` DEFAULT ${atlasToPgDefault(col.defaultRaw)}`;
    }
    if (col.comment) colDef += ` -- ${col.comment}`;
    lines.push(colDef);
  }

  // PRIMARY KEY
  if (t.pk && t.pk.length > 0) {
    lines.push(`  PRIMARY KEY (${t.pk.map(q).join(", ")})`);
  }

  // UNIQUE constraints from single-column unique indexes that carry constraints
  // (multi-column uniques become CREATE UNIQUE INDEX below).

  // CHECK constraints
  for (const ck of t.checks) {
    lines.push(`  CONSTRAINT ${q(ck.name)} CHECK (${ck.expr})`);
  }

  // FOREIGN KEYS
  for (const fk of t.foreignKeys) {
    let fkLine = `  CONSTRAINT ${q(fk.name)} FOREIGN KEY (${fk.columns.map(q).join(", ")}) `;
    fkLine += `REFERENCES ${q(fk.refTable)} (${fk.refColumns.map(q).join(", ")})`;
    if (fk.onDelete) fkLine += ` ON DELETE ${fk.onDelete}`;
    if (fk.onUpdate) fkLine += ` ON UPDATE ${fk.onUpdate}`;
    lines.push(fkLine);
  }

  const tableComment = t.comment ? ` -- ${t.comment}` : "";
  return `CREATE TABLE ${q(t.name)} (\n${lines.join(",\n")}\n);${tableComment}`;
}

function emitPostDdl(t: HclTable): string[] {
  return t.indexes.map((idx) => {
    const unique = idx.unique ? "UNIQUE " : "";
    const cols = idx.columns.map(q).join(", ");
    let sql = `CREATE ${unique}INDEX ${q(idx.name)} ON ${q(t.name)} (${cols})`;
    if (idx.where) sql += ` WHERE ${idx.where}`;
    return `${sql};`;
  });
}

// ─── Public entry point ──────────────────────────────────────────────────────

/**
 * Parse Atlas HCL text and return an `ImportResult` with PostgreSQL DDL.
 * Throws [`ImportError`] if the text doesn't look like Atlas HCL.
 */
export function importAtlasHcl(src: string): ImportResult {
  const blocks = extractBlocks(src);
  const hasTables = blocks.some((b) => b.type === "table" || b.type === "schema");
  if (!hasTables) {
    throw new ImportError("No Atlas HCL table blocks found.");
  }

  const parts: string[] = [];

  for (const b of blocks) {
    switch (b.type) {
      case "schema":
        break; // schema blocks carry no DDL in PostgreSQL
      case "enum":
        parts.push(convertEnum(b));
        break;
      case "table": {
        const { ddl, postDdl } = convertTable(b);
        parts.push(ddl);
        parts.push(...postDdl);
        break;
      }
    }
  }

  const sql = parts.join("\n\n");
  return { sql, dialect: "postgres", format: "atlas-hcl" };
}
