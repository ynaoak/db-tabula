//! Rendering helpers for the `analyze` subcommand: turn the `core_wasm`
//! digest / index-check results into aligned stdout tables (and the
//! `CREATE INDEX` suggestions), shared so the command handler stays thin.
//!
//! The engine itself lives in `core_wasm::analyze`; this module only formats
//! its `Serialize`-deriving result types for a terminal. JSON output is a
//! plain `serde_json` serialization of those same types and is produced
//! directly in the command handler.

use core_wasm::analyze::{DigestGroup, IndexReport};

use crate::model::Dialect;
use crate::table::{self, TableOptions};

/// Map a schema parser dialect code (`postgres`, `mysql`, `mssql`, …) to the
/// model dialect used for identifier quoting in `CREATE INDEX`. Codes without
/// a distinct model dialect (sqlite, dbml, tabula) quote PostgreSQL-style.
pub fn quoting_dialect(from: &str) -> Dialect {
    match from.to_ascii_lowercase().as_str() {
        "mysql" => Dialect::MySql,
        "mssql" | "sqlserver" => Dialect::SqlServer,
        _ => Dialect::Postgres,
    }
}

/// Render the top-`n` digest groups as an aligned table
/// (Calls / Total / Mean / Max / % / Query). Groups without durations show
/// `-` in the timing columns. Returns the table text.
pub fn render_digest(groups: &[DigestGroup], n: usize) -> String {
    let headers = [
        "Calls".to_string(),
        "Total ms".to_string(),
        "Mean ms".to_string(),
        "Max ms".to_string(),
        "%Time".to_string(),
        "Query".to_string(),
    ];
    let num = |v: Option<f64>| {
        v.map(|x| format!("{x:.2}"))
            .unwrap_or_else(|| "-".to_string())
    };
    let rows: Vec<Vec<String>> = groups
        .iter()
        .take(n)
        .map(|g| {
            vec![
                g.calls.to_string(),
                num(g.total_ms),
                num(g.mean_ms),
                num(g.max_ms),
                g.pct_time
                    .map(|p| format!("{p:.1}"))
                    .unwrap_or_else(|| "-".to_string()),
                g.fingerprint.clone(),
            ]
        })
        .collect();
    table::render(
        &headers,
        &rows,
        &TableOptions {
            color: false,
            max_col_width: 80,
        },
    )
}

/// Render an index report: a "Missing indexes" section (with `CREATE INDEX`
/// suggestions) and an "Unused indexes" section, quoting identifiers for
/// `from`. Returns an empty string when there is nothing to suggest.
pub fn render_index_report(report: &IndexReport, from: &str) -> String {
    if report.missing.is_empty() && report.unused.is_empty() {
        return "No index suggestions — queries are covered.\n".to_string();
    }
    let dialect = quoting_dialect(from);
    let mut out = String::new();

    if !report.missing.is_empty() {
        out.push_str(&format!("Missing indexes ({}):\n", report.missing.len()));
        for mi in &report.missing {
            out.push_str(&format!(
                "  {} ({}) — {} call(s)\n",
                mi.table,
                mi.columns.join(", "),
                mi.calls
            ));
            for fp in mi.fingerprints.iter().take(3) {
                out.push_str(&format!("      {fp}\n"));
            }
            out.push_str(&format!("      {}\n", create_index_sql(&dialect, mi)));
        }
    }

    if !report.unused.is_empty() {
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(&format!("Unused indexes ({}):\n", report.unused.len()));
        for ui in &report.unused {
            let name = ui.index_name.as_deref().unwrap_or("(unnamed)");
            out.push_str(&format!(
                "  {} · {name} ({})\n",
                ui.table,
                ui.columns.join(", ")
            ));
        }
    }

    if report.skipped > 0 {
        out.push_str(&format!(
            "\n{} statement(s) not analyzed.\n",
            report.skipped
        ));
    }
    out
}

/// Build `CREATE INDEX idx_<table>_<cols> ON <table> (<cols>);` for one
/// missing-index suggestion, quoting every identifier for `dialect`.
fn create_index_sql(dialect: &Dialect, mi: &core_wasm::analyze::MissingIndex) -> String {
    let idx_name = format!("idx_{}_{}", mi.table, mi.columns.join("_"));
    let cols = mi
        .columns
        .iter()
        .map(|c| dialect.quote_ident(c))
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "CREATE INDEX {} ON {} ({cols});",
        dialect.quote_ident(&idx_name),
        dialect.quote_ident(&mi.table),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use core_wasm::analyze::{MissingIndex, UnusedIndex};

    fn group(fp: &str, calls: usize, total: Option<f64>) -> DigestGroup {
        DigestGroup {
            fingerprint: fp.to_string(),
            calls,
            total_ms: total,
            mean_ms: total.map(|t| t / calls as f64),
            max_ms: total,
            pct_time: total.map(|_| 100.0),
            sample: fp.to_string(),
        }
    }

    #[test]
    fn digest_table_has_header_and_rows() {
        let out = render_digest(&[group("select * from t where id = ?", 3, Some(9.0))], 20);
        assert!(out.contains("Calls"));
        assert!(out.contains("Query"));
        assert!(out.contains("select * from t where id = ?"));
    }

    #[test]
    fn digest_without_durations_shows_dash() {
        let out = render_digest(&[group("select 1", 2, None)], 20);
        assert!(out.contains('-'));
    }

    #[test]
    fn digest_top_n_truncates() {
        let groups: Vec<DigestGroup> = (0..5).map(|i| group(&format!("q{i}"), 1, None)).collect();
        let out = render_digest(&groups, 2);
        assert!(out.contains("q0"));
        assert!(out.contains("q1"));
        assert!(!out.contains("q2"));
    }

    #[test]
    fn index_report_renders_create_index() {
        let report = IndexReport {
            missing: vec![MissingIndex {
                table: "posts".into(),
                columns: vec!["author_id".into()],
                calls: 4,
                fingerprints: vec!["select * from posts where author_id = ?".into()],
            }],
            unused: vec![UnusedIndex {
                table: "users".into(),
                index_name: Some("idx_users_name".into()),
                columns: vec!["name".into()],
            }],
            skipped: 1,
        };
        let out = render_index_report(&report, "postgres");
        assert!(out.contains("Missing indexes (1)"));
        assert!(out.contains(r#"CREATE INDEX "idx_posts_author_id" ON "posts" ("author_id");"#));
        assert!(out.contains("Unused indexes (1)"));
        assert!(out.contains("idx_users_name"));
        assert!(out.contains("1 statement(s) not analyzed"));
    }

    #[test]
    fn index_report_mysql_quotes_with_backticks() {
        let report = IndexReport {
            missing: vec![MissingIndex {
                table: "posts".into(),
                columns: vec!["author_id".into()],
                calls: 1,
                fingerprints: vec![],
            }],
            unused: vec![],
            skipped: 0,
        };
        let out = render_index_report(&report, "mysql");
        assert!(out.contains("CREATE INDEX `idx_posts_author_id` ON `posts` (`author_id`);"));
    }

    #[test]
    fn empty_report_is_covered_message() {
        let report = IndexReport {
            missing: vec![],
            unused: vec![],
            skipped: 0,
        };
        assert!(render_index_report(&report, "postgres").contains("covered"));
    }
}
