//! SAF-02 conflict tests: an external edit must block autosave and every
//! resolution must leave disk and editor in a predictable state.

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

use muninn_core::testing::TempVault;
use muninn_core::{MemoryStore, VaultStore};
use muninn_i18n::{Key, t};
use muninn_ui::{ConflictReason, State, poll, view};
use rune::{Env, Runtime};

fn temp_vault() -> TempVault {
    TempVault::new(&[
        ("Alpha.md", "# Alpha\n\nSee [[Beta]].\n"),
        ("Beta.md", "# Beta\n\nBack to [[Alpha]].\n"),
    ])
}

fn runtime(tmp: &TempVault) -> Runtime<State> {
    let mut rt = Runtime::new(
        State::with_state_home(
            tmp.path().to_path_buf(),
            muninn_core::testing::cleaned_up(tmp.path().with_extension("state")),
        ),
        view,
        (1180.0, 780.0),
        Env::new(true, 2.0),
    );
    rt.poll = Some(poll);
    rt.frame(0.0);
    rt
}

fn open_alpha(rt: &mut Runtime<State>) -> PathBuf {
    let id = rt.state.vault.resolve("Alpha").expect("Alpha");
    rt.state.load_note(id, false);
    rt.state.vault.notes[id].path.clone()
}

const MINE: &str = "# Alpha\n\nMy in-progress edit.\n";
const THEIRS: &str = "# Alpha\n\nChanged by another writer, with more text.\n";

fn make_conflict(rt: &mut Runtime<State>, path: &PathBuf) {
    fs::write(path, THEIRS).expect("external write");
    rt.state.focus_editor();
    rt.state.editor.replace_text(MINE);
    assert!(
        rt.state.save_now(),
        "the refused save surfaces the conflict"
    );
    assert!(rt.state.conflict.is_some());
}

#[test]
fn external_edit_blocks_autosave_and_pauses_polling() {
    let tmp = temp_vault();
    let mut rt = runtime(&tmp);
    let path = open_alpha(&mut rt);

    fs::write(&path, THEIRS).expect("external write");
    rt.state.focus_editor();
    rt.state.editor.replace_text(MINE);
    rt.frame(0.1);
    rt.frame(0.8);

    assert_eq!(fs::read_to_string(&path).expect("disk"), THEIRS);
    let conflict = rt.state.conflict.as_ref().expect("typed conflict");
    assert_eq!(conflict.reason, ConflictReason::Modified);
    assert_eq!(conflict.message(), t(Key::ConflictExternalChange));
    assert!(rt.state.dirty(), "the buffer must survive the conflict");
    assert_eq!(rt.state.editor.text, MINE);
    assert!(rt.find("conflict-keep-mine").is_some());
    assert!(rt.find("conflict-load-theirs").is_some());
    assert!(rt.find("conflict-save-copy").is_some());

    // Once pending, autosave stays quiet: no repeated write, no journal spam.
    for step in 0..4 {
        let quiet = rt.frame(2.0 + f64::from(step));
        assert!(
            !quiet,
            "poll must not report a change while conflict pending"
        );
    }
    assert_eq!(fs::read_to_string(&path).expect("disk"), THEIRS);
}

#[test]
fn keep_mine_overwrites_disk_and_clears_conflict() {
    let tmp = temp_vault();
    let mut rt = runtime(&tmp);
    let path = open_alpha(&mut rt);
    make_conflict(&mut rt, &path);

    assert!(rt.state.resolve_conflict_keep_mine());
    assert_eq!(fs::read_to_string(&path).expect("disk"), MINE);
    assert!(rt.state.conflict.is_none());
    assert!(!rt.state.dirty());
    assert!(!rt.state.save_now(), "a second save is already clean");
}

#[test]
fn load_theirs_discards_the_buffer() {
    let tmp = temp_vault();
    let mut rt = runtime(&tmp);
    let path = open_alpha(&mut rt);
    make_conflict(&mut rt, &path);

    assert!(rt.state.resolve_conflict_load_theirs());
    assert_eq!(fs::read_to_string(&path).expect("disk"), THEIRS);
    assert_eq!(rt.state.editor.text, THEIRS);
    assert_eq!(rt.state.saved, THEIRS);
    assert!(!rt.state.dirty());
    assert!(rt.state.conflict.is_none());
}

