//! Regression tests for the PR review follow-ups inside `State`.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use muninn_core::testing::TempVault;
use muninn_core::{HistoryStore, MemoryStateHome, StateHome};
use muninn_i18n::{Key, Lang, t};

use super::{HistoryBackend, ParkedDraft, State};
use crate::lock_session::SESSION_IDLE_SECS;
use crate::overlay::{PaletteAction, PaletteItem};

fn state_for(tmp: &TempVault, tag: &str) -> State {
    State::with_state_home(
        tmp.path().to_path_buf(),
        muninn_core::testing::cleaned_up(tmp.path().with_extension(format!("state-{tag}"))),
    )
}

#[test]
fn pending_properties_rows_are_kept_across_a_watched_reload() {
    let tmp = TempVault::new(&[
        ("Note.md", "---\ntitle: Old\n---\nBody\n"),
        ("Other.md", "# Other\n"),
    ]);
    let mut state = state_for(&tmp, "properties");
    let id = state.vault.resolve("Note").unwrap();
    state.open_note(id);
    assert!(state.open_properties_edit());
    assert!(state.set_property_row(0, "title", "New"));
    state.refresh_watch();
    std::fs::write(tmp.path().join("Other.md"), "# Other changed elsewhere\n").unwrap();

    assert!(
        !state.watch_tick(10.0),
        "pending properties defer the reload"
    );
    assert!(state.properties_edit_open());
    assert_eq!(
        state.property_row_text(0),
        Some(("title".into(), "New".into()))
    );
    assert_eq!(
        state.vault.notes[id].source, "---\ntitle: Old\n---\nBody\n",
        "the modal baseline is still the old disk text"
    );

    state.cancel_properties_edit();
    assert!(
        state.watch_tick(20.0),
        "after closing, the watch catches up"
    );
    let other = state.vault.resolve("Other").unwrap();
    assert_eq!(
        state.vault.notes[other].source,
        "# Other changed elsewhere\n"
    );
}

#[test]
fn dirty_parked_locked_draft_keeps_its_session_alive() {
    let tmp = TempVault::new(&[("Secret.md", "# Secret\n")]);
    let mut state = state_for(&tmp, "parked");
    let id = state.vault.resolve("Secret").unwrap();
    state.open_note(id);
    state.begin_lock_note(id);
    let prompt = state.lock_prompt.as_mut().expect("lock prompt");
    prompt.password.replace_text("pw");
    prompt.confirm.replace_text("pw");
    state.submit_lock_prompt();
    assert!(state.vault.notes[id].is_locked());
    state.begin_unlock_note(id);
    state
        .lock_prompt
        .as_mut()
        .expect("unlock prompt")
        .password
        .replace_text("pw");
    state.submit_lock_prompt();
    let path = state.vault.notes[id].path.clone();
    let rel = state.vault.notes[id].rel.clone();
    state.parked_drafts.insert(
        path.clone(),
        ParkedDraft {
            text: "# Secret\n\nparked edit\n".into(),
            saved: "# Secret\n".into(),
            expected_disk: None,
            conflict: None,
            dirty_at: Some(0.0),
            locked: false,
        },
    );
    let now = SESSION_IDLE_SECS + 10.0;
    assert!(
        !state.lock_session_tick(now),
        "the dirty parked draft renews its session"
    );
    assert!(state.lock_sessions.contains(&rel));
    assert!(state.parked_drafts.contains_key(&path));
}

struct ToggleRemoveHome {
    inner: MemoryStateHome,
    fail_remove: Arc<AtomicBool>,
}

impl StateHome for ToggleRemoveHome {
    fn get(&self, key: &str) -> Option<Vec<u8>> {
        self.inner.get(key)
    }
    fn put(&self, key: &str, bytes: &[u8]) -> std::io::Result<()> {
        self.inner.put(key, bytes)
    }
    fn remove(&self, key: &str) -> std::io::Result<()> {
        if self.fail_remove.load(Ordering::SeqCst) {
            return Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied));
        }
        self.inner.remove(key)
    }
    fn list(&self, prefix: &str) -> Vec<String> {
        self.inner.list(prefix)
    }
}

