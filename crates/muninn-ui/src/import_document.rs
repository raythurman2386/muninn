//! #189: documents become Markdown notes, converted off the UI thread.
//!
//! One import at a time runs the bounded snapshot conversion on a `std::thread` and
//! reports back through an `mpsc` channel, drained in [`crate::poll`]. The
//! convert step is pure, so a parser panic costs that import, never the
//! window. Writing happens on the UI thread after a successful conversion:
//! the note, its images and the source document land in the current folder
//! through the vault's store (exclusive creates, so nothing existing is
//! overwritten), and a failure removes what this import already wrote so the
//! vault is left as it was.

use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use muninn_core::VaultStore;
use muninn_i18n::{
    Key as TextKey, could_not_create_note, could_not_import_into, import_body_too_large,
    import_document_notice, import_encrypted, import_failed, import_io, import_malformed,
    import_missing_part, import_needs_ocr, import_ocr_failed, import_progress,
    import_resource_limit, import_too_large, import_unsupported, t,
};
use muninn_import::{Converted, ImportError};
use rune::{FileDialogOptions, Tx};

use crate::Mode;
use crate::State;

/// Extensions `anydoc` converts into a note. PDFs convert here too: a dropped
/// PDF is a document, not an opaque attachment.
pub const DOCUMENT_EXTENSIONS: &[&str] = &[
    "doc", "docm", "docx", "odt", "ods", "odp", "pdf", "ppt", "pptm", "pptx", "rtf", "epub", "xls",
    "xlsb", "xlsm", "xlsx", "csv",
];

/// The import chord as this platform labels it (`⌘I` / `Ctrl+I`).
pub(crate) const IMPORT_CHORD: &str = if cfg!(target_os = "macos") {
    "⌘I"
} else {
    "Ctrl+I"
};

/// How often `poll` checks a conversion in flight. The worker wakes the window
/// by finishing; this only keeps a resting window looking while it runs.
pub(crate) const IMPORT_WAKE: Duration = Duration::from_millis(120);

/// One document waiting to convert, with the folder chosen when it was
/// queued. The folder does not follow a later note selection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ImportQueueItem {
    pub path: PathBuf,
    pub folder: String,
    /// Vault that owned the queue when this item was accepted.
    pub vault: PathBuf,
}

/// What the worker sends back to the UI thread.
pub(crate) enum ImportMessage {
    Converted {
        path: PathBuf,
        folder: String,
        name: String,
        converted: Converted,
        /// The bounded source snapshot classified and parsed by the worker.
        source_bytes: Vec<u8>,
        /// True when the result came from the scanned-PDF OCR fallback.
        from_ocr: bool,
    },
    Failed {
        name: String,
        error: ImportError,
    },
    /// The parser panicked. The unwind was caught on the worker thread.
    Panicked {
        name: String,
    },
    /// Scanned-page OCR is still running.
    Progress {
        done: u32,
        total: u32,
    },
    /// OCR was admitted but could not produce usable text.
    OcrFailed {
        name: String,
    },
    /// Cancel stopped OCR before the note was written.
    Cancelled,
}

impl State {
    /// Ask the desktop for one document through Rune's Open dialog.
    ///
    /// A desktop without an XDG FileChooser portal (or a build without the
    /// `native-file-dialog` feature) answers with an error; the status bar
    /// turns that into the drag-and-drop fallback instead of showing the
    /// platform's message. Cancelling changes nothing.
    pub fn open_import_document(&mut self, tx: &mut Tx) {
        let options = FileDialogOptions {
            title: t(TextKey::ImportDialogTitle).to_owned(),
            ..Default::default()
        }
        .filter(t(TextKey::ImportDialogFilterDocuments), DOCUMENT_EXTENSIONS);
        tx.open_file(options, |s: &mut State, result, _| match result {
            Ok(Some(path)) => {
                let _ = s.import_files(&[path]);
            }
            Ok(None) => {}
            Err(_) => {
                s.notice = None;
                s.error = Some(t(TextKey::ErrorImportDialogUnavailable).to_owned());
            }
        });
    }

