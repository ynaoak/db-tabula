//! MySQL client (full [`DbClient`]) backed by `sqlx`.

use sqlx::mysql::{MySqlConnectOptions, MySqlPool, MySqlPoolOptions, MySqlRow};
use sqlx::types::chrono::{DateTime, NaiveDate, NaiveDateTime, Utc};
use sqlx::types::BigDecimal;
use sqlx::{Column as _, Row as _, TypeInfo, ValueRef};
use std::str::FromStr;

use crate::error::{Error, Result};
use crate::model::{
    Column, DataType, Dialect, ForeignKeyInfo, IndexInfo, Row, TableDetails, TableSchema, Value,
};

use super::sql::{delete_sql, upsert_sql};
use super::{reject_multi_statement, DbClient, RowSink, TableInfo};
use futures_util::TryStreamExt;

type MyQuery<'q> = sqlx::query::Query<'q, sqlx::MySql, sqlx::mysql::MySqlArguments>;

/// [`DbClient::list_tables`] query: base tables in the connected database.
/// MySQL connections here are single-database, so there is no further schema
/// to report (see [`TableInfo::schema`]).
const LIST_TABLES_SQL: &str = "SELECT TABLE_NAME \
     FROM information_schema.TABLES \
     WHERE TABLE_SCHEMA = DATABASE() AND TABLE_TYPE = 'BASE TABLE' \
     ORDER BY TABLE_NAME";

/// Maximum characters per column in [`DbClient::explain`]'s rendered table —
/// wide enough for `EXPLAIN`'s `Extra` column without wrapping most plans.
const EXPLAIN_MAX_COL_WIDTH: usize = 60;

/// A MySQL-backed client over a connection pool.
pub struct MySqlClient {
    pool: MySqlPool,
    label: String,
}

impl MySqlClient {
    /// Connect to `url` (a `mysql://…` connection string), opening a pool of up
    /// to `max_connections`.
    pub async fn connect(url: &str, max_connections: u32) -> Result<MySqlClient> {
        super::warn_if_tls_unspecified(url, &["ssl-mode", "sslmode"]);
        let opts = MySqlConnectOptions::from_str(url).map_err(Error::from)?;
        let label = format!(
            "MySql({}:{}/{})",
            opts.get_host(),
            opts.get_port(),
            opts.get_database().unwrap_or("")
        );
        let pool = MySqlPoolOptions::new()
            .max_connections(max_connections.max(1))
            .connect_with(opts)
            .await?;
        Ok(MySqlClient { pool, label })
    }
}

impl DbClient for MySqlClient {
    fn name(&self) -> String {
        self.label.clone()
    }

    fn dialect(&self) -> Dialect {
        Dialect::MySql
    }

    async fn connect(&self) -> Result<()> {
        sqlx::query("SELECT 1").execute(&self.pool).await?;
        Ok(())
    }

