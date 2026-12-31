//! Native Android host for Muninn.
//!
//! Rune owns the Android `Activity`/`SurfaceView` and the JNI bridge; this
//! crate supplies the app state and the shared `muninn-ui` view. The default
//! vault is app-private POSIX storage under the Android app's home directory,
//! so it is not a folder in the Files app; the command palette's **Export
//! vault** and **Import vault** rows are the way to keep or restore a copy
//! through Rune's single-file SAF pickers
//! (`crates/muninn-android/src/export_import.rs`). Settings › Vaults can also
//! open a folder the person owns through Android's folder dialog; the
//! `saf_host` module is that half (#471). See
//! `docs/research/android/05-mobile-plan.md`.
//!
//! Deliberately absent here: desktop tray/autostart/self-update and the shared
//! native UI. Google authorization goes through Play services'
//! `AuthorizationClient` on the Kotlin side ([`authorization`] holds the
//! result); `jni` asks the Kotlin bridge for a fresh token, and the
//! credential store in [`credentials`] keeps it encrypted at rest. The app
//! initializer installs both as the shared UI's [`AndroidSyncHooks`].

#![deny(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};

#[cfg(any(target_os = "android", test))]
use std::io;
use std::sync::Arc;

#[cfg(any(target_os = "android", test))]
use muninn_core::StateHome;
use muninn_sync::{CredentialStore, Secret, SyncError, TokenSet};
use muninn_ui::android_sync::{AndroidAuthorizeJob, AndroidSyncHooks};
use muninn_ui::fonts::{FAMILIES, FONTS};
#[cfg(target_os = "android")]
use muninn_ui::state_home;
use muninn_ui::{AppPrivateVaults, Settings, State, on_key, view};
use rune::AppSpec;

pub mod credentials;
pub use credentials::{AndroidCredentialStore, LazyAndroidCredentialStore};

pub mod authorization;

// The vault export/import hooks: Rune's single-file SAF pickers and the
// archive's journey between them and the vault (#468).
mod export_import;

// The JNI entry points Kotlin calls: the Keystore-unwrapped data key, the Play
// services access token, and the token-free failure report. Their safety
// arguments live with them.
#[allow(unsafe_code)]
mod jni;

// #471: Settings › Vaults' folder half. The shared UI owns the rows; this host
// answers them from the JNI bridge and keeps the open stores for Refresh and
// attachment viewing.
#[cfg(target_os = "android")]
mod saf_host;

mod starter {
    include!(concat!(env!("OUT_DIR"), "/starter_vault.rs"));
}

/// Copy the embedded sample notes into the app-private vault on first run.
/// Existing files are never overwritten, so a user's edits survive updates.
fn install_starter(root: &Path) -> std::io::Result<()> {
    fs::create_dir_all(root)?;
    for (name, bytes) in starter::STARTER_FILES {
        let path = root.join(name);
        if !path.exists() {
            fs::write(path, bytes)?;
        }
    }
    Ok(())
}

/// Android sets `HOME` to the app's private data directory. Settings, recovery
/// copies and the vault all stay inside it; nothing here touches XDG paths.
fn app_home() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/data/data/com.muninn.android"))
}

/// Back the shared UI's registered state home with app-private files.
///
/// The phone build deliberately omits `muninn-ui`'s `native` feature (no tray,
/// autostart, self-update or native sync transports). Settings, recovery copies
/// and lock records therefore take the registered [`StateHome`] path rather
/// than the desktop's XDG `std::fs` path. This store gives that seam durable
/// files, keeping the desktop split: settings under the config root, everything
/// else under the state root.
#[cfg(any(target_os = "android", test))]
struct AndroidStateHome {
    config_home: PathBuf,
    state_home: PathBuf,
}

#[cfg(any(target_os = "android", test))]
impl AndroidStateHome {
    fn new(config_home: PathBuf, state_home: PathBuf) -> Self {
        Self {
            config_home,
            state_home,
        }
    }

    fn path_for(&self, key: &str) -> PathBuf {
        let root = if key == "muninn/settings.json" {
            &self.config_home
        } else {
            &self.state_home
        };
        let mut path = root.clone();
        for part in key
            .split('/')
            .filter(|part| !part.is_empty() && *part != "." && *part != "..")
        {
            path.push(part);
        }
        path
    }

