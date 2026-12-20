//! The MCP tool registry: definitions (`tools/list`) and dispatch
//! (`tools/call`).
//!
//! Descriptions are written for the calling model, not for people: they say
//! when to reach for the tool and which dialect ids are valid, because that is
//! all the model knows about a tool before calling it.

use serde_json::{json, Map, Value};

use super::{handlers, knowledge_tool};

/// Largest accepted string argument, in bytes. A schema bigger than this is
/// rejected with a tool error rather than parsed: it bounds the work one call
/// can demand of a shared (remote) server.
pub const MAX_INPUT_BYTES: usize = 1_000_000;

/// Canonical input dialect ids (aliases are also accepted, see `list_dialects`).
pub(super) const INPUT_DIALECTS: &[&str] =
    &["postgres", "mysql", "sqlite", "mssql", "dbml", "tabula"];

/// SQL dialects a migration script can be generated for.
pub(super) const MIGRATION_DIALECTS: &[&str] = &["postgres", "mysql", "sqlite", "mssql"];

/// Every target `convert_schema` can emit.
pub(super) const OUTPUT_TARGETS: &[&str] = &[
    "postgres",
    "mysql",
    "sqlite",
    "mssql",
    "dbml",
    "tabula",
    "atlas",
    "json-schema",
    "markdown",
    "yaml",
    "typescript",
    "go",
    "python",
    "rust",
    "php",
    "ruby",
    "moonbit",
    "csharp",
    "java",
    "kotlin",
    "swift",
    "dart",
    "elixir",
    "scala",
    "cpp",
    "protobuf",
    "graphql",
    "prisma",
    "openapi",
];

/// What a successful tool call produced.
pub(super) enum ToolOutput {
    /// Plain text (formatted SQL); no structured content.
    Text(String),
    /// A JSON object, sent as `structuredContent` and, for clients that only
    /// read `content`, serialised into a text block as the spec recommends.
    Json(Value),
}

impl ToolOutput {
    /// Render as an MCP `CallToolResult`.
    pub(super) fn into_result(self) -> Value {
        match self {
            ToolOutput::Text(text) => json!({
                "content": [{ "type": "text", "text": text }],
                "isError": false,
            }),
            ToolOutput::Json(value) => {
                let text =
                    serde_json::to_string_pretty(&value).unwrap_or_else(|_| value.to_string());
                json!({
                    "content": [{ "type": "text", "text": text }],
                    "structuredContent": value,
                    "isError": false,
                })
            }
        }
    }
}

/// Run tool `name`. `None` means no such tool; `Some(Err)` is a tool error.
pub(super) fn call(name: &str, args: &Map<String, Value>) -> Option<Result<ToolOutput, String>> {
    let result = match name {
        "list_dialects" => Ok(handlers::list_dialects()),
        "parse_schema" => handlers::parse_schema(args),
        "convert_schema" => handlers::convert_schema(args),
        "lint_schema" => handlers::lint_schema(args),
        "list_lint_rules" => handlers::list_lint_rules(),
        "diff_schemas" => handlers::diff_schemas(args),
        "review_digest" => handlers::review_digest(args),
        "infer_relations" => handlers::infer_relations(args),
        "format_sql" => handlers::format_sql(args),
        "get_review_knowledge" => knowledge_tool::get_review_knowledge(args),
        _ => return None,
    };
    Some(result)
}

/// The `tools/list` payload.
pub fn tool_definitions() -> Vec<Value> {
    vec![
        list_dialects_definition(),
        parse_schema_definition(),
        convert_schema_definition(),
        lint_schema_definition(),
        list_lint_rules_definition(),
        diff_definition(),
        review_digest_definition(),
        infer_relations_definition(),
        format_sql_definition(),
        knowledge_tool::definition(),
    ]
}

fn list_dialects_definition() -> Value {
    tool(
        "list_dialects",
        "List dialects",
        "List the dialect ids every other tool accepts: input dialects (what `dialect` / \
         `from` may be), output targets for convert_schema, and the SQL dialects a \
         migration can be generated for. Call this first if unsure which id to pass.",
        object(json!({}), &[]),
    )
}

