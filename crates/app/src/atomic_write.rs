//! Safe replacement of a file on disk, shared by the config file and PGN files.

use std::fs::{self, File};
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// Longest chain of symbolic links that is followed (the same limit as in Linux).
const MAX_LINKS: usize = 40;

/// Replace the contents of the file at `path`, or create it.
///
/// The text goes to a temporary file next to the original, which then takes the original's
/// place, so a failed write or a power cut leaves either the old or the new file. If `path` is a
/// symbolic link, the file it points to is replaced and the link stays. An existing file keeps
/// its permissions.
pub(crate) fn write_atomically(path: &Path, contents: &str) -> io::Result<()> {
    static COUNTER: AtomicU64 = AtomicU64::new(0);

    let target = follow_links(path)?;
    let tmp_path = parent_dir(&target).join(format!(
        ".luft-tmp-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));

    let result =
        write_synced(&tmp_path, &target, contents).and_then(|()| fs::rename(&tmp_path, &target));
    if result.is_err() {
        let _ = fs::remove_file(&tmp_path);
    }
    result
}

/// Write `contents` to `tmp_path` with the permissions of `target` and wait until it is on disk.
fn write_synced(tmp_path: &Path, target: &Path, contents: &str) -> io::Result<()> {
    let mut file = File::create(tmp_path)?;
    if let Ok(existing) = fs::metadata(target) {
        // Some network and USB drives have no permissions to set; that must not prevent saving.
        let _ = file.set_permissions(existing.permissions());
    }
    file.write_all(contents.as_bytes())?;
    match file.sync_all() {
        Err(err) if !sync_is_unsupported(&err) => Err(err),
        _ => Ok(()),
    }
}

/// True if `err` says that the drive cannot sync at all, not that writing went wrong.
fn sync_is_unsupported(err: &io::Error) -> bool {
    matches!(err.kind(), ErrorKind::Unsupported | ErrorKind::InvalidInput)
        || match err.raw_os_error() {
            // ENOTTY and ENOTSUP, for example from network volumes.
            Some(25 | 45) => cfg!(target_os = "macos"),
            // ERROR_INVALID_FUNCTION
            Some(1) => cfg!(windows),
            _ => false,
        }
}

/// The file that `path` finally points to, which does not have to exist yet.
fn follow_links(path: &Path) -> io::Result<PathBuf> {
    let mut target = path.to_path_buf();
    for _ in 0..MAX_LINKS {
        let Ok(next) = fs::read_link(&target) else {
            return Ok(target);
        };
        // A relative link starts at the real folder of the link, also when that folder was
        // itself reached through a link.
        target = fs::canonicalize(parent_dir(&target))?.join(next);
    }
    Err(io::Error::other("link points back to itself"))
}

fn parent_dir(path: &Path) -> &Path {
    path.parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A new folder for one test, removed again at the end.
    struct TempDir(PathBuf);

    impl TempDir {
        fn new(label: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("luft_atomic_{}_{label}", std::process::id()));
            fs::create_dir_all(&dir).expect("create temp dir");
            Self(dir)
        }

        fn file_names(&self, sub_dir: &str) -> Vec<String> {
            let mut names: Vec<String> = fs::read_dir(self.0.join(sub_dir))
                .expect("list temp dir")
                .map(|entry| {
                    let entry = entry.expect("dir entry");
                    entry.file_name().to_string_lossy().into_owned()
                })
                .collect();
            names.sort();
            names
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn creates_and_replaces_files_and_leaves_no_temporary_file() {
        let dir = TempDir::new("replace");
        let path = dir.0.join("game.pgn");
        write_atomically(&path, "old and longer").expect("create");
        write_atomically(&path, "new").expect("replace");
        assert_eq!(fs::read_to_string(&path).expect("read"), "new");

        // A folder is in the way: the write fails only at the last step.
        let folder = dir.0.join("folder");
        fs::create_dir_all(folder.join("inside")).expect("create folder");
        write_atomically(&folder, "text").expect_err("a folder cannot be replaced");
        assert!(folder.join("inside").is_dir());
        assert_eq!(dir.file_names(""), ["folder", "game.pgn"]);
    }

    #[cfg(unix)]
    #[test]
    fn writes_through_links_and_keeps_them() {
        use std::os::unix::fs::symlink;

        let dir = TempDir::new("links");
        for folder in ["files/real", "links"] {
            fs::create_dir_all(dir.0.join(folder)).expect("create folder");
        }
        let original = dir.0.join("files/original.txt");
        fs::write(&original, "old").expect("write original");

        // links/first -> alias/second -> ../original.txt, where `alias` is a linked folder: the
        // `..` belongs to files/real and not to links.
        symlink("../files/real", dir.0.join("links/alias")).expect("link folder");
        symlink("../original.txt", dir.0.join("files/real/second")).expect("link file");
        symlink("alias/second", dir.0.join("links/first")).expect("link to link");
        write_atomically(&dir.0.join("links/first"), "new").expect("write through links");
        assert_eq!(fs::read_to_string(&original).expect("read"), "new");
        assert_eq!(dir.file_names("files"), ["original.txt", "real"]);
        assert_eq!(dir.file_names("files/real"), ["second"]);
        assert_eq!(dir.file_names("links"), ["alias", "first"]);
        assert!(dir.0.join("links/first").is_symlink());
        assert!(dir.0.join("files/real/second").is_symlink());

        // The linked file does not exist yet.
        let dangling = dir.0.join("links/dangling");
        symlink(dir.0.join("files/later.txt"), &dangling).expect("dangling link");
        write_atomically(&dangling, "later").expect("create the linked file");
        assert!(dangling.is_symlink());
        assert_eq!(
            fs::read_to_string(dir.0.join("files/later.txt")).expect("read"),
            "later"
        );

        let endless = dir.0.join("links/endless");
        symlink("endless", &endless).expect("endless link");
        write_atomically(&endless, "text").expect_err("an endless link has no file");
        assert!(endless.is_symlink());
    }

    #[cfg(unix)]
    #[test]
    fn keeps_the_permissions_of_an_existing_file() {
        use std::os::unix::fs::PermissionsExt;

        let dir = TempDir::new("permissions");
        let path = dir.0.join("game.pgn");
        fs::write(&path, "old").expect("write");
        for mode in [0o600, 0o664, 0o444] {
            fs::set_permissions(&path, fs::Permissions::from_mode(mode)).expect("set mode");
            write_atomically(&path, "new").expect("replace");
            let kept = fs::metadata(&path).expect("metadata").permissions().mode();
            assert_eq!(kept & 0o777, mode, "{kept:o} instead of {mode:o}");
        }
    }

    #[test]
    fn only_a_drive_without_sync_is_excused() {
        for (kind, excused) in [
            (ErrorKind::Unsupported, true),
            (ErrorKind::InvalidInput, true),
            (ErrorKind::StorageFull, false),
            (ErrorKind::QuotaExceeded, false),
        ] {
            assert_eq!(sync_is_unsupported(&io::Error::from(kind)), excused);
        }
        // EIO, a real write error, on Linux and macOS.
        if cfg!(unix) {
            assert!(!sync_is_unsupported(&io::Error::from_raw_os_error(5)));
        }
    }
}
