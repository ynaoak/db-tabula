//! SSH multi-hop port forwarding for [`crate::conn::SavedConnection`].
//!
//! [`open_tunnel`] chains 1–3 SSH hops (each hop's session tunnels through
//! the previous hop's `direct-tcpip` channel to reach the next hop's SSH
//! port) and opens a local `127.0.0.1:<ephemeral>` listener. Every local
//! connection accepted on that listener gets a **fresh** `direct-tcpip`
//! channel to the final target — the same per-connection-channel model
//! `ssh -L` uses, so a connection pool that opens several sockets against
//! the local port (as `sqlx`/`tiberius` do) works correctly. A single SSH
//! channel cannot multiplex more than one raw byte stream.
//!
//! Built on [`russh`] (pure-Rust, tokio-based) rather than a libssh2 binding,
//! so the desktop app stays free of a system SSH dependency. As of 0.62,
//! `russh` folds what used to be the separate `russh-keys` crate into
//! `russh::keys` (re-exporting `ssh_key` and shipping a `known_hosts`
//! module), which this module uses directly for host-key verification below.
//!
//! # Host key verification (TOFU)
//!
//! [`HostKeyChecker`] checks the server's presented host key against
//! `~/.ssh/known_hosts` via `russh::keys::known_hosts`:
//!
//! - **Recorded and matches** → silently accepted.
//! - **No entry for this host** (or no entry using the algorithm the server
//!   just presented) → *accepted on trust-on-first-use*, but a warning
//!   string is recorded (see [`TunnelHandle::warning`]) so a caller can
//!   surface "host key not verified" rather than silently pretending it was
//!   checked. A tunnel to a database bastion the user has never connected to
//!   before must not require pre-seeding `known_hosts`, so this cannot be a
//!   hard failure — but it must never be silent, either.
//! - **Recorded under the same algorithm but different** → **hard error**,
//!   never downgraded to a warning. A host key that changed for an
//!   already-known host is the actual signal a known_hosts check exists to
//!   catch (MITM, or a server re-key the operator should explicitly
//!   acknowledge by removing the stale entry) — TOFU only ever applies to
//!   the *first* connection.

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use russh::client::{self, Handle};
use russh::keys::{self, ssh_key, PrivateKeyWithHashAlg};
use serde::{Deserialize, Serialize};
use tokio::net::{TcpListener, TcpStream};

use crate::error::{Error, Result};

/// Default SSH port, used when a [`SshHop`] omits `port`.
fn default_ssh_port() -> u16 {
    22
}

/// One hop in an SSH tunnel chain.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct SshHop {
    pub host: String,
    #[serde(default = "default_ssh_port")]
    pub port: u16,
    pub user: String,
    pub auth: SshAuth,
}

/// How to authenticate one [`SshHop`].
#[derive(Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(tag = "method", rename_all = "lowercase")]
pub enum SshAuth {
    KeyFile {
        path: PathBuf,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        passphrase: Option<String>,
    },
    Password {
        password: String,
    },
}

/// Leaves the passphrase and the password out.
impl std::fmt::Debug for SshAuth {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SshAuth::KeyFile { path, .. } => write!(f, "KeyFile({})", path.display()),
            SshAuth::Password { .. } => f.write_str("Password(***)"),
        }
    }
}

/// A saved connection's SSH tunnel configuration: 1–3 hops, in chain order
/// (`hops[0]` is dialed directly; each subsequent hop is reached through the
/// previous one).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct SshTunnelConfig {
    pub hops: Vec<SshHop>,
}

impl SshTunnelConfig {
    /// Validate the hop chain: 1–3 hops, inclusive. Called on load and save
    /// so a corrupt/hand-edited `connections.toml` fails fast with a clear
    /// message rather than at connect time.
    pub fn validate(&self) -> Result<()> {
        match self.hops.len() {
            0 => Err(Error::config(
                "SSH tunnel config must have at least 1 hop (omit `ssh` entirely for no tunnel)",
            )),
            1..=3 => Ok(()),
            n => Err(Error::config(format!(
                "SSH tunnel supports at most 3 hops, got {n}"
            ))),
        }
    }

