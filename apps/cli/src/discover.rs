//! `relations --discover` — references no name reveals, found in the data.
//!
//! Name-based inference cannot see `employees.manager_id → employees.id` or
//! `projects.lead_id → employees.id`: the column names a *role*, not a table.
//! The data can. If every distinct value in `manager_id` exists in
//! `employees.id`, that is an inclusion dependency — the footprint a foreign
//! key leaves whether or not anyone declared it.
//!
//! ## Keeping it cheap and honest
//!
//! Testing every column against every key is quadratic in queries and mostly
//! noise, so the work is staged:
//!
//! 1. **Pool.** Only columns name inference left unresolved, not already in a
//!    declared reference, and — unless `--any-column` — *named like a
//!    reference* (`_id`, `_by`, `_to`, …). Role names keep that shape, and it
//!    keeps `status INT` from "matching" every serial key whose range happens
//!    to cover 1 to 5.
//! 2. **Statistics**, one aggregate query per table: non-null count, distinct
//!    count, and for integer columns the minimum and maximum.
//! 3. **Pruning** without touching the data again: the types must be
//!    compatible, the column cannot have more distinct values than the key,
//!    and an integer column's range must sit inside the key's.
//! 4. **Containment**, one query per surviving pair, capped (`--max-checks`):
//!    how many distinct values have no match.
//!
//! What survives is then *scored*, because containment alone is weak evidence
//! for small integers: three values in 1..3 sit inside every serial key.
//! Few distinct values count against a candidate; a target that is the only
//! one to contain the column counts for it; text and UUID keys, where an
//! accidental match is implausible, count for more than integers.

use std::collections::{HashMap, HashSet};

use core_wasm::analyze::{
    reference_like, type_match, Confidence, Evidence, RelationCandidate, TypeMatch,
};
use core_wasm::ir::{CanonicalType, Schema, Table};

use crate::client::{AnyClient, DbClient};
use crate::model::{Dialect, Value};
use crate::relations::{DataCheck, Finding};

/// Knobs for one discovery run.
#[derive(Debug, Clone, Copy)]
pub struct Options {
    /// Consider every key-typed column, not just reference-like names.
    pub any_column: bool,
    /// Most containment queries to run.
    pub max_checks: usize,
}

/// What a run did, for the summary line.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Report {
    pub columns: usize,
    pub checks: usize,
    /// Pairs that passed pruning but were not checked because of the cap.
    pub skipped: usize,
    pub failed: usize,
}

/// A column as the statistics saw it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ColumnStats {
    pub non_null: u64,
    pub distinct: u64,
    /// Integer columns only.
    pub min: Option<i64>,
    pub max: Option<i64>,
}

/// `(table index, column name)`.
type Col = (usize, String);

