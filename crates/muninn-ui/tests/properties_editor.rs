//! Flat Properties editor: open/close, add/edit/remove, byte preservation,
//! dirty buffers, refusal paths and catalogued copy.

use std::fs;

use muninn_core::testing::TempVault;
use muninn_i18n::{Key, Lang, t, t_in};
use muninn_ui::{
    LanguageChoice, Mode, PaletteAction, PaletteItem, Settings, State, on_key, poll, view,
};
use rune::{ElementInfo, Env, Key as RuneKey, KeyEvent, Mods, Runtime, Tx};

const NOTE: &str = "\
---
# a comment
title: Old # keep
status: draft
custom: kept
---
# Heading

Body.
";

fn runtime(tmp: &TempVault, stem: &str, mode: Mode) -> Runtime<State> {
    let mut settings = Settings::load_from(&muninn_core::testing::cleaned_up(
        tmp.path().with_extension("settings"),
    ));
    settings.last_vault = Some(tmp.path().to_path_buf());
    settings.ui_language = LanguageChoice::Language(Lang::EnUs);
    let state = State::with_settings(
        tmp.path().to_path_buf(),
        muninn_core::testing::cleaned_up(tmp.path().with_extension("state")),
        muninn_core::testing::cleaned_up(tmp.path().with_extension("settings")),
        settings,
    );
    let mut rt = Runtime::new(state, view, (1180.0, 900.0), Env::new(true, 2.0));
    rt.poll = Some(poll);
    rt.on_key = Some(on_key);
    rt.frame(0.0);
    let id = rt.state.vault.resolve(stem).expect("note is indexed");
    rt.update(|s, _| {
        s.open_note(id);
        s.set_mode(mode);
    });
    rt.frame(0.0);
    rt
}

fn frame(rt: &mut Runtime<State>) {
    rt.frame(1.0 / 60.0);
}

fn element(rt: &Runtime<State>, key: &str) -> ElementInfo {
    rt.elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("missing element {key}"))
}

fn click(rt: &mut Runtime<State>, key: &str) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing {key}"));
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    frame(rt);
}

fn key(key: RuneKey) -> KeyEvent {
    KeyEvent {
        key,
        mods: Mods::default(),
    }
}

#[test]
fn edit_button_opens_accessible_modal_and_escape_returns_focus() {
    let tmp = TempVault::new(&[("Note.md", NOTE)]);
    let mut rt = runtime(&tmp, "Note", Mode::Preview);
    assert!(rt.find("properties-edit-button").is_some());
    click(&mut rt, "properties-edit-button");
    frame(&mut rt);
    assert!(rt.state.properties_edit_open());
    assert!(rt.state.is_typing());
    let dialog = element(&rt, "properties-editor");
    assert_eq!(dialog.role, "dialog");
    assert_eq!(dialog.label.as_deref(), Some(t(Key::PropertiesTitle)));
    assert!(rt.find("properties-key-0").is_some());
    assert!(rt.find("properties-value-0").is_some());
    assert!(rt.find("properties-add").is_some());
    assert!(rt.find("properties-save").is_some());

    rt.key(key(RuneKey::Escape));
    frame(&mut rt);
    frame(&mut rt);
    assert!(!rt.state.properties_edit_open());
    assert!(rt.find("properties-editor").is_none());
    assert!(
        element(&rt, "properties-edit-button").focused,
        "Escape returns focus to the Read Properties Edit button"
    );
}

#[test]
fn palette_action_opens_editor_only_for_unlocked_notes_in_note_modes() {
    let tmp = TempVault::new(&[("Note.md", NOTE)]);
    let mut rt = runtime(&tmp, "Note", Mode::Preview);
    rt.state.open_palette();
    let items = rt.state.palette_items();
    assert!(
        items.contains(&PaletteItem::Action(PaletteAction::EditProperties)),
        "EditProperties is offered for a readable plain note in Read: {items:?}"
    );
    let index = items
        .iter()
        .position(|item| *item == PaletteItem::Action(PaletteAction::EditProperties))
        .expect("action row");
    let mut tx = Tx::default();
    rt.state.palette_run_index(index, &mut tx);
    assert!(rt.state.properties_edit_open());
    assert!(!rt.state.palette_open());

    rt.state.cancel_properties_edit();
    rt.state.set_mode(Mode::Graph);
    rt.state.open_palette();
    assert!(
        !rt.state
            .palette_items()
            .contains(&PaletteItem::Action(PaletteAction::EditProperties)),
        "Graph is not a note-edit mode"
    );
}

