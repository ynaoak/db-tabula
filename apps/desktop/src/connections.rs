//! The Connections view's state and update logic: a manager for saved
//! connection profiles (`~/.config/db-tabula/connections.toml`, via
//! `db_tabula::conn`) — list (grouped, with an SSH badge), add/edit form
//! (backend-specific fields + an SSH tunnel section mirroring
//! `SshHop`/`SshAuth`'s shape), test-before-save, and remove-with-confirm.
//!
//! The widget tree lives in `connections_view.rs`, split out the same way
//! `database.rs`/`database_view.rs` are.
//!
//! Every mutation (add/edit/remove) goes through `db_tabula::conn::save` —
//! the same 0600-permission TOML store the CLI uses, passwords encrypted — so
//! this view and the CLI's `conn add`/`conn test`/`conn rm` are two front ends
//! to one on-disk truth. That may block on the OS asking the user to unlock the
//! encryption key, so it always runs as a task, through `db_ops`.
//! Saving/removing here doesn't automatically refresh the Database view's
//! connection picker cache; `main.rs` does that by matching on
//! [`Effect::StoreChanged`] and reloading `Database::saved_conns`.

use std::collections::BTreeMap;

use iced::Task;

use db_tabula::conn::{self, Connection, SavedConnection};
use db_tabula::ssh_tunnel::{SshAuth, SshHop, SshTunnelConfig};

use crate::db_ops;
use crate::i18n::{ConnectionsStrings, Strings};

/// Messages produced by the Connections view.
#[derive(Debug, Clone)]
pub enum Message {
    /// The store was read from disk: it, and why its passwords are not
    /// encrypted, if they are not.
    Loaded(StoreResult),
    AddNew,
    EditRequest(String),
    RemoveRequest(String),
    RemoveConfirm,
    RemoveCancel,
    /// The named connection was removed from disk, or could not be.
    Removed(String, StoreResult),
    /// Test an already-saved connection (a list row's Test button).
    Test(String),
    /// A list-row test finished, tagged with the connection name it tested.
    TestFinished(String, Result<Option<String>, String>),
    FormCancel,
    FormNameChanged(String),
    FormKindChanged(BackendKind),
    FormUrlChanged(String),
    FormPathChanged(String),
    FormHostChanged(String),
    FormPortChanged(String),
    FormUserChanged(String),
    FormPasswordChanged(String),
    FormProjectIdChanged(String),
    FormLocationChanged(String),
    FormInstanceChanged(String),
    FormDatabaseChanged(String),
    FormAccountIdChanged(String),
    FormApiTokenChanged(String),
    FormGroupChanged(String),
    FormSshToggled(bool),
    FormAddHop,
    FormRemoveHop(usize),
    FormHopHostChanged(usize, String),
    FormHopPortChanged(usize, String),
    FormHopUserChanged(usize, String),
    FormHopAuthKindChanged(usize, AuthKind),
    FormHopKeyPathChanged(usize, String),
    FormHopPassphraseChanged(usize, String),
    FormHopPasswordChanged(usize, String),
    /// The form's "Test connection" button: validates the form, then tests
    /// the (not yet saved) profile it describes.
    FormTest,
    FormTestFinished(Result<Option<String>, String>),
    /// Cancel an in-flight connection test: aborts its task (an unreachable
    /// host + long timeout must not pin the form) and re-enables Test.
    FormTestCancel,
    /// The form's Save button: validates, persists, and returns to the list.
    /// Works whether or not Test was run first — testing is encouraged, not
    /// required.
    FormSave,
    /// The named connection was written to disk, or could not be.
    FormSaved {
        name: String,
        is_new: bool,
        result: StoreResult,
    },
}

/// The store as it is on disk now, and why its passwords are not encrypted, if
/// they are not.
pub type StoreResult = Result<(conn::Store, Option<String>), String>;

/// Stands for a saved password that cannot be read, in the one field that shows
/// a password together with other things.
const MASK: &str = "********";

/// What the form shows for a saved secret, and what it keeps aside: a secret
/// that cannot be read is not the password, so its field starts out empty.
fn editable(secret: &str) -> (String, String) {
    if conn::is_unreadable(secret) {
        (String::new(), secret.to_string())
    } else {
        (secret.to_string(), String::new())
    }
}

/// The secret to save: what the user entered, or else what was kept aside.
fn or_kept<'a>(entered: &'a str, kept: &'a str) -> &'a str {
    if entered.is_empty() {
        kept
    } else {
        entered
    }
}

/// What the parent `App` should do after a Connections update, beyond the
/// returned `Task`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effect {
    /// Nothing beyond the task.
    None,
    /// The on-disk store changed (add/edit/remove) — `main.rs` reloads
    /// `Database::saved_conns` so its connection picker stays in sync.
    StoreChanged,
}

/// A backend kind, as offered by the Add/Edit form's picker — mirrors
/// [`Connection`]'s variants exactly. Its `Display` labels are brand/
/// product names, left untranslated (same convention as `dialect::Dia`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackendKind {
    Postgres,
    Mysql,
    Sqlserver,
    Sqlite,
    Bigquery,
    Spanner,
    D1,
}

impl BackendKind {
    /// All backend kinds, in picker order.
    pub fn all() -> Vec<BackendKind> {
        vec![
            BackendKind::Postgres,
            BackendKind::Mysql,
            BackendKind::Sqlserver,
            BackendKind::Sqlite,
            BackendKind::Bigquery,
            BackendKind::Spanner,
            BackendKind::D1,
        ]
    }

    /// True if this kind can be SSH-tunneled — the mirror of
    /// [`Connection::supports_ssh_tunnel`], usable before a valid profile
    /// exists (the picker changes kind while the fields are still being
    /// filled in). The form hides its SSH section for the kinds where it is
    /// false: BigQuery/Spanner are HTTPS APIs and SQLite is a local file, so
    /// there is no `host:port` for a tunnel to forward to.
    pub fn supports_ssh(self) -> bool {
        matches!(
            self,
            BackendKind::Postgres | BackendKind::Mysql | BackendKind::Sqlserver
        )
    }

    fn from_connection(c: &Connection) -> BackendKind {
        match c {
            Connection::Bigquery { .. } => BackendKind::Bigquery,
            Connection::Spanner { .. } => BackendKind::Spanner,
            Connection::Postgres { .. } => BackendKind::Postgres,
            Connection::Mysql { .. } => BackendKind::Mysql,
            Connection::Sqlserver { .. } => BackendKind::Sqlserver,
            Connection::Sqlite { .. } => BackendKind::Sqlite,
            Connection::D1 { .. } => BackendKind::D1,
        }
    }
}

