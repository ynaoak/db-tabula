//! Domain enums (`Op`, `Backend`, `Fmt`), the structured [`RunOutput`] the
//! Database view renders, and the async backend operations it runs — one
//! function per CLI subcommand equivalent, each routed through the same
//! `db_tabula` library calls the CLI uses.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

use tokio::sync::Mutex;

use db_tabula::auth::TokenSource;
use db_tabula::client::{AnyClient, DbClient, TableInfo};
use db_tabula::config::Config;
use db_tabula::conn::{BuiltConnection, SavedConnection};
use db_tabula::export::value_to_csv;
use db_tabula::model::{Dialect, Row, TableSchema, Value};
use db_tabula::query::{self, Format};
use db_tabula::sync::SyncEngine;
use db_tabula::table::{self, TableOptions};
use db_tabula::{check, conn, migrate};

use crate::connections::StoreResult;
use crate::redact::redact_secrets;

/// Stringify an error with connection secrets scrubbed — every error that
/// can reach the status bar or the copyable output goes through this.
fn err_str(e: impl std::fmt::Display) -> String {
    redact_secrets(&e.to_string())
}

// ─── Run output ─────────────────────────────────────────────────────────────

/// What a finished operation produced: pre-rendered text (CSV/JSON queries
/// and every non-query op) or structured grid data (Table-format queries).
#[derive(Debug, Clone)]
pub enum RunOutput {
    Text(String),
    Grid(GridData),
}

/// A query result set in display form, ready for the grid renderer.
#[derive(Debug, Clone)]
pub struct GridData {
    /// Column names, in first-seen order across the result set.
    pub columns: Vec<String>,
    /// Cell values, stringified for display; `None` is SQL `NULL`.
    pub rows: Vec<Vec<Option<String>>>,
    /// Number of data rows.
    pub row_count: usize,
    /// Whether the fetch was truncated by the row limit (drives the
    /// "showing first N row(s) (limited)" footer/status notes).
    pub limited: bool,
}

impl GridData {
    /// Extract display data from a result set: column names in first-seen
    /// order, cells stringified the same way the CLI's table renderer does
    /// (via `value_to_csv`), with SQL `NULL` kept distinct as `None`.
    /// `limited` records that the caller truncated `rows` to the row limit.
    pub fn from_rows(rows: &[Row], limited: bool) -> GridData {
        let mut columns: Vec<String> = Vec::new();
        for row in rows {
            for c in row.columns() {
                if !columns.iter().any(|existing| existing == c) {
                    columns.push(c.to_string());
                }
            }
        }
        let cells: Vec<Vec<Option<String>>> = rows
            .iter()
            .map(|r| {
                columns
                    .iter()
                    .map(|c| match r.get(c) {
                        None | Some(Value::Null) => None,
                        Some(v) => Some(value_to_csv(v)),
                    })
                    .collect()
            })
            .collect();
        GridData {
            columns,
            row_count: cells.len(),
            rows: cells,
            limited,
        }
    }

    /// Render the grid as the same aligned text table `query::render`
    /// produces for `Format::Table` (`NULL` spelled out), for the Copy
    /// button — rebuilt lazily from the display data, so copy behavior is
    /// unchanged without retaining the raw rows. `indices` selects the rows
    /// and their order (the Copy path passes the current filtered + sorted
    /// view order — copy-what-you-see).
    pub fn to_text(&self, indices: &[usize]) -> String {
        let body: Vec<Vec<String>> = indices
            .iter()
            .filter_map(|&i| self.rows.get(i))
            .map(|r| {
                r.iter()
                    .map(|c| c.clone().unwrap_or_else(|| "NULL".to_string()))
                    .collect()
            })
            .collect();
        table::render(
            &self.columns,
            &body,
            &TableOptions {
                color: false,
                max_col_width: 40,
            },
        )
    }
}

/// Fabricated grid data for visual/dev testing without a live database —
/// enabled by setting `DB_TABULA_GUI_DEMO_GRID=1`, in which case a
/// Table-format query run returns this instead of connecting. Exercises the
/// grid's edge cases: NULL cells, long cells that truncate, unicode
/// (including double-width CJK), and enough total width to force horizontal
/// scrolling. Debug builds only: release builds must not be able to
/// substitute fabricated results (the caller's check is gated the same way).
#[cfg(debug_assertions)]
pub fn demo_grid() -> GridData {
    let columns = vec![
        "id".to_string(),
        "uuid".to_string(),
        "email".to_string(),
        "display_name".to_string(),
        "bio".to_string(),
        "notes".to_string(),
        "score".to_string(),
        "created_at".to_string(),
    ];
    let long_bio = "A very long biography cell that keeps going well past the \
                    forty-eight character clamp to prove truncation works";
    let long_notes = "Second wide column so the full grid overflows the viewport \
                      and horizontal panning can be exercised end to end";
    let rows: Vec<Vec<Option<String>>> = (1..=30)
        .map(|i| {
            vec![
                Some(i.to_string()),
                Some(format!("6f9619ff-8b86-d011-b42d-00c04fc9{i:04}")),
                Some(format!("user{i}@example.com")),
                if i % 7 == 0 {
                    None
                } else if i % 5 == 0 {
                    Some("Åsa Öström 日本語ユーザー".to_string())
                } else {
                    Some(format!("User Number {i}"))
                },
                if i % 3 == 0 {
                    Some(long_bio.to_string())
                } else {
                    None
                },
                Some(long_notes.to_string()),
                Some(format!("{:.2}", (i as f64) * 3.7)),
                Some(format!("2026-07-{:02}T12:00:00Z", (i % 28) + 1)),
            ]
        })
        .collect();
    GridData {
        columns,
        row_count: rows.len(),
        rows,
        limited: false,
    }
}

