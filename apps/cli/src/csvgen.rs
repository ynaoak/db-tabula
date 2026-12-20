//! Generate `INSERT` / `UPSERT` SQL **text** from a CSV file, typed by a
//! [`TableSchema`].
//!
//! This is offline (no database connection): a CSV with a header row is matched
//! against the schema's columns (case-insensitive), each cell is coerced to the
//! column's [`DataType`] via [`crate::convert`], and the rows are rendered as
//! SQL statements with inline literals in the requested [`Dialect`].
//!
//! An empty cell is treated as `NULL` (so an empty value for a `NOT NULL`
//! column is an error, surfaced by the converter).

use std::io::Read;

use crate::convert::convert_row;
use crate::error::{Error, Result};
use crate::model::{Dialect, Row, TableSchema, Value};
// The typed literal renderer lives in `sqlvalue` (shared with the desktop
// GUI's grid editor); re-exported here for backwards compatibility.
pub use crate::sqlvalue::literal;

/// Whether to emit plain inserts or insert-or-update (UPSERT) statements.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// `INSERT INTO … VALUES …` only.
    Insert,
    /// Insert-or-update keyed on the primary key (dialect-specific form).
    Upsert,
}

/// Options controlling SQL generation.
#[derive(Clone, Copy, Debug)]
pub struct Options {
    pub dialect: Dialect,
    pub mode: Mode,
    /// Rows per generated statement (multi-row `VALUES`). Minimum 1.
    pub rows_per_statement: usize,
}

/// Parse `reader` (CSV with a header row) against `schema` and render SQL.
///
/// Returns the SQL text (statements separated by newlines). Returns an empty
/// string when the CSV has no data rows.
pub fn csv_to_sql(reader: impl Read, schema: &TableSchema, opts: &Options) -> Result<String> {
    let rows = parse_csv(reader, schema)?;
    render(schema, &rows, opts)
}

/// Parse the CSV into schema-typed, column-ordered rows.
fn parse_csv(reader: impl Read, schema: &TableSchema) -> Result<Vec<Vec<Value>>> {
    let mut rdr = csv::ReaderBuilder::new()
        .has_headers(true)
        .flexible(true)
        .from_reader(reader);

    let headers: Vec<String> = rdr
        .headers()
        .map_err(|e| Error::config(format!("cannot read CSV header: {e}")))?
        .iter()
        .map(|h| h.trim().to_string())
        .collect();

    // Warn-by-erroring if a header doesn't map to any schema column? We instead
    // ignore unknown headers (the converter only reads known columns), which is
    // forgiving for CSVs carrying extra fields.

    let mut out = Vec::new();
    for (i, record) in rdr.records().enumerate() {
        let record = record.map_err(|e| Error::config(format!("CSV row {}: {e}", i + 1)))?;
        let mut row = Row::new();
        for (h, cell) in headers.iter().zip(record.iter()) {
            // Empty cell -> leave the column unset so it converts to NULL.
            if !cell.is_empty() {
                row.insert(h.clone(), Value::String(cell.to_string()));
            }
        }
        out.push(convert_row(&row, schema)?);
    }
    Ok(out)
}

/// Render typed rows as SQL statements.
fn render(schema: &TableSchema, rows: &[Vec<Value>], opts: &Options) -> Result<String> {
    if rows.is_empty() {
        return Ok(String::new());
    }
    let d = opts.dialect;
    let table = d.quote_ident(&schema.table);
    let cols = schema.column_names();
    let col_list = cols
        .iter()
        .map(|c| d.quote_ident(c))
        .collect::<Vec<_>>()
        .join(", ");

    let chunk = opts.rows_per_statement.max(1);
    let mut stmts = Vec::new();
    for batch in rows.chunks(chunk) {
        let tuples = batch
            .iter()
            .map(|row| {
                let vals = row
                    .iter()
                    .map(|v| literal(d, v))
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("({vals})")
            })
            .collect::<Vec<_>>();
        stmts.push(match opts.mode {
            Mode::Insert => {
                format!(
                    "INSERT INTO {table} ({col_list}) VALUES {};",
                    tuples.join(", ")
                )
            }
            Mode::Upsert => upsert_statement(d, schema, &table, &cols, &col_list, &tuples)?,
        });
    }
    Ok(stmts.join("\n"))
}