#[test]
fn failed_lock_history_cleanup_warns_and_offers_retry() {
    let tmp = TempVault::new(&[("Secret.md", "# Secret\n")]);
    let mut state = state_for(&tmp, "cleanup");
    let fail = Arc::new(AtomicBool::new(true));
    let home: Arc<dyn StateHome> = Arc::new(ToggleRemoveHome {
        inner: MemoryStateHome::new(),
        fail_remove: Arc::clone(&fail),
    });
    let store = HistoryStore::new(Arc::clone(&home), "review-vault").unwrap();
    store.record("Secret.md", b"plaintext preimage", 1).unwrap();
    assert_eq!(store.list("Secret.md").len(), 1);
    state.history_backend = Some(HistoryBackend { home, store });

    let id = state.vault.resolve("Secret").unwrap();
    state.open_note(id);
    state.begin_lock_note(id);
    let prompt = state.lock_prompt.as_mut().expect("lock prompt");
    prompt.password.replace_text("pw");
    prompt.confirm.replace_text("pw");
    state.submit_lock_prompt();
    assert!(state.vault.notes[id].is_locked());
    assert_eq!(
        state.error.as_deref(),
        Some(t(Key::LockHistoryCleanupFailed))
    );
    assert!(state.history_cleanup_pending());
    assert_eq!(
        state.history_versions("Secret.md").len(),
        1,
        "plaintext history remains"
    );

    state.set_ui_language(crate::LanguageChoice::Language(Lang::EnUs));
    state.open_palette();
    assert!(
        state
            .palette_items()
            .contains(&PaletteItem::Action(PaletteAction::RetryHistoryCleanup)),
        "a cleanup retry is offered"
    );
    state.palette_field.replace_text("cleanup");
    assert!(
        state
            .palette_items()
            .contains(&PaletteItem::Action(PaletteAction::RetryHistoryCleanup)),
        "searching for cleanup finds the retry action"
    );
    state.close_palette();

    fail.store(false, Ordering::SeqCst);
    assert!(state.retry_history_cleanup());
    assert!(!state.history_cleanup_pending());
    assert!(state.history_versions("Secret.md").is_empty());
    assert_eq!(state.error, None);
    assert_eq!(state.notice.as_deref(), Some(t(Key::HistoryCleanupDone)));
}

fn failed_cleanup_state(tmp: &TempVault, tag: &str) -> (State, Arc<AtomicBool>) {
    let mut state = state_for(tmp, tag);
    let fail = Arc::new(AtomicBool::new(true));
    let home: Arc<dyn StateHome> = Arc::new(ToggleRemoveHome {
        inner: MemoryStateHome::new(),
        fail_remove: Arc::clone(&fail),
    });
    let store = HistoryStore::new(Arc::clone(&home), "review-vault").unwrap();
    store.record("Secret.md", b"plaintext preimage", 1).unwrap();
    state.history_backend = Some(HistoryBackend { home, store });
    let id = state.vault.resolve("Secret").unwrap();
    state.open_note(id);
    state.begin_lock_note(id);
    let prompt = state.lock_prompt.as_mut().expect("lock prompt");
    prompt.password.replace_text("pw");
    prompt.confirm.replace_text("pw");
    state.submit_lock_prompt();
    assert!(state.vault.notes[id].is_locked());
    assert!(state.history_cleanup_pending());
    (state, fail)
}

fn unlock_secret(state: &mut State) {
    let id = state.vault.resolve("Secret").unwrap();
    state.begin_unlock_note(id);
    state
        .lock_prompt
        .as_mut()
        .expect("unlock prompt")
        .password
        .replace_text("pw");
    state.submit_lock_prompt();
    assert!(state.lock_prompt.is_none());
}

