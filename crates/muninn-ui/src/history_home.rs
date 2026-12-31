//! Native [`StateHome`] for the local version history (competitive R3).
//!
//! The desktop has no OPFS mirror: its state home is the XDG state directory.
//! [`NativeStateHome`] exposes the small slice of that directory that
//! [`HistoryStore`](muninn_core::HistoryStore) needs, with the same key
//! spelling the browser's registered state home uses (`muninn/...`). The
//! native root is `<state home>/muninn`, and every key must be a safe relative
//! path below it: no absolute paths, no `..`, no backslashes or control
//! characters. Traversal is therefore impossible even if a future caller
//! passes a key built from note data.
//!
//! `put` writes a hidden temp file beside the target, fsyncs it and renames it
//! into place, matching the vault's atomic write contract. `remove` is
//! idempotent and `list` returns matching keys sorted, ignoring symlinks and
//! malformed names.

use std::fs::{self, OpenOptions};
use std::io::{self, Write as _};
#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use muninn_core::StateHome;

/// Prefix every state-home key shares; native paths are joined below
/// `<state home>/muninn`.
const APP_PREFIX: &str = "muninn/";

/// Distinguishes temp files written by the same process.
static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// The native state home rooted at `<state home>/muninn`.
#[derive(Clone, Debug)]
pub(crate) struct NativeStateHome {
    root: PathBuf,
}

impl NativeStateHome {
    /// Build a state home over `<state_home>/muninn`.
    pub(crate) fn new(state_home: &Path) -> Self {
        Self {
            root: state_home.join("muninn"),
        }
    }

    fn path_for(&self, key: &str) -> io::Result<PathBuf> {
        validate_key(key)?;
        let rest = key.strip_prefix(APP_PREFIX).ok_or_else(invalid)?;
        if rest.is_empty() {
            return Err(invalid());
        }
        let mut path = self.root.clone();
        for segment in rest.split('/') {
            path.push(segment);
        }
        Ok(path)
    }

    fn checked_path(&self, key: &str) -> io::Result<PathBuf> {
        let path = self.path_for(key)?;
        self.validate_no_symlinks(&path)?;
        Ok(path)
    }

    fn validate_no_symlinks(&self, path: &Path) -> io::Result<()> {
        let rel = path.strip_prefix(&self.root).map_err(|_| invalid())?;
        match fs::symlink_metadata(&self.root) {
            Ok(meta) if meta.file_type().is_symlink() => return Err(permission_denied()),
            Ok(meta) if !meta.is_dir() => return Err(invalid()),
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error),
        }
        let mut current = self.root.clone();
        for component in rel.components() {
            let Component::Normal(part) = component else {
                return Err(invalid());
            };
            current.push(part);
            match fs::symlink_metadata(&current) {
                Ok(meta) if meta.file_type().is_symlink() => return Err(permission_denied()),
                Ok(_) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => break,
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }
}

fn permission_denied() -> io::Error {
    io::Error::new(
        io::ErrorKind::PermissionDenied,
        "state home history path traverses a symbolic link",
    )
}

fn ensure_private_dir(dir: &Path) -> io::Result<()> {
    match fs::symlink_metadata(dir) {
        Ok(meta) if meta.file_type().is_symlink() => return Err(permission_denied()),
        Ok(meta) if meta.is_dir() => return Ok(()),
        Ok(_) => return Err(invalid()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    #[cfg(unix)]
    let builder = {
        let mut builder = fs::DirBuilder::new();
        builder.mode(0o700);
        builder
    };
    #[cfg(not(unix))]
    let builder = fs::DirBuilder::new();
    match builder.create(dir) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            let meta = fs::symlink_metadata(dir)?;
            if meta.file_type().is_symlink() || !meta.is_dir() {
                return Err(permission_denied());
            }
        }
        Err(error) => return Err(error),
    }
    #[cfg(unix)]
    fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
    Ok(())
}

fn create_private_dirs(root: &Path, dir: &Path) -> io::Result<()> {
    if let Some(parent) = root.parent()
        && !parent.exists()
    {
        fs::create_dir_all(parent)?;
    }
    ensure_private_dir(root)?;
    let rel = dir.strip_prefix(root).map_err(|_| invalid())?;
    let mut current = root.to_path_buf();
    for component in rel.components() {
        let Component::Normal(part) = component else {
            return Err(invalid());
        };
        current.push(part);
        ensure_private_dir(&current)?;
    }
    Ok(())
}

fn invalid() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        "state home key must be a safe relative muninn/ path",
    )
}

fn safe_segment(segment: &str) -> bool {
    !segment.is_empty()
        && segment != "."
        && segment != ".."
        && segment
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~'))
}

fn validate_key(key: &str) -> io::Result<()> {
    if key.is_empty() || key.starts_with('/') || key.contains('\\') || key.contains('\0') {
        return Err(invalid());
    }
    if !key.split('/').all(safe_segment) {
        return Err(invalid());
    }
    Ok(())
}

