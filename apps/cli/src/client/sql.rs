//! Pure SQL-statement builders shared by the PostgreSQL and MySQL clients.
//!
//! These produce parameterized DML keyed on the table's primary key. They are
//! dialect-aware (identifier quoting and placeholder style come from
//! [`Dialect`]) and have no I/O, so they are unit-tested directly.

use crate::model::{Dialect, TableSchema};

/// Build a multi-row `INSERT ... ON CONFLICT/DUPLICATE KEY UPDATE` (UPSERT)
/// statement for `n_rows` rows. Each row contributes `schema.columns.len()`
/// bind placeholders, numbered left-to-right.
pub fn upsert_sql(dialect: Dialect, schema: &TableSchema, n_rows: usize) -> String {
    upsert_sql_with_tuples(
        dialect,
        schema,
        &placeholder_tuples(dialect, schema.columns.len(), n_rows),
    )
}

/// Like [`upsert_sql`], with the `VALUES` tuples supplied pre-rendered (each
/// one `(…)`, in `schema.columns` order) instead of generated as bind
/// placeholders. For a backend that takes no bind parameters on this path —
/// Cloudflare D1, whose HTTP API caps a statement at 100 parameters and
/// carries them as untyped strings, renders inline literals instead.
pub fn upsert_sql_with_tuples(dialect: Dialect, schema: &TableSchema, tuples: &[String]) -> String {
    let cols = schema.column_names();
    let qcols = cols
        .iter()
        .map(|c| dialect.quote_ident(c))
        .collect::<Vec<_>>()
        .join(", ");

    let table = dialect.quote_ident(&schema.table);
    let non_pk: Vec<&String> = cols.iter().filter(|c| !schema.is_primary_key(c)).collect();
    let conflict = upsert_conflict_clause(dialect, schema, &non_pk);

    format!(
        "INSERT INTO {table} ({qcols}) VALUES {} {conflict}",
        tuples.join(", ")
    )
    .trim_end()
    .to_string()
}

/// `n` tuples of `width` bind placeholders each, numbered left-to-right
/// across all of them.
fn placeholder_tuples(dialect: Dialect, width: usize, n: usize) -> Vec<String> {
    let mut ph = 1usize;
    let mut tuples = Vec::with_capacity(n);
    for _ in 0..n {
        let mut t = Vec::with_capacity(width);
        for _ in 0..width {
            t.push(dialect.placeholder(ph));
            ph += 1;
        }
        tuples.push(format!("({})", t.join(", ")));
    }
    tuples
}

