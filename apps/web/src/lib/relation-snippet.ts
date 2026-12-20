/**
 * How an accepted relationship candidate is written into the schema source,
 * in whatever language the editor holds.
 *
 * - SQL dialects: a `-- @ref child.col -> parent.col` comment, which the core's
 *   SQL parsers read as an *unenforced* foreign key — drawn and used, never
 *   emitted as a constraint, which is the honest status of a reference the
 *   database does not declare. Appended to the end of the source.
 * - DBML: a top-level `Ref:` line, DBML's own way to state a reference.
 *   Appended too.
 * - Tabula: a soft `fk (col) ~> parent.col` belongs *inside* the table block,
 *   so it is inserted there (`lib/tabula-insert`, which scans with the
 *   tokenizer's rules rather than searching text). When the block cannot be
 *   found unambiguously it is offered to copy instead.
 */

import type { Dialect, RelationCandidate } from "@db-tabula/shared-types";
import { insertIntoTabulaTable } from "./tabula-insert";

export interface RelationSnippet {
  text: string;
  /**
   * `append`: added at the end of the source. `insert`: placed inside the
   * table's block. `copy`: the user places it.
   */
  mode: "append" | "insert" | "copy";
}

const SQL_INPUTS: ReadonlySet<Dialect> = new Set(["postgres", "mysql", "sqlite", "mssql"]);

const BARE = /^[A-Za-z_][A-Za-z0-9_]*$/;

function sqlIdent(name: string): string {
  return BARE.test(name) ? name : `"${name}"`;
}

function dbmlIdent(name: string): string {
  return BARE.test(name) ? name : `"${name.replace(/"/g, '\\"')}"`;
}

function tabulaIdent(name: string): string {
  return BARE.test(name) ? name : `\`${name}\``;
}

export function relationSnippet(c: RelationCandidate, dialect: Dialect): RelationSnippet {
  if (dialect === "dbml") {
    return {
      text: `Ref: ${dbmlIdent(c.fromTable)}.${dbmlIdent(c.fromColumn)} > ${dbmlIdent(c.toTable)}.${dbmlIdent(c.toColumn)}`,
      mode: "append",
    };
  }
  if (dialect === "tabula") {
    return {
      text: `fk (${tabulaIdent(c.fromColumn)}) ~> ${tabulaIdent(c.toTable)}.${tabulaIdent(c.toColumn)}`,
      mode: "insert",
    };
  }
  const text = `-- @ref ${sqlIdent(c.fromTable)}.${sqlIdent(c.fromColumn)} -> ${sqlIdent(c.toTable)}.${sqlIdent(c.toColumn)}`;
  return { text, mode: SQL_INPUTS.has(dialect) ? "append" : "copy" };
}

/** `source` with `line` added on a line of its own at the end. */
export function appendLine(source: string, line: string): string {
  if (source.length === 0) return `${line}\n`;
  return source.endsWith("\n") ? `${source}${line}\n` : `${source}\n${line}\n`;
}

/**
 * `source` with candidate `c` accepted into it, or `null` when it cannot be
 * placed automatically (the caller then offers the line to copy).
 */
export function acceptInto(source: string, c: RelationCandidate, dialect: Dialect): string | null {
  const snippet = relationSnippet(c, dialect);
  switch (snippet.mode) {
    case "append":
      return appendLine(source, snippet.text);
    case "insert":
      return insertIntoTabulaTable(source, c.fromTable, snippet.text);
    case "copy":
      return null;
  }
}
