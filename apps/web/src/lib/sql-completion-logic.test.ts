import type { Column, Schema, Table } from "@db-tabula/shared-types";
import { describe, expect, it } from "vitest";
import {
  SQL_KEYWORDS,
  findTable,
  getCompletionCandidates,
  resolveDotTable,
  scanAliases,
} from "./sql-completion-logic";

function col(name: string, nativeType = "text"): Column {
  return {
    name,
    canonicalType: { kind: "text" },
    nativeType,
    nullable: false,
    isAutoIncrement: false,
  };
}

function table(name: string, columns: Column[]): Table {
  return { name, columns, indexes: [], foreignKeys: [], checks: [] };
}

function schema(tables: Table[]): Schema {
  return { name: "public", tables, enums: [], references: [], warnings: [] };
}

const usersTable = table("users", [col("id", "uuid"), col("email", "varchar(255)")]);
const postsTable = table("posts", [
  col("id", "bigint"),
  col("author_id", "uuid"),
  col("title", "varchar(512)"),
]);
const demoSchema = schema([usersTable, postsTable]);

describe("SQL_KEYWORDS", () => {
  it("has no duplicates", () => {
    const seen = new Set(SQL_KEYWORDS);
    expect(seen.size).toBe(SQL_KEYWORDS.length);
  });

  it("is non-empty and covers a few representative clauses/types", () => {
    expect(SQL_KEYWORDS).toContain("SELECT");
    expect(SQL_KEYWORDS).toContain("GROUP BY");
    expect(SQL_KEYWORDS).toContain("VARCHAR");
    expect(SQL_KEYWORDS).toContain("UUID");
  });
});

describe("resolveDotTable", () => {
  it("returns the identifier right before a trailing dot", () => {
    expect(resolveDotTable("SELECT * FROM users.")).toBe("users");
  });

  it("ignores a partially-typed column after the dot", () => {
    expect(resolveDotTable("SELECT u.na")).toBe("u");
  });

  it("returns null when there's no trailing dot context", () => {
    expect(resolveDotTable("SELECT * FROM users")).toBeNull();
  });

  it("returns null for a dot with no leading identifier (e.g. a numeric literal)", () => {
    expect(resolveDotTable("SELECT 1.")).toBeNull();
  });

  it("picks up the last dot-context, not an earlier one", () => {
    expect(resolveDotTable("SELECT users.id FROM posts WHERE posts.")).toBe("posts");
  });
});

describe("scanAliases", () => {
  it("finds a simple FROM alias", () => {
    expect(scanAliases("SELECT * FROM users u WHERE u.id = 1")).toEqual({ u: "users" });
  });

  it("finds a JOIN alias with AS", () => {
    expect(scanAliases("SELECT * FROM users JOIN posts AS p ON p.author_id = users.id")).toEqual({
      p: "posts",
    });
  });

  it("does not mistake the next clause keyword for an alias", () => {
    // No alias given for `users`; `JOIN` must still be found as its own clause.
    expect(scanAliases("SELECT * FROM users JOIN posts p ON p.author_id = users.id")).toEqual({
      p: "posts",
    });
  });

  it("handles multiple FROM/JOIN pairs with aliases", () => {
    expect(scanAliases("SELECT * FROM users u JOIN posts p ON p.author_id = u.id")).toEqual({
      u: "users",
      p: "posts",
    });
  });

  it("ignores WHERE immediately after a table with no alias", () => {
    expect(scanAliases("SELECT * FROM users WHERE id = 1")).toEqual({});
  });

  it("returns an empty map when there's no FROM/JOIN", () => {
    expect(scanAliases("SELECT 1")).toEqual({});
  });
});

describe("findTable", () => {
  it("resolves a table name case-insensitively", () => {
    expect(findTable(demoSchema, "USERS", {})).toBe(usersTable);
  });

  it("resolves an alias via the alias map", () => {
    expect(findTable(demoSchema, "u", { u: "users" })).toBe(usersTable);
  });

  it("returns null for an unknown token", () => {
    expect(findTable(demoSchema, "nope", {})).toBeNull();
  });

  it("returns null when the schema is null", () => {
    expect(findTable(null, "users", {})).toBeNull();
  });
});

describe("getCompletionCandidates", () => {
  it("returns only the table's columns after `table.`", () => {
    const candidates = getCompletionCandidates(demoSchema, "SELECT users.", "");
    expect(candidates.map((c) => c.label)).toEqual(["id", "email"]);
    expect(candidates.every((c) => c.kind === "column")).toBe(true);
    expect(candidates[0].detail).toBe("uuid");
  });

  it("resolves an alias after the dot", () => {
    const text = "SELECT * FROM posts p WHERE p.";
    const candidates = getCompletionCandidates(demoSchema, text, "");
    expect(candidates.map((c) => c.label)).toEqual(["id", "author_id", "title"]);
  });

  it("returns no candidates after a dot on an unknown table/alias", () => {
    const candidates = getCompletionCandidates(demoSchema, "SELECT nope.", "");
    expect(candidates).toEqual([]);
  });

  it("offers keywords, tables, and all columns when there's no dot context", () => {
    const candidates = getCompletionCandidates(demoSchema, "SELECT ", "");
    const kinds = new Set(candidates.map((c) => c.kind));
    expect(kinds).toEqual(new Set(["keyword", "table", "column"]));

    const tableLabels = candidates.filter((c) => c.kind === "table").map((c) => c.label);
    expect(tableLabels).toEqual(["users", "posts"]);

    const columnLabels = candidates.filter((c) => c.kind === "column").map((c) => c.label);
    expect(columnLabels).toEqual(["id", "email", "id", "author_id", "title"]);

    // Schema items (tables "0_", columns "1_") must sort ahead of keywords ("9_").
    for (const c of candidates) {
      if (c.kind === "table") expect(c.sortText.startsWith("0_")).toBe(true);
      if (c.kind === "column") expect(c.sortText.startsWith("1_")).toBe(true);
      if (c.kind === "keyword") expect(c.sortText.startsWith("9_")).toBe(true);
    }
  });

  it("still offers keywords when there's no schema yet", () => {
    const candidates = getCompletionCandidates(null, "SELECT ", "");
    expect(candidates.length).toBe(SQL_KEYWORDS.length);
    expect(candidates.every((c) => c.kind === "keyword")).toBe(true);
  });
});
