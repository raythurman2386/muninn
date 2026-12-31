//! Per-note Markdown and self-contained HTML export.
//!
//! The palette rows are contextual (note modes, readable note only), the
//! save dialog is driven through Rune's scripted file-handle resolver, and
//! locked-closed notes are refused while unlocked locked notes export their
//! session plaintext overlay.

use std::fs;

use muninn_core::{LOCK_MAGIC, lock, testing::TempVault};
use muninn_i18n::{Key as TextKey, t};
use muninn_ui::{
    ConflictReason, ConflictState, Mode, PaletteAction, PaletteItem, State, on_key, poll, view,
};
use rune::{Env, FileDialogKind, FileHandle, Runtime};

macro_rules! runtime_from {
    ($state:expr) => {{
        let mut rt = Runtime::new($state, view, (1180.0, 780.0), Env::new(true, 2.0));
        rt.on_key = Some(on_key);
        rt.poll = Some(poll);
        rt.frame(0.0);
        rt
    }};
}

macro_rules! runtime {
    ($tmp:expr) => {
        runtime_from!(State::with_state_home(
            $tmp.path().to_path_buf(),
            muninn_core::testing::cleaned_up($tmp.path().with_extension("state")),
        ))
    };
}

macro_rules! open_note {
    ($rt:expr, $title:expr) => {{
        let id = $rt
            .state
            .vault
            .resolve($title)
            .unwrap_or_else(|| panic!("missing note {}", $title));
        $rt.state.mode = Mode::Editor;
        $rt.state.open_note(id);
        $rt.frame(1.0 / 60.0);
    }};
}

fn frames(rt: &mut Runtime<State>, count: usize) {
    for _ in 0..count {
        rt.frame(1.0 / 60.0);
    }
}

fn palette_has(rt: &mut Runtime<State>, action: PaletteAction) -> bool {
    rt.update(|s, _| s.open_palette());
    let has = rt
        .state
        .palette_items()
        .contains(&PaletteItem::Action(action));
    rt.update(|s, _| s.close_palette());
    has
}

#[test]
fn export_file_names_strip_path_and_control_characters_and_fall_back() {
    muninn_i18n::set_lang(muninn_i18n::Lang::EnUs);
    assert_eq!(
        State::export_file_name("Report: Q1/Q2\\notes?\t", "md"),
        "Report Q1Q2notes.md"
    );
    assert_eq!(State::export_file_name("Hello", "html"), "Hello.html");
    assert_eq!(State::export_file_name("  ..  ", "html"), "Untitled.html");
    assert_eq!(
        State::export_file_name("\u{0}\n/\\:*?\"<>|", "md"),
        "Untitled.md"
    );
    let stripped = State::export_file_name("A/B\\C:D*E?F\"G<H>I|J\tK", "md");
    for bad in ["/", "\\", ":", "\t", "\u{0}"] {
        assert!(!stripped.contains(bad), "{stripped:?} kept {bad:?}");
    }
}

#[test]
fn palette_offers_exports_only_in_note_modes_with_a_readable_note() {
    let tmp = TempVault::new(&[
        ("Alpha.md", "# Alpha\n\nBody.\n"),
        ("Other.md", "# Other\n"),
    ]);
    let mut rt = runtime!(&tmp);
    open_note!(&mut rt, "Alpha");

    assert!(palette_has(&mut rt, PaletteAction::ExportNoteMarkdown));
    assert!(palette_has(&mut rt, PaletteAction::ExportNoteHtml));

    rt.update(|s, _| s.set_mode(Mode::Preview));
    frames(&mut rt, 2);
    assert!(
        palette_has(&mut rt, PaletteAction::ExportNoteMarkdown),
        "Read mode still offers Markdown export"
    );
    assert!(palette_has(&mut rt, PaletteAction::ExportNoteHtml));

    rt.update(|s, _| s.set_mode(Mode::Graph));
    frames(&mut rt, 2);
    assert!(
        !palette_has(&mut rt, PaletteAction::ExportNoteMarkdown),
        "Graph is not a note mode"
    );
    assert!(!palette_has(&mut rt, PaletteAction::ExportNoteHtml));

    rt.update(|s, _| {
        s.set_mode(Mode::Editor);
        s.selected = None;
    });
    frames(&mut rt, 2);
    assert!(!palette_has(&mut rt, PaletteAction::ExportNoteMarkdown));
    assert!(!palette_has(&mut rt, PaletteAction::ExportNoteHtml));
}

