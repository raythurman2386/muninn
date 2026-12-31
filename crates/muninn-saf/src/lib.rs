//! A [`VaultStore`] over a Storage Access Framework tree.
//!
//! Android does not hand an app a path for a user-chosen folder: it hands a
//! `content://` tree URI and a document provider answers by document id. This
//! crate is the Rust half of that contract. [`SafStore`] keeps a **synthetic**
//! root (`/android-saf/<stable id of the tree URI>`) so the vault model, the
//! crash-recovery store and the lock high-water record keep a stable identity
//! across process death, while every byte still travels through a
//! [`SafBackend`] that speaks document ids.
//!
//! The backend is the only Android-specific part. It is implemented twice:
//!
//! - [`muninn-android-saf`](https://docs.rs/muninn-android-saf) calls the Kotlin
//!   `dev.muninn.SafVault` wrapper over `ContentResolver`/`DocumentsContract`
//!   through JNI on a device.
//! - this crate's tests use a small in-memory backend, which is why `cargo
//!   test -p muninn-saf` exercises the whole store contract on a host.
//!
//! # What a SAF tree cannot promise
//!
//! The store reports the conservative [`StoreCapabilities`] — all four flags
//! false — and the callers that care act on that rather than pretending:
//!
//! - **no atomic replace**: [`SafStore::write_atomic`] rewrites the document in
//!   place (`openFileDescriptor(uri, "wt")`). A reader can see a torn file and a
//!   crash can leave one; the vault's recovery copy is the safety net, not a
//!   temp-file rename.
//! - **no reliable mtime**: providers report whole seconds, zero, or nothing.
//!   The external-change watcher therefore takes an empty snapshot and never
//!   claims it saw an edit.
//! - **no change notify**: there is no `ContentObserver`, so a reload is the
//!   explicit **Refresh** action, which drops the cache with
//!   [`SafStore::invalidate`] and re-lists every folder.
//! - **no local path**: the synthetic root is an identifier. `std::fs` on it
//!   reads the wrong place, so hosts must not hand it to a file manager or a
//!   shell. Attachments open through `ACTION_VIEW` with
//!   [`SafStore::document_id`]; there is no "Reveal".
//!
//! Document providers are also the reason [`SafStore::rename`] is not POSIX
//! `rename(2)`: a move across folders is a copy followed by a delete, and
//! replacing an existing target writes the target before removing the source.
//! A cross-folder folder move is not transactional: if the provider fails part
//! way through, the target can keep the children copied so far and the source
//! is left in place. Nothing is rolled back; a retry is safe only after the
//! operator reconciles the two folders.
//!
//! # Provider flags
//!
//! `DocumentsContract` advertises what a document supports. The store checks
//! [`FLAG_SUPPORTS_WRITE`], [`FLAG_SUPPORTS_RENAME`], [`FLAG_SUPPORTS_DELETE`]
//! and [`FLAG_DIR_SUPPORTS_CREATE`] before a mutation and answers
//! [`io::ErrorKind::PermissionDenied`] when the provider does not offer it.
//!
//! Children marked [`FLAG_PARTIAL`] (a provider is still fetching them) stay
//! out of [`VaultStore::read_dir`] until a later listing reports them complete,
//! and reading one is [`io::ErrorKind::WouldBlock`]. The store owns that
//! decision: the Kotlin bridge returns the flag with the row instead of hiding
//! the row, so a fresh listing can clear the cached bit. A listing is also
//! authoritative for the folder it names: a path the provider no longer returns
//! is dropped from the cache, so an external rename cannot leave a stale
//! `exists` answer behind. [`SafStore::invalidate`] drops the whole cache for a
//! host that wants an explicit refresh.

#![forbid(unsafe_code)]

use std::collections::{HashMap, HashSet};
use std::io;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::{Duration, UNIX_EPOCH};

use muninn_core::{EntryKind, StoreCapabilities, StoreEntry, StoreMeta, VaultStore};

/// The provider says this document can be written in place.
pub const FLAG_SUPPORTS_WRITE: u64 = 1 << 1;
/// The provider says this document can be deleted.
pub const FLAG_SUPPORTS_DELETE: u64 = 1 << 2;
/// The provider says children can be created under this directory.
pub const FLAG_DIR_SUPPORTS_CREATE: u64 = 1 << 3;
/// The provider says this document can be renamed.
pub const FLAG_SUPPORTS_RENAME: u64 = 1 << 6;
/// The provider is still fetching this document; its bytes are incomplete.
pub const FLAG_PARTIAL: u64 = 1 << 13;

/// `DocumentsContract.Document.MIME_TYPE_DIR`: the one MIME type that marks a
/// folder. A manifest or a provider may spell it no other way.
pub const SAF_DIRECTORY_MIME: &str = "vnd.android.document/directory";

/// The persisted grant allows reading the tree.
pub const GRANT_READ: u32 = 1;
/// The persisted grant allows writing the tree.
pub const GRANT_WRITE: u32 = 2;

/// Fields in one directory row from the JNI bridge. Kotlin's `SafVault.encode`
/// writes exactly this many NUL-separated fields; the workspace test
/// `saf_bridge_wire_rows_match_the_rust_reader` pins both halves.
pub const SAF_ENTRY_FIELDS: usize = 6;

/// Fields in one stat row from the JNI bridge. Kotlin's `SafVault.Tree.stat`
/// writes exactly this many NUL-separated fields; the same wire test pins both.
pub const SAF_STAT_FIELDS: usize = 4;

/// One direct child of a directory document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SafEntry {
    /// The provider's document id (the `documentId` part of the URI).
    pub id: String,
    /// The displayed file name, not a path.
    pub name: String,
    /// The provider's MIME type; `vnd.android.document/directory` for a folder.
    pub mime: String,
    /// True for a folder.
    pub is_dir: bool,
    /// `COLUMN_SIZE`; unknown sizes are reported as zero.
    pub size: u64,
    /// `COLUMN_LAST_MODIFIED` in Unix milliseconds, when the provider has one.
    pub modified_ms: Option<i64>,
    /// `COLUMN_FLAGS`, checked against the `FLAG_*` constants above.
    pub flags: u64,
}

impl SafEntry {
    /// Parse one row from the JNI bridge:
    /// `id\0name\0mime\0flags\0size\0lastModified` in base 10.
    ///
    /// The separator is NUL because a POSIX file name cannot contain it, so a
    /// display name cannot forge a field boundary. A row with the wrong field
    /// count is [`io::ErrorKind::InvalidData`]. This parser and Kotlin's
    /// `SafVault.encode` are one pair: the workspace test
    /// `saf_bridge_wire_rows_match_the_rust_reader` compares the field count and
    /// order on both sides, so changing either half without the other fails it.
    ///
    /// # Errors
    ///
    /// Returns `InvalidData` when the bridge sends a malformed row.
    pub fn from_row(row: &str) -> io::Result<SafEntry> {
        let fields: Vec<&str> = row.split('\0').collect();
        if fields.len() != SAF_ENTRY_FIELDS {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "the Android SAF bridge returned a malformed directory row",
            ));
        }
        Ok(SafEntry {
            id: fields[0].to_owned(),
            name: fields[1].to_owned(),
            mime: fields[2].to_owned(),
            is_dir: fields[2] == SAF_DIRECTORY_MIME,
            size: fields[4].parse().unwrap_or(0),
            modified_ms: fields[5].parse::<i64>().ok().filter(|stamp| *stamp > 0),
            flags: fields[3].parse().unwrap_or(0),
        })
    }
}

/// Metadata for one document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SafStat {
    /// True for a folder.
    pub is_dir: bool,
    /// `COLUMN_SIZE`; unknown sizes are reported as zero.
    pub size: u64,
    /// `COLUMN_LAST_MODIFIED` in Unix milliseconds, when the provider has one.
    pub modified_ms: Option<i64>,
    /// `COLUMN_FLAGS`, checked against the `FLAG_*` constants above.
    pub flags: u64,
}

impl SafStat {
    /// Parse one stat row from the JNI bridge:
    /// `isDir(0|1)\0flags\0size\0lastModified` in base 10.
    ///
    /// # Errors
    ///
    /// Returns `InvalidData` when the bridge sends a malformed row.
    pub fn from_row(row: &str) -> io::Result<SafStat> {
        let fields: Vec<&str> = row.split('\0').collect();
        if fields.len() != SAF_STAT_FIELDS {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "the Android SAF bridge returned a malformed document row",
            ));
        }
        Ok(SafStat {
            is_dir: fields[0] == "1",
            size: fields[2].parse().unwrap_or(0),
            modified_ms: fields[3].parse::<i64>().ok().filter(|stamp| *stamp > 0),
            flags: fields[1].parse().unwrap_or(0),
        })
    }
}

/// The byte-level document operations a SAF tree provider offers.
///
/// Every method takes or returns a document id, never a URI or a path: the
/// backend owns the tree URI and calls `buildDocumentUriUsingTree` itself.
/// Implementations must be thread-safe; the store is shared by the UI thread
/// and the sync/import workers.
///
/// Errors are ordinary [`io::Error`]s. A missing document must be
/// [`io::ErrorKind::NotFound`], a provider refusal
/// [`io::ErrorKind::PermissionDenied`], and a provider that is still loading a
/// document [`io::ErrorKind::WouldBlock`].
pub trait SafBackend: Send + Sync {
    /// The document id of the selected tree's root folder.
    fn root_id(&self) -> &str;

    /// List the direct children of `parent_id`.
    fn list(&self, parent_id: &str) -> io::Result<Vec<SafEntry>>;

    /// Read one document's bytes.
    fn read(&self, id: &str) -> io::Result<Vec<u8>>;

    /// Replace one document's bytes **in place** (no temp document exists).
    fn write(&self, id: &str, bytes: &[u8]) -> io::Result<()>;

    /// Create a file or folder named `name` under `parent_id`.
    fn create(&self, parent_id: &str, name: &str, is_dir: bool) -> io::Result<SafEntry>;

    /// Rename one document in place and return its (possibly new) id.
    fn rename(&self, id: &str, name: &str) -> io::Result<String>;

    /// Delete one document.
    fn delete(&self, id: &str) -> io::Result<()>;

    /// Read one document's metadata.
    fn stat(&self, id: &str) -> io::Result<SafStat>;
}

/// A [`VaultStore`] over one SAF tree.
///
/// The root is synthetic and derived from `tree_uri`, so a vault opened from
/// the same tree after a relaunch keeps the same recovery and lock-rev keys.
/// The relative-path to document-id map is a cache: a path the vault has never
/// asked about is resolved by one provider query per missing folder level, and
/// every child of that folder joins the cache in the same pass.
pub struct SafStore {
    root: PathBuf,
    tree_uri: String,
    backend: Arc<dyn SafBackend>,
    cache: RwLock<Cache>,
}

#[derive(Debug, Default)]
struct Cache {
    /// Vault-relative path (`""` is the root) to document id.
    by_path: HashMap<String, String>,
    /// Document id to the same vault-relative path.
    by_id: HashMap<String, String>,
    /// Last flags a listing or stat reported for a document.
    flags: HashMap<String, u64>,
    /// Whether a listing or stat reported the document as a folder.
    kinds: HashMap<String, bool>,
}