#[test]
fn save_copy_writes_a_sibling_and_loads_theirs() {
    let tmp = temp_vault();
    let mut rt = runtime(&tmp);
    let path = open_alpha(&mut rt);
    make_conflict(&mut rt, &path);

    assert!(rt.state.resolve_conflict_save_copy());
    assert_eq!(fs::read_to_string(&path).expect("original"), THEIRS);
    assert_eq!(rt.state.editor.text, THEIRS);
    assert!(rt.state.conflict.is_none());

    let copies: Vec<PathBuf> = fs::read_dir(tmp.path())
        .expect("vault dir")
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with("Alpha (conflict "))
        })
        .collect();
    assert_eq!(copies.len(), 1, "one conflict copy in the same folder");
    assert_eq!(fs::read_to_string(&copies[0]).expect("copy"), MINE);
}

#[test]
fn deleted_note_becomes_conflict_and_load_theirs_shows_empty() {
    let tmp = temp_vault();
    let mut rt = runtime(&tmp);
    let path = open_alpha(&mut rt);

    fs::remove_file(&path).expect("external delete");
    rt.state.focus_editor();
    rt.state.editor.replace_text(MINE);
    assert!(rt.state.save_now());

    let conflict = rt.state.conflict.as_ref().expect("typed conflict");
    assert_eq!(conflict.reason, ConflictReason::Deleted);
    assert_eq!(conflict.message(), t(Key::ConflictFileDeleted));
    assert!(rt.state.dirty(), "the buffer must survive the deletion");

    assert!(rt.state.resolve_conflict_load_theirs());
    assert!(rt.state.conflict.is_none());
    assert!(rt.state.selected.is_none());
    assert!(rt.state.editor.text.is_empty());
    assert!(!path.exists());
}

/// TRU-01: an IO failure stays visible with Retry, and Retry clears the
/// autosave backoff so the next attempt happens immediately.
#[cfg(unix)]
#[test]
fn io_error_is_visible_and_retry_resets_the_backoff() {
    use std::os::unix::fs::PermissionsExt;

    let tmp = temp_vault();
    let mut rt = runtime(&tmp);
    let path = open_alpha(&mut rt);
    let root = tmp.path().to_path_buf();

    fs::set_permissions(&root, fs::Permissions::from_mode(0o500)).expect("lock vault");
    rt.state.focus_editor();
    rt.state.editor.replace_text(MINE);
    assert!(!rt.state.save_now(), "the write must fail, not panic");
    assert!(rt.state.error.is_some());
    assert!(rt.state.dirty());
    rt.frame(0.0);
    assert!(rt.find("retry-save").is_some(), "failure is actionable");

    fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).expect("unlock vault");
    rt.state.dirty_at = Some(9.0);
    assert!(rt.state.retry_save());
    assert!(rt.state.dirty_at.is_none());
    assert!(rt.state.error.is_none());
    assert!(!rt.state.dirty());
    assert_eq!(fs::read_to_string(&path).expect("disk"), MINE);
}

