//! The Trash browser modal: open/close layers, list/restore/restore-all,
//! dirty/overwrite refusals, confirmed Empty trash, and phone touch layout.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use muninn_core::testing::TempVault;
use muninn_i18n::{Key as TextKey, t};
use muninn_ui::{
    ConflictReason, ConflictState, Layer, PaletteAction, PaletteItem, State, on_key, view,
};
use rune::{ElementInfo, Env, Key as RuneKey, KeyEvent, Mods, Runtime};

static NEXT: AtomicUsize = AtomicUsize::new(0);

fn unique_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "muninn-trash-browser-{tag}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("temp dir");
    muninn_core::testing::remove_on_thread_exit(&dir);
    dir
}

macro_rules! runtime_with_size {
    ($tmp:expr, $size:expr) => {{
        let home = unique_dir("state");
        let state = State::with_state_home($tmp.path().to_path_buf(), home);
        let mut rt = Runtime::new(state, view, $size, Env::new(true, 2.0));
        rt.on_key = Some(on_key);
        rt.frame(0.0);
        rt.frame(0.0);
        rt
    }};
}

macro_rules! runtime {
    ($tmp:expr) => {
        runtime_with_size!($tmp, (1180.0, 780.0))
    };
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

fn text_of(rt: &Runtime<State>, key: &str) -> String {
    element(rt, key)
        .text
        .unwrap_or_else(|| panic!("{key} has no text"))
}

fn press_escape(rt: &mut Runtime<State>) {
    rt.key(KeyEvent {
        key: RuneKey::Escape,
        mods: Mods {
            shift: false,
            ctrl: false,
            alt: false,
            cmd: false,
            logo: false,
        },
    });
    for _ in 0..4 {
        rt.frame(1.0 / 60.0);
    }
}

fn open_trash_from_palette(rt: &mut Runtime<State>) {
    rt.update(|s, tx| {
        s.open_palette();
        let index = s
            .palette_items()
            .iter()
            .position(|item| *item == PaletteItem::Action(PaletteAction::OpenTrash))
            .expect("Open trash is in the palette");
        s.palette_run_index(index, tx);
    });
    frames(rt, 4);
}

macro_rules! open_note {
    ($rt:expr, $title:expr) => {{
        let id = $rt.state.vault.resolve($title).expect($title);
        $rt.state.open_note(id);
        $rt.frame(1.0 / 60.0);
        $rt.frame(1.0 / 60.0);
    }};
}

fn put_trash(root: &std::path::Path, slot: &str, original: &str, bytes: &[u8]) {
    let path = root.join(".muninn-trash").join(slot).join(original);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("trash parent");
    }
    fs::write(path, bytes).expect("trash file");
}

#[test]
fn trash_opens_from_palette_and_help_and_escape_closes_the_layer() {
    let tmp = TempVault::new(&[("Alpha.md", "# Alpha\n"), ("Beta.md", "# Beta\n")]);
    // Tall enough that the Help trash card is on screen without scrolling.
    let mut rt = runtime_with_size!(&tmp, (1180.0, 4000.0));
    open_note!(&mut rt, "Alpha");
    assert!(rt.state.editor.focused);

    open_trash_from_palette(&mut rt);
    assert!(rt.state.trash_open);
    assert_eq!(rt.state.topmost_layer(), Some(Layer::Trash));
    let panel = element(&rt, "trash-panel");
    assert_eq!(panel.role, "dialog");
    assert_eq!(panel.label.as_deref(), Some(t(TextKey::TrashTitle)));
    assert_eq!(element(&rt, "trash-close").role, "button");
    assert_eq!(
        element(&rt, "trash-close").label.as_deref(),
        Some(t(TextKey::Close))
    );

    press_escape(&mut rt);
    assert!(!rt.state.trash_open, "Escape closes the Trash modal");
    assert!(rt.find("trash-panel").is_none());
    assert_eq!(rt.state.topmost_layer(), None);
    assert!(
        rt.state.editor.focused,
        "closing Trash returns focus to the editor"
    );

    // Help's trash card opens the same modal over the Help page; Escape
    // closes Trash first and leaves Help open.
    rt.update(|s, _| s.open_help());
    frames(&mut rt, 4);
    click(&mut rt, "help-open-trash");
    assert!(rt.state.trash_open);
    assert!(rt.state.help, "Help stays open underneath");
    assert_eq!(rt.state.topmost_layer(), Some(Layer::Trash));
    press_escape(&mut rt);
    assert!(!rt.state.trash_open);
    assert!(rt.state.help, "Escape returns to Help");
    assert!(
        element(&rt, "help-open-trash").focused,
        "focus returns to the Help trash action"
    );

    // The Close button dismisses too.
    click(&mut rt, "help-open-trash");
    assert!(rt.state.trash_open);
    click(&mut rt, "trash-close");
    assert!(!rt.state.trash_open);
    assert!(rt.state.help);
}

