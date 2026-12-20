//! Persisted query history (DataGrip-style), shared by the desktop GUI's
//! History panel and the CLI's `query` / `history` subcommands.
//!
//! Executed query runs are appended — success or failure, after completion —
//! to `$XDG_CONFIG_HOME/db-tabula/query_history.jsonl` (default
//! `~/.config/...`), following the same config-dir resolution as the
//! saved-connection store (see [`crate::conn`]). One JSON object per line:
//!
//! ```json
//! {"sql":"SELECT 1","target":"conn:prod","ok":true,"rows":1,"duration_ms":12,"at":"2026-07-10T12:34:56+09:00"}
//! ```
//!
//! The file is capped at [`MAX_ENTRIES`]: an append that would exceed the cap
//! rewrites the file keeping only the newest entries. All I/O failures
//! degrade silently — history must never break (or delay reporting) a query.
//! Malformed lines are skipped on load, not treated as errors.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Maximum number of entries kept in the history file (newest win).
pub const MAX_ENTRIES: usize = 200;

/// One recorded query run — a single line of `query_history.jsonl`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    /// The SQL that was executed.
    pub sql: String,
    /// Where it ran: `conn:<name>` for a saved connection, or
    /// `config:<path>:<source|sink>` for a config-file backend.
    pub target: String,
    /// Whether the run succeeded.
    pub ok: bool,
    /// Row count of the result set, when the run produced a structured grid;
    /// `null` for text-format results and failures.
    #[serde(default)]
    pub rows: Option<u64>,
    /// Wall-clock duration of the run, in milliseconds.
    pub duration_ms: u64,
    /// RFC 3339 local timestamp of when the run finished.
    pub at: String,
}

/// The current local time as an RFC 3339 timestamp (second precision), for
/// [`Entry::at`].
pub fn now_stamp() -> String {
    chrono::Local::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, false)
}

/// Where `query_history.jsonl` lives, or `None` when no config dir can be
/// resolved — history is then session-only, which is why this degrades
/// silently rather than erroring.
fn history_path() -> Option<PathBuf> {
    crate::paths::config_file("query_history.jsonl")
}

/// Record `entry`, keeping the file capped at [`MAX_ENTRIES`]. Failures are
/// silent by design.
pub fn append(entry: &Entry) {
    if let Some(path) = history_path() {
        append_to(&path, entry);
    }
}

/// Load the recorded history, **newest first**. Missing file or unresolvable
/// config dir yields an empty list; malformed lines are skipped.
pub fn load() -> Vec<Entry> {
    match history_path() {
        Some(path) => load_from(&path),
        None => Vec::new(),
    }
}

/// Delete all recorded history (truncate the file). Failures are silent.
pub fn clear() {
    if let Some(path) = history_path() {
        clear_file(&path);
    }
}

/// [`append`] against an explicit path (unit-testable core).
fn append_to(path: &Path, entry: &Entry) {
    let Ok(line) = serde_json::to_string(entry) else {
        return;
    };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    // Read-modify-write keeps the cap enforced on every append. The file is
    // at most MAX_ENTRIES short lines, so the rewrite is trivially cheap.
    let mut lines: Vec<String> = std::fs::read_to_string(path)
        .map(|s| s.lines().map(str::to_string).collect())
        .unwrap_or_default();
    lines.push(line);
    if lines.len() > MAX_ENTRIES {
        let excess = lines.len() - MAX_ENTRIES;
        lines.drain(..excess);
    }
    let _ = std::fs::write(path, lines.join("\n") + "\n");
    restrict_permissions(path);
}

/// Lock the history file down to the owner (0600, parent dir 0700) — recorded
/// SQL can embed secrets in literals (passwords, tokens), so it deserves the
/// same protection as `connections.toml`. No-op on non-Unix; failures are
/// silent like every other history I/O path.
#[cfg(unix)]
fn restrict_permissions(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    if let Some(dir) = path.parent() {
        let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
    }
}

#[cfg(not(unix))]
fn restrict_permissions(_path: &Path) {}

/// [`load`] against an explicit path (unit-testable core), newest first.
fn load_from(path: &Path) -> Vec<Entry> {
    let Ok(contents) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    let mut entries: Vec<Entry> = contents
        .lines()
        // A malformed line (partial write, hand edit) is skipped, never fatal.
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect();
    entries.reverse();
    entries
}

/// [`clear`] against an explicit path (unit-testable core).
fn clear_file(path: &Path) {
    let _ = std::fs::write(path, "");
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A unique per-test file under the system temp dir (no tempfile dep).
    fn temp_file(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("db-tabula-history-tests-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("create test temp dir");
        let path = dir.join(name);
        let _ = std::fs::remove_file(&path);
        path
    }

    fn entry(i: usize) -> Entry {
        Entry {
            sql: format!("SELECT {i}"),
            target: "conn:test".into(),
            ok: i.is_multiple_of(2),
            rows: i.is_multiple_of(2).then_some(i as u64),
            duration_ms: i as u64,
            at: "2026-07-10T12:34:56+09:00".into(),
        }
    }

    #[test]
    fn entry_round_trips_through_json() {
        for e in [entry(0), entry(1)] {
            let line = serde_json::to_string(&e).expect("serialize entry");
            let back: Entry = serde_json::from_str(&line).expect("deserialize entry");
            assert_eq!(back, e);
        }
    }

    #[test]
    fn append_caps_the_file_at_max_entries() {
        let path = temp_file("cap.jsonl");
        for i in 0..MAX_ENTRIES + 5 {
            append_to(&path, &entry(i));
        }
        let raw = std::fs::read_to_string(&path).expect("read history file");
        assert_eq!(raw.lines().count(), MAX_ENTRIES, "file capped at the max");

        let loaded = load_from(&path);
        assert_eq!(loaded.len(), MAX_ENTRIES);
        // Newest first: the last appended entry leads, the oldest survivors
        // are the ones past the dropped prefix.
        assert_eq!(loaded[0].sql, format!("SELECT {}", MAX_ENTRIES + 4));
        assert_eq!(loaded.last().expect("non-empty").sql, "SELECT 5");
    }

    #[cfg(unix)]
    #[test]
    fn append_restricts_file_permissions() {
        use std::os::unix::fs::PermissionsExt;
        let path = temp_file("perms.jsonl");
        append_to(&path, &entry(0));
        let mode = std::fs::metadata(&path)
            .expect("stat history file")
            .permissions()
            .mode();
        // Recorded SQL can embed secrets — owner-only, like connections.toml.
        assert_eq!(mode & 0o777, 0o600, "history file must be 0600");
    }

    #[test]
    fn load_skips_malformed_lines() {
        let path = temp_file("malformed.jsonl");
        let good0 = serde_json::to_string(&entry(0)).expect("serialize");
        let good1 = serde_json::to_string(&entry(1)).expect("serialize");
        std::fs::write(
            &path,
            format!("{good0}\nnot json at all\n{{\"sql\":42}}\n{good1}\n"),
        )
        .expect("write test file");

        let loaded = load_from(&path);
        assert_eq!(loaded.len(), 2, "malformed lines skipped, not fatal");
        assert_eq!(loaded[0].sql, "SELECT 1", "newest first");
        assert_eq!(loaded[1].sql, "SELECT 0");
    }

    #[test]
    fn clear_truncates_the_file() {
        let path = temp_file("clear.jsonl");
        append_to(&path, &entry(0));
        assert_eq!(load_from(&path).len(), 1);
        clear_file(&path);
        assert!(load_from(&path).is_empty());
    }
}