/// What one complete folder listing claims, used to tell an external rename
/// (safe to re-bind) from a forged alias (refused).
struct ListingClaims<'a> {
    /// Every vault-relative path the listing claims.
    claimed: &'a HashSet<String>,
    /// Ids the listing repeats under more than one row; never followed.
    duplicates: &'a HashSet<String>,
}

impl SafStore {
    /// A store over `backend`, whose root is labelled by `tree_uri`.
    ///
    /// `tree_uri` is the tree's identity, not a path: Android's tree grants are
    /// per URI. The synthetic root is stable for it across process death.
    #[must_use]
    pub fn new(backend: Arc<dyn SafBackend>, tree_uri: impl Into<String>) -> SafStore {
        let tree_uri = tree_uri.into();
        let root = synthetic_root(&tree_uri);
        let root_id = backend.root_id().to_owned();
        let mut cache = Cache::default();
        cache.by_path.insert(String::new(), root_id.clone());
        cache.by_id.insert(root_id, String::new());
        SafStore {
            root,
            tree_uri,
            backend,
            cache: RwLock::new(cache),
        }
    }

    /// The tree URI this store serves.
    #[must_use]
    pub fn tree_uri(&self) -> &str {
        &self.tree_uri
    }

    /// The backend, for a host that needs the grant or the picker again.
    #[must_use]
    pub fn backend(&self) -> &Arc<dyn SafBackend> {
        &self.backend
    }

    /// The provider's document id for `path`, resolving folders from the
    /// provider when the cache does not know them yet.
    ///
    /// This is for a host that hands one document to another app: Android's
    /// `ACTION_VIEW` takes a document URI under the tree, not a synthetic
    /// path. The id is provider data and is only meaningful with this store's
    /// tree URI; it is never a local path.
    ///
    /// # Errors
    ///
    /// A path outside the vault is [`io::ErrorKind::InvalidInput`]; a document
    /// the provider no longer returns is [`io::ErrorKind::NotFound`].
    pub fn document_id(&self, path: &Path) -> io::Result<String> {
        self.resolve(&self.rel_of(path)?)
    }

    /// Drop every cached path, id and flag except the root.
    ///
    /// The next operation lists from the provider again. Settings › Vaults'
    /// **Refresh** action calls this and then re-indexes the vault; the store
    /// never triggers it itself. A plain folder listing already prunes the
    /// paths that folder no longer contains, so this is only needed when a host
    /// wants to distrust the whole cache at once.
    pub fn invalidate(&self) {
        let root_id = self.backend.root_id().to_owned();
        let mut cache = self.cache_write();
        cache.by_path.clear();
        cache.by_id.clear();
        cache.flags.clear();
        cache.kinds.clear();
        cache.by_path.insert(String::new(), root_id.clone());
        cache.by_id.insert(root_id, String::new());
    }

    fn cache_read(&self) -> std::sync::RwLockReadGuard<'_, Cache> {
        self.cache
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn cache_write(&self) -> std::sync::RwLockWriteGuard<'_, Cache> {
        self.cache
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The vault-relative spelling of `path`, validated against the root.
    fn rel_of(&self, path: &Path) -> io::Result<String> {
        let relative = path.strip_prefix(&self.root).map_err(|_| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("{} is outside the SAF vault root", path.display()),
            )
        })?;
        let mut parts = Vec::new();
        for component in relative.components() {
            match component {
                Component::Normal(part) => match part.to_str() {
                    Some(part) if !part.is_empty() => parts.push(part),
                    _ => {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidInput,
                            format!("{} is not a UTF-8 SAF path", path.display()),
                        ));
                    }
                },
                Component::CurDir => {}
                Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        format!("{} escapes the SAF vault root", path.display()),
                    ));
                }
            }
        }
        Ok(parts.join("/"))
    }

    fn path_for(&self, rel: &str) -> PathBuf {
        let mut path = self.root.clone();
        for part in rel.split('/').filter(|part| !part.is_empty()) {
            path.push(part);
        }
        path
    }

    fn id_at(&self, rel: &str) -> Option<String> {
        self.cache_read().by_path.get(rel).cloned()
    }

    /// Register every child a listing or a create returned and return the rows
    /// a caller may use.
    ///
    /// Two things make the cache safe against untrusted provider rows:
    ///
    /// - A display name is provider data. A name that is empty, is `.`/`..` or
    ///   contains a separator could forge a path outside the root or a second
    ///   spelling of one entry; such an entry is left out of the cache and the
    ///   listing rather than followed.
    /// - A document id is also provider data. An id already bound to a
    ///   different path — most importantly the root's own id, which is bound to
    ///   `""` — denotes that same document. Following the row would let a forged
    ///   child resolve to the root id, and `remove_file`/`write_atomic` would
    ///   then delete or overwrite the user's whole tree. Such a row is skipped,
    ///   unless this one listing proves the old spelling is gone (a rename) and
    ///   the id is not claimed twice; the root id is never re-bound.
    ///
    /// A listing is also authoritative for the folder it names: a cached direct
    /// child the listing no longer returns (an external rename or delete) is
    /// dropped here together with everything cached under it, so `exists` and
    /// autosave cannot keep writing through a stale path. A fresh listing that
    /// reports [`FLAG_PARTIAL`] again replaces the old flags, which is what lets
    /// a later complete listing clear the bit.
    fn cache_children(&self, parent_rel: &str, entries: &[SafEntry]) -> Vec<SafEntry> {
        let root_id = self.backend.root_id().to_owned();
        let (claimed, duplicates) = listing_claims(parent_rel, entries);
        let mut cache = self.cache_write();
        let mut accepted: Vec<SafEntry> = Vec::with_capacity(entries.len());
        let mut seen: HashSet<String> = HashSet::with_capacity(entries.len());
        for entry in entries {
            if let Some(rel) = Self::cache_one(
                &mut cache,
                &root_id,
                parent_rel,
                entry,
                Some(ListingClaims {
                    claimed: &claimed,
                    duplicates: &duplicates,
                }),
            ) {
                seen.insert(rel);
                accepted.push(entry.clone());
            }
        }
        prune_children(&mut cache, parent_rel, &seen);
        accepted
    }

    /// Bind one row into `cache` and return its relative path, or `None` when
    /// its name or id is not safe to follow.
    ///
    /// `listing` is the claiming context when the row came from a full folder
    /// listing. A row outside one (a single `create` result) can never re-bind
    /// an id, because one row does not prove the old spelling disappeared. In a
    /// listing, a re-bind is allowed only when the old spelling belonged to the
    /// same parent and this listing no longer claims it — that is an external
    /// rename. The root id is never re-bound: that is the forged-child case.
    fn cache_one(
        cache: &mut Cache,
        root_id: &str,
        parent_rel: &str,
        entry: &SafEntry,
        listing: Option<ListingClaims<'_>>,
    ) -> Option<String> {
        if !valid_name(&entry.name) || entry.id == root_id {
            return None;
        }
        let rel = child_rel(parent_rel, &entry.name);
        if let Some(known) = cache.by_id.get(&entry.id).cloned()
            && known != rel
        {
            let claims = listing?;
            if known.is_empty()
                || claims.duplicates.contains(&entry.id)
                || claims.claimed.contains(&known)
                || !is_direct_child(parent_rel, &known)
            {
                return None;
            }
            // The provider renamed the document: the old spelling is absent
            // from this listing, so drop it and any descendants cached under a
            // renamed folder before binding the new spelling.
            cache.by_path.remove(&known);
            drop_cached_subtree(cache, &known);
        }
        if let Some(old_id) = cache.by_path.get(&rel).cloned()
            && old_id != entry.id
        {
            // The folder now has a new document under this name. Never drop
            // the root's mapping, whatever a provider claims.
            if old_id == root_id {
                return None;
            }
            cache.by_id.remove(&old_id);
            cache.flags.remove(&old_id);
            cache.kinds.remove(&old_id);
        }
        cache.by_path.insert(rel.clone(), entry.id.clone());
        cache.by_id.insert(entry.id.clone(), rel.clone());
        cache.flags.insert(entry.id.clone(), entry.flags);
        cache.kinds.insert(entry.id.clone(), entry.is_dir);
        Some(rel)
    }

    /// Register one entry a create returned, for a file or a folder.
    ///
    /// Keep a just-created document only when the provider stored the exact
    /// requested name and its id is fresh. An id equal to the backend root or
    /// one this store already knows names an existing document, so a rejected
    /// row is returned as [`io::ErrorKind::InvalidData`] without deleting that
    /// document. Only a genuinely fresh, non-root document whose name or path
    /// is rejected is cleaned up with a best-effort delete.
    fn accept_created(&self, parent_rel: &str, name: &str, entry: &SafEntry) -> io::Result<()> {
        let fresh = !entry.id.is_empty()
            && entry.id != self.backend.root_id()
            && !self.cache_read().by_id.contains_key(&entry.id);
        if entry.name != name {
            if fresh {
                let _ = self.backend.delete(&entry.id);
            }
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "Android created '{name}' as '{}'; the vault needs exact file names",
                    entry.name
                ),
            ));
        }
        if !self.cache_entry(parent_rel, entry) {
            // A known id collision or root id is rejected with no provider I/O;
            // deleting it would remove a document the vault already owns.
            if fresh {
                let _ = self.backend.delete(&entry.id);
            }
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "Android returned a created document whose id already names another path: {}",
                    entry.id
                ),
            ));
        }
        Ok(())
    }

    fn cache_entry(&self, parent_rel: &str, entry: &SafEntry) -> bool {
        let root_id = self.backend.root_id().to_owned();
        let mut cache = self.cache_write();
        Self::cache_one(&mut cache, &root_id, parent_rel, entry, None).is_some()
    }

    /// List a folder and best-effort recover legacy `.excalidraw.json` names
    /// before caching or returning the rows.
    fn list_with_recovery(&self, parent_id: &str) -> io::Result<Vec<SafEntry>> {
        let mut entries = self.backend.list(parent_id)?;
        self.recover_legacy_boards(&mut entries);
        Ok(entries)
    }

    /// One-time best-effort recovery for boards created by 0.18.0 SAF vaults
    /// as `<name>.excalidraw.json`: rename to `<name>.excalidraw` only when
    /// the target name is absent from this same listing.
    ///
    /// A folder, a partial entry, a provider without `FLAG_SUPPORTS_RENAME`
    /// and a failed rename all leave the original row untouched. Nothing here
    /// deletes a document or overwrites an existing target; a successful
    /// rename updates the row so the listing and cache use the new name and id.
    fn recover_legacy_boards(&self, entries: &mut [SafEntry]) {
        let mut names: HashSet<String> = entries
            .iter()
            .map(|entry| entry.name.to_lowercase())
            .collect();
        for entry in entries.iter_mut() {
            if entry.is_dir
                || entry.flags & FLAG_PARTIAL != 0
                || entry.flags & FLAG_SUPPORTS_RENAME == 0
            {
                continue;
            }
            let Some(stem) = entry.name.strip_suffix(".excalidraw.json") else {
                continue;
            };
            if stem.is_empty() {
                continue;
            }
            let target = format!("{stem}.excalidraw");
            let target_key = target.to_lowercase();
            if !valid_name(&entry.name) || !valid_name(&target) || names.contains(&target_key) {
                continue;
            }
            if let Ok(new_id) = self.backend.rename(&entry.id, &target) {
                entry.id = new_id;
                entry.name = target;
                names.insert(target_key);
            }
        }
    }

    fn forget(&self, rel: &str, id: &str) {
        let mut cache = self.cache_write();
        cache.by_path.remove(rel);
        cache.by_id.remove(id);
        cache.flags.remove(id);
        cache.kinds.remove(id);
    }

    /// Re-key a renamed entry and, for a folder, its whole cached subtree.
    fn rekey(&self, from_rel: &str, to_rel: &str, old_id: &str, new_id: &str) {
        let mut cache = self.cache_write();
        let mut moves: Vec<(String, String)> = cache
            .by_path
            .iter()
            .filter(|(rel, _)| *rel == from_rel || rel.starts_with(&format!("{from_rel}/")))
            .map(|(rel, _)| (rel.clone(), rel.replacen(from_rel, to_rel, 1)))
            .collect();
        moves.sort();
        for (old, new) in moves {
            if let Some(id) = cache.by_path.remove(&old) {
                cache.by_path.insert(new.clone(), id.clone());
                cache.by_id.insert(id, new);
            }
        }
        if old_id != new_id {
            cache.by_id.remove(old_id);
            cache.by_path.insert(to_rel.to_owned(), new_id.to_owned());
            cache.by_id.insert(new_id.to_owned(), to_rel.to_owned());
            if let Some(flags) = cache.flags.remove(old_id) {
                cache.flags.insert(new_id.to_owned(), flags);
            }
            if let Some(is_dir) = cache.kinds.remove(old_id) {
                cache.kinds.insert(new_id.to_owned(), is_dir);
            }
        }
    }

    /// Resolve `rel` to a document id, listing each missing folder once.
    fn resolve(&self, rel: &str) -> io::Result<String> {
        if rel.is_empty() {
            return Ok(self.backend.root_id().to_owned());
        }
        if let Some(id) = self.id_at(rel) {
            return Ok(id);
        }
        let mut prefix = String::new();
        for part in rel.split('/') {
            if part.is_empty() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("{rel} has an empty path segment"),
                ));
            }
            let child = if prefix.is_empty() {
                part.to_owned()
            } else {
                format!("{prefix}/{part}")
            };
            if self.id_at(&child).is_none() {
                let parent_id = if prefix.is_empty() {
                    self.backend.root_id().to_owned()
                } else {
                    self.id_at(&prefix).ok_or_else(|| not_found(&prefix))?
                };
                let entries = self.list_with_recovery(&parent_id)?;
                // The listing also prunes paths under this folder that the
                // provider no longer returns; the return value is for
                // `read_dir`, which needs the row flags.
                let _ = self.cache_children(&prefix, &entries);
            }
            if self.id_at(&child).is_none() {
                return Err(not_found(&child));
            }
            prefix = child;
        }
        self.id_at(rel).ok_or_else(|| not_found(rel))
    }

    fn stat_id(&self, id: &str) -> io::Result<SafStat> {
        let stat = self.backend.stat(id)?;
        let mut cache = self.cache_write();
        cache.flags.insert(id.to_owned(), stat.flags);
        cache.kinds.insert(id.to_owned(), stat.is_dir);
        Ok(stat)
    }

    /// The document's folder bit and provider flags, from the last listing or
    /// stat when that listing already answered both.
    ///
    /// A vault scan lists every folder and then reads every note; consulting
    /// the listing cache here is what keeps that scan at one query per folder
    /// instead of an extra stat per note.
    fn kind_and_flags(&self, id: &str) -> io::Result<(bool, u64)> {
        {
            let cache = self.cache_read();
            if let (Some(flags), Some(is_dir)) = (cache.flags.get(id), cache.kinds.get(id)) {
                return Ok((*is_dir, *flags));
            }
        }
        let stat = self.stat_id(id)?;
        Ok((stat.is_dir, stat.flags))
    }

    fn flags_of(&self, id: &str) -> io::Result<u64> {
        if let Some(flags) = self.cache_read().flags.get(id) {
            return Ok(*flags);
        }
        Ok(self.stat_id(id)?.flags)
    }

    fn require_flag(&self, id: &str, flag: u64, action: &str) -> io::Result<()> {
        if self.flags_of(id)? & flag != 0 {
            Ok(())
        } else {
            Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!(
                    "this Android document provider does not support {action} for document {id}"
                ),
            ))
        }
    }

    fn split(rel: &str) -> io::Result<(&str, &str)> {
        match rel.rsplit_once('/') {
            Some((parent, name)) if !name.is_empty() => Ok((parent, name)),
            Some(_) => Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("{rel} has an empty file name"),
            )),
            None if !rel.is_empty() => Ok(("", rel)),
            None => Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "the SAF vault root is not a file name",
            )),
        }
    }

    /// Recursively move a folder that the provider cannot rename into place.
    ///
    /// A cross-folder move is a copy followed by a delete, never POSIX
    /// `rename(2)`, and it is not transactional: if a provider call fails part
    /// way through, the target folder keeps the children copied so far and the
    /// source folder is left in place. Nothing is rolled back.
    fn move_folder(&self, from_rel: &str, to_rel: &str) -> io::Result<()> {
        if !from_rel.is_empty()
            && (to_rel == from_rel || to_rel.starts_with(&format!("{from_rel}/")))
        {
            // Moving A into A/Sub would create A/Sub/A and copy the subtree into
            // itself, duplicating every document. Refuse before touching either
            // side.
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!(
                    "cannot move {} into itself at {}",
                    self.path_for(from_rel).display(),
                    self.path_for(to_rel).display()
                ),
            ));
        }
        if self.resolve(to_rel).is_ok() {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                format!("{} already exists", self.path_for(to_rel).display()),
            ));
        }
        self.create_dir(&self.path_for(to_rel))?;
        let children = self.read_dir(&self.path_for(from_rel))?;
        for child in children {
            let name = child.name.to_string_lossy();
            let source = if from_rel.is_empty() {
                name.to_string()
            } else {
                format!("{from_rel}/{name}")
            };
            let target = format!("{to_rel}/{name}");
            self.rename(&self.path_for(&source), &self.path_for(&target))?;
        }
        self.remove_dir(&self.path_for(from_rel))
    }

    /// Purge a folder's cached subtree before a recursive removal.
    fn forget_subtree(&self, rel: &str, id: &str) {
        let prefix = format!("{rel}/");
        let mut cache = self.cache_write();
        let stale: Vec<String> = cache
            .by_path
            .keys()
            .filter(|path| *path == rel || path.starts_with(&prefix))
            .cloned()
            .collect();
        for path in stale {
            if let Some(id) = cache.by_path.remove(&path) {
                cache.by_id.remove(&id);
                cache.flags.remove(&id);
                cache.kinds.remove(&id);
            }
        }
        cache.by_id.remove(id);
        cache.flags.remove(id);
        cache.kinds.remove(id);
    }
}

