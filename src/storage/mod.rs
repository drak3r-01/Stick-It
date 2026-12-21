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

pub use local_state::WindowLayout;
pub use note_content::NoteContent;

use std::io::{self, Write};
use std::path::Path;
use std::time::Duration;

/// FNV-1a: unlike the hasher of the standard library, guaranteed to never change between versions.
pub fn stable_hash(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |hash, byte| (hash ^ byte as u64).wrapping_mul(0x0000_0100_0000_01b3))
}

/// Writes a file so that a crash or power cut leaves either the old version or the new one, never half of it.
/// A sync client or an antivirus may hold the file for a moment: the write is retried for about a second.
fn write_atomically(path: &Path, data: &str) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut temporary = path.as_os_str().to_owned();
    temporary.push(".tmp");
    let attempt = || {
        let mut file = std::fs::File::create(&temporary)?;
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

/// Another program has the file open (Windows: access denied, sharing or lock violation).
fn is_lock_error(error: &io::Error) -> bool {
    cfg!(windows) && matches!(error.raw_os_error(), Some(5 | 32 | 33))
}
