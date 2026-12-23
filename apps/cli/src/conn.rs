//! Saved connection profiles — named backends you can target ad-hoc, without
//! writing a full `db-tabula.toml`.
//!
//! Stored as TOML at `$DB_TABULA_CONNECTIONS`, else
//! `$XDG_CONFIG_HOME/db-tabula/connections.toml` (default `~/.config/...`):
//!
//! ```toml
//! [warehouse]
//! type = "postgres"
//! url = "postgres://app:pw@db:5432/warehouse"
//! group = "Production"
//! sql_files = ["/home/me/queries/warehouse-audit.sql"]
//!
//! [warehouse.ssh]
//! hops = [
//!     { host = "bastion.example.com", user = "ada", auth = { method = "keyfile", path = "/home/me/.ssh/id_ed25519" } },
//! ]
//!
//! [analytics]
//! type = "bigquery"
//! project_id = "my-project"
//!
//! [scratch]
//! type = "sqlite"
//! path = "/home/me/data/scratch.db"
//!
//! [edge]
//! type = "d1"
//! account_id = "0123456789abcdef0123456789abcdef"
//! database_id = "xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx"
//! # api_token omitted → $CLOUDFLARE_API_TOKEN at connect time
//! ```
//!
//! Passwords are encrypted before they reach the file: the secret part of a
//! `url`, an SSH hop's `password` / `passphrase` and a D1 `api_token` read
//! `sealed.v1.…` there, while everything around them stays readable. In memory
//! they are what the user typed. [`load`] and [`save`] are the only way in and
//! out, so nothing else needs to know. See [`crate::secret_box`] for where the
//! key is. An entry written by hand with a plaintext password, or by a version
//! from before this, works too; [`load`] encrypts it in place.
//!
//! A connection holds only the parameters needed to *connect* — the query or
//! table is supplied per command (e.g. `query -C warehouse "SELECT …"`).
//!
//! [`Connection`] is the backend profile alone (unchanged since before SSH
//! tunneling / grouping existed); [`SavedConnection`] wraps it with the
//! newer `group`/`ssh`/`sql_files` fields via `#[serde(flatten)]`, so an old
//! `connections.toml` written before those fields existed — bare
//! `Connection` keys with no `group`/`ssh`/`sql_files` present at all — still
//! deserializes: the three new fields simply default (`None`/`None`/empty).
//! This is a load-bearing compatibility contract; see the `legacy_format_*`
//! tests below.

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::auth::TokenSource;
use crate::client::{
    AnyClient, BigQueryClient, D1Client, DbClient, MySqlClient, PostgresClient, SpannerClient,
    SqlServerClient, SqliteClient,
};
use crate::config::{
    bigquery_auth, default_bq_page_size, default_max_connections, spanner_auth, BigQueryConfig,
    SpannerConn,
};
use crate::error::{Error, Result};
use crate::model::Dialect;
use crate::secret_box::{OsSealer, Sealer};
use crate::ssh_tunnel::{self, SshTunnelConfig};

mod file;
mod secrets;

pub use secrets::{is_unreadable, mask_unreadable_ado};

/// A named backend you can connect to (connection parameters only).
#[derive(Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Connection {
    Bigquery {
        project_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        location: Option<String>,
    },
    Spanner {
        project_id: String,
        instance: String,
        database: String,
    },
    Postgres {
        url: String,
    },
    Mysql {
        url: String,
    },
    Sqlserver {
        url: String,
    },
    /// SQLite. A local database *file*, not a server — so there is no URL,
    /// no credentials to redact, and no SSH tunnel that could apply.
    Sqlite {
        /// Path to the database file, or `:memory:`.
        path: String,
    },
    /// Cloudflare D1 — SQLite behind Cloudflare's HTTP API, addressed by
    /// account and database ID rather than a URL.
    D1 {
        account_id: String,
        /// The database UUID (`wrangler d1 list`), not its name.
        database_id: String,
        /// API token with D1 Read (and D1 Edit to write). Optional: when
        /// absent, `$CLOUDFLARE_API_TOKEN` is read at connect time, so the
        /// secret need not be stored in this file.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        api_token: Option<String>,
    },
}

/// The redacted [`Connection::summary`], so that a password cannot reach a log.
impl fmt::Debug for Connection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Connection({})", self.summary())
    }
}

impl Connection {
    /// The SQL dialect of this connection (no connection required).
    pub fn dialect(&self) -> Dialect {
        match self {
            Connection::Bigquery { .. } => Dialect::BigQuery,
            Connection::Spanner { .. } => Dialect::Spanner,
            Connection::Postgres { .. } => Dialect::Postgres,
            Connection::Mysql { .. } => Dialect::MySql,
            Connection::Sqlserver { .. } => Dialect::SqlServer,
            Connection::Sqlite { .. } | Connection::D1 { .. } => Dialect::Sqlite,
        }
    }

    /// True if this connection needs Google Cloud credentials.
    pub fn needs_gcp(&self) -> bool {
        match self {
            Connection::Bigquery { .. } => crate::client::bigquery_needs_credentials(),
            Connection::Spanner { .. } => crate::client::spanner_needs_credentials(),
            _ => false,
        }
    }

    /// True if this connection can be tunneled over SSH — i.e. it speaks a
    /// raw wire protocol to a `host:port` that a `direct-tcpip` forward can
    /// reach. False for BigQuery/Spanner (HTTPS APIs) and SQLite (a local
    /// file); attaching a tunnel to any of those is rejected, by
    /// [`Self::target_host_port`] at connect time and by the callers that
    /// consult this up front (`conn add`, the desktop connection form) so the
    /// user is told before it is saved rather than after.
    pub fn supports_ssh_tunnel(&self) -> bool {
        matches!(
            self,
            Connection::Postgres { .. } | Connection::Mysql { .. } | Connection::Sqlserver { .. }
        )
    }

