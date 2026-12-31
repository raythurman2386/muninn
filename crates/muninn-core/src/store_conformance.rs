//! A reusable conformance suite for a [`VaultStore`].
//!
//! The vault model assumes a store behaves like the native filesystem: a write
//! replaces a file, a rename moves it, a case-only rename changes its spelling,
//! a guarded write refuses a stale identity, and the trash budget prunes oldest
//! first. [`MemoryStore`] is the reference implementation those assumptions are
//! pinned against in `vault.rs`'s memory-store tests; this module turns the same
//! flows into checks any store can run.
//!
//! The SAF tree store (`muninn-saf`'s `SafStore`) calls [`assert_all`] from one
//! test of its own, over an in-memory document backend:
//!
//! ```
//! # #[cfg(feature = "test-support")]
//! # {
//! use std::sync::Arc;
//! use muninn_core::{MemoryStore, store_conformance};
//!
//! store_conformance::assert_all(|| Arc::new(MemoryStore::new("/conformance")));
//! # }
//! ```
//!
//! Every check gets a **fresh** store from the factory and must leave it
//! isolated: [`verify`] calls the factory once per check, so a factory that
//! hands out a new temporary root each time keeps the checks independent. A
//! failing check names itself in the returned (or panicked) report.
//!
//! Enabled by the `test-support` feature, like [`crate::testing`].

use std::path::Path;
use std::sync::Arc;

use crate::store::VaultStore;
use crate::vault::Vault;

/// One named conformance check.
pub struct Check {
    /// Stable check name, reported when the check fails.
    pub name: &'static str,
    /// The check. `store` is fresh and empty; the root itself may exist.
    pub run: fn(&Arc<dyn VaultStore>) -> Result<(), String>,
}

/// Every check, in a stable order.
///
/// The list is the one [`verify`] runs and is exposed so a caller can see (or
/// report) what its store will be held to.
#[must_use]
pub fn checks() -> &'static [Check] {
    &CHECKS
}

/// Run every check against one fresh store per check, collecting failures.
///
/// # Errors
///
/// Returns `Err` with one `"<check name>: <reason>"` line per failed check, and
/// `Ok(())` when the store satisfies the contract.
pub fn verify(make: impl Fn() -> Arc<dyn VaultStore>) -> Result<(), Vec<String>> {
    let mut failures = Vec::new();
    for check in checks() {
        let store = make();
        if let Err(why) = (check.run)(&store) {
            failures.push(format!("{}: {why}", check.name));
        }
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures)
    }
}

/// [`verify`], panicking with every failure. The shape a store's own test uses.
///
/// # Panics
///
/// Panics when any check fails, listing every failure rather than the first, so
/// one run shows the whole gap.
pub fn assert_all(make: impl Fn() -> Arc<dyn VaultStore>) {
    if let Err(failures) = verify(make) {
        panic!("store conformance failed:\n  {}", failures.join("\n  "));
    }
}

/// Assert with the check-name convention: a failure is the reason, not a panic
/// from inside the helper.
macro_rules! ensure {
    ($cond:expr, $($arg:tt)*) => {
        if !$cond {
            return Err(format!($($arg)*));
        }
    };
}

const CHECKS: [Check; 7] = [
    Check {
        name: "raw_read_write_metadata_and_dirs",
        run: raw_read_write_metadata_and_dirs,
    },
    Check {
        name: "create_new_is_exclusive",
        run: create_new_is_exclusive,
    },
    Check {
        name: "atomic_replace_and_posix_rename",
        run: atomic_replace_and_posix_rename,
    },
    Check {
        name: "vault_create_write_rename_move_trash_restore",
        run: vault_mutation_cycle,
    },
    Check {
        name: "vault_case_only_rename_changes_the_spelling",
        run: vault_case_only_rename,
    },
    Check {
        name: "vault_guarded_write_refuses_an_external_change",
        run: vault_guarded_write,
    },
    Check {
        name: "vault_trash_budget_prunes_oldest_first",
        run: vault_trash_budget,
    },
];

