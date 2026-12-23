//! Replacing `connections.toml` in one step.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

/// Give the file at `path` new contents, readable by its owner only. Either
/// all of it is replaced or, on an error, nothing is.
///
/// A symlink stays one, and its target is replaced. A file that is marked
/// read-only is an error, although replacing it would be possible.
pub(super) fn replace(path: &Path, text: &str) -> io::Result<()> {
    let path = follow_links(path)?;
    let old = match OpenOptions::new().write(true).open(&path) {
        Ok(file) => Some(file.metadata()?),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(e),
    };
    let (temp, file) = create_beside(&path)?;
    let done = write(file, text, old.as_ref(), &temp).and_then(|()| fs::rename(&temp, &path));
    if done.is_err() {
        // Best effort: the error that matters is the first one.
        let _ = fs::remove_file(&temp);
    }
    done
}

/// Where `path` leads, whether or not there is a file yet. `canonicalize`
/// needs one.
fn follow_links(path: &Path) -> io::Result<PathBuf> {
    let mut path = path.to_path_buf();
    for _ in 0..40 {
        match fs::read_link(&path) {
            Ok(target) => path = path.parent().unwrap_or(Path::new("")).join(target),
            Err(_) => return Ok(path),
        }
    }
    Err(io::Error::other("too many levels of symbolic links"))
}

/// A new file in the same directory, as a rename must stay on one filesystem.
/// Created with its permissions: setting them later would leave a moment in
/// which others can open it.
fn create_beside(path: &Path) -> io::Result<(PathBuf, File)> {
    static COUNT: AtomicU32 = AtomicU32::new(0);
    let name = path
        .file_name()
        .ok_or_else(|| io::Error::other("not a path to a file"))?;
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    loop {
        let mut temp = name.to_os_string();
        temp.push(format!(
            ".{}-{}.tmp",
            std::process::id(),
            COUNT.fetch_add(1, Ordering::Relaxed)
        ));
        let temp = path.with_file_name(temp);
        match options.open(&temp) {
            Ok(file) => return Ok((temp, file)),
            // Left behind by a crashed process of the same id.
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
}

fn write(mut file: File, text: &str, old: Option<&fs::Metadata>, temp: &Path) -> io::Result<()> {
    file.write_all(text.as_bytes())?;
    #[cfg(unix)]
    if let Some(old) = old {
        use std::os::unix::fs::{chown, MetadataExt};
        // Under `sudo`, the user must still be able to read their own file.
        if old.uid() != file.metadata()?.uid() {
            chown(temp, Some(old.uid()), Some(old.gid()))?;
        }
    }
    #[cfg(not(unix))]
    let _ = (old, temp);
    file.sync_all()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("db-tabula-file-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn entries(dir: &Path) -> usize {
        fs::read_dir(dir).unwrap().count()
    }

    #[test]
    fn creates_and_replaces_leaving_nothing_else_behind() {
        let dir = scratch("plain");
        let path = dir.join("c.toml");
        replace(&path, "one").unwrap();
        replace(&path, "two").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "two");
        assert_eq!(entries(&dir), 1);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_read_only_file_is_left_alone() {
        let dir = scratch("read-only");
        let path = dir.join("c.toml");
        fs::write(&path, "one").unwrap();
        let mut permissions = fs::metadata(&path).unwrap().permissions();
        permissions.set_readonly(true);
        fs::set_permissions(&path, permissions.clone()).unwrap();
        // Root may write to it all the same.
        if OpenOptions::new().write(true).open(&path).is_err() {
            assert!(replace(&path, "two").is_err());
            assert_eq!(fs::read_to_string(&path).unwrap(), "one");
            assert_eq!(entries(&dir), 1);
        }
        #[allow(clippy::permissions_set_readonly_false)] // About to be deleted.
        permissions.set_readonly(false);
        fs::set_permissions(&path, permissions).unwrap();
        fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_link_stays_a_link_and_the_target_is_for_the_owner_only() {
        use std::os::unix::fs::{symlink, PermissionsExt};
        let dir = scratch("link");
        fs::create_dir(dir.join("dotfiles")).unwrap();
        let (link, target) = (dir.join("c.toml"), dir.join("dotfiles/c.toml"));
        symlink("dotfiles/c.toml", &link).unwrap();
        // At first to nothing, then to a file others can read.
        for text in ["one", "two"] {
            replace(&link, text).unwrap();
            assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
            assert_eq!(fs::read_to_string(&target).unwrap(), text);
            let mode = fs::metadata(&target).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
            fs::set_permissions(&target, fs::Permissions::from_mode(0o644)).unwrap();
        }
        assert_eq!(entries(&dir), 2);
        assert_eq!(entries(&dir.join("dotfiles")), 1);
        fs::remove_dir_all(&dir).unwrap();
    }
}