#[test]
fn edit_add_remove_round_trip_preserves_comments_and_updates_editor_and_index() {
    let tmp = TempVault::new(&[("Note.md", NOTE)]);
    let mut rt = runtime(&tmp, "Note", Mode::Preview);
    let id = rt.state.vault.resolve("Note").expect("Note");
    click(&mut rt, "properties-edit-button");
    frame(&mut rt);
    rt.update(|s, _| {
        assert_eq!(s.property_row_count(), 3);
        assert!(s.set_property_row(0, "title", "New"));
        assert!(s.set_property_row(1, "status", "done"));
        assert!(s.remove_property_row(2));
        assert!(s.add_property_row_with("owner", "me"));
        assert!(s.submit_properties_edit());
    });
    frame(&mut rt);

    let expected = "\
---
# a comment
title: New # keep
status: done
owner: me
---
# Heading

Body.
";
    assert_eq!(
        fs::read_to_string(tmp.path().join("Note.md")).expect("read note"),
        expected
    );
    assert_eq!(rt.state.editor.text, expected);
    assert_eq!(rt.state.saved, expected);
    assert!(!rt.state.dirty(), "the saved buffer is clean");
    assert_eq!(rt.state.vault.notes[id].source, expected);
    assert!(rt.state.expected_disk.is_some());
    assert!(!rt.state.properties_edit_open());

    // Read Properties redraws from the updated buffer.
    let rows: Vec<_> = rt.elements().into_iter().filter(|e| !e.exiting).collect();
    let count = rows
        .iter()
        .find(|e| e.key.as_deref() == Some("properties-count"))
        .and_then(|e| e.text.as_deref());
    assert_eq!(count, Some("3"));
    let first = rows
        .iter()
        .find(|e| e.key.as_deref() == Some("property-text-0-0"))
        .and_then(|e| e.text.as_deref());
    assert_eq!(first, Some("New"));
    let keys: Vec<String> = (0..3)
        .filter_map(|index| {
            rows.iter()
                .find(|e| e.key.as_deref() == Some(&format!("property-key-{index}")))
                .and_then(|e| e.text.clone())
        })
        .collect();
    assert_eq!(keys, ["title:", "status:", "owner:"]);
}

#[test]
fn renaming_a_key_uses_set_new_then_remove_old() {
    let source = "---\nold: value\nkeep: yes\n---\nBody\n";
    let tmp = TempVault::new(&[("Note.md", source)]);
    let mut state = State::with_state_home(
        tmp.path().to_path_buf(),
        muninn_core::testing::cleaned_up(tmp.path().with_extension("state")),
    );
    let id = state.vault.resolve("Note").expect("Note");
    state.open_note(id);
    assert!(state.open_properties_edit());
    assert!(state.set_property_row(0, "new", "value"));
    assert!(state.submit_properties_edit());
    let expected = "---\nkeep: yes\nnew: value\n---\nBody\n";
    assert_eq!(
        fs::read_to_string(tmp.path().join("Note.md")).expect("read note"),
        expected
    );
    assert!(!state.editor.text.contains("old:"));
    assert!(state.editor.text.contains("new: value"));
}

#[test]
fn dirty_editor_text_is_edited_then_saved_once_without_overwriting() {
    let tmp = TempVault::new(&[("Note.md", "---\ntitle: Old\n---\n# Body\n")]);
    let mut state = State::with_state_home(
        tmp.path().to_path_buf(),
        muninn_core::testing::cleaned_up(tmp.path().with_extension("state")),
    );
    let id = state.vault.resolve("Note").expect("Note");
    state.open_note(id);
    state
        .editor
        .replace_text("---\ntitle: Old\n---\n# Body\n\nUnsaved body edit.\n");
    assert!(state.dirty(), "the editor buffer is dirty");
    assert!(state.open_properties_edit());
    assert!(state.set_property_row(0, "title", "New"));
    assert!(state.submit_properties_edit());
    let expected = "---\ntitle: New\n---\n# Body\n\nUnsaved body edit.\n";
    assert_eq!(
        fs::read_to_string(tmp.path().join("Note.md")).expect("read note"),
        expected,
        "properties edit and dirty body draft are saved together once"
    );
    assert_eq!(state.editor.text, expected);
    assert!(!state.dirty());
    assert_eq!(state.vault.notes[id].source, expected);
}

