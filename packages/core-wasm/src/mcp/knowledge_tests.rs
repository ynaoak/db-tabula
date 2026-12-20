//! Resources, prompts and `get_review_knowledge`. Written to pass with either
//! the real knowledge files or placeholder ones, so no rule counts or rule
//! texts are hard-coded.

use serde_json::{json, Value};

use super::knowledge;
use super::knowledge_tool::QUERY_MAX_SECTIONS;
use super::tests::{call, rpc};

const TOPICS: [&str; 8] = [
    "normalization",
    "indexing",
    "scaling",
    "fault-tolerance",
    "data-integrity",
    "dialect-notes",
    "anti-patterns",
    "review-checklist",
];

const DDL: &str = "CREATE TABLE customers (id BIGINT PRIMARY KEY, email TEXT);\n\
                   CREATE TABLE orders (id BIGINT PRIMARY KEY, customer_id BIGINT NOT NULL);";

fn request(method: &str, params: Value) -> Value {
    rpc(json!({ "jsonrpc": "2.0", "id": 11, "method": method, "params": params }))
}

#[test]
fn initialize_declares_resources_and_prompts() {
    let reply = request("initialize", json!({ "protocolVersion": "2025-06-18" }));
    let caps = &reply["result"]["capabilities"];
    assert!(caps["resources"].is_object() && caps["prompts"].is_object());
}

#[test]
fn resources_list_has_one_markdown_resource_per_topic() {
    let reply = request("resources/list", json!({}));
    let resources = reply["result"]["resources"].as_array().expect("resources");
    assert_eq!(resources.len(), TOPICS.len());
    for (r, topic) in resources.iter().zip(TOPICS) {
        assert_eq!(r["uri"], format!("db-tabula://knowledge/{topic}"));
        assert_eq!(r["mimeType"], "text/markdown");
        assert!(r["name"].as_str().is_some_and(|n| !n.is_empty()));
        assert!(r["title"].as_str().is_some_and(|t| !t.is_empty()));
    }
}

#[test]
fn resources_read_returns_the_file() {
    let reply = request(
        "resources/read",
        json!({ "uri": "db-tabula://knowledge/indexing" }),
    );
    let content = &reply["result"]["contents"][0];
    assert_eq!(content["uri"], "db-tabula://knowledge/indexing");
    assert_eq!(content["mimeType"], "text/markdown");
    let doc = knowledge::by_topic("indexing").expect("indexing doc");
    assert_eq!(content["text"], doc.markdown);
}

#[test]
fn resources_read_unknown_uri_is_not_found() {
    for uri in ["db-tabula://knowledge/nope", "file:///etc/passwd"] {
        let reply = request("resources/read", json!({ "uri": uri }));
        assert_eq!(reply["error"]["code"], -32002, "for {uri}");
    }
    let reply = request("resources/read", json!({}));
    assert_eq!(reply["error"]["code"], -32602);
}

#[test]
fn prompts_list_describes_review_prompt() {
    let reply = request("prompts/list", json!({}));
    let prompt = &reply["result"]["prompts"][0];
    assert_eq!(prompt["name"], "review_schema_design");
    let args = prompt["arguments"].as_array().expect("arguments");
    let required: Vec<&str> = args
        .iter()
        .filter(|a| a["required"] == true)
        .filter_map(|a| a["name"].as_str())
        .collect();
    assert_eq!(required, ["schema", "dialect"]);
}

#[test]
fn prompts_get_embeds_digest_and_checklist() {
    let reply = request(
        "prompts/get",
        json!({ "name": "review_schema_design",
                "arguments": { "schema": DDL, "dialect": "postgres", "focus": "indexing" } }),
    );
    let messages = reply["result"]["messages"].as_array().expect("messages");
    let all: String = messages
        .iter()
        .filter_map(|m| m["content"]["text"].as_str())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(messages.iter().all(|m| m["role"] == "user"));
    assert!(all.contains("T orders"), "digest missing");
    assert!(all.contains("db-tabula://knowledge/review-checklist"));
    assert!(all.contains("db-tabula://knowledge/indexing"));
    assert!(all.contains("rule ID"));
}