    fn collect_checked(
        base: &Path,
        dir: &Path,
        prefix: &str,
        keys: &mut Vec<String>,
    ) -> io::Result<()> {
        let entries = match fs::read_dir(dir) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error),
        };
        for entry in entries {
            let entry = entry?;
            let path = entry.path();
            let Ok(relative) = path.strip_prefix(base) else {
                continue;
            };
            let key = relative.to_string_lossy().replace('\\', "/");
            if entry.file_type()?.is_dir() {
                if key_directory_may_match(&key, prefix) {
                    Self::collect_checked(base, &path, prefix, keys)?;
                }
            } else if key.starts_with(prefix) {
                keys.push(key);
            }
        }
        Ok(())
    }
}

#[cfg(any(target_os = "android", test))]
fn key_directory_may_match(dir_key: &str, prefix: &str) -> bool {
    if prefix.is_empty() {
        return true;
    }
    let with_slash = format!("{dir_key}/");
    prefix.starts_with(&with_slash) || dir_key.starts_with(prefix) || with_slash.starts_with(prefix)
}

#[cfg(any(target_os = "android", test))]
impl StateHome for AndroidStateHome {
    fn get(&self, key: &str) -> Option<Vec<u8>> {
        let result = fs::read(self.path_for(key));
        match result {
            Ok(bytes) => Some(bytes),
            Err(error) if error.kind() != io::ErrorKind::NotFound => {
                // The trait reports absence as `None`, but an unreadable file
                // is not absent. Say which key failed so a permissions or IO
                // fault is not silently mistaken for "no settings yet".
                eprintln!("muninn: could not read state file {key}: {error}");
                None
            }
            Err(_) => None,
        }
    }

    fn put(&self, key: &str, bytes: &[u8]) -> io::Result<()> {
        let path = self.path_for(key);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        muninn_core::atomic_write(&path, bytes)
    }

    fn remove(&self, key: &str) -> io::Result<()> {
        match fs::remove_file(self.path_for(key)) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
        }
    }

    fn list(&self, prefix: &str) -> Vec<String> {
        self.list_checked(prefix).unwrap_or_default()
    }

    fn list_checked(&self, prefix: &str) -> io::Result<Vec<String>> {
        let mut keys = Vec::new();
        Self::collect_checked(&self.config_home, &self.config_home, prefix, &mut keys)?;
        Self::collect_checked(&self.state_home, &self.state_home, prefix, &mut keys)?;
        keys.sort();
        keys.dedup();
        Ok(keys)
    }
}

/// Choose the vault this boot opens (#469).
///
/// `last_vault` is honoured only when it is one of this app's private vaults
/// (the seeded default, or a direct child of the named-vault parent), still
/// exists, and can be read. Anything else — a path from another install, a
/// deleted vault, a folder no longer readable, a file — falls back to the
/// default. The fallback is the only folder this ever creates: a rejected
/// stored path is never seeded, so a stale setting cannot make a junk folder.
fn boot_root(layout: &AppPrivateVaults, last: Option<&Path>) -> PathBuf {
    last.filter(|path| is_private_vault(layout, path))
        .map(Path::to_path_buf)
        .unwrap_or_else(|| layout.default_root().to_path_buf())
}

/// Is `path` a readable app-private vault folder?
///
/// The canonical check is what keeps a symlinked named folder from opening a
/// directory outside the host's parent, even though the lexical layout already
/// accepted it.
fn is_private_vault(layout: &AppPrivateVaults, path: &Path) -> bool {
    if !layout.owns(path) || !path.is_dir() || fs::read_dir(path).is_err() {
        return false;
    }
    let Ok(real) = fs::canonicalize(path) else {
        return false;
    };
    if fs::canonicalize(layout.default_root()).is_ok_and(|default| default == real) {
        return true;
    }
    fs::canonicalize(layout.parent()).is_ok_and(|parent| real.parent() == Some(parent.as_path()))
}

