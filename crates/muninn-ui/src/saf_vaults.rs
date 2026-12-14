//! Android folder vaults: the host seam and the Settings actions (#471).
//!
//! A folder vault is a Storage Access Framework **tree** the person picked with
//! Android's `ACTION_OPEN_DOCUMENT_TREE` dialog. The phone stores and scans it
//! through [`muninn_saf`](https://docs.rs/muninn-saf)'s `SafStore`, but the
//! shared UI cannot depend on that crate (it is not portable to the browser),
//! and it cannot call JNI. So this module owns the two host-agnostic halves:
//!
//! - [`SafVaultHooks`], the operations only the host can perform: launch the
//!   picker, open a tree into a `VaultStore`, read the live grant, release the
//!   grant, name a tree's synthetic root, drop the open store's cache and hand
//!   an attachment to `ACTION_VIEW`. The Android host registers them at boot.
//!   Desktop and web register nothing, so Settings never draws the section and
//!   no code path can open an Android tree there.
//! - The [`State`] transitions behind the Settings rows: pick, open, reconnect,
//!   refresh and remove. They run here, not in the view, so a headless test can
//!   drive them with fake hooks.
//!
//! Picking is asynchronous because the system dialog is another activity: the
//! host's `pick` only launches it, and the outcome arrives in a later frame as
//! a [`SafPickOutcome`] the host's poll hands to [`State::apply_saf_pick`].
//!
//! # What a folder vault is not
//!
//! Removing a descriptor releases Android's permission and **never deletes a
//! document**. Writing happens in place (no atomic replace), the vault's
//! recovery copy is the safety net, and Drive sync is refused for a tree because
//! the sync engine needs POSIX rename and a local path. Those limits are
//! reported by the Settings surface and the Sync tab instead of being papered
//! over.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

use muninn_core::VaultStore;
use muninn_i18n::{Key as TextKey, t};

use crate::State;
use crate::settings::{SAF_GRANT_READ, SAF_GRANT_WRITE, SafVault};

/// The host operations a folder vault needs.
///
/// Every callback is a plain function pointer, like [`crate::vault_transfer`]'s
/// hooks: the Android host answers from process-wide state (its JNI bridge and
/// the open stores), and a test can substitute its own.
#[derive(Clone, Copy, Debug)]
pub struct SafVaultHooks {
    /// Launch Android's folder picker. Returns once the dialog is requested;
    /// the answer arrives through the host's poll as a [`SafPickOutcome`].
    pub pick: fn() -> Result<(), String>,
    /// Open `uri` into a store. `persist` asks Android to keep the grant; the
    /// host must fail rather than report success when no persistable read grant
    /// exists.
    pub open: fn(&str, bool) -> Result<SafOpenedStore, SafOpenError>,
    /// The live `SAF_GRANT_*` bits for a tree, or zero when the grant is gone.
    pub grant: fn(&str) -> u32,
    /// Release the persisted grant. Never deletes a document.
    pub release: fn(&str) -> bool,
    /// The synthetic root a tree URI opens as. Used to recognise the persisted
    /// `last_vault` after a relaunch without trusting a path.
    pub root_of: fn(&str) -> PathBuf,
    /// Drop the open tree's cached paths and flags (the Refresh action).
    pub invalidate: fn(&Path) -> bool,
    /// Open one attachment through `ACTION_VIEW`. `root` is the synthetic
    /// vault root, `path` the attachment inside it.
    pub view: fn(&Path, &Path) -> bool,
}

/// The store one folder tree opens into.
pub type SafOpenedStore = Arc<dyn VaultStore>;

/// Why opening a tree failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SafOpenError {
    /// Android kept no read grant for the tree, or dropped it. The person has
    /// to choose the folder again.
    Grant,
    /// Any other refusal. The detail is for the log; the surface shows the
    /// catalogued line.
    Other(String),
}

/// One folder-picker answer, handed to [`State::apply_saf_pick`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SafPickOutcome {
    /// The person chose a tree and Android kept at least a read grant.
    Picked {
        /// The `content://…/tree/…` URI.
        uri: String,
        /// The folder's display name, from the provider.
        label: String,
        /// The document provider authority.
        provider: String,
        /// The grant bits Android reported after taking the persistable grant.
        grant: u32,
    },
    /// The person closed the picker.
    Cancelled,
    /// DocumentsUI is still materialising the folder; nothing was opened.
    Loading,
    /// The picker could not launch, or the provider refused the grant.
    Failed {
        /// Host detail for the log.
        detail: String,
    },
}

