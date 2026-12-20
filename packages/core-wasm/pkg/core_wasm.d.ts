/* tslint:disable */
/* eslint-disable */

/**
 * Split a schema into AI-review chunks. Takes a JSON `Schema`, a JSON array
 * of lint `Finding`s and JSON `{ maxTokens?, locale? }` options (an empty
 * string means defaults); returns a JSON array of `ReviewChunk`s, each with
 * ready-to-send `system` and `prompt` text. See [`ai_review`].
 *
 * TypeScript usage:
 * ```ts
 * const chunks: ReviewChunk[] = JSON.parse(wasm.ai_review_chunks(schemaJson, findingsJson, "{}"));
 * ```
 */
export function ai_review_chunks(schema_json: string, findings_json: string, options_json: string): string;

/**
 * Merge per-chunk parse results (a JSON array of `AiReviewParseResult`) into
 * one: duplicates removed, capped at 20 findings.
 */
export function ai_review_merge(results_json: string): string;

/**
 * Validate a model's raw answer for one chunk. Returns JSON
 * `{ findings, dropped, rawFallback }` (an `AiReviewParseResult`).
 */
export function ai_review_parse(raw: string, schema_json: string, findings_json: string): string;

/**
 * The migration that makes every unenforced reference in a schema a real
 * foreign key on `dialect` (`postgres`, `mysql`, `mssql`, `sqlite`) — see
 * [`analyze::declare`]. Returns `{ references, sql }`; `sql` is `null` for
 * SQLite, which cannot add a constraint to an existing table.
 *
 * TypeScript usage:
 * ```ts
 * const { references, sql }: DeclaredReferences =
 *   JSON.parse(wasm.declare_references(schemaJson, "postgres"));
 * ```
 */
export function declare_references(schema_json: string, dialect: string): string;

/**
 * Return the "recommended" default [`lint::LintConfig`] as JSON — the preset a
 * new project starts from. Rules carry their default enabled flag, severity
 * and option values.
 */
export function default_lint_config(): string;

/**
 * Diff two JSON-serialised `Schema`s (`old` → `new`), returning a JSON
 * `SchemaDiff` (`{ ops: DiffOp[] }`) for the UI diff view. Each op carries an
 * `op` discriminator; destructive ops are identified by the UI / the SQL
 * emitter.
 */
export function diff_schema(old_json: string, new_json: string): string;

/**
 * Diff two JSON-serialised `Schema`s and render the migration as SQL DDL for
 * the given dialect (`postgres` / `mysql` / `sqlite` / `mssql`). Destructive
 * statements are annotated with a leading `-- [destructive]` comment.
 */
export function diff_sql(old_json: string, new_json: string, dialect: string): string;

/**
 * Emit SQL DDL from a JSON-serialised `Schema`.
 *
 * TypeScript usage:
 * ```ts
 * const ddl = wasm.emit_sql(JSON.stringify(schema), "postgres");
 * ```
 */
export function emit_sql(schema_json: string, dialect: string): string;

/**
 * Emit SQL DDL from a JSON-serialised `Schema`, returning both the SQL and
 * any conversion warnings as a JSON object `{ sql: string, warnings: Warning[] }`.
 */
export function emit_sql_with_warnings(schema_json: string, dialect: string): string;

/**
 * Pretty-print SQL.
 *
 * TypeScript usage:
 * ```ts
 * const pretty = wasm.format_sql(sql, 2, false);
 * ```
 */
export function format_sql(input: string, indent: number, uppercase: boolean): string;

/**
 * Find relationships the schema implies but does not declare, returning a
 * JSON array of `RelationCandidate`s, most confident first. See
 * [`analyze::relate`].
 *
 * TypeScript usage:
 * ```ts
 * const candidates: RelationCandidate[] = JSON.parse(wasm.infer_relations(schemaJson));
 * ```
 */
export function infer_relations(schema_json: string): string;

export function init_panic_hook(): void;

/**
 * Compute an ER-diagram layout (positioned nodes + FK edges) from a
 * JSON-serialised `Schema`, returning a JSON `LayoutResult` for the renderer.
 */
export function layout(schema_json: string): string;

/**
 * Compute an ER-diagram layout with an explicit orientation
 * (`"vertical"` — default — or `"horizontal"`).
 */
export function layout_dir(schema_json: string, direction: string): string;

/**
 * Compute an ER-diagram layout with the full option set, as JSON
 * (`{"direction":"vertical","showComments":false}`). Unknown or missing keys
 * take their defaults, so a caller can send only what it cares about.
 */
export function layout_opts(schema_json: string, options_json: string): string;

/**
 * Return metadata for every built-in lint rule as a JSON array of `RuleMeta`,
 * so the UI can render a settings panel (title, description, default severity,
 * configurable options) without hard-coding the rule list.
 */
