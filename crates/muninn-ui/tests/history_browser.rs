//! Competitive R3: local version history snapshots and the browser/restore
//! modal. Covers preimage recording, vault re-keying, restore guards,
//! locked-note refusal, keyboard/focus, palette/context-menu entry points,
//! phone layout and copy in every shipped language.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, UNIX_EPOCH};

use muninn_core::testing::TempVault;
use muninn_core::{MemoryStore, StoreCapabilities, StoreEntry, StoreMeta, VaultStore};
use muninn_i18n::{Key as TextKey, Lang, t, t_in};
use muninn_ui::{Layer, PaletteAction, PaletteItem, State, on_key, poll, view};
use rune::{ElementInfo, Env, Key as RuneKey, KeyEvent, Mods, Runtime};

static NEXT: AtomicUsize = AtomicUsize::new(0);

fn unique_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "muninn-history-browser-{tag}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("temp dir");
    muninn_core::testing::remove_on_thread_exit(&dir);
    dir
}

fn state_with_home(tmp: &TempVault, home: PathBuf) -> State {
    State::with_state_home(tmp.path().to_path_buf(), home)
}

fn runtime_with_state(state: State, size: (f32, f32)) -> Runtime<State> {
    let mut rt = Runtime::new(state, view, size, Env::new(true, 2.0));
    rt.poll = Some(poll);
    rt.on_key = Some(on_key);
    rt.frame(0.0);
    rt.frame(0.0);
    rt
}

fn runtime_with_home(tmp: &TempVault, home: PathBuf, size: (f32, f32)) -> Runtime<State> {
    runtime_with_state(state_with_home(tmp, home), size)
}

fn runtime(tmp: &TempVault) -> Runtime<State> {
    runtime_with_home(tmp, unique_dir("state"), (1180.0, 780.0))
}

fn frames(rt: &mut Runtime<State>, count: usize) {
    for _ in 0..count {
        rt.frame(1.0 / 60.0);
    }
}

fn click(rt: &mut Runtime<State>, key: &str) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("{key} is on screen"));
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    frames(rt, 4);
}

fn element(rt: &Runtime<State>, key: &str) -> ElementInfo {
    rt.elements()
        .into_iter()
        .find(|element| element.key.as_deref() == Some(key) && !element.exiting)
        .unwrap_or_else(|| panic!("missing element {key}"))
}

fn press_escape(rt: &mut Runtime<State>) {
    rt.key(KeyEvent {
        key: RuneKey::Escape,
        mods: Mods::default(),
    });
    frames(rt, 4);
}

fn open_history_from_palette(rt: &mut Runtime<State>) {
    rt.update(|s, tx| {
        s.open_palette();
        let index = s
            .palette_items()
            .iter()
            .position(|item| *item == PaletteItem::Action(PaletteAction::OpenHistory))
            .expect("Open version history is in the palette");
        s.palette_run_index(index, tx);
    });
    frames(rt, 4);
}

#[cfg(feature = "native")]
#[test]
fn saving_an_existing_note_records_prior_bytes_newest_first() {
    let tmp = TempVault::new(&[("Alpha.md", "# Alpha\n")]);
    let home = unique_dir("state");
    let mut s = state_with_home(&tmp, home.clone());
    let id = s.vault.resolve("Alpha").expect("Alpha");
    s.open_note(id);
    assert!(s.history_available());

    let second = "# Alpha\n\nsecond\n";
    s.editor.replace_text(second);
    assert!(s.save_now());
    let versions = s.history_versions("Alpha.md");
    assert_eq!(versions.len(), 1);
    assert_eq!(
        s.history_version_bytes("Alpha.md", &versions[0]).as_deref(),
        Some(&b"# Alpha\n"[..])
    );
    assert!(
        home.join("muninn/history").is_dir(),
        "history lives under the state home, not the vault"
    );

    let third = "# Alpha\n\nthird\n";
    s.editor.replace_text(third);
    assert!(s.save_now());
    let versions = s.history_versions("Alpha.md");
    assert_eq!(versions.len(), 2, "{versions:?}");
    assert!(
        versions[0].saved_at >= versions[1].saved_at,
        "newest first: {versions:?}"
    );
    assert_eq!(
        s.history_version_bytes("Alpha.md", &versions[0]).as_deref(),
        Some(second.as_bytes()),
        "the newest snapshot is the bytes overwritten by the latest save"
    );
    assert_eq!(
        s.history_version_bytes("Alpha.md", &versions[1]).as_deref(),
        Some(&b"# Alpha\n"[..])
    );
}

