//! Pure local version history for vault notes (competitive R3).
//!
//! [`HistoryStore`] keeps immutable preimage snapshots outside the vault in
//! the host's [`StateHome`]. It is pure standard library code over the
//! [`StateHome`] seam, so the memory, native XDG and browser OPFS stores all
//! share one implementation; this module never touches the filesystem, the
//! network or the clock (callers pass `now_secs`).
//!
//! # Layout
//!
//! ```text
//! muninn/history/<hex(vault-id)>/<hex path chunks…>/<unix-secs>-<seq>
//! ```
//!
//! Both the vault id and the vault-relative note path are hex-encoded byte
//! for byte. A long note path is split into bounded hex chunks joined by `/`
//! (at most [`PATH_COMPONENT_HEX`] characters each), so a nested path never
//! exceeds a native filesystem's per-component name limit; the chunks are
//! joined in order for identity and reversible listing. Every key segment is
//! lowercase ASCII hex (plus the `/` separators and `-` before the sequence),
//! so arbitrary Unicode, nested paths, backslashes and even `..` in a note
//! path can never escape or alias another note. Values are the raw snapshot
//! bytes, stored with the atomic [`StateHome::put`] contract.
//!
//! A sequence number disambiguates multiple saves in the same Unix second:
//! it starts at 1 for each `(rel, saved_at)` and takes the next unused value.
//! Existing versions are never overwritten. [`HistoryStore::list`] returns
//! newest first by `(saved_at, seq)` descending.
//!
//! # Retention
//!
//! [`HistoryLimits`] defaults to 50 versions per note and 20 MiB total. A
//! zero field disables that limit (unlimited). [`HistoryStore::record`] runs
//! a best-effort prune after a successful put while protecting the version it
//! just recorded, so the call's returned version always remains stored even
//! when it alone exceeds the global budget. [`HistoryStore::prune`] enforces
//! both limits deterministically, oldest first, and protects the newest
//! remaining version globally. Per-note eviction never removes that note's
//! newest version unless the caller explicitly recorded one with a timestamp
//! older than newer stamps and the global pass later needs the space.
//!
//! # Opaque bytes
//!
//! This module never decrypts, seals, parses, diffs or transforms note bytes.
//! For a locked note the caller snapshots the on-disk envelope bytes, so
//! history never holds a plaintext sidecar. Browsing, diffing and restoring
//! are caller responsibilities: the UI snapshots the previous bytes before a
//! save/delete/import/sync-apply with [`HistoryStore::record`], lists them
//! with [`HistoryStore::list`] or [`HistoryStore::list_all`], reads a chosen
//! version with [`HistoryStore::read`] (or [`HistoryStore::latest`] for the
//! newest metadata) and applies those bytes through its normal guarded write
//! path. When a plaintext note is locked, the caller uses
//! [`HistoryStore::remove_note`] to delete its pre-lock plaintext versions
//! before later envelope versions are recorded.

use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::sync::{Arc, Mutex, PoisonError};

use crate::state_home::StateHome;

/// Key prefix shared by every local history record.
pub const HISTORY_KEY_PREFIX: &str = "muninn/history/";
/// Maximum hex characters in one encoded note-path component (even, so halves
/// of a byte never split; 120 stays well below the usual 255-byte limit).
const PATH_COMPONENT_HEX: usize = 120;

/// Policy for local history size. A zero field disables that limit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HistoryLimits {
    /// Maximum retained versions per note. Zero means no per-note limit.
    pub max_versions_per_note: usize,
    /// Maximum aggregate retained bytes across all notes in this vault.
    /// Zero means no byte limit.
    pub max_total_bytes: u64,
}

impl HistoryLimits {
    /// Default per-note version cap (50).
    pub const DEFAULT_MAX_VERSIONS_PER_NOTE: usize = 50;
    /// Default aggregate history budget (20 MiB).
    pub const DEFAULT_MAX_TOTAL_BYTES: u64 = 20 * 1024 * 1024;

    /// Explicit limits; zero disables a limit.
    #[must_use]
    pub const fn new(max_versions_per_note: usize, max_total_bytes: u64) -> Self {
        Self {
            max_versions_per_note,
            max_total_bytes,
        }
    }

    /// No retention limits at all.
    #[must_use]
    pub const fn unlimited() -> Self {
        Self::new(0, 0)
    }
}

impl Default for HistoryLimits {
    fn default() -> Self {
        Self::new(
            Self::DEFAULT_MAX_VERSIONS_PER_NOTE,
            Self::DEFAULT_MAX_TOTAL_BYTES,
        )
    }
}

/// One immutable snapshot held in local history.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistoryVersion {
    /// Exact vault-relative note path this snapshot belongs to.
    pub rel: String,
    /// Unix seconds supplied when the snapshot was recorded.
    pub saved_at: u64,
    /// Per-`(rel, saved_at)` sequence, starting at 1.
    pub seq: u64,
    /// Snapshot size in bytes.
    pub size: u64,
    /// Stable [`StateHome`] key (the version's id).
    pub key: String,
}

/// Outcome of moving every note history under one folder, including the notes
/// whose copied versions were published before a failure.
#[derive(Debug, Default)]
pub struct FolderMoveReport {
    /// Versions whose new keys were published (copied or fully moved).
    pub moved: usize,
    /// Old note paths whose new keys were published before any error.
    pub published_rels: Vec<String>,
    /// The first error, if the folder move did not finish.
    pub error: Option<io::Error>,
}

