//! Where db-tabula keeps its per-user files.
//!
//! One resolver, used by everything that persists state — the saved-connection
//! store ([`crate::conn`]), the query history ([`crate::history`]), the REPL's
//! readline history, and the desktop GUI's `gui.toml`. They previously each
//! carried their own copy of the lookup, which drifted: every copy resolved
//! `$XDG_CONFIG_HOME`, else `$HOME/.config`, and **`HOME` is not set on
//! Windows**, so all four silently resolved to nothing there. Saved
//! connections, query history, and GUI preferences were therefore discarded on
//! every exit on Windows — the platform we are now shipping to the Microsoft
//! Store.
//!
//! Resolution order:
//!
//! 1. `$DB_TABULA_CONFIG_DIR` — an explicit override, used by tests, portable
//!    installs, and anyone who wants the Store build and the downloaded build
//!    to share one config (they do not by default; see `PACKAGING.md`).
//! 2. `$XDG_CONFIG_HOME` — honored on *every* platform, not just Linux, since
//!    that is the existing behavior and users who set it mean it.
//! 3. The platform default:
//!    - Windows: `%APPDATA%` (`…\Roaming`), the per-user roaming store.
//!    - everywhere else, macOS included: `$HOME/.config`.
//!
//! macOS deliberately keeps `~/.config` rather than moving to
//! `~/Library/Application Support`. This directory is shared with the
//! `db-tabula` **CLI**, and a CLI that hides its config inside `~/Library` is
//! the wrong shape for the people who use it; the GUI follows the CLI here
//! rather than the reverse. A sandboxed Mac App Store build gets a redirected
//! `HOME` anyway, so it lands inside the app container either way.
//!
//! Every path is *resolved*, never created — callers create the parent
//! directory when they actually write.

use std::path::PathBuf;

/// The directory holding db-tabula's per-user files, or `None` when the
/// platform gives us nothing to anchor to (no `HOME`, no `%APPDATA%`).
///
/// Callers that can degrade gracefully treat `None` as "this feature is
/// session-only"; callers that cannot should report it with
/// [`config_dir_hint`] so the user learns which variable to set.
pub fn config_dir() -> Option<PathBuf> {
    if let Some(dir) = non_empty("DB_TABULA_CONFIG_DIR") {
        return Some(PathBuf::from(dir));
    }
    if let Some(dir) = non_empty("XDG_CONFIG_HOME") {
        return Some(PathBuf::from(dir).join("db-tabula"));
    }
    platform_base().map(|base| base.join("db-tabula"))
}

/// The full path of a file inside [`config_dir`], e.g.
/// `config_file("connections.toml")`.
pub fn config_file(name: &str) -> Option<PathBuf> {
    config_dir().map(|dir| dir.join(name))
}

/// The message to show when [`config_dir`] resolves to nothing, naming the
/// variable that would fix it on *this* platform rather than listing all of
/// them.
pub fn config_dir_hint() -> &'static str {
    if cfg!(windows) {
        "cannot locate config dir: set APPDATA or DB_TABULA_CONFIG_DIR"
    } else {
        "cannot locate config dir: set HOME or DB_TABULA_CONFIG_DIR"
    }
}

/// The per-platform parent of the `db-tabula` directory.
fn platform_base() -> Option<PathBuf> {
    if cfg!(windows) {
        // %APPDATA% is always set for an interactive Windows user, and is the
        // roaming per-user store an MSIX package's writes are virtualized
        // into. `USERPROFILE\.config` would be a dotfile in a directory
        // Explorer shows, which is not the Windows convention.
        non_empty("APPDATA").map(PathBuf::from)
    } else {
        non_empty("HOME").map(|home| PathBuf::from(home).join(".config"))
    }
}

