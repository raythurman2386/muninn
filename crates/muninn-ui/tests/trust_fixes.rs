//! Low-risk trust fixes from the UX/extensibility audit:
//! platform-correct chord copy, keyboard/AT inline confirmations, the Empty
//! trash confirmation, and the Settings vault backup actions on hosts that
//! register export/import hooks.

use std::sync::atomic::{AtomicUsize, Ordering};

use muninn_core::testing::TempVault;
use muninn_i18n::{Key as TextKey, t};
use muninn_ui::vault_transfer::{self, VaultTransferHooks};
use muninn_ui::{SettingsTab, State, on_key, poll, view};
use rune::{ElementInfo, Env, Key as RuneKey, KeyEvent, Mods, Runtime, Tx};

static EXPORTS: AtomicUsize = AtomicUsize::new(0);
static IMPORTS: AtomicUsize = AtomicUsize::new(0);

fn export_hook(_tx: &mut Tx) {
    EXPORTS.fetch_add(1, Ordering::SeqCst);
}

fn import_hook(_state: &mut State, _tx: &mut Tx) {
    IMPORTS.fetch_add(1, Ordering::SeqCst);
}

fn runtime_with_size(tmp: &TempVault, size: (f32, f32)) -> Runtime<State> {
    let mut rt = Runtime::new(
        State::with_state_home(
            tmp.path().to_path_buf(),
            muninn_core::testing::cleaned_up(tmp.path().with_extension("state")),
        ),
        view,
        size,
        Env::new(true, 2.0),
    );
    rt.poll = Some(poll);
    rt.on_key = Some(on_key);
    rt.frame(0.0);
    rt
}

fn runtime(tmp: &TempVault) -> Runtime<State> {
    runtime_with_size(tmp, (1180.0, 780.0))
}

fn frames(rt: &mut Runtime<State>, count: usize) {
    for _ in 0..count {
        rt.frame(1.0 / 60.0);
    }
}

fn key_event(key: RuneKey) -> KeyEvent {
    KeyEvent {
        key,
        mods: Mods::default(),
    }
}

