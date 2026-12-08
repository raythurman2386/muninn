//! Native Android host for Muninn.
//!
//! Rune owns the Android `Activity`/`SurfaceView` and the JNI bridge; this
//! crate supplies the app state and the shared `muninn-ui` view. The vault is
//! app-private POSIX storage under the Android app's home directory — notes
//! are not a user-visible folder in this first native slice, and export from
//! Settings is the durable copy. See `docs/research/android/05-mobile-plan.md`.
//!
//! Deliberately absent here: desktop tray/autostart/self-update and the shared
//! native UI. Google authorization now goes through Play services'
//! `AuthorizationClient` on the Kotlin side ([`authorization`] holds the
//! result); the older browser redirect and public-client sign-in remain in
//! [`oauth`] until the sync slice that consumes the new token lands. The
//! credential store lives in [`credentials`]; the app initializer installs it
//! as the shared UI's [`AndroidSyncHooks`].

#![deny(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};

#[cfg(any(target_os = "android", test))]
use std::io;
use std::sync::Arc;

#[cfg(any(target_os = "android", test))]
use muninn_core::StateHome;
use muninn_sync::{
    CredentialKey, CredentialStore, DriveClient, ProviderKind, SignInEvents, SyncError, TokenSet,
};
use muninn_ui::android_sync::{AndroidSignInJob, AndroidSyncHooks};
use muninn_ui::fonts::{FAMILIES, FONTS};
#[cfg(target_os = "android")]
use muninn_ui::state_home;
use muninn_ui::{Settings, State, on_key, poll, view};
use rune::AppSpec;

pub mod clients;
pub use clients::{
    ANDROID_GOOGLE_CLIENT_ID, ANDROID_REDIRECT_SCHEME, ClientIdError, android_client_id,
};

pub mod credentials;
pub use credentials::{AndroidCredentialStore, LazyAndroidCredentialStore};

pub mod oauth;
pub use oauth::{AndroidBrowser, AndroidRedirect, android_sign_in, take_pending_url};

pub mod authorization;
pub use authorization::AuthorizationState;

// The JNI entry points Kotlin calls: the Keystore-unwrapped data key, the Play
// services access token, and the token-free failure report. Their safety
// arguments live with them.
#[allow(unsafe_code)]
mod jni;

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

    fn collect(base: &Path, dir: &Path, prefix: &str, keys: &mut Vec<String>) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(relative) = path.strip_prefix(base) else {
                continue;
            };
            let key = relative.to_string_lossy().replace('\\', "/");
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                Self::collect(base, &path, prefix, keys);
            } else if key.starts_with(prefix) {
                keys.push(key);
            }
        }
    }
}

#[cfg(any(target_os = "android", test))]
impl StateHome for AndroidStateHome {
    fn get(&self, key: &str) -> Option<Vec<u8>> {
        fs::read(self.path_for(key)).ok()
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
        let mut keys = Vec::new();
        Self::collect(&self.config_home, &self.config_home, prefix, &mut keys);
        Self::collect(&self.state_home, &self.state_home, prefix, &mut keys);
        keys.sort();
        keys.dedup();
        keys
    }
}

fn init() -> State {
    let home = app_home();
    let files = home.join("files");
    let root = files.join("Muninn");
    let state_home = files.join("muninn-state");
    let config_home = files.join("muninn-config");
    for dir in [&root, &state_home, &config_home.join("muninn")] {
        if let Err(error) = fs::create_dir_all(dir) {
            eprintln!("muninn: could not create {}: {error}", dir.display());
        }
    }
    // The phone build routes settings, recovery and lock records through the
    // registered state home; install it before State captures the store.
    #[cfg(target_os = "android")]
    state_home::install(Arc::new(AndroidStateHome::new(
        config_home.clone(),
        state_home.clone(),
    )));
    if !root.join("Welcome.md").exists()
        && let Err(error) = install_starter(&root)
    {
        eprintln!("muninn: could not seed the starter vault: {error}");
    }
    // Drive sign-in and sync are optional: a Keystore that cannot unwrap its
    // data key leaves sync disconnected in the UI, never a crash at boot.
    let oauth_dir = files.join(oauth::OAUTH_DIR);
    if let Err(error) = fs::create_dir_all(&oauth_dir) {
        eprintln!("muninn: could not create {}: {error}", oauth_dir.display());
    }
    install_android_sync(&state_home, &oauth_dir);
    let settings = Settings::load_from(&config_home);
    State::with_settings(root, state_home, config_home, settings)
}

