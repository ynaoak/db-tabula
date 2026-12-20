//! Microsoft SQL Server client (full [`DbClient`]) backed by `tiberius`.
//!
//! sqlx 0.8 dropped SQL Server support, so this backend uses the pure-Rust TDS
//! driver `tiberius` over a single pooled connection (guarded by a mutex, since
//! `tiberius` queries need `&mut`). The connection `url` is a SQL Server ADO
//! string, e.g.
//! `Server=tcp:host,1433;Database=db;User Id=sa;Password=…`.
//!
//! For a self-signed dev server *only* — never in production — you can add
//! `;TrustServerCertificate=true` to skip certificate validation entirely.

use tiberius::numeric::Numeric;
use tiberius::time::chrono::{DateTime, NaiveDate, NaiveDateTime, NaiveTime, Utc};
use tiberius::{Client, ColumnType, Config, Query, Uuid};
use tokio::net::TcpStream;
use tokio::sync::Mutex;
use tokio_util::compat::{Compat, TokioAsyncWriteCompatExt};

use crate::error::{Error, Result};
use crate::model::{
    Column, DataType, Dialect, ForeignKeyInfo, IndexInfo, Row, TableDetails, TableSchema, Value,
};

use super::sql::{delete_sql, merge_sql};
use super::{DbClient, RowSink, TableInfo};
use futures_util::TryStreamExt;
use tiberius::QueryItem;

type Tds = Client<Compat<TcpStream>>;

/// [`DbClient::list_tables`] query: base tables in any schema.
const LIST_TABLES_SQL: &str = "SELECT TABLE_SCHEMA, TABLE_NAME \
     FROM INFORMATION_SCHEMA.TABLES \
     WHERE TABLE_TYPE = 'BASE TABLE' \
     ORDER BY TABLE_SCHEMA, TABLE_NAME";

/// A SQL Server client over a single TDS connection.
pub struct SqlServerClient {
    client: Mutex<Tds>,
    label: String,
}

impl SqlServerClient {
    /// Connect using a SQL Server ADO connection string.
    pub async fn connect(ado: &str) -> Result<SqlServerClient> {
        let config = Config::from_ado_string(ado)?;
        let addr = config.get_addr().to_string();
        let tcp = TcpStream::connect(&addr).await?;
        tcp.set_nodelay(true)?;
        let client = Client::connect(config, tcp.compat_write()).await?;
        Ok(SqlServerClient {
            client: Mutex::new(client),
            label: format!("SqlServer({addr})"),
        })
    }
}

impl DbClient for SqlServerClient {
    fn name(&self) -> String {
        self.label.clone()
    }

    fn dialect(&self) -> Dialect {
        Dialect::SqlServer
    }

    async fn connect(&self) -> Result<()> {
        let mut client = self.client.lock().await;
        client
            .simple_query("SELECT 1")
            .await?
            .into_first_result()
            .await?;
        Ok(())
    }

