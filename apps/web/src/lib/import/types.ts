/**
 * Schema importers convert an external format (DrawDB JSON, Prisma schema) into
 * SQL DDL plus the dialect to parse it as. Rather than reconstruct the IR in
 * TypeScript, importers emit DDL and let the Rust parser canonicalise types —
 * reusing the well-tested parsing path and keeping the SQL editor authoritative.
 */
import type { Dialect } from "@db-tabula/shared-types";

/** Formats the importer can read. */
export type ImportFormat = "drawdb" | "prisma" | "atlas-hcl";

/** Result of an import: DDL to load, and the dialect to parse it as. */
export interface ImportResult {
  sql: string;
  dialect: Dialect;
  format: ImportFormat;
}

/** Raised when input can't be parsed as the expected format. */
export class ImportError extends Error {
  constructor(message: string) {
    super(message);
    this.name = "ImportError";
  }
}
