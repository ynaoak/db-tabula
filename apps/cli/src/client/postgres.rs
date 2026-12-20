//! PostgreSQL client (full [`DbClient`]) backed by `sqlx`.

use sqlx::postgres::{PgConnectOptions, PgPool, PgPoolOptions, PgRow};
use sqlx::types::chrono::{DateTime, NaiveDate, NaiveDateTime, Utc};
use sqlx::types::BigDecimal;
use sqlx::{Column as _, Row as _, TypeInfo, ValueRef};
use std::str::FromStr;

use crate::error::{Error, Result};
use crate::model::{
    Column, DataType, Dialect, ForeignKeyInfo, IndexInfo, Row, TableDetails, TableSchema, Value,
};

use super::sql::{delete_sql, upsert_sql};
use super::{pgbinary, reject_multi_statement, DbClient, RowSink, TableInfo};
use futures_util::TryStreamExt;

type PgQuery<'q> = sqlx::query::Query<'q, sqlx::Postgres, sqlx::postgres::PgArguments>;

/// [`DbClient::list_tables`] query: base tables in any user schema (system
/// catalogs excluded).
const LIST_TABLES_SQL: &str = "SELECT table_schema, table_name \
     FROM information_schema.tables \
     WHERE table_type = 'BASE TABLE' \
       AND table_schema NOT IN ('pg_catalog', 'information_schema') \
     ORDER BY table_schema, table_name";

/// A PostgreSQL-backed client over a connection pool.
pub struct PostgresClient {
    pool: PgPool,
    label: String,
}

impl PostgresClient {
    /// Connect to `url` (a `postgres://…` connection string), opening a pool of
    /// up to `max_connections`.
    pub async fn connect(url: &str, max_connections: u32) -> Result<PostgresClient> {
        super::warn_if_tls_unspecified(url, &["sslmode"]);
        let opts = PgConnectOptions::from_str(url).map_err(Error::from)?;
        let label = format!(
            "Postgres({}:{}/{})",
            opts.get_host(),
            opts.get_port(),
            opts.get_database().unwrap_or("")
        );
        let pool = PgPoolOptions::new()
            .max_connections(max_connections.max(1))
            .connect_with(opts)
            .await?;
        Ok(PostgresClient { pool, label })
    }
}

impl DbClient for PostgresClient {
    fn name(&self) -> String {
        self.label.clone()
    }

    fn dialect(&self) -> Dialect {
        Dialect::Postgres
    }

    async fn connect(&self) -> Result<()> {
        sqlx::query("SELECT 1").execute(&self.pool).await?;
        Ok(())
    }

    async fn read_schema(&self, table: &str) -> Result<TableSchema> {
        let col_rows = sqlx::query(
            "SELECT column_name, udt_name, is_nullable \
             FROM information_schema.columns \
             WHERE table_name = $1 AND table_schema = current_schema() \
             ORDER BY ordinal_position",
        )
        .bind(table)
        .fetch_all(&self.pool)
        .await?;

        // A missing table yields zero columns. Return early — querying the PK
        // below casts the name to `regclass`, which errors for a nonexistent
        // relation; reporting `TableNotFound` instead lets `migrate`/`diff`
        // treat it as "needs creating".
        if col_rows.is_empty() {
            return Err(Error::table_not_found(table));
        }

        let mut columns = Vec::new();
        for row in &col_rows {
            let name: String = row.try_get("column_name")?;
            let udt: String = row.try_get("udt_name")?;
            let nullable: String = row.try_get("is_nullable")?;
            columns.push(Column {
                name,
                data_type: DataType::parse_postgres(&udt)?,
                nullable: nullable.eq_ignore_ascii_case("YES"),
            });
        }

        let pk_rows = sqlx::query(
            "SELECT a.attname AS name \
             FROM pg_index i \
             JOIN pg_attribute a ON a.attrelid = i.indrelid AND a.attnum = ANY(i.indkey) \
             WHERE i.indrelid = $1::regclass AND i.indisprimary \
             ORDER BY array_position(i.indkey, a.attnum)",
        )
        .bind(table)
        .fetch_all(&self.pool)
        .await?;
        let primary_key = pk_rows
            .iter()
            .map(|r| r.try_get::<String, _>("name").map_err(Error::from))
            .collect::<Result<Vec<_>>>()?;

        let schema = TableSchema {
            table: table.to_string(),
            columns,
            primary_key,
        };
        schema.validate()?;
        Ok(schema)
    }