    async fn read_schema(&self, table: &str) -> Result<TableSchema> {
        let mut client = self.client.lock().await;

        let mut q = Query::new(
            "SELECT COLUMN_NAME, DATA_TYPE, IS_NULLABLE \
             FROM INFORMATION_SCHEMA.COLUMNS \
             WHERE TABLE_NAME = @P1 \
             ORDER BY ORDINAL_POSITION",
        );
        q.bind(table);
        let col_rows = q.query(&mut client).await?.into_first_result().await?;

        if col_rows.is_empty() {
            return Err(Error::table_not_found(table));
        }

        let mut columns = Vec::new();
        for row in &col_rows {
            let name: &str = row.try_get("COLUMN_NAME")?.unwrap_or_default();
            let data_type: &str = row.try_get("DATA_TYPE")?.unwrap_or_default();
            let nullable: &str = row.try_get("IS_NULLABLE")?.unwrap_or_default();
            columns.push(Column {
                name: name.to_string(),
                data_type: DataType::parse_sqlserver(data_type)?,
                nullable: nullable.eq_ignore_ascii_case("YES"),
            });
        }

        let mut pk_q = Query::new(
            "SELECT kcu.COLUMN_NAME \
             FROM INFORMATION_SCHEMA.TABLE_CONSTRAINTS tc \
             JOIN INFORMATION_SCHEMA.KEY_COLUMN_USAGE kcu \
               ON tc.CONSTRAINT_NAME = kcu.CONSTRAINT_NAME \
             WHERE tc.TABLE_NAME = @P1 AND tc.CONSTRAINT_TYPE = 'PRIMARY KEY' \
             ORDER BY kcu.ORDINAL_POSITION",
        );
        pk_q.bind(table);
        let pk_rows = pk_q.query(&mut client).await?.into_first_result().await?;
        let primary_key = pk_rows
            .iter()
            .map(|r| {
                r.try_get::<&str, _>("COLUMN_NAME")
                    .map(|o| o.unwrap_or_default().to_string())
                    .map_err(Error::from)
            })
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
        let mut client = self.client.lock().await;

        // Indexes: sys.indexes joined through sys.index_columns to the
        // column names, in key order. Heaps (type 0) have no name and are
        // not indexes; is_included_column excludes INCLUDE columns from the
        // key list.
        let mut ix_q = Query::new(
            "SELECT i.name AS ix_name, i.is_unique, i.is_primary_key, c.name AS col_name \
             FROM sys.indexes i \
             JOIN sys.index_columns ic \
               ON ic.object_id = i.object_id AND ic.index_id = i.index_id \
             JOIN sys.columns c \
               ON c.object_id = ic.object_id AND c.column_id = ic.column_id \
             WHERE i.object_id = OBJECT_ID(@P1) AND i.name IS NOT NULL \
               AND ic.is_included_column = 0 \
             ORDER BY i.name, ic.key_ordinal",
        );
        ix_q.bind(table);
        let ix_rows = ix_q.query(&mut client).await?.into_first_result().await?;

        let mut indexes: Vec<IndexInfo> = Vec::new();
        for row in &ix_rows {
            let name: &str = row.try_get("ix_name")?.unwrap_or_default();
            let unique: bool = row.try_get("is_unique")?.unwrap_or(false);
            let is_pk: bool = row.try_get("is_primary_key")?.unwrap_or(false);
            let column: &str = row.try_get("col_name")?.unwrap_or_default();
            if indexes.last().map(|i| i.name.as_str()) != Some(name) {
                indexes.push(IndexInfo {
                    name: name.to_string(),
                    columns: Vec::new(),
                    unique,
                    note: is_pk.then(|| "primary key".to_string()),
                });
            }
            indexes
                .last_mut()
                .expect("pushed above")
                .columns
                .push(column.to_string());
        }

        // Foreign keys: sys.foreign_key_columns carries both sides' column
        // ids; constraint_column_id keeps composite order.
        let mut fk_q = Query::new(
            "SELECT fk.name AS fk_name, \
                    OBJECT_NAME(fk.referenced_object_id) AS ref_table, \
                    pc.name AS col_name, rc.name AS ref_col_name \
             FROM sys.foreign_keys fk \
             JOIN sys.foreign_key_columns fkc \
               ON fkc.constraint_object_id = fk.object_id \
             JOIN sys.columns pc \
               ON pc.object_id = fkc.parent_object_id \
              AND pc.column_id = fkc.parent_column_id \
             JOIN sys.columns rc \
               ON rc.object_id = fkc.referenced_object_id \
              AND rc.column_id = fkc.referenced_column_id \
             WHERE fk.parent_object_id = OBJECT_ID(@P1) \
             ORDER BY fk.name, fkc.constraint_column_id",
        );
        fk_q.bind(table);
        let fk_rows = fk_q.query(&mut client).await?.into_first_result().await?;

        let mut foreign_keys: Vec<ForeignKeyInfo> = Vec::new();
        for row in &fk_rows {
            let name: &str = row.try_get("fk_name")?.unwrap_or_default();
            let ref_table: &str = row.try_get("ref_table")?.unwrap_or_default();
            let column: &str = row.try_get("col_name")?.unwrap_or_default();
            let ref_column: &str = row.try_get("ref_col_name")?.unwrap_or_default();
            if foreign_keys.last().and_then(|f| f.name.as_deref()) != Some(name) {
                foreign_keys.push(ForeignKeyInfo {
                    name: Some(name.to_string()),
                    columns: Vec::new(),
                    ref_table: ref_table.to_string(),
                    ref_columns: Vec::new(),
                });
            }
            let fk = foreign_keys.last_mut().expect("pushed above");
            fk.columns.push(column.to_string());
            fk.ref_columns.push(ref_column.to_string());
        }

        Ok(TableDetails {
            indexes,
            foreign_keys,
        })
    }

