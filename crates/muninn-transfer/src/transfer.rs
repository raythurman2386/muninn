//! Vault export and import over the stored-zip codec (#240 slice 6e).
//!
//! Export walks the store's mirror and hands every file's bytes to the stored
//! zip codec in [`crate::zip`]; import reads the same archive back and writes
//! each member through [`VaultStore::write_atomic`]. Both directions are pure
//! `VaultStore` work, so the browser's OPFS mirror, the phone's app-private
//! folder and the headless tests exercise one code path: exporting a
//! `MemoryStore`-seeded vault and importing it into a fresh one is the same
//! walk every host's store goes through.
//!
//! Nothing here decides *when* an import may land: the shared UI runs the
//! ordinary save guard first (a clean vault only) and re-indexes afterwards
//! through `muninn_ui::vault_transfer`'s callers in each host. This module owns
//! only the bytes plus read-only inspection helpers hosts call before writing:
//! [`preview_import`] / [`changed_paths`] show what an archive would add or
//! replace, and [`export_zip`] is a ready-made pre-import snapshot of the
//! current vault.

use std::collections::BTreeMap;
use std::io;
use std::path::Path;

use muninn_core::{EntryKind, Vault, VaultStore};

use crate::zip::{self, ZipEntry};

/// One member of an import: a file's bytes, or a directory (`None`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArchiveEntry {
    /// `/`-separated path below the vault root.
    pub rel: String,
    /// The file's bytes; `None` for a directory.
    pub bytes: Option<Vec<u8>>,
}

/// Options for [`export_zip_with_options`] and [`export_entries_with_options`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ExportOptions {
    /// Include the vault-local `.muninn-trash/` folder in the archive.
    ///
    /// Defaults to `false`: deleted notes live there and must not leak into a
    /// backup or a vault shared with someone else. A caller opting in should
    /// warn the person that the archive will contain deleted notes.
    pub include_trash: bool,
}

/// What an import would do to one archive member.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImportChangeKind {
    /// The path does not exist in the current vault.
    Added,
    /// The path already exists with different bytes or a different kind.
    Modified,
}

impl ImportChangeKind {
    /// Stable lowercase spelling for hosts and diagnostics.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            ImportChangeKind::Added => "added",
            ImportChangeKind::Modified => "modified",
        }
    }
}

/// One archive member an import would add or change.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportChange {
    /// `/`-separated path below the vault root (without a directory trailing `/`).
    pub rel: String,
    /// Whether the import creates or replaces this path.
    pub kind: ImportChangeKind,
    /// True for a directory marker, false for a file.
    pub is_dir: bool,
}

/// A read-only preview of what [`write_archive`] would change in a store.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ImportPreview {
    /// Added or modified members, sorted by path. Unchanged members are omitted.
    pub changes: Vec<ImportChange>,
    /// How many archive members already match the store (files and directories).
    pub unchanged: usize,
}

impl ImportPreview {
    /// True when every archive member already matches the current vault.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.changes.is_empty()
    }

    /// The sorted paths of every add or modification in this preview.
    #[must_use]
    pub fn changed_paths(&self) -> Vec<&str> {
        self.changes
            .iter()
            .map(|change| change.rel.as_str())
            .collect()
    }
}

/// Why an export or import could not be completed.
///
/// The text is developer-facing (logged to the console); the status bar shows
/// a catalogued key.
#[derive(Debug)]
pub enum TransferError {
    /// A store read or write failed, with the vault-relative path.
    Io { rel: String, error: io::Error },
    /// The archive itself is broken or unsupported.
    Zip(zip::ZipError),
    /// An archive member names a path outside the vault.
    UnsafePath(String),
}

impl std::fmt::Display for TransferError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            TransferError::Io { rel, error } => write!(formatter, "{rel}: {error}"),
            TransferError::Zip(error) => write!(formatter, "{error}"),
            TransferError::UnsafePath(rel) => write!(formatter, "unsafe archive path {rel:?}"),
        }
    }
}

