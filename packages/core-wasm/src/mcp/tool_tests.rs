//! Per-tool tests against the shared fixtures in `tests/fixtures`.

use serde_json::json;

use super::tests::call;

const PG_FKS: &str = include_str!("../../../../tests/fixtures/postgres/04_foreign_keys.sql");
const PG_UUID: &str = include_str!("../../../../tests/fixtures/postgres/03_uuid_pk.sql");
const DBML_BLOG: &str = include_str!("../../../../tests/fixtures/dbml/16_blog.dbml");

fn ok(result: &serde_json::Value) -> &serde_json::Value {
    assert_eq!(result["isError"], false, "tool failed: {result}");
    &result["structuredContent"]
}

#[test]
fn list_dialects_lists_inputs_and_targets() {
    let r = call("list_dialects", json!({}));
    let s = ok(&r);
    assert!(s["inputDialects"]
        .as_array()
        .is_some_and(|a| a.contains(&json!("dbml"))));
    assert!(s["outputTargets"]
        .as_array()
        .is_some_and(|a| a.contains(&json!("atlas"))));
}

#[test]
fn json_results_mirror_structured_content_as_text() {
    let r = call("list_dialects", json!({}));
    let text = r["content"][0]["text"].as_str().expect("text block");
    let parsed: serde_json::Value = serde_json::from_str(text).expect("text is the JSON");
    assert_eq!(parsed, r["structuredContent"]);
}

#[test]
fn parse_schema_summary_lists_tables_and_keys() {
    let r = call(
        "parse_schema",
        json!({ "input": PG_FKS, "dialect": "postgres" }),
    );
    let s = ok(&r);
    assert_eq!(s["tableCount"], 3);
    let employees = &s["tables"][1];
    assert_eq!(employees["name"], "employees");
    assert_eq!(employees["primaryKey"], json!(["id"]));
    let fks = employees["foreignKeys"].as_array().expect("fks");
    assert!(fks
        .iter()
        .any(|f| f.as_str().is_some_and(|f| f.contains("departments(id)"))));
}

#[test]
fn parse_schema_ir_returns_the_full_schema() {
    let r = call(
        "parse_schema",
        json!({ "input": PG_FKS, "dialect": "pg", "format": "ir" }),
    );
    let s = ok(&r);
    assert!(!s["schema"]["tables"][0]["columns"][0]["canonicalType"].is_null());
    assert_eq!(s["schema"]["tables"].as_array().map(Vec::len), Some(3));
}

#[test]
fn convert_schema_reports_lossy_conversions() {
    let r = call(
        "convert_schema",
        json!({ "input": PG_UUID, "from": "postgres", "to": "mysql" }),
    );
    let s = ok(&r);
    assert!(s["output"]
        .as_str()
        .is_some_and(|o| o.contains("CREATE TABLE")));
    assert!(!s["conversionWarnings"]
        .as_array()
        .expect("warnings")
        .is_empty());
}

#[test]
fn convert_schema_reaches_dbml_and_atlas() {
    for to in ["dbml", "atlas", "typescript"] {
        let r = call(
            "convert_schema",
            json!({ "input": DBML_BLOG, "from": "dbml", "to": to }),
        );
        assert!(
            ok(&r)["output"].as_str().is_some_and(|o| !o.is_empty()),
            "to {to}"
        );
    }
}

#[test]
fn lint_schema_returns_counted_findings() {
    let r = call(
        "lint_schema",
        json!({ "input": PG_FKS, "dialect": "postgres" }),
    );
    let s = ok(&r);
    let findings = s["findings"].as_array().expect("findings");
    let total = ["error", "warning", "info"]
        .iter()
        .map(|k| s["counts"][k].as_u64().unwrap_or(0))
        .sum::<u64>();
    assert_eq!(total as usize, findings.len());
}

#[test]
fn lint_schema_honours_config_and_rejects_bad_config() {
    let rules = call("list_lint_rules", json!({}));
    let ids: Vec<String> = ok(&rules)["rules"]
        .as_array()
        .expect("rules")
        .iter()
        .filter_map(|r| r["id"].as_str().map(str::to_string))
        .collect();
    let off: serde_json::Map<String, serde_json::Value> = ids
        .iter()
        .map(|id| (id.clone(), json!({ "enabled": false })))
        .collect();
    let r = call(
        "lint_schema",
        json!({ "input": PG_FKS, "dialect": "postgres", "config": { "rules": off } }),
    );
    assert_eq!(ok(&r)["findings"], json!([]));

    let bad = call(
        "lint_schema",
        json!({ "input": PG_FKS, "dialect": "postgres", "config": 3 }),
    );
    assert_eq!(bad["isError"], true);
}

#[test]
fn diff_schemas_flags_destructive_changes() {
    let from = "CREATE TABLE users (id INT PRIMARY KEY, email TEXT, legacy TEXT);";
    let to = "CREATE TABLE users (id INT PRIMARY KEY, email TEXT NOT NULL, name TEXT);";
    let r = call(
        "diff_schemas",
        json!({ "from_input": from, "to_input": to, "dialect": "postgres" }),
    );
    let s = ok(&r);
    assert_eq!(s["hasDestructiveChanges"], true);
    assert!(s["destructiveChanges"].as_array().is_some_and(|d| d
        .iter()
        .any(|c| c.as_str().is_some_and(|c| c.contains("legacy")))));
    assert!(s["migrationSql"]
        .as_str()
        .is_some_and(|q| q.contains("ADD COLUMN")));
}

#[test]
fn diff_schemas_needs_a_target_for_dbml() {
    let args = json!({ "from_input": DBML_BLOG, "to_input": DBML_BLOG, "dialect": "dbml" });
    assert_eq!(call("diff_schemas", args)["isError"], true);
    let args = json!({
        "from_input": DBML_BLOG, "to_input": DBML_BLOG, "dialect": "dbml",
        "target_dialect": "mysql"
    });
    let r = call("diff_schemas", args);
    assert_eq!(ok(&r)["changeCount"], 0);
}

#[test]
fn review_digest_is_compact_text_with_legend() {
    let r = call(
        "review_digest",
        json!({ "input": PG_FKS, "dialect": "postgres" }),
    );
    let s = ok(&r);
    let digest = s["digest"].as_str().expect("digest");
    assert!(digest.contains("T employees"));
    assert!(digest.len() < PG_FKS.len());
    assert!(s["legend"].as_str().is_some_and(|l| l.contains("PK")));
}

#[test]
fn infer_relations_finds_undeclared_reference() {
    let ddl = "CREATE TABLE customers (id INT PRIMARY KEY);\n\
               CREATE TABLE orders (id INT PRIMARY KEY, customer_id INT NOT NULL);";
    let r = call(
        "infer_relations",
        json!({ "input": ddl, "dialect": "postgres" }),
    );
    let s = ok(&r);
    let c = &s["candidates"][0];
    assert_eq!(c["fromTable"], "orders");
    assert_eq!(c["toTable"], "customers");
}

#[test]
fn format_sql_returns_plain_text() {
    let r = call(
        "format_sql",
        json!({ "input": "select a,b from t where x=1", "uppercase": true }),
    );
    assert_eq!(r["isError"], false);
    assert!(r.get("structuredContent").is_none());
    let text = r["content"][0]["text"].as_str().expect("text");
    assert!(text.contains("SELECT") && text.contains('\n'));
    let bad = call("format_sql", json!({ "input": "select 1", "indent": 99 }));
    assert_eq!(bad["isError"], true);
}