    async fn table_details(&self, table: &str) -> Result<TableDetails> {
        // Indexes: pg_index rows for the relation, with the key columns
        // resolved through pg_attribute in index-key order. An expression
        // term has no pg_attribute row (its attnum in indkey is 0), so it
        // simply contributes no column; when that leaves the list empty the
        // full definition text is attached as the note instead.
        let ix_rows = sqlx::query(
            "SELECT i.relname AS name, ix.indisunique AS uniq, \
                    ix.indisprimary AS is_pk, \
                    pg_get_indexdef(ix.indexrelid) AS def, \
                    ARRAY(SELECT a.attname::text \
                            FROM unnest(ix.indkey) WITH ORDINALITY AS k(attnum, ord) \
                            JOIN pg_attribute a \
                              ON a.attrelid = ix.indrelid AND a.attnum = k.attnum \
                           ORDER BY k.ord) AS cols \
             FROM pg_index ix \
             JOIN pg_class i ON i.oid = ix.indexrelid \
             WHERE ix.indrelid = $1::regclass \
             ORDER BY i.relname",
        )
        .bind(table)
        .fetch_all(&self.pool)
        .await?;

        let mut indexes = Vec::with_capacity(ix_rows.len());
        for row in &ix_rows {
            let name: String = row.try_get("name")?;
            let unique: bool = row.try_get("uniq")?;
            let is_pk: bool = row.try_get("is_pk")?;
            let def: String = row.try_get("def")?;
            let columns: Vec<String> = row.try_get("cols")?;
            let note = if is_pk {
                Some("primary key".to_string())
            } else if columns.is_empty() {
                // Pure expression index — the column list cannot describe
                // it, so show the definition's expression part.
                Some(def)
            } else {
                None
            };
            indexes.push(IndexInfo {
                name,
                columns,
                unique,
                note,
            });
        }

        // Foreign keys: pg_constraint holds the column-number arrays for
        // both sides; unnest WITH ORDINALITY keeps composite-key order.
        let fk_rows = sqlx::query(
            "SELECT c.conname AS name, \
                    c.confrelid::regclass::text AS ref_table, \
                    ARRAY(SELECT a.attname::text \
                            FROM unnest(c.conkey) WITH ORDINALITY AS k(attnum, ord) \
                            JOIN pg_attribute a \
                              ON a.attrelid = c.conrelid AND a.attnum = k.attnum \
                           ORDER BY k.ord) AS cols, \
                    ARRAY(SELECT a.attname::text \
                            FROM unnest(c.confkey) WITH ORDINALITY AS k(attnum, ord) \
                            JOIN pg_attribute a \
                              ON a.attrelid = c.confrelid AND a.attnum = k.attnum \
                           ORDER BY k.ord) AS ref_cols \
             FROM pg_constraint c \
             WHERE c.conrelid = $1::regclass AND c.contype = 'f' \
             ORDER BY c.conname",
        )
        .bind(table)
        .fetch_all(&self.pool)
        .await?;

        let mut foreign_keys = Vec::with_capacity(fk_rows.len());
        for row in &fk_rows {
            foreign_keys.push(ForeignKeyInfo {
                name: Some(row.try_get("name")?),
                columns: row.try_get("cols")?,
                ref_table: row.try_get("ref_table")?,
                ref_columns: row.try_get("ref_cols")?,
            });
        }

        Ok(TableDetails {
            indexes,
            foreign_keys,
        })
    }

    async fn list_tables(&self) -> Result<Vec<TableInfo>> {
        let rows = sqlx::query(LIST_TABLES_SQL).fetch_all(&self.pool).await?;
        let mut out = Vec::with_capacity(rows.len());
        for row in &rows {
            let schema: String = row.try_get("table_schema")?;
            let name: String = row.try_get("table_name")?;
            out.push(TableInfo {
                schema: Some(schema),
                name,
            });
        }
        Ok(out)
    }

    async fn explain(&self, sql: &str) -> Result<String> {
        reject_multi_statement(sql)?;
        // Not `EXPLAIN ANALYZE` — this must never execute the statement, only
        // plan it.
        let rows = sqlx::query(&format!("EXPLAIN {sql}"))
            .fetch_all(&self.pool)
            .await?;
        let mut lines = Vec::with_capacity(rows.len());
        for row in &rows {
            // EXPLAIN's single output column (`QUERY PLAN`) is addressed by
            // position, since its name is not a stable identifier to bind by.
            lines.push(row.try_get::<String, _>(0)?);
        }
        Ok(lines.join("\n"))
    }