impl std::error::Error for TransferError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            TransferError::Io { error, .. } => Some(error),
            TransferError::Zip(error) => Some(error),
            TransferError::UnsafePath(_) => None,
        }
    }
}

/// Serialize every file and folder the store holds into a stored zip archive,
/// excluding the vault-local `.muninn-trash/` folder.
///
/// See [`export_zip_with_options`] for the walk rules and the trash opt-in.
pub fn export_zip<S>(store: &S) -> Result<Vec<u8>, TransferError>
where
    S: VaultStore + ?Sized,
{
    export_zip_with_options(store, ExportOptions::default())
}

/// Serialize the store into a stored zip archive with explicit options.
///
/// The walk is `read_dir` all the way down: notes, boards, attachments, dot
/// files and empty folders all leave exactly as they are spelled. Entries are
/// sorted by name at every level so two exports of the same vault are
/// byte-identical. Locked notes leave as their `MUNINN-NOTE-LOCK` envelope
/// bytes; this crate never decrypts them.
///
/// The root `.muninn-trash/` folder is excluded by default so deleted notes do
/// not leak into backups; set [`ExportOptions::include_trash`] only for an
/// explicit, warned restore archive.
///
/// Symlinks are skipped, the same rule the vault's own scan uses
/// ([`muninn_core::Vault::scan_start`]): a link's target can be outside the
/// vault, so reading through one would put bytes the vault does not contain
/// into the archive the person then shares. Real folders are walked to any
/// depth so a backup never silently omits deep files.
pub fn export_zip_with_options<S>(
    store: &S,
    options: ExportOptions,
) -> Result<Vec<u8>, TransferError>
where
    S: VaultStore + ?Sized,
{
    let entries = export_entries_with_options(store, options)?;
    zip::write(&entries).map_err(TransferError::Zip)
}

/// The archive members a default export would write, before serializing them.
pub fn export_entries<S>(store: &S) -> Result<Vec<ZipEntry>, TransferError>
where
    S: VaultStore + ?Sized,
{
    export_entries_with_options(store, ExportOptions::default())
}

/// The archive members an export would write with explicit options.
pub fn export_entries_with_options<S>(
    store: &S,
    options: ExportOptions,
) -> Result<Vec<ZipEntry>, TransferError>
where
    S: VaultStore + ?Sized,
{
    let mut out = Vec::new();
    walk(store, store.root(), "", options, &mut out)?;
    Ok(out)
}

fn walk<S>(
    store: &S,
    dir: &Path,
    rel: &str,
    options: ExportOptions,
    out: &mut Vec<ZipEntry>,
) -> Result<(), TransferError>
where
    S: VaultStore + ?Sized,
{
    let mut children = store.read_dir(dir).map_err(|error| TransferError::Io {
        rel: if rel.is_empty() {
            ".".to_owned()
        } else {
            rel.to_owned()
        },
        error,
    })?;
    children.sort_by(|a, b| a.name.cmp(&b.name));
    for entry in children {
        // The link itself is a vault entry the scan ignores, because its target
        // may be outside the vault. Export must not read through it either.
        if entry.symlink {
            continue;
        }
        let name = entry.name.to_string_lossy();
        // Only the vault-local trash directly under the root is special;
        // a user's nested folder with the same name stays an ordinary folder.
        // Match the store's identity too: a case-insensitive vault can spell
        // the same directory `.MUNINN-TRASH`.
        if rel.is_empty()
            && !options.include_trash
            && (name.as_ref() == Vault::TRASH_DIR
                || store.same_file(&store.root().join(Vault::TRASH_DIR), &entry.path))
        {
            continue;
        }
        let child_rel = if rel.is_empty() {
            name.into_owned()
        } else {
            format!("{rel}/{name}")
        };
        match entry.kind {
            EntryKind::Dir => {
                out.push(ZipEntry::dir(child_rel.clone()));
                walk(store, &entry.path, &child_rel, options, out)?;
            }
            EntryKind::File => {
                let bytes = store
                    .read_bytes(&entry.path)
                    .map_err(|error| TransferError::Io {
                        rel: child_rel.clone(),
                        error,
                    })?;
                out.push(ZipEntry::file(child_rel, bytes));
            }
        }
    }
    Ok(())
}

