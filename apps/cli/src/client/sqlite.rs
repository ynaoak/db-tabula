//! SQLite client (full [`DbClient`]) backed by `sqlx`.
//!
//! Unlike every other backend, SQLite is a *local file*, not a server: there
//! is no host, port, or credentials, and no [`crate::ssh_tunnel`] applies. A
//! connection is identified by its database file path (or `:memory:`).
//!
//! Two consequences shape this module:
//!
//! - **Dynamic typing.** A SQLite column's declared type is a hint, not a
//!   constraint — it only assigns the column an *affinity*, and any value may
//!   be stored in any column. [`decode_sqlite`] therefore reads what is
//!   actually there rather than trusting the declaration, and
//!   [`crate::model::DataType::parse_sqlite`] applies SQLite's own affinity
//!   rules when introspecting a design.
//! - **No dedicated date/decimal storage.** Dates, timestamps, and exact
//!   decimals have no SQLite type of their own; they are written as TEXT (the
//!   representation SQLite's own date/time functions accept) and read back as
//!   [`Value::String`], which [`crate::convert::coerce`] then narrows to the
//!   sink column's type. This is lossless for the ISO-8601 and decimal-string
//!   forms this tool emits.

use sqlx::sqlite::{SqliteConnectOptions, SqlitePool, SqlitePoolOptions, SqliteRow};
use sqlx::types::chrono::{DateTime, Utc};
use sqlx::{Column as _, Row as _, TypeInfo, ValueRef};
use std::path::Path;
use std::str::FromStr;
use std::time::Duration;

use crate::error::{Error, Result};
use crate::model::{
    Column, DataType, Dialect, ForeignKeyInfo, IndexInfo, Row, TableDetails, TableSchema, Value,
};

use super::sql::{delete_sql, upsert_sql};
use super::{reject_multi_statement, DbClient, RowSink, TableInfo};
use futures_util::TryStreamExt;

type LiteQuery<'q> = sqlx::query::Query<'q, sqlx::Sqlite, sqlx::sqlite::SqliteArguments<'q>>;

/// [`DbClient::list_tables`] query: user tables in the main database.
/// `sqlite_%` is SQLite's reserved prefix for internal tables (`sqlite_
/// sequence`, `sqlite_stat1`, …), and views/indexes are excluded by
/// `type = 'table'`.
const LIST_TABLES_SQL: &str = "SELECT name \
     FROM sqlite_master \
     WHERE type = 'table' AND name NOT LIKE 'sqlite_%' \
     ORDER BY name";

/// [`DbClient::read_schema`] query. `pragma_table_info` is the table-valued
/// form of `PRAGMA table_info` (SQLite 3.16+), which — unlike the bare PRAGMA
/// — takes a bind parameter, so the table name never has to be interpolated
/// into SQL text. `pk` is the column's 1-based position within the primary
/// key (0 when it is not part of one), so this single query yields both the
/// columns and the key order.
const TABLE_INFO_SQL: &str = "SELECT name, type, \"notnull\", pk \
     FROM pragma_table_info(?) \
     ORDER BY cid";

/// Maximum characters per column in [`DbClient::explain`]'s rendered table.
const EXPLAIN_MAX_COL_WIDTH: usize = 60;

/// How long a statement waits for a competing writer's lock before returning
/// `SQLITE_BUSY`. SQLite serializes writers per database file, so without a
/// busy timeout a concurrent writer (another process, or another connection
/// in this pool) makes writes fail immediately instead of queueing. This is
/// connection-scoped and leaves no trace in the database file — unlike
/// switching the journal mode, which this client deliberately does not do to
/// the user's database.
const BUSY_TIMEOUT: Duration = Duration::from_secs(30);

/// A SQLite-backed client over a connection pool.
pub struct SqliteClient {
    pool: SqlitePool,
    label: String,
}

