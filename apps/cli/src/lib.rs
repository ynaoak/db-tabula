//! db-tabula — a database design + client toolkit, with differential sync.
//!
//! The two pillars are:
//!
//! - [`model`] — the **DB design** layer: backend-neutral table schemas and
//!   types, schema diffing ([`model::SchemaDiff`]), and DDL/migration planning
//!   ([`model::MigrationPlan`]).
//! - [`client`] — the **DB client** layer: a single [`client::DbClient`] trait
//!   (connect / read_schema / query / execute / upsert / delete) implemented by
//!   [`client::BigQueryClient`], [`client::SpannerClient`],
//!   [`client::PostgresClient`], [`client::MySqlClient`], and
//!   [`client::SqlServerClient`], unified at runtime by [`client::AnyClient`].
//!
//! Features built on top:
//!
//! - [`sync`] — stream rows from a source client in chunks, convert each value
//!   to the target table's design, and UPSERT them into the target keyed on the
//!   primary key (optionally pruning rows absent from the source), so the target
//!   ends up with no diff relative to the source result set.
//! - [`migrate`] — introspect the target design, plan the DDL needed to reach a
//!   desired design, and apply it.
//! - [`migration`] — versioned migration files plus a ledger table, for a
//!   schema several people change (the reviewable counterpart to `migrate`).
//! - [`csvgen`] — render a CSV file as typed `INSERT`/`UPSERT` SQL text.
//! - [`export`] — stream a query/table to CSV (the inverse of [`csvgen`]).
//! - [`check`] — preflight source/sink connectivity and sink-table readiness.
//! - SQL pretty-printing for the `format` command and `csv --pretty` comes
//!   from [`core_wasm::sqlfmt`], shared with the desktop GUI and the browser.
//! - [`gensql`] — SQL templates (SELECT/INSERT/UPDATE/DELETE/COUNT) from an
//!   introspected table, shared by the desktop explorer and `sqlgen`.
//! - [`history`] — persisted query history (`query_history.jsonl`), shared by
//!   the desktop History panel and the `query` / `history` subcommands.
//! - [`lint`] — schema design review (`lint`), on the core rule engine.
//! - [`schemadiff`] — offline two-schema diff → migration SQL (`schemadiff`).
//!
//! ```text
//!   source.stream_query(sql) ─▶ chunks of Row   (neutral model::Value form)
//!                          │
//!                          ▼
//!   convert::convert_rows(chunk, schema)         (coerce to the target design)
//!                          │   ▲
//!                          │   └── target.read_schema(table)
//!                          ▼
//!   target.upsert(...) ─▶ target table           (insert-or-update by primary key)
//! ```

pub mod analyze;
pub mod auth;
pub mod check;
pub mod client;
pub mod config;
pub mod conn;
pub mod convert;
pub mod csvgen;
pub mod declare;
pub mod discover;
pub mod error;
pub mod export;
pub mod gensql;
pub mod history;
pub mod introspect;
pub mod lint;
pub mod migrate;
pub mod migration;
pub mod model;
pub mod paths;
pub mod query;
pub mod relations;
pub mod repl;
pub mod schemadiff;
pub mod secret_box;
pub mod sqlsplit;
pub mod sqlvalue;
pub mod ssh_tunnel;
pub mod sync;
pub mod table;
pub mod ui;

pub use error::{Error, Result};
