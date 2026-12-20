use super::chunk::*;
use super::digest::{build_digest, estimate_tokens, render};
use super::testkit::*;
use crate::ir::Schema;
use crate::lint::Finding;

/// Tokens of the digest of `set` (as the chunker measures it).
fn cost(s: &Schema, set: &[usize]) -> u32 {
    cost_with(s, &[], set)
}

fn cost_with(s: &Schema, lint: &[Finding], set: &[usize]) -> u32 {
    estimate_tokens(&render(&build_digest(s, lint, Some(set))))
}

fn opts(max: u32) -> ReviewOptions {
    ReviewOptions {
        max_tokens: max,
        locale: "en".into(),
    }
}

fn six(prefix_fk: bool) -> Schema {
    let mut tables: Vec<_> = (1..=6)
        .map(|i| with_id(&format!("t{i}"), vec![nn("name", text(None))]))
        .collect();
    if prefix_fk {
        // t1-t2, t3-t4, t5-t6 pairs
        for (a, b) in [(0usize, 1usize), (2, 3), (4, 5)] {
            let target = tables[b].name.clone();
            tables[a].columns.push(col("ref_id", int()));
            tables[a]
                .foreign_keys
                .push(fk("ref_id", &target, "id", true));
        }
    }
    schema(tables)
}

fn names(c: &ReviewChunk) -> Vec<&str> {
    c.tables.iter().map(String::as_str).collect()
}

#[test]
fn small_schema_is_one_chunk_with_prompts() {
    let s = six(false);
    let chunks = review_chunks(&s, &[], &opts(2500));
    assert_eq!(chunks.len(), 1);
    assert_eq!(chunks[0].index, 0);
    assert_eq!(chunks[0].tables.len(), 6);
    assert!(chunks[0].system.contains("JSON only"));
    assert!(chunks[0].prompt.starts_with("T t1\n"));
    assert_eq!(chunks[0].est_tokens, estimate_tokens(&chunks[0].prompt));
}

#[test]
fn empty_schema_has_no_chunks() {
    assert!(review_chunks(&Schema::default(), &[], &opts(100)).is_empty());
}

#[test]
fn locale_changes_the_language_line() {
    let s = six(false);
    let ja = review_chunks(
        &s,
        &[],
        &ReviewOptions {
            max_tokens: 2500,
            locale: "ja".into(),
        },
    );
    let en = review_chunks(&s, &[], &opts(2500));
    assert!(ja[0].system.contains("Japanese"));
    assert!(en[0].system.contains("in English"));
}

#[test]
fn packs_subject_areas_first_fit() {
    let mut s = six(false);
    s.subject_areas = vec![
        area("A", &["t1", "t2"]),
        area("B", &["t3", "t4"]),
        area("C", &["t5", "t6"]),
    ];
    let chunks = review_chunks(&s, &[], &opts(cost(&s, &[0, 1, 2, 3])));
    assert_eq!(chunks.len(), 2);
    assert_eq!(names(&chunks[0]), ["t1", "t2", "t3", "t4"]);
    assert_eq!(names(&chunks[1]), ["t5", "t6"]);
}

#[test]
fn areas_keep_unassigned_tables_in_fk_components() {
    let mut s = six(true);
    s.subject_areas = vec![area("A", &["t1"])];
    // t2 (t1's FK target) is claimed by nobody; t1 by A. Everything must appear once.
    let chunks = review_chunks(&s, &[], &opts(cost(&s, &[0, 1]) + 1));
    let mut all: Vec<&str> = chunks.iter().flat_map(names).collect();
    all.sort_unstable();
    assert_eq!(all, ["t1", "t2", "t3", "t4", "t5", "t6"]);
}

#[test]
fn packs_fk_components_when_there_are_no_areas() {
    let s = six(true);
    let chunks = review_chunks(&s, &[], &opts(cost(&s, &[0, 1, 2, 3])));
    assert_eq!(chunks.len(), 2);
    assert_eq!(names(&chunks[0]), ["t1", "t2", "t3", "t4"]);
    assert_eq!(names(&chunks[1]), ["t5", "t6"]);
    assert!(!chunks[0].prompt.contains("~T"));
}

fn chain() -> Schema {
    let mut tables: Vec<_> = (1..=6).map(|i| with_id(&format!("t{i}"), vec![])).collect();
    for i in 0..5 {
        let target = tables[i + 1].name.clone();
        tables[i].columns.push(col("next_id", int()));
        tables[i]
            .foreign_keys
            .push(fk("next_id", &target, "id", true));
    }
    schema(tables)
}

#[test]
fn oversized_component_is_cut_with_context_tables() {
    let s = chain();
    let lint = [
        finding("foreign-key-index", Some("t1"), Some("next_id")),
        finding("foreign-key-index", Some("t5"), Some("next_id")),
        finding("table-no-primary-key", None, None),
    ];
    let chunks = review_chunks(&s, &lint, &opts(cost_with(&s, &lint, &[0, 1])));
    assert_eq!(chunks.len(), 3);
    assert_eq!(names(&chunks[0]), ["t1", "t2"]);
    assert_eq!(names(&chunks[1]), ["t3", "t4"]);
    assert_eq!(names(&chunks[2]), ["t5", "t6"]);
    // t2 points at t3, which is outside chunk 0 → name-only context table.
    assert!(chunks[0].prompt.contains("\n~T t3"));
    assert!(chunks[1].prompt.contains("\n~T t5"));
    assert!(!chunks[2].prompt.contains("~T"));
    // The context table is not reviewed and carries no columns.
    assert!(!chunks[0].prompt.contains("\nT t3"));
}

#[test]
fn known_issues_follow_the_chunk_tables() {
    let s = chain();
    let lint = [
        finding("foreign-key-index", Some("t1"), Some("next_id")),
        finding("foreign-key-index", Some("t5"), Some("next_id")),
        finding("table-no-primary-key", None, None),
    ];
    let chunks = review_chunks(&s, &lint, &opts(cost_with(&s, &lint, &[0, 1])));
    assert!(chunks[0].prompt.contains("L foreign-key-index t1.next_id"));
    assert!(!chunks[0].prompt.contains("t5.next_id"));
    assert!(!chunks[1].prompt.contains("L "));
    assert!(chunks[2].prompt.contains("L foreign-key-index t5.next_id"));
    assert!(chunks
        .iter()
        .all(|c| !c.prompt.contains("L table-no-primary-key")));
}

#[test]
fn unsplit_digest_keeps_every_finding() {
    let s = chain();
    let lint = [finding("table-no-primary-key", None, None)];
    let chunks = review_chunks(&s, &lint, &opts(2500));
    assert!(chunks[0].prompt.ends_with("L table-no-primary-key"));
}

#[test]
fn chunk_serialises_camel_case() {
    let c = review_chunks(&six(false), &[], &opts(2500));
    let v = serde_json::to_value(&c[0]).expect("serialise");
    assert!(v.get("estTokens").is_some());
    let o: ReviewOptions =
        serde_json::from_str(r#"{"maxTokens":10,"locale":"ja"}"#).expect("options");
    assert_eq!((o.max_tokens, o.locale.as_str()), (10, "ja"));
    let d: ReviewOptions = serde_json::from_str("{}").expect("defaults");
    assert_eq!(d.max_tokens, 2500);
}
