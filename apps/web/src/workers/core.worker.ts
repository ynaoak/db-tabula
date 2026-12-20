/**
 * Core WASM worker — runs in a dedicated Web Worker via Comlink.
 * WASM functions return JSON strings; parsing happens here to avoid
 * transferring large strings back to the main thread unnecessarily.
 */

import type {
  AiReviewOptions,
  AiReviewParseResult,
  DeclaredReferences,
  LayoutResult,
  LintConfig,
  LintFinding,
  LintRuleMeta,
  RelationCandidate,
  ReviewChunk,
  Schema,
  SchemaDiff,
} from "@db-tabula/shared-types";
import { expose } from "comlink";

let wasmModule: typeof import("@db-tabula/core-wasm") | null = null;
let initPromise: Promise<void> | null = null;

async function ensureWasm(): Promise<typeof import("@db-tabula/core-wasm")> {
  if (wasmModule) return wasmModule;
  if (!initPromise) {
    initPromise = (async () => {
      const mod = await import("@db-tabula/core-wasm");
      await mod.default();
      wasmModule = mod;
    })();
  }
  await initPromise;
  if (!wasmModule) {
    throw new Error("WASM module failed to initialise");
  }
  return wasmModule;
}

const api = {
  async parseSql(input: string, dialect: string): Promise<Schema> {
    const wasm = await ensureWasm();
    const json = wasm.parse_sql(input, dialect);
    return JSON.parse(json) as Schema;
  },

  async emitSql(schema: Schema, dialect: string): Promise<string> {
    const wasm = await ensureWasm();
    return wasm.emit_sql(JSON.stringify(schema), dialect);
  },

  async emitSqlWithWarnings(
    schemaJson: string,
    dialect: string,
  ): Promise<{ sql: string; warnings: unknown[] }> {
    const wasm = await ensureWasm();
    const json = wasm.emit_sql_with_warnings(schemaJson, dialect);
    return JSON.parse(json) as { sql: string; warnings: unknown[] };
  },

  /// Pretty-print SQL. Purely textual — it never parses, so it works on a
  /// statement the dialect parsers would reject.
  async formatSql(input: string, indent: number, uppercase: boolean): Promise<string> {
    const wasm = await ensureWasm();
    return wasm.format_sql(input, indent, uppercase);
  },

  async normaliseSql(input: string, dialect: string): Promise<string> {
    const wasm = await ensureWasm();
    return wasm.normalise_sql(input, dialect);
  },

  async layout(schema: Schema): Promise<LayoutResult> {
    const wasm = await ensureWasm();
    return JSON.parse(wasm.layout(JSON.stringify(schema))) as LayoutResult;
  },

  async layoutOpts(
    schema: Schema,
    options: {
      direction: "vertical" | "horizontal";
      showComments: boolean;
      /** Lay each subject area out as its own block. */
      groupByArea?: boolean;
    },
  ): Promise<LayoutResult> {
    const wasm = await ensureWasm();
    return JSON.parse(
      wasm.layout_opts(JSON.stringify(schema), JSON.stringify(options)),
    ) as LayoutResult;
  },

  async layoutDir(schema: Schema, direction: "vertical" | "horizontal"): Promise<LayoutResult> {
    const wasm = await ensureWasm();
    return JSON.parse(wasm.layout_dir(JSON.stringify(schema), direction)) as LayoutResult;
  },

  async diffSchema(oldSchema: Schema, newSchema: Schema): Promise<SchemaDiff> {
    const wasm = await ensureWasm();
    const json = wasm.diff_schema(JSON.stringify(oldSchema), JSON.stringify(newSchema));
    return JSON.parse(json) as SchemaDiff;
  },

  async diffSql(oldSchema: Schema, newSchema: Schema, dialect: string): Promise<string> {
    const wasm = await ensureWasm();
    return wasm.diff_sql(JSON.stringify(oldSchema), JSON.stringify(newSchema), dialect);
  },

  /** Review a schema against a lint config, returning sorted findings. */
  async lintSchema(schema: Schema, config: LintConfig): Promise<LintFinding[]> {
    const wasm = await ensureWasm();
    const json = wasm.lint_schema(JSON.stringify(schema), JSON.stringify(config));
    return JSON.parse(json) as LintFinding[];
  },

  /** The "recommended" default lint config a new project starts from. */
  async defaultLintConfig(): Promise<LintConfig> {
    const wasm = await ensureWasm();
    return JSON.parse(wasm.default_lint_config()) as LintConfig;
  },

  /** Metadata for every built-in rule, for the settings UI. */
  async inferRelations(schema: Schema): Promise<RelationCandidate[]> {
    const wasm = await ensureWasm();
    return JSON.parse(wasm.infer_relations(JSON.stringify(schema))) as RelationCandidate[];
  },

  /** The migration that declares every unenforced reference as a foreign key. */
  async declareReferences(schema: Schema, dialect: string): Promise<DeclaredReferences> {
    const wasm = await ensureWasm();
    return JSON.parse(
      wasm.declare_references(JSON.stringify(schema), dialect),
    ) as DeclaredReferences;
  },

  /** Split a schema into AI-review chunks (prompts included). */
  async aiReviewChunks(
    schema: Schema,
    findings: LintFinding[],
    options: AiReviewOptions,
  ): Promise<ReviewChunk[]> {
    const wasm = await ensureWasm();
    return JSON.parse(
      wasm.ai_review_chunks(
        JSON.stringify(schema),
        JSON.stringify(findings),
        JSON.stringify(options),
      ),
    ) as ReviewChunk[];
  },

  /** Validate one chunk's raw model answer into findings. */
  async aiReviewParse(
    raw: string,
    schema: Schema,
    findings: LintFinding[],
  ): Promise<AiReviewParseResult> {
    const wasm = await ensureWasm();
    return JSON.parse(
      wasm.ai_review_parse(raw, JSON.stringify(schema), JSON.stringify(findings)),
    ) as AiReviewParseResult;
  },

  /** Merge per-chunk parse results (de-duplicated, capped). */
  async aiReviewMerge(results: AiReviewParseResult[]): Promise<AiReviewParseResult> {
    const wasm = await ensureWasm();
    return JSON.parse(wasm.ai_review_merge(JSON.stringify(results))) as AiReviewParseResult;
  },

  async lintRuleCatalog(): Promise<LintRuleMeta[]> {
    const wasm = await ensureWasm();
    return JSON.parse(wasm.lint_rule_catalog()) as LintRuleMeta[];
  },

  async ping(): Promise<"pong"> {
    await ensureWasm();
    return "pong";
  },
};

export type CoreWorkerApi = typeof api;

expose(api);
