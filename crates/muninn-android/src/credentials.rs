//! Android credential storage, encrypted with a key the Android Keystore holds.
//!
//! Each account gets one file under `files/muninn-state/credentials/`, named
//! after `sha256(CredentialKey::account())` so a filename never carries a
//! provider, binding id or token. The file is:
//!
//! ```text
//! version(1) || nonce(12) || AES-256-GCM ciphertext
//! ```
//!
//! The associated data is the account string, so a file moved to another
//! account (or another key) fails authentication instead of decrypting. The
//! plaintext is exactly [`TokenSet::to_store_json`](muninn_sync::TokenSet), the
//! same JSON the desktop keyring and the browser's memory store use.
//!
//! The 32-byte data key is generated and wrapped by
//! `dev.rune.MuninnKeystore` (alias `muninn.credentials.v1`) and handed to this
//! process once through the crate's small `jni` module. Rust never sees the Keystore key, and
//! this module never writes the data key to disk. If Kotlin cannot unwrap the
//! key (device reset, lock-screen change, a wiped alias), it reports failure
//! and the user signs in again; [`AndroidCredentialStore::from_installed_key`]
//! returns [`SyncError::Credentials`] rather than panicking.
//!
//! Host builds and unit tests construct the store with
//! [`AndroidCredentialStore::with_key`], so the encryption format is tested on
//! Linux without an Android Keystore.

use std::fs;
use std::io::{self, Read as _, Write as _};
use std::path::{Path, PathBuf};

use aes_gcm::aead::{Aead as _, KeyInit as _, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use muninn_sync::{CredentialKey, CredentialStore, SyncError, TokenSet};
use sha2::{Digest as _, Sha256};
use zeroize::Zeroizing;

/// Directory below the app's state home (`files/muninn-state`).
pub const CREDENTIALS_DIR: &str = "credentials";

/// The wrapped data-key blob Kotlin writes next to the ciphertext files.
/// Public so the Kotlin side and this module can document the same name.
pub const KEY_BLOB_FILE: &str = "data.key";

/// File extension for one account's ciphertext.
const CREDENTIAL_EXT: &str = "cred";

/// The only envelope version this build writes and reads.
const FORMAT_VERSION: u8 = 1;

/// AES-GCM nonce length in bytes.
const NONCE_LEN: usize = 12;

/// AES-GCM tag length in bytes.
const TAG_LEN: usize = 16;

/// Data-key length in bytes.
const KEY_LEN: usize = 32;

/// A stored token set is a few kilobytes at most. Refuse anything larger
/// before allocating, so a corrupt or hostile file cannot make the app read an
/// unbounded blob into memory.
const MAX_CREDENTIAL_BLOB: u64 = 64 * 1024;

/// The Android-app-private credential store.
///
/// `Send + Sync` comes from the immutable directory and key. No `Debug`
/// implementation exists: a derive would make it too easy to print the key.
pub struct AndroidCredentialStore {
    dir: PathBuf,
    key: Zeroizing<[u8; KEY_LEN]>,
}

impl AndroidCredentialStore {
    /// A stable, locale-free name for diagnostics. Never a secret.
    #[must_use]
    pub fn backend_name() -> &'static str {
        "android-keystore-aes-gcm"
    }

    /// Build a store under `<state_home>/credentials` with a fixed data key.
    ///
    /// Android uses [`Self::from_installed_key`] after Kotlin installs the
    /// Keystore-unwrapped key. Tests and host tooling use this constructor.
    #[must_use]
    pub fn with_key(state_home: impl Into<PathBuf>, key: [u8; KEY_LEN]) -> Self {
        Self {
            dir: state_home.into().join(CREDENTIALS_DIR),
            key: Zeroizing::new(key),
        }
    }

    /// Build the store from the key Kotlin handed to this process.
    ///
    /// # Errors
    ///
    /// [`SyncError::Credentials`] when Kotlin has not installed a key yet or
    /// could not unwrap it. That is a recoverable sign-out, not a crash.
    pub fn from_installed_key(state_home: &Path) -> Result<Self, SyncError> {
        let Some(key) = crate::jni::installed_data_key() else {
            return Err(credentials_error(
                "Android Keystore key is not available; sign in again",
            ));
        };
        Ok(Self::with_key(state_home, key))
    }

    /// The directory holding this store's ciphertext files and key blob.
    #[must_use]
    pub fn directory(&self) -> &Path {
        &self.dir
    }

    fn path_for(&self, account: &str) -> PathBuf {
        let mut name = String::with_capacity(64 + 1 + CREDENTIAL_EXT.len());
        for byte in Sha256::digest(account.as_bytes()) {
            // Writing to a String cannot fail, and this keeps the digest
            // lowercase hex without pulling in another crate.
            use std::fmt::Write as _;
            let _ = write!(name, "{byte:02x}");
        }
        name.push('.');
        name.push_str(CREDENTIAL_EXT);
        self.dir.join(name)
    }

    fn cipher(&self) -> Result<Aes256Gcm, SyncError> {
        Aes256Gcm::new_from_slice(&*self.key)
            .map_err(|_| credentials_error("credential key has the wrong length"))
    }

    fn seal(&self, key: &CredentialKey, token: &TokenSet) -> Result<Vec<u8>, SyncError> {
        let plaintext = Zeroizing::new(token.to_store_json());
        let mut nonce = [0u8; NONCE_LEN];
        getrandom::fill(&mut nonce)
            .map_err(|_| credentials_error("the OS random source is unavailable"))?;
        let nonce = Nonce::try_from(&nonce[..])
            .map_err(|_| credentials_error("could not build the AES-GCM nonce"))?;
        let ciphertext = self
            .cipher()?
            .encrypt(
                &nonce,
                Payload {
                    msg: plaintext.as_bytes(),
                    aad: key.account().as_bytes(),
                },
            )
            .map_err(|_| credentials_error("could not encrypt the credential"))?;

        let mut blob = Vec::with_capacity(1 + NONCE_LEN + ciphertext.len());
        blob.push(FORMAT_VERSION);
        blob.extend_from_slice(nonce.as_slice());
        blob.extend_from_slice(&ciphertext);
        Ok(blob)
    }

    fn open(&self, key: &CredentialKey, blob: &[u8]) -> Result<TokenSet, SyncError> {
        if blob.len() < 1 + NONCE_LEN + TAG_LEN {
            return Err(corrupt_credential());
        }
        if blob[0] != FORMAT_VERSION {
            return Err(corrupt_credential());
        }
        let nonce = Nonce::try_from(&blob[1..1 + NONCE_LEN]).map_err(|_| corrupt_credential())?;
        let plaintext = Zeroizing::new(
            self.cipher()?
                .decrypt(
                    &nonce,
                    Payload {
                        msg: &blob[1 + NONCE_LEN..],
                        aad: key.account().as_bytes(),
                    },
                )
                .map_err(|_| corrupt_credential())?,
        );
        let text = std::str::from_utf8(&plaintext)
            .map_err(|_| credentials_error("stored credential is not UTF-8"))?;
        TokenSet::from_store_json(text)
    }
}