impl SqliteClient {
    /// Open the database file at `path`, with a pool of up to
    /// `max_connections`.
    ///
    /// `path` is a filesystem path (`./app.db`, `/var/lib/app.db`) or the
    /// literal `:memory:`. A `sqlite:`/`sqlite://` URL prefix is accepted and
    /// stripped, so a connection string copied from another tool also works.
    ///
    /// **The file must already exist.** SQLite would otherwise create an empty
    /// database for any path given to it, which turns a typo'd path into a
    /// silently-successful connection to an empty database; failing loudly is
    /// the useful behavior for a client. Create it first (`sqlite3 app.db
    /// ""`) when starting from nothing.
    pub async fn connect(path: &str, max_connections: u32) -> Result<SqliteClient> {
        let target = normalize_path(path);
        let in_memory = is_in_memory(&target);

        if !in_memory && !Path::new(&target).exists() {
            return Err(Error::config(format!(
                "SQLite database file `{target}` does not exist \
                 (db-tabula will not create one — create it first, e.g. `sqlite3 {target} \"\"`)"
            )));
        }

        let opts = SqliteConnectOptions::from_str(&format!("sqlite:{target}"))
            .map_err(Error::from)?
            .create_if_missing(false)
            .busy_timeout(BUSY_TIMEOUT)
            // SQLite enforces foreign keys only when asked to, per connection.
            // Turning it on makes a `sync --prune` against a SQLite sink
            // behave like it does against every other backend (a delete that
            // orphans a child row is rejected) rather than silently leaving
            // dangling references.
            .foreign_keys(true);

        // Each connection to `:memory:` opens its *own* private database, so a
        // multi-connection pool would hand out unrelated empty databases at
        // random. Pin it to one.
        let max = if in_memory { 1 } else { max_connections.max(1) };

        let pool = SqlitePoolOptions::new()
            .max_connections(max)
            .connect_with(opts)
            .await?;
        Ok(SqliteClient {
            pool,
            label: format!("Sqlite({target})"),
        })
    }
}

/// Strip a `sqlite:`/`sqlite://` scheme prefix, leaving a bare path.
fn normalize_path(path: &str) -> String {
    let p = path.trim();
    let p = p
        .strip_prefix("sqlite://")
        .or_else(|| p.strip_prefix("sqlite:"))
        .unwrap_or(p);
    p.to_string()
}

/// True for the in-memory forms SQLite recognizes: `:memory:`, and an empty
/// path (which opens a private temporary on-disk database that is deleted on
/// close — equally not a file the caller can be expected to pre-create).
fn is_in_memory(path: &str) -> bool {
    path.is_empty() || path == ":memory:"
}

impl DbClient for SqliteClient {
    fn name(&self) -> String {
        self.label.clone()
    }

    fn dialect(&self) -> Dialect {
        Dialect::Sqlite
    }

    async fn connect(&self) -> Result<()> {
        sqlx::query("SELECT 1").execute(&self.pool).await?;
        Ok(())
    }

    async fn read_schema(&self, table: &str) -> Result<TableSchema> {
        let rows = sqlx::query(TABLE_INFO_SQL)
            .bind(table)
            .fetch_all(&self.pool)
            .await?;

        // `pragma_table_info` returns zero rows for a table that does not
        // exist, rather than erroring.
        if rows.is_empty() {
            return Err(Error::table_not_found(table));
        }

        let mut columns = Vec::with_capacity(rows.len());
        // (key position, column name) pairs, sorted below into key order.
        let mut key_parts: Vec<(i64, String)> = Vec::new();
        for row in &rows {
            let name: String = row.try_get("name")?;
            let declared: String = row.try_get("type")?;
            let notnull: i64 = row.try_get("notnull")?;
            let pk: i64 = row.try_get("pk")?;
            if pk > 0 {
                key_parts.push((pk, name.clone()));
            }
            columns.push(Column {
                name,
                data_type: DataType::parse_sqlite(&declared),
                nullable: notnull == 0,
            });
        }

        key_parts.sort();
        let schema = TableSchema {
            table: table.to_string(),
            columns,
            primary_key: key_parts.into_iter().map(|(_, name)| name).collect(),
        };
        schema.validate()?;
        Ok(schema)
    }