#[test]
fn markdown_export_writes_raw_source_and_flushes_editor_edits() {
    let source = "---\ntitle: Report\n---\n\n# Report\n\nSee [[Other]] and **bold**.\n";
    let tmp = TempVault::new(&[("Report.md", source), ("Other.md", "# Other\n")]);
    let mut rt = runtime!(&tmp);
    open_note!(&mut rt, "Report");

    // A dirty buffer is saved first so the exported bytes include the edit.
    rt.update(|s, _| {
        s.editor.insert("Edited line\n");
        s.dirty_at = Some(0.0);
    });
    rt.update(|s, tx| s.export_note_markdown(tx));
    let (kind, options) = rt.file_dialog().expect("export asks for a save dialog");
    assert_eq!(kind, FileDialogKind::Save);
    assert_eq!(options.title, t(TextKey::ExportDialogTitleMarkdown));
    assert_eq!(options.file_name.as_deref(), Some("Report.md"));
    assert_eq!(
        options.filters,
        vec![(
            t(TextKey::ExportFilterMarkdown).to_owned(),
            vec!["md".to_owned()]
        )]
    );

    let sink = FileHandle::from_bytes("Report.md", Vec::new());
    rt.resolve_file_dialog_handle(Some(sink.clone()))
        .expect("answer the save dialog");
    frames(&mut rt, 3);

    let expected = fs::read_to_string(tmp.path().join("Report.md")).expect("saved note");
    assert!(expected.contains("Edited line"), "{expected}");
    assert!(expected.contains("[[Other]]"), "raw Markdown, not preview");
    let bytes = sink.read_bytes().expect("exported bytes");
    assert_eq!(String::from_utf8(bytes).expect("utf8"), expected);
    assert_eq!(
        rt.state.notice.as_deref(),
        Some(t(TextKey::StatusNoteExportedMarkdown))
    );
    assert!(rt.state.error.is_none(), "{:?}", rt.state.error);

    // Cancelling the picker is quiet: no error and no new notice.
    rt.update(|s, tx| {
        s.notice = None;
        s.export_note_markdown(tx);
    });
    assert!(rt.file_dialog().is_some());
    rt.resolve_file_dialog_handle(None).expect("cancel");
    frames(&mut rt, 3);
    assert!(rt.file_dialog().is_none());
    assert!(rt.state.error.is_none(), "{:?}", rt.state.error);
    assert!(rt.state.notice.is_none());
}

#[test]
fn html_export_is_a_self_contained_offline_document() {
    let tmp = TempVault::new(&[
        (
            "Home.md",
            "---\ntags: [demo]\n---\n\n# Home\n\nSee [[Other]].\n",
        ),
        ("Other.md", "# Other\n"),
    ]);
    let mut rt = runtime!(&tmp);
    open_note!(&mut rt, "Home");
    let id = rt.state.vault.resolve("Home").expect("Home");
    let helper = String::from_utf8(
        rt.state
            .export_note_html_bytes(id)
            .expect("HTML helper succeeds"),
    )
    .expect("utf8");
    assert!(helper.starts_with("<!doctype html>"), "{helper}");
    assert!(helper.contains("<title>Home</title>"));
    assert!(helper.contains("<style>"));
    assert!(helper.contains("href=\"note:Other\""));
    assert!(helper.contains("</html>"));
    assert!(!helper.contains("<script"));
    assert!(!helper.contains("<link rel=\"stylesheet\""));

    rt.update(|s, tx| s.export_note_html(tx));
    let (kind, options) = rt.file_dialog().expect("export asks for a save dialog");
    assert_eq!(kind, FileDialogKind::Save);
    assert_eq!(options.title, t(TextKey::ExportDialogTitleHtml));
    assert_eq!(options.file_name.as_deref(), Some("Home.html"));
    assert_eq!(
        options.filters,
        vec![(
            t(TextKey::ExportFilterHtml).to_owned(),
            vec!["html".to_owned()]
        )]
    );
    let sink = FileHandle::from_bytes("Home.html", Vec::new());
    rt.resolve_file_dialog_handle(Some(sink.clone()))
        .expect("answer the save dialog");
    frames(&mut rt, 3);
    let bytes = sink.read_bytes().expect("exported HTML");
    assert_eq!(String::from_utf8(bytes).expect("utf8"), helper);
    assert_eq!(
        rt.state.notice.as_deref(),
        Some(t(TextKey::StatusNoteExportedHtml))
    );
    assert!(rt.state.error.is_none(), "{:?}", rt.state.error);
}

