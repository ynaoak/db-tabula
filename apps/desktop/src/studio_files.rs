//! Studio file plumbing: the demo seed schema and the async open/save file
//! dialogs. Split out of `studio.rs` to keep that module focused on state
//! and layout.

use std::path::PathBuf;

/// Seed content for a fresh Studio: three tables (one with a foreign key and
/// an enum-like `status` column) so the table browser and the ER diagram look
/// alive before the user pastes anything.
pub const DEMO_SQL: &str = "-- Paste DDL, DBML, or Tabula DSL, pick dialects, and Parse/Convert.
CREATE TABLE users (
  id         BIGINT       PRIMARY KEY,
  email      VARCHAR(255) NOT NULL UNIQUE,
  name       VARCHAR(120),
  status     VARCHAR(16)  NOT NULL DEFAULT 'active' -- enum: active, suspended, deleted
);

CREATE TABLE posts (
  id         BIGINT  PRIMARY KEY,
  author_id  BIGINT  NOT NULL REFERENCES users(id),
  title      TEXT    NOT NULL,
  published  BOOLEAN NOT NULL DEFAULT false
);

CREATE TABLE comments (
  id         BIGINT  PRIMARY KEY,
  post_id    BIGINT  NOT NULL REFERENCES posts(id),
  author_id  BIGINT  NOT NULL REFERENCES users(id),
  body       TEXT    NOT NULL
);
";

/// The final path component as a display string (falls back to the full
/// path when there is no file name).
pub fn file_name(path: &std::path::Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

/// A successfully opened file: its path, its contents decoded as UTF-8, and
/// whether that decoding was lossy (non-UTF-8 bytes replaced with U+FFFD).
#[derive(Debug, Clone)]
pub struct OpenedFile {
    pub path: PathBuf,
    pub contents: String,
    pub lossy: bool,
}

/// Open a file picker and read the chosen file as UTF-8 text.
///
/// `None` means the dialog was cancelled; `Some(Err(_))` is a display-ready
/// error ("Could not read …"). The file is read with `std::fs::read` rather
/// than rfd's `FileHandle::read()`, because the latter (rfd 0.15) unwraps the
/// underlying I/O result internally — a file that becomes unreadable between
/// picking and reading (permissions, deletion) would panic the whole process
/// instead of surfacing an error.
///
/// `could_not_read` is the translated "Could not read" prefix
/// ([`crate::i18n::CommonStrings::could_not_read`]) — the file name and OS
/// error that follow it stay untranslated.
pub async fn open_file(could_not_read: &'static str) -> Option<Result<OpenedFile, String>> {
    let handle = rfd::AsyncFileDialog::new()
        .add_filter("Schema files", &["sql", "dbml", "ddl", "txt"])
        .pick_file()
        .await?;
    Some(read_file(handle.path().to_path_buf(), could_not_read))
}

/// Read `path` as UTF-8 text.
///
/// Split out of [`open_file`] so a file that arrives some other way — dragged
/// onto the window rather than chosen in a dialog — lands in exactly the same
/// shape, and so the caller's success path stays one branch instead of two
/// that can drift apart.
///
/// `std::fs::read` rather than `read_to_string`: a dropped file need not be
/// valid UTF-8, and refusing it outright would be less useful than decoding it
/// lossily and saying so.
pub fn read_file(path: PathBuf, could_not_read: &'static str) -> Result<OpenedFile, String> {
    match std::fs::read(&path) {
        Ok(bytes) => {
            // Lossless when the bytes already are valid UTF-8; otherwise
            // `from_utf8_lossy` replaced something and the caller should say so.
            let lossy = std::str::from_utf8(&bytes).is_err();
            let contents = String::from_utf8_lossy(&bytes).into_owned();
            Ok(OpenedFile {
                path,
                contents,
                lossy,
            })
        }
        Err(e) => Err(format!("{could_not_read} {}: {e}", file_name(&path))),
    }
}

/// Open a save picker and write `contents` to the chosen path.
///
/// `None` means the dialog was cancelled; `Some(Err(_))` is a display-ready
/// error ("Could not save …") — surfaced in the status bar rather than
/// eprintln'd, which is invisible under `windows_subsystem = "windows"`.
pub async fn save_file(
    default_name: String,
    contents: String,
    could_not_save: &'static str,
) -> Option<Result<PathBuf, String>> {
    let handle = rfd::AsyncFileDialog::new()
        .set_file_name(&default_name)
        .save_file()
        .await?;
    let path = handle.path().to_path_buf();
    Some(match std::fs::write(&path, contents) {
        Ok(()) => Ok(path),
        Err(e) => Err(format!("{could_not_save} {}: {e}", file_name(&path))),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const COULD_NOT_READ: &str = "Could not read";

    fn tmp(name: &str, bytes: &[u8]) -> PathBuf {
        let path =
            std::env::temp_dir().join(format!("db-tabula-files-{}-{name}", std::process::id()));
        std::fs::write(&path, bytes).unwrap();
        path
    }

    #[test]
    fn reads_utf8_losslessly() {
        let path = tmp("ok.sql", "CREATE TABLE t (id INT);\n".as_bytes());
        let file = read_file(path.clone(), COULD_NOT_READ).expect("read");
        assert_eq!(file.contents, "CREATE TABLE t (id INT);\n");
        assert!(!file.lossy);
        assert_eq!(file.path, path);
        std::fs::remove_file(path).unwrap();
    }

    /// A dropped file need not be UTF-8. Refusing it outright would be less
    /// useful than decoding it and saying the decode was lossy.
    #[test]
    fn reports_a_lossy_decode_rather_than_failing() {
        let path = tmp("latin1.sql", b"-- caf\xe9\n");
        let file = read_file(path.clone(), COULD_NOT_READ).expect("read");
        assert!(file.lossy);
        assert!(file.contents.contains('\u{fffd}'));
        std::fs::remove_file(path).unwrap();
    }

    /// The message reaches the status bar, so it carries the file name and the
    /// OS error rather than a bare "failed".
    #[test]
    fn a_missing_file_is_a_display_ready_error() {
        let missing = std::env::temp_dir().join("db-tabula-files-does-not-exist.sql");
        let err = read_file(missing, COULD_NOT_READ).unwrap_err();
        assert!(err.starts_with(COULD_NOT_READ), "{err}");
        assert!(err.contains("db-tabula-files-does-not-exist.sql"), "{err}");
    }

    #[test]
    fn file_name_is_the_last_component() {
        assert_eq!(
            file_name(std::path::Path::new("/a/b/schema.sql")),
            "schema.sql"
        );
    }
}
