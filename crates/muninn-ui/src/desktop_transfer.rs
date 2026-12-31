//! Desktop's file half of vault export and import (#468).
//!
//! [`muninn_transfer::transfer`] owns the archive bytes and
//! [`muninn_ui::vault_transfer`] owns the palette seam and the import guard;
//! this module supplies the desktop's native save/open dialogs. Two callbacks
//! are registered on non-headless startup, before the first frame:
//!
//! - **export** opens a save picker, then walks the vault store and writes the
//!   stored zip into the chosen file on a worker thread.
//! - **import** opens an open picker, reads and parses the chosen archive on a
//!   worker thread, and queues its members; the app's poll loop applies them
//!   with the save guard ([`State::begin_vault_import`]), then writes and
//!   re-indexes ([`State::finish_vault_import`]).
//!
//! Desktop reaches Rune's native handle-based dialogs just as the Android host
//! does, so blocking file I/O stays off the frame thread. Worker threads never
//! touch `State`: they push one outcome into [`PENDING`] and [`drain`] applies
//! it on the UI thread in the next poll. Headless runs never install these
//! hooks, so palette and Settings tests keep their host-neutral expectations.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::State;
use crate::vault_transfer::VaultTransferHooks;
use muninn_core::VaultStore;
use muninn_i18n::{Key as TextKey, t};
use muninn_transfer::transfer::{self, ArchiveEntry};
use rune::{FileDialogOptions, FileHandle, Tx};

/// The archive's suggested name in the save picker. A file name, not copy.
const ARCHIVE_NAME: &str = "muninn-vault.zip";
/// What the open picker offers: this app's archive and one loose note.
const IMPORT_EXTENSIONS: &[&str] = &["zip", "md"];

