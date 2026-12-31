//! Default note template: a new note starts with the configured Markdown, or
//! with the original heading-only body when no template is set.
//!
//! These drive the real Rune runtime headlessly, like `ui.rs`.

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

use muninn_core::testing::TempVault;
use muninn_core::{MemoryStore, VaultStore};
use muninn_ui::{PaletteAction, PaletteItem, Settings, State, on_key, poll, view};
use rune::{Env, Key, KeyEvent, Mods, Runtime};

fn runtime(tmp: &TempVault, note_template: &str) -> Runtime<State> {
    let settings = Settings {
        note_template: note_template.to_owned(),
        ..Settings::default()
    };
    let mut rt = Runtime::new(
        State::with_settings(
            tmp.path().to_path_buf(),
            muninn_core::testing::cleaned_up(tmp.path().with_extension("state")),
            tmp.path().with_extension("config"),
            settings,
        ),
        view,
        (1180.0, 780.0),
        Env::new(true, 2.0),
    );
    rt.poll = Some(poll);
    rt.on_key = Some(on_key);
    rt.frame(0.0);
    rt
}

fn command(c: char) -> KeyEvent {
    KeyEvent {
        key: Key::Command(c),
        mods: Mods {
            cmd: true,
            ..Mods::default()
        },
    }
}

fn create_note(rt: &mut Runtime<State>, name: &str) -> PathBuf {
    rt.key(command('n'));
    rt.frame(1.0 / 60.0);
    rt.state.new_note_field.replace_text(name);
    rt.state.submit_new_note();
    rt.frame(1.0 / 60.0);
    rt.state.selected_path.clone().expect("new note is open")
}

#[test]
fn a_new_note_starts_with_the_configured_template() {
    let tmp = TempVault::new(&[("Alpha.md", "# Alpha\n\nExisting.\n")]);
    let mut rt = runtime(&tmp, "---\ntags: []\n---");

    let path = create_note(&mut rt, "Templated");
    let body = fs::read_to_string(&path).expect("new note body");

    assert!(
        body.starts_with("---\ntags: []\n---\n"),
        "the template is prepended as-is, with one newline before the heading: {body:?}"
    );
    assert_eq!(body, "---\ntags: []\n---\n# Templated\n\n");
    assert!(
        rt.state
            .vault
            .notes
            .iter()
            .any(|note| note.rel == "Templated.md"),
        "the templated note is still indexed as a normal note"
    );
    assert!(
        rt.state.editor.text.starts_with("---\ntags: []\n---\n"),
        "the editor opens the same templated body: {:?}",
        rt.state.editor.text
    );
}

#[test]
fn an_empty_template_keeps_the_original_note_body() {
    let tmp = TempVault::new(&[("Alpha.md", "# Alpha\n\nExisting.\n")]);
    let mut rt = runtime(&tmp, "");

    let path = create_note(&mut rt, "Plain");
    let body = fs::read_to_string(&path).expect("new note body");

    assert_eq!(body, "# Plain\n\n", "empty means byte-identical behaviour");
    assert_eq!(rt.state.editor.text, body);
}

#[test]
fn template_variables_expand_and_unknown_variables_stay_literal() {
    let tmp = TempVault::new(&[("Alpha.md", "# Alpha\n")]);
    let state = State::with_state_home(
        tmp.path().to_path_buf(),
        muninn_core::testing::cleaned_up(tmp.path().with_extension("state")),
    );
    let expanded = state.expand_template_at(
        "# {{title}}\n\n{{date}} at {{time}}\n{{cursor}}Next {{unknown}} / {{title}}",
        "Plan",
        "2026-12-30",
        "09:05",
    );
    assert_eq!(
        expanded, "# Plan\n\n2026-12-30 at 09:05\nNext {{unknown}} / Plan",
        "known variables expand, {{cursor}} is removed and unknown ones stay literal"
    );
    // Every cursor marker disappears; the surrounding spaces stay literal.
    assert_eq!(
        state.expand_template_at("A {{cursor}}B {{cursor}}C", "T", "D", "T"),
        "A B C"
    );
}

