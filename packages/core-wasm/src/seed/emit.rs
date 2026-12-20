//! Rendering generated rows as `INSERT` statements.
//!
//! Dialects disagree about three small things that break an insert outright:
//! how identifiers are quoted, how booleans are spelled, and whether a
//! multi-row `VALUES` list is allowed at all. Everything else is shared.

use super::{SeededTable, Value};

/// How many rows go into one `INSERT`.
///
/// Large multi-row inserts are dramatically faster than one statement per row,
/// but every engine has a limit on statement size or parameter count, and
/// SQLite's default `SQLITE_MAX_COMPOUND_SELECT` is 500. This stays well under
/// the smallest of them.
const BATCH: usize = 100;

fn quote_ident(dialect: &str, name: &str) -> String {
    match dialect {
        "mysql" => format!("`{}`", name.replace('`', "``")),
        "mssql" | "sqlserver" => format!("[{}]", name.replace(']', "]]")),
        _ => format!("\"{}\"", name.replace('"', "\"\"")),
    }
}

/// A qualified, quoted table reference.
fn table_ref(dialect: &str, table: &SeededTable) -> String {
    match &table.schema {
        Some(s) => format!(
            "{}.{}",
            quote_ident(dialect, s),
            quote_ident(dialect, &table.name)
        ),
        None => quote_ident(dialect, &table.name),
    }
}

/// Render one value as a literal.
pub fn literal(dialect: &str, value: &Value) -> String {
    match value {
        Value::Null => "NULL".into(),
        Value::Int(n) => n.to_string(),
        Value::Float(f) => {
            // `{}` on an f64 can emit `1e-7`, which some parsers reject in a
            // numeric column, and a bare `5` where a decimal is expected.
            let s = format!("{f:.6}");
            s.trim_end_matches('0').trim_end_matches('.').to_string()
        }
        Value::Bool(b) => match dialect {
            // SQLite has no boolean type and SQL Server's BIT takes 1/0;
            // `TRUE` is a syntax error on both.
            "sqlite" | "mssql" | "sqlserver" => {
                if *b {
                    "1".into()
                } else {
                    "0".into()
                }
            }
            _ => {
                if *b {
                    "TRUE".into()
                } else {
                    "FALSE".into()
                }
            }
        },
        Value::Text(s) => format!("'{}'", s.replace('\'', "''")),
        Value::Raw(s) => s.clone(),
    }
}

/// Render a whole plan as SQL.
pub fn to_sql(plan: &super::SeedPlan, dialect: &str) -> String {
    let mut out = String::new();
    for (i, table) in plan.tables.iter().enumerate() {
        if table.rows.is_empty() {
            continue;
        }
        if i > 0 && !out.is_empty() {
            out.push('\n');
        }
        out.push_str(&table_sql(table, dialect));
    }
    out
}