    async fn query(&self, sql: &str) -> Result<Vec<Row>> {
        let rows = sqlx::query(sql).fetch_all(&self.pool).await?;
        let mut out = Vec::with_capacity(rows.len());
        for row in &rows {
            let mut r = Row::new();
            for (i, col) in row.columns().iter().enumerate() {
                r.insert(col.name().to_string(), decode_pg(row, i)?);
            }
            out.push(r);
        }
        Ok(out)
    }

    async fn stream_query<S: RowSink>(
        &self,
        sql: &str,
        chunk_size: usize,
        sink: &mut S,
    ) -> Result<usize> {
        let cs = chunk_size.max(1);
        let mut stream = sqlx::query(sql).fetch(&self.pool);
        let mut total = 0usize;
        let mut buf: Vec<Row> = Vec::with_capacity(cs);
        while let Some(row) = stream.try_next().await? {
            let mut r = Row::new();
            for (i, col) in row.columns().iter().enumerate() {
                r.insert(col.name().to_string(), decode_pg(&row, i)?);
            }
            buf.push(r);
            total += 1;
            if buf.len() >= cs {
                sink.receive(std::mem::take(&mut buf)).await?;
                buf = Vec::with_capacity(cs);
            }
        }
        if !buf.is_empty() {
            sink.receive(buf).await?;
        }
        Ok(total)
    }

    async fn execute(&self, statements: &[String]) -> Result<()> {
        for stmt in statements {
            sqlx::query(stmt).execute(&self.pool).await?;
        }
        Ok(())
    }

    fn supports_atomic(&self) -> bool {
        true
    }

    /// One transaction over the whole batch: a failure on any statement rolls
    /// the earlier ones back rather than leaving the row set half-written.
    async fn execute_atomic(&self, statements: &[String]) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        for stmt in statements {
            sqlx::query(stmt).execute(&mut *tx).await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Runs the batch in a transaction and rolls it back, so the row count is
    /// the database's own and nothing is written.
    async fn preview_write(&self, statements: &[String]) -> Result<u64> {
        let mut tx = self.pool.begin().await?;
        let mut affected = 0u64;
        for stmt in statements {
            affected += sqlx::query(stmt).execute(&mut *tx).await?.rows_affected();
        }
        tx.rollback().await?;
        Ok(affected)
    }

    async fn upsert(
        &self,
        schema: &TableSchema,
        rows: &[Vec<Value>],
        batch_size: usize,
    ) -> Result<u64> {
        if rows.is_empty() {
            return Ok(0);
        }
        let dtypes: Vec<&DataType> = schema.columns.iter().map(|c| &c.data_type).collect();
        let mut written = 0u64;
        for chunk in rows.chunks(batch_size.max(1)) {
            let sql = upsert_sql(Dialect::Postgres, schema, chunk.len());
            let mut q = sqlx::query(&sql);
            for row in chunk {
                for (dt, v) in dtypes.iter().zip(row) {
                    q = bind_pg(q, dt, v)?;
                }
            }
            q.execute(&self.pool).await?;
            written += chunk.len() as u64;
        }
        Ok(written)
    }

    async fn delete(
        &self,
        schema: &TableSchema,
        keys: &[Vec<Value>],
        batch_size: usize,
    ) -> Result<u64> {
        if keys.is_empty() {
            return Ok(0);
        }
        let key_types: Vec<&DataType> = schema
            .primary_key
            .iter()
            .map(|k| &schema.column(k).expect("validated pk").data_type)
            .collect();
        let mut deleted = 0u64;
        for chunk in keys.chunks(batch_size.max(1)) {
            let sql = delete_sql(Dialect::Postgres, schema, chunk.len());
            let mut q = sqlx::query(&sql);
            for key in chunk {
                for (dt, v) in key_types.iter().zip(key) {
                    q = bind_pg(q, dt, v)?;
                }
            }
            deleted += q.execute(&self.pool).await?.rows_affected();
        }
        Ok(deleted)
    }
}

/// Bind one neutral [`Value`] onto a PostgreSQL query. `NULL`s are bound with
/// the Rust type matching the target column so the protocol type lines up.
fn bind_pg<'q>(q: PgQuery<'q>, dt: &DataType, v: &Value) -> Result<PgQuery<'q>> {
    let q = match v {
        Value::Null => match dt {
            DataType::Bool => q.bind(None::<bool>),
            DataType::Int64 => q.bind(None::<i64>),
            DataType::Float64 => q.bind(None::<f64>),
            DataType::Numeric => q.bind(None::<BigDecimal>),
            DataType::String => q.bind(None::<String>),
            DataType::Bytes => q.bind(None::<Vec<u8>>),
            DataType::Date => q.bind(None::<NaiveDate>),
            DataType::Timestamp => q.bind(None::<DateTime<Utc>>),
            DataType::Json | DataType::Array(_) => q.bind(None::<serde_json::Value>),
        },
        Value::Bool(b) => q.bind(*b),
        Value::Int64(i) => q.bind(*i),
        Value::Float64(f) => q.bind(*f),
        Value::Numeric(s) => q.bind(parse_decimal(s)?),
        Value::String(s) => q.bind(s.clone()),
        Value::Bytes(b) => q.bind(b.clone()),
        Value::Date(s) => q.bind(parse_date(s)?),
        Value::Timestamp(s) => q.bind(parse_timestamp(s)?),
        Value::Json(j) => q.bind(j.clone()),
        Value::Array(items) => q.bind(array_to_json(items)),
    };
    Ok(q)
}