    /// A one-line, secret-redacted description for `conn list` / `conn show`.
    pub fn summary(&self) -> String {
        match self {
            Connection::Bigquery { project_id, .. } => format!("bigquery   {project_id}"),
            Connection::Spanner {
                project_id,
                instance,
                database,
            } => format!("spanner    {project_id}/{instance}/{database}"),
            Connection::Postgres { .. } => format!("postgres   {}", secrets::redact(self)),
            Connection::Mysql { .. } => format!("mysql      {}", secrets::redact(self)),
            Connection::Sqlserver { .. } => format!("sqlserver  {}", secrets::redact(self)),
            // A file path carries no credentials, so nothing to redact.
            Connection::Sqlite { path } => format!("sqlite     {path}"),
            Connection::D1 {
                account_id,
                database_id,
                api_token,
            } => format!(
                "d1         {account_id}/{database_id} (token: {})",
                if api_token.is_some() {
                    "saved"
                } else {
                    "$CLOUDFLARE_API_TOKEN"
                }
            ),
        }
    }

    /// Build the backing client. `auth` is required only for Google backends.
    pub async fn build(&self, auth: Option<&TokenSource>) -> Result<AnyClient> {
        self.build_with_connections(auth, default_max_connections())
            .await
    }

    /// Like [`Self::build`], with an explicit pool size for the pooled SQL
    /// backends (BigQuery/Spanner are HTTP APIs — the size is ignored).
    ///
    /// The interactive REPL passes 1: with a single pooled connection every
    /// statement runs on the *same* session, which is what makes
    /// `BEGIN … COMMIT` typed across multiple inputs actually be one
    /// transaction (on a larger pool they could land on different
    /// connections — see `sqlsplit::is_transaction_control`).
    pub async fn build_with_connections(
        &self,
        auth: Option<&TokenSource>,
        max_connections: u32,
    ) -> Result<AnyClient> {
        secrets::check_profile_readable(self)?;
        Ok(match self {
            Connection::Bigquery {
                project_id,
                location,
            } => AnyClient::BigQuery(BigQueryClient::new(
                BigQueryConfig {
                    project_id: project_id.clone(),
                    query: String::new(),
                    location: location.clone(),
                    page_size: default_bq_page_size(),
                },
                bigquery_auth(auth)?,
            )),
            Connection::Spanner {
                project_id,
                instance,
                database,
            } => AnyClient::Spanner(SpannerClient::new(
                SpannerConn {
                    project_id: project_id.clone(),
                    instance: instance.clone(),
                    database: database.clone(),
                },
                spanner_auth(auth)?,
            )),
            Connection::Postgres { url } => {
                AnyClient::Postgres(PostgresClient::connect(url, max_connections).await?)
            }
            Connection::Mysql { url } => {
                AnyClient::MySql(MySqlClient::connect(url, max_connections).await?)
            }
            // SQL Server: tiberius is a single connection already.
            Connection::Sqlserver { url } => {
                AnyClient::SqlServer(Box::new(SqlServerClient::connect(url).await?))
            }
            Connection::Sqlite { path } => {
                AnyClient::Sqlite(SqliteClient::connect(path, max_connections).await?)
            }
            Connection::D1 {
                account_id,
                database_id,
                api_token,
            } => AnyClient::D1(D1Client::new(
                account_id,
                database_id,
                api_token.as_deref(),
            )?),
        })
    }

    /// The `host:port` this connection's underlying TCP wire protocol
    /// connects to — the endpoint an SSH tunnel needs to dial through to.
    ///
    /// Errors for the backends that have no such endpoint: BigQuery and
    /// Spanner are HTTPS APIs, not raw DB wire protocols reachable over a
    /// `direct-tcpip` forward, and SQLite is a local file with no network
    /// layer at all — so SSH tunneling does not apply to any of them.
    fn target_host_port(&self) -> Result<(String, u16)> {
        match self {
            Connection::Postgres { url } => parse_url_host_port(url, 5432),
            Connection::Mysql { url } => parse_url_host_port(url, 3306),
            Connection::Sqlserver { url } => parse_ado_host_port(url),
            Connection::Bigquery { .. } | Connection::Spanner { .. } => Err(Error::config(
                "SSH tunneling is not applicable to bigquery/spanner connections \
                 (they are HTTPS APIs, not raw database wire protocols)",
            )),
            Connection::Sqlite { .. } => Err(Error::config(
                "SSH tunneling is not applicable to sqlite connections \
                 (a sqlite database is a local file, not a network service)",
            )),
            Connection::D1 { .. } => Err(Error::config(
                "SSH tunneling is not applicable to d1 connections \
                 (D1 is reached over Cloudflare's HTTPS API)",
            )),
        }
    }

    /// Rewrite this connection's URL/ADO string to point at
    /// `127.0.0.1:<local_port>` instead of its real host/port — scheme,
    /// credentials, database, and every other part untouched. Used to
    /// redirect a connection through an already-open [`crate::ssh_tunnel`].
    fn rewrite_for_tunnel(&self, local_port: u16) -> Result<Connection> {
        match self {
            Connection::Postgres { url } => Ok(Connection::Postgres {
                url: rewrite_url_host_port(url, local_port)?,
            }),
            Connection::Mysql { url } => Ok(Connection::Mysql {
                url: rewrite_url_host_port(url, local_port)?,
            }),
            Connection::Sqlserver { url } => Ok(Connection::Sqlserver {
                url: rewrite_ado_host_port(url, local_port),
            }),
            Connection::Bigquery { .. } | Connection::Spanner { .. } => Err(Error::config(
                "SSH tunneling is not applicable to bigquery/spanner connections",
            )),
            Connection::Sqlite { .. } => Err(Error::config(
                "SSH tunneling is not applicable to sqlite connections",
            )),
            Connection::D1 { .. } => Err(Error::config(
                "SSH tunneling is not applicable to d1 connections",
            )),
        }
    }
}

/// Extract `(host, port)` from a `scheme://user:pass@host[:port]/db` URL,
/// defaulting the port when the URL omits it.
fn parse_url_host_port(url: &str, default_port: u16) -> Result<(String, u16)> {
    let parsed =
        url::Url::parse(url).map_err(|e| Error::config(format!("invalid connection URL: {e}")))?;
    let host = parsed
        .host_str()
        .ok_or_else(|| Error::config("connection URL has no host"))?
        .to_string();
    Ok((host, parsed.port().unwrap_or(default_port)))
}