    /// Whether a conversion is running or queued. The window keeps polling
    /// while this is true so a result does not wait for the next input.
    #[must_use]
    pub fn import_busy(&self) -> bool {
        self.import_inbox.is_some() || !self.import_queue.is_empty()
    }

    /// Queue `path` for conversion into `folder`, starting the worker when
    /// nothing else is in flight.
    pub(crate) fn queue_import(&mut self, path: PathBuf, folder: String) {
        let vault = self.vault.root.clone();
        self.import_queue.push(ImportQueueItem {
            path,
            folder,
            vault,
        });
        self.start_next_import();
    }

    /// Start the next queued document unless one is already converting.
    fn start_next_import(&mut self) {
        if self.import_inbox.is_some() {
            return;
        }
        while let Some(item) = self.import_queue.first().cloned() {
            self.import_queue.remove(0);
            if !crate::state::same_path(&item.vault, &self.vault.root) {
                continue;
            }
            let name = file_name(&item.path);
            self.notice = Some(import_progress(&name));

            let (sender, receiver) = mpsc::channel();
            self.import_inbox = Some(receiver);
            self.import_vault = Some(item.vault.clone());
            self.import_active_name = Some(name.clone());
            self.import_cancel.store(false, Ordering::SeqCst);
            self.import_ocr_active.store(false, Ordering::SeqCst);
            let cancel = Arc::clone(&self.import_cancel);
            let ocr_active = Arc::clone(&self.import_ocr_active);
            let ocr = self.settings.recognize_text_in_images
                && self.ocr_model_health() == muninn_ocr::ModelHealth::Ok;
            let model_dir = muninn_ocr::model_dir(&self.state_home);
            let panic_name = name.clone();
            thread::spawn(move || {
                // A parser or OCR panic is one failed import: catch the unwind,
                // then let the default hook print the panic like any other
                // thread. The window and the vault are untouched.
                let outcome =
                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> ImportMessage {
                        let source_bytes = match muninn_import::read_source(&item.path) {
                            Ok(bytes) => bytes,
                            Err(error) => {
                                return ImportMessage::Failed {
                                    name: name.clone(),
                                    error,
                                };
                            }
                        };
                        match muninn_import::convert_bytes(&source_bytes, &item.path) {
                            Ok(converted) => ImportMessage::Converted {
                                path: item.path.clone(),
                                folder: item.folder.clone(),
                                name: name.clone(),
                                converted,
                                source_bytes,
                                from_ocr: false,
                            },
                            Err(ImportError::NeedsOcr { pages, page_count }) if ocr => ocr_import(
                                &item,
                                &name,
                                source_bytes,
                                &pages,
                                page_count,
                                &model_dir,
                                &cancel,
                                &ocr_active,
                                &sender,
                            ),
                            Err(error) => ImportMessage::Failed {
                                name: name.clone(),
                                error,
                            },
                        }
                    }));
                let message = outcome.unwrap_or(ImportMessage::Panicked { name: panic_name });
                let _ = sender.send(message);
            });
            return;
        }
    }

    /// Drop pending and active imports when the vault behind them is replaced.
    pub(crate) fn cancel_imports_for_switch(&mut self) {
        if self.import_busy() {
            self.notice = None;
        }
        self.import_cancel.store(true, Ordering::SeqCst);
        self.import_ocr_active.store(false, Ordering::SeqCst);
        self.import_inbox = None;
        self.import_queue.clear();
        self.import_vault = None;
        self.import_active_name = None;
    }

    fn import_vault_matches(&self) -> bool {
        self.import_vault
            .as_deref()
            .is_none_or(|vault| crate::state::same_path(vault, &self.vault.root))
    }

    /// Stop a scanned-PDF OCR import. The current page may still finish.
    pub fn cancel_import(&mut self) {
        self.import_cancel.store(true, Ordering::SeqCst);
    }

    /// True only while the active import is running OCR pages, where Escape
    /// cancellation has an effect. Plain document conversions do not read
    /// `import_cancel`, so Escape stays available to the page behind them.
    #[must_use]
    pub(crate) fn import_cancellable(&self) -> bool {
        self.import_busy() && self.import_ocr_active.load(Ordering::SeqCst)
    }

    /// Drain finished conversions. Called once per frame from [`crate::poll`].
    pub(crate) fn poll_import(&mut self) -> bool {
        let mut messages = Vec::new();
        let mut disconnected = false;
        if let Some(inbox) = self.import_inbox.as_ref() {
            loop {
                match inbox.try_recv() {
                    Ok(message) => messages.push(message),
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        disconnected = true;
                        break;
                    }
                }
            }
        }
        if messages.is_empty() {
            if !disconnected {
                return false;
            }
            // The worker vanished without a terminal message: free the slot
            // and tell the user which import failed instead of leaving stale
            // progress text behind.
            let name = self.import_active_name.take();
            let matches = self.import_vault_matches();
            self.import_inbox = None;
            self.import_ocr_active.store(false, Ordering::SeqCst);
            self.import_vault = None;
            if matches {
                self.notice = None;
                if let Some(name) = name {
                    self.error = Some(import_failed(&name));
                }
            }
            self.start_next_import();
            return true;
        }
        let matches_vault = self.import_vault_matches();
        let mut finished = false;
        for message in messages {
            match message {
                ImportMessage::Progress { done, total } => {
                    if matches_vault {
                        self.notice =
                            Some(format!("{} {done}/{total}", t(TextKey::ImportOcrProgress)));
                    }
                }
                ImportMessage::Converted {
                    path,
                    folder,
                    name,
                    converted,
                    source_bytes,
                    from_ocr,
                } => {
                    self.import_inbox = None;
                    self.import_ocr_active.store(false, Ordering::SeqCst);
                    if matches_vault {
                        if from_ocr
                            && (self.import_cancel.load(Ordering::SeqCst)
                                || !self.settings.recognize_text_in_images)
                        {
                            self.notice = None;
                            self.error = Some(t(TextKey::ImportOcrCancelled).to_owned());
                        } else {
                            self.finish_import(&folder, &name, converted, &source_bytes);
                        }
                    } else {
                        self.notice = None;
                    }
                    let _ = (path, name);
                    finished = true;
                }
                ImportMessage::Failed { name, error } => {
                    self.import_inbox = None;
                    if matches_vault {
                        self.notice = None;
                        self.error = Some(import_error_text(&name, &error));
                    }
                    finished = true;
                }
                ImportMessage::Panicked { name } => {
                    self.import_inbox = None;
                    if matches_vault {
                        self.notice = None;
                        self.error = Some(import_failed(&name));
                    }
                    finished = true;
                }
                ImportMessage::OcrFailed { name } => {
                    self.import_inbox = None;
                    if matches_vault {
                        self.notice = None;
                        self.error = Some(import_ocr_failed(&name));
                    }
                    finished = true;
                }
                ImportMessage::Cancelled => {
                    self.import_inbox = None;
                    if matches_vault {
                        self.notice = None;
                        self.error = Some(t(TextKey::ImportOcrCancelled).to_owned());
                    }
                    finished = true;
                }
            }
        }
        if finished {
            self.import_ocr_active.store(false, Ordering::SeqCst);
            self.import_vault = None;
            self.import_active_name = None;
            self.start_next_import();
        }
        true
    }

    /// Write one converted document beside the current note: the note itself,
    /// one file per embedded image and the original source, then select it.
    fn finish_import(
        &mut self,
        folder: &str,
        name: &str,
        converted: Converted,
        source_bytes: &[u8],
    ) {
        self.flush();
        if self.dirty() {
            self.notice = None;
            self.error = Some(t(TextKey::ErrorSaveNoteBeforeImport).to_owned());
            return;
        }
        let store = self.vault.store();
        let root = self.vault.root.clone();
        let dir = if folder.is_empty() {
            root.clone()
        } else {
            root.join(folder)
        };
        if let Err(error) = prepare_import_dir(store.as_ref(), &root, &dir) {
            self.notice = None;
            self.error = Some(could_not_import_into(dir.display(), error));
            return;
        }

        // Reserve a name per written file before touching disk, so a second
        // file in the same import cannot collide with the first, and an
        // existing file is never overwritten.
        let mut reserved = HashSet::new();
        let mut assets = Vec::with_capacity(converted.assets.len());
        for asset in converted.assets {
            let written = unique_name(store.as_ref(), &dir, &asset.file_name, &mut reserved);
            assets.push((written, asset.bytes));
        }
        let source_name = unique_name(store.as_ref(), &dir, &converted.source_name, &mut reserved);

        let title = document_title(&converted.markdown, name);
        let mut body = converted.markdown.trim_end().to_owned();
        body.push_str("\n\n");
        for (written, _) in &assets {
            body.push_str(&format!("![[{written}]]\n"));
        }
        body.push_str(&format!("![[{source_name}]]\n"));

        let note_path = match self.vault.create_note_with_body_in(&title, folder, &body) {
            Ok(path) => path,
            Err(error) => {
                self.notice = None;
                self.error = Some(could_not_create_note(error));
                return;
            }
        };

        let mut written_files: Vec<PathBuf> = Vec::new();
        let mut write_failed = None;
        for (written, bytes) in &assets {
            let path = dir.join(written);
            match store.create_new(&path, bytes) {
                Ok(()) => written_files.push(path),
                Err(error) => {
                    write_failed = Some(error);
                    break;
                }
            }
        }
        if write_failed.is_none() {
            let path = dir.join(&source_name);
            match store.create_new(&path, source_bytes) {
                Ok(()) => written_files.push(path),
                Err(error) => write_failed = Some(error),
            }
        }
        if let Some(error) = write_failed {
            // Undo this import's writes: the note and every asset that already
            // landed. A failure before the source copy means the vault is as
            // it was.
            let _ = store.remove_file(&note_path);
            for path in &written_files {
                let _ = store.remove_file(path);
            }
            self.notice = None;
            self.error = Some(could_not_import_into(dir.display(), error));
            return;
        }

        self.reload(Some(note_path));
        self.mode = Mode::Editor;
        self.focus_editor();
        let end = self.editor.text.len();
        self.editor.anchor = end;
        self.editor.focus = end;
        self.notice = Some(import_document_notice(&title));
        self.trace_log(
            "import-document",
            &format!("source={name} assets={} folder={folder}", assets.len()),
        );
    }
}