/// Parse a picked file into import entries.
///
/// A zip archive is the contract. A plain Markdown file is accepted too when
/// the picker named one (import one note at the vault root); anything else is
/// the archive's own error.
pub fn read_archive(
    bytes: &[u8],
    picked_name: Option<&str>,
) -> Result<Vec<ArchiveEntry>, TransferError> {
    match zip::read(bytes) {
        Ok(entries) => Ok(entries
            .into_iter()
            .map(|entry| ArchiveEntry {
                rel: entry.name,
                bytes: if entry.is_dir {
                    None
                } else {
                    Some(entry.bytes)
                },
            })
            .collect()),
        Err(error) => match picked_name.and_then(markdown_name) {
            Some(rel) if std::str::from_utf8(bytes).is_ok() => Ok(vec![ArchiveEntry {
                rel,
                bytes: Some(bytes.to_vec()),
            }]),
            _ => Err(TransferError::Zip(error)),
        },
    }
}

/// Write entries into `store`. Returns how many files were written.
///
/// Folders are created before their contents; every file goes through
/// [`VaultStore::write_atomic`], so the store's dirty journal (OPFS in the
/// browser) persists it on the next drain. An unsafe member path refuses the
/// whole import before anything is written: the paths are validated in a first
/// pass, not member by member.
pub fn write_archive(
    store: &dyn VaultStore,
    entries: &[ArchiveEntry],
) -> Result<usize, TransferError> {
    let mut safe: Vec<(&ArchiveEntry, String)> = Vec::with_capacity(entries.len());
    for entry in entries {
        let rel =
            safe_rel(&entry.rel).ok_or_else(|| TransferError::UnsafePath(entry.rel.clone()))?;
        ensure_contained_member(store, store.root(), &rel)?;
        safe.push((entry, rel));
    }
    let root = store.root().to_path_buf();
    let mut files = 0;
    for (entry, rel) in safe {
        let path = root.join(&rel);
        match &entry.bytes {
            None => store
                .create_dir_all(&path)
                .map_err(|error| TransferError::Io {
                    rel: rel.clone(),
                    error,
                })?,
            Some(bytes) => {
                if let Some(parent) = path.parent() {
                    store
                        .create_dir_all(parent)
                        .map_err(|error| TransferError::Io {
                            rel: rel.clone(),
                            error,
                        })?;
                }
                ensure_contained_member(store, &root, &rel)?;
                store
                    .write_atomic(&path, bytes)
                    .map_err(|error| TransferError::Io {
                        rel: rel.clone(),
                        error,
                    })?;
                files += 1;
            }
        }
    }
    Ok(files)
}

