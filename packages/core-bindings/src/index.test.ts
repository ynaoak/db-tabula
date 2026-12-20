/**
 * WASM ↔ TS boundary tests (CLAUDE.md §7 "結合テスト").
 *
 * These run the *real* `core_wasm` build through the public bindings, so they
 * fail if the Rust side's serde output ever drifts from the hand-written
 * `@db-tabula/shared-types` declarations — the failure mode the manual type
 * definitions exist to guard against, and one `tsc` cannot catch on its own
 * (the bindings cross the boundary as JSON strings).
 *
 * The wasm-pack `--target web` bundle resolves its `.wasm` relative to
 * `import.meta.url` and fetches it, which Node cannot do for `file:` URLs. The
 * mock below therefore keeps every real export and only feeds the initialiser
 * the bytes from disk; the bindings themselves run unmodified.
 */

import type {
  CanonicalType,
  Column,
  Dialect,
  LintConfig,
  Schema,
  Table,
} from "@db-tabula/shared-types";
import { beforeAll, describe, expect, it, vi } from "vitest";

vi.mock("@db-tabula/core-wasm", async () => {
  const { readFile } = await import("node:fs/promises");
  const { fileURLToPath } = await import("node:url");
  const real = await vi.importActual<typeof import("@db-tabula/core-wasm")>("@db-tabula/core-wasm");
  const wasmPath = fileURLToPath(new URL("../../core-wasm/pkg/core_wasm_bg.wasm", import.meta.url));
  return {
    ...real,
    default: async () => real.default({ module_or_path: await readFile(wasmPath) }),
  };
});

const {
  parseSql,
  emitSql,
  formatSql,
  normaliseSql,
  diffSchema,
  diffSql,
  lintSchema,
  defaultLintConfig,
  lintRuleCatalog,
  inferRelations,
  declareReferences,
  aiReviewChunks,
  aiReviewParse,
  aiReviewMerge,
  mcpHandle,
} = await import("./index");

// ─── Fixtures ──────────────────────────────────────────────────────────────

const USERS_DDL = `
CREATE TYPE user_role AS ENUM ('admin', 'member');

CREATE TABLE users (
  id          BIGSERIAL PRIMARY KEY,
  email       VARCHAR(320) NOT NULL UNIQUE,
  role        user_role NOT NULL DEFAULT 'member',
  is_active   BOOLEAN NOT NULL DEFAULT TRUE,
  balance     NUMERIC(12, 2),
  metadata    JSONB,
  created_at  TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE posts (
  id        BIGSERIAL PRIMARY KEY,
  author_id BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  title     TEXT NOT NULL
);

CREATE INDEX idx_posts_author ON posts (author_id);
`;

let schema: Schema;

beforeAll(async () => {
  schema = (await parseSql(USERS_DDL, "postgres")).schema;
});

function column(table: Table, name: string): Column {
  const col = table.columns.find((c) => c.name === name);
  if (!col) throw new Error(`no column ${table.name}.${name}`);
  return col;
}

/** Runtime keys the declared `CanonicalType` variant is allowed to carry. */
const CANONICAL_KEYS: Record<string, string[]> = {
  int: ["kind", "size", "signed"],
  float: ["kind", "precision"],
  decimal: ["kind", "precision", "scale"],
  text: ["kind", "max"],
  bool: ["kind"],
  dateTime: ["kind", "withTz", "precision"],
  date: ["kind"],
  time: ["kind", "withTz", "precision"],
  json: ["kind"],
  uuid: ["kind"],
  binary: ["kind", "max"],
  enum: ["kind", "name"],
  array: ["kind", "element"],
  custom: ["kind", "raw"],
};

// ─── Schema shape ──────────────────────────────────────────────────────────

describe("formatSql", () => {
  it("breaks a statement onto multiple lines", async () => {
    const out = await formatSql("select a, b from t where a = 1 and b = 2");
    expect(out).toMatch(/\bfrom\b/i);
    expect(out.split("\n").filter((l) => l.trim()).length).toBeGreaterThan(1);
  });

  it("is idempotent", async () => {
    const once = await formatSql("insert into t (a,b) values (1,2);");
    expect(await formatSql(once)).toBe(once);
  });

  it("upper-cases keywords only when asked", async () => {
    expect(await formatSql("select 1")).toContain("select");
    expect(await formatSql("select 1", 2, true)).toContain("SELECT");
  });

  it("honours the indent width", async () => {
    const two = await formatSql("select a, b from t", 2);
    const four = await formatSql("select a, b from t", 4);
    expect(four.length).toBeGreaterThan(two.length);
  });

  /// The reason this is a *textual* formatter and not a parse-and-emit: it has
  /// to work on the statement you are in the middle of fixing.
  it("formats SQL no dialect parser would accept", async () => {
    const out = await formatSql("select * from t where x in (select y from");
    expect(out).toContain("select");
    expect(out.length).toBeGreaterThan(0);
  });

  it("returns empty for empty input", async () => {
    expect(await formatSql("")).toBe("");
  });
});