impl std::fmt::Display for BackendKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            BackendKind::Postgres => "PostgreSQL",
            BackendKind::Mysql => "MySQL",
            BackendKind::Sqlserver => "SQL Server",
            BackendKind::Sqlite => "SQLite",
            BackendKind::Bigquery => "BigQuery",
            BackendKind::Spanner => "Spanner",
            BackendKind::D1 => "Cloudflare D1",
        })
    }
}

/// One SSH hop's authentication method, as offered by the form — mirrors
/// [`SshAuth`]'s two variants.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthKind {
    KeyFile,
    Password,
}

/// The outcome of a connectivity test (list-row or form), rendered inline.
#[derive(Debug, Clone)]
pub enum TestOutcome {
    /// Connected. `Some` carries the SSH host-key TOFU warning, if any.
    Ok(Option<String>),
    Err(String),
}

/// A validation failure from [`ConnForm::build_profile`]/`build_named`,
/// localized by [`FormError::message`].
#[derive(Debug, Clone, Copy)]
enum FormError {
    NameRequired,
    NameTaken,
    UrlRequired,
    PathRequired,
    HostRequired,
    PortInvalid,
    ProjectIdRequired,
    InstanceRequired,
    DatabaseRequired,
    AccountIdRequired,
    SshNoHops,
    /// 1-based hop number.
    HopIncomplete(usize),
    HopPortInvalid(usize),
    HopAuthIncomplete(usize),
}

impl FormError {
    fn message(self, cs: &ConnectionsStrings) -> String {
        match self {
            FormError::NameRequired => cs.error_name_required.to_string(),
            FormError::NameTaken => cs.error_name_taken.to_string(),
            FormError::UrlRequired => cs.error_url_required.to_string(),
            FormError::PathRequired => cs.error_path_required.to_string(),
            FormError::HostRequired => cs.error_host_required.to_string(),
            FormError::PortInvalid => cs.error_port_invalid.to_string(),
            FormError::ProjectIdRequired => cs.error_project_id_required.to_string(),
            FormError::InstanceRequired => cs.error_instance_required.to_string(),
            FormError::DatabaseRequired => cs.error_database_required.to_string(),
            FormError::AccountIdRequired => cs.error_account_id_required.to_string(),
            FormError::SshNoHops => cs.error_ssh_needs_hop.to_string(),
            FormError::HopIncomplete(n) => (cs.error_hop_incomplete)(n),
            FormError::HopPortInvalid(n) => (cs.error_hop_port_invalid)(n),
            FormError::HopAuthIncomplete(n) => (cs.error_hop_auth_incomplete)(n),
        }
    }
}

/// One SSH hop's form fields — the editable mirror of [`SshHop`]/[`SshAuth`].
/// Both `key_path`/`passphrase` and `password` are kept (rather than only the
/// active auth kind's) so switching the auth-kind toggle doesn't lose what
/// was typed into the other.
pub struct HopForm {
    pub(crate) host: String,
    pub(crate) port: String,
    pub(crate) user: String,
    pub(crate) auth_kind: AuthKind,
    pub(crate) key_path: String,
    pub(crate) passphrase: String,
    pub(crate) password: String,
    /// See [`editable`].
    kept_passphrase: String,
    kept_password: String,
}

impl Default for HopForm {
    fn default() -> Self {
        HopForm {
            host: String::new(),
            port: String::new(),
            user: String::new(),
            auth_kind: AuthKind::KeyFile,
            key_path: String::new(),
            passphrase: String::new(),
            password: String::new(),
            kept_passphrase: String::new(),
            kept_password: String::new(),
        }
    }
}

impl HopForm {
    fn from_hop(hop: &SshHop) -> HopForm {
        let (auth_kind, key_path, passphrase, password) = match &hop.auth {
            SshAuth::KeyFile { path, passphrase } => (
                AuthKind::KeyFile,
                path.display().to_string(),
                passphrase.clone().unwrap_or_default(),
                String::new(),
            ),
            SshAuth::Password { password } => (
                AuthKind::Password,
                String::new(),
                String::new(),
                password.clone(),
            ),
        };
        let (passphrase, kept_passphrase) = editable(&passphrase);
        let (password, kept_password) = editable(&password);
        HopForm {
            host: hop.host.clone(),
            port: hop.port.to_string(),
            user: hop.user.clone(),
            auth_kind,
            key_path,
            passphrase,
            password,
            kept_passphrase,
            kept_password,
        }
    }
}

/// The Add/Edit form's state — the editable mirror of a [`SavedConnection`]
/// plus the name it's stored under. Never a partial/invalid `SavedConnection`
/// in memory: validation happens at `build_profile`/`build_named` time, not
/// on every keystroke.
pub struct ConnForm {
    /// `Some(original name)` when editing an existing connection (renaming is
    /// allowed: Save removes the old key and inserts under the new one);
    /// `None` when adding.
    pub(crate) editing: Option<String>,
    pub(crate) name: String,
    pub(crate) kind: BackendKind,
    /// Raw connection string — used only for [`BackendKind::Sqlserver`] (an
    /// ADO string, not a URL `db_tabula::conn` can decompose). Postgres/Mysql
    /// use the discrete `host`/`port`/`user`/`password`/`database` fields
    /// below instead, assembled into a URL by [`Self::build_profile`].
    pub(crate) url: String,
    /// Database file path — used only for [`BackendKind::Sqlite`], which
    /// addresses a local file rather than a network endpoint.
    pub(crate) path: String,
    pub(crate) host: String,
    /// Empty means "no explicit port" (the driver's default for the
    /// scheme applies); otherwise must parse as a `u16`.
    pub(crate) port: String,
    pub(crate) user: String,
    pub(crate) password: String,
    pub(crate) project_id: String,
    pub(crate) location: String,
    pub(crate) instance: String,
    /// Spanner database name, or the D1 database ID.
    pub(crate) database: String,
    /// Cloudflare account ID — used only for [`BackendKind::D1`].
    pub(crate) account_id: String,
    /// Cloudflare API token — used only for [`BackendKind::D1`]. Empty means
    /// "read `$CLOUDFLARE_API_TOKEN` at connect time" (nothing saved). Kept
    /// apart from `password` so switching the kind never turns a database
    /// password into a saved API token.
    pub(crate) api_token: String,
    /// See [`editable`].
    kept_password: String,
    kept_api_token: String,
    /// The part of `url` that [`MASK`] stands for; empty if none.
    kept_url: String,
    /// A saved secret could not be read, and the form says so.
    pub(crate) unreadable: bool,
    pub(crate) group: String,
    pub(crate) ssh_enabled: bool,
    /// Always non-empty while `ssh_enabled` is true (kept populated even
    /// while toggled off, so re-enabling doesn't lose what was typed).
    pub(crate) hops: Vec<HopForm>,
    /// Carried over unchanged from the original when editing (this phase's
    /// form has no UI for `sql_files`); empty when adding.
    sql_files: Vec<std::path::PathBuf>,
    /// Carried through for the same reason: the CLI can bind a schema design
    /// to a connection (`conn add --schema-file`, read by `drift`), and an
    /// edit made here must not silently unbind it.
    schema_file: Option<std::path::PathBuf>,
    /// Being written to disk. A second Save has to wait.
    saving: bool,
    pub(crate) testing: bool,
    pub(crate) test_result: Option<TestOutcome>,
    /// Abort handle for the in-flight test's task; `None` unless `testing`.
    test_abort: Option<iced::task::Handle>,
}