/// Fabricated grid data shaped like an introspected table, so the explorer's
/// Preview yields an **editable** demo grid (`grid_edit.rs`) under the demo
/// hooks. Eight rows of type-plausible values per column, with NULLs woven
/// into nullable columns. Debug builds only, like every other demo hook.
#[cfg(debug_assertions)]
pub fn demo_grid_for(schema: &TableSchema) -> GridData {
    use db_tabula::model::DataType;

    fn cell(dt: &DataType, name: &str, i: usize) -> String {
        match dt {
            DataType::Bool => i.is_multiple_of(2).to_string(),
            DataType::Int64 => i.to_string(),
            DataType::Float64 => format!("{:.1}", i as f64 * 1.5),
            DataType::Numeric => format!("{i}.50"),
            DataType::String => format!("{name} {i}"),
            DataType::Bytes => "TVo=".to_string(),
            DataType::Date => format!("2026-07-{:02}", i),
            DataType::Timestamp => format!("2026-07-{i:02}T10:00:00Z"),
            DataType::Json => format!("{{\"k\": {i}}}"),
            DataType::Array(inner) => format!("[{}]", cell(inner, name, i)),
        }
    }

    let rows: Vec<Vec<Option<String>>> = (1..=8)
        .map(|i| {
            schema
                .columns
                .iter()
                .map(|c| {
                    if c.nullable && i % 4 == 0 {
                        None
                    } else {
                        Some(cell(&c.data_type, &c.name, i))
                    }
                })
                .collect()
        })
        .collect();
    GridData {
        columns: schema.columns.iter().map(|c| c.name.clone()).collect(),
        row_count: rows.len(),
        rows,
        limited: false,
    }
}

/// A database operation, mirroring the CLI's config-driven subcommands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Query,
    Schema,
    Check,
    Diff,
    Migrate,
    Sync,
    /// Undeclared relationships (`relations`), optionally checked against —
    /// and searched for in — the data.
    Relations,
}

impl Op {
    /// The schema-tools ops — everything except the (always-tabbed) query
    /// console, in picker order.
    pub fn tools() -> Vec<Op> {
        vec![
            Op::Schema,
            Op::Check,
            Op::Diff,
            Op::Migrate,
            Op::Sync,
            Op::Relations,
        ]
    }

    /// A one-line description of what the operation does, shown next to the
    /// operation picker.
    pub fn description(self, s: &crate::i18n::DatabaseStrings) -> &'static str {
        match self {
            Op::Query => s.op_query_desc,
            Op::Schema => s.op_schema_desc,
            Op::Check => s.op_check_desc,
            Op::Diff => s.op_diff_desc,
            Op::Migrate => s.op_migrate_desc,
            Op::Sync => s.op_sync_desc,
            Op::Relations => s.op_relations_desc,
        }
    }

    /// Whether the operation has an "Options" card to show. Only ops with
    /// true options qualify — Query's editor, format, and limit live in the
    /// main flow (editor + Run row), and Check/Diff take no options at all.
    pub fn has_options(self) -> bool {
        matches!(self, Op::Schema | Op::Migrate | Op::Sync | Op::Relations)
    }
}

impl std::fmt::Display for Op {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Op::Query => "Query",
            Op::Schema => "Schema",
            Op::Check => "Check",
            Op::Diff => "Diff",
            Op::Migrate => "Migrate",
            Op::Sync => "Sync",
            Op::Relations => "Relations",
        })
    }
}

/// Which configured backend an operation runs against.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Backend {
    Source,
    Sink,
}

impl Backend {
    /// Both backends, in picker order.
    pub fn all() -> Vec<Backend> {
        vec![Backend::Source, Backend::Sink]
    }
}

impl std::fmt::Display for Backend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Backend::Source => "source",
            Backend::Sink => "sink",
        })
    }
}

/// Output format for the Query operation — a display wrapper over [`query::Format`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fmt {
    Table,
    /// One record per block, one `column | value` line per column — for wide
    /// rows and long text (psql's `\x`). Rendered as text, not a grid, so
    /// long values are visible in full without horizontal scrolling.
    Vertical,
    Csv,
    Json,
}

impl Fmt {
    /// All formats, in picker order.
    pub fn all() -> Vec<Fmt> {
        vec![Fmt::Table, Fmt::Vertical, Fmt::Csv, Fmt::Json]
    }

    /// Convert to the underlying `db_tabula` render format.
    pub fn to_query(self) -> Format {
        match self {
            Fmt::Table => Format::Table,
            Fmt::Vertical => Format::Vertical,
            Fmt::Csv => Format::Csv,
            Fmt::Json => Format::Json,
        }
    }
}

impl std::fmt::Display for Fmt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Fmt::Table => "Table",
            Fmt::Vertical => "Vertical",
            Fmt::Csv => "CSV",
            Fmt::Json => "JSON",
        })
    }
}

/// Open a file picker filtered to `.toml` config files.
pub async fn browse_config() -> Option<PathBuf> {
    rfd::AsyncFileDialog::new()
        .add_filter("db-tabula config", &["toml"])
        .pick_file()
        .await
        .map(|h| h.path().to_path_buf())
}

/// Load the config at `path`, failing with a friendly message when empty.
fn load_config(path: &str) -> Result<Config, String> {
    if path.trim().is_empty() {
        return Err("config path is empty".into());
    }
    Config::from_path(path).map_err(err_str)
}

/// Build a client for the requested backend, discovering GCP credentials only
/// when that backend needs them (matching the CLI's lazy auth).
async fn connect(cfg: &Config, backend: Backend) -> Result<AnyClient, String> {
    match backend {
        Backend::Source => {
            let auth = if cfg.source.needs_gcp() {
                Some(TokenSource::discover().await.map_err(err_str)?)
            } else {
                None
            };
            cfg.source.build(auth.as_ref()).await.map_err(err_str)
        }
        Backend::Sink => {
            let auth = if cfg.sink.needs_gcp() {
                Some(TokenSource::discover().await.map_err(err_str)?)
            } else {
                None
            };
            cfg.sink.build(auth.as_ref()).await.map_err(err_str)
        }
    }
}

