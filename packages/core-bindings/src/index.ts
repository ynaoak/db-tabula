/**
 * @db-tabula/core-bindings
 * Typed wrappers around the WASM JSON-string API.
 */

export type {
  Schema,
  Table,
  Column,
  CanonicalType,
  ForeignKey,
  Reference,
  Warning,
  EnumType,
  Index,
  PrimaryKey,
  Dialect,
  ParseResponse,
  EmitResponse,
  ParseRequest,
  EmitRequest,
  SchemaDiff,
  DiffOp,
  Severity,
  LintConfig,
  LintRuleConfig,
  LintRuleMeta,
  LintRuleOption,
  LintFinding,
  AiCategory,
  AiFinding,
  AiReviewOptions,
  AiReviewParseResult,
  ReviewChunk,
  RelationCandidate,
  DeclaredReferences,
  SoftReference,
  RelationConfidence,
  RelationEvidence,
} from "@db-tabula/shared-types";

import type {
  AiReviewOptions,
  AiReviewParseResult,
  DeclaredReferences,
  Dialect,
  EmitResponse,
  LintConfig,
  LintFinding,
  LintRuleMeta,
  ParseResponse,
  RelationCandidate,
  ReviewChunk,
  Schema,
  SchemaDiff,
} from "@db-tabula/shared-types";

// ─── WASM singleton ────────────────────────────────────────────────────────

type Wasm = typeof import("@db-tabula/core-wasm");

let _wasm: Wasm | null = null;
let _initPromise: Promise<Wasm> | null = null;

async function getWasm(): Promise<Wasm> {
  if (_wasm) return _wasm;
  if (!_initPromise) {
    _initPromise = (async () => {
      const mod = await import("@db-tabula/core-wasm");
      await mod.default();
      _wasm = mod;
      return mod;
    })();
  }
  // Resolving the in-flight promise is what makes the module non-null, so it
  // is the value we return — no assertion on `_wasm` needed.
  return _initPromise;
}

// ─── Public API ────────────────────────────────────────────────────────────

export async function parseSql(sql: string, dialect: Dialect): Promise<ParseResponse> {
  const wasm = await getWasm();
  const t0 = performance.now();
  const json = wasm.parse_sql(sql, dialect);
  const schema = JSON.parse(json) as Schema;
  return { schema, elapsedMs: performance.now() - t0 };
}

export async function emitSql(schema: Schema, dialect: Dialect): Promise<EmitResponse> {
  const wasm = await getWasm();
  const t0 = performance.now();
  const sql = wasm.emit_sql(JSON.stringify(schema), dialect);
  return { sql, elapsedMs: performance.now() - t0 };
}

/**
 * Pretty-print SQL.
 *
 * Unlike {@link normaliseSql}, this never parses: it is a textual reformat, so
 * it works on a statement no dialect parser accepts — which is exactly when
 * someone reaches for it.
 */
export async function formatSql(sql: string, indent = 2, uppercase = false): Promise<string> {
  const wasm = await getWasm();
  return wasm.format_sql(sql, indent, uppercase);
}

export async function normaliseSql(sql: string, dialect: Dialect): Promise<EmitResponse> {
  const wasm = await getWasm();
  const t0 = performance.now();
  const normalised = wasm.normalise_sql(sql, dialect);
  return { sql: normalised, elapsedMs: performance.now() - t0 };
}

/** Diff two schemas (`old` → `new`), returning the structured migration ops. */
export async function diffSchema(oldSchema: Schema, newSchema: Schema): Promise<SchemaDiff> {
  const wasm = await getWasm();
  const json = wasm.diff_schema(JSON.stringify(oldSchema), JSON.stringify(newSchema));
  return JSON.parse(json) as SchemaDiff;
}

/** Diff two schemas and render the migration as SQL DDL for `dialect`. */
export async function diffSql(
  oldSchema: Schema,
  newSchema: Schema,
  dialect: Dialect,
): Promise<EmitResponse> {
  const wasm = await getWasm();
  const t0 = performance.now();
  const sql = wasm.diff_sql(JSON.stringify(oldSchema), JSON.stringify(newSchema), dialect);
  return { sql, elapsedMs: performance.now() - t0 };
}