/// How Settings draws one folder vault.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SafVaultState {
    /// This tree is the open vault and its grant is live.
    Open,
    /// The grant is live and the tree can be opened.
    Ready,
    /// Android no longer has the grant. Only choosing the folder again helps.
    GrantLost,
}

static HOOKS: OnceLock<Mutex<Option<Arc<SafVaultHooks>>>> = OnceLock::new();

fn slot() -> &'static Mutex<Option<Arc<SafVaultHooks>>> {
    HOOKS.get_or_init(|| Mutex::new(None))
}

fn lock() -> MutexGuard<'static, Option<Arc<SafVaultHooks>>> {
    slot().lock().unwrap_or_else(PoisonError::into_inner)
}

/// Register this session's Android folder-vault host. A later install replaces
/// the previous one, which keeps test setup honest without a process restart.
pub fn install(hooks: SafVaultHooks) {
    *lock() = Some(Arc::new(hooks));
}

/// Drop the registered hooks. Tests only; a phone installs once.
pub fn uninstall_for_tests() {
    *lock() = None;
}

/// Whether this session has an Android folder-vault host.
#[must_use]
pub fn installed() -> bool {
    lock().is_some()
}

fn hooks() -> Option<Arc<SafVaultHooks>> {
    lock().as_ref().map(Arc::clone)
}

/// Serialize tests that install the process-wide hooks.
#[cfg(test)]
pub(crate) fn test_guard() -> MutexGuard<'static, ()> {
    static TEST_LOCK: Mutex<()> = Mutex::new(());
    TEST_LOCK.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Open one attachment through the registered host.
///
/// Returns `false` when no host is installed, the vault is not a tree, or the
/// host could not hand the document to another app. The caller keeps its own
/// honest error for that case.
pub(crate) fn view_attachment(root: &Path, path: &Path) -> bool {
    hooks().is_some_and(|hooks| (hooks.view)(root, path))
}

fn now_unix_seconds() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

/// The authority in `content://<authority>/tree/...`.
fn uri_authority(uri: &str) -> String {
    uri.strip_prefix("content://")
        .and_then(|rest| rest.split('/').next())
        .unwrap_or_default()
        .to_owned()
}

fn masked(grant: u32) -> u32 {
    grant & (SAF_GRANT_READ | SAF_GRANT_WRITE)
}

impl State {
    /// The folder vaults Settings lists, newest first.
    #[must_use]
    pub fn saf_vaults(&self) -> &[SafVault] {
        &self.settings.saf_vaults
    }

    /// Whether this session can draw and drive the folder-vault surface: a
    /// phone layout, a registered host, and a host that asked for the surface.
    #[must_use]
    pub fn saf_vaults_available(&self) -> bool {
        self.saf_surface && self.app_private_vaults().is_some() && installed()
    }

    /// Ask this state to draw the folder-vault surface.
    ///
    /// The phone host calls this after registering [`SafVaultHooks`]. Keeping
    /// the request on the state (rather than only on the process-wide hooks)
    /// is what lets a headless test draw the phone tab on any host and keeps an
    /// unrelated window from growing rows it cannot drive.
    pub fn install_saf_vault_surface(&mut self) {
        self.saf_surface = true;
    }

    /// The tree URI of the open vault, when the open vault is a folder vault.
    #[must_use]
    pub fn saf_open_uri(&self) -> Option<&str> {
        self.saf_open.as_deref()
    }

    /// Whether the open vault is an Android folder vault.
    #[must_use]
    pub fn is_saf_vault(&self) -> bool {
        self.saf_open.is_some()
    }

    /// Whether a folder picker is waiting for its answer.
    #[must_use]
    pub fn saf_picking(&self) -> bool {
        self.saf_picking
    }

    /// How the Settings row for `vault` should read.
    #[must_use]
    pub fn saf_vault_state(&self, vault: &SafVault) -> SafVaultState {
        if self.saf_open.as_deref() == Some(vault.uri.as_str()) && vault.can_read() {
            return SafVaultState::Open;
        }
        if !vault.can_read() {
            return SafVaultState::GrantLost;
        }
        SafVaultState::Ready
    }