/// Package a query result set as `fmt`: structured grid data for the Table
/// format (rendered by the GUI's grid), pre-rendered text for
/// Vertical/CSV/JSON.
/// `limited` marks that the caller truncated the fetch to the row limit, so
/// the output can say "showing first N row(s) (limited)".
fn package_rows(rows: &[Row], fmt: Format, limited: bool) -> Result<RunOutput, String> {
    match fmt {
        Format::Table => Ok(RunOutput::Grid(GridData::from_rows(rows, limited))),
        Format::Vertical | Format::Csv | Format::Json => {
            let n = rows.len();
            let text = query::render(rows, fmt, false, 40).map_err(err_str)?;
            let note = if limited {
                format!("{n} row(s) — showing first {n} (limited)")
            } else {
                format!("{n} row(s)")
            };
            Ok(RunOutput::Text(format!("{text}\n{note}")))
        }
    }
}

// ─── Object explorer ────────────────────────────────────────────────────────

/// The connection the object explorer targets — a snapshot of the Database
/// view's current selection, resolved exactly the way the run functions
/// resolve theirs: the saved connection when one is selected, otherwise the
/// config file's source or sink backend.
#[derive(Debug, Clone)]
pub struct Target {
    /// The selected saved connection, if any (takes precedence).
    pub conn: Option<String>,
    /// The config file path (used when no saved connection is selected).
    pub path: String,
    /// Which config backend to target (used when no saved connection is
    /// selected).
    pub backend: Backend,
}

impl Target {
    /// A target that is just a saved connection by name. The other fields are
    /// unread in that case, but going through `Target` keeps every operation
    /// on one connection path — and so one cache.
    pub fn saved(name: String) -> Target {
        Target {
            conn: Some(name),
            path: String::new(),
            backend: Backend::Source,
        }
    }
}

/// Why listing tables failed: the backend genuinely lacks the capability
/// (BigQuery — its config has no dataset scope), which the panel shows as a
/// dim note rather than an error, or an ordinary failure for the status bar.
/// Both messages are already secret-redacted.
#[derive(Debug, Clone)]
pub enum ExplorerError {
    Unsupported(String),
    Other(String),
}

/// Connect to the explorer's target (see [`Target`]), transparently opening
/// the saved connection's SSH tunnel when it has one configured.
///
/// Returns a [`BuiltConnection`] rather than a bare [`AnyClient`]: for a
/// tunneled saved connection, `BuiltConnection` is what keeps the tunnel
/// alive (its `Drop` tears the tunnel down) — callers must hold the returned
/// value in scope for as long as they use `.client`, same contract as the
/// CLI's `conn test`/`conn add --test`. Config-file (non-saved-connection)
/// targets have no tunnel of their own, so they're wrapped with
/// [`BuiltConnection::direct`] to share this uniform return type.
async fn connect_target(target: &Target) -> Result<Arc<BuiltConnection>, String> {
    let key = cache_key(target);
    if let Some(cached) = cached_connection(&key).await {
        // Cheap liveness probe (a `SELECT 1`) before handing a cached
        // connection back. A pool can outlive the server that fed it, and an
        // SSH tunnel can be cut without either side noticing, so reuse has to
        // be validated rather than assumed — but validating costs one round
        // trip where rebuilding costs a full multi-hop handshake.
        if cached.client.connect().await.is_ok() {
            return Ok(cached);
        }
        evict_connection(&key).await;
    }

    let built = Arc::new(build_connection(target).await?);
    store_connection(key, Arc::clone(&built)).await;
    Ok(built)
}

/// Open a new connection to `target`, with no cache involved.
async fn build_connection(target: &Target) -> Result<BuiltConnection, String> {
    match &target.conn {
        Some(name) => {
            let c = saved_connection(name.clone()).await?;
            let auth = if c.needs_gcp() {
                Some(TokenSource::discover().await.map_err(err_str)?)
            } else {
                None
            };
            c.build(auth.as_ref()).await.map_err(err_str)
        }
        None => {
            let cfg = load_config(&target.path)?;
            connect(&cfg, target.backend)
                .await
                .map(BuiltConnection::direct)
        }
    }
}

/// Identity of a connection for caching: the saved connection's name, or the
/// config path plus which backend within it. Two targets sharing a key
/// resolve to the same server through the same route.
fn cache_key(target: &Target) -> String {
    match &target.conn {
        Some(name) => format!("conn:{name}"),
        None => format!("cfg:{}:{:?}", target.path, target.backend),
    }
}

/// Live connections, keyed by [`cache_key`].
///
/// Every operation used to connect and drop, which for a tunneled saved
/// connection meant a fresh multi-hop SSH handshake and a fresh pool **per
/// query**. It also meant nothing session-scoped could survive between runs:
/// a temp table, a `SET`, a changed `search_path` all vanished the moment the
/// statement finished, which is not how any other client behaves.
///
/// Entries live for the process. `BuiltConnection` owns the tunnel handle, so
/// holding it here is what keeps the tunnel up; dropping an entry tears it
/// down. Failed builds are never cached.
static CONNECTIONS: OnceLock<Mutex<HashMap<String, Arc<BuiltConnection>>>> = OnceLock::new();

fn connections() -> &'static Mutex<HashMap<String, Arc<BuiltConnection>>> {
    CONNECTIONS.get_or_init(Default::default)
}

async fn cached_connection(key: &str) -> Option<Arc<BuiltConnection>> {
    connections().lock().await.get(key).cloned()
}

async fn store_connection(key: String, built: Arc<BuiltConnection>) {
    connections().lock().await.insert(key, built);
}

async fn evict_connection(key: &str) {
    connections().lock().await.remove(key);
}

/// Drop every cached connection, closing pools and tearing down tunnels.
///
/// Called when the saved-connection store changes, since an edited or deleted
/// connection must not keep serving from the credentials it had before.
pub async fn reset_connections() {
    connections().lock().await.clear();
}