#[test]
fn pending_history_cleanup_follows_rename_and_move() {
    let tmp = TempVault::new(&[("Secret.md", "# Secret\n"), ("Folder/Keep.md", "# Keep\n")]);
    let (mut state, fail) = failed_cleanup_state(&tmp, "cleanup-rename");
    assert!(state.pending_history_cleanup.contains("Secret.md"));
    fail.store(false, Ordering::SeqCst);
    unlock_secret(&mut state);
    let id = state.vault.resolve("Secret").unwrap();
    state.begin_rename_note(id);
    state.rename_field.replace_text("Renamed");
    state.submit_rename_note();
    assert!(
        state.pending_history_cleanup.contains("Renamed.md"),
        "rename retargets the pending cleanup: {:?}",
        state.pending_history_cleanup
    );
    assert!(!state.pending_history_cleanup.contains("Secret.md"));
    assert!(state.retry_history_cleanup());
    assert!(state.history_versions("Renamed.md").is_empty());

    let tmp = TempVault::new(&[("Secret.md", "# Secret\n"), ("Folder/Keep.md", "# Keep\n")]);
    let (mut state, fail) = failed_cleanup_state(&tmp, "cleanup-move");
    fail.store(false, Ordering::SeqCst);
    unlock_secret(&mut state);
    let id = state.vault.resolve("Secret").unwrap();
    state.begin_move_note(id);
    state.move_note_to(id, "Folder");
    assert!(
        state.pending_history_cleanup.contains("Folder/Secret.md"),
        "move retargets the pending cleanup: {:?}",
        state.pending_history_cleanup
    );
    assert!(!state.pending_history_cleanup.contains("Secret.md"));
    assert!(state.retry_history_cleanup());
    assert!(state.history_versions("Folder/Secret.md").is_empty());
}

#[test]
fn archive_import_refuses_while_a_parked_draft_exists() {
    let tmp = TempVault::new(&[("Secret.md", "# Secret\n")]);
    let mut state = state_for(&tmp, "import-parked");
    let path = tmp.path().join("Secret.md");
    state.parked_drafts.insert(
        path,
        ParkedDraft {
            text: "# Secret\n\nunsaved\n".into(),
            saved: "# Secret\n".into(),
            expected_disk: None,
            conflict: None,
            dirty_at: Some(0.0),
            locked: false,
        },
    );
    assert_eq!(
        state.begin_vault_import().err(),
        Some(crate::vault_transfer::VaultImportError::Dirty)
    );
}

#[test]
fn opening_a_locked_note_with_a_parked_draft_refuses_instead_of_dropping_it() {
    let tmp = TempVault::new(&[("A.md", "# A\n"), ("B.md", "# B\n")]);
    let mut state = state_for(&tmp, "locked-parked");
    let a = state.vault.resolve("A").unwrap();
    state.open_note(a);
    state.begin_lock_note(a);
    let prompt = state.lock_prompt.as_mut().expect("lock prompt");
    prompt.password.replace_text("pw");
    prompt.confirm.replace_text("pw");
    state.submit_lock_prompt();
    assert!(state.vault.notes[a].is_locked());
    let path = state.vault.notes[a].path.clone();
    let b = state.vault.resolve("B").unwrap();
    state.load_note(b, false);
    assert_eq!(state.selected, Some(b));
    state.parked_drafts.insert(
        path.clone(),
        ParkedDraft {
            text: "# A\n\nunsaved\n".into(),
            saved: "# A\n".into(),
            expected_disk: None,
            conflict: None,
            dirty_at: Some(0.0),
            locked: false,
        },
    );
    state.load_note(a, false);
    assert_eq!(
        state.selected,
        Some(b),
        "navigation to the locked note is refused"
    );
    assert!(state.parked_drafts.contains_key(&path), "the draft is kept");
    assert_eq!(
        state.error.as_deref(),
        Some(t(Key::ErrorSaveNoteBeforeRestore))
    );
}