/// Rewrite a `scheme://user:pass@host[:port]/db?query` URL's host and port,
/// keeping every other part (scheme, userinfo, path, query) untouched.
fn rewrite_url_host_port(url: &str, local_port: u16) -> Result<String> {
    let mut parsed =
        url::Url::parse(url).map_err(|e| Error::config(format!("invalid connection URL: {e}")))?;
    parsed
        .set_host(Some("127.0.0.1"))
        .map_err(|e| Error::config(format!("rewriting connection URL host: {e}")))?;
    parsed
        .set_port(Some(local_port))
        .map_err(|_| Error::config("rewriting connection URL port"))?;
    Ok(parsed.into())
}

/// Extract `(host, port)` from a SQL Server ADO connection string's
/// `Server=` key. Handles both forms seen in the wild: the standard
/// ADO.NET/`tcp:` form (`Server=tcp:host,port`) and the comma- or
/// colon-separated forms without the `tcp:` prefix (`Server=host,port`,
/// `Server=host:port`). Defaults to SQL Server's standard port (1433) when
/// the value has no port at all.
fn parse_ado_host_port(ado: &str) -> Result<(String, u16)> {
    let value = ado
        .split(';')
        .find_map(|kv| {
            let (k, v) = kv.split_once('=')?;
            k.trim().eq_ignore_ascii_case("server").then(|| v.trim())
        })
        .ok_or_else(|| Error::config("SQL Server connection string has no `Server=` key"))?;
    let value = value.strip_prefix("tcp:").unwrap_or(value);
    if let Some((host, port)) = value.rsplit_once(',') {
        let port: u16 = port
            .trim()
            .parse()
            .map_err(|_| Error::config(format!("invalid port in `Server={value}`")))?;
        return Ok((host.trim().to_string(), port));
    }
    if let Some((host, port)) = value.rsplit_once(':') {
        if let Ok(port) = port.trim().parse::<u16>() {
            return Ok((host.trim().to_string(), port));
        }
    }
    Ok((value.trim().to_string(), 1433))
}

/// Rewrite a SQL Server ADO connection string's `Server=` value to point at
/// `127.0.0.1:<local_port>` (always emitted in the standard `tcp:host,port`
/// form), leaving every other `key=value` pair untouched.
fn rewrite_ado_host_port(ado: &str, local_port: u16) -> String {
    ado.split(';')
        .map(|kv| match kv.split_once('=') {
            Some((key, _)) if key.trim().eq_ignore_ascii_case("server") => {
                format!("{key}=tcp:127.0.0.1,{local_port}")
            }
            _ => kv.to_string(),
        })
        .collect::<Vec<_>>()
        .join(";")
}

/// The discrete parts of a `scheme://[user[:password]@]host[:port]/database`
/// connection URL, for editing a PostgreSQL/MySQL connection as separate
/// fields (the desktop GUI's connection form) instead of a raw URL.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct SqlUrlParts {
    pub host: String,
    /// `None` when the URL has no explicit port (the driver's default port
    /// for the scheme applies).
    pub port: Option<u16>,
    pub user: String,
    pub password: String,
    /// The URL path with its leading `/` stripped.
    pub database: String,
}

/// Leaves the password out.
impl fmt::Debug for SqlUrlParts {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SqlUrlParts")
            .field("host", &self.host)
            .field("port", &self.port)
            .field("user", &self.user)
            .field("database", &self.database)
            .finish_non_exhaustive()
    }
}

/// Split a `postgres://`/`mysql://` connection URL into discrete parts.
/// `user`/`password` are percent-decoded, since [`build_sql_url`]
/// percent-encodes them back on save — round-tripping through a form must not
/// double-encode.
pub fn split_sql_url(url: &str) -> Result<SqlUrlParts> {
    let parsed =
        url::Url::parse(url).map_err(|e| Error::config(format!("invalid connection URL: {e}")))?;
    let decode = |s: &str| {
        percent_encoding::percent_decode_str(s)
            .decode_utf8_lossy()
            .into_owned()
    };
    Ok(SqlUrlParts {
        host: parsed.host_str().unwrap_or_default().to_string(),
        port: parsed.port(),
        user: decode(parsed.username()),
        password: parsed.password().map(decode).unwrap_or_default(),
        database: parsed.path().trim_start_matches('/').to_string(),
    })
}

/// Build a `scheme://[user[:password]@]host[:port]/database` connection URL
/// from discrete parts — the inverse of [`split_sql_url`]. `user`/`password`
/// are percent-encoded automatically; any of `port`/`user`/`password`/
/// `database` may be empty/`None`.
pub fn build_sql_url(
    scheme: &str,
    host: &str,
    port: Option<u16>,
    user: &str,
    password: &str,
    database: &str,
) -> Result<String> {
    let mut url = url::Url::parse(&format!("{scheme}://placeholder"))
        .map_err(|e| Error::config(format!("building connection URL: {e}")))?;
    url.set_host(Some(host))
        .map_err(|e| Error::config(format!("invalid host: {e}")))?;
    url.set_port(port)
        .map_err(|_| Error::config("invalid port"))?;
    if !user.is_empty() {
        url.set_username(user)
            .map_err(|_| Error::config("invalid user"))?;
    }
    if !password.is_empty() {
        url.set_password(Some(password))
            .map_err(|_| Error::config("invalid password"))?;
    }
    url.set_path(&format!("/{database}"));
    Ok(url.into())
}

/// A saved [`Connection`] profile, augmented with organization (`group`),
/// SSH tunneling, and associated saved-query files. `#[serde(flatten)]` on
/// `profile` keeps every `Connection` field (`type`, `url`, …) at the same
/// TOML level as `group`/`ssh`/`sql_files` — see the module-level backward
/// compatibility note on [`Store`].
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct SavedConnection {
    #[serde(flatten)]
    pub profile: Connection,
    /// Free-form grouping label, e.g. `"Production"` or `"Staging/US-East"`.
    /// A `/` is not interpreted here — it is a display hint for a future UI
    /// to render as nesting.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ssh: Option<SshTunnelConfig>,
    /// `.sql` files associated with this connection (e.g. saved queries).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sql_files: Vec<PathBuf>,
    /// The schema *design* this database is meant to match — a DDL/DBML/
    /// Tabula file, usually the one in the repository.
    ///
    /// Binding it to the connection is what makes drift a question you can
    /// ask in one word (`db-tabula drift -C prod`) instead of a pair of paths
    /// retyped every time, which is the difference between a check that runs
    /// in CI and one that does not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schema_file: Option<PathBuf>,
}

