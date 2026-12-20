//! Protocol-level tests: JSON-RPC framing, lifecycle and error mapping.

use serde_json::{json, Value};

use super::*;

/// Send `msg` and parse the reply; panics when there is none.
pub(super) fn rpc(msg: Value) -> Value {
    let out = handle_message(&msg.to_string()).expect("a request gets a response");
    serde_json::from_str(&out).expect("responses are valid JSON")
}

/// `tools/call` with `name` and `arguments`, returning the `result`.
pub(super) fn call(name: &str, arguments: Value) -> Value {
    let reply = rpc(json!({
        "jsonrpc": "2.0", "id": 7, "method": "tools/call",
        "params": { "name": name, "arguments": arguments }
    }));
    assert!(
        reply.get("error").is_none(),
        "unexpected protocol error: {reply}"
    );
    reply["result"].clone()
}

#[test]
fn initialize_echoes_a_supported_version() {
    for version in SUPPORTED_PROTOCOL_VERSIONS {
        let reply = rpc(json!({
            "jsonrpc": "2.0", "id": 1, "method": "initialize",
            "params": { "protocolVersion": version, "capabilities": {},
                        "clientInfo": { "name": "t", "version": "0" } }
        }));
        assert_eq!(reply["id"], 1);
        assert_eq!(reply["result"]["protocolVersion"], *version);
        assert_eq!(reply["result"]["serverInfo"]["name"], "db-tabula");
        assert_eq!(reply["result"]["serverInfo"]["version"], SERVER_VERSION);
        assert!(reply["result"]["capabilities"]["tools"].is_object());
    }
}

#[test]
fn initialize_offers_latest_for_an_unknown_version() {
    let reply = rpc(json!({
        "jsonrpc": "2.0", "id": "a", "method": "initialize",
        "params": { "protocolVersion": "1999-01-01", "capabilities": {} }
    }));
    assert_eq!(reply["id"], "a");
    assert_eq!(reply["result"]["protocolVersion"], LATEST_PROTOCOL_VERSION);
}

#[test]
fn initialize_without_version_is_invalid_params() {
    let reply = rpc(json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {} }));
    assert_eq!(reply["error"]["code"], -32602);
}

#[test]
fn notifications_get_no_response() {
    let n = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
    assert_eq!(handle_message(&n.to_string()), None);
    let unknown = json!({ "jsonrpc": "2.0", "method": "notifications/whatever" });
    assert_eq!(handle_message(&unknown.to_string()), None);
}

#[test]
fn client_responses_are_ignored() {
    let r = json!({ "jsonrpc": "2.0", "id": 3, "result": {} });
    assert_eq!(handle_message(&r.to_string()), None);
}

#[test]
fn ping_returns_empty_result() {
    let reply = rpc(json!({ "jsonrpc": "2.0", "id": 9, "method": "ping" }));
    assert_eq!(reply["result"], json!({}));
}

#[test]
fn tools_list_has_annotated_tools() {
    let reply = rpc(json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }));
    let tools = reply["result"]["tools"].as_array().expect("tools array");
    assert!(tools.len() >= 9);
    for t in tools {
        assert!(t["name"].is_string() && t["description"].is_string());
        assert_eq!(t["inputSchema"]["type"], "object");
        assert_eq!(t["annotations"]["readOnlyHint"], true);
        assert_eq!(t["annotations"]["openWorldHint"], false);
    }
    let names: Vec<&str> = tools.iter().filter_map(|t| t["name"].as_str()).collect();
    for want in [
        "parse_schema",
        "convert_schema",
        "diff_schemas",
        "lint_schema",
        "format_sql",
    ] {
        assert!(names.contains(&want), "missing {want}");
    }
}

#[test]
fn unknown_method_is_method_not_found() {
    let reply = rpc(json!({ "jsonrpc": "2.0", "id": 4, "method": "sampling/createMessage" }));
    assert_eq!(reply["id"], 4);
    assert_eq!(reply["error"]["code"], -32601);
}

#[test]
fn malformed_json_is_parse_error() {
    let out = handle_message("{ not json").expect("reply");
    let reply: Value = serde_json::from_str(&out).expect("json");
    assert_eq!(reply["error"]["code"], -32700);
    assert_eq!(reply["id"], Value::Null);
}

#[test]
fn structurally_invalid_messages_are_invalid_request() {
    for bad in [
        json!(42),
        json!({ "id": 1, "method": "ping" }),
        json!({ "jsonrpc": "1.0", "id": 1, "method": "ping" }),
        json!({ "jsonrpc": "2.0", "id": {}, "method": "ping" }),
        json!({ "jsonrpc": "2.0", "id": 1 }),
        json!([]),
    ] {
        let reply = rpc(bad.clone());
        assert_eq!(reply["error"]["code"], -32600, "for {bad}");
    }
}

#[test]
fn non_object_params_are_invalid_params() {
    let reply = rpc(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": [1] }));
    assert_eq!(reply["error"]["code"], -32602);
}

#[test]
fn unknown_tool_is_a_protocol_error() {
    let reply = rpc(json!({
        "jsonrpc": "2.0", "id": 5, "method": "tools/call",
        "params": { "name": "drop_database", "arguments": {} }
    }));
    assert_eq!(reply["error"]["code"], -32602);
}

#[test]
fn tool_failure_is_an_is_error_result() {
    let result = call(
        "parse_schema",
        json!({ "input": "CREATE TABLE (", "dialect": "postgres" }),
    );
    assert_eq!(result["isError"], true);
    assert!(result["content"][0]["text"]
        .as_str()
        .is_some_and(|t| t.contains("Could not parse")));
}

#[test]
fn missing_and_ill_typed_arguments_are_tool_errors() {
    let missing = call("parse_schema", json!({ "dialect": "postgres" }));
    assert_eq!(missing["isError"], true);
    let wrong = call("parse_schema", json!({ "input": 1, "dialect": "postgres" }));
    assert_eq!(wrong["isError"], true);
    let bad_dialect = call("parse_schema", json!({ "input": "x", "dialect": "oracle" }));
    assert_eq!(bad_dialect["isError"], true);
}

#[test]
fn oversized_input_is_rejected() {
    let big = "-".repeat(MAX_INPUT_BYTES + 1);
    let result = call("format_sql", json!({ "input": big }));
    assert_eq!(result["isError"], true);
    assert!(result["content"][0]["text"]
        .as_str()
        .is_some_and(|t| t.contains("limit")));
}

#[test]
fn batches_answer_requests_only() {
    let batch = json!([
        { "jsonrpc": "2.0", "id": 1, "method": "ping" },
        { "jsonrpc": "2.0", "method": "notifications/initialized" },
        { "jsonrpc": "2.0", "id": 2, "method": "nope" }
    ]);
    let reply = rpc(batch);
    let items = reply.as_array().expect("batch reply");
    assert_eq!(items.len(), 2);
    assert_eq!(items[0]["id"], 1);
    assert_eq!(items[1]["error"]["code"], -32601);

    let only_notes = json!([{ "jsonrpc": "2.0", "method": "notifications/initialized" }]);
    assert_eq!(handle_message(&only_notes.to_string()), None);
}
