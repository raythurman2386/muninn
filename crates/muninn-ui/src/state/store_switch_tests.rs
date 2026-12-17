//! Issue #470: the store-backed vault switch must re-key the state records.
//!
//! Kept out of the main state test module so this fixture's recovery files do
//! not inflate it, the same split `lock_quit_tests` uses.

use std::fs;
use std::sync::Arc;

use muninn_core::{MemoryStore, VaultStore, testing::TempVault};

use super::State;
use crate::lock_session::{LockRevs, key_for};
use crate::recovery::RecoveryStore;

/// A store-backed switch has to re-key the state-directory records like the
/// folder switch does. Without it the crash-recovery list, the lock high-water
/// record and the unlock sessions stay filed under the vault that was open, so
/// a copy or a revision mark bleeds into the vault that was installed.
#[cfg(feature = "native")]
#[test]
fn a_store_switch_rekeys_recovery_and_lock_state_to_the_new_vault() {
    let vault_a = TempVault::new(&[("Alpha.md", "# Alpha\n")]);
    let home = vault_a.path().with_extension("state");
    let _ = fs::remove_dir_all(&home);

    // A crash left an editor copy and a revision mark for vault A: both are
    // filed under A's vault id, not the window's.
    RecoveryStore::at(&home, vault_a.path())
        .save("Alpha.md", "typed before the crash\n")
        .expect("recovery copy");
    LockRevs::at(&home, vault_a.path())
        .record("Alpha.md", 9)
        .expect("revision mark");

    let mut s = State::with_state_home(vault_a.path().to_path_buf(), home.clone());
    assert_eq!(s.recovered.len(), 1, "A's copy is offered at startup");
    let copy_a = s.recovery_path("Alpha.md");
    assert!(copy_a.is_file(), "the fixture copy exists");
    assert_eq!(s.lock_revs.recorded("Alpha.md"), 9);
    // The window had A's note unlocked.
    s.lock_sessions
        .insert("Alpha.md".to_owned(), key_for("Alpha"), 0.0);

    // The host switches to a vault served by a logical store (OPFS, a SAF
    // tree): a different root means a different vault id.
    let root_b = vault_a.path().with_extension("vault-b");
    let store = Arc::new(MemoryStore::new(&root_b));
    store.put_file("Beta.md", b"# Beta\n");
    assert!(
        s.switch_vault_with_store(Arc::clone(&store) as Arc<dyn VaultStore>),
        "the switch was refused: {:?}",
        s.error
    );

    assert_eq!(s.vault.notes.len(), 1, "the new vault is indexed");
    assert!(s.vault.resolve("Beta").is_some(), "Beta is the open vault");
    assert!(
        s.recovered.is_empty(),
        "A's copy is offered for B: {:?}",
        s.recovered
    );
    let copy_b = s.recovery_path("Alpha.md");
    assert_ne!(copy_b, copy_a, "recovery was not re-keyed to B");
    assert!(!copy_b.exists(), "B has no copy of Alpha");
    assert!(copy_a.is_file(), "A's own copy is left for A, not consumed");
    assert!(
        !s.lock_sessions.contains("Alpha.md"),
        "an unlocked session outlived the vault it was opened on"
    );
    assert_eq!(
        s.lock_revs.recorded("Alpha.md"),
        0,
        "B inherited A's revision mark"
    );

    // A mark recorded now lands in B's file, not A's.
    s.lock_revs.record("Beta.md", 3).expect("record");
    assert_eq!(LockRevs::at(&home, &root_b).recorded("Beta.md"), 3);
    assert_eq!(
        LockRevs::at(&home, vault_a.path()).recorded("Beta.md"),
        0,
        "the mark was written under A's vault id"
    );

    drop(s);
    let _ = fs::remove_dir_all(&home);
}

/// #498: a store-backed switch must register the new vault's store for the
/// document-read seam. Without it boards list through the vault store but their
/// summaries and opens fall back to `std::fs` on a synthetic SAF root and report
/// `Could not read: No such file or directory`.
#[cfg(feature = "native")]
#[test]
fn a_store_switch_reads_boards_and_notes_through_the_new_store() {
    let vault_a = TempVault::new(&[("Alpha.md", "# Alpha\n")]);
    let home = vault_a.path().with_extension("state");
    let _ = fs::remove_dir_all(&home);
    let mut s = State::with_state_home(vault_a.path().to_path_buf(), home.clone());

    // A root that is not a local folder, like an Android SAF tree identity.
    let root_b = vault_a.path().with_extension("vault-b");
    let store = Arc::new(MemoryStore::new(&root_b));
    store.put_file("Beta.md", b"# Beta\n");
    store.put_file(
        "Board.excalidraw",
        br#"{"type":"excalidraw","version":2,"elements":[],"appState":{},"files":{}}"#,
    );
    assert!(
        s.switch_vault_with_store(Arc::clone(&store) as Arc<dyn VaultStore>),
        "the switch was refused: {:?}",
        s.error
    );

    assert_eq!(s.boards.len(), 1, "the board is listed through the store");
    let summary = &s.boards[0];
    assert_eq!(summary.file.rel, "Board.excalidraw");
    assert!(
        summary.counts.is_ok(),
        "board counts were read from disk instead of the store: {:?}",
        summary.counts
    );
    assert!(
        !summary.detail().starts_with("Could not read"),
        "detail: {}",
        summary.detail()
    );
    let path = summary.file.path.clone();
    s.open_board_at(path);
    let open = s.board_open.as_ref().expect("the board opens");
    assert_eq!(
        open.scene.as_ref().err(),
        None,
        "scene failed to build: {:?}",
        open.scene.as_ref().err()
    );

    // Notes still load and save through the same store.
    assert_eq!(s.vault.resolve("Beta"), Some(0), "Beta is the open vault");
    assert_eq!(s.editor.text, "# Beta\n");
    s.editor.text.push_str("\nSaved through the store.\n");
    assert!(s.save_now(), "note save failed: {:?}", s.error);
    let saved = store
        .read_to_string(&root_b.join("Beta.md"))
        .expect("the note is in the store");
    assert!(saved.contains("Saved through the store."));

    drop(s);
    let _ = fs::remove_dir_all(&home);
}
