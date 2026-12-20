//! SQL template generation over an introspected table — DBeaver-style
//! "Generate SQL", shared by the desktop GUI's object explorer and the CLI's
//! `sqlgen` subcommand.
//!
//! Every identifier (schema, table, column) is quoted through
//! [`Dialect::quote_ident`], and schema-qualified names quote each part
//! separately before joining with `.`, so embedded quote characters and
//! reserved words are always safe. `UPDATE`/`DELETE` templates are never
//! generated unguarded: a table without a primary key gets a
//! `WHERE /* add a condition! */` placeholder instead of no `WHERE` at all.

use crate::model::{DataType, Dialect, TableSchema};

/// Quote a table reference for `dialect`: the bare `table` name, or
/// `schema.table` with each part quoted separately when `schema` is `Some`.
pub fn table_ref(dialect: Dialect, schema: Option<&str>, table: &str) -> String {
    match schema {
        Some(s) => format!("{}.{}", dialect.quote_ident(s), dialect.quote_ident(table)),
        None => dialect.quote_ident(table),
    }
}

/// A dialect-correct "first 100 rows" preview query: `SELECT TOP 100` on SQL
/// Server, `LIMIT 100` everywhere else (Postgres, MySQL, and GoogleSQL —
/// Spanner/BigQuery — all accept `LIMIT`).
pub fn preview(dialect: Dialect, schema: Option<&str>, table: &str) -> String {
    let q = table_ref(dialect, schema, table);
    match dialect {
        Dialect::SqlServer => format!("SELECT TOP 100 * FROM {q};"),
        _ => format!("SELECT * FROM {q} LIMIT 100;"),
    }
}

/// A `SELECT COUNT(*)` over the table.
pub fn count(dialect: Dialect, schema: Option<&str>, table: &str) -> String {
    format!(
        "SELECT COUNT(*) FROM {};",
        table_ref(dialect, schema, table)
    )
}

/// A `SELECT` listing every introspected column explicitly.
pub fn select(dialect: Dialect, schema: Option<&str>, table: &str, def: &TableSchema) -> String {
    let cols = quoted_names(dialect, def);
    format!(
        "SELECT {}\nFROM {};",
        cols.join(", "),
        table_ref(dialect, schema, table)
    )
}

/// An `INSERT` template with one `VALUES` row of type-sensible placeholder
/// literals (see [`placeholder`]).
pub fn insert(dialect: Dialect, schema: Option<&str>, table: &str, def: &TableSchema) -> String {
    let cols = quoted_names(dialect, def);
    let values: Vec<&str> = def
        .columns
        .iter()
        .map(|c| placeholder(&c.data_type))
        .collect();
    format!(
        "INSERT INTO {} ({})\nVALUES ({});",
        table_ref(dialect, schema, table),
        cols.join(", "),
        values.join(", ")
    )
}

/// An `UPDATE` template: non-key columns get placeholder assignments and the
/// `WHERE` clause keys on the primary key (see [`where_pk`]). When *every*
/// column is part of the primary key there is nothing sensible to `SET`, so
/// a comment stands in for the assignment list.
pub fn update(dialect: Dialect, schema: Option<&str>, table: &str, def: &TableSchema) -> String {
    let sets: Vec<String> = def
        .columns
        .iter()
        .filter(|c| !def.primary_key.contains(&c.name))
        .map(|c| {
            format!(
                "{} = {}",
                dialect.quote_ident(&c.name),
                placeholder(&c.data_type)
            )
        })
        .collect();
    let set_list = if sets.is_empty() {
        "/* every column is part of the primary key */".to_string()
    } else {
        sets.join(", ")
    };
    format!(
        "UPDATE {}\nSET {}\n{};",
        table_ref(dialect, schema, table),
        set_list,
        where_pk(dialect, def)
    )
}

/// A `DELETE` template keyed on the primary key (see [`where_pk`]).
pub fn delete(dialect: Dialect, schema: Option<&str>, table: &str, def: &TableSchema) -> String {
    format!(
        "DELETE FROM {}\n{};",
        table_ref(dialect, schema, table),
        where_pk(dialect, def)
    )
}

