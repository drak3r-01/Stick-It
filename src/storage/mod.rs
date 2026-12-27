//! Everything that touches the disk.
//!
//! - `note_content`: a note as stored in its `.md` file (a small header followed by markdown text).
//! - `folder`: the notes folder; detects what other programs or computers changed in it.
//! - `store`: runs the folder on a background thread, so that a slow disk never blocks typing.
//! - `merge`: combines two versions of a note edited on two computers.
//! - `local_state`: what stays on this computer (chosen folder, window positions, merge bases).
pub mod folder;
pub mod local_state;
pub mod merge;
pub mod note_content;
pub mod store;

pub use local_state::{ScreenPosition, WindowLayout};
pub use note_content::NoteContent;

use std::io::{self, Write};
use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

/// FNV-1a: unlike the hasher of the standard library, guaranteed to never change between versions.
pub fn stable_hash(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |hash, byte| (hash ^ byte as u64).wrapping_mul(0x0000_0100_0000_01b3))
}

/// Files being written. Dropbox ignores names that start with `.~`, and OneDrive the ones that end with `.tmp`: they do not
/// send these to the other computers.
const TEMPORARY_PREFIX: &str = ".~stick-it-";
const TEMPORARY_SUFFIX: &str = ".tmp";

/// Writes a file so that a crash or power cut leaves either the old version or the new one, never half of it.
/// A sync client or an antivirus may hold the file for a moment: the write is retried for about a second.
fn write_atomically(path: &Path, data: &str) -> io::Result<()> {
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    let parent = path.parent().unwrap_or(Path::new("."));
    create_private_folder(parent)?;
    let number = COUNTER.fetch_add(1, Ordering::Relaxed);
    let name = format!("{TEMPORARY_PREFIX}{}-{number}{TEMPORARY_SUFFIX}", std::process::id());
    let temporary = parent.join(name);
    let attempt = || {
        // Left by a crash of a process that had the same number.
        let _ = std::fs::remove_file(&temporary);
        let mut file = std::fs::File::create_new(&temporary)?;
        // The new file replaces the old one: a note that only its owner could read stays so.
        #[cfg(unix)]
        if let Ok(replaced) = std::fs::metadata(path) {
            file.set_permissions(replaced.permissions())?;
        }
        file.write_all(data.as_bytes())?;
        // On the disk before the rename, otherwise a power cut could leave an empty file under the final name.
        file.sync_all()?;
        drop(file);
        std::fs::rename(&temporary, path)
    };
    let mut result = attempt();
    for wait_ms in [40, 120, 300, 600] {
        if !result.as_ref().is_err_and(is_lock_error) {
            break;
        }
        std::thread::sleep(Duration::from_millis(wait_ms));
        result = attempt();
    }
    if result.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    result
}

/// Creates a folder that the other users of the computer cannot read. An existing folder keeps its permissions.
fn create_private_folder(path: &Path) -> io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.recursive(true).create(path)
}

/// Removes what an interrupted write left in a folder. Only our own files, and not the ones being written right now.
fn remove_leftovers(folder: &Path) {
    const MIN_AGE: Duration = Duration::from_secs(3600);
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let is_ours =
            name.to_str().is_some_and(|name| name.starts_with(TEMPORARY_PREFIX) && name.ends_with(TEMPORARY_SUFFIX));
        let age = || entry.metadata().ok().filter(|metadata| metadata.is_file())?.modified().ok()?.elapsed().ok();
        if is_ours && age().is_some_and(|age| age > MIN_AGE) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// Another program has the file open (Windows: access denied, sharing or lock violation).
fn is_lock_error(error: &io::Error) -> bool {
    cfg!(windows) && matches!(error.raw_os_error(), Some(5 | 32 | 33))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_leave_nothing_else_behind() {
        let folder = std::env::temp_dir().join(format!("stickit-write-{}", std::process::id()));
        let path = folder.join("a.md");
        write_atomically(&path, "one").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
            write_atomically(&path, "two").unwrap();
            assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
            assert_eq!(std::fs::metadata(&folder).unwrap().permissions().mode() & 0o777, 0o700);
        }
        // The target is a folder: the write fails, and cleans up.
        std::fs::create_dir(folder.join("b.md")).unwrap();
        assert!(write_atomically(&folder.join("b.md"), "x").is_err());
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 2);
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn only_our_old_temporary_files_are_removed() {
        let folder = std::env::temp_dir().join(format!("stickit-leftovers-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let old = std::time::SystemTime::now() - Duration::from_secs(7200);
        for (name, is_old) in [
            (".~stick-it-1-0.tmp", true),
            (".~stick-it-2-0.tmp", false),
            ("a.md", true),
            ("a.md.tmp", true),
            (".~lock.tmp", true),
        ] {
            let file = std::fs::File::create(folder.join(name)).unwrap();
            if is_old {
                file.set_modified(old).unwrap();
            }
        }
        remove_leftovers(&folder);
        assert!(!folder.join(".~stick-it-1-0.tmp").exists());
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 4);
        let _ = std::fs::remove_dir_all(&folder);
    }
}