    async fn read_schema(&self, table: &str) -> Result<TableSchema> {
        let col_rows = sqlx::query(
            "SELECT COLUMN_NAME, COLUMN_TYPE, IS_NULLABLE \
             FROM information_schema.COLUMNS \
             WHERE TABLE_NAME = ? AND TABLE_SCHEMA = DATABASE() \
             ORDER BY ORDINAL_POSITION",
        )
        .bind(table)
        .fetch_all(&self.pool)
        .await?;

        if col_rows.is_empty() {
            return Err(Error::table_not_found(table));
        }

        let mut columns = Vec::new();
        for row in &col_rows {
            let name: String = row.try_get("COLUMN_NAME")?;
            let col_type: String = row.try_get("COLUMN_TYPE")?;
            let nullable: String = row.try_get("IS_NULLABLE")?;
            columns.push(Column {
                name,
                data_type: DataType::parse_mysql(&col_type)?,
                nullable: nullable.eq_ignore_ascii_case("YES"),
            });
        }

        let pk_rows = sqlx::query(
            "SELECT COLUMN_NAME \
             FROM information_schema.KEY_COLUMN_USAGE \
             WHERE TABLE_NAME = ? AND TABLE_SCHEMA = DATABASE() \
             AND CONSTRAINT_NAME = 'PRIMARY' \
             ORDER BY ORDINAL_POSITION",
        )
        .bind(table)
        .fetch_all(&self.pool)
        .await?;
        let primary_key = pk_rows
            .iter()
            .map(|r| r.try_get::<String, _>("COLUMN_NAME").map_err(Error::from))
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
        // Indexes: one STATISTICS row per index column, SEQ_IN_INDEX keeping
        // key order. COLUMN_NAME is NULL for a functional index term (MySQL
        // 8) — shown as the literal "(expression)". The EXPRESSION column
        // itself is not selected: MariaDB's information_schema lacks it, and
        // this client speaks to both.
        let ix_rows = sqlx::query(
            "SELECT INDEX_NAME, NON_UNIQUE, COLUMN_NAME \
             FROM information_schema.STATISTICS \
             WHERE TABLE_NAME = ? AND TABLE_SCHEMA = DATABASE() \
             ORDER BY INDEX_NAME, SEQ_IN_INDEX",
        )
        .bind(table)
        .fetch_all(&self.pool)
        .await?;

        let mut indexes: Vec<IndexInfo> = Vec::new();
        for row in &ix_rows {
            let name: String = row.try_get("INDEX_NAME")?;
            let non_unique: i64 = row
                .try_get::<i32, _>("NON_UNIQUE")
                .map(i64::from)
                .or_else(|_| row.try_get::<i64, _>("NON_UNIQUE"))?;
            let column: Option<String> = row.try_get("COLUMN_NAME")?;
            if indexes.last().map(|i| i.name.as_str()) != Some(name.as_str()) {
                let note = (name == "PRIMARY").then(|| "primary key".to_string());
                indexes.push(IndexInfo {
                    name,
                    columns: Vec::new(),
                    unique: non_unique == 0,
                    note,
                });
            }
            indexes
                .last_mut()
                .expect("pushed above")
                .columns
                .push(column.unwrap_or_else(|| "(expression)".to_string()));
        }

        // Foreign keys: KEY_COLUMN_USAGE rows that reference another table,
        // grouped by constraint name in ordinal order.
        let fk_rows = sqlx::query(
            "SELECT CONSTRAINT_NAME, COLUMN_NAME, \
                    REFERENCED_TABLE_NAME, REFERENCED_COLUMN_NAME \
             FROM information_schema.KEY_COLUMN_USAGE \
             WHERE TABLE_NAME = ? AND TABLE_SCHEMA = DATABASE() \
               AND REFERENCED_TABLE_NAME IS NOT NULL \
             ORDER BY CONSTRAINT_NAME, ORDINAL_POSITION",
        )
        .bind(table)
        .fetch_all(&self.pool)
        .await?;

        let mut foreign_keys: Vec<ForeignKeyInfo> = Vec::new();
        for row in &fk_rows {
            let name: String = row.try_get("CONSTRAINT_NAME")?;
            let column: String = row.try_get("COLUMN_NAME")?;
            let ref_table: String = row.try_get("REFERENCED_TABLE_NAME")?;
            let ref_column: String = row.try_get("REFERENCED_COLUMN_NAME")?;
            if foreign_keys.last().and_then(|f| f.name.as_deref()) != Some(name.as_str()) {
                foreign_keys.push(ForeignKeyInfo {
                    name: Some(name),
                    columns: Vec::new(),
                    ref_table,
                    ref_columns: Vec::new(),
                });
            }
            let fk = foreign_keys.last_mut().expect("pushed above");
            fk.columns.push(column);
            fk.ref_columns.push(ref_column);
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
            let name: String = row.try_get("TABLE_NAME")?;
            out.push(TableInfo { schema: None, name });
        }
        Ok(out)
    }

    async fn explain(&self, sql: &str) -> Result<String> {
        reject_multi_statement(sql)?;
        // MySQL's `EXPLAIN` returns a multi-column result set (unlike
        // Postgres's single text column), so render it through the same
        // aligned-table renderer the `query` command uses.
        let rows = self.query(&format!("EXPLAIN {sql}")).await?;
        crate::query::render(
            &rows,
            crate::query::Format::Table,
            false,
            EXPLAIN_MAX_COL_WIDTH,
        )
    }