/// OCR a scanned PDF on the import worker. Progress is sent as pages finish.
#[allow(clippy::too_many_arguments)]
fn ocr_import(
    item: &ImportQueueItem,
    name: &str,
    source_bytes: Vec<u8>,
    pages: &[u32],
    page_count: u32,
    model_dir: &Path,
    cancel: &AtomicBool,
    ocr_active: &AtomicBool,
    sender: &mpsc::Sender<ImportMessage>,
) -> ImportMessage {
    let reader = match muninn_ocr::OcrsReader::from_model_dir(model_dir) {
        Ok(reader) => reader,
        Err(_) => {
            return ImportMessage::OcrFailed {
                name: name.to_owned(),
            };
        }
    };
    ocr_active.store(true, Ordering::SeqCst);
    let result = muninn_ocr::ocr_pdf(
        &source_bytes,
        pages,
        page_count,
        &reader,
        cancel,
        |done, total| {
            let _ = sender.send(ImportMessage::Progress { done, total });
        },
    );
    ocr_active.store(false, Ordering::SeqCst);
    match result {
        Ok(_) if cancel.load(Ordering::SeqCst) => ImportMessage::Cancelled,
        Ok(text) if text.markdown.len() > muninn_import::MAX_BODY_BYTES => ImportMessage::Failed {
            name: name.to_owned(),
            error: ImportError::BodyTooLarge {
                size: text.markdown.len(),
                limit: muninn_import::MAX_BODY_BYTES,
            },
        },
        Ok(text) if !text.markdown.trim().is_empty() => ImportMessage::Converted {
            path: item.path.clone(),
            folder: item.folder.clone(),
            name: name.to_owned(),
            converted: Converted {
                markdown: text.markdown,
                assets: Vec::new(),
                source_name: name.to_owned(),
                skipped_assets: 0,
            },
            source_bytes,
            from_ocr: true,
        },
        Ok(_) => ImportMessage::OcrFailed {
            name: name.to_owned(),
        },
        Err(muninn_ocr::PdfOcrError::Cancelled) => ImportMessage::Cancelled,
        Err(_) => ImportMessage::OcrFailed {
            name: name.to_owned(),
        },
    }
}