/// The paths a listing claims and the ids it repeats. An id claimed under two
/// names is an alias, not a rename, and is never followed.
fn listing_claims(parent_rel: &str, entries: &[SafEntry]) -> (HashSet<String>, HashSet<String>) {
    let mut claimed = HashSet::with_capacity(entries.len());
    let mut ids: HashSet<&str> = HashSet::with_capacity(entries.len());
    let mut duplicates = HashSet::new();
    for entry in entries {
        if valid_name(&entry.name) {
            claimed.insert(child_rel(parent_rel, &entry.name));
        }
        if !ids.insert(entry.id.as_str()) {
            duplicates.insert(entry.id.clone());
        }
    }
    (claimed, duplicates)
}

/// Forget every direct child of `parent_rel` the listing did not claim, with
/// everything cached under it. The listing is authoritative for this folder, so
/// an external rename or delete must not leave a stale path resolvable.
fn prune_children(cache: &mut Cache, parent_rel: &str, seen: &HashSet<String>) {
    let prefix = if parent_rel.is_empty() {
        String::new()
    } else {
        format!("{parent_rel}/")
    };
    let stale: Vec<String> = cache
        .by_path
        .keys()
        .filter(|rel| {
            rel.starts_with(&prefix)
                && rel.as_str() != parent_rel
                && rel
                    .strip_prefix(&prefix)
                    .is_some_and(|rest| !rest.is_empty() && !rest.contains('/'))
                && !seen.contains(rel.as_str())
        })
        .cloned()
        .collect();
    for rel in stale {
        if let Some(id) = cache.by_path.remove(&rel) {
            cache.by_id.remove(&id);
            cache.flags.remove(&id);
            cache.kinds.remove(&id);
        }
        drop_cached_subtree(cache, &rel);
    }
}

/// Forget everything cached under `rel/` (not `rel` itself) and its ids.
fn drop_cached_subtree(cache: &mut Cache, rel: &str) {
    let subtree = format!("{rel}/");
    let stale_ids: Vec<String> = cache
        .by_path
        .iter()
        .filter(|(path, _)| path.starts_with(&subtree))
        .map(|(_, id)| id.clone())
        .collect();
    cache.by_path.retain(|path, _| !path.starts_with(&subtree));
    for id in stale_ids {
        cache.by_id.remove(&id);
        cache.flags.remove(&id);
        cache.kinds.remove(&id);
    }
}

impl VaultStore for SafStore {
    fn root(&self) -> &Path {
        &self.root
    }

    /// Every flag stays `false` on purpose: see the crate docs and
    /// [`StoreCapabilities`]. A caller that reads these flags (the
    /// external-change watcher today) falls back to an empty snapshot instead
    /// of inventing a change a provider cannot prove.
    fn capabilities(&self) -> StoreCapabilities {
        StoreCapabilities::default()
    }

