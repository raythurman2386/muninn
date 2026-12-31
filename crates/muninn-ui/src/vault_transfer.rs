//! The host seam for vault export and import (#240 slice 6e, #468).
//!
//! The palette rows and the import guard are shared UI; the file picker, the
//! download and the archive bytes are the host's. A host registers two
//! one-shot callbacks at boot before the first frame, and the palette offers
//! the two rows only while a host has them. The browser (`muninn-web`) and the
//! Android app (`muninn-android`) both install them; the desktop registers
//! nothing, keeps the whole filesystem it already has, and its palette is
//! unchanged.
//!
//! Each callback takes the frame's [`rune::Tx`] because a document-picker host
//! needs it: Android asks Rune for a single-file Storage Access Framework
//! picker (`Tx::pick_save_file` / `Tx::pick_file`), whose answer arrives in a
//! later frame. A host with its own in-page picker ignores the transaction and
//! parks the result for its poll loop (the browser).
//!
//! The import posture is the ordinary save guard. [`State::begin_vault_import`]
//! refuses while the open note, board or kanban still holds unsaved edits or an
//! unresolved conflict, an import never writes over work the vault has not
//! persisted, and [`State::finish_vault_import`] re-indexes through the same
//! `install_store` path the browser boot uses (slice 6a/6b).
//!
//! Before writing a picked archive, a host should use
//! `muninn_transfer::preview_import` / `changed_paths` against the store this
//! guard returns to confirm additions and overwrites, and may keep
//! `muninn_transfer::export_zip` of the current vault as a pre-import snapshot.
//! Default exports omit `.muninn-trash` and preserve locked-note envelopes,
//! attachments and empty folders.

use std::sync::Arc;
use std::sync::OnceLock;

use muninn_core::VaultStore;
use muninn_i18n::{Key as TextKey, t};
use rune::Tx;

use crate::State;

/// The host callbacks the palette's two vault actions need.
///
/// Both receive the frame's transaction so a host can open Rune's file dialog
/// (Android's single-file SAF pickers). Export only reads, so a read-only host
/// tab may use it; import is the host's guard to refuse.
#[derive(Clone, Copy, Debug)]
pub struct VaultTransferHooks {
    /// Start the archive export.
    pub export: fn(&mut Tx),
    /// Open the host's file picker for an import. The picked bytes reach the
    /// shared UI through the host's next poll, which calls
    /// [`State::begin_vault_import`].
    pub import: fn(&mut State, &mut Tx),
}

static HOOKS: OnceLock<VaultTransferHooks> = OnceLock::new();

/// Register this session's host callbacks. The first registration wins; a
/// host boots once.
pub fn install(hooks: VaultTransferHooks) {
    let _ = HOOKS.set(hooks);
}

/// Whether a host can export and import in this session.
#[must_use]
pub fn available() -> bool {
    HOOKS.get().is_some()
}

fn request_export(tx: &mut Tx) -> bool {
    HOOKS.get().map(|hooks| (hooks.export)(tx)).is_some()
}

fn request_import(state: &mut State, tx: &mut Tx) -> bool {
    HOOKS.get().map(|hooks| (hooks.import)(state, tx)).is_some()
}

/// Why an import could not be applied.
///
/// The reason is deliberately coarse: the host logs the store's own error, and
/// the status bar says which user action is needed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VaultImportError {
    /// The open note, board or kanban still has unsaved edits, or a conflict is
    /// waiting for a resolution. Nothing was written.
    Dirty,
    /// A sync run owns the vault right now; retry when it finishes.
    SyncRunning,
    /// The archive's files were written but the vault could not be re-indexed.
    Reload,
}

impl VaultImportError {
    /// The catalogued status line for this refusal.
    #[must_use]
    pub fn message(self) -> &'static str {
        t(match self {
            VaultImportError::Dirty => TextKey::WebImportRefusedDirty,
            VaultImportError::SyncRunning => TextKey::SyncStatusWaitForRun,
            VaultImportError::Reload => TextKey::WebImportFailed,
        })
    }
}

/// Safe vault-relative path validation for headless CLI commands that live in
/// `muninn-app` (which cannot depend on `muninn-transfer` by the layering rule).
#[must_use]
pub fn archive_safe_rel(rel: &str) -> Option<String> {
    muninn_transfer::safe_rel(rel)
}

/// Export the vault archive bytes for the headless `--export-zip` command.
pub fn export_archive_bytes(store: &dyn VaultStore) -> Result<Vec<u8>, String> {
    muninn_transfer::export_zip(store).map_err(|error| error.to_string())
}

/// Read archive entries for CLI tests and hosts without naming the transfer
/// crate from a crate outside the allowed dependency edge.
pub fn read_archive_entries(
    bytes: &[u8],
    picked_name: Option<&str>,
) -> Result<Vec<muninn_transfer::ArchiveEntry>, String> {
    muninn_transfer::read_archive(bytes, picked_name).map_err(|error| error.to_string())
}

impl State {
    /// Start a vault export through the registered host.
    ///
    /// The transaction is passed through so a document-picker host can open a
    /// save dialog; a host that answers in page ignores it.
    pub fn export_vault(&mut self, tx: &mut Tx) -> bool {
        if request_export(tx) {
            return true;
        }
        self.error = Some(t(TextKey::WebExportUnavailable).to_owned());
        false
    }

    /// Ask the registered host to open its file picker for an import.
    pub fn import_vault(&mut self, tx: &mut Tx) -> bool {
        if request_import(self, tx) {
            return true;
        }
        self.error = Some(t(TextKey::WebImportUnavailable).to_owned());
        false
    }

    /// Refuse while the vault is dirty and hand back the store an import may
    /// write through.
    ///
    /// The check is the save guard's own state: [`State::dirty`], pending
    /// Properties edits, the open board's unsaved status,
    /// [`State::kanban_dirty`] and an unresolved [`State::conflict`]. An
    /// import does not autosave implicitly: the notice
    /// tells the user to save or discard first, so the archived bytes never
    /// land on top of edits the vault has not persisted. Once the vault is
    /// clean, autosave or `⌘S` has already written the buffer through the same
    /// guarded store path.
    pub fn begin_vault_import(&mut self) -> Result<Arc<dyn VaultStore>, VaultImportError> {
        if self.conflict.is_some()
            || self.dirty()
            || self.properties_edit_pending()
            || self.board_dirty()
            || self.kanban_dirty()
            || self.has_parked_drafts()
        {
            return Err(VaultImportError::Dirty);
        }
        if self.sync_is_running() {
            return Err(VaultImportError::SyncRunning);
        }
        Ok(self.vault.store())
    }

    /// Re-index the vault after the host wrote an archive's files through
    /// `store`. This is the same install the browser boot uses, so the sidebar,
    /// graph, boards and the first note all match a fresh scan.
    pub fn finish_vault_import(
        &mut self,
        store: Arc<dyn VaultStore>,
    ) -> Result<(), VaultImportError> {
        self.install_store(store)
            .map_err(|_| VaultImportError::Reload)
    }
}
