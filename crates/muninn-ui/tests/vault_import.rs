//! HEADLESS tests for the vault export/import seam (#240 slice 6e, #468).
//!
//! Export and import exist only where a host registers its archive destination.
//! These drive the shared half: the save guard that keeps an import from
//! overwriting unsaved work, the re-index after the bytes are written, the
//! palette rows that appear only once a host is installed, and the archive
//! round trip every host shares.

use muninn_core::testing::TempVault;
use muninn_transfer::transfer::{self, ImportChangeKind};
use muninn_ui::vault_transfer::{self, VaultImportError, VaultTransferHooks};
use muninn_ui::{PaletteAction, PaletteItem, State};
use rune::{Env, Runtime, Tx};

fn state(tmp: &TempVault) -> State {
    State::with_state_home(
        tmp.path().to_path_buf(),
        muninn_core::testing::cleaned_up(tmp.path().with_extension("state")),
    )
}

#[test]
fn an_import_refuses_while_the_open_note_is_dirty() {
    let tmp = TempVault::new(&[("A.md", "# A\n")]);
    let mut state = state(&tmp);
    assert!(!state.dirty(), "the startup note is clean");

    state.editor.replace_text("# A changed\n");
    assert!(state.dirty());
    assert_eq!(
        state.begin_vault_import().err(),
        Some(VaultImportError::Dirty),
        "an unsaved note refuses the import"
    );
    assert_eq!(
        std::fs::read_to_string(tmp.path().join("A.md")).unwrap(),
        "# A\n",
        "the refusal wrote nothing"
    );
    assert_eq!(
        VaultImportError::Dirty.message(),
        muninn_i18n::t(muninn_i18n::Key::WebImportRefusedDirty)
    );
}

#[test]
fn pending_properties_edits_refuse_the_import() {
    let tmp = TempVault::new(&[("A.md", "---\ntitle: Old\n---\n# A\n")]);
    let mut state = state(&tmp);
    let id = state.selected.expect("startup selects a note");
    state.open_note(id);
    state.editor.replace_text("---\ntitle: Old\n---\n# A\n");
    assert!(state.open_properties_edit());
    assert!(state.set_property_row(0, "title", "New"));
    assert_eq!(
        state.begin_vault_import().err(),
        Some(VaultImportError::Dirty),
        "unsaved Properties edits refuse an import before archive writes"
    );
}

#[test]
fn an_unresolved_conflict_refuses_the_import() {
    let tmp = TempVault::new(&[("A.md", "# A\n")]);
    let mut state = state(&tmp);
    let id = state.selected.expect("startup selects a note");
    state.conflict = Some(muninn_ui::ConflictState {
        note_id: id,
        expected: None,
        observed: None,
        reason: muninn_ui::ConflictReason::Modified,
    });
    assert_eq!(
        state.begin_vault_import().err(),
        Some(VaultImportError::Dirty),
        "a conflict outranks an import: resolve it first"
    );
}

#[test]
fn a_clean_vault_imports_and_reindexes() {
    let tmp = TempVault::new(&[("A.md", "# A\n")]);
    let mut state = state(&tmp);
    let before = state.vault.notes.len();

    let store = state.begin_vault_import().expect("a clean vault imports");
    assert_eq!(
        store.root(),
        state.vault.root.as_path(),
        "the import writes through the vault's own store"
    );
    store
        .write_atomic(&store.root().join("B.md"), b"# B\n")
        .expect("write B");
    store
        .create_dir_all(&store.root().join("Folder"))
        .expect("make the imported folder");
    store
        .write_atomic(&store.root().join("Folder/C.md"), b"# C\n")
        .expect("write C");

    state.finish_vault_import(store).expect("re-index");
    assert_eq!(state.vault.notes.len(), before + 2);
    assert!(state.vault.resolve("B").is_some());
    assert!(state.vault.resolve("C").is_some());
    assert!(
        state.vault.dirs.iter().any(|dir| dir == "Folder"),
        "the imported folder is in the index: {:?}",
        state.vault.dirs
    );
}

