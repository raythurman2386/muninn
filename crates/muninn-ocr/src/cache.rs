//! Derived-text cache in the app state home, never in the vault.
//!
//! Entries are keyed by the source content SHA-256 and invalidated when that
//! hash, the producer id or [`CACHE_SCHEMA`] no longer match. Writes go
//! through a unique temp file, fsync and rename, matching note saves.
//!
//! Hash invalidation and atomic writes follow notecraft-ocr-lab (`crates/ocr`,
//! MIT or Apache-2.0). NoteCraft stores `<picture>.ocr.json` beside each
//! picture; Muninn keeps the same idea in host state so derived text never
//! becomes a vault attachment. See `NOTICE.md`.

use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::engine::{EngineId, OcrLine};

/// Cache entry schema. Bump to force every source to be read again.
pub const CACHE_SCHEMA: u32 = 1;

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// One derived-text record for a source (or one PDF page, later).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CacheEntry {
    /// [`CACHE_SCHEMA`] at the time of writing.
    pub schema: u32,
    /// Vault-relative source path, `/` separators.
    pub source_rel: String,
    /// SHA-256 hex of the source bytes.
    pub source_sha256: String,
    /// [`EngineId::producer_id`] of the reader that produced `text`.
    pub producer: String,
    /// PDF page number, or `None` for a whole image attachment.
    pub page: Option<u32>,
    /// Joined line text.
    pub text: String,
    /// Lines with boxes, in reading order.
    pub lines: Vec<OcrLine>,
}

/// Why a cache path or write was rejected.
#[derive(Debug)]
pub enum CacheError {
    /// `vault_id` is empty or not a single path component.
    InvalidVaultId,
    /// The cache root would land inside `vault_root`.
    InsideVault,
    /// Filesystem failure.
    Io(io::Error),
}

impl std::fmt::Display for CacheError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidVaultId => f.write_str("vault id is empty or not a single path component"),
            Self::InsideVault => f.write_str("derived-text cache must stay outside the vault"),
            Self::Io(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for CacheError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            Self::InvalidVaultId | Self::InsideVault => None,
        }
    }
}

impl From<io::Error> for CacheError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

/// SHA-256 of `bytes` as lowercase hex.
#[must_use]
pub fn sha256_hex(bytes: &[u8]) -> String {
    hex_encode(&Sha256::digest(bytes))
}

/// `<state home>/muninn/index/<vault-id>/ocr`.
///
/// # Errors
///
/// Returns [`CacheError::InvalidVaultId`] when `vault_id` is empty or contains
/// a path separator or `..`.
pub fn cache_dir(state_home: &Path, vault_id: &str) -> Result<PathBuf, CacheError> {
    if !valid_vault_id(vault_id) {
        return Err(CacheError::InvalidVaultId);
    }
    Ok(state_home
        .join("muninn")
        .join("index")
        .join(vault_id)
        .join("ocr"))
}

/// True when `entry` still describes `hash` produced by `producer`.
#[must_use]
pub fn is_current(entry: &CacheEntry, hash: &str, producer: &EngineId) -> bool {
    entry.schema == CACHE_SCHEMA
        && entry.source_sha256 == hash
        && entry.producer == producer.producer_id()
}

/// On-disk derived-text store rooted at [`cache_dir`].
#[derive(Clone, Debug)]
pub struct DerivedCache {
    root: PathBuf,
}

impl DerivedCache {
    /// Open (and create) the OCR cache for `vault_id` under `state_home`.
    ///
    /// `vault_root`, when given, is refused if the cache directory would sit
    /// inside it, so derived text cannot be written into the vault.
    ///
    /// # Errors
    ///
    /// Returns [`CacheError`] when the vault id is invalid, the cache would
    /// land inside the vault, or the directory cannot be created.
    pub fn open(
        state_home: &Path,
        vault_id: &str,
        vault_root: Option<&Path>,
    ) -> Result<Self, CacheError> {
        let planned = cache_dir(state_home, vault_id)?;
        let root = resolve_fs(&planned);
        if let Some(vault_root) = vault_root
            && is_inside(&root, &resolve_fs(vault_root))
        {
            return Err(CacheError::InsideVault);
        }
        fs::create_dir_all(&root)?;
        Ok(Self { root })
    }

    /// Directory that holds this cache's JSON files.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Path of the entry for `sha256`.
    #[must_use]
    pub fn entry_path(&self, sha256: &str) -> PathBuf {
        self.root.join(format!("{sha256}.json"))
    }

    /// Read the entry for `sha256`. Missing, unreadable, corrupt or
    /// schema-mismatched files return `None` and are ignored.
    #[must_use]
    pub fn read(&self, sha256: &str) -> Option<CacheEntry> {
        if !valid_sha256(sha256) {
            return None;
        }
        let bytes = fs::read(self.entry_path(sha256)).ok()?;
        parse_entry(&bytes, sha256)
    }