fn init() -> State {
    let home = app_home();
    let files = home.join("files");
    let layout = AppPrivateVaults::new(files.join("Muninn"), files.join("vaults"));
    let state_home = files.join("muninn-state");
    let config_home = files.join("muninn-config");
    if let Err(error) = fs::create_dir_all(&files) {
        eprintln!("muninn: could not create {}: {error}", files.display());
    }
    // The phone build routes settings, recovery and lock records through the
    // registered state home; install it before State captures the store.
    #[cfg(target_os = "android")]
    state_home::install(Arc::new(AndroidStateHome::new(
        config_home.clone(),
        state_home.clone(),
    )));
    let settings = Settings::load_from(&config_home);
    // #471: a folder vault's root is a synthetic tree identity. It can only be
    // reopened once the activity installs the Kotlin bridge, which happens
    // after `RuneView`'s `init()` built this state. Keep the saved value (and
    // any descriptors a settings file held past the cap) for the first poll
    // that sees the bridge.
    #[cfg(target_os = "android")]
    let saf_restore = settings.last_vault.clone();
    #[cfg(target_os = "android")]
    let saf_overflow = settings.saf_vaults_overflow.clone();
    // The last chosen vault wins when it still opens; otherwise the seeded
    // default does. `settings.last_vault` is never created here.
    let root = boot_root(&layout, settings.last_vault.as_deref());
    // The default is created on every boot, even while a named vault is open,
    // so Settings › Vaults always offers a working way back. The open vault
    // itself already passed the readable-directory check.
    for dir in [
        layout.default_root(),
        &state_home,
        &config_home.join("muninn"),
    ] {
        if let Err(error) = fs::create_dir_all(dir) {
            eprintln!("muninn: could not create {}: {error}", dir.display());
        }
    }
    if !layout.default_root().join("Welcome.md").exists()
        && let Err(error) = install_starter(layout.default_root())
    {
        eprintln!("muninn: could not seed the starter vault: {error}");
    }
    // Drive sign-in and sync are optional: a Keystore that cannot unwrap its
    // data key leaves sync disconnected in the UI, never a crash at boot.
    install_android_sync(&state_home);
    // The palette's export/import rows exist only where a host registered its
    // archive destination; the phone answers with Rune's SAF file pickers.
    export_import::install();
    // The SAF tree vault's JNI bridge is installed by the activity at every
    // boot, after this function. Register the host hooks here and defer the
    // reopen of a persisted folder vault until the bridge exists; the first
    // poll that sees it restores the tree (or reports Reconnect). Referencing
    // the crate keeps its `#[no_mangle]` entry points in the cdylib: an unused
    // dependency would be dropped, and the first "Open folder" tap would then
    // hit UnsatisfiedLinkError.
    #[cfg(target_os = "android")]
    {
        let _ = muninn_android_saf::bridge_installed();
        saf_host::install();
    }
    let mut state = State::with_settings(root, state_home, config_home, settings);
    // From here the shared UI draws the phone's vault list and name field, and
    // only accepts vaults inside this layout.
    state.install_app_private_vaults(layout);
    // #471: draw Settings › Vaults' folder surface, and restore the tree a
    // previous session left open once Kotlin has installed its bridge.
    #[cfg(target_os = "android")]
    {
        state.install_saf_vault_surface();
        saf_host::defer_restore(saf_restore, saf_overflow);
    }
    // A recent entry for a vault deleted outside the app must not linger. The
    // build above already persisted `last_vault` as the root it actually
    // opened, so a rejected stored path is corrected even when this prunes
    // nothing.
    state.prune_recent_vaults();
    // Render the durable token, not just this process's first attempt.
    state.refresh_android_authorization();
    state
}

/// How long one authorization attempt may wait for Play services' answer.
///
/// The Kotlin bridge reports a refusal, a debounced duplicate and a callback
/// failure through `authorization::fail`, and its own in-flight window is five
/// minutes. This is only a backstop for a callback that never arrives, so it
/// must stay *longer* than Kotlin's window: a slow consent approval near the
/// Kotlin limit would otherwise be reported as a timeout while the consent
/// screen is still open. Six minutes leaves a one-minute margin.
const AUTHORIZE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(360);
/// How often the authorization worker checks the hand-off holder.
const AUTHORIZE_POLL: std::time::Duration = std::time::Duration::from_millis(50);

/// How long the window may rest while Android's folder dialog is up. The
/// activity result wakes the app on resume; this is the backstop for a
/// cancellation that arrives while a frame is otherwise not scheduled.
#[cfg(target_os = "android")]
const SAF_POLL: std::time::Duration = std::time::Duration::from_millis(100);

