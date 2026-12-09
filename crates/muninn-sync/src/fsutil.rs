//! Small native filesystem helpers for the state home.
//!
//! Vault bytes go through [`muninn_core::VaultStore`] (`FsStore` natively), not
//! this module: the sync engine's inventory, reads and apply never call
//! `std::fs` directly. What remains here is the host-state writer and the one
//! root check the native wrappers keep from the pre-seam code.
//!
//! [`write_outside`] keeps the temp-file + fsync + rename rule earlier builds
//! used for a state file, so on-disk state bytes are unchanged.

use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::Path;

use crate::error::SyncError;

/// Refuse a vault root that is not an ordinary directory.
///
/// The native wrappers call this after canonicalising the root, reproducing the
/// pre-seam `open_root` check (a link or a non-folder is not a vault) without
/// reopening the directory. The store itself resolves every vault path.
pub fn require_real_dir(root: &Path) -> Result<(), SyncError> {
    let metadata = fs::symlink_metadata(root).map_err(SyncError::io)?;
    if metadata.file_type().is_symlink() || !metadata.is_dir() {
        return Err(SyncError::Unsupported {
            path: root.display().to_string(),
            detail: "vault root is not a real directory".to_owned(),
        });
    }
    Ok(())
}

/// Copy bytes to `dest` using the same temp-file + rename rule, creating parents.
pub fn write_outside(dest: &Path, bytes: &[u8]) -> Result<(), SyncError> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

    let parent = dest.parent();
    if let Some(parent) = parent {
        fs::create_dir_all(parent).map_err(SyncError::io)?;
    }
    // A unique name per call, created exclusively: two writers in one process
    // (or a leftover temp from a crash) can never share or truncate a file.
    let temp = dest.with_extension(format!(
        "tmp-{}-{}",
        std::process::id(),
        TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)
            .map_err(SyncError::io)?;
        file.write_all(bytes).map_err(|error| {
            let _ = fs::remove_file(&temp);
            SyncError::io(error)
        })?;
        file.sync_all().map_err(SyncError::io)?;
    }
    fs::rename(&temp, dest).map_err(|error| {
        let _ = fs::remove_file(&temp);
        SyncError::io(error)
    })?;
    // The rename itself is durable only once the directory is synced on a
    // filesystem that requires it. Windows cannot open a directory as a file
    // for this; its rename durability comes from the filesystem.
    #[cfg(unix)]
    if let Some(parent) = parent {
        // Best effort: Linux honours a directory fsync, while some filesystems
        // and macOS answer EINVAL. The rename is still ordered; only the extra
        // durability guarantee is skipped where the OS cannot express it.
        if let Ok(dir) = fs::File::open(parent) {
            let _ = dir.sync_all();
        }
    }
    let _ = parent;
    Ok(())
}

pub fn read_outside(path: &Path) -> Result<Vec<u8>, SyncError> {
    let mut file = File::open(path).map_err(SyncError::io)?;
    let mut buf = Vec::new();
    file.read_to_end(&mut buf).map_err(SyncError::io)?;
    Ok(buf)
}