/// A picked archive keeps every note, board and attachment the source vault
/// held, and the importing vault is re-indexed. This is the archive half of
/// the host tests (`crates/muninn-android/src/export_import.rs`) without a
/// picker in the way.
#[test]
fn an_exported_archive_imports_every_note_and_attachment() {
    const PIC: &[u8] = b"\x89PNG-not-really-a-picture";
    const BOARD: &str =
        r#"{"type":"excalidraw","version":2,"elements":[],"appState":{},"files":{}}"#;
    let source = TempVault::new(&[
        ("Welcome.md", "# Welcome\n\nSee ![[assets/pic.png]].\n"),
        ("Projects/Plan.md", "# Plan\n\n![[Plan.excalidraw]]\n"),
        ("Plan.excalidraw", BOARD),
    ]);
    std::fs::create_dir_all(source.path().join("assets")).expect("assets folder");
    std::fs::write(source.path().join("assets/pic.png"), PIC).expect("attachment");

    let mut from = state(&source);
    let store = from.begin_vault_import().expect("a clean vault exports");
    let archive = transfer::export_zip(&*store).expect("export the archive");
    let entries = transfer::read_archive(&archive, Some("muninn-vault.zip")).expect("read");

    let target = TempVault::new(&[("Only.md", "# Only\n")]);
    let mut into = state(&target);
    let store = into.begin_vault_import().expect("a clean vault imports");
    let written = transfer::write_archive(&*store, &entries).expect("write the archive");
    assert_eq!(written, 4, "four files, not the folders");
    into.finish_vault_import(store).expect("re-index");

    assert!(into.vault.resolve("Welcome").is_some());
    assert!(into.vault.resolve("Plan").is_some());
    assert_eq!(
        std::fs::read(target.path().join("assets/pic.png")).expect("the attachment landed"),
        PIC,
        "attachment bytes survive the round trip"
    );
    let welcome = into.vault.resolve("Welcome").expect("Welcome");
    let attachments = into
        .vault
        .attachments(&into.vault.note(welcome).source, welcome);
    let pic = attachments
        .iter()
        .find(|attachment| attachment.name == "pic.png")
        .expect("the attachment embed resolves after the import");
    assert_eq!(pic.size, Some(PIC.len() as u64));
    assert!(
        into.vault
            .boards()
            .iter()
            .any(|board| board.rel.contains("Plan"))
    );
}