#[cfg(feature = "native")]
#[test]
fn locked_saves_record_the_envelope_bytes_never_plaintext() {
    const PW: &str = "correct horse battery staple";
    const OLD_BODY: &str = "# Secret\n\nOLD SECRET BODY\n";
    const NEW_BODY: &str = "# Secret\n\nNEW SECRET BODY\n";
    let envelope = muninn_core::lock(OLD_BODY, PW, "Secret").expect("lock");
    let tmp = TempVault::new(&[("Secret.md", envelope.as_str())]);
    let mut s = state_with_home(&tmp, unique_dir("state"));
    let id = s.vault.resolve("Secret").expect("Secret");
    assert_eq!(s.unlock_note(id, PW).expect("unlock"), OLD_BODY);
    s.editor.replace_text(NEW_BODY);
    s.saved = OLD_BODY.to_owned();
    assert!(s.save_now(), "the sealed save reaches disk");

    let versions = s.history_versions("Secret.md");
    assert_eq!(versions.len(), 1);
    let bytes = s
        .history_version_bytes("Secret.md", &versions[0])
        .expect("history bytes");
    assert_eq!(
        bytes,
        envelope.as_bytes(),
        "the locked preimage is the old envelope byte for byte"
    );
    let text = String::from_utf8(bytes).expect("envelope is UTF-8");
    assert!(text.starts_with("MUNINN-NOTE-LOCK v2\n"), "{text:?}");
    assert!(!text.contains("NEW SECRET BODY"));
    assert!(!text.contains("OLD SECRET BODY"));
}

#[cfg(feature = "native")]
#[test]
fn locking_removes_plaintext_history_and_post_lock_saves_record_envelopes() {
    const PW: &str = "correct horse battery staple";
    let tmp = TempVault::new(&[("Note.md", "# Note\n\nplain one\n")]);
    let mut s = state_with_home(&tmp, unique_dir("state"));
    let id = s.vault.resolve("Note").expect("Note");
    s.open_note(id);

    s.editor.replace_text("# Note\n\nplain two\n");
    assert!(s.save_now());
    s.editor.replace_text("# Note\n\nplain three\n");
    assert!(s.save_now());
    assert_eq!(s.history_versions("Note.md").len(), 2);

    s.begin_lock_note(id);
    let prompt = s.lock_prompt.as_mut().expect("lock prompt opened");
    prompt.password.replace_text(PW);
    prompt.confirm.replace_text(PW);
    s.submit_lock_prompt();
    assert!(s.vault.notes[id].is_locked(), "the note is locked");
    assert!(
        s.history_versions("Note.md").is_empty(),
        "pre-lock plaintext versions are deleted"
    );

    s.begin_unlock_note(id);
    s.lock_prompt
        .as_mut()
        .expect("unlock prompt opened")
        .password
        .replace_text(PW);
    s.submit_lock_prompt();
    assert_eq!(s.editor.text, "# Note\n\nplain three\n");
    s.editor.replace_text("# Note\n\npost lock\n");
    assert!(s.save_now(), "a post-lock save writes an envelope");

    let versions = s.history_versions("Note.md");
    assert_eq!(versions.len(), 1, "post-lock envelope history is recorded");
    let bytes = s
        .history_version_bytes("Note.md", &versions[0])
        .expect("envelope bytes");
    let text = String::from_utf8(bytes).expect("utf8");
    assert!(text.starts_with("MUNINN-NOTE-LOCK v2\n"), "{text:?}");
    assert!(!text.contains("plain three"));
    assert!(!text.contains("post lock"));
}

