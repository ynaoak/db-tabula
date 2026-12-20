/**
 * Pure decision logic behind the schema-aware SQL completions
 * (`sql-completions.ts`). Deliberately has no dependency on `monaco-editor`
 * or any browser global, so it can run under Vitest's default (node) test
 * environment — importing `monaco-editor` itself requires a DOM (`window`),
 * which this module never needs just to decide *what* to suggest.
 */
import type { Column, Schema, Table } from "@db-tabula/shared-types";

/**
 * Curated SQL keyword/type list for the completion list. Kept flat and
 * alphabetically-ish grouped by clause so it's easy to scan for duplicates;
 * `SQL_KEYWORDS` sanity (no duplicates) is enforced in the test file.
 */
export const SQL_KEYWORDS: readonly string[] = [
  "SELECT",
  "FROM",
  "WHERE",
  "JOIN",
  "LEFT",
  "RIGHT",
  "INNER",
  "OUTER",
  "ON",
  "GROUP BY",
  "ORDER BY",
  "HAVING",
  "LIMIT",
  "OFFSET",
  "INSERT",
  "INTO",
  "VALUES",
  "UPDATE",
  "SET",
  "DELETE",
  "CREATE",
  "TABLE",
  "ALTER",
  "DROP",
  "INDEX",
  "PRIMARY KEY",
  "FOREIGN KEY",
  "REFERENCES",
  "NOT NULL",
  "UNIQUE",
  "DEFAULT",
  "AND",
  "OR",
  "IN",
  "IS",
  "AS",
  "DISTINCT",
  "COUNT",
  "SUM",
  "AVG",
  "MIN",
  "MAX",
  "BETWEEN",
  "LIKE",
  "UNION",
  "ALL",
  "CASE",
  "WHEN",
  "THEN",
  "ELSE",
  "END",
  // Common types
  "INT",
  "BIGINT",
  "VARCHAR",
  "TEXT",
  "BOOLEAN",
  "TIMESTAMPTZ",
  "UUID",
  "JSONB",
  "SERIAL",
  "BIGSERIAL",
];

/**
 * Reserved words that can never be a table alias. Used to keep the alias
 * scanner from mistaking the next clause keyword for an alias, e.g.
 * `FROM users JOIN posts` must not read "JOIN" as an alias of `users`.
 */
const RESERVED_WORDS = new Set([
  "select",
  "from",
  "where",
  "join",
  "left",
  "right",
  "inner",
  "outer",
  "on",
  "group",
  "by",
  "order",
  "having",
  "limit",
  "offset",
  "insert",
  "into",
  "values",
  "update",
  "set",
  "delete",
  "create",
  "table",
  "alter",
  "drop",
  "index",
  "primary",
  "key",
  "foreign",
  "references",
  "not",
  "null",
  "unique",
  "default",
  "and",
  "or",
  "in",
  "is",
  "as",
  "distinct",
  "union",
  "all",
  "case",
  "when",
  "then",
  "else",
  "end",
]);

/**
 * Scans SQL text for `FROM <table> <alias>` / `JOIN <table> <alias>` pairs
 * (with an optional `AS`) and returns a map of lowercased alias → original
 * table token.
 *
 * This is a conservative regex, not a parser, and has known limits:
 *  - schema-qualified names (`FROM public.users u`) are not handled — the
 *    schema part is read as the table name and the real table as a bogus
 *    alias.
 *  - comma-joined tables (`FROM users, posts`) are not handled.
 *  - subquery aliases (`FROM (SELECT ...) x`) are not handled.
 *  - only the first alias found for a given alias name wins if it repeats.
 *
 * The alias token is captured through a zero-width lookahead so a `JOIN`
 * immediately following a table name (no alias given) is never consumed as
 * part of the match — that would shift the regex's `lastIndex` past the
 * next `JOIN` keyword and cause it to be missed entirely.
 */
export function scanAliases(sql: string): Record<string, string> {
  const aliases: Record<string, string> = {};
  const re = /\b(?:from|join)\s+([a-zA-Z_]\w*)(?=(?:\s+(?:as\s+)?([a-zA-Z_]\w*)\b)?)/gi;
  let match: RegExpExecArray | null = re.exec(sql);
  while (match !== null) {
    const table = match[1];
    const alias = match[2];
    if (
      alias &&
      !RESERVED_WORDS.has(alias.toLowerCase()) &&
      alias.toLowerCase() !== table.toLowerCase()
    ) {
      aliases[alias.toLowerCase()] = table;
    }
    match = re.exec(sql);
  }
  return aliases;
}

