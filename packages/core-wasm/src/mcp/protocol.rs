//! JSON-RPC 2.0 framing and the MCP lifecycle methods.
//!
//! Follows MCP 2025-06-18 (`basic/lifecycle`, `server/tools`). JSON-RPC batch
//! arrays were removed in 2025-06-18 but are part of 2025-03-26; because the
//! server is stateless it cannot know which version a given message belongs
//! to, so it accepts batches from anyone — a 2025-06-18 client never sends one.

use serde_json::{json, Map, Value};

use super::{library, tools};
use super::{SERVER_NAME, SERVER_VERSION};

/// Protocol versions this server speaks, newest first.
pub const SUPPORTED_PROTOCOL_VERSIONS: &[&str] = &["2025-06-18", "2025-03-26", "2024-11-05"];

/// The version offered when the client asks for one we do not support.
pub const LATEST_PROTOCOL_VERSION: &str = "2025-06-18";

const PARSE_ERROR: i64 = -32700;
const INVALID_REQUEST: i64 = -32600;
const METHOD_NOT_FOUND: i64 = -32601;
const INVALID_PARAMS: i64 = -32602;

const INSTRUCTIONS: &str = "db-tabula converts, inspects, lints and diffs database schemas. \
Every tool takes the schema text itself (SQL DDL, DBML or Tabula DSL) as an argument — the \
server has no database connections and keeps no state between calls. Call list_dialects for \
the valid dialect ids. For design reviews, use review_digest and get_review_knowledge (also \
available as db-tabula://knowledge/* resources and the review_schema_design prompt).";

/// Handle one incoming JSON-RPC message (or batch) and return the response
/// text, or `None` when nothing must be sent back (a notification, a client
/// response, or a batch made only of those).
///
/// Never panics on bad input: malformed JSON becomes a `-32700` error, a
/// structurally invalid message `-32600`.
pub fn handle_message(input: &str) -> Option<String> {
    let value: Value = match serde_json::from_str(input) {
        Ok(v) => v,
        Err(e) => {
            return Some(error_response(
                Value::Null,
                PARSE_ERROR,
                &format!("Parse error: {e}"),
            ))
        }
    };
    let response = match value {
        Value::Array(items) => handle_batch(items),
        single => handle_value(single),
    }?;
    Some(response.to_string())
}

fn handle_batch(items: Vec<Value>) -> Option<Value> {
    if items.is_empty() {
        return Some(error_value(
            Value::Null,
            INVALID_REQUEST,
            "Invalid Request: empty batch",
        ));
    }
    let responses: Vec<Value> = items.into_iter().filter_map(handle_value).collect();
    if responses.is_empty() {
        None
    } else {
        Some(Value::Array(responses))
    }
}

/// Handle one message object, returning the response value if one is due.
fn handle_value(value: Value) -> Option<Value> {
    let Value::Object(msg) = value else {
        return Some(error_value(
            Value::Null,
            INVALID_REQUEST,
            "Invalid Request: expected a JSON-RPC object",
        ));
    };
    let id = msg.get("id").cloned();
    if let Some(id) = &id {
        if !(id.is_string() || id.is_number()) {
            return Some(error_value(
                Value::Null,
                INVALID_REQUEST,
                "Invalid Request: id must be a string or number",
            ));
        }
    }
    let reply_id = id.clone().unwrap_or(Value::Null);
    if msg.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
        return Some(error_value(
            reply_id,
            INVALID_REQUEST,
            "Invalid Request: jsonrpc must be \"2.0\"",
        ));
    }
    let Some(method) = msg.get("method").and_then(Value::as_str) else {
        // A response to a server→client request. This server never sends
        // requests, so there is nothing to match it against: ignore it.
        if id.is_some() && (msg.contains_key("result") || msg.contains_key("error")) {
            return None;
        }
        return Some(error_value(
            reply_id,
            INVALID_REQUEST,
            "Invalid Request: missing method",
        ));
    };
    // Notifications (no id) never get a response, whatever their method —
    // `notifications/initialized`, `notifications/cancelled`, … are all no-ops
    // for a stateless server.
    let id = id?;
    Some(match dispatch(method, msg.get("params")) {
        Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
        Err((code, message)) => error_value(id, code, &message),
    })
}

type RpcResult = Result<Value, (i64, String)>;

fn dispatch(method: &str, params: Option<&Value>) -> RpcResult {
    let empty = Map::new();
    let params = match params {
        None | Some(Value::Null) => &empty,
        Some(Value::Object(p)) => p,
        Some(_) => return Err((INVALID_PARAMS, "params must be an object".into())),
    };
    match method {
        "initialize" => initialize(params),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({ "tools": tools::tool_definitions() })),
        "tools/call" => call_tool(params),
        "resources/list" => Ok(library::resources_list()),
        "resources/templates/list" => Ok(json!({ "resourceTemplates": [] })),
        "resources/read" => library::resources_read(params),
        "prompts/list" => Ok(library::prompts_list()),
        "prompts/get" => library::prompts_get(params),
        other => Err((METHOD_NOT_FOUND, format!("Method not found: {other}"))),
    }
}

/// `initialize`: echo the client's protocol version when supported, otherwise
/// offer our latest (the client decides whether to continue).
fn initialize(params: &Map<String, Value>) -> RpcResult {
    let Some(requested) = params.get("protocolVersion").and_then(Value::as_str) else {
        return Err((INVALID_PARAMS, "initialize requires protocolVersion".into()));
    };
    let version = SUPPORTED_PROTOCOL_VERSIONS
        .iter()
        .find(|v| **v == requested)
        .copied()
        .unwrap_or(LATEST_PROTOCOL_VERSION);
    Ok(json!({
        "protocolVersion": version,
        "capabilities": {
            "tools": { "listChanged": false },
            "resources": { "subscribe": false, "listChanged": false },
            "prompts": { "listChanged": false },
        },
        "serverInfo": {
            "name": SERVER_NAME,
            "title": "db-tabula schema tools",
            "version": SERVER_VERSION,
        },
        "instructions": INSTRUCTIONS,
    }))
}

/// `tools/call`: an unknown tool or non-object `arguments` is a protocol error
/// (`-32602`, per the spec); everything that goes wrong inside a tool —
/// including a missing or ill-typed argument — is an `isError` result, which
/// the calling model gets to read and correct.
fn call_tool(params: &Map<String, Value>) -> RpcResult {
    let Some(name) = params.get("name").and_then(Value::as_str) else {
        return Err((INVALID_PARAMS, "tools/call requires a tool name".into()));
    };
    let empty = Map::new();
    let args = match params.get("arguments") {
        None | Some(Value::Null) => &empty,
        Some(Value::Object(a)) => a,
        Some(_) => return Err((INVALID_PARAMS, "arguments must be an object".into())),
    };
    match tools::call(name, args) {
        None => Err((INVALID_PARAMS, format!("Unknown tool: {name}"))),
        Some(Ok(output)) => Ok(output.into_result()),
        Some(Err(message)) => Ok(json!({
            "content": [{ "type": "text", "text": message }],
            "isError": true,
        })),
    }
}

fn error_value(id: Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

fn error_response(id: Value, code: i64, message: &str) -> String {
    error_value(id, code, message).to_string()
}