#[cfg(feature = "native")]
#[test]
fn property_edit_and_conflict_keep_mine_record_their_preimages() {
    let old_note = "---\ntitle: Old\n---\n# Body\n";
    let tmp = TempVault::new(&[("Note.md", old_note), ("Alpha.md", "old alpha\n")]);
    let mut s = state_with_home(&tmp, unique_dir("state"));

    let note = s.vault.resolve("Note").expect("Note");
    s.open_note(note);
    assert!(s.open_properties_edit());
    assert!(s.set_property_row(0, "title", "New"));
    assert!(s.submit_properties_edit());
    let versions = s.history_versions("Note.md");
    assert_eq!(versions.len(), 1);
    assert_eq!(
        s.history_version_bytes("Note.md", &versions[0]).as_deref(),
        Some(old_note.as_bytes())
    );

    let alpha = s.vault.resolve("Alpha").expect("Alpha");
    s.open_note(alpha);
    let path = tmp.path().join("Alpha.md");
    let theirs = "theirs changed\n";
    fs::write(&path, theirs).expect("external write");
    s.editor.replace_text("mine kept\n");
    assert!(s.save_now(), "the refused save raises the conflict");
    assert!(s.conflict.is_some());
    assert!(
        s.history_versions("Alpha.md").is_empty(),
        "a refused guarded write records no preimage"
    );
    assert!(s.resolve_conflict_keep_mine());
    let versions = s.history_versions("Alpha.md");
    assert_eq!(versions.len(), 1);
    assert_eq!(
        s.history_version_bytes("Alpha.md", &versions[0]).as_deref(),
        Some(theirs.as_bytes())
    );
}

#[cfg(feature = "native")]
#[test]
fn switching_vaults_rekeys_history_by_vault_id() {
    let vault_a = TempVault::new(&[("Alpha.md", "# A\n")]);
    let vault_b = TempVault::new(&[("Alpha.md", "# B\n")]);
    let home = unique_dir("state");
    let mut s = state_with_home(&vault_a, home);

    let id = s.vault.resolve("Alpha").expect("A Alpha");
    s.open_note(id);
    s.editor.replace_text("# A2\n");
    assert!(s.save_now());
    let a_versions = s.history_versions("Alpha.md");
    assert_eq!(a_versions.len(), 1);
    assert_eq!(
        s.history_version_bytes("Alpha.md", &a_versions[0])
            .as_deref(),
        Some(&b"# A\n"[..])
    );

    assert!(s.switch_vault(vault_b.path().to_path_buf()));
    assert!(
        s.history_versions("Alpha.md").is_empty(),
        "vault B must not see vault A's history"
    );
    let id = s.vault.resolve("Alpha").expect("B Alpha");
    s.open_note(id);
    s.editor.replace_text("# B2\n");
    assert!(s.save_now());
    let b_versions = s.history_versions("Alpha.md");
    assert_eq!(b_versions.len(), 1);
    assert_eq!(
        s.history_version_bytes("Alpha.md", &b_versions[0])
            .as_deref(),
        Some(&b"# B\n"[..])
    );

    assert!(s.switch_vault(vault_a.path().to_path_buf()));
    let a_again = s.history_versions("Alpha.md");
    assert_eq!(a_again.len(), 1, "vault A keeps its own history");
    assert_eq!(
        s.history_version_bytes("Alpha.md", &a_again[0]).as_deref(),
        Some(&b"# A\n"[..])
    );
}

