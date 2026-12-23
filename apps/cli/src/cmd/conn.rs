//! `db-tabula conn` — Manage saved connection profiles (named backends you can
//! target with `-C/--connection`, stored in
//! ~/.config/db-tabula/connections.toml).

use std::path::PathBuf;

use clap::Subcommand;

use db_tabula::conn::{self, redact_secrets, SavedConnection};
use db_tabula::error::Error;
use db_tabula::ssh_tunnel::{SshAuth, SshHop, SshTunnelConfig};
use db_tabula::ui::Ui;
use db_tabula::Result;

use super::args::*;
use super::util::*;

/// Saved-connection management actions.
///
/// `Add` carries many more flags (SSH tunneling in particular) than the
/// other variants, which trips clippy's `large_enum_variant`; boxing it is
/// not viable here because `clap`'s derive macro does not support `Box<T>`
/// on `Subcommand`/`Args` fields (its type-inference for flags like
/// `Vec<PathBuf>` matches on the literal `Vec`/`Option` path segment). This
/// enum is parsed once per process invocation and immediately consumed, so
/// the extra stack space the lint warns about is not a real cost.
#[derive(Subcommand)]
#[allow(clippy::large_enum_variant)]
pub(crate) enum ConnAction {
    /// List saved connections (secrets redacted).
    List,
    /// Show one saved connection in detail (secrets redacted).
    Show {
        /// Connection name.
        name: String,
    },
    /// Add or replace a saved connection.
    Add {
        /// Connection name.
        name: String,
        /// Backend kind.
        #[arg(long = "type", value_enum)]
        kind: ConnType,
        /// Connection URL (postgres / mysql / sqlserver).
        #[arg(long)]
        url: Option<String>,
        /// Database file path, or `:memory:` (sqlite). SQLite is a local
        /// file, so it takes `--path` rather than `--url`.
        #[arg(long)]
        path: Option<PathBuf>,
        /// GCP project (bigquery / spanner).
        #[arg(long)]
        project_id: Option<String>,
        /// Spanner instance.
        #[arg(long)]
        instance: Option<String>,
        /// Spanner database name, or the D1 database ID (the UUID
        /// `wrangler d1 list` prints).
        #[arg(long)]
        database: Option<String>,
        /// Cloudflare account ID (d1).
        #[arg(long)]
        account_id: Option<String>,
        /// Cloudflare API token to save with the connection (d1). Optional
        /// and best left out: without it `$CLOUDFLARE_API_TOKEN` is read at
        /// connect time, which keeps the secret out of shell history.
        /// `connections.toml` holds it encrypted.
        #[arg(long)]
        api_token: Option<String>,
        /// BigQuery query location (optional).
        #[arg(long)]
        location: Option<String>,
        /// Free-form group label, e.g. "Production" or "Staging/US-East".
        #[arg(long)]
        group: Option<String>,
        /// A `.sql` file associated with this connection (e.g. a saved
        /// query). Repeatable.
        #[arg(long = "sql-file")]
        sql_file: Vec<PathBuf>,
        /// The schema design this database should match — the file
        /// `db-tabula drift -C <name>` compares the live schema against.
        #[arg(long)]
        schema_file: Option<PathBuf>,
        /// An SSH hop to tunnel through, as `user@host[:port]` (default port
        /// 22). Repeatable, in chain order, up to 3. Each hop needs exactly
        /// one auth flag: pass `--ssh-key`/`--ssh-password` once per
        /// `--ssh-hop`, in any order — the nth auth flag (by position among
        /// both flags combined) is paired with the nth `--ssh-hop`.
        #[arg(long = "ssh-hop")]
        ssh_hop: Vec<String>,
        /// Private key file for one SSH hop (see `--ssh-hop`).
        #[arg(long = "ssh-key")]
        ssh_key: Vec<PathBuf>,
        /// Passphrase for the nth `--ssh-key` (optional; only valid paired
        /// with `--ssh-key`, not `--ssh-password`).
        #[arg(long = "ssh-key-passphrase")]
        ssh_key_passphrase: Vec<String>,
        /// Password for one SSH hop (see `--ssh-hop`).
        #[arg(long = "ssh-password")]
        ssh_password: Vec<String>,
        /// Build the connection (through its SSH tunnel, if any) and verify
        /// connectivity before saving. On failure, abort without saving
        /// unless `--force` is also given.
        #[arg(long)]
        test: bool,
        /// With `--test`: save even if the connectivity test fails (the
        /// failure is printed as a warning, not an error).
        #[arg(long, requires = "test")]
        force: bool,
    },
    /// Remove a saved connection.
    Remove {
        /// Connection name.
        name: String,
    },
    /// Build a saved connection (through its SSH tunnel, if any) and verify
    /// connectivity. Prints the result and exits non-zero on failure.
    Test {
        /// Connection name.
        name: String,
    },
}