/// The store's own primitives: read, write, metadata, listings, removal.
fn raw_read_write_metadata_and_dirs(store: &Arc<dyn VaultStore>) -> Result<(), String> {
    let root = store.root().to_path_buf();
    let note = root.join("Note.md");
    let binary = root.join("assets/pic.bin");
    let folder = root.join("assets");

    store
        .create_dir(&folder)
        .map_err(|e| format!("create_dir({}): {e}", folder.display()))?;
    ensure!(
        store.is_dir(&folder),
        "{} is not a directory after create_dir",
        folder.display()
    );

    store
        .write_atomic(&note, b"# Note\n")
        .map_err(|e| format!("write_atomic({}): {e}", note.display()))?;
    store
        .write_atomic(&binary, b"\x00\x01\xff")
        .map_err(|e| format!("write_atomic({}): {e}", binary.display()))?;

    let text = store
        .read_to_string(&note)
        .map_err(|e| format!("read_to_string({}): {e}", note.display()))?;
    ensure!(text == "# Note\n", "read_to_string returned {text:?}");

    let bytes = store
        .read_bytes(&binary)
        .map_err(|e| format!("read_bytes({}): {e}", binary.display()))?;
    ensure!(bytes == b"\x00\x01\xff", "read_bytes returned {bytes:?}");

    let meta = store
        .metadata(&note)
        .map_err(|e| format!("metadata({}): {e}", note.display()))?;
    ensure!(meta.is_file(), "a written file does not report is_file");
    ensure!(
        meta.len == b"# Note\n".len() as u64,
        "metadata len is {} for a {} byte file",
        meta.len,
        b"# Note\n".len()
    );
    ensure!(!meta.symlink, "a plain write reports symlink");

    // A rewrite replaces the bytes and the length follows.
    store
        .write_atomic(&note, b"# Note\n\nlonger\n")
        .map_err(|e| format!("second write_atomic: {e}"))?;
    let meta = store
        .metadata(&note)
        .map_err(|e| format!("metadata after rewrite: {e}"))?;
    ensure!(
        meta.len == b"# Note\n\nlonger\n".len() as u64,
        "the rewrite did not update the length"
    );

    // `read_dir` lists direct children only.
    let names = child_names(store, &root)?;
    ensure!(
        names == ["Note.md", "assets"],
        "read_dir(root) is {names:?}, not the two direct children"
    );
    let names = child_names(store, &folder)?;
    ensure!(
        names == ["pic.bin"],
        "read_dir(assets) is {names:?}, not its one file"
    );

    // A file is not a directory and a directory is not a file.
    ensure!(!store.is_dir(&note), "a file reports is_dir");
    ensure!(!store.is_file(&folder), "a folder reports is_file");

    // Removing the tree leaves nothing behind.
    store
        .remove_file(&note)
        .map_err(|e| format!("remove_file: {e}"))?;
    ensure!(!store.exists(&note), "a removed file still exists");
    store
        .remove_dir_all(&folder)
        .map_err(|e| format!("remove_dir_all: {e}"))?;
    ensure!(!store.exists(&folder), "a removed folder still exists");
    Ok(())
}

/// Exclusive create refuses an existing file or folder without overwriting it
/// and leaves no temp/partial entry behind.
fn create_new_is_exclusive(store: &Arc<dyn VaultStore>) -> Result<(), String> {
    let root = store.root().to_path_buf();
    let note = root.join("Taken.md");
    store
        .create_new(&note, b"first")
        .map_err(|e| format!("create_new({}): {e}", note.display()))?;
    ensure!(
        store.read_to_string(&note).ok().as_deref() == Some("first"),
        "create_new did not make its bytes visible"
    );
    let error = match store.create_new(&note, b"second") {
        Ok(()) => return Err(format!("create_new over {} succeeded", note.display())),
        Err(error) => error,
    };
    ensure!(
        error.kind() == std::io::ErrorKind::AlreadyExists,
        "create_new over a file returned {:?}",
        error.kind()
    );
    ensure!(
        store.read_to_string(&note).ok().as_deref() == Some("first"),
        "a refused create_new replaced the existing bytes"
    );

    let folder = root.join("Folder");
    store
        .create_dir(&folder)
        .map_err(|e| format!("create_dir({}): {e}", folder.display()))?;
    let error = match store.create_new(&folder, b"x") {
        Ok(()) => {
            return Err(format!(
                "create_new over folder {} succeeded",
                folder.display()
            ));
        }
        Err(error) => error,
    };
    ensure!(
        error.kind() == std::io::ErrorKind::AlreadyExists,
        "create_new over a folder returned {:?}",
        error.kind()
    );

    let names = child_names(store, &root)?;
    ensure!(
        names == ["Folder", "Taken.md"],
        "a refused create_new left an extra entry: {names:?}"
    );
    Ok(())
}

