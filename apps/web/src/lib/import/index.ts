/**
 * Schema-import entry point: auto-detect the source format and convert it to
 * DDL + dialect. See `./drawdb` and `./prisma` for the per-format logic.
 */
import { importAtlasHcl } from "./atlas-hcl";
import { importDrawdb } from "./drawdb";
import { importPrisma } from "./prisma";
import { ImportError, type ImportFormat, type ImportResult } from "./types";

export { ImportError } from "./types";
export type { ImportFormat, ImportResult } from "./types";

/** Best-effort format detection from the raw text. */
export function detectFormat(text: string): ImportFormat | null {
  const trimmed = text.trimStart();
  if (trimmed.startsWith("{")) {
    // DrawDB exports are JSON objects with a `tables` array.
    try {
      const doc = JSON.parse(text);
      if (doc && Array.isArray(doc.tables)) return "drawdb";
    } catch {
      /* not JSON — fall through */
    }
  }
  if (/\bmodel\s+\w+\s*\{/.test(text) || /\bdatasource\s+\w+\s*\{/.test(text)) {
    return "prisma";
  }
  // Atlas HCL: has `table "name" {` or `schema "name" {` blocks.
  if (/\btable\s+"[^"]+"\s*\{/.test(text) || /\bschema\s+"[^"]+"\s*\{/.test(text)) {
    return "atlas-hcl";
  }
  return null;
}

/**
 * Import `text`, converting it to DDL + dialect. When `format` is omitted it is
 * auto-detected; an unrecognised format throws [`ImportError`].
 */
export function importText(text: string, format?: ImportFormat): ImportResult {
  const fmt = format ?? detectFormat(text);
  if (!fmt) {
    throw new ImportError(
      "Couldn't detect the format. Expected DrawDB JSON, a Prisma schema, or Atlas HCL.",
    );
  }
  if (fmt === "drawdb") return importDrawdb(text);
  if (fmt === "prisma") return importPrisma(text);
  return importAtlasHcl(text);
}