    fn read_to_string(&self, path: &Path) -> io::Result<String> {
        let bytes = self.read_bytes(path)?;
        String::from_utf8(bytes).map_err(|error| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("{} is not valid UTF-8: {error}", path.display()),
            )
        })
    }

    fn read_bytes(&self, path: &Path) -> io::Result<Vec<u8>> {
        let rel = self.rel_of(path)?;
        if rel.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::IsADirectory,
                "the SAF vault root is a folder",
            ));
        }
        let id = self.resolve(&rel)?;
        let (is_dir, flags) = self.kind_and_flags(&id)?;
        if is_dir {
            return Err(io::Error::new(
                io::ErrorKind::IsADirectory,
                format!("{} is a folder", path.display()),
            ));
        }
        if flags & FLAG_PARTIAL != 0 {
            return Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                format!("Android is still loading document {id}; try again shortly"),
            ));
        }
        self.backend.read(&id)
    }

    fn write_atomic(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        let rel = self.rel_of(path)?;
        if rel.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::IsADirectory,
                "the SAF vault root is a folder",
            ));
        }
        match self.resolve(&rel) {
            Ok(id) => {
                let (is_dir, flags) = self.kind_and_flags(&id)?;
                if is_dir {
                    return Err(io::Error::new(
                        io::ErrorKind::IsADirectory,
                        format!("{} is a folder", path.display()),
                    ));
                }
                if flags & FLAG_PARTIAL != 0 {
                    return Err(io::Error::new(
                        io::ErrorKind::WouldBlock,
                        format!("Android is still loading document {id}; try again shortly"),
                    ));
                }
                self.require_flag(&id, FLAG_SUPPORTS_WRITE, "write")?;
                self.backend.write(&id, bytes)
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let (parent, name) = Self::split(&rel)?;
                let parent_id = self.resolve(parent)?;
                self.require_flag(&parent_id, FLAG_DIR_SUPPORTS_CREATE, "create")?;
                let entry = self.backend.create(&parent_id, name, false)?;
                self.accept_created(parent, name, &entry)?;
                if let Err(error) = self.backend.write(&entry.id, bytes) {
                    // A created document the write could not fill is a
                    // zero-byte file the user did not ask for; remove it.
                    let _ = self.backend.delete(&entry.id);
                    self.forget(&rel, &entry.id);
                    return Err(error);
                }
                Ok(())
            }
            Err(error) => Err(error),
        }
    }

    fn create_new(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        let rel = self.rel_of(path)?;
        if rel.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::IsADirectory,
                "the SAF vault root is a folder",
            ));
        }
        // Refuse anything that already names the path before asking the
        // provider to create a document: unlike `write_atomic`, an exclusive
        // create must never overwrite an existing file (or shadow a folder).
        match self.resolve(&rel) {
            Ok(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    format!("{} already exists", path.display()),
                ));
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        let (parent, name) = Self::split(&rel)?;
        let parent_id = self.resolve(parent)?;
        self.require_flag(&parent_id, FLAG_DIR_SUPPORTS_CREATE, "create")?;
        // The provider names the document at creation; a provider that
        // enforces unique names fails AlreadyExists here too. A new document
        // is removed if its bytes cannot be written, so no empty orphan leaks.
        let entry = self.backend.create(&parent_id, name, false)?;
        self.accept_created(parent, name, &entry)?;
        if let Err(error) = self.backend.write(&entry.id, bytes) {
            let _ = self.backend.delete(&entry.id);
            self.forget(&rel, &entry.id);
            return Err(error);
        }
        Ok(())
    }

    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        let from_rel = self.rel_of(from)?;
        let to_rel = self.rel_of(to)?;
        if from_rel == to_rel {
            return Ok(());
        }
        let from_id = self.resolve(&from_rel)?;
        let (from_is_dir, _) = self.kind_and_flags(&from_id)?;
        let (from_parent, from_name) = Self::split(&from_rel)?;
        let (to_parent, to_name) = Self::split(&to_rel)?;

        let target = self.resolve(&to_rel).ok();
        if target.as_deref() == Some(from_id.as_str()) {
            // The provider treats both spellings as one document (a
            // case-insensitive tree). Ask it to change the spelling.
            self.require_flag(&from_id, FLAG_SUPPORTS_RENAME, "rename")?;
            let new_id = self.backend.rename(&from_id, to_name)?;
            self.rekey(&from_rel, &to_rel, &from_id, &new_id);
            return Ok(());
        }

        if from_is_dir {
            if from_parent == to_parent && target.is_none() {
                self.require_flag(&from_id, FLAG_SUPPORTS_RENAME, "rename")?;
                let new_id = self.backend.rename(&from_id, to_name)?;
                self.rekey(&from_rel, &to_rel, &from_id, &new_id);
                return Ok(());
            }
            // A move across folders is a copy and a delete; POSIX rename has
            // no SAF equivalent. A folder cannot replace an existing name, so
            // `move_folder` refuses it before touching either tree.
            debug_assert!(!from_name.is_empty());
            self.move_folder(&from_rel, &to_rel)?;
            self.forget_subtree(&from_rel, &from_id);
            return Ok(());
        }

        if from_parent == to_parent && target.is_none() {
            self.require_flag(&from_id, FLAG_SUPPORTS_RENAME, "rename")?;
            let new_id = self.backend.rename(&from_id, to_name)?;
            self.rekey(&from_rel, &to_rel, &from_id, &new_id);
            return Ok(());
        }

        // Replacing an existing file, or moving across folders: write the
        // target first so a failure leaves the source intact, then delete it.
        if let Some(target_id) = target {
            let (target_is_dir, _) = self.kind_and_flags(&target_id)?;
            if target_is_dir {
                return Err(io::Error::new(
                    io::ErrorKind::IsADirectory,
                    format!("{} is a folder", to.display()),
                ));
            }
            self.require_flag(&target_id, FLAG_SUPPORTS_WRITE, "write")?;
        }
        let bytes = self.backend.read(&from_id)?;
        self.write_atomic(to, &bytes)?;
        self.require_flag(&from_id, FLAG_SUPPORTS_DELETE, "delete")?;
        self.backend.delete(&from_id)?;
        self.forget(&from_rel, &from_id);
        Ok(())
    }

    fn remove_file(&self, path: &Path) -> io::Result<()> {
        let rel = self.rel_of(path)?;
        if rel.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::IsADirectory,
                "the SAF vault root is a folder",
            ));
        }
        let id = self.resolve(&rel)?;
        let (is_dir, _) = self.kind_and_flags(&id)?;
        if is_dir {
            return Err(io::Error::new(
                io::ErrorKind::IsADirectory,
                format!("{} is a folder", path.display()),
            ));
        }
        self.require_flag(&id, FLAG_SUPPORTS_DELETE, "delete")?;
        self.backend.delete(&id)?;
        self.forget(&rel, &id);
        Ok(())
    }

    fn create_dir(&self, path: &Path) -> io::Result<()> {
        let rel = self.rel_of(path)?;
        if rel.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "the SAF vault root already exists",
            ));
        }
        match self.resolve(&rel) {
            Ok(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    format!("{} already exists", path.display()),
                ));
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        let (parent, name) = Self::split(&rel)?;
        let parent_id = self.resolve(parent)?;
        self.require_flag(&parent_id, FLAG_DIR_SUPPORTS_CREATE, "create")?;
        let entry = self.backend.create(&parent_id, name, true)?;
        self.accept_created(parent, name, &entry)?;
        Ok(())
    }

    fn create_dir_all(&self, path: &Path) -> io::Result<()> {
        let rel = self.rel_of(path)?;
        let mut prefix = String::new();
        for part in rel.split('/').filter(|part| !part.is_empty()) {
            let child = if prefix.is_empty() {
                part.to_owned()
            } else {
                format!("{prefix}/{part}")
            };
            match self.resolve(&child) {
                Ok(id) => {
                    if !self.kind_and_flags(&id)?.0 {
                        return Err(io::Error::new(
                            io::ErrorKind::AlreadyExists,
                            format!("{} is a file", self.path_for(&child).display()),
                        ));
                    }
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    self.create_dir(&self.path_for(&child))?;
                }
                Err(error) => return Err(error),
            }
            prefix = child;
        }
        Ok(())
    }

    fn remove_dir(&self, path: &Path) -> io::Result<()> {
        let rel = self.rel_of(path)?;
        if rel.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "the SAF vault root cannot be removed by the app",
            ));
        }
        let id = self.resolve(&rel)?;
        let (is_dir, _) = self.kind_and_flags(&id)?;
        if !is_dir {
            return Err(io::Error::new(
                io::ErrorKind::NotADirectory,
                format!("{} is not a folder", path.display()),
            ));
        }
        if !self.backend.list(&id)?.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::DirectoryNotEmpty,
                format!("{} is not empty", path.display()),
            ));
        }
        self.require_flag(&id, FLAG_SUPPORTS_DELETE, "delete")?;
        self.backend.delete(&id)?;
        self.forget(&rel, &id);
        Ok(())
    }

    fn remove_dir_all(&self, path: &Path) -> io::Result<()> {
        let rel = self.rel_of(path)?;
        if rel.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "the SAF vault root cannot be removed by the app",
            ));
        }
        let id = match self.resolve(&rel) {
            Ok(id) => id,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error),
        };
        let (is_dir, _) = self.kind_and_flags(&id)?;
        if !is_dir {
            return Err(io::Error::new(
                io::ErrorKind::NotADirectory,
                format!("{} is not a folder", path.display()),
            ));
        }
        for entry in self
            .backend
            .list(&id)?
            .into_iter()
            .filter(|entry| valid_name(&entry.name))
        {
            let child = if rel.is_empty() {
                entry.name.clone()
            } else {
                format!("{rel}/{}", entry.name)
            };
            if entry.is_dir {
                self.remove_dir_all(&self.path_for(&child))?;
            } else {
                self.remove_file(&self.path_for(&child))?;
            }
        }
        self.require_flag(&id, FLAG_SUPPORTS_DELETE, "delete")?;
        self.backend.delete(&id)?;
        self.forget_subtree(&rel, &id);
        Ok(())
    }

    fn read_dir(&self, path: &Path) -> io::Result<Vec<StoreEntry>> {
        let rel = self.rel_of(path)?;
        let id = self.resolve(&rel)?;
        let (is_dir, _) = self.kind_and_flags(&id)?;
        if !is_dir {
            return Err(io::Error::new(
                io::ErrorKind::NotADirectory,
                format!("{} is not a folder", path.display()),
            ));
        }
        let entries = self.list_with_recovery(&id)?;
        // The store owns the partial-document decision: the row is cached
        // (with its flag) so a later complete listing can clear the bit, but a
        // partial document is not part of the visible listing and a read of it
        // is `WouldBlock`.
        let complete: Vec<SafEntry> = self
            .cache_children(&rel, &entries)
            .into_iter()
            .filter(|entry| entry.flags & FLAG_PARTIAL == 0)
            .collect();
        Ok(complete
            .into_iter()
            .map(|entry| StoreEntry {
                path: if rel.is_empty() {
                    self.root.join(&entry.name)
                } else {
                    self.root.join(&rel).join(&entry.name)
                },
                name: entry.name.into(),
                kind: if entry.is_dir {
                    EntryKind::Dir
                } else {
                    EntryKind::File
                },
                // A SAF tree exposes no links and no symlinks: the provider
                // answers documents, not inodes.
                symlink: false,
            })
            .collect())
    }

    fn metadata(&self, path: &Path) -> io::Result<StoreMeta> {
        let rel = self.rel_of(path)?;
        let id = self.resolve(&rel)?;
        let stat = self.stat_id(&id)?;
        Ok(store_meta(stat))
    }

    fn symlink_metadata(&self, path: &Path) -> io::Result<StoreMeta> {
        // SAF has no symbolic links; the same document is the answer.
        self.metadata(path)
    }

    fn same_file(&self, a: &Path, b: &Path) -> bool {
        let (Ok(a), Ok(b)) = (self.rel_of(a), self.rel_of(b)) else {
            return false;
        };
        match (self.resolve(&a), self.resolve(&b)) {
            (Ok(a), Ok(b)) => a == b,
            _ => false,
        }
    }

    fn canonicalize(&self, path: &Path) -> io::Result<PathBuf> {
        let rel = self.rel_of(path)?;
        self.resolve(&rel)?;
        Ok(self.path_for(&rel))
    }
}

