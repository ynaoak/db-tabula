//! MCP resources (the knowledge store) and prompts (`review_schema_design`).

use serde_json::{json, Map, Value};

use super::handlers::{digest_parts, parse, req_dialect, DIGEST_LEGEND};
use super::knowledge::{self, MIME_TYPE};
use super::knowledge_tool::index;
use super::tools::INPUT_DIALECTS;

/// A JSON-RPC error as `(code, message)`.
pub(super) type RpcError = (i64, String);

const INVALID_PARAMS: i64 = -32602;
/// "Resource not found" (MCP `server/resources`, Error Handling).
const RESOURCE_NOT_FOUND: i64 = -32002;

/// The one prompt this server offers.
const REVIEW_PROMPT: &str = "review_schema_design";

/// Review perspectives `focus` may name (besides `all`).
const FOCUS_TOPICS: &[&str] = &[
    "normalization",
    "indexing",
    "scaling",
    "fault-tolerance",
    "anti-patterns",
];

/// `resources/list`: one resource per knowledge document.
pub(super) fn resources_list() -> Value {
    let resources: Vec<Value> = knowledge::documents()
        .map(|d| {
            json!({
                "uri": d.uri(),
                "name": d.meta("topic").unwrap_or_else(|| d.topic.to_string()),
                "title": d.title(),
                "description": d.summary(),
                "mimeType": MIME_TYPE,
            })
        })
        .collect();
    json!({ "resources": resources })
}

/// `resources/read`.
pub(super) fn resources_read(params: &Map<String, Value>) -> Result<Value, RpcError> {
    let Some(uri) = params.get("uri").and_then(Value::as_str) else {
        return Err((INVALID_PARAMS, "resources/read requires a uri".into()));
    };
    let doc = knowledge::by_uri(uri)
        .ok_or_else(|| (RESOURCE_NOT_FOUND, format!("Resource not found: {uri}")))?;
    Ok(json!({
        "contents": [{ "uri": doc.uri(), "mimeType": MIME_TYPE, "text": doc.markdown }],
    }))
}

/// `prompts/list`.
pub(super) fn prompts_list() -> Value {
    json!({ "prompts": [{
        "name": REVIEW_PROMPT,
        "title": "Review schema design",
        "description": "Review a database schema for normalization, indexing, scaling, \
                        fault-tolerance and anti-pattern problems against db-tabula's rule set, \
                        citing rule IDs.",
        "arguments": [
            { "name": "schema", "description": "The schema text (SQL DDL, DBML or Tabula DSL).", "required": true },
            { "name": "dialect", "description": format!("Dialect of `schema`: {}.", INPUT_DIALECTS.join(", ")), "required": true },
            { "name": "focus", "description": "normalization, indexing, scaling, fault-tolerance, anti-patterns or all (default).", "required": false }
        ],
    }]})
}

/// `prompts/get`.
pub(super) fn prompts_get(params: &Map<String, Value>) -> Result<Value, RpcError> {
    let name = params.get("name").and_then(Value::as_str).unwrap_or("");
    if name != REVIEW_PROMPT {
        return Err((INVALID_PARAMS, format!("Unknown prompt: {name}")));
    }
    let empty = Map::new();
    let args = match params.get("arguments") {
        None | Some(Value::Null) => &empty,
        Some(Value::Object(a)) => a,
        Some(_) => return Err((INVALID_PARAMS, "arguments must be an object".into())),
    };
    let invalid = |e: String| (INVALID_PARAMS, e);
    let dialect = req_dialect(args, "dialect", INPUT_DIALECTS).map_err(invalid)?;
    let focus = focus(args).map_err(invalid)?;
    let schema = parse(args, "schema", &dialect).map_err(invalid)?;
    let (digest, findings) = digest_parts(&schema);
    let lint_lines: Vec<String> = findings
        .iter()
        .map(|f| {
            let at = [f.table.as_deref(), f.column.as_deref()]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(".");
            format!("- [{:?}] {} {at}: {}", f.severity, f.rule, f.message)
        })
        .collect();
    let mut messages = vec![
        user_text(instructions(&focus)),
        user_text(format!(
            "## Schema digest ({dialect}, {} tables)\n\nNotation: {DIGEST_LEGEND}\n\n```\n{digest}\n```\n\n\
             ## Lint findings already reported (do not repeat)\n\n{}",
            schema.tables.len(),
            if lint_lines.is_empty() { "(none)".to_string() } else { lint_lines.join("\n") }
        )),
    ];
    messages.extend(knowledge_messages(&focus));
    Ok(json!({
        "description": format!("Schema design review ({focus})"),
        "messages": messages,
    }))
}

fn focus(args: &Map<String, Value>) -> Result<String, String> {
    let raw = match args.get("focus") {
        None | Some(Value::Null) => return Ok("all".into()),
        Some(Value::String(s)) if s.trim().is_empty() => return Ok("all".into()),
        Some(Value::String(s)) => s.trim().to_ascii_lowercase(),
        Some(_) => return Err("`focus` must be a string.".into()),
    };
    if raw == "all" || FOCUS_TOPICS.contains(&raw.as_str()) {
        Ok(raw)
    } else {
        Err(format!(
            "Unsupported focus `{raw}` (one of: {}, all).",
            FOCUS_TOPICS.join(", ")
        ))
    }
}

fn instructions(focus: &str) -> String {
    let perspectives = if focus == "all" {
        FOCUS_TOPICS.join(", ")
    } else {
        focus.to_string()
    };
    format!(
        "Review the database schema below as an experienced database architect, from these \
         perspectives: {perspectives}. Work through the review checklist, and judge the schema \
         against db-tabula's rules (rule IDs like NORM-001, IDX-001, SCALE-001, FT-001, \
         INT-001, DIA-PG-001, AP-001; the full text of any rule is available through the \
         get_review_knowledge tool or the db-tabula://knowledge/<topic> resources).\n\n\
         Group findings by perspective. For each finding give: the rule ID, severity \
         (error / warning / info), the location (table or table.column), what is wrong and why \
         it matters at scale or under failure, and a concrete fix — DDL where useful. Skip \
         issues already listed as lint findings, and say explicitly when a perspective has no \
         findings. Do not invent tables or columns that are not in the digest."
    )
}

fn knowledge_messages(focus: &str) -> Vec<Value> {
    let mut out = Vec::new();
    if let Some(checklist) = knowledge::by_topic("review-checklist") {
        out.push(user_text(format!(
            "## Review checklist ({})\n\n{}",
            checklist.uri(),
            checklist.markdown
        )));
    }
    if focus == "all" {
        out.push(user_text(format!(
            "## Rule index\n\n```json\n{}\n```",
            serde_json::to_string_pretty(&index()).unwrap_or_default()
        )));
    } else if let Some(doc) = knowledge::by_topic(focus) {
        out.push(user_text(format!(
            "## {} ({})\n\n{}",
            doc.title(),
            doc.uri(),
            doc.markdown
        )));
    }
    out
}

fn user_text(text: String) -> Value {
    json!({ "role": "user", "content": { "type": "text", "text": text } })
}