    async fn table_details(&self, table: &str) -> Result<TableDetails> {
        // `pragma_index_list`: one row per index. `origin` says why the
        // index exists — 'c' (CREATE INDEX), 'u' (UNIQUE constraint),
        // 'pk' (PRIMARY KEY); `partial` marks a WHERE'd index.
        let ix_rows = sqlx::query(
            "SELECT name, \"unique\", origin, partial \
             FROM pragma_index_list(?) ORDER BY name",
        )
        .bind(table)
        .fetch_all(&self.pool)
        .await?;

        let mut indexes = Vec::with_capacity(ix_rows.len());
        for row in &ix_rows {
            let name: String = row.try_get("name")?;
            let unique: i64 = row.try_get("unique")?;
            let origin: String = row.try_get("origin")?;
            let partial: i64 = row.try_get("partial")?;

            // `pragma_index_info` yields the key columns in order. `name` is
            // NULL for an expression term and for the rowid.
            let col_rows = sqlx::query("SELECT name FROM pragma_index_info(?) ORDER BY seqno")
                .bind(&name)
                .fetch_all(&self.pool)
                .await?;
            let columns = col_rows
                .iter()
                .map(|r| {
                    r.try_get::<Option<String>, _>("name")
                        .map(|n| n.unwrap_or_else(|| "(expression)".to_string()))
                        .map_err(Error::from)
                })
                .collect::<Result<Vec<_>>>()?;

            let mut notes = Vec::new();
            match origin.as_str() {
                "pk" => notes.push("primary key"),
                "u" => notes.push("unique constraint"),
                _ => {}
            }
            if partial != 0 {
                notes.push("partial");
            }
            indexes.push(IndexInfo {
                name,
                columns,
                unique: unique != 0,
                note: (!notes.is_empty()).then(|| notes.join(", ")),
            });
        }

        // `pragma_foreign_key_list`: one row per FK *column*; `id` groups
        // the columns of one composite FK, `seq` orders them. `to` is NULL
        // when the FK implicitly references the target's primary key.
        let fk_rows = sqlx::query(
            "SELECT id, \"table\", \"from\", \"to\" \
             FROM pragma_foreign_key_list(?) ORDER BY id, seq",
        )
        .bind(table)
        .fetch_all(&self.pool)
        .await?;

        let mut foreign_keys: Vec<ForeignKeyInfo> = Vec::new();
        let mut last_id: Option<i64> = None;
        for row in &fk_rows {
            let id: i64 = row.try_get("id")?;
            let ref_table: String = row.try_get("table")?;
            let from: String = row.try_get("from")?;
            let to: Option<String> = row.try_get("to")?;
            if last_id != Some(id) {
                foreign_keys.push(ForeignKeyInfo {
                    name: None, // SQLite FKs are unnamed
                    columns: Vec::new(),
                    ref_table,
                    ref_columns: Vec::new(),
                });
                last_id = Some(id);
            }
            let fk = foreign_keys.last_mut().expect("pushed above");
            fk.columns.push(from);
            if let Some(to) = to {
                fk.ref_columns.push(to);
            }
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
            let name: String = row.try_get("name")?;
            out.push(TableInfo { schema: None, name });
        }
        Ok(out)
    }

    async fn explain(&self, sql: &str) -> Result<String> {
        reject_multi_statement(sql)?;
        // `EXPLAIN QUERY PLAN`, not bare `EXPLAIN` — the latter dumps the
        // VDBE bytecode, which is a debugging aid for SQLite itself rather
        // than a query plan. Neither form executes the statement.
        let rows = self.query(&format!("EXPLAIN QUERY PLAN {sql}")).await?;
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
                r.insert(col.name().to_string(), decode_sqlite(row, i)?);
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
                r.insert(col.name().to_string(), decode_sqlite(&row, i)?);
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
            let sql = upsert_sql(Dialect::Sqlite, schema, chunk.len());
            let mut q = sqlx::query(&sql);
            for row in chunk {
                for (dt, v) in dtypes.iter().zip(row) {
                    q = bind_sqlite(q, dt, v);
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
            let sql = delete_sql(Dialect::Sqlite, schema, chunk.len());
            let mut q = sqlx::query(&sql);
            for key in chunk {
                for (dt, v) in key_types.iter().zip(key) {
                    q = bind_sqlite(q, dt, v);
                }
            }
            deleted += q.execute(&self.pool).await?.rows_affected();
        }
        Ok(deleted)
    }
}

/// Bind one neutral [`Value`] onto a SQLite query.
///
/// SQLite stores every value as one of five storage classes (NULL, INTEGER,
/// REAL, TEXT, BLOB), so the types it has no class for are written as TEXT in
/// the form SQLite's own functions understand: ISO-8601 for dates and
/// timestamps, the plain decimal string for exact numerics (binding those as
/// REAL would round them), and serialized JSON for JSON and arrays.
///
/// Unlike the other SQL backends this cannot fail: no value needs reparsing
/// into a driver-specific type first, so there is no fallible conversion step
/// and no `Result` to return.
fn bind_sqlite<'q>(q: LiteQuery<'q>, dt: &DataType, v: &Value) -> LiteQuery<'q> {
    match v {
        // The bound Rust type of a NULL still has to line up with what the
        // column holds, so the pattern matches the other SQL clients'.
        Value::Null => match dt {
            DataType::Bool => q.bind(None::<bool>),
            DataType::Int64 => q.bind(None::<i64>),
            DataType::Float64 => q.bind(None::<f64>),
            DataType::Bytes => q.bind(None::<Vec<u8>>),
            DataType::Numeric
            | DataType::String
            | DataType::Date
            | DataType::Timestamp
            | DataType::Json
            | DataType::Array(_) => q.bind(None::<String>),
        },
        Value::Bool(b) => q.bind(*b),
        Value::Int64(i) => q.bind(*i),
        Value::Float64(f) => q.bind(*f),
        Value::Bytes(b) => q.bind(b.clone()),
        Value::Numeric(s) | Value::String(s) | Value::Date(s) => q.bind(s.clone()),
        // Normalized to UTC RFC 3339 when parseable, so timestamps sort and
        // compare correctly as text; anything else is stored verbatim rather
        // than rejected, matching SQLite's own permissiveness about date text.
        Value::Timestamp(s) => q.bind(normalize_timestamp(s)),
        Value::Json(j) => q.bind(j.to_string()),
        Value::Array(items) => q.bind(array_to_json(items).to_string()),
    }
}

