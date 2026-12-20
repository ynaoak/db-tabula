//! Configuration loaded from a TOML file. See `db-tabula.example.toml`.
//!
//! `[source]` and `[sink]` are tagged by a `type` field (`bigquery`, `spanner`,
//! `postgres`, `mysql`, `sqlserver`, `sqlite`, `d1`), so any supported backend can be
//! a source or a sink.

use std::path::Path;

use serde::Deserialize;

use crate::auth::TokenSource;
use crate::client::{
    AnyClient, BigQueryClient, D1Client, MySqlClient, PostgresClient, SpannerClient,
    SqlServerClient, SqliteClient,
};
use crate::error::{Error, Result};
use crate::model::{Column, DataType, Dialect, TableSchema};

#[derive(Debug, Clone, Deserialize)]
pub struct Config {
    pub source: SourceConfig,
    pub sink: SinkConfig,
    #[serde(default)]
    pub sync: SyncConfig,
    /// Optional desired table design, used by `migrate`.
    #[serde(default)]
    pub schema: Option<SchemaConfig>,
}

// ---- Source -----------------------------------------------------------------

/// A data source: a backend plus the query that produces the rows.
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum SourceConfig {
    BigQuery(BigQueryConfig),
    Spanner(SpannerSource),
    Postgres(SqlSource),
    Mysql(SqlSource),
    /// SQL Server. `url` is an ADO connection string.
    Sqlserver(SqlSource),
    /// SQLite. Identified by a database-file `path`, not a `url` — see
    /// [`SqliteSource`].
    Sqlite(SqliteSource),
    /// Cloudflare D1 — see [`D1Conn`].
    D1(D1Source),
}