fn upsert_conflict_clause(dialect: Dialect, schema: &TableSchema, non_pk: &[&String]) -> String {
    match dialect {
        // SQLite's UPSERT is PostgreSQL's, down to the `excluded` pseudo-table
        // and the same double-quoted identifiers — the only difference is the
        // placeholder style, which the caller has already rendered.
        Dialect::Postgres | Dialect::Sqlite => {
            let pk = schema
                .primary_key
                .iter()
                .map(|k| dialect.quote_ident(k))
                .collect::<Vec<_>>()
                .join(", ");
            if non_pk.is_empty() {
                format!("ON CONFLICT ({pk}) DO NOTHING")
            } else {
                let sets = non_pk
                    .iter()
                    .map(|c| {
                        let q = dialect.quote_ident(c);
                        format!("{q} = EXCLUDED.{q}")
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("ON CONFLICT ({pk}) DO UPDATE SET {sets}")
            }
        }
        Dialect::MySql => {
            if non_pk.is_empty() {
                // No non-key columns: keep it a well-formed idempotent no-op.
                let k = dialect.quote_ident(&schema.primary_key[0]);
                format!("ON DUPLICATE KEY UPDATE {k} = {k}")
            } else {
                let sets = non_pk
                    .iter()
                    .map(|c| {
                        let q = dialect.quote_ident(c);
                        format!("{q} = VALUES({q})")
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("ON DUPLICATE KEY UPDATE {sets}")
            }
        }
        // Only the SQL clients use this module.
        _ => String::new(),
    }
}

/// Build a `DELETE ... WHERE (pk...) IN ((...),(...))` statement for `n_keys`
/// primary-key tuples. Each tuple contributes `schema.primary_key.len()`
/// placeholders, numbered left-to-right.
pub fn delete_sql(dialect: Dialect, schema: &TableSchema, n_keys: usize) -> String {
    let table = dialect.quote_ident(&schema.table);

    // SQL Server does not support row-constructor `IN`, so emit an OR of
    // per-key AND clauses instead.
    if dialect == Dialect::SqlServer {
        let mut ph = 1usize;
        let mut clauses = Vec::with_capacity(n_keys);
        for _ in 0..n_keys {
            let conds = schema
                .primary_key
                .iter()
                .map(|k| {
                    let c = format!("{} = {}", dialect.quote_ident(k), dialect.placeholder(ph));
                    ph += 1;
                    c
                })
                .collect::<Vec<_>>()
                .join(" AND ");
            clauses.push(format!("({conds})"));
        }
        return format!("DELETE FROM {table} WHERE {}", clauses.join(" OR "));
    }

    delete_sql_with_tuples(
        dialect,
        schema,
        &placeholder_tuples(dialect, schema.primary_key.len(), n_keys),
    )
}

/// Like [`delete_sql`], with the key tuples supplied pre-rendered (each one
/// `(…)`, in `schema.primary_key` order) — see [`upsert_sql_with_tuples`].
/// Row-constructor `IN` form only, so not for SQL Server.
pub fn delete_sql_with_tuples(dialect: Dialect, schema: &TableSchema, tuples: &[String]) -> String {
    let table = dialect.quote_ident(&schema.table);
    let qpk = schema
        .primary_key
        .iter()
        .map(|k| dialect.quote_ident(k))
        .collect::<Vec<_>>()
        .join(", ");

    format!(
        "DELETE FROM {table} WHERE ({qpk}) IN ({})",
        tuples.join(", ")
    )
}

/// Build a SQL Server `MERGE` (UPSERT) for `n_rows` rows. Each row contributes
/// `schema.columns.len()` `@Pn` placeholders, numbered left-to-right, matching
/// the column order. Joins on the primary key; updates non-key columns.
pub fn merge_sql(schema: &TableSchema, n_rows: usize) -> String {
    let d = Dialect::SqlServer;
    let table = d.quote_ident(&schema.table);
    let cols = schema.column_names();
    let qcols = cols.iter().map(|c| d.quote_ident(c)).collect::<Vec<_>>();

    let mut ph = 1usize;
    let mut tuples = Vec::with_capacity(n_rows);
    for _ in 0..n_rows {
        let mut t = Vec::with_capacity(cols.len());
        for _ in 0..cols.len() {
            t.push(d.placeholder(ph));
            ph += 1;
        }
        tuples.push(format!("({})", t.join(", ")));
    }

    let on = schema
        .primary_key
        .iter()
        .map(|k| {
            let q = d.quote_ident(k);
            format!("tgt.{q} = src.{q}")
        })
        .collect::<Vec<_>>()
        .join(" AND ");

    let non_pk: Vec<&String> = cols.iter().filter(|c| !schema.is_primary_key(c)).collect();
    let matched = if non_pk.is_empty() {
        String::new()
    } else {
        let sets = non_pk
            .iter()
            .map(|c| {
                let q = d.quote_ident(c);
                format!("tgt.{q} = src.{q}")
            })
            .collect::<Vec<_>>()
            .join(", ");
        format!("WHEN MATCHED THEN UPDATE SET {sets} ")
    };

    let insert_cols = qcols.join(", ");
    let insert_vals = qcols
        .iter()
        .map(|c| format!("src.{c}"))
        .collect::<Vec<_>>()
        .join(", ");

    format!(
        "MERGE INTO {table} AS tgt USING (VALUES {}) AS src ({insert_cols}) ON {on} \
         {matched}WHEN NOT MATCHED THEN INSERT ({insert_cols}) VALUES ({insert_vals});",
        tuples.join(", ")
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Column, DataType};

    fn schema() -> TableSchema {
        TableSchema {
            table: "users".into(),
            columns: vec![
                Column {
                    name: "id".into(),
                    data_type: DataType::Int64,
                    nullable: false,
                },
                Column {
                    name: "name".into(),
                    data_type: DataType::String,
                    nullable: true,
                },
            ],
            primary_key: vec!["id".into()],
        }
    }

    #[test]
    fn postgres_upsert() {
        let sql = upsert_sql(Dialect::Postgres, &schema(), 2);
        assert_eq!(
            sql,
            "INSERT INTO \"users\" (\"id\", \"name\") VALUES ($1, $2), ($3, $4) \
             ON CONFLICT (\"id\") DO UPDATE SET \"name\" = EXCLUDED.\"name\""
        );
    }

    #[test]
    fn mysql_upsert() {
        let sql = upsert_sql(Dialect::MySql, &schema(), 1);
        assert_eq!(
            sql,
            "INSERT INTO `users` (`id`, `name`) VALUES (?, ?) \
             ON DUPLICATE KEY UPDATE `name` = VALUES(`name`)"
        );
    }

    #[test]
    fn upsert_with_only_key_columns() {
        let s = TableSchema {
            table: "t".into(),
            columns: vec![Column {
                name: "id".into(),
                data_type: DataType::Int64,
                nullable: false,
            }],
            primary_key: vec!["id".into()],
        };
        assert!(upsert_sql(Dialect::Postgres, &s, 1).ends_with("ON CONFLICT (\"id\") DO NOTHING"));
        assert!(upsert_sql(Dialect::MySql, &s, 1).ends_with("ON DUPLICATE KEY UPDATE `id` = `id`"));
    }

    /// SQLite takes PostgreSQL's `ON CONFLICT … DO UPDATE` and double-quoted
    /// identifiers, but MySQL's `?` placeholders.
    #[test]
    fn sqlite_upsert() {
        let sql = upsert_sql(Dialect::Sqlite, &schema(), 2);
        assert_eq!(
            sql,
            "INSERT INTO \"users\" (\"id\", \"name\") VALUES (?, ?), (?, ?) \
             ON CONFLICT (\"id\") DO UPDATE SET \"name\" = EXCLUDED.\"name\""
        );
    }

    #[test]
    fn sqlite_delete_uses_row_values() {
        let sql = delete_sql(Dialect::Sqlite, &schema(), 2);
        assert_eq!(sql, "DELETE FROM \"users\" WHERE (\"id\") IN ((?), (?))");
    }

    #[test]
    fn postgres_delete() {
        let sql = delete_sql(Dialect::Postgres, &schema(), 2);
        assert_eq!(sql, "DELETE FROM \"users\" WHERE (\"id\") IN (($1), ($2))");
    }

    #[test]
    fn mysql_delete_composite_key() {
        let s = TableSchema {
            table: "t".into(),
            columns: vec![
                Column {
                    name: "a".into(),
                    data_type: DataType::Int64,
                    nullable: false,
                },
                Column {
                    name: "b".into(),
                    data_type: DataType::Int64,
                    nullable: false,
                },
            ],
            primary_key: vec!["a".into(), "b".into()],
        };
        let sql = delete_sql(Dialect::MySql, &s, 2);
        assert_eq!(sql, "DELETE FROM `t` WHERE (`a`, `b`) IN ((?, ?), (?, ?))");
    }

    #[test]
    fn sqlserver_merge() {
        let sql = merge_sql(&schema(), 2);
        assert_eq!(
            sql,
            "MERGE INTO [users] AS tgt USING (VALUES (@P1, @P2), (@P3, @P4)) AS src ([id], [name]) \
             ON tgt.[id] = src.[id] WHEN MATCHED THEN UPDATE SET tgt.[name] = src.[name] \
             WHEN NOT MATCHED THEN INSERT ([id], [name]) VALUES (src.[id], src.[name]);"
        );
    }

    #[test]
    fn sqlserver_delete_uses_or_of_ands() {
        let s = TableSchema {
            table: "t".into(),
            columns: vec![
                Column {
                    name: "a".into(),
                    data_type: DataType::Int64,
                    nullable: false,
                },
                Column {
                    name: "b".into(),
                    data_type: DataType::Int64,
                    nullable: false,
                },
            ],
            primary_key: vec!["a".into(), "b".into()],
        };
        let sql = delete_sql(Dialect::SqlServer, &s, 2);
        assert_eq!(
            sql,
            "DELETE FROM [t] WHERE ([a] = @P1 AND [b] = @P2) OR ([a] = @P3 AND [b] = @P4)"
        );
    }
}
