use super::parse::*;
use super::testkit::*;
use crate::ir::{Schema, Severity};

fn fixture() -> Schema {
    schema(vec![
        with_id(
            "orders",
            vec![col("customer_id", int()), col("customer_name", text(None))],
        ),
        with_id("customers", vec![col("name", text(None))]),
    ])
}

fn run(raw: &str) -> ParseResult {
    parse_response(raw, &fixture(), &[])
}

const ONE: &str = r#"{"findings":[{"cat":"normalization","sev":"warning","table":"orders","column":"customer_name","msg":"duplicates customers","fix":"use customer_id"}]}"#;

#[test]
fn plain_json() {
    let r = run(ONE);
    assert!(!r.raw_fallback);
    assert_eq!(r.findings.len(), 1);
    let f = &r.findings[0];
    assert_eq!(f.rule, "ai/normalization");
    assert_eq!(f.severity, Severity::Warning);
    assert_eq!(f.table.as_deref(), Some("orders"));
    assert_eq!(f.column.as_deref(), Some("customer_name"));
    assert_eq!(f.hint.as_deref(), Some("use customer_id"));
    assert_eq!(f.source, "ai");
    assert_eq!(f.category(), AiCategory::Normalization);
}

#[test]
fn fenced_json_think_prefix_and_trailing_prose() {
    let raw = format!("<think>\nlet me see {{\"x\":1}}\n</think>\nHere you go:\n```json\n{ONE}\n```\nHope this helps!");
    let r = run(&raw);
    assert_eq!(r.findings.len(), 1);
    assert!(!r.raw_fallback);
    // trailing prose with braces must not matter either
    assert_eq!(run(&format!("{ONE} (see {{note}})")).findings.len(), 1);
}

#[test]
fn top_level_array() {
    let r = run(r#"Result: [{"cat":"type","sev":"info","table":"orders","msg":"m"}]"#);
    assert_eq!(r.findings.len(), 1);
    assert_eq!(r.findings[0].rule, "ai/type");
    assert_eq!(r.findings[0].column, None);
}

#[test]
fn normalises_cat_and_sev() {
    let r = run(
        r#"{"findings":[{"cat":"weird","sev":"error","table":"orders","msg":"a"},
                        {"cat":"Naming","sev":"critical","table":"customers","msg":"b"}]}"#,
    );
    assert_eq!(r.findings[0].rule, "ai/other");
    assert_eq!(r.findings[0].severity, Severity::Info);
    assert_eq!(r.findings[1].rule, "ai/naming");
    assert_eq!(r.findings[1].severity, Severity::Info);
}

#[test]
fn drops_missing_msg_unknown_table_unknown_column() {
    let r = run(r#"{"findings":[
          {"cat":"type","sev":"info","table":"orders"},
          {"cat":"type","sev":"info","table":"orders","msg":"  "},
          {"cat":"type","sev":"info","table":"ghosts","msg":"x"},
          {"cat":"type","sev":"info","table":"orders","column":"nope","msg":"x"},
          {"cat":"type","sev":"info","msg":"no table"},
          "junk",
          {"cat":"type","sev":"info","table":"orders","column":"customer_id","msg":"ok"}]}"#);
    assert_eq!(r.findings.len(), 1);
    assert_eq!(r.dropped, 6);
}

#[test]
fn canonicalises_names_case_insensitively() {
    let r = run(
        r#"{"findings":[{"cat":"type","sev":"info","table":"ORDERS","column":"Customer_ID","msg":"x"}]}"#,
    );
    assert_eq!(r.findings[0].table.as_deref(), Some("orders"));
    assert_eq!(r.findings[0].column.as_deref(), Some("customer_id"));
}

#[test]
fn removes_duplicates_first_wins() {
    let r = run(r#"{"findings":[
          {"cat":"type","sev":"info","table":"orders","column":"customer_id","msg":"first"},
          {"cat":"type","sev":"warning","table":"Orders","column":"CUSTOMER_ID","msg":"second"},
          {"cat":"index","sev":"info","table":"orders","column":"customer_id","msg":"other cat"}]}"#);
    assert_eq!(r.findings.len(), 2);
    assert_eq!(r.findings[0].message, "first");
    assert_eq!(r.dropped, 1);
}