/// Install the shared UI's Drive-only sync surface with this host's seams.
///
/// Google identifies the app by package name and signing certificate; no
/// client id, redirect URI or secret is passed. No token is read here; the
/// credential store is opened lazily and only handed to the authorization and
/// run paths.
fn install_android_sync(state_home: &Path) {
    // Resolve the Keystore key on each operation: hooks are installed before
    // the activity can hand us the key, so capturing a store here would make
    // Connect fail forever on a cold start. Failures still fail closed.
    let credentials: Option<Arc<dyn CredentialStore>> =
        Some(Arc::new(LazyAndroidCredentialStore::new(state_home)));
    muninn_ui::android_sync::install(AndroidSyncHooks {
        credentials,
        drive_api: "https://www.googleapis.com".to_owned(),
        drive_upload: "https://www.googleapis.com/upload".to_owned(),
        drive_oauth: "https://oauth2.googleapis.com".to_owned(),
        transport: None,
        authorize: Arc::new(android_authorize_hook),
        clear_authorization: Arc::new(authorization::clear),
    });
}

/// Ask Play services for a Drive token and turn the hand-off into a `TokenSet`.
///
/// `MuninnAuthorization` never yields a refresh token, so the stored set has
/// `refresh: None` and an absolute expiry. The token is read from the
/// zeroizing holder exactly once and moved into `Secret`; it is never logged.
fn android_authorize_hook(job: AndroidAuthorizeJob) -> Result<TokenSet, SyncError> {
    let before = authorization::begin_attempt();
    crate::jni::request_authorization().map_err(|detail| SyncError::Auth { detail })?;
    let deadline = std::time::Instant::now() + AUTHORIZE_TIMEOUT;
    loop {
        job.cancel.check()?;
        if authorization::generation() != before {
            let now = std::time::SystemTime::now();
            let Some(access) = authorization::access_token(now) else {
                return Err(SyncError::Auth {
                    detail: "Google returned a token that had already expired; try again."
                        .to_owned(),
                });
            };
            let Some(expires_at) = authorization::expires_at(now) else {
                return Err(SyncError::Auth {
                    detail: "Google returned a token with no expiry; try again.".to_owned(),
                });
            };
            let expires_unix_ms = expires_at
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| u64::try_from(duration.as_millis()).unwrap_or(u64::MAX))
                .unwrap_or(0);
            return Ok(TokenSet {
                access: Secret::new(access.as_str().to_owned()),
                refresh: None,
                expires_unix_ms: Some(expires_unix_ms),
                account: String::new(),
            });
        }
        if let Some(detail) = authorization::last_error() {
            return Err(SyncError::Auth { detail });
        }
        if std::time::Instant::now() >= deadline {
            return Err(SyncError::Timeout { mutation: false });
        }
        std::thread::sleep(AUTHORIZE_POLL);
    }
}

/// Entry point invoked by `rune::android_main!` through `JNI_OnLoad`.
pub fn start() {
    let spec = AppSpec::<State> {
        fonts: FONTS,
        families: FAMILIES,
        // Phones define their own floor; the desktop's 840 pt minimum would
        // letterbox a 360 dp viewport.
        min_size: None,
        setup: Some(setup),
        poll: Some(poll),
        on_key: Some(on_key),
        ..AppSpec::new("Muninn", (360.0, 800.0), init, view)
    };
    rune::App::new(spec).run();
}

/// Give the phone window's math client the runtime waker: a background
/// render wakes it, and `poll` rebuilds the rows that waited on it.
fn setup(s: &mut State, wake: rune::Waker) {
    s.math.set_waker(wake.clone());
    s.set_image_waker(wake);
}