/// A default backup leaves `.muninn-trash` behind, keeps locked envelopes and
/// empty folders, and `preview_import` reports exactly what would change before
/// the import writes anything (with `export_zip` usable as the snapshot).
#[test]
fn an_export_omits_trash_and_previews_changes_before_import() {
    const PIC: &[u8] = b"\x89PNG-not-really-a-picture";
    const BOARD: &str =
        r#"{"type":"excalidraw","version":2,"elements":[],"appState":{},"files":{}}"#;
    const LOCKED: &str = "MUNINN-NOTE-LOCK v2\n[[HiddenInEnvelope]]\n";
    let source = TempVault::new(&[
        ("Welcome.md", "# Welcome\n\nSee ![[assets/pic.png]].\n"),
        ("Projects/Plan.md", "# Plan\n\n![[Plan.excalidraw]]\n"),
        ("Plan.excalidraw", BOARD),
        ("Journal.md", LOCKED),
        (".muninn-trash/1700000000/Old.md", "# Deleted\n"),
    ]);
    std::fs::create_dir_all(source.path().join("assets")).expect("assets folder");
    std::fs::write(source.path().join("assets/pic.png"), PIC).expect("attachment");
    std::fs::create_dir_all(source.path().join("empty")).expect("empty folder");

    let mut from = state(&source);
    let store = from.begin_vault_import().expect("a clean vault exports");
    let archive = transfer::export_zip(&*store).expect("export the archive");
    assert!(
        !archive
            .windows(b".muninn-trash".len())
            .any(|window| window == b".muninn-trash"),
        "deleted notes do not leak into the default archive"
    );
    let entries = transfer::read_archive(&archive, Some("muninn-vault.zip")).expect("read");
    assert!(
        entries
            .iter()
            .all(|entry| !entry.rel.starts_with(".muninn-trash"))
    );
    assert!(entries.iter().any(|entry| entry.rel == "Journal.md"));
    assert!(entries.iter().any(|entry| entry.rel == "empty/"));

    let target = TempVault::new(&[("Welcome.md", "# Old welcome\n"), ("Keep.md", "# Keep\n")]);
    let mut into = state(&target);
    let store = into.begin_vault_import().expect("a clean vault imports");

    let preview = transfer::preview_import(&*store, &entries).expect("preview");
    assert_eq!(
        preview.changed_paths(),
        [
            "Journal.md",
            "Plan.excalidraw",
            "Projects",
            "Projects/Plan.md",
            "Welcome.md",
            "assets",
            "assets/pic.png",
            "empty",
        ]
    );
    let welcome = preview
        .changes
        .iter()
        .find(|change| change.rel == "Welcome.md")
        .expect("Welcome would change");
    assert_eq!(welcome.kind, ImportChangeKind::Modified);
    assert!(!welcome.is_dir);
    assert!(
        preview
            .changed_paths()
            .iter()
            .all(|path| !path.starts_with(".muninn-trash"))
    );

    // Preview is a dry run; the target still has its old bytes and new files.
    assert_eq!(
        std::fs::read_to_string(target.path().join("Welcome.md")).expect("old welcome"),
        "# Old welcome\n"
    );
    assert!(!target.path().join("Journal.md").exists());
    assert!(!target.path().join("empty").exists());

    // The current vault can be captured as a pre-import snapshot before writing.
    let snapshot = transfer::export_zip(&*store).expect("pre-import snapshot");
    let snapshot_entries =
        transfer::read_archive(&snapshot, Some("snapshot.zip")).expect("read snapshot");
    let old_welcome = snapshot_entries
        .iter()
        .find(|entry| entry.rel == "Welcome.md")
        .and_then(|entry| entry.bytes.as_deref());
    assert_eq!(old_welcome, Some(b"# Old welcome\n".as_slice()));
    assert!(snapshot_entries.iter().any(|entry| entry.rel == "Keep.md"));

    transfer::write_archive(&*store, &entries).expect("write the archive");
    into.finish_vault_import(store).expect("re-index");

    assert_eq!(
        std::fs::read(target.path().join("Journal.md")).expect("locked envelope"),
        LOCKED.as_bytes()
    );
    assert!(
        target.path().join("empty").is_dir(),
        "empty folder survives"
    );
    assert!(!target.path().join(".muninn-trash").exists());
    assert!(
        target.path().join("Keep.md").is_file(),
        "omitted notes stay"
    );
    let journal = into.vault.resolve("Journal").expect("Journal is listed");
    assert!(into.vault.note(journal).is_locked());
}

#[test]
fn the_palette_offers_export_and_import_only_with_a_host() {
    let tmp = TempVault::new(&[("A.md", "# A\n")]);
    let mut state = state(&tmp);
    state.open_palette();
    assert!(
        !vault_transfer::available(),
        "no host is registered in this test process yet"
    );
    assert!(
        !state
            .palette_items()
            .contains(&PaletteItem::Action(PaletteAction::ExportVault)),
        "a hostless palette has no export/import rows"
    );

    fn export_noop(_: &mut Tx) {}
    fn import_noop(_: &mut State, _: &mut Tx) {}
    vault_transfer::install(VaultTransferHooks {
        export: export_noop,
        import: import_noop,
    });
    assert!(vault_transfer::available());
    let items = state.palette_items();
    assert!(items.contains(&PaletteItem::Action(PaletteAction::ExportVault)));
    assert!(items.contains(&PaletteItem::Action(PaletteAction::ImportVault)));

    // The rows carry the frame's transaction, so a document-picker host can
    // answer with Rune's file dialog. Here the registered hooks take it and
    // report that they ran.
    let mut rt = Runtime::new(state, muninn_ui::view, (1180.0, 780.0), Env::new(true, 2.0));
    rt.frame(0.0);
    rt.update(|state, tx| {
        assert!(state.export_vault(tx), "the registered export hook answers");
        assert!(state.import_vault(tx), "the registered import hook answers");
    });
}

#[test]
fn an_import_refuses_while_a_sync_run_is_active() {
    let tmp = TempVault::new(&[("A.md", "# A\n")]);
    let mut state = state(&tmp);
    state.web_sync.phase = muninn_ui::web_sync::WebSyncPhase::Running;
    assert_eq!(
        state.begin_vault_import().err(),
        Some(VaultImportError::SyncRunning)
    );
    assert_eq!(
        VaultImportError::SyncRunning.message(),
        muninn_i18n::t(muninn_i18n::Key::SyncStatusWaitForRun)
    );
    assert!(!tmp.path().join("Imported.md").exists());
}