/// Every column name, quoted for `dialect`, in table order.
fn quoted_names(dialect: Dialect, def: &TableSchema) -> Vec<String> {
    def.columns
        .iter()
        .map(|c| dialect.quote_ident(&c.name))
        .collect()
}

/// The `WHERE` clause keyed on the primary key: one `col = <placeholder>`
/// condition per key column, joined with `AND`. A table with no primary key
/// gets `WHERE /* add a condition! */` — a template must never invite an
/// unguarded `UPDATE`/`DELETE`.
fn where_pk(dialect: Dialect, def: &TableSchema) -> String {
    if def.primary_key.is_empty() {
        return "WHERE /* add a condition! */".to_string();
    }
    let conds: Vec<String> = def
        .primary_key
        .iter()
        .map(|pk| {
            let ph = def
                .columns
                .iter()
                .find(|c| &c.name == pk)
                .map(|c| placeholder(&c.data_type))
                .unwrap_or("NULL");
            format!("{} = {}", dialect.quote_ident(pk), ph)
        })
        .collect();
    format!("WHERE {}", conds.join(" AND "))
}

/// A sensible placeholder literal for a column of `data_type`: `0` for
/// integers/numerics, `0.0` for floats, `''` for strings, `FALSE` for
/// booleans, and `NULL` for everything a short literal can't represent
/// (bytes, dates, timestamps, JSON, arrays).
fn placeholder(data_type: &DataType) -> &'static str {
    match data_type {
        DataType::Bool => "FALSE",
        DataType::Int64 | DataType::Numeric => "0",
        DataType::Float64 => "0.0",
        DataType::String => "''",
        DataType::Bytes
        | DataType::Date
        | DataType::Timestamp
        | DataType::Json
        | DataType::Array(_) => "NULL",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Column;

    /// Build a `TableSchema` from `(name, type, nullable)` triples plus the
    /// primary-key column names.
    fn schema_of(table: &str, cols: &[(&str, DataType)], pk: &[&str]) -> TableSchema {
        TableSchema {
            table: table.to_string(),
            columns: cols
                .iter()
                .map(|(name, dt)| Column {
                    name: name.to_string(),
                    data_type: dt.clone(),
                    nullable: true,
                })
                .collect(),
            primary_key: pk.iter().map(|s| s.to_string()).collect(),
        }
    }

    #[test]
    fn table_ref_quotes_each_part_separately() {
        assert_eq!(
            table_ref(Dialect::Postgres, Some("public"), "users"),
            "\"public\".\"users\""
        );
        assert_eq!(table_ref(Dialect::Postgres, None, "users"), "\"users\"");
        assert_eq!(
            table_ref(Dialect::SqlServer, Some("dbo"), "users"),
            "[dbo].[users]"
        );
        assert_eq!(table_ref(Dialect::MySql, None, "users"), "`users`");
        assert_eq!(table_ref(Dialect::Spanner, None, "orders"), "`orders`");
    }

    #[test]
    fn table_ref_escapes_embedded_quote_characters() {
        assert_eq!(
            table_ref(Dialect::Postgres, Some("we\"ird"), "ta\"ble"),
            "\"we\"\"ird\".\"ta\"\"ble\""
        );
        assert_eq!(table_ref(Dialect::MySql, None, "ta`ble"), "`ta``ble`");
        assert_eq!(
            table_ref(Dialect::SqlServer, Some("d]bo"), "ta]ble"),
            "[d]]bo].[ta]]ble]"
        );
        assert_eq!(table_ref(Dialect::Spanner, None, "ta`ble"), "`ta\\`ble`");
    }

    #[test]
    fn preview_uses_limit_or_top_by_dialect() {
        assert_eq!(
            preview(Dialect::Postgres, Some("public"), "users"),
            "SELECT * FROM \"public\".\"users\" LIMIT 100;"
        );
        assert_eq!(
            preview(Dialect::MySql, None, "users"),
            "SELECT * FROM `users` LIMIT 100;"
        );
        assert_eq!(
            preview(Dialect::Spanner, None, "users"),
            "SELECT * FROM `users` LIMIT 100;"
        );
        assert_eq!(
            preview(Dialect::SqlServer, Some("dbo"), "users"),
            "SELECT TOP 100 * FROM [dbo].[users];"
        );
    }

    #[test]
    fn count_over_a_qualified_table() {
        assert_eq!(
            count(Dialect::Postgres, Some("analytics"), "events"),
            "SELECT COUNT(*) FROM \"analytics\".\"events\";"
        );
    }

    #[test]
    fn select_lists_every_column() {
        let def = schema_of(
            "users",
            &[
                ("id", DataType::Int64),
                ("email", DataType::String),
                ("active", DataType::Bool),
            ],
            &["id"],
        );
        assert_eq!(
            select(Dialect::Postgres, Some("public"), "users", &def),
            "SELECT \"id\", \"email\", \"active\"\nFROM \"public\".\"users\";"
        );
    }

    #[test]
    fn insert_uses_type_sensible_placeholders() {
        let def = schema_of(
            "users",
            &[
                ("id", DataType::Int64),
                ("email", DataType::String),
                ("score", DataType::Float64),
                ("balance", DataType::Numeric),
                ("active", DataType::Bool),
                ("created_at", DataType::Timestamp),
                ("payload", DataType::Json),
            ],
            &["id"],
        );
        assert_eq!(
            insert(Dialect::Postgres, None, "users", &def),
            "INSERT INTO \"users\" (\"id\", \"email\", \"score\", \"balance\", \
             \"active\", \"created_at\", \"payload\")\n\
             VALUES (0, '', 0.0, 0, FALSE, NULL, NULL);"
        );
    }

    #[test]
    fn update_sets_non_key_columns_and_keys_the_where_on_the_pk() {
        let def = schema_of(
            "users",
            &[
                ("id", DataType::Int64),
                ("email", DataType::String),
                ("active", DataType::Bool),
            ],
            &["id"],
        );
        assert_eq!(
            update(Dialect::Postgres, Some("public"), "users", &def),
            "UPDATE \"public\".\"users\"\nSET \"email\" = '', \"active\" = FALSE\n\
             WHERE \"id\" = 0;"
        );
    }

    #[test]
    fn update_joins_a_composite_primary_key_with_and() {
        let def = schema_of(
            "order_items",
            &[
                ("order_id", DataType::Int64),
                ("line_no", DataType::Int64),
                ("qty", DataType::Int64),
            ],
            &["order_id", "line_no"],
        );
        assert_eq!(
            update(Dialect::MySql, None, "order_items", &def),
            "UPDATE `order_items`\nSET `qty` = 0\n\
             WHERE `order_id` = 0 AND `line_no` = 0;"
        );
    }

    #[test]
    fn update_with_only_key_columns_comments_the_set_list() {
        let def = schema_of(
            "pairs",
            &[("a", DataType::Int64), ("b", DataType::Int64)],
            &["a", "b"],
        );
        assert_eq!(
            update(Dialect::Postgres, None, "pairs", &def),
            "UPDATE \"pairs\"\nSET /* every column is part of the primary key */\n\
             WHERE \"a\" = 0 AND \"b\" = 0;"
        );
    }

    #[test]
    fn delete_keys_the_where_on_the_pk() {
        let def = schema_of(
            "users",
            &[("id", DataType::Int64), ("email", DataType::String)],
            &["id"],
        );
        assert_eq!(
            delete(Dialect::SqlServer, Some("dbo"), "users", &def),
            "DELETE FROM [dbo].[users]\nWHERE [id] = 0;"
        );
    }

    #[test]
    fn no_primary_key_never_generates_an_unguarded_update_or_delete() {
        let def = schema_of(
            "raw_logs",
            &[("ts", DataType::Timestamp), ("message", DataType::String)],
            &[],
        );
        assert_eq!(
            update(Dialect::Postgres, None, "raw_logs", &def),
            "UPDATE \"raw_logs\"\nSET \"ts\" = NULL, \"message\" = ''\n\
             WHERE /* add a condition! */;"
        );
        assert_eq!(
            delete(Dialect::Postgres, None, "raw_logs", &def),
            "DELETE FROM \"raw_logs\"\nWHERE /* add a condition! */;"
        );
    }
}