/// C-01: a buffer that cannot be saved (here a pending conflict) must not be
/// silently replaced by navigation, history, creation or edits to other notes.
#[test]
fn a_dirty_conflicted_buffer_survives_navigation_and_mutations() {
    let tmp = temp_vault();
    let mut rt = runtime(&tmp);
    let alpha = rt.state.vault.resolve("Alpha").expect("Alpha");
    let beta = rt.state.vault.resolve("Beta").expect("Beta");
    rt.state.open_note(alpha);
    rt.state.open_note(beta);
    rt.state.open_note(alpha);
    let path = rt.state.vault.notes[alpha].path.clone();
    make_conflict(&mut rt, &path);
    assert!(
        !rt.state.recovery_path("Alpha.md").exists(),
        "the buffer survives without relying on a recovery copy"
    );

    // Plain navigation is refused, keeping the buffer, editor and conflict.
    rt.state.load_note(beta, false);
    assert_eq!(rt.state.selected, Some(alpha));
    assert_eq!(rt.state.editor.text, MINE);
    assert_eq!(
        rt.state.conflict.as_ref().map(|c| c.note_id),
        Some(alpha),
        "the conflict is not cleared by the refused swap"
    );
    assert!(rt.state.error.is_some(), "the status explains the refusal");
    assert!(
        !rt.state.recovery_path("Alpha.md").exists(),
        "the refusal does not depend on a recovery copy either"
    );
    let history_index = rt.state.history_index;

    // Back history navigation is refused without moving the cursor or buffer.
    assert!(!rt.state.back());
    assert_eq!(rt.state.history_index, history_index);
    assert_eq!(rt.state.selected, Some(alpha));
    assert_eq!(rt.state.editor.text, MINE);
    assert!(rt.state.conflict.is_some());
    assert!(rt.state.error.is_some());

    // Creating a note is refused before writing or selecting it.
    rt.state.create_note_named_in("New", "");
    assert!(!tmp.path().join("New.md").exists());
    assert_eq!(rt.state.selected, Some(alpha));
    assert_eq!(rt.state.editor.text, MINE);
    assert!(rt.state.conflict.is_some());

    // Renaming another note is refused.
    rt.state.begin_rename_note(beta);
    rt.state.rename_field.replace_text("BetaRenamed");
    rt.state.submit_rename_note();
    assert!(tmp.path().join("Beta.md").is_file());
    assert!(!tmp.path().join("BetaRenamed.md").exists());
    assert_eq!(rt.state.selected, Some(alpha));
    assert_eq!(rt.state.editor.text, MINE);
    assert!(rt.state.conflict.is_some());

    // Deleting another note is refused as well.
    rt.state.delete_note(beta);
    rt.state.confirm_delete();
    assert!(tmp.path().join("Beta.md").is_file());
    assert_eq!(rt.state.selected, Some(alpha));
    assert_eq!(rt.state.editor.text, MINE);
    assert!(rt.state.conflict.is_some());
    assert!(rt.state.error.is_some());
}

const PARKING_KANBAN: &str = "---\nkanban-plugin: board\n---\n\n## To do\n\n- [ ] Task\n";
const LOCK_PW: &str = "correct horse battery staple";

fn park_agenda_on_board(s: &mut State) -> (usize, usize) {
    let board = s.vault.resolve("Board").expect("Board");
    let agenda = s.vault.resolve("Agenda").expect("Agenda");
    s.open_kanban(board);
    s.refresh_kanban();
    assert!(
        s.kanban
            .as_ref()
            .is_some_and(|shown| shown.rel == "Board.md"),
        "the kanban page is showing Board.md"
    );
    s.load_note(agenda, false);
    (board, agenda)
}

/// C-01: a parked dirty plain draft is saved before quit is allowed, even
/// though the selected buffer is clean.
#[cfg(unix)]
#[test]
fn flush_before_quit_saves_a_dirty_parked_plain_draft() {
    use std::os::unix::fs::PermissionsExt;

    let tmp = TempVault::new(&[("Board.md", PARKING_KANBAN), ("Agenda.md", "# Agenda\n")]);
    let home = muninn_core::testing::cleaned_up(tmp.path().with_extension("state"));
    let mut s = State::with_state_home(tmp.path().to_path_buf(), home);
    let (board, _) = park_agenda_on_board(&mut s);
    let edited = "# Agenda\n\nparked edit\n";
    s.editor.replace_text(edited);

    // An unwritable vault makes the save during navigation fail, so the dirty
    // buffer is parked while the Kanban target becomes selected.
    let root = tmp.path().to_path_buf();
    fs::set_permissions(&root, fs::Permissions::from_mode(0o500)).expect("lock vault");
    let probe = root.join(".write-probe");
    if fs::write(&probe, b"x").is_ok() {
        let _ = fs::remove_file(&probe);
        fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).expect("unlock vault");
        eprintln!("skipping permission-specific navigation-save assertion: DAC writes allowed");
        return;
    }
    s.load_note(board, false);
    assert_eq!(s.selected, Some(board), "the kanban target is selected");
    assert_eq!(
        fs::read_to_string(tmp.path().join("Agenda.md")).expect("Agenda"),
        "# Agenda\n",
        "navigation did not save the drafted file"
    );
    assert!(!s.recovery_path("Agenda.md").exists());

    fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).expect("unlock vault");
    assert!(s.flush_before_quit(), "the parked draft is saved");
    assert_eq!(
        fs::read_to_string(tmp.path().join("Agenda.md")).expect("Agenda"),
        edited,
        "the parked draft reaches its own file"
    );
    assert!(
        !s.recovery_path("Agenda.md").exists(),
        "a saved parked draft needs no recovery copy"
    );
}