/// The shared UI's poll plus the outcomes the SAF picker workers finished.
///
/// Keeping the wrapper here, not in `muninn-ui`, is what lets the shared UI
/// stay host agnostic: the phone is the host with file pickers to drain, and a
/// picked archive's save guard and re-index need the `State` a poll has.
fn poll(s: &mut State, t: f64, tx: &mut rune::Tx) -> bool {
    let mut changed = false;
    // #513: Android onPause/onStop asks for the close-path flush before the
    // process can be backgrounded or killed without onDestroy. Run the same
    // State::flush_before_quit as desktop close/tray Quit; a refused flush
    // (for example a dirty locked note) keeps its error for the next frame and
    // never blocks backgrounding. The frame is synchronous, so the files are
    // written before RuneView calls nativePause.
    let backgrounded = jni::take_flush_request();
    if backgrounded {
        let before_error = s.error.clone();
        let had_unsaved = s.dirty() || s.board_dirty() || s.kanban_dirty();
        let _ = s.flush_before_quit();
        if had_unsaved || s.error != before_error {
            changed = true;
        }
    }
    if let Some((charging, percent)) = jni::power_report() {
        changed |= muninn_ui::set_ocr_power(s, true, charging, percent);
    }
    changed |= muninn_ui::poll(s, t, tx);
    if backgrounded {
        s.pause_ocr_for_background();
    }
    if s.recognize_text_in_images() && s.ocr_waiting_for_power() {
        tx.wake_after(std::time::Duration::from_secs(2));
    }
    // Ask for the next poll *before* draining. A worker that finishes between the
    // drain and this check would otherwise leave no wake armed, and a resting
    // window would not show its status line until the next input: the busy check
    // first, the drain second, covers both interleavings.
    if export_import::busy() {
        tx.wake_after(export_import::POLL);
    }
    if export_import::drain(s) {
        changed = true;
    }
    // #471: the folder picker's answer arrives as an activity result, so the
    // app's poll is where it becomes state. The deferred boot restore (a
    // folder vault persisted as `last_vault`) also runs here, once the Kotlin
    // bridge exists.
    #[cfg(target_os = "android")]
    {
        if s.saf_picking() {
            tx.wake_after(SAF_POLL);
        }
        if saf_host::drain(s) {
            changed = true;
        }
    }
    changed
}

rune::android_main!(start);

/// Small test fixtures shared by the credential module: one
/// process-wide temp root and one Drive credential key. Keeping them here
/// avoids the same helper being cloned per module.
#[cfg(test)]
pub(crate) mod test_support {
    use std::path::PathBuf;

    use muninn_sync::{BindingId, CredentialKey, ProviderKind};