/// What a worker thread hands back to the UI thread.
enum Pending {
    /// A status line from a finished export.
    Notice(&'static str),
    /// A status line from a failed export or an unreadable import.
    Error(&'static str),
    /// A parsed archive waiting for the save guard and the re-index, tied to
    /// the vault that picked the file.
    Import {
        vault: PathBuf,
        entries: Vec<ArchiveEntry>,
    },
}

/// Outcomes from the picker workers, drained once per frame.
static PENDING: Mutex<Vec<Pending>> = Mutex::new(Vec::new());

/// How long the window may rest while a picker worker is still running.
pub const POLL: std::time::Duration = std::time::Duration::from_millis(100);

/// Workers still running. A finished one must not wait for the next input.
static ACTIVE: AtomicUsize = AtomicUsize::new(0);

/// Register the export/import hooks with the shared UI. Called once from
/// `run_app` for non-headless desktop runs, before the first frame.
pub fn install() {
    crate::vault_transfer::install(VaultTransferHooks { export, import });
}

/// Start an export: pick one file, then write the archive into it.
fn export(tx: &mut Tx) {
    let options = FileDialogOptions {
        title: t(TextKey::VaultExportDialogTitle).to_owned(),
        file_name: Some(ARCHIVE_NAME.to_owned()),
        ..Default::default()
    }
    .filter(t(TextKey::WebArchiveFileType), &["zip"]);
    tx.pick_save_file(options, |state: &mut State, result, tx| {
        let handle = match result {
            Ok(Some(handle)) => handle,
            // The person closed the picker: nothing happened, say nothing.
            Ok(None) => return,
            Err(error) => {
                eprintln!("muninn: the vault save picker failed: {error}");
                state.notice = None;
                state.error = Some(t(TextKey::WebExportFailed).to_owned());
                tx.instant();
                return;
            }
        };
        let store = state.vault.store();
        // The walk and write can be a whole vault's worth of I/O; keep them
        // off the frame that drew the palette, like the Android SAF host.
        spawn(move || export_outcome(&*store, &handle));
    });
}

/// Start an import: pick one file, then read and parse it on a worker.
fn import(state: &mut State, tx: &mut Tx) {
    let options = FileDialogOptions {
        title: t(TextKey::VaultImportDialogTitle).to_owned(),
        ..Default::default()
    }
    .filter(t(TextKey::WebArchiveFileType), IMPORT_EXTENSIONS);
    // Bind the archive to the vault that opened the picker, before the dialog
    // can be answered: a vault switch while it is open must not move the
    // import into the next vault.
    let vault = state.vault.root.clone();
    tx.pick_file(options, move |state: &mut State, result, tx| {
        let handle = match result {
            Ok(Some(handle)) => handle,
            Ok(None) => return,
            Err(error) => {
                eprintln!("muninn: the vault file picker failed: {error}");
                state.notice = None;
                state.error = Some(t(TextKey::WebImportFailed).to_owned());
                tx.instant();
                return;
            }
        };
        // Reading and parsing only look at the picked document; the vault is
        // untouched until the poll loop applies the members under the guard.
        let vault = vault.clone();
        spawn(move || import_outcome(handle, vault));
    });
}

/// Serialize and write one archive into the picked save handle.
fn export_outcome(store: &dyn VaultStore, handle: &FileHandle) -> Pending {
    match transfer::export_zip(store) {
        Ok(bytes) => match handle.write_bytes(&bytes) {
            Ok(()) => Pending::Notice(t(TextKey::VaultExportDone)),
            Err(error) => {
                eprintln!("muninn: could not write the vault archive: {error}");
                Pending::Error(t(TextKey::WebExportFailed))
            }
        },
        Err(error) => {
            eprintln!("muninn: vault export failed: {error}");
            Pending::Error(t(TextKey::WebExportFailed))
        }
    }
}

/// Read and parse one picked import handle into archive members.
fn import_outcome(handle: FileHandle, vault: PathBuf) -> Pending {
    let name = handle.name().to_owned();
    match handle.read_bytes() {
        Ok(bytes) => match transfer::read_archive(&bytes, Some(&name)) {
            Ok(entries) => Pending::Import { vault, entries },
            Err(error) => {
                eprintln!("muninn: the picked file is not a vault archive: {error}");
                Pending::Error(t(TextKey::WebImportUnreadable))
            }
        },
        Err(error) => {
            eprintln!("muninn: the picked vault archive could not be read: {error}");
            Pending::Error(t(TextKey::WebImportUnreadable))
        }
    }
}

/// Run archive work off the frame thread, with `busy` tracking it. The
/// worker's one outcome is queued for the next poll.
fn spawn(work: impl FnOnce() -> Pending + Send + 'static) {
    ACTIVE.fetch_add(1, Ordering::SeqCst);
    std::thread::spawn(move || {
        // A panic unwinds through this guard, so the window stops polling at a
        // rate meant for work that is still running.
        let _active = Active;
        let outcome = work();
        let mut queue = PENDING.lock().unwrap_or_else(|e| e.into_inner());
        queue.push(outcome);
    });
}

/// Releases one [`ACTIVE`] slot when a worker ends, however it ends.
struct Active;

impl Drop for Active {
    fn drop(&mut self) {
        ACTIVE.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Whether a picker worker is still running, so the window keeps polling.
pub fn busy() -> bool {
    ACTIVE.load(Ordering::SeqCst) > 0
}

/// Apply every outcome the picker workers finished. Returns whether anything
/// the person can see changed, so the caller can ask for a frame.
pub fn drain(state: &mut State) -> bool {
    let pending = {
        let mut queue = PENDING.lock().unwrap_or_else(|e| e.into_inner());
        std::mem::take(&mut *queue)
    };
    let mut changed = false;
    for outcome in pending {
        changed = true;
        match outcome {
            Pending::Notice(notice) => {
                state.error = None;
                state.notice = Some(notice.to_owned());
            }
            Pending::Error(error) => {
                state.notice = None;
                state.error = Some(error.to_owned());
            }
            Pending::Import { vault, entries } => apply_import(state, &vault, &entries),
        }
    }
    changed
}

/// Run the save guard, write a parsed archive, then re-index the vault.
///
/// Refuses an archive picked for another vault: a vault switch while the
/// worker ran must never overwrite files in the vault now open.
fn apply_import(state: &mut State, vault: &Path, entries: &[ArchiveEntry]) {
    if !crate::state::same_path(vault, &state.vault.root) {
        eprintln!(
            "muninn: dropped a vault import picked for {} after switching vaults",
            vault.display()
        );
        state.log_event("vault-import", "dropped stale archive from another vault");
        state.notice = None;
        state.error = Some(t(TextKey::WebImportFailed).to_owned());
        return;
    }
    let store = match state.begin_vault_import() {
        Ok(store) => store,
        Err(error) => {
            state.notice = None;
            state.error = Some(error.message().to_owned());
            return;
        }
    };
    // Write first, then re-index: a member that fails mid-archive leaves the
    // files already written visible instead of an index that disagrees with
    // the store.
    let written = transfer::write_archive(&*store, entries);
    let reloaded = state.finish_vault_import(store);
    match (written, reloaded) {
        (Ok(_), Ok(())) => {
            state.error = None;
            state.notice = Some(t(TextKey::WebImportDone).to_owned());
        }
        (Err(error), _) => {
            eprintln!("muninn: vault import failed: {error}");
            state.notice = None;
            state.error = Some(t(TextKey::WebImportFailed).to_owned());
        }
        (Ok(_), Err(error)) => {
            state.notice = None;
            state.error = Some(error.message().to_owned());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use muninn_core::testing::TempVault;

    fn state_for(tmp: &TempVault, label: &str) -> State {
        State::with_state_home(
            tmp.path().to_path_buf(),
            tmp.path().with_extension(format!("state-{label}")),
        )
    }

    #[test]
    fn export_and_import_round_trip_through_file_handles() {
        let source = TempVault::new(&[
            ("Welcome.md", "# Welcome\n\nSee ![[pic.png]].\n"),
            ("Projects/Plan.md", "# Plan\n"),
        ]);
        std::fs::write(source.path().join("pic.png"), b"png-bytes").expect("attachment");
        let from = state_for(&source, "source");
        let store = from.vault.store();
        let sink = FileHandle::from_bytes(ARCHIVE_NAME, Vec::new());
        match export_outcome(&*store, &sink) {
            Pending::Notice(notice) => assert_eq!(notice, t(TextKey::VaultExportDone)),
            _ => panic!("export should finish with a saved notice"),
        }
        let archive = sink.read_bytes().expect("the archive bytes");
        assert!(archive.starts_with(b"PK\x03\x04"), "stored zip magic");

        let target = TempVault::new(&[("Only.md", "# Only\n")]);
        let mut into = state_for(&target, "target");
        let entries = match import_outcome(
            FileHandle::from_bytes(ARCHIVE_NAME, archive),
            target.path().to_path_buf(),
        ) {
            Pending::Import { entries, .. } => entries,
            _ => panic!("import should parse the archive"),
        };
        apply_import(&mut into, target.path(), &entries);
        assert_eq!(
            into.notice.as_deref(),
            Some(t(TextKey::WebImportDone)),
            "import error: {:?}",
            into.error
        );
        assert_eq!(
            std::fs::read(target.path().join("pic.png")).expect("attachment landed"),
            b"png-bytes".as_slice()
        );
        assert!(into.vault.resolve("Welcome").is_some());
        assert!(into.vault.resolve("Plan").is_some());
        assert!(
            into.vault.resolve("Only").is_some(),
            "an import adds files; it does not delete ones the archive omits"
        );
    }

    #[test]
    fn import_refuses_a_dirty_vault_and_writes_nothing() {
        let target = TempVault::new(&[("Only.md", "# Only\n")]);
        let mut state = state_for(&target, "dirty");
        let id = state.vault.resolve("Only").expect("Only");
        state.load_note(id, false);
        state.editor.replace_text("# Only\n\nedited\n");
        assert!(state.dirty());

        let entries = [
            ArchiveEntry {
                rel: "Only.md".to_owned(),
                bytes: Some(b"# Replaced\n".to_vec()),
            },
            ArchiveEntry {
                rel: "New.md".to_owned(),
                bytes: Some(b"# New\n".to_vec()),
            },
        ];
        apply_import(&mut state, target.path(), &entries);
        assert_eq!(
            state.error.as_deref(),
            Some(t(TextKey::WebImportRefusedDirty))
        );
        assert_eq!(
            std::fs::read_to_string(target.path().join("Only.md")).expect("read"),
            "# Only\n"
        );
        assert!(!target.path().join("New.md").exists());
    }

    #[test]
    fn an_unreadable_import_reports_the_archive_error() {
        let target = TempVault::new(&[("Only.md", "# Only\n")]);
        match import_outcome(
            FileHandle::from_bytes("notes.zip", b"not a zip"),
            target.path().to_path_buf(),
        ) {
            Pending::Error(error) => assert_eq!(error, t(TextKey::WebImportUnreadable)),
            _ => panic!("garbage bytes are not an archive"),
        }
    }

    #[test]
    fn an_import_picked_for_another_vault_is_dropped_without_writing() {
        let source = TempVault::new(&[("Only.md", "# Only\n")]);
        let target = TempVault::new(&[("Only.md", "# What B has\n")]);
        let mut state = state_for(&target, "switched");
        let entries = [
            ArchiveEntry {
                rel: "Only.md".to_owned(),
                bytes: Some(b"# Replaced\n".to_vec()),
            },
            ArchiveEntry {
                rel: "New.md".to_owned(),
                bytes: Some(b"# New\n".to_vec()),
            },
        ];
        apply_import(&mut state, source.path(), &entries);
        assert_eq!(state.error.as_deref(), Some(t(TextKey::WebImportFailed)));
        assert_eq!(
            std::fs::read_to_string(target.path().join("Only.md")).expect("read"),
            "# What B has\n",
            "the other vault's file is untouched"
        );
        assert!(
            !target.path().join("New.md").exists(),
            "nothing from the stale archive is written"
        );
        assert_eq!(
            state.vault.notes.len(),
            1,
            "the open vault index was not re-scanned"
        );
    }
}