    /// Whether descriptor `uri` is the vault that is open.
    #[must_use]
    pub fn is_current_saf_vault(&self, uri: &str) -> bool {
        self.saf_open.as_deref() == Some(uri)
    }

    /// Start Android's folder picker for the "Open folder" row.
    ///
    /// The result arrives later through [`State::apply_saf_pick`]. A second
    /// request while one is waiting is ignored rather than launching a second
    /// dialog.
    pub fn pick_saf_vault(&mut self) -> bool {
        let Some(hooks) = hooks() else {
            self.error = Some(t(TextKey::SettingsVaultsSafPickerFailed).to_owned());
            return false;
        };
        if self.saf_picking {
            return false;
        }
        match (hooks.pick)() {
            Ok(()) => {
                self.saf_picking = true;
                self.error = None;
                true
            }
            Err(detail) => {
                eprintln!("muninn: could not open the folder picker: {detail}");
                self.error = Some(t(TextKey::SettingsVaultsSafPickerFailed).to_owned());
                false
            }
        }
    }

    /// Apply one folder-picker answer from the host's poll.
    ///
    /// A cancellation changes nothing. A folder that is still loading, a
    /// provider that kept no persistable read grant, and a failed launch each
    /// report the action the person can take instead of opening a half-visible
    /// tree.
    pub fn apply_saf_pick(&mut self, outcome: SafPickOutcome) -> bool {
        self.saf_picking = false;
        let (uri, label, provider, grant) = match outcome {
            SafPickOutcome::Cancelled => return false,
            SafPickOutcome::Loading => {
                self.error = Some(t(TextKey::SettingsVaultsSafLoading).to_owned());
                return false;
            }
            SafPickOutcome::Failed { detail } => {
                eprintln!("muninn: the Android folder picker failed: {detail}");
                self.error = Some(t(TextKey::SettingsVaultsSafPickerFailed).to_owned());
                return false;
            }
            SafPickOutcome::Picked {
                uri,
                label,
                provider,
                grant,
            } => (uri, label, provider, grant),
        };
        if !uri.starts_with("content://") {
            self.error = Some(t(TextKey::SettingsVaultsSafOpenFailed).to_owned());
            return false;
        }
        if masked(grant) & SAF_GRANT_READ == 0 {
            // The descriptor would die at the next relaunch; do not pretend the
            // folder opened.
            self.error = Some(t(TextKey::SettingsVaultsSafGrantMissing).to_owned());
            return false;
        }
        let Some(hooks) = hooks() else {
            self.error = Some(t(TextKey::SettingsVaultsSafOpenFailed).to_owned());
            return false;
        };
        let store = match (hooks.open)(&uri, true) {
            Ok(store) => store,
            Err(SafOpenError::Grant) => {
                self.error = Some(t(TextKey::SettingsVaultsSafGrantMissing).to_owned());
                return false;
            }
            Err(SafOpenError::Other(detail)) => {
                eprintln!("muninn: could not open the chosen folder: {detail}");
                self.error = Some(t(TextKey::SettingsVaultsSafOpenFailed).to_owned());
                return false;
            }
        };
        let descriptor = SafVault {
            uri,
            label: label.trim().to_owned(),
            provider: if provider.trim().is_empty() {
                String::new()
            } else {
                provider
            },
            grant: masked(grant),
            last_opened: None,
        };
        self.adopt_saf_store(descriptor, store, &hooks)
    }