/// Local version history scoped to one vault in a [`StateHome`].
pub struct HistoryStore {
    home: Arc<dyn StateHome>,
    vault_prefix: String,
    limits: HistoryLimits,
    /// Serializes record/prune within this store so sequence selection and
    /// pruning cannot race another writer using the same handle.
    write_lock: Mutex<()>,
}

impl std::fmt::Debug for HistoryStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HistoryStore")
            .field("vault_prefix", &self.vault_prefix)
            .field("limits", &self.limits)
            .finish_non_exhaustive()
    }
}

impl HistoryStore {
    /// Build a store with [`HistoryLimits::default`].
    ///
    /// `vault_id` is the caller's stable vault identity (for example the
    /// recovery/lock vault id). It must be non-empty; it is hex-encoded into
    /// the key so any string is safe.
    ///
    /// # Errors
    ///
    /// [`io::ErrorKind::InvalidInput`] when `vault_id` is empty.
    pub fn new(home: Arc<dyn StateHome>, vault_id: impl AsRef<str>) -> io::Result<Self> {
        Self::with_limits(home, vault_id, HistoryLimits::default())
    }

    /// Build a store with explicit retention limits.
    ///
    /// # Errors
    ///
    /// [`io::ErrorKind::InvalidInput`] when `vault_id` is empty.
    pub fn with_limits(
        home: Arc<dyn StateHome>,
        vault_id: impl AsRef<str>,
        limits: HistoryLimits,
    ) -> io::Result<Self> {
        let vault_id = vault_id.as_ref();
        if vault_id.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "history vault id is empty",
            ));
        }
        let vault_prefix = format!("{HISTORY_KEY_PREFIX}{}/", hex_encode(vault_id.as_bytes()));
        Ok(Self {
            home,
            vault_prefix,
            limits,
            write_lock: Mutex::new(()),
        })
    }

    /// The retention limits this store enforces.
    #[must_use]
    pub const fn limits(&self) -> HistoryLimits {
        self.limits
    }

    /// Record `bytes` as a new immutable version of `rel` at `now_secs`.
    ///
    /// The bytes are stored verbatim; the caller chooses the envelope bytes
    /// for a locked note. The sequence is the next unused value for this
    /// `(rel, saved_at)`, so repeated saves in the same second never
    /// overwrite each other. After a successful put, retention is applied on
    /// a best-effort basis with this new version protected.
    ///
    /// # Errors
    ///
    /// [`io::ErrorKind::InvalidInput`] for an empty `rel`, and whatever
    /// [`StateHome::put`] reports (for example a read-only browser tab).
    pub fn record(&self, rel: &str, bytes: &[u8], now_secs: u64) -> io::Result<HistoryVersion> {
        let note_prefix = self.note_prefix(rel)?;
        let _guard = self
            .write_lock
            .lock()
            .unwrap_or_else(PoisonError::into_inner);

        let mut max_seq: Option<u64> = None;
        for key in self.home.list(&note_prefix) {
            let Some((saved_at, seq)) = key
                .strip_prefix(&note_prefix)
                .and_then(parse_version_suffix)
            else {
                continue;
            };
            if saved_at == now_secs {
                max_seq = Some(max_seq.map_or(seq, |current| current.max(seq)));
            }
        }
        let mut seq = match max_seq {
            Some(current) => current.checked_add(1).ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "history version sequence overflow",
                )
            })?,
            None => 1,
        };
        let mut key = format!("{note_prefix}{now_secs}-{seq}");
        // The listing above covers the contract, but confirm the exact key is
        // absent before put: StateHome::put replaces an existing value.
        while self.home.get(&key).is_some() {
            seq = seq.checked_add(1).ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "history version sequence overflow",
                )
            })?;
            key = format!("{note_prefix}{now_secs}-{seq}");
        }

        self.home.put(&key, bytes)?;
        let version = HistoryVersion {
            rel: rel.to_owned(),
            saved_at: now_secs,
            seq,
            size: bytes.len() as u64,
            key,
        };
        // The put already succeeded; a retention failure must not turn that
        // into an error or drop the version the caller was just promised.
        let _ = self.prune_keeping(Some(version.key.as_str()));
        Ok(version)
    }

    /// Delete every stored snapshot of `rel`, returning how many keys were
    /// removed. Only keys under this note's exact hex-encoded prefix are
    /// touched, so similarly named notes and other vaults are never affected.
    /// Removing an absent note's history is a successful no-op returning 0.
    ///
    /// # Errors
    ///
    /// [`io::ErrorKind::InvalidInput`] for an empty `rel`, and the first
    /// [`StateHome::remove`] error after attempting every key (so a partial
    /// removal still deletes what it can and reports the failure).
    pub fn remove_note(&self, rel: &str) -> io::Result<usize> {
        let note_prefix = self.note_prefix(rel)?;
        let _guard = self
            .write_lock
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let keys = self.home.list_checked(&note_prefix)?;
        let mut removed = 0usize;
        let mut first_error = None;
        for key in keys {
            // A longer note path can share this encoded chunk as a directory
            // prefix after chunking. Only immediate version children (and
            // interrupted atomic-write temp siblings of them) belong to this
            // note; nested chunks belong to another note.
            let Some(rest) = key.strip_prefix(&note_prefix) else {
                continue;
            };
            let is_version = parse_version_suffix(rest).is_some();
            let is_interrupted_temp =
                !rest.contains('/') && rest.starts_with('.') && rest.contains(".tmp-");
            if !is_version && !is_interrupted_temp {
                continue;
            }
            match self.home.remove(&key) {
                Ok(()) => removed += 1,
                Err(error) => {
                    if first_error.is_none() {
                        first_error = Some(error);
                    }
                }
            }
        }
        match first_error {
            Some(error) => Err(error),
            None => Ok(removed),
        }
    }

    /// Move every version of `old_rel` to `new_rel`, preserving timestamps,
    /// sequence numbers where free, and bytes. Returns how many versions were
    /// moved; renaming to the same path is a no-op.
    pub fn rename_note(&self, old_rel: &str, new_rel: &str) -> io::Result<usize> {
        let old_prefix = self.note_prefix(old_rel)?;
        let new_prefix = self.note_prefix(new_rel)?;
        if old_rel == new_rel {
            return Ok(0);
        }
        let _guard = self
            .write_lock
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        self.move_note_versions_locked(&old_prefix, &new_prefix)
    }

    /// Move every version whose note path is under `old_folder` to the same
    /// descendant path under `new_folder`. Used when a vault folder is renamed
    /// so plaintext history follows the notes and lock cleanup still sees it.
    pub fn rename_folder(&self, old_folder: &str, new_folder: &str) -> io::Result<usize> {
        let report = self.rename_folder_report(old_folder, new_folder);
        match report.error {
            Some(error) => Err(error),
            None => Ok(report.moved),
        }
    }

    /// Like [`rename_folder`](HistoryStore::rename_folder), but reports which
    /// old note paths had new keys published before a failure, so callers can
    /// retarget cleanup for exactly the notes whose history moved.
    pub fn rename_folder_report(&self, old_folder: &str, new_folder: &str) -> FolderMoveReport {
        let mut report = FolderMoveReport::default();
        let old_folder = old_folder.trim_matches('/');
        let new_folder = new_folder.trim_matches('/');
        if (old_folder.is_empty() && new_folder.is_empty()) || old_folder == new_folder {
            return report;
        }
        let prefix = format!("{old_folder}/");
        let _guard = self
            .write_lock
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        for rel in self.paths() {
            let Some(rest) = rel.strip_prefix(&prefix) else {
                continue;
            };
            let new_rel = if new_folder.is_empty() {
                rest.to_owned()
            } else {
                format!("{new_folder}/{rest}")
            };
            let old_prefix = match self.note_prefix(&rel) {
                Ok(prefix) => prefix,
                Err(error) => {
                    report.error = Some(error);
                    break;
                }
            };
            let new_prefix = match self.note_prefix(&new_rel) {
                Ok(prefix) => prefix,
                Err(error) => {
                    report.error = Some(error);
                    break;
                }
            };
            let (moved, published, error) =
                self.move_note_versions_locked_report(&old_prefix, &new_prefix);
            if published {
                report.moved += moved;
                report.published_rels.push(rel);
            }
            if let Some(error) = error {
                report.error = Some(error);
                break;
            }
        }
        report
    }

    fn move_note_versions_locked(&self, old_prefix: &str, new_prefix: &str) -> io::Result<usize> {
        let (moved, _, error) = self.move_note_versions_locked_report(old_prefix, new_prefix);
        match error {
            Some(error) => Err(error),
            None => Ok(moved),
        }
    }

    fn move_note_versions_locked_report(
        &self,
        old_prefix: &str,
        new_prefix: &str,
    ) -> (usize, bool, Option<io::Error>) {
        let mut keys = match self.home.list_checked(old_prefix) {
            Ok(keys) => keys,
            Err(error) => return (0, false, Some(error)),
        };
        keys.sort();
        let mut moves: Vec<(String, String, Vec<u8>)> = Vec::new();
        let mut reserved = BTreeSet::new();
        for key in keys {
            let Some((saved_at, seq)) = key.strip_prefix(old_prefix).and_then(parse_version_suffix)
            else {
                continue;
            };
            let Some(bytes) = self.home.get(&key) else {
                continue;
            };
            let mut next_seq = seq;
            let mut new_key = format!("{new_prefix}{saved_at}-{next_seq}");
            while self.home.get(&new_key).is_some() || reserved.contains(&new_key) {
                match next_seq.checked_add(1) {
                    Some(next) => next_seq = next,
                    None => {
                        return (
                            0,
                            false,
                            Some(io::Error::new(
                                io::ErrorKind::AlreadyExists,
                                "history version sequence overflow",
                            )),
                        );
                    }
                }
                new_key = format!("{new_prefix}{saved_at}-{next_seq}");
            }
            reserved.insert(new_key.clone());
            moves.push((key, new_key, bytes));
        }
        if moves.is_empty() {
            return (0, false, None);
        }
        let mut written: Vec<String> = Vec::with_capacity(moves.len());
        for (_, new_key, bytes) in &moves {
            if let Err(error) = self.home.put(new_key, bytes) {
                for key in &written {
                    let _ = self.home.remove(key);
                }
                return (0, false, Some(error));
            }
            written.push(new_key.clone());
        }
        let mut first_error = None;
        for (old_key, _, _) in &moves {
            if let Err(error) = self.home.remove(old_key)
                && first_error.is_none()
            {
                first_error = Some(error);
            }
        }
        (moves.len(), true, first_error)
    }

    /// List every valid snapshot of `rel`, newest first (`saved_at` desc,
    /// then `seq` desc). Malformed or unrelated keys are ignored.
    #[must_use]
    pub fn list(&self, rel: &str) -> Vec<HistoryVersion> {
        let Ok(note_prefix) = self.note_prefix(rel) else {
            return Vec::new();
        };
        let mut versions = Vec::new();
        for key in self.home.list(&note_prefix) {
            let Some((saved_at, seq)) = key
                .strip_prefix(&note_prefix)
                .and_then(parse_version_suffix)
            else {
                continue;
            };
            let Some(bytes) = self.home.get(&key) else {
                continue;
            };
            versions.push(HistoryVersion {
                rel: rel.to_owned(),
                saved_at,
                seq,
                size: bytes.len() as u64,
                key,
            });
        }
        versions.sort_by(newest_first);
        versions
    }

    /// List every valid snapshot in this vault across all notes, newest
    /// first. Malformed or unrelated keys are ignored.
    #[must_use]
    pub fn list_all(&self) -> Vec<HistoryVersion> {
        let mut versions = Vec::new();
        for key in self.home.list(&self.vault_prefix) {
            let Some((rel, saved_at, seq)) = parse_full_key(&self.vault_prefix, &key) else {
                continue;
            };
            let Some(bytes) = self.home.get(&key) else {
                continue;
            };
            versions.push(HistoryVersion {
                rel,
                saved_at,
                seq,
                size: bytes.len() as u64,
                key,
            });
        }
        versions.sort_by(newest_first);
        versions
    }

    /// Sorted distinct note paths that currently have history.
    #[must_use]
    pub fn paths(&self) -> Vec<String> {
        let mut rels = BTreeSet::new();
        for key in self.home.list(&self.vault_prefix) {
            if let Some((rel, _, _)) = parse_full_key(&self.vault_prefix, &key) {
                rels.insert(rel);
            }
        }
        rels.into_iter().collect()
    }

    /// The newest snapshot of `rel`, if one exists.
    #[must_use]
    pub fn latest(&self, rel: &str) -> Option<HistoryVersion> {
        self.list(rel).into_iter().next()
    }

    /// Read the raw bytes of one version of `rel`, or `None` when it is
    /// absent (for example after pruning). The key is rebuilt from `rel`,
    /// `saved_at` and `seq`; no decryption or transformation is performed.
    #[must_use]
    pub fn read(&self, rel: &str, version: &HistoryVersion) -> Option<Vec<u8>> {
        let note_prefix = self.note_prefix(rel).ok()?;
        let key = format!("{}{}-{}", note_prefix, version.saved_at, version.seq);
        self.home.get(&key)
    }

    /// Enforce the configured retention limits now.
    ///
    /// Per-note overflow is evicted oldest first while preserving each note's
    /// newest version. The global byte budget then evicts the oldest remaining
    /// versions across notes, protecting the newest remaining version globally
    /// (and continuing if one removal fails). Deterministic: ties order by
    /// `(saved_at, seq, rel, key)`. Returns the first removal error after
    /// attempting the rest.
    ///
    /// # Errors
    ///
    /// The first [`StateHome::remove`] error encountered while pruning.
    pub fn prune(&self) -> io::Result<()> {
        let _guard = self
            .write_lock
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        self.prune_keeping(None)
    }

    #[cfg(test)]
    fn vault_prefix(&self) -> &str {
        &self.vault_prefix
    }

    fn note_prefix(&self, rel: &str) -> io::Result<String> {
        if rel.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "history note path is empty",
            ));
        }
        Ok(format!("{}{}/", self.vault_prefix, encode_note_path(rel)))
    }

    /// Prune with an optional key that must survive this pass. The caller
    /// holds `write_lock`.
    fn prune_keeping(&self, protected_key: Option<&str>) -> io::Result<()> {
        let mut versions = self.list_all();
        if versions.is_empty() {
            return Ok(());
        }
        versions.sort_by(oldest_first);
        let mut removed = vec![false; versions.len()];
        let mut attempted = vec![false; versions.len()];
        let mut first_error = None;
        self.prune_per_note_cap(
            &versions,
            protected_key,
            &mut removed,
            &mut attempted,
            &mut first_error,
        );
        self.prune_global_budget(
            &versions,
            protected_key,
            &mut removed,
            &mut attempted,
            &mut first_error,
        );
        match first_error {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }

    fn prune_per_note_cap(
        &self,
        versions: &[HistoryVersion],
        protected_key: Option<&str>,
        removed: &mut [bool],
        attempted: &mut [bool],
        first_error: &mut Option<io::Error>,
    ) {
        let cap = self.limits.max_versions_per_note;
        if cap == 0 {
            return;
        }
        let mut remaining: BTreeMap<&str, usize> = BTreeMap::new();
        let mut newest: BTreeMap<&str, &str> = BTreeMap::new();
        for version in versions {
            *remaining.entry(version.rel.as_str()).or_insert(0) += 1;
            newest.insert(version.rel.as_str(), version.key.as_str());
        }
        for (index, version) in versions.iter().enumerate() {
            let count = remaining
                .get(version.rel.as_str())
                .copied()
                .unwrap_or_default();
            let protected = Some(version.key.as_str()) == protected_key
                || newest.get(version.rel.as_str()) == Some(&version.key.as_str());
            if count <= cap || protected {
                continue;
            }
            if self.remove_for_prune(versions, index, removed, attempted, first_error)
                && let Some(slot) = remaining.get_mut(version.rel.as_str())
            {
                *slot = slot.saturating_sub(1);
            }
        }
    }

    fn prune_global_budget(
        &self,
        versions: &[HistoryVersion],
        protected_key: Option<&str>,
        removed: &mut [bool],
        attempted: &mut [bool],
        first_error: &mut Option<io::Error>,
    ) {
        let budget = self.limits.max_total_bytes;
        if budget == 0 {
            return;
        }
        let mut total = versions
            .iter()
            .enumerate()
            .filter(|(index, _)| !removed[*index])
            .fold(0u64, |sum, (_, version)| sum.saturating_add(version.size));
        if total <= budget {
            return;
        }
        let fallback = versions.last().map(|version| version.key.as_str());
        let protect = protected_key.or(fallback);
        for (index, version) in versions.iter().enumerate() {
            if total <= budget {
                break;
            }
            if removed[index] || attempted[index] {
                continue;
            }
            if Some(version.key.as_str()) == protect {
                continue;
            }
            if self.remove_for_prune(versions, index, removed, attempted, first_error) {
                total = total.saturating_sub(version.size);
            }
        }
    }

    fn remove_for_prune(
        &self,
        versions: &[HistoryVersion],
        index: usize,
        removed: &mut [bool],
        attempted: &mut [bool],
        first_error: &mut Option<io::Error>,
    ) -> bool {
        if removed[index] || attempted[index] {
            return false;
        }
        attempted[index] = true;
        match self.home.remove(&versions[index].key) {
            Ok(()) => {
                removed[index] = true;
                true
            }
            Err(error) => {
                if first_error.is_none() {
                    *first_error = Some(error);
                }
                false
            }
        }
    }
}

