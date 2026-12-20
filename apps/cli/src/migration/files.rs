//! The migration directory: reading versioned `.sql` files off disk and
//! checksumming them.
//!
//! A migration is a plain SQL file named `<version>_<slug>.sql`, where
//! `<version>` is a UTC timestamp. Two properties follow from that shape and
//! everything else here depends on them:
//!
//! - **Order is lexicographic.** A zero-padded `YYYYMMDDHHMMSS` sorts the same
//!   as it compares chronologically, so the apply order is just a sort — no
//!   index file to keep in step with the directory, and no way for the two to
//!   disagree.
//! - **The version is the identity.** It is what the ledger stores, so
//!   renaming the slug half of a filename is harmless while renaming the
//!   version half declares a different migration.

use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::error::{Error, Result};

/// One migration file on disk.
#[derive(Debug, Clone)]
pub struct MigrationFile {
    /// The timestamp prefix — the identity recorded in the ledger.
    pub version: String,
    /// The human half of the filename, for display.
    pub name: String,
    pub path: PathBuf,
    pub sql: String,
    /// SHA-256 of the normalised SQL; see [`checksum`].
    pub checksum: String,
}

impl MigrationFile {
    /// `20260815120000_add_author` — how a migration is named in output.
    pub fn label(&self) -> String {
        if self.name.is_empty() {
            self.version.clone()
        } else {
            format!("{}_{}", self.version, self.name)
        }
    }
}

/// SHA-256 of `sql`, with line endings normalised to `\n` first.
///
/// The normalisation is the whole point. Without it a checkout on Windows
/// rewrites every file to CRLF and every checksum in the ledger stops
/// matching, reporting the entire history as tampered with. Hashing what the
/// author wrote rather than what the filesystem handed back is the only
/// version of this check that survives a mixed-platform team.
pub fn checksum(sql: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(sql.replace("\r\n", "\n").as_bytes());
    format!("{:x}", hasher.finalize())
}

/// A `YYYYMMDDHHMMSS` version string for a migration created now.
pub fn new_version() -> String {
    chrono::Utc::now().format("%Y%m%d%H%M%S").to_string()
}

/// A version for a new migration in `dir` that sorts after every existing one.
///
/// Two properties, both load-bearing:
///
/// - **Unique.** The timestamp resolves to the second, so generating two
///   migrations in quick succession — entirely normal when splitting one
///   change in two — would otherwise collide, and [`scan`] rightly refuses to
///   read a directory with a duplicate version.
/// - **Monotonic.** A new migration must sort *after* everything already
///   there, including a file dated in the future (someone else's clock, a
///   hand-written version). Merely being unique is not enough: a version below
///   the high-water mark is exactly what `apply` refuses as out-of-order, so
///   `new` would emit a file that `apply` then rejects.
pub fn next_version(dir: &Path) -> Result<String> {
    let now = chrono::Utc::now().format("%Y%m%d%H%M%S").to_string();
    let latest = scan(dir)?.into_iter().map(|f| f.version).max();
    match latest {
        Some(latest) if latest >= now => Ok(bump(&latest)),
        _ => Ok(now),
    }
}

/// The next version strictly after `version`.
///
/// Parsed back into a timestamp and advanced a second where possible, so the
/// result stays a real date. A version that is not a parseable timestamp (a
/// hand-written `00000000000001`, say) falls back to decimal increment, which
/// keeps the ordering guarantee even if the result is not a date.
fn bump(version: &str) -> String {
    use chrono::{Duration, NaiveDateTime};
    if let Ok(t) = NaiveDateTime::parse_from_str(version, "%Y%m%d%H%M%S") {
        return (t + Duration::seconds(1))
            .format("%Y%m%d%H%M%S")
            .to_string();
    }
    match version.parse::<u128>() {
        Ok(n) => format!("{:0width$}", n + 1, width = version.len()),
        // Not numeric at all: append a digit, which still sorts after it.
        Err(_) => format!("{version}0"),
    }
}