    /// Number of hops, for redacted display (`conn list`/`conn show`).
    pub fn hop_count(&self) -> usize {
        self.hops.len()
    }
}

/// A live SSH tunnel: a local TCP listener that proxies to the final target
/// through the (possibly nested) hop chain.
///
/// The tunnel — and every hop's SSH session — stays alive for exactly as
/// long as this value is held. Dropping it aborts the background accept
/// loop, which in turn drops the hop sessions, closing every channel.
pub struct TunnelHandle {
    /// Where to connect instead of the real target
    /// (`127.0.0.1:<local_addr.port()>`).
    pub local_addr: SocketAddr,
    /// Set when a hop's host key was accepted on trust-on-first-use rather
    /// than verified against `known_hosts` (see the module docs). `None`
    /// means every hop's key was found and matched in `known_hosts`.
    pub warning: Option<String>,
    /// Background accept-loop task; aborted on drop.
    task: tokio::task::JoinHandle<()>,
    /// Keeps the (possibly chained) SSH session(s) alive for as long as this
    /// handle is held — the accept-loop task holds its own clone too, but
    /// this one keeps the session alive even if the caller never accepts a
    /// connection.
    _session: Arc<Handle<HostKeyChecker>>,
}

impl Drop for TunnelHandle {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Open a tunnel through `hops` (1–3, chain order) to `target_host:target_port`.
///
/// Returns once the local listener is bound; see [`TunnelHandle`] for the
/// tunnel's lifetime and [`HostKeyChecker`] (module docs) for the host-key
/// verification posture.
pub async fn open_tunnel(
    hops: &[SshHop],
    target_host: &str,
    target_port: u16,
) -> Result<TunnelHandle> {
    if hops.is_empty() {
        return Err(Error::config(
            "SSH tunnel requires at least 1 hop (omit `ssh` entirely for no tunnel)",
        ));
    }
    if hops.len() > 3 {
        return Err(Error::config(format!(
            "SSH tunnel supports at most 3 hops, got {}",
            hops.len()
        )));
    }

    let warning = Arc::new(Mutex::new(None));
    let known_hosts_path = default_known_hosts_path()?;

    let first = &hops[0];
    let tcp = TcpStream::connect((first.host.as_str(), first.port))
        .await
        .map_err(|e| {
            Error::config(format!(
                "connecting to SSH hop {}:{}: {e}",
                first.host, first.port
            ))
        })?;
    let mut session = connect_hop(first, tcp, &known_hosts_path, &warning).await?;

    for hop in &hops[1..] {
        let channel = session
            .channel_open_direct_tcpip(hop.host.clone(), hop.port as u32, "127.0.0.1", 0)
            .await
            .map_err(|e| {
                Error::config(format!(
                    "opening tunnel to next SSH hop {}:{}: {e}",
                    hop.host, hop.port
                ))
            })?;
        session = connect_hop(hop, channel.into_stream(), &known_hosts_path, &warning).await?;
    }

    let session = Arc::new(session);
    let listener = TcpListener::bind(("127.0.0.1", 0))
        .await
        .map_err(|e| Error::config(format!("binding local tunnel listener: {e}")))?;
    let local_addr = listener
        .local_addr()
        .map_err(|e| Error::config(format!("reading local tunnel listener address: {e}")))?;

    let accept_session = session.clone();
    let target_host_owned = target_host.to_string();
    let task = tokio::spawn(async move {
        loop {
            let (socket, _peer) = match listener.accept().await {
                Ok(pair) => pair,
                Err(_) => break,
            };
            let session = accept_session.clone();
            let target_host = target_host_owned.clone();
            tokio::spawn(async move {
                proxy_one_connection(&session, socket, &target_host, target_port).await;
            });
        }
    });

    let warning = warning
        .lock()
        .expect("tunnel warning mutex poisoned")
        .clone();
    Ok(TunnelHandle {
        local_addr,
        warning,
        task,
        _session: session,
    })
}

/// Proxy one accepted local connection through a fresh `direct-tcpip`
/// channel to the target. Errors here are not fatal to the tunnel as a
/// whole — only this one connection — so they are swallowed; the failure is
/// visible to the caller as a reset/dropped local socket, same as any other
/// proxy-layer failure would be.
async fn proxy_one_connection(
    session: &Handle<HostKeyChecker>,
    mut socket: TcpStream,
    target_host: &str,
    target_port: u16,
) {
    let Ok(channel) = session
        .channel_open_direct_tcpip(target_host, target_port as u32, "127.0.0.1", 0)
        .await
    else {
        return;
    };
    let mut stream = channel.into_stream();
    let _ = tokio::io::copy_bidirectional(&mut socket, &mut stream).await;
}

/// Connect and authenticate one hop over an already-open transport `stream`
/// (a raw `TcpStream` for the first hop, or the previous hop's
/// `direct-tcpip` channel — converted to a stream — for subsequent hops).
async fn connect_hop<S>(
    hop: &SshHop,
    stream: S,
    known_hosts_path: &Path,
    warning: &Arc<Mutex<Option<String>>>,
) -> Result<Handle<HostKeyChecker>>
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
{
    let config = Arc::new(client::Config::default());
    let handler = HostKeyChecker {
        host: hop.host.clone(),
        port: hop.port,
        known_hosts_path: known_hosts_path.to_path_buf(),
        warning: warning.clone(),
    };
    let mut session = client::connect_stream(config, stream, handler).await?;

    let auth_result = match &hop.auth {
        SshAuth::KeyFile { path, passphrase } => {
            let key = keys::load_secret_key(path, passphrase.as_deref()).map_err(|e| {
                Error::config(format!(
                    "loading SSH key {} for {}@{}: {e}",
                    path.display(),
                    hop.user,
                    hop.host
                ))
            })?;
            let hash_alg = session.best_supported_rsa_hash().await?.flatten();
            session
                .authenticate_publickey(
                    hop.user.clone(),
                    PrivateKeyWithHashAlg::new(Arc::new(key), hash_alg),
                )
                .await?
        }
        SshAuth::Password { password } => {
            session
                .authenticate_password(hop.user.clone(), password.clone())
                .await?
        }
    };
    if !auth_result.success() {
        return Err(Error::config(format!(
            "SSH authentication failed for {}@{}:{}",
            hop.user, hop.host, hop.port
        )));
    }
    Ok(session)
}

/// `~/.ssh/known_hosts`.
fn default_known_hosts_path() -> Result<PathBuf> {
    let home = std::env::var("HOME")
        .map_err(|_| Error::config("cannot locate known_hosts: HOME is not set"))?;
    Ok(PathBuf::from(home).join(".ssh").join("known_hosts"))
}

/// Outcome of checking a presented host key against a known_hosts file: both
/// variants mean "proceed" (the hard-failure case, a *mismatched* recorded
/// key, is a [`Result::Err`] — see [`check_host_key`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HostKeyStatus {
    /// Recorded under the presented algorithm, and matches.
    Verified,
    /// No known_hosts entry for this host, or none under the presented
    /// algorithm — trust-on-first-use.
    Unverified,
}