/// A store that opens the Keystore-backed implementation on each operation.
///
/// The host installs sync hooks before the activity can install the data key.
/// Capturing a concrete store at that point would leave Connect permanently
/// "signed out" even though the key arrives moments later; resolving it here
/// makes the ordering irrelevant and still fails closed if no key ever arrives.
pub struct LazyAndroidCredentialStore {
    state_home: PathBuf,
}

impl LazyAndroidCredentialStore {
    #[must_use]
    pub fn new(state_home: impl Into<PathBuf>) -> Self {
        Self {
            state_home: state_home.into(),
        }
    }
}

impl CredentialStore for LazyAndroidCredentialStore {
    fn get(&self, key: &CredentialKey) -> Result<Option<TokenSet>, SyncError> {
        AndroidCredentialStore::from_installed_key(&self.state_home)?.get(key)
    }

    fn put(&self, key: &CredentialKey, token: &TokenSet) -> Result<(), SyncError> {
        AndroidCredentialStore::from_installed_key(&self.state_home)?.put(key, token)
    }

    fn delete(&self, key: &CredentialKey) -> Result<(), SyncError> {
        AndroidCredentialStore::from_installed_key(&self.state_home)?.delete(key)
    }
}

impl CredentialStore for AndroidCredentialStore {
    fn get(&self, key: &CredentialKey) -> Result<Option<TokenSet>, SyncError> {
        match read_credential(&self.path_for(&key.account()))? {
            Some(blob) => self.open(key, &blob).map(Some),
            None => Ok(None),
        }
    }

    fn put(&self, key: &CredentialKey, token: &TokenSet) -> Result<(), SyncError> {
        if token.access.is_empty() {
            return Err(credentials_error("refusing to store an empty access token"));
        }
        let blob = self.seal(key, token)?;
        write_private(&self.path_for(&key.account()), &blob)
            .map_err(|error| credentials_error(format!("could not write the credential: {error}")))
    }

    fn delete(&self, key: &CredentialKey) -> Result<(), SyncError> {
        missing_is_none(fs::remove_file(self.path_for(&key.account())))?;
        Ok(())
    }
}