/// Refuse an archive member whose existing path components include a symlink
/// or whose deepest existing ancestor resolves outside the vault root.
fn ensure_contained_member(
    store: &dyn VaultStore,
    root: &Path,
    rel: &str,
) -> Result<(), TransferError> {
    let root_real = store
        .canonicalize(root)
        .map_err(|error| TransferError::Io {
            rel: ".".to_owned(),
            error,
        })?;
    let mut current = root.to_path_buf();
    let mut path = root.to_path_buf();
    for part in rel.split('/') {
        current.push(part);
        path = current.clone();
        match store.symlink_metadata(&current) {
            Ok(meta) => {
                if meta.symlink {
                    return Err(TransferError::UnsafePath(rel.to_owned()));
                }
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => break,
            Err(error) => {
                return Err(TransferError::Io {
                    rel: rel.to_owned(),
                    error,
                });
            }
        }
    }
    let existing = path
        .ancestors()
        .find(|ancestor| store.exists(ancestor))
        .unwrap_or(root);
    let real = store
        .canonicalize(existing)
        .map_err(|error| TransferError::Io {
            rel: rel.to_owned(),
            error,
        })?;
    if !real.starts_with(&root_real) {
        return Err(TransferError::UnsafePath(rel.to_owned()));
    }
    Ok(())
}

/// Inspect what [`write_archive`] would add or modify, without writing.
///
/// Every member path is validated with [`safe_rel`] first, so a preview fails
/// with [`TransferError::UnsafePath`] for the same archive [`write_archive`]
/// would refuse. The result is sorted by vault-relative path and includes both
/// files and directory markers; duplicate members collapse to the last entry
/// for a path, matching the final state a sequential write would leave.
pub fn preview_import(
    store: &dyn VaultStore,
    entries: &[ArchiveEntry],
) -> Result<ImportPreview, TransferError> {
    let root = store.root().to_path_buf();
    let mut members: BTreeMap<String, (String, Option<&[u8]>)> = BTreeMap::new();
    for entry in entries {
        let rel =
            safe_rel(&entry.rel).ok_or_else(|| TransferError::UnsafePath(entry.rel.clone()))?;
        ensure_contained_member(store, &root, &rel)?;
        let identity = store.path_identity(&root.join(&rel));
        members.insert(identity, (rel, entry.bytes.as_deref()));
    }
    let mut preview = ImportPreview::default();
    let mut ordered: Vec<(String, Option<&[u8]>)> = members.into_values().collect();
    ordered.sort_by(|a, b| a.0.cmp(&b.0));
    for (rel, bytes) in ordered {
        let path = root.join(&rel);
        match bytes {
            None => {
                if store.is_dir(&path) {
                    preview.unchanged += 1;
                } else {
                    let kind = if store.exists(&path) {
                        ImportChangeKind::Modified
                    } else {
                        ImportChangeKind::Added
                    };
                    preview.changes.push(ImportChange {
                        rel,
                        kind,
                        is_dir: true,
                    });
                }
            }
            Some(bytes) => {
                if store.is_file(&path) {
                    let existing = store.read_bytes(&path).map_err(|error| TransferError::Io {
                        rel: rel.clone(),
                        error,
                    })?;
                    if existing == bytes {
                        preview.unchanged += 1;
                        continue;
                    }
                }
                let kind = if store.exists(&path) {
                    ImportChangeKind::Modified
                } else {
                    ImportChangeKind::Added
                };
                preview.changes.push(ImportChange {
                    rel,
                    kind,
                    is_dir: false,
                });
            }
        }
    }
    Ok(preview)
}

/// The sorted paths [`write_archive`] would add or modify, without writing.
///
/// Convenience wrapper around [`preview_import`] for a host that only needs
/// the changed paths to confirm or report before importing.
pub fn changed_paths(
    store: &dyn VaultStore,
    entries: &[ArchiveEntry],
) -> Result<Vec<String>, TransferError> {
    Ok(preview_import(store, entries)?
        .changes
        .into_iter()
        .map(|change| change.rel)
        .collect())
}

/// A vault-relative spelling for an archive member, or `None` when it could
/// escape the root.
///
/// `\` becomes `/` (some Windows tools spell folders that way), empty and `.`
/// segments are dropped, and an absolute path, drive prefix, NUL or `..` is
/// refused rather than rewritten.
#[must_use]
pub fn safe_rel(rel: &str) -> Option<String> {
    let rel = rel.replace('\\', "/");
    if rel.starts_with('/') || rel.contains('\0') {
        return None;
    }
    if matches!(rel.as_bytes(), [letter, b':', ..] if letter.is_ascii_alphabetic()) {
        return None;
    }
    let mut parts = Vec::new();
    for part in rel.split('/') {
        match part {
            "" | "." => {}
            ".." => return None,
            _ => parts.push(part),
        }
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join("/"))
    }
}