#[cfg(feature = "native")]
#[test]
fn history_opens_from_palette_and_context_menu_and_escape_restores_focus() {
    let tmp = TempVault::new(&[("Alpha.md", "# Alpha\n")]);
    let mut rt = runtime(&tmp);
    let alpha = rt.state.vault.resolve("Alpha").expect("Alpha");
    rt.state.open_note(alpha);
    frames(&mut rt, 2);

    open_history_from_palette(&mut rt);
    assert!(rt.state.history_browser.is_some());
    assert_eq!(rt.state.topmost_layer(), Some(Layer::History));
    let panel = element(&rt, "history-panel");
    assert_eq!(panel.role, "dialog");
    assert_eq!(panel.label.as_deref(), Some(t(TextKey::HistoryTitle)));
    assert_eq!(element(&rt, "history-close").role, "button");
    assert_eq!(
        element(&rt, "history-close").label.as_deref(),
        Some(t(TextKey::Close))
    );
    assert_eq!(element(&rt, "history-refresh").role, "button");
    assert!(rt.find("history-empty-state").is_some());
    assert_eq!(
        element(&rt, "history-empty").text.as_deref(),
        Some(t(TextKey::HistoryEmpty))
    );

    press_escape(&mut rt);
    assert!(rt.state.history_browser.is_none(), "Escape closes history");
    assert!(rt.find("history-panel").is_none());
    assert_eq!(rt.state.topmost_layer(), None);
    assert!(
        rt.state.editor.focused,
        "closing history returns focus to the editor"
    );

    rt.update(|s, _| s.open_note_menu(alpha, 160.0, 160.0));
    frames(&mut rt, 2);
    assert!(
        rt.find("menu-history").is_some(),
        "the note menu offers history"
    );
    click(&mut rt, "menu-history");
    assert!(rt.state.history_browser.is_some());
    assert!(rt.state.menu.is_none());
    click(&mut rt, "history-close");
    assert!(rt.state.history_browser.is_none());
}

#[cfg(feature = "native")]
#[test]
fn restore_writes_the_older_bytes_refreshes_index_and_records_current_preimage() {
    let tmp = TempVault::new(&[
        ("Alpha.md", "# Alpha\n\nSee [[Beta]].\n"),
        ("Beta.md", "# Beta\n"),
    ]);
    let mut rt = runtime(&tmp);
    let alpha = rt.state.vault.resolve("Alpha").expect("Alpha");
    let beta = rt.state.vault.resolve("Beta").expect("Beta");
    rt.state.open_note(alpha);
    frames(&mut rt, 2);

    let v1 = "# Alpha\n\nSee [[Beta]].\n";
    let v2 = "# Alpha\n\nmiddle, no link\n";
    let v3 = "# Alpha\n\ncurrent, no link\n";
    rt.state.editor.replace_text(v2);
    assert!(rt.state.save_now());
    rt.state.editor.replace_text(v3);
    assert!(rt.state.save_now());
    let before = rt.state.history_versions("Alpha.md");
    assert_eq!(before.len(), 2);

    rt.update(|s, _| s.open_history());
    frames(&mut rt, 4);
    let modal = rt.state.history_browser.as_ref().expect("history modal");
    assert_eq!(modal.rel, "Alpha.md");
    assert_eq!(modal.versions, before, "listed newest first");
    assert!(rt.find("history-entry-0-meta").is_some());
    assert!(rt.find("history-entry-1-meta").is_some());
    assert_eq!(element(&rt, "history-restore-1").role, "button");

    click(&mut rt, "history-restore-1");
    assert_eq!(
        fs::read_to_string(tmp.path().join("Alpha.md")).expect("disk"),
        v1,
        "the older version is written verbatim"
    );
    assert_eq!(rt.state.editor.text, v1);
    assert_eq!(rt.state.saved, v1);
    assert!(!rt.state.dirty());
    assert_eq!(
        rt.state.notice.as_deref(),
        Some(t(TextKey::HistoryRestored))
    );
    assert!(rt.state.error.is_none(), "{:?}", rt.state.error);
    let alpha_now = rt.state.vault.resolve("Alpha").expect("Alpha after reload");
    assert!(
        rt.state.vault.notes[alpha_now].links.contains(&beta),
        "the restored note's links are reindexed"
    );
    assert_eq!(
        rt.state.selected_path.as_ref().map(|p| p.to_path_buf()),
        Some(tmp.path().join("Alpha.md")),
        "the selection is rebound after reload"
    );

    let after = rt.state.history_versions("Alpha.md");
    assert_eq!(after.len(), 3, "restore snapshots the overwritten bytes");
    assert_eq!(
        rt.state
            .history_version_bytes("Alpha.md", &after[0])
            .as_deref(),
        Some(v3.as_bytes()),
        "the current bytes were recorded before the restore overwrote them"
    );
    assert_eq!(
        rt.state.history_browser.as_ref().expect("modal").versions,
        after,
        "the modal refreshes its list after restore"
    );

    // Restoring the new newest entry undoes the restore.
    click(&mut rt, "history-restore-0");
    assert_eq!(
        fs::read_to_string(tmp.path().join("Alpha.md")).expect("disk"),
        v3
    );
    assert_eq!(rt.state.editor.text, v3);
}