    /// Open one folder vault that Settings already lists.
    ///
    /// The live grant is checked first: a stale `grant` in `settings.json` is
    /// never permission to open (or write) a tree. A tree Android no longer
    /// granted is reported as Reconnect-needed and stays listed.
    pub fn open_saf_vault(&mut self, uri: &str) -> bool {
        let Some(hooks) = hooks() else {
            self.error = Some(t(TextKey::SettingsVaultsSafOpenFailed).to_owned());
            return false;
        };
        let live = masked((hooks.grant)(uri));
        if live & SAF_GRANT_READ == 0 {
            self.update_saf_grant(uri, live);
            self.error = Some(t(TextKey::SettingsVaultsSafReconnectNeeded).to_owned());
            return false;
        }
        let store = match (hooks.open)(uri, false) {
            Ok(store) => store,
            Err(SafOpenError::Grant) => {
                self.update_saf_grant(uri, masked((hooks.grant)(uri)));
                self.error = Some(t(TextKey::SettingsVaultsSafReconnectNeeded).to_owned());
                return false;
            }
            Err(SafOpenError::Other(detail)) => {
                eprintln!("muninn: could not open folder vault {uri}: {detail}");
                self.error = Some(t(TextKey::SettingsVaultsSafOpenFailed).to_owned());
                return false;
            }
        };
        let descriptor = self
            .settings
            .saf_vaults
            .iter()
            .find(|vault| vault.uri == uri)
            .cloned()
            .unwrap_or_else(|| SafVault {
                uri: uri.to_owned(),
                label: String::new(),
                provider: uri_authority(uri),
                grant: live,
                last_opened: None,
            });
        self.adopt_saf_store(descriptor, store, &hooks)
    }

    /// Remember `descriptor`, switch to `store`, and persist the open tree.
    ///
    /// The descriptor is remembered before the switch so a guard refusal leaves
    /// a visible way to retry. Evicted descriptors are released here: the MRU
    /// cap must not leave an Android grant behind a descriptor that no longer
    /// exists.
    fn adopt_saf_store(
        &mut self,
        mut descriptor: SafVault,
        store: Arc<dyn VaultStore>,
        hooks: &SafVaultHooks,
    ) -> bool {
        descriptor.grant = masked(descriptor.grant);
        let uri = descriptor.uri.clone();
        let evicted = self.settings.remember_saf_vault(descriptor.clone());
        self.release_saf_descriptors(&evicted, hooks);
        self.pending_saf = Some(uri);
        let switched = self.switch_vault_with_store(store);
        self.pending_saf = None;
        if switched {
            // Read the grant back after the store opened: opening can refresh a
            // provider's persisted permission, and the row is a diagnostic.
            descriptor.grant = masked((hooks.grant)(&descriptor.uri));
            descriptor.last_opened = Some(now_unix_seconds());
            let evicted = self.settings.remember_saf_vault(descriptor);
            self.release_saf_descriptors(&evicted, hooks);
            self.save_settings();
        } else {
            self.save_settings();
        }
        switched
    }

    fn release_saf_descriptors(&self, descriptors: &[SafVault], hooks: &SafVaultHooks) {
        for vault in descriptors {
            if !(hooks.release)(&vault.uri) {
                eprintln!(
                    "muninn: could not release the Android grant for {}; it is no longer listed",
                    vault.label
                );
            }
        }
    }

    /// Replace a descriptor's observed grant bits and persist a change.
    fn update_saf_grant(&mut self, uri: &str, grant: u32) -> bool {
        let grant = masked(grant);
        let Some(vault) = self
            .settings
            .saf_vaults
            .iter_mut()
            .find(|vault| vault.uri == uri)
        else {
            return false;
        };
        if vault.grant == grant {
            return false;
        }
        vault.grant = grant;
        self.save_settings();
        true
    }

    /// Re-read every folder vault's live grant. Called when Settings opens, so
    /// a grant Android dropped while Muninn was closed is visible as Reconnect
    /// instead of a stale "Read and write".
    pub fn refresh_saf_grants(&mut self) -> bool {
        let Some(hooks) = hooks() else {
            return false;
        };
        let live: Vec<(String, u32)> = self
            .settings
            .saf_vaults
            .iter()
            .map(|vault| (vault.uri.clone(), masked((hooks.grant)(&vault.uri))))
            .collect();
        let mut changed = false;
        for (uri, grant) in live {
            let Some(vault) = self
                .settings
                .saf_vaults
                .iter_mut()
                .find(|vault| vault.uri == uri)
            else {
                continue;
            };
            if vault.grant != grant {
                vault.grant = grant;
                changed = true;
            }
        }
        if changed {
            self.save_settings();
        }
        changed
    }

