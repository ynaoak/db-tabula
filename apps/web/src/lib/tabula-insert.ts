/**
 * Put a line inside a Tabula table block — where a soft reference
 * (`fk (col) ~> parent.key`) has to go.
 *
 * Tabula declares table-level references *inside* `table name { … }`, so
 * accepting a relationship candidate cannot just append to the file the way a
 * SQL `-- @ref` comment can. Finding the block's closing brace by text search
 * is how a schema gets corrupted — a `}` inside a string, a comment, or a
 * backtick expression is not the end of anything — so this scans with the
 * same rules as the core's Tabula tokenizer (`parsers/tabula.rs`): `#` and
 * `//` line comments, `/* … *​/` blocks, `'…'` / `"…"` strings and `` `…` ``
 * identifiers with backslash escapes.
 *
 * When the table cannot be found unambiguously it returns `null` rather than
 * guessing, and the caller falls back to offering the line to copy.
 */

type Tok = { kind: "word" | "tick" | "sym"; text: string; start: number; end: number };

function tokenize(src: string): Tok[] {
  const out: Tok[] = [];
  let i = 0;
  const n = src.length;
  while (i < n) {
    const c = src[i];
    if (c === "#" || (c === "/" && src[i + 1] === "/")) {
      while (i < n && src[i] !== "\n") i++;
      continue;
    }
    if (c === "/" && src[i + 1] === "*") {
      i += 2;
      while (i + 1 < n && !(src[i] === "*" && src[i + 1] === "/")) i++;
      i += 2;
      continue;
    }
    if (c === "'" || c === '"' || c === "`") {
      const start = i;
      i++;
      let text = "";
      while (i < n && src[i] !== c) {
        if (src[i] === "\\" && i + 1 < n) i++;
        text += src[i];
        i++;
      }
      i++;
      if (c === "`") out.push({ kind: "tick", text, start, end: i });
      continue;
    }
    if (/[A-Za-z0-9_]/.test(c)) {
      const start = i;
      while (i < n && /[A-Za-z0-9_]/.test(src[i])) i++;
      out.push({ kind: "word", text: src.slice(start, i), start, end: i });
      continue;
    }
    if ("{}.".includes(c)) out.push({ kind: "sym", text: c, start: i, end: i + 1 });
    i++;
  }
  return out;
}

const isIdent = (t: Tok | undefined) => t !== undefined && (t.kind === "word" || t.kind === "tick");

/** Offsets of the closing brace of every `table <name> {` block named `table`. */
function closingBraces(toks: Tok[], table: string): number[] {
  const found: number[] = [];
  for (let k = 0; k < toks.length; k++) {
    const t = toks[k];
    if (t.kind !== "word" || t.text.toLowerCase() !== "table") continue;
    // `table name {` or `table schema.name {`
    let j = k + 1;
    if (!isIdent(toks[j])) continue;
    let name = toks[j].text;
    if (toks[j + 1]?.kind === "sym" && toks[j + 1].text === "." && isIdent(toks[j + 2])) {
      j += 2;
      name = toks[j].text;
    }
    const open = toks[j + 1];
    if (open?.kind !== "sym" || open.text !== "{") continue;
    let depth = 0;
    for (let m = j + 1; m < toks.length; m++) {
      const s = toks[m];
      if (s.kind !== "sym") continue;
      if (s.text === "{") depth++;
      if (s.text === "}" && --depth === 0) {
        if (name.toLowerCase() === table.toLowerCase()) found.push(s.start);
        break;
      }
    }
  }
  return found;
}

/**
 * `source` with `line` added as the last line of table `table`'s block, or
 * `null` when there is no such block or more than one.
 */
export function insertIntoTabulaTable(source: string, table: string, line: string): string | null {
  const braces = closingBraces(tokenize(source), table);
  if (braces.length !== 1) return null;
  const close = braces[0];

  // Indent like the block's existing lines; two spaces if it has none.
  const lineStart = source.lastIndexOf("\n", close - 1) + 1;
  const before = source.slice(lineStart, close);
  const closeOnOwnLine = before.trim() === "";
  const body = source.slice(0, lineStart);
  const lastBodyLine = body.replace(/\n+$/, "").split("\n").pop() ?? "";
  const indent = /^(\s*)/.exec(lastBodyLine)?.[1] || "  ";

  if (closeOnOwnLine) {
    return `${source.slice(0, lineStart)}${indent}${line}\n${source.slice(lineStart)}`;
  }
  // `table t { id int @pk }` — the brace shares a line with content.
  return `${source.slice(0, close).replace(/\s*$/, "")}\n  ${line}\n${source.slice(close)}`;
}
