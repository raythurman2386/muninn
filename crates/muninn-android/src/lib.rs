//! Native Android host for Muninn.
//!
//! Rune owns the Android `Activity`/`SurfaceView` and the JNI bridge; this
//! crate supplies the app state and the shared `muninn-ui` view. The vault is
//! app-private POSIX storage under the Android app's home directory — notes
//! are not a user-visible folder in this first native slice, and export from
//! Settings is the durable copy. See `docs/research/android/05-mobile-plan.md`.
//!
//! Deliberately absent here: desktop tray/autostart/self-update, the native
//! sync transports and credentials (sync arrives in a later slice), and SAF
//! document-tree vaults.

#![forbid(unsafe_code)]

use std::path::PathBuf;

use muninn_ui::fonts::{FAMILIES, FONTS};
use muninn_ui::{Settings, State, on_key, poll, view};
use rune::AppSpec;

/// Android sets `HOME` to the app's private data directory. Settings, recovery
/// copies and the vault all stay inside it; nothing here touches XDG paths.
fn app_home() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/data/data/com.muninn.android"))
}

fn init() -> State {
    let home = app_home();
    let root = home.join("files").join("Muninn");
    let state_home = home.join("files").join("muninn-state");
    let config_home = home.join("files").join("muninn-config");
    State::with_settings(root, state_home, config_home, Settings::default())
}

/// Entry point invoked by `rune::android_main!` through `JNI_OnLoad`.
pub fn start() {
    let spec = AppSpec::<State> {
        fonts: FONTS,
        families: FAMILIES,
        // Phones define their own floor; the desktop's 840 pt minimum would
        // letterbox a 360 dp viewport.
        min_size: None,
        poll: Some(poll),
        on_key: Some(on_key),
        ..AppSpec::new("Muninn", (360.0, 800.0), init, view)
    };
    rune::App::new(spec).run();
}

rune::android_main!(start);

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Env, Key, KeyEvent, Mods, Runtime};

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