/// Check `key` (presented by `host:port`) against the known_hosts file at
/// `path`, using `russh::keys::known_hosts`'s parser.
///
/// A pure function (no I/O beyond reading `path`) so it is directly
/// unit-testable without a live SSH handshake — see the module's `#[cfg(test)]`.
fn check_host_key(
    host: &str,
    port: u16,
    key: &ssh_key::PublicKey,
    path: &Path,
) -> Result<HostKeyStatus> {
    let recorded_keys = keys::known_hosts::known_host_keys_path(host, port, path)
        .map_err(|e| Error::config(format!("reading known_hosts: {e}")))?;
    for (_line, recorded) in &recorded_keys {
        if recorded.algorithm() == key.algorithm() {
            return if recorded == key {
                Ok(HostKeyStatus::Verified)
            } else {
                Err(Error::config(format!(
                    "host key verification FAILED for {host}:{port} — the presented key does not \
                     match the key already recorded in known_hosts (possible man-in-the-middle \
                     attack, or the server was legitimately re-keyed — if the latter, remove the \
                     stale known_hosts entry to proceed)"
                )))
            };
        }
    }
    Ok(HostKeyStatus::Unverified)
}

/// A `russh` client handler whose only job is host-key verification (see the
/// module docs) — it accepts every other server-initiated event with the
/// trait's harmless defaults (auth banners ignored, forwarded-channel
/// requests rejected, etc.), since a tunnel client only ever originates
/// `direct-tcpip` channels itself.
struct HostKeyChecker {
    host: String,
    port: u16,
    known_hosts_path: PathBuf,
    /// Set (never cleared) when this hop's key was accepted on
    /// trust-on-first-use. Shared across every hop in the chain so
    /// [`open_tunnel`] can report "at least one hop was unverified" as a
    /// single warning.
    warning: Arc<Mutex<Option<String>>>,
}

