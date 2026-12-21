//! SAF-03 external-change watcher: metadata-only vault snapshots.
//!
//! There is no `notify` dependency. Every [`crate::state::WATCH_INTERVAL`]
//! seconds `poll` asks for a snapshot and compares it with the previous one.
//! A snapshot costs exactly one metadata call per note plus one per known
//! folder: ~2,000 stats for a large vault, which is roughly 1–3 ms with a warm
//! dentry cache on Linux and reads **no file contents**. That is cheap enough
//! to run every 1.5 s on the UI thread while keeping external edits visible
//! within roughly two seconds.
//!
//! Directory mtimes are part of the snapshot because Linux updates a folder's
//! mtime when an entry is created, renamed or removed. That is what makes a
//! brand-new note (or a deleted/renamed one) visible without reading the
//! directory or scanning every file: the folder changed, so the vault is
//! rescanned. Missing files and folders are represented as `None` instead of
//! failing the whole snapshot, so a transient error keeps the watcher quiet
//! rather than spamming the status bar.
//!
//! # What the poll needs from a store
//!
//! Every identity below comes from the vault's
//! [`VaultStore`](muninn_core::VaultStore), not from `std::fs`, so the watcher
//! follows the bytes wherever they actually live. Two
//! [`StoreCapabilities`](muninn_core::StoreCapabilities) flags bound what it may
//! claim:
//!
//! - **`reliable_mtime`** — the `(mtime, length)` diff is only as good as the
//!   stamp. The native filesystem and the in-memory store claim one; a store
//!   that does not (the conservative default: the OPFS mirror, the sync
//!   mirrors, the SAF `content://` store in `muninn-saf`) gets an **empty
//!   snapshot**, so
//!   the poll stays quiet instead of inventing changes it cannot see. Those
//!   hosts drive reloads themselves — `State::install_store` and the host's own
//!   change callback are the entry points — exactly as the browser host already
//!   did while this module had a browser stub.
//! - **`change_notify`** — false for every store today, and this module *is*
//!   the documented fallback: poll metadata rather than wait for an event. A
//!   store that can push (a `ContentObserver` on a SAF tree) may reload from
//!   its callback; the snapshot below still answers the same
//!   `(mtime, length)` identity, so both paths agree on what "changed" means.

use std::collections::BTreeMap;
use std::time::SystemTime;

use muninn_core::Vault;

/// `(mtime, length)`, the same identity [`Vault::disk_state`] exposes.
pub type FileState = (Option<SystemTime>, u64);

/// One metadata-only picture of the vault.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VaultSnapshot {
    /// Note `rel` → `Some(identity)`, or `None` when the file is missing.
    pub notes: BTreeMap<String, Option<FileState>>,
    /// Folder `rel` (`""` is the root) → `Some(mtime)`, or `None` when missing.
    pub dirs: BTreeMap<String, Option<SystemTime>>,
    /// Image `rel` → `Some(identity)`, or `None` when the file is missing.
    ///
    /// Replacing an image in place does not change a note or a folder listing
    /// the watcher already had, so image metadata is part of the diff.
    pub images: BTreeMap<String, Option<FileState>>,
}

impl VaultSnapshot {
    #[must_use]
    pub fn note(&self, rel: &str) -> Option<FileState> {
        self.notes.get(rel).copied().flatten()
    }
}

/// Read the vault's metadata picture through its own store. Never fails: an
/// unreadable or missing entry becomes `None`, so callers can compare and
/// decide quietly.
///
/// A store that does not claim
/// [`reliable_mtime`](muninn_core::StoreCapabilities::reliable_mtime) gets an
/// empty snapshot, which makes every diff empty: there is no honest identity to
/// compare, and a host that can see its own changes is expected to reload
/// instead (see the module docs).
#[must_use]
pub fn snapshot(vault: &Vault) -> VaultSnapshot {
    let store = vault.store();
    if !store.capabilities().reliable_mtime {
        return VaultSnapshot::default();
    }
    let mut notes = BTreeMap::new();
    for note in &vault.notes {
        let state = store
            .metadata(&note.path)
            .ok()
            .map(|meta| (meta.modified, meta.len));
        notes.insert(note.rel.clone(), state);
    }
    let mut dirs = BTreeMap::new();
    for rel in &vault.dirs {
        let path = if rel.is_empty() {
            vault.root.clone()
        } else {
            vault.root.join(rel)
        };
        dirs.insert(
            rel.clone(),
            store.metadata(&path).ok().and_then(|meta| meta.modified),
        );
    }
    let mut images = BTreeMap::new();
    for file in vault.files() {
        if !is_watched_image(&file.rel) {
            continue;
        }
        let state = store
            .metadata(&vault.root.join(&file.rel))
            .ok()
            .map(|meta| (meta.modified, meta.len));
        images.insert(file.rel, state);
    }
    VaultSnapshot {
        notes,
        dirs,
        images,
    }
}

fn is_watched_image(rel: &str) -> bool {
    let name = rel.rsplit(['/', '\\']).next().unwrap_or(rel);
    let Some((_, ext)) = name.rsplit_once('.') else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" | "tif" | "tiff"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use muninn_core::testing::TempVault;
    use std::fs;

    #[test]
    fn snapshot_tracks_content_and_new_entries() {
        let tmp = TempVault::new(&[("Alpha.md", "alpha")]);
        let vault = tmp.load();
        let first = snapshot(&vault);
        assert_eq!(
            first.note("Alpha.md"),
            Some((first.note("Alpha.md").unwrap().0, 5))
        );

        // The directory mtime must advance so an entry creation can be picked
        // up by snapshot diff alone. Windows reports directory mtimes with
        // coarse ticks, and rewriting the same file often does not move the
        // folder mtime, so create a new unique file each wait (bounded).
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        let mut after = None;
        let mut n = 0u32;
        while std::time::Instant::now() < deadline {
            let vault = tmp.load();
            let snap = snapshot(&vault);
            if snap.dirs != first.dirs {
                after = Some(snap);
                break;
            }
            let name = if n == 0 {
                "Beta.md".to_string()
            } else {
                format!("Beta-{n}.md")
            };
            fs::write(tmp.path().join(name), "beta!").expect("create");
            n += 1;
        }
        let second = after.expect("directory mtime should move after creating a file");
        assert!(second.note("Beta.md").is_some());
        assert_ne!(first.dirs, second.dirs, "the root mtime moved");
    }

    #[test]
    fn replacing_an_image_changes_the_snapshot() {
        let tmp = TempVault::new(&[("Home.md", "![[pic.png]]\n")]);
        std::fs::write(tmp.path().join("pic.png"), b"one").expect("image");
        let vault = tmp.load();
        let first = snapshot(&vault);
        let before = first.images.get("pic.png").copied().flatten();
        assert!(before.is_some());
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(tmp.path().join("pic.png"), b"two-bytes").expect("replace");
        let second = snapshot(&tmp.load());
        assert_ne!(
            second.images.get("pic.png").copied().flatten(),
            before,
            "an in-place image write must move the watcher"
        );
    }

    #[test]
    fn missing_files_become_none_instead_of_failing() {
        let tmp = TempVault::new(&[("Alpha.md", "alpha")]);
        let vault = tmp.load();
        let stale = vault.notes[0].path.clone();
        fs::remove_file(&stale).expect("remove");
        let snap = snapshot(&vault);
        assert_eq!(snap.note("Alpha.md"), None);
    }
}

#[cfg(test)]
mod logical_store_tests;