#[test]
fn removes_lint_overlap_via_mapping() {
    let lint = [
        finding("foreign-key-index", Some("orders"), Some("customer_id")),
        finding("table-no-primary-key", Some("customers"), None),
        finding("some-unmapped-rule", Some("orders"), Some("customer_name")),
    ];
    let raw = r#"{"findings":[
      {"cat":"index","sev":"info","table":"orders","column":"customer_id","msg":"overlap"},
      {"cat":"relationship","sev":"info","table":"orders","column":"customer_id","msg":"kept: other category"},
      {"cat":"constraint","sev":"info","table":"customers","msg":"overlap, table level"},
      {"cat":"type","sev":"info","table":"orders","column":"customer_name","msg":"kept: unmapped rule"}]}"#;
    let r = parse_response(raw, &fixture(), &lint);
    let msgs: Vec<_> = r.findings.iter().map(|f| f.message.as_str()).collect();
    assert_eq!(msgs, ["kept: other category", "kept: unmapped rule"]);
    assert_eq!(r.dropped, 2);
}

#[test]
fn caps_at_twenty_and_truncates_text() {
    let items: Vec<String> = (0..25)
        .map(|i| {
            format!(r#"{{"cat":"other","sev":"info","table":"orders","column":"id","msg":"m{i}"}}"#)
        })
        .collect();
    // identical keys would dedupe; vary the category/column space instead
    let cats = [
        "naming",
        "normalization",
        "relationship",
        "type",
        "index",
        "constraint",
        "other",
    ];
    let cols = ["id", "customer_id", "customer_name"];
    let mut v = Vec::new();
    for t in ["orders", "customers"] {
        for c in cats {
            for col in cols {
                if t == "customers" && col != "id" {
                    continue;
                }
                v.push(format!(
                    r#"{{"cat":"{c}","sev":"info","table":"{t}","column":"{col}","msg":"{}"}}"#,
                    "é".repeat(200)
                ));
            }
        }
    }
    assert!(v.len() > 20 && items.len() == 25);
    let r = run(&format!(r#"{{"findings":[{}]}}"#, v.join(",")));
    assert_eq!(r.findings.len(), FINDINGS_MAX);
    assert_eq!(r.dropped, v.len() - FINDINGS_MAX);
    assert_eq!(r.findings[0].message.chars().count(), TEXT_MAX);
}

#[test]
fn truncated_output_keeps_complete_entries() {
    let raw = r#"{"findings":[{"cat":"type","sev":"info","table":"orders","msg":"one"},{"cat":"type","sev":"info","table":"customers","msg":"two"},{"cat":"type","sev":"info","tab"#;
    let r = run(raw);
    assert!(!r.raw_fallback);
    assert_eq!(r.findings.len(), 2);
}

#[test]
fn garbage_falls_back_to_raw() {
    for raw in [
        "",
        "I think the schema looks fine.",
        "{not json",
        "[1, 2]",
        "{\"other\":1}",
    ] {
        let r = run(raw);
        assert!(r.raw_fallback, "{raw:?}");
        assert!(r.findings.is_empty());
    }
    // an explicit empty answer is a valid result, not a fallback
    let ok = run(r#"{"findings":[]}"#);
    assert!(!ok.raw_fallback);
}

#[test]
fn merge_dedupes_caps_and_flags_fallback() {
    let a = run(ONE);
    let b = run(ONE);
    let bad = run("nope");
    let m = merge_results(vec![a.clone(), b, bad.clone()]);
    assert_eq!(m.findings.len(), 1);
    assert_eq!(m.dropped, 1);
    assert!(!m.raw_fallback);
    assert!(merge_results(vec![bad.clone(), bad]).raw_fallback);
    assert!(!merge_results(vec![]).raw_fallback);
    let v = serde_json::to_value(&a).expect("serialise");
    assert_eq!(v["rawFallback"], false);
    assert_eq!(v["findings"][0]["source"], "ai");
}