/// Read an environment variable, treating "set but empty" as unset — an empty
/// `XDG_CONFIG_HOME` would otherwise resolve to a relative `db-tabula` path in
/// the process's working directory.
fn non_empty(key: &str) -> Option<String> {
    std::env::var(key).ok().filter(|v| !v.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// Environment variables are process-global, so these tests must not run
    /// concurrently with each other.
    static ENV_LOCK: Mutex<()> = Mutex::new(());

    /// Run `f` with exactly `vars` set (and every other variable this module
    /// reads cleared), restoring the previous environment afterwards.
    fn with_env<T>(vars: &[(&str, &str)], f: impl FnOnce() -> T) -> T {
        let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        const KEYS: [&str; 4] = ["DB_TABULA_CONFIG_DIR", "XDG_CONFIG_HOME", "HOME", "APPDATA"];
        let saved: Vec<(&str, Option<String>)> =
            KEYS.iter().map(|k| (*k, std::env::var(k).ok())).collect();
        for key in KEYS {
            std::env::remove_var(key);
        }
        for (key, value) in vars {
            std::env::set_var(key, value);
        }
        let out = f();
        for (key, value) in saved {
            match value {
                Some(v) => std::env::set_var(key, v),
                None => std::env::remove_var(key),
            }
        }
        out
    }

    /// The override wins outright, and — unlike the other two sources — is
    /// used verbatim: it *is* the db-tabula directory, not its parent. That is
    /// what lets two installs be pointed at one shared config.
    #[test]
    fn explicit_override_wins_and_is_used_verbatim() {
        let dir = with_env(
            &[
                ("DB_TABULA_CONFIG_DIR", "/tmp/override"),
                ("XDG_CONFIG_HOME", "/tmp/xdg"),
                ("HOME", "/home/me"),
                ("APPDATA", r"C:\Users\me\AppData\Roaming"),
            ],
            config_dir,
        );
        assert_eq!(dir, Some(PathBuf::from("/tmp/override")));
    }

    #[test]
    fn xdg_config_home_is_honored_on_every_platform() {
        let dir = with_env(
            &[("XDG_CONFIG_HOME", "/tmp/xdg"), ("HOME", "/home/me")],
            || config_file("connections.toml"),
        );
        assert_eq!(
            dir,
            Some(PathBuf::from("/tmp/xdg/db-tabula/connections.toml"))
        );
    }

    /// An exported-but-empty variable must not be mistaken for a real value —
    /// it would otherwise anchor the config to a *relative* path under
    /// whatever directory the process happens to be running in.
    #[test]
    fn an_empty_variable_falls_through_to_the_next_source() {
        let dir = with_env(
            &[
                ("DB_TABULA_CONFIG_DIR", ""),
                ("XDG_CONFIG_HOME", ""),
                ("HOME", "/home/me"),
                ("APPDATA", r"C:\Users\me\AppData\Roaming"),
            ],
            config_dir,
        );
        let expected = if cfg!(windows) {
            PathBuf::from(r"C:\Users\me\AppData\Roaming").join("db-tabula")
        } else {
            PathBuf::from("/home/me/.config/db-tabula")
        };
        assert_eq!(dir, Some(expected));
    }

    /// The regression this module exists for: on Windows the platform default
    /// must come from `%APPDATA%`, and must *not* require `HOME`.
    #[test]
    fn the_platform_default_needs_only_that_platforms_variable() {
        let (present, absent) = if cfg!(windows) {
            (("APPDATA", r"C:\Users\me\AppData\Roaming"), "HOME")
        } else {
            (("HOME", "/home/me"), "APPDATA")
        };
        let dir = with_env(&[present], config_dir);
        assert!(
            dir.is_some(),
            "{} alone must resolve a config dir (without {absent})",
            present.0
        );
    }

    /// With nothing to anchor to there is no path — and the hint names the
    /// variable that would fix it on this platform, not a list to guess from.
    #[test]
    fn no_anchor_yields_no_path_and_a_platform_specific_hint() {
        assert_eq!(with_env(&[], config_dir), None);
        let hint = config_dir_hint();
        assert!(hint.contains("DB_TABULA_CONFIG_DIR"));
        assert!(hint.contains(if cfg!(windows) { "APPDATA" } else { "HOME" }));
    }
}