/// Replacing a file, POSIX rename semantics, and the folder/file errors.
fn atomic_replace_and_posix_rename(store: &Arc<dyn VaultStore>) -> Result<(), String> {
    let root = store.root().to_path_buf();
    let a = root.join("a.md");
    let b = root.join("b.md");

    store
        .write_atomic(&a, b"first")
        .map_err(|e| format!("write a: {e}"))?;
    store
        .rename(&a, &b)
        .map_err(|e| format!("rename a -> b: {e}"))?;
    ensure!(!store.exists(&a), "the source spelling survived the rename");
    ensure!(
        store.read_to_string(&b).ok().as_deref() == Some("first"),
        "the rename did not carry the bytes"
    );

    // A rename onto an existing file replaces it, as POSIX rename does; a
    // store that refused would diverge from `FsStore` (issue #292's sibling).
    store
        .write_atomic(&a, b"second")
        .map_err(|e| format!("write a again: {e}"))?;
    store
        .rename(&a, &b)
        .map_err(|e| format!("rename onto an existing file: {e}"))?;
    ensure!(
        store.read_to_string(&b).ok().as_deref() == Some("second"),
        "the rename did not replace the target's bytes"
    );

    // Missing and existing entries answer with the standard error kinds.
    let missing = store
        .remove_file(&root.join("missing.md"))
        .err()
        .map(|e| e.kind());
    ensure!(
        missing == Some(std::io::ErrorKind::NotFound),
        "remove_file on a missing file returned {missing:?}"
    );
    let existing = store.create_dir(&root).err().map(|e| e.kind());
    ensure!(
        existing == Some(std::io::ErrorKind::AlreadyExists),
        "create_dir on an existing folder returned {existing:?}"
    );

    // `same_file` is reflexive and never claims two spellings of two files
    // name one entry.
    ensure!(store.same_file(&b, &b), "same_file is not reflexive");
    ensure!(
        !store.same_file(&b, &root.join("c.md")),
        "same_file claims two files are one"
    );
    Ok(())
}

/// The flow the vault drives: create, write, rename, move, trash, restore.
fn vault_mutation_cycle(store: &Arc<dyn VaultStore>) -> Result<(), String> {
    seed(store, "Home.md", b"# Home\n\nSee [[Untitled]].\n")?;
    let v = Vault::open(Arc::clone(store)).map_err(|e| format!("open the vault: {e}"))?;
    ensure!(
        v.notes.len() == 1,
        "the seed indexed {} notes",
        v.notes.len()
    );

    // Create: the file lands in the store, and a reload indexes it once.
    let created = v
        .create_note_in("Untitled", "")
        .map_err(|e| format!("create_note_in: {e}"))?;
    ensure!(
        created == store.root().join("Untitled.md"),
        "create_note_in wrote {}",
        created.display()
    );
    ensure!(
        store.is_file(&created),
        "the created note is not in the store"
    );
    let mut v = Vault::open(Arc::clone(store)).map_err(|e| format!("reload: {e}"))?;
    ensure!(
        v.notes.len() == 2,
        "the reload indexed {} notes",
        v.notes.len()
    );
    let id = v
        .resolve("Untitled")
        .ok_or("the created note is not indexed")?;

    // Write: bytes and the index move together.
    let body = "# Untitled\n\nBack to [[Home]].\n";
    v.write_note(id, body)
        .map_err(|e| format!("write_note: {e}"))?;
    ensure!(
        store.read_to_string(&created).ok().as_deref() == Some(body),
        "write_note did not reach the store"
    );
    let home = v.resolve("Home").ok_or("Home is not indexed")?;
    ensure!(
        v.note(home).backlinks.contains(&id),
        "the reloaded index lost the new backlink"
    );

    // Rename in place: the store's spelling follows the note.
    let renamed = v
        .rename_note(id, "Journal entry")
        .map_err(|e| format!("rename_note: {e}"))?;
    ensure!(
        renamed == store.root().join("Journal entry.md"),
        "rename_note wrote {}",
        renamed.display()
    );
    ensure!(
        !store.exists(&created),
        "the old spelling survived the rename"
    );
    ensure!(
        store.is_file(&renamed),
        "the renamed note is not in the store"
    );

    // Move into a new folder: the note and the folder both follow.
    v.create_folder("", "Journal")
        .map_err(|e| format!("create_folder: {e}"))?;
    let moved = v
        .move_note(id, "Journal")
        .map_err(|e| format!("move_note: {e}"))?;
    ensure!(
        moved == store.root().join("Journal/Journal entry.md"),
        "move_note wrote {}",
        moved.display()
    );
    ensure!(
        v.folders().iter().any(|folder| folder == "Journal"),
        "the new folder is not in the index"
    );

    // Trash: a real move into the hidden slot, enumerated by the budget.
    let trash_rel = v
        .delete_note_to_trash(id, 1_700_000_000)
        .map_err(|e| format!("delete_note_to_trash: {e}"))?;
    ensure!(
        trash_rel == ".muninn-trash/1700000000/Journal/Journal entry.md",
        "the trash slot is {trash_rel}"
    );
    ensure!(
        store.is_file(&store.root().join(&trash_rel)),
        "the trashed note is not in the store"
    );
    ensure!(v.notes.len() == 1, "the trashed note is still indexed");
    ensure!(
        v.trash_size() == (1, body.len() as u64),
        "trash_size is {:?}",
        v.trash_size()
    );

    // Restore: a rename back plus a reload from the same store.
    let restored = v
        .restore_note(&trash_rel)
        .map_err(|e| format!("restore_note: {e}"))?;
    ensure!(
        restored == store.root().join("Journal/Journal entry.md"),
        "restore_note wrote {}",
        restored.display()
    );
    ensure!(
        v.trash_size() == (0, 0),
        "the trash budget did not drop the slot"
    );
    ensure!(v.notes.len() == 2, "the restored note is not indexed");
    let id = v
        .resolve("Journal entry")
        .ok_or("the restored note is not indexed")?;
    ensure!(
        v.note(id).source == body,
        "the restored note's bytes changed"
    );

    // Folder rename: the subtree and every note path follow.
    let target = v
        .rename_folder("Journal", "Diary")
        .map_err(|e| format!("rename_folder: {e}"))?;
    ensure!(
        target == store.root().join("Diary"),
        "rename_folder wrote {}",
        target.display()
    );
    ensure!(
        v.note(id).rel == "Diary/Journal entry.md",
        "the note rel is {}",
        v.note(id).rel
    );
    ensure!(
        store.is_file(&store.root().join("Diary/Journal entry.md")),
        "the renamed folder's note is not in the store"
    );
    Ok(())
}