impl ConnForm {
    fn empty() -> ConnForm {
        ConnForm {
            editing: None,
            name: String::new(),
            kind: BackendKind::Postgres,
            url: String::new(),
            path: String::new(),
            host: String::new(),
            port: String::new(),
            user: String::new(),
            password: String::new(),
            project_id: String::new(),
            location: String::new(),
            instance: String::new(),
            database: String::new(),
            account_id: String::new(),
            api_token: String::new(),
            kept_password: String::new(),
            kept_api_token: String::new(),
            kept_url: String::new(),
            unreadable: false,
            group: String::new(),
            ssh_enabled: false,
            hops: vec![HopForm::default()],
            sql_files: Vec::new(),
            schema_file: None,
            saving: false,
            testing: false,
            test_result: None,
            test_abort: None,
        }
    }

    fn from_saved(name: &str, saved: &SavedConnection) -> ConnForm {
        let kind = BackendKind::from_connection(&saved.profile);
        let mut url = String::new();
        let mut kept_url = String::new();
        let mut path = String::new();
        let mut host = String::new();
        let mut port = String::new();
        let mut user = String::new();
        let mut password = String::new();
        let mut project_id = String::new();
        let mut location = String::new();
        let mut instance = String::new();
        let mut database = String::new();
        let mut account_id = String::new();
        let mut api_token = String::new();
        match &saved.profile {
            Connection::Postgres { url: u } | Connection::Mysql { url: u } => {
                // Best-effort decomposition: an unparseable URL (hand-edited
                // `connections.toml`) leaves the discrete fields blank rather
                // than failing to open the edit form — the raw string isn't
                // shown anywhere in this case, so Save would rebuild a fresh
                // (empty) URL; that's an acceptable trade-off for an edge
                // case the URL-based form never fully protected against
                // either.
                if let Ok(parts) = conn::split_sql_url(u) {
                    host = parts.host;
                    port = parts.port.map(|p| p.to_string()).unwrap_or_default();
                    user = parts.user;
                    password = parts.password;
                    database = parts.database;
                }
            }
            Connection::Sqlserver { url: u } => {
                (url, kept_url) =
                    conn::mask_unreadable_ado(u, MASK).unwrap_or((u.clone(), String::new()));
            }
            Connection::Sqlite { path: p } => path = p.clone(),
            Connection::Bigquery {
                project_id: p,
                location: l,
            } => {
                project_id = p.clone();
                location = l.clone().unwrap_or_default();
            }
            Connection::Spanner {
                project_id: p,
                instance: i,
                database: d,
            } => {
                project_id = p.clone();
                instance = i.clone();
                database = d.clone();
            }
            Connection::D1 {
                account_id: a,
                database_id: d,
                api_token: t,
            } => {
                account_id = a.clone();
                database = d.clone();
                api_token = t.clone().unwrap_or_default();
            }
        }
        let (ssh_enabled, hops) = match &saved.ssh {
            Some(cfg) => (true, cfg.hops.iter().map(HopForm::from_hop).collect()),
            None => (false, vec![HopForm::default()]),
        };
        let (password, kept_password) = editable(&password);
        let (api_token, kept_api_token) = editable(&api_token);
        ConnForm {
            editing: Some(name.to_string()),
            name: name.to_string(),
            kind,
            url,
            path,
            host,
            port,
            user,
            password,
            project_id,
            location,
            instance,
            database,
            account_id,
            api_token,
            kept_password,
            kept_api_token,
            kept_url,
            unreadable: saved.is_unreadable(),
            group: saved.group.clone().unwrap_or_default(),
            ssh_enabled,
            hops,
            sql_files: saved.sql_files.clone(),
            schema_file: saved.schema_file.clone(),
            saving: false,
            testing: false,
            test_result: None,
            test_abort: None,
        }
    }