#[cfg(feature = "native")]
#[test]
fn restore_refuses_dirty_conflict_and_running_sync_without_writing() {
    let tmp = TempVault::new(&[("Alpha.md", "old\n")]);
    let mut s = state_with_home(&tmp, unique_dir("state"));
    let id = s.vault.resolve("Alpha").expect("Alpha");
    s.open_note(id);
    s.editor.replace_text("current\n");
    assert!(s.save_now());
    s.open_history();
    assert!(s.history_browser.is_some());
    let before = s.history_versions("Alpha.md");

    // A pending conflict also leaves the buffer dirty: restore refuses and
    // keeps both the conflict and the external bytes intact.
    let path = tmp.path().join("Alpha.md");
    fs::write(&path, "theirs\n").expect("external write");
    s.editor.replace_text("mine\n");
    assert!(s.save_now());
    assert!(s.conflict.is_some());
    assert!(!s.restore_history_version(0));
    assert_eq!(fs::read_to_string(&path).unwrap(), "theirs\n");
    assert_eq!(
        s.error.as_deref(),
        Some(t(TextKey::ErrorSaveNoteBeforeHistoryRestore))
    );
    assert!(s.conflict.is_some());
    assert_eq!(s.history_versions("Alpha.md"), before);

    // A running sync batch refuses before any preimage or write.
    let tmp2 = TempVault::new(&[("Alpha.md", "old\n")]);
    let mut s = state_with_home(&tmp2, unique_dir("state"));
    let id = s.vault.resolve("Alpha").expect("Alpha");
    s.open_note(id);
    s.editor.replace_text("current\n");
    assert!(s.save_now());
    s.open_history();
    let before = s.history_versions("Alpha.md");
    s.web_sync.phase = muninn_ui::web_sync::WebSyncPhase::Running;
    assert!(!s.restore_history_version(0));
    assert_eq!(s.error.as_deref(), Some(t(TextKey::SyncStatusWaitForRun)));
    assert_eq!(
        fs::read_to_string(tmp2.path().join("Alpha.md")).unwrap(),
        "current\n"
    );
    assert_eq!(s.history_versions("Alpha.md"), before);
    s.web_sync.phase = muninn_ui::web_sync::WebSyncPhase::Idle;
}

/// A store whose metadata changes on every call once armed, so a guarded
/// write for a nonselected note sees a concurrent external modification.
struct RacingMetaStore {
    inner: MemoryStore,
    armed: AtomicBool,
    calls: AtomicU64,
}

impl VaultStore for RacingMetaStore {
    fn root(&self) -> &Path {
        self.inner.root()
    }

    fn capabilities(&self) -> StoreCapabilities {
        self.inner.capabilities()
    }

    fn read_to_string(&self, path: &Path) -> io::Result<String> {
        self.inner.read_to_string(path)
    }

    fn read_bytes(&self, path: &Path) -> io::Result<Vec<u8>> {
        VaultStore::read_bytes(&self.inner, path)
    }

