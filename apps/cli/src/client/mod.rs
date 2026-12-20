//! Database clients — db-tabula's "DB client" layer.
//!
//! A backend is accessed through one unified [`DbClient`] trait covering
//! connectivity, schema introspection, querying, statement execution (DDL),
//! keyed UPSERT, and keyed DELETE. Not every backend supports every operation;
//! unsupported operations return [`crate::Error::Unsupported`] rather than being
//! absent from the type. This keeps higher-level features (e.g. [`crate::sync`],
//! [`crate::migrate`]) written against a single interface.
//!
//! Concrete backends:
//! - [`BigQueryClient`] — query/connect (the read side of a sync).
//! - [`SpannerClient`] — connect, introspect, query, execute DDL, UPSERT,
//!   DELETE.
//! - [`PostgresClient`] / [`MySqlClient`] / [`SqlServerClient`] /
//!   [`SqliteClient`] — the full client over a SQL database. [`SqliteClient`]
//!   is the one local-file backend: no host, credentials, or SSH tunnel.
//! - [`D1Client`] — Cloudflare D1: SQLite's dialect over Cloudflare's HTTP
//!   API (an account ID, a database ID and an API token; no SSH tunnel).
//!
//! [`AnyClient`] is an enum over all backends that itself implements
//! [`DbClient`], so callers can select a backend at runtime (from config)
//! without boxing or `dyn` dispatch.

mod bigquery;
mod d1;
mod mysql;
mod pgbinary;
mod postgres;
mod spanner;
mod sql;
mod sqlite;
mod sqlserver;

pub use bigquery::needs_credentials as bigquery_needs_credentials;
pub use bigquery::BigQueryClient;
pub use d1::D1Client;
pub use d1::TOKEN_ENV as D1_TOKEN_ENV;
pub use mysql::MySqlClient;
pub use postgres::PostgresClient;
pub use spanner::needs_credentials as spanner_needs_credentials;
pub use spanner::SpannerClient;
pub use sqlite::SqliteClient;
pub use sqlserver::SqlServerClient;

use crate::error::{Error, Result};
use crate::model::{Dialect, Row, TableDetails, TableSchema, Value};

/// One table visible to a connection: its name and, for backends with a
/// schema/dataset namespace above the table (PostgreSQL, SQL Server, and
/// BigQuery's dataset; MySQL's database *is* the schema so it is omitted, and
/// Spanner has no user-visible schema layer), the schema it lives in.
///
/// `Ord` compares `(schema, name)` — `None` sorts before any `Some` — which is
/// exactly the ordering [`DbClient::list_tables`] promises, so a caller (e.g.
/// a desktop GUI table navigator) can rely on `Vec<TableInfo>::sort` to
/// establish that order without re-deriving the comparison itself.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct TableInfo {
    /// The schema (PostgreSQL/SQL Server) or dataset (BigQuery) the table
    /// lives in. `None` for backends with no such namespace in this
    /// connection's scope (MySQL: single-database connections; Spanner: no
    /// user schema layer).
    pub schema: Option<String>,
    /// The table name.
    pub name: String,
}

/// Reject `sql` if it contains more than one statement: `EXPLAIN`-family
/// implementations build a plan query by prepending keywords to (or
/// otherwise directly running) caller-supplied SQL text over a protocol that
/// executes semicolon-separated statements in sequence. Without this guard, a
/// caller-supplied `SELECT 1; DROP TABLE users` would have its second
/// statement executed right alongside the harmless-looking `EXPLAIN`. A single
/// optional trailing `;` is tolerated and stripped before the check.
pub(crate) fn reject_multi_statement(sql: &str) -> Result<()> {
    let trimmed = sql.trim();
    let body = trimmed.strip_suffix(';').unwrap_or(trimmed);
    if body.contains(';') {
        return Err(Error::config(
            "explain: multiple statements are not supported — pass exactly one \
             statement (a single optional trailing `;` is fine)",
        ));
    }
    Ok(())
}

/// A consumer of streamed query results. [`DbClient::stream_query`] calls
/// [`RowSink::receive`] repeatedly with successive chunks of rows so that large
/// result sets never need to be materialized in full.
#[allow(async_fn_in_trait)]
pub trait RowSink {
    /// Receive one chunk of rows (up to the requested chunk size). Returning an
    /// error aborts the stream.
    async fn receive(&mut self, rows: Vec<Row>) -> Result<()>;
}