    /// The Refresh row: re-check grants, and for the open tree drop the
    /// store's cache and re-list every folder.
    ///
    /// The re-list is an ordinary re-index through the same store, so the
    /// sidebar, graph, boards and the open note follow the provider. Unsaved
    /// edits refuse it: a provider refresh must not throw away a buffer, and
    /// SAF has no atomic replace to soften a torn read.
    pub fn refresh_saf_vaults(&mut self) -> bool {
        let Some(hooks) = hooks() else {
            return false;
        };
        let mut changed = self.refresh_saf_grants();
        if self.saf_open.is_none() {
            return changed;
        }
        if self.conflict.is_some() || self.dirty() {
            self.error = Some(t(TextKey::SettingsVaultsSafRefreshUnsaved).to_owned());
            return changed;
        }
        let root = self.vault.root.clone();
        let invalidated = (hooks.invalidate)(&root);
        if !invalidated {
            // A store this session did not open has no cache to drop; the
            // plain re-index below still asks the provider again.
            eprintln!(
                "muninn: no open folder store for {}; re-listing through the vault anyway",
                root.display()
            );
        }
        let store = self.vault.store();
        if self.install_store(store).is_ok() {
            changed = true;
        }
        changed
    }

    /// Remove one folder vault from Settings.
    ///
    /// When it is the open vault, the app-first private vault becomes the open
    /// one first, through the ordinary switch guards. The Android grant is
    /// released and the descriptor is forgotten; no document is deleted. A
    /// refused switch (unsaved edits) leaves both the vault and the descriptor
    /// in place.
    pub fn remove_saf_vault(&mut self, uri: &str) -> bool {
        let Some(hooks) = hooks() else {
            return false;
        };
        if self.saf_open.as_deref() == Some(uri) {
            let Some(layout) = self.app_private_vaults().cloned() else {
                return false;
            };
            if !self.switch_vault(layout.default_root().to_path_buf()) {
                return false;
            }
        }
        if !(hooks.release)(uri) {
            eprintln!("muninn: the Android grant for {uri} was already gone");
        }
        self.settings.saf_vaults.retain(|vault| vault.uri != uri);
        if self.saf_open.as_deref() == Some(uri) {
            self.saf_open = None;
        }
        self.save_settings();
        true
    }

    /// Reopen the folder vault a previous session left as `last_vault`.
    ///
    /// The saved value is the tree's synthetic root, not a local path. The
    /// descriptor list is the authority: a root that names no listed tree is
    /// ignored (the app-private default is already open), and a listed tree
    /// whose grant is gone reports the restore failure instead of guessing.
    pub fn restore_saf_vault(&mut self, last: &Path) -> bool {
        let Some(hooks) = hooks() else {
            return false;
        };
        let Some(uri) = self
            .settings
            .saf_vaults
            .iter()
            .find(|vault| (hooks.root_of)(&vault.uri) == last)
            .map(|vault| vault.uri.clone())
        else {
            return false;
        };
        if self.open_saf_vault(&uri) {
            true
        } else {
            self.error = Some(t(TextKey::SettingsVaultsSafRestoreFailed).to_owned());
            false
        }
    }

