//! The watcher through a logical store (issue #470).
//!
//! The snapshot asks the vault's store rather than `std::fs`, so a vault whose
//! bytes live in memory is watched the same way a folder is — and a store that
//! does not claim a reliable stamp keeps the poll quiet instead of inventing
//! changes. Kept apart from the folder-backed tests so neither fixture grows
//! the other's module.

use std::path::Path;
use std::sync::Arc;

use muninn_core::{MemoryStore, Vault, VaultStore};

use super::{VaultSnapshot, snapshot};

/// A vault whose bytes live in a logical store, seeded through its writer.
fn memory_vault(files: &[(&str, &[u8])]) -> (Arc<MemoryStore>, Vault) {
    muninn_core::testing::memory_vault("/watch-logical", files)
}

#[test]
fn a_logical_store_snapshot_follows_the_store_not_the_filesystem() {
    let (store, vault) = memory_vault(&[("Alpha.md", b"# Alpha\n")]);
    let first = snapshot(&vault);
    let alpha = first.note("Alpha.md").expect("Alpha is in the snapshot");
    assert_eq!(alpha.1, 8, "the store reported the file's length");

    // A same-length write made straight through the store, the way another
    // writer's bytes arrive: the logical stamp moves, so the diff sees it.
    store.put_file("Alpha.md", b"# Alphb\n");
    let second = snapshot(&vault);
    let moved = second.note("Alpha.md").expect("Alpha is still there");
    assert_eq!(moved.1, 8, "the rewrite kept the length");
    assert_ne!(
        alpha, moved,
        "a same-length store write is still a change the watcher can see"
    );

    // A delete through the store is a missing file, not an error.
    store
        .remove_file(&store.root().join("Alpha.md"))
        .expect("remove");
    assert_eq!(snapshot(&vault).note("Alpha.md"), None);
}

/// A store that leaves the capability flags at their conservative default,
/// as the OPFS mirror, the sync mirrors and a future SAF store do.
struct NoStamp(Arc<dyn VaultStore>);

impl VaultStore for NoStamp {
    fn root(&self) -> &Path {
        self.0.root()
    }

    // `capabilities` keeps the trait's all-false default on purpose.

    fn read_to_string(&self, path: &Path) -> std::io::Result<String> {
        self.0.read_to_string(path)
    }

    fn read_bytes(&self, path: &Path) -> std::io::Result<Vec<u8>> {
        self.0.read_bytes(path)
    }

    fn write_atomic(&self, path: &Path, bytes: &[u8]) -> std::io::Result<()> {
        self.0.write_atomic(path, bytes)
    }

    fn rename(&self, from: &Path, to: &Path) -> std::io::Result<()> {
        self.0.rename(from, to)
    }

    fn remove_file(&self, path: &Path) -> std::io::Result<()> {
        self.0.remove_file(path)
    }

    fn create_dir(&self, path: &Path) -> std::io::Result<()> {
        self.0.create_dir(path)
    }

    fn create_dir_all(&self, path: &Path) -> std::io::Result<()> {
        self.0.create_dir_all(path)
    }

    fn remove_dir(&self, path: &Path) -> std::io::Result<()> {
        self.0.remove_dir(path)
    }

    fn remove_dir_all(&self, path: &Path) -> std::io::Result<()> {
        self.0.remove_dir_all(path)
    }

    fn read_dir(&self, path: &Path) -> std::io::Result<Vec<muninn_core::StoreEntry>> {
        self.0.read_dir(path)
    }

    fn metadata(&self, path: &Path) -> std::io::Result<muninn_core::StoreMeta> {
        self.0.metadata(path)
    }

    fn symlink_metadata(&self, path: &Path) -> std::io::Result<muninn_core::StoreMeta> {
        self.0.symlink_metadata(path)
    }

    fn same_file(&self, a: &Path, b: &Path) -> bool {
        self.0.same_file(a, b)
    }

    fn canonicalize(&self, path: &Path) -> std::io::Result<std::path::PathBuf> {
        self.0.canonicalize(path)
    }
}

#[test]
fn a_store_without_a_claimed_stamp_keeps_the_watcher_quiet() {
    let (store, _) = memory_vault(&[("Alpha.md", b"# Alpha\n")]);
    let quiet: Arc<dyn VaultStore> = Arc::new(NoStamp(Arc::clone(&store) as Arc<dyn VaultStore>));
    let vault = Vault::open(quiet).expect("memory vault over the wrapper");

    // The store can answer every call, but it does not claim a stamp, so there
    // is nothing honest to diff: the snapshot is empty and every comparison is
    // a no-op instead of a false "changed".
    let snap = snapshot(&vault);
    assert!(snap.notes.is_empty(), "notes: {:?}", snap.notes);
    assert!(snap.dirs.is_empty(), "dirs: {:?}", snap.dirs);
    assert_eq!(snap, VaultSnapshot::default());
}