/// Reduce a free-text migration name to the filename-safe half of a version.
///
/// Anything that is not ASCII alphanumeric becomes `_`, runs collapse, and the
/// ends are trimmed — so `Add author to posts!` becomes `add_author_to_posts`.
/// Non-ASCII input can collapse to nothing, which is why an empty slug is
/// allowed rather than rejected: the version alone still names the migration.
pub fn slug(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            out.extend(ch.to_lowercase());
        } else if !out.ends_with('_') {
            out.push('_');
        }
    }
    out.trim_matches('_').to_string()
}

/// Split `20260815120000_add_author` into its version and name halves.
///
/// Returns `None` for a stem with no leading run of digits, which is how a
/// stray `.sql` file in the directory gets skipped rather than treated as a
/// migration with a nonsense version.
fn split_stem(stem: &str) -> Option<(String, String)> {
    let digits: String = stem.chars().take_while(char::is_ascii_digit).collect();
    if digits.is_empty() {
        return None;
    }
    let rest = stem[digits.len()..].trim_start_matches('_').to_string();
    Some((digits, rest))
}

/// Read every migration in `dir`, in apply order.
///
/// A missing directory reads as empty rather than an error: `status` on a
/// project that has not created its first migration yet is a legitimate
/// question with the answer "nothing".
pub fn scan(dir: &Path) -> Result<Vec<MigrationFile>> {
    if !dir.exists() {
        return Ok(Vec::new());
    }
    let entries = std::fs::read_dir(dir)
        .map_err(|e| Error::config(format!("cannot read {}: {e}", dir.display())))?;

    let mut files = Vec::new();
    for entry in entries {
        let path = entry
            .map_err(|e| Error::config(format!("cannot read {}: {e}", dir.display())))?
            .path();
        if path.extension().and_then(|e| e.to_str()) != Some("sql") {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let Some((version, name)) = split_stem(stem) else {
            continue;
        };
        let sql = std::fs::read_to_string(&path)
            .map_err(|e| Error::config(format!("cannot read {}: {e}", path.display())))?;
        files.push(MigrationFile {
            checksum: checksum(&sql),
            version,
            name,
            path,
            sql,
        });
    }

    files.sort_by(|a, b| a.version.cmp(&b.version));

    // Two files claiming the same version would make "which one did we apply?"
    // unanswerable — the ledger stores the version, not the path. Two people
    // generating a migration in the same second is rare but not impossible, and
    // the failure it causes later is far more confusing than this message.
    for pair in files.windows(2) {
        if pair[0].version == pair[1].version {
            return Err(Error::config(format!(
                "duplicate migration version {}: {} and {}",
                pair[0].version,
                pair[0].path.display(),
                pair[1].path.display()
            )));
        }
    }
    Ok(files)
}

/// Write a new migration and return its path.
pub fn write(dir: &Path, version: &str, name: &str, sql: &str) -> Result<PathBuf> {
    std::fs::create_dir_all(dir)
        .map_err(|e| Error::config(format!("cannot create {}: {e}", dir.display())))?;
    let stem = if name.is_empty() {
        version.to_string()
    } else {
        format!("{version}_{name}")
    };
    let path = dir.join(format!("{stem}.sql"));
    std::fs::write(&path, sql)
        .map_err(|e| Error::config(format!("cannot write {}: {e}", path.display())))?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_file(dir: &Path, name: &str, body: &str) {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join(name), body).unwrap();
    }

    fn tmpdir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("db-tabula-mig-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn slugs_free_text() {
        assert_eq!(slug("Add author to posts!"), "add_author_to_posts");
        assert_eq!(slug("  spaced  out  "), "spaced_out");
        assert_eq!(slug("UPPER"), "upper");
        // Non-ASCII collapses away entirely rather than producing a filename
        // the shell will fight you over.
        assert_eq!(slug("日本語"), "");
    }

    /// CRLF must not change the checksum, or a Windows checkout invalidates
    /// every applied migration at once.
    #[test]
    fn checksum_ignores_line_endings() {
        assert_eq!(
            checksum("CREATE TABLE t (id INT);\nSELECT 1;\n"),
            checksum("CREATE TABLE t (id INT);\r\nSELECT 1;\r\n")
        );
    }

    #[test]
    fn checksum_still_notices_real_edits() {
        assert_ne!(checksum("SELECT 1;"), checksum("SELECT 2;"));
    }

    #[test]
    fn scans_in_version_order_regardless_of_directory_order() {
        let dir = tmpdir("order");
        write_file(&dir, "20260101000000_b.sql", "SELECT 2;");
        write_file(&dir, "20250101000000_a.sql", "SELECT 1;");
        let files = scan(&dir).unwrap();
        assert_eq!(files.len(), 2);
        assert_eq!(files[0].version, "20250101000000");
        assert_eq!(files[1].version, "20260101000000");
        assert_eq!(files[0].label(), "20250101000000_a");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn skips_non_sql_and_unversioned_files() {
        let dir = tmpdir("skip");
        write_file(&dir, "20250101000000_ok.sql", "SELECT 1;");
        write_file(&dir, "README.md", "notes");
        write_file(&dir, "notes.sql", "SELECT 2;");
        let files = scan(&dir).unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].name, "ok");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_missing_directory_is_empty_not_an_error() {
        assert!(scan(&tmpdir("absent")).unwrap().is_empty());
    }

    /// The ledger keys on version, so two files sharing one is unresolvable.
    #[test]
    fn duplicate_versions_are_rejected() {
        let dir = tmpdir("dupe");
        write_file(&dir, "20250101000000_a.sql", "SELECT 1;");
        write_file(&dir, "20250101000000_b.sql", "SELECT 2;");
        let err = scan(&dir).unwrap_err().to_string();
        assert!(err.contains("duplicate migration version"), "{err}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Two migrations created in the same second must not collide, or the
    /// directory stops loading at all.
    #[test]
    fn allocates_a_free_version_when_the_second_is_taken() {
        let dir = tmpdir("nextver");
        let first = next_version(&dir).unwrap();
        write(&dir, &first, "a", "SELECT 1;").unwrap();
        let second = next_version(&dir).unwrap();
        assert_ne!(first, second);
        assert!(second > first, "{first} -> {second}");
        write(&dir, &second, "b", "SELECT 2;").unwrap();
        // ...and the directory still reads back cleanly.
        assert_eq!(scan(&dir).unwrap().len(), 2);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Uniqueness alone is not enough: a version below an existing one is
    /// exactly what `apply` refuses as out-of-order, so `new` would write a
    /// file that `apply` then rejects.
    #[test]
    fn a_new_version_sorts_after_a_future_dated_migration() {
        let dir = tmpdir("monotonic");
        write(&dir, "29990101000000", "from_the_future", "SELECT 1;").unwrap();
        let next = next_version(&dir).unwrap();
        assert!(next.as_str() > "29990101000000", "got {next}");
        assert_eq!(next, "29990101000001");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn bumping_rolls_over_like_a_real_clock() {
        assert_eq!(bump("20250101000059"), "20250101000100");
        assert_eq!(bump("20251231235959"), "20260101000000");
        // Not a date, but still ordered.
        assert!(bump("00000000000001").as_str() > "00000000000001");
    }

    #[test]
    fn writes_a_file_that_scan_reads_back() {
        let dir = tmpdir("write");
        let path = write(&dir, "20250101000000", "init", "SELECT 1;\n").unwrap();
        assert!(path.ends_with("20250101000000_init.sql"));
        let files = scan(&dir).unwrap();
        assert_eq!(files[0].sql, "SELECT 1;\n");
        assert_eq!(files[0].checksum, checksum("SELECT 1;\n"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// An empty slug still produces a valid, scannable filename.
    #[test]
    fn writes_a_nameless_migration() {
        let dir = tmpdir("noname");
        let path = write(&dir, "20250101000000", "", "SELECT 1;").unwrap();
        assert!(path.ends_with("20250101000000.sql"));
        let files = scan(&dir).unwrap();
        assert_eq!(files[0].label(), "20250101000000");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
