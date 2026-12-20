//! GUI preferences persisted as a tiny TOML file.
//!
//! Stored as `gui.toml` in `db_tabula::paths::config_dir` (default
//! `~/.config/db-tabula/` on Unix, `%APPDATA%\db-tabula\` on Windows), the
//! same directory the CLI's saved-connection store uses:
//!
//! ```toml
//! theme = "dark"
//! last_log_dir = "/home/me/logs"
//! lang = "en"
//! ```
//!
//! The file holds only a handful of flat keys, so it is parsed and written by
//! hand — no dependencies, and every failure path degrades to the default
//! (preferences must never crash or block the app). Writers always
//! round-trip through [`load`] first so persisting one key never drops
//! another.

use std::path::PathBuf;

use crate::i18n::Lang;
use crate::theme::Mode;

/// The persisted GUI preferences. Unknown keys in the file are ignored on
/// load and dropped on the next save; only the fields modelled here survive.
#[derive(Debug, Clone)]
pub struct Prefs {
    /// The color mode.
    pub mode: Mode,
    /// The directory of the last log opened in the Analyze view, used to seed
    /// the "Open log…" dialog next time.
    pub last_log_dir: Option<String>,
    /// The UI language.
    pub lang: Lang,
    /// Whether the app may look for a newer release on its own schedule.
    ///
    /// Only consulted on channels that are allowed to check at all
    /// ([`crate::channel::Channel::auto_check_available`]) — a store build
    /// ignores it entirely, so flipping this can never make a Store copy
    /// self-update.
    pub update_check: bool,
    /// When the last check ran, as a Unix epoch second. Absent until the
    /// first one completes.
    pub last_update_check: Option<u64>,
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            mode: Mode::default(),
            last_log_dir: None,
            lang: Lang::default(),
            // On by default, so a downloaded copy finds out about a security
            // fix without the user first discovering a setting. It is one
            // anonymous GET to a public endpoint, it is switchable in
            // Settings, and the channels where it would be inappropriate
            // never consult it.
            update_check: true,
            last_update_check: None,
        }
    }
}

/// Where `gui.toml` lives, or `None` when no config dir can be resolved.
/// Shared with the CLI's stores via [`db_tabula::paths`], so the GUI and the
/// `db-tabula` binary always agree on one directory.
fn prefs_path() -> Option<PathBuf> {
    db_tabula::paths::config_file("gui.toml")
}

/// Load all preferences, defaulting each key independently when the file is
/// missing, unreadable, or silent on it. The parse is deliberately tolerant:
/// blank lines, comments, and unrecognised keys are skipped rather than
/// treated as errors.
pub fn load() -> Prefs {
    let mut prefs = Prefs::default();
    let Some(path) = prefs_path() else {
        return prefs;
    };
    let Ok(contents) = std::fs::read_to_string(path) else {
        return prefs;
    };
    for line in contents.lines() {
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let value = value.trim().trim_matches('"');
        match key.trim() {
            "theme" => prefs.mode = Mode::parse(value),
            "last_log_dir" if !value.is_empty() => prefs.last_log_dir = Some(value.to_string()),
            "lang" => prefs.lang = Lang::parse(value),
            // Anything that is not literally `false` leaves the default on:
            // a corrupted value should not silently disable update checks.
            "update_check" => prefs.update_check = value != "false",
            "last_update_check" => prefs.last_update_check = value.parse().ok(),
            _ => {}
        }
    }
    prefs
}

/// Persist every preference. Errors are ignored — a read-only config dir must
/// not break the app.
pub fn save(prefs: &Prefs) {
    let Some(path) = prefs_path() else {
        return;
    };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let mut out = format!("theme = \"{}\"\n", prefs.mode.as_str());
    if let Some(dir) = &prefs.last_log_dir {
        // Escape backslashes and quotes so a Windows path round-trips.
        let escaped = dir.replace('\\', "\\\\").replace('"', "\\\"");
        out.push_str(&format!("last_log_dir = \"{escaped}\"\n"));
    }
    out.push_str(&format!("lang = \"{}\"\n", prefs.lang.as_str()));
    out.push_str(&format!("update_check = {}\n", prefs.update_check));
    if let Some(at) = prefs.last_update_check {
        out.push_str(&format!("last_update_check = {at}\n"));
    }
    let _ = std::fs::write(&path, out);
}

/// Persist the color mode, preserving any other stored preference.
pub fn save_mode(mode: Mode) {
    let mut prefs = load();
    prefs.mode = mode;
    save(&prefs);
}

/// Load the remembered Analyze "Open log…" directory, if any.
pub fn load_last_log_dir() -> Option<String> {
    load().last_log_dir
}

/// Remember `dir` as the Analyze "Open log…" directory, preserving the theme.
pub fn save_last_log_dir(dir: String) {
    let mut prefs = load();
    prefs.last_log_dir = Some(dir);
    save(&prefs);
}

/// Persist the UI language, preserving any other stored preference.
pub fn save_lang(lang: Lang) {
    let mut prefs = load();
    prefs.lang = lang;
    save(&prefs);
}

/// Persist the automatic-update-check preference.
pub fn save_update_check(enabled: bool) {
    let mut prefs = load();
    prefs.update_check = enabled;
    save(&prefs);
}

/// Record that a check just ran at `epoch`, so the next launch does not
/// repeat it within the day.
pub fn save_last_update_check(epoch: u64) {
    let mut prefs = load();
    prefs.last_update_check = Some(epoch);
    save(&prefs);
}