impl client::Handler for HostKeyChecker {
    type Error = Error;

    async fn check_server_key(&mut self, server_public_key: &ssh_key::PublicKey) -> Result<bool> {
        match check_host_key(
            &self.host,
            self.port,
            server_public_key,
            &self.known_hosts_path,
        )? {
            HostKeyStatus::Verified => Ok(true),
            HostKeyStatus::Unverified => {
                let mut w = self.warning.lock().expect("tunnel warning mutex poisoned");
                if w.is_none() {
                    *w = Some(format!(
                        "host key not verified (TOFU): {}:{} has no matching entry in \
                         ~/.ssh/known_hosts — connection accepted without verification",
                        self.host, self.port
                    ));
                }
                Ok(true)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write as _;
    use std::sync::atomic::{AtomicU64, Ordering};

    /// A fixed-byte-pattern ed25519 public key, for synthesizing known_hosts
    /// entries and "presented" keys in the tests below. These are not
    /// generated from a real private key (no RNG involved — the point isn't
    /// on-curve) — [`check_host_key`] only ever compares key bytes, it never
    /// does signature math, so an arbitrary 32-byte "key" round-trips through
    /// encode/parse/compare exactly like a real one would.
    fn test_public_key(seed: u8) -> ssh_key::PublicKey {
        let data = ssh_key::public::KeyData::Ed25519(ssh_key::public::Ed25519PublicKey([seed; 32]));
        ssh_key::PublicKey::new(data, "")
    }

    fn known_hosts_line(host: &str, key: &ssh_key::PublicKey) -> String {
        format!(
            "{host} {}",
            key.to_openssh().expect("encode test public key")
        )
    }

    /// A tiny process-unique counter so parallel tests don't collide on the
    /// same temp file name.
    fn next_id() -> u64 {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        NEXT.fetch_add(1, Ordering::Relaxed)
    }

    /// Minimal scoped-tempfile helper (avoids adding a `tempfile` dev-dep for
    /// one small test file).
    struct TempKnownHosts {
        path: PathBuf,
    }

    impl TempKnownHosts {
        fn new(lines: &[String]) -> Self {
            let path = std::env::temp_dir().join(format!(
                "db-tabula-known-hosts-test-{}-{:?}-{}",
                std::process::id(),
                std::thread::current().id(),
                next_id(),
            ));
            let mut f = std::fs::File::create(&path).expect("create temp known_hosts");
            f.write_all(lines.join("\n").as_bytes())
                .expect("write temp known_hosts");
            Self { path }
        }
    }

    impl Drop for TempKnownHosts {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.path);
        }
    }

    #[test]
    fn verified_when_key_matches_recorded_entry() {
        let key = test_public_key(1);
        let kh = TempKnownHosts::new(&[known_hosts_line("example.com", &key)]);
        let status = check_host_key("example.com", 22, &key, &kh.path).unwrap();
        assert_eq!(status, HostKeyStatus::Verified);
    }

    #[test]
    fn unverified_when_host_absent() {
        let key = test_public_key(1);
        let kh = TempKnownHosts::new(&[known_hosts_line("other-host.example", &key)]);
        let status = check_host_key("example.com", 22, &key, &kh.path).unwrap();
        assert_eq!(status, HostKeyStatus::Unverified);
    }

    #[test]
    fn unverified_when_known_hosts_file_is_missing() {
        let missing = std::env::temp_dir().join("db-tabula-known-hosts-does-not-exist");
        let key = test_public_key(1);
        let status = check_host_key("example.com", 22, &key, &missing).unwrap();
        assert_eq!(status, HostKeyStatus::Unverified);
    }

    #[test]
    fn hard_error_when_recorded_key_does_not_match() {
        let recorded = test_public_key(1);
        let presented = test_public_key(2);
        let kh = TempKnownHosts::new(&[known_hosts_line("example.com", &recorded)]);
        let err = check_host_key("example.com", 22, &presented, &kh.path).unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("FAILED"), "message was: {msg}");
        assert!(msg.contains("example.com"));
    }