    /// Write `entry` atomically under its content hash.
    ///
    /// # Errors
    ///
    /// Returns [`CacheError`] when the hash is not 64 hex characters or the
    /// write fails.
    pub fn write(&self, entry: &CacheEntry) -> Result<(), CacheError> {
        if !valid_sha256(&entry.source_sha256) {
            return Err(CacheError::Io(io::Error::new(
                io::ErrorKind::InvalidInput,
                "source SHA-256 must be 64 lowercase hex characters",
            )));
        }
        let bytes = serde_json::to_vec_pretty(entry)
            .map_err(|error| CacheError::Io(io::Error::new(io::ErrorKind::InvalidData, error)))?;
        atomic_write(&self.entry_path(&entry.source_sha256), &bytes)?;
        Ok(())
    }

    /// Every readable, current-schema entry. Corrupt files are skipped.
    #[must_use]
    pub fn load_all(&self) -> Vec<CacheEntry> {
        self.try_load_all().unwrap_or_default()
    }

    /// Every readable, current-schema entry, or an error when the cache
    /// directory cannot be listed. Callers that publish a searchable snapshot
    /// use this to distinguish an empty cache from a failed scan.
    ///
    /// # Errors
    ///
    /// Returns [`CacheError`] when the cache directory cannot be read.
    pub fn try_load_all(&self) -> Result<Vec<CacheEntry>, CacheError> {
        let entries = match fs::read_dir(&self.root) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error.into()),
        };
        let mut loaded = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            let Some(hash) = name.strip_suffix(".json") else {
                continue;
            };
            if let Some(parsed) = self.read(hash) {
                loaded.push(parsed);
            }
        }
        loaded.sort_by(|a, b| a.source_sha256.cmp(&b.source_sha256));
        Ok(loaded)
    }

    /// Drop entries whose content hash is not among `live_hashes`.
    ///
    /// A missing source therefore loses its cache file. Corrupt files whose
    /// names are not live hashes are removed too.
    ///
    /// # Errors
    ///
    /// Returns [`CacheError`] when the directory cannot be listed or a file
    /// cannot be removed.
    pub fn drop_missing(&self, live_hashes: &[String]) -> Result<usize, CacheError> {
        let live: std::collections::BTreeSet<&str> =
            live_hashes.iter().map(String::as_str).collect();
        let mut dropped = 0;
        let entries = match fs::read_dir(&self.root) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(0),
            Err(error) => return Err(error.into()),
        };
        for entry in entries {
            let entry = entry?;
            let path = entry.path();
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            let Some(hash) = name.strip_suffix(".json") else {
                continue;
            };
            if !live.contains(hash) {
                fs::remove_file(&path)?;
                dropped += 1;
            }
        }
        Ok(dropped)
    }

    /// Delete every cache file in this vault's OCR folder.
    ///
    /// # Errors
    ///
    /// Returns [`CacheError`] when the directory cannot be listed or a file
    /// cannot be removed.
    pub fn clear(&self) -> Result<usize, CacheError> {
        let mut dropped = 0;
        let entries = match fs::read_dir(&self.root) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(0),
            Err(error) => return Err(error.into()),
        };
        for entry in entries {
            let entry = entry?;
            let path = entry.path();
            if path.extension().and_then(|ext| ext.to_str()) == Some("json") {
                fs::remove_file(&path)?;
                dropped += 1;
            }
        }
        Ok(dropped)
    }
}

fn parse_entry(bytes: &[u8], expected_hash: &str) -> Option<CacheEntry> {
    let entry: CacheEntry = serde_json::from_slice(bytes).ok()?;
    if entry.schema != CACHE_SCHEMA {
        return None;
    }
    if entry.source_sha256 != expected_hash || !valid_sha256(&entry.source_sha256) {
        return None;
    }
    Some(entry)
}

fn valid_sha256(hash: &str) -> bool {
    hash.len() == 64 && hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn valid_vault_id(vault_id: &str) -> bool {
    !vault_id.is_empty()
        && vault_id != "."
        && vault_id != ".."
        && !vault_id.contains('/')
        && !vault_id.contains('\\')
        && !vault_id.contains('\0')
        && !vault_id.contains(':')
}

/// True when `path` is `root` or a descendant. Both arguments are already
/// resolved to comparable filesystem locations.
fn is_inside(path: &Path, root: &Path) -> bool {
    path == root || path.starts_with(root)
}

/// Absolute filesystem location of `path`, following symlinks through the
/// nearest existing ancestor so a not-yet-created cache directory still
/// resolves.
fn resolve_fs(path: &Path) -> PathBuf {
    let mut pending = Vec::new();
    let mut cursor = path.to_path_buf();
    loop {
        if cursor.exists() {
            let mut resolved = fs::canonicalize(&cursor).unwrap_or(cursor);
            for name in pending.iter().rev() {
                resolved.push(name);
            }
            return resolved;
        }
        let Some(name) = cursor.file_name().map(|name| name.to_os_string()) else {
            break;
        };
        pending.push(name);
        if !cursor.pop() {
            break;
        }
    }
    match std::env::current_dir() {
        Ok(cwd) if path.is_relative() => cwd.join(path),
        _ => path.to_path_buf(),
    }
}

fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0x0f) as usize] as char);
    }
    out
}