    fn write_atomic(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        self.inner.write_atomic(path, bytes)
    }

    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        self.inner.rename(from, to)
    }

    fn remove_file(&self, path: &Path) -> io::Result<()> {
        self.inner.remove_file(path)
    }

    fn create_dir(&self, path: &Path) -> io::Result<()> {
        self.inner.create_dir(path)
    }

    fn create_dir_all(&self, path: &Path) -> io::Result<()> {
        self.inner.create_dir_all(path)
    }

    fn remove_dir(&self, path: &Path) -> io::Result<()> {
        self.inner.remove_dir(path)
    }

    fn remove_dir_all(&self, path: &Path) -> io::Result<()> {
        self.inner.remove_dir_all(path)
    }

    fn read_dir(&self, path: &Path) -> io::Result<Vec<StoreEntry>> {
        self.inner.read_dir(path)
    }

    fn metadata(&self, path: &Path) -> io::Result<StoreMeta> {
        let mut meta = self.inner.metadata(path)?;
        if self.armed.load(Ordering::SeqCst) {
            let call = self.calls.fetch_add(1, Ordering::SeqCst) + 1;
            meta.modified = Some(UNIX_EPOCH + Duration::from_secs(call));
        }
        Ok(meta)
    }

    fn symlink_metadata(&self, path: &Path) -> io::Result<StoreMeta> {
        self.inner.symlink_metadata(path)
    }

    fn same_file(&self, a: &Path, b: &Path) -> bool {
        self.inner.same_file(a, b)
    }

    fn canonicalize(&self, path: &Path) -> io::Result<PathBuf> {
        self.inner.canonicalize(path)
    }
}

#[cfg(feature = "native")]
#[test]
fn restoring_a_nonselected_note_does_not_attach_its_conflict_to_the_editor() {
    let tmp = TempVault::new(&[("A.md", "# A\n"), ("B.md", "old B\n")]);
    let root = tmp.path().join("store-vault");
    fs::create_dir_all(&root).expect("store root");
    let racing = Arc::new(RacingMetaStore {
        inner: MemoryStore::new(&root),
        armed: AtomicBool::new(false),
        calls: AtomicU64::new(0),
    });
    racing.inner.put_file("A.md", b"# A\n");
    racing.inner.put_file("B.md", b"old B\n");
    let handle: Arc<dyn VaultStore> = racing.clone();
    let mut s = State::with_state_home(root.clone(), unique_dir("state"));
    s.install_store(handle).expect("store installs");

    let a = s.vault.resolve("A").expect("A");
    let b = s.vault.resolve("B").expect("B");
    s.open_note(b);
    s.editor.replace_text("new B\n");
    assert!(s.save_now(), "B has a history version");
    assert_eq!(s.history_versions("B.md").len(), 1);

    s.open_note(a);
    assert_eq!(s.selected, Some(a));
    s.open_history_for(b);
    assert_eq!(
        s.history_browser.as_ref().map(|modal| modal.rel.as_str()),
        Some("B.md")
    );

    racing.armed.store(true, Ordering::SeqCst);
    assert!(!s.restore_history_version(0), "the guarded write fails");
    assert_eq!(s.error.as_deref(), Some(t(TextKey::HistoryRestoreConflict)));
    assert!(
        s.conflict.is_none(),
        "B's restore failure must not attach a conflict to A's editor"
    );
    assert_eq!(s.selected, Some(a));
    assert_eq!(s.editor.text, "# A\n", "A's buffer is untouched");
    assert_eq!(
        racing.read_to_string(&root.join("B.md")).expect("B"),
        "new B\n",
        "B's file is untouched"
    );
    assert!(
        !s.resolve_conflict_keep_mine(),
        "there is no active conflict to resolve onto either note"
    );
}

#[cfg(feature = "native")]
#[test]
fn locked_notes_browse_envelopes_but_restore_is_refused_with_a_hint() {
    const PW: &str = "correct horse battery staple";
    const BODY: &str = "# Secret\n\nOLD SECRET BODY\n";
    const NEW_BODY: &str = "# Secret\n\nNEW SECRET BODY\n";
    let old_envelope = muninn_core::lock(BODY, PW, "Secret").expect("lock");
    let tmp = TempVault::new(&[("Secret.md", old_envelope.as_str())]);
    let mut s = state_with_home(&tmp, unique_dir("state"));
    let id = s.vault.resolve("Secret").expect("Secret");
    assert_eq!(s.unlock_note(id, PW).expect("unlock"), BODY);
    s.editor.replace_text(NEW_BODY);
    s.saved = BODY.to_owned();
    assert!(s.save_now());
    let current_disk = fs::read_to_string(tmp.path().join("Secret.md")).expect("new envelope");
    assert_ne!(current_disk, old_envelope);
    s.open_history();
    assert!(s.history_browser.is_some());
    let before = s.history_versions("Secret.md");
    assert_eq!(before.len(), 1);

    let mut rt = runtime_with_state(s, (1180.0, 780.0));
    frames(&mut rt, 4);
    assert!(rt.find("history-locked-hint").is_some());
    click(&mut rt, "history-restore-0");
    assert_eq!(
        rt.state.error.as_deref(),
        Some(t(TextKey::HistoryRestoreLocked))
    );
    assert!(rt.state.notice.is_none());
    assert_eq!(
        fs::read_to_string(tmp.path().join("Secret.md")).expect("disk"),
        current_disk,
        "the locked envelope is untouched"
    );
    assert_eq!(
        rt.state.history_versions("Secret.md"),
        before,
        "a refused locked restore records nothing"
    );
}