/// Render a timestamp string as UTC RFC 3339, leaving it untouched if it does
/// not parse as RFC 3339 to begin with.
pub(super) fn normalize_timestamp(s: &str) -> String {
    match DateTime::parse_from_rfc3339(s) {
        Ok(dt) => dt.with_timezone(&Utc).to_rfc3339(),
        Err(_) => s.to_string(),
    }
}

/// Decode column `i` of a SQLite row into a neutral [`Value`].
///
/// SQLite exposes *two* type names per result column, and the distinction is
/// what makes this correct:
///
/// - The **column's** type is the table's `decltype` — the declaration, which
///   is only an affinity hint and is absent (reported as `NULL`) for any
///   computed column, such as every column of an `EXPLAIN QUERY PLAN`.
/// - The **value's** type is the storage class of what is actually stored,
///   always one of INTEGER / REAL / TEXT / BLOB.
///
/// Because a SQLite column may hold any storage class regardless of how it
/// was declared, the read is driven by the *value*. The declaration is
/// consulted for exactly one thing: SQLite has no boolean storage class, so a
/// flag is indistinguishable from a number without it.
///
/// Values SQLite has no class for arrive as TEXT and stay
/// [`Value::String`]s — [`crate::convert::coerce`] narrows them to the sink
/// column's type.
///
/// One case is lossy, and it is SQLite's doing rather than this decoder's:
/// SQLite has no exact-decimal storage class, so a decimal written into a
/// NUMERIC-affinity column is converted to a REAL *at insert time* and is
/// already a float before it is read back. Precision beyond an `f64` does not
/// survive; declare the column `TEXT` when it must.
fn decode_sqlite(row: &SqliteRow, i: usize) -> Result<Value> {
    let raw = row.try_get_raw(i)?;
    if raw.is_null() {
        return Ok(Value::Null);
    }
    let storage = raw.type_info().name().to_ascii_uppercase();
    let v = match storage.as_str() {
        "INTEGER" => {
            if declared_as_bool(row, i) {
                Value::Bool(row.try_get::<i64, _>(i)? != 0)
            } else {
                Value::Int64(row.try_get::<i64, _>(i)?)
            }
        }
        "REAL" => Value::Float64(row.try_get::<f64, _>(i)?),
        "BLOB" => Value::Bytes(row.try_get::<Vec<u8>, _>(i)?),
        // TEXT, plus any storage class a future SQLite might add: text is the
        // form every SQLite value can be retrieved as.
        _ => Value::String(row.try_get::<String, _>(i)?),
    };
    Ok(v)
}

/// True if column `i` was *declared* `BOOLEAN`/`BOOL` in its table — the only
/// signal distinguishing a boolean from the integer SQLite stores it as. A
/// computed column has no declaration, so this is false for those.
fn declared_as_bool(row: &SqliteRow, i: usize) -> bool {
    let declared = row.column(i).type_info().name();
    declared.eq_ignore_ascii_case("BOOLEAN") || declared.eq_ignore_ascii_case("BOOL")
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
    fn list_tables_sql_excludes_internal_tables_and_views() {
        assert!(LIST_TABLES_SQL.contains("type = 'table'"));
        assert!(LIST_TABLES_SQL.contains("NOT LIKE 'sqlite_%'"));
        assert!(LIST_TABLES_SQL.contains("ORDER BY name"));
    }

    #[test]
    fn table_info_sql_binds_the_table_name() {
        // The table name must reach SQLite as a bind parameter, never
        // interpolated into the statement text.
        assert!(TABLE_INFO_SQL.contains("pragma_table_info(?)"));
    }

    #[test]
    fn normalize_path_strips_sqlite_url_schemes() {
        assert_eq!(normalize_path("sqlite://data/app.db"), "data/app.db");
        assert_eq!(normalize_path("sqlite:/var/lib/app.db"), "/var/lib/app.db");
        assert_eq!(normalize_path("  ./app.db  "), "./app.db");
        assert_eq!(normalize_path(":memory:"), ":memory:");
        assert_eq!(normalize_path("sqlite::memory:"), ":memory:");
    }

    #[test]
    fn detects_in_memory_forms() {
        assert!(is_in_memory(":memory:"));
        assert!(is_in_memory(""));
        assert!(!is_in_memory("app.db"));
    }

    #[test]
    fn normalizes_timestamps_to_utc_rfc3339() {
        assert_eq!(
            normalize_timestamp("2024-03-01T12:00:00+09:00"),
            "2024-03-01T03:00:00+00:00"
        );
        // Not RFC 3339 — kept verbatim rather than rejected.
        assert_eq!(normalize_timestamp("not a timestamp"), "not a timestamp");
    }
}