/** Review a schema against a lint config, returning sorted design-rule findings. */
export async function lintSchema(schema: Schema, config: LintConfig): Promise<LintFinding[]> {
  const wasm = await getWasm();
  const json = wasm.lint_schema(JSON.stringify(schema), JSON.stringify(config));
  return JSON.parse(json) as LintFinding[];
}

/**
 * Relationships the schema implies by its column names and types but never
 * declares, most confident first. Candidates, not facts — see
 * `analyze::relate` in the core for the evidence each one carries.
 */
export async function inferRelations(schema: Schema): Promise<RelationCandidate[]> {
  const wasm = await getWasm();
  return JSON.parse(wasm.infer_relations(JSON.stringify(schema))) as RelationCandidate[];
}

/**
 * The migration that declares every unenforced reference in `schema` (the
 * `-- @ref` / Tabula `ref` lines) as a real foreign key on `dialect`. `sql` is
 * `null` on SQLite, which cannot add a constraint to an existing table.
 */
export async function declareReferences(
  schema: Schema,
  dialect: Dialect,
): Promise<DeclaredReferences> {
  const wasm = await getWasm();
  return JSON.parse(wasm.declare_references(JSON.stringify(schema), dialect)) as DeclaredReferences;
}

/** The recommended default lint config a new project starts from. */
export async function defaultLintConfig(): Promise<LintConfig> {
  const wasm = await getWasm();
  return JSON.parse(wasm.default_lint_config()) as LintConfig;
}

/** Metadata for every built-in lint rule, for rendering a settings UI. */
export async function lintRuleCatalog(): Promise<LintRuleMeta[]> {
  const wasm = await getWasm();
  return JSON.parse(wasm.lint_rule_catalog()) as LintRuleMeta[];
}

/**
 * Split `schema` into AI-review chunks. Each carries the system and user
 * prompts, so the app never builds prompts itself. `findings` are the
 * deterministic lint results, echoed so the model does not repeat them.
 */
export async function aiReviewChunks(
  schema: Schema,
  findings: LintFinding[],
  options: AiReviewOptions = {},
): Promise<ReviewChunk[]> {
  const wasm = await getWasm();
  return JSON.parse(
    wasm.ai_review_chunks(
      JSON.stringify(schema),
      JSON.stringify(findings),
      JSON.stringify(options),
    ),
  ) as ReviewChunk[];
}

/**
 * Validate the model's raw answer for one chunk: extract the JSON, drop
 * hallucinated tables/columns and lint duplicates. `rawFallback` is set when
 * nothing readable came back.
 */
export async function aiReviewParse(
  raw: string,
  schema: Schema,
  findings: LintFinding[],
): Promise<AiReviewParseResult> {
  const wasm = await getWasm();
  return JSON.parse(
    wasm.ai_review_parse(raw, JSON.stringify(schema), JSON.stringify(findings)),
  ) as AiReviewParseResult;
}

/** Merge per-chunk parse results: de-duplicated, capped at 20 findings. */
export async function aiReviewMerge(results: AiReviewParseResult[]): Promise<AiReviewParseResult> {
  const wasm = await getWasm();
  return JSON.parse(wasm.ai_review_merge(JSON.stringify(results))) as AiReviewParseResult;
}

/**
 * Handle one MCP (Model Context Protocol) JSON-RPC message — or a batch — and
 * return the response JSON, or `undefined` when nothing must be sent back
 * (notifications and client responses). Stateless: the same core serves the
 * `db-tabula mcp` stdio server and the `/mcp` Streamable HTTP endpoint (see
 * docs/mcp.md). Malformed input is answered with a JSON-RPC error, never
 * thrown.
 */
export async function mcpHandle(message: string): Promise<string | undefined> {
  const wasm = await getWasm();
  return wasm.mcp_handle(message);
}