/// The first `# ` heading, else the source file stem.
fn document_title(markdown: &str, source_name: &str) -> String {
    markdown
        .lines()
        .find_map(|line| line.strip_prefix("# "))
        .map(str::trim)
        .filter(|title| !title.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| {
            Path::new(source_name)
                .file_stem()
                .and_then(|stem| stem.to_str())
                .map(str::to_owned)
                .filter(|stem| !stem.is_empty())
                .unwrap_or_else(|| "Untitled".to_owned())
        })
}

/// The display name for a path, lossy for non-UTF-8 names.
fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

/// The vault root itself, or a path contained in it through real folders and
/// existing symlinks only (delegating the canonical check to `doc_sync`).
fn allowed_import_dir(root: &Path, dir: &Path) -> bool {
    dir == root || crate::doc_sync::inside_vault(root, dir)
}

/// Create the import folder through the store, refusing a path outside the
/// vault before and after creation (a symlink could be swapped in between).
fn prepare_import_dir(store: &dyn VaultStore, root: &Path, dir: &Path) -> io::Result<()> {
    let check = || -> io::Result<()> {
        if allowed_import_dir(root, dir) {
            Ok(())
        } else {
            Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "the import folder is outside the vault",
            ))
        }
    };
    check()?;
    store.create_dir_all(dir)?;
    check()
}