impl From<Connection> for SavedConnection {
    /// Wrap a bare profile with no group, no SSH tunnel, and no associated
    /// files — the shape an old (pre-tunnel) `connections.toml` entry reads
    /// back as.
    fn from(profile: Connection) -> Self {
        SavedConnection {
            profile,
            group: None,
            ssh: None,
            sql_files: Vec::new(),
            schema_file: None,
        }
    }
}

impl SavedConnection {
    /// The SQL dialect of the underlying profile.
    pub fn dialect(&self) -> Dialect {
        self.profile.dialect()
    }

    /// True if the underlying profile needs Google Cloud credentials.
    pub fn needs_gcp(&self) -> bool {
        self.profile.needs_gcp()
    }

    /// True if the underlying profile can be SSH-tunneled — see
    /// [`Connection::supports_ssh_tunnel`].
    pub fn supports_ssh_tunnel(&self) -> bool {
        self.profile.supports_ssh_tunnel()
    }

    /// Whether any saved secret of this connection could not be read, which
    /// makes [`Self::build`] refuse.
    pub fn is_unreadable(&self) -> bool {
        secrets::check_readable(self).is_err()
    }

    /// A one-line, secret-redacted description for `conn list` / `conn
    /// show`: the backend summary (see [`Connection::summary`]), extended
    /// with the group, SSH hop count, and sql_files count when present.
    /// Never includes SSH key paths' contents, passphrases, or hop
    /// passwords — only the hop count.
    pub fn summary(&self) -> String {
        let mut line = self.profile.summary();
        if let Some(group) = &self.group {
            line.push_str(&format!("  group={group}"));
        }
        if let Some(ssh) = &self.ssh {
            line.push_str(&format!("  ssh={}hop(s)", ssh.hop_count()));
        }
        if !self.sql_files.is_empty() {
            line.push_str(&format!("  sql_files={}", self.sql_files.len()));
        }
        if let Some(design) = &self.schema_file {
            line.push_str(&format!("  schema={}", design.display()));
        }
        line
    }

    /// Build the backing client, transparently tunneling through `self.ssh`'s
    /// hops when configured. This is the *one* path both `db-tabula conn
    /// test` and every normal saved-connection use goes through, so their
    /// behavior is identical by construction — see [`BuiltConnection`] for
    /// the lifetime contract callers must uphold.
    pub async fn build(&self, auth: Option<&TokenSource>) -> Result<BuiltConnection> {
        self.build_with_connections(auth, default_max_connections())
            .await
    }

    /// Like [`Self::build`] with an explicit pool size — see
    /// [`Connection::build_with_connections`] for why the REPL passes 1.
    pub async fn build_with_connections(
        &self,
        auth: Option<&TokenSource>,
        max_connections: u32,
    ) -> Result<BuiltConnection> {
        secrets::check_readable(self)?;
        let Some(ssh_cfg) = &self.ssh else {
            return Ok(BuiltConnection::direct(
                self.profile
                    .build_with_connections(auth, max_connections)
                    .await?,
            ));
        };
        ssh_cfg.validate()?;
        let (host, port) = self.profile.target_host_port()?;
        let tunnel = ssh_tunnel::open_tunnel(&ssh_cfg.hops, &host, port).await?;
        let rewritten = self.profile.rewrite_for_tunnel(tunnel.local_addr.port())?;
        let client = rewritten
            .build_with_connections(auth, max_connections)
            .await?;
        Ok(BuiltConnection {
            client,
            warning: tunnel.warning.clone(),
            _tunnel: Some(tunnel),
        })
    }

    /// Build `self` (through its SSH tunnel, if configured — see [`Self::build`])
    /// and verify connectivity via [`crate::client::DbClient::connect`], the
    /// cheapest capability every backend implements. This is the *one* path
    /// both `db-tabula conn test`/`conn add --test` and the desktop GUI's
    /// "Test connection" button go through, so their behavior is identical by
    /// construction. Returns the SSH host-key TOFU warning, if any.
    pub async fn test_connection(&self, auth: Option<&TokenSource>) -> Result<Option<String>> {
        let built = self.build(auth).await?;
        built.client.connect().await?;
        Ok(built.warning)
    }
}

/// A live client bound to a (possibly SSH-tunneled) [`SavedConnection`],
/// plus any non-fatal warning surfaced while setting it up (currently: an
/// SSH host-key TOFU notice — see [`crate::ssh_tunnel`]'s module docs).
///
/// Holds the SSH tunnel (when the connection is tunneled) alive for exactly
/// as long as this value is alive: **callers must keep it in scope for the
/// entire time they use [`BuiltConnection::client`]** — dropping it early
/// tears the tunnel down out from under an in-use client. This is the
/// intended shape for a future GUI consumer too: hold one `BuiltConnection`
/// per open connection tab, for the tab's lifetime, rather than unwrapping
/// `.client` and discarding the rest.
pub struct BuiltConnection {
    pub client: AnyClient,
    pub warning: Option<String>,
    /// Present only for a tunneled connection; its `Drop` tears the tunnel
    /// down. Never read directly — it exists to be held, not used.
    _tunnel: Option<ssh_tunnel::TunnelHandle>,
}

impl BuiltConnection {
    /// Wrap an already-built client with no tunnel and no warning. Used by
    /// call sites (config-file `[source]`/`[sink]` backends, which have no
    /// SSH tunneling of their own) that need to share code with saved
    /// connections that may be tunneled.
    pub fn direct(client: AnyClient) -> Self {
        BuiltConnection {
            client,
            warning: None,
            _tunnel: None,
        }
    }
}

/// Drop the password from a `scheme://user:pass@host/…` URL.
fn redact_url(url: &str) -> String {
    let Some((scheme, rest)) = url.split_once("://") else {
        return url.to_string();
    };
    match rest.split_once('@') {
        Some((userinfo, host)) => {
            let user = userinfo.split_once(':').map_or(userinfo, |(u, _)| u);
            format!("{scheme}://{user}@{host}")
        }
        None => format!("{scheme}://{rest}"),
    }
}

