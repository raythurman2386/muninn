//! Small filesystem fixtures shared by the UI's test modules.
//!
//! The sync tests and the phone-tab render tests both need a vault with a note
//! and separate config/state roots. One constructor here keeps the cleanup
//! list in one place and stops the two suites from carrying near-identical
//! copies.

use std::path::{Path, PathBuf};

use crate::State;

/// Create a disposable vault plus its state and config roots.
pub(crate) fn temp_state(tag: &str) -> (State, PathBuf) {
    let root = std::env::temp_dir().join(format!(
        "muninn-ui-{tag}-{}-{}",
        std::process::id(),
        muninn_sync::BindingId::fresh().as_str()
    ));
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("Note.md"), "keep me").unwrap();
    for ext in ["state", "config"] {
        std::fs::create_dir_all(root.with_extension(ext)).unwrap();
    }
    let state = State::with_settings(
        root.clone(),
        root.with_extension("state"),
        root.with_extension("config"),
        crate::settings::Settings::default(),
    );
    (state, root)
}

/// Remove the three roots [`temp_state`] created.
pub(crate) fn remove_temp(root: &Path) {
    for path in [
        root.to_path_buf(),
        root.with_extension("state"),
        root.with_extension("config"),
    ] {
        let _ = std::fs::remove_dir_all(path);
    }
}