#[test]
fn unsupported_shapes_are_read_only_and_invalid_duplicate_nested_edits_refuse_without_writing() {
    let source = "\
---
title: one
title: two
outer:
  inner: value
block: |
  text
meta: {a: 1}
flat: ok
---
Body.
";
    let tmp = TempVault::new(&[("Note.md", source)]);
    let mut rt = runtime(&tmp, "Note", Mode::Preview);
    click(&mut rt, "properties-edit-button");
    frame(&mut rt);
    assert_eq!(rt.state.property_row_count(), 6);
    for index in 0..5 {
        assert!(
            rt.state.property_row_is_read_only(index),
            "row {index} is an unsupported/duplicate shape"
        );
    }
    assert!(!rt.state.property_row_is_read_only(5));
    assert!(
        rt.state
            .property_row_raw(2)
            .is_some_and(|raw| raw.contains("inner: value")),
        "the nested block is shown read-only with its original lines"
    );
    assert!(rt.find("properties-unsupported-status").is_some());
    assert_eq!(
        element(&rt, "properties-unsupported-status")
            .text
            .as_deref(),
        Some(t(Key::PropertiesUnsupportedReadOnly))
    );
    assert!(
        !rt.state.set_property_row(0, "title", "changed"),
        "read-only rows refuse edits"
    );

    // Invalid key.
    rt.update(|s, _| {
        assert!(s.add_property_row_with("bad key", "x"));
        assert!(!s.submit_properties_edit());
        assert_eq!(
            s.properties_edit_error(),
            Some(Key::PropertiesErrorInvalidKey)
        );
    });
    assert_eq!(
        fs::read_to_string(tmp.path().join("Note.md")).expect("read note"),
        source
    );
    assert!(rt.state.properties_edit_open());

    // Duplicate key against an existing top-level key.
    let invalid_index = rt.state.property_row_count() - 1;
    rt.update(|s, _| {
        assert!(s.set_property_row(invalid_index, "flat", "x"));
        assert!(!s.submit_properties_edit());
        assert_eq!(
            s.properties_edit_error(),
            Some(Key::PropertiesErrorDuplicateKey)
        );
    });
    assert_eq!(
        fs::read_to_string(tmp.path().join("Note.md")).expect("read note"),
        source
    );

    // Nested key name is refused by the core shape check.
    rt.update(|s, tx| {
        assert!(s.set_property_row(invalid_index, "inner", "x"));
        assert!(!s.submit_properties_edit());
        assert_eq!(
            s.properties_edit_error(),
            Some(Key::PropertiesErrorUnsupportedShape)
        );
        assert_eq!(s.editor.text, source, "the editor buffer stays untouched");
        tx.instant();
    });
    frame(&mut rt);
    frame(&mut rt);
    assert_eq!(
        element(&rt, "properties-edit-error").text.as_deref(),
        Some(t(Key::PropertiesErrorUnsupportedShape))
    );
}

#[test]
fn conflict_and_running_sync_refuse_and_leave_the_file_alone() {
    let tmp = TempVault::new(&[("Note.md", NOTE)]);
    let mut state = State::with_state_home(
        tmp.path().to_path_buf(),
        muninn_core::testing::cleaned_up(tmp.path().with_extension("state")),
    );
    let id = state.vault.resolve("Note").expect("Note");
    state.open_note(id);
    assert!(state.open_properties_edit());
    assert!(state.set_property_row(0, "title", "Mine"));
    let external = "---\ntitle: External\n---\nChanged outside.\n";
    fs::write(tmp.path().join("Note.md"), external).expect("external write");
    assert!(!state.submit_properties_edit());
    assert_eq!(
        state.properties_edit_error(),
        Some(Key::PropertiesErrorConflict)
    );
    assert!(state.conflict.is_some());
    assert_eq!(
        fs::read_to_string(tmp.path().join("Note.md")).expect("read"),
        external
    );
    assert!(state.properties_edit_open());
    state.cancel_properties_edit();

    let tmp = TempVault::new(&[("Note.md", NOTE)]);
    let mut state = State::with_state_home(
        tmp.path().to_path_buf(),
        muninn_core::testing::cleaned_up(tmp.path().with_extension("state")),
    );
    let id = state.vault.resolve("Note").expect("Note");
    state.open_note(id);
    assert!(state.open_properties_edit());
    assert!(state.set_property_row(0, "title", "New"));
    state.web_sync.phase = muninn_ui::web_sync::WebSyncPhase::Running;
    assert!(!state.submit_properties_edit());
    assert_eq!(
        state.properties_edit_error(),
        Some(Key::PropertiesErrorSync)
    );
    assert_eq!(
        fs::read_to_string(tmp.path().join("Note.md")).expect("read"),
        NOTE
    );
    assert_eq!(state.editor.text, NOTE);
}