    #[test]
    fn tolerates_a_malformed_line_for_an_unrelated_host() {
        let key = test_public_key(1);
        let kh = TempKnownHosts::new(&[
            "# a comment".to_string(),
            "not-even-close-to-a-valid-line".to_string(),
            "garbage-host not-a-real-key-type not-base64-either".to_string(),
            known_hosts_line("example.com", &key),
        ]);
        let status = check_host_key("example.com", 22, &key, &kh.path).unwrap();
        assert_eq!(status, HostKeyStatus::Verified);
    }

    #[test]
    fn non_default_port_is_bracketed_in_the_lookup_key() {
        // known_hosts records non-22 ports as `[host]:port`; verify the
        // underlying lookup (russh::keys::known_hosts) round-trips that, so
        // our port-aware calls actually match.
        let key = test_public_key(1);
        let kh = TempKnownHosts::new(&[known_hosts_line("[example.com]:2222", &key)]);
        let status = check_host_key("example.com", 2222, &key, &kh.path).unwrap();
        assert_eq!(status, HostKeyStatus::Verified);
        // ...and does NOT match the default-port lookup for the same host.
        let status_default = check_host_key("example.com", 22, &key, &kh.path).unwrap();
        assert_eq!(status_default, HostKeyStatus::Unverified);
    }

    #[test]
    fn ssh_tunnel_config_validates_hop_count() {
        let hop = || SshHop {
            host: "h".into(),
            port: 22,
            user: "u".into(),
            auth: SshAuth::Password {
                password: "p".into(),
            },
        };
        assert!(SshTunnelConfig { hops: vec![] }.validate().is_err());
        assert!(SshTunnelConfig { hops: vec![hop()] }.validate().is_ok());
        assert!(SshTunnelConfig {
            hops: vec![hop(), hop()]
        }
        .validate()
        .is_ok());
        assert!(SshTunnelConfig {
            hops: vec![hop(), hop(), hop()]
        }
        .validate()
        .is_ok());
        assert!(SshTunnelConfig {
            hops: vec![hop(), hop(), hop(), hop()]
        }
        .validate()
        .is_err());
    }

    #[test]
    fn ssh_hop_defaults_port_to_22() {
        let toml = r#"
            host = "h"
            user = "u"
            auth = { method = "password", password = "p" }
        "#;
        let hop: SshHop = toml::from_str(toml).unwrap();
        assert_eq!(hop.port, 22);
    }

    #[test]
    fn ssh_tunnel_config_round_trips_through_toml() {
        let cfg = SshTunnelConfig {
            hops: vec![
                SshHop {
                    host: "bastion".into(),
                    port: 22,
                    user: "alice".into(),
                    auth: SshAuth::KeyFile {
                        path: "/home/alice/.ssh/id_ed25519".into(),
                        passphrase: Some("s3cret".into()),
                    },
                },
                SshHop {
                    host: "internal-db".into(),
                    port: 2222,
                    user: "bob".into(),
                    auth: SshAuth::Password {
                        password: "hunter2".into(),
                    },
                },
            ],
        };
        let text = toml::to_string_pretty(&cfg).unwrap();
        let back: SshTunnelConfig = toml::from_str(&text).unwrap();
        assert_eq!(cfg, back);
    }
}