    /// Release the grants of descriptors a loaded settings file held past the
    /// cap. Returns how many Android grants were given back.
    pub fn release_saf_overflow(&mut self, overflow: &[SafVault]) -> usize {
        let Some(hooks) = hooks() else {
            return 0;
        };
        let mut released = 0;
        for vault in overflow {
            if (hooks.release)(&vault.uri) {
                released += 1;
            }
        }
        released
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use muninn_core::MemoryStore;

    use super::*;
    use crate::AppPrivateVaults;
    use crate::settings::Settings;

    static NEXT: AtomicUsize = AtomicUsize::new(0);

    /// Everything the fake host answers from.
    #[derive(Default)]
    struct World {
        stores: HashMap<String, Arc<MemoryStore>>,
        grants: HashMap<String, u32>,
        released: Vec<String>,
        opens: usize,
        picks: usize,
        invalidated: usize,
    }

    static WORLD: Mutex<Option<World>> = Mutex::new(None);

    fn with<R>(f: impl FnOnce(&mut World) -> R) -> R {
        let mut guard = WORLD.lock().unwrap_or_else(PoisonError::into_inner);
        f(guard.get_or_insert_with(World::default))
    }

    /// The same stable-hash shape `muninn_saf::synthetic_root` uses. The UI
    /// only needs both sides of this test to agree; the real host uses the
    /// store's own function.
    fn fake_root(uri: &str) -> PathBuf {
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        for byte in uri.as_bytes() {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
        PathBuf::from(format!("/android-saf/{hash:016x}"))
    }

    fn pick() -> Result<(), String> {
        with(|world| world.picks += 1);
        Ok(())
    }

    fn open(uri: &str, _persist: bool) -> Result<Arc<dyn VaultStore>, SafOpenError> {
        with(|world| {
            world.opens += 1;
            if world.grants.get(uri).copied().unwrap_or(0) & SAF_GRANT_READ == 0 {
                return Err(SafOpenError::Grant);
            }
            world
                .stores
                .get(uri)
                .cloned()
                .map(|store| store as Arc<dyn VaultStore>)
                .ok_or_else(|| SafOpenError::Other("no fake store for this tree".to_owned()))
        })
    }

    fn grant(uri: &str) -> u32 {
        with(|world| world.grants.get(uri).copied().unwrap_or(0))
    }

    fn release(uri: &str) -> bool {
        with(|world| {
            world.released.push(uri.to_owned());
            world.grants.insert(uri.to_owned(), 0);
            true
        })
    }

    fn root_of(uri: &str) -> PathBuf {
        fake_root(uri)
    }

    fn invalidate(_root: &Path) -> bool {
        with(|world| {
            world.invalidated += 1;
            true
        })
    }

    fn view(_root: &Path, _path: &Path) -> bool {
        true
    }

    fn install_fake() {
        install(SafVaultHooks {
            pick,
            open,
            grant,
            release,
            root_of,
            invalidate,
            view,
        });
    }

    struct Fixture {
        state: State,
        base: PathBuf,
        default: PathBuf,
        config: PathBuf,
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.base);
        }
    }