#[test]
fn prompts_get_rejects_bad_input() {
    let cases = [
        json!({ "name": "nope", "arguments": {} }),
        json!({ "name": "review_schema_design", "arguments": { "dialect": "postgres" } }),
        json!({ "name": "review_schema_design",
                "arguments": { "schema": DDL, "dialect": "postgres", "focus": "vibes" } }),
        json!({ "name": "review_schema_design",
                "arguments": { "schema": "CREATE TABLE (", "dialect": "postgres" } }),
    ];
    for params in cases {
        let reply = request("prompts/get", params.clone());
        assert_eq!(reply["error"]["code"], -32602, "for {params}");
    }
}

fn knowledge_call(args: Value) -> Value {
    let r = call("get_review_knowledge", args);
    assert_eq!(r["isError"], false, "{r}");
    r["structuredContent"].clone()
}

#[test]
fn no_arguments_returns_the_index() {
    let s = knowledge_call(json!({}));
    let topics = s["index"]["topics"].as_array().expect("topics");
    assert_eq!(topics.len(), TOPICS.len());
    let listed: usize = topics
        .iter()
        .map(|t| t["rules"].as_array().map_or(0, Vec::len))
        .sum();
    assert_eq!(listed, knowledge::all_rules().len());
}

#[test]
fn topics_return_whole_documents() {
    let s = knowledge_call(json!({ "topics": ["Scaling", "nope"] }));
    let doc = &s["documents"]["found"][0];
    assert_eq!(doc["topic"], "scaling");
    assert_eq!(
        doc["content"],
        knowledge::by_topic("scaling").expect("doc").markdown
    );
    assert_eq!(s["documents"]["unknownTopics"], json!(["nope"]));
}

#[test]
fn rule_ids_return_sections_case_insensitively() {
    let s = knowledge_call(json!({ "rule_ids": ["zz-999"] }));
    assert_eq!(s["rules"]["notFound"], json!(["zz-999"]));
    if let Some(rule) = knowledge::all_rules().first() {
        let s = knowledge_call(json!({ "rule_ids": [rule.id.to_lowercase()] }));
        let found = &s["rules"]["found"][0];
        assert_eq!(found["id"], rule.id);
        assert!(found["text"]
            .as_str()
            .is_some_and(|t| t.starts_with("### ")));
    }
}

#[test]
fn query_searches_sections_with_a_cap() {
    let s = knowledge_call(json!({ "query": "no-such-phrase-xyzzy" }));
    assert_eq!(s["search"]["totalMatches"], 0);
    if let Some(rule) = knowledge::all_rules().first() {
        let s = knowledge_call(json!({ "query": rule.id.to_lowercase() }));
        assert!(s["search"]["totalMatches"].as_u64().unwrap_or(0) >= 1);
    }
    // A one-letter query matches nearly everything: the cap must hold.
    let s = knowledge_call(json!({ "query": "e" }));
    let shown = s["search"]["matches"].as_array().map_or(0, Vec::len);
    assert!(shown <= QUERY_MAX_SECTIONS);
}

#[test]
fn bad_arguments_are_tool_errors() {
    for args in [json!({ "topics": "scaling" }), json!({ "rule_ids": [1] })] {
        assert_eq!(call("get_review_knowledge", args)["isError"], true);
    }
}

#[test]
fn prompts_get_accepts_anti_patterns_focus() {
    let reply = request(
        "prompts/get",
        json!({ "name": "review_schema_design",
                "arguments": { "schema": DDL, "dialect": "postgres", "focus": "anti-patterns" } }),
    );
    let text: String = reply["result"]["messages"]
        .as_array()
        .expect("messages")
        .iter()
        .filter_map(|m| m["content"]["text"].as_str())
        .collect();
    assert!(text.contains("db-tabula://knowledge/anti-patterns"));
}