#[test]
fn locked_notes_refuse_property_editing_and_palette_offer() {
    let body = "---\ntitle: Secret\n---\nHidden.\n";
    let secret = muninn_core::lock(body, "pw", "Secret").expect("lock");
    let tmp = TempVault::new(&[("Secret.md", secret.as_str()), ("Plain.md", NOTE)]);
    let mut state = State::with_state_home(
        tmp.path().to_path_buf(),
        muninn_core::testing::cleaned_up(tmp.path().with_extension("state")),
    );
    let secret_id = state.vault.resolve("Secret").expect("Secret");
    state.load_note(secret_id, false);
    state.open_palette();
    assert!(
        !state
            .palette_items()
            .contains(&PaletteItem::Action(PaletteAction::EditProperties)),
        "a locked note never offers EditProperties"
    );
    state.close_palette();
    assert!(!state.open_properties_edit());
    assert_eq!(state.error.as_deref(), Some(t(Key::PropertiesErrorLocked)));
    assert!(!state.properties_edit_open());

    // Even after an unlock session makes the plaintext readable, property
    // editing still refuses because re-sealing needs the dedicated lock flow.
    assert!(state.unlock_note(secret_id, "pw").is_ok());
    state.load_note(secret_id, false);
    assert!(state.vault.notes[secret_id].readable_source().is_some());
    assert!(!state.open_properties_edit());
    assert_eq!(state.properties_edit_error(), None);
    assert_eq!(state.error.as_deref(), Some(t(Key::PropertiesErrorLocked)));
}

#[test]
fn properties_modal_copy_is_present_in_every_shipped_language() {
    let keys = [
        Key::PropertiesEditButton,
        Key::PropertiesTitle,
        Key::PropertiesKey,
        Key::PropertiesValue,
        Key::PropertiesRemove,
        Key::PropertiesRestore,
        Key::PropertiesRemoved,
        Key::PropertiesAdd,
        Key::PropertiesEmpty,
        Key::PropertiesUnsupportedReadOnly,
        Key::PropertiesErrorNoNote,
        Key::PropertiesErrorLocked,
        Key::PropertiesErrorInvalidKey,
        Key::PropertiesErrorDuplicateKey,
        Key::PropertiesErrorUnsupportedShape,
        Key::PropertiesErrorConflict,
        Key::PropertiesErrorSync,
        Key::PropertiesErrorSaveFailed,
        Key::PaletteActionEditProperties,
        Key::PaletteHintEditProperties,
        Key::PaletteKeywordsEditProperties,
        Key::PreviewOutline,
        Key::PreviewOutlineToggle,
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
        }
    }
    assert_eq!(t_in(Lang::EnUs, Key::PropertiesTitle), "Edit properties");
}

#[test]
fn flow_list_rows_stay_read_only_instead_of_converting_on_rename() {
    let source = "---\nold: [a, b]\n---\nBody\n";
    let tmp = TempVault::new(&[("Note.md", source)]);
    let mut state = State::with_state_home(
        tmp.path().to_path_buf(),
        muninn_core::testing::cleaned_up(tmp.path().with_extension("state")),
    );
    let id = state.vault.resolve("Note").unwrap();
    state.open_note(id);
    assert!(state.open_properties_edit());
    assert!(state.property_row_is_read_only(0));
    assert!(!state.set_property_row(0, "new", "a, b"));
    assert!(state.submit_properties_edit());
    assert_eq!(
        std::fs::read_to_string(tmp.path().join("Note.md")).unwrap(),
        source
    );
}

#[test]
fn properties_footer_fits_a_phone_at_200_percent_text_in_german() {
    let tmp = TempVault::new(&[("Note.md", NOTE)]);
    let mut settings = Settings::load_from(&tmp.path().with_extension("settings"));
    settings.last_vault = Some(tmp.path().to_path_buf());
    settings.ui_language = LanguageChoice::Language(Lang::De);
    let state = State::with_settings(
        tmp.path().to_path_buf(),
        muninn_core::testing::cleaned_up(tmp.path().with_extension("state")),
        muninn_core::testing::cleaned_up(tmp.path().with_extension("settings")),
        settings,
    );
    let mut rt = Runtime::new(state, view, (390.0, 844.0), Env::new(true, 2.0));
    rt.poll = Some(poll);
    rt.on_key = Some(on_key);
    rt.set_system_text_scale(2.0);
    rt.frame(0.0);
    assert!(
        (rt.state.system_text_scale.get() - 2.0).abs() < 1e-6,
        "the layout runs at 200% system text scale"
    );
    let id = rt.state.vault.resolve("Note").unwrap();
    rt.update(|s, _| {
        s.open_note(id);
        s.set_mode(Mode::Preview);
    });
    rt.frame(0.0);
    rt.frame(0.0);
    click(&mut rt, "properties-edit-button");
    frame(&mut rt);
    for key in ["properties-add", "properties-cancel", "properties-save"] {
        let rect = rt
            .presented(key)
            .unwrap_or_else(|| panic!("missing {key}"))
            .0;
        assert!(rect[0] >= 0.0, "{key} starts off screen: {rect:?}");
        assert!(
            rect[0] + rect[2] <= 390.5,
            "{key} overflows right: {rect:?}"
        );
        assert!(rect[1] >= 0.0, "{key} above viewport: {rect:?}");
        assert!(rect[1] + rect[3] <= 844.0, "{key} below viewport: {rect:?}");
    }
}