fn newest_first(a: &HistoryVersion, b: &HistoryVersion) -> std::cmp::Ordering {
    b.saved_at
        .cmp(&a.saved_at)
        .then_with(|| b.seq.cmp(&a.seq))
        .then_with(|| a.rel.cmp(&b.rel))
        .then_with(|| a.key.cmp(&b.key))
}

fn oldest_first(a: &HistoryVersion, b: &HistoryVersion) -> std::cmp::Ordering {
    newest_first(b, a)
}

fn parse_full_key(prefix: &str, key: &str) -> Option<(String, u64, u64)> {
    let rest = key.strip_prefix(prefix)?;
    let (chunks, suffix) = rest.rsplit_once('/')?;
    if chunks.is_empty() || chunks.split('/').any(str::is_empty) {
        return None;
    }
    let rel_hex: String = chunks.split('/').collect();
    let rel_bytes = hex_decode(&rel_hex)?;
    if hex_encode(&rel_bytes) != rel_hex {
        return None;
    }
    let rel = String::from_utf8(rel_bytes).ok()?;
    if rel.is_empty() || chunks != encode_note_path(&rel) {
        return None;
    }
    let (saved_at, seq) = parse_version_suffix(suffix)?;
    Some((rel, saved_at, seq))
}

/// Hex-encode a note path into bounded `/`-separated chunks. Even chunk
/// lengths keep bytes whole and the encoding distinct for every path.
fn encode_note_path(rel: &str) -> String {
    let hex = hex_encode(rel.as_bytes());
    let mut out = String::with_capacity(hex.len() + hex.len() / PATH_COMPONENT_HEX);
    for chunk in hex.as_bytes().chunks(PATH_COMPONENT_HEX) {
        if !out.is_empty() {
            out.push('/');
        }
        out.push_str(std::str::from_utf8(chunk).unwrap_or_default());
    }
    out
}