/// Handle the `conn` subcommand: list / show / add / remove / test saved
/// connections. `matches` is the top-level parsed [`clap::ArgMatches`] — only
/// `ConnAction::Add` needs it, to recover the exact command-line order of its
/// interleaved SSH hop/auth flags (see [`resolve_ssh_hops`]).
pub(crate) async fn run_conn(
    action: ConnAction,
    matches: &clap::ArgMatches,
    ui: &Ui,
) -> Result<()> {
    match action {
        ConnAction::List => {
            let store = conn::load()?;
            if store.is_empty() {
                ui.note(format!(
                    "no saved connections ({})",
                    conn::store_path()?.display()
                ));
            } else {
                // Names + redacted summaries are data → print plain.
                for (name, c) in &store {
                    println!("{name}\t{}", c.summary());
                }
            }
            Ok(())
        }
        ConnAction::Show { name } => {
            let saved = conn::get(&name)?;
            // Every line below is a redacted summary or a harmless path →
            // stdout, plain.
            println!("{}", saved.profile.summary());
            if let Some(group) = &saved.group {
                println!("group: {group}");
            }
            if let Some(ssh) = &saved.ssh {
                println!("ssh: {} hop(s)", ssh.hop_count());
                for (i, hop) in ssh.hops.iter().enumerate() {
                    let auth = match &hop.auth {
                        SshAuth::KeyFile { path, .. } => format!("keyfile {}", path.display()),
                        SshAuth::Password { .. } => "password ***".to_string(),
                    };
                    println!(
                        "  hop {}: {}@{}:{} ({auth})",
                        i + 1,
                        hop.user,
                        hop.host,
                        hop.port
                    );
                }
            }
            if !saved.sql_files.is_empty() {
                println!("sql_files:");
                for f in &saved.sql_files {
                    println!("  {}", f.display());
                }
            }
            if let Some(design) = &saved.schema_file {
                println!("schema_file: {}", design.display());
            }
            Ok(())
        }
        ConnAction::Add {
            name,
            kind,
            url,
            path,
            project_id,
            instance,
            database,
            account_id,
            api_token,
            location,
            group,
            sql_file,
            schema_file,
            test,
            force,
            ..
        } => {
            let sub = matches
                .subcommand_matches("conn")
                .and_then(|m| m.subcommand_matches("add"))
                .expect("`conn add` ArgMatches must exist while handling ConnAction::Add");
            let saved = build_saved_connection(
                kind,
                url,
                path,
                project_id,
                instance,
                database,
                D1Args {
                    account_id,
                    api_token,
                },
                location,
                group,
                sql_file,
                schema_file,
                sub,
            )?;

            if test {
                let auth = gcp_auth(saved.needs_gcp()).await?;
                match saved.test_connection(auth.as_ref()).await {
                    Ok(warning) => {
                        if let Some(w) = warning {
                            ui.warn(w);
                        }
                        ui.note("connection test passed");
                    }
                    Err(e) if force => {
                        ui.warn(format!(
                            "connection test failed (saving anyway, --force): {}",
                            redact_secrets(&e.to_string())
                        ));
                    }
                    Err(e) => {
                        return Err(Error::config(format!(
                            "connection test failed, not saved (pass --force to save anyway): {e}"
                        )));
                    }
                }
            }

            let mut store = conn::load()?;
            let replaced = store.insert(name.clone(), saved).is_some();
            conn::save(&store)?;
            ui.success(format!(
                "{} connection `{name}` in {}",
                if replaced { "updated" } else { "added" },
                conn::store_path()?.display()
            ));
            Ok(())
        }
        ConnAction::Remove { name } => {
            let mut store = conn::load()?;
            if store.remove(&name).is_none() {
                return Err(Error::config(format!("no saved connection `{name}`")));
            }
            conn::save(&store)?;
            ui.success(format!("removed connection `{name}`"));
            Ok(())
        }
        ConnAction::Test { name } => {
            let saved = conn::get(&name)?;
            let auth = gcp_auth(saved.needs_gcp()).await?;
            let warning = saved.test_connection(auth.as_ref()).await?;
            if let Some(w) = &warning {
                ui.warn(w);
            }
            ui.success(format!("✓ connected: {name}"));
            Ok(())
        }
    }
}

/// Assemble a [`SavedConnection`] from `conn add` arguments: the backend
/// profile (see [`build_connection`]), plus `group`/`sql_files`/SSH tunnel
/// config. `sub` is `conn add`'s raw [`clap::ArgMatches`] — needed only to
/// resolve the interleaved SSH flags, see [`resolve_ssh_hops`].
#[allow(clippy::too_many_arguments)]
pub(crate) fn build_saved_connection(
    kind: ConnType,
    url: Option<String>,
    path: Option<PathBuf>,
    project_id: Option<String>,
    instance: Option<String>,
    database: Option<String>,
    d1: D1Args,
    location: Option<String>,
    group: Option<String>,
    sql_files: Vec<PathBuf>,
    schema_file: Option<PathBuf>,
    sub: &clap::ArgMatches,
) -> Result<SavedConnection> {
    let profile = build_connection(
        kind, url, path, project_id, instance, database, d1, location,
    )?;
    let hops = resolve_ssh_hops(sub)?;
    let ssh = if hops.is_empty() {
        None
    } else {
        if !profile.supports_ssh_tunnel() {
            return Err(Error::config(
                "SSH tunneling is not applicable to bigquery/spanner/sqlite/d1 connections",
            ));
        }
        let cfg = SshTunnelConfig { hops };
        cfg.validate()?;
        Some(cfg)
    };
    Ok(SavedConnection {
        profile,
        group,
        ssh,
        sql_files,
        schema_file,
    })
}

