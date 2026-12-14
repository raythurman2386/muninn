//! The Android host half of Settings › Vaults for folder vaults (#471).
//!
//! [`muninn_ui::saf_vaults`] owns the rows and the state transitions; this
//! module answers its four questions with the audited JNI bridge:
//!
//! - **pick**: launch `ACTION_OPEN_DOCUMENT_TREE` through the activity. The
//!   answer is asynchronous, so this only asks; [`drain`] delivers it later.
//! - **open**: [`muninn_android_saf::open_tree`] takes or reuses the persistable
//!   grant and builds a `SafStore`. The store is also registered weakly here, so
//!   Refresh can drop its cache and an attachment can become an `ACTION_VIEW`
//!   document URI without the UI ever naming a JNI type.
//! - **grant** / **release**: the live persisted bits, and giving the grant
//!   back without deleting a document.
//! - **root_of**: the synthetic root for a tree URI, so a relaunch can recognise
//!   the `last_vault` a folder vault persisted.
//!
//! # Why a store registry
//!
//! `muninn-ui` holds the open vault as `Arc<dyn VaultStore>`. Refresh and
//! attachment viewing need the concrete `SafStore` (its cache, its tree URI and
//! its document ids), and downcasting a trait object would put a SAF type in
//! the shared crate. The host opened the store, so the host keeps a weak handle
//! to it and looks it up by the open vault's root. The handle drops with the
//! vault; nothing here keeps a provider descriptor open.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};

use muninn_core::VaultStore;
use muninn_ui::SafVault;
use muninn_ui::saf_vaults::{SafOpenError, SafPickOutcome, SafVaultHooks};

/// The open folder stores, keyed by synthetic root.
///
/// A `Weak` entry is enough: the vault owns the store for as long as it is
/// open, and a stale key is removed on the next lookup.
static STORES: std::sync::OnceLock<Mutex<HashMap<PathBuf, Weak<muninn_android_saf::SafStore>>>> =
    std::sync::OnceLock::new();

fn stores() -> MutexGuard<'static, HashMap<PathBuf, Weak<muninn_android_saf::SafStore>>> {
    STORES
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

fn register(root: &Path, store: &Arc<muninn_android_saf::SafStore>) {
    stores().insert(root.to_path_buf(), Arc::downgrade(store));
}

fn lookup(root: &Path) -> Option<Arc<muninn_android_saf::SafStore>> {
    let mut map = stores();
    let store = map.get(root).and_then(Weak::upgrade);
    if store.is_none() {
        map.remove(root);
    }
    store
}

/// A folder-picker answer waiting for the app's poll, plus the boot restore.
struct Pending {
    /// `last_vault` from the settings file, when it named a folder vault.
    restore: Option<PathBuf>,
    /// Descriptors a loaded file held past the cap, to release once the bridge
    /// is installed.
    overflow: Vec<SafVault>,
}

static PENDING: Mutex<Pending> = Mutex::new(Pending {
    restore: None,
    overflow: Vec::new(),
});

/// Register the folder-vault hooks with the shared UI. Called once at boot.
pub fn install() {
    muninn_ui::saf_vaults::install(SafVaultHooks {
        pick,
        open,
        grant,
        release,
        root_of,
        invalidate,
        view,
    });
}

/// Remember the folder vault a previous session left open, and the descriptors
/// a loaded file held past the cap.
///
/// Neither can run at boot: the Kotlin bridge is installed by the activity
/// *after* `RuneView`'s `init()` (and therefore after `init()` built the
/// state). [`drain`] performs both on the first poll where
/// [`muninn_android_saf::bridge_installed`] is true.
pub fn defer_restore(restore: Option<PathBuf>, overflow: Vec<SafVault>) {
    *PENDING.lock().unwrap_or_else(PoisonError::into_inner) = Pending { restore, overflow };
}

/// Apply folder-picker answers and the deferred boot step. Returns whether the
/// window should redraw.
///
/// Called from the phone's poll. Until the bridge exists this is a no-op, so a
/// failed Kotlin install leaves the app on the app-private default instead of
/// looping.
pub fn drain(state: &mut muninn_ui::State) -> bool {
    if !muninn_android_saf::bridge_installed() {
        return false;
    }
    let mut changed = false;
    while let Some(outcome) = muninn_android_saf::take_pick() {
        changed |= state.apply_saf_pick(into_ui(outcome));
    }
    let pending = {
        let mut guard = PENDING.lock().unwrap_or_else(PoisonError::into_inner);
        std::mem::replace(
            &mut *guard,
            Pending {
                restore: None,
                overflow: Vec::new(),
            },
        )
    };
    if !pending.overflow.is_empty() {
        state.release_saf_overflow(&pending.overflow);
        changed = true;
    }
    if let Some(last) = pending.restore {
        changed |= state.restore_saf_vault(&last);
    }
    changed
}

/// Translate the JNI crate's outcome into the shared UI's vocabulary.
fn into_ui(outcome: muninn_android_saf::PickOutcome) -> SafPickOutcome {
    match outcome {
        muninn_android_saf::PickOutcome::Picked {
            uri,
            label,
            provider,
            grant,
        } => SafPickOutcome::Picked {
            uri,
            label,
            provider,
            grant,
        },
        muninn_android_saf::PickOutcome::Cancelled => SafPickOutcome::Cancelled,
        muninn_android_saf::PickOutcome::Loading => SafPickOutcome::Loading,
        muninn_android_saf::PickOutcome::Failed { detail } => SafPickOutcome::Failed { detail },
    }
}

fn pick() -> Result<(), String> {
    muninn_android_saf::pick_tree().map_err(|error| error.to_string())
}

fn open(uri: &str, persist: bool) -> Result<Arc<dyn VaultStore>, SafOpenError> {
    let store =
        muninn_android_saf::open_tree(uri, persist).map_err(|error| match error.kind() {
            std::io::ErrorKind::PermissionDenied => SafOpenError::Grant,
            _ => SafOpenError::Other(error.to_string()),
        })?;
    register(store.root(), &store);
    Ok(store)
}

fn grant(uri: &str) -> u32 {
    muninn_android_saf::tree_grant(uri).unwrap_or(0)
}

fn release(uri: &str) -> bool {
    muninn_android_saf::release_tree(uri).unwrap_or(false)
}

fn root_of(uri: &str) -> PathBuf {
    muninn_android_saf::synthetic_root(uri)
}

fn invalidate(root: &Path) -> bool {
    match lookup(root) {
        Some(store) => {
            store.invalidate();
            true
        }
        None => false,
    }
}

fn view(root: &Path, path: &Path) -> bool {
    let Some(store) = lookup(root) else {
        return false;
    };
    let Ok(document) = store.document_id(path) else {
        return false;
    };
    muninn_android_saf::view_document(store.tree_uri(), &document).is_ok()
}