/// Scrub credentials from arbitrary text (e.g. an error message that embeds a
/// connection string): `scheme://user:pass@host` userinfo, and ADO
/// `Password=…`/`Pwd=…` tokens. A safety net for the top-level error display
/// path, so a backend error can never leak a raw secret to the terminal.
///
/// Reuses [`redact_url`] and [`redact_ado`] directly — both already tolerate
/// input that is not, respectively, a bare URL or a bare ADO string (a
/// missing `://` or `=` simply leaves the text unchanged), so composing them
/// scrubs either pattern wherever it appears without a separate scanner.
pub fn redact_secrets(s: &str) -> String {
    redact_ado(&redact_url(s))
}

/// Mask `Password=`/`Pwd=` in an ADO (SQL Server) connection string.
fn redact_ado(s: &str) -> String {
    s.split(';')
        .map(|kv| {
            let key = kv.split_once('=').map_or(kv, |(k, _)| k);
            if matches!(key.trim().to_ascii_lowercase().as_str(), "password" | "pwd") {
                format!("{key}=***")
            } else {
                kv.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join(";")
}

/// The set of saved connections, keyed by name.
pub type Store = BTreeMap<String, SavedConnection>;

/// The path of the connection store: `$DB_TABULA_CONNECTIONS` if set, else
/// `connections.toml` inside [`crate::paths::config_dir`].
pub fn store_path() -> Result<PathBuf> {
    if let Ok(p) = std::env::var("DB_TABULA_CONNECTIONS") {
        if !p.is_empty() {
            return Ok(PathBuf::from(p));
        }
    }
    crate::paths::config_file("connections.toml").ok_or_else(|| {
        // The generic hint plus the store-specific escape hatch, since
        // pointing this one file somewhere is also a valid fix.
        Error::config(format!(
            "{} (or DB_TABULA_CONNECTIONS)",
            crate::paths::config_dir_hint()
        ))
    })
}

/// Load all saved connections (an empty store if the file does not exist),
/// with their secrets decrypted.
///
/// Old (pre-tunnel) entries — bare `Connection` fields with no `group`/`ssh`/
/// `sql_files` keys — deserialize into [`SavedConnection`] with those three
/// fields defaulted (`None`/`None`/empty); see [`SavedConnection`]'s docs.
///
/// Plaintext secrets found in the file are encrypted there and then. If that
/// is not possible the file is left as it is, the connections work, and a
/// warning goes to stderr once per process.
///
/// A secret that cannot be decrypted is no reason to fail: the connection is
/// returned with everything else intact, and refuses to be built.
///
/// May block for as long as the OS shows an unlock prompt.
pub fn load() -> Result<Store> {
    let (store, unprotected) = load_reporting()?;
    warn_unprotected(unprotected);
    Ok(store)
}

/// [`load`], for a caller with no stderr to warn on: also returns why secrets
/// remain in plaintext in the file, if any do.
pub fn load_reporting() -> Result<(Store, Option<String>)> {
    load_from(&store_path()?, &OsSealer)
}

fn load_from(path: &Path, sealer: &dyn Sealer) -> Result<(Store, Option<String>)> {
    let Some((text, on_disk)) = read(path)? else {
        return Ok((Store::new(), None));
    };
    let mut store = on_disk.clone();
    let unprotected = if secrets::open_all(&mut store, sealer) {
        encrypt_in_place(path, &text, &on_disk, sealer).err()
    } else {
        None
    };
    Ok((store, unprotected))
}

/// Read and parse the file, leaving its secrets as they are. `None` if there
/// is no such file.
fn read(path: &Path) -> Result<Option<(String, Store)>> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(Error::config(format!("reading {}: {e}", path.display()))),
    };
    let store = toml::from_str(&text).map_err(|e| {
        Error::config(format!(
            "parsing {}: {}",
            path.display(),
            describe_parse_error(&text, &e)
        ))
    })?;
    validate_ssh_configs(&store)?;
    Ok(Some((text, store)))
}

/// What is wrong and on which line. The error's own text quotes the line, and
/// some messages quote the value, which may be a password.
fn describe_parse_error(text: &str, e: &toml::de::Error) -> String {
    let message = match e.message().split_once("expected ") {
        Some((quoting, expected)) if quoting.starts_with("invalid ") => {
            format!("invalid value, expected {expected}")
        }
        _ => e.message().to_string(),
    };
    match e.span().and_then(|span| text.get(..span.start)) {
        Some(before) => format!("line {}: {message}", before.matches('\n').count() + 1),
        None => message,
    }
}

/// Encrypt the plaintext secrets of a file from before they were, or written
/// by hand. An error says why it stays as it is, which is safe.
fn encrypt_in_place(
    path: &Path,
    text: &str,
    on_disk: &Store,
    sealer: &dyn Sealer,
) -> std::result::Result<(), String> {
    let sealed = secrets::seal_file(text, on_disk, sealer)?;
    // Changed since it was read, by someone else: the next load will do it.
    if !std::fs::read_to_string(path).is_ok_and(|now| now == text) {
        return Ok(());
    }
    file::replace(path, &sealed).map_err(|e| format!("the file can't be rewritten: {e}"))
}

/// Warn on stderr, never on stdout, which scripts parse.
fn warn_unprotected(why: Option<String>) {
    static ONCE: std::sync::Once = std::sync::Once::new();
    if let Some(why) = why {
        ONCE.call_once(|| {
            let path = store_path().unwrap_or_default();
            eprintln!(
                "warning: the passwords in {} are not encrypted: {why}",
                path.display()
            );
        });
    }
}

/// The names of the saved connections. Decrypts nothing, so it neither blocks
/// nor changes the file.
pub fn names() -> Result<Vec<String>> {
    let on_disk = read(&store_path()?)?;
    Ok(on_disk.map_or_else(Vec::new, |(_, store)| store.into_keys().collect()))
}

/// Reject an SSH hop count outside 1..=3 for any saved connection, with a
/// message naming the offending connection — a hand-edited `connections.toml`
/// should fail fast and clearly, not at connect time.
fn validate_ssh_configs(store: &Store) -> Result<()> {
    for (name, saved) in store {
        if let Some(ssh) = &saved.ssh {
            ssh.validate()
                .map_err(|e| Error::config(format!("connection `{name}`: {e}")))?;
        }
    }
    Ok(())
}

/// Persist the store, creating the parent directory if needed.
///
/// Secrets are encrypted on the way. If a new or changed one cannot be, that
/// is an error and the file stays as it was. One that is in the file in
/// plaintext already, from an earlier version, may stay that way with a
/// warning on stderr, so that other connections can still be edited.
///
/// The file is replaced in one step, so a crash never leaves half of it. On
/// Unix both the file and its parent directory are locked down to the owner
/// (`0600` / `0700`), regardless of the process umask.
///
/// May block, as [`load`].
pub fn save(store: &Store) -> Result<()> {
    warn_unprotected(save_reporting(store)?);
    Ok(())
}

/// [`save`], for a caller with no stderr to warn on: also returns why secrets
/// remain in plaintext in the file, if any do.
pub fn save_reporting(store: &Store) -> Result<Option<String>> {
    save_to(&store_path()?, store, &OsSealer)
}

fn save_to(path: &Path, store: &Store, sealer: &dyn Sealer) -> Result<Option<String>> {
    validate_ssh_configs(store)?;
    let on_disk = read(path)?.map_or_else(Store::new, |(_, store)| store);
    let (sealed, unprotected) = secrets::seal_all(store, &on_disk, sealer)?;
    let text = toml::to_string_pretty(&sealed)
        .map_err(|e| Error::config(format!("serializing connections: {e}")))?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)
            .map_err(|e| Error::config(format!("creating {}: {e}", dir.display())))?;
        restrict_dir_permissions(dir)?;
    }
    file::replace(path, &text)
        .map_err(|e| Error::config(format!("writing {}: {e}", path.display())))?;
    Ok(unprotected)
}

