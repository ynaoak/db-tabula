//! Render neutral [`Value`]s as inline SQL literals, per [`Dialect`].
//!
//! This is the single typed literal renderer shared by everything that
//! generates SQL text with inline values: the CLI's CSV-to-SQL generator
//! ([`crate::csvgen`]) and the desktop GUI's grid editor (which builds
//! `UPDATE` statements from edited cells). Keeping it in one place means one
//! set of escaping rules — and one set of tests — for every producer.
//!
//! Escaping notes: strings double embedded `'` everywhere, plus backslashes
//! on MySQL (backslash is an escape character there by default); SQL Server
//! strings are emitted as `N'…'` so non-ASCII reaches `NVARCHAR` intact;
//! bytes use each dialect's native binary literal form (`0x…` on MySQL/SQL
//! Server, `X'…'` on SQLite, `'\x…'::bytea` on PostgreSQL).

use crate::model::{Dialect, Value};

/// Render a single [`Value`] as a SQL literal for `dialect`.
pub fn literal(dialect: Dialect, v: &Value) -> String {
    match v {
        Value::Null => "NULL".to_string(),
        Value::Bool(b) => match dialect {
            // BIT / TINYINT / INTEGER take 1/0. SQLite does recognize the
            // `TRUE`/`FALSE` keywords (3.23+), but they are just aliases for
            // 1/0 — emitting the integers matches what actually gets stored,
            // and what this crate's SQLite driver path binds.
            Dialect::SqlServer | Dialect::MySql | Dialect::Sqlite => {
                (if *b { "1" } else { "0" }).to_string()
            }
            _ => (if *b { "TRUE" } else { "FALSE" }).to_string(),
        },
        Value::Int64(i) => i.to_string(),
        Value::Float64(f) => {
            if f.is_finite() {
                format!("{f}")
            } else {
                // No portable non-finite literal; emit NULL.
                "NULL".to_string()
            }
        }
        Value::Numeric(s) => s.clone(),
        Value::String(s) => quote_string(dialect, s),
        Value::Bytes(b) => bytes_literal(dialect, b),
        Value::Date(s) => match dialect {
            Dialect::Postgres | Dialect::Spanner | Dialect::BigQuery => {
                format!("DATE {}", quote_plain(s))
            }
            _ => quote_plain(s),
        },
        Value::Timestamp(s) => match dialect {
            Dialect::Postgres => format!("TIMESTAMPTZ {}", quote_plain(s)),
            Dialect::Spanner | Dialect::BigQuery => format!("TIMESTAMP {}", quote_plain(s)),
            _ => quote_plain(s),
        },
        Value::Json(j) => {
            let text = j.to_string();
            match dialect {
                Dialect::Postgres => format!("{}::jsonb", quote_string(dialect, &text)),
                _ => quote_string(dialect, &text),
            }
        }
        Value::Array(items) => array_literal(dialect, items),
    }
}

/// Quote a string value, escaping per dialect.
fn quote_string(dialect: Dialect, s: &str) -> String {
    match dialect {
        // MySQL treats backslash as an escape character by default.
        Dialect::MySql => format!("'{}'", s.replace('\\', "\\\\").replace('\'', "''")),
        // SQL Server: N'…' so non-ASCII reaches NVARCHAR intact.
        Dialect::SqlServer => format!("N'{}'", s.replace('\'', "''")),
        _ => format!("'{}'", s.replace('\'', "''")),
    }
}

