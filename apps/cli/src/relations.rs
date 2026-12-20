//! `db-tabula relations` — relationships a schema implies but never declares,
//! optionally checked against the data.
//!
//! The inference itself is `core_wasm::analyze::relate`, shared with the web
//! app; it can only read names and types. What a live database adds is the
//! one question names cannot answer: *do the values actually line up?* For
//! each candidate that is a single query —
//!
//! ```sql
//! SELECT COUNT(c.col) AS refs, COUNT(c.col) - COUNT(p.key) AS orphans
//! FROM child c LEFT JOIN parent p ON p.key = c.col
//! ```
//!
//! — and its answer turns a guess into either a reference the data already
//! honours (zero orphans: it could be declared today) or one it does not
//! (some values point nowhere: declaring it as a constraint would fail, and
//! that is worth knowing too).

use core_wasm::analyze::{Confidence, Evidence, RelationCandidate};
use core_wasm::ir::Schema;
use serde::Serialize;

use crate::client::{AnyClient, DbClient};
use crate::model::{Dialect, Value};

/// What the data says about one candidate.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", tag = "verdict")]
pub enum DataCheck {
    /// Every non-null value has a match in the target.
    Holds { references: u64 },
    /// Some non-null values have no match.
    Orphans { references: u64, orphans: u64 },
    /// The column holds no non-null values, so there is nothing to check.
    NoData,
    /// The check query failed (e.g. the engine would not compare the types).
    Failed { error: String },
}

/// A candidate plus, when the data was consulted, what it said.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Finding {
    #[serde(flatten)]
    pub candidate: RelationCandidate,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<DataCheck>,
}

impl Finding {
    /// Whether this candidate should be offered as an accepted reference: the
    /// data agrees, or it was not consulted.
    pub fn supported(&self) -> bool {
        matches!(self.data, None | Some(DataCheck::Holds { .. }))
    }
}

/// Infer candidates at or above `min`.
pub fn infer(schema: &Schema, min: Confidence) -> Vec<Finding> {
    core_wasm::analyze::infer_relations(schema)
        .into_iter()
        .filter(|c| c.confidence >= min)
        .map(|candidate| Finding {
            candidate,
            data: None,
        })
        .collect()
}

/// Check every finding against the live data behind `client`.
pub async fn verify(client: &AnyClient, schema: &Schema, findings: &mut [Finding]) {
    let dialect = client.dialect();
    for finding in findings {
        let sql = check_sql(dialect, schema, &finding.candidate);
        finding.data = Some(match client.query(&sql).await {
            Ok(rows) => {
                let row = rows.first();
                let number = |name: &str| {
                    row.and_then(|r| r.get(name).or_else(|| r.get(&name.to_uppercase())))
                        .and_then(as_count)
                };
                match (number("refs"), number("orphans")) {
                    (Some(0), _) => DataCheck::NoData,
                    (Some(references), Some(0)) => DataCheck::Holds { references },
                    (Some(references), Some(orphans)) => DataCheck::Orphans {
                        references,
                        orphans,
                    },
                    _ => DataCheck::Failed {
                        error: "the check returned no counts".into(),
                    },
                }
            }
            Err(e) => DataCheck::Failed {
                error: e.to_string(),
            },
        });
    }
}

/// The one query that checks a candidate. Public for its tests.
pub fn check_sql(dialect: Dialect, schema: &Schema, c: &RelationCandidate) -> String {
    let child = qualified(dialect, schema, &c.from_table);
    let parent = qualified(dialect, schema, &c.to_table);
    let fk = dialect.quote_ident(&c.from_column);
    let key = dialect.quote_ident(&c.to_column);
    format!(
        "SELECT COUNT(c.{fk}) AS refs, COUNT(c.{fk}) - COUNT(p.{key}) AS orphans \
         FROM {child} c LEFT JOIN {parent} p ON p.{key} = c.{fk}"
    )
}

fn qualified(dialect: Dialect, schema: &Schema, table: &str) -> String {
    let owner = schema
        .tables
        .iter()
        .find(|t| t.name == table)
        .and_then(|t| t.schema.as_deref());
    match owner {
        Some(s) => format!("{}.{}", dialect.quote_ident(s), dialect.quote_ident(table)),
        None => dialect.quote_ident(table),
    }
}

fn as_count(v: &Value) -> Option<u64> {
    match v {
        Value::Int64(n) => u64::try_from(*n).ok(),
        Value::Numeric(s) | Value::String(s) => s.trim().parse().ok(),
        Value::Float64(f) if *f >= 0.0 => Some(*f as u64),
        _ => None,
    }
}

// ─── Rendering ──────────────────────────────────────────────────────────────

/// The `-- @ref` line that records a candidate as an accepted reference.
pub fn hint_line(c: &RelationCandidate) -> String {
    format!(
        "-- @ref {}.{} -> {}.{}",
        ident(&c.from_table),
        ident(&c.from_column),
        ident(&c.to_table),
        ident(&c.to_column)
    )
}

/// An identifier as the `@ref` reader wants it: bare when it can be, double
/// quoted when it holds a space, dot or quote.
fn ident(name: &str) -> String {
    if name
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
    {
        name.to_string()
    } else {
        format!("\"{name}\"")
    }
}