export function lint_rule_catalog(): string;

/**
 * Lint a JSON-serialised `Schema` against a JSON-serialised `LintConfig`,
 * returning a JSON array of `Finding`s (sorted errors-first). Pass an empty
 * config string (`"{}"`) to run every rule at its built-in default.
 *
 * TypeScript usage:
 * ```ts
 * const findings: Finding[] = JSON.parse(wasm.lint_schema(schemaJson, configJson));
 * ```
 */
export function lint_schema(schema_json: string, config_json: string): string;

/**
 * Handle one MCP (Model Context Protocol) JSON-RPC message — or a batch —
 * and return the response JSON, or `undefined` when nothing must be sent
 * back (notifications and client responses). Stateless; see [`mcp`].
 *
 * This is the whole server for the Streamable HTTP transport: the Cloudflare
 * Worker passes each POST body straight through.
 *
 * TypeScript usage:
 * ```ts
 * const reply: string | undefined = wasm.mcp_handle(body);
 * ```
 */
export function mcp_handle(message_json: string): string | undefined;

/**
 * Parse → emit in one call (normalises / pretty-prints DDL).
 */
export function normalise_sql(input: string, dialect: string): string;

/**
 * Parse a SQL DDL string and return a JSON-serialised `Schema`.
 *
 * TypeScript usage:
 * ```ts
 * const schema: Schema = JSON.parse(wasm.parse_sql(sql, "postgres"));
 * ```
 */
export function parse_sql(input: string, dialect: string): string;

export type InitInput = RequestInfo | URL | Response | BufferSource | WebAssembly.Module;

export interface InitOutput {
    readonly memory: WebAssembly.Memory;
    readonly ai_review_chunks: (a: number, b: number, c: number, d: number, e: number, f: number, g: number) => void;
    readonly ai_review_merge: (a: number, b: number, c: number) => void;
    readonly ai_review_parse: (a: number, b: number, c: number, d: number, e: number, f: number, g: number) => void;
    readonly declare_references: (a: number, b: number, c: number, d: number, e: number) => void;
    readonly default_lint_config: (a: number) => void;
    readonly diff_schema: (a: number, b: number, c: number, d: number, e: number) => void;
    readonly diff_sql: (a: number, b: number, c: number, d: number, e: number, f: number, g: number) => void;
    readonly emit_sql: (a: number, b: number, c: number, d: number, e: number) => void;
    readonly emit_sql_with_warnings: (a: number, b: number, c: number, d: number, e: number) => void;
    readonly format_sql: (a: number, b: number, c: number, d: number, e: number) => void;
    readonly infer_relations: (a: number, b: number, c: number) => void;
    readonly init_panic_hook: () => void;
    readonly layout: (a: number, b: number, c: number) => void;
    readonly layout_dir: (a: number, b: number, c: number, d: number, e: number) => void;
    readonly layout_opts: (a: number, b: number, c: number, d: number, e: number) => void;
    readonly lint_rule_catalog: (a: number) => void;
    readonly lint_schema: (a: number, b: number, c: number, d: number, e: number) => void;
    readonly mcp_handle: (a: number, b: number, c: number) => void;
    readonly normalise_sql: (a: number, b: number, c: number, d: number, e: number) => void;
    readonly parse_sql: (a: number, b: number, c: number, d: number, e: number) => void;
    readonly __wbindgen_export: (a: number, b: number, c: number) => void;
    readonly __wbindgen_export2: (a: number, b: number) => number;
    readonly __wbindgen_export3: (a: number, b: number, c: number, d: number) => number;
    readonly __wbindgen_add_to_stack_pointer: (a: number) => number;
    readonly __wbindgen_start: () => void;
}

export type SyncInitInput = BufferSource | WebAssembly.Module;

/**
 * Instantiates the given `module`, which can either be bytes or
 * a precompiled `WebAssembly.Module`.
 *
 * @param {{ module: SyncInitInput }} module - Passing `SyncInitInput` directly is deprecated.
 *
 * @returns {InitOutput}
 */
export function initSync(module: { module: SyncInitInput } | SyncInitInput): InitOutput;

/**
 * If `module_or_path` is {RequestInfo} or {URL}, makes a request and
 * for everything else, calls `WebAssembly.instantiate` directly.
 *
 * @param {{ module_or_path: InitInput | Promise<InitInput> }} module_or_path - Passing `InitInput` directly is deprecated.
 *
 * @returns {Promise<InitOutput>}
 */
export default function __wbg_init (module_or_path?: { module_or_path: InitInput | Promise<InitInput> } | InitInput | Promise<InitInput>): Promise<InitOutput>;