/// Treat a missing file as "no credential" and every other IO failure as the
/// credential store refusing the request. Used by `delete`, where nothing is
/// read back.
fn missing_is_none<T>(result: io::Result<T>) -> Result<Option<T>, SyncError> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err(credentials_error("could not access the stored credential")),
    }
}

/// Read one stored envelope, refusing an implausibly large file before
/// allocating. The size is checked twice: `metadata` can be stale if the file
/// grows between the two calls, so the read itself is capped too.
fn read_credential(path: &Path) -> Result<Option<Vec<u8>>, SyncError> {
    let file = match fs::File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(credentials_error("could not access the stored credential")),
    };
    let too_large = || credentials_error("stored credential is larger than any token set");
    let length = file
        .metadata()
        .map_err(|_| credentials_error("could not inspect the stored credential"))?
        .len();
    if length > MAX_CREDENTIAL_BLOB {
        return Err(too_large());
    }
    let mut blob = Vec::with_capacity(usize::try_from(length).unwrap_or(0));
    file.take(MAX_CREDENTIAL_BLOB + 1)
        .read_to_end(&mut blob)
        .map_err(|_| credentials_error("could not read the stored credential"))?;
    if blob.len() as u64 > MAX_CREDENTIAL_BLOB {
        return Err(too_large());
    }
    Ok(Some(blob))
}

fn credentials_error(detail: impl Into<String>) -> SyncError {
    SyncError::Credentials {
        detail: detail.into(),
    }
}

fn corrupt_credential() -> SyncError {
    credentials_error("stored credential is corrupt or belongs to another key")
}