/// One finding as two or three human lines.
pub fn render(f: &Finding) -> String {
    let c = &f.candidate;
    let level = match c.confidence {
        Confidence::High => "high  ",
        Confidence::Medium => "medium",
        Confidence::Low => "low   ",
    };
    let mut out = format!(
        "{level}  {}.{} → {}.{}\n        {}",
        c.from_table,
        c.from_column,
        c.to_table,
        c.to_column,
        c.evidence
            .iter()
            .map(describe)
            .collect::<Vec<_>>()
            .join(", ")
    );
    if let Some(data) = &f.data {
        out.push_str("\n        data: ");
        out.push_str(&match data {
            DataCheck::Holds { references } => {
                format!("all {references} non-null value(s) match — declarable as it stands")
            }
            DataCheck::Orphans {
                references,
                orphans,
            } => format!(
                "{orphans} of {references} non-null value(s) have no match — \
                 a constraint would be rejected until they are fixed"
            ),
            DataCheck::NoData => "no non-null values to check".to_string(),
            DataCheck::Failed { error } => format!("could not check: {error}"),
        });
    }
    out
}

fn describe(e: &Evidence) -> String {
    match e {
        Evidence::NamesTable { stem } => format!("name says \"{stem}\""),
        Evidence::NamesTableWithRole { role, stem } => {
            format!("name says \"{stem}\" (as {role})")
        }
        Evidence::SameNameAsKey => "same name as the target key".into(),
        Evidence::ParentOfSameTable => "parent row in the same table".into(),
        Evidence::NamesTablePrefix { stem } => format!("\"{stem}\" starts the table name"),
        Evidence::MatchesConvention { examples } => {
            format!("named like {examples} declared reference(s)")
        }
        Evidence::BreaksConvention { examples } => {
            format!("unlike the {examples} declared reference(s)")
        }
        Evidence::SameType => "same type".into(),
        Evidence::CompatibleType => "compatible type".into(),
        Evidence::TargetIsPrimaryKey => "target is the primary key".into(),
        Evidence::TargetIsUnique => "target is unique".into(),
        Evidence::Indexed => "indexed".into(),
        Evidence::Ambiguous { tables } => format!("ambiguous: {tables} tables match"),
        Evidence::ValuesContained { distinct } => {
            format!("all {distinct} distinct value(s) exist in the target")
        }
        Evidence::ReferenceLikeName => "named like a reference".into(),
        Evidence::FewValues { distinct } => format!("only {distinct} distinct value(s)"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shop() -> Schema {
        core_wasm::parsers::sql_pg::parse(
            "CREATE TABLE customers (id INT PRIMARY KEY);
             CREATE TABLE \"line items\" (id INT PRIMARY KEY, customer_id INT);",
        )
        .unwrap()
    }

    #[test]
    fn the_check_is_one_left_join_with_quoted_names() {
        let schema = shop();
        let c = &infer(&schema, Confidence::Low)[0].candidate;
        assert_eq!(
            check_sql(Dialect::Postgres, &schema, c),
            "SELECT COUNT(c.\"customer_id\") AS refs, COUNT(c.\"customer_id\") - COUNT(p.\"id\") \
             AS orphans FROM \"line items\" c LEFT JOIN \"customers\" p ON p.\"id\" = c.\"customer_id\""
        );
    }

    #[test]
    fn a_hint_line_round_trips_through_the_parser() {
        let schema = shop();
        let c = &infer(&schema, Confidence::Low)[0].candidate;
        let line = hint_line(c);
        assert_eq!(line, "-- @ref \"line items\".customer_id -> customers.id");
        let refs = core_wasm::parsers::hints::scan_refs(&line);
        assert_eq!(refs[0].from_table, "line items");
    }

    #[test]
    fn min_confidence_filters() {
        let schema = shop();
        assert_eq!(infer(&schema, Confidence::High).len(), 1);
        let weak = core_wasm::parsers::sql_pg::parse(
            "CREATE TABLE sku_definitions (id INT PRIMARY KEY);
             CREATE TABLE stock (id INT PRIMARY KEY, sku_id BIGINT);",
        )
        .unwrap();
        assert!(!infer(&weak, Confidence::Low).is_empty());
        assert!(infer(&weak, Confidence::High).is_empty());
    }

    #[test]
    fn only_findings_the_data_does_not_contradict_are_supported() {
        let base = infer(&shop(), Confidence::Low).remove(0);
        let with = |data| Finding {
            candidate: base.candidate.clone(),
            data,
        };
        assert!(with(None).supported());
        assert!(with(Some(DataCheck::Holds { references: 3 })).supported());
        assert!(!with(Some(DataCheck::Orphans {
            references: 3,
            orphans: 1
        }))
        .supported());
        assert!(!with(Some(DataCheck::NoData)).supported());
    }

    #[test]
    fn counts_are_read_from_whatever_numeric_shape_the_driver_returns() {
        assert_eq!(as_count(&Value::Int64(7)), Some(7));
        assert_eq!(as_count(&Value::Numeric("12".into())), Some(12));
        assert_eq!(as_count(&Value::String(" 3 ".into())), Some(3));
        assert_eq!(as_count(&Value::Null), None);
    }
}