/// A case-only rename flips the store's spelling, via the temp hop when the
/// store treats both spellings as one entry.
fn vault_case_only_rename(store: &Arc<dyn VaultStore>) -> Result<(), String> {
    seed(store, "leaves.md", b"# leaves\n")?;
    let mut v = Vault::open(Arc::clone(store)).map_err(|e| format!("open: {e}"))?;
    let id = v.resolve("leaves").ok_or("leaves is not indexed")?;

    let target = v
        .rename_note(id, "Leaves")
        .map_err(|e| format!("case-only rename: {e}"))?;
    ensure!(
        target == store.root().join("Leaves.md"),
        "the case-only rename wrote {}",
        target.display()
    );
    ensure!(
        v.note(id).rel == "Leaves.md",
        "the note rel is {}",
        v.note(id).rel
    );
    let names = child_names(store, store.root())?;
    ensure!(names == ["Leaves.md"], "read_dir(root) is {names:?}");
    ensure!(
        names.iter().all(|name| !name.starts_with(".muninn-tmp-")),
        "the temp hop left {names:?} behind"
    );
    ensure!(
        store
            .read_to_string(&store.root().join("Leaves.md"))
            .ok()
            .as_deref()
            == Some("# leaves\n"),
        "the case-only rename changed the bytes"
    );

    // The reload a restore or scan performs sees the new spelling.
    let reloaded = Vault::open(Arc::clone(store)).map_err(|e| format!("reload: {e}"))?;
    ensure!(
        reloaded
            .notes
            .first()
            .is_some_and(|note| note.rel == "Leaves.md"),
        "the reload did not see the new spelling"
    );
    Ok(())
}

/// A guarded write refuses an identity taken before another writer's change.
fn vault_guarded_write(store: &Arc<dyn VaultStore>) -> Result<(), String> {
    seed(store, "Note.md", b"# Note\n\nmine\n")?;
    let mut v = Vault::open(Arc::clone(store)).map_err(|e| format!("open: {e}"))?;
    let id = v.resolve("Note").ok_or("Note is not indexed")?;
    let expected = v.disk_state(id).map_err(|e| format!("disk_state: {e}"))?;

    // Another writer replaces the file with different bytes. The length and
    // the stamp both move, so a coarse timestamp cannot hide it.
    store
        .write_atomic(
            &store.root().join("Note.md"),
            b"# Note\n\ntheirs, much longer\n",
        )
        .map_err(|e| format!("external write: {e}"))?;
    let wrote = v
        .write_note_if_unmodified(id, "# Note\n\nmine again\n", expected)
        .map_err(|e| format!("write_note_if_unmodified: {e}"))?;
    ensure!(!wrote, "a stale identity wrote anyway");
    ensure!(
        store
            .read_to_string(&store.root().join("Note.md"))
            .ok()
            .as_deref()
            == Some("# Note\n\ntheirs, much longer\n"),
        "the refused write changed the store"
    );
    ensure!(
        v.note(id).source == "# Note\n\nmine\n",
        "the refused write changed the model"
    );

    // The current identity writes through.
    let expected = v.disk_state(id).map_err(|e| format!("disk_state: {e}"))?;
    let wrote = v
        .write_note_if_unmodified(id, "# Note\n\nmine\n", expected)
        .map_err(|e| format!("write_note_if_unmodified: {e}"))?;
    ensure!(wrote, "the current identity was refused");
    ensure!(
        store
            .read_to_string(&store.root().join("Note.md"))
            .ok()
            .as_deref()
            == Some("# Note\n\nmine\n"),
        "the accepted write did not reach the store"
    );
    Ok(())
}