describe("parseSql", () => {
  it("returns a Schema with every required top-level field", () => {
    expect(Array.isArray(schema.tables)).toBe(true);
    expect(Array.isArray(schema.enums)).toBe(true);
    expect(Array.isArray(schema.references)).toBe(true);
    expect(Array.isArray(schema.warnings)).toBe(true);
    expect(typeof schema.name).toBe("string");
  });

  it("reports elapsed time alongside the schema", async () => {
    const res = await parseSql("CREATE TABLE t (id INT PRIMARY KEY);", "postgres");
    expect(res.schema.tables).toHaveLength(1);
    expect(typeof res.elapsedMs).toBe("number");
    expect(res.elapsedMs).toBeGreaterThanOrEqual(0);
  });

  it("names the tables and preserves their order", () => {
    expect(schema.tables.map((t) => t.name)).toEqual(["users", "posts"]);
  });

  it("emits camelCase keys on Table, matching the TS declaration", () => {
    const users = schema.tables[0];
    // serde's rename_all = "camelCase" — a regression here would silently
    // leave every `foreignKeys` / `primaryKey` read in the UI undefined.
    expect(users).toHaveProperty("foreignKeys");
    expect(users).toHaveProperty("primaryKey");
    expect(users).toHaveProperty("indexes");
    expect(users).toHaveProperty("checks");
    expect(users).not.toHaveProperty("foreign_keys");
    expect(users).not.toHaveProperty("primary_key");
  });

  it("emits camelCase keys on Column", () => {
    const id = column(schema.tables[0], "id");
    expect(id).toHaveProperty("canonicalType");
    expect(id).toHaveProperty("nativeType");
    expect(id).toHaveProperty("isAutoIncrement");
    expect(id).not.toHaveProperty("canonical_type");
    expect(id).not.toHaveProperty("is_auto_increment");
    expect(typeof id.nullable).toBe("boolean");
    expect(typeof id.isAutoIncrement).toBe("boolean");
  });

  it("tags every canonicalType with a declared kind and no stray fields", () => {
    const seen = new Set<string>();
    for (const table of schema.tables) {
      for (const col of table.columns) {
        const ct = col.canonicalType as CanonicalType & Record<string, unknown>;
        expect(typeof ct.kind).toBe("string");
        const allowed = CANONICAL_KEYS[ct.kind];
        expect(allowed, `unknown CanonicalType kind "${ct.kind}"`).toBeDefined();
        expect(Object.keys(ct).sort()).toEqual(
          Object.keys(ct)
            .filter((k) => allowed.includes(k))
            .sort(),
        );
        seen.add(ct.kind);
      }
    }
    // The fixture is chosen to exercise the variants that carry payloads.
    expect(seen).toContain("int");
    expect(seen).toContain("text");
    expect(seen).toContain("bool");
    expect(seen).toContain("decimal");
    expect(seen).toContain("json");
    expect(seen).toContain("dateTime");
    expect(seen).toContain("enum");
  });

  it("carries the payload of each canonicalType variant", () => {
    const users = schema.tables[0];
    expect(column(users, "id").canonicalType).toMatchObject({ kind: "int", size: "big" });
    expect(column(users, "email").canonicalType).toMatchObject({ kind: "text", max: 320 });
    expect(column(users, "is_active").canonicalType).toEqual({ kind: "bool" });
    expect(column(users, "balance").canonicalType).toMatchObject({
      kind: "decimal",
      precision: 12,
      scale: 2,
    });
    expect(column(users, "created_at").canonicalType).toMatchObject({
      kind: "dateTime",
      withTz: true,
    });
    const role = column(users, "role").canonicalType;
    expect(role.kind).toBe("enum");
    // sqlparser upper-cases a bare user-defined type reference; the enum
    // declaration keeps its own casing, so compare case-insensitively.
    if (role.kind === "enum") expect(role.name.toLowerCase()).toBe("user_role");
  });

  it("normalises SERIAL to the isAutoIncrement flag", () => {
    expect(column(schema.tables[0], "id").isAutoIncrement).toBe(true);
    expect(column(schema.tables[0], "email").isAutoIncrement).toBe(false);
  });

  it("resolves foreign keys with camelCase reference fields", () => {
    const posts = schema.tables[1];
    expect(posts.foreignKeys).toHaveLength(1);
    const fk = posts.foreignKeys[0];
    expect(fk.columns).toEqual(["author_id"]);
    expect(fk.refTable).toBe("users");
    expect(fk.refColumns).toEqual(["id"]);
    expect(fk.onDelete).toBe("cascade");
  });

  it("parses enum types into the enums array", () => {
    expect(schema.enums).toHaveLength(1);
    expect(schema.enums[0].name.toLowerCase()).toBe("user_role");
    expect(schema.enums[0].values).toEqual(["admin", "member"]);
  });

  it("rejects invalid SQL instead of returning a partial schema", async () => {
    await expect(parseSql("CREATE TABLE (;", "postgres")).rejects.toBeDefined();
  });
});