/// C-01: a parked plain draft that cannot be saved is kept in its recovery
/// copy on quit, leaving the conflicted file untouched.
#[cfg(feature = "native")]
#[test]
fn flush_before_quit_recovers_a_parked_plain_draft_that_cannot_be_saved() {
    let tmp = TempVault::new(&[("Board.md", PARKING_KANBAN), ("Agenda.md", "# Agenda\n")]);
    let home = muninn_core::testing::cleaned_up(tmp.path().with_extension("state"));
    let mut s = State::with_state_home(tmp.path().to_path_buf(), home);
    let (board, _) = park_agenda_on_board(&mut s);

    fs::write(tmp.path().join("Agenda.md"), "# Agenda changed elsewhere\n").expect("external");
    s.editor.replace_text("# Agenda, parked mine\n");
    assert!(s.save_now());
    assert!(s.conflict.is_some());
    s.load_note(board, false);
    assert_eq!(s.selected, Some(board));

    assert!(
        s.flush_before_quit(),
        "the recovery copy preserves the draft"
    );
    assert_eq!(
        fs::read_to_string(s.recovery_path("Agenda.md")).expect("recovery copy"),
        "# Agenda, parked mine\n"
    );
    assert_eq!(
        fs::read_to_string(tmp.path().join("Agenda.md")).expect("Agenda"),
        "# Agenda changed elsewhere\n"
    );
}

/// C-01: when a parked plain draft cannot be saved or recovered, quit is
/// refused with an error instead of dropping the only copy.
#[cfg(feature = "native")]
#[test]
fn flush_before_quit_refuses_a_parked_plain_draft_that_cannot_be_preserved() {
    let tmp = TempVault::new(&[("Board.md", PARKING_KANBAN), ("Agenda.md", "# Agenda\n")]);
    let home = muninn_core::testing::cleaned_up(tmp.path().with_extension("state"));
    let mut s = State::with_state_home(tmp.path().to_path_buf(), home.clone());
    let (board, _) = park_agenda_on_board(&mut s);

    // Conflict with an external edit so the parked draft cannot be saved.
    fs::write(tmp.path().join("Agenda.md"), "# Agenda changed elsewhere\n").expect("external");
    s.editor.replace_text("# Agenda, parked mine\n");
    assert!(s.save_now());
    assert!(s.conflict.is_some());
    s.load_note(board, false);
    assert_eq!(s.selected, Some(board));

    // Make the recovery directory unusable so the fallback cannot persist it.
    let recovery_dir = home.join("muninn").join("recovery");
    let _ = fs::remove_dir_all(&recovery_dir);
    fs::create_dir_all(home.join("muninn")).expect("state dir");
    fs::write(&recovery_dir, b"not a directory").expect("block recovery dir");

    assert!(
        !s.flush_before_quit(),
        "quit is refused when neither save nor recovery works"
    );
    assert!(s.error.is_some(), "the refusal explains why");
    assert_eq!(
        fs::read_to_string(tmp.path().join("Agenda.md")).expect("Agenda"),
        "# Agenda changed elsewhere\n",
        "the conflicted file is not overwritten"
    );
}