/// Install the shared UI's Drive-only sync surface with this host's seams.
///
/// Everything here is public client material: the Android OAuth client has no
/// secret, and Google identifies the app by package name and signing
/// certificate. No token is read here; the credential store is opened lazily
/// and only handed to the sign-in and run paths.
fn install_android_sync(state_home: &Path, redirect_dir: &Path) {
    // Resolve the Keystore key on each operation: hooks are installed before
    // the activity can hand us the key, so capturing a store here would make
    // Connect fail forever on a cold start. Failures still fail closed.
    let credentials: Option<Arc<dyn CredentialStore>> =
        Some(Arc::new(LazyAndroidCredentialStore::new(state_home)));
    muninn_ui::android_sync::install(AndroidSyncHooks {
        credentials,
        client_id: android_hook_client_id,
        redirect_dir: redirect_dir.to_path_buf(),
        drive_api: "https://www.googleapis.com".to_owned(),
        drive_upload: "https://www.googleapis.com/upload".to_owned(),
        drive_oauth: "https://oauth2.googleapis.com".to_owned(),
        drive_auth: muninn_sync::GOOGLE_AUTH_BASE.to_owned(),
        transport: None,
        sign_in: Arc::new(android_sign_in_hook),
    });
}

fn android_hook_client_id() -> Result<String, String> {
    android_client_id("").map_err(|error| error.to_string())
}

/// The host's browser sign-in: a Custom Tab through [`oauth::android_sign_in`].
///
/// The token is written to the credential store inside the shared flow before
/// Google's tab reports success. The URL is queued by [`AndroidBrowser`] and
/// opened by the poll wrapper, never here.
fn android_sign_in_hook(
    job: AndroidSignInJob,
    events: &mut dyn SignInEvents,
) -> Result<TokenSet, SyncError> {
    static SLEEPER: muninn_sync::RealSleeper = muninn_sync::RealSleeper;
    let transport = muninn_sync::ReqwestTransport::production()?;
    let client = DriveClient {
        api_base: job.drive_api,
        upload_base: job.drive_upload,
        oauth_base: job.drive_oauth,
        auth_base: job.drive_auth,
        transport: &transport,
        cancel: job.cancel,
        sleeper: &SLEEPER,
        request_timeout: std::time::Duration::from_secs(30),
    };
    let redirect = AndroidRedirect::new(job.redirect_dir);
    let browser = AndroidBrowser;
    let key = CredentialKey {
        provider: ProviderKind::GoogleDrive,
        binding: job.binding,
    };
    android_sign_in(
        &client,
        job.credentials.as_ref(),
        &key,
        &job.client_id,
        &redirect,
        &browser,
        events,
    )
}

/// `poll`, plus opening any consent URL the sign-in worker queued.
///
/// The wrapper is deliberately tiny: `muninn_ui::poll` owns every other
/// per-frame behaviour, and this only hands the Custom Tab opener a URL that
/// is never logged.
fn poll_with_oauth(state: &mut State, t: f64, tx: &mut rune::Tx) -> bool {
    let changed = poll(state, t, tx);
    while let Some(url) = take_pending_url() {
        let _ = tx.open_url(&url);
    }
    changed
}

/// Entry point invoked by `rune::android_main!` through `JNI_OnLoad`.
pub fn start() {
    let spec = AppSpec::<State> {
        fonts: FONTS,
        families: FAMILIES,
        // Phones define their own floor; the desktop's 840 pt minimum would
        // letterbox a 360 dp viewport.
        min_size: None,
        poll: Some(poll_with_oauth),
        on_key: Some(on_key),
        ..AppSpec::new("Muninn", (360.0, 800.0), init, view)
    };
    rune::App::new(spec).run();
}

rune::android_main!(start);

/// Small test fixtures shared by the credential and OAuth modules: one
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
        let _ = fs::remove_dir_all(&base);
    }
}