    /// Validate the backend + SSH fields (not the name) and assemble a
    /// [`SavedConnection`] — used by both Test (name-independent) and Save
    /// (via [`Self::build_named`], which additionally validates the name).
    fn build_profile(&self) -> Result<SavedConnection, FormError> {
        let group = {
            let g = self.group.trim();
            (!g.is_empty()).then(|| g.to_string())
        };
        let profile = match self.kind {
            BackendKind::Postgres | BackendKind::Mysql => {
                let host = self.host.trim();
                if host.is_empty() {
                    return Err(FormError::HostRequired);
                }
                let port_text = self.port.trim();
                let port = if port_text.is_empty() {
                    None
                } else {
                    Some(
                        port_text
                            .parse::<u16>()
                            .map_err(|_| FormError::PortInvalid)?,
                    )
                };
                let scheme = match self.kind {
                    BackendKind::Postgres => "postgres",
                    _ => "mysql",
                };
                let url = conn::build_sql_url(
                    scheme,
                    host,
                    port,
                    self.user.trim(),
                    or_kept(&self.password, &self.kept_password),
                    self.database.trim(),
                )
                // `set_host`/`set_username`/`set_password` can only fail on
                // input the form already rejects upstream (an empty host) or
                // characters the `url` crate refuses outright — surfaced as
                // "invalid host" via the same slot as a required-host error,
                // since there's no dedicated `FormError` variant for it and
                // it's vanishingly rare in practice.
                .map_err(|_| FormError::HostRequired)?;
                match self.kind {
                    BackendKind::Postgres => Connection::Postgres { url },
                    _ => Connection::Mysql { url },
                }
            }
            BackendKind::Sqlserver => {
                let url = self.url.trim();
                if url.is_empty() {
                    return Err(FormError::UrlRequired);
                }
                Connection::Sqlserver {
                    url: match self.kept_url.as_str() {
                        "" => url.to_string(),
                        kept => url.replace(MASK, kept),
                    },
                }
            }
            BackendKind::Sqlite => {
                let path = self.path.trim();
                if path.is_empty() {
                    return Err(FormError::PathRequired);
                }
                Connection::Sqlite {
                    path: path.to_string(),
                }
            }
            BackendKind::Bigquery => {
                let project_id = self.project_id.trim();
                if project_id.is_empty() {
                    return Err(FormError::ProjectIdRequired);
                }
                let location = self.location.trim();
                Connection::Bigquery {
                    project_id: project_id.to_string(),
                    location: (!location.is_empty()).then(|| location.to_string()),
                }
            }
            BackendKind::Spanner => {
                let project_id = self.project_id.trim();
                if project_id.is_empty() {
                    return Err(FormError::ProjectIdRequired);
                }
                let instance = self.instance.trim();
                if instance.is_empty() {
                    return Err(FormError::InstanceRequired);
                }
                let database = self.database.trim();
                if database.is_empty() {
                    return Err(FormError::DatabaseRequired);
                }
                Connection::Spanner {
                    project_id: project_id.to_string(),
                    instance: instance.to_string(),
                    database: database.to_string(),
                }
            }
            BackendKind::D1 => {
                let account_id = self.account_id.trim();
                if account_id.is_empty() {
                    return Err(FormError::AccountIdRequired);
                }
                let database_id = self.database.trim();
                if database_id.is_empty() {
                    return Err(FormError::DatabaseRequired);
                }
                let token = or_kept(self.api_token.trim(), &self.kept_api_token);
                Connection::D1 {
                    account_id: account_id.to_string(),
                    database_id: database_id.to_string(),
                    api_token: (!token.is_empty()).then(|| token.to_string()),
                }
            }
        };

        let ssh = if self.ssh_enabled && self.kind.supports_ssh() {
            if self.hops.is_empty() {
                return Err(FormError::SshNoHops);
            }
            let mut hops = Vec::with_capacity(self.hops.len());
            for (i, h) in self.hops.iter().enumerate() {
                let n = i + 1;
                let host = h.host.trim();
                let user = h.user.trim();
                if host.is_empty() || user.is_empty() {
                    return Err(FormError::HopIncomplete(n));
                }
                let port_text = h.port.trim();
                let port: u16 = if port_text.is_empty() {
                    22
                } else {
                    port_text
                        .parse()
                        .map_err(|_| FormError::HopPortInvalid(n))?
                };
                let auth = match h.auth_kind {
                    AuthKind::KeyFile => {
                        let path = h.key_path.trim();
                        if path.is_empty() {
                            return Err(FormError::HopAuthIncomplete(n));
                        }
                        let passphrase = or_kept(&h.passphrase, &h.kept_passphrase);
                        SshAuth::KeyFile {
                            path: path.into(),
                            passphrase: (!passphrase.is_empty()).then(|| passphrase.to_string()),
                        }
                    }
                    AuthKind::Password => {
                        let password = or_kept(&h.password, &h.kept_password);
                        if password.is_empty() {
                            return Err(FormError::HopAuthIncomplete(n));
                        }
                        SshAuth::Password {
                            password: password.to_string(),
                        }
                    }
                };
                hops.push(SshHop {
                    host: host.to_string(),
                    port,
                    user: user.to_string(),
                    auth,
                });
            }
            Some(SshTunnelConfig { hops })
        } else {
            None
        };

        Ok(SavedConnection {
            profile,
            group,
            ssh,
            sql_files: self.sql_files.clone(),
            schema_file: self.schema_file.clone(),
        })
    }

    /// [`Self::build_profile`], plus the name: required, and unique among
    /// `store`'s existing keys unless it's the connection being edited
    /// (renaming to an already-used name is still rejected).
    fn build_named(&self, store: &conn::Store) -> Result<(String, SavedConnection), FormError> {
        let name = self.name.trim();
        if name.is_empty() {
            return Err(FormError::NameRequired);
        }
        if store.contains_key(name) && self.editing.as_deref() != Some(name) {
            return Err(FormError::NameTaken);
        }
        let saved = self.build_profile()?;
        Ok((name.to_string(), saved))
    }
}

/// Which screen the Connections view is showing. `Form` is boxed: `ConnForm`
/// (name/backend fields + up to 3 `HopForm`s) is far larger than `List`'s
/// unit variant, and `Mode` is stored inline in `Connections`, so leaving it
/// unboxed would bloat every `Connections` value by the form's full size even
/// while just showing the list.
pub enum Mode {
    List,
    Form(Box<ConnForm>),
}

/// State for the Connections view.
pub struct Connections {
    pub(crate) store: conn::Store,
    /// The store is being read, possibly for as long as the OS asks the user
    /// to unlock the encryption key.
    pub(crate) loading: bool,
    /// Why the saved passwords are not encrypted, if they are not.
    pub(crate) not_encrypted: Option<String>,
    pub(crate) mode: Mode,
    remove_pending: Option<String>,
    status: String,
    error: bool,
    /// Name of the saved connection whose list-row Test is currently in
    /// flight (only one at a time — a second click while testing is a
    /// no-op, same spirit as the Database view's `running` gate).
    pub(crate) list_test_in_flight: Option<String>,
    /// Last test outcome per connection name, shown under its list row until
    /// superseded by a new test.
    pub(crate) list_test_result: BTreeMap<String, TestOutcome>,
}

impl Default for Connections {
    fn default() -> Self {
        Connections {
            store: conn::Store::new(),
            loading: false,
            not_encrypted: None,
            mode: Mode::List,
            remove_pending: None,
            status: String::new(),
            error: false,
            list_test_in_flight: None,
            list_test_result: BTreeMap::new(),
        }
    }
}

impl Connections {
    /// The current status line and whether it should render as an error.
    pub fn status(&self) -> (&str, bool) {
        (&self.status, self.error)
    }

    /// Whether the status dot should tint amber (a test is in flight).
    pub fn working(&self) -> bool {
        self.loading
            || self.list_test_in_flight.is_some()
            || matches!(&self.mode, Mode::Form(f) if f.testing || f.saving)
    }

    /// Status-bar right-side context: how many saved connections exist.
    pub fn context(&self, s: &Strings) -> String {
        (s.connections.context_count)(self.store.len())
    }

    /// Whether the remove-confirmation modal should be showing (rendered by
    /// the app shell, like the Database view's confirm modals).
    pub fn remove_pending(&self) -> bool {
        self.remove_pending.is_some()
    }