#[test]
fn trash_lists_entries_and_restore_reindexes_the_note() {
    let tmp = TempVault::new(&[("Beta.md", "# Beta\n")]);
    let original = "# Alpha\n\nSee [[Beta]].\n";
    put_trash(
        tmp.path(),
        "1700000000",
        "Projects/Alpha.md",
        original.as_bytes(),
    );
    let mut rt = runtime!(&tmp);
    rt.update(|s, _| s.open_trash());
    frames(&mut rt, 4);

    assert_eq!(rt.state.trash_entries.len(), 1);
    assert_eq!(rt.state.trash_entries[0].original, "Projects/Alpha.md");
    assert_eq!(rt.state.trash_entries[0].deleted_at, 1_700_000_000);
    assert!(rt.find("trash-panel").is_some());
    assert_eq!(text_of(&rt, "trash-entry-0-title"), "Alpha");
    assert_eq!(text_of(&rt, "trash-entry-0-path"), "Projects/Alpha.md");
    let meta = text_of(&rt, "trash-entry-0-meta");
    assert!(meta.contains(t(TextKey::TrashDeletedLabel)), "{meta}");
    assert!(meta.contains("2023-11-14"), "{meta}");
    assert!(meta.contains(&format!("{} B", original.len())), "{meta}");
    assert_eq!(
        element(&rt, "trash-restore-0").role,
        "button",
        "Restore is a real button"
    );

    click(&mut rt, "trash-restore-0");
    assert_eq!(
        fs::read_to_string(tmp.path().join("Projects/Alpha.md")).expect("restored file"),
        original
    );
    let alpha = rt.state.vault.resolve("Alpha").expect("reindexed Alpha");
    let beta = rt.state.vault.resolve("Beta").expect("Beta");
    assert!(
        rt.state.vault.notes[alpha].links.contains(&beta),
        "the restored note's links are reindexed"
    );
    assert_eq!(
        rt.state.notice.as_deref(),
        Some(t(TextKey::StatusTrashRestored))
    );
    assert!(rt.state.error.is_none(), "{:?}", rt.state.error);
    assert!(rt.state.trash_entries.is_empty());
    assert!(rt.find("trash-empty-state").is_some());
    assert!(
        rt.state
            .selected_path
            .as_ref()
            .is_some_and(|path| path.ends_with("Projects/Alpha.md")),
        "the restored note is selected"
    );
}

#[test]
fn restore_all_restores_every_entry() {
    let tmp = TempVault::new(&[("Keep.md", "# Keep\n")]);
    put_trash(tmp.path(), "1700000000", "One.md", b"one");
    put_trash(tmp.path(), "1700000001", "Nested/Two.md", b"two");
    let mut rt = runtime!(&tmp);
    rt.update(|s, _| s.open_trash());
    frames(&mut rt, 4);
    assert_eq!(rt.state.trash_entries.len(), 2);

    click(&mut rt, "trash-restore-all");
    assert_eq!(
        fs::read_to_string(tmp.path().join("One.md")).unwrap(),
        "one"
    );
    assert_eq!(
        fs::read_to_string(tmp.path().join("Nested/Two.md")).unwrap(),
        "two"
    );
    assert!(rt.state.vault.resolve("One").is_some());
    assert!(rt.state.vault.resolve("Two").is_some());
    assert!(rt.state.trash_entries.is_empty());
    assert_eq!(
        rt.state.notice.as_deref(),
        Some(t(TextKey::StatusTrashRestoredAll))
    );
    assert!(rt.state.error.is_none(), "{:?}", rt.state.error);
}

#[test]
fn restore_refuses_overwrite_and_conflicts_and_reports_status() {
    let tmp = TempVault::new(&[("Alpha.md", "recreated"), ("Beta.md", "# Beta\n")]);
    put_trash(tmp.path(), "1700000000", "Alpha.md", b"original");
    let mut rt = runtime!(&tmp);
    open_note!(&mut rt, "Alpha");
    rt.update(|s, _| s.open_trash());
    frames(&mut rt, 4);
    let rel = rt.state.trash_entries[0].rel.clone();

    click(&mut rt, "trash-restore-0");
    let error = rt.state.error.clone().expect("overwrite reports an error");
    assert!(error.contains("Alpha"), "{error}");
    assert!(error.to_lowercase().contains("already exists"), "{error}");
    assert_eq!(
        fs::read_to_string(tmp.path().join("Alpha.md")).unwrap(),
        "recreated",
        "the live note is never overwritten"
    );
    assert_eq!(rt.state.trash_entries.len(), 1, "the trash copy survives");
    assert!(rt.state.notice.is_none());

    fs::remove_file(tmp.path().join("Alpha.md")).unwrap();
    let selected = rt.state.selected.expect("a note is selected");
    rt.update(|s, _| {
        s.conflict = Some(ConflictState {
            note_id: selected,
            expected: None,
            observed: None,
            reason: ConflictReason::Modified,
        });
    });
    let mut restored = true;
    rt.update(|s, _| restored = s.restore_trash_entry(&rel));
    assert!(!restored, "a pending conflict refuses the restore");
    assert_eq!(
        rt.state.error.as_deref(),
        Some(t(TextKey::ErrorSaveNoteBeforeTrashRestore))
    );
    assert!(!tmp.path().join("Alpha.md").exists());
    assert_eq!(rt.state.trash_entries.len(), 1);

    rt.update(|s, _| s.conflict = None);
    frames(&mut rt, 2);
    click(&mut rt, "trash-restore-0");
    assert_eq!(
        fs::read_to_string(tmp.path().join("Alpha.md")).unwrap(),
        "original"
    );
    assert!(rt.state.trash_entries.is_empty());
    assert_eq!(
        rt.state.notice.as_deref(),
        Some(t(TextKey::StatusTrashRestored))
    );
    assert!(rt.state.error.is_none(), "{:?}", rt.state.error);
}