/// `<stem>.<ext>` or `<stem> 2.<ext>`, skipping names already in the store or
/// reserved by this import. The comparison is case-insensitive so a vault on
/// a case-insensitive filesystem never gets two names that collide there.
fn unique_name(
    store: &dyn VaultStore,
    dir: &Path,
    name: &str,
    reserved: &mut HashSet<String>,
) -> String {
    let (stem, extension) = match name.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() => (stem, format!(".{extension}")),
        _ => (name, String::new()),
    };
    let mut n = 1;
    loop {
        let candidate = if n == 1 {
            name.to_owned()
        } else {
            format!("{stem} {n}{extension}")
        };
        // `symlink_metadata` also counts a symlink entry as taken, so a
        // dangling link is never chosen and then failed on create.
        if store.symlink_metadata(&dir.join(&candidate)).is_err()
            && reserved.insert(candidate.to_lowercase())
        {
            return candidate;
        }
        n += 1;
    }
}

/// One `ImportError` as the status line's sentence.
pub(crate) fn import_error_text(name: &str, error: &ImportError) -> String {
    match error {
        ImportError::Unsupported => import_unsupported(name),
        ImportError::NeedsOcr { pages, page_count } => format!(
            "{} {}",
            import_needs_ocr(name, pages, *page_count),
            t(TextKey::ImportNeedsOcrHint)
        ),
        ImportError::Encrypted => import_encrypted(name),
        ImportError::Malformed { .. } => import_malformed(name),
        ImportError::ResourceLimit => import_resource_limit(name),
        ImportError::MissingPart { .. } => import_missing_part(name),
        ImportError::Io => import_io(name),
        ImportError::TooLarge { size, limit } => import_too_large(name, *size, *limit),
        ImportError::BodyTooLarge { size, limit } => import_body_too_large(name, *size, *limit),
        // `Other` and any future variant: the parser's own text is a
        // diagnostic, not copy, so the catalog's generic sentence stands in.
        _ => import_failed(name),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_import_error_maps_to_a_sentence_naming_the_file() {
        let errors = [
            ImportError::Unsupported,
            ImportError::NeedsOcr {
                pages: vec![4],
                page_count: 8,
            },
            ImportError::Encrypted,
            ImportError::Malformed {
                part: Some("word/document.xml".into()),
            },
            ImportError::ResourceLimit,
            ImportError::MissingPart {
                part: "word/document.xml".into(),
            },
            ImportError::Io,
            ImportError::TooLarge {
                size: 60 * 1024 * 1024,
                limit: 50 * 1024 * 1024,
            },
            ImportError::BodyTooLarge {
                size: 12 * 1024 * 1024,
                limit: 10 * 1024 * 1024,
            },
            ImportError::Other("parser detail".into()),
        ];
        for error in errors {
            let text = import_error_text("report.docx", &error);
            assert!(
                text.starts_with("Could not import report.docx:"),
                "{error:?} produced {text:?}"
            );
            assert!(text.ends_with('.'), "{error:?} produced {text:?}");
        }
    }

    #[test]
    fn a_title_prefers_the_first_h1_then_the_stem() {
        assert_eq!(
            document_title("# First\n\n## Second\n", "stem.docx"),
            "First"
        );
        assert_eq!(document_title("## Only two\n", "stem.docx"), "stem");
        assert_eq!(document_title("#   \n", "stem.docx"), "stem");
    }

    #[test]
    fn unique_names_never_reuse_an_existing_or_reserved_name() {
        let dir = std::env::temp_dir();
        let store = muninn_core::FsStore::new(&dir);
        let mut reserved = HashSet::new();
        let stem = format!("muninn-unique-{}", std::process::id());
        let first = format!("{stem}.png");
        let second = format!("{stem} 2.png");
        let third = format!("{stem} 3.png");
        assert_eq!(unique_name(&store, &dir, &first, &mut reserved), first);
        reserved.insert(second);
        assert_eq!(unique_name(&store, &dir, &first, &mut reserved), third);
    }

    #[test]
    fn finish_import_writes_every_file_through_the_vault_store() {
        let vault = muninn_core::testing::TempVault::new(&[("Home.md", "# Home\n")]);
        let home = vault.path().join("state");
        std::fs::create_dir_all(&home).expect("state");
        let mut state = State::with_state_home(vault.path().to_path_buf(), home);
        let root = PathBuf::from("/muninn-import-logical");
        let store = Arc::new(muninn_core::MemoryStore::new(&root));
        store.put_file("Home.md", b"# Home\n");
        state
            .install_store(Arc::clone(&store) as Arc<dyn VaultStore>)
            .expect("logical store installs");

        state.finish_import(
            "Journal",
            "report.docx",
            Converted {
                markdown: "# Imported Report\n\nBody".to_owned(),
                assets: vec![muninn_import::AssetFile {
                    file_name: "report-image-1.png".to_owned(),
                    bytes: b"PIXELS".to_vec(),
                }],
                source_name: "report.docx".to_owned(),
                skipped_assets: 0,
            },
            b"SOURCE",
        );

        assert!(state.error.is_none(), "{:?}", state.error);
        let note = root.join("Journal/Imported Report.md");
        let body = store.read_to_string(&note).expect("note in store");
        assert!(body.contains("![[report-image-1.png]]"), "{body}");
        assert!(body.contains("![[report.docx]]"), "{body}");
        assert_eq!(
            store
                .read_bytes("Journal/report-image-1.png")
                .expect("asset in store"),
            b"PIXELS"
        );
        assert_eq!(
            store
                .read_bytes("Journal/report.docx")
                .expect("source in store"),
            b"SOURCE"
        );
        assert!(
            state.vault.resolve("Imported Report").is_some(),
            "the store note is indexed after the import"
        );
    }

    #[cfg(unix)]
    #[test]
    fn finish_import_refuses_a_folder_that_leaves_the_vault_through_a_symlink() {
        let vault = muninn_core::testing::TempVault::new(&[("Home.md", "# Home\n")]);
        let outside = muninn_core::testing::TempVault::new(&[]);
        std::os::unix::fs::symlink(outside.path(), vault.path().join("escape")).expect("symlink");
        let home =
            std::env::temp_dir().join(format!("muninn-import-symlink-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).expect("state");
        let mut state = State::with_state_home(vault.path().to_path_buf(), home.clone());
        state.finish_import(
            "escape",
            "report.docx",
            Converted {
                markdown: "# Should not land".to_owned(),
                assets: Vec::new(),
                source_name: "report.docx".to_owned(),
                skipped_assets: 0,
            },
            b"SOURCE",
        );
        assert!(state.error.is_some());
        assert!(!outside.path().join("Should not land.md").exists());
        assert!(!outside.path().join("report.docx").exists());
        let _ = std::fs::remove_dir_all(&home);
    }
    use crate::State;

    #[test]
    fn escape_cancels_only_when_ocr_is_active() {
        let dir = std::env::temp_dir().join(format!("muninn-import-cancel-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("vault dir");
        let mut state = State::with_state_home(dir.clone(), dir.join("state"));
        assert!(!state.import_cancellable());
        let (tx, rx) = mpsc::channel();
        state.import_inbox = Some(rx);
        assert!(!state.import_cancellable());
        state.import_ocr_active.store(true, Ordering::SeqCst);
        assert!(state.import_cancellable());
        drop(tx);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn cancelled_converted_message_does_not_write_a_note() {
        let dir =
            std::env::temp_dir().join(format!("muninn-import-cancel-msg-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("vault dir");
        let mut state = State::with_state_home(dir.clone(), dir.join("state"));
        let (tx, rx) = mpsc::channel();
        state.import_inbox = Some(rx);
        state.import_cancel.store(true, Ordering::SeqCst);
        tx.send(ImportMessage::Converted {
            path: dir.join("source.pdf"),
            folder: String::new(),
            name: "source.pdf".to_owned(),
            converted: Converted {
                markdown: "# Should not land".to_owned(),
                assets: Vec::new(),
                source_name: "source.pdf".to_owned(),
                skipped_assets: 0,
            },
            source_bytes: b"%PDF-1.4".to_vec(),
            from_ocr: true,
        })
        .expect("send");
        assert!(state.poll_import());
        assert!(state.error.is_some());
        assert!(!dir.join("Should not land.md").exists());
        let notes = std::fs::read_dir(&dir)
            .expect("read")
            .flatten()
            .filter(|entry| entry.path().extension().and_then(|ext| ext.to_str()) == Some("md"))
            .count();
        assert_eq!(notes, 0);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn vault_switch_drops_pending_imports_and_refuses_stale_completion() {
        let vault_a = muninn_core::testing::TempVault::new(&[("Home.md", "# Home\n")]);
        let vault_b = muninn_core::testing::TempVault::new(&[("Start.md", "# Start\n")]);
        let home = std::env::temp_dir().join(format!(
            "muninn-import-switch-{}-{}",
            std::process::id(),
            vault_a.path().file_name().unwrap().to_string_lossy()
        ));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).expect("state");
        let mut state = State::with_state_home(vault_a.path().to_path_buf(), home.clone());
        let (tx, rx) = mpsc::channel();
        state.import_inbox = Some(rx);
        state.import_vault = Some(vault_a.path().to_path_buf());
        state.import_active_name = Some("scan.pdf".to_owned());
        tx.send(ImportMessage::Converted {
            path: vault_a.path().join("scan.pdf"),
            folder: String::new(),
            name: "scan.pdf".to_owned(),
            converted: Converted {
                markdown: "# Should not land in B".to_owned(),
                assets: Vec::new(),
                source_name: "scan.pdf".to_owned(),
                skipped_assets: 0,
            },
            source_bytes: b"%PDF-1.4".to_vec(),
            from_ocr: true,
        })
        .expect("send");
        assert!(state.switch_vault(vault_b.path().to_path_buf()));
        assert!(!state.import_busy(), "old import receiver was dropped");
        assert!(!state.poll_import());
        assert!(!vault_b.path().join("Should not land in B.md").exists());
        assert!(!vault_b.path().join("scan.pdf").exists());
        let _ = std::fs::remove_dir_all(home);
    }

    #[test]
    fn ocr_completion_after_recognition_is_disabled_is_discarded() {
        let dir =
            std::env::temp_dir().join(format!("muninn-import-disabled-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("vault dir");
        let mut state = State::with_state_home(dir.clone(), dir.join("state"));
        state.settings.recognize_text_in_images = true;
        let (tx, rx) = mpsc::channel();
        state.import_inbox = Some(rx);
        state.import_vault = Some(state.vault.root.clone());
        state.import_active_name = Some("scan.pdf".to_owned());
        tx.send(ImportMessage::Converted {
            path: dir.join("scan.pdf"),
            folder: String::new(),
            name: "scan.pdf".to_owned(),
            converted: Converted {
                markdown: "# Should not land".to_owned(),
                assets: Vec::new(),
                source_name: "scan.pdf".to_owned(),
                skipped_assets: 0,
            },
            source_bytes: b"%PDF-1.4".to_vec(),
            from_ocr: true,
        })
        .expect("send");
        state.set_recognize_text_in_images(false);
        assert!(state.poll_import());
        assert!(state.error.is_some());
        assert!(!dir.join("Should not land.md").exists());
        assert!(!dir.join("scan.pdf").exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn dirty_editor_blocks_ocr_import_commit() {
        let vault_dir = muninn_core::testing::TempVault::new(&[("Home.md", "# Home\n")]);
        let home = vault_dir.path().join("state");
        std::fs::create_dir_all(&home).expect("state");
        let mut state = State::with_state_home(vault_dir.path().to_path_buf(), home);
        let id = state.vault.resolve("Home").expect("Home");
        state.open_note(id);
        // Make the open note conflict on save so it stays dirty after flush.
        std::fs::write(vault_dir.path().join("Home.md"), "# External change\n")
            .expect("external edit");
        state.editor.replace_text("# Local edit\n");
        state.finish_import(
            "",
            "scan.pdf",
            Converted {
                markdown: "# Imported".to_owned(),
                assets: Vec::new(),
                source_name: "scan.pdf".to_owned(),
                skipped_assets: 0,
            },
            b"%PDF-1.4",
        );
        let expected = t(TextKey::ErrorSaveNoteBeforeImport);
        assert_eq!(state.error.as_deref(), Some(expected));
        assert!(!vault_dir.path().join("Imported.md").exists());
        assert!(!vault_dir.path().join("scan.pdf").exists());
        assert!(state.dirty(), "the local edit is still preserved");
    }

    #[test]
    fn vanished_import_worker_reports_failure_and_clears_progress() {
        let dir =
            std::env::temp_dir().join(format!("muninn-import-vanished-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("vault dir");
        let mut state = State::with_state_home(dir.clone(), dir.join("state"));
        let (tx, rx) = mpsc::channel();
        state.import_inbox = Some(rx);
        state.import_vault = Some(state.vault.root.clone());
        state.import_active_name = Some("scan.pdf".to_owned());
        state.notice = Some("Reading scanned pages… 1/3".to_owned());
        drop(tx);
        assert!(state.poll_import());
        assert!(state.notice.is_none());
        let expected = import_failed("scan.pdf");
        assert_eq!(state.error.as_deref(), Some(expected.as_str()));
        let _ = std::fs::remove_dir_all(dir);
    }
}
