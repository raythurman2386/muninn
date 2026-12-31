//! Android's file half of vault export and import (#468).
//!
//! [`muninn_transfer::transfer`] owns the archive bytes and
//! [`muninn_ui::vault_transfer`] owns the palette seam and the import guard;
//! this module is the phone's only part: Rune's single-file Storage Access
//! Framework pickers. Android refuses folder dialogs, so export names one
//! archive through `ACTION_CREATE_DOCUMENT` and import opens one through
//! `ACTION_OPEN_DOCUMENT`; the bytes cross as a [`rune::FileHandle`], never as an
//! app-private path.
//!
//! Two callbacks are registered at boot, before the first frame:
//!
//! - **export** opens the save picker and walks the vault's store on a worker
//!   thread, writing the stored zip into the document the person chose. It only
//!   reads the vault, so a clean vault is not required.
//! - **import** opens the open picker and reads and parses the picked file on a
//!   worker thread. The parsed members wait for the app's poll loop, which has
//!   the `State` in hand: there the ordinary save guard runs
//!   ([`State::begin_vault_import`]), the files are written and the vault is
//!   re-indexed ([`State::finish_vault_import`]). A refusal writes nothing.
//!
//! Worker threads never touch `State`; they push one outcome into [`PENDING`],
//! and [`drain`] applies it on the UI thread. That is the same split the
//! browser host uses, and it keeps a large vault's hashing and writing off the
//! frame that drew the palette.

use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use muninn_i18n::{Key as TextKey, t};
use muninn_transfer::transfer::{self, ArchiveEntry};
use muninn_ui::State;
use muninn_ui::vault_transfer::VaultTransferHooks;
use rune::{FileDialogOptions, Tx};

/// The archive's suggested name in the save picker. A file name, not copy.
const ARCHIVE_NAME: &str = "muninn-vault.zip";
/// What the open picker offers: this app's archive and one loose note.
const IMPORT_EXTENSIONS: &[&str] = &["zip", "md"];

/// What a worker thread hands back to the UI thread.
enum Pending {
    /// A status line from a finished export.
    Notice(&'static str),
    /// A status line from a failed export or an unreadable pick.
    Error(&'static str),
    /// A parsed archive waiting for the save guard and the re-index.
    Import(Vec<ArchiveEntry>),
}

/// Outcomes from the picker workers, drained once per frame.
static PENDING: Mutex<Vec<Pending>> = Mutex::new(Vec::new());

/// How long the window may rest while a picker worker is still running.
pub(crate) const POLL: std::time::Duration = std::time::Duration::from_millis(100);

/// Workers still running. A finished one must not wait for the next input.
static ACTIVE: AtomicUsize = AtomicUsize::new(0);

/// Register the export/import hooks with the shared UI. Called once from
/// `crate::init`, before the first frame.
pub fn install() {
    muninn_ui::vault_transfer::install(VaultTransferHooks { export, import });
}

/// Start an export: pick one document, then write the archive into it.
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
                state.error = Some(t(TextKey::WebExportFailed).to_owned());
                tx.instant();
                return;
            }
        };
        let store = state.vault.store();
        // The walk and the write can be a whole vault's worth of I/O; keep
        // them off the frame that is drawing the palette.
        spawn(move || match transfer::export_zip(&*store) {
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
        });
    });
}