    async fn query(&self, sql: &str) -> Result<Vec<Row>> {
        let rows = sqlx::query(sql).fetch_all(&self.pool).await?;
        let mut out = Vec::with_capacity(rows.len());
        for row in &rows {
            let mut r = Row::new();
            for (i, col) in row.columns().iter().enumerate() {
                r.insert(col.name().to_string(), decode_mysql(row, i)?);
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
                r.insert(col.name().to_string(), decode_mysql(&row, i)?);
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
            let sql = upsert_sql(Dialect::MySql, schema, chunk.len());
            let mut q = sqlx::query(&sql);
            for row in chunk {
                for (dt, v) in dtypes.iter().zip(row) {
                    q = bind_mysql(q, dt, v)?;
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
            let sql = delete_sql(Dialect::MySql, schema, chunk.len());
            let mut q = sqlx::query(&sql);
            for key in chunk {
                for (dt, v) in key_types.iter().zip(key) {
                    q = bind_mysql(q, dt, v)?;
                }
            }
            deleted += q.execute(&self.pool).await?.rows_affected();
        }
        Ok(deleted)
    }
}

/// Bind one neutral [`Value`] onto a MySQL query. MySQL has no zoned timestamp,
/// so timestamps are bound as `DATETIME` (UTC, naive).
fn bind_mysql<'q>(q: MyQuery<'q>, dt: &DataType, v: &Value) -> Result<MyQuery<'q>> {
    let q = match v {
        Value::Null => match dt {
            DataType::Bool => q.bind(None::<bool>),
            DataType::Int64 => q.bind(None::<i64>),
            DataType::Float64 => q.bind(None::<f64>),
            DataType::Numeric => q.bind(None::<BigDecimal>),
            DataType::String => q.bind(None::<String>),
            DataType::Bytes => q.bind(None::<Vec<u8>>),
            DataType::Date => q.bind(None::<NaiveDate>),
            DataType::Timestamp => q.bind(None::<NaiveDateTime>),
            DataType::Json | DataType::Array(_) => q.bind(None::<serde_json::Value>),
        },
        Value::Bool(b) => q.bind(*b),
        Value::Int64(i) => q.bind(*i),
        Value::Float64(f) => q.bind(*f),
        Value::Numeric(s) => q.bind(parse_decimal(s)?),
        Value::String(s) => q.bind(s.clone()),
        Value::Bytes(b) => q.bind(b.clone()),
        Value::Date(s) => q.bind(parse_date(s)?),
        Value::Timestamp(s) => q.bind(parse_naive_timestamp(s)?),
        Value::Json(j) => q.bind(j.clone()),
        Value::Array(items) => q.bind(array_to_json(items)),
    };
    Ok(q)
}

/// Decode column `i` of a MySQL row into a neutral [`Value`].
fn decode_mysql(row: &MySqlRow, i: usize) -> Result<Value> {
    if row.try_get_raw(i)?.is_null() {
        return Ok(Value::Null);
    }
    let name = row.column(i).type_info().name().to_ascii_uppercase();
    let v = if name.contains("INT") {
        Value::Int64(decode_int(row, i)?)
    } else if name == "FLOAT" || name == "DOUBLE" || name == "REAL" {
        Value::Float64(decode_float(row, i)?)
    } else if name.starts_with("DECIMAL") || name == "NEWDECIMAL" || name == "NUMERIC" {
        Value::Numeric(row.try_get::<BigDecimal, _>(i)?.to_string())
    } else if name == "DATE" {
        Value::Date(row.try_get::<NaiveDate, _>(i)?.to_string())
    } else if name == "DATETIME" || name == "TIMESTAMP" {
        decode_mysql_timestamp(row, i)
    } else if name == "JSON" {
        Value::Json(row.try_get::<serde_json::Value, _>(i)?)
    } else if name.contains("BLOB") || name.contains("BINARY") {
        Value::Bytes(row.try_get::<Vec<u8>, _>(i)?)
    } else if name == "TIME" {
        decode_mysql_time(row, i)
    } else if name == "YEAR" || name == "BIT" {
        // Both arrive flagged UNSIGNED, so only the unsigned decoders accept
        // them — the signed ones `decode_int` tries would reject both.
        Value::Int64(row.try_get::<u64, _>(i)? as i64)
    } else if let Ok(s) = row.try_get::<String, _>(i) {
        Value::String(s)
    } else {
        decode_mysql_raw(row, i)
    };
    Ok(v)
}

/// MySQL `TIME`, which sqlx has no decoder for at all.
///
/// The raw fallback keeps the query alive but renders the binary protocol's
/// packed struct as text, and those bytes happen to be valid UTF-8 — so a
/// perfectly ordinary `12:34:56` came back as control characters. Since the
/// layout is fixed and documented, decoding it is barely more work than
/// detecting it.
///
/// Binary layout: a length byte (0, 8 or 12), then sign, a 4-byte
/// little-endian day count, hours, minutes, seconds, and — when the length is
/// 12 — 4 more bytes of microseconds. Days are folded into hours, because
/// MySQL's `TIME` is a signed duration that may exceed 24 hours rather than a
/// clock reading. In the text protocol the buffer is already `12:34:56`, so it
/// passes straight through.
fn decode_mysql_time(row: &MySqlRow, i: usize) -> Value {
    let Ok(bytes) = row.try_get_unchecked::<Vec<u8>, _>(i) else {
        return Value::Null;
    };
    // Text protocol: already rendered by the server.
    if let Ok(text) = std::str::from_utf8(&bytes) {
        if text
            .chars()
            .all(|c| c.is_ascii_digit() || matches!(c, ':' | '.' | '-'))
        {
            return Value::String(text.to_string());
        }
    }
    match mysql_time_from_bytes(&bytes) {
        Some(text) => Value::String(text),
        None => decode_mysql_raw(row, i),
    }
}

/// The binary-protocol `TIME` layout, split out so it is testable without a
/// server. `None` means the buffer does not fit the layout.
fn mysql_time_from_bytes(bytes: &[u8]) -> Option<String> {
    let len = bytes.first().copied()? as usize;
    if len == 0 {
        return Some("00:00:00".to_string());
    }
    if bytes.len() < 9 {
        return None;
    }
    let negative = bytes[1] != 0;
    let days = u32::from_le_bytes([bytes[2], bytes[3], bytes[4], bytes[5]]);
    let hours = days * 24 + bytes[6] as u32;
    let (minutes, seconds) = (bytes[7], bytes[8]);
    let micros = if len >= 12 && bytes.len() >= 13 {
        u32::from_le_bytes([bytes[9], bytes[10], bytes[11], bytes[12]])
    } else {
        0
    };
    let sign = if negative { "-" } else { "" };
    let mut out = format!("{sign}{hours:02}:{minutes:02}:{seconds:02}");
    if micros != 0 {
        out.push_str(format!(".{micros:06}").trim_end_matches('0'));
    }
    Some(out)
}

/// `DATETIME` and `TIMESTAMP` share a wire encoding but not a sqlx decoder.
///
/// `impl Type<MySql> for NaiveDateTime` declares `ColumnType::Datetime` and
/// does **not** override `compatible()`, so the type check accepts only an
/// exact match — asking a `TIMESTAMP` column for a `NaiveDateTime` is a
/// mismatch, and the `?` on it failed the whole query. A `TIMESTAMP` column is
/// about as ordinary as a column gets, so this was every row of many tables.
///
/// `try_get_unchecked` skips that check and runs the same decoder, which is
/// correct here precisely because the protocol encodes both types identically;
/// the check was the only thing standing in the way. The typed call is still
/// tried first so `DATETIME` keeps its ordinary path.
fn decode_mysql_timestamp(row: &MySqlRow, i: usize) -> Value {
    if let Ok(dt) = row.try_get::<NaiveDateTime, _>(i) {
        return Value::Timestamp(dt.and_utc().to_rfc3339());
    }
    if let Ok(dt) = row.try_get_unchecked::<NaiveDateTime, _>(i) {
        return Value::Timestamp(dt.and_utc().to_rfc3339());
    }
    decode_mysql_raw(row, i)
}

/// Last resort for a column type sqlx has no decoder for — MySQL's `TIME`,
/// `SET`, `GEOMETRY`, and anything a future server version adds.
///
/// Reading these as `String` is what used to fail the **entire query** over
/// one unmodelled column. `try_get_unchecked` skips the type-compatibility
/// check and hands the value straight to the decoder, and sqlx's `Vec<u8>`
/// decoder simply takes the value buffer — so this returns the raw bytes
/// whatever the column type is. That is the MySQL counterpart of the
/// PostgreSQL wire-format path in [`super::pgbinary`], which can use
/// `try_get_raw` because `PgValueRef::as_bytes` is public where
/// `MySqlValueRef::as_bytes` is not.
///
/// In MySQL's text protocol the buffer already holds the server's rendering,
/// so a `TIME` reads back as `12:34:56`. In the binary protocol it is a packed
/// struct and shows as bytes — lossy, but the rest of the row still renders,
/// which is the point.
fn decode_mysql_raw(row: &MySqlRow, i: usize) -> Value {
    match row.try_get_unchecked::<Vec<u8>, _>(i) {
        Ok(bytes) => match String::from_utf8(bytes) {
            // Valid UTF-8 is not on its own evidence of text: a packed binary
            // struct can decode cleanly and then render as control characters.
            // Anything carrying them is shown as bytes instead.
            Ok(text)
                if !text
                    .chars()
                    .any(|c| c.is_control() && c != '\n' && c != '\t') =>
            {
                Value::String(text)
            }
            Ok(text) => Value::Bytes(text.into_bytes()),
            Err(e) => Value::Bytes(e.into_bytes()),
        },
        Err(_) => Value::Null,
    }
}

/// MySQL integers span signed/unsigned widths; try them widest-first.
fn decode_int(row: &MySqlRow, i: usize) -> Result<i64> {
    if let Ok(v) = row.try_get::<i64, _>(i) {
        return Ok(v);
    }
    if let Ok(v) = row.try_get::<u64, _>(i) {
        return Ok(v as i64);
    }
    if let Ok(v) = row.try_get::<i32, _>(i) {
        return Ok(v as i64);
    }
    if let Ok(v) = row.try_get::<i16, _>(i) {
        return Ok(v as i64);
    }
    Ok(row.try_get::<i8, _>(i)? as i64)
}

fn decode_float(row: &MySqlRow, i: usize) -> Result<f64> {
    if let Ok(v) = row.try_get::<f64, _>(i) {
        return Ok(v);
    }
    Ok(row.try_get::<f32, _>(i)? as f64)
}

fn parse_decimal(s: &str) -> Result<BigDecimal> {
    BigDecimal::from_str(s).map_err(|e| Error::convert("numeric", e))
}

fn parse_date(s: &str) -> Result<NaiveDate> {
    NaiveDate::parse_from_str(s, "%Y-%m-%d").map_err(|e| Error::convert("date", e))
}

fn parse_naive_timestamp(s: &str) -> Result<NaiveDateTime> {
    DateTime::parse_from_rfc3339(s)
        .map(|dt| dt.with_timezone(&Utc).naive_utc())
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
    fn list_tables_sql_scopes_to_the_connected_database() {
        let sql = LIST_TABLES_SQL.to_ascii_uppercase();
        assert!(sql.contains("BASE TABLE"));
        assert!(sql.contains("TABLE_SCHEMA = DATABASE()"));
        assert!(sql.contains("ORDER BY TABLE_NAME"));
    }

    #[test]
    fn explain_renders_a_multi_column_result_as_an_aligned_table() {
        let mut row = Row::new();
        row.insert("id", Value::Int64(1));
        row.insert("select_type", Value::String("SIMPLE".into()));
        let out = crate::query::render(
            &[row],
            crate::query::Format::Table,
            false,
            EXPLAIN_MAX_COL_WIDTH,
        )
        .unwrap();
        assert!(out.contains("id"));
        assert!(out.contains("select_type"));
        assert!(out.contains("SIMPLE"));
    }

    /// The binary `TIME` layout, decoded without a server. Found by running
    /// the real e2e suite: `12:34:56` was rendering as control characters
    /// because the packed struct happened to be valid UTF-8.
    #[test]
    fn binary_time_decodes_to_a_clock_reading() {
        // len=8, positive, 0 days, 12:34:56
        let b = [8u8, 0, 0, 0, 0, 0, 12, 34, 56];
        assert_eq!(mysql_time_from_bytes(&b), Some("12:34:56".to_string()));
    }

    #[test]
    fn binary_time_folds_days_into_hours_and_keeps_the_sign() {
        // MySQL TIME is a signed duration, not a clock: 2 days + 3h is 51h.
        let b = [8u8, 1, 2, 0, 0, 0, 3, 0, 0];
        assert_eq!(mysql_time_from_bytes(&b), Some("-51:00:00".to_string()));
    }

    #[test]
    fn binary_time_keeps_microseconds_and_trims_their_zeros() {
        let mut b = vec![12u8, 0, 0, 0, 0, 0, 1, 2, 3];
        b.extend_from_slice(&500_000u32.to_le_bytes());
        assert_eq!(mysql_time_from_bytes(&b), Some("01:02:03.5".to_string()));
    }

    #[test]
    fn a_zero_length_time_is_midnight() {
        assert_eq!(mysql_time_from_bytes(&[0u8]), Some("00:00:00".to_string()));
    }

    #[test]
    fn a_truncated_time_buffer_is_not_decoded() {
        assert_eq!(mysql_time_from_bytes(&[8u8, 0, 0]), None);
    }
}