/// Names a temporary file for an atomic write. Concurrent writers of the same
/// account must not share one path.
static NEXT_TEMP: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Write a file only the app's user can read, atomically.
///
/// The temporary file is created with mode 0600 before any bytes are written,
/// so a crash cannot leave a world-readable partial file.
pub(crate) fn write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let parent = path.parent().ok_or_else(|| {
        io::Error::new(io::ErrorKind::InvalidInput, "credential path has no parent")
    })?;
    fs::create_dir_all(parent)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        fs::set_permissions(parent, fs::Permissions::from_mode(0o700))?;
    }

    let mut temporary = path.to_path_buf();
    let serial = NEXT_TEMP.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    temporary.set_extension(format!("tmp{}-{serial}", std::process::id()));
    {
        let mut options = fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            options.mode(0o600);
        }
        let mut file = options.open(&temporary)?;
        file.write_all(bytes)?;
        file.sync_all()?;
    }

    if let Err(error) = fs::rename(&temporary, path) {
        let _ = fs::remove_file(&temporary);
        return Err(error);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    }
    // Persist the rename, not just the bytes: without a directory sync a crash
    // can leave the old file (or none) after the fsync'd write looked durable.
    // Best-effort, because FUSE-backed app dirs may refuse directory fsync.
    #[cfg(unix)]
    if let Ok(directory) = fs::File::open(parent) {
        let _ = directory.sync_all();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use muninn_sync::Secret;

    use crate::test_support::{credential_key, temp_dir};

    use super::*;

    fn key() -> CredentialKey {
        credential_key("abcdef0123456789")
    }

    fn token(access: &str) -> TokenSet {
        TokenSet {
            access: Secret::new(access),
            refresh: Some(Secret::new("refresh-secret")),
            expires_unix_ms: Some(1_800_000_000_000),
            account: "person@example.com".to_owned(),
        }
    }

    #[test]
    fn round_trips_without_plaintext_on_disk() {
        let home = temp_dir("round-trip");
        let store = AndroidCredentialStore::with_key(&home, [7; KEY_LEN]);
        let key = key();

        assert!(store.get(&key).unwrap().is_none());
        store.put(&key, &token("access-secret")).unwrap();

        let loaded = store.get(&key).unwrap().unwrap();
        assert_eq!(loaded.access.expose(), "access-secret");
        assert_eq!(
            loaded.refresh.as_ref().map(Secret::expose),
            Some("refresh-secret")
        );
        assert_eq!(loaded.expires_unix_ms, Some(1_800_000_000_000));

        let path = store.path_for(&key.account());
        let bytes = fs::read(&path).unwrap();
        assert_eq!(bytes[0], FORMAT_VERSION);
        assert!(bytes.len() > 1 + NONCE_LEN + TAG_LEN);
        assert!(
            !bytes
                .windows(b"access-secret".len())
                .any(|window| window == b"access-secret"),
            "the token must not appear in the file"
        );
        assert!(!path.to_string_lossy().contains("access-secret"));
        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn empty_access_token_is_refused() {
        let home = temp_dir("empty");
        let store = AndroidCredentialStore::with_key(&home, [8; KEY_LEN]);
        let error = store.put(&key(), &token("")).unwrap_err();
        assert!(matches!(error, SyncError::Credentials { .. }));
        assert!(error.to_string().contains("empty access token"));
        assert!(
            store.get(&key()).unwrap().is_none(),
            "a refused put must not write a file"
        );
        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn corrupt_ciphertext_is_a_credentials_error_and_never_panics() {
        let home = temp_dir("corrupt");
        let store = AndroidCredentialStore::with_key(&home, [9; KEY_LEN]);
        let key = key();
        store.put(&key, &token("access-secret")).unwrap();
        let path = store.path_for(&key.account());

        for corrupt in [
            Vec::new(),
            vec![FORMAT_VERSION; NONCE_LEN],
            {
                let mut bytes = fs::read(&path).unwrap();
                bytes[0] = FORMAT_VERSION + 1;
                bytes
            },
            {
                let mut bytes = fs::read(&path).unwrap();
                let last = bytes.len() - 1;
                bytes[last] ^= 0xff;
                bytes
            },
        ] {
            fs::write(&path, &corrupt).unwrap();
            let error = store.get(&key).unwrap_err();
            assert!(matches!(error, SyncError::Credentials { .. }));
        }
        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn a_file_from_another_key_fails_closed() {
        let home = temp_dir("other-key");
        let first = AndroidCredentialStore::with_key(&home, [1; KEY_LEN]);
        let second = AndroidCredentialStore::with_key(&home, [2; KEY_LEN]);
        first.put(&key(), &token("access-secret")).unwrap();
        assert!(matches!(
            second.get(&key()),
            Err(SyncError::Credentials { .. })
        ));
        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn an_oversized_credential_file_is_refused() {
        let home = temp_dir("oversized");
        let store = AndroidCredentialStore::with_key(&home, [6; KEY_LEN]);
        let key = key();
        fs::create_dir_all(store.directory()).expect("credential dir");
        fs::write(
            store.path_for(&key.account()),
            vec![0u8; usize::try_from(MAX_CREDENTIAL_BLOB).expect("fits") + 1],
        )
        .expect("plant oversized blob");
        let error = store.get(&key).unwrap_err();
        assert!(matches!(error, SyncError::Credentials { .. }));
        assert!(error.to_string().contains("larger than any token set"));
        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn delete_is_idempotent() {
        let home = temp_dir("delete");
        let store = AndroidCredentialStore::with_key(&home, [3; KEY_LEN]);
        let key = key();
        store.delete(&key).unwrap();
        store.put(&key, &token("access-secret")).unwrap();
        store.delete(&key).unwrap();
        store.delete(&key).unwrap();
        assert!(store.get(&key).unwrap().is_none());
        let _ = fs::remove_dir_all(&home);
    }

    #[cfg(unix)]
    #[test]
    fn credential_files_are_owner_only() {
        use std::os::unix::fs::PermissionsExt as _;

        let home = temp_dir("mode");
        let store = AndroidCredentialStore::with_key(&home, [4; KEY_LEN]);
        let key = key();
        store.put(&key, &token("access-secret")).unwrap();
        let path = store.path_for(&key.account());
        let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "credential file mode is {mode:o}");
        let dir_mode = fs::metadata(store.directory())
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(dir_mode, 0o700, "credential directory mode is {dir_mode:o}");
        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn a_missing_keystore_key_is_a_recoverable_sign_out() {
        let home = temp_dir("missing-key");
        let Err(error) = AndroidCredentialStore::from_installed_key(&home) else {
            panic!("no key was installed, so the store must not open");
        };
        assert!(matches!(error, SyncError::Credentials { .. }));
        assert!(error.to_string().contains("sign in again"));
        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn accounts_get_distinct_files() {
        let home = temp_dir("accounts");
        let store = AndroidCredentialStore::with_key(&home, [5; KEY_LEN]);
        let first = key();
        let second = credential_key("0123456789abcdef");
        assert_ne!(
            store.path_for(&first.account()),
            store.path_for(&second.account())
        );
        store.put(&first, &token("first")).unwrap();
        store.put(&second, &token("second")).unwrap();
        assert_eq!(store.get(&first).unwrap().unwrap().access.expose(), "first");
        assert_eq!(
            store.get(&second).unwrap().unwrap().access.expose(),
            "second"
        );
        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn lazy_store_fails_closed_when_no_key_is_installed() {
        // Host tests never install a JNI key. The lazy store must report a
        // recoverable credentials error, not claim there is no token.
        let store = LazyAndroidCredentialStore::new(temp_dir("lazy-no-key"));
        let error = store.get(&key()).unwrap_err();
        assert!(matches!(error, SyncError::Credentials { .. }));
        assert!(error.to_string().contains("sign in again"));
    }
}