fn atomic_write(path: &Path, data: &[u8]) -> io::Result<()> {
    let dir = path.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(dir)?;
    let name = path
        .file_name()
        .map_or_else(|| "entry".into(), |n| n.to_string_lossy().into_owned());
    let counter = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let temp = dir.join(format!(".{name}.{}.{counter}.tmp", std::process::id()));

    let write = (|| -> io::Result<()> {
        {
            let mut file = File::create(&temp)?;
            file.write_all(data)?;
            file.flush()?;
            file.sync_all()?;
        }
        fs::rename(&temp, path)
    })();

    if write.is_err() {
        let _ = fs::remove_file(&temp);
        return write;
    }
    sync_parent(dir);
    Ok(())
}

fn sync_parent(dir: &Path) {
    #[cfg(unix)]
    if let Ok(handle) = File::open(dir) {
        let _ = handle.sync_all();
    }
    #[cfg(not(unix))]
    let _ = dir;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::OcrLine;

    fn temp_home(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "muninn-ocr-cache-{tag}-{}-{}",
            std::process::id(),
            TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).expect("temp state home");
        dir
    }

    fn sample_entry(rel: &str, bytes: &[u8], producer: &str) -> CacheEntry {
        CacheEntry {
            schema: CACHE_SCHEMA,
            source_rel: rel.to_owned(),
            source_sha256: sha256_hex(bytes),
            producer: producer.to_owned(),
            page: None,
            text: "hello".to_owned(),
            lines: vec![OcrLine {
                text: "hello".to_owned(),
                quad: [(0.0, 0.0), (4.0, 0.0), (4.0, 4.0), (0.0, 4.0)],
                confidence: Some(1.0),
            }],
        }
    }

    #[test]
    fn cache_root_is_under_state_home_not_the_vault() {
        let home = Path::new("/state");
        let dir = cache_dir(home, "vault-a").expect("vault id");
        assert_eq!(dir, PathBuf::from("/state/muninn/index/vault-a/ocr"));
        assert!(cache_dir(home, "../vault").is_err());
        assert!(cache_dir(home, "a/b").is_err());
        assert!(cache_dir(home, "D:cache").is_err());
    }

    #[test]
    fn open_refuses_a_cache_inside_the_vault() {
        let vault = temp_home("inside-vault");
        let err = DerivedCache::open(&vault, "v1", Some(&vault)).expect_err("inside vault");
        assert!(matches!(err, CacheError::InsideVault));
        let _ = fs::remove_dir_all(&vault);
    }

    #[cfg(unix)]
    #[test]
    fn open_refuses_a_symlink_that_resolves_inside_the_vault() {
        let base = temp_home("symlink-base");
        let vault = base.join("vault");
        fs::create_dir(&vault).expect("vault");
        let link = base.join("state-link");
        std::os::unix::fs::symlink(&vault, &link).expect("symlink");
        let err = DerivedCache::open(&link, "v1", Some(&vault)).expect_err("symlink into vault");
        assert!(matches!(err, CacheError::InsideVault));
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn write_then_read_round_trips_and_leaves_no_temp_file() {
        let home = temp_home("roundtrip");
        let cache = DerivedCache::open(&home, "v1", None).expect("open");
        let entry = sample_entry("pic.png", b"png-bytes", "fake@1");
        cache.write(&entry).expect("write");
        assert_eq!(cache.read(&entry.source_sha256), Some(entry.clone()));
        let leftovers: Vec<_> = fs::read_dir(cache.root())
            .expect("list")
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty(), "atomic write left a temp file");
        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn corrupt_entry_is_ignored() {
        let home = temp_home("corrupt");
        let cache = DerivedCache::open(&home, "v1", None).expect("open");
        let hash = sha256_hex(b"png-bytes");
        fs::write(cache.entry_path(&hash), b"{not json").expect("corrupt");
        assert_eq!(cache.read(&hash), None);
        assert!(cache.load_all().is_empty());
        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn is_current_requires_schema_hash_and_producer() {
        let producer = EngineId::new("fake", "1", Vec::new());
        let entry = sample_entry("pic.png", b"abc", &producer.producer_id());
        assert!(is_current(&entry, &entry.source_sha256, &producer));
        assert!(!is_current(&entry, &sha256_hex(b"other"), &producer));
        let other = EngineId::new("fake", "2", Vec::new());
        assert!(!is_current(&entry, &entry.source_sha256, &other));
        let mut stale = entry.clone();
        stale.schema = CACHE_SCHEMA + 1;
        assert!(!is_current(&stale, &stale.source_sha256, &producer));
    }
}