/// Decode column `i` of a PostgreSQL row into a neutral [`Value`].
fn decode_pg(row: &PgRow, i: usize) -> Result<Value> {
    if row.try_get_raw(i)?.is_null() {
        return Ok(Value::Null);
    }
    let name = row.column(i).type_info().name().to_ascii_uppercase();
    let v = match name.as_str() {
        "BOOL" => Value::Bool(row.try_get::<bool, _>(i)?),
        "INT2" => Value::Int64(row.try_get::<i16, _>(i)? as i64),
        "INT4" => Value::Int64(row.try_get::<i32, _>(i)? as i64),
        "INT8" => Value::Int64(row.try_get::<i64, _>(i)?),
        "FLOAT4" => Value::Float64(row.try_get::<f32, _>(i)? as f64),
        "FLOAT8" => Value::Float64(row.try_get::<f64, _>(i)?),
        "NUMERIC" => Value::Numeric(row.try_get::<BigDecimal, _>(i)?.to_string()),
        "BYTEA" => Value::Bytes(row.try_get::<Vec<u8>, _>(i)?),
        "DATE" => Value::Date(row.try_get::<NaiveDate, _>(i)?.to_string()),
        "TIMESTAMPTZ" => Value::Timestamp(row.try_get::<DateTime<Utc>, _>(i)?.to_rfc3339()),
        "TIMESTAMP" => Value::Timestamp(row.try_get::<NaiveDateTime, _>(i)?.and_utc().to_rfc3339()),
        "JSON" | "JSONB" => Value::Json(row.try_get::<serde_json::Value, _>(i)?),
        "TEXT" | "VARCHAR" | "BPCHAR" | "NAME" => Value::String(row.try_get::<String, _>(i)?),
        // Everything else — uuid, inet, interval, time, enums, arrays, domains,
        // extension types — goes through the wire-format decoders, which
        // always produce a value. Reading these as `String` is what used to
        // fail the entire query over one unmodelled column.
        _ => pgbinary::decode(row.try_get_raw(i)?, &name),
    };
    Ok(v)
}

fn parse_decimal(s: &str) -> Result<BigDecimal> {
    BigDecimal::from_str(s).map_err(|e| Error::convert("numeric", e))
}

fn parse_date(s: &str) -> Result<NaiveDate> {
    NaiveDate::parse_from_str(s, "%Y-%m-%d").map_err(|e| Error::convert("date", e))
}

fn parse_timestamp(s: &str) -> Result<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(s)
        .map(|dt| dt.with_timezone(&Utc))
        .map_err(|e| Error::convert("timestamp", e))
}

fn array_to_json(items: &[Value]) -> serde_json::Value {
    serde_json::Value::Array(items.iter().map(value_to_json).collect())
}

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
        Value::Array(items) => array_to_json(items),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_tables_sql_excludes_system_schemas_and_orders_output() {
        let sql = LIST_TABLES_SQL.to_ascii_uppercase();
        assert!(sql.contains("BASE TABLE"));
        assert!(sql.contains("PG_CATALOG"));
        assert!(sql.contains("INFORMATION_SCHEMA"));
        assert!(sql.contains("ORDER BY TABLE_SCHEMA, TABLE_NAME"));
    }
}