// ─── Emit ──────────────────────────────────────────────────────────────────

describe("emitSql", () => {
  it("accepts a Schema back across the boundary and round-trips it", async () => {
    const { sql } = await emitSql(schema, "postgres");
    const reparsed = (await parseSql(sql, "postgres")).schema;
    expect(reparsed.tables.map((t) => t.name)).toEqual(["users", "posts"]);
    expect(reparsed.tables[0].columns.map((c) => c.name)).toEqual(
      schema.tables[0].columns.map((c) => c.name),
    );
  });

  it("emits each SQL dialect the Dialect union declares", async () => {
    const dialects: Dialect[] = ["postgres", "mysql", "sqlite", "mssql", "dbml"];
    for (const dialect of dialects) {
      const { sql, elapsedMs } = await emitSql(schema, dialect);
      expect(sql, dialect).toContain("users");
      expect(typeof elapsedMs).toBe("number");
    }
  });

  it("converts the PostgreSQL UUID/now() defaults into MySQL-valid syntax", async () => {
    const pg = (
      await parseSql(
        "CREATE TABLE t (id UUID PRIMARY KEY DEFAULT gen_random_uuid(), at TIMESTAMPTZ DEFAULT now());",
        "postgres",
      )
    ).schema;
    const { sql } = await emitSql(pg, "mysql");
    expect(sql).not.toContain("gen_random_uuid");
    expect(sql).toContain("DEFAULT (UUID())");
    expect(sql).toContain("DEFAULT CURRENT_TIMESTAMP");
  });

  it("rejects an unknown dialect", async () => {
    await expect(emitSql(schema, "klingon" as Dialect)).rejects.toBeDefined();
  });
});

describe("normaliseSql", () => {
  it("parses and re-emits in one call", async () => {
    const { sql } = await normaliseSql("create table t(id int primary key);", "postgres");
    expect(sql).toContain("CREATE TABLE");
    expect(sql).toContain("id");
  });
});

// ─── Diff ──────────────────────────────────────────────────────────────────

describe("diffSchema", () => {
  it("returns ops tagged with the DiffOp discriminator", async () => {
    const before = (await parseSql("CREATE TABLE t (id INT PRIMARY KEY);", "postgres")).schema;
    const after = (
      await parseSql("CREATE TABLE t (id INT PRIMARY KEY, name TEXT NOT NULL);", "postgres")
    ).schema;

    const diff = await diffSchema(before, after);
    expect(Array.isArray(diff.ops)).toBe(true);
    for (const op of diff.ops) expect(typeof op.op).toBe("string");

    const added = diff.ops.find((o) => o.op === "addColumn");
    expect(added).toBeDefined();
    if (added?.op === "addColumn") {
      expect(added.table).toBe("t");
      expect(added.column.name).toBe("name");
      // The nested Column must satisfy the same camelCase contract.
      expect(added.column).toHaveProperty("canonicalType");
    }
  });

  it("reports no ops for identical schemas", async () => {
    const diff = await diffSchema(schema, schema);
    expect(diff.ops).toEqual([]);
  });
});

describe("diffSql", () => {
  it("renders the migration as DDL and flags destructive statements", async () => {
    const before = (await parseSql("CREATE TABLE t (id INT, gone TEXT);", "postgres")).schema;
    const after = (await parseSql("CREATE TABLE t (id INT);", "postgres")).schema;

    const { sql, elapsedMs } = await diffSql(before, after, "postgres");
    expect(sql).toContain("DROP COLUMN");
    expect(sql).toContain("[destructive]");
    expect(typeof elapsedMs).toBe("number");
  });
});