fn store_meta(stat: SafStat) -> StoreMeta {
    StoreMeta {
        kind: if stat.is_dir {
            EntryKind::Dir
        } else {
            EntryKind::File
        },
        symlink: false,
        len: stat.size,
        // SAF answers documents, never hard links.
        links: 1,
        modified: stat.modified_ms.and_then(|ms| {
            if ms <= 0 {
                None
            } else {
                UNIX_EPOCH.checked_add(Duration::from_millis(ms as u64))
            }
        }),
    }
}

/// A document display name that can be one path segment.
fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && !name.contains('/')
        && !name.contains('\\')
        && !name.contains('\0')
}

/// The vault-relative path of a direct child.
fn child_rel(parent_rel: &str, name: &str) -> String {
    if parent_rel.is_empty() {
        name.to_owned()
    } else {
        format!("{parent_rel}/{name}")
    }
}

/// Whether `rel` names a direct child of `parent_rel`.
fn is_direct_child(parent_rel: &str, rel: &str) -> bool {
    if parent_rel.is_empty() {
        !rel.is_empty() && !rel.contains('/')
    } else {
        rel.strip_prefix(parent_rel)
            .and_then(|rest| rest.strip_prefix('/'))
            .is_some_and(|name| !name.is_empty() && !name.contains('/'))
    }
}

fn not_found(rel: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::NotFound,
        format!("{rel} was not found in the SAF tree"),
    )
}