/// Warn once (to stderr) when `url` has no explicit TLS-mode query parameter.
///
/// The underlying drivers (`sqlx`'s libpq-style URL parsing for Postgres,
/// its MySQL equivalent) default to an *opportunistic* TLS mode when none is
/// specified — it upgrades to TLS when available but silently falls back to
/// plaintext otherwise. That is a reasonable default for local development
/// but a quiet footgun in production, so this nudges callers toward pinning
/// it explicitly.
///
/// Uses a plain `eprintln!` rather than threading [`crate::ui::Ui`] through
/// the client layer (which has no dependency on it today, and plumbing it in
/// here for one warning would be more invasive than it's worth); the message
/// carries no ANSI codes, so `Ui`'s no-color logic does not apply.
pub(crate) fn warn_if_tls_unspecified(url: &str, param_names: &[&str]) {
    if !tls_mode_specified(url, param_names) {
        eprintln!(
            "warning: TLS mode not specified — driver default is opportunistic; add \
             sslmode=verify-full (postgres) / ssl-mode=REQUIRED (mysql) for production."
        );
    }
}

/// True if `url`'s query string sets any of `param_names` (case-insensitive
/// key match; the value is not inspected).
fn tls_mode_specified(url: &str, param_names: &[&str]) -> bool {
    let query = url.split_once('?').map_or("", |(_, q)| q);
    query.split('&').any(|kv| {
        let key = kv.split_once('=').map_or(kv, |(k, _)| k);
        param_names.iter().any(|p| key.eq_ignore_ascii_case(p))
    })
}