/// List the tables visible to the explorer's target connection, together
/// with the connection's SQL dialect (used to quote identifiers in generated
/// SQL). An [`Error::Unsupported`](db_tabula::Error::Unsupported) backend is
/// reported distinctly so the UI can present it as a capability note.
pub async fn list_tables(target: Target) -> Result<(Dialect, Vec<TableInfo>), ExplorerError> {
    let built = connect_target(&target)
        .await
        .map_err(ExplorerError::Other)?;
    let client = &built.client;
    let dialect = client.dialect();
    match client.list_tables().await {
        Ok(tables) => Ok((dialect, tables)),
        Err(e @ db_tabula::Error::Unsupported { .. }) => {
            Err(ExplorerError::Unsupported(err_str(e)))
        }
        Err(e) => Err(ExplorerError::Other(err_str(e))),
    }
}

/// Introspect `table` on the explorer's target connection.
///
/// Every backend's `read_schema` binds the *bare* table name (schema
/// resolution follows the backend's own convention — e.g. Postgres uses
/// `current_schema()`), so callers pass [`TableInfo::name`], not a
/// schema-qualified string.
pub async fn read_table_schema(target: Target, table: String) -> Result<TableSchema, String> {
    let built = connect_target(&target).await?;
    built.client.read_schema(&table).await.map_err(err_str)
}

/// Run `sql` against `backend` and package the result set as `fmt`.
///
/// `limit` stops the *fetch*, not just the render: the rows are streamed and
/// the read ends as soon as the cap is reached, so `SELECT * FROM huge_table`
/// with the picker on 500 pulls about 500 rows off the wire. It used to fetch
/// every row and then truncate the vector, which meant the picker bounded
/// what was displayed while the whole table still went through memory.
///
/// This is not a SQL `LIMIT` — one cannot be injected reliably into arbitrary
/// user SQL — so the server may still do the full work; what changes is what
/// crosses the wire and what the client holds.
pub async fn run_query(
    path: String,
    sql: String,
    backend: Backend,
    fmt: Format,
    limit: Option<usize>,
) -> Result<RunOutput, String> {
    if sql.trim().is_empty() {
        return Err("query is empty".into());
    }
    let cfg = load_config(&path)?;
    let client = connect(&cfg, backend).await?;
    let (rows, limited) = db_tabula::query::fetch_rows(&client, &sql, limit)
        .await
        .map_err(err_str)?;
    package_rows(&rows, fmt, limited)
}

/// Run `sql` against a saved connection and package the result set as `fmt`.
/// `limit` behaves exactly as in [`run_query`] (client-side cap after fetch).
pub async fn run_query_conn(
    name: String,
    sql: String,
    fmt: Format,
    limit: Option<usize>,
) -> Result<RunOutput, String> {
    if sql.trim().is_empty() {
        return Err("query is empty".into());
    }
    let built = connect_target(&Target::saved(name)).await?;
    let (rows, limited) = db_tabula::query::fetch_rows(&built.client, &sql, limit)
        .await
        .map_err(err_str)?;
    package_rows(&rows, fmt, limited)
}

/// Run `sql` against `target` as one transaction — every statement applies or
/// none does (on Cloudflare D1, one `batch` request) — instead of statement by
/// statement. The statements are executed, not queried, so the output is a
/// confirmation line. See [`db_tabula::query::run_atomic`] for what is refused.
pub async fn run_query_atomic(target: Target, sql: String) -> Result<RunOutput, String> {
    if sql.trim().is_empty() {
        return Err("query is empty".into());
    }
    let built = connect_target(&target).await?;
    let dialect = built.client.dialect();
    let n = db_tabula::query::run_atomic(&built.client, &sql, dialect)
        .await
        .map_err(err_str)?;
    Ok(RunOutput::Text(format!(
        "{n} statement(s) applied as one transaction\n"
    )))
}

/// Show the backend's execution plan for `sql` against `target` — resolved
/// exactly the way the query runs resolve theirs (saved connection first,
/// else the config's chosen backend).
///
/// EXPLAIN never executes the query, so callers must not record it to the
/// query history. Backends without a reachable plan facility (SQL Server,
/// Spanner) return a clear "not supported" error including a hint at an
/// alternative — that message *is* the UX; multi-statement input is rejected
/// the same way. Errors are secret-redacted like every other op.
pub async fn run_explain(target: Target, sql: String) -> Result<RunOutput, String> {
    if sql.trim().is_empty() {
        return Err("query is empty".into());
    }
    let built = connect_target(&target).await?;
    built
        .client
        .explain(&sql)
        .await
        .map(RunOutput::Text)
        .map_err(err_str)
}

/// Execute a batch of SQL statements against `target` — the grid editor's
/// UPDATE writeback — using the same connection resolution as query runs.
/// Returns the number of statements executed. Callers gate this behind the
/// destructive-run confirmation; errors are secret-redacted like every op.
///
/// Applied atomically. The user edits several rows, reviews them together and
/// confirms once, so the batch has to succeed or fail as the one action it
/// looked like: running the statements independently meant a constraint
/// violation on the fourth row left the first three committed, with the grid
/// still showing all four as pending and no way to undo the difference.
pub async fn run_execute(target: Target, statements: Vec<String>) -> Result<usize, String> {
    if statements.is_empty() {
        return Err("nothing to apply".into());
    }
    let built = connect_target(&target).await?;
    let n = statements.len();
    built
        .client
        .execute_atomic(&statements)
        .await
        .map_err(err_str)?;
    Ok(n)
}

/// Introspect a table on the sink backend, as a design summary or as DDL.
pub async fn run_schema(path: String, table: Option<String>, ddl: bool) -> Result<String, String> {
    let cfg = load_config(&path)?;
    let table = table.unwrap_or_else(|| cfg.sink.table().to_string());
    let sink = connect(&cfg, Backend::Sink).await?;
    let dialect = sink.dialect();
    let schema = sink.read_schema(&table).await.map_err(err_str)?;
    if ddl {
        Ok(schema.create_ddl(dialect))
    } else {
        Ok(schema.to_string())
    }
}