#[cfg(feature = "native")]
#[test]
fn history_phone_layout_scrolls_and_keeps_48dp_targets_at_200_percent_text() {
    let tmp = TempVault::new(&[("Alpha.md", "initial\n")]);
    let home = unique_dir("state");
    let mut s = state_with_home(&tmp, home);
    let id = s.vault.resolve("Alpha").expect("Alpha");
    s.open_note(id);
    for index in 0..10 {
        s.editor.replace_text(format!("version {index}\n"));
        assert!(s.save_now());
    }
    assert_eq!(s.history_versions("Alpha.md").len(), 10);
    s.open_history();
    let mut rt = runtime_with_state(s, (390.0, 780.0));
    rt.set_touch_controls(true);
    rt.set_system_text_scale(2.0);
    frames(&mut rt, 12);

    let panel = element(&rt, "history-panel").rect;
    assert!(
        panel[0] >= -1.0 && panel[0] + panel[2] <= 391.0,
        "{panel:?}"
    );
    assert!(
        panel[1] >= -1.0 && panel[1] + panel[3] <= 781.0,
        "{panel:?}"
    );
    for key in ["history-close", "history-refresh", "history-restore-0"] {
        let rect = element(&rt, key).rect;
        assert!(
            rect[2] >= 47.5 && rect[3] >= 47.5,
            "{key} must be a 48 dp touch target at 200% text: {rect:?}"
        );
    }
    for element in rt.elements() {
        if element.exiting {
            continue;
        }
        let key = element.key.as_deref().unwrap_or("");
        if key.starts_with("history-") {
            let right = element.rect[0] + element.rect[2];
            assert!(
                element.rect[0] >= -1.0 && right <= 391.0,
                "{key} overflows the phone at 200% text: {:?}",
                element.rect
            );
        }
    }
}

#[test]
fn history_copy_is_present_in_every_shipped_language() {
    let keys = [
        TextKey::HistoryTitle,
        TextKey::HistorySubtitle,
        TextKey::HistoryEmpty,
        TextKey::HistoryEmptyHint,
        TextKey::HistoryRefresh,
        TextKey::HistoryRestore,
        TextKey::HistoryLockedHint,
        TextKey::HistoryUnavailable,
        TextKey::HistoryNoNote,
        TextKey::HistoryRestoreLocked,
        TextKey::HistoryRestoreMissing,
        TextKey::HistoryRestoreInvalid,
        TextKey::HistoryRestoreConflict,
        TextKey::HistoryRestoreFailed,
        TextKey::HistoryRestored,
        TextKey::ErrorSaveNoteBeforeHistoryRestore,
        TextKey::MenuVersionHistory,
        TextKey::PaletteActionOpenHistory,
        TextKey::PaletteHintHistory,
        TextKey::PaletteKeywordsHistory,
    ];
    for &lang in Lang::SHIPPED {
        for key in keys {
            let text = t_in(lang, key);
            assert!(
                !text.trim().is_empty(),
                "{} has no text in {}",
                key.id(),
                lang.tag()
            );
            assert!(
                !text.contains('\u{2014}'),
                "{} in {} uses an em dash",
                key.id(),
                lang.tag()
            );
        }
    }
    assert_eq!(t(TextKey::HistoryTitle), "Version history");
    assert_eq!(t(TextKey::MenuVersionHistory), "Version history");
}