// ─── Lint ──────────────────────────────────────────────────────────────────

describe("lint bindings", () => {
  it("returns a LintConfig whose rules map matches the catalog", async () => {
    const config = await defaultLintConfig();
    const catalog = await lintRuleCatalog();

    expect(catalog.length).toBeGreaterThan(0);
    for (const rule of catalog) {
      expect(typeof rule.id).toBe("string");
      expect(typeof rule.title).toBe("string");
      expect(typeof rule.description).toBe("string");
      expect(["info", "warning", "error"]).toContain(rule.defaultSeverity);
      expect(typeof rule.defaultEnabled).toBe("boolean");
      // `null` — not `undefined` — when a rule takes no options.
      expect(rule.optionsSchema === null || Array.isArray(rule.optionsSchema)).toBe(true);
      expect(config.rules, `catalog rule ${rule.id} missing from default config`).toHaveProperty(
        rule.id,
      );
    }
  });

  it("returns findings shaped like LintFinding", async () => {
    // A table with no primary key trips at least one built-in rule.
    const bad = (await parseSql("CREATE TABLE Bad_Table (Id INT, X TEXT);", "postgres")).schema;
    const findings = await lintSchema(bad, await defaultLintConfig());

    expect(findings.length).toBeGreaterThan(0);
    for (const f of findings) {
      expect(typeof f.rule).toBe("string");
      expect(typeof f.message).toBe("string");
      expect(["info", "warning", "error"]).toContain(f.severity);
      // NOTE: serde serialises an absent `Option<String>` as an explicit
      // `null`, whereas the TS declaration spells it `table?: string`. Reads
      // must therefore be falsy/`== null` checks, never `!== undefined`.
      expect(f.table == null || typeof f.table === "string").toBe(true);
      expect(f.column == null || typeof f.column === "string").toBe(true);
    }
  });

  it("serialises absent optional fields as null, not undefined", async () => {
    // Pinning the observed convention: the whole IR crosses the boundary this
    // way, so anything comparing against `undefined` is a latent bug.
    const noComment = (await parseSql("CREATE TABLE t (id INT);", "postgres")).schema;
    expect(noComment.tables[0].comment).toBeNull();
    expect(noComment.tables[0].columns[0].default).toBeNull();
  });

  it("honours a config that disables every rule", async () => {
    const config = await defaultLintConfig();
    const off: LintConfig = {
      rules: Object.fromEntries(
        Object.entries(config.rules).map(([id, r]) => [id, { ...r, enabled: false }]),
      ),
    };
    const bad = (await parseSql("CREATE TABLE Bad_Table (Id INT, X TEXT);", "postgres")).schema;
    expect(await lintSchema(bad, off)).toEqual([]);
  });
});

// ─── Module lifecycle ──────────────────────────────────────────────────────

describe("WASM initialisation", () => {
  it("initialises once and is shared by every binding", async () => {
    const wasm = await import("@db-tabula/core-wasm");
    const initSpy = vi.spyOn(wasm, "default");
    await Promise.all([
      parseSql("CREATE TABLE a (id INT);", "postgres"),
      parseSql("CREATE TABLE b (id INT);", "postgres"),
      defaultLintConfig(),
    ]);
    // The singleton was already resolved by earlier tests; concurrent calls
    // must reuse it rather than re-running the initialiser.
    expect(initSpy).not.toHaveBeenCalled();
    initSpy.mockRestore();
  });
});

describe("inferRelations", () => {
  it("finds an undeclared reference and returns the declared shape", async () => {
    const { schema } = await parseSql(
      `CREATE TABLE customers (id INT PRIMARY KEY);
       CREATE TABLE orders (id INT PRIMARY KEY, customer_id INT);`,
      "postgres",
    );
    const [first, ...rest] = await inferRelations(schema);
    expect(rest).toEqual([]);
    expect(first).toMatchObject({
      fromTable: "orders",
      fromColumn: "customer_id",
      toTable: "customers",
      toColumn: "id",
      confidence: "high",
    });
    expect(first.score).toBeGreaterThan(0.75);
    expect(first.evidence).toContainEqual({ kind: "namesTable", stem: "customer" });
    expect(first.evidence).toContainEqual({ kind: "targetIsPrimaryKey" });
  });

  it("stops suggesting a reference once it is written down as @ref", async () => {
    const { schema } = await parseSql(
      `CREATE TABLE customers (id INT PRIMARY KEY);
       CREATE TABLE orders (id INT PRIMARY KEY, customer_id INT);
       -- @ref orders.customer_id -> customers.id`,
      "postgres",
    );
    expect(await inferRelations(schema)).toEqual([]);
    const orders = schema.tables.find((t) => t.name === "orders");
    expect(orders?.foreignKeys).toMatchObject([{ refTable: "customers", enforced: false }]);
  });
});

