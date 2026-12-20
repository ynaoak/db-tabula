/**
 * The decision half of the SQL pane's Format button.
 *
 * These import the helpers the store itself calls, rather than a copy of the
 * logic: an earlier version of this file re-declared the rules locally, so
 * deleting the empty-pane guard or the unchanged-result check from the shipped
 * action left every test green.
 *
 * Formatting itself belongs to the Rust core (`sqlfmt.rs`), and the whole
 * chain through real WASM is covered by `core-bindings` and by
 * `tests/e2e/16-sql-format.spec.ts`.
 */

import type { Dialect } from "@db-tabula/shared-types";
import { describe, expect, it } from "vitest";
import { FORMATTABLE_DIALECTS, formattedInputSql, isFormattableDialect } from "./use-schema-store";

describe("formattedInputSql", () => {
  it("returns the formatted SQL when it differs", () => {
    expect(formattedInputSql("select 1", "SELECT\n  1")).toBe("SELECT\n  1");
  });

  /// Writing back an identical value clears Monaco's undo stack for nothing.
  it("returns null when the pane is already formatted", () => {
    expect(formattedInputSql("SELECT\n  1", "SELECT\n  1")).toBeNull();
  });

  it("returns null for an empty pane", () => {
    expect(formattedInputSql("", "")).toBeNull();
    expect(formattedInputSql("   \n\t ", "anything")).toBeNull();
  });
});

describe("isFormattableDialect", () => {
  /// The pane holds the source for whatever the input dialect is, and the
  /// formatter is textual: run over DBML it collapses the document onto one
  /// line behind a `//` and the result is written back over the user's source.
  it("accepts the SQL dialects and nothing else", () => {
    for (const d of ["postgres", "mysql", "sqlite", "mssql"] as Dialect[]) {
      expect(isFormattableDialect(d)).toBe(true);
    }
    for (const d of ["dbml", "tabula", "atlas", "json-schema", "markdown", "yaml"] as Dialect[]) {
      expect(isFormattableDialect(d)).toBe(false);
    }
  });

  it("is backed by the exported list", () => {
    expect([...FORMATTABLE_DIALECTS].sort()).toEqual(["mssql", "mysql", "postgres", "sqlite"]);
  });
});
