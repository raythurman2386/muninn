//! The vault's stored-zip archive: export and import over [`muninn_core::VaultStore`].
//!
//! Both directions are pure store work, so every front end shares one codec:
//! the browser's OPFS mirror, the phone's app-private folder and the headless
//! tests all walk the same files and speak the same archive. A host supplies
//! only the bytes' journey (a download, a SAF save picker, a test fixture);
//! [`transfer`] owns the archive and [`zip`] owns the stored-zip container.
//!
//! Nothing here decides *when* an import may land. The shared UI runs the
//! ordinary save guard first (a clean vault only) and re-indexes afterwards
//! through `muninn_ui::vault_transfer`; this crate owns only the bytes and
//! read-only pre-import inspection helpers.

#![forbid(unsafe_code)]

pub mod transfer;
pub mod zip;

pub use transfer::{
    ArchiveEntry, ExportOptions, ImportChange, ImportChangeKind, ImportPreview, TransferError,
    changed_paths, export_entries, export_entries_with_options, export_zip,
    export_zip_with_options, preview_import, read_archive, safe_rel, write_archive,
};
pub use zip::{MAX_ENTRIES, ZipEntry, ZipError};