/// Start an import: pick one document, then read and parse it on a worker.
fn import(_state: &mut State, tx: &mut Tx) {
    let options = FileDialogOptions {
        title: t(TextKey::VaultImportDialogTitle).to_owned(),
        ..Default::default()
    }
    .filter(t(TextKey::WebArchiveFileType), IMPORT_EXTENSIONS);
    tx.pick_file(options, |state: &mut State, result, tx| {
        let handle = match result {
            Ok(Some(handle)) => handle,
            Ok(None) => return,
            Err(error) => {
                eprintln!("muninn: the vault file picker failed: {error}");
                state.error = Some(t(TextKey::WebImportFailed).to_owned());
                tx.instant();
                return;
            }
        };
        let name = handle.name().to_owned();
        // Reading and parsing only look at the picked document; the vault is
        // untouched until the poll loop applies the members under the guard.
        spawn(move || match handle.read_bytes() {
            Ok(bytes) => match transfer::read_archive(&bytes, Some(&name)) {
                Ok(entries) => Pending::Import(entries),
                Err(error) => {
                    eprintln!("muninn: the picked file is not a vault archive: {error}");
                    Pending::Error(t(TextKey::WebImportUnreadable))
                }
            },
            Err(error) => {
                eprintln!("muninn: the picked vault archive could not be read: {error}");
                Pending::Error(t(TextKey::WebImportUnreadable))
            }
        });
    });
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
pub(crate) fn busy() -> bool {
    ACTIVE.load(Ordering::SeqCst) > 0
}

/// Apply every outcome the picker workers finished. Returns whether anything
/// the person can see changed, so the caller can ask for a frame.
///
/// The import arm is the browser's ordering: write the members through the
/// store the save guard handed back, then re-index. An unsafe member path or a
/// failed read refuses before anything is written.
pub(crate) fn drain(state: &mut State) -> bool {
    let pending = {
        let mut queue = PENDING.lock().unwrap_or_else(|e| e.into_inner());
        std::mem::take(&mut *queue)
    };
    let mut changed = false;
    for outcome in pending {
        changed = true;
        match outcome {
            Pending::Notice(notice) => state.notice = Some(notice.to_owned()),
            Pending::Error(error) => state.error = Some(error.to_owned()),
            Pending::Import(entries) => apply_import(state, &entries),
        }
    }
    changed
}

/// Run the save guard, write a parsed archive, then re-index the vault.
fn apply_import(state: &mut State, entries: &[ArchiveEntry]) {
    let store = match state.begin_vault_import() {
        Ok(store) => store,
        Err(error) => {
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
        (Ok(_), Ok(())) => state.notice = Some(t(TextKey::WebImportDone).to_owned()),
        (Err(error), _) => {
            eprintln!("muninn: vault import failed: {error}");
            state.error = Some(t(TextKey::WebImportFailed).to_owned());
        }
        (Ok(_), Err(error)) => state.error = Some(error.message().to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use muninn_core::testing::TempVault;
    use muninn_ui::{PaletteAction, PaletteItem, State};
    use rune::{Env, FileDialogKind, FileHandle, Runtime};

    use super::*;

    const PIC: &[u8] = b"\x89PNG-not-really-a-picture";

    // The picker hooks and the worker-result queue are process globals, so every
    // test that drives the phone's `poll` holds one lock (`test_support::phone_lock`)
    // and starts with an empty queue. Another runtime's poll would otherwise drain
    // this test's finished worker into its own state and the status line would be
    // lost: that is the macOS CI failure, reproduced on Linux by framing a second
    // runtime beside the exporter.
    fn serial() -> std::sync::MutexGuard<'static, ()> {
        let guard = crate::test_support::phone_lock();
        PENDING.lock().unwrap_or_else(|e| e.into_inner()).clear();
        guard
    }

    /// A headless phone window over a temporary vault: the shared UI's view at
    /// the 360 dp floor with this host's poll wrapper installed.
    struct Phone {
        rt: Runtime<State>,
    }

    impl Phone {
        fn open(tmp: &TempVault, label: &str) -> Self {
            Self::over(State::with_state_home(
                tmp.path().to_path_buf(),
                tmp.path().with_extension(format!("state-{label}")),
            ))
        }

        /// The headless phone over `state`: the shared UI's view at the 360 dp
        /// floor, with this host's poll wrapper installed and one frame drawn.
        fn over(state: State) -> Self {
            let mut rt = Runtime::new(state, muninn_ui::view, (360.0, 800.0), Env::new(true, 2.0));
            rt.poll = Some(crate::poll);
            rt.frame(0.0);
            Self { rt }
        }

        /// Run frames until a status line lands, or fail after a wall-clock bound.
        ///
        /// The bound is time, not frames: the worker is a real thread, and a frame
        /// costs ~100 ms on a slow debug CI image and ~1 ms here, so a frame count
        /// gives the worker wildly different room per platform. The message names
        /// the stage that stalled instead of only the symptom.
        fn pump(&mut self, step: &str) {
            let deadline = std::time::Instant::now() + Duration::from_secs(30);
            loop {
                self.rt.frame(1.0 / 60.0);
                if self.rt.state.notice.is_some() || self.rt.state.error.is_some() {
                    return;
                }
                assert!(
                    std::time::Instant::now() < deadline,
                    "the {step} never reported a status line: worker_still_running={}, \
                     queued_outcomes={}, picker_still_open={:?}",
                    busy(),
                    PENDING.lock().unwrap_or_else(|e| e.into_inner()).len(),
                    self.rt.file_dialog().map(|(kind, _)| kind),
                );
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    }

    fn seeded() -> TempVault {
        let tmp = TempVault::new(&[
            ("Welcome.md", "# Welcome\n\nSee ![[assets/pic.png]].\n"),
            ("Projects/Plan.md", "# Plan\n"),
        ]);
        std::fs::create_dir_all(tmp.path().join("assets")).expect("assets folder");
        std::fs::write(tmp.path().join("assets/pic.png"), PIC).expect("attachment");
        tmp
    }

    #[test]
    fn installed_hooks_offer_the_two_palette_rows() {
        let _serial = serial();
        install();
        assert!(
            muninn_ui::vault_transfer::available(),
            "the host registered its SAF pickers"
        );
        let tmp = TempVault::new(&[("A.md", "# A\n")]);
        let mut phone = Phone::open(&tmp, "palette");
        phone.rt.state.open_palette();
        let items = phone.rt.state.palette_items();
        assert!(items.contains(&PaletteItem::Action(PaletteAction::ExportVault)));
        assert!(items.contains(&PaletteItem::Action(PaletteAction::ImportVault)));
    }

    /// The phone's whole path, headless: the palette row opens the save picker,
    /// the worker writes the archive into the answered document, the same bytes
    /// answer an import picker in a fresh vault, and the notes and attachment
    /// come back.
    #[test]
    fn a_picked_export_imports_into_a_fresh_vault() {
        let _serial = serial();
        install();
        let source = seeded();
        let mut from = Phone::open(&source, "source");
        from.rt.update(|state, tx| assert!(state.export_vault(tx)));
        assert_eq!(
            from.rt.file_dialog().map(|(kind, _)| kind),
            Some(FileDialogKind::Save),
            "export asks for a save document"
        );
        assert!(
            from.rt.file_dialog_handles(),
            "the save picker answers with a SAF handle"
        );
        let sink = FileHandle::from_bytes(ARCHIVE_NAME, Vec::new());
        from.rt
            .resolve_file_dialog_handle(Some(sink.clone()))
            .expect("answer the save picker");
        from.pump("export");
        assert_eq!(
            from.rt.state.notice.as_deref(),
            Some(t(TextKey::VaultExportDone)),
            "the export reports a saved archive: {:?}",
            from.rt.state.error
        );
        let archive = sink
            .read_bytes()
            .expect("the picked document holds the zip");
        assert!(
            archive.starts_with(b"PK\x03\x04"),
            "the picked document is a zip archive"
        );

        let target = TempVault::new(&[("Only.md", "# Only\n")]);
        let mut into = Phone::open(&target, "target");
        into.rt.update(|state, tx| assert!(state.import_vault(tx)));
        assert_eq!(
            into.rt.file_dialog().map(|(kind, _)| kind),
            Some(FileDialogKind::Open),
            "import asks for an open document"
        );
        into.rt
            .resolve_file_dialog_handle(Some(FileHandle::from_bytes("muninn-vault.zip", archive)))
            .expect("answer the open picker");
        into.pump("import");
        assert_eq!(
            into.rt.state.notice.as_deref(),
            Some(t(TextKey::WebImportDone)),
            "the import reports the re-index: {:?}",
            into.rt.state.error
        );

        assert_eq!(
            std::fs::read(target.path().join("assets/pic.png")).expect("the attachment landed"),
            PIC,
            "attachment bytes survive the pickers"
        );
        assert!(into.rt.state.vault.resolve("Welcome").is_some());
        assert!(into.rt.state.vault.resolve("Plan").is_some());
        assert!(
            into.rt.state.vault.resolve("Only").is_some(),
            "an import adds files; it does not delete ones the archive omits"
        );
        let welcome = into.rt.state.vault.resolve("Welcome").expect("Welcome");
        let attachments = into
            .rt
            .state
            .vault
            .attachments(&into.rt.state.vault.note(welcome).source, welcome);
        assert!(
            attachments
                .iter()
                .any(|attachment| attachment.name == "pic.png"),
            "the attachment embed resolves after the import: {attachments:?}"
        );
        // The store the guard handed over is the target vault's own.
        assert_eq!(
            into.rt.state.vault.store().root(),
            target.path(),
            "the import wrote through the open vault"
        );
    }

    #[test]
    fn a_cancelled_export_changes_nothing() {
        let _serial = serial();
        install();
        let source = TempVault::new(&[("A.md", "# A\n")]);
        let mut phone = Phone::open(&source, "cancelled");
        phone.rt.update(|state, tx| assert!(state.export_vault(tx)));
        phone
            .rt
            .resolve_file_dialog_handle(None)
            .expect("cancel the save picker");
        phone.rt.frame(1.0 / 60.0);
        assert!(phone.rt.state.notice.is_none());
        assert!(
            phone.rt.state.error.is_none(),
            "cancelling is not a failure"
        );
    }
}