fn parse_schema_definition() -> Value {
    tool(
        "parse_schema",
        "Parse schema",
        "Parse schema text (SQL DDL, DBML or Tabula DSL) and describe it. The default \
         `summary` format lists every table with its columns (native type, nullability, \
         default), primary key, foreign keys, indexes and checks, plus enums and parser \
         warnings — use it to understand a schema before answering questions about it. \
         `ir` returns db-tabula's full intermediate representation (much larger).",
        object(
            json!({
                "input": input_prop("The schema text."),
                "dialect": dialect_prop(INPUT_DIALECTS, "Dialect of `input`."),
                "format": {
                    "type": "string", "enum": ["summary", "ir"], "default": "summary",
                    "description": "summary (compact, default) or ir (full IR JSON)."
                }
            }),
            &["input", "dialect"],
        ),
    )
}

fn convert_schema_definition() -> Value {
    tool(
        "convert_schema",
        "Convert schema",
        "Convert a schema from one dialect to another through db-tabula's lossless IR: \
         between PostgreSQL, MySQL, SQLite and SQL Server DDL, DBML, Tabula DSL, Atlas HCL, \
         docs formats (markdown, yaml, json-schema, openapi) and model code (typescript, \
         go, python, rust, java, prisma, graphql, protobuf, …). Returns the converted text \
         and warnings for anything the target cannot represent exactly (e.g. UUID → \
         CHAR(36) on MySQL). Relay those warnings to the user.",
        object(
            json!({
                "input": input_prop("The schema text to convert."),
                "from": dialect_prop(INPUT_DIALECTS, "Dialect of `input`."),
                "to": dialect_prop(OUTPUT_TARGETS, "Target dialect or format.")
            }),
            &["input", "from", "to"],
        ),
    )
}

fn lint_schema_definition() -> Value {
    tool(
        "lint_schema",
        "Lint schema",
        "Check a schema against db-tabula's design rules (naming conventions, missing \
         primary keys, unindexed foreign keys, risky types, …) and return findings sorted \
         errors-first, each with rule id, table/column and a fix hint. Deterministic — \
         prefer it over eyeballing the DDL. See list_lint_rules for rule ids.",
        object(
            json!({
                "input": input_prop("The schema text."),
                "dialect": dialect_prop(INPUT_DIALECTS, "Dialect of `input`."),
                "config": {
                    "type": "object",
                    "description": "Optional lint config: {\"rules\": {\"<rule-id>\": \
                        {\"enabled\": bool, \"severity\": \"error\"|\"warning\"|\"info\", \
                        \"options\": {...}}}}. Omitted rules use their defaults."
                }
            }),
            &["input", "dialect"],
        ),
    )
}

fn list_lint_rules_definition() -> Value {
    tool(
        "list_lint_rules",
        "List lint rules",
        "List every built-in lint rule: id, title, description, default severity, whether \
         it is on by default, and its configurable options. Use it to build a `config` \
         for lint_schema or to explain a finding's rule.",
        object(json!({}), &[]),
    )
}

fn review_digest_definition() -> Value {
    tool(
        "review_digest",
        "Schema review digest",
        "Prepare a schema for a design review by you, the calling model: returns a compact \
         line-oriented digest of the schema (roughly a quarter of the tokens of the DDL), \
         a legend for its notation, and the deterministic lint findings. Review the digest \
         for semantic problems the rules cannot see (modelling, normalisation, naming \
         consistency, missing relationships) and do not repeat the lint findings. Next, call \
         get_review_knowledge for db-tabula's review rules and cite their IDs.",
        object(
            json!({
                "input": input_prop("The schema text."),
                "dialect": dialect_prop(INPUT_DIALECTS, "Dialect of `input`.")
            }),
            &["input", "dialect"],
        ),
    )
}

fn infer_relations_definition() -> Value {
    tool(
        "infer_relations",
        "Infer relations",
        "Find relationships the schema implies but never declares as foreign keys (e.g. \
         `orders.customer_id` with no FK to `customers.id`), from column names, types and \
         keys. Each candidate has a confidence (high/medium/low), a 0–1 score and the \
         evidence. Candidates, not facts: confirm before declaring them.",
        object(
            json!({
                "input": input_prop("The schema text."),
                "dialect": dialect_prop(INPUT_DIALECTS, "Dialect of `input`.")
            }),
            &["input", "dialect"],
        ),
    )
}