describe("declareReferences", () => {
  const sql = `CREATE TABLE customers (id INT PRIMARY KEY);
     CREATE TABLE orders (id INT PRIMARY KEY, customer_id INT);
     -- @ref orders.customer_id -> customers.id`;

  it("writes the constraint (and an index) for each unenforced reference", async () => {
    const { schema } = await parseSql(sql, "postgres");
    const out = await declareReferences(schema, "postgres");
    expect(out.references).toEqual([
      { fromTable: "orders", fromColumn: "customer_id", toTable: "customers", toColumn: "id" },
    ]);
    expect(out.sql).toContain(
      "ALTER TABLE orders ADD CONSTRAINT fk_orders_customer_id FOREIGN KEY (customer_id) REFERENCES customers (id);",
    );
    expect(out.sql).toContain("CREATE INDEX ix_orders_customer_id");
  });

  it("has no DDL for SQLite", async () => {
    const { schema } = await parseSql(sql, "postgres");
    const out = await declareReferences(schema, "sqlite");
    expect(out.references).toHaveLength(1);
    expect(out.sql).toBeNull();
  });
});

// ─── AI review ─────────────────────────────────────────────────────────────

describe("ai review bindings", () => {
  const DDL = `CREATE TABLE customers (id INT PRIMARY KEY, name TEXT NOT NULL);
    CREATE TABLE orders (id INT PRIMARY KEY, customer_id INT, customer_name TEXT);`;

  it("returns chunks shaped like ReviewChunk, with prompts included", async () => {
    const { schema } = await parseSql(DDL, "postgres");
    const chunks = await aiReviewChunks(schema, [], { locale: "ja" });
    expect(chunks).toHaveLength(1);
    const [c] = chunks;
    expect(c.index).toBe(0);
    expect(c.tables).toEqual(["customers", "orders"]);
    expect(c.prompt).toContain("T customers\n  id int PK");
    expect(c.system).toContain("Japanese");
    expect(c.estTokens).toBeGreaterThan(0);
  });

  it("parses a model answer and drops hallucinated tables", async () => {
    const { schema } = await parseSql(DDL, "postgres");
    const raw = `<think></think>\n\`\`\`json\n{"findings":[
      {"cat":"normalization","sev":"warning","table":"orders","column":"customer_name","msg":"dup","fix":"drop it"},
      {"cat":"type","sev":"info","table":"ghosts","msg":"nope"}]}\n\`\`\``;
    const r = await aiReviewParse(raw, schema, []);
    expect(r.rawFallback).toBe(false);
    expect(r.dropped).toBe(1);
    expect(r.findings).toHaveLength(1);
    expect(r.findings[0]).toMatchObject({
      rule: "ai/normalization",
      severity: "warning",
      table: "orders",
      column: "customer_name",
      hint: "drop it",
      source: "ai",
    });
    expect((await aiReviewParse("looks fine to me", schema, [])).rawFallback).toBe(true);
  });

  it("merges chunk results without duplicates", async () => {
    const { schema } = await parseSql(DDL, "postgres");
    const one = await aiReviewParse(
      '{"findings":[{"cat":"type","sev":"info","table":"orders","msg":"m"}]}',
      schema,
      [],
    );
    const merged = await aiReviewMerge([one, one]);
    expect(merged.findings).toHaveLength(1);
    expect(merged.dropped).toBe(1);
  });
});

describe("mcpHandle", () => {
  it("answers requests and stays silent on notifications", async () => {
    const reply = await mcpHandle(JSON.stringify({ jsonrpc: "2.0", id: 1, method: "tools/list" }));
    expect(reply).toBeDefined();
    const names = JSON.parse(reply ?? "{}").result.tools.map((t: { name: string }) => t.name);
    expect(names).toContain("parse_schema");
    expect(
      await mcpHandle(JSON.stringify({ jsonrpc: "2.0", method: "notifications/initialized" })),
    ).toBeUndefined();
  });

  it("returns a JSON-RPC parse error for malformed input", async () => {
    const reply = JSON.parse((await mcpHandle("{")) ?? "{}");
    expect(reply.error.code).toBe(-32700);
  });
});