#[test]
fn restoring_a_locked_envelope_is_verbatim() {
    let envelope = "MUNINN-NOTE-LOCK v2\nopaque-ciphertext\nline2";
    let tmp = TempVault::new(&[("Keep.md", "# Keep\n")]);
    put_trash(tmp.path(), "1700000000", "Secret.md", envelope.as_bytes());
    let mut rt = runtime!(&tmp);
    rt.update(|s, _| s.open_trash());
    frames(&mut rt, 4);
    let rel = rt.state.trash_entries[0].rel.clone();
    let mut restored = false;
    rt.update(|s, _| restored = s.restore_trash_entry(&rel));
    assert!(restored);
    assert_eq!(
        fs::read_to_string(tmp.path().join("Secret.md")).unwrap(),
        envelope,
        "the locked envelope is moved back byte for byte"
    );
    let secret = rt.state.vault.resolve("Secret").expect("reindexed Secret");
    assert!(rt.state.vault.notes[secret].is_locked());
    assert!(rt.state.vault.notes[secret].readable_source().is_none());
}

#[test]
fn empty_trash_requires_confirmation_and_shows_the_empty_state() {
    let tmp = TempVault::new(&[("Alpha.md", "alpha"), ("Beta.md", "beta")]);
    let mut rt = runtime!(&tmp);
    let alpha = rt.state.vault.resolve("Alpha").expect("Alpha");
    rt.update(|s, _| {
        s.delete_note(alpha);
        s.confirm_delete();
    });
    frames(&mut rt, 4);
    rt.update(|s, _| s.open_trash());
    frames(&mut rt, 4);
    assert_eq!(rt.state.trash_entries.len(), 1);

    click(&mut rt, "trash-empty-action");
    let dialog = element(&rt, "trash-confirm");
    assert_eq!(dialog.role, "alertdialog");
    assert_eq!(dialog.label.as_deref(), Some(t(TextKey::TrashEmptyAction)));
    assert!(element(&rt, "trash-confirm-cancel").focused);
    assert_eq!(rt.state.trash_size().0, 1, "nothing deleted yet");

    press_escape(&mut rt);
    assert!(
        rt.elements()
            .iter()
            .all(|element| element.key.as_deref() != Some("trash-confirm") || element.exiting)
    );
    assert!(rt.state.trash_open, "Escape closes only the confirmation");
    assert_eq!(rt.state.trash_size().0, 1);

    click(&mut rt, "trash-empty-action");
    click(&mut rt, "trash-confirm-yes");
    assert_eq!(rt.state.trash_size(), (0, 0));
    assert!(rt.state.trash_entries.is_empty());
    assert!(rt.state.trash_open, "Trash stays open on its empty state");
    assert!(rt.find("trash-empty-state").is_some());
    assert_eq!(text_of(&rt, "trash-empty"), t(TextKey::TrashEmpty));
    assert_eq!(
        rt.state.notice.as_deref(),
        Some(t(TextKey::StatusTrashEmptied))
    );
}

#[test]
fn trash_phone_layout_scrolls_and_keeps_48dp_targets_at_200_percent_text() {
    let tmp = TempVault::new(&[("Keep.md", "# Keep\n")]);
    for i in 0..12 {
        let name = format!("A long deleted note title number {i}.md");
        put_trash(
            tmp.path(),
            &format!("17000000{:02}", i),
            &format!("Folder/{name}"),
            b"deleted body",
        );
    }
    let mut rt = runtime_with_size!(&tmp, (390.0, 780.0));
    rt.set_touch_controls(true);
    rt.set_system_text_scale(2.0);
    frames(&mut rt, 4);
    rt.update(|s, _| s.open_trash());
    frames(&mut rt, 12);

    let panel = element(&rt, "trash-panel").rect;
    assert!(
        panel[0] >= -1.0 && panel[0] + panel[2] <= 391.0,
        "{panel:?}"
    );
    assert!(
        panel[1] >= -1.0 && panel[1] + panel[3] <= 781.0,
        "{panel:?}"
    );
    for key in [
        "trash-close",
        "trash-restore-0",
        "trash-restore-all",
        "trash-empty-action",
    ] {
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
        if key.starts_with("trash-") {
            let right = element.rect[0] + element.rect[2];
            assert!(
                element.rect[0] >= -1.0 && right <= 391.0,
                "{key} overflows the phone at 200% text: {:?}",
                element.rect
            );
        }
    }
}