    pub fn remove_confirm_title(&self, s: &Strings) -> &'static str {
        s.connections.remove_confirm_title
    }

    pub fn remove_confirm_body(&self, s: &Strings) -> String {
        (s.connections.remove_confirm_body)(self.remove_pending.as_deref().unwrap_or_default())
    }

    /// Reload the store from disk — called at startup and when navigating into
    /// the view, so changes made via the CLI in the meantime are picked up.
    /// Skipped while the form is open, so an in-progress edit is never
    /// clobbered.
    pub fn refresh(&mut self) -> Task<Message> {
        if self.loading || !matches!(self.mode, Mode::List) {
            return Task::none();
        }
        self.loading = true;
        Task::perform(db_ops::load_connections(), Message::Loaded)
    }

    /// Take over what is on disk after a read or a write. False if that failed,
    /// which the status line then says.
    fn accept(&mut self, s: &Strings, result: StoreResult) -> bool {
        match result {
            Ok((store, not_encrypted)) => {
                self.store = store;
                self.not_encrypted = not_encrypted;
                self.error = false;
                true
            }
            Err(e) => {
                self.status = format!("{} {e}", s.common.error_prefix);
                self.error = true;
                false
            }
        }
    }

    /// Mutate the form in place, a no-op if the list is showing (guards every
    /// `Form*Changed` handler below without repeating the `if let` each time).
    fn with_form(&mut self, f: impl FnOnce(&mut ConnForm)) {
        if let Mode::Form(form) = &mut self.mode {
            f(form);
        }
    }

    pub fn update(&mut self, message: Message, s: &Strings) -> (Task<Message>, Effect) {
        let cs = &s.connections;
        match message {
            Message::Loaded(result) => {
                self.loading = false;
                let had_error = self.error;
                if self.accept(s, result) && had_error {
                    self.status.clear();
                }
                (Task::none(), Effect::None)
            }
            Message::AddNew => {
                self.mode = Mode::Form(Box::new(ConnForm::empty()));
                (Task::none(), Effect::None)
            }
            Message::EditRequest(name) => {
                if let Some(saved) = self.store.get(&name) {
                    self.mode = Mode::Form(Box::new(ConnForm::from_saved(&name, saved)));
                }
                (Task::none(), Effect::None)
            }
            Message::RemoveRequest(name) => {
                self.remove_pending = Some(name);
                (Task::none(), Effect::None)
            }
            Message::RemoveCancel => {
                self.remove_pending = None;
                (Task::none(), Effect::None)
            }
            Message::RemoveConfirm => {
                let Some(name) = self.remove_pending.take() else {
                    return (Task::none(), Effect::None);
                };
                (
                    Task::perform(db_ops::remove_connection(name.clone()), move |r| {
                        Message::Removed(name.clone(), r)
                    }),
                    Effect::None,
                )
            }
            Message::Removed(name, result) => {
                if !self.accept(s, result) {
                    return (Task::none(), Effect::None);
                }
                self.list_test_result.remove(&name);
                self.status = (cs.status_removed)(&name);
                (Task::none(), Effect::StoreChanged)
            }
            Message::Test(name) => {
                self.list_test_in_flight = Some(name.clone());
                let for_task = name.clone();
                (
                    Task::perform(db_ops::test_saved_connection(for_task), move |r| {
                        Message::TestFinished(name.clone(), r)
                    }),
                    Effect::None,
                )
            }
            Message::TestFinished(name, result) => {
                self.list_test_in_flight = None;
                let outcome = match result {
                    Ok(w) => TestOutcome::Ok(w),
                    Err(e) => TestOutcome::Err(e),
                };
                self.list_test_result.insert(name, outcome);
                (Task::none(), Effect::None)
            }
            Message::FormCancel => {
                self.mode = Mode::List;
                (Task::none(), Effect::None)
            }
            Message::FormNameChanged(v) => {
                self.with_form(|f| f.name = v);
                (Task::none(), Effect::None)
            }
            Message::FormKindChanged(k) => {
                self.with_form(|f| {
                    f.kind = k;
                    if !k.supports_ssh() {
                        f.ssh_enabled = false;
                    }
                });
                (Task::none(), Effect::None)
            }
            Message::FormUrlChanged(v) => {
                self.with_form(|f| f.url = v);
                (Task::none(), Effect::None)
            }
            Message::FormPathChanged(v) => {
                self.with_form(|f| f.path = v);
                (Task::none(), Effect::None)
            }
            Message::FormHostChanged(v) => {
                self.with_form(|f| f.host = v);
                (Task::none(), Effect::None)
            }
            Message::FormPortChanged(v) => {
                self.with_form(|f| f.port = v);
                (Task::none(), Effect::None)
            }
            Message::FormUserChanged(v) => {
                self.with_form(|f| f.user = v);
                (Task::none(), Effect::None)
            }
            Message::FormPasswordChanged(v) => {
                self.with_form(|f| f.password = v);
                (Task::none(), Effect::None)
            }
            Message::FormProjectIdChanged(v) => {
                self.with_form(|f| f.project_id = v);
                (Task::none(), Effect::None)
            }
            Message::FormLocationChanged(v) => {
                self.with_form(|f| f.location = v);
                (Task::none(), Effect::None)
            }
            Message::FormInstanceChanged(v) => {
                self.with_form(|f| f.instance = v);
                (Task::none(), Effect::None)
            }
            Message::FormDatabaseChanged(v) => {
                self.with_form(|f| f.database = v);
                (Task::none(), Effect::None)
            }
            Message::FormAccountIdChanged(v) => {
                self.with_form(|f| f.account_id = v);
                (Task::none(), Effect::None)
            }
            Message::FormApiTokenChanged(v) => {
                self.with_form(|f| f.api_token = v);
                (Task::none(), Effect::None)
            }
            Message::FormGroupChanged(v) => {
                self.with_form(|f| f.group = v);
                (Task::none(), Effect::None)
            }
            Message::FormSshToggled(on) => {
                self.with_form(|f| {
                    f.ssh_enabled = on;
                    if on && f.hops.is_empty() {
                        f.hops.push(HopForm::default());
                    }
                });
                (Task::none(), Effect::None)
            }
            Message::FormAddHop => {
                self.with_form(|f| {
                    if f.hops.len() < 3 {
                        f.hops.push(HopForm::default());
                    }
                });
                (Task::none(), Effect::None)
            }
            Message::FormRemoveHop(i) => {
                self.with_form(|f| {
                    if f.hops.len() > 1 && i < f.hops.len() {
                        f.hops.remove(i);
                    }
                });
                (Task::none(), Effect::None)
            }
            Message::FormHopHostChanged(i, v) => {
                self.with_form(|f| {
                    if let Some(h) = f.hops.get_mut(i) {
                        h.host = v;
                    }
                });
                (Task::none(), Effect::None)
            }
            Message::FormHopPortChanged(i, v) => {
                self.with_form(|f| {
                    if let Some(h) = f.hops.get_mut(i) {
                        h.port = v;
                    }
                });
                (Task::none(), Effect::None)
            }
            Message::FormHopUserChanged(i, v) => {
                self.with_form(|f| {
                    if let Some(h) = f.hops.get_mut(i) {
                        h.user = v;
                    }
                });
                (Task::none(), Effect::None)
            }
            Message::FormHopAuthKindChanged(i, k) => {
                self.with_form(|f| {
                    if let Some(h) = f.hops.get_mut(i) {
                        h.auth_kind = k;
                    }
                });
                (Task::none(), Effect::None)
            }
            Message::FormHopKeyPathChanged(i, v) => {
                self.with_form(|f| {
                    if let Some(h) = f.hops.get_mut(i) {
                        h.key_path = v;
                    }
                });
                (Task::none(), Effect::None)
            }
            Message::FormHopPassphraseChanged(i, v) => {
                self.with_form(|f| {
                    if let Some(h) = f.hops.get_mut(i) {
                        h.passphrase = v;
                    }
                });
                (Task::none(), Effect::None)
            }
            Message::FormHopPasswordChanged(i, v) => {
                self.with_form(|f| {
                    if let Some(h) = f.hops.get_mut(i) {
                        h.password = v;
                    }
                });
                (Task::none(), Effect::None)
            }
            Message::FormTest => {
                let Mode::Form(form) = &mut self.mode else {
                    return (Task::none(), Effect::None);
                };
                match form.build_profile() {
                    Ok(saved) => {
                        form.testing = true;
                        form.test_result = None;
                        let (task, handle) = Task::perform(
                            db_ops::test_draft_connection(saved),
                            Message::FormTestFinished,
                        )
                        .abortable();
                        form.test_abort = Some(handle);
                        (task, Effect::None)
                    }
                    Err(e) => {
                        form.test_result = Some(TestOutcome::Err(e.message(cs)));
                        (Task::none(), Effect::None)
                    }
                }
            }
            Message::FormTestCancel => {
                if let Mode::Form(form) = &mut self.mode {
                    if let Some(handle) = form.test_abort.take() {
                        handle.abort();
                    }
                    form.testing = false;
                    form.test_result = None;
                }
                (Task::none(), Effect::None)
            }
            Message::FormTestFinished(result) => {
                if let Mode::Form(form) = &mut self.mode {
                    form.testing = false;
                    form.test_abort = None;
                    form.test_result = Some(match result {
                        Ok(w) => TestOutcome::Ok(w),
                        Err(e) => TestOutcome::Err(e),
                    });
                }
                (Task::none(), Effect::None)
            }
            Message::FormSave => {
                let Mode::Form(form) = &mut self.mode else {
                    return (Task::none(), Effect::None);
                };
                if form.saving {
                    return (Task::none(), Effect::None);
                }
                match form.build_named(&self.store) {
                    Ok((name, saved)) => {
                        form.saving = true;
                        let is_new = form.editing.is_none();
                        let save = db_ops::save_connection(
                            form.editing.clone(),
                            name.clone(),
                            saved,
                            FormError::NameTaken.message(cs),
                        );
                        let done = move |result| Message::FormSaved {
                            name: name.clone(),
                            is_new,
                            result,
                        };
                        (Task::perform(save, done), Effect::None)
                    }
                    Err(e) => {
                        form.test_result = Some(TestOutcome::Err(e.message(cs)));
                        (Task::none(), Effect::None)
                    }
                }
            }
            Message::FormSaved {
                name,
                is_new,
                result,
            } => {
                let saved = self.accept(s, result);
                // The user may have cancelled the form, and opened another.
                if let Mode::Form(form) = &mut self.mode {
                    if form.saving && saved {
                        self.mode = Mode::List;
                    } else {
                        form.saving = false;
                    }
                }
                if !saved {
                    return (Task::none(), Effect::None);
                }
                self.status = if is_new {
                    (cs.status_added)(&name)
                } else {
                    (cs.status_updated)(&name)
                };
                (Task::none(), Effect::StoreChanged)
            }
        }
    }

    /// The Connections view body (widget tree in `connections_view.rs`).
    pub fn view<'a>(&'a self, s: &'a Strings) -> iced::Element<'a, Message> {
        crate::connections_view::view(self, s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db_ops::tests::{TempStore, ENV_LOCK};

    fn base_form() -> ConnForm {
        let mut f = ConnForm::empty();
        f.name = "wh".into();
        f.kind = BackendKind::Postgres;
        f.host = "h".into();
        f.port = "5432".into();
        f.user = "u".into();
        f.password = "p".into();
        f.database = "db".into();
        f
    }

    #[test]
    fn build_profile_requires_host_for_postgres_mysql() {
        let mut f = base_form();
        f.host = "  ".into();
        assert!(matches!(f.build_profile(), Err(FormError::HostRequired)));
    }

    #[test]
    fn build_profile_rejects_invalid_port_for_postgres_mysql() {
        let mut f = base_form();
        f.port = "not-a-port".into();
        assert!(matches!(f.build_profile(), Err(FormError::PortInvalid)));
    }

    #[test]
    fn build_profile_assembles_postgres_url_from_discrete_fields() {
        let f = base_form();
        let saved = f.build_profile().unwrap();
        assert_eq!(
            saved.profile,
            Connection::Postgres {
                url: "postgres://u:p@h:5432/db".into()
            }
        );
    }

    #[test]
    fn build_profile_allows_blank_port_user_password_database() {
        let mut f = base_form();
        f.port = "".into();
        f.user = "".into();
        f.password = "".into();
        f.database = "".into();
        let saved = f.build_profile().unwrap();
        assert_eq!(
            saved.profile,
            Connection::Postgres {
                url: "postgres://h/".into()
            }
        );
    }

    #[test]
    fn build_profile_requires_url_for_sqlserver() {
        let mut f = base_form();
        f.kind = BackendKind::Sqlserver;
        f.url = "  ".into();
        assert!(matches!(f.build_profile(), Err(FormError::UrlRequired)));
    }

    #[test]
    fn build_profile_requires_bigquery_project_id() {
        let mut f = base_form();
        f.kind = BackendKind::Bigquery;
        assert!(matches!(
            f.build_profile(),
            Err(FormError::ProjectIdRequired)
        ));
        f.project_id = "proj".into();
        let saved = f.build_profile().unwrap();
        assert_eq!(
            saved.profile,
            Connection::Bigquery {
                project_id: "proj".into(),
                location: None,
            }
        );
    }

    #[test]
    fn build_profile_requires_all_spanner_fields() {
        let mut f = base_form();
        f.kind = BackendKind::Spanner;
        // `base_form` pre-fills `database` for the Postgres/Mysql fields it
        // sets up by default — clear it so this test can walk the Spanner
        // validation order (project_id -> instance -> database) from empty.
        f.database = String::new();
        assert!(matches!(
            f.build_profile(),
            Err(FormError::ProjectIdRequired)
        ));
        f.project_id = "p".into();
        assert!(matches!(
            f.build_profile(),
            Err(FormError::InstanceRequired)
        ));
        f.instance = "i".into();
        assert!(matches!(
            f.build_profile(),
            Err(FormError::DatabaseRequired)
        ));
        f.database = "d".into();
        assert!(f.build_profile().is_ok());
    }

    #[test]
    fn build_profile_d1_requires_ids_and_leaves_an_empty_token_unsaved() {
        let mut f = base_form();
        f.kind = BackendKind::D1;
        f.database = String::new();
        assert!(matches!(
            f.build_profile(),
            Err(FormError::AccountIdRequired)
        ));
        f.account_id = "acct".into();
        assert!(matches!(
            f.build_profile(),
            Err(FormError::DatabaseRequired)
        ));
        f.database = "db-uuid".into();
        let saved = f.build_profile().expect("valid");
        assert_eq!(
            saved.profile,
            Connection::D1 {
                account_id: "acct".into(),
                database_id: "db-uuid".into(),
                api_token: None,
            }
        );
        f.api_token = " tok ".into();
        let saved = f.build_profile().expect("valid");
        let back = ConnForm::from_saved("edge", &saved);
        assert_eq!(back.kind, BackendKind::D1);
        assert_eq!(back.api_token, "tok");
        assert_eq!(back.database, "db-uuid");
    }

    #[test]
    fn build_named_requires_name() {
        let mut f = base_form();
        f.name = "  ".into();
        let store = conn::Store::new();
        assert!(matches!(
            f.build_named(&store),
            Err(FormError::NameRequired)
        ));
    }

    #[test]
    fn build_named_rejects_duplicate_name_when_adding() {
        let f = base_form();
        let mut store = conn::Store::new();
        store.insert(
            "wh".into(),
            Connection::Postgres {
                url: "postgres://x@y/z".into(),
            }
            .into(),
        );
        assert!(matches!(f.build_named(&store), Err(FormError::NameTaken)));
    }

    #[test]
    fn build_named_allows_keeping_the_same_name_when_editing() {
        let mut f = base_form();
        f.editing = Some("wh".into());
        let mut store = conn::Store::new();
        store.insert(
            "wh".into(),
            Connection::Postgres {
                url: "postgres://x@y/z".into(),
            }
            .into(),
        );
        assert!(f.build_named(&store).is_ok());
    }

    #[test]
    fn build_named_rejects_renaming_onto_another_existing_name() {
        let mut f = base_form();
        f.editing = Some("other".into());
        let mut store = conn::Store::new();
        store.insert(
            "wh".into(),
            Connection::Postgres {
                url: "postgres://x@y/z".into(),
            }
            .into(),
        );
        store.insert(
            "other".into(),
            Connection::Postgres {
                url: "postgres://x@y/z".into(),
            }
            .into(),
        );
        assert!(matches!(f.build_named(&store), Err(FormError::NameTaken)));
    }

    /// SSH hop count: 1..=3, enforced the same way `SshTunnelConfig::validate`
    /// enforces it server-side — the form additionally caps `FormAddHop` at 3
    /// (a UI-level guard) and always keeps at least 1 hop while enabled.
    #[test]
    fn build_profile_requires_at_least_one_hop_when_ssh_enabled() {
        let mut f = base_form();
        f.ssh_enabled = true;
        f.hops.clear();
        assert!(matches!(f.build_profile(), Err(FormError::SshNoHops)));
    }

    #[test]
    fn build_profile_validates_each_hop() {
        let mut f = base_form();
        f.ssh_enabled = true;
        f.hops = vec![HopForm::default()];
        // Missing host/user.
        assert!(matches!(
            f.build_profile(),
            Err(FormError::HopIncomplete(1))
        ));
        f.hops[0].host = "bastion".into();
        f.hops[0].user = "ada".into();
        // KeyFile auth with no path.
        assert!(matches!(
            f.build_profile(),
            Err(FormError::HopAuthIncomplete(1))
        ));
        f.hops[0].key_path = "/home/ada/.ssh/id_ed25519".into();
        assert!(f.build_profile().is_ok());
    }

    #[test]
    fn build_profile_rejects_invalid_port() {
        let mut f = base_form();
        f.ssh_enabled = true;
        f.hops = vec![HopForm {
            host: "bastion".into(),
            user: "ada".into(),
            port: "not-a-port".into(),
            key_path: "/k".into(),
            ..HopForm::default()
        }];
        assert!(matches!(
            f.build_profile(),
            Err(FormError::HopPortInvalid(1))
        ));
    }

    #[test]
    fn build_profile_defaults_blank_port_to_22() {
        let mut f = base_form();
        f.ssh_enabled = true;
        f.hops = vec![HopForm {
            host: "bastion".into(),
            user: "ada".into(),
            port: "".into(),
            key_path: "/k".into(),
            ..HopForm::default()
        }];
        let saved = f.build_profile().unwrap();
        assert_eq!(saved.ssh.unwrap().hops[0].port, 22);
    }

    #[test]
    fn build_profile_password_auth_requires_password() {
        let mut f = base_form();
        f.ssh_enabled = true;
        f.hops = vec![HopForm {
            host: "bastion".into(),
            user: "ada".into(),
            auth_kind: AuthKind::Password,
            ..HopForm::default()
        }];
        assert!(matches!(
            f.build_profile(),
            Err(FormError::HopAuthIncomplete(1))
        ));
        f.hops[0].password = "hunter2".into();
        assert!(f.build_profile().is_ok());
    }

    /// SSH doesn't apply to GCP backends (see `conn.rs::target_host_port`):
    /// even with `ssh_enabled` left on from a prior backend selection, a
    /// GCP-kind profile must come out with no `ssh` at all.
    #[test]
    fn build_profile_ignores_ssh_for_gcp_backends() {
        let mut f = base_form();
        f.kind = BackendKind::Bigquery;
        f.project_id = "proj".into();
        f.ssh_enabled = true;
        f.hops = vec![HopForm {
            host: "bastion".into(),
            user: "ada".into(),
            key_path: "/k".into(),
            ..HopForm::default()
        }];
        let saved = f.build_profile().unwrap();
        assert!(saved.ssh.is_none());
    }

    /// `from_saved` round-trips an existing saved connection's fields into
    /// the form well enough that re-building it without edits reproduces the
    /// same profile — the shape the Edit action depends on.
    /// The GUI form has no field for the schema binding, so the only way it
    /// can be preserved is by carrying it through — and the only thing that
    /// keeps it carried is this test. Losing it would silently unbind
    /// `drift` from its design the first time someone edited the connection
    /// in the app.
    #[test]
    fn editing_a_connection_preserves_its_schema_binding() {
        let saved = SavedConnection {
            profile: Connection::Postgres {
                url: "postgres://u:p@h:5432/db".into(),
            },
            group: None,
            ssh: None,
            sql_files: vec!["/queries/audit.sql".into()],
            schema_file: Some("/repo/schema.sql".into()),
        };
        let form = ConnForm::from_saved("wh", &saved);
        let rebuilt = form.build_profile().expect("form rebuilds");
        assert_eq!(
            rebuilt.schema_file.as_deref(),
            Some(std::path::Path::new("/repo/schema.sql"))
        );
        assert_eq!(rebuilt.sql_files, saved.sql_files);
    }

    #[test]
    fn from_saved_round_trips_a_tunneled_connection() {
        let saved = SavedConnection {
            profile: Connection::Postgres {
                url: "postgres://u:p@h:5432/db".into(),
            },
            group: Some("Production".into()),
            ssh: Some(SshTunnelConfig {
                hops: vec![SshHop {
                    host: "bastion".into(),
                    port: 2222,
                    user: "ada".into(),
                    auth: SshAuth::KeyFile {
                        path: "/home/ada/.ssh/id_ed25519".into(),
                        passphrase: Some("s3cret".into()),
                    },
                }],
            }),
            sql_files: vec![],
            schema_file: None,
        };
        let form = ConnForm::from_saved("wh", &saved);
        assert_eq!(form.editing.as_deref(), Some("wh"));
        assert_eq!(form.kind, BackendKind::Postgres);
        assert!(form.ssh_enabled);
        assert_eq!(form.hops.len(), 1);
        assert_eq!(form.hops[0].port, "2222");

        let mut store = conn::Store::new();
        store.insert("wh".into(), saved.clone());
        let (name, rebuilt) = form.build_named(&store).unwrap();
        assert_eq!(name, "wh");
        assert_eq!(rebuilt, saved);
    }

    /// Runs through what the UI does with a store on disk: the form saves, a
    /// name taken by now is refused, and removing leaves the rest.
    #[tokio::test]
    async fn edits_reach_the_disk_encrypted() {
        let _lock = ENV_LOCK.lock().await;
        let file = TempStore::with(&conn::Store::new());
        let s = crate::i18n::strings(crate::i18n::Lang::En);
        let mut c = Connections::default();
        let save = |editing: Option<&str>, name: &str| {
            let saved = base_form().build_profile().unwrap();
            let editing = editing.map(String::from);
            db_ops::save_connection(editing, name.into(), saved, "taken".into())
        };

        let result = save(None, "wh").await;
        assert!(result.is_ok());
        c.mode = Mode::Form(Box::new(base_form()));
        c.with_form(|f| f.saving = true);
        let (_, effect) = c.update(
            Message::FormSaved {
                name: "wh".into(),
                is_new: true,
                result,
            },
            s,
        );
        assert_eq!(effect, Effect::StoreChanged);
        assert!(matches!(c.mode, Mode::List));
        assert_eq!(c.store["wh"], base_form().build_profile().unwrap());
        assert_eq!(c.not_encrypted, None);
        let text = std::fs::read_to_string(&file.path).unwrap();
        assert!(text.contains("postgres://u:sealed.v1.envkey."), "{text}");

        assert!(save(None, "wh").await.unwrap_err().contains("taken"));
        assert_eq!(save(Some("wh"), "wh").await.unwrap().0.len(), 1);
        let renamed = save(Some("wh"), "other").await.unwrap().0;
        assert_eq!(renamed.into_keys().collect::<Vec<_>>(), ["other"]);
        assert!(db_ops::remove_connection("other".into())
            .await
            .unwrap()
            .0
            .is_empty());
    }

    /// A failed save leaves the form open with what was entered in it.
    #[test]
    fn a_failed_save_keeps_the_form() {
        let s = crate::i18n::strings(crate::i18n::Lang::En);
        let mut c = Connections {
            mode: Mode::Form(Box::new(base_form())),
            ..Connections::default()
        };
        let (_, effect) = c.update(Message::FormSave, s);
        assert_eq!(effect, Effect::None);
        assert!(c.working());
        let (_, effect) = c.update(
            Message::FormSaved {
                name: "wh".into(),
                is_new: true,
                result: Err("no store".into()),
            },
            s,
        );
        assert_eq!(effect, Effect::None);
        assert!(!c.working());
        assert!(c.status().1 && c.status().0.contains("no store"));
        assert!(matches!(&c.mode, Mode::Form(f) if f.password == "p"));
    }

    /// The form never shows a token in place of a password, and writes back
    /// what it was given unless something else was entered.
    #[tokio::test]
    async fn a_password_that_cannot_be_read_is_asked_for_again() {
        let _lock = ENV_LOCK.lock().await;
        let file = TempStore::with(&conn::Store::new());
        let token = |n: u8| format!("sealed.v1.envkey.{}{n}", "A".repeat(43));
        let text = format!(
            r#"
            [pg]
            type = "postgres"
            url = "postgres://u:{}@h:5432/db"
            [[pg.ssh.hops]]
            host = "b1"
            user = "ada"
            auth = {{ method = "password", password = "{}" }}
            [[pg.ssh.hops]]
            host = "b2"
            user = "ada"
            auth = {{ method = "keyfile", path = "/k", passphrase = "{}" }}
            [ms]
            type = "sqlserver"
            url = "Server=h;Password={};Database=d"
            [edge]
            type = "d1"
            account_id = "a"
            database_id = "d"
            api_token = "{}"
            "#,
            token(0),
            token(1),
            token(2),
            token(3),
            token(4),
        );
        std::fs::write(&file.path, text).unwrap();
        let (store, _) = db_ops::load_connections().await.unwrap();

        for (name, saved) in &store {
            let form = ConnForm::from_saved(name, saved);
            assert!(form.unreadable);
            let fields = [&form.url, &form.password, &form.api_token].into_iter();
            let hops = form.hops.iter().flat_map(|h| [&h.password, &h.passphrase]);
            assert!(!fields.chain(hops).any(|f| f.contains("sealed")), "{name}");
            assert_eq!(&form.build_profile().unwrap(), saved);
        }

        let mut form = ConnForm::from_saved("ms", &store["ms"]);
        assert_eq!(form.url, "Server=h;Password=********;Database=d");
        form.url = form.url.replace("Server=h", "Server=other");
        let Connection::Sqlserver { url } = form.build_profile().unwrap().profile else {
            panic!("another backend");
        };
        assert_eq!(
            url,
            format!("Server=other;Password={};Database=d", token(3))
        );

        let mut form = ConnForm::from_saved("pg", &store["pg"]);
        form.password = "new".into();
        let Connection::Postgres { url } = form.build_profile().unwrap().profile else {
            panic!("another backend");
        };
        assert_eq!(url, "postgres://u:new@h:5432/db");
    }
}