/// Render one table's rows.
pub fn table_sql(table: &SeededTable, dialect: &str) -> String {
    if table.rows.is_empty() || table.columns.is_empty() {
        return String::new();
    }
    let target = table_ref(dialect, table);
    let columns: Vec<String> = table
        .columns
        .iter()
        .map(|c| quote_ident(dialect, c))
        .collect();
    let header = format!("INSERT INTO {target} ({}) VALUES", columns.join(", "));

    let mut out = String::new();

    // Explicit values for an IDENTITY column are rejected outright by SQL
    // Server — "Cannot insert explicit value for identity column" — unless the
    // table is switched into accepting them. They cannot be omitted instead:
    // foreign keys have to reference the values that were generated.
    let identity = matches!(dialect, "mssql" | "sqlserver") && table.has_identity;
    if identity {
        out.push_str(&format!("SET IDENTITY_INSERT {target} ON;\n"));
    }

    for chunk in table.rows.chunks(BATCH) {
        out.push_str(&header);
        out.push('\n');
        let rendered: Vec<String> = chunk
            .iter()
            .map(|row| {
                let cells: Vec<String> = row.iter().map(|v| literal(dialect, v)).collect();
                format!("  ({})", cells.join(", "))
            })
            .collect();
        out.push_str(&rendered.join(",\n"));
        out.push_str(";\n");
    }
    if identity {
        // Only one table per session may have this on, so it is turned off
        // again immediately rather than left for the next statement.
        out.push_str(&format!("SET IDENTITY_INSERT {target} OFF;\n"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::seed::{generate, SeedOptions};

    fn plan(sql: &str, rows: usize) -> crate::seed::SeedPlan {
        let schema = crate::parsers::dispatch(sql, "postgres").expect("parse");
        generate(
            &schema,
            &SeedOptions {
                rows,
                seed: 3,
                ..SeedOptions::default()
            },
        )
    }

    #[test]
    fn emits_one_insert_per_table_in_order() {
        let sql = to_sql(
            &plan(
                "CREATE TABLE users (id BIGINT PRIMARY KEY);
                 CREATE TABLE posts (id BIGINT PRIMARY KEY, author_id BIGINT REFERENCES users(id));",
                3,
            ),
            "postgres",
        );
        let users = sql.find("INSERT INTO \"users\"").expect("users insert");
        let posts = sql.find("INSERT INTO \"posts\"").expect("posts insert");
        assert!(users < posts, "parents must be inserted first:\n{sql}");
    }

    #[test]
    fn quotes_identifiers_per_dialect() {
        let p = plan("CREATE TABLE \"order\" (id BIGINT PRIMARY KEY);", 1);
        assert!(to_sql(&p, "postgres").contains("\"order\""));
        assert!(to_sql(&p, "mysql").contains("`order`"));
        assert!(to_sql(&p, "mssql").contains("[order]"));
    }

    /// `TRUE` is a syntax error on SQLite and SQL Server.
    #[test]
    fn booleans_follow_the_dialect() {
        assert_eq!(literal("postgres", &Value::Bool(true)), "TRUE");
        assert_eq!(literal("mysql", &Value::Bool(false)), "FALSE");
        assert_eq!(literal("sqlite", &Value::Bool(true)), "1");
        assert_eq!(literal("mssql", &Value::Bool(false)), "0");
    }

    #[test]
    fn escapes_quotes_in_text() {
        assert_eq!(
            literal("postgres", &Value::Text("O'Hara".into())),
            "'O''Hara'"
        );
    }

    #[test]
    fn escapes_quotes_in_identifiers() {
        assert_eq!(quote_ident("postgres", "we\"ird"), "\"we\"\"ird\"");
        assert_eq!(quote_ident("mysql", "we`ird"), "`we``ird`");
        assert_eq!(quote_ident("mssql", "we]ird"), "[we]]ird]");
    }

    /// A float rendered as `1e-7` is rejected by some numeric parsers.
    #[test]
    fn floats_avoid_exponent_notation() {
        let s = literal("postgres", &Value::Float(0.0000001));
        assert!(!s.contains('e'), "{s}");
        let s = literal("postgres", &Value::Float(12.5));
        assert_eq!(s, "12.5");
    }

    /// Every engine caps statement size; SQLite's compound limit is 500.
    #[test]
    fn long_tables_are_split_into_batches() {
        let sql = to_sql(
            &plan("CREATE TABLE t (id BIGINT PRIMARY KEY);", 250),
            "postgres",
        );
        assert_eq!(sql.matches("INSERT INTO").count(), 3, "{sql}");
        for stmt in sql.split(";\n").filter(|s| !s.trim().is_empty()) {
            assert!(stmt.matches("\n  (").count() <= BATCH);
        }
    }

    /// SQL Server rejects explicit identity values without this, and the
    /// values cannot be omitted — foreign keys reference them.
    #[test]
    fn sql_server_switches_identity_insert_on_and_off() {
        // Parsed as PostgreSQL (the helper's dialect); `SERIAL` is what sets
        // `is_auto_increment` in the IR, which is the flag that matters here.
        let p = plan("CREATE TABLE t (id SERIAL PRIMARY KEY, n INT);", 2);
        let sql = to_sql(&p, "mssql");
        assert!(sql.contains("SET IDENTITY_INSERT [t] ON;"), "{sql}");
        assert!(sql.contains("SET IDENTITY_INSERT [t] OFF;"), "{sql}");
        assert!(
            sql.find("ON;").unwrap() < sql.find("INSERT INTO").unwrap(),
            "the switch must precede the insert:\n{sql}"
        );
        // Only SQL Server needs it.
        assert!(!to_sql(&p, "postgres").contains("IDENTITY_INSERT"));
    }

    #[test]
    fn an_empty_table_emits_nothing() {
        let sql = to_sql(
            &plan("CREATE TABLE t (id BIGINT PRIMARY KEY);", 0),
            "postgres",
        );
        assert!(sql.trim().is_empty(), "{sql:?}");
    }

    #[test]
    fn a_schema_qualified_table_keeps_its_qualifier() {
        let p = plan("CREATE TABLE app.users (id BIGINT PRIMARY KEY);", 2);
        let sql = to_sql(&p, "postgres");
        assert!(sql.contains("\"app\".\"users\""), "{sql}");
    }
}