/**
 * Given the text up to (and including) the cursor, returns the identifier
 * immediately before the trailing `.` — e.g. `"SELECT users."` → `"users"`,
 * `"SELECT u.na"` → `"u"` (the partial column name after the dot is
 * ignored). Returns `null` when the cursor isn't right after a
 * `identifier.` / `identifier.partial` sequence.
 */
export function resolveDotTable(textUntilPosition: string): string | null {
  const match = /([A-Za-z_][A-Za-z0-9_]*)\.[A-Za-z0-9_]*$/.exec(textUntilPosition);
  return match ? match[1] : null;
}

/**
 * Resolves a token (table name or alias, case-insensitive) to a table in
 * the schema. Checks the alias map first, then falls back to treating the
 * token as a literal table name.
 */
export function findTable(
  schema: Schema | null,
  token: string,
  aliases: Record<string, string>,
): Table | null {
  if (!schema) return null;
  const targetName = aliases[token.toLowerCase()] ?? token;
  const targetLower = targetName.toLowerCase();
  return schema.tables.find((t) => t.name.toLowerCase() === targetLower) ?? null;
}

/** A completion candidate as plain data, independent of Monaco's types. */
export interface CompletionCandidate {
  label: string;
  kind: "keyword" | "table" | "column";
  detail?: string;
  insertText: string;
  /** Sort key: schema items ("0_"/"1_" prefixes) rank above keywords ("9_"). */
  sortText: string;
}

function tableCandidate(table: Table): CompletionCandidate {
  return {
    label: table.name,
    kind: "table",
    detail: `table · ${table.columns.length} cols`,
    insertText: table.name,
    sortText: `0_${table.name}`,
  };
}

function columnCandidate(column: Column, table: Table, scoped: boolean): CompletionCandidate {
  return {
    label: column.name,
    kind: "column",
    detail: scoped ? column.nativeType : `column · ${table.name}`,
    // Columns rank below tables in the unscoped (no dot) list; within a
    // scoped `table.` list they're the only thing offered so rank doesn't
    // matter, but keep the scheme consistent either way.
    sortText: `${scoped ? "0" : "1"}_${column.name}`,
    insertText: column.name,
  };
}

function keywordCandidates(): CompletionCandidate[] {
  return SQL_KEYWORDS.map((word) => ({
    label: word,
    kind: "keyword" as const,
    insertText: word,
    sortText: `9_${word}`,
  }));
}

/**
 * The pure decision core behind the completion provider: given the current
 * schema and the text/word context Monaco would hand us, returns the list
 * of candidates to offer.
 *
 * - After `<table-or-alias>.` → only that table's columns (or nothing, if
 *   the token doesn't resolve to a known table/alias).
 * - Otherwise → keywords + every table + every column of every table,
 *   sorted so tables outrank columns which outrank keywords.
 */
export function getCompletionCandidates(
  schema: Schema | null,
  textUntilPosition: string,
  currentWord: string,
): CompletionCandidate[] {
  // `currentWord` isn't used to filter here — Monaco's suggest widget does
  // its own fuzzy filtering against `label`/`range` once the list comes
  // back. It's threaded through the pure API anyway so this function's
  // signature mirrors exactly what the provider receives, keeping the
  // Monaco-facing shell a trivial pass-through.
  void currentWord;

  const dotToken = resolveDotTable(textUntilPosition);
  if (dotToken) {
    const aliases = scanAliases(textUntilPosition);
    const table = findTable(schema, dotToken, aliases);
    if (!table) return [];
    return table.columns.map((c) => columnCandidate(c, table, true));
  }

  const candidates: CompletionCandidate[] = keywordCandidates();
  if (schema) {
    for (const table of schema.tables) {
      candidates.push(tableCandidate(table));
      for (const column of table.columns) {
        candidates.push(columnCandidate(column, table, false));
      }
    }
  }
  return candidates;
}
