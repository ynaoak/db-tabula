// CanonicalType is a recursive tagged enum; serde_wasm_bindgen struggles with
// the deep trait-bound chains it generates. We serialize to/from JSON strings
// instead — cheap at Phase 1 scale, easy to optimise later.

pub mod ai_review;
pub mod analyze;
pub mod diff;
pub mod docs;
pub mod emitters;
pub mod ir;
pub mod layout;
pub mod lint;
pub mod mcp;
pub mod parsers;
pub mod seed;
pub mod sqlfmt;

pub use ir::*;

use wasm_bindgen::prelude::*;

#[wasm_bindgen(start)]
fn init_panic_hook() {
    #[cfg(feature = "console_error_panic_hook")]
    console_error_panic_hook::set_once();
}

/// Parse a SQL DDL string and return a JSON-serialised `Schema`.
///
/// TypeScript usage:
/// ```ts
/// const schema: Schema = JSON.parse(wasm.parse_sql(sql, "postgres"));
/// ```
#[wasm_bindgen]
pub fn parse_sql(input: &str, dialect: &str) -> Result<String, JsValue> {
    let schema = parsers::dispatch(input, dialect).map_err(|e| JsValue::from_str(&e))?;
    serde_json::to_string(&schema).map_err(|e| JsValue::from_str(&e.to_string()))
}

/// Pretty-print SQL.
///
/// TypeScript usage:
/// ```ts
/// const pretty = wasm.format_sql(sql, 2, false);
/// ```
#[wasm_bindgen]
pub fn format_sql(input: &str, indent: u8, uppercase: bool) -> String {
    sqlfmt::pretty(input, indent, uppercase)
}

/// Emit SQL DDL from a JSON-serialised `Schema`.
///
/// TypeScript usage:
/// ```ts
/// const ddl = wasm.emit_sql(JSON.stringify(schema), "postgres");
/// ```
#[wasm_bindgen]
pub fn emit_sql(schema_json: &str, dialect: &str) -> Result<String, JsValue> {
    let schema: ir::Schema =
        serde_json::from_str(schema_json).map_err(|e| JsValue::from_str(&e.to_string()))?;
    emitters::dispatch(&schema, dialect).map_err(|e| JsValue::from_str(&e))
}

/// Parse → emit in one call (normalises / pretty-prints DDL).
#[wasm_bindgen]
pub fn normalise_sql(input: &str, dialect: &str) -> Result<String, JsValue> {
    let schema = parsers::dispatch(input, dialect).map_err(|e| JsValue::from_str(&e))?;
    emitters::dispatch(&schema, dialect).map_err(|e| JsValue::from_str(&e))
}

/// Emit SQL DDL from a JSON-serialised `Schema`, returning both the SQL and
/// any conversion warnings as a JSON object `{ sql: string, warnings: Warning[] }`.
#[wasm_bindgen]
pub fn emit_sql_with_warnings(schema_json: &str, dialect: &str) -> Result<String, JsValue> {
    let schema: ir::Schema =
        serde_json::from_str(schema_json).map_err(|e| JsValue::from_str(&e.to_string()))?;
    let (sql, warnings) =
        emitters::dispatch_with_warnings(&schema, dialect).map_err(|e| JsValue::from_str(&e))?;
    let result = serde_json::json!({ "sql": sql, "warnings": warnings });
    serde_json::to_string(&result).map_err(|e| JsValue::from_str(&e.to_string()))
}

/// Compute an ER-diagram layout (positioned nodes + FK edges) from a
/// JSON-serialised `Schema`, returning a JSON `LayoutResult` for the renderer.
#[wasm_bindgen]
pub fn layout(schema_json: &str) -> Result<String, JsValue> {
    let schema: ir::Schema =
        serde_json::from_str(schema_json).map_err(|e| JsValue::from_str(&e.to_string()))?;
    let result = layout::layout(&schema);
    serde_json::to_string(&result).map_err(|e| JsValue::from_str(&e.to_string()))
}

/// Diff two JSON-serialised `Schema`s (`old` → `new`), returning a JSON
/// `SchemaDiff` (`{ ops: DiffOp[] }`) for the UI diff view. Each op carries an
/// `op` discriminator; destructive ops are identified by the UI / the SQL
/// emitter.
#[wasm_bindgen]
pub fn diff_schema(old_json: &str, new_json: &str) -> Result<String, JsValue> {
    let old: ir::Schema =
        serde_json::from_str(old_json).map_err(|e| JsValue::from_str(&e.to_string()))?;
    let new: ir::Schema =
        serde_json::from_str(new_json).map_err(|e| JsValue::from_str(&e.to_string()))?;
    let result = diff::diff(&old, &new);
    serde_json::to_string(&result).map_err(|e| JsValue::from_str(&e.to_string()))
}