/// Introspect a table on a saved connection (CLI parity with
/// `schema -C <conn> --table <t>`), as a design summary or as DDL.
pub async fn run_schema_conn(name: String, table: String, ddl: bool) -> Result<String, String> {
    if table.trim().is_empty() {
        return Err("table is required when using a saved connection".into());
    }
    let built = connect_target(&Target::saved(name)).await?;
    let dialect = built.client.dialect();
    let schema = built.client.read_schema(&table).await.map_err(err_str)?;
    if ddl {
        Ok(schema.create_ddl(dialect))
    } else {
        Ok(schema.to_string())
    }
}

/// What the Relations op does beyond finding candidates by name.
#[derive(Debug, Clone, Copy, Default)]
pub struct RelationsOptions {
    /// Check each candidate against the data.
    pub verify: bool,
    /// Also search the data for role-named references no name reveals.
    pub discover: bool,
    /// Append the migration that declares the references the data honours
    /// (`relations --emit-migration`). Implies `verify`.
    pub migration: bool,
}

/// Find relationships the target's live schema implies but never declares —
/// `db-tabula relations -C <conn>` from the desktop (see the CLI's
/// `relations`, `discover` and `declare` modules, which this calls rather than
/// re-implements).
pub async fn run_relations(target: Target, opts: RelationsOptions) -> Result<String, String> {
    use db_tabula::{declare, discover as disc, introspect, relations};

    let verify = opts.verify || opts.migration;
    let discover = opts.discover;
    let built = connect_target(&target).await?;
    let schema = introspect::schema(&built.client).await.map_err(err_str)?;
    let mut findings = relations::infer(&schema, core_wasm::analyze::Confidence::Low);
    if verify {
        relations::verify(&built.client, &schema, &mut findings).await;
    }
    let mut report = None;
    if discover {
        let known = core_wasm::analyze::infer_relations(&schema)
            .into_iter()
            .map(|c| (c.from_table.to_lowercase(), c.from_column.to_lowercase()))
            .collect();
        let (found, r) = disc::discover(
            &built.client,
            &schema,
            &known,
            disc::Options {
                any_column: false,
                max_checks: 300,
            },
        )
        .await;
        findings.extend(found);
        report = Some(r);
    }
    let mut text = relations_report(&findings, verify || discover, report);
    if opts.migration {
        text.push('\n');
        match declare::migration(
            built.client.dialect(),
            &schema,
            &findings,
            declare::Options::default(),
        ) {
            Some(sql) => text.push_str(&sql),
            None => text.push_str("-- This engine has no migration for declaring constraints.\n"),
        }
    }
    Ok(redact_secrets(&text))
}

/// The Relations op's output: each candidate as the CLI renders it, then the
/// `-- @ref` lines to accept the ones the data supports, then a summary.
pub fn relations_report(
    findings: &[db_tabula::relations::Finding],
    checked: bool,
    discovery: Option<db_tabula::discover::Report>,
) -> String {
    use db_tabula::relations;

    if findings.is_empty() {
        return "No undeclared relationships found.\n".to_string();
    }
    let mut out: Vec<String> = findings.iter().map(relations::render).collect();
    let accept: Vec<String> = findings
        .iter()
        .filter(|f| f.supported())
        .map(|f| relations::hint_line(&f.candidate))
        .collect();
    if !accept.is_empty() {
        out.push(String::new());
        out.push(if checked {
            "To record the references the data supports, append to your schema:".to_string()
        } else {
            "To record these references, append to your schema:".to_string()
        });
        out.extend(accept);
    }
    out.push(String::new());
    let supported = findings.iter().filter(|f| f.supported()).count();
    out.push(if checked {
        format!(
            "{} candidate(s), {supported} consistent with the data",
            findings.len()
        )
    } else {
        format!("{} candidate(s)", findings.len())
    });
    if let Some(r) = discovery {
        out.push(format!(
            "discovery: {} column(s) searched, {} containment check(s){}",
            r.columns,
            r.checks,
            if r.skipped > 0 {
                format!(", {} skipped (cap 300)", r.skipped)
            } else {
                String::new()
            }
        ));
    }
    out.join("\n") + "\n"
}

/// Preflight source/sink connectivity and sink-table readiness.
pub async fn run_check(path: String) -> Result<String, String> {
    let cfg = load_config(&path)?;
    let table = cfg.sink.table().to_string();
    let source = connect(&cfg, Backend::Source).await?;
    let sink = connect(&cfg, Backend::Sink).await?;
    let report = check::run_checks(&source, &sink, &table).await;
    let mut out = String::new();
    for item in &report.items {
        let mark = if item.ok { "✓" } else { "✗" };
        // Failed checks echo the underlying error, which may include the
        // connection string — scrub secrets before it reaches the output pane.
        out.push_str(&format!(
            "{mark} {}: {}\n",
            item.name,
            redact_secrets(&item.detail)
        ));
    }
    out.push_str(if report.all_ok() {
        "\nall checks passed"
    } else {
        "\none or more checks failed"
    });
    Ok(out)
}

/// Report schema drift between the `[schema]` design and the live sink table.
pub async fn run_diff(path: String) -> Result<String, String> {
    let cfg = load_config(&path)?;
    let desired = cfg
        .desired_schema()
        .map_err(err_str)?
        .ok_or_else(|| "diff requires a `[schema]` section in the config".to_string())?;
    let sink = connect(&cfg, Backend::Sink).await?;
    match migrate::current_schema(&sink, &desired.table)
        .await
        .map_err(err_str)?
    {
        None => Ok(format!(
            "table `{}` does not exist in the sink",
            desired.table
        )),
        Some(current) => {
            let diff = desired.diff(&current);
            if diff.is_empty() {
                Ok(format!(
                    "no drift: `{}` matches the declared design",
                    desired.table
                ))
            } else {
                Ok(format!(
                    "schema drift for `{}` (+ add, - only in DB, ~ change, ! key):\n{}",
                    desired.table,
                    diff.summary()
                ))
            }
        }
    }
}

