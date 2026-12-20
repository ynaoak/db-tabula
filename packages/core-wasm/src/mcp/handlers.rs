//! Tool implementations. Each takes the call's `arguments` object and calls
//! the core directly (Rust functions, not the WASM wrappers); an `Err` string
//! becomes an `isError` tool result the calling model can read.

use serde_json::{json, Map, Value};

use super::summary::{describe_op, summarize};
use super::tools::{
    opt_bool, opt_str, opt_uint, req_str, ToolOutput, INPUT_DIALECTS, MIGRATION_DIALECTS,
    OUTPUT_TARGETS,
};
use crate::ir::{Schema, Severity};
use crate::{ai_review, analyze, diff, emitters, lint, parsers, sqlfmt};

type Args = Map<String, Value>;
type ToolResult = Result<ToolOutput, String>;

/// Legend for the `review_digest` notation (see docs/ai-review-schema.md).
pub(super) const DIGEST_LEGEND: &str = "T <table> \"comment\" starts a table; indented lines are \
columns: <name> <type> [flags] [>table.column]. Flags: PK primary key, AI auto-increment, \
NN not null, UQ unique, DEF=<default>. '>t.c' is a declared foreign key, '~>t.c' an \
unenforced (soft) reference. Indented PK(..)/UQ(..)/IDX(..) lines are composite or \
non-unique keys. '~T <table>' is a table shown by name only. 'E <enum>: a|b|c' lists enum \
values ('|…' = truncated). 'L <rule> <table>.<column>' is an issue the linter already reported.";

/// Normalise a dialect argument and check it against `allowed`, accepting the
/// aliases the parsers and emitters know.
fn dialect(args: &Args, key: &str, allowed: &[&str]) -> Result<Option<String>, String> {
    let Some(raw) = opt_str(args, key)? else {
        return Ok(None);
    };
    let id = canonical_dialect(&raw.trim().to_ascii_lowercase());
    if allowed.contains(&id.as_str()) {
        Ok(Some(id))
    } else {
        Err(format!(
            "Unsupported value `{raw}` for `{key}`. Valid ids: {}.",
            allowed.join(", ")
        ))
    }
}

pub(super) fn req_dialect(args: &Args, key: &str, allowed: &[&str]) -> Result<String, String> {
    dialect(args, key, allowed)?.ok_or_else(|| {
        format!(
            "Missing required argument `{key}` (one of: {}).",
            allowed.join(", ")
        )
    })
}

/// Map the documented aliases onto canonical ids.
fn canonical_dialect(id: &str) -> String {
    match id {
        "postgresql" | "pg" => "postgres",
        "sqlserver" => "mssql",
        "tbl" => "tabula",
        "atlas-hcl" | "hcl" => "atlas",
        "jsonschema" => "json-schema",
        "md" => "markdown",
        "yml" => "yaml",
        "ts" => "typescript",
        "golang" => "go",
        "py" => "python",
        "rs" => "rust",
        "rb" => "ruby",
        "mbt" => "moonbit",
        "cs" | "c#" => "csharp",
        "kt" => "kotlin",
        "ex" => "elixir",
        "c++" => "cpp",
        "proto" => "protobuf",
        "gql" => "graphql",
        other => other,
    }
    .to_string()
}

/// Parse `args[key]` as `dialect`.
pub(super) fn parse(args: &Args, key: &str, dialect: &str) -> Result<Schema, String> {
    let input = req_str(args, key)?;
    parsers::dispatch(input, dialect)
        .map_err(|e| format!("Could not parse `{key}` as {dialect}: {e}"))
}

fn to_json<T: serde::Serialize>(value: &T) -> Result<Value, String> {
    serde_json::to_value(value).map_err(|e| format!("Internal serialisation error: {e}"))
}

/// `list_dialects`.
pub(super) fn list_dialects() -> ToolOutput {
    ToolOutput::Json(json!({
        "inputDialects": INPUT_DIALECTS,
        "outputTargets": OUTPUT_TARGETS,
        "migrationDialects": MIGRATION_DIALECTS,
        "aliases": {
            "postgres": ["postgresql", "pg"],
            "mssql": ["sqlserver"],
            "tabula": ["tbl"],
            "atlas": ["atlas-hcl", "hcl"],
        },
        "notes": "dbml is DBML (dbdiagram.io); tabula is db-tabula's own schema DSL; atlas is \
                  Atlas HCL (atlasgo.io). Output targets other than SQL/DBML/Tabula/Atlas \
                  are one-way (documentation or model code).",
    }))
}

/// `parse_schema`.
pub(super) fn parse_schema(args: &Args) -> ToolResult {
    let from = req_dialect(args, "dialect", INPUT_DIALECTS)?;
    let format = opt_str(args, "format")?.unwrap_or("summary");
    let schema = parse(args, "input", &from)?;
    match format {
        "summary" => Ok(ToolOutput::Json(to_json(&summarize(&schema))?)),
        "ir" => Ok(ToolOutput::Json(json!({ "schema": to_json(&schema)? }))),
        other => Err(format!(
            "Unsupported value `{other}` for `format` (summary or ir)."
        )),
    }
}

/// `convert_schema`.
pub(super) fn convert_schema(args: &Args) -> ToolResult {
    let from = req_dialect(args, "from", INPUT_DIALECTS)?;
    let to = req_dialect(args, "to", OUTPUT_TARGETS)?;
    let schema = parse(args, "input", &from)?;
    let (output, warnings) = emitters::dispatch_with_warnings(&schema, &to)?;
    Ok(ToolOutput::Json(json!({
        "from": from,
        "to": to,
        "output": output,
        "parseWarnings": schema.warnings,
        "conversionWarnings": warnings,
    })))
}

