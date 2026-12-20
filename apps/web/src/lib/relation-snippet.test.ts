import type { RelationCandidate } from "@db-tabula/shared-types";
import { describe, expect, it } from "vitest";
import { acceptInto, appendLine, relationSnippet } from "./relation-snippet";

const c = (over: Partial<RelationCandidate> = {}): RelationCandidate => ({
  fromTable: "orders",
  fromColumn: "customer_id",
  toTable: "customers",
  toColumn: "id",
  confidence: "high",
  score: 0.8,
  evidence: [],
  ...over,
});

describe("relationSnippet", () => {
  it("writes an @ref comment for every SQL dialect, appendable", () => {
    for (const d of ["postgres", "mysql", "sqlite", "mssql"] as const) {
      expect(relationSnippet(c(), d)).toEqual({
        text: "-- @ref orders.customer_id -> customers.id",
        mode: "append",
      });
    }
  });

  it("quotes names the @ref reader would otherwise split", () => {
    expect(relationSnippet(c({ fromTable: "line items" }), "postgres").text).toBe(
      '-- @ref "line items".customer_id -> customers.id',
    );
  });

  it("writes a DBML Ref line", () => {
    expect(relationSnippet(c({ toTable: "my customers" }), "dbml")).toEqual({
      text: 'Ref: orders.customer_id > "my customers".id',
      mode: "append",
    });
  });

  it("inserts Tabula's fk line inside the table's block", () => {
    expect(relationSnippet(c(), "tabula")).toEqual({
      text: "fk (customer_id) ~> customers.id",
      mode: "insert",
    });
  });

  it("falls back to copy for an input it cannot safely append to", () => {
    expect(relationSnippet(c(), "atlas").mode).toBe("copy");
  });
});

describe("appendLine", () => {
  it("adds the line on its own, whatever the source ended with", () => {
    expect(appendLine("a;", "x")).toBe("a;\nx\n");
    expect(appendLine("a;\n", "x")).toBe("a;\nx\n");
    expect(appendLine("", "x")).toBe("x\n");
  });
});

describe("acceptInto", () => {
  it("appends for SQL", () => {
    expect(acceptInto("CREATE TABLE t (id INT);", c(), "postgres")).toBe(
      "CREATE TABLE t (id INT);\n-- @ref orders.customer_id -> customers.id\n",
    );
  });

  it("places the reference inside the Tabula table", () => {
    const src = "table customers {\n  id int @pk\n}\ntable orders {\n  customer_id int\n}\n";
    expect(acceptInto(src, c(), "tabula")).toBe(
      "table customers {\n  id int @pk\n}\ntable orders {\n  customer_id int\n  fk (customer_id) ~> customers.id\n}\n",
    );
  });

  it("gives up — so the caller offers a copy — when the Tabula table is not found", () => {
    expect(acceptInto("table customers {\n}\n", c(), "tabula")).toBeNull();
  });

  it("never edits an input it cannot safely change", () => {
    expect(acceptInto("anything", c(), "atlas")).toBeNull();
  });
});