#[derive(Debug, Clone, Deserialize)]
pub struct BigQueryConfig {
    /// GCP project used to run/bill the query.
    pub project_id: String,
    /// Standard-SQL query whose result set is the source data.
    pub query: String,
    /// Query location, e.g. `US`, `asia-northeast1`. Optional.
    #[serde(default)]
    pub location: Option<String>,
    /// Page size for paged result fetching.
    #[serde(default = "default_bq_page_size")]
    pub page_size: u32,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SpannerSource {
    pub project_id: String,
    pub instance: String,
    pub database: String,
    /// Query whose result set is the source data.
    pub query: String,
}

impl SpannerSource {
    fn conn(&self) -> SpannerConn {
        SpannerConn {
            project_id: self.project_id.clone(),
            instance: self.instance.clone(),
            database: self.database.clone(),
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct SqlSource {
    /// Connection URL, e.g. `postgres://user:pw@host/db` or `mysql://…`.
    pub url: String,
    /// Query whose result set is the source data.
    pub query: String,
    #[serde(default = "default_max_connections")]
    pub max_connections: u32,
}

/// A SQLite source. SQLite is a local file rather than a server, so it is
/// addressed by `path` (the database file, or `:memory:`) instead of the
/// `url` the client/server backends take.
#[derive(Debug, Clone, Deserialize)]
pub struct SqliteSource {
    /// Path to the database file, e.g. `./data/app.db`, or `:memory:`.
    pub path: String,
    /// Query whose result set is the source data.
    pub query: String,
    #[serde(default = "default_max_connections")]
    pub max_connections: u32,
}

/// Cloudflare D1 connection parameters, shared by source and sink.
///
/// `api_token` is optional and falls back to `$CLOUDFLARE_API_TOKEN`;
/// `${VAR}` expansion also applies to it, like every other string here.
#[derive(Debug, Clone, Deserialize)]
pub struct D1Conn {
    pub account_id: String,
    /// The database UUID (`wrangler d1 list`), not its name.
    pub database_id: String,
    #[serde(default)]
    pub api_token: Option<String>,
}

impl D1Conn {
    fn build(&self) -> Result<AnyClient> {
        Ok(AnyClient::D1(D1Client::new(
            &self.account_id,
            &self.database_id,
            self.api_token.as_deref(),
        )?))
    }

    fn expand(&mut self, exp: &impl Fn(&mut String) -> Result<()>) -> Result<()> {
        exp(&mut self.account_id)?;
        exp(&mut self.database_id)?;
        if let Some(t) = &mut self.api_token {
            exp(t)?;
        }
        Ok(())
    }
}

/// A Cloudflare D1 source.
#[derive(Debug, Clone, Deserialize)]
pub struct D1Source {
    #[serde(flatten)]
    pub conn: D1Conn,
    /// Query whose result set is the source data.
    pub query: String,
}

impl SourceConfig {
    /// Force a single pooled connection (the REPL's session guarantee — see
    /// `conn::Connection::build_with_connections`). No-op for the HTTP
    /// backends.
    pub fn set_single_connection(&mut self) {
        match self {
            SourceConfig::Postgres(c) | SourceConfig::Mysql(c) | SourceConfig::Sqlserver(c) => {
                c.max_connections = 1
            }
            SourceConfig::Sqlite(c) => c.max_connections = 1,
            SourceConfig::BigQuery(_) | SourceConfig::Spanner(_) | SourceConfig::D1(_) => {}
        }
    }

    /// The query producing the source rows.
    pub fn query(&self) -> &str {
        match self {
            SourceConfig::BigQuery(c) => &c.query,
            SourceConfig::Spanner(c) => &c.query,
            SourceConfig::Postgres(c) | SourceConfig::Mysql(c) | SourceConfig::Sqlserver(c) => {
                &c.query
            }
            SourceConfig::Sqlite(c) => &c.query,
            SourceConfig::D1(c) => &c.query,
        }
    }

    /// The SQL dialect of this source (no connection required).
    pub fn dialect(&self) -> Dialect {
        match self {
            SourceConfig::BigQuery(_) => Dialect::BigQuery,
            SourceConfig::Spanner(_) => Dialect::Spanner,
            SourceConfig::Postgres(_) => Dialect::Postgres,
            SourceConfig::Mysql(_) => Dialect::MySql,
            SourceConfig::Sqlserver(_) => Dialect::SqlServer,
            SourceConfig::Sqlite(_) | SourceConfig::D1(_) => Dialect::Sqlite,
        }
    }

    /// True if this source needs Google Cloud credentials.
    pub fn needs_gcp(&self) -> bool {
        match self {
            SourceConfig::BigQuery(_) => crate::client::bigquery_needs_credentials(),
            // The emulator authenticates nobody, so demanding credentials
            // would make it unusable on a machine that has none — which is
            // the machine it exists for.
            SourceConfig::Spanner(_) => crate::client::spanner_needs_credentials(),
            _ => false,
        }
    }

    /// Build the backing client for this source. `auth` is required only for
    /// Google Cloud backends.
    pub async fn build(&self, auth: Option<&TokenSource>) -> Result<AnyClient> {
        Ok(match self {
            SourceConfig::BigQuery(c) => {
                AnyClient::BigQuery(BigQueryClient::new(c.clone(), bigquery_auth(auth)?))
            }
            SourceConfig::Spanner(c) => {
                AnyClient::Spanner(SpannerClient::new(c.conn(), spanner_auth(auth)?))
            }
            SourceConfig::Postgres(c) => {
                AnyClient::Postgres(PostgresClient::connect(&c.url, c.max_connections).await?)
            }
            SourceConfig::Mysql(c) => {
                AnyClient::MySql(MySqlClient::connect(&c.url, c.max_connections).await?)
            }
            SourceConfig::Sqlserver(c) => {
                AnyClient::SqlServer(Box::new(SqlServerClient::connect(&c.url).await?))
            }
            SourceConfig::Sqlite(c) => {
                AnyClient::Sqlite(SqliteClient::connect(&c.path, c.max_connections).await?)
            }
            SourceConfig::D1(c) => c.conn.build()?,
        })
    }
}

fn require_auth(auth: Option<&TokenSource>) -> Result<TokenSource> {
    auth.cloned()
        .ok_or_else(|| Error::config("Google Cloud credentials are required for this backend"))
}

/// Credentials for a Spanner client: required against Cloud Spanner, absent
/// against the emulator (`SPANNER_EMULATOR_HOST`), which authenticates nobody.
pub(crate) fn spanner_auth(auth: Option<&TokenSource>) -> Result<Option<TokenSource>> {
    if crate::client::spanner_needs_credentials() {
        Ok(Some(require_auth(auth)?))
    } else {
        Ok(None)
    }
}

/// The same, for BigQuery and `BIGQUERY_EMULATOR_HOST`.
pub(crate) fn bigquery_auth(auth: Option<&TokenSource>) -> Result<Option<TokenSource>> {
    if crate::client::bigquery_needs_credentials() {
        Ok(Some(require_auth(auth)?))
    } else {
        Ok(None)
    }
}

// ---- Sink -------------------------------------------------------------------

/// A data sink: a backend plus the table to UPSERT into.
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum SinkConfig {
    Spanner(SpannerSink),
    Postgres(SqlSink),
    Mysql(SqlSink),
    /// SQL Server. `url` is an ADO connection string.
    Sqlserver(SqlSink),
    /// SQLite. Identified by a database-file `path`, not a `url` — see
    /// [`SqliteSink`].
    Sqlite(SqliteSink),
    /// Cloudflare D1 — see [`D1Conn`].
    D1(D1Sink),
}

/// A Cloudflare D1 sink.
#[derive(Debug, Clone, Deserialize)]
pub struct D1Sink {
    #[serde(flatten)]
    pub conn: D1Conn,
    /// Target table to UPSERT into.
    pub table: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SpannerSink {
    pub project_id: String,
    pub instance: String,
    pub database: String,
    /// Target table to UPSERT into.
    pub table: String,
}

impl SpannerSink {
    fn conn(&self) -> SpannerConn {
        SpannerConn {
            project_id: self.project_id.clone(),
            instance: self.instance.clone(),
            database: self.database.clone(),
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct SqlSink {
    /// Connection URL, e.g. `postgres://user:pw@host/db` or `mysql://…`.
    pub url: String,
    /// Target table to UPSERT into.
    pub table: String,
    #[serde(default = "default_max_connections")]
    pub max_connections: u32,
}

/// A SQLite sink. Addressed by `path`, for the same reason as
/// [`SqliteSource`].
#[derive(Debug, Clone, Deserialize)]
pub struct SqliteSink {
    /// Path to the database file, e.g. `./data/app.db`, or `:memory:`.
    pub path: String,
    /// Target table to UPSERT into.
    pub table: String,
    #[serde(default = "default_max_connections")]
    pub max_connections: u32,
}

/// Cloud Spanner connection parameters, shared by source and sink.
#[derive(Debug, Clone, Deserialize)]
pub struct SpannerConn {
    pub project_id: String,
    pub instance: String,
    pub database: String,
}

impl SinkConfig {
    /// Force a single pooled connection — see
    /// [`SourceConfig::set_single_connection`].
    pub fn set_single_connection(&mut self) {
        match self {
            SinkConfig::Postgres(c) | SinkConfig::Mysql(c) | SinkConfig::Sqlserver(c) => {
                c.max_connections = 1
            }
            SinkConfig::Sqlite(c) => c.max_connections = 1,
            SinkConfig::Spanner(_) | SinkConfig::D1(_) => {}
        }
    }

    /// The target table name.
    pub fn table(&self) -> &str {
        match self {
            SinkConfig::Spanner(c) => &c.table,
            SinkConfig::Postgres(c) | SinkConfig::Mysql(c) | SinkConfig::Sqlserver(c) => &c.table,
            SinkConfig::Sqlite(c) => &c.table,
            SinkConfig::D1(c) => &c.table,
        }
    }

    /// The SQL dialect of this sink (no connection required).
    pub fn dialect(&self) -> Dialect {
        match self {
            SinkConfig::Spanner(_) => Dialect::Spanner,
            SinkConfig::Postgres(_) => Dialect::Postgres,
            SinkConfig::Mysql(_) => Dialect::MySql,
            SinkConfig::Sqlserver(_) => Dialect::SqlServer,
            SinkConfig::Sqlite(_) | SinkConfig::D1(_) => Dialect::Sqlite,
        }
    }

    /// True if this sink needs Google Cloud credentials.
    pub fn needs_gcp(&self) -> bool {
        match self {
            SinkConfig::Spanner(_) => crate::client::spanner_needs_credentials(),
            _ => false,
        }
    }

    /// Build the backing client for this sink. `auth` is required only for
    /// Google Cloud backends.
    pub async fn build(&self, auth: Option<&TokenSource>) -> Result<AnyClient> {
        Ok(match self {
            SinkConfig::Spanner(c) => {
                AnyClient::Spanner(SpannerClient::new(c.conn(), spanner_auth(auth)?))
            }
            SinkConfig::Postgres(c) => {
                AnyClient::Postgres(PostgresClient::connect(&c.url, c.max_connections).await?)
            }
            SinkConfig::Mysql(c) => {
                AnyClient::MySql(MySqlClient::connect(&c.url, c.max_connections).await?)
            }
            SinkConfig::Sqlserver(c) => {
                AnyClient::SqlServer(Box::new(SqlServerClient::connect(&c.url).await?))
            }
            SinkConfig::Sqlite(c) => {
                AnyClient::Sqlite(SqliteClient::connect(&c.path, c.max_connections).await?)
            }
            SinkConfig::D1(c) => c.conn.build()?,
        })
    }
}

// ---- Sync / schema ----------------------------------------------------------

#[derive(Debug, Clone, Deserialize)]
pub struct SyncConfig {
    /// Rows per commit/batch. For Spanner, keep `batch_size * columns` under the
    /// per-commit mutation limit (~80,000).
    #[serde(default = "default_batch_size")]
    pub batch_size: usize,
    /// Delete rows present in the target but absent from the source result set.
    #[serde(default)]
    pub prune: bool,
}

impl Default for SyncConfig {
    fn default() -> Self {
        SyncConfig {
            batch_size: default_batch_size(),
            prune: false,
        }
    }
}

/// A table design declared in config — the "DB design" expressed as data.
#[derive(Debug, Clone, Deserialize)]
pub struct SchemaConfig {
    /// Table name. Defaults to the sink table when omitted.
    #[serde(default)]
    pub table: Option<String>,
    /// Primary key column names, in key order.
    pub primary_key: Vec<String>,
    /// Columns, in declaration order.
    #[serde(rename = "column", default)]
    pub columns: Vec<ColumnConfig>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ColumnConfig {
    pub name: String,
    /// Spanner type text, e.g. `INT64`, `STRING(MAX)`, `ARRAY<INT64>`.
    #[serde(rename = "type")]
    pub type_: String,
    /// Whether the column is nullable. Defaults to `true`.
    #[serde(default = "default_true")]
    pub nullable: bool,
}

fn default_true() -> bool {
    true
}

/// Default BigQuery result page size, also used by `conn::save`/`build` for
/// ad-hoc connections that have no `[source]`/`[sink]` config to read it from
/// — the single source of truth for this default.
pub(crate) fn default_bq_page_size() -> u32 {
    10_000
}

fn default_batch_size() -> usize {
    500
}

/// Default SQL connection-pool size, also used by `conn::build` for ad-hoc
/// connections that have no `[source]`/`[sink]` config to read it from — the
/// single source of truth for this default.
pub(crate) fn default_max_connections() -> u32 {
    5
}

impl Config {
    pub fn from_path(path: impl AsRef<Path>) -> Result<Config> {
        let path = path.as_ref();
        let text = std::fs::read_to_string(path)
            .map_err(|e| Error::config(format!("cannot read {}: {e}", path.display())))?;
        Config::from_toml(&text)
    }

    pub fn from_toml(text: &str) -> Result<Config> {
        let mut cfg: Config = toml::from_str(text).map_err(|e| Error::config(e.to_string()))?;
        cfg.expand_env_vars(|k| std::env::var(k).ok())?;
        cfg.validate()?;
        Ok(cfg)
    }

    /// Expand environment-variable references in connection/query/table values
    /// (never in comments — this runs on the parsed config).
    fn expand_env_vars(&mut self, lookup: impl Fn(&str) -> Option<String>) -> Result<()> {
        let exp = |s: &mut String| -> Result<()> {
            *s = expand_str(s, &lookup)?;
            Ok(())
        };
        match &mut self.source {
            SourceConfig::BigQuery(c) => {
                exp(&mut c.project_id)?;
                exp(&mut c.query)?;
                if let Some(loc) = &mut c.location {
                    exp(loc)?;
                }
            }
            SourceConfig::Spanner(c) => {
                exp(&mut c.project_id)?;
                exp(&mut c.instance)?;
                exp(&mut c.database)?;
                exp(&mut c.query)?;
            }
            SourceConfig::Postgres(c) | SourceConfig::Mysql(c) | SourceConfig::Sqlserver(c) => {
                exp(&mut c.url)?;
                exp(&mut c.query)?;
            }
            SourceConfig::Sqlite(c) => {
                exp(&mut c.path)?;
                exp(&mut c.query)?;
            }
            SourceConfig::D1(c) => {
                c.conn.expand(&exp)?;
                exp(&mut c.query)?;
            }
        }
        match &mut self.sink {
            SinkConfig::Spanner(c) => {
                exp(&mut c.project_id)?;
                exp(&mut c.instance)?;
                exp(&mut c.database)?;
                exp(&mut c.table)?;
            }
            SinkConfig::Postgres(c) | SinkConfig::Mysql(c) | SinkConfig::Sqlserver(c) => {
                exp(&mut c.url)?;
                exp(&mut c.table)?;
            }
            SinkConfig::Sqlite(c) => {
                exp(&mut c.path)?;
                exp(&mut c.table)?;
            }
            SinkConfig::D1(c) => {
                c.conn.expand(&exp)?;
                exp(&mut c.table)?;
            }
        }
        if let Some(schema) = &mut self.schema {
            if let Some(table) = &mut schema.table {
                exp(table)?;
            }
        }
        Ok(())
    }

    fn validate(&self) -> Result<()> {
        if self.sync.batch_size == 0 {
            return Err(Error::config("sync.batch_size must be greater than 0"));
        }
        if self.source.query().trim().is_empty() {
            return Err(Error::config("source query must not be empty"));
        }
        Ok(())
    }

    /// Build the desired [`TableSchema`] from the `[schema]` section, if any.
    /// The table name defaults to the sink table.
    pub fn desired_schema(&self) -> Result<Option<TableSchema>> {
        let Some(def) = &self.schema else {
            return Ok(None);
        };
        let table = def
            .table
            .clone()
            .unwrap_or_else(|| self.sink.table().to_string());
        let columns = def
            .columns
            .iter()
            .map(|c| {
                Ok(Column {
                    name: c.name.clone(),
                    data_type: DataType::parse_spanner(&c.type_)?,
                    nullable: c.nullable,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let schema = TableSchema {
            table,
            columns,
            primary_key: def.primary_key.clone(),
        };
        schema.validate()?;
        Ok(Some(schema))
    }
}

/// Expand `${VAR}`, `${VAR:-default}`, and `$VAR` in `text` using `lookup`.
///
/// - `$$` becomes a literal `$`.
/// - `$` not followed by a name start (e.g. `$1`) is left as-is, so SQL
///   placeholders in queries survive.
/// - An unset variable with no default is an error.
fn expand_str(text: &str, lookup: impl Fn(&str) -> Option<String>) -> Result<String> {
    fn is_name_start(c: char) -> bool {
        c == '_' || c.is_ascii_alphabetic()
    }

    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '$' {
            out.push(c);
            continue;
        }
        match chars.peek() {
            // `$$` → literal `$`.
            Some('$') => {
                chars.next();
                out.push('$');
            }
            // `${NAME}` or `${NAME:-default}`.
            Some('{') => {
                chars.next();
                let mut name = String::new();
                let mut default: Option<String> = None;
                let mut closed = false;
                while let Some(&ch) = chars.peek() {
                    match ch {
                        '}' => {
                            chars.next();
                            closed = true;
                            break;
                        }
                        ':' => {
                            chars.next();
                            if chars.peek() == Some(&'-') {
                                chars.next();
                                let mut d = String::new();
                                while let Some(&dc) = chars.peek() {
                                    if dc == '}' {
                                        chars.next();
                                        closed = true;
                                        break;
                                    }
                                    d.push(dc);
                                    chars.next();
                                }
                                default = Some(d);
                                break;
                            }
                            name.push(':');
                        }
                        _ => {
                            name.push(ch);
                            chars.next();
                        }
                    }
                }
                if !closed {
                    return Err(Error::config(format!("unterminated `${{{name}` in config")));
                }
                let value = lookup(&name).or(default).ok_or_else(|| {
                    Error::config(format!(
                        "environment variable `{name}` is not set (referenced in config)"
                    ))
                })?;
                out.push_str(&value);
            }
            // `$NAME`.
            Some(&ch) if is_name_start(ch) => {
                let mut name = String::new();
                while let Some(&nc) = chars.peek() {
                    if nc == '_' || nc.is_ascii_alphanumeric() {
                        name.push(nc);
                        chars.next();
                    } else {
                        break;
                    }
                }
                let value = lookup(&name).ok_or_else(|| {
                    Error::config(format!(
                        "environment variable `{name}` is not set (referenced in config)"
                    ))
                })?;
                out.push_str(&value);
            }
            // `$` followed by a digit or other char (e.g. `$1`): leave literal.
            _ => out.push('$'),
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lk(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let owned: Vec<(String, String)> = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        move |k| owned.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone())
    }

    #[test]
    fn d1_source_and_sink_parse_with_an_optional_token() {
        let cfg: Config = toml::from_str(
            r#"
            [source]
            type = "d1"
            account_id = "acct"
            database_id = "src-db"
            api_token = "tok"
            query = "SELECT * FROM users"

            [sink]
            type = "d1"
            account_id = "acct"
            database_id = "dst-db"
            table = "users"
            "#,
        )
        .unwrap();
        let SourceConfig::D1(src) = &cfg.source else {
            panic!("expected a d1 source");
        };
        assert_eq!(src.conn.database_id, "src-db");
        assert_eq!(src.conn.api_token.as_deref(), Some("tok"));
        assert_eq!(cfg.source.query(), "SELECT * FROM users");
        assert_eq!(cfg.source.dialect(), Dialect::Sqlite);
        let SinkConfig::D1(dst) = &cfg.sink else {
            panic!("expected a d1 sink");
        };
        assert!(dst.conn.api_token.is_none());
        assert_eq!(cfg.sink.table(), "users");
    }

    #[test]
    fn expand_env_handles_forms() {
        let env = lk(&[("HOST", "db.example.com"), ("USER", "ada")]);
        assert_eq!(expand_str("h=${HOST}", &env).unwrap(), "h=db.example.com");
        assert_eq!(expand_str("u=$USER!", &env).unwrap(), "u=ada!");
        // default used only when unset
        assert_eq!(expand_str("${MISSING:-d}", &env).unwrap(), "d");
        assert_eq!(expand_str("${HOST:-d}", &env).unwrap(), "db.example.com");
        // $$ -> $, and $1 stays literal (SQL placeholder safe)
        assert_eq!(expand_str("a$$b $1", &env).unwrap(), "a$b $1");
        // multibyte is preserved
        assert_eq!(
            expand_str("日本語${HOST}", &env).unwrap(),
            "日本語db.example.com"
        );
    }

    #[test]
    fn expand_env_errors_on_unset() {
        let env = lk(&[]);
        assert!(expand_str("${NOPE}", &env).is_err());
        assert!(expand_str("$NOPE", &env).is_err());
        assert!(expand_str("${UNCLOSED", &env).is_err());
    }

    #[test]
    fn from_toml_expands_env_in_url() {
        std::env::set_var("DBT_TEST_PW", "s3cret");
        let cfg = Config::from_toml(
            r#"
            [source]
            type = "postgres"
            url = "postgres://u:${DBT_TEST_PW}@localhost/db"
            query = "SELECT 1"
            [sink]
            type = "mysql"
            url = "mysql://localhost/db"
            table = "t"
        "#,
        )
        .unwrap();
        std::env::remove_var("DBT_TEST_PW");
        match cfg.source {
            SourceConfig::Postgres(c) => assert_eq!(c.url, "postgres://u:s3cret@localhost/db"),
            _ => panic!("expected postgres source"),
        }
    }

    #[test]
    fn parses_bigquery_source_spanner_sink() {
        let cfg = Config::from_toml(
            r#"
            [source]
            type = "bigquery"
            project_id = "src-proj"
            query = "SELECT * FROM `src-proj.ds.t`"

            [sink]
            type = "spanner"
            project_id = "dst-proj"
            instance = "inst"
            database = "db"
            table = "T"
        "#,
        )
        .unwrap();

        assert!(matches!(cfg.source, SourceConfig::BigQuery(_)));
        assert_eq!(cfg.sink.table(), "T");
        assert_eq!(cfg.sync.batch_size, 500);
        assert!(!cfg.sync.prune);
    }

    #[test]
    fn parses_postgres_source_mysql_sink() {
        let cfg = Config::from_toml(
            r#"
            [source]
            type = "postgres"
            url = "postgres://u:p@localhost/src"
            query = "SELECT id, name FROM users"

            [sink]
            type = "mysql"
            url = "mysql://u:p@localhost/dst"
            table = "users"

            [sync]
            batch_size = 100
            prune = true
        "#,
        )
        .unwrap();

        assert!(matches!(cfg.source, SourceConfig::Postgres(_)));
        assert!(matches!(cfg.sink, SinkConfig::Mysql(_)));
        assert_eq!(cfg.source.query(), "SELECT id, name FROM users");
        assert_eq!(cfg.sink.table(), "users");
        assert_eq!(cfg.sync.batch_size, 100);
        assert!(cfg.sync.prune);
    }

    #[test]
    fn rejects_empty_query() {
        let err = Config::from_toml(
            r#"
            [source]
            type = "postgres"
            url = "postgres://localhost/db"
            query = "   "
            [sink]
            type = "mysql"
            url = "mysql://localhost/db"
            table = "t"
        "#,
        );
        assert!(err.is_err());
    }

    #[test]
    fn builds_desired_schema_defaulting_table_to_sink() {
        let cfg = Config::from_toml(
            r#"
            [source]
            type = "bigquery"
            project_id = "p"
            query = "SELECT 1"
            [sink]
            type = "spanner"
            project_id = "p"
            instance = "i"
            database = "d"
            table = "Users"

            [schema]
            primary_key = ["id"]
            [[schema.column]]
            name = "id"
            type = "INT64"
            nullable = false
            [[schema.column]]
            name = "name"
            type = "STRING(MAX)"
        "#,
        )
        .unwrap();

        let schema = cfg.desired_schema().unwrap().unwrap();
        assert_eq!(schema.table, "Users"); // defaulted from sink
        assert_eq!(schema.primary_key, vec!["id".to_string()]);
        assert_eq!(schema.columns.len(), 2);
        assert!(!schema.columns[0].nullable);
        assert!(schema.columns[1].nullable); // defaulted to true
        assert_eq!(schema.columns[1].data_type, DataType::String);
    }

    #[test]
    fn example_config_parses() {
        let text = include_str!("../db-tabula.example.toml");
        let cfg = Config::from_toml(text).expect("example config should parse");
        assert!(matches!(cfg.source, SourceConfig::BigQuery(_)));
        assert!(matches!(cfg.sink, SinkConfig::Spanner(_)));
        assert!(cfg.desired_schema().unwrap().is_some());
    }

    #[test]
    fn no_schema_section_yields_none() {
        let cfg = Config::from_toml(
            r#"
            [source]
            type = "bigquery"
            project_id = "p"
            query = "SELECT 1"
            [sink]
            type = "spanner"
            project_id = "p"
            instance = "i"
            database = "d"
            table = "t"
        "#,
        )
        .unwrap();
        assert!(cfg.desired_schema().unwrap().is_none());
    }
}
