//! Quitting while a sync run owns the save path, kept separate from the main
//! state test module so the locked-note fixture does not inflate its size.

use muninn_i18n::{Key, t};

use super::State;
use crate::sync_ui::SyncPhase;

#[test]
fn quit_refuses_a_dirty_locked_note_while_sync_runs() {
    let dir = std::env::temp_dir().join(format!("muninn-locked-quit-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp vault");
    let envelope = muninn_core::lock("# Secret\n\nedited elsewhere\n", "pw", "Secret")
        .expect("lock the fixture note");
    std::fs::write(dir.join("Secret.md"), envelope).expect("write envelope");

    let mut state = State::with_state_home(dir.clone(), dir.join("state"));
    let id = state.vault.resolve("Secret").expect("Secret");
    assert!(state.vault.notes[id].is_locked());
    state.load_note(id, false);
    state.editor.replace_text("an unsaved edit");
    assert!(state.dirty());

    // A sync run refuses the save, and a locked note has no plaintext
    // recovery copy, so the quit must be refused rather than lose it.
    state.sync_ui.phase = SyncPhase::Running;
    assert!(!state.flush_before_quit(), "quit must be refused");
    assert!(state.dirty(), "the edit is still in memory");
    assert_eq!(
        state.error.as_deref(),
        Some(t(Key::LockRefusedSave)),
        "the reason is shown"
    );
    assert!(
        !state.recovery_path("Secret.md").exists(),
        "no plaintext recovery copy"
    );

    let _ = std::fs::remove_dir_all(&dir);
}