/// Plan the DDL to bring the sink up to the `[schema]` design, and — when
/// `apply` — execute it. `allow_destructive` includes DROP/ALTER in the plan.
pub async fn run_migrate(
    path: String,
    apply: bool,
    allow_destructive: bool,
) -> Result<String, String> {
    let cfg = load_config(&path)?;
    let desired = cfg
        .desired_schema()
        .map_err(err_str)?
        .ok_or_else(|| "migrate requires a `[schema]` section in the config".to_string())?;
    let sink = connect(&cfg, Backend::Sink).await?;
    let plan = migrate::plan(&sink, &desired, allow_destructive)
        .await
        .map_err(err_str)?;
    if plan.is_empty() {
        return Ok(format!("`{}` is already up to date", desired.table));
    }
    let mut out = String::new();
    for stmt in &plan.statements {
        out.push_str(stmt);
        out.push_str(";\n");
    }
    for warn in &plan.warnings {
        out.push_str(&format!("-- warning: {warn}\n"));
    }
    let n = plan.statements.len();
    if apply {
        migrate::apply(&sink, &plan).await.map_err(err_str)?;
        out.push_str(&format!("\napplied {n} statement(s)"));
    } else {
        out.push_str(&format!(
            "\ndry run: {n} statement(s) planned (not applied)"
        ));
    }
    Ok(out)
}

/// Run a sync from the source into the sink. With `write` it streams + UPSERTs
/// (and deletes when `prune`); otherwise it fetches + validates only.
pub async fn run_sync(path: String, write: bool, prune: bool) -> Result<String, String> {
    let cfg = load_config(&path)?;
    let table = cfg.sink.table().to_string();
    let query = cfg.source.query().to_string();
    let prune = prune || cfg.sync.prune;
    let source = connect(&cfg, Backend::Source).await?;
    let target = connect(&cfg, Backend::Sink).await?;
    let engine = SyncEngine::new(source, target, query, table, cfg.sync.batch_size, prune);
    let report = engine.run(!write).await.map_err(err_str)?;
    if report.dry_run {
        Ok(format!(
            "dry run: fetched {} row(s), validated against target design (no writes)",
            report.fetched
        ))
    } else {
        Ok(format!(
            "synced: {} fetched, {} upserted, {} deleted",
            report.fetched, report.upserted, report.deleted
        ))
    }
}

// ─── Connections view (`connections.rs`) ───────────────────────────────────

