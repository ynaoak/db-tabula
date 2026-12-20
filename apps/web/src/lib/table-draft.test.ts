import type { Column, Schema, Table } from "@db-tabula/shared-types";
import { describe, expect, it } from "vitest";
import { applyTableEdit, blankDraft, draftsOf } from "./table-draft";

const col = (name: string, nativeType = "integer", extra: Partial<Column> = {}): Column => ({
  name,
  canonicalType: { kind: "custom", raw: nativeType },
  nativeType,
  nullable: false,
  isAutoIncrement: false,
  ...extra,
});

const table = (name: string, columns: Column[], extra: Partial<Table> = {}): Table =>
  ({
    name,
    columns,
    primaryKey: { columns: [columns[0].name] },
    indexes: [],
    foreignKeys: [],
    checks: [],
    ...extra,
  }) as Table;

function schema(): Schema {
  const users = table("users", [
    col("id", "integer", { isAutoIncrement: true }),
    col("email", "text"),
  ]);
  const orders = table("orders", [col("id"), col("user_id")], {
    foreignKeys: [{ columns: ["user_id"], refTable: "users", refColumns: ["id"], enforced: true }],
  } as Partial<Table>);
  return {
    name: "s",
    tables: [users, orders],
    enums: [],
    references: [
      { fromTable: "orders", fromColumns: ["user_id"], toTable: "users", toColumns: ["id"] },
    ],
    warnings: [],
  } as unknown as Schema;
}

describe("table drafts", () => {
  it("round-trips a table unchanged, keeping column metadata", () => {
    const s = schema();
    const users = s.tables[0];
    const out = applyTableEdit(s, users, {
      from: "users",
      name: "users",
      comment: "",
      columns: draftsOf(users),
    });
    expect(out.tables[0].columns).toEqual(users.columns.map((c) => ({ ...c, comment: undefined })));
    expect(out.tables[0].primaryKey?.columns).toEqual(["id"]);
    expect(out.tables[0].columns[0].isAutoIncrement).toBe(true);
  });

  it("carries a rename to inbound foreign keys and references", () => {
    const s = schema();
    const out = applyTableEdit(s, s.tables[0], {
      from: "users",
      name: "accounts",
      comment: "people",
      columns: draftsOf(s.tables[0]),
    });
    expect(out.tables[0].name).toBe("accounts");
    expect(out.tables[0].comment).toBe("people");
    expect(out.tables[1].foreignKeys[0].refTable).toBe("accounts");
    expect(out.references[0]).toMatchObject({ fromTable: "orders", toTable: "accounts" });
  });

  it("drops unnamed columns and follows the pk boxes; a new type becomes custom", () => {
    const s = schema();
    const drafts = draftsOf(s.tables[0]);
    drafts[0].pk = false;
    drafts[1].pk = true;
    drafts[1].type = "varchar(320)";
    const added = blankDraft(drafts.length);
    expect(added.name).toBe("column_3");
    const unnamed = { ...blankDraft(3), name: "  " };
    const out = applyTableEdit(s, s.tables[0], {
      from: "users",
      name: "users",
      comment: "",
      columns: [...drafts, added, unnamed],
    });
    const users = out.tables[0];
    expect(users.columns.map((c) => c.name)).toEqual(["id", "email", "column_3"]);
    expect(users.primaryKey?.columns).toEqual(["email"]);
    expect(users.columns[1].canonicalType).toEqual({ kind: "custom", raw: "varchar(320)" });
  });
});