/// Quote a value that never contains backslashes/quotes worth special-casing
/// beyond `'` (dates, timestamps).
fn quote_plain(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

/// Render a byte string as the dialect's binary literal form.
fn bytes_literal(dialect: Dialect, b: &[u8]) -> String {
    let hex_lower: String = b.iter().map(|x| format!("{x:02x}")).collect();
    match dialect {
        Dialect::Postgres => format!("'\\x{hex_lower}'::bytea"),
        Dialect::MySql | Dialect::SqlServer => format!("0x{}", hex_lower.to_uppercase()),
        // SQLite's BLOB literal is X'…' (the 0x… form is not valid there).
        Dialect::Sqlite => format!("X'{}'", hex_lower.to_uppercase()),
        // GoogleSQL bytes literal: b'\xNN\xNN…'.
        Dialect::Spanner | Dialect::BigQuery => {
            let escaped: String = b.iter().map(|x| format!("\\x{x:02x}")).collect();
            format!("b'{escaped}'")
        }
    }
}

/// Render an array value: a native array literal where the dialect has one,
/// a JSON string otherwise (MySQL / SQL Server).
fn array_literal(dialect: Dialect, items: &[Value]) -> String {
    match dialect {
        Dialect::Spanner | Dialect::BigQuery => {
            let inner = items
                .iter()
                .map(|v| literal(dialect, v))
                .collect::<Vec<_>>()
                .join(", ");
            format!("[{inner}]")
        }
        Dialect::Postgres => {
            let inner = items
                .iter()
                .map(|v| literal(dialect, v))
                .collect::<Vec<_>>()
                .join(", ");
            format!("ARRAY[{inner}]")
        }
        // MySQL / SQL Server: store as a JSON string.
        _ => {
            let json = serde_json::Value::Array(items.iter().map(value_to_json).collect());
            quote_string(dialect, &json.to_string())
        }
    }
}

/// Project a [`Value`] onto JSON (for the JSON-string array fallback).
fn value_to_json(v: &Value) -> serde_json::Value {
    match v {
        Value::Null => serde_json::Value::Null,
        Value::Bool(b) => serde_json::Value::Bool(*b),
        Value::Int64(i) => serde_json::Value::from(*i),
        Value::Float64(f) => serde_json::Value::from(*f),
        Value::Numeric(s) | Value::String(s) | Value::Date(s) | Value::Timestamp(s) => {
            serde_json::Value::String(s.clone())
        }
        Value::Bytes(b) => {
            use base64::prelude::*;
            serde_json::Value::String(BASE64_STANDARD.encode(b))
        }
        Value::Json(j) => j.clone(),
        Value::Array(items) => serde_json::Value::Array(items.iter().map(value_to_json).collect()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn literals_escape_and_type_correctly() {
        assert_eq!(literal(Dialect::Postgres, &Value::Null), "NULL");
        assert_eq!(literal(Dialect::Postgres, &Value::Int64(42)), "42");
        assert_eq!(literal(Dialect::Postgres, &Value::Bool(true)), "TRUE");
        assert_eq!(literal(Dialect::SqlServer, &Value::Bool(true)), "1");
        assert_eq!(
            literal(Dialect::Postgres, &Value::String("O'Brien".into())),
            "'O''Brien'"
        );
        assert_eq!(
            literal(Dialect::SqlServer, &Value::String("hi".into())),
            "N'hi'"
        );
        assert_eq!(
            literal(Dialect::MySql, &Value::String("a\\b".into())),
            "'a\\\\b'"
        );
        assert_eq!(
            literal(Dialect::Postgres, &Value::Date("2024-01-02".into())),
            "DATE '2024-01-02'"
        );
        assert_eq!(
            literal(Dialect::MySql, &Value::Date("2024-01-02".into())),
            "'2024-01-02'"
        );
        assert_eq!(
            literal(Dialect::Postgres, &Value::Bytes(vec![0x4d, 0x5a])),
            "'\\x4d5a'::bytea"
        );
    }

    #[test]
    fn sqlite_literals_use_its_own_forms() {
        // SQLite stores booleans as integers.
        assert_eq!(literal(Dialect::Sqlite, &Value::Bool(true)), "1");
        assert_eq!(literal(Dialect::Sqlite, &Value::Bool(false)), "0");
        // X'…', not MySQL's 0x… (which SQLite would not accept).
        assert_eq!(
            literal(Dialect::Sqlite, &Value::Bytes(vec![0x4d, 0x5a])),
            "X'4D5A'"
        );
        // No backslash escaping — only `'` is doubled.
        assert_eq!(
            literal(Dialect::Sqlite, &Value::String("a\\b'c".into())),
            "'a\\b''c'"
        );
        // Dates/timestamps are plain text, with no type prefix.
        assert_eq!(
            literal(Dialect::Sqlite, &Value::Date("2024-01-02".into())),
            "'2024-01-02'"
        );
        assert_eq!(
            literal(
                Dialect::Sqlite,
                &Value::Timestamp("2024-01-02T03:04:05+00:00".into())
            ),
            "'2024-01-02T03:04:05+00:00'"
        );
    }

    #[test]
    fn non_finite_floats_render_null() {
        assert_eq!(
            literal(Dialect::Postgres, &Value::Float64(f64::NAN)),
            "NULL"
        );
        assert_eq!(
            literal(Dialect::Postgres, &Value::Float64(f64::INFINITY)),
            "NULL"
        );
    }

    #[test]
    fn arrays_render_natively_or_as_json() {
        let arr = Value::Array(vec![Value::Int64(1), Value::String("x".into())]);
        assert_eq!(literal(Dialect::Postgres, &arr), "ARRAY[1, 'x']");
        assert_eq!(literal(Dialect::Spanner, &arr), "[1, 'x']");
        assert_eq!(literal(Dialect::MySql, &arr), "'[1,\"x\"]'");
    }
}