/// Diff two JSON-serialised `Schema`s and render the migration as SQL DDL for
/// the given dialect (`postgres` / `mysql` / `sqlite` / `mssql`). Destructive
/// statements are annotated with a leading `-- [destructive]` comment.
#[wasm_bindgen]
pub fn diff_sql(old_json: &str, new_json: &str, dialect: &str) -> Result<String, JsValue> {
    let old: ir::Schema =
        serde_json::from_str(old_json).map_err(|e| JsValue::from_str(&e.to_string()))?;
    let new: ir::Schema =
        serde_json::from_str(new_json).map_err(|e| JsValue::from_str(&e.to_string()))?;
    let result = diff::diff(&old, &new);
    diff::emit::emit(&result, dialect).map_err(|e| JsValue::from_str(&e))
}

/// Compute an ER-diagram layout with an explicit orientation
/// (`"vertical"` — default — or `"horizontal"`).
#[wasm_bindgen]
pub fn layout_dir(schema_json: &str, direction: &str) -> Result<String, JsValue> {
    let schema: ir::Schema =
        serde_json::from_str(schema_json).map_err(|e| JsValue::from_str(&e.to_string()))?;
    let dir = layout::LayoutDirection::from_label(direction);
    let result = layout::layout_with(&schema, dir);
    serde_json::to_string(&result).map_err(|e| JsValue::from_str(&e.to_string()))
}

/// Compute an ER-diagram layout with the full option set, as JSON
/// (`{"direction":"vertical","showComments":false}`). Unknown or missing keys
/// take their defaults, so a caller can send only what it cares about.
#[wasm_bindgen]
pub fn layout_opts(schema_json: &str, options_json: &str) -> Result<String, JsValue> {
    let schema: ir::Schema =
        serde_json::from_str(schema_json).map_err(|e| JsValue::from_str(&e.to_string()))?;
    let options: layout::LayoutOptions =
        serde_json::from_str(options_json).map_err(|e| JsValue::from_str(&e.to_string()))?;
    let result = layout::layout_opts(&schema, options);
    serde_json::to_string(&result).map_err(|e| JsValue::from_str(&e.to_string()))
}

/// Lint a JSON-serialised `Schema` against a JSON-serialised `LintConfig`,
/// returning a JSON array of `Finding`s (sorted errors-first). Pass an empty
/// config string (`"{}"`) to run every rule at its built-in default.
///
/// TypeScript usage:
/// ```ts
/// const findings: Finding[] = JSON.parse(wasm.lint_schema(schemaJson, configJson));
/// ```
#[wasm_bindgen]
pub fn lint_schema(schema_json: &str, config_json: &str) -> Result<String, JsValue> {
    let schema: ir::Schema =
        serde_json::from_str(schema_json).map_err(|e| JsValue::from_str(&e.to_string()))?;
    let config: lint::LintConfig = if config_json.trim().is_empty() {
        lint::LintConfig::default()
    } else {
        serde_json::from_str(config_json).map_err(|e| JsValue::from_str(&e.to_string()))?
    };
    let findings = lint::lint(&schema, &config);
    serde_json::to_string(&findings).map_err(|e| JsValue::from_str(&e.to_string()))
}

/// Find relationships the schema implies but does not declare, returning a
/// JSON array of `RelationCandidate`s, most confident first. See
/// [`analyze::relate`].
///
/// TypeScript usage:
/// ```ts
/// const candidates: RelationCandidate[] = JSON.parse(wasm.infer_relations(schemaJson));
/// ```
#[wasm_bindgen]
pub fn infer_relations(schema_json: &str) -> Result<String, JsValue> {
    let schema: ir::Schema =
        serde_json::from_str(schema_json).map_err(|e| JsValue::from_str(&e.to_string()))?;
    serde_json::to_string(&analyze::infer_relations(&schema))
        .map_err(|e| JsValue::from_str(&e.to_string()))
}

/// The migration that makes every unenforced reference in a schema a real
/// foreign key on `dialect` (`postgres`, `mysql`, `mssql`, `sqlite`) — see
/// [`analyze::declare`]. Returns `{ references, sql }`; `sql` is `null` for
/// SQLite, which cannot add a constraint to an existing table.
///
/// TypeScript usage:
/// ```ts
/// const { references, sql }: DeclaredReferences =
///   JSON.parse(wasm.declare_references(schemaJson, "postgres"));
/// ```
#[wasm_bindgen]
pub fn declare_references(schema_json: &str, dialect: &str) -> Result<String, JsValue> {
    let schema: ir::Schema =
        serde_json::from_str(schema_json).map_err(|e| JsValue::from_str(&e.to_string()))?;
    let references = analyze::declare::soft_references(&schema);
    let sql =
        analyze::declare::ddl(&schema, &references, dialect).map_err(|e| JsValue::from_str(&e))?;
    serde_json::to_string(&serde_json::json!({ "references": references, "sql": sql }))
        .map_err(|e| JsValue::from_str(&e.to_string()))
}