    impl Fixture {
        fn new(tag: &str, settings: Settings) -> Fixture {
            // The fake host is process-wide; every fixture starts from an
            // empty world so a counter from an earlier test cannot leak in.
            with(|world| *world = World::default());
            let base = std::env::temp_dir().join(format!(
                "muninn-saf-{tag}-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            let default = base.join("files").join("Muninn");
            let parent = base.join("files").join("vaults");
            let state_home = base.join("state");
            let config = base.join("config");
            for dir in [&default, &parent, &state_home, &config] {
                std::fs::create_dir_all(dir).expect("fixture dir");
            }
            std::fs::write(default.join("Alpha.md"), "# Alpha\n").expect("default note");
            let mut state =
                State::with_settings(default.clone(), state_home, config.clone(), settings);
            state.install_app_private_vaults(AppPrivateVaults::new(default.clone(), parent));
            Fixture {
                state,
                base,
                default,
                config,
            }
        }
    }

    const URI: &str = "content://com.android.externalstorage.documents/tree/primary%3ANotes";

    fn seed_store(uri: &str) -> Arc<MemoryStore> {
        let store = Arc::new(MemoryStore::new(fake_root(uri)));
        store.put_file("Alpha.md", b"# Alpha\n");
        store.put_file("Folder/Beta.md", b"# Beta\n");
        with(|world| {
            world.stores.insert(uri.to_owned(), Arc::clone(&store));
            world
                .grants
                .insert(uri.to_owned(), SAF_GRANT_READ | SAF_GRANT_WRITE);
        });
        store
    }

    fn picked(uri: &str, label: &str) -> SafPickOutcome {
        SafPickOutcome::Picked {
            uri: uri.to_owned(),
            label: label.to_owned(),
            provider: "com.android.externalstorage.documents".to_owned(),
            grant: SAF_GRANT_READ | SAF_GRANT_WRITE,
        }
    }

    #[test]
    fn a_picked_folder_opens_switches_and_rekeys_the_vault_records() {
        let _guard = test_guard();
        let mut fixture = Fixture::new("pick", Settings::default());
        seed_store(URI);
        install_fake();

        let before = fixture.state.recovery_path("Alpha.md");
        assert!(
            fixture.state.apply_saf_pick(picked(URI, "Notes")),
            "a picked folder with a read grant opens"
        );
        assert_eq!(fixture.state.saf_open_uri(), Some(URI));
        assert!(fixture.state.is_saf_vault());
        assert_eq!(fixture.state.vault.root, fake_root(URI));
        assert_eq!(
            fixture.state.saf_vaults()[0].label,
            "Notes",
            "the provider label is the row title"
        );
        assert!(
            fixture.state.saf_vaults()[0].last_opened.is_some(),
            "a successful open records when it happened"
        );
        assert_ne!(
            fixture.state.recovery_path("Alpha.md"),
            before,
            "recovery copies are re-keyed to the tree's synthetic root"
        );
        assert!(
            fixture
                .state
                .vault
                .notes
                .iter()
                .any(|note| note.rel == "Folder/Beta.md"),
            "the picked tree is the open vault's index"
        );

        // The synthetic root is what a relaunch restores; it is saved even
        // though it is not a local folder.
        let persisted = Settings::load_from(&fixture.config);
        assert_eq!(
            persisted.last_vault.as_deref(),
            Some(fake_root(URI).as_path())
        );
        assert_eq!(persisted.saf_vaults.len(), 1);
        assert!(
            !persisted.recent_vaults.contains(&fake_root(URI)),
            "a tree identity never enters the path list"
        );

        // A restore finds the descriptor by its synthetic root.
        assert!(
            fixture.state.restore_saf_vault(&fake_root(URI)),
            "the persisted tree reopens from its descriptor"
        );

        // Switching back to the app-private default clears the marker and
        // re-keys recovery to that root.
        assert!(fixture.state.switch_app_private_vault(&fixture.default));
        assert!(!fixture.state.is_saf_vault());
        assert_eq!(
            fixture.state.recovery_path("Alpha.md"),
            before,
            "the app-private vault keeps its own recovery keying"
        );
        uninstall_for_tests();
    }

    #[test]
    fn a_lost_grant_reads_as_reconnect_and_never_opens() {
        let _guard = test_guard();
        let mut settings = Settings::default();
        settings.saf_vaults.push(SafVault {
            uri: URI.to_owned(),
            label: "Notes".to_owned(),
            provider: "com.android.externalstorage.documents".to_owned(),
            grant: SAF_GRANT_READ | SAF_GRANT_WRITE,
            last_opened: Some(1),
        });
        let mut fixture = Fixture::new("lost", settings);
        seed_store(URI);
        // Android dropped the grant while Muninn was not running.
        with(|world| {
            world.grants.insert(URI.to_owned(), 0);
        });
        install_fake();

        assert!(
            !fixture.state.open_saf_vault(URI),
            "a stale grant is not permission to open a tree"
        );
        assert!(!fixture.state.is_saf_vault());
        assert_eq!(
            fixture
                .state
                .saf_vault_state(&fixture.state.saf_vaults()[0]),
            SafVaultState::GrantLost
        );
        assert!(
            fixture.state.saf_vaults()[0].grant == 0,
            "the descriptor records the grant Android actually has"
        );
        assert_eq!(with(|world| world.opens), 0, "the store was never opened");

        // The Reconnect row is the picker again: only Android can restore it.
        assert!(fixture.state.pick_saf_vault());
        assert!(fixture.state.saf_picking());
        assert!(
            !fixture.state.pick_saf_vault(),
            "a second tap does not launch a second dialog"
        );
        assert_eq!(with(|world| world.picks), 1);
        assert!(!fixture.state.apply_saf_pick(SafPickOutcome::Cancelled));
        assert!(!fixture.state.saf_picking());
        uninstall_for_tests();
    }

    #[test]
    fn a_missing_persistable_grant_or_a_loading_folder_changes_nothing() {
        let _guard = test_guard();
        let mut fixture = Fixture::new("grants", Settings::default());
        seed_store(URI);
        install_fake();

        assert!(!fixture.state.apply_saf_pick(SafPickOutcome::Picked {
            uri: URI.to_owned(),
            label: "Notes".to_owned(),
            provider: String::new(),
            grant: SAF_GRANT_WRITE,
        }));
        assert!(
            fixture.state.saf_vaults().is_empty(),
            "a folder Android did not persist is never listed"
        );
        assert!(!fixture.state.apply_saf_pick(SafPickOutcome::Loading));
        assert!(fixture.state.saf_vaults().is_empty());
        assert_eq!(with(|world| world.opens), 0, "nothing was opened");
        uninstall_for_tests();
    }

    #[test]
    fn refresh_invalidates_the_open_store_and_re_lists_it() {
        let _guard = test_guard();
        let mut fixture = Fixture::new("refresh", Settings::default());
        let store = seed_store(URI);
        install_fake();
        assert!(fixture.state.apply_saf_pick(picked(URI, "Notes")));
        assert!(
            !fixture
                .state
                .vault
                .notes
                .iter()
                .any(|note| note.rel == "Folder/Gamma.md"),
            "the note is not in the index before the refresh"
        );

        // Another app writes a note into the folder; SAF has no change notify.
        store.put_file("Folder/Gamma.md", b"# Gamma\n");
        assert!(fixture.state.refresh_saf_vaults());
        assert_eq!(with(|world| world.invalidated), 1);
        assert!(
            fixture
                .state
                .vault
                .notes
                .iter()
                .any(|note| note.rel == "Folder/Gamma.md"),
            "Refresh re-lists every folder through the invalidated store"
        );
        uninstall_for_tests();
    }

    #[test]
    fn removing_a_folder_releases_the_grant_and_returns_to_the_default() {
        let _guard = test_guard();
        let mut fixture = Fixture::new("remove", Settings::default());
        seed_store(URI);
        install_fake();
        assert!(fixture.state.apply_saf_pick(picked(URI, "Notes")));

        assert!(fixture.state.remove_saf_vault(URI));
        assert!(fixture.state.saf_vaults().is_empty());
        assert!(!fixture.state.is_saf_vault());
        assert_eq!(fixture.state.vault.root, fixture.default);
        assert!(
            with(|world| world.released.contains(&URI.to_owned())),
            "Remove gives the Android grant back"
        );
        assert_eq!(
            Settings::load_from(&fixture.config).saf_vaults.len(),
            0,
            "the descriptor is gone from the saved file too"
        );
        uninstall_for_tests();
    }

    #[test]
    fn the_mru_cap_releases_the_descriptor_it_evicts() {
        let _guard = test_guard();
        let mut settings = Settings::default();
        for index in 0..crate::settings::SAF_VAULTS_MAX {
            settings.saf_vaults.push(SafVault {
                uri: format!("content://provider/tree/old{index}"),
                label: format!("Old {index}"),
                provider: "provider".to_owned(),
                grant: SAF_GRANT_READ,
                last_opened: None,
            });
        }
        let oldest = settings.saf_vaults.last().expect("oldest").uri.clone();
        let mut fixture = Fixture::new("evict", settings);
        seed_store(URI);
        install_fake();

        assert!(fixture.state.apply_saf_pick(picked(URI, "Notes")));
        assert_eq!(
            fixture.state.saf_vaults().len(),
            crate::settings::SAF_VAULTS_MAX
        );
        assert_eq!(fixture.state.saf_vaults()[0].uri, URI);
        assert!(
            with(|world| world.released.contains(&oldest)),
            "the evicted descriptor's grant is released, not orphaned"
        );
        uninstall_for_tests();
    }

    #[test]
    fn a_restore_ignores_a_root_that_names_no_listed_tree() {
        let _guard = test_guard();
        let mut fixture = Fixture::new("restore-miss", Settings::default());
        install_fake();
        assert!(
            !fixture
                .state
                .restore_saf_vault(Path::new("/tmp/not-a-tree"))
        );
        assert!(
            fixture.state.error.is_none(),
            "an app-private last_vault is not an error"
        );
        uninstall_for_tests();
    }

    #[cfg(feature = "android-sync")]
    #[test]
    fn drive_sync_is_refused_for_a_folder_vault() {
        let _guard = test_guard();
        let mut fixture = Fixture::new("sync", Settings::default());
        seed_store(URI);
        install_fake();
        assert!(fixture.state.apply_saf_pick(picked(URI, "Notes")));

        fixture.state.connect_android_sync();
        assert_eq!(
            fixture.state.android_sync_status(),
            t(TextKey::AndroidSyncSafBody),
            "Connect explains the refusal instead of signing in"
        );
        fixture.state.android_sync_now();
        assert_eq!(
            fixture.state.android_sync_status(),
            t(TextKey::AndroidSyncSafBody),
            "manually starting a run is refused the same way"
        );
        uninstall_for_tests();
    }
}