    async fn list_tables(&self) -> Result<Vec<TableInfo>> {
        let mut client = self.client.lock().await;
        let result = client
            .simple_query(LIST_TABLES_SQL)
            .await?
            .into_first_result()
            .await?;
        let mut out = Vec::with_capacity(result.len());
        for row in &result {
            let schema: &str = row.try_get("TABLE_SCHEMA")?.unwrap_or_default();
            let name: &str = row.try_get("TABLE_NAME")?.unwrap_or_default();
            out.push(TableInfo {
                schema: Some(schema.to_string()),
                name: name.to_string(),
            });
        }
        Ok(out)
    }

    /// Not supported: a text execution plan requires `SET SHOWPLAN_TEXT ON`
    /// in a batch of its own before the target query runs — a stateful,
    /// multi-batch toggle on the shared connection that this client's
    /// one-statement-at-a-time `simple_query` flow is not built to sequence
    /// safely (a failure between `ON` and the matching `OFF` would leave the
    /// connection stuck rewriting every later query as a plan instead of
    /// executing it). Rather than contort the client for one command, this
    /// reports unsupported with a pointer to the standard tool for the job.
    async fn explain(&self, _sql: &str) -> Result<String> {
        Err(Error::config(
            "SQL Server execution plans are not supported here (SHOWPLAN requires a stateful, \
             multi-batch toggle this client does not sequence); use SSMS's \"Display Estimated \
             Execution Plan\" instead",
        ))
    }