fn markdown_name(name: &str) -> Option<String> {
    let name = name.rsplit(['/', '\\']).next().unwrap_or(name);
    if name.to_lowercase().ends_with(".md") {
        safe_rel(name)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use muninn_core::{MemoryStore, Vault};

    const ROOT: &str = "/Muninn sample";
    const BOARD: &str =
        r#"{"type":"excalidraw","version":2,"elements":[],"appState":{},"files":{}}"#;
    const PIC: &[u8] = b"\x89PNG-not-really-a-picture";

    fn seeded() -> MemoryStore {
        let store = MemoryStore::new(ROOT);
        store.put_file("Welcome.md", b"# Welcome\n\nThe tour.\n");
        store.put_file(
            "Projects/Plan.md",
            b"# Plan\n\n![[Plan.excalidraw]] and ![[assets/pic.png]]\n",
        );
        store.put_file("Plan.excalidraw", BOARD.as_bytes());
        store.put_file("assets/pic.png", PIC);
        store
            .create_dir_all(&Path::new(ROOT).join("empty"))
            .expect("an empty folder");
        store
    }

    #[test]
    fn every_file_and_folder_is_in_the_archive() {
        let entries = export_entries(&seeded()).expect("export");
        let names: Vec<&str> = entries.iter().map(|entry| entry.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "Plan.excalidraw",
                "Projects/",
                "Projects/Plan.md",
                "Welcome.md",
                "assets/",
                "assets/pic.png",
                "empty/",
            ]
        );
        let pic = entries
            .iter()
            .find(|entry| entry.name == "assets/pic.png")
            .expect("the attachment");
        assert_eq!(pic.bytes, PIC, "attachment bytes are exported exactly");
    }

    /// A recognizable locked-note envelope; export/import must carry the bytes
    /// unchanged and never try to decrypt them.
    const LOCKED: &str = "MUNINN-NOTE-LOCK v2\n\
        kdf=argon2id;m=19456;t=2;p=1;salt=AAAAAAAAAAAAAAAAAAAAAA\n\
        aead=aes-256-gcm;nonce=AAAAAAAAAAAAAAAA\n\
        note=Sm91cm5hbA\n\
        rev=1\n\
        \n\
        AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA\n";

    #[test]
    fn default_export_omits_the_root_trash_folder_unless_opted_in() {
        let store = seeded();
        store.put_file(".muninn-trash/1700000000/Old.md", b"# Deleted\n");
        store.put_file(".muninn-trash/1700000000/Plan.md", b"# Old plan\n");
        store.put_file(".hidden/kept.json", b"{}");

        let entries = export_entries(&store).expect("export");
        let names: Vec<&str> = entries.iter().map(|entry| entry.name.as_str()).collect();
        assert!(
            names.iter().all(|name| !name.starts_with(".muninn-trash")),
            "deleted notes stay out of a default backup: {names:?}"
        );
        assert!(
            names.contains(&".hidden/kept.json"),
            "other dot files still leave with the vault: {names:?}"
        );

        let archive = export_zip(&store).expect("export");
        assert!(
            !archive
                .windows(b".muninn-trash".len())
                .any(|window| window == b".muninn-trash"),
            "the archive bytes do not even carry the trash path"
        );

        let opted_in = export_entries_with_options(
            &store,
            ExportOptions {
                include_trash: true,
            },
        )
        .expect("explicit opt-in");
        let opt_in_names: Vec<&str> = opted_in.iter().map(|entry| entry.name.as_str()).collect();
        assert!(opt_in_names.contains(&".muninn-trash/"));
        assert!(opt_in_names.contains(&".muninn-trash/1700000000/Old.md"));
        let old = opted_in
            .iter()
            .find(|entry| entry.name == ".muninn-trash/1700000000/Old.md")
            .expect("trashed note with explicit opt-in");
        assert_eq!(old.bytes, b"# Deleted\n".as_slice());
    }

    #[test]
    fn export_round_trip_keeps_locked_envelopes_attachments_and_empty_folders() {
        let source = seeded();
        source.put_file("Journal.md", LOCKED.as_bytes());
        source.put_file(".muninn-trash/1700000000/Deleted.md", b"# Deleted\n");

        let archive = export_zip(&source).expect("export");
        let entries = read_archive(&archive, Some("muninn-vault.zip")).expect("read");
        assert!(
            entries
                .iter()
                .all(|entry| !entry.rel.starts_with(".muninn-trash")),
            "importing a default export cannot restore hidden trash"
        );
        let journal = entries
            .iter()
            .find(|entry| entry.rel == "Journal.md")
            .expect("locked note");
        assert_eq!(
            journal.bytes.as_deref(),
            Some(LOCKED.as_bytes()),
            "locked notes stay byte-identical envelopes"
        );

        let target = Arc::new(MemoryStore::new(ROOT));
        let files = write_archive(&*target, &entries).expect("import");
        assert_eq!(files, 5, "four original files plus the locked note");
        assert!(!target.exists(&Path::new(ROOT).join(".muninn-trash")));
        assert_eq!(
            target.read_bytes("Journal.md").expect("locked note landed"),
            LOCKED.as_bytes()
        );
        assert!(
            target.is_dir(&Path::new(ROOT).join("empty")),
            "the empty folder survives"
        );

        let vault = Vault::open(target).expect("imported vault");
        let journal = vault.resolve("Journal").expect("Journal resolves");
        assert!(vault.note(journal).is_locked());
        assert_eq!(vault.note(journal).source, LOCKED);
        assert!(!vault.root.join(".muninn-trash").exists());

        let first = export_entries(&source).expect("export again");
        let second = export_entries(&source).expect("and again");
        assert_eq!(first, second, "default export stays deterministic");
        assert!(
            first
                .iter()
                .all(|entry| !entry.name.starts_with(".muninn-trash")),
            "repeated exports still omit trash"
        );
    }

    #[test]
    fn preview_lists_added_and_modified_members_without_writing() {
        let store = MemoryStore::new(ROOT);
        store.put_file("Same.md", b"same");
        store.put_file("Changed.md", b"old");
        store
            .create_dir_all(&Path::new(ROOT).join("Existing"))
            .expect("existing folder");
        let entries = [
            ArchiveEntry {
                rel: "Same.md".to_owned(),
                bytes: Some(b"same".to_vec()),
            },
            ArchiveEntry {
                rel: "Changed.md".to_owned(),
                bytes: Some(b"new".to_vec()),
            },
            ArchiveEntry {
                rel: "Added.md".to_owned(),
                bytes: Some(b"added".to_vec()),
            },
            ArchiveEntry {
                rel: "Existing/".to_owned(),
                bytes: None,
            },
            ArchiveEntry {
                rel: "NewFolder".to_owned(),
                bytes: None,
            },
        ];

        let preview = preview_import(&store, &entries).expect("preview");
        assert_eq!(preview.unchanged, 2, "Same.md and Existing/");
        assert_eq!(
            preview.changes,
            [
                ImportChange {
                    rel: "Added.md".to_owned(),
                    kind: ImportChangeKind::Added,
                    is_dir: false,
                },
                ImportChange {
                    rel: "Changed.md".to_owned(),
                    kind: ImportChangeKind::Modified,
                    is_dir: false,
                },
                ImportChange {
                    rel: "NewFolder".to_owned(),
                    kind: ImportChangeKind::Added,
                    is_dir: true,
                },
            ]
        );
        assert_eq!(
            preview.changed_paths(),
            ["Added.md", "Changed.md", "NewFolder"]
        );
        assert_eq!(
            changed_paths(&store, &entries).expect("changed paths"),
            ["Added.md", "Changed.md", "NewFolder"]
        );
        assert_eq!(ImportChangeKind::Added.as_str(), "added");
        assert_eq!(ImportChangeKind::Modified.as_str(), "modified");
        assert!(!preview.is_empty());

        // Preview is a dry run: nothing was written or replaced.
        assert_eq!(store.read_bytes("Changed.md").unwrap(), b"old".as_slice());
        assert!(!store.exists(&Path::new(ROOT).join("Added.md")));
        assert!(!store.is_dir(&Path::new(ROOT).join("NewFolder")));

        let empty = preview_import(
            &store,
            &[ArchiveEntry {
                rel: "Same.md".to_owned(),
                bytes: Some(b"same".to_vec()),
            }],
        )
        .expect("unchanged preview");
        assert!(empty.is_empty());
        assert_eq!(empty.unchanged, 1);
        assert_eq!(
            changed_paths(&store, &[]).expect("empty"),
            Vec::<String>::new()
        );
    }

    #[test]
    fn preview_refuses_an_unsafe_member_before_writing() {
        let store = MemoryStore::new(ROOT);
        store.put_file("Good.md", b"good");
        let entries = [
            ArchiveEntry {
                rel: "Good.md".to_owned(),
                bytes: Some(b"new".to_vec()),
            },
            ArchiveEntry {
                rel: "../escape.md".to_owned(),
                bytes: Some(b"escape".to_vec()),
            },
        ];
        assert!(matches!(
            preview_import(&store, &entries),
            Err(TransferError::UnsafePath(_))
        ));
        assert_eq!(store.read_bytes("Good.md").unwrap(), b"good".as_slice());
    }

    #[test]
    fn export_and_import_round_trip_the_vault_index() {
        let source = seeded();
        let archive = export_zip(&source).expect("export");
        let entries = read_archive(&archive, Some("muninn-vault.zip")).expect("read");
        let target = MemoryStore::new(ROOT);
        let files = write_archive(&target, &entries).expect("import");
        assert_eq!(files, 4, "the four files, not the folders");
        let reexported = export_zip(&target).expect("re-export");
        assert_eq!(
            reexported, archive,
            "export -> import -> export is byte-identical"
        );

        let before = Vault::open(Arc::new(source)).expect("source vault");
        let after = Vault::open(Arc::new(target)).expect("imported vault");
        assert_eq!(after.notes.len(), before.notes.len());
        let titles = |vault: &Vault| {
            let mut titles: Vec<(String, String)> = vault
                .notes
                .iter()
                .map(|note| (note.rel.clone(), note.title.clone()))
                .collect();
            titles.sort();
            titles
        };
        assert_eq!(titles(&after), titles(&before));
        assert_eq!(after.boards(), before.boards());
        assert_eq!(
            after.dirs, before.dirs,
            "folders, including the empty one, survive"
        );

        let plan = after.resolve("Plan").expect("Plan");
        let attachments = after.attachments(&after.note(plan).source, plan);
        let pic = attachments
            .iter()
            .find(|attachment| attachment.name == "pic.png")
            .expect("the attachment embed resolves after import");
        assert_eq!(pic.size, Some(PIC.len() as u64));
    }

    #[test]
    fn an_unsafe_member_refuses_the_whole_archive() {
        let store = MemoryStore::new(ROOT);
        let entries = [
            ArchiveEntry {
                rel: "Notes/Good.md".to_owned(),
                bytes: Some(b"# Good\n".to_vec()),
            },
            ArchiveEntry {
                rel: "../escape.md".to_owned(),
                bytes: Some(b"# Escape\n".to_vec()),
            },
        ];
        assert!(matches!(
            write_archive(&store, &entries),
            Err(TransferError::UnsafePath(_))
        ));
        assert!(
            !store.exists(&Path::new(ROOT).join("Notes/Good.md")),
            "a refused archive writes nothing"
        );
        assert!(!store.exists(Path::new("/escape.md")));
    }

    #[test]
    fn a_plain_markdown_file_imports_as_one_note() {
        let entries = read_archive(b"# Loose note\n", Some("Loose note.md")).expect("read");
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].rel, "Loose note.md");
        assert_eq!(
            entries[0].bytes.as_deref(),
            Some(b"# Loose note\n".as_slice())
        );

        // Not Markdown and not a zip: the archive error stands.
        assert!(read_archive(b"\x00\x01", Some("photo.png")).is_err());
    }

    #[test]
    fn a_dot_file_and_a_folder_name_round_trip() {
        let store = MemoryStore::new(ROOT);
        store.put_file(".hidden/state.json", b"{}");
        let archive = export_zip(&store).expect("export");
        let target = MemoryStore::new(ROOT);
        let entries = read_archive(&archive, None).expect("read");
        write_archive(&target, &entries).expect("import");
        assert!(target.is_file(&Path::new(ROOT).join(".hidden/state.json")));
    }

    /// A symlink's target can be outside the vault, so the export must not read
    /// through it: the vault's own scan skips links for the same reason.
    #[cfg(unix)]
    #[test]
    fn a_symlink_is_not_exported_even_when_its_target_is_readable() {
        let vault = muninn_core::testing::TempVault::new(&[("Note.md", "# Note\n")]);
        let outside = vault.path().with_extension("outside");
        std::fs::create_dir_all(&outside).expect("outside folder");
        let secret = outside.join("secret.md");
        std::fs::write(&secret, "# not part of the vault\n").expect("outside file");
        std::os::unix::fs::symlink(&secret, vault.path().join("Link.md")).expect("symlink");
        std::os::unix::fs::symlink(&outside, vault.path().join("Linked folder"))
            .expect("folder symlink");

        let store = muninn_core::FsStore::new(vault.path());
        let entries = export_entries(&store).expect("export");
        let names: Vec<&str> = entries.iter().map(|entry| entry.name.as_str()).collect();
        assert_eq!(
            names,
            ["Note.md"],
            "the two links are skipped, not followed"
        );
        let _ = std::fs::remove_dir_all(&outside);
    }

    #[test]
    fn export_includes_files_deeper_than_the_note_scan_limit() {
        let store = MemoryStore::new(ROOT);
        let deep = (1..=16)
            .map(|level| format!("d{level}"))
            .collect::<Vec<_>>()
            .join("/");
        store.put_file(&format!("{deep}/Deep.md"), b"# Deep\n");
        let entries = export_entries(&store).expect("export");
        assert!(
            entries
                .iter()
                .any(|entry| entry.name == format!("{deep}/Deep.md")),
            "deep files are not silently dropped: {:?}",
            entries.iter().map(|e| &e.name).collect::<Vec<_>>()
        );
    }

    #[test]
    fn default_export_omits_a_case_variant_root_trash_folder() {
        let store = MemoryStore::new(ROOT);
        store.put_file("Note.md", b"# Note\n");
        store.put_file(".MUNINN-TRASH/1700000000/Old.md", b"# Deleted\n");
        let entries = export_entries(&store).expect("export");
        let names: Vec<&str> = entries.iter().map(|entry| entry.name.as_str()).collect();
        assert_eq!(names, ["Note.md"], "case-variant trash is omitted");
    }

    #[test]
    fn preview_collapses_case_aliases_before_last_member_wins() {
        let store = MemoryStore::new(ROOT);
        store.put_file("Note.md", b"old");
        let entries = [
            ArchiveEntry {
                rel: "note.md".to_owned(),
                bytes: Some(b"new".to_vec()),
            },
            ArchiveEntry {
                rel: "Note.md".to_owned(),
                bytes: Some(b"old".to_vec()),
            },
        ];
        let preview = preview_import(&store, &entries).expect("preview");
        assert!(
            preview.is_empty(),
            "the final member restores the existing bytes: {preview:?}"
        );
        assert_eq!(preview.unchanged, 1);
    }

    #[cfg(unix)]
    #[test]
    fn import_refuses_a_member_through_a_symlinked_folder() {
        let vault = muninn_core::testing::TempVault::new(&[("Note.md", "# Note\n")]);
        let outside = vault.path().with_extension("outside-import");
        std::fs::create_dir_all(&outside).expect("outside folder");
        std::os::unix::fs::symlink(&outside, vault.path().join("escape")).expect("symlink");
        let store = muninn_core::FsStore::new(vault.path());
        let entries = [ArchiveEntry {
            rel: "escape/victim.md".to_owned(),
            bytes: Some(b"# escaped\n".to_vec()),
        }];
        assert!(matches!(
            write_archive(&store, &entries),
            Err(TransferError::UnsafePath(_))
        ));
        assert!(!outside.join("victim.md").exists());
        let _ = std::fs::remove_dir_all(&outside);
    }
}