fn press(rt: &mut Runtime<State>, key: RuneKey) {
    rt.key(key_event(key));
    frames(rt, 4);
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

fn drawn_copy(rt: &Runtime<State>) -> Vec<String> {
    let mut out = Vec::new();
    for element in rt.elements() {
        if element.exiting {
            continue;
        }
        for words in [element.text, element.label, element.help]
            .into_iter()
            .flatten()
        {
            out.push(words);
        }
    }
    out
}

#[test]
fn platform_chords_render_ctrl_off_macos() {
    let tmp = TempVault::new(&[("Alpha.md", "# Alpha\n")]);
    let mut rt = runtime(&tmp);

    let expected_sidebar = if cfg!(target_os = "macos") {
        "⌘K"
    } else {
        "Ctrl+K"
    };
    assert!(
        rt.elements()
            .iter()
            .filter_map(|element| element.text.as_deref())
            .any(|text| text == expected_sidebar),
        "the sidebar footer uses the platform search chord"
    );

    if cfg!(target_os = "macos") {
        return;
    }

    for words in drawn_copy(&rt) {
        assert!(
            !words.contains('⌘'),
            "the shell draws a hardcoded ⌘ off macOS: {words:?}"
        );
    }

    rt.update(|s, _| s.open_help());
    frames(&mut rt, 6);
    assert!(
        rt.elements()
            .iter()
            .filter_map(|element| element.text.as_deref())
            .any(|text| text == "Ctrl"),
        "Help keycaps show Ctrl"
    );
    for words in drawn_copy(&rt) {
        assert!(
            !words.contains('⌘'),
            "Help draws a hardcoded ⌘ off macOS: {words:?}"
        );
    }

    rt.update(|s, _| {
        s.close_help();
        s.open_palette();
    });
    frames(&mut rt, 6);
    assert!(
        rt.elements()
            .iter()
            .filter_map(|element| element.text.as_deref())
            .any(|text| text == "Ctrl+N"),
        "the palette hint uses Ctrl+N"
    );
    for words in drawn_copy(&rt) {
        assert!(
            !words.contains('⌘'),
            "the palette draws a hardcoded ⌘ off macOS: {words:?}"
        );
    }

    rt.update(|s, _| {
        s.close_palette();
        s.open_settings();
    });
    for tab in SettingsTab::ALL {
        rt.update(|s, _| s.set_settings_tab(tab));
        frames(&mut rt, 4);
        for words in drawn_copy(&rt) {
            assert!(
                !words.contains('⌘'),
                "Settings {tab:?} draws a hardcoded ⌘ off macOS: {words:?}"
            );
        }
    }

    for key in [
        TextKey::BoardPageHint,
        TextKey::BoardLinkHelp,
        TextKey::KanbanSettingKanbanAutosaveHelp,
        TextKey::TopbarSettingsHelp,
        TextKey::StartupRetryHint,
        TextKey::StartupPickFolderHint,
    ] {
        assert!(
            !t(key).contains('⌘'),
            "{} still carries a hardcoded ⌘ off macOS: {:?}",
            key.id(),
            t(key)
        );
    }
}

#[test]
fn empty_trash_requires_an_explicit_confirmation() {
    let tmp = TempVault::new(&[("Alpha.md", "alpha"), ("Beta.md", "beta")]);
    // Tall enough that the Help trash card is on screen without scrolling.
    let mut rt = runtime_with_size(&tmp, (1180.0, 4000.0));
    let alpha = rt.state.vault.resolve("Alpha").expect("Alpha");
    rt.update(|s, _| {
        s.delete_note(alpha);
        s.confirm_delete();
        s.open_help();
    });
    frames(&mut rt, 8);
    let before = rt.state.trash_size();
    assert_eq!(before.0, 1, "one note is in the trash");

    click(&mut rt, "help-empty-trash");
    frames(&mut rt, 4);
    assert_eq!(
        rt.state.trash_size(),
        before,
        "opening the confirmation deletes nothing"
    );
    let dialog = element(&rt, "trash-confirm");
    assert_eq!(dialog.role, "alertdialog");
    assert_eq!(dialog.label.as_deref(), Some(t(TextKey::TrashEmptyAction)));
    let cancel = element(&rt, "trash-confirm-cancel");
    assert_eq!(cancel.role, "button");
    assert_eq!(cancel.label.as_deref(), Some("Cancel"));
    assert!(cancel.focusable, "Cancel is a Tab stop");
    assert!(cancel.focused, "Cancel is the safe default focus");
    let yes = element(&rt, "trash-confirm-yes");
    assert_eq!(yes.role, "button");
    assert!(yes.focusable);
    assert_eq!(yes.label.as_deref(), Some(t(TextKey::TrashEmptyAction)));
    assert!(
        element(&rt, "trash-confirm-summary")
            .text
            .as_deref()
            .is_some_and(|summary| summary.starts_with("Trash · 1 note · ")),
        "the confirmation names the count and size being deleted"
    );
    assert_eq!(
        element(&rt, "trash-confirm-warning").text.as_deref(),
        Some(t(TextKey::TrashEmptyConfirm))
    );

    // Escape closes the confirmation, not Help, and leaves the trash alone.
    press(&mut rt, RuneKey::Escape);
    assert!(rt.state.help, "Escape returns to Help");
    assert_eq!(rt.state.trash_size(), before, "Escape deletes nothing");
    assert!(
        rt.elements()
            .iter()
            .all(|element| element.key.as_deref() != Some("trash-confirm") || element.exiting),
        "the confirmation is unmounted"
    );

    // Enter on the default Cancel does nothing.
    click(&mut rt, "help-empty-trash");
    frames(&mut rt, 4);
    assert!(element(&rt, "trash-confirm-cancel").focused);
    press(&mut rt, RuneKey::Enter);
    assert_eq!(
        rt.state.trash_size(),
        before,
        "Enter on Cancel leaves the trash intact"
    );
    assert!(rt.state.help);

    // Only the explicit confirm action empties the trash.
    click(&mut rt, "help-empty-trash");
    frames(&mut rt, 4);
    click(&mut rt, "trash-confirm-yes");
    frames(&mut rt, 4);
    assert_eq!(rt.state.trash_size(), (0, 0));
    assert!(!tmp.path().join(".muninn-trash").exists());
    assert!(rt.state.help, "Help stays open after emptying");
}

#[test]
fn inline_delete_confirmation_is_keyboard_accessible() {
    let tmp = TempVault::new(&[("Alpha.md", "# Alpha\n"), ("Beta.md", "# Beta\n")]);
    let mut rt = runtime(&tmp);
    let beta = rt.state.vault.resolve("Beta").expect("Beta");
    rt.update(|s, _| {
        s.open_note(beta);
        s.editor.focused = false;
        s.search.focused = false;
    });
    frames(&mut rt, 1);

    rt.key(key_event(RuneKey::Delete));
    frames(&mut rt, 4);
    assert!(rt.state.delete_confirm.is_some());
    let dialog = element(&rt, "delete-confirm");
    assert_eq!(dialog.role, "alertdialog");
    assert_eq!(
        dialog.label.as_deref(),
        Some(t(TextKey::DeleteNoteQuestion))
    );
    let yes = element(&rt, "delete-yes");
    assert_eq!(yes.role, "button");
    assert_eq!(yes.label.as_deref(), Some("Delete"));
    assert_eq!(yes.help.as_deref(), Some("Delete"));
    assert!(yes.focusable, "Delete is a Tab stop");
    let cancel = element(&rt, "delete-cancel");
    assert_eq!(cancel.role, "button");
    assert_eq!(cancel.label.as_deref(), Some("Cancel"));
    assert_eq!(cancel.help.as_deref(), Some("Cancel"));
    assert!(cancel.focusable, "Cancel is a Tab stop");
    assert!(cancel.focused, "the safest control takes initial focus");

    // Enter on Cancel dismisses and returns focus to the note's row.
    press(&mut rt, RuneKey::Enter);
    assert!(
        rt.state.delete_confirm.is_none(),
        "Enter cancels the confirmation"
    );
    assert!(
        rt.state.vault.resolve("Beta").is_some(),
        "the note is still in the vault"
    );
    assert!(
        element(&rt, &format!("note-row-{beta}")).focused,
        "focus returns to the note row after cancel"
    );
}

#[test]
fn inline_link_impact_confirmation_is_keyboard_accessible() {
    let tmp = TempVault::new(&[("Home.md", "See [[Alpha]]\n"), ("Alpha.md", "# Alpha\n")]);
    let mut rt = runtime(&tmp);
    let alpha = rt.state.vault.resolve("Alpha").expect("Alpha");
    rt.update(|s, _| {
        s.open_note(alpha);
        s.editor.focused = false;
        s.search.focused = false;
        s.begin_rename_note(alpha);
        s.rename_field.replace_text("Beta");
        s.submit_rename_note();
    });
    frames(&mut rt, 4);
    assert!(rt.state.rename_confirm.is_some());

    let dialog = element(&rt, "rename-confirm");
    assert_eq!(dialog.role, "alertdialog");
    let expected_label = muninn_i18n::link_impact(1, t(TextKey::LinkImpactHere));
    assert_eq!(dialog.label.as_deref(), Some(expected_label.as_str()));
    let toggle = element(&rt, "rename-confirm-toggle");
    assert_eq!(toggle.role, "checkbox");
    assert_eq!(
        toggle.label.as_deref(),
        Some(t(TextKey::RenameRewriteLinks))
    );
    assert!(toggle.focusable, "the rewrite choice is a Tab stop");
    let yes = element(&rt, "rename-confirm-yes");
    assert_eq!(yes.role, "button");
    assert_eq!(yes.label.as_deref(), Some(t(TextKey::CommonRename)));
    assert!(yes.focusable);
    let cancel = element(&rt, "rename-confirm-cancel");
    assert_eq!(cancel.role, "button");
    assert_eq!(cancel.label.as_deref(), Some("Cancel"));
    assert!(cancel.focusable);
    assert!(cancel.focused, "Cancel takes initial focus");

    // The rewrite checkbox works by pointer and by Space.
    click(&mut rt, "rename-confirm-toggle");
    assert!(
        !rt.state.rename_confirm.as_ref().expect("confirm").rewrite,
        "clicking the checkbox leaves links dangling"
    );
    press(&mut rt, RuneKey::Text(" ".to_owned()));
    assert!(
        rt.state.rename_confirm.as_ref().expect("confirm").rewrite,
        "Space toggles the focused checkbox back on"
    );

    // Escape cancels and keeps the original filename.
    press(&mut rt, RuneKey::Escape);
    assert!(rt.state.rename_confirm.is_none());
    assert!(tmp.path().join("Alpha.md").is_file());
    assert!(!tmp.path().join("Beta.md").exists());
    assert!(
        element(&rt, &format!("note-row-{alpha}")).focused,
        "focus returns to the note row after cancel"
    );
}

#[test]
fn settings_vaults_draws_export_and_import_when_host_available() {
    vault_transfer::install(VaultTransferHooks {
        export: export_hook,
        import: import_hook,
    });
    assert!(vault_transfer::available());
    let tmp = TempVault::new(&[("Alpha.md", "# Alpha\n")]);
    let mut rt = runtime(&tmp);
    rt.update(|s, _| s.open_settings());
    frames(&mut rt, 6);

    assert!(rt.find("settings-vault-transfer").is_some());
    for (key, label) in [
        (
            "settings-vault-export",
            t(TextKey::PaletteActionExportVault),
        ),
        (
            "settings-vault-import",
            t(TextKey::PaletteActionImportVault),
        ),
    ] {
        let button = element(&rt, key);
        assert_eq!(button.role, "button");
        assert_eq!(button.label.as_deref(), Some(label));
        assert_eq!(button.help.as_deref(), Some(label));
        assert!(button.focusable, "{key} is a Tab stop");
        assert!(
            rt.elements()
                .iter()
                .filter_map(|element| element.text.as_deref())
                .any(|text| text == label),
            "{key} draws its catalog label"
        );
    }

    let before_exports = EXPORTS.load(Ordering::SeqCst);
    click(&mut rt, "settings-vault-export");
    assert_eq!(EXPORTS.load(Ordering::SeqCst), before_exports + 1);
    let before_imports = IMPORTS.load(Ordering::SeqCst);
    click(&mut rt, "settings-vault-import");
    assert_eq!(IMPORTS.load(Ordering::SeqCst), before_imports + 1);
}

#[test]
fn web_vault_copy_matches_the_actual_export_control() {
    assert_eq!(
        t(TextKey::SettingsVaultsWebBody),
        "Your vault lives in this browser's private storage for this site. It is not a folder in your operating system. Export vault makes a durable copy."
    );
    assert_eq!(t(TextKey::SettingsVaultsBackupTitle), "Vault backup");
    for lang in muninn_i18n::Lang::SHIPPED {
        assert!(
            !muninn_i18n::t_in(*lang, TextKey::SettingsVaultsWebBody)
                .contains("Export in Settings"),
            "{} still points at the old false Settings wording",
            lang.tag()
        );
    }
}