#[test]
fn locked_closed_notes_are_refused_and_unlocked_notes_export_plaintext() {
    let password = "correct horse battery staple";
    let tmp = TempVault::new(&[("Plain.md", "# Plain\n"), ("Secret.md", "placeholder")]);
    let envelope = lock("Secret body\n", password, "Secret").expect("lock envelope");
    fs::write(tmp.path().join("Secret.md"), &envelope).expect("write envelope");
    let home = muninn_core::testing::cleaned_up(tmp.path().with_extension("state"));
    let mut rt = runtime_from!(State::with_state_home(
        tmp.path().to_path_buf(),
        home.clone(),
    ));
    open_note!(&mut rt, "Secret");
    let secret = rt.state.vault.resolve("Secret").expect("Secret");
    assert!(rt.state.vault.notes[secret].is_locked());
    assert!(rt.state.vault.notes[secret].readable_source().is_none());

    assert!(!palette_has(&mut rt, PaletteAction::ExportNoteMarkdown));
    assert!(!palette_has(&mut rt, PaletteAction::ExportNoteHtml));

    rt.update(|s, tx| s.export_note_markdown(tx));
    assert!(rt.file_dialog().is_none(), "locked closed opens no dialog");
    assert_eq!(
        rt.state.error.as_deref(),
        Some(t(TextKey::ErrorExportLocked))
    );
    assert_eq!(
        rt.state.export_note_markdown_bytes(secret),
        Err(TextKey::ErrorExportLocked)
    );
    assert_eq!(
        rt.state.export_note_html_bytes(secret),
        Err(TextKey::ErrorExportLocked)
    );

    rt.update(|s, tx| s.export_note_html(tx));
    assert!(rt.file_dialog().is_none());
    assert_eq!(
        rt.state.error.as_deref(),
        Some(t(TextKey::ErrorExportLocked))
    );

    // Unlocking installs the session plaintext overlay: both exports work
    // from it and neither contains the ciphertext envelope.
    rt.update(|s, _| {
        s.unlock_note(secret, password).expect("unlock");
        s.load_note(secret, false);
    });
    assert!(rt.state.vault.notes[secret].is_unlocked());
    assert!(palette_has(&mut rt, PaletteAction::ExportNoteMarkdown));
    assert!(palette_has(&mut rt, PaletteAction::ExportNoteHtml));

    rt.update(|s, tx| s.export_note_markdown(tx));
    assert!(rt.file_dialog().is_some());
    let sink = FileHandle::from_bytes("Secret.md", Vec::new());
    rt.resolve_file_dialog_handle(Some(sink.clone()))
        .expect("answer the save dialog");
    frames(&mut rt, 3);
    let markdown = String::from_utf8(sink.read_bytes().expect("markdown")).expect("utf8");
    assert_eq!(markdown, "Secret body\n");
    assert!(!markdown.contains(LOCK_MAGIC));
    assert!(!markdown.contains(&envelope));

    let html = String::from_utf8(
        rt.state
            .export_note_html_bytes(secret)
            .expect("unlocked HTML export"),
    )
    .expect("utf8");
    assert!(html.contains("Secret body"));
    assert!(!html.contains(LOCK_MAGIC));
    assert!(!html.contains(&envelope));
    let _ = fs::remove_dir_all(home);
}

#[test]
fn pending_export_stays_bound_to_the_vault_that_started_it() {
    let vault_a = TempVault::new(&[("Alpha.md", "# Alpha from vault A\n")]);
    let vault_b = TempVault::new(&[("Alpha.md", "# Alpha from vault B\n")]);
    let mut rt = runtime!(&vault_a);
    open_note!(&mut rt, "Alpha");

    rt.update(|s, tx| s.export_note_markdown(tx));
    let (_, options) = rt.file_dialog().expect("export asks for a save dialog");
    assert_eq!(options.file_name.as_deref(), Some("Alpha.md"));

    // Switch vaults while the picker is still pending: the export must still
    // write the original vault's bytes, never the same-named note in B.
    rt.update(|s, _| {
        assert!(s.switch_vault(vault_b.path().to_path_buf()));
    });
    assert_eq!(rt.state.vault.root, vault_b.path());

    let sink = FileHandle::from_bytes("Alpha.md", Vec::new());
    rt.resolve_file_dialog_handle(Some(sink.clone()))
        .expect("answer the save dialog");
    frames(&mut rt, 3);
    assert_eq!(
        String::from_utf8(sink.read_bytes().expect("exported bytes")).expect("utf8"),
        "# Alpha from vault A\n"
    );
    assert_eq!(
        rt.state.notice.as_deref(),
        Some(t(TextKey::StatusNoteExportedMarkdown))
    );
    assert!(rt.state.error.is_none(), "{:?}", rt.state.error);
}

#[test]
fn export_refuses_non_note_modes_and_pending_conflicts() {
    let tmp = TempVault::new(&[("Alpha.md", "# Alpha\n")]);
    let mut rt = runtime!(&tmp);
    open_note!(&mut rt, "Alpha");
    let id = rt.state.vault.resolve("Alpha").expect("Alpha");

    rt.update(|s, tx| s.export_note_markdown(tx));
    rt.resolve_file_dialog_handle(None).expect("cancel");
    frames(&mut rt, 2);

    rt.update(|s, _| {
        s.set_mode(Mode::Graph);
    });
    frames(&mut rt, 2);
    rt.update(|s, tx| s.export_note_html(tx));
    assert!(rt.file_dialog().is_none());
    assert_eq!(
        rt.state.error.as_deref(),
        Some(t(TextKey::ErrorExportNoNote))
    );

    rt.update(|s, _| {
        s.set_mode(Mode::Editor);
        s.conflict = Some(ConflictState {
            note_id: id,
            expected: None,
            observed: None,
            reason: ConflictReason::Modified,
        });
    });
    frames(&mut rt, 2);
    rt.update(|s, tx| s.export_note_markdown(tx));
    assert!(rt.file_dialog().is_none());
    assert_eq!(
        rt.state.error.as_deref(),
        Some(t(TextKey::ErrorSaveNoteBeforeExport))
    );
}