/// Find references by containment, skipping columns in `known` (already a
/// candidate by name, or declared).
pub async fn discover(
    client: &AnyClient,
    schema: &Schema,
    known: &HashSet<(String, String)>,
    opts: Options,
) -> (Vec<Finding>, Report) {
    let dialect = client.dialect();
    let keys = keys(schema);
    let pool = pool(schema, known, opts.any_column);
    let mut report = Report {
        columns: pool.len(),
        ..Report::default()
    };
    if pool.is_empty() || keys.is_empty() {
        return (Vec::new(), report);
    }

    // ── Statistics, one query per table ────────────────────────────────────
    let mut wanted: HashMap<usize, Vec<String>> = HashMap::new();
    for (t, c) in pool.iter().chain(&keys) {
        let cols = wanted.entry(*t).or_default();
        if !cols.contains(c) {
            cols.push(c.clone());
        }
    }
    let mut stats: HashMap<Col, ColumnStats> = HashMap::new();
    for (&t, cols) in &wanted {
        let table = &schema.tables[t];
        match client.query(&stats_sql(dialect, table, cols)).await {
            Ok(rows) => {
                if let Some(row) = rows.first() {
                    for (k, c) in cols.iter().enumerate() {
                        let get = |p: &str| row.get(&format!("{p}{k}")).and_then(as_i64);
                        stats.insert(
                            (t, c.clone()),
                            ColumnStats {
                                non_null: get("n").unwrap_or(0).max(0) as u64,
                                distinct: get("d").unwrap_or(0).max(0) as u64,
                                min: get("lo"),
                                max: get("hi"),
                            },
                        );
                    }
                }
            }
            Err(_) => report.failed += 1,
        }
    }

    // ── Prune, then check containment ──────────────────────────────────────
    let mut pairs: Vec<(Col, Col)> = Vec::new();
    for col in &pool {
        for key in &keys {
            if col == key {
                continue;
            }
            let (Some(cs), Some(ks)) = (stats.get(col), stats.get(key)) else {
                continue;
            };
            let (ct, kt) = (column_type(schema, col), column_type(schema, key));
            if plausible(ct, cs, kt, ks) {
                pairs.push((col.clone(), key.clone()));
            }
        }
    }
    report.skipped = pairs.len().saturating_sub(opts.max_checks);
    pairs.truncate(opts.max_checks);

    let mut contained: HashMap<Col, Vec<Col>> = HashMap::new();
    for (col, key) in &pairs {
        report.checks += 1;
        let sql = containment_sql(dialect, schema, col, key);
        match client.query(&sql).await {
            Ok(rows) => {
                let missing = rows
                    .first()
                    .and_then(|r| r.get("missing").or_else(|| r.get("MISSING")))
                    .and_then(as_i64);
                if missing == Some(0) {
                    contained.entry(col.clone()).or_default().push(key.clone());
                }
            }
            Err(_) => report.failed += 1,
        }
    }

    // ── Score ──────────────────────────────────────────────────────────────
    let mut out = Vec::new();
    for col in &pool {
        let Some(targets) = contained.get(col) else {
            continue;
        };
        let cs = &stats[col];
        for key in targets {
            let candidate = score(
                schema,
                col,
                key,
                cs,
                targets.len(),
                is_primary_key(&schema.tables[key.0], &key.1),
            );
            if let Some(candidate) = candidate {
                out.push(Finding {
                    candidate,
                    data: Some(DataCheck::Holds {
                        references: cs.non_null,
                    }),
                });
            }
        }
    }
    out.sort_by(|a, b| {
        b.candidate
            .score
            .partial_cmp(&a.candidate.score)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    (out, report)
}

// ─── Pure parts (unit-tested) ───────────────────────────────────────────────

/// Every single-column primary key or unique column, in schema order.
pub fn keys(schema: &Schema) -> Vec<Col> {
    let mut out = Vec::new();
    for (t, table) in schema.tables.iter().enumerate() {
        if let Some(pk) = &table.primary_key {
            if let [only] = pk.columns.as_slice() {
                out.push((t, only.clone()));
            }
        }
        for index in &table.indexes {
            if let [only] = index.columns.as_slice() {
                if index.unique && !out.contains(&(t, only.clone())) {
                    out.push((t, only.clone()));
                }
            }
        }
    }
    out
}

/// The columns worth testing.
pub fn pool(schema: &Schema, known: &HashSet<(String, String)>, any_column: bool) -> Vec<Col> {
    let mut declared: HashSet<(String, String)> = HashSet::new();
    for table in &schema.tables {
        for fk in &table.foreign_keys {
            for c in &fk.columns {
                declared.insert((table.name.to_lowercase(), c.to_lowercase()));
            }
        }
    }
    for r in &schema.references {
        for c in &r.from_columns {
            declared.insert((r.from_table.to_lowercase(), c.to_lowercase()));
        }
    }

    let mut out = Vec::new();
    for (t, table) in schema.tables.iter().enumerate() {
        for column in &table.columns {
            let id = (table.name.to_lowercase(), column.name.to_lowercase());
            if declared.contains(&id)
                || known.contains(&id)
                || column.name.eq_ignore_ascii_case("id")
                || is_primary_key(table, &column.name)
                || !key_typed(&column.canonical_type)
            {
                continue;
            }
            if any_column || reference_like(&column.name) {
                out.push((t, column.name.clone()));
            }
        }
    }
    out
}

/// Whether `col` could be a reference to `key` without looking at any value
/// beyond the statistics.
pub fn plausible(
    col_type: &CanonicalType,
    col: &ColumnStats,
    key_type: &CanonicalType,
    key: &ColumnStats,
) -> bool {
    if col.distinct == 0 || col.distinct > key.distinct {
        return false;
    }
    if type_match(col_type, key_type) == TypeMatch::Incompatible {
        return false;
    }
    match (col.min, col.max, key.min, key.max) {
        (Some(lo), Some(hi), Some(klo), Some(khi)) => lo >= klo && hi <= khi,
        _ => true,
    }
}

/// Turn one containment into a candidate, or `None` if it is too weak to show.
pub fn score(
    schema: &Schema,
    col: &Col,
    key: &Col,
    stats: &ColumnStats,
    contained_in: usize,
    key_is_pk: bool,
) -> Option<RelationCandidate> {
    let child = &schema.tables[col.0];
    let parent = &schema.tables[key.0];
    let ct = column_type(schema, col);
    let kt = column_type(schema, key);

    let mut evidence = vec![Evidence::ValuesContained {
        distinct: stats.distinct,
    }];
    let mut s: f32 = 0.45;
    if reference_like(&col.1) {
        evidence.push(Evidence::ReferenceLikeName);
        s += 0.15;
    }
    match type_match(ct, kt) {
        TypeMatch::Same => {
            evidence.push(Evidence::SameType);
            s += 0.1;
        }
        TypeMatch::Compatible => evidence.push(Evidence::CompatibleType),
        TypeMatch::Incompatible => return None,
    }
    if key_is_pk {
        evidence.push(Evidence::TargetIsPrimaryKey);
        s += 0.05;
    } else {
        evidence.push(Evidence::TargetIsUnique);
    }
    // An accidental match against a UUID or a text key is implausible; against
    // a serial integer it is the default.
    if matches!(kt, CanonicalType::Uuid | CanonicalType::Text { .. }) {
        s += 0.15;
    } else if stats.distinct < 3 {
        evidence.push(Evidence::FewValues {
            distinct: stats.distinct,
        });
        s -= 0.3;
    } else if stats.distinct < 10 {
        evidence.push(Evidence::FewValues {
            distinct: stats.distinct,
        });
        s -= 0.1;
    }
    // A column several keys could hold is a weaker claim about each of them;
    // with few values as well, it is the weakest there is and lands in "low".
    if contained_in > 1 {
        evidence.push(Evidence::Ambiguous {
            tables: contained_in,
        });
        s -= 0.2;
    }

    let s = s.clamp(0.0, 1.0);
    if s < 0.3 {
        return None;
    }
    Some(RelationCandidate {
        from_table: child.name.clone(),
        from_column: col.1.clone(),
        to_table: parent.name.clone(),
        to_column: key.1.clone(),
        confidence: Confidence::from_score(s),
        score: s,
        evidence,
    })
}

/// One aggregate query for a table's statistics, columns numbered so the
/// aliases survive any identifier.
pub fn stats_sql(dialect: Dialect, table: &Table, columns: &[String]) -> String {
    let mut parts = Vec::new();
    for (k, c) in columns.iter().enumerate() {
        let q = dialect.quote_ident(c);
        parts.push(format!("COUNT({q}) AS n{k}"));
        parts.push(format!("COUNT(DISTINCT {q}) AS d{k}"));
        // MIN/MAX only where they mean something and every engine has them:
        // PostgreSQL, for one, has no `min(uuid)`.
        let is_int = table
            .columns
            .iter()
            .find(|col| &col.name == c)
            .is_some_and(|col| matches!(col.canonical_type, CanonicalType::Int { .. }));
        if is_int {
            parts.push(format!("MIN({q}) AS lo{k}"));
            parts.push(format!("MAX({q}) AS hi{k}"));
        }
    }
    format!(
        "SELECT {} FROM {}",
        parts.join(", "),
        qualified(dialect, table)
    )
}

/// How many distinct non-null values of `col` have no match in `key`.
pub fn containment_sql(dialect: Dialect, schema: &Schema, col: &Col, key: &Col) -> String {
    let c = dialect.quote_ident(&col.1);
    let k = dialect.quote_ident(&key.1);
    format!(
        "SELECT COUNT(DISTINCT CASE WHEN p.{k} IS NULL THEN c.{c} END) AS missing \
         FROM {} c LEFT JOIN {} p ON p.{k} = c.{c} WHERE c.{c} IS NOT NULL",
        qualified(dialect, &schema.tables[col.0]),
        qualified(dialect, &schema.tables[key.0])
    )
}

// ─── Helpers ────────────────────────────────────────────────────────────────

fn qualified(dialect: Dialect, table: &Table) -> String {
    match &table.schema {
        Some(s) => format!(
            "{}.{}",
            dialect.quote_ident(s),
            dialect.quote_ident(&table.name)
        ),
        None => dialect.quote_ident(&table.name),
    }
}

fn column_type<'a>(schema: &'a Schema, col: &Col) -> &'a CanonicalType {
    &schema.tables[col.0]
        .columns
        .iter()
        .find(|c| c.name == col.1)
        .expect("pooled and key columns come from the schema")
        .canonical_type
}