fn validate_prefix(prefix: &str) -> bool {
    if prefix.is_empty() {
        return true;
    }
    if prefix.starts_with('/') || prefix.contains('\\') || prefix.contains('\0') {
        return false;
    }
    let trimmed = prefix.strip_suffix('/').unwrap_or(prefix);
    if trimmed.is_empty() {
        return false;
    }
    trimmed.split('/').all(safe_segment)
}

fn remove_if_present(path: &Path) -> io::Result<()> {
    fs::remove_file(path).or_else(|error| {
        if error.kind() == io::ErrorKind::NotFound {
            Ok(())
        } else {
            Err(error)
        }
    })
}

fn atomic_put(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("history");
    let pid = std::process::id();
    let counter = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let mut created = None;
    for attempt in 0..1000u32 {
        let temp = path.with_file_name(format!(".{name}.tmp-{pid}-{counter}-{attempt}"));
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        options.mode(0o600);
        match options.open(&temp) {
            Ok(file) => {
                created = Some((temp, file));
                break;
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
    let Some((temp, mut file)) = created else {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "could not allocate a unique history temp file",
        ));
    };
    let result = (|| {
        #[cfg(unix)]
        fs::set_permissions(&temp, fs::Permissions::from_mode(0o600))?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

fn key_for_path(root: &Path, path: &Path) -> Option<String> {
    let rel = path.strip_prefix(root).ok()?;
    let mut key = String::from(APP_PREFIX);
    let mut first = true;
    for component in rel.components() {
        let std::path::Component::Normal(part) = component else {
            return None;
        };
        let part = part.to_str()?;
        if !safe_segment(part) {
            return None;
        }
        if !first {
            key.push('/');
        }
        key.push_str(part);
        first = false;
    }
    (!first).then_some(key)
}

fn directory_may_match_prefix(dir_key: &str, prefix: &str) -> bool {
    if prefix.is_empty() || prefix == APP_PREFIX || prefix == APP_PREFIX.trim_end_matches('/') {
        return true;
    }
    let with_slash = format!("{dir_key}/");
    prefix.starts_with(&with_slash) || dir_key.starts_with(prefix) || with_slash.starts_with(prefix)
}

fn collect_files(dir: &Path, root: &Path, prefix: &str, out: &mut Vec<String>) -> io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        let path = entry.path();
        let Some(key) = key_for_path(root, &path) else {
            continue;
        };
        if kind.is_dir() {
            if directory_may_match_prefix(&key, prefix) {
                collect_files(&path, root, prefix, out)?;
            }
        } else if kind.is_file() && key.starts_with(prefix) {
            out.push(key);
        }
    }
    Ok(())
}

impl StateHome for NativeStateHome {
    fn get(&self, key: &str) -> Option<Vec<u8>> {
        let path = self.checked_path(key).ok()?;
        fs::read(path).ok()
    }

    fn put(&self, key: &str, bytes: &[u8]) -> io::Result<()> {
        let path = self.checked_path(key)?;
        if let Some(parent) = path.parent() {
            create_private_dirs(&self.root, parent)?;
        }
        self.validate_no_symlinks(&path)?;
        atomic_put(&path, bytes)
    }

    fn remove(&self, key: &str) -> io::Result<()> {
        remove_if_present(&self.checked_path(key)?)
    }

    fn list(&self, prefix: &str) -> Vec<String> {
        self.list_checked(prefix).unwrap_or_default()
    }

    fn list_checked(&self, prefix: &str) -> io::Result<Vec<String>> {
        if !validate_prefix(prefix) {
            return Ok(Vec::new());
        }
        if !prefix.is_empty() && !prefix.starts_with(APP_PREFIX) && !APP_PREFIX.starts_with(prefix)
        {
            return Ok(Vec::new());
        }
        let mut keys = Vec::new();
        match fs::symlink_metadata(&self.root) {
            Ok(meta) if meta.file_type().is_symlink() => return Err(permission_denied()),
            Ok(meta) if !meta.is_dir() => return Err(invalid()),
            Ok(_) => collect_files(&self.root, &self.root, prefix, &mut keys)?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        keys.sort();
        Ok(keys)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    static TEST_COUNTER: AtomicU64 = AtomicU64::new(0);

    fn temp_home(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "muninn-history-home-{tag}-{}-{}",
            std::process::id(),
            TEST_COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn put_get_list_remove_round_trip_and_sort() {
        let dir = temp_home("roundtrip");
        let home = NativeStateHome::new(&dir);
        let key_b = "muninn/history/aa/62/20-1";
        let key_a = "muninn/history/aa/61/10-1";
        home.put(key_b, b"two").unwrap();
        home.put(key_a, b"one").unwrap();
        assert_eq!(home.get(key_a).as_deref(), Some(&b"one"[..]));
        assert_eq!(home.get(key_b).as_deref(), Some(&b"two"[..]));
        assert_eq!(home.list("muninn/history/"), vec![key_a, key_b]);
        assert_eq!(home.list("muninn/history/aa/61/"), vec![key_a]);
        assert!(home.list("muninn/other/").is_empty());
        assert_eq!(
            fs::read(dir.join("muninn/history/aa/61/10-1")).unwrap(),
            b"one"
        );

        // A put replaces whole bytes; remove is idempotent.
        home.put(key_a, b"replaced").unwrap();
        assert_eq!(home.get(key_a).as_deref(), Some(&b"replaced"[..]));
        home.remove(key_a).unwrap();
        home.remove(key_a).unwrap();
        assert_eq!(home.get(key_a), None);
        assert_eq!(home.list("muninn/history/"), vec![key_b]);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn unsafe_keys_and_prefixes_are_refused_and_never_escape() {
        let dir = temp_home("keys");
        let home = NativeStateHome::new(&dir);
        for key in [
            "",
            "/abs",
            "../escape",
            "muninn/../escape",
            "muninn/a//b",
            "muninn/a/./b",
            "muninn/a\\b",
            "muninn/a\0b",
            "other/key",
            "muninn/a:b",
        ] {
            assert_eq!(
                home.put(key, b"x").unwrap_err().kind(),
                io::ErrorKind::InvalidInput,
                "{key:?}"
            );
            assert_eq!(
                home.remove(key).unwrap_err().kind(),
                io::ErrorKind::InvalidInput,
                "{key:?}"
            );
            assert_eq!(home.get(key), None, "{key:?}");
        }
        for prefix in ["../", "muninn/../", "muninn/a\\b/", "/abs"] {
            assert!(home.list(prefix).is_empty(), "{prefix:?}");
        }
        assert!(!dir.join("muninn").exists() || fs::read_dir(&dir).unwrap().count() == 0);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_default_clock_is_unix_seconds() {
        let dir = temp_home("clock");
        let home = NativeStateHome::new(&dir);
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        assert!(muninn_core::StateHome::now_secs(&home) + 5 >= now);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_listing_failure_is_reported_instead_of_looking_empty() {
        let dir = temp_home("listing-failure");
        fs::write(dir.join("muninn"), b"not a directory").unwrap();
        let home = NativeStateHome::new(&dir);
        assert!(home.list_checked("muninn/history/").is_err());
        assert!(home.list("muninn/history/").is_empty());
        let store = muninn_core::HistoryStore::new(std::sync::Arc::new(home), "vault").unwrap();
        assert!(store.remove_note("Secret.md").is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn unrelated_unreadable_subtrees_do_not_break_a_prefix_listing() {
        use std::os::unix::fs::PermissionsExt;

        let dir = temp_home("prefix-pruning");
        let home = NativeStateHome::new(&dir);
        let key = "muninn/history/aa/61/10-1";
        home.put(key, b"one").unwrap();
        let unrelated = dir.join("muninn/unrelated");
        fs::create_dir_all(&unrelated).unwrap();
        fs::set_permissions(&unrelated, fs::Permissions::from_mode(0o000)).unwrap();
        let readable = fs::read_dir(&unrelated).is_err();
        assert_eq!(
            home.list_checked("muninn/history/aa/61/").unwrap(),
            vec![key]
        );
        assert_eq!(home.list("muninn/history/aa/61/"), vec![key]);
        if !readable {
            assert!(
                home.list_checked("muninn/unrelated/").is_err(),
                "errors inside the requested subtree still propagate"
            );
        }
        fs::set_permissions(&unrelated, fs::Permissions::from_mode(0o700)).unwrap();
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn new_history_files_and_directories_are_owner_only() {
        let dir = temp_home("permissions");
        let home = NativeStateHome::new(&dir);
        let key = "muninn/history/aa/61/10-1";
        home.put(key, b"secret").unwrap();
        let file = dir.join("muninn/history/aa/61/10-1");
        assert_eq!(
            fs::metadata(&file).unwrap().permissions().mode() & 0o777,
            0o600
        );
        let folder = dir.join("muninn/history/aa/61");
        assert_eq!(
            fs::metadata(&folder).unwrap().permissions().mode() & 0o777,
            0o700
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_history_ancestors_are_refused() {
        use std::os::unix::fs::symlink;

        let dir = temp_home("symlink");
        let outside = temp_home("symlink-outside");
        let home = NativeStateHome::new(&dir);
        fs::create_dir_all(dir.join("muninn")).unwrap();
        symlink(&outside, dir.join("muninn/history")).unwrap();
        let key = "muninn/history/aa/61/10-1";
        let error = home.put(key, b"secret").unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        assert_eq!(home.get(key), None);
        assert!(!outside.join("aa/61/10-1").exists());
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_dir_all(&outside);
    }
}