    async fn query(&self, sql: &str) -> Result<Vec<Row>> {
        let mut client = self.client.lock().await;
        let result = client.simple_query(sql).await?.into_first_result().await?;
        let mut out = Vec::with_capacity(result.len());
        for row in &result {
            let mut r = Row::new();
            // Collect (name, column_type) first to avoid borrow overlap.
            let cols: Vec<(String, ColumnType)> = row
                .columns()
                .iter()
                .map(|c| (c.name().to_string(), c.column_type()))
                .collect();
            for (i, (name, ct)) in cols.iter().enumerate() {
                r.insert(name.clone(), decode_mssql(row, i, *ct)?);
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
        let mut client = self.client.lock().await;
        let mut stream = client.simple_query(sql).await?;
        let mut total = 0usize;
        let mut buf: Vec<Row> = Vec::with_capacity(cs);
        while let Some(item) = stream.try_next().await? {
            let QueryItem::Row(row) = item else { continue };
            let mut r = Row::new();
            let cols: Vec<(String, ColumnType)> = row
                .columns()
                .iter()
                .map(|c| (c.name().to_string(), c.column_type()))
                .collect();
            for (i, (name, ct)) in cols.iter().enumerate() {
                r.insert(name.clone(), decode_mssql(&row, i, *ct)?);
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
        let mut client = self.client.lock().await;
        for stmt in statements {
            client
                .simple_query(stmt.as_str())
                .await?
                .into_first_result()
                .await?;
        }
        Ok(())
    }

    fn supports_atomic(&self) -> bool {
        true
    }

    /// One transaction over the whole batch. Safe to hold across statements
    /// here because this client is a single TDS connection behind a mutex —
    /// the transaction and the statements are guaranteed the same session,
    /// which is exactly what a pooled client could not promise.
    async fn execute_atomic(&self, statements: &[String]) -> Result<()> {
        let mut client = self.client.lock().await;

        async fn run(client: &mut Tds, sql: &str) -> Result<()> {
            client.simple_query(sql).await?.into_first_result().await?;
            Ok(())
        }

        run(&mut client, "BEGIN TRANSACTION").await?;
        for stmt in statements {
            if let Err(e) = run(&mut client, stmt.as_str()).await {
                // Roll back on the way out, but report the original failure —
                // the rollback's own error would bury the useful one.
                let _ = run(&mut client, "ROLLBACK TRANSACTION").await;
                return Err(e);
            }
        }
        run(&mut client, "COMMIT TRANSACTION").await
    }

    /// Runs the batch in a transaction, sums `@@ROWCOUNT` after each
    /// statement, and rolls back — so the count is the server's own and
    /// nothing is written.
    async fn preview_write(&self, statements: &[String]) -> Result<u64> {
        let mut client = self.client.lock().await;
        let mut affected: u64 = 0;

        client
            .simple_query("BEGIN TRANSACTION")
            .await?
            .into_first_result()
            .await?;
        for stmt in statements {
            let counted = format!("{stmt};\nSELECT @@ROWCOUNT AS affected");
            let outcome = async {
                let rows = client
                    .simple_query(counted.as_str())
                    .await?
                    .into_first_result()
                    .await?;
                let n = match rows.first() {
                    Some(row) => row.try_get::<i32, _>("affected")?.unwrap_or(0).max(0) as u64,
                    None => 0,
                };
                Ok::<u64, Error>(n)
            }
            .await;
            match outcome {
                Ok(n) => affected += n,
                Err(e) => {
                    // Undo the open transaction before surfacing the failure.
                    let _ = client.simple_query("ROLLBACK TRANSACTION").await;
                    return Err(e);
                }
            }
        }
        client
            .simple_query("ROLLBACK TRANSACTION")
            .await?
            .into_first_result()
            .await?;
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
        let mut client = self.client.lock().await;
        let mut written = 0u64;
        for chunk in rows.chunks(batch_size.max(1)) {
            let sql = merge_sql(schema, chunk.len());
            let mut q = Query::new(sql);
            for row in chunk {
                for (dt, v) in dtypes.iter().zip(row) {
                    bind_mssql(&mut q, dt, v)?;
                }
            }
            q.execute(&mut client).await?;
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
        let mut client = self.client.lock().await;
        let mut deleted = 0u64;
        for chunk in keys.chunks(batch_size.max(1)) {
            let sql = delete_sql(Dialect::SqlServer, schema, chunk.len());
            let mut q = Query::new(sql);
            for key in chunk {
                for (dt, v) in key_types.iter().zip(key) {
                    bind_mssql(&mut q, dt, v)?;
                }
            }
            deleted += q.execute(&mut client).await?.total();
        }
        Ok(deleted)
    }
}

/// Bind one neutral [`Value`] onto a SQL Server query. `NULL`s are bound with
/// the Rust type matching the target column. Decimals are bound as `f64` (the
/// `tiberius` `bigdecimal` feature is intentionally not enabled), which may lose
/// precision for very large `NUMERIC` writes.
fn bind_mssql(q: &mut Query<'_>, dt: &DataType, v: &Value) -> Result<()> {
    match v {
        Value::Null => match dt {
            DataType::Bool => q.bind(None::<bool>),
            DataType::Int64 => q.bind(None::<i64>),
            DataType::Float64 | DataType::Numeric => q.bind(None::<f64>),
            DataType::Bytes => q.bind(None::<Vec<u8>>),
            DataType::Date => q.bind(None::<NaiveDate>),
            DataType::Timestamp => q.bind(None::<DateTime<Utc>>),
            // String / JSON / Array are stored as NVARCHAR.
            _ => q.bind(None::<String>),
        },
        Value::Bool(b) => q.bind(*b),
        Value::Int64(i) => q.bind(*i),
        Value::Float64(f) => q.bind(*f),
        Value::Numeric(s) => q.bind(s.parse::<f64>().map_err(|e| Error::convert("numeric", e))?),
        Value::String(s) => q.bind(s.clone()),
        Value::Bytes(b) => q.bind(b.clone()),
        Value::Date(s) => q.bind(parse_date(s)?),
        Value::Timestamp(s) => q.bind(parse_timestamp(s)?),
        Value::Json(j) => q.bind(j.to_string()),
        Value::Array(items) => q.bind(array_to_json(items).to_string()),
    }
    Ok(())
}

/// Decode column `i` of a SQL Server row into a neutral [`Value`].
fn decode_mssql(row: &tiberius::Row, i: usize, ct: ColumnType) -> Result<Value> {
    use ColumnType::*;
    let v = match ct {
        Bit | Bitn => match row.try_get::<bool, _>(i)? {
            Some(b) => Value::Bool(b),
            None => Value::Null,
        },
        Int1 => int_or_null(row.try_get::<u8, _>(i)?.map(|x| x as i64)),
        Int2 => int_or_null(row.try_get::<i16, _>(i)?.map(|x| x as i64)),
        Int4 => int_or_null(row.try_get::<i32, _>(i)?.map(|x| x as i64)),
        Int8 => int_or_null(row.try_get::<i64, _>(i)?),
        Intn => int_or_null(decode_intn(row, i)),
        Float4 => match row.try_get::<f32, _>(i)? {
            Some(f) => Value::Float64(f as f64),
            None => Value::Null,
        },
        Float8 | Floatn => match row.try_get::<f64, _>(i)? {
            Some(f) => Value::Float64(f),
            None => Value::Null,
        },
        Money | Money4 | Decimaln | Numericn => match row.try_get::<Numeric, _>(i)? {
            Some(n) => Value::Numeric(n.to_string()),
            None => Value::Null,
        },
        BigBinary | BigVarBin | Image => match row.try_get::<&[u8], _>(i)? {
            Some(b) => Value::Bytes(b.to_vec()),
            None => Value::Null,
        },
        Daten => match row.try_get::<NaiveDate, _>(i)? {
            Some(d) => Value::Date(d.to_string()),
            None => Value::Null,
        },
        Datetime | Datetime2 | Datetime4 | Datetimen => {
            match row.try_get::<NaiveDateTime, _>(i)? {
                Some(d) => Value::Timestamp(d.and_utc().to_rfc3339()),
                None => Value::Null,
            }
        }
        DatetimeOffsetn => match row.try_get::<DateTime<Utc>, _>(i)? {
            Some(d) => Value::Timestamp(d.to_rfc3339()),
            None => Value::Null,
        },
        Guid => match row.try_get::<Uuid, _>(i)? {
            Some(g) => Value::String(g.to_string()),
            None => Value::Null,
        },
        Timen => match row.try_get::<NaiveTime, _>(i)? {
            Some(t) => Value::String(t.to_string()),
            None => Value::Null,
        },
        // NVARCHAR/VARCHAR/CHAR/TEXT/XML and anything else.
        _ => decode_mssql_text(row, i),
    };
    Ok(v)
}

/// Text, then bytes, then a marker — but never an error.
///
/// `uniqueidentifier` and `time` used to land here with a comment claiming
/// they read back "as text"; they do not. tiberius decodes into the Rust type
/// matching the column's `ColumnData` variant, so asking a `Guid` column for a
/// `&str` is a type mismatch, and the `?` took the **whole query** down over
/// one column. Both now have their own arms above; this keeps the promise for
/// whatever is left.
fn decode_mssql_text(row: &tiberius::Row, i: usize) -> Value {
    if let Ok(Some(s)) = row.try_get::<&str, _>(i) {
        return Value::String(s.to_string());
    }
    if let Ok(Some(b)) = row.try_get::<&[u8], _>(i) {
        return Value::Bytes(b.to_vec());
    }
    Value::Null
}

fn int_or_null(v: Option<i64>) -> Value {
    match v {
        Some(i) => Value::Int64(i),
        None => Value::Null,
    }
}

/// `intn` covers tinyint/smallint/int/bigint widths; try them widest-first.
fn decode_intn(row: &tiberius::Row, i: usize) -> Option<i64> {
    if let Ok(Some(v)) = row.try_get::<i64, _>(i) {
        return Some(v);
    }
    if let Ok(Some(v)) = row.try_get::<i32, _>(i) {
        return Some(v as i64);
    }
    if let Ok(Some(v)) = row.try_get::<i16, _>(i) {
        return Some(v as i64);
    }
    row.try_get::<u8, _>(i).ok().flatten().map(|v| v as i64)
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
    fn list_tables_sql_covers_every_schema() {
        let sql = LIST_TABLES_SQL.to_ascii_uppercase();
        assert!(sql.contains("BASE TABLE"));
        assert!(sql.contains("INFORMATION_SCHEMA.TABLES"));
        assert!(sql.contains("ORDER BY TABLE_SCHEMA, TABLE_NAME"));
    }
}