/// A stable synthetic root for one tree URI.
///
/// The root is the vault's identity in the state directory: recovery copies and
/// lock high-water marks are keyed by it, so the same tree must map to the same
/// path after a process restart. FNV-1a over the URI is enough for that naming
/// job; it is not a security boundary.
#[must_use]
pub fn synthetic_root(tree_uri: &str) -> PathBuf {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in tree_uri.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    PathBuf::from(format!("/android-saf/{hash:016x}"))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

    use muninn_core::Vault;
    use muninn_core::store_conformance;

    use super::*;

    /// An in-memory tree with the same document semantics the Kotlin provider
    /// offers: ids, per-document flags, in-place writes, rename without a
    /// move, and no symlinks.
    #[derive(Default)]
    struct FakeTree {
        inner: Mutex<FakeInner>,
        /// Rows a hostile provider adds to one folder's listing (test-only).
        forged: Mutex<Vec<(String, SafEntry)>>,
        lists: AtomicUsize,
        stats: AtomicUsize,
        stamp: AtomicU64,
        /// Suffix a provider appends when creating a new document (test-only).
        create_suffix: Mutex<String>,
        /// Entry a provider returns from create instead of creating one (test-only).
        create_override: Mutex<Option<SafEntry>>,
        /// Make rename fail with PermissionDenied (test-only).
        rename_denied: AtomicBool,
        /// Make write fail with PermissionDenied (test-only).
        write_denied: AtomicBool,
        renames: AtomicUsize,
        deletes: AtomicUsize,
    }

    struct FakeInner {
        documents: BTreeMap<String, FakeDoc>,
        next: u64,
    }

    #[derive(Clone)]
    struct FakeDoc {
        parent: Option<String>,
        name: String,
        is_dir: bool,
        bytes: Vec<u8>,
        flags: u64,
        modified_ms: Option<i64>,
    }

    impl Default for FakeInner {
        fn default() -> Self {
            let mut documents = BTreeMap::new();
            documents.insert(
                "root".to_owned(),
                FakeDoc {
                    parent: None,
                    name: "Muninn".to_owned(),
                    is_dir: true,
                    bytes: Vec::new(),
                    flags: FLAG_DIR_SUPPORTS_CREATE | FLAG_SUPPORTS_RENAME,
                    modified_ms: Some(1_700_000_000_000),
                },
            );
            FakeInner { documents, next: 1 }
        }
    }

    impl FakeTree {
        fn new() -> Self {
            FakeTree::default()
        }

        fn stamp(&self) -> i64 {
            self.stamp.fetch_add(1, Ordering::SeqCst) as i64 + 1_700_000_000_000
        }

        fn lists(&self) -> usize {
            self.lists.load(Ordering::SeqCst)
        }

        fn stats(&self) -> usize {
            self.stats.load(Ordering::SeqCst)
        }

        fn renames(&self) -> usize {
            self.renames.load(Ordering::SeqCst)
        }

        fn deletes(&self) -> usize {
            self.deletes.load(Ordering::SeqCst)
        }

        fn entry(doc: &FakeDoc, id: &str) -> SafEntry {
            SafEntry {
                id: id.to_owned(),
                name: doc.name.clone(),
                mime: if doc.is_dir {
                    "vnd.android.document/directory".to_owned()
                } else {
                    "text/markdown".to_owned()
                },
                is_dir: doc.is_dir,
                size: doc.bytes.len() as u64,
                modified_ms: doc.modified_ms,
                flags: doc.flags,
            }
        }

        fn lookup(inner: &FakeInner, parent: &str, name: &str) -> Option<String> {
            inner
                .documents
                .iter()
                .find(|(id, doc)| {
                    doc.parent.as_deref() == Some(parent) && doc.name == name && *id != parent
                })
                .map(|(id, _)| id.clone())
        }
    }

    impl SafBackend for FakeTree {
        fn root_id(&self) -> &str {
            "root"
        }

        fn list(&self, parent_id: &str) -> io::Result<Vec<SafEntry>> {
            self.lists.fetch_add(1, Ordering::SeqCst);
            let inner = self.inner.lock().unwrap();
            let parent = inner.documents.get(parent_id).ok_or_else(|| {
                io::Error::new(io::ErrorKind::NotFound, format!("no document {parent_id}"))
            })?;
            if !parent.is_dir {
                return Err(io::Error::new(
                    io::ErrorKind::NotADirectory,
                    format!("document {parent_id} is not a folder"),
                ));
            }
            let mut children: Vec<(&String, &FakeDoc)> = inner
                .documents
                .iter()
                .filter(|(_, doc)| doc.parent.as_deref() == Some(parent_id))
                .collect();
            children.sort_by(|a, b| a.1.name.cmp(&b.1.name));
            let mut rows: Vec<SafEntry> = children
                .into_iter()
                .map(|(id, doc)| FakeTree::entry(doc, id))
                .collect();
            rows.extend(
                self.forged
                    .lock()
                    .unwrap()
                    .iter()
                    .filter(|(parent, _)| parent == parent_id)
                    .map(|(_, entry)| entry.clone()),
            );
            Ok(rows)
        }

        fn read(&self, id: &str) -> io::Result<Vec<u8>> {
            let inner = self.inner.lock().unwrap();
            let doc = inner.documents.get(id).ok_or_else(|| {
                io::Error::new(io::ErrorKind::NotFound, format!("no document {id}"))
            })?;
            if doc.is_dir {
                return Err(io::Error::new(
                    io::ErrorKind::IsADirectory,
                    format!("document {id} is a folder"),
                ));
            }
            Ok(doc.bytes.clone())
        }

        fn write(&self, id: &str, bytes: &[u8]) -> io::Result<()> {
            if self.write_denied.load(Ordering::SeqCst) {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    format!("document {id} cannot be written"),
                ));
            }
            let stamp = self.stamp();
            let mut inner = self.inner.lock().unwrap();
            let doc = inner.documents.get_mut(id).ok_or_else(|| {
                io::Error::new(io::ErrorKind::NotFound, format!("no document {id}"))
            })?;
            if doc.is_dir {
                return Err(io::Error::new(
                    io::ErrorKind::IsADirectory,
                    format!("document {id} is a folder"),
                ));
            }
            doc.bytes.clear();
            doc.bytes.extend_from_slice(bytes);
            doc.modified_ms = Some(stamp);
            Ok(())
        }

        fn create(&self, parent_id: &str, name: &str, is_dir: bool) -> io::Result<SafEntry> {
            if let Some(entry) = self.create_override.lock().unwrap().clone() {
                return Ok(entry);
            }
            let mut inner = self.inner.lock().unwrap();
            let parent = inner.documents.get(parent_id).ok_or_else(|| {
                io::Error::new(io::ErrorKind::NotFound, format!("no document {parent_id}"))
            })?;
            if !parent.is_dir {
                return Err(io::Error::new(
                    io::ErrorKind::NotADirectory,
                    format!("document {parent_id} is not a folder"),
                ));
            }
            if Self::lookup(&inner, parent_id, name).is_some() {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    format!("{name} already exists"),
                ));
            }
            let suffix = self.create_suffix.lock().unwrap().clone();
            let stored = format!("{name}{suffix}");
            if Self::lookup(&inner, parent_id, &stored).is_some() {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    format!("{stored} already exists"),
                ));
            }
            let id = format!("doc-{}", inner.next);
            inner.next += 1;
            let doc = FakeDoc {
                parent: Some(parent_id.to_owned()),
                name: stored,
                is_dir,
                bytes: Vec::new(),
                flags: if is_dir {
                    FLAG_DIR_SUPPORTS_CREATE
                        | FLAG_SUPPORTS_WRITE
                        | FLAG_SUPPORTS_RENAME
                        | FLAG_SUPPORTS_DELETE
                } else {
                    FLAG_SUPPORTS_WRITE | FLAG_SUPPORTS_RENAME | FLAG_SUPPORTS_DELETE
                },
                modified_ms: Some(1_700_000_000_000),
            };
            let entry = FakeTree::entry(&doc, &id);
            inner.documents.insert(id, doc);
            Ok(entry)
        }

        fn rename(&self, id: &str, name: &str) -> io::Result<String> {
            if self.rename_denied.load(Ordering::SeqCst) {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    format!("document {id} cannot be renamed"),
                ));
            }
            let mut inner = self.inner.lock().unwrap();
            let parent = inner
                .documents
                .get(id)
                .and_then(|doc| doc.parent.clone())
                .ok_or_else(|| {
                    io::Error::new(io::ErrorKind::NotFound, format!("no document {id}"))
                })?;
            if Self::lookup(&inner, &parent, name).is_some_and(|other| other != id) {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    format!("{name} already exists"),
                ));
            }
            let doc = inner.documents.get_mut(id).expect("document");
            doc.name = name.to_owned();
            self.renames.fetch_add(1, Ordering::SeqCst);
            Ok(id.to_owned())
        }

        fn delete(&self, id: &str) -> io::Result<()> {
            self.deletes.fetch_add(1, Ordering::SeqCst);
            let mut inner = self.inner.lock().unwrap();
            let doc = inner.documents.get(id).ok_or_else(|| {
                io::Error::new(io::ErrorKind::NotFound, format!("no document {id}"))
            })?;
            if doc.is_dir
                && inner
                    .documents
                    .values()
                    .any(|child| child.parent.as_deref() == Some(id))
            {
                return Err(io::Error::new(
                    io::ErrorKind::DirectoryNotEmpty,
                    format!("document {id} is not empty"),
                ));
            }
            inner.documents.remove(id);
            Ok(())
        }

        fn stat(&self, id: &str) -> io::Result<SafStat> {
            self.stats.fetch_add(1, Ordering::SeqCst);
            let inner = self.inner.lock().unwrap();
            let doc = inner.documents.get(id).ok_or_else(|| {
                io::Error::new(io::ErrorKind::NotFound, format!("no document {id}"))
            })?;
            Ok(SafStat {
                is_dir: doc.is_dir,
                size: doc.bytes.len() as u64,
                modified_ms: doc.modified_ms,
                flags: doc.flags,
            })
        }
    }

    fn fake_store() -> (Arc<SafStore>, Arc<FakeTree>) {
        let tree = Arc::new(FakeTree::new());
        let store = Arc::new(SafStore::new(
            Arc::clone(&tree) as Arc<dyn SafBackend>,
            "content://com.android.externalstorage.documents/tree/primary%3AMuninn",
        ));
        (store, tree)
    }

    #[test]
    fn create_new_is_exclusive_and_removes_a_document_it_could_not_fill() {
        let (store, tree) = fake_store();
        let path = store.root().join("New.md");
        store.create_new(&path, b"first").expect("fresh create");
        assert_eq!(store.read_to_string(&path).expect("read"), "first");
        let error = store
            .create_new(&path, b"second")
            .expect_err("an existing document is never overwritten");
        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(store.read_to_string(&path).expect("read"), "first");

        let folder = store.root().join("Folder");
        store.create_dir(&folder).expect("folder");
        let error = store
            .create_new(&folder, b"x")
            .expect_err("a folder already names the path");
        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);

        tree.write_denied.store(true, Ordering::SeqCst);
        let failed = store.root().join("Failed.md");
        let error = store
            .create_new(&failed, b"never written")
            .expect_err("write refused");
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        tree.write_denied.store(false, Ordering::SeqCst);
        let names: Vec<String> = store
            .read_dir(store.root())
            .expect("listing")
            .into_iter()
            .map(|entry| entry.name.to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            names,
            ["Folder", "New.md"],
            "a failed create left no partial document behind"
        );
    }

    #[test]
    fn a_provider_appended_extension_is_rejected_and_cleans_up_only_the_fresh_document() {
        let (store, tree) = fake_store();
        let keep = store.root().join("Keep.md");
        store.write_atomic(&keep, b"keep").expect("seed keep");
        tree.create_suffix.lock().unwrap().push_str(".json");
        let board = store.root().join("Untitled board.excalidraw");
        let error = store
            .write_atomic(&board, b"{\"type\":\"excalidraw\"}")
            .expect_err("a renamed created document must not be accepted silently");
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        let names: Vec<String> = store
            .read_dir(store.root())
            .expect("listing after cleanup")
            .into_iter()
            .map(|entry| entry.name.to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            names,
            ["Keep.md"],
            "only the fresh orphaned document was removed: {names:?}"
        );
        assert_eq!(
            store.read_to_string(&keep).expect("keep note"),
            "keep",
            "a pre-existing document survived the rejected create"
        );
        assert_eq!(
            tree.deletes(),
            1,
            "cleanup deleted exactly the fresh document"
        );
        assert_eq!(
            tree.inner.lock().unwrap().documents.len(),
            2,
            "the root and pre-existing note survived"
        );
    }

    #[test]
    fn a_rejected_create_never_deletes_the_root_or_a_cached_document() {
        let (store, tree) = fake_store();
        let real = store.root().join("Real.md");
        store.write_atomic(&real, b"real").expect("seed real");
        let real_id = store.resolve("Real.md").expect("resolve real");
        let deletes = tree.deletes();
        let forged = |id: &str, name: &str| SafEntry {
            id: id.to_owned(),
            name: name.to_owned(),
            mime: "text/markdown".to_owned(),
            is_dir: false,
            size: 0,
            modified_ms: Some(1),
            flags: FLAG_SUPPORTS_WRITE | FLAG_SUPPORTS_RENAME | FLAG_SUPPORTS_DELETE,
        };
        let cases = [
            ("RootMismatch.md", forged("root", "Wrong.md")),
            ("RootCollision.md", forged("root", "RootCollision.md")),
            ("RealMismatch.md", forged(&real_id, "Real.md")),
            ("RealCollision.md", forged(&real_id, "RealCollision.md")),
        ];
        for (requested, entry) in cases {
            *tree.create_override.lock().unwrap() = Some(entry);
            let error = store
                .write_atomic(&store.root().join(requested), b"x")
                .expect_err("a root or cached id must be rejected");
            assert_eq!(error.kind(), io::ErrorKind::InvalidData, "{requested}");
            assert_eq!(
                tree.deletes(),
                deletes,
                "{requested} deleted an existing document"
            );
            {
                let inner = tree.inner.lock().unwrap();
                assert!(
                    inner.documents.contains_key("root"),
                    "root deleted by {requested}"
                );
                assert!(
                    inner.documents.contains_key(&real_id),
                    "cached document deleted by {requested}"
                );
            }
            assert_eq!(
                store.read_to_string(&real).expect("real note"),
                "real",
                "cached note bytes survived {requested}"
            );
        }

        *tree.create_override.lock().unwrap() = Some(forged("root", "Folder"));
        let error = store
            .create_dir(&store.root().join("Folder"))
            .expect_err("a folder create returning the root id must be rejected");
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        assert_eq!(
            tree.deletes(),
            deletes,
            "the folder rejection deleted the root"
        );
        assert!(tree.inner.lock().unwrap().documents.contains_key("root"));
        *tree.create_override.lock().unwrap() = None;
    }

    #[test]
    fn a_provider_renamed_folder_is_rejected_and_cleaned_up() {
        let (store, tree) = fake_store();
        tree.create_suffix.lock().unwrap().push_str(".json");
        let error = store
            .create_dir(&store.root().join("Folder"))
            .expect_err("a renamed created folder must not be accepted");
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        assert!(
            error
                .to_string()
                .contains("Android created 'Folder' as 'Folder.json'"),
            "unexpected error: {error}"
        );
        let names: Vec<String> = store
            .read_dir(store.root())
            .expect("listing after folder cleanup")
            .into_iter()
            .map(|entry| entry.name.to_string_lossy().into_owned())
            .collect();
        assert!(
            names.is_empty(),
            "the fresh renamed folder was cleaned up: {names:?}"
        );
        assert_eq!(tree.deletes(), 1);
        assert_eq!(
            tree.inner.lock().unwrap().documents.len(),
            1,
            "only the root remains"
        );
    }

    #[test]
    fn listing_recovers_a_legacy_excalidraw_json_board_once() {
        let (store, tree) = fake_store();
        let legacy = store.root().join("Plan.excalidraw.json");
        store.write_atomic(&legacy, b"legacy").expect("seed legacy");
        let names: Vec<String> = store
            .read_dir(store.root())
            .expect("listing with legacy board")
            .into_iter()
            .map(|entry| entry.name.to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["Plan.excalidraw"]);
        let recovered = store.root().join("Plan.excalidraw");
        assert_eq!(
            store.read_to_string(&recovered).expect("recovered board"),
            "legacy"
        );
        assert!(!store.exists(&legacy), "the legacy name is gone");
        assert_eq!(tree.renames(), 1);
        assert_eq!(tree.deletes(), 0, "recovery never deletes");

        let _ = store.read_dir(store.root()).expect("second listing");
        assert_eq!(tree.renames(), 1, "a second listing does not rename again");
    }

    #[test]
    fn legacy_board_recovery_never_overwrites_an_existing_target() {
        let (store, tree) = fake_store();
        let target = store.root().join("Plan.excalidraw");
        let legacy = store.root().join("Plan.excalidraw.json");
        store.write_atomic(&target, b"keep").expect("seed target");
        store.write_atomic(&legacy, b"legacy").expect("seed legacy");
        let names: Vec<String> = store
            .read_dir(store.root())
            .expect("listing with both names")
            .into_iter()
            .map(|entry| entry.name.to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["Plan.excalidraw", "Plan.excalidraw.json"]);
        assert_eq!(store.read_to_string(&target).expect("target"), "keep");
        assert_eq!(store.read_to_string(&legacy).expect("legacy"), "legacy");
        assert_eq!(tree.renames(), 0);
        assert_eq!(tree.deletes(), 0);
    }

    #[test]
    fn legacy_board_recovery_leaves_unsupported_or_failed_renames_untouched() {
        let (store, tree) = fake_store();
        let legacy = store.root().join("Plan.excalidraw.json");
        store.write_atomic(&legacy, b"legacy").expect("seed legacy");
        let legacy_id = store.resolve("Plan.excalidraw.json").expect("legacy id");
        tree.inner
            .lock()
            .unwrap()
            .documents
            .get_mut(&legacy_id)
            .expect("legacy document")
            .flags &= !FLAG_SUPPORTS_RENAME;

        let names: Vec<String> = store
            .read_dir(store.root())
            .expect("listing without rename support")
            .into_iter()
            .map(|entry| entry.name.to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["Plan.excalidraw.json"]);
        assert_eq!(store.read_to_string(&legacy).expect("legacy"), "legacy");
        assert!(!store.exists(&store.root().join("Plan.excalidraw")));
        assert_eq!(tree.renames(), 0);

        tree.inner
            .lock()
            .unwrap()
            .documents
            .get_mut(&legacy_id)
            .expect("legacy document")
            .flags |= FLAG_SUPPORTS_RENAME;
        tree.rename_denied.store(true, Ordering::SeqCst);
        let names: Vec<String> = store
            .read_dir(store.root())
            .expect("listing when rename fails")
            .into_iter()
            .map(|entry| entry.name.to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["Plan.excalidraw.json"]);
        assert_eq!(store.read_to_string(&legacy).expect("legacy"), "legacy");
        assert!(!store.exists(&store.root().join("Plan.excalidraw")));
        assert_eq!(tree.deletes(), 0);

        tree.rename_denied.store(false, Ordering::SeqCst);
        let names: Vec<String> = store
            .read_dir(store.root())
            .expect("listing after rename is available")
            .into_iter()
            .map(|entry| entry.name.to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["Plan.excalidraw"]);
        assert_eq!(
            store
                .read_to_string(&store.root().join("Plan.excalidraw"))
                .expect("recovered board"),
            "legacy"
        );
        assert_eq!(tree.renames(), 1);
    }

    #[test]
    fn opening_a_saf_vault_recovers_legacy_boards_in_root_and_nested_folders() {
        let (store, _) = fake_store();
        let folder = store.root().join("Ideas");
        store.create_dir(&folder).expect("folder");
        store
            .write_atomic(&store.root().join("Root.excalidraw.json"), b"root")
            .expect("root legacy board");
        store
            .write_atomic(&folder.join("Nested.excalidraw.json"), b"nested")
            .expect("nested legacy board");
        let _vault = Vault::open(Arc::clone(&store) as Arc<dyn VaultStore>).expect("open vault");
        assert_eq!(
            store
                .read_to_string(&store.root().join("Root.excalidraw"))
                .expect("root recovered"),
            "root"
        );
        assert_eq!(
            store
                .read_to_string(&folder.join("Nested.excalidraw"))
                .expect("nested recovered"),
            "nested"
        );
        assert!(!store.exists(&store.root().join("Root.excalidraw.json")));
        assert!(!store.exists(&folder.join("Nested.excalidraw.json")));
    }

    #[test]
    fn the_saf_store_satisfies_every_conformance_check() {
        // A fresh synthetic tree per check; the store factory in #470's suite
        // calls this once for each named check.
        store_conformance::assert_all(|| {
            let tree: Arc<dyn SafBackend> = Arc::new(FakeTree::new());
            Arc::new(SafStore::new(tree, "conformance"))
        });
    }

    #[test]
    fn the_bridge_wire_rows_round_trip_and_reject_truncation() {
        let entry = SafEntry::from_row(
            &[
                "id-1",
                "Note.md",
                "text/markdown",
                "2",
                "10",
                "1700000000000",
            ]
            .join("\0"),
        )
        .expect("entry row");
        assert_eq!(entry.id, "id-1");
        assert_eq!(entry.name, "Note.md");
        assert!(!entry.is_dir);
        assert_eq!(entry.flags, FLAG_SUPPORTS_WRITE);
        assert_eq!(entry.size, 10);
        assert_eq!(entry.modified_ms, Some(1_700_000_000_000));
        assert_eq!(
            SafEntry::from_row("id\0Name").unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        let dir = SafEntry::from_row(&format!("root\0Muninn\0{SAF_DIRECTORY_MIME}\08\00\00"))
            .expect("directory row");
        assert!(dir.is_dir);
        assert_eq!(dir.modified_ms, None);
        let blank_mime = SafEntry::from_row(&["id-2", "Untitled", "", "0", "0", "0"].join("\0"))
            .expect("blank MIME row");
        assert!(
            !blank_mime.is_dir,
            "Rust classifies a folder only by its MIME; Kotlin must substitute the requested MIME when stat omits it"
        );

        let stat = SafStat::from_row(&["1", "8", "0", "0"].join("\0")).expect("stat row");
        assert!(stat.is_dir);
        assert_eq!(stat.flags, FLAG_DIR_SUPPORTS_CREATE);
        assert_eq!(stat.size, 0);
        assert_eq!(
            SafStat::from_row(&["1", "8"].join("\0"))
                .unwrap_err()
                .kind(),
            io::ErrorKind::InvalidData
        );
    }

    #[test]
    fn a_display_name_that_could_forge_a_path_is_ignored() {
        let (store, tree) = fake_store();
        {
            let mut inner = tree.inner.lock().unwrap();
            for (id, name) in [("evil-1", ".."), ("evil-2", "a/b"), ("evil-3", "..\\x")] {
                inner.documents.insert(
                    id.to_owned(),
                    FakeDoc {
                        parent: Some("root".to_owned()),
                        name: name.to_owned(),
                        is_dir: false,
                        bytes: b"x".to_vec(),
                        flags: FLAG_SUPPORTS_WRITE,
                        modified_ms: Some(1),
                    },
                );
            }
        }
        let names: Vec<String> = store
            .read_dir(store.root())
            .expect("listing")
            .into_iter()
            .map(|entry| entry.name.to_string_lossy().into_owned())
            .collect();
        assert!(names.is_empty(), "unsafe names were listed: {names:?}");
        assert_eq!(
            store.metadata(&store.root().join("..")).unwrap_err().kind(),
            io::ErrorKind::InvalidInput,
            "a parent segment is refused before any provider call"
        );
    }

    #[test]
    fn a_provider_row_cannot_alias_the_root_or_another_document() {
        let (store, tree) = fake_store();
        store
            .write_atomic(&store.root().join("Real.md"), b"real")
            .expect("seed");
        let real_id = store.resolve("Real.md").expect("resolve");
        let forged = |id: &str, name: &str| SafEntry {
            id: id.to_owned(),
            name: name.to_owned(),
            mime: "text/markdown".to_owned(),
            is_dir: false,
            size: 0,
            modified_ms: Some(1),
            flags: FLAG_SUPPORTS_WRITE | FLAG_SUPPORTS_DELETE,
        };
        {
            // The root id under a child name, and a real note's id under a
            // second name: both would let a delete or a write reach a document
            // the path does not name.
            let mut forged_rows = tree.forged.lock().unwrap();
            forged_rows.push(("root".to_owned(), forged("root", "Evil.md")));
            forged_rows.push(("root".to_owned(), forged(&real_id, "Alias.md")));
        }

        let names: Vec<String> = store
            .read_dir(store.root())
            .expect("listing")
            .into_iter()
            .map(|entry| entry.name.to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["Real.md"], "an aliasing row was listed");

        assert_eq!(
            store
                .remove_file(&store.root().join("Evil.md"))
                .unwrap_err()
                .kind(),
            io::ErrorKind::NotFound,
            "a forged root-id child must not resolve for delete"
        );
        store
            .write_atomic(&store.root().join("Evil.md"), b"new")
            .expect("a forged row does not block creating the real name");
        assert_ne!(
            store.resolve("Evil.md").expect("resolve"),
            "root",
            "the forged child must never resolve to the root id"
        );
        assert!(
            tree.inner.lock().unwrap().documents.contains_key("root"),
            "the tree root survived the forged listing"
        );

        assert_eq!(
            store
                .remove_file(&store.root().join("Alias.md"))
                .unwrap_err()
                .kind(),
            io::ErrorKind::NotFound
        );
        assert_eq!(
            store
                .read_to_string(&store.root().join("Real.md"))
                .expect("real note"),
            "real",
            "a write through the alias must not overwrite the real note"
        );
        assert_eq!(
            store.cache_read().by_id.get("root").map(String::as_str),
            Some(""),
            "the root id keeps its own mapping"
        );
    }

    #[test]
    fn a_fresh_listing_prunes_a_path_the_provider_renamed() {
        let (store, tree) = fake_store();
        let original = store.root().join("A.md");
        store.write_atomic(&original, b"a").expect("seed A");
        store
            .write_atomic(&store.root().join("B.md"), b"b")
            .expect("seed B");
        let _ = store.read_dir(store.root()).expect("first listing");
        assert!(store.exists(&original));
        assert_eq!(store.cache_read().by_path.len(), 3, "root, A.md and B.md");

        // Another app renames A.md; this store hears about it on the next list.
        {
            let mut inner = tree.inner.lock().unwrap();
            let id = inner
                .documents
                .iter()
                .find(|(_, doc)| doc.name == "A.md")
                .map(|(id, _)| id.clone())
                .expect("A.md");
            inner.documents.get_mut(&id).expect("document").name = "Renamed.md".to_owned();
        }
        let names: Vec<String> = store
            .read_dir(store.root())
            .expect("second listing")
            .into_iter()
            .map(|entry| entry.name.to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["B.md", "Renamed.md"]);
        assert!(
            !store.exists(&original),
            "the stale path must not survive the listing that omitted it"
        );

        // Autosave to the old name must create a new document, never rewrite
        // the renamed one through the stale id.
        store.write_atomic(&original, b"new").expect("create again");
        assert_eq!(
            store
                .read_to_string(&store.root().join("Renamed.md"))
                .expect("renamed note"),
            "a"
        );
        assert_eq!(store.read_to_string(&original).expect("new note"), "new");

        // A renamed folder must not keep its descendants reachable under the
        // old spelling either.
        let old_folder = store.root().join("Old");
        store
            .create_dir_all(&old_folder.join("Deep"))
            .expect("folders");
        store
            .write_atomic(&old_folder.join("Deep").join("A.md"), b"deep")
            .expect("nested note");
        let _ = store.read_dir(store.root()).expect("listing folders");
        {
            let mut inner = tree.inner.lock().unwrap();
            let id = inner
                .documents
                .iter()
                .find(|(_, doc)| doc.name == "Old")
                .map(|(id, _)| id.clone())
                .expect("Old");
            inner.documents.get_mut(&id).expect("document").name = "New".to_owned();
        }
        let _ = store
            .read_dir(store.root())
            .expect("renamed folder listing");
        assert!(
            !store.exists(&old_folder.join("Deep").join("A.md")),
            "a stale descendant of a renamed folder must not resolve"
        );
        assert_eq!(
            store
                .read_to_string(&store.root().join("New").join("Deep").join("A.md"))
                .expect("renamed folder note"),
            "deep"
        );
        assert_eq!(
            store
                .write_atomic(&old_folder.join("Deep").join("A.md"), b"lost")
                .unwrap_err()
                .kind(),
            io::ErrorKind::NotFound,
            "autosave must not write through a renamed folder's old path"
        );
        assert_eq!(
            store
                .read_to_string(&store.root().join("New").join("Deep").join("A.md"))
                .expect("note after refused write"),
            "deep"
        );
    }

    #[test]
    fn invalidate_drops_the_cache_and_the_next_operation_re_lists() {
        let (store, tree) = fake_store();
        let note = store.root().join("A.md");
        store.write_atomic(&note, b"a").expect("seed");
        let _ = store.read_dir(store.root()).expect("listing");
        let lists = tree.lists();
        assert!(store.id_at("A.md").is_some());

        store.invalidate();
        assert!(store.id_at("A.md").is_none(), "invalidate kept a path");
        assert_eq!(
            tree.lists(),
            lists,
            "invalidate itself does no provider I/O"
        );
        assert!(store.exists(&note));
        assert_eq!(store.read_to_string(&note).expect("read"), "a");
        assert!(tree.lists() > lists, "the next lookup re-listed the folder");
    }

    #[test]
    fn document_id_resolves_a_note_for_action_view() {
        // A host handing one note to another app needs the provider's document
        // id, not the synthetic path. Nesting proves the folder levels resolve.
        let (store, _) = fake_store();
        let folder = store.root().join("Folder");
        store.create_dir_all(&folder).expect("seed folder");
        let nested = folder.join("Note.md");
        store.write_atomic(&nested, b"note").expect("seed note");
        let id = store.document_id(&nested).expect("document id");
        assert!(!id.is_empty(), "the provider id is the ACTION_VIEW handle");
        assert_eq!(
            store.document_id(store.root()).expect("root id"),
            store.backend().root_id(),
            "the root resolves to the selected tree's document id"
        );
        assert_eq!(
            store
                .document_id(Path::new("/elsewhere/Note.md"))
                .unwrap_err()
                .kind(),
            io::ErrorKind::InvalidInput,
            "a path outside the vault is not a document"
        );
    }

    #[test]
    fn capabilities_are_the_conservative_default() {
        let (store, _) = fake_store();
        let capabilities = store.capabilities();
        assert!(!capabilities.atomic_write, "SAF cannot replace atomically");
        assert!(
            !capabilities.reliable_mtime,
            "provider mtimes are unreliable"
        );
        assert!(
            !capabilities.change_notify,
            "no ContentObserver in this slice"
        );
        assert!(
            !capabilities.local_path,
            "the root is a synthetic identifier"
        );
    }

    #[test]
    fn the_synthetic_root_is_stable_for_one_tree_and_distinct_between_trees() {
        let (store, _) = fake_store();
        assert_eq!(store.root(), synthetic_root(store.tree_uri()).as_path());
        assert_eq!(store.root(), store.root(), "one store, one root");
        let other = synthetic_root("content://com.example.documents/tree/other");
        assert_ne!(store.root(), other.as_path());
        assert!(
            store.root().to_string_lossy().starts_with("/android-saf/"),
            "the root names its storage family: {}",
            store.root().display()
        );
    }

    #[test]
    fn paths_outside_the_root_are_refused() {
        let (store, _) = fake_store();
        let outside = Path::new("/tmp/elsewhere/Nope.md");
        assert_eq!(
            store.read_bytes(outside).unwrap_err().kind(),
            io::ErrorKind::InvalidInput
        );
        assert_eq!(
            store.write_atomic(outside, b"x").unwrap_err().kind(),
            io::ErrorKind::InvalidInput
        );
        assert!(!store.same_file(outside, &store.root().join("A.md")));
    }

    #[test]
    fn provider_flags_refuse_unsupported_mutations() {
        let (store, tree) = fake_store();
        let note = store.root().join("Locked.md");
        store.write_atomic(&note, b"locked").expect("seed");
        let id = store.resolve("Locked.md").expect("resolve");
        {
            let mut inner = tree.inner.lock().unwrap();
            inner.documents.get_mut(&id).expect("document").flags = 0;
            inner.documents.get_mut("root").expect("root").flags = 0;
        }
        // Clear the store's cached flags so the stat below is consulted.
        store.cache_write().flags.clear();
        assert_eq!(
            store.write_atomic(&note, b"new").unwrap_err().kind(),
            io::ErrorKind::PermissionDenied
        );
        assert_eq!(
            store
                .rename(&note, &store.root().join("Moved.md"))
                .unwrap_err()
                .kind(),
            io::ErrorKind::PermissionDenied
        );
        assert_eq!(
            store.remove_file(&note).unwrap_err().kind(),
            io::ErrorKind::PermissionDenied
        );
        assert_eq!(
            store
                .create_dir(&store.root().join("Nope"))
                .unwrap_err()
                .kind(),
            io::ErrorKind::PermissionDenied
        );
    }

    #[test]
    fn partial_documents_are_hidden_until_the_provider_finishes() {
        let (store, tree) = fake_store();
        store
            .write_atomic(&store.root().join("Ready.md"), b"ready")
            .expect("seed");
        let id = tree
            .inner
            .lock()
            .unwrap()
            .documents
            .iter()
            .find(|(_, doc)| doc.name == "Ready.md")
            .map(|(id, _)| id.clone())
            .expect("document");
        tree.inner
            .lock()
            .unwrap()
            .documents
            .get_mut(&id)
            .unwrap()
            .flags |= FLAG_PARTIAL;
        let names: Vec<String> = store
            .read_dir(store.root())
            .expect("listing")
            .into_iter()
            .map(|entry| entry.name.to_string_lossy().into_owned())
            .collect();
        assert!(names.is_empty(), "partial children were listed: {names:?}");
        // The cached row still knows the document is incomplete, so a read is
        // WouldBlock instead of a torn file.
        assert_eq!(
            store
                .read_bytes(&store.root().join("Ready.md"))
                .unwrap_err()
                .kind(),
            io::ErrorKind::WouldBlock
        );

        // A folder whose only child is partial is not empty: deleting it would
        // remove a document the provider has not finished writing.
        store
            .create_dir(&store.root().join("Busy"))
            .expect("folder");
        store
            .write_atomic(&store.root().join("Busy").join("Loading.md"), b"x")
            .expect("note");
        let loading = tree
            .inner
            .lock()
            .unwrap()
            .documents
            .iter()
            .find(|(_, doc)| doc.name == "Loading.md")
            .map(|(id, _)| id.clone())
            .expect("document");
        tree.inner
            .lock()
            .unwrap()
            .documents
            .get_mut(&loading)
            .unwrap()
            .flags |= FLAG_PARTIAL;
        assert_eq!(
            store
                .remove_dir(&store.root().join("Busy"))
                .unwrap_err()
                .kind(),
            io::ErrorKind::DirectoryNotEmpty,
            "a folder with a partial child is not empty"
        );

        // A later complete listing is what clears the bit; the same listing
        // also hides nothing it should show.
        tree.inner
            .lock()
            .unwrap()
            .documents
            .get_mut(&id)
            .unwrap()
            .flags &= !FLAG_PARTIAL;
        let names: Vec<String> = store
            .read_dir(store.root())
            .expect("listing")
            .into_iter()
            .map(|entry| entry.name.to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["Busy", "Ready.md"]);
        assert_eq!(
            store
                .read_bytes(&store.root().join("Ready.md"))
                .expect("read"),
            b"ready"
        );
    }

    #[test]
    fn one_provider_query_resolves_a_whole_folder() {
        let (store, tree) = fake_store();
        store
            .create_dir(&store.root().join("Notes"))
            .expect("folder");
        for name in ["A.md", "B.md", "C.md"] {
            store
                .write_atomic(&store.root().join("Notes").join(name), b"x")
                .expect("seed");
        }
        // The vault's scan lists `Notes` once; three metadata calls then hit
        // that one listing instead of three provider queries.
        let before = tree.lists();
        for name in ["A.md", "B.md", "C.md"] {
            store
                .metadata(&store.root().join("Notes").join(name))
                .expect("metadata");
        }
        assert_eq!(
            tree.lists(),
            before,
            "metadata asked the provider to list again"
        );
    }

    #[test]
    fn a_listed_note_is_read_without_another_provider_query() {
        let (store, tree) = fake_store();
        for name in ["A.md", "B.md"] {
            store
                .write_atomic(&store.root().join(name), b"x")
                .expect("seed");
        }
        // The vault scan lists the folder once; reads then come from that
        // listing's flags and kinds, not from a stat per note.
        let _ = store.read_dir(store.root()).expect("listing");
        let lists = tree.lists();
        let stats = tree.stats();
        for name in ["A.md", "B.md"] {
            assert_eq!(
                store.read_bytes(&store.root().join(name)).expect("read"),
                b"x"
            );
        }
        assert_eq!(tree.lists(), lists, "a read listed the folder again");
        assert_eq!(tree.stats(), stats, "a read asked for metadata again");
    }

    #[test]
    fn a_cross_folder_move_copies_then_deletes_and_keeps_the_bytes() {
        let (store, _) = fake_store();
        store
            .create_dir(&store.root().join("Inbox"))
            .expect("folder");
        let source = store.root().join("Note.md");
        store.write_atomic(&source, b"# Note\n").expect("seed");
        let target = store.root().join("Inbox").join("Note.md");
        store.rename(&source, &target).expect("move");
        assert!(!store.exists(&source));
        assert_eq!(store.read_to_string(&target).expect("read"), "# Note\n");
    }

    #[test]
    fn a_move_over_a_missing_parent_is_not_found() {
        let (store, _) = fake_store();
        let source = store.root().join("Note.md");
        store.write_atomic(&source, b"# Note\n").expect("seed");
        let target = store.root().join("Missing").join("Note.md");
        assert_eq!(
            store.rename(&source, &target).unwrap_err().kind(),
            io::ErrorKind::NotFound
        );
        assert!(store.exists(&source), "the source survived the failed move");
    }

    #[test]
    fn a_folder_rename_rekeys_its_cached_subtree() {
        let (store, _) = fake_store();
        store
            .create_dir_all(&store.root().join("Old").join("Deep"))
            .expect("folders");
        store
            .write_atomic(&store.root().join("Old").join("Deep").join("A.md"), b"a")
            .expect("note");
        store
            .rename(&store.root().join("Old"), &store.root().join("New"))
            .expect("rename folder");
        assert!(store.is_dir(&store.root().join("New").join("Deep")));
        assert_eq!(
            store
                .read_to_string(&store.root().join("New").join("Deep").join("A.md"))
                .expect("note"),
            "a"
        );
        assert!(!store.exists(&store.root().join("Old")));
    }

    #[test]
    fn a_non_empty_folder_refuses_plain_removal_and_recursive_removal_clears_it() {
        let (store, _) = fake_store();
        let folder = store.root().join("Trash");
        store.create_dir(&folder).expect("folder");
        store
            .write_atomic(&folder.join("Old.md"), b"x")
            .expect("note");
        let folder_id = store.resolve("Trash").expect("folder id");
        let note_id = store.resolve("Trash/Old.md").expect("note id");
        assert_eq!(
            store.remove_dir(&folder).unwrap_err().kind(),
            io::ErrorKind::DirectoryNotEmpty
        );
        store.remove_dir_all(&folder).expect("recursive removal");
        assert!(!store.exists(&folder));
        {
            // The recursive purge clears kinds as well as paths and flags; a
            // leftover kind would answer for a document id that is gone.
            let cache = store.cache_read();
            assert!(!cache.by_path.contains_key("Trash"));
            assert!(!cache.by_path.contains_key("Trash/Old.md"));
            for id in [&folder_id, &note_id] {
                assert!(!cache.by_id.contains_key(id), "by_id kept {id}");
                assert!(!cache.flags.contains_key(id), "flags kept {id}");
                assert!(!cache.kinds.contains_key(id), "kinds kept {id}");
            }
        }
        store
            .remove_dir_all(&folder)
            .expect("removing a missing folder is a no-op");
    }

    #[test]
    fn a_folder_cannot_be_moved_into_itself() {
        let (store, _) = fake_store();
        let folder = store.root().join("A");
        store.create_dir_all(&folder.join("Sub")).expect("folders");
        assert_eq!(
            store
                .rename(&folder, &folder.join("New"))
                .unwrap_err()
                .kind(),
            io::ErrorKind::InvalidInput,
            "moving A into A/New would duplicate the subtree"
        );
        assert!(!store.exists(&folder.join("New")));
        assert!(store.is_dir(&folder.join("Sub")));
    }

    #[test]
    fn the_root_cannot_be_removed_and_is_a_folder() {
        let (store, _) = fake_store();
        assert!(store.metadata(store.root()).expect("root").is_dir());
        assert_eq!(
            store.remove_dir_all(store.root()).unwrap_err().kind(),
            io::ErrorKind::PermissionDenied
        );
    }

    #[test]
    fn metadata_uses_the_provider_stamp_and_one_link() {
        let (store, _) = fake_store();
        let note = store.root().join("A.md");
        store.write_atomic(&note, b"abc").expect("seed");
        let meta = store.metadata(&note).expect("metadata");
        assert_eq!(meta.len, 3);
        assert_eq!(meta.links, 1);
        assert!(!meta.symlink);
        assert!(meta.modified.is_some(), "the fake provider reports mtime");
    }

    #[test]
    fn opening_the_vault_over_the_store_indexes_notes_and_folders() {
        let (store, _) = fake_store();
        store
            .create_dir(&store.root().join("Projects"))
            .expect("folder");
        store
            .write_atomic(&store.root().join("Welcome.md"), b"# Welcome\n")
            .expect("note");
        store
            .write_atomic(&store.root().join("Projects").join("Plan.md"), b"# Plan\n")
            .expect("note");
        let vault = Vault::open(Arc::clone(&store) as Arc<dyn VaultStore>).expect("open");
        assert_eq!(vault.notes.len(), 2);
        assert!(vault.folders().iter().any(|folder| folder == "Projects"));
    }
}