fn parse_version_suffix(suffix: &str) -> Option<(u64, u64)> {
    let (saved_at, seq) = suffix.split_once('-')?;
    Some((parse_decimal(saved_at)?, parse_decimal(seq)?))
}

fn parse_decimal(text: &str) -> Option<u64> {
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    if text.len() > 1 && text.starts_with('0') {
        return None;
    }
    text.parse::<u64>().ok()
}

fn hex_encode(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len().saturating_mul(2));
    for &byte in bytes {
        out.push(char::from(DIGITS[usize::from(byte >> 4)]));
        out.push(char::from(DIGITS[usize::from(byte & 0x0f)]));
    }
    out
}

fn hex_decode(text: &str) -> Option<Vec<u8>> {
    let bytes = text.as_bytes();
    if !bytes.len().is_multiple_of(2) {
        return None;
    }
    let mut out = Vec::with_capacity(bytes.len() / 2);
    let mut index = 0;
    while index < bytes.len() {
        let high = hex_nibble(bytes[index])?;
        let low = hex_nibble(bytes[index + 1])?;
        out.push((high << 4) | low);
        index += 2;
    }
    Some(out)
}

fn hex_nibble(byte: u8) -> Option<u8> {
    u8::try_from(char::from(byte).to_digit(16)?).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state_home::{MemoryStateHome, StateHome};

    fn open(limits: HistoryLimits) -> (Arc<MemoryStateHome>, HistoryStore) {
        let home = Arc::new(MemoryStateHome::new());
        let store = HistoryStore::with_limits(home.clone(), "vault-1", limits).unwrap();
        (home, store)
    }

    #[test]
    fn record_list_read_round_trip() {
        let (home, store) = open(HistoryLimits::unlimited());
        let version = store
            .record("notes/Hello.md", b"# Hi\n", 1_700_000_000)
            .unwrap();
        assert_eq!(version.rel, "notes/Hello.md");
        assert_eq!(version.saved_at, 1_700_000_000);
        assert_eq!(version.seq, 1);
        assert_eq!(version.size, 5);
        assert!(version.key.starts_with(HISTORY_KEY_PREFIX));
        assert!(version.key.ends_with("/1700000000-1"));
        assert_eq!(home.get(&version.key), Some(b"# Hi\n".to_vec()));
        assert_eq!(
            store.read("notes/Hello.md", &version),
            Some(b"# Hi\n".to_vec())
        );
        assert_eq!(store.list("notes/Hello.md"), vec![version.clone()]);
        assert_eq!(store.latest("notes/Hello.md"), Some(version.clone()));
        assert_eq!(store.paths(), vec!["notes/Hello.md".to_owned()]);

        let missing = HistoryVersion {
            rel: "notes/Hello.md".to_owned(),
            saved_at: 1_700_000_000,
            seq: 99,
            size: 0,
            key: "absent".to_owned(),
        };
        assert_eq!(store.read("notes/Hello.md", &missing), None);
        assert!(store.list("notes/Missing.md").is_empty());
        assert_eq!(store.latest("notes/Missing.md"), None);
    }

    #[test]
    fn same_second_versions_are_unique_and_newest_first() {
        let (_home, store) = open(HistoryLimits::unlimited());
        let first = store.record("Note.md", b"one", 100).unwrap();
        let second = store.record("Note.md", b"two", 100).unwrap();
        let third = store.record("Note.md", b"three", 100).unwrap();
        assert_eq!((first.seq, second.seq, third.seq), (1, 2, 3));
        assert_ne!(first.key, second.key);
        assert_ne!(second.key, third.key);

        let later = store.record("Note.md", b"later", 200).unwrap();
        assert_eq!(later.seq, 1, "the sequence is per timestamp");

        let listed = store.list("Note.md");
        assert_eq!(
            listed
                .iter()
                .map(|version| (version.saved_at, version.seq))
                .collect::<Vec<_>>(),
            vec![(200, 1), (100, 3), (100, 2), (100, 1)]
        );
        assert_eq!(store.read("Note.md", &first), Some(b"one".to_vec()));
        assert_eq!(store.read("Note.md", &second), Some(b"two".to_vec()));
        assert_eq!(store.read("Note.md", &third), Some(b"three".to_vec()));
        assert_eq!(store.latest("Note.md"), Some(later));
    }

    #[test]
    fn different_rels_and_arbitrary_paths_are_isolated_and_key_safe() {
        let (home, store) = open(HistoryLimits::unlimited());
        let rels = [
            "folder/Note.md",
            "folder/Note.md.bak",
            "日本語/サブ/ノート.md",
            "../outside/Note.md",
            "a\\b\\c.md",
        ];
        for (index, rel) in rels.iter().enumerate() {
            let body = format!("body-{index}:{rel}");
            let stamp = 10 + index as u64;
            store.record(rel, body.as_bytes(), stamp).unwrap();
        }
        for (index, rel) in rels.iter().enumerate() {
            let listed = store.list(rel);
            assert_eq!(listed.len(), 1, "only exact rel {rel:?}");
            assert_eq!(listed[0].rel.as_str(), *rel);
            let expected = format!("body-{index}:{rel}");
            assert_eq!(store.read(rel, &listed[0]), Some(expected.into_bytes()));
        }
        assert_eq!(store.paths().len(), rels.len());
        let keys = home.list(HISTORY_KEY_PREFIX);
        assert_eq!(keys.len(), rels.len());
        for key in keys {
            assert!(key.is_ascii());
            assert!(!key.contains(".."));
            let segments: Vec<&str> = key.split('/').collect();
            assert_eq!(segments.len(), 5, "key has five path segments: {key}");
            assert!(segments.iter().all(|segment| !segment.is_empty()));
        }
    }

    #[test]
    fn remove_note_clears_only_that_notes_versions_and_is_idempotent() {
        let (home, store) = open(HistoryLimits::unlimited());
        store.record("folder/Note.md", b"plain one", 10).unwrap();
        store.record("folder/Note.md", b"plain two", 20).unwrap();
        store
            .record("folder/Note.md.bak", b"neighbour", 30)
            .unwrap();
        store.record("Other.md", b"other", 40).unwrap();
        let neighbour_key = store.list("folder/Note.md.bak")[0].key.clone();
        let other_key = store.list("Other.md")[0].key.clone();

        assert_eq!(store.remove_note("folder/Note.md").unwrap(), 2);
        assert!(store.list("folder/Note.md").is_empty());
        assert_eq!(
            store.list("folder/Note.md.bak")[0].key,
            neighbour_key,
            "a prefix-similar note is untouched"
        );
        assert_eq!(store.list("Other.md")[0].key, other_key);
        assert!(home.get(&neighbour_key).is_some());
        assert_eq!(store.remove_note("folder/Note.md").unwrap(), 0);
        assert_eq!(
            store.remove_note("").unwrap_err().kind(),
            io::ErrorKind::InvalidInput
        );

        // Post-lock envelope versions can be recorded normally after removal.
        store
            .record("folder/Note.md", b"MUNINN-NOTE-LOCK v2\nopaque", 50)
            .unwrap();
        let versions = store.list("folder/Note.md");
        assert_eq!(versions.len(), 1);
        assert_eq!(
            store.read("folder/Note.md", &versions[0]).as_deref(),
            Some(&b"MUNINN-NOTE-LOCK v2\nopaque"[..])
        );
    }

    #[test]
    fn bytes_are_stored_verbatim_including_locked_envelopes() {
        let (_home, store) = open(HistoryLimits::unlimited());
        let envelope = b"MUNINN-NOTE-LOCK v2\nnote=abc\n\nopaque-bytes\x00\xff";
        let version = store.record("Locked.md", envelope, 5).unwrap();
        assert_eq!(version.size, envelope.len() as u64);
        assert_eq!(
            store.read("Locked.md", &version).as_deref(),
            Some(&envelope[..])
        );
    }

    #[test]
    fn malformed_and_unrelated_keys_are_ignored() {
        let (home, store) = open(HistoryLimits::unlimited());
        let rel = "folder/Note.md";
        let prefix = store.note_prefix(rel).unwrap();
        let vault_prefix = store.vault_prefix().to_owned();
        for key in [
            format!("{prefix}not-a-version"),
            format!("{prefix}10-1-2"),
            format!("{prefix}010-1"),
            format!("{prefix}10-x"),
            format!("{prefix}10-1/extra"),
            format!("{prefix}/10-1"),
            format!("{vault_prefix}zz/1-1"),
            format!("{vault_prefix}ff/1-1"),
            "muninn/history/other-vault/6162/1-1".to_owned(),
            "muninn/recovery/whatever".to_owned(),
        ] {
            home.put(&key, b"junk").unwrap();
        }
        store.record(rel, b"good", 10).unwrap();
        let listed = store.list(rel);
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].saved_at, 10);
        assert_eq!(listed[0].seq, 1);
        assert_eq!(store.read(rel, &listed[0]), Some(b"good".to_vec()));
        let all = store.list_all();
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].rel, rel);
        assert_eq!(store.paths(), vec![rel.to_owned()]);
    }

    #[test]
    fn prune_enforces_per_note_cap_and_keeps_newest() {
        let home = Arc::new(MemoryStateHome::new());
        let writer =
            HistoryStore::with_limits(home.clone(), "vault-1", HistoryLimits::unlimited()).unwrap();
        for stamp in 1u64..=5 {
            writer
                .record(
                    "folder/Note.md",
                    format!("v{stamp}").as_bytes(),
                    100 + stamp,
                )
                .unwrap();
        }
        let pruner =
            HistoryStore::with_limits(home.clone(), "vault-1", HistoryLimits::new(3, 0)).unwrap();
        pruner.prune().unwrap();
        let versions = pruner.list("folder/Note.md");
        assert_eq!(
            versions
                .iter()
                .map(|version| version.saved_at)
                .collect::<Vec<_>>(),
            vec![105, 104, 103]
        );
        assert_eq!(
            pruner.read("folder/Note.md", &versions[0]),
            Some(b"v5".to_vec())
        );
        assert_eq!(
            pruner.read("folder/Note.md", &versions[2]),
            Some(b"v3".to_vec())
        );

        let capped =
            HistoryStore::with_limits(home.clone(), "vault-1", HistoryLimits::new(2, 0)).unwrap();
        assert_eq!(capped.list("folder/Note.md").len(), 3);
        // Recording automatically prunes to the cap while protecting the new version.
        capped.record("folder/Note.md", b"v6", 106).unwrap();
        let versions = capped.list("folder/Note.md");
        assert_eq!(
            versions
                .iter()
                .map(|version| version.saved_at)
                .collect::<Vec<_>>(),
            vec![106, 105]
        );
    }

    #[test]
    fn global_byte_budget_evicts_oldest_across_notes_and_protects_newest() {
        let (_home, store) = open(HistoryLimits::new(50, 10));
        store.record("A.md", b"aaaa", 10).unwrap();
        store.record("A.md", b"bbbb", 20).unwrap();
        store.record("B.md", b"cccc", 30).unwrap();
        assert_eq!(
            store
                .list("A.md")
                .iter()
                .map(|version| version.saved_at)
                .collect::<Vec<_>>(),
            vec![20]
        );
        assert_eq!(store.list("B.md").len(), 1);

        store.record("B.md", b"dddd", 40).unwrap();
        assert!(store.list("A.md").is_empty());
        assert_eq!(
            store
                .list("B.md")
                .iter()
                .map(|version| version.saved_at)
                .collect::<Vec<_>>(),
            vec![40, 30]
        );
    }

    #[test]
    fn explicit_prune_is_deterministic_and_protects_newest_globally() {
        let home = Arc::new(MemoryStateHome::new());
        let writer =
            HistoryStore::with_limits(home.clone(), "vault-1", HistoryLimits::unlimited()).unwrap();
        writer.record("A.md", b"aaaa", 10).unwrap();
        writer.record("A.md", b"bbbb", 20).unwrap();
        writer.record("B.md", b"cccc", 30).unwrap();
        writer.record("B.md", b"dddd", 40).unwrap();

        let pruner =
            HistoryStore::with_limits(home.clone(), "vault-1", HistoryLimits::new(50, 10)).unwrap();
        pruner.prune().unwrap();
        let all = pruner.list_all();
        assert_eq!(
            all.iter()
                .map(|version| (version.rel.as_str(), version.saved_at))
                .collect::<Vec<_>>(),
            vec![("B.md", 40), ("B.md", 30)]
        );
        // A second prune is a deterministic no-op.
        pruner.prune().unwrap();
        assert_eq!(pruner.list_all(), all);
    }

    #[test]
    fn a_single_snapshot_larger_than_the_budget_is_protected() {
        let (_home, store) = open(HistoryLimits::new(50, 3));
        let first = store.record("Big.md", b"12345", 1).unwrap();
        assert_eq!(store.list("Big.md"), vec![first]);
        let second = store.record("Big.md", b"abcde", 2).unwrap();
        assert_eq!(store.list("Big.md"), vec![second]);
    }

    struct FailingPutHome {
        inner: MemoryStateHome,
    }

    impl StateHome for FailingPutHome {
        fn get(&self, key: &str) -> Option<Vec<u8>> {
            self.inner.get(key)
        }

        fn put(&self, _key: &str, _bytes: &[u8]) -> io::Result<()> {
            Err(io::Error::from(io::ErrorKind::PermissionDenied))
        }

        fn remove(&self, key: &str) -> io::Result<()> {
            self.inner.remove(key)
        }

        fn list(&self, prefix: &str) -> Vec<String> {
            self.inner.list(prefix)
        }
    }

    #[test]
    fn put_errors_propagate_and_invalid_inputs_are_rejected() {
        let home = Arc::new(FailingPutHome {
            inner: MemoryStateHome::new(),
        });
        let store =
            HistoryStore::with_limits(home.clone(), "vault-1", HistoryLimits::default()).unwrap();
        let error = store.record("Note.md", b"bytes", 1).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        assert!(store.list("Note.md").is_empty());
        assert!(home.list(HISTORY_KEY_PREFIX).is_empty());

        let empty_vault = HistoryStore::new(Arc::new(MemoryStateHome::new()), "");
        assert_eq!(empty_vault.unwrap_err().kind(), io::ErrorKind::InvalidInput);

        let (home, store) = open(HistoryLimits::default());
        assert_eq!(
            store.record("", b"bytes", 1).unwrap_err().kind(),
            io::ErrorKind::InvalidInput
        );
        assert!(store.list("").is_empty());
        assert!(home.list(HISTORY_KEY_PREFIX).is_empty());
    }

    #[test]
    fn long_nested_paths_use_bounded_components_and_still_round_trip() {
        let (home, store) = open(HistoryLimits::unlimited());
        let rel = format!("{}/Deep.md", "segment/".repeat(32));
        let version = store.record(&rel, b"long path", 10).unwrap();
        for segment in version.key.split('/') {
            assert!(
                segment.len() <= PATH_COMPONENT_HEX,
                "encoded component exceeds the limit: {segment:?}"
            );
        }
        assert_eq!(store.list(&rel), vec![version.clone()]);
        assert_eq!(store.paths(), vec![rel.clone()]);
        assert_eq!(
            store.read(&rel, &version).as_deref(),
            Some(&b"long path"[..])
        );
        assert_eq!(store.remove_note(&rel).unwrap(), 1);
        assert!(home.list(HISTORY_KEY_PREFIX).is_empty());
    }

    #[test]
    fn rename_moves_note_history_and_folder_history_without_losing_versions() {
        let (_home, store) = open(HistoryLimits::unlimited());
        store.record("Old.md", b"one", 10).unwrap();
        store.record("Old.md", b"two", 20).unwrap();
        assert_eq!(store.rename_note("Old.md", "New.md").unwrap(), 2);
        assert!(store.list("Old.md").is_empty());
        let moved = store.list("New.md");
        assert_eq!(moved.len(), 2);
        assert_eq!(
            store.read("New.md", &moved[0]).as_deref(),
            Some(&b"two"[..])
        );
        assert_eq!(
            store.read("New.md", &moved[1]).as_deref(),
            Some(&b"one"[..])
        );

        store.record("Folder/A.md", b"a", 30).unwrap();
        store.record("Folder/Sub/B.md", b"b", 40).unwrap();
        assert_eq!(store.rename_folder("Folder", "Moved").unwrap(), 2);
        assert!(store.list("Folder/A.md").is_empty());
        assert!(store.list("Folder/Sub/B.md").is_empty());
        assert_eq!(store.list("Moved/A.md").len(), 1);
        assert_eq!(store.list("Moved/Sub/B.md").len(), 1);
        assert_eq!(
            store.paths(),
            vec![
                "Moved/A.md".to_owned(),
                "Moved/Sub/B.md".to_owned(),
                "New.md".to_owned()
            ]
        );
    }

    #[test]
    fn backdated_record_keeps_the_existing_newest_version_under_cap_one() {
        let (_home, store) = open(HistoryLimits::new(1, 0));
        let newer = store.record("Note.md", b"newer", 100).unwrap();
        store.record("Note.md", b"older", 99).unwrap();
        let listed = store.list("Note.md");
        assert_eq!(
            listed.iter().map(|v| v.saved_at).collect::<Vec<_>>(),
            vec![100, 99],
            "both protected versions stay"
        );
        assert!(listed.iter().any(|v| v.key == newer.key));
    }

    #[test]
    fn remove_note_does_not_delete_a_longer_note_sharing_the_chunk_prefix() {
        let (home, store) = open(HistoryLimits::unlimited());
        let first = format!("{}.md", "a".repeat(57));
        let second = format!("{first}.bak.md");
        store.record(&first, b"first", 1).unwrap();
        store.record(&second, b"second", 2).unwrap();
        let prefix = store.note_prefix(&first).unwrap();
        let temp_key = format!("{prefix}.1700000003-1.tmp-123-0-0");
        home.put(&temp_key, b"interrupted").unwrap();
        assert_eq!(store.remove_note(&first).unwrap(), 2);
        assert!(store.list(&first).is_empty());
        assert!(home.get(&temp_key).is_none(), "interrupted temp is removed");
        let kept = store.list(&second);
        assert_eq!(
            kept.len(),
            1,
            "the longer note's history survives: {kept:?}"
        );
        assert_eq!(
            store.read(&second, &kept[0]).as_deref(),
            Some(&b"second"[..])
        );
    }

    #[test]
    fn the_module_never_touches_the_filesystem() {
        let needle = concat!("std", "::fs");
        let source = include_str!("history.rs");
        assert!(!source.contains(needle));
    }
}