/// Restrict `dir` (the connections file's parent directory) to owner-only
/// access (`0700`).
#[cfg(unix)]
fn restrict_dir_permissions(dir: &std::path::Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
        .map_err(|e| Error::config(format!("setting permissions on {}: {e}", dir.display())))
}

/// No-op on non-Unix targets: there are no POSIX permission bits to set (e.g.
/// Windows uses ACLs instead), so the directory is left with its default ACL.
#[cfg(not(unix))]
fn restrict_dir_permissions(_dir: &std::path::Path) -> Result<()> {
    Ok(())
}

/// Look up one saved connection by name.
pub fn get(name: &str) -> Result<SavedConnection> {
    load()?.remove(name).ok_or_else(|| {
        Error::config(format!(
            "no saved connection `{name}` (see `db-tabula conn list`)"
        ))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn store_round_trips_through_toml() {
        let mut store = Store::new();
        store.insert(
            "wh".into(),
            Connection::Postgres {
                url: "postgres://u:p@h:5432/db".into(),
            }
            .into(),
        );
        store.insert(
            "bq".into(),
            Connection::Bigquery {
                project_id: "proj".into(),
                location: Some("US".into()),
            }
            .into(),
        );
        let text = toml::to_string_pretty(&store).unwrap();
        let back: Store = toml::from_str(&text).unwrap();
        assert_eq!(store, back);
    }

    /// The load-bearing compatibility contract: a `connections.toml` written
    /// before `group`/`ssh`/`sql_files` existed — bare `Connection` fields at
    /// the top level of each `[name]` table, none of the three new keys
    /// present at all — must still parse, with the new fields defaulted.
    #[test]
    fn legacy_format_round_trips_into_saved_connection() {
        let legacy = r#"
            [wh]
            type = "postgres"
            url = "postgres://u:p@h:5432/db"

            [bq]
            type = "bigquery"
            project_id = "proj"
        "#;
        let store: Store = toml::from_str(legacy).expect("legacy connections.toml must parse");

        let wh = &store["wh"];
        assert_eq!(
            wh.profile,
            Connection::Postgres {
                url: "postgres://u:p@h:5432/db".into()
            }
        );
        assert_eq!(wh.group, None);
        assert_eq!(wh.ssh, None);
        assert!(wh.sql_files.is_empty());

        let bq = &store["bq"];
        assert_eq!(
            bq.profile,
            Connection::Bigquery {
                project_id: "proj".into(),
                location: None,
            }
        );
        assert_eq!(bq.group, None);
        assert_eq!(bq.ssh, None);
        assert!(bq.sql_files.is_empty());
    }

    /// New-format round trip: group, SSH tunnel, and sql_files all populated.
    #[test]
    fn new_format_round_trips_with_group_ssh_and_sql_files() {
        let saved = SavedConnection {
            profile: Connection::Postgres {
                url: "postgres://u:p@h:5432/db".into(),
            },
            group: Some("Staging/US-East".into()),
            ssh: Some(SshTunnelConfig {
                hops: vec![ssh_tunnel::SshHop {
                    host: "bastion.example.com".into(),
                    port: 22,
                    user: "ada".into(),
                    auth: ssh_tunnel::SshAuth::KeyFile {
                        path: "/home/ada/.ssh/id_ed25519".into(),
                        passphrase: Some("s3cret".into()),
                    },
                }],
            }),
            sql_files: vec!["/home/ada/queries/audit.sql".into()],
            schema_file: None,
        };
        let mut store = Store::new();
        store.insert("wh".into(), saved.clone());

        let text = toml::to_string_pretty(&store).unwrap();
        let back: Store = toml::from_str(&text).unwrap();
        assert_eq!(store, back);
        assert_eq!(back["wh"], saved);
    }

    #[test]
    fn parses_postgres_and_mysql_host_port() {
        assert_eq!(
            parse_url_host_port("postgres://u:p@myhost:5433/db", 5432).unwrap(),
            ("myhost".to_string(), 5433)
        );
        // No explicit port -> the caller's default.
        assert_eq!(
            parse_url_host_port("postgres://u:p@myhost/db", 5432).unwrap(),
            ("myhost".to_string(), 5432)
        );
        assert_eq!(
            parse_url_host_port("mysql://u:p@myhost:3307/db", 3306).unwrap(),
            ("myhost".to_string(), 3307)
        );
    }

    #[test]
    fn parses_ado_server_comma_and_colon_forms() {
        // Standard ADO.NET form with `tcp:` prefix and comma port separator.
        assert_eq!(
            parse_ado_host_port("Server=tcp:myhost,1433;Database=d;User Id=sa;Password=x;")
                .unwrap(),
            ("myhost".to_string(), 1433)
        );
        // No `tcp:` prefix, comma separator.
        assert_eq!(
            parse_ado_host_port("Server=myhost,1500;Database=d;").unwrap(),
            ("myhost".to_string(), 1500)
        );
        // Colon separator instead of comma.
        assert_eq!(
            parse_ado_host_port("Server=myhost:1600;Database=d;").unwrap(),
            ("myhost".to_string(), 1600)
        );
        // No port at all -> SQL Server's standard port.
        assert_eq!(
            parse_ado_host_port("Server=myhost;Database=d;").unwrap(),
            ("myhost".to_string(), 1433)
        );
    }

    #[test]
    fn parse_ado_host_port_errors_without_server_key() {
        assert!(parse_ado_host_port("Database=d;User Id=sa;").is_err());
    }

    #[test]
    fn rewrites_postgres_url_host_and_port_preserving_the_rest() {
        let rewritten =
            rewrite_url_host_port("postgres://u:p@myhost:5432/mydb?sslmode=require", 54321)
                .unwrap();
        let parsed = url::Url::parse(&rewritten).unwrap();
        assert_eq!(parsed.host_str(), Some("127.0.0.1"));
        assert_eq!(parsed.port(), Some(54321));
        assert_eq!(parsed.username(), "u");
        assert_eq!(parsed.password(), Some("p"));
        assert_eq!(parsed.path(), "/mydb");
        assert_eq!(parsed.query(), Some("sslmode=require"));
    }

    #[test]
    fn rewrites_ado_server_preserving_other_keys() {
        let rewritten = rewrite_ado_host_port(
            "Server=tcp:myhost,1433;Database=d;User Id=sa;Password=x;",
            54321,
        );
        assert!(rewritten.contains("Server=tcp:127.0.0.1,54321"));
        assert!(rewritten.contains("Database=d"));
        assert!(rewritten.contains("User Id=sa"));
        assert!(rewritten.contains("Password=x"));
        // The rewritten string still parses back to the local port.
        assert_eq!(
            parse_ado_host_port(&rewritten).unwrap(),
            ("127.0.0.1".to_string(), 54321)
        );
    }

    #[test]
    fn split_sql_url_extracts_all_parts() {
        let parts = split_sql_url("postgres://ada:hunter2@myhost:5433/mydb").unwrap();
        assert_eq!(parts.host, "myhost");
        assert_eq!(parts.port, Some(5433));
        assert_eq!(parts.user, "ada");
        assert_eq!(parts.password, "hunter2");
        assert_eq!(parts.database, "mydb");
    }

    #[test]
    fn split_sql_url_decodes_percent_encoded_userinfo() {
        // `@` and `:` inside credentials are percent-encoded in the URL.
        let parts = split_sql_url("postgres://us%40er:p%3Ass@myhost/db").unwrap();
        assert_eq!(parts.user, "us@er");
        assert_eq!(parts.password, "p:ss");
    }

    #[test]
    fn split_sql_url_no_port_is_none() {
        let parts = split_sql_url("mysql://ada@myhost/db").unwrap();
        assert_eq!(parts.port, None);
    }

    #[test]
    fn build_sql_url_round_trips_through_split() {
        let url =
            build_sql_url("postgres", "myhost", Some(5433), "ada", "hunter2", "mydb").unwrap();
        let parts = split_sql_url(&url).unwrap();
        assert_eq!(parts.host, "myhost");
        assert_eq!(parts.port, Some(5433));
        assert_eq!(parts.user, "ada");
        assert_eq!(parts.password, "hunter2");
        assert_eq!(parts.database, "mydb");
    }

    #[test]
    fn build_sql_url_percent_encodes_special_characters() {
        let url = build_sql_url("postgres", "myhost", None, "us@er", "p:ss", "db").unwrap();
        // The raw URL must not contain the literal separators, or parsing
        // would mis-split user/password/host.
        assert!(url::Url::parse(&url).unwrap().password() != Some("p:ss"));
        let parts = split_sql_url(&url).unwrap();
        assert_eq!(parts.user, "us@er");
        assert_eq!(parts.password, "p:ss");
    }

    #[test]
    fn build_sql_url_omits_empty_optional_parts() {
        let url = build_sql_url("mysql", "myhost", None, "", "", "").unwrap();
        assert_eq!(url, "mysql://myhost/");
    }

    #[test]
    fn d1_connection_round_trips_and_never_shows_its_token() {
        let mut store = Store::new();
        store.insert(
            "edge".into(),
            Connection::D1 {
                account_id: "acct".into(),
                database_id: "db-uuid".into(),
                api_token: Some("s3cr3t".into()),
            }
            .into(),
        );
        let text = toml::to_string_pretty(&store).unwrap();
        assert!(text.contains("type = \"d1\""));
        let back: Store = toml::from_str(&text).unwrap();
        assert_eq!(store, back);

        let saved = &back["edge"];
        assert_eq!(saved.dialect(), Dialect::Sqlite);
        assert!(!saved.supports_ssh_tunnel());
        let summary = saved.summary();
        assert!(summary.contains("acct/db-uuid"), "{summary}");
        assert!(!summary.contains("s3cr3t"), "{summary}");

        // The token is optional: an entry without one falls back to the
        // environment at connect time.
        let bare: Store =
            toml::from_str("[edge]\ntype = \"d1\"\naccount_id = \"a\"\ndatabase_id = \"d\"\n")
                .unwrap();
        assert!(bare["edge"].summary().contains("$CLOUDFLARE_API_TOKEN"));
    }

    #[test]
    fn sqlite_connection_round_trips_and_summarizes_without_a_url() {
        let mut store = Store::new();
        store.insert(
            "scratch".into(),
            Connection::Sqlite {
                path: "/home/ada/data/scratch.db".into(),
            }
            .into(),
        );
        let text = toml::to_string_pretty(&store).unwrap();
        // Serialized under the same `type`-tagged shape as every other
        // backend, so a hand-written entry works too.
        assert!(text.contains("type = \"sqlite\""));
        assert!(text.contains("path = \"/home/ada/data/scratch.db\""));

        let back: Store = toml::from_str(&text).unwrap();
        assert_eq!(store, back);

        let saved = &back["scratch"];
        assert_eq!(saved.dialect(), Dialect::Sqlite);
        assert!(!saved.needs_gcp());
        assert!(saved.summary().contains("/home/ada/data/scratch.db"));
    }

    /// A SQLite database is a local file, so there is no endpoint for a
    /// tunnel to forward to — both tunneling paths must refuse it, and the
    /// message must say why rather than just failing.
    #[test]
    fn ssh_tunneling_is_rejected_for_sqlite() {
        let sqlite = Connection::Sqlite {
            path: "/tmp/app.db".into(),
        };
        assert!(!sqlite.supports_ssh_tunnel());

        let err = sqlite.target_host_port().unwrap_err().to_string();
        assert!(err.contains("sqlite"), "unhelpful message: {err}");
        assert!(sqlite.rewrite_for_tunnel(1234).is_err());
    }

    #[test]
    fn supports_ssh_tunnel_is_true_only_for_wire_protocol_backends() {
        assert!(Connection::Postgres {
            url: "postgres://h/db".into()
        }
        .supports_ssh_tunnel());
        assert!(Connection::Mysql {
            url: "mysql://h/db".into()
        }
        .supports_ssh_tunnel());
        assert!(Connection::Sqlserver {
            url: "Server=h;".into()
        }
        .supports_ssh_tunnel());
        assert!(!Connection::Bigquery {
            project_id: "p".into(),
            location: None,
        }
        .supports_ssh_tunnel());
        assert!(!Connection::Spanner {
            project_id: "p".into(),
            instance: "i".into(),
            database: "d".into(),
        }
        .supports_ssh_tunnel());
    }

    #[test]
    fn target_host_port_rejects_gcp_backends() {
        let bq = Connection::Bigquery {
            project_id: "p".into(),
            location: None,
        };
        assert!(bq.target_host_port().is_err());
        let spanner = Connection::Spanner {
            project_id: "p".into(),
            instance: "i".into(),
            database: "d".into(),
        };
        assert!(spanner.target_host_port().is_err());
    }

    #[test]
    fn rewrite_for_tunnel_rejects_gcp_backends() {
        let bq = Connection::Bigquery {
            project_id: "p".into(),
            location: None,
        };
        assert!(bq.rewrite_for_tunnel(1234).is_err());
    }

    /// `conn list`/`conn show` output (i.e. [`SavedConnection::summary`])
    /// must never leak an SSH key passphrase, a hop password, or key-file
    /// *contents* — only counts and (harmless) file paths.
    #[test]
    fn summary_never_leaks_ssh_secrets() {
        let saved = SavedConnection {
            profile: Connection::Postgres {
                url: "postgres://u:supersecretpw@h:5432/db".into(),
            },
            group: Some("Production".into()),
            ssh: Some(SshTunnelConfig {
                hops: vec![
                    ssh_tunnel::SshHop {
                        host: "bastion1".into(),
                        port: 22,
                        user: "ada".into(),
                        auth: ssh_tunnel::SshAuth::KeyFile {
                            path: "/home/ada/.ssh/id_ed25519".into(),
                            passphrase: Some("keyphrase-should-not-appear".into()),
                        },
                    },
                    ssh_tunnel::SshHop {
                        host: "bastion2".into(),
                        port: 22,
                        user: "bob".into(),
                        auth: ssh_tunnel::SshAuth::Password {
                            password: "hop-password-should-not-appear".into(),
                        },
                    },
                ],
            }),
            sql_files: vec!["/home/ada/q.sql".into()],
            schema_file: None,
        };
        let summary = saved.summary();
        assert!(!summary.contains("supersecretpw"));
        assert!(!summary.contains("keyphrase-should-not-appear"));
        assert!(!summary.contains("hop-password-should-not-appear"));
        // Hop count is shown; the file path itself is fine to show.
        assert!(summary.contains("ssh=2hop"));
        assert!(summary.contains("group=Production"));
        assert!(summary.contains("sql_files=1"));
    }

    #[test]
    fn redacts_url_password() {
        assert_eq!(
            redact_url("postgres://user:secret@host:5432/db"),
            "postgres://user@host:5432/db"
        );
        assert_eq!(redact_url("mysql://host/db"), "mysql://host/db");
    }

    #[test]
    fn redacts_ado_password() {
        let s = "Server=tcp:h,1433;Database=d;User Id=sa;Password=Secret1;";
        assert!(redact_ado(s).contains("Password=***"));
        assert!(!redact_ado(s).contains("Secret1"));
    }

    #[test]
    fn redact_secrets_scrubs_embedded_postgres_url() {
        let msg = "database error: could not connect to postgres://user:secret@host:5432/db";
        let out = redact_secrets(msg);
        assert!(out.contains("postgres://user@host:5432/db"));
        assert!(!out.contains("secret"));
    }

    #[test]
    fn redact_secrets_scrubs_embedded_ado_string() {
        let msg =
            "SQL Server error: Server=tcp:h,1433;Database=d;User Id=sa;Password=Secret1;: login failed";
        let out = redact_secrets(msg);
        assert!(out.contains("Password=***"));
        assert!(!out.contains("Secret1"));
    }

    #[test]
    fn redact_secrets_leaves_plain_string_untouched() {
        let msg = "table `users` does not exist";
        assert_eq!(redact_secrets(msg), msg);
    }

    #[cfg(unix)]
    #[test]
    fn save_sets_restrictive_unix_permissions() {
        use std::os::unix::fs::PermissionsExt;

        let dir = std::env::temp_dir().join(format!(
            "db-tabula-conn-test-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let path = dir.join("connections.toml");
        std::env::set_var("DB_TABULA_CONNECTIONS", &path);

        let store = Store::new();
        save(&store).expect("save should succeed");

        let file_mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        let dir_mode = std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777;
        assert_eq!(file_mode, 0o600);
        assert_eq!(dir_mode, 0o700);

        std::env::remove_var("DB_TABULA_CONNECTIONS");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