#[cfg(not(feature = "native"))]
#[test]
fn history_is_disabled_without_a_registered_state_home() {
    muninn_ui::state_home::clear();
    let tmp = TempVault::new(&[("Alpha.md", "# Alpha\n")]);
    let mut s = State::with_state_home(tmp.path().to_path_buf(), unique_dir("state"));
    assert!(!s.history_available());
    let id = s.vault.resolve("Alpha").expect("Alpha");
    s.open_note(id);
    s.editor.replace_text("changed\n");
    assert!(s.save_now(), "history being off never blocks a save");
    assert!(s.history_versions("Alpha.md").is_empty());
    s.open_history();
    assert!(s.history_browser.is_none());
    assert_eq!(s.error.as_deref(), Some(t(TextKey::HistoryUnavailable)));
}

#[cfg(feature = "native")]
#[test]
fn restoring_the_oldest_version_works_when_the_pre_save_flush_would_prune_it() {
    let tmp = TempVault::new(&[("Note.md", "v0\n")]);
    let mut s = state_with_home(&tmp, unique_dir("state-prune"));
    let id = s.vault.resolve("Note").expect("Note");
    s.open_note(id);
    for n in 1..=50 {
        s.editor.replace_text(format!("v{n}\n"));
        assert!(s.save_now(), "save {n}");
    }
    let versions = s.history_versions("Note.md");
    assert_eq!(versions.len(), 50);
    let oldest = versions.last().unwrap().clone();
    let oldest_bytes = s
        .history_version_bytes("Note.md", &oldest)
        .expect("oldest version present");
    s.editor.replace_text("unsaved before restore\n");
    s.open_history();
    assert!(s.history_open());
    let index = s
        .history_entries()
        .iter()
        .position(|version| version.key == oldest.key)
        .expect("oldest listed");
    assert!(
        s.restore_history_version(index),
        "restore uses captured bytes"
    );
    assert_eq!(s.editor.text.as_bytes(), oldest_bytes.as_slice());
}

#[cfg(feature = "native")]
#[test]
fn renaming_moving_and_folder_renaming_follow_history_and_lock_cleanup() {
    let tmp = TempVault::new(&[("Folder/Note.md", "v0\n")]);
    let mut s = state_with_home(&tmp, unique_dir("state-paths"));
    let id = s.vault.resolve("Folder/Note").expect("Note");
    s.open_note(id);
    s.editor.replace_text("v1\n");
    assert!(s.save_now());
    assert_eq!(s.history_versions("Folder/Note.md").len(), 1);

    s.begin_rename_note(id);
    s.rename_field.replace_text("Renamed");
    s.submit_rename_note();
    assert!(!s.history_versions("Folder/Renamed.md").is_empty());
    assert!(s.history_versions("Folder/Note.md").is_empty());
    assert!(
        s.history_versions("Folder/Renamed.md")
            .iter()
            .any(|v| s.history_version_bytes("Folder/Renamed.md", v).as_deref() == Some(b"v0\n"))
    );

    let renamed = s.vault.resolve("Folder/Renamed").expect("Renamed");
    s.begin_move_note(renamed);
    s.move_note_to(renamed, "");
    assert!(!s.history_versions("Renamed.md").is_empty());
    assert!(s.history_versions("Folder/Renamed.md").is_empty());

    let at_root = s.vault.resolve("Renamed").expect("Renamed at root");
    s.begin_move_note(at_root);
    s.move_note_to(at_root, "Folder");
    assert!(!s.history_versions("Folder/Renamed.md").is_empty());
    assert!(s.history_versions("Renamed.md").is_empty());

    s.begin_rename_folder("Folder");
    s.rename_folder_field.replace_text("Moved");
    s.submit_rename_folder();
    assert!(!s.history_versions("Moved/Renamed.md").is_empty());
    assert!(s.history_versions("Folder/Renamed.md").is_empty());
    assert!(
        s.history_versions("Moved/Renamed.md")
            .iter()
            .any(|v| s.history_version_bytes("Moved/Renamed.md", v).as_deref() == Some(b"v0\n"))
    );
}