/// Resolve `conn add`'s `--ssh-hop`/`--ssh-key`/`--ssh-password`/
/// `--ssh-key-passphrase` flags into a validated `Vec<SshHop>`, honoring the
/// exact command-line order: the nth `--ssh-hop` pairs with the nth auth
/// flag by position *among `--ssh-key` and `--ssh-password` combined* (they
/// are two independently-repeatable flags — this is the only way to support
/// a chain that mixes key- and password-authenticated hops unambiguously).
/// `--ssh-key-passphrase` pairs with `--ssh-key` the same way, but only
/// among `--ssh-key` occurrences (a password hop has no passphrase).
///
/// Returns an empty `Vec` when no `--ssh-hop` was given at all (meaning: no
/// SSH tunnel for this connection).
pub(crate) fn resolve_ssh_hops(sub: &clap::ArgMatches) -> Result<Vec<SshHop>> {
    let hop_specs: Vec<(usize, &String)> = sub
        .indices_of("ssh_hop")
        .into_iter()
        .flatten()
        .zip(sub.get_many::<String>("ssh_hop").into_iter().flatten())
        .collect();
    if hop_specs.is_empty() {
        return Ok(Vec::new());
    }
    if hop_specs.len() > 3 {
        return Err(Error::config(format!(
            "SSH tunnel supports at most 3 hops, got {}",
            hop_specs.len()
        )));
    }

    enum AuthEvent<'a> {
        Key(&'a PathBuf),
        Password(&'a String),
    }
    let mut auth_events: Vec<(usize, AuthEvent)> = sub
        .indices_of("ssh_key")
        .into_iter()
        .flatten()
        .zip(sub.get_many::<PathBuf>("ssh_key").into_iter().flatten())
        .map(|(idx, v)| (idx, AuthEvent::Key(v)))
        .collect();
    auth_events.extend(
        sub.indices_of("ssh_password")
            .into_iter()
            .flatten()
            .zip(sub.get_many::<String>("ssh_password").into_iter().flatten())
            .map(|(idx, v)| (idx, AuthEvent::Password(v))),
    );
    auth_events.sort_by_key(|(idx, _)| *idx);

    if auth_events.len() != hop_specs.len() {
        return Err(Error::config(format!(
            "each `--ssh-hop` needs exactly one of `--ssh-key`/`--ssh-password`: got {} hop(s) \
             but {} auth flag(s)",
            hop_specs.len(),
            auth_events.len()
        )));
    }

    let passphrases: Vec<&String> = sub
        .get_many::<String>("ssh_key_passphrase")
        .into_iter()
        .flatten()
        .collect();

    let mut key_position = 0usize;
    let mut hops = Vec::with_capacity(hop_specs.len());
    for ((_, spec), (_, auth)) in hop_specs.iter().zip(auth_events.iter()) {
        let (user, host, port) = parse_ssh_hop_spec(spec)?;
        let auth = match auth {
            AuthEvent::Key(path) => {
                let passphrase = passphrases.get(key_position).map(|s| (*s).clone());
                key_position += 1;
                SshAuth::KeyFile {
                    path: (*path).clone(),
                    passphrase,
                }
            }
            AuthEvent::Password(password) => SshAuth::Password {
                password: (*password).clone(),
            },
        };
        hops.push(SshHop {
            host,
            port,
            user,
            auth,
        });
    }
    Ok(hops)
}

/// Parse `--ssh-hop`'s `user@host[:port]` value, defaulting to port 22.
pub(crate) fn parse_ssh_hop_spec(spec: &str) -> Result<(String, String, u16)> {
    let (user, host_port) = spec.split_once('@').ok_or_else(|| {
        Error::config(format!(
            "invalid `--ssh-hop` value `{spec}` (expected `user@host[:port]`)"
        ))
    })?;
    if user.is_empty() {
        return Err(Error::config(format!(
            "invalid `--ssh-hop` value `{spec}`: empty user"
        )));
    }
    let (host, port) = match host_port.rsplit_once(':') {
        Some((h, p)) if !h.is_empty() => {
            let port: u16 = p.parse().map_err(|_| {
                Error::config(format!("invalid port in `--ssh-hop` value `{spec}`"))
            })?;
            (h.to_string(), port)
        }
        _ => (host_port.to_string(), 22),
    };
    if host.is_empty() {
        return Err(Error::config(format!(
            "invalid `--ssh-hop` value `{spec}`: empty host"
        )));
    }
    Ok((user.to_string(), host, port))
}