    pub(crate) fn temp_dir(label: &str) -> PathBuf {
        static ROOT: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
        let root = ROOT.get_or_init(|| {
            let root =
                std::env::temp_dir().join(format!("muninn-android-tests-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            root
        });
        let dir = root.join(label);
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    pub(crate) fn credential_key(binding: &str) -> CredentialKey {
        CredentialKey {
            provider: ProviderKind::GoogleDrive,
            binding: BindingId::parse(binding).expect("binding id"),
        }
    }

    /// The one lock every test that drives the phone's [`poll`](super::poll) holds.
    ///
    /// `export_import::PENDING` and `ACTIVE` are process globals, exactly as they
    /// are in the app, which has one window. A second runtime polled in the same
    /// test binary drains the first one's finished picker worker into *its* state,
    /// and the outcome is gone: the exporting test then waits until its deadline
    /// for a status line that another test already took. That is what made
    /// `a_picked_export_imports_into_a_fresh_vault` fail on the slowest CI image.
    /// Any test that installs `poll` on a runtime must hold this, so the queue
    /// always belongs to exactly one live runtime.
    pub(crate) fn phone_lock() -> std::sync::MutexGuard<'static, ()> {
        static PHONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
        PHONE
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Env, Key, KeyEvent, Mods, Runtime};

    #[test]
    fn starter_vault_is_embedded_and_installs_without_overwriting() {
        let root = std::env::temp_dir().join(format!("muninn-starter-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        install_starter(&root).expect("install starter");
        assert!(root.join("Welcome.md").exists());
        assert!(root.join("Muninn Kanban.md").exists());
        assert!(root.join("Muninn board.excalidraw").exists());
        fs::write(root.join("Welcome.md"), "my own note").expect("user edit");
        install_starter(&root).expect("reinstall is a no-op");
        assert_eq!(
            fs::read_to_string(root.join("Welcome.md")).expect("note"),
            "my own note"
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn the_shared_ui_renders_at_a_phone_size() {
        // Drives the phone's `poll`, which drains the process-global picker queue:
        // see `test_support::phone_lock`.
        let _phone = crate::test_support::phone_lock();
        let state = State::with_settings(
            std::env::temp_dir().join(format!("muninn-android-test-{}", std::process::id())),
            std::env::temp_dir(),
            std::env::temp_dir(),
            Settings::default(),
        );
        let mut rt = Runtime::new(state, view, (360.0, 800.0), Env::new(true, 3.0));
        rt.poll = Some(poll);
        rt.on_key = Some(on_key);
        rt.frame(0.0);
        assert!(
            rt.state.compact(),
            "the phone shell must apply on the very first frame"
        );
        assert!(
            rt.find("phone-nav").is_some(),
            "the first frame must mount the bottom navigation"
        );
        rt.frame(1.0 / 60.0);
        assert!(rt.state.compact(), "the phone shell applies at 360 pt");
        assert!(rt.find("phone-nav").is_some(), "bottom navigation mounts");
        rt.set_safe_area([24.0, 0.0, 16.0, 0.0]);
        rt.set_keyboard_inset(280.0);
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.safe_area.get()[0], 24.0);
        assert_eq!(rt.state.keyboard_inset.get(), 280.0);
        rt.key(KeyEvent {
            key: Key::Escape,
            mods: Mods::default(),
        });
        rt.frame(1.0 / 60.0);
    }
}

#[cfg(test)]
mod settings_tests {
    use super::*;
    use muninn_ui::ThemeMode;

    #[test]
    fn settings_saved_through_state_reload_from_a_fresh_config_root() {
        let base =
            std::env::temp_dir().join(format!("muninn-android-settings-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let root = base.join("vault");
        let state_home = base.join("state");
        let config_home = base.join("config");
        for dir in [&root, &state_home, &config_home.join("muninn")] {
            fs::create_dir_all(dir).expect("create roots");
        }

        let mut state =
            State::with_settings(root, state_home, config_home.clone(), Settings::default());
        state.theme = ThemeMode::Dark;
        state.collapsed.insert("Notes".to_owned());
        assert!(
            state.save_settings(),
            "settings save to the app-private config root"
        );

        let file = config_home.join("muninn").join("settings.json");
        let on_disk = fs::read_to_string(&file).expect("settings.json exists below config root");
        assert!(on_disk.contains("\"dark\""), "theme on disk: {on_disk}");

        let reloaded = Settings::load_from(&config_home);
        assert_eq!(reloaded.theme, ThemeMode::Dark);
        assert_eq!(reloaded.collapsed, ["Notes"]);
    }

    #[test]
    fn android_state_home_routes_keys_between_the_two_roots() {
        let base =
            std::env::temp_dir().join(format!("muninn-android-state-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let config_home = base.join("config");
        let state_home = base.join("state");
        let home = AndroidStateHome::new(config_home.clone(), state_home.clone());

        home.put("muninn/settings.json", b"{\"theme\":\"dark\"}")
            .expect("save settings");
        assert_eq!(
            home.get("muninn/settings.json"),
            Some(b"{\"theme\":\"dark\"}".to_vec())
        );
        assert!(config_home.join("muninn/settings.json").exists());

        home.put("muninn/recovery/note.txt", b"draft")
            .expect("save recovery");
        assert!(state_home.join("muninn/recovery/note.txt").exists());
        assert_eq!(
            home.list("muninn/recovery/"),
            vec!["muninn/recovery/note.txt".to_owned()]
        );
        home.remove("muninn/recovery/note.txt")
            .expect("remove recovery");
        assert_eq!(home.get("muninn/recovery/note.txt"), None);
        // A missing file is "no value"; an unreadable one is not mistaken for
        // a missing one just because the trait reports both as None.
        fs::create_dir_all(state_home.join("muninn/recovery")).expect("recovery dir");
        fs::create_dir_all(state_home.join("muninn/recovery/unreadable")).expect("directory");
        assert_eq!(home.get("muninn/recovery/unreadable"), None);
        let _ = fs::remove_dir_all(&base);
    }
}

#[cfg(test)]
mod history_listing_tests {
    use super::*;

    #[test]
    fn android_history_cleanup_reports_listing_errors() {
        let base = crate::test_support::temp_dir("history-listing");
        fs::create_dir_all(&base).expect("base");
        let missing = AndroidStateHome::new(base.join("no-config"), base.join("no-state"));
        assert_eq!(
            missing.list_checked("muninn/history/").unwrap(),
            Vec::<String>::new(),
            "missing roots list as empty"
        );
        let state_file = base.join("state-file");
        fs::write(&state_file, b"not a directory").expect("state file");
        let home = AndroidStateHome::new(base.join("config"), state_file);
        assert!(home.list_checked("muninn/history/").is_err());
        let store = muninn_core::HistoryStore::new(std::sync::Arc::new(home), "vault").unwrap();
        assert!(store.remove_note("Secret.md").is_err());
        let _ = fs::remove_dir_all(&base);
    }
}

#[cfg(test)]
mod boot_tests {
    use super::*;

    /// One boot with every stored-path shape: the seeded default, a named
    /// vault, a deleted vault, a file, and a folder outside the layout.
    #[test]
    fn boot_opens_a_private_vault_and_falls_back_to_the_default() {
        let base = crate::test_support::temp_dir("boot-root");
        let files = base.join("files");
        let default = files.join("Muninn");
        let parent = files.join("vaults");
        fs::create_dir_all(&default).expect("default vault");
        fs::create_dir_all(&parent).expect("named vault parent");
        let layout = AppPrivateVaults::new(default.clone(), parent.clone());

        assert_eq!(
            boot_root(&layout, Some(&default)),
            default,
            "the seeded default survives a restart"
        );

        let named = parent.join("Work");
        fs::create_dir_all(&named).expect("named vault");
        assert_eq!(
            boot_root(&layout, Some(&named)),
            named,
            "a named app-private vault survives a restart"
        );

        let gone = parent.join("Gone");
        assert_eq!(
            boot_root(&layout, Some(&gone)),
            default,
            "a deleted vault falls back to the default"
        );
        assert!(
            !gone.exists(),
            "a rejected last_vault must never be created as a junk folder"
        );

        assert_eq!(
            boot_root(&layout, Some(&parent)),
            default,
            "the named parent is a container, not a vault"
        );

        let file = parent.join("NotAVault.md");
        fs::write(&file, "text").expect("file");
        assert_eq!(
            boot_root(&layout, Some(&file)),
            default,
            "a file is not a vault"
        );

        let outside = files.join("notes");
        fs::create_dir_all(&outside).expect("outside folder");
        assert_eq!(
            boot_root(&layout, Some(&outside)),
            default,
            "a settings file cannot open an arbitrary folder on the phone"
        );
        assert!(outside.exists(), "the outside folder is left untouched");
    }
}

#[cfg(test)]
mod lifecycle_tests {
    use std::fs;

    use muninn_core::Board;
    use muninn_core::testing::TempVault;
    use rune::{Env, Ime, Runtime};

    use super::*;

    const DRAW: &str = include_str!("../../muninn-core/tests/fixtures/board/draw.excalidraw");
    const BOARD: &str = include_str!("../../muninn-core/tests/fixtures/kanban/edit-board.md");

    /// A headless phone window with this host's poll wrapper installed.
    struct Phone {
        rt: Runtime<State>,
    }

    impl Phone {
        fn open(tmp: &TempVault, label: &str) -> Self {
            let config = crate::test_support::temp_dir(&format!("lifecycle-{label}-config"));
            let state_home = crate::test_support::temp_dir(&format!("lifecycle-{label}-state"));
            fs::create_dir_all(&config).expect("config root");
            fs::create_dir_all(&state_home).expect("state root");
            let state = State::with_settings(
                tmp.path().to_path_buf(),
                state_home,
                config.clone(),
                Settings::load_from(&config),
            );
            let mut rt = Runtime::new(state, view, (360.0, 800.0), Env::new(true, 2.0));
            rt.poll = Some(crate::poll);
            rt.frame(0.0);
            Self { rt }
        }

        /// What RuneView.flushBeforeBackground asks the host for, followed by
        /// the synchronous frame `poll` drains it on.
        fn pause(&mut self) {
            crate::jni::request_flush();
            self.rt.frame(1.0 / 60.0);
        }
    }

    fn clear_flush_request() {
        let _ = crate::jni::take_flush_request();
    }

    /// #513 (C14): Android `onPause`/`onStop` set the JNI flush flag and run a
    /// synchronous frame; the phone's poll must save a dirty note through the
    /// same close path as the desktop.
    #[test]
    fn android_pause_flush_saves_a_dirty_note() {
        let _phone = crate::test_support::phone_lock();
        clear_flush_request();
        let tmp = TempVault::new(&[("Note.md", "# Note\n\noriginal\n")]);
        let mut phone = Phone::open(&tmp, "note");
        let id = phone.rt.state.vault.resolve("Note").expect("Note");
        phone.rt.state.open_note(id);
        phone
            .rt
            .state
            .editor
            .replace_text("# Note\n\nedited before home\n");
        assert!(phone.rt.state.dirty(), "the note starts dirty");

        phone.pause();

        assert_eq!(
            fs::read_to_string(tmp.path().join("Note.md")).expect("saved note"),
            "# Note\n\nedited before home\n"
        );
        assert!(
            !phone.rt.state.dirty(),
            "the flush cleared the dirty buffer"
        );
        assert!(
            !crate::jni::take_flush_request(),
            "the frame drained the lifecycle request"
        );
    }

    /// #513 (C14): an unsaved Board edit is saved by the same lifecycle flush.
    #[test]
    fn android_pause_flush_saves_a_dirty_board() {
        let _phone = crate::test_support::phone_lock();
        clear_flush_request();
        let tmp = TempVault::new(&[("Draw.excalidraw", DRAW)]);
        let mut phone = Phone::open(&tmp, "board");
        phone
            .rt
            .state
            .open_board_at(tmp.path().join("Draw.excalidraw"));
        phone
            .rt
            .state
            .set_board_selection(vec!["keep-rect".to_owned()]);
        assert!(phone.rt.state.nudge_board(25.0, 0.0), "the board moved");
        assert!(phone.rt.state.board_dirty(), "the board starts dirty");

        phone.pause();

        assert!(!phone.rt.state.board_dirty(), "the flush saved the board");
        let saved = Board::load(tmp.path().join("Draw.excalidraw")).expect("saved board");
        let moved = saved
            .elements
            .iter()
            .filter_map(|element| element.shape())
            .find(|shape| shape.id == "keep-rect")
            .expect("keep-rect survived the flush");
        let original = Board::from_json(DRAW).expect("fixture board");
        let before = original
            .elements
            .iter()
            .filter_map(|element| element.shape())
            .find(|shape| shape.id == "keep-rect")
            .expect("fixture keep-rect");
        assert_eq!(moved.x, before.x + 25.0);
        assert_eq!(moved.y, before.y);
    }

    /// #513: RuneView commits an open IME composition before the flush frame, so
    /// composed text (CJK input) is part of what backgrounding saves.
    #[test]
    fn android_pause_flush_commits_ime_composition_before_saving() {
        let _phone = crate::test_support::phone_lock();
        clear_flush_request();
        let tmp = TempVault::new(&[("Note.md", "# Note\n\noriginal\n")]);
        let mut phone = Phone::open(&tmp, "compose");
        let id = phone.rt.state.vault.resolve("Note").expect("Note");
        phone.rt.state.open_note(id);
        phone.rt.frame(1.0 / 60.0);
        phone
            .rt
            .ime(Ime::Preedit("かな".to_owned(), None, Vec::new()));
        phone.rt.frame(1.0 / 60.0);
        assert_eq!(
            fs::read_to_string(tmp.path().join("Note.md")).expect("original note"),
            "# Note\n\noriginal\n",
            "preedit alone must not be written before it is committed"
        );

        // RuneView.flushBeforeBackground: nativeFinishComposingText queues the
        // commit, the first synchronous frame applies it, and the second
        // drains the flush request after the composition is text.
        phone.rt.finish_composition();
        phone.rt.frame(1.0 / 60.0);
        crate::jni::request_flush();
        phone.rt.frame(1.0 / 60.0);

        let saved = fs::read_to_string(tmp.path().join("Note.md")).expect("saved note");
        assert!(
            saved.contains("かな"),
            "the composed text reached disk: {saved}"
        );
    }

    /// #513 (C14): an unsaved Kanban edit is saved by the same lifecycle flush.
    #[test]
    fn android_pause_flush_saves_a_dirty_kanban() {
        let _phone = crate::test_support::phone_lock();
        clear_flush_request();
        let tmp = TempVault::new(&[("Board.md", BOARD)]);
        let mut phone = Phone::open(&tmp, "kanban");
        let id = phone.rt.state.vault.resolve("Board").expect("Board");
        phone.rt.state.open_kanban(id);
        phone.rt.state.toggle_card_done(0, 0);
        assert!(phone.rt.state.kanban_dirty(), "the kanban starts dirty");

        phone.pause();

        assert!(!phone.rt.state.kanban_dirty(), "the flush saved the kanban");
        let saved = fs::read_to_string(tmp.path().join("Board.md")).expect("saved kanban");
        assert!(
            saved.contains("- [x] Write the release notes\n"),
            "the checked card reached disk: {saved}"
        );
    }
}