fn is_primary_key(table: &Table, column: &str) -> bool {
    matches!(
        table.primary_key.as_ref().map(|pk| pk.columns.as_slice()),
        Some([only]) if only.eq_ignore_ascii_case(column)
    )
}

/// Types a key is made of. Floats, booleans, dates and JSON never are.
fn key_typed(t: &CanonicalType) -> bool {
    matches!(
        t,
        CanonicalType::Int { .. }
            | CanonicalType::Text { .. }
            | CanonicalType::Uuid
            | CanonicalType::Decimal { scale: 0, .. }
    )
}

fn as_i64(v: &Value) -> Option<i64> {
    match v {
        Value::Int64(n) => Some(*n),
        Value::Numeric(s) | Value::String(s) => s.trim().parse().ok(),
        Value::Float64(f) if f.fract() == 0.0 => Some(*f as i64),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn staff() -> Schema {
        core_wasm::parsers::sql_pg::parse(
            "CREATE TABLE departments (id INT PRIMARY KEY, code TEXT UNIQUE);
             CREATE TABLE employees (id INT PRIMARY KEY, manager_id INT, status INT,
                                     dept_code TEXT, salary NUMERIC(10,2));
             CREATE TABLE projects (id INT PRIMARY KEY, lead_id INT, department_id INT);",
        )
        .unwrap()
    }

    fn col(schema: &Schema, t: &str, c: &str) -> Col {
        (
            schema.tables.iter().position(|x| x.name == t).unwrap(),
            c.to_string(),
        )
    }

    fn ints(distinct: u64, min: i64, max: i64) -> ColumnStats {
        ColumnStats {
            non_null: distinct * 2,
            distinct,
            min: Some(min),
            max: Some(max),
        }
    }

    #[test]
    fn keys_are_single_column_primary_and_unique_keys() {
        let s = staff();
        let k = keys(&s);
        assert!(k.contains(&col(&s, "departments", "id")));
        assert!(k.contains(&col(&s, "departments", "code")));
        assert!(k.contains(&col(&s, "employees", "id")));
        assert!(!k.contains(&col(&s, "employees", "manager_id")));
    }

    #[test]
    fn the_pool_is_unresolved_reference_like_columns_of_key_types() {
        let s = staff();
        // `department_id` is already a candidate by name.
        let known = HashSet::from([("projects".into(), "department_id".into())]);
        let p = pool(&s, &known, false);
        assert!(p.contains(&col(&s, "employees", "manager_id")));
        assert!(p.contains(&col(&s, "projects", "lead_id")));
        assert!(
            !p.contains(&col(&s, "projects", "department_id")),
            "known by name"
        );
        assert!(
            !p.contains(&col(&s, "employees", "status")),
            "not reference-like"
        );
        assert!(!p.contains(&col(&s, "employees", "id")), "a primary key");
        // `--any-column` widens it, but never to a type no key is made of.
        let wide = pool(&s, &known, true);
        assert!(wide.contains(&col(&s, "employees", "status")));
        assert!(wide.contains(&col(&s, "employees", "dept_code")));
        assert!(!wide.contains(&col(&s, "employees", "salary")));
    }

    #[test]
    fn declared_references_are_not_rediscovered() {
        let s = core_wasm::parsers::sql_pg::parse(
            "CREATE TABLE employees (id INT PRIMARY KEY,
                                     manager_id INT REFERENCES employees(id));",
        )
        .unwrap();
        assert!(pool(&s, &HashSet::new(), false).is_empty());
    }

    #[test]
    fn pruning_uses_types_counts_and_integer_ranges() {
        let int = CanonicalType::Int {
            size: core_wasm::ir::IntSize::Regular,
            signed: true,
        };
        let text = CanonicalType::Text { max: None };
        let key = ints(100, 1, 100);
        assert!(plausible(&int, &ints(20, 3, 90), &int, &key));
        assert!(
            !plausible(&int, &ints(20, 3, 150), &int, &key),
            "outside the range"
        );
        assert!(
            !plausible(&int, &ints(200, 1, 100), &int, &key),
            "more values than keys"
        );
        assert!(
            !plausible(&int, &ints(0, 0, 0), &int, &key),
            "nothing to compare"
        );
        let texts = ColumnStats {
            non_null: 5,
            distinct: 5,
            min: None,
            max: None,
        };
        assert!(!plausible(&text, &texts, &int, &key), "incompatible types");
        assert!(plausible(
            &text,
            &texts,
            &text,
            &ColumnStats {
                distinct: 9,
                ..texts.clone()
            }
        ));
    }

    #[test]
    fn a_role_name_contained_in_one_key_with_enough_values_is_high() {
        let s = staff();
        let c = score(
            &s,
            &col(&s, "employees", "manager_id"),
            &col(&s, "employees", "id"),
            &ints(12, 1, 40),
            1,
            true,
        )
        .unwrap();
        assert_eq!(c.confidence, Confidence::High, "{c:?}");
        assert!(c
            .evidence
            .contains(&Evidence::ValuesContained { distinct: 12 }));
        assert!(c.evidence.contains(&Evidence::ReferenceLikeName));
    }

    #[test]
    fn a_few_small_integers_prove_little() {
        let s = staff();
        let few = score(
            &s,
            &col(&s, "employees", "manager_id"),
            &col(&s, "employees", "id"),
            &ints(2, 1, 2),
            1,
            true,
        );
        assert!(
            few.as_ref().is_none_or(|c| c.confidence == Confidence::Low),
            "{few:?}"
        );
        let some = score(
            &s,
            &col(&s, "employees", "manager_id"),
            &col(&s, "employees", "id"),
            &ints(5, 1, 9),
            1,
            true,
        )
        .unwrap();
        assert!(some.evidence.contains(&Evidence::FewValues { distinct: 5 }));
        assert!(some.confidence < Confidence::High);
    }

    #[test]
    fn containment_in_several_keys_is_ambiguous() {
        let s = staff();
        let c = score(
            &s,
            &col(&s, "projects", "lead_id"),
            &col(&s, "employees", "id"),
            &ints(12, 1, 3),
            2,
            true,
        )
        .unwrap();
        assert!(c.evidence.contains(&Evidence::Ambiguous { tables: 2 }));
        assert_eq!(
            c.confidence,
            Confidence::Medium,
            "enough values, but two homes"
        );

        // Few values *and* several homes: the weakest combination.
        let weak = score(
            &s,
            &col(&s, "projects", "lead_id"),
            &col(&s, "employees", "id"),
            &ints(3, 1, 3),
            3,
            true,
        );
        assert!(
            weak.as_ref()
                .is_none_or(|c| c.confidence == Confidence::Low),
            "{weak:?}"
        );
    }

    #[test]
    fn a_text_key_match_is_strong_even_with_few_values() {
        let s = staff();
        let c = score(
            &s,
            &col(&s, "employees", "dept_code"),
            &col(&s, "departments", "code"),
            &ColumnStats {
                non_null: 4,
                distinct: 2,
                min: None,
                max: None,
            },
            1,
            false,
        )
        .unwrap();
        assert!(!c
            .evidence
            .iter()
            .any(|e| matches!(e, Evidence::FewValues { .. })));
        assert!(c.evidence.contains(&Evidence::TargetIsUnique));
    }

    #[test]
    fn statistics_take_min_and_max_only_for_integers() {
        let s = staff();
        let employees = &s.tables[col(&s, "employees", "id").0];
        let sql = stats_sql(
            Dialect::Postgres,
            employees,
            &["manager_id".into(), "dept_code".into()],
        );
        assert_eq!(
            sql,
            "SELECT COUNT(\"manager_id\") AS n0, COUNT(DISTINCT \"manager_id\") AS d0, \
             MIN(\"manager_id\") AS lo0, MAX(\"manager_id\") AS hi0, COUNT(\"dept_code\") AS n1, \
             COUNT(DISTINCT \"dept_code\") AS d1 FROM \"employees\""
        );
    }

    #[test]
    fn containment_counts_unmatched_distinct_values() {
        let s = staff();
        assert_eq!(
            containment_sql(
                Dialect::Postgres,
                &s,
                &col(&s, "employees", "manager_id"),
                &col(&s, "employees", "id")
            ),
            "SELECT COUNT(DISTINCT CASE WHEN p.\"id\" IS NULL THEN c.\"manager_id\" END) AS missing \
             FROM \"employees\" c LEFT JOIN \"employees\" p ON p.\"id\" = c.\"manager_id\" \
             WHERE c.\"manager_id\" IS NOT NULL"
        );
    }
}