/// Build one dialect-specific UPSERT statement from already-rendered value
/// tuples.
fn upsert_statement(
    d: Dialect,
    schema: &TableSchema,
    table: &str,
    cols: &[String],
    col_list: &str,
    tuples: &[String],
) -> Result<String> {
    let values = tuples.join(", ");
    let pk = schema
        .primary_key
        .iter()
        .map(|k| d.quote_ident(k))
        .collect::<Vec<_>>()
        .join(", ");
    let non_pk: Vec<&String> = cols.iter().filter(|c| !schema.is_primary_key(c)).collect();

    let sql = match d {
        // SQLite's UPSERT syntax is PostgreSQL's, `excluded` pseudo-table
        // included — see `client::sql::upsert_conflict_clause`.
        Dialect::Postgres | Dialect::Sqlite => {
            let tail = if non_pk.is_empty() {
                format!("ON CONFLICT ({pk}) DO NOTHING")
            } else {
                let sets = non_pk
                    .iter()
                    .map(|c| {
                        let q = d.quote_ident(c);
                        format!("{q} = EXCLUDED.{q}")
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("ON CONFLICT ({pk}) DO UPDATE SET {sets}")
            };
            format!("INSERT INTO {table} ({col_list}) VALUES {values} {tail};")
        }
        Dialect::MySql => {
            let tail = if non_pk.is_empty() {
                let k = d.quote_ident(&schema.primary_key[0]);
                format!("ON DUPLICATE KEY UPDATE {k} = {k}")
            } else {
                let sets = non_pk
                    .iter()
                    .map(|c| {
                        let q = d.quote_ident(c);
                        format!("{q} = VALUES({q})")
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("ON DUPLICATE KEY UPDATE {sets}")
            };
            format!("INSERT INTO {table} ({col_list}) VALUES {values} {tail};")
        }
        // Spanner GoogleSQL DML supports INSERT OR UPDATE.
        Dialect::Spanner => {
            format!("INSERT OR UPDATE INTO {table} ({col_list}) VALUES {values};")
        }
        Dialect::SqlServer => {
            let on = schema
                .primary_key
                .iter()
                .map(|k| {
                    let q = d.quote_ident(k);
                    format!("tgt.{q} = src.{q}")
                })
                .collect::<Vec<_>>()
                .join(" AND ");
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
            let ins_vals = cols
                .iter()
                .map(|c| format!("src.{}", d.quote_ident(c)))
                .collect::<Vec<_>>()
                .join(", ");
            format!(
                "MERGE INTO {table} AS tgt USING (VALUES {values}) AS src ({col_list}) ON {on} \
                 {matched}WHEN NOT MATCHED THEN INSERT ({col_list}) VALUES ({ins_vals});"
            )
        }
        // BigQuery is read-only in this tool; literal-MERGE generation is not
        // provided. Use `--mode insert` for BigQuery.
        Dialect::BigQuery => {
            return Err(Error::unsupported("BigQuery", "csv upsert"));
        }
    };
    Ok(sql)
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
                Column {
                    name: "active".into(),
                    data_type: DataType::Bool,
                    nullable: true,
                },
            ],
            primary_key: vec!["id".into()],
        }
    }

    fn opts(dialect: Dialect, mode: Mode) -> Options {
        Options {
            dialect,
            mode,
            rows_per_statement: 100,
        }
    }

    // NOTE: the literal-rendering tests moved with the renderer to
    // `crate::sqlvalue` (shared with the desktop GUI's grid editor).

    #[test]
    fn insert_postgres() {
        let csv = "id,name,active\n1,Alice,true\n2,,false\n";
        let sql = csv_to_sql(
            csv.as_bytes(),
            &schema(),
            &opts(Dialect::Postgres, Mode::Insert),
        )
        .unwrap();
        assert_eq!(
            sql,
            "INSERT INTO \"users\" (\"id\", \"name\", \"active\") \
             VALUES (1, 'Alice', TRUE), (2, NULL, FALSE);"
        );
    }

    #[test]
    fn upsert_postgres() {
        let csv = "id,name,active\n1,Alice,true\n";
        let sql = csv_to_sql(
            csv.as_bytes(),
            &schema(),
            &opts(Dialect::Postgres, Mode::Upsert),
        )
        .unwrap();
        assert_eq!(
            sql,
            "INSERT INTO \"users\" (\"id\", \"name\", \"active\") VALUES (1, 'Alice', TRUE) \
             ON CONFLICT (\"id\") DO UPDATE SET \"name\" = EXCLUDED.\"name\", \
             \"active\" = EXCLUDED.\"active\";"
        );
    }

    #[test]
    fn upsert_mysql() {
        let csv = "id,name,active\n7,Bob,false\n";
        let sql = csv_to_sql(
            csv.as_bytes(),
            &schema(),
            &opts(Dialect::MySql, Mode::Upsert),
        )
        .unwrap();
        assert_eq!(
            sql,
            "INSERT INTO `users` (`id`, `name`, `active`) VALUES (7, 'Bob', 0) \
             ON DUPLICATE KEY UPDATE `name` = VALUES(`name`), `active` = VALUES(`active`);"
        );
    }

    #[test]
    fn upsert_spanner_uses_insert_or_update() {
        let csv = "id,name,active\n3,Cara,true\n";
        let sql = csv_to_sql(
            csv.as_bytes(),
            &schema(),
            &opts(Dialect::Spanner, Mode::Upsert),
        )
        .unwrap();
        assert_eq!(
            sql,
            "INSERT OR UPDATE INTO `users` (`id`, `name`, `active`) VALUES (3, 'Cara', TRUE);"
        );
    }

    #[test]
    fn upsert_sqlserver_uses_merge() {
        let csv = "id,name,active\n5,Dan,true\n";
        let sql = csv_to_sql(
            csv.as_bytes(),
            &schema(),
            &opts(Dialect::SqlServer, Mode::Upsert),
        )
        .unwrap();
        assert!(sql.starts_with("MERGE INTO [users] AS tgt USING (VALUES (5, N'Dan', 1))"));
        assert!(sql.contains("WHEN MATCHED THEN UPDATE SET tgt.[name] = src.[name]"));
        assert!(sql.contains("WHEN NOT MATCHED THEN INSERT"));
    }

    #[test]
    fn bigquery_upsert_is_unsupported() {
        let csv = "id,name,active\n1,A,true\n";
        let err = csv_to_sql(
            csv.as_bytes(),
            &schema(),
            &opts(Dialect::BigQuery, Mode::Upsert),
        );
        assert!(err.is_err());
    }

    #[test]
    fn missing_required_column_errors() {
        // `id` is NOT NULL; a row with empty id should fail conversion.
        let csv = "id,name,active\n,Alice,true\n";
        let err = csv_to_sql(
            csv.as_bytes(),
            &schema(),
            &opts(Dialect::Postgres, Mode::Insert),
        );
        assert!(err.is_err());
    }

    #[test]
    fn empty_csv_yields_empty_sql() {
        let csv = "id,name,active\n";
        let sql = csv_to_sql(
            csv.as_bytes(),
            &schema(),
            &opts(Dialect::Postgres, Mode::Insert),
        )
        .unwrap();
        assert!(sql.is_empty());
    }
}