fn lint_config(args: &Args) -> Result<lint::LintConfig, String> {
    match args.get("config") {
        None | Some(Value::Null) => Ok(lint::LintConfig::default()),
        Some(v @ Value::Object(_)) => serde_json::from_value(v.clone())
            .map_err(|e| format!("Invalid lint `config`: {e}. See list_lint_rules.")),
        Some(_) => Err("Argument `config` must be an object.".into()),
    }
}

fn severity_counts(findings: &[lint::Finding]) -> Value {
    let count = |s: Severity| findings.iter().filter(|f| f.severity == s).count();
    json!({
        "error": count(Severity::Error),
        "warning": count(Severity::Warning),
        "info": count(Severity::Info),
    })
}

/// `lint_schema`.
pub(super) fn lint_schema(args: &Args) -> ToolResult {
    let from = req_dialect(args, "dialect", INPUT_DIALECTS)?;
    let config = lint_config(args)?;
    let schema = parse(args, "input", &from)?;
    let findings = lint::lint(&schema, &config);
    Ok(ToolOutput::Json(json!({
        "counts": severity_counts(&findings),
        "findings": findings,
    })))
}

/// `list_lint_rules`.
pub(super) fn list_lint_rules() -> ToolResult {
    Ok(ToolOutput::Json(
        json!({ "rules": to_json(&lint::rule_catalog())? }),
    ))
}

/// `diff_schemas`.
pub(super) fn diff_schemas(args: &Args) -> ToolResult {
    let from_dialect = req_dialect(args, "dialect", INPUT_DIALECTS)?;
    let to_dialect = dialect(args, "to_dialect", INPUT_DIALECTS)?.unwrap_or(from_dialect.clone());
    let target = match dialect(args, "target_dialect", MIGRATION_DIALECTS)? {
        Some(t) => t,
        None if MIGRATION_DIALECTS.contains(&from_dialect.as_str()) => from_dialect.clone(),
        None => {
            return Err(format!(
                "`target_dialect` is required when the input is {from_dialect} (one of: {}).",
                MIGRATION_DIALECTS.join(", ")
            ))
        }
    };
    let old = parse(args, "from_input", &from_dialect)?;
    let new = parse(args, "to_input", &to_dialect)?;
    let result = diff::diff(&old, &new);
    let sql = diff::emit::emit(&result, &target)?;
    let ops: Vec<Value> = result
        .ops
        .iter()
        .map(|op| json!({ "change": describe_op(op), "destructive": op.is_destructive() }))
        .collect();
    let destructive: Vec<String> = result
        .ops
        .iter()
        .filter(|op| op.is_destructive())
        .map(describe_op)
        .collect();
    Ok(ToolOutput::Json(json!({
        "targetDialect": target,
        "changeCount": ops.len(),
        "hasDestructiveChanges": !destructive.is_empty(),
        "destructiveChanges": destructive,
        "changes": ops,
        "migrationSql": sql,
    })))
}

/// What the next step after `review_digest` is, for the calling model.
const REVIEW_NEXT_STEP: &str = "Call get_review_knowledge (no arguments for the rule index, \
or `topics` / `rule_ids` / `query`) to check the digest against db-tabula's normalization, \
indexing, scaling, fault-tolerance, data-integrity and anti-pattern rules, and cite rule IDs in your findings.";

/// The review digest text and the lint findings it echoes.
pub(super) fn digest_parts(schema: &Schema) -> (String, Vec<lint::Finding>) {
    let findings = lint::lint(schema, &lint::LintConfig::default());
    let digest = ai_review::render(&ai_review::build_digest(schema, &findings, None));
    (digest, findings)
}

/// `review_digest`.
pub(super) fn review_digest(args: &Args) -> ToolResult {
    let from = req_dialect(args, "dialect", INPUT_DIALECTS)?;
    let schema = parse(args, "input", &from)?;
    let (digest, findings) = digest_parts(&schema);
    Ok(ToolOutput::Json(json!({
        "tableCount": schema.tables.len(),
        "estimatedTokens": ai_review::estimate_tokens(&digest),
        "legend": DIGEST_LEGEND,
        "digest": digest,
        "lintCounts": severity_counts(&findings),
        "lintFindings": findings,
        "nextStep": REVIEW_NEXT_STEP,
    })))
}

/// `infer_relations`.
pub(super) fn infer_relations(args: &Args) -> ToolResult {
    let from = req_dialect(args, "dialect", INPUT_DIALECTS)?;
    let schema = parse(args, "input", &from)?;
    let candidates = analyze::infer_relations(&schema);
    Ok(ToolOutput::Json(json!({
        "count": candidates.len(),
        "candidates": to_json(&candidates)?,
    })))
}

/// `format_sql`.
pub(super) fn format_sql(args: &Args) -> ToolResult {
    let input = req_str(args, "input")?;
    let indent = opt_uint(args, "indent", 16)?.unwrap_or(2);
    let uppercase = opt_bool(args, "uppercase")?.unwrap_or(false);
    // `opt_uint` capped the value at 16, so the conversion cannot fail.
    let indent = u8::try_from(indent).unwrap_or(2);
    Ok(ToolOutput::Text(sqlfmt::pretty(input, indent, uppercase)))
}