/// Feed `rows` to `sink` in chunks of `chunk_size`. Shared helper for the
/// default and backend-specific [`DbClient::stream_query`] implementations.
async fn feed_in_chunks<S: RowSink>(
    rows: impl IntoIterator<Item = Row>,
    chunk_size: usize,
    sink: &mut S,
) -> Result<usize> {
    let cs = chunk_size.max(1);
    let mut total = 0usize;
    let mut buf = Vec::with_capacity(cs);
    for row in rows {
        buf.push(row);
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

/// A database client. Backends implement every method, returning
/// [`crate::Error::Unsupported`] for capabilities they lack.
#[allow(async_fn_in_trait)]
pub trait DbClient {
    /// Human-readable name for logs and error messages.
    fn name(&self) -> String;

    /// The SQL dialect used when rendering DDL for this client.
    fn dialect(&self) -> Dialect;

    /// Verify connectivity (credentials, reachability, session setup).
    async fn connect(&self) -> Result<()>;

    /// Introspect a table's design (columns, types, primary key).
    async fn read_schema(&self, table: &str) -> Result<TableSchema>;

    /// Introspect a table's secondary structure — indexes and foreign keys —
    /// for `\d`-style descriptions. Backends without introspectable indexes
    /// return [`Error::Unsupported`]; callers that only *decorate* output
    /// with this (e.g. the `schema` command) treat that as "nothing to
    /// show" rather than a failure.
    async fn table_details(&self, table: &str) -> Result<TableDetails>;

    /// List the tables visible to this connection, as [`TableInfo`] entries
    /// sorted by (schema, name).
    async fn list_tables(&self) -> Result<Vec<TableInfo>>;

    /// The database's execution plan for `sql`, as displayable text lines.
    ///
    /// `sql` must be a single statement — see [`reject_multi_statement`].
    /// Backends without a plan facility reachable through this client return
    /// [`Error::Config`] with a clear "not supported" message (with a hint at
    /// an alternative, where one exists) rather than pretending to support it.
    async fn explain(&self, sql: &str) -> Result<String>;

    /// Run a read query, returning all rows.
    async fn query(&self, sql: &str) -> Result<Vec<Row>>;

    /// Stream a read query to `sink` in chunks of about `chunk_size` rows,
    /// returning the total number of rows streamed.
    ///
    /// The default implementation buffers the whole result via [`Self::query`]
    /// and then re-chunks it; backends that can fetch incrementally (BigQuery
    /// pages, server-side cursors) override this to bound memory.
    async fn stream_query<S: RowSink>(
        &self,
        sql: &str,
        chunk_size: usize,
        sink: &mut S,
    ) -> Result<usize> {
        let rows = self.query(sql).await?;
        feed_in_chunks(rows, chunk_size, sink).await
    }

    /// Execute DDL/administrative statements that do not return rows.
    async fn execute(&self, statements: &[String]) -> Result<()>;

    /// Execute `statements` as one unit: either all of them apply or none do.
    ///
    /// [`execute`](Self::execute) runs statements one at a time and commits
    /// each, so a failure halfway through a batch leaves the earlier ones
    /// applied with no way back. That is the wrong shape for a set of edits
    /// the user reviewed and confirmed *together* — the grid editor's row
    /// writeback being the case that matters.
    ///
    /// The default implementation delegates to `execute`, because a backend
    /// with no multi-statement transaction (BigQuery, Spanner DDL) cannot
    /// honour the guarantee and should not pretend to. Backends that can wrap
    /// the batch override this.
    async fn execute_atomic(&self, statements: &[String]) -> Result<()> {
        self.execute(statements).await
    }

    /// True if [`execute_atomic`](Self::execute_atomic) really is all-or-nothing
    /// here. Callers that *promise* atomicity to the user (`query --atomic`)
    /// must check this, since the default `execute_atomic` falls back to
    /// statement-by-statement execution on backends without transactions.
    fn supports_atomic(&self) -> bool {
        false
    }

    /// Run `statements` inside a transaction, report how many rows they
    /// affect in total, and **roll back**.
    ///
    /// The blast radius of an `UPDATE` or `DELETE` is not visible until it has
    /// already happened: a missing `WHERE` clause and a correct one look
    /// identical in the editor and differ only in the row count afterwards,
    /// by which point the rows are gone. This answers "how many rows would
    /// this touch?" using the database's own evaluation of the statement
    /// rather than an approximation of it — no rewriting into a `SELECT
    /// COUNT(*)`, which cannot be done faithfully for an arbitrary statement
    /// and would silently disagree with it for anything involving triggers,
    /// joins or `RETURNING`.
    ///
    /// The default implementation reports the capability as missing rather
    /// than running the statements unprotected, because a backend with no
    /// transaction cannot roll them back and a "preview" that commits is the
    /// worst possible outcome.
    async fn preview_write(&self, statements: &[String]) -> Result<u64> {
        let _ = statements;
        Err(Error::unsupported(self.name(), "write preview"))
    }

    /// Insert-or-update `rows` into `schema.table`, keyed on the primary key.
    ///
    /// `rows` are already projected onto `schema.columns` order (see
    /// [`crate::convert`]). Writes are committed in chunks of `batch_size`.
    /// Returns the number of rows written.
    async fn upsert(
        &self,
        schema: &TableSchema,
        rows: &[Vec<Value>],
        batch_size: usize,
    ) -> Result<u64>;

    /// Delete rows from `schema.table` by primary key. Each entry in `keys` is a
    /// tuple of primary-key values in `schema.primary_key` order. Deletes are
    /// committed in chunks of `batch_size`. Returns the number of keys deleted.
    async fn delete(
        &self,
        schema: &TableSchema,
        keys: &[Vec<Value>],
        batch_size: usize,
    ) -> Result<u64>;
}

/// An enum over every backend that itself implements [`DbClient`]. This lets the
/// CLI pick a source/sink backend at runtime from config while keeping the
/// trait free of `dyn`/boxing (which `async fn` in traits does not support).
pub enum AnyClient {
    BigQuery(BigQueryClient),
    Spanner(SpannerClient),
    Postgres(PostgresClient),
    MySql(MySqlClient),
    // Boxed: tiberius's client is much larger than the other variants.
    SqlServer(Box<SqlServerClient>),
    Sqlite(SqliteClient),
    D1(D1Client),
}

/// Dispatch a method call to whichever backend the enum holds.
macro_rules! dispatch {
    ($self:ident, $client:ident => $body:expr) => {
        match $self {
            AnyClient::BigQuery($client) => $body,
            AnyClient::Spanner($client) => $body,
            AnyClient::Postgres($client) => $body,
            AnyClient::MySql($client) => $body,
            AnyClient::SqlServer($client) => $body,
            AnyClient::Sqlite($client) => $body,
            AnyClient::D1($client) => $body,
        }
    };
}

impl DbClient for AnyClient {
    fn name(&self) -> String {
        dispatch!(self, c => c.name())
    }

    fn dialect(&self) -> Dialect {
        dispatch!(self, c => c.dialect())
    }

    async fn connect(&self) -> Result<()> {
        dispatch!(self, c => c.connect().await)
    }

    async fn read_schema(&self, table: &str) -> Result<TableSchema> {
        dispatch!(self, c => c.read_schema(table).await)
    }

    async fn table_details(&self, table: &str) -> Result<TableDetails> {
        dispatch!(self, c => c.table_details(table).await)
    }

    async fn list_tables(&self) -> Result<Vec<TableInfo>> {
        dispatch!(self, c => c.list_tables().await)
    }

    async fn explain(&self, sql: &str) -> Result<String> {
        dispatch!(self, c => c.explain(sql).await)
    }

    async fn query(&self, sql: &str) -> Result<Vec<Row>> {
        dispatch!(self, c => c.query(sql).await)
    }

    async fn stream_query<S: RowSink>(
        &self,
        sql: &str,
        chunk_size: usize,
        sink: &mut S,
    ) -> Result<usize> {
        dispatch!(self, c => c.stream_query(sql, chunk_size, sink).await)
    }

    async fn execute(&self, statements: &[String]) -> Result<()> {
        dispatch!(self, c => c.execute(statements).await)
    }

    async fn execute_atomic(&self, statements: &[String]) -> Result<()> {
        dispatch!(self, c => c.execute_atomic(statements).await)
    }

    fn supports_atomic(&self) -> bool {
        dispatch!(self, c => c.supports_atomic())
    }

    async fn preview_write(&self, statements: &[String]) -> Result<u64> {
        dispatch!(self, c => c.preview_write(statements).await)
    }

    async fn upsert(
        &self,
        schema: &TableSchema,
        rows: &[Vec<Value>],
        batch_size: usize,
    ) -> Result<u64> {
        dispatch!(self, c => c.upsert(schema, rows, batch_size).await)
    }

    async fn delete(
        &self,
        schema: &TableSchema,
        keys: &[Vec<Value>],
        batch_size: usize,
    ) -> Result<u64> {
        dispatch!(self, c => c.delete(schema, keys, batch_size).await)
    }
}

#[cfg(test)]
mod tests {
    use super::{reject_multi_statement, tls_mode_specified, TableInfo};

    #[test]
    fn table_info_sorts_by_schema_then_name() {
        let mut tables = vec![
            TableInfo {
                schema: Some("public".into()),
                name: "zebra".into(),
            },
            TableInfo {
                schema: None,
                name: "aardvark".into(),
            },
            TableInfo {
                schema: Some("public".into()),
                name: "apple".into(),
            },
            TableInfo {
                schema: Some("audit".into()),
                name: "log".into(),
            },
        ];
        tables.sort();
        assert_eq!(
            tables,
            vec![
                TableInfo {
                    schema: None,
                    name: "aardvark".into(),
                },
                TableInfo {
                    schema: Some("audit".into()),
                    name: "log".into(),
                },
                TableInfo {
                    schema: Some("public".into()),
                    name: "apple".into(),
                },
                TableInfo {
                    schema: Some("public".into()),
                    name: "zebra".into(),
                },
            ]
        );
    }

    #[test]
    fn reject_multi_statement_allows_single_statement() {
        assert!(reject_multi_statement("SELECT 1").is_ok());
        assert!(reject_multi_statement("SELECT 1;").is_ok());
        assert!(reject_multi_statement("  SELECT 1;  ").is_ok());
    }

    #[test]
    fn reject_multi_statement_rejects_a_smuggled_second_statement() {
        assert!(reject_multi_statement("SELECT 1; DROP TABLE users").is_err());
        assert!(reject_multi_statement("SELECT 1;; ").is_err());
    }

    #[test]
    fn detects_missing_sslmode() {
        assert!(!tls_mode_specified("postgres://u:p@host/db", &["sslmode"]));
        assert!(!tls_mode_specified(
            "mysql://u:p@host/db",
            &["ssl-mode", "sslmode"]
        ));
    }

    #[test]
    fn detects_present_sslmode_case_insensitively() {
        assert!(tls_mode_specified(
            "postgres://u:p@host/db?sslmode=verify-full",
            &["sslmode"]
        ));
        assert!(tls_mode_specified(
            "postgres://u:p@host/db?SSLMODE=require",
            &["sslmode"]
        ));
        assert!(tls_mode_specified(
            "mysql://u:p@host/db?ssl-mode=REQUIRED",
            &["ssl-mode", "sslmode"]
        ));
        assert!(tls_mode_specified(
            "postgres://u:p@host/db?foo=bar&sslmode=require",
            &["sslmode"]
        ));
    }
}