/// Return the "recommended" default [`lint::LintConfig`] as JSON — the preset a
/// new project starts from. Rules carry their default enabled flag, severity
/// and option values.
#[wasm_bindgen]
pub fn default_lint_config() -> Result<String, JsValue> {
    serde_json::to_string(&lint::default_config()).map_err(|e| JsValue::from_str(&e.to_string()))
}

/// Return metadata for every built-in lint rule as a JSON array of `RuleMeta`,
/// so the UI can render a settings panel (title, description, default severity,
/// configurable options) without hard-coding the rule list.
#[wasm_bindgen]
pub fn lint_rule_catalog() -> Result<String, JsValue> {
    serde_json::to_string(&lint::rule_catalog()).map_err(|e| JsValue::from_str(&e.to_string()))
}

fn parse_findings(findings_json: &str) -> Result<Vec<lint::Finding>, JsValue> {
    if findings_json.trim().is_empty() {
        return Ok(Vec::new());
    }
    serde_json::from_str(findings_json).map_err(|e| JsValue::from_str(&e.to_string()))
}

/// Split a schema into AI-review chunks. Takes a JSON `Schema`, a JSON array
/// of lint `Finding`s and JSON `{ maxTokens?, locale? }` options (an empty
/// string means defaults); returns a JSON array of `ReviewChunk`s, each with
/// ready-to-send `system` and `prompt` text. See [`ai_review`].
///
/// TypeScript usage:
/// ```ts
/// const chunks: ReviewChunk[] = JSON.parse(wasm.ai_review_chunks(schemaJson, findingsJson, "{}"));
/// ```
#[wasm_bindgen]
pub fn ai_review_chunks(
    schema_json: &str,
    findings_json: &str,
    options_json: &str,
) -> Result<String, JsValue> {
    let schema: ir::Schema =
        serde_json::from_str(schema_json).map_err(|e| JsValue::from_str(&e.to_string()))?;
    let findings = parse_findings(findings_json)?;
    let options: ai_review::ReviewOptions = if options_json.trim().is_empty() {
        ai_review::ReviewOptions::default()
    } else {
        serde_json::from_str(options_json).map_err(|e| JsValue::from_str(&e.to_string()))?
    };
    let chunks = ai_review::review_chunks(&schema, &findings, &options);
    serde_json::to_string(&chunks).map_err(|e| JsValue::from_str(&e.to_string()))
}

/// Validate a model's raw answer for one chunk. Returns JSON
/// `{ findings, dropped, rawFallback }` (an `AiReviewParseResult`).
#[wasm_bindgen]
pub fn ai_review_parse(
    raw: &str,
    schema_json: &str,
    findings_json: &str,
) -> Result<String, JsValue> {
    let schema: ir::Schema =
        serde_json::from_str(schema_json).map_err(|e| JsValue::from_str(&e.to_string()))?;
    let findings = parse_findings(findings_json)?;
    let result = ai_review::parse_response(raw, &schema, &findings);
    serde_json::to_string(&result).map_err(|e| JsValue::from_str(&e.to_string()))
}

/// Merge per-chunk parse results (a JSON array of `AiReviewParseResult`) into
/// one: duplicates removed, capped at 20 findings.
#[wasm_bindgen]
pub fn ai_review_merge(results_json: &str) -> Result<String, JsValue> {
    let results: Vec<ai_review::ParseResult> =
        serde_json::from_str(results_json).map_err(|e| JsValue::from_str(&e.to_string()))?;
    serde_json::to_string(&ai_review::merge_results(results))
        .map_err(|e| JsValue::from_str(&e.to_string()))
}

/// Handle one MCP (Model Context Protocol) JSON-RPC message — or a batch —
/// and return the response JSON, or `undefined` when nothing must be sent
/// back (notifications and client responses). Stateless; see [`mcp`].
///
/// This is the whole server for the Streamable HTTP transport: the Cloudflare
/// Worker passes each POST body straight through.
///
/// TypeScript usage:
/// ```ts
/// const reply: string | undefined = wasm.mcp_handle(body);
/// ```
#[wasm_bindgen]
pub fn mcp_handle(message_json: &str) -> Option<String> {
    mcp::handle_message(message_json)
}