/// The trash budget enumerates slots through the store and prunes oldest first.
fn vault_trash_budget(store: &Arc<dyn VaultStore>) -> Result<(), String> {
    seed(store, "Live.md", b"# Live\n")?;
    // One file in each of 501 timestamp slots, one past the entry budget, so a
    // delete has to prune the two oldest.
    for stamp in 0..501u64 {
        seed(store, &format!(".muninn-trash/{stamp}/Old.md"), b"x")?;
    }
    let mut v = Vault::open(Arc::clone(store)).map_err(|e| format!("open: {e}"))?;
    ensure!(
        v.trash_size() == (501, 501),
        "the seeded trash is {:?}",
        v.trash_size()
    );
    ensure!(
        !v.dirs.iter().any(|dir| dir.contains("muninn-trash")),
        "the hidden trash folder is in the vault's folder list"
    );

    let id = v.resolve("Live").ok_or("Live is not indexed")?;
    let rel = v
        .delete_note_to_trash(id, 1_700_000_000)
        .map_err(|e| format!("delete_note_to_trash: {e}"))?;
    ensure!(
        v.trash_size() == (500, 506),
        "the pruned trash is {:?}, not the new file plus 499 survivors",
        v.trash_size()
    );
    let trash = store.root().join(".muninn-trash");
    ensure!(!store.is_dir(&trash.join("0")), "slot 0 was not pruned");
    ensure!(!store.is_dir(&trash.join("1")), "slot 1 was not pruned");
    ensure!(store.is_dir(&trash.join("2")), "slot 2 was pruned");
    ensure!(
        store.is_file(&store.root().join(&rel)),
        "the new trash file is not in the store"
    );
    ensure!(v.notes.is_empty(), "the deleted note is still indexed");
    Ok(())
}

/// Write one file through the store, creating its folders first — the way the
/// vault creates a note, so the check does not depend on a store-only seed API.
fn seed(store: &Arc<dyn VaultStore>, rel: &str, bytes: &[u8]) -> Result<(), String> {
    let path = store.root().join(rel);
    if let Some(parent) = path.parent() {
        store
            .create_dir_all(parent)
            .map_err(|e| format!("create_dir_all({}): {e}", parent.display()))?;
    }
    store
        .write_atomic(&path, bytes)
        .map_err(|e| format!("write_atomic({}): {e}", path.display()))?;
    Ok(())
}

/// The sorted names of a directory's direct children.
fn child_names(store: &Arc<dyn VaultStore>, dir: &Path) -> Result<Vec<String>, String> {
    let entries = store
        .read_dir(dir)
        .map_err(|e| format!("read_dir({}): {e}", dir.display()))?;
    let mut names: Vec<String> = entries
        .into_iter()
        .map(|entry| entry.name.to_string_lossy().into_owned())
        .collect();
    names.sort();
    Ok(names)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{FsStore, MemoryStore};
    use crate::testing::TempVault;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn the_memory_store_satisfies_every_conformance_check() {
        assert_all(|| Arc::new(MemoryStore::new("/conformance-memory")));
    }

    /// The suite must not be memory-specific: the native store — the store every
    /// existing vault uses — has to pass the same checks with a fresh folder
    /// per call.
    #[test]
    fn the_native_store_satisfies_every_conformance_check() {
        let tmp = TempVault::new(&[]);
        let base = tmp.path().to_path_buf();
        let nth = AtomicUsize::new(0);
        assert_all(move || {
            let root = base.join(format!("store-{}", nth.fetch_add(1, Ordering::Relaxed)));
            std::fs::create_dir_all(&root).expect("fresh store root");
            Arc::new(FsStore::new(root))
        });
    }
}