#[test]
fn failed_history_rename_queues_both_cleanup_paths_only_when_pending() {
    let tmp = TempVault::new(&[("Secret.md", "# Secret\n")]);
    let (mut state, fail) = failed_cleanup_state(&tmp, "cleanup-failed-rename");
    assert!(state.pending_history_cleanup.contains("Secret.md"));
    unlock_secret(&mut state);
    let id = state.vault.resolve("Secret").unwrap();
    state.begin_rename_note(id);
    state.rename_field.replace_text("Renamed");
    state.submit_rename_note();
    assert!(state.pending_history_cleanup.contains("Secret.md"));
    assert!(
        state.pending_history_cleanup.contains("Renamed.md"),
        "a failed move that published new keys queues the new path too: {:?}",
        state.pending_history_cleanup
    );
    fail.store(false, Ordering::SeqCst);
    assert!(state.retry_history_cleanup());
    assert!(state.pending_history_cleanup.is_empty());
    assert!(state.history_versions("Secret.md").is_empty());
    assert!(state.history_versions("Renamed.md").is_empty());
}

#[test]
fn recovery_persistence_failure_retains_draft_and_restore_action_recovers_it() {
    let tmp = TempVault::new(&[("A.md", "# A\n")]);
    let state_home =
        muninn_core::testing::cleaned_up(tmp.path().with_extension("blocked-recovery"));
    std::fs::create_dir_all(state_home.join("muninn")).unwrap();
    // A file where the recovery directory belongs makes every recovery save fail.
    std::fs::write(state_home.join("muninn/recovery"), b"blocked").unwrap();
    let mut state = State::with_state_home(tmp.path().to_path_buf(), state_home);
    let id = state.vault.resolve("A").unwrap();
    state.open_note(id);
    state.editor.replace_text("# A unsaved draft\n");
    std::fs::remove_file(tmp.path().join("A.md")).unwrap();
    state.refresh_index_only();

    assert!(state.selected.is_none());
    assert!(state.editor.text.is_empty());
    assert!(state.error.is_some(), "the persistence failure is reported");
    let path = tmp.path().join("A.md");
    let draft = state
        .parked_drafts
        .get(&path)
        .expect("failed recovery keeps the draft in memory");
    assert_eq!(draft.text, "# A unsaved draft\n");
    assert!(!draft.locked);
    assert!(
        state
            .recovered
            .iter()
            .any(|entry| entry.rel == "A.md" && entry.slot == crate::RecoverySlot::Editor),
        "the retained draft is offered through the recovery banner"
    );
    assert!(state.restore_recovery("A.md"));
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "# A unsaved draft\n"
    );
    assert!(!state.has_parked_drafts());
}

#[test]
fn a_vanished_locked_draft_stays_in_memory_and_never_writes_recovery() {
    let tmp = TempVault::new(&[("Secret.md", "# Secret\n")]);
    let mut state = state_for(&tmp, "locked-vanish");
    let id = state.vault.resolve("Secret").unwrap();
    state.open_note(id);
    state.begin_lock_note(id);
    let prompt = state.lock_prompt.as_mut().expect("lock prompt");
    prompt.password.replace_text("pw");
    prompt.confirm.replace_text("pw");
    state.submit_lock_prompt();
    state.begin_unlock_note(id);
    state
        .lock_prompt
        .as_mut()
        .expect("unlock prompt")
        .password
        .replace_text("pw");
    state.submit_lock_prompt();
    state
        .editor
        .replace_text("# Secret\n\nunsaved locked draft\n");
    let path = tmp.path().join("Secret.md");
    std::fs::remove_file(&path).unwrap();
    state.refresh_index_only();

    assert!(state.selected.is_none());
    let draft = state
        .parked_drafts
        .get(&path)
        .expect("vanished locked draft stays in memory");
    assert_eq!(draft.text, "# Secret\n\nunsaved locked draft\n");
    assert!(draft.locked);
    assert!(
        !state.recovery_path("Secret.md").exists(),
        "a locked draft never writes plaintext to RecoveryStore"
    );
    assert!(state.recovered.iter().any(|entry| entry.rel == "Secret.md"));
    assert!(
        !state.restore_recovery("Secret.md"),
        "restoring a locked vanished draft to disk is refused"
    );
    assert!(state.parked_drafts.contains_key(&path));
    assert!(
        !state.flush_before_quit(),
        "the retained locked draft blocks quit until discarded"
    );
    assert!(state.discard_recovery("Secret.md"));
    assert!(!state.has_parked_drafts());
    assert!(
        state.flush_before_quit(),
        "discarding the retained draft unblocks quit"
    );
}