fn format_sql_definition() -> Value {
    tool(
        "format_sql",
        "Format SQL",
        "Pretty-print SQL text (any statements, any dialect). Purely textual — it never \
         parses, so it also works on SQL no parser accepts. Returns the formatted SQL.",
        object(
            json!({
                "input": input_prop("The SQL to format."),
                "indent": {
                    "type": "integer", "minimum": 0, "maximum": 16, "default": 2,
                    "description": "Indent width in spaces."
                },
                "uppercase": {
                    "type": "boolean", "default": false,
                    "description": "Upper-case SQL keywords."
                }
            }),
            &["input"],
        ),
    )
}

fn diff_definition() -> Value {
    tool(
        "diff_schemas",
        "Diff schemas",
        "Compare two versions of a schema (current → desired) and generate the migration: a \
         list of operations (create/drop table, add/drop/alter column, indexes, foreign keys, \
         checks, enums), the migration SQL, and the destructive changes (drops, narrowing type \
         changes, NOT NULL tightening) that can lose data — always point those out to the \
         user. Column renames are reported as drop + add.",
        object(
            json!({
                "from_input": input_prop("The current schema text."),
                "to_input": input_prop("The desired schema text."),
                "dialect": dialect_prop(INPUT_DIALECTS, "Dialect of both inputs (of `from_input` when `to_dialect` is set)."),
                "to_dialect": dialect_prop(INPUT_DIALECTS, "Dialect of `to_input`, when it differs from `dialect`."),
                "target_dialect": dialect_prop(
                    MIGRATION_DIALECTS,
                    "SQL dialect to write the migration in. Defaults to `dialect` when that is a SQL dialect; required for dbml/tabula inputs."
                )
            }),
            &["from_input", "to_input", "dialect"],
        ),
    )
}

pub(super) fn tool(name: &str, title: &str, description: &str, input_schema: Value) -> Value {
    json!({
        "name": name,
        "title": title,
        "description": description,
        "inputSchema": input_schema,
        "annotations": {
            "title": title,
            "readOnlyHint": true,
            "destructiveHint": false,
            "idempotentHint": true,
            "openWorldHint": false,
        },
    })
}

pub(super) fn object(properties: Value, required: &[&str]) -> Value {
    json!({
        "type": "object",
        "properties": properties,
        "required": required,
        "additionalProperties": false,
    })
}

fn input_prop(description: &str) -> Value {
    json!({
        "type": "string",
        "description": format!("{description} At most {MAX_INPUT_BYTES} bytes."),
    })
}

fn dialect_prop(ids: &[&str], description: &str) -> Value {
    json!({ "type": "string", "enum": ids, "description": description })
}

// ─── Argument access ───────────────────────────────────────────────────────

/// A required string argument, size-checked.
pub(super) fn req_str<'a>(args: &'a Map<String, Value>, key: &str) -> Result<&'a str, String> {
    opt_str(args, key)?.ok_or_else(|| format!("Missing required argument `{key}` (a string)."))
}

/// An optional string argument, size-checked.
pub(super) fn opt_str<'a>(
    args: &'a Map<String, Value>,
    key: &str,
) -> Result<Option<&'a str>, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) if s.len() > MAX_INPUT_BYTES => Err(format!(
            "Argument `{key}` is {} bytes; the limit is {MAX_INPUT_BYTES}. Split the schema \
             or send only the relevant tables.",
            s.len()
        )),
        Some(Value::String(s)) => Ok(Some(s.as_str())),
        Some(_) => Err(format!("Argument `{key}` must be a string.")),
    }
}

/// An optional boolean argument.
pub(super) fn opt_bool(args: &Map<String, Value>, key: &str) -> Result<Option<bool>, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(b)) => Ok(Some(*b)),
        Some(_) => Err(format!("Argument `{key}` must be a boolean.")),
    }
}

/// An optional non-negative integer argument no larger than `max`.
pub(super) fn opt_uint(
    args: &Map<String, Value>,
    key: &str,
    max: u64,
) -> Result<Option<u64>, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => match v.as_u64() {
            Some(n) if n <= max => Ok(Some(n)),
            _ => Err(format!(
                "Argument `{key}` must be an integer from 0 to {max}."
            )),
        },
    }
}
