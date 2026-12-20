import { describe, expect, it } from "vitest";
import { insertIntoTabulaTable } from "./tabula-insert";

const FK = "fk (customer_id) ~> customers.id";

describe("insertIntoTabulaTable", () => {
  it("adds the line as the block's last line, indented like its neighbours", () => {
    const src =
      "table customers {\n  id int @pk\n}\n\ntable orders {\n  id int @pk\n  customer_id int\n}\n";
    expect(insertIntoTabulaTable(src, "orders", FK)).toBe(
      `table customers {\n  id int @pk\n}\n\ntable orders {\n  id int @pk\n  customer_id int\n  ${FK}\n}\n`,
    );
  });

  it("keeps a four-space indentation", () => {
    const src = "table orders {\n    id int @pk\n}";
    expect(insertIntoTabulaTable(src, "orders", FK)).toBe(
      `table orders {\n    id int @pk\n    ${FK}\n}`,
    );
  });

  it("is not fooled by braces in strings, comments or backtick names", () => {
    const src = [
      "# table orders { } in a comment",
      "/* table orders { */",
      "table orders {",
      "  note text = '}'",
      '  other text = "{ }"',
      "  `weird}` int // }",
      "  customer_id int",
      "}",
      "",
    ].join("\n");
    const out = insertIntoTabulaTable(src, "orders", FK);
    expect(out).not.toBeNull();
    const lines = (out ?? "").split("\n");
    expect(lines[lines.length - 3]).toBe(`  ${FK}`);
    expect(lines[lines.length - 2]).toBe("}");
  });

  it("finds a table inside a schema block or written schema-qualified", () => {
    const nested = "schema app {\n  table orders {\n    id int @pk\n  }\n}\n";
    expect(insertIntoTabulaTable(nested, "orders", FK)).toBe(
      `schema app {\n  table orders {\n    id int @pk\n    ${FK}\n  }\n}\n`,
    );
    const qualified = "table app.orders {\n  id int @pk\n}";
    expect(insertIntoTabulaTable(qualified, "orders", FK)).toContain(`  ${FK}\n}`);
  });

  it("matches a backticked table name, case-insensitively", () => {
    const src = "table `Order Lines` {\n  id int @pk\n}";
    expect(insertIntoTabulaTable(src, "order lines", FK)).toContain(`  ${FK}\n}`);
  });

  it("opens a one-line block rather than writing into the middle of it", () => {
    expect(insertIntoTabulaTable("table orders { id int @pk }", "orders", FK)).toBe(
      `table orders { id int @pk\n  ${FK}\n}`,
    );
  });

  it("refuses rather than guesses", () => {
    expect(insertIntoTabulaTable("table customers {\n}", "orders", FK)).toBeNull();
    // Same name in two schemas: which one is meant cannot be told.
    const twice = "schema a { table orders { id int } }\nschema b { table orders { id int } }";
    expect(insertIntoTabulaTable(twice, "orders", FK)).toBeNull();
    // An unterminated block has no closing brace to insert before.
    expect(insertIntoTabulaTable("table orders {\n  id int", "orders", FK)).toBeNull();
  });
});