/// Run something on the saved connections off the async threads: it may block
/// for as long as the OS asks the user to unlock the encryption key. One at a
/// time, so that two edits cannot undo each other.
async fn on_store<T: Send + 'static>(
    f: impl FnOnce() -> db_tabula::Result<T> + Send + 'static,
) -> Result<T, String> {
    static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());
    tokio::task::spawn_blocking(move || {
        let _one = ONE_AT_A_TIME
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        f()
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(err_str)
}

async fn saved_connection(name: String) -> Result<SavedConnection, String> {
    on_store(move || conn::get(&name)).await
}

/// Read the saved connections.
pub async fn load_connections() -> StoreResult {
    on_store(conn::load_reporting).await
}

/// Remove a connection from the ones on disk.
pub async fn remove_connection(name: String) -> StoreResult {
    on_store(move || {
        let mut store = conn::load_reporting()?.0;
        store.remove(&name);
        let not_encrypted = conn::save_reporting(&store)?;
        Ok((store, not_encrypted))
    })
    .await
}

/// Add a connection to the ones on disk, in place of the one called `editing`
/// if given. `name_taken` is the error if another one has that name by now.
pub async fn save_connection(
    editing: Option<String>,
    name: String,
    saved: SavedConnection,
    name_taken: String,
) -> StoreResult {
    on_store(move || {
        let mut store = conn::load_reporting()?.0;
        if let Some(old) = editing {
            store.remove(&old);
        }
        if store.contains_key(&name) {
            return Err(db_tabula::Error::config(name_taken));
        }
        store.insert(name, saved);
        let not_encrypted = conn::save_reporting(&store)?;
        Ok((store, not_encrypted))
    })
    .await
}

/// Test connectivity for an already-saved connection — the Connections view's
/// per-row Test action, going through the exact same path `db-tabula conn
/// test` uses (see [`SavedConnection::test_connection`]).
pub async fn test_saved_connection(name: String) -> Result<Option<String>, String> {
    let c = saved_connection(name).await?;
    test_connection_profile(&c).await
}

/// Test connectivity for a not-yet-saved connection — the Add/Edit form's
/// "Test connection" button, run before the user commits to Save. Same path
/// as [`test_saved_connection`], just against a profile that only exists in
/// the form so far.
pub async fn test_draft_connection(saved: SavedConnection) -> Result<Option<String>, String> {
    test_connection_profile(&saved).await
}

/// Shared test path: discover GCP credentials only when the backend needs
/// them (matching the CLI's lazy auth), then build — through its SSH tunnel,
/// if configured — and verify connectivity. Returns the SSH host-key TOFU
/// warning, if any.
async fn test_connection_profile(c: &SavedConnection) -> Result<Option<String>, String> {
    let auth = if c.needs_gcp() {
        Some(TokenSource::discover().await.map_err(err_str)?)
    } else {
        None
    };
    c.test_connection(auth.as_ref()).await.map_err(err_str)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    /// The desktop's Vertical format goes through `package_rows` as
    /// pre-rendered text (not a grid). Adversarial data must come out
    /// sanitized exactly as in the CLI: an ANSI escape in a value renders
    /// as the visible `␛` glyph, and long values are not truncated.
    #[test]
    fn package_rows_vertical_is_text_with_sanitized_controls() {
        use db_tabula::model::Value;
        let mut row = db_tabula::model::Row::new();
        row.insert("名前", Value::String("a\x1b[31mb".into()));
        row.insert("long", Value::String("x".repeat(300)));
        let out = package_rows(&[row], Format::Vertical, false).unwrap();
        match out {
            RunOutput::Text(text) => {
                assert!(text.contains("-[ RECORD 1 ]-"));
                assert!(text.contains("a␛[31mb"), "ANSI not sanitized: {text:?}");
                assert!(!text.contains('\x1b'));
                assert!(
                    text.contains(&"x".repeat(300)),
                    "vertical must not truncate"
                );
            }
            RunOutput::Grid(_) => panic!("Vertical must package as text, not a grid"),
        }
    }

    /// Serializes every test in this module that touches
    /// `DB_TABULA_CONNECTIONS` (a process-global env var) — `cargo test` runs
    /// tests in this binary concurrently by default, and two tests each
    /// pointing it at their own temp file would otherwise race on the same
    /// key. An async-aware `tokio::sync::Mutex` (not `std::sync::Mutex`) so
    /// the guard can be held across each test's `.await`.
    pub(crate) static ENV_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

    /// Points `DB_TABULA_CONNECTIONS` at a fresh temp file holding `store`
    /// for the lifetime of the guard; restores (unsets) it and deletes the
    /// file on drop. Callers must hold `ENV_LOCK` for at least as long as
    /// this guard lives.
    ///
    /// Passwords are encrypted with a throwaway key, so that no test depends on
    /// a credential store or writes to the developer's own. It stays set, as
    /// every test uses the same.
    pub(crate) struct TempStore {
        pub(crate) path: std::path::PathBuf,
    }

    impl TempStore {
        pub(crate) fn with(store: &conn::Store) -> TempStore {
            static NEXT: AtomicU32 = AtomicU32::new(0);
            // The file goes in a directory of its own, never straight into
            // `temp_dir()`: `conn::save` chmods the store's *parent* to 0700,
            // and the shared temp dir refuses that (`EPERM` on macOS, whose
            // per-user `/var/folders/…/T` carries the `sunlnk` flag; likewise
            // on Linux, where `/tmp` belongs to root).
            let dir = std::env::temp_dir().join(format!(
                "db-tabula-gui-conn-test-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed),
            ));
            std::fs::create_dir_all(&dir).expect("create temp connections dir");
            let path = dir.join("connections.toml");
            std::env::set_var("DB_TABULA_CONNECTIONS", &path);
            std::env::set_var("DB_TABULA_SECRET_KEY", format!("{}=", "A".repeat(43)));
            conn::save(store).expect("save temp connections store");
            TempStore { path }
        }
    }

    impl Drop for TempStore {
        fn drop(&mut self) {
            std::env::remove_var("DB_TABULA_CONNECTIONS");
            if let Some(dir) = self.path.parent() {
                let _ = std::fs::remove_dir_all(dir);
            }
        }
    }

    /// A saved connection whose SSH tunnel targets a bogus, unreachable hop
    /// (loopback, a port nothing listens on). Dialing it fails immediately
    /// with an error naming the SSH hop (see `ssh_tunnel::open_tunnel`'s
    /// `"connecting to SSH hop {host}:{port}: {e}"`) — a *different* failure
    /// than trying to reach the (equally bogus) database host directly would
    /// produce. That difference is what makes this a reliable, live-server-
    /// free regression check for the `c.profile.build()` (bypasses the
    /// tunnel) vs `c.build()` (opens it first) bug: asserting the error
    /// mentions the SSH hop proves the tunnel was actually attempted.
    /// The Relations op end to end against a real SQLite file through a saved
    /// connection: a named reference found and checked, a role-named one
    /// found only by searching the data, and the `@ref` lines offered for
    /// exactly the references the data supports.
    #[tokio::test]
    async fn relations_finds_checks_and_discovers_on_a_live_database() {
        let _lock = ENV_LOCK.lock().await;
        let dir = std::env::temp_dir().join(format!("db-tabula-gui-rel-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let db = dir.join("shop.db");
        let _ = std::fs::remove_file(&db);
        std::fs::write(&db, b"").expect("create db file");

        let mut store = conn::Store::new();
        store.insert(
            "lite".into(),
            conn::SavedConnection {
                profile: db_tabula::conn::Connection::Sqlite {
                    path: db.display().to_string(),
                },
                group: None,
                ssh: None,
                sql_files: vec![],
                schema_file: None,
            },
        );
        let _store = TempStore::with(&store);
        let target = || Target::saved("lite".into());

        let mut setup = vec![
            "CREATE TABLE customers (id INTEGER PRIMARY KEY)".to_string(),
            "CREATE TABLE orders (id INTEGER PRIMARY KEY, customer_id INTEGER NOT NULL)".into(),
            "CREATE TABLE payments (id INTEGER PRIMARY KEY, order_id INTEGER)".into(),
            "CREATE TABLE employees (id INTEGER PRIMARY KEY, manager_id INTEGER)".into(),
            "INSERT INTO customers VALUES (1), (2)".into(),
            "INSERT INTO orders VALUES (10, 1), (11, 2)".into(),
            "INSERT INTO payments VALUES (100, 10), (101, 99)".into(),
        ];
        for i in 1..=15 {
            let boss = if i == 1 {
                "NULL".to_string()
            } else {
                ((i - 1) % 11 + 1).to_string()
            };
            setup.push(format!("INSERT INTO employees VALUES ({i}, {boss})"));
        }
        run_execute(target(), setup).await.expect("setup");

        let names_only = run_relations(target(), RelationsOptions::default())
            .await
            .expect("names");
        assert!(
            names_only.contains("orders.customer_id → customers.id"),
            "{names_only}"
        );
        assert!(
            !names_only.contains("manager_id"),
            "names cannot see role names:\n{names_only}"
        );

        let full = run_relations(
            target(),
            RelationsOptions {
                verify: true,
                discover: true,
                migration: false,
            },
        )
        .await
        .expect("full");
        assert!(full.contains("declarable as it stands"), "{full}");
        assert!(
            full.contains("1 of 2 non-null value(s) have no match"),
            "{full}"
        );
        assert!(
            full.contains("employees.manager_id → employees.id"),
            "{full}"
        );
        assert!(
            full.contains("-- @ref orders.customer_id -> customers.id"),
            "{full}"
        );
        assert!(
            full.contains("-- @ref employees.manager_id -> employees.id"),
            "{full}"
        );
        assert!(
            !full.contains("-- @ref payments.order_id"),
            "a reference the data contradicts is not offered:\n{full}"
        );
        assert!(full.contains("discovery:"), "{full}");

        // The migration option checks the data itself (no `verify` needed)
        // and appends what `relations --emit-migration` writes — on SQLite,
        // the references to rebuild with, since it cannot ALTER one in.
        let migration = run_relations(
            target(),
            RelationsOptions {
                migration: true,
                ..RelationsOptions::default()
            },
        )
        .await
        .expect("migration");
        assert!(
            migration.contains("-- Generated by `db-tabula relations --emit-migration`."),
            "{migration}"
        );
        assert!(
            migration.contains("--   orders.customer_id REFERENCES customers(id)"),
            "{migration}"
        );
        assert!(
            migration.contains("payments.order_id → orders.id: 1 of 2"),
            "{migration}"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The query console's "one transaction" option against a real SQLite
    /// file: a failing script leaves nothing behind, a good one applies.
    #[tokio::test]
    async fn an_atomic_query_applies_all_or_nothing() {
        let _lock = ENV_LOCK.lock().await;
        let dir = std::env::temp_dir().join(format!("db-tabula-gui-atomic-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let db = dir.join("ledger.db");
        let _ = std::fs::remove_file(&db);
        std::fs::write(&db, b"").expect("create db file");
        let mut store = conn::Store::new();
        store.insert(
            "ledger".into(),
            conn::SavedConnection {
                profile: db_tabula::conn::Connection::Sqlite {
                    path: db.display().to_string(),
                },
                group: None,
                ssh: None,
                sql_files: vec![],
                schema_file: None,
            },
        );
        let _store = TempStore::with(&store);
        let target = || Target::saved("ledger".into());
        run_execute(
            target(),
            vec!["CREATE TABLE t (id INTEGER PRIMARY KEY)".into()],
        )
        .await
        .expect("setup");
        let count = || async {
            match run_query_conn(
                "ledger".into(),
                "SELECT COUNT(*) AS n FROM t".into(),
                Format::Csv,
                None,
            )
            .await
            .expect("count")
            {
                RunOutput::Text(t) => t,
                other => panic!("unexpected output: {other:?}"),
            }
        };

        let err = run_query_atomic(
            target(),
            "INSERT INTO t VALUES (1); INSERT INTO t VALUES (1);".into(),
        )
        .await
        .expect_err("the duplicate key fails the whole script");
        assert!(err.to_lowercase().contains("unique"), "{err}");
        let c = count().await;
        assert!(c.starts_with("n\n0\n"), "nothing applied: {c:?}");

        let ok = run_query_atomic(
            target(),
            "INSERT INTO t VALUES (1); INSERT INTO t VALUES (2);".into(),
        )
        .await
        .expect("applies");
        assert!(
            matches!(&ok, RunOutput::Text(t) if t.starts_with("2 statement(s) applied as one transaction")),
            "{ok:?}"
        );
        let c = count().await;
        assert!(c.starts_with("n\n2\n"), "both applied: {c:?}");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_empty_relations_report_says_so() {
        assert_eq!(
            relations_report(&[], true, None),
            "No undeclared relationships found.\n"
        );
    }

    fn tunneled_saved_connection() -> conn::SavedConnection {
        conn::SavedConnection {
            profile: db_tabula::conn::Connection::Postgres {
                url: "postgres://u:p@db.invalid.example:5432/db".into(),
            },
            group: None,
            ssh: Some(db_tabula::ssh_tunnel::SshTunnelConfig {
                hops: vec![db_tabula::ssh_tunnel::SshHop {
                    host: "127.0.0.1".into(),
                    port: 1, // nothing listens on port 1
                    user: "nobody".into(),
                    auth: db_tabula::ssh_tunnel::SshAuth::Password {
                        password: "x".into(),
                    },
                }],
            }),
            sql_files: vec![],
            schema_file: None,
        }
    }

    /// Regression test for the SSH-tunnel-bypass bug: `connect_target`
    /// (backing `list_tables`/`read_table_schema`/`run_explain`/
    /// `run_execute`) must go through `SavedConnection::build`, not
    /// `.profile.build()`.
    #[tokio::test]
    async fn connect_target_routes_saved_connection_through_ssh_tunnel() {
        let _lock = ENV_LOCK.lock().await;
        let mut store = conn::Store::new();
        store.insert("wh".into(), tunneled_saved_connection());
        let _store = TempStore::with(&store);

        let target = Target {
            conn: Some("wh".into()),
            path: String::new(),
            backend: Backend::Source,
        };
        let err = match connect_target(&target).await {
            Ok(_) => panic!("expected the bogus SSH hop to fail to connect"),
            Err(e) => e,
        };
        assert!(
            err.contains("SSH hop"),
            "expected an SSH-hop dial failure (proving the tunnel was attempted), got: {err}"
        );
    }

    /// Same regression, for `run_query_conn`'s direct `c.build(...)` call.
    #[tokio::test]
    async fn run_query_conn_routes_through_ssh_tunnel() {
        let _lock = ENV_LOCK.lock().await;
        let mut store = conn::Store::new();
        store.insert("wh".into(), tunneled_saved_connection());
        let _store = TempStore::with(&store);

        let err = run_query_conn("wh".into(), "SELECT 1".into(), Format::Table, None)
            .await
            .unwrap_err();
        assert!(err.contains("SSH hop"), "got: {err}");
    }

    /// Same regression, for `run_schema_conn`'s direct `c.build(...)` call.
    #[tokio::test]
    async fn run_schema_conn_routes_through_ssh_tunnel() {
        let _lock = ENV_LOCK.lock().await;
        let mut store = conn::Store::new();
        store.insert("wh".into(), tunneled_saved_connection());
        let _store = TempStore::with(&store);

        let err = run_schema_conn("wh".into(), "users".into(), false)
            .await
            .unwrap_err();
        assert!(err.contains("SSH hop"), "got: {err}");
    }
}