/// C-01/#132: a parked draft of a locked note never writes a plaintext
/// recovery file; when it cannot be sealed, quit is refused.
#[test]
fn flush_before_quit_refuses_a_parked_locked_draft_without_recovery() {
    let body = "# Secret\n\nTOP SECRET PARKED DRAFT\n";
    let envelope = muninn_core::lock(body, LOCK_PW, "Secret").expect("lock");
    let tmp = TempVault::new(&[
        ("Board.md", PARKING_KANBAN),
        ("Secret.md", envelope.as_str()),
    ]);
    let home = muninn_core::testing::cleaned_up(tmp.path().with_extension("state"));
    let mut s = State::with_state_home(tmp.path().to_path_buf(), home);
    let (board, secret) = {
        let board = s.vault.resolve("Board").expect("Board");
        let secret = s.vault.resolve("Secret").expect("Secret");
        s.open_kanban(board);
        s.refresh_kanban();
        (board, secret)
    };
    assert_eq!(s.unlock_note(secret, LOCK_PW).expect("unlock"), body);
    s.load_note(secret, false);
    assert_eq!(s.editor.text, body);

    let theirs = muninn_core::lock("# Secret\n\ntheirs\n", LOCK_PW, "Secret").expect("theirs");
    fs::write(tmp.path().join("Secret.md"), &theirs).expect("external envelope");
    s.editor.replace_text("# Secret\n\nmine, parked\n");
    assert!(s.save_now(), "the stale envelope raises a conflict");
    assert!(s.conflict.is_some());
    s.load_note(board, false);
    assert_eq!(s.selected, Some(board), "the locked draft is parked");

    assert!(
        !s.flush_before_quit(),
        "the locked parked draft cannot save"
    );
    assert_eq!(s.error.as_deref(), Some(t(Key::LockRefusedSave)));
    assert!(
        !s.recovery_path("Secret.md").exists(),
        "a locked note never writes a plaintext recovery file"
    );
    assert_eq!(
        fs::read_to_string(tmp.path().join("Secret.md")).expect("Secret"),
        theirs,
        "the disk envelope is untouched"
    );
}

/// H-02/M-01: conflict Save copy and Load theirs go through the vault's store
/// and the copy carries the full body in one atomic write.
#[test]
fn conflict_resolutions_use_the_vault_store() {
    let tmp = temp_vault();
    let root = tmp.path().join("store-vault");
    fs::create_dir_all(&root).expect("store root");
    let store = Arc::new(MemoryStore::new(&root));
    store.put_file("Alpha.md", b"# Alpha\n");
    store.put_file("Beta.md", b"# Beta\n");
    let handle: Arc<dyn VaultStore> = store.clone();
    let mut state = State::with_state_home(
        root.clone(),
        muninn_core::testing::cleaned_up(tmp.path().with_extension("store-state")),
    );
    state.install_store(handle).expect("store installs");
    let alpha = state.vault.resolve("Alpha").expect("Alpha");
    state.load_note(alpha, false);
    let path = state.vault.notes[alpha].path.clone();

    // Save copy: an external edit raises the conflict, then the copy holds the
    // full mine body in the store and the original loads the disk bytes.
    store
        .write_atomic(&path, THEIRS.as_bytes())
        .expect("external");
    state.editor.replace_text(MINE);
    assert!(state.save_now(), "the changed disk raises a conflict");
    assert!(state.conflict.is_some());
    assert!(state.resolve_conflict_save_copy());
    assert_eq!(store.read_to_string(&path).expect("original"), THEIRS);
    let entries = store.read_dir(&root).expect("list");
    let copy = entries
        .iter()
        .find(|entry| entry.name.to_string_lossy().starts_with("Alpha (conflict "))
        .expect("a conflict copy exists in the store");
    assert_eq!(store.read_to_string(&copy.path).expect("copy"), MINE);
    assert_eq!(state.editor.text, THEIRS);
    assert!(state.conflict.is_none());

    // Load theirs: the same store path reads the disk bytes into the editor.
    let second_theirs = "# Alpha\n\nsecond theirs\n";
    let second_mine = "# Alpha\n\nsecond mine\n";
    store
        .write_atomic(&path, second_theirs.as_bytes())
        .expect("external again");
    state.editor.replace_text(second_mine);
    assert!(state.save_now(), "a second conflict is raised");
    assert!(state.resolve_conflict_load_theirs());
    assert_eq!(state.editor.text, second_theirs);
    assert_eq!(store.read_to_string(&path).expect("disk"), second_theirs);
    assert!(state.conflict.is_none());
}