#[test]
fn template_picker_lists_templates_and_supports_keyboard_and_pointer() {
    let tmp = TempVault::new(&[
        ("Alpha.md", "# Alpha\n"),
        ("Templates/Daily.md", "# {{title}}\n\nDaily body.\n"),
        (
            "Templates/Meeting.md",
            "# {{title}}\n\n{{cursor}}Body {{unknown}}\n",
        ),
    ]);
    let mut rt = runtime(&tmp, "");
    let alpha = rt.state.vault.resolve("Alpha").expect("Alpha");
    rt.update(|s, _| s.open_note(alpha));
    rt.frame(1.0 / 60.0);

    rt.update(|s, _| s.open_template_picker());
    rt.frame(1.0 / 60.0);
    assert_eq!(
        rt.state.palette_items(),
        vec![
            PaletteItem::Template("Templates/Daily.md".to_owned()),
            PaletteItem::Template("Templates/Meeting.md".to_owned()),
        ],
        "the picker lists templates sorted by path"
    );
    assert_eq!(rt.state.palette_selected(), 0);

    // Down/Up move the highlight; Escape closes the picker.
    rt.key(KeyEvent {
        key: Key::Down,
        mods: Mods::default(),
    });
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.palette_selected(), 1);
    rt.key(KeyEvent {
        key: Key::Up,
        mods: Mods::default(),
    });
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.palette_selected(), 0);
    rt.key(KeyEvent {
        key: Key::Escape,
        mods: Mods::default(),
    });
    rt.frame(1.0 / 60.0);
    assert!(
        !rt.state.palette_open(),
        "Escape closes the template picker"
    );

    // A pointer press on a row chooses that template.
    rt.update(|s, _| s.open_template_picker());
    rt.frame(1.0 / 60.0);
    let (x, y) = rt.find("palette-item-0").expect("first template row");
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(1.0 / 60.0);
    assert!(!rt.state.palette_open());
    assert!(
        rt.state.new_note_prompt.is_some(),
        "choosing a template opens the shared new-note title prompt"
    );
    assert!(rt.state.new_note_field.focused);
    rt.update(|s, _| s.cancel_new_note());

    // Down then Enter chooses the second template and creates through it.
    rt.update(|s, _| s.open_template_picker());
    rt.frame(1.0 / 60.0);
    rt.key(KeyEvent {
        key: Key::Down,
        mods: Mods::default(),
    });
    rt.frame(1.0 / 60.0);
    rt.key(KeyEvent {
        key: Key::Enter,
        mods: Mods::default(),
    });
    rt.frame(1.0 / 60.0);
    assert!(rt.state.new_note_prompt.is_some());
    rt.state.new_note_field.replace_text("Standup");
    rt.state.submit_new_note();
    rt.frame(1.0 / 60.0);

    let path = tmp.path().join("Standup.md");
    let body = fs::read_to_string(&path).expect("note created from template");
    assert_eq!(body, "# Standup\n\nBody {{unknown}}\n");
    assert_eq!(rt.state.editor.text, body);
    let caret = body.find("Body").expect("caret marker target");
    assert_eq!(
        (rt.state.editor.anchor, rt.state.editor.focus),
        (caret, caret)
    );
}

#[test]
fn template_creation_uses_the_vault_store_and_missing_template_folder_is_tolerated() {
    // Missing template folder: the picker is empty and choosing a missing
    // template reports an error instead of panicking or creating a note.
    let empty_tmp = TempVault::new(&[("Alpha.md", "# Alpha\n")]);
    let mut empty_state = State::with_state_home(
        empty_tmp.path().to_path_buf(),
        muninn_core::testing::cleaned_up(empty_tmp.path().with_extension("state")),
    );
    assert!(
        empty_state.template_notes().is_empty(),
        "a missing template folder is simply empty"
    );
    empty_state.begin_new_note_from_template("Templates/Missing.md");
    empty_state.new_note_field.replace_text("Nope");
    empty_state.submit_new_note();
    assert!(empty_state.error.is_some());
    assert!(
        !empty_tmp.path().join("Nope.md").exists(),
        "no note is created when the selected template is gone"
    );

    // Store-backed vault: the template note is read and the new note is created
    // atomically through the same MemoryStore, not the local filesystem.
    let tmp = TempVault::new(&[]);
    let root = tmp.path().to_path_buf();
    let store = Arc::new(MemoryStore::new(&root));
    store.put_file("Alpha.md", b"# Alpha\n");
    store.put_file(
        "Templates/Meeting.md",
        b"# {{title}}\n\n{{cursor}}Body {{unknown}}\n",
    );
    let handle: Arc<dyn VaultStore> = store.clone();
    let mut state = State::with_state_home(
        root.clone(),
        muninn_core::testing::cleaned_up(root.with_extension("store-state")),
    );
    state.install_store(handle).expect("store installs");
    let alpha = state.vault.resolve("Alpha").expect("Alpha");
    state.open_note(alpha);
    state.begin_new_note_from_template("Templates/Meeting.md");
    state.new_note_field.replace_text("Standup");
    state.submit_new_note();
    assert_eq!(state.error, None);
    assert_eq!(
        store
            .read_to_string(&root.join("Standup.md"))
            .expect("note in the store"),
        "# Standup\n\nBody {{unknown}}\n"
    );
    assert_eq!(state.editor.text, "# Standup\n\nBody {{unknown}}\n");
    let caret = state.editor.text.find("Body").expect("caret marker target");
    assert_eq!((state.editor.anchor, state.editor.focus), (caret, caret));
    let items = {
        state.open_palette();
        state.palette_items()
    };
    assert!(
        items.contains(&PaletteItem::Action(PaletteAction::NewFromTemplate)),
        "the palette always offers New from template"
    );
}
