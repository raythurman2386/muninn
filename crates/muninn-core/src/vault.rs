//! Scan a folder of Markdown files and index the links between them.
//!
//! Every `.md` file under the root is a note. Its **title** is the file stem
//! (e.g. `note`), its **folder** is the vault-relative directory, and its
//! **stem** is the vault-relative path without `.md`
//! (e.g. `projects/alpha/note`). The folder of `.md`
//! files remains the source of truth — there is no database.
//!
//! The walk skips dot-directories (`.obsidian`, `.git`, …) and goes at most
//! 12 levels deep. Nested folders are preserved on each [`Note`](crate::Note)
//! as `rel`/`folder`/`stem`; the UI groups the sidebar by folder.
//!
//! ## Wikilink resolution
//!
//! A link resolves case-insensitively by this rule, in order:
//!
//! 1. **Path-qualified (`[[folder/note]]`).** If the target contains `/`, it
//!    matches the vault-relative stem exactly, or as a unique `/`-suffixed
//!    tail (so `[[alpha/note]]` finds `projects/alpha/note`). A path-qualified target
//!    with no path match resolves to nothing — it never falls back to a bare
//!    title in another folder.
//! 2. **Unambiguous title (`[[Title]]`).** If the target has no `/` and exactly
//!    one note has that title, it resolves there.
//! 3. **Duplicate titles.** Otherwise the deterministic choice is the candidate
//!    with the lexicographically smallest vault-relative path
//!    (case-insensitive, then case-sensitive). It is *not* silently “first on
//!    disk”: the ordering is total and documented, and the preview always
//!    writes the full stem for nested notes so a rendered link never depends
//!    on this fallback.
//!
//! Empty targets (`[[#Heading]]`) are self-links and resolve to the note that
//! contains them.
//!
//! ## Tag index
//!
//! [`Vault::reindex`] also builds a tag index: each note's frontmatter
//! `tags`/`tag` and body `#tag` tokens (outside code), keyed case-insensitively
//! with the first spelling kept for display. [`Vault::tag_index`] and
//! [`Vault::suggest_tags`] read that cache, so a frame never scans notes.

use std::collections::{BTreeMap, HashMap, HashSet};
#[cfg(test)]
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::SystemTime;

pub use crate::store::atomic_write;
use crate::store::{FsStore, MemoryStore, VaultStore};

/// Distinguishes concurrent temp files from the same process.
static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

use crate::note::{Note, sanitise_note_title};
use crate::preview::excerpt;
use crate::wikilink::parse_links;

/// A missing wikilink target and the notes that refer to it.
///
/// Built by [`Vault::reindex`] so the broken-links dashboard reads a cache
/// instead of re-parsing every note each frame. Targets are grouped
/// case-insensitively; `target` keeps the first spelling seen in note order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BrokenLink {
    pub target: String,
    /// Referrer note ids, unique and sorted.
    pub referrers: Vec<usize>,
}

/// One file in the vault, whatever its kind: a note, a board, an attachment.
///
/// Built by [`Vault::files`] from the same walk the note scan uses. Only the
/// path is read — no body, no parse — so a locked note is listed by path and
/// display name like any other file and its contents never leak.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VaultFile {
    /// The path relative to the vault root, with `/` separators.
    pub rel: String,
    /// The file name, including its extension.
    pub name: String,
    /// The vault-relative folder, or empty at the vault root.
    pub folder: String,
}

/// One file waiting in the vault-local trash.
///
/// Returned by [`Vault::list_trash`], newest deletion first. `rel` is the
/// trash-relative path (`.muninn-trash/<slot>/<original>`) to hand to
/// [`Vault::restore_trash_entry`]; only well-formed files under a timestamp
/// slot are listed, so malformed slots and escaped paths never become entries.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrashEntry {
    /// Trash-relative path starting with `.muninn-trash/`.
    pub rel: String,
    /// Timestamp slot folder name, such as `1700000000` or `1700000000-2`.
    pub slot: String,
    /// Original vault-relative path, such as `projects/alpha/note.md`.
    pub original: String,
    /// Deletion timestamp in Unix seconds, decoded from the slot folder.
    pub deleted_at: u64,
    /// File size in bytes as reported by the store.
    pub size_bytes: u64,
    /// True when the original file name ends in `.md` (case-insensitive).
    pub is_note: bool,
}

/// A folder of notes plus the index its links resolve through.
pub struct Vault {
    pub root: PathBuf,
    /// The storage seam every read, write and probe goes through. A vault from
    /// [`Vault::load`] serves the native filesystem; one from
    /// [`Vault::from_sources`] is pure memory.
    pub(crate) store: Arc<dyn VaultStore>,
    pub notes: Vec<Note>,
    /// Every non-dot directory under the root (vault-relative, `""` for the
    /// root), including empty folders. Folders themselves are part of the
    /// model so the sidebar can show and target empty ones.
    pub dirs: Vec<String>,
    /// Vault-relative stem (lower-cased) → note id. A path stem is unique on
    /// disk, so this map holds at most one entry per key up to case variants,
    /// where the smallest `rel` wins deterministically.
    by_path: HashMap<String, usize>,
    /// Title (lower-cased) → note ids, sorted by `rel` (deterministic).
    by_title: HashMap<String, Vec<usize>>,
    /// `.md` files the last scan found but could not read (invalid UTF-8,
    /// permissions, …). They are deliberately absent from the index instead of
    /// being silently treated as empty notes; the UI surfaces the count.
    skipped: usize,
    /// NAV-02: unresolved link targets, grouped, with referrers. Rebuilt by
    /// [`Vault::reindex`].
    broken: Vec<BrokenLink>,
    /// Tags (lower-cased key) → notes, with the first spelling seen for
    /// display. Rebuilt by [`Vault::reindex`].
    tag_index: BTreeMap<String, TagEntry>,
    /// Bumped by every [`Vault::reindex`]. A view whose output depends on
    /// note bodies (a card's linked-note metadata, slice 11) hashes it so a
    /// changed note redraws without scanning that note every frame.
    revision: u64,
}

/// One tag in a vault's index.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TagEntry {
    /// The tag as first spelled in file order, without its `#`.
    pub tag: String,
    /// Notes that carry it, in note order.
    pub notes: Vec<usize>,
}

/// One file a caller supplies to [`Vault::from_sources`]: its vault-relative
/// path and its bytes.
///
/// This is the read seam for sources that are not files on this machine's
/// disk (a browser front end feeding OPFS bytes, a test fixture in memory).
/// `rel` uses `/` separators and is relative to the vault root (e.g.
/// `projects/alpha/note.md`). `bytes` are decoded as UTF-8; a source that is
/// not valid UTF-8 is counted by [`Vault::skipped_count`], exactly as an
/// unreadable file would be in [`Vault::load`].
///
/// A source need not be a note: a `.excalidraw`, image or PDF source is not
/// indexed, but it is stored, so [`Vault::boards`] and
/// [`Vault::attachment_path`] answer for it.
#[derive(Clone, Copy, Debug)]
pub struct NoteSource<'a> {
    pub rel: &'a str,
    pub bytes: &'a [u8],
}

/// An in-progress chunked scan started by [`Vault::scan_start`].
///
/// The folder walk and path sort happen immediately (metadata only); note
/// bodies are read in bounded chunks with [`ScanJob::read_chunk`], and the link
/// index is rebuilt once in [`ScanJob::finish`] because links need the global
/// title/path map. The result is identical to [`Vault::load`].
pub struct ScanJob {
    root: PathBuf,
    store: Arc<dyn VaultStore>,
    paths: Vec<PathBuf>,
    dirs: Vec<String>,
    /// Index of the next path to read; also the number of files processed.
    next: usize,
    notes: Vec<Note>,
    skipped: usize,
}

impl ScanJob {
    /// Every `.md` file the walk found, including ones a read will skip.
    #[must_use]
    pub fn total(&self) -> usize {
        self.paths.len()
    }

    /// Files processed so far (read or skipped). Progress is `done()/total()`.
    #[must_use]
    pub fn done(&self) -> usize {
        self.next
    }

    /// True once every path has been read (or skipped).
    #[must_use]
    pub fn is_done(&self) -> bool {
        self.next >= self.paths.len()
    }

    /// The vault root this job scans.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Read up to `limit` note files, returning how many were processed. A
    /// skipped file (invalid UTF-8, permissions, unusable name) counts toward
    /// progress and [`Vault::skipped_count`], exactly as in a full load.
    pub fn read_chunk(&mut self, limit: usize) -> usize {
        let end = self.next.saturating_add(limit).min(self.paths.len());
        let mut read = 0;
        while self.next < end {
            let path = self.paths[self.next].clone();
            match note_from_path(&*self.store, &self.root, &path, self.notes.len()) {
                Some(note) => self.notes.push(note),
                None => self.skipped += 1,
            }
            self.next += 1;
            read += 1;
        }
        read
    }

    /// Build the vault and resolve every link. Any unread paths are read first,
    /// so `finish` is safe even mid-scan (it is the synchronous path).
    #[must_use]
    pub fn finish(mut self) -> Vault {
        if !self.is_done() {
            self.read_chunk(usize::MAX);
        }
        let mut vault = Vault {
            root: self.root,
            store: self.store,
            notes: self.notes,
            dirs: self.dirs,
            by_path: HashMap::new(),
            by_title: HashMap::new(),
            skipped: self.skipped,
            broken: Vec::new(),
            tag_index: BTreeMap::new(),
            revision: 0,
        };
        vault.reindex();
        vault
    }
}

impl Vault {
    /// Hidden folder, directly under the vault root, where deleted notes are
    /// moved. Starting with `.` means [`Vault::load`]'s walk ignores it, so a
    /// trashed note never reappears as a live note.
    pub const TRASH_DIR: &str = ".muninn-trash";

    /// How many trashed files are kept before the oldest timestamp folder is
    /// pruned. Best-effort and applied after each successful trash move.
    pub const TRASH_MAX_ENTRIES: usize = 500;

    /// Aggregate trash size kept before the oldest timestamp folder is pruned
    /// (100 MiB). Best-effort, like [`Vault::TRASH_MAX_ENTRIES`].
    pub const TRASH_MAX_BYTES: u64 = 100 * 1024 * 1024;

    /// A vault with no notes, for a folder that couldn't be read.
    #[must_use]
    pub fn empty(root: impl AsRef<Path>) -> Vault {
        let root = root.as_ref().to_path_buf();
        Vault {
            store: Arc::new(FsStore::new(root.clone())),
            root,
            notes: Vec::new(),
            dirs: vec![String::new()],
            by_path: HashMap::new(),
            by_title: HashMap::new(),
            skipped: 0,
            broken: Vec::new(),
            tag_index: BTreeMap::new(),
            revision: 0,
        }
    }

    /// Scan `root` for `.md` files, creating the folder when it doesn't exist.
    /// Dot-directories are skipped for both notes and the folder list.
    ///
    /// A missing root is created empty (the app starts with an empty vault),
    /// but a root that exists and is not a readable folder is an error. That
    /// distinction matters: silently returning an empty vault for a permission
    /// problem would make the UI claim "No notes yet" instead of surfacing the
    /// OS error.
    pub fn load(root: impl AsRef<Path>) -> io::Result<Vault> {
        let mut job = Self::scan_start(root)?;
        job.read_chunk(usize::MAX);
        Ok(job.finish())
    }

    /// Build the vault a [`Vault::load`] would build, reading through `store`
    /// instead of the native filesystem.
    ///
    /// The root comes from [`VaultStore::root`]. This is the seam a browser
    /// front end uses for a store that already holds the vault's files (an
    /// in-memory source set, and later OPFS); [`Vault::from_sources`] is the
    /// equivalent entry point that also seeds the bytes.
    pub fn open(store: Arc<dyn VaultStore>) -> io::Result<Vault> {
        let mut job = Self::scan_start_with(store)?;
        job.read_chunk(usize::MAX);
        Ok(job.finish())
    }

    /// The store this vault reads and writes through. Cloning the handle is
    /// cheap; a caller can keep it to seed or inspect the same bytes.
    #[must_use]
    pub fn store(&self) -> Arc<dyn VaultStore> {
        Arc::clone(&self.store)
    }

    /// Begin a chunked scan: resolve the root, walk it once, and collect the
    /// note paths and folders. Reading the note bodies — the expensive part —
    /// is deferred to [`ScanJob::read_chunk`], so a UI can show progress without
    /// a background thread.
    ///
    /// The result is the same as [`Vault::load`] once every chunk is read and
    /// [`ScanJob::finish`] reindexes. A missing root is created and an
    /// unreadable root is still an error (see [`Vault::load`]).
    pub fn scan_start(root: impl AsRef<Path>) -> io::Result<ScanJob> {
        let root = root.as_ref().to_path_buf();
        Self::scan_start_with(Arc::new(FsStore::new(root)))
    }

    /// [`Vault::scan_start`] over a caller-supplied store. The root is the
    /// store's [`VaultStore::root`].
    pub fn scan_start_with(store: Arc<dyn VaultStore>) -> io::Result<ScanJob> {
        let root = store.root().to_path_buf();
        prepare_root(&*store, &root)?;
        let mut paths = Vec::new();
        let mut dirs = Vec::new();
        walk(&*store, &root, &mut paths, &mut dirs, &root, 0, Some("md"));
        dirs.sort_by(|a, b| {
            a.to_lowercase()
                .cmp(&b.to_lowercase())
                .then_with(|| a.cmp(b))
        });
        dirs.dedup();
        sort_paths(&mut paths);
        Ok(ScanJob {
            root,
            store,
            paths,
            dirs,
            next: 0,
            notes: Vec::new(),
            skipped: 0,
        })
    }

    /// Build the same indexed vault [`Vault::load`] would build, from note
    /// sources supplied by the caller instead of a folder on disk.
    ///
    /// Each [`NoteSource`] is one file's vault-relative path and bytes. Nothing
    /// on this path touches the filesystem, so a browser front end can feed it
    /// bytes read from OPFS and a test can build a vault from a `Vec` with no
    /// temp folder. `root` is the label stored on [`Vault::root`] and the root
    /// of the [`MemoryStore`] the vault is built over; it need not exist.
    ///
    /// **Every** visible source is seeded into that store, not just the `.md`
    /// ones. Only notes are indexed, but a `.excalidraw` source makes
    /// [`Vault::boards`] list the board, and an image or PDF source makes
    /// [`Vault::attachment_path`] resolve `![[pic.png]]` and report its size —
    /// the two filesystem gaps slice 2 recorded. A source the filesystem walk
    /// would not see (a dot-prefixed segment, deeper than 12 folders) is
    /// ignored for the index *and* the store. A source that cannot be indexed
    /// (invalid UTF-8, no title) still exists in the store and counts toward
    /// [`Vault::skipped_count`], exactly like a file the scan could not read.
    ///
    /// A repeated path — compared case-insensitively, because the store models
    /// a case-insensitive volume — is kept once, the first in the slice.
    /// Folders that would be empty on disk cannot be represented: [`Vault::dirs`]
    /// holds the root and every folder a visible source lives under.
    #[must_use]
    pub fn from_sources(root: impl AsRef<Path>, sources: &[NoteSource<'_>]) -> Vault {
        let root = root.as_ref().to_path_buf();
        let store = MemoryStore::new(root.clone());
        // Seed the store with every visible source, first spelling wins. The
        // index below uses the same winner so a case-variant duplicate cannot
        // be indexed at a path whose bytes belong to the other spelling.
        let mut winners: HashMap<String, usize> = HashMap::new();
        for (index, source) in sources.iter().enumerate() {
            if !visible_source_rel(source.rel) {
                continue;
            }
            let key = source.rel.to_lowercase();
            if let std::collections::hash_map::Entry::Vacant(entry) = winners.entry(key) {
                entry.insert(index);
                store.put_file(source.rel, source.bytes);
            }
        }

        let mut indexable: Vec<&NoteSource<'_>> = Vec::new();
        for (index, source) in sources.iter().enumerate() {
            if walkable_source_rel(source.rel)
                && winners.get(&source.rel.to_lowercase()) == Some(&index)
            {
                indexable.push(source);
            }
        }
        // The same order `sort_paths` gives the walked paths: the root prefix
        // is common, so comparing the relative paths is equivalent.
        indexable.sort_by(|a, b| {
            a.rel
                .to_lowercase()
                .cmp(&b.rel.to_lowercase())
                .then_with(|| a.rel.cmp(b.rel))
        });
        let mut notes = Vec::new();
        // A source exists in the store, so its folder exists too — even when
        // the source is not a note or cannot be read as UTF-8.
        let mut dirs = vec![String::new()];
        for &index in winners.values() {
            let source = &sources[index];
            for (at, _) in source.rel.match_indices('/') {
                dirs.push(source.rel[..at].to_owned());
            }
        }
        let mut skipped = 0;
        let mut previous: Option<&str> = None;
        for source in indexable {
            if previous == Some(source.rel) {
                continue;
            }
            previous = Some(source.rel);
            let Ok(source_text) = std::str::from_utf8(source.bytes) else {
                skipped += 1;
                continue;
            };
            let rel = source.rel.to_owned();
            let note = note_from_parts(root.join(&rel), rel, source_text.to_owned(), notes.len());
            match note {
                Some(note) => notes.push(note),
                None => skipped += 1,
            }
        }
        dirs.sort_by(|a, b| {
            a.to_lowercase()
                .cmp(&b.to_lowercase())
                .then_with(|| a.cmp(b))
        });
        dirs.dedup();
        // `finish` is the shared build-and-reindex step: this is the same tail
        // a chunked scan runs, not a second indexer.
        ScanJob {
            root,
            store: Arc::new(store),
            paths: Vec::new(),
            dirs,
            next: 0,
            notes,
            skipped,
        }
        .finish()
    }

    /// Rebuild the title index, every note's link lists, and the tag index.
    ///
    /// Content is read through [`Note::readable_source`], so a locked note
    /// contributes kanban detection, tags and outgoing links only while
    /// [`Vault::set_unlocked_source`] holds its session overlay. Without one it
    /// contributes none of them, but other notes' backlinks to it still resolve
    /// by title or path.
    pub fn reindex(&mut self) {
        self.revision = self.revision.wrapping_add(1);
        for note in &mut self.notes {
            note.locked = crate::note_lock::is_locked(&note.source);
            let (kanban, tags) = match note.readable_source() {
                Some(source) => (crate::is_kanban(source), crate::note_tags(source)),
                None => (false, Vec::new()),
            };
            note.kanban = kanban;
            note.tags = tags;
        }
        self.by_path.clear();
        self.by_title.clear();
        for note in &self.notes {
            // Path map: smallest rel wins on a case-variant collision.
            let key = note.stem().to_lowercase();
            match self.by_path.get(&key) {
                Some(&existing) if existing != note.id => {
                    let existing_rel = &self.notes[existing].rel;
                    if (existing_rel.to_lowercase(), existing_rel.as_str())
                        <= (note.rel.to_lowercase(), note.rel.as_str())
                    {
                        // Keep the existing (smaller) entry.
                    } else {
                        self.by_path.insert(key, note.id);
                    }
                }
                _ => {
                    self.by_path.insert(key, note.id);
                }
            }
            self.by_title
                .entry(note.title.to_lowercase())
                .or_default()
                .push(note.id);
        }
        for ids in self.by_title.values_mut() {
            ids.sort_by(|&a, &b| {
                let (ra, rb) = (&self.notes[a].rel, &self.notes[b].rel);
                ra.to_lowercase()
                    .cmp(&rb.to_lowercase())
                    .then_with(|| ra.cmp(rb))
            });
            ids.dedup();
        }
        for note in &mut self.notes {
            note.links.clear();
            note.backlinks.clear();
        }
        let mut broken = HashMap::new();
        for i in 0..self.notes.len() {
            self.notes[i].links = self.note_outgoing(i, &mut broken);
        }
        self.broken = group_broken(broken);
        for i in 0..self.notes.len() {
            let links = self.notes[i].links.clone();
            for target in links {
                self.notes[target].backlinks.push(i);
            }
        }
        for note in &mut self.notes {
            note.links.sort_unstable();
            note.links.dedup();
            note.backlinks.sort_unstable();
            note.backlinks.dedup();
        }
        self.tag_index.clear();
        for note in &self.notes {
            for tag in &note.tags {
                let entry = self
                    .tag_index
                    .entry(tag.to_lowercase())
                    .or_insert_with(|| TagEntry {
                        tag: tag.clone(),
                        notes: Vec::new(),
                    });
                entry.notes.push(note.id);
            }
        }
    }

    /// A counter that changes on every [`Vault::reindex`]. A view that reads
    /// note bodies outside the index uses it to know the bodies may have
    /// changed.
    #[must_use]
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// The vault's tags, keyed by lower-case tag and sorted by that key. Each
    /// entry keeps the first spelling seen in note order, and the note ids
    /// that carry it. Rebuilt by [`Vault::reindex`], so a frame reads a cache
    /// and never scans notes.
    #[must_use]
    pub fn tag_index(&self) -> &BTreeMap<String, TagEntry> {
        &self.tag_index
    }

    /// The notes carrying `tag`, matched case-insensitively. Empty when the
    /// vault has no such tag.
    #[must_use]
    pub fn notes_with_tag(&self, tag: &str) -> &[usize] {
        let tag = tag.strip_prefix('#').unwrap_or(tag);
        self.tag_index
            .get(&tag.to_lowercase())
            .map_or(&[], |entry| entry.notes.as_slice())
    }

    /// Tags whose display text matches `query`, best first and capped at
    /// `cap`. A prefix match sorts before a match anywhere; within a rank the
    /// index's sort order decides. Used by the card editor's `#` completion.
    #[must_use]
    pub fn suggest_tags(&self, query: &str, cap: usize) -> Vec<String> {
        let query = query
            .strip_prefix('#')
            .unwrap_or(query)
            .trim()
            .to_lowercase();
        let mut ranked: Vec<(u8, &TagEntry)> = Vec::new();
        for (key, entry) in &self.tag_index {
            let score = if query.is_empty() || key.starts_with(&query) {
                0
            } else if key.contains(&query) {
                1
            } else {
                continue;
            };
            ranked.push((score, entry));
        }
        ranked.sort_by(|(sa, a), (sb, b)| {
            sa.cmp(sb)
                .then_with(|| a.tag.to_lowercase().cmp(&b.tag.to_lowercase()))
        });
        ranked.truncate(cap);
        ranked
            .into_iter()
            .map(|(_, entry)| entry.tag.clone())
            .collect()
    }

    /// Resolve one note's outgoing links, recording each unresolved target in
    /// `broken` (keyed case-insensitively, first spelling kept).
    fn note_outgoing(
        &self,
        i: usize,
        broken: &mut HashMap<String, (String, Vec<usize>)>,
    ) -> Vec<usize> {
        let note = &self.notes[i];
        // A locked note without a session overlay has no readable body, so it
        // has no outgoing links. Backlinks *to* it are unaffected: those
        // resolve by title or path from the referrer's own source.
        let Some(source) = note.readable_source() else {
            return Vec::new();
        };
        let mut seen = HashSet::new();
        let mut links = Vec::new();
        for link in parse_links(source) {
            // Empty target is a self-link (`[[#Heading]]`); it must resolve to
            // this note even when the title is duplicated.
            let resolved = if link.target.is_empty() {
                Some(i)
            } else {
                self.resolve(&link.target)
            };
            match resolved {
                Some(id) => {
                    if id != i && seen.insert(id) {
                        links.push(id);
                    }
                }
                None => {
                    // A board or attachment target (`![[Plan.excalidraw]]`,
                    // `![[pic.png]]`) names a file the note scan ignores. When
                    // it exists on disk it is not a broken note link.
                    if crate::preview::is_attachment_target(&link.target)
                        && self.attachment_path(&link.target, i).is_some()
                    {
                        continue;
                    }
                    let entry = broken
                        .entry(link.target.to_lowercase())
                        .or_insert_with(|| (link.target.clone(), Vec::new()));
                    entry.1.push(i);
                }
            }
        }
        links
    }

    /// Resolve a wikilink target by the documented rule: path-qualified
    /// targets first (exact stem, then a unique suffix), then an unambiguous
    /// title, then the deterministic smallest-`rel` candidate for duplicates.
    /// An ambiguous `/`-suffixed target resolves to nothing rather than
    /// picking an arbitrary candidate.
    #[must_use]
    pub fn resolve(&self, target: &str) -> Option<usize> {
        let target = normalise_target(target);
        if target.is_empty() {
            return None;
        }
        let lower = target.to_lowercase();
        if lower.contains('/') {
            // Path-qualified: exact stem, then unique suffix. No title
            // fallback — a wrong folder must stay missing.
            if let Some(&id) = self.by_path.get(&lower) {
                return Some(id);
            }
            let tail = format!("/{lower}");
            let mut matches = self
                .notes
                .iter()
                .filter(|n| n.stem().to_lowercase().ends_with(&tail));
            let first = matches.next()?;
            // A suffix shared by two notes (`one/shared/note`, `two/shared/note`)
            // is ambiguous: return nothing so the link stays visible as missing
            // instead of silently choosing by path order.
            if matches.next().is_some() {
                return None;
            }
            return Some(first.id);
        }
        // Bare title.
        self.by_title
            .get(&lower)
            .and_then(|ids| ids.first().copied())
    }

    /// One note by id. The id is its index in [`Vault::notes`].
    #[must_use]
    pub fn note(&self, id: usize) -> &Note {
        &self.notes[id]
    }

    /// How many `.md` files the last scan found but could not index (invalid
    /// UTF-8, unreadable file, unusable file name). Zero when the scan was
    /// complete. Use it to warn without failing the whole vault.
    #[must_use]
    pub fn skipped_count(&self) -> usize {
        self.skipped
    }

    /// Distinct folders in the vault, vault root first, then sorted
    /// case-insensitively. The empty string is the vault root. Includes
    /// empty folders (from [`Vault::dirs`]), not just note folders.
    #[must_use]
    pub fn folders(&self) -> Vec<String> {
        let mut folders = self.dirs.clone();
        for folder in self.notes.iter().map(|n| n.folder()) {
            if !folders.iter().any(|f| f == folder) {
                folders.push(folder.to_owned());
            }
        }
        folders.sort_by(|a, b| {
            let rank = |s: &String| if s.is_empty() { 0 } else { 1 };
            rank(a)
                .cmp(&rank(b))
                .then_with(|| a.to_lowercase().cmp(&b.to_lowercase()))
                .then_with(|| a.cmp(b))
        });
        folders.dedup();
        folders
    }

    /// Every visible file in the vault, whatever its kind, sorted by
    /// case-insensitive path: notes, boards and attachments in one list.
    ///
    /// The walk is the note scan's own: at most 12 levels, dot-entries skipped,
    /// symlinks not followed, and the same case-insensitive path order. Only
    /// each path is read; a locked note is listed by its path and display name
    /// alone, never by its contents. Callers that need a fresh listing after a
    /// write can call this again — it is a metadata walk, not a cached index.
    #[must_use]
    pub fn files(&self) -> Vec<VaultFile> {
        let mut paths = Vec::new();
        let mut dirs = Vec::new();
        walk(
            &*self.store,
            &self.root,
            &mut paths,
            &mut dirs,
            &self.root,
            0,
            None,
        );
        sort_paths(&mut paths);
        paths
            .into_iter()
            .filter_map(|path| {
                let name = path.file_name()?.to_str()?.to_owned();
                if name.is_empty() {
                    return None;
                }
                let rel = rel_path(&path, &self.root).unwrap_or_default();
                let folder = match rel.rfind('/') {
                    Some(at) => rel[..at].to_owned(),
                    None => String::new(),
                };
                Some(VaultFile { rel, name, folder })
            })
            .collect()
    }

    /// Group note ids by folder: groups sorted root-first then by folder, ids
    /// within a group sorted by title (then `rel`) so headers and rows are
    /// stable. Empty groups are omitted.
    #[must_use]
    pub fn group_by_folder(&self, ids: &[usize]) -> Vec<(String, Vec<usize>)> {
        let mut groups: Vec<(String, Vec<usize>)> = Vec::new();
        for &id in ids {
            let folder = self.notes[id].folder().to_owned();
            if let Some((_, group)) = groups.iter_mut().find(|(f, _)| *f == folder) {
                group.push(id);
            } else {
                groups.push((folder, vec![id]));
            }
        }
        for (_, group) in &mut groups {
            group.sort_by(|&a, &b| {
                let (na, nb) = (&self.notes[a], &self.notes[b]);
                na.title
                    .to_lowercase()
                    .cmp(&nb.title.to_lowercase())
                    .then_with(|| na.rel.to_lowercase().cmp(&nb.rel.to_lowercase()))
                    .then_with(|| na.rel.cmp(&nb.rel))
            });
        }
        groups.sort_by(|(a, _), (b, _)| {
            let rank = |s: &String| if s.is_empty() { 0 } else { 1 };
            rank(a)
                .cmp(&rank(b))
                .then_with(|| a.to_lowercase().cmp(&b.to_lowercase()))
                .then_with(|| a.cmp(b))
        });
        groups
    }

    /// Note ids in `folder` (exact match, `""` for the root), sorted by title.
    #[must_use]
    pub fn notes_in_folder(&self, folder: &str) -> Vec<usize> {
        let mut ids: Vec<usize> = self
            .notes
            .iter()
            .filter(|n| n.folder() == folder)
            .map(|n| n.id)
            .collect();
        ids.sort_by(|&a, &b| {
            let (na, nb) = (&self.notes[a], &self.notes[b]);
            na.title
                .to_lowercase()
                .cmp(&nb.title.to_lowercase())
                .then_with(|| na.rel.to_lowercase().cmp(&nb.rel.to_lowercase()))
                .then_with(|| na.rel.cmp(&nb.rel))
        });
        ids
    }

    /// True when another note shares this note's title (case-insensitive).
    #[must_use]
    pub fn is_duplicate(&self, id: usize) -> bool {
        self.by_title
            .get(&self.notes[id].title.to_lowercase())
            .is_some_and(|ids| ids.len() > 1)
    }

    /// Label that identifies a note even when titles collide. Unique titles
    /// show as the plain title; duplicates show the vault-relative stem
    /// (`folder/title`), or `title (root)` at the vault root. Use this where
    /// a single line must be unambiguous (rail, graph nodes). The sidebar
    /// uses the title plus a folder subtitle for readability instead.
    #[must_use]
    pub fn display_label(&self, id: usize) -> String {
        let note = &self.notes[id];
        if !self.is_duplicate(id) {
            return note.title.clone();
        }
        let folder = note.folder();
        if folder.is_empty() {
            muninn_i18n::note_label_root(&note.title)
        } else {
            format!("{}/{}", folder, note.title)
        }
    }

    /// NAV-02: unresolved link targets grouped with their referrers, rebuilt by
    /// [`Vault::reindex`]. The dashboard reads this cache; it never scans notes
    /// per frame.
    #[must_use]
    pub fn broken_links(&self) -> &[BrokenLink] {
        &self.broken
    }

    /// EDT-03: note ids whose title or vault-relative stem matches `query`
    /// case-insensitively, best first, capped at `cap`.
    ///
    /// Ranking is title-prefix, stem-prefix, title-contains, stem-contains, then
    /// title and path for stability. An empty query lists every note in title
    /// order, which is what the explicit insert-link picker shows.
    #[must_use]
    pub fn suggest_links(&self, query: &str, cap: usize) -> Vec<usize> {
        let query = query.trim().to_lowercase();
        let mut ranked: Vec<(u8, usize)> = Vec::new();
        for note in &self.notes {
            let title = note.title.to_lowercase();
            let stem = note.stem().to_lowercase();
            let score = if query.is_empty() || title.starts_with(&query) {
                0
            } else if stem.starts_with(&query) {
                1
            } else if title.contains(&query) {
                2
            } else if stem.contains(&query) {
                3
            } else {
                continue;
            };
            ranked.push((score, note.id));
        }
        ranked.sort_by(|&(sa, a), &(sb, b)| {
            let (na, nb) = (&self.notes[a], &self.notes[b]);
            sa.cmp(&sb)
                .then_with(|| na.title.to_lowercase().cmp(&nb.title.to_lowercase()))
                .then_with(|| na.rel.to_lowercase().cmp(&nb.rel.to_lowercase()))
                .then_with(|| na.rel.cmp(&nb.rel))
        });
        ranked.truncate(cap);
        ranked.into_iter().map(|(_, id)| id).collect()
    }

    /// SAF-06: notes that link to `id`, with the distinct target spellings that
    /// resolve there. Computed before a rename or move so the rewrite knows
    /// exactly which links pointed at this note (a bare duplicate title is only
    /// included when it resolved here under the documented rule).
    ///
    /// This reads [`Note::source`], not the session overlay: link rewriting
    /// writes a whole new file body, which cannot re-seal a locked note. Links
    /// inside an unlocked locked note are therefore not rewritten here (a v1
    /// limitation — the UI refuses to rename or move a locked note). An
    /// envelope contains no links, so nothing is missed for a locked note that
    /// is not unlocked.
    #[must_use]
    pub fn link_referrers(&self, id: usize) -> Vec<(usize, Vec<String>)> {
        let mut out = Vec::new();
        for note in &self.notes {
            if note.id == id {
                continue;
            }
            let mut targets: Vec<String> = Vec::new();
            for link in parse_links(&note.source) {
                if link.target.is_empty() {
                    continue;
                }
                if self.resolve(&link.target) == Some(id)
                    && !targets.iter().any(|t| t == &link.target)
                {
                    targets.push(link.target.clone());
                }
            }
            if !targets.is_empty() {
                out.push((note.id, targets));
            }
        }
        out
    }

    /// SAF-06: notes with at least one link whose target currently resolves to
    /// a note under `folder` (its stem starts with `folder/`). Used before a
    /// folder rename to decide whether the link-impact prompt is needed.
    #[must_use]
    pub fn link_referrers_for_folder(&self, folder: &str) -> Vec<usize> {
        let folder = folder.trim_matches('/');
        if folder.is_empty() {
            return Vec::new();
        }
        let prefix = format!("{}/", folder.to_lowercase());
        let mut out = Vec::new();
        for note in &self.notes {
            let refers = parse_links(&note.source).into_iter().any(|link| {
                !link.target.is_empty()
                    && self
                        .resolve(&link.target)
                        .is_some_and(|id| self.notes[id].stem().to_lowercase().starts_with(&prefix))
            });
            if refers {
                out.push(note.id);
            }
        }
        out
    }

    /// SAF-06: rewrite inbound wikilinks to `new_stem`, preserving each link's
    /// heading and alias. `inbound` is the pre-mutation result of
    /// [`Vault::link_referrers`].
    ///
    /// Each changed file is written through [`Vault::write_note`], so every
    /// file replaces its old bytes atomically and the index is rebuilt. The
    /// rewrite is *not* a cross-file transaction: if one file fails, the others
    /// stay rewritten and the failure is returned as `(referrer id, error)`.
    /// Callers surface those errors and must not roll back the rename/move.
    ///
    /// Like [`Vault::link_referrers`], this reads [`Note::source`]; a locked
    /// note's envelope is never rewritten, and links inside an unlocked locked
    /// note are not rewritten by this path (they would have to be re-sealed).
    /// That is a documented v1 limitation: the UI refuses to rename or move a
    /// locked note.
    pub fn rewrite_inbound_links(
        &mut self,
        inbound: &[(usize, Vec<String>)],
        new_stem: &str,
    ) -> Vec<(usize, io::Error)> {
        let mut failures = Vec::new();
        for (from, targets) in inbound {
            let Some(note) = self.notes.get(*from) else {
                continue;
            };
            let source = note.source.clone();
            let mut out = String::with_capacity(source.len());
            let mut last = 0;
            let mut changed = false;
            for link in parse_links(&source) {
                if link.target.is_empty() || !targets.iter().any(|t| t.as_str() == link.target) {
                    continue;
                }
                out.push_str(&source[last..link.start]);
                out.push_str("[[");
                out.push_str(new_stem);
                if let Some(heading) = &link.heading {
                    out.push('#');
                    out.push_str(heading);
                }
                if let Some(alias) = &link.alias {
                    out.push_str(link.alias_separator());
                    out.push_str(alias);
                }
                out.push_str("]]");
                last = link.end;
                changed = true;
            }
            if !changed {
                continue;
            }
            out.push_str(&source[last..]);
            if let Err(error) = self.write_note(*from, &out) {
                failures.push((*from, error));
            }
        }
        failures
    }

    /// SAF-06: rewrite wikilinks that pointed at notes inside a folder that was
    /// just renamed from `old_folder` to `new_folder`.
    ///
    /// Call this **after** [`Vault::rename_folder`]. The notes are already at
    /// their new paths, so resolution is replayed against the pre-rename layout:
    /// every link whose target resolved (by path, unique suffix, or bare title)
    /// to a note that used to live under `old_folder` is pointed at that note's
    /// new full stem. This also upgrades a bare title that resolved under the
    /// old folder to the canonical path-qualified form. Headings and aliases are
    /// preserved.
    ///
    /// Files are written one at a time through [`Vault::write_note`] (atomic per
    /// file). A failure leaves the folder rename in place and is returned as
    /// `(referrer id, error)` for the caller to surface; there is no rollback.
    ///
    /// `skip` is a note left byte for byte as it is (an open kanban that still
    /// has unsaved edits). Every other referrer is rewritten.
    pub fn rewrite_inbound_links_for_folder(
        &mut self,
        old_folder: &str,
        new_folder: &str,
        skip: Option<usize>,
    ) -> Vec<(usize, io::Error)> {
        let old_folder = old_folder.trim_matches('/');
        let new_folder = new_folder.trim_matches('/');
        if old_folder.is_empty() || old_folder == new_folder {
            return Vec::new();
        }
        let old_prefix = format!("{old_folder}/");
        let new_prefix = format!("{new_folder}/");
        let old_prefix_lower = old_prefix.to_lowercase();
        // Reconstruct the pre-rename rel for every note. Only notes now under
        // the new folder moved; everything else kept its path.
        let old_rels: Vec<String> = self
            .notes
            .iter()
            .map(|note| match note.rel.strip_prefix(&new_prefix) {
                Some(rest) => format!("{old_prefix}{rest}"),
                None => note.rel.clone(),
            })
            .collect();
        let old_stems: Vec<String> = old_rels
            .iter()
            .map(|rel| rel.strip_suffix(".md").unwrap_or(rel).to_owned())
            .collect();

        // Rewrite in memory first: `write_note` reindexes, which would change
        // the live resolution this pass is deliberately replaying.
        let mut edits = Vec::new();
        for note in &self.notes {
            if Some(note.id) == skip {
                continue;
            }
            let mut out = String::with_capacity(note.source.len());
            let mut last = 0;
            let mut changed = false;
            for link in parse_links(&note.source) {
                if link.target.is_empty() {
                    continue;
                }
                let Some(winner) = self.resolve_in_old_layout(&link.target, &old_rels, &old_stems)
                else {
                    continue;
                };
                if !old_stems[winner]
                    .to_lowercase()
                    .starts_with(&old_prefix_lower)
                {
                    continue;
                }
                let new_stem = self.notes[winner].stem();
                if link.target == new_stem {
                    continue;
                }
                out.push_str(&note.source[last..link.start]);
                out.push_str("[[");
                out.push_str(new_stem);
                if let Some(heading) = &link.heading {
                    out.push('#');
                    out.push_str(heading);
                }
                if let Some(alias) = &link.alias {
                    out.push_str(link.alias_separator());
                    out.push_str(alias);
                }
                out.push_str("]]");
                last = link.end;
                changed = true;
            }
            if changed {
                out.push_str(&note.source[last..]);
                edits.push((note.id, out));
            }
        }

        let mut failures = Vec::new();
        for (id, source) in edits {
            if let Err(error) = self.write_note(id, &source) {
                failures.push((id, error));
            }
        }
        failures
    }

    /// Resolve `target` against a layout captured before a folder rename.
    /// Mirrors [`Vault::resolve`] (exact path stem, then a unique suffix,
    /// then bare title with the deterministic smallest `rel`) but uses
    /// `old_rels`/`old_stems` for the moved notes. Titles do not change when
    /// a folder is renamed. An ambiguous suffix resolves to `None` here too,
    /// so a folder rewrite never picks an arbitrary target.
    fn resolve_in_old_layout(
        &self,
        target: &str,
        old_rels: &[String],
        old_stems: &[String],
    ) -> Option<usize> {
        let target = normalise_target(target);
        if target.is_empty() {
            return None;
        }
        let lower = target.to_lowercase();
        let mut best: Option<usize> = None;
        let consider = |id: usize, best: &mut Option<usize>| {
            let better = best.is_none_or(|current| {
                let (a, b) = (&old_rels[id], &old_rels[current]);
                (a.to_lowercase(), a.as_str()) < (b.to_lowercase(), b.as_str())
            });
            if better {
                *best = Some(id);
            }
        };
        if lower.contains('/') {
            for (id, stem) in old_stems.iter().enumerate() {
                if stem.to_lowercase() == lower {
                    consider(id, &mut best);
                }
            }
            if best.is_some() {
                return best;
            }
            let tail = format!("/{lower}");
            let mut matches = old_stems
                .iter()
                .enumerate()
                .filter(|(_, stem)| stem.to_lowercase().ends_with(&tail));
            let (id, _) = matches.next()?;
            if matches.next().is_some() {
                return None;
            }
            return Some(id);
        } else {
            for note in &self.notes {
                if note.title.to_lowercase() == lower {
                    consider(note.id, &mut best);
                }
            }
        }
        best
    }

    /// Replace one note's source atomically on disk and in the index.
    ///
    /// The in-memory note and the index are updated only after the rename
    /// succeeds, so a failed write leaves both the file and `note.source`
    /// unchanged.
    ///
    /// This always clears a locked note's session overlay, even when the new
    /// source is an envelope: the writer supplied no plaintext, so the index
    /// cannot stay honest about the body. The note becomes locked but not
    /// unlocked. The lock save path uses [`Vault::write_locked_note`], which
    /// writes the envelope and the exact plaintext that was sealed together.
    pub fn write_note(&mut self, id: usize, source: &str) -> io::Result<()> {
        self.store
            .write_atomic(&self.notes[id].path, source.as_bytes())?;
        self.notes[id].source = source.to_owned();
        self.notes[id].set_unlocked_source(None);
        self.reindex();
        Ok(())
    }

    /// Write a sealed note: its envelope on disk and `Note.source`, plus the
    /// exact plaintext that was sealed as the session overlay, then reindex
    /// once.
    ///
    /// `envelope` must be a locked-note envelope (for example from
    /// `SessionKey::seal`) and `plaintext` the text it was produced from. A
    /// non-envelope is refused rather than writing plaintext through the lock
    /// save path. This is the only write that can keep the overlay current:
    /// the index is rebuilt from the new body in the same step, instead of
    /// falling back to the text from the last unlock.
    pub fn write_locked_note(
        &mut self,
        id: usize,
        envelope: &str,
        plaintext: &str,
    ) -> io::Result<()> {
        if !crate::note_lock::is_locked(envelope) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "write_locked_note requires a locked-note envelope",
            ));
        }
        self.store
            .write_atomic(&self.notes[id].path, envelope.as_bytes())?;
        let note = &mut self.notes[id];
        note.source = envelope.to_owned();
        note.set_unlocked_source(Some(plaintext.to_owned()));
        self.reindex();
        Ok(())
    }

    /// Install a locked note's plaintext as a session-only overlay and reindex.
    ///
    /// The overlay never reaches disk or [`Note::source`]: it exists so search,
    /// tags, links, snippets and kanban detection can read an unlocked note
    /// without the vault model holding its text in an envelope field. It is
    /// dropped by [`Vault::clear_unlocked_source`], by [`Vault::write_note`]
    /// and with the vault when the session ends. Only
    /// [`Vault::write_locked_note`] replaces it with newer sealed text.
    /// Unknown ids are ignored (the note may have been deleted).
    pub fn set_unlocked_source(&mut self, id: usize, text: String) {
        if let Some(note) = self.notes.get_mut(id) {
            note.set_unlocked_source(Some(text));
        }
        self.reindex();
    }

    /// Drop a locked note's session overlay and reindex, removing its body,
    /// tags and outgoing links from the index again. Unknown ids are ignored.
    pub fn clear_unlocked_source(&mut self, id: usize) {
        if let Some(note) = self.notes.get_mut(id) {
            note.set_unlocked_source(None);
        }
        self.reindex();
    }

    /// A note file's write identity `(mtime, length)`.
    ///
    /// This is the token the guarded writes compare against: capture it before
    /// an edit and pass it to [`Vault::write_note_if_unmodified`] (or
    /// [`Vault::write_locked_note_if_unmodified`]) so another writer's change is
    /// never replaced silently. On the filesystem the first part is the file's
    /// modification time; [`MemoryStore`] supplies a logical write stamp, so a
    /// same-length rewrite still changes the identity. The conflict flow built
    /// on it lives in `muninn-ui`: `ConflictState` holds the identity the editor
    /// last saw and what was observed when a save was refused, and the conflict
    /// bar resolves it with keep-mine, load-theirs or save-copy.
    pub fn disk_state(&self, id: usize) -> io::Result<(Option<SystemTime>, u64)> {
        let meta = self.store.metadata(&self.notes[id].path)?;
        Ok((meta.modified, meta.len))
    }

    /// Guarded write: overwrite only when the disk still matches `expected`,
    /// the identity from [`Vault::disk_state`].
    ///
    /// Returns `Ok(false)` when another writer changed the file first; the
    /// file, the note and the index are left untouched in that case. The
    /// check is best-effort (a writer can still race between the stat and the
    /// rename), which is enough to avoid clobbering a git checkout or an
    /// external editor in normal use.
    pub fn write_note_if_unmodified(
        &mut self,
        id: usize,
        source: &str,
        expected: (Option<SystemTime>, u64),
    ) -> io::Result<bool> {
        if self.disk_state(id)? != expected {
            return Ok(false);
        }
        self.write_note(id, source)?;
        Ok(true)
    }

    /// [`Vault::write_locked_note`] with the [`Vault::write_note_if_unmodified`]
    /// precondition: write nothing and return `Ok(false)` when the file no
    /// longer matches `expected`. The disk file, `note.source` and the session
    /// overlay are all left untouched in that case.
    pub fn write_locked_note_if_unmodified(
        &mut self,
        id: usize,
        envelope: &str,
        plaintext: &str,
        expected: (Option<SystemTime>, u64),
    ) -> io::Result<bool> {
        if self.disk_state(id)? != expected {
            return Ok(false);
        }
        self.write_locked_note(id, envelope, plaintext)?;
        Ok(true)
    }

    /// Create `title.md` (or `title 2.md`, …) at the vault root, returning
    /// its path. Kept for callers that mean “at the root”; new notes created
    /// from a selected note or folder should use [`Vault::create_note_in`].
    pub fn create_note(&self, title: &str) -> io::Result<PathBuf> {
        self.create_note_in(title, "")
    }

    /// Create `title.md` (or `title 2.md`, …) inside `folder` (a
    /// vault-relative directory, `""` for the root), returning its path.
    /// The folder is created when missing. The de-duplication counter is per
    /// folder, so `folder/Untitled.md` and `folder/Untitled 2.md` are
    /// independent of the root.
    pub fn create_note_in(&self, title: &str, folder: &str) -> io::Result<PathBuf> {
        let title = sanitise_note_title(title);
        let body = format!("# {title}\n\n");
        self.create_note_file(&title, folder, body.as_bytes())
    }

    /// Create `title.md` (or `title 2.md`, …) inside `folder` with `body`
    /// written atomically and exclusively, returning its path.
    ///
    /// Document import writes a converted note this way: the body is complete
    /// before the file exists, so there is no empty stub on disk and no second
    /// write to race a sync or a watcher. The title is sanitised and deduped
    /// exactly like [`Vault::create_note_in`]; an existing file is never
    /// overwritten.
    pub fn create_note_with_body_in(
        &self,
        title: &str,
        folder: &str,
        body: &str,
    ) -> io::Result<PathBuf> {
        let title = sanitise_note_title(title);
        self.create_note_file(&title, folder, body.as_bytes())
    }

    /// The shared title dedupe and exclusive create behind
    /// [`Vault::create_note_in`] and [`Vault::create_note_with_body_in`].
    fn create_note_file(&self, title: &str, folder: &str, body: &[u8]) -> io::Result<PathBuf> {
        let dir = self.new_file_dir(folder)?;
        let mut n = 1;
        loop {
            let name = if n == 1 {
                format!("{title}.md")
            } else {
                format!("{title} {n}.md")
            };
            let path = dir.join(name);
            match self.store.create_new(&path, body) {
                Ok(()) => return Ok(path),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => n += 1,
                Err(error) => return Err(error),
            }
        }
    }

    /// Board slice 8: create an empty board named `title` (sanitised like a
    /// note title) in `folder`, as `Title.excalidraw`, or `Title 2…` when
    /// that name is taken; never overwrites. The folder is resolved like a
    /// note's (`..` and hidden parts dropped), and a folder that resolves
    /// outside the vault (a symlink) is refused.
    pub fn create_board_in(&self, title: &str, folder: &str) -> io::Result<PathBuf> {
        let title = sanitise_note_title(title);
        let dir = self.new_file_dir(folder)?;
        let body = crate::Board::new().to_json();
        let mut n = 1;
        loop {
            let name = if n == 1 {
                format!("{title}.excalidraw")
            } else {
                format!("{title} {n}.excalidraw")
            };
            let path = dir.join(name);
            match self.store.create_new(&path, body.as_bytes()) {
                Ok(()) => return Ok(path),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => n += 1,
                Err(error) => return Err(error),
            }
        }
    }

    /// The folder a new board or kanban goes in, made if missing. `folder`
    /// is resolved like a note's (`..` and hidden parts dropped), and a
    /// folder that resolves outside the vault (a symlink) is refused.
    pub(crate) fn new_file_dir(&self, folder: &str) -> io::Result<PathBuf> {
        let dir = folder_dir(&self.root, folder);
        self.require_inside(&dir)?;
        self.store.create_dir_all(&dir)?;
        // And again once it exists, in case a part changed in between.
        self.require_inside(&dir)?;
        Ok(dir)
    }

    /// Refuse a path whose deepest existing ancestor resolves outside the
    /// vault. A link out of the vault must not get folders created on the far
    /// side, and a folder or rename must not read or write through it.
    fn require_inside(&self, path: &Path) -> io::Result<()> {
        let root = self.store.canonicalize(&self.root)?;
        let existing = path
            .ancestors()
            .find(|ancestor| self.store.exists(ancestor))
            .unwrap_or(&self.root);
        if !self.store.canonicalize(existing)?.starts_with(&root) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                muninn_i18n::outside_vault(path.display()),
            ));
        }
        Ok(())
    }

    /// Board rename: rename the board at `path` to `new_name` in its own
    /// folder, returning the new path. The name is checked by [`board_name`]
    /// (refused, never rewritten) and `.excalidraw` stays implicit. The board
    /// must be a plain file inside the vault (no symlink, no folder that
    /// resolves outside it), and a different existing file is never
    /// overwritten. A target that is the same file (#292, a case-only rename
    /// on a case-insensitive disk) goes through a dot-prefixed temp name in
    /// two store-rename hops: the temp is invisible to the vault scan and the
    /// hop is rolled back if the second rename fails. Every other rename is
    /// one store rename, so the file is never half-moved. Renaming to the same
    /// name returns the path unchanged.
    pub fn rename_board(&self, path: &Path, new_name: &str) -> io::Result<PathBuf> {
        let name = board_name(new_name)?;
        let outside = || {
            io::Error::new(
                io::ErrorKind::PermissionDenied,
                muninn_i18n::not_a_board_in_vault(path.display()),
            )
        };
        let root = self.store.canonicalize(&self.root)?;
        let rel = path.strip_prefix(&self.root).map_err(|_| outside())?;
        if !rel
            .components()
            .all(|c| matches!(c, std::path::Component::Normal(_)))
        {
            return Err(outside());
        }
        let dir = path.parent().ok_or_else(outside)?;
        if !self.store.canonicalize(dir)?.starts_with(&root) {
            return Err(outside());
        }
        let meta = self.store.symlink_metadata(path)?;
        if meta.symlink || !meta.is_file() {
            return Err(outside());
        }
        let target = dir.join(format!("{name}.{}", crate::BOARD_EXTENSION));
        if target == path {
            return Ok(target);
        }
        if self.store.symlink_metadata(&target).is_ok() {
            // #292: a case-only rename on a case-insensitive disk "exists"
            // as the same file. Store identity tells it apart from
            // someone else's file, which is still kept.
            if same_file_as(&*self.store, path, &target) {
                rename_through_temp(&*self.store, path, &target)?;
            } else {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    muninn_i18n::already_exists(format!("{name}.{}", crate::BOARD_EXTENSION)),
                ));
            }
        } else {
            self.store.rename(path, &target)?;
        }
        Ok(target)
    }

    /// Board rename: notes whose `![[Board.excalidraw]]` embeds (or plain
    /// `[[Board.excalidraw]]` links) resolve to the board at `board`, with the
    /// distinct target spellings that do. The board-file counterpart of
    /// [`Vault::link_referrers`]: computed before the rename, while the old
    /// path still resolves, and handed to [`Vault::rewrite_board_embeds`].
    #[must_use]
    pub fn board_embed_referrers(&self, board: &Path) -> Vec<(usize, Vec<String>)> {
        let Ok(want) = self.store.canonicalize(board) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for note in &self.notes {
            let mut targets: Vec<String> = Vec::new();
            for link in parse_links(&note.source) {
                let name = link.target.rsplit(['/', '\\']).next().unwrap_or("");
                if !crate::preview::is_board_name(name) || targets.contains(&link.target) {
                    continue;
                }
                let here = self
                    .attachment_path(&link.target, note.id)
                    .and_then(|p| self.store.canonicalize(&p).ok());
                if here.as_ref() == Some(&want) {
                    targets.push(link.target.clone());
                }
            }
            if !targets.is_empty() {
                out.push((note.id, targets));
            }
        }
        out
    }

    /// Board rename: point the links found by [`Vault::board_embed_referrers`]
    /// at the board's new file name (`new_path`), keeping each one's folder
    /// part, heading and alias. Written like [`Vault::rewrite_inbound_links`]:
    /// one atomic [`Vault::write_note`] per file, failures returned, no
    /// rollback of the rename.
    pub fn rewrite_board_embeds(
        &mut self,
        inbound: &[(usize, Vec<String>)],
        new_path: &Path,
    ) -> Vec<(usize, io::Error)> {
        let Some(file) = new_path.file_name().and_then(|n| n.to_str()) else {
            return Vec::new();
        };
        let mut failures = Vec::new();
        for (from, targets) in inbound {
            let Some(note) = self.notes.get(*from) else {
                continue;
            };
            let source = note.source.clone();
            let mut out = String::with_capacity(source.len());
            let mut last = 0;
            let mut changed = false;
            for link in parse_links(&source) {
                if !targets.iter().any(|t| t.as_str() == link.target) {
                    continue;
                }
                let folder = match link.target.rfind(['/', '\\']) {
                    Some(at) => &link.target[..=at],
                    None => "",
                };
                out.push_str(&source[last..link.start]);
                out.push_str("[[");
                out.push_str(folder);
                out.push_str(file);
                if let Some(heading) = &link.heading {
                    out.push('#');
                    out.push_str(heading);
                }
                if let Some(alias) = &link.alias {
                    out.push_str(link.alias_separator());
                    out.push_str(alias);
                }
                out.push_str("]]");
                last = link.end;
                changed = true;
            }
            if !changed {
                continue;
            }
            out.push_str(&source[last..]);
            if let Err(error) = self.write_note(*from, &out) {
                failures.push((*from, error));
            }
        }
        failures
    }

    /// Rename a note's stem (file name) in place, keeping its folder. The
    /// new title is sanitised like a create name; an existing target file is
    /// an error (never overwrite), except when it is the same file (#292, a
    /// case-only rename on a case-insensitive disk): that rename goes through
    /// a dot-prefixed temp name in two store-rename hops, rolled back if the
    /// second hop fails. Updates the note and the index, so the graph node
    /// title follows.
    pub fn rename_note(&mut self, id: usize, new_title: &str) -> io::Result<PathBuf> {
        let old = self.notes[id].path.clone();
        let title = sanitise_note_title(new_title);
        let dir = old
            .parent()
            .map(PathBuf::from)
            .unwrap_or_else(|| self.root.clone());
        let target = dir.join(format!("{title}.md"));
        if target == old {
            return Ok(target);
        }
        if self.store.exists(&target) {
            // #292: on a case-insensitive disk `leaves.md` and `Leaves.md`
            // are one file; a plain rename would be a no-op, so hop through
            // a hidden temp name. A different file is still a collision.
            if same_file_as(&*self.store, &old, &target) {
                rename_through_temp(&*self.store, &old, &target)?;
            } else {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    muninn_i18n::already_exists(target.display()),
                ));
            }
        } else {
            self.store.rename(&old, &target)?;
        }
        self.apply_path(id, &target);
        Ok(target)
    }

    /// The vault-relative path [`Vault::rename_note`] will give note `id`.
    ///
    /// A locked note has to seal its new envelope *before* the file moves, and
    /// the envelope binds the note id, so the caller needs the target name up
    /// front. This uses the same sanitisation and directory as the rename
    /// itself, so the sealed id and the file that appears cannot disagree.
    #[must_use]
    pub fn rename_target_rel(&self, id: usize, new_title: &str) -> Option<String> {
        let old = self.notes.get(id)?;
        let dir = old.path.parent().unwrap_or(&self.root);
        let target = dir.join(format!("{}.md", sanitise_note_title(new_title)));
        Self::relative_text(&target, &self.root)
    }

    /// The vault-relative path [`Vault::move_note`] will give note `id`.
    ///
    /// The move counterpart of [`Vault::rename_target_rel`], for the same
    /// seal-before-move reason. `folder_dir` is reused so a caller cannot
    /// compute an id the file will not have.
    #[must_use]
    pub fn move_target_rel(&self, id: usize, folder: &str) -> Option<String> {
        let name = self.notes.get(id)?.path.file_name()?;
        let target = folder_dir(&self.root, folder).join(name);
        Self::relative_text(&target, &self.root)
    }

    /// `path` relative to `root`, with `/` separators. `None` when it is not
    /// under the vault at all (the rename/move would be refused).
    fn relative_text(path: &Path, root: &Path) -> Option<String> {
        rel_path(path, root)
    }

    /// Delete a note's file and its index entry.
    ///
    /// This is the permanent variant; the UI deletes through
    /// [`Vault::delete_note_to_trash`] so the action can be undone.
    pub fn delete_note(&mut self, id: usize) -> io::Result<()> {
        self.store.remove_file(&self.notes[id].path)?;
        self.notes.remove(id);
        for (i, note) in self.notes.iter_mut().enumerate() {
            note.id = i;
        }
        self.reindex();
        Ok(())
    }

    /// Move a note's file into the vault-local trash and drop it from the
    /// index, returning the trash-relative path for [`Vault::restore_note`].
    ///
    /// Layout: `.muninn-trash/<unix timestamp>[-n]/<original vault-relative
    /// path>`. The nested path is preserved so restoring is a plain rename
    /// back to where the note came from; the timestamp folder is unique even
    /// for repeated deletes in the same second (`-2`, `-3`, …). The move is a
    /// same-store `rename`, so it is atomic with no copy and no new
    /// dependency. On failure the note and its index entry stay untouched.
    ///
    /// `now_secs` is the Unix-seconds stamp for the slot, passed in rather than
    /// read from the wall clock so a front end without a system clock (or a
    /// test) owns the choice. The UI passes the same `unix_now()` value it uses
    /// for its other timestamps.
    ///
    /// Only note deletes are trashed; [`Vault::delete_folder`] stays a
    /// permanent empty-folder `remove_dir`.
    pub fn delete_note_to_trash(&mut self, id: usize, now_secs: u64) -> io::Result<String> {
        let source = self.notes[id].path.clone();
        let rel = self.notes[id].rel.clone();
        let trash = self.root.join(Self::TRASH_DIR);
        self.store.create_dir_all(&trash)?;
        let mut slot = trash.join(now_secs.to_string());
        let mut suffix = 2;
        while self.store.exists(&slot) {
            slot = trash.join(format!("{now_secs}-{suffix}"));
            suffix += 1;
        }
        let target = slot.join(&rel);
        if self.store.exists(&target) {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                muninn_i18n::already_exists(target.display()),
            ));
        }
        if let Some(parent) = target.parent() {
            self.store.create_dir_all(parent)?;
        }
        self.store.rename(&source, &target)?;
        self.notes.remove(id);
        for (i, note) in self.notes.iter_mut().enumerate() {
            note.id = i;
        }
        self.reindex();
        // Pruning is a budget, not part of the delete: a read-only or busy
        // trash folder must never turn a successful move into an error. The
        // slot just created is protected so the UI's undo target always exists.
        self.prune_trash_keeping(Some(&slot));
        Ok(rel_path(&target, &self.root).unwrap_or_default())
    }

    /// Files and bytes currently held under [`Vault::TRASH_DIR`]. A missing or
    /// unreadable trash folder reads as `(0, 0)`; this is a readout and prune
    /// input, never an error path.
    #[must_use]
    pub fn trash_size(&self) -> (usize, u64) {
        trash_usage(&*self.store, &self.root.join(Self::TRASH_DIR))
    }

    /// Number of files currently held under [`Vault::TRASH_DIR`]. Equivalent
    /// to the first half of [`Vault::trash_size`]; malformed or unreadable
    /// trash entries do not fail the readout.
    #[must_use]
    pub fn trash_count(&self) -> usize {
        self.trash_size().0
    }

    /// List the files in the vault-local trash, newest deletion first.
    ///
    /// The walk understands the `.muninn-trash/<timestamp>[-n]/<original
    /// nested path>` layout produced by [`Vault::delete_note_to_trash`]. It
    /// reads only through the store (so [`MemoryStore`] works too), ignores
    /// symlinks, malformed slot directories, top-level stray files and path
    /// segments that could escape (`..`, empty, or containing a separator),
    /// and sorts by timestamp then slot suffix so repeated same-second deletes
    /// still appear newest first. Sizes come from [`VaultStore::metadata`].
    #[must_use]
    pub fn list_trash(&self) -> Vec<TrashEntry> {
        let trash = self.root.join(Self::TRASH_DIR);
        let Ok(slots) = self.store.read_dir(&trash) else {
            return Vec::new();
        };
        let mut entries: Vec<((u64, u64), TrashEntry)> = Vec::new();
        for slot_entry in slots {
            if slot_entry.symlink || slot_entry.kind != crate::store::EntryKind::Dir {
                continue;
            }
            let Some(slot) = slot_entry.name.to_str() else {
                continue;
            };
            let Some((deleted_at, suffix)) = parse_trash_slot(slot) else {
                continue;
            };
            let mut files = Vec::new();
            collect_trash_files(&*self.store, &slot_entry.path, "", 0, &mut files);
            for (original, size_bytes) in files {
                let rel = format!("{}/{}/{}", Self::TRASH_DIR, slot, original);
                let is_note = Path::new(&original)
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("md"));
                entries.push((
                    (deleted_at, suffix),
                    TrashEntry {
                        rel,
                        slot: slot.to_owned(),
                        original,
                        deleted_at,
                        size_bytes,
                        is_note,
                    },
                ));
            }
        }
        entries.sort_by(|(key_a, entry_a), (key_b, entry_b)| {
            key_b
                .0
                .cmp(&key_a.0)
                .then_with(|| key_b.1.cmp(&key_a.1))
                .then_with(|| entry_a.rel.cmp(&entry_b.rel))
        });
        entries.into_iter().map(|(_, entry)| entry).collect()
    }

    /// Delete everything under [`Vault::TRASH_DIR`], leaving live notes alone.
    ///
    /// The folder is renamed to a unique hidden sibling first, so the vault's
    /// visible tree is unchanged even if removing the renamed copy fails
    /// part-way. A missing trash folder is success.
    pub fn empty_trash(&self) -> io::Result<()> {
        let trash = self.root.join(Self::TRASH_DIR);
        if !self.store.exists(&trash) {
            return Ok(());
        }
        let temp = self.root.join(format!(
            "{}.emptying-{}-{}",
            Self::TRASH_DIR,
            std::process::id(),
            TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        self.store.rename(&trash, &temp)?;
        self.store.remove_dir_all(&temp)
    }

    /// Test-only explicit prune entry point; production deletes protect their
    /// own slot through [`Vault::prune_trash_keeping`].
    #[cfg(test)]
    fn prune_trash(&self) {
        self.prune_trash_keeping(None);
    }

    /// Enforce [`Vault::TRASH_MAX_ENTRIES`] and [`Vault::TRASH_MAX_BYTES`] by
    /// removing whole timestamp folders, oldest first, never removing `keep`
    /// or the newest slot. Every error is ignored: the user asked to delete a
    /// note, and a full or unwritable trash folder must not make that fail. A
    /// delete protects its own slot so Undo can restore it even when that one
    /// file alone exceeds the byte budget; it becomes eligible on the next
    /// delete or Empty trash.
    fn prune_trash_keeping(&self, keep: Option<&Path>) {
        let trash = self.root.join(Self::TRASH_DIR);
        let Ok(entries) = self.store.read_dir(&trash) else {
            return;
        };
        let mut slots: Vec<(u64, u64, PathBuf)> = entries
            .into_iter()
            .filter_map(|entry| {
                if entry.kind != crate::store::EntryKind::Dir {
                    return None;
                }
                let (stamp, suffix) = parse_trash_slot(&entry.name.to_string_lossy())?;
                Some((stamp, suffix, entry.path))
            })
            .collect();
        slots.sort_by_key(|(stamp, suffix, _)| (*stamp, *suffix));
        let newest = slots.last().map(|(_, _, path)| path.clone());
        let protected = |path: &Path| {
            keep.is_some_and(|keep| keep == path)
                || newest.as_deref().is_some_and(|newest| newest == path)
        };
        let (mut files, mut bytes) = self.trash_size();
        for (_, _, path) in slots {
            if files <= Self::TRASH_MAX_ENTRIES && bytes <= Self::TRASH_MAX_BYTES {
                break;
            }
            if protected(&path) {
                continue;
            }
            let (slot_files, slot_bytes) = trash_usage(&*self.store, &path);
            // A failed removal stays for the next prune; this loop still moves
            // on instead of retrying the same folder.
            if self.store.remove_dir_all(&path).is_ok() {
                files = files.saturating_sub(slot_files);
                bytes = bytes.saturating_sub(slot_bytes);
            }
        }
    }

    /// Restore a note previously moved by [`Vault::delete_note_to_trash`].
    ///
    /// `trash_rel` is the vault-relative path returned by the delete. The file
    /// is renamed back to its original location; an existing target is an
    /// error and is never overwritten. A successful restore rescans the vault,
    /// so ids, links and folders match the file exactly.
    pub fn restore_note(&mut self, trash_rel: &str) -> io::Result<PathBuf> {
        let trash_rel = trash_rel.replace('\\', "/");
        let invalid = || {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                muninn_i18n::not_a_trash_path(&trash_rel),
            )
        };
        let rest = trash_rel
            .strip_prefix(Self::TRASH_DIR)
            .and_then(|rest| rest.strip_prefix('/'))
            .ok_or_else(invalid)?;
        let (slot, original) = rest.split_once('/').ok_or_else(invalid)?;
        // Reject a slot or a path that could escape the vault. Only the
        // timestamp folder and the original nested path are accepted.
        if slot.is_empty()
            || slot == "."
            || slot == ".."
            || original.is_empty()
            || original
                .split('/')
                .any(|part| part.is_empty() || part == "." || part == "..")
        {
            return Err(invalid());
        }
        let source = self.root.join(&trash_rel);
        self.require_inside(&source)?;
        if !self.store.is_file(&source) {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                muninn_i18n::no_longer_in_trash(&trash_rel),
            ));
        }
        let target = self.root.join(original);
        self.require_inside(&target)?;
        if self.store.exists(&target) {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                muninn_i18n::already_exists(target.display()),
            ));
        }
        if let Some(parent) = target.parent() {
            self.store.create_dir_all(parent)?;
            self.require_inside(&target)?;
        }
        self.store.rename(&source, &target)?;
        *self = Vault::open(self.store.clone())?;
        Ok(target)
    }

    /// Restore one trash entry, for example a [`TrashEntry::rel`] returned by
    /// [`Vault::list_trash`].
    ///
    /// This is the strict listing-facing counterpart of [`Vault::restore_note`]:
    /// the path must name a well-formed timestamp slot and a non-empty original
    /// nested path, and restoring refuses to overwrite an existing file. The
    /// restore renames the bytes back verbatim (so a locked-note envelope stays
    /// an envelope) and rebuilds the vault index so ids, links and folders
    /// match the restored file.
    pub fn restore_trash_entry(&mut self, trash_rel: &str) -> io::Result<PathBuf> {
        let invalid = || {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                muninn_i18n::not_a_trash_path(trash_rel),
            )
        };
        let normalised = trash_rel.replace('\\', "/");
        let rest = normalised
            .strip_prefix(Self::TRASH_DIR)
            .and_then(|rest| rest.strip_prefix('/'))
            .ok_or_else(invalid)?;
        let (slot, original) = rest.split_once('/').ok_or_else(invalid)?;
        let slot_is_valid = parse_trash_slot(slot).is_some();
        let original_is_safe = valid_trash_original(original);
        if !slot_is_valid || !original_is_safe {
            return Err(invalid());
        }
        self.restore_note(&normalised)
    }

    /// Move a note into an existing `folder` (`""` = root), keeping its file
    /// name. An existing target file is an error.
    pub fn move_note(&mut self, id: usize, folder: &str) -> io::Result<PathBuf> {
        let old = self.notes[id].path.clone();
        let dir = folder_dir(&self.root, folder);
        // Refuse a destination reached through a link out of the vault before
        // the rename can carry the note outside.
        self.require_inside(&dir)?;
        if !self.store.is_dir(&dir) {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                muninn_i18n::not_a_folder(dir.display()),
            ));
        }
        let name = old
            .file_name()
            .map(|n| n.to_owned())
            .unwrap_or_else(|| "Untitled.md".into());
        let target = dir.join(name);
        if target == old {
            return Ok(target);
        }
        if self.store.exists(&target) {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                muninn_i18n::already_exists(target.display()),
            ));
        }
        self.store.rename(&old, &target)?;
        self.apply_path(id, &target);
        Ok(target)
    }

    fn apply_path(&mut self, id: usize, path: &Path) {
        let rel = rel_path(path, &self.root).unwrap_or_default();
        let title = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_owned();
        let note = &mut self.notes[id];
        note.path = path.to_path_buf();
        note.rel = rel;
        note.title = title;
        self.reindex();
    }

    /// Create `name` as a folder under `parent` (`""` = vault root),
    /// returning its absolute path. An existing folder is an error.
    pub fn create_folder(&mut self, parent: &str, name: &str) -> io::Result<PathBuf> {
        let name = sanitise_folder_name(name);
        if name.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                muninn_i18n::t(muninn_i18n::Key::VaultEmptyFolderName),
            ));
        }
        let parent_dir = folder_dir(&self.root, parent);
        // Same containment rule as a new note or board: never create through a
        // link that escapes the vault, and re-check after every folder made.
        self.require_inside(&parent_dir)?;
        self.store.create_dir_all(&parent_dir)?;
        self.require_inside(&parent_dir)?;
        let dir = parent_dir.join(name.clone());
        if self.store.exists(&dir) {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                muninn_i18n::already_exists(dir.display()),
            ));
        }
        self.store.create_dir(&dir)?;
        let rel = if parent.is_empty() {
            name
        } else {
            format!("{}/{}", parent.trim_matches('/'), name)
        };
        if !self.dirs.iter().any(|d| d == &rel) {
            self.dirs.push(rel);
        }
        Ok(dir)
    }

    /// Rename one folder's last segment. `folder` is the vault-relative path
    /// of the folder to rename; `new_name` is its new last segment. A
    /// different existing target is refused; a same-file target (#292, a
    /// case-only rename on a case-insensitive disk) goes through a
    /// dot-prefixed temp name in two store-rename hops, rolled back if the
    /// second hop fails. Notes under the renamed folder keep resolving.
    pub fn rename_folder(&mut self, folder: &str, new_name: &str) -> io::Result<PathBuf> {
        let folder = folder.trim_matches('/');
        if folder.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                muninn_i18n::t(muninn_i18n::Key::VaultCannotRenameRoot),
            ));
        }
        let name = sanitise_folder_name(new_name);
        if name.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                muninn_i18n::t(muninn_i18n::Key::VaultEmptyFolderName),
            ));
        }
        let (parent, _old) = folder.rsplit_once('/').unwrap_or(("", folder));
        let source = folder_dir(&self.root, folder);
        let parent_dir = folder_dir(&self.root, parent);
        // Both ends are checked before the move: the source itself must resolve
        // inside the vault (a folder link out of it is refused), and the target
        // parent must too, or the rename would land outside.
        self.require_inside(&source)?;
        self.require_inside(&parent_dir)?;
        let target = parent_dir.join(name);
        if target == source {
            return Ok(target);
        }
        if self.store.exists(&target) {
            // #292: `notes` and `Notes` are one folder on a case-insensitive
            // disk, so flip the case through a hidden temp name instead of
            // treating the folder as its own collision.
            if same_file_as(&*self.store, &source, &target) {
                rename_through_temp(&*self.store, &source, &target)?;
            } else {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    muninn_i18n::already_exists(target.display()),
                ));
            }
        } else {
            self.store.rename(&source, &target)?;
        }
        let target_rel = rel_path(&target, &self.root).unwrap_or_default();
        let prefix = format!("{folder}/");
        for note in &mut self.notes {
            if let Some(rest) = note.rel.strip_prefix(&prefix) {
                note.rel = format!("{target_rel}/{rest}");
                note.path = self.root.join(&note.rel);
            }
        }
        for dir in &mut self.dirs {
            if dir == folder {
                *dir = target_rel.clone();
            } else if let Some(rest) = dir.strip_prefix(&prefix) {
                *dir = format!("{target_rel}/{rest}");
            }
        }
        self.reindex();
        Ok(target)
    }

    /// Delete an empty folder. A non-empty folder is an error; recursive
    /// deletes need explicit confirmation in the UI and are out of scope
    /// here by design.
    pub fn delete_folder(&mut self, folder: &str) -> io::Result<()> {
        let folder = folder.trim_matches('/');
        if folder.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                muninn_i18n::t(muninn_i18n::Key::VaultCannotDeleteRoot),
            ));
        }
        self.store.remove_dir(&folder_dir(&self.root, folder))?;
        self.dirs.retain(|d| d != folder);
        Ok(())
    }

    /// A one-line excerpt of `from` around its link to `target`, for the backlinks rail.
    #[must_use]
    pub fn snippet(&self, from: usize, target: usize) -> String {
        let note = &self.notes[from];
        // A locked note without a session overlay has no readable body. An
        // envelope's base64 is never shown as an excerpt.
        let Some(source) = note.readable_source() else {
            return String::new();
        };
        for link in parse_links(source) {
            // Self-links resolve to the containing note even for duplicates.
            let resolved = if link.target.is_empty() {
                Some(from)
            } else {
                self.resolve(&link.target)
            };
            if resolved != Some(target) {
                continue;
            }
            let start = source[..link.start].rfind('\n').map_or(0, |i| i + 1);
            let end = source[link.end..]
                .find('\n')
                .map_or(source.len(), |i| link.end + i);
            return excerpt(&source[start..end]);
        }
        excerpt(source)
    }
}

/// Group collected missing targets into sorted [`BrokenLink`] rows.
fn group_broken(broken: HashMap<String, (String, Vec<usize>)>) -> Vec<BrokenLink> {
    let mut rows: Vec<BrokenLink> = broken
        .into_values()
        .map(|(target, mut referrers)| {
            referrers.sort_unstable();
            referrers.dedup();
            BrokenLink { target, referrers }
        })
        .collect();
    rows.sort_by(|a, b| {
        a.target
            .to_lowercase()
            .cmp(&b.target.to_lowercase())
            .then_with(|| a.target.cmp(&b.target))
    });
    rows
}

/// #292: whether `target` names the same file or folder as `source` with a
/// name that differs only by case — how a case-only rename looks on a
/// case-insensitive store. Existence is probed first with `symlink_metadata`
/// so two missing paths never compare equal, and a symlink at the target is
/// someone else's, never the same file; the parents must match, and so must
/// the names ignoring case, so a hard link under a different name is still a
/// collision. The store supplies the final identity: an inode on Unix, the
/// case-folded key in memory.
fn same_file_as(store: &dyn VaultStore, source: &Path, target: &Path) -> bool {
    let Ok(entry) = store.symlink_metadata(target) else {
        return false;
    };
    if entry.symlink
        || source.parent() != target.parent()
        || !names_differ_only_by_case(source, target)
    {
        return false;
    }
    store.same_file(source, target)
}

/// #292: whether the two paths' last segments differ only by case, and so
/// can name one file on a case-insensitive disk. Byte-equal names are the
/// callers' own no-op early return and never reach this helper.
fn names_differ_only_by_case(source: &Path, target: &Path) -> bool {
    source
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_lowercase()
        == target
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_lowercase()
}

/// #292: rename `source` to `target` through a hidden, unique name in the
/// same directory. POSIX `rename(2)` is a no-op when both spellings resolve
/// to the same file, so a case-only rename needs two hops to flip the case.
/// The dot prefix keeps the intermediate invisible to `walk`; if the second
/// hop fails, a best-effort rollback restores the original path and the
/// original error is returned. Both hops go through the store, so a memory
/// store flips its key the same way a disk flips the name.
fn rename_through_temp(store: &dyn VaultStore, source: &Path, target: &Path) -> io::Result<()> {
    let dir = source.parent().unwrap_or_else(|| Path::new("."));
    let mut n = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let temp = loop {
        let candidate = dir.join(format!(".muninn-tmp-{}-{n}", std::process::id()));
        if store.symlink_metadata(&candidate).is_err() {
            break candidate;
        }
        n += 1;
    };
    store.rename(source, &temp)?;
    if let Err(error) = store.rename(&temp, target) {
        // The rollback is best effort: even if it fails, the temp name is
        // dot-prefixed and stays out of the vault scan.
        let _ = store.rename(&temp, source);
        return Err(error);
    }
    Ok(())
}

/// Normalise a resolve/search target the same way `parse_links` does before
/// the vault sees it: trim, unify separators, drop a leading `./` or `/` and
/// a `.md` suffix, and stop at a `#heading`.
fn normalise_target(target: &str) -> String {
    let mut target = target.trim().replace('\\', "/");
    // Headings are not part of the note identity (defensive: callers that
    // already split them are unaffected).
    if let Some(at) = target.find('#') {
        target.truncate(at);
    }
    let mut slice = target.as_str();
    while let Some(rest) = slice.strip_prefix("./").or_else(|| slice.strip_prefix('/')) {
        slice = rest;
    }
    if slice.len() != target.len() {
        target = slice.to_owned();
    }
    while target.ends_with('/') && target.len() > 1 {
        target.pop();
    }
    if target.to_ascii_lowercase().ends_with(".md") {
        target.truncate(target.len() - 3);
    }
    target.trim().to_owned()
}

/// Absolute directory for a vault-relative `folder` (`""` = root). Dot
/// segments are dropped so a note can never be created where the walk would
/// immediately hide it, and `..` can never escape the root.
fn folder_dir(root: &Path, folder: &str) -> PathBuf {
    let mut dir = root.to_path_buf();
    for part in folder.replace('\\', "/").split('/') {
        let part = part.trim();
        if part.is_empty() || part == "." || part == ".." || part.starts_with('.') {
            continue;
        }
        dir.push(part);
    }
    dir
}

/// Validate (or create) the vault root before scanning.
///
/// A missing root is created empty. An existing non-directory is
/// `NotADirectory`, and any other metadata/read_dir failure is the root's own
/// error: the scan must not turn a permission problem into "no notes".
fn prepare_root(store: &dyn VaultStore, root: &Path) -> io::Result<()> {
    match store.metadata(root) {
        Ok(meta) if !meta.is_dir() => {
            return Err(io::Error::new(
                io::ErrorKind::NotADirectory,
                muninn_i18n::not_a_folder(root.display()),
            ));
        }
        Ok(_) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            // A missing vault is created empty; anything else (permission,
            // loop, …) is the root's own failure and must be reported.
            store.create_dir_all(root)?;
        }
        Err(e) => return Err(e),
    }
    // The root is the vault itself: unlike a nested folder, a read_dir
    // failure here cannot be treated as "no notes".
    store.read_dir(root)?;
    Ok(())
}

/// Read one scanned path into a note, returning `None` when it cannot be
/// indexed (invalid UTF-8, permissions, unusable file name). The caller counts
/// those as skipped instead of failing the whole vault.
fn note_from_path(store: &dyn VaultStore, root: &Path, path: &Path, id: usize) -> Option<Note> {
    let source = store.read_to_string(path).ok()?;
    let rel = rel_path(path, root).unwrap_or_default();
    note_from_parts(path.to_path_buf(), rel, source, id)
}

/// The shared note construction behind [`note_from_path`] and
/// [`Vault::from_sources`]: title from the path's file stem, locked state from
/// the source, and no index fields yet (the vault's reindex fills those).
fn note_from_parts(path: PathBuf, rel: String, source: String, id: usize) -> Option<Note> {
    let title = Path::new(&rel)
        .file_stem()
        .and_then(|s| s.to_str())
        .map(str::to_owned)?;
    if title.is_empty() {
        return None;
    }
    let locked = crate::note_lock::is_locked(&source);
    Some(Note {
        id,
        path,
        rel,
        title,
        source,
        links: Vec::new(),
        backlinks: Vec::new(),
        tags: Vec::new(),
        kanban: false,
        locked,
        unlocked_source: None,
    })
}

/// Whether a caller-supplied [`NoteSource::rel`] names a file the vault walk
/// would find: a relative path with every segment visible and at most 12
/// folders deep. Anything else is ignored rather than indexed, matching a scan.
fn visible_source_rel(rel: &str) -> bool {
    if rel.is_empty() || rel.starts_with('/') || rel.contains('\\') {
        return false;
    }
    let parts: Vec<&str> = rel.split('/').collect();
    let Some((name, folders)) = parts.split_last() else {
        return false;
    };
    folders.len() <= 12
        && folders
            .iter()
            .all(|part| !part.is_empty() && !part.starts_with('.'))
        && !name.is_empty()
        && !name.starts_with('.')
}

/// [`visible_source_rel`] and additionally a `.md` note.
fn walkable_source_rel(rel: &str) -> bool {
    visible_source_rel(rel)
        && Path::new(rel)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("md"))
}

/// `path` relative to `root`, with `/` separators on every platform. `None`
/// when `path` is not under `root`.
///
/// The one rule for every stored vault path: Windows separators never leak into
/// a `rel`, and a file outside the vault has no vault path at all.
pub fn rel_path(path: &Path, root: &Path) -> Option<String> {
    path.strip_prefix(root).ok().map(slash_path)
}

/// A path rendered with `/` separators on every platform.
pub fn slash_path(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

/// Case-insensitive path order, then exact, so scans are deterministic.
pub(crate) fn sort_paths(paths: &mut [PathBuf]) {
    paths.sort_by(|a, b| {
        a.to_string_lossy()
            .to_lowercase()
            .cmp(&b.to_string_lossy().to_lowercase())
            .then_with(|| a.cmp(b))
    });
}

/// Collect files with an optional extension filter (case-insensitive) and
/// every visible folder under `dir`. Notes pass `Some("md")`; boards pass
/// [`BOARD_EXTENSION`](crate::BOARD_EXTENSION); a whole-vault listing passes
/// `None`. All callers share these rules: at most 12 levels, dot-entries
/// skipped, symlinks not followed.
pub(crate) fn walk(
    store: &dyn VaultStore,
    dir: &Path,
    out: &mut Vec<PathBuf>,
    dirs: &mut Vec<String>,
    root: &Path,
    depth: usize,
    ext: Option<&str>,
) {
    if depth > 12 {
        return;
    }
    let Ok(entries) = store.read_dir(dir) else {
        return;
    };
    // Seed the root itself so folders() always includes "".
    if depth == 0 {
        dirs.push(String::new());
    }
    for entry in entries {
        if entry.name.to_string_lossy().starts_with('.') {
            continue;
        }
        // The native store now lists links (so sync can refuse them); the
        // vault scan and trash budget keep their historical posture and skip
        // them rather than reading through a name that may leave the vault.
        if entry.symlink {
            continue;
        }
        if entry.kind == crate::store::EntryKind::Dir {
            if let Ok(rel) = entry.path.strip_prefix(root) {
                dirs.push(rel.to_string_lossy().replace('\\', "/"));
            }
            walk(store, &entry.path, out, dirs, root, depth + 1, ext);
        } else if ext.is_none_or(|ext| {
            entry
                .path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case(ext))
        }) {
            out.push(entry.path);
        }
    }
}

/// Files and bytes below `dir`, recursively. Unreadable entries are skipped:
/// the same best-effort posture as the trash budget that reads it.
fn trash_usage(store: &dyn VaultStore, dir: &Path) -> (usize, u64) {
    let Ok(entries) = store.read_dir(dir) else {
        return (0, 0);
    };
    let mut files = 0;
    let mut bytes = 0;
    for entry in entries {
        if entry.symlink {
            continue;
        }
        if entry.kind == crate::store::EntryKind::Dir {
            let (nested_files, nested_bytes) = trash_usage(store, &entry.path);
            files += nested_files;
            bytes += nested_bytes;
        } else {
            files += 1;
            bytes += store.metadata(&entry.path).map_or(0, |meta| meta.len);
        }
    }
    (files, bytes)
}

/// Recursively collect `(original nested path, size)` for every regular file
/// under one timestamp slot. Symlinks, non-UTF-8 names and segments that could
/// escape (`.`, `..`, separators) are ignored.
fn collect_trash_files(
    store: &dyn VaultStore,
    dir: &Path,
    prefix: &str,
    depth: usize,
    out: &mut Vec<(String, u64)>,
) {
    if depth > 64 {
        return;
    }
    let Ok(entries) = store.read_dir(dir) else {
        return;
    };
    for entry in entries {
        if entry.symlink {
            continue;
        }
        let Some(name) = entry.name.to_str() else {
            continue;
        };
        if name.is_empty() || name == "." || name == ".." || name.contains(['/', '\\']) {
            continue;
        }
        let original = if prefix.is_empty() {
            name.to_owned()
        } else {
            format!("{prefix}/{name}")
        };
        match entry.kind {
            crate::store::EntryKind::Dir => {
                collect_trash_files(store, &entry.path, &original, depth + 1, out);
            }
            crate::store::EntryKind::File => {
                let size = store.metadata(&entry.path).map_or(0, |meta| meta.len);
                out.push((original, size));
            }
        }
    }
}

/// The original path under a slot must stay a relative path inside the vault.
fn valid_trash_original(original: &str) -> bool {
    !original.is_empty()
        && original
            .split('/')
            .all(|part| !part.is_empty() && part != "." && part != "..")
}

/// Order a trash timestamp folder: `<unix seconds>` or `<unix seconds>-<n>`.
/// `None` for anything else, which is left alone rather than pruned.
fn parse_trash_slot(name: &str) -> Option<(u64, u64)> {
    match name.split_once('-') {
        Some((stamp, suffix)) => Some((stamp.parse().ok()?, suffix.parse().ok()?)),
        None => Some((name.parse().ok()?, 0)),
    }
}

/// Board rename: the board name `input` asks for, trimmed and without a
/// typed `.excalidraw`, or `InvalidInput` when it cannot be a board's file
/// name on every platform Muninn runs on: empty, a path (separators, `.` or
/// `..`), hidden (a leading `.`), a character Windows forbids or a control
/// character, a trailing `.`, or a reserved device name (`CON`, `NUL`, …).
/// Unlike a new note's title it is refused, not quietly rewritten, so the
/// name on disk is the one the user typed.
pub fn board_name(input: &str) -> io::Result<String> {
    let invalid = |why: &str| {
        Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            muninn_i18n::board_name_invalid(why),
        ))
    };
    let mut name = input.trim();
    // GK B-1: never slice at a byte offset that may sit inside a multibyte
    // character. `get` is `None` there, and the suffix is ASCII, so a name
    // that ends in the extension always has a boundary where it starts.
    let suffix = format!(".{}", crate::BOARD_EXTENSION);
    let cut = name.len().saturating_sub(suffix.len());
    if name
        .get(cut..)
        .is_some_and(|end| end.eq_ignore_ascii_case(&suffix))
    {
        name = name[..cut].trim_end();
    }
    if name.is_empty() {
        return invalid(muninn_i18n::t(muninn_i18n::Key::CoreBoardNameEmpty));
    }
    if name.contains(['/', '\\']) || name == "." || name == ".." {
        return invalid(muninn_i18n::t(muninn_i18n::Key::CoreBoardNameSeparators));
    }
    if name.starts_with('.') {
        return invalid(muninn_i18n::t(muninn_i18n::Key::CoreBoardNameHidden));
    }
    if name
        .chars()
        .any(|c| c.is_control() || matches!(c, ':' | '*' | '?' | '"' | '<' | '>' | '|'))
    {
        return invalid(muninn_i18n::t(muninn_i18n::Key::CoreBoardNameForbidden));
    }
    if name.ends_with('.') {
        return invalid(muninn_i18n::t(muninn_i18n::Key::CoreBoardNameTrailingDot));
    }
    if crate::portable::reserved_device_name(name) {
        return invalid(muninn_i18n::t(muninn_i18n::Key::CoreBoardNameReserved));
    }
    if let Some(reason) = crate::portable::component_error(name) {
        // The checks above keep their existing, more specific copy; this is the
        // shared table's backstop for a rule added there later.
        return invalid(match reason {
            crate::portable::NameError::ReservedDeviceName => {
                muninn_i18n::t(muninn_i18n::Key::CoreBoardNameReserved)
            }
            _ => muninn_i18n::t(muninn_i18n::Key::CoreBoardNameForbidden),
        });
    }
    Ok(name.to_owned())
}

/// Sanitise a single folder segment: like a title, but an empty result stays
/// empty so callers can reject it instead of silently inventing a name.
fn sanitise_folder_name(name: &str) -> String {
    let name = crate::portable::sanitise_component(name);
    if name.starts_with('.') {
        return String::new();
    }
    name
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::TempVault;

    #[test]
    fn chunked_scan_matches_a_full_load() {
        let tmp = TempVault::new(&[
            ("Alpha.md", "to [[Beta]] and [[folder/Gamma]]"),
            ("Beta.md", "back to [[Alpha]]"),
            ("folder/Gamma.md", "third, [[delta|Dee]]"),
            ("delta.md", "fourth"),
            ("folder/Delta.md", "duplicate title, [[Gamma]]"),
        ]);
        // A file the scan must count as skipped in both paths.
        fs::write(tmp.path().join("bad.md"), [0xff, 0xfe, 0xfd]).expect("invalid utf8");

        let full = Vault::load(tmp.path()).expect("full load");
        let mut job = Vault::scan_start(tmp.path()).expect("scan start");
        assert_eq!(job.total(), 6);
        assert_eq!(job.done(), 0);
        let mut chunks = 0;
        while !job.is_done() {
            assert_eq!(job.read_chunk(2), 2);
            chunks += 1;
        }
        assert!(chunks > 1, "the fixture must span several chunks");
        let chunked = job.finish();

        assert_eq!(chunked.notes.len(), full.notes.len());
        assert_eq!(chunked.dirs, full.dirs);
        assert_eq!(chunked.skipped_count(), full.skipped_count());
        assert_eq!(chunked.skipped_count(), 1);
        assert_eq!(chunked.broken_links(), full.broken_links());
        for (a, b) in full.notes.iter().zip(&chunked.notes) {
            assert_eq!(a.id, b.id);
            assert_eq!(a.rel, b.rel);
            assert_eq!(a.title, b.title);
            assert_eq!(a.source, b.source);
            assert_eq!(a.links, b.links);
            assert_eq!(a.backlinks, b.backlinks);
        }
        assert_eq!(chunked.display_label(0), full.display_label(0));
    }

    #[test]
    #[cfg(unix)]
    fn files_lists_every_kind_and_skips_hidden_and_symlinks() {
        let tmp = TempVault::new(&[
            ("Zeta.md", "# Zeta"),
            ("alpha.md", "# alpha"),
            ("folder/Beta.excalidraw", "{}"),
            ("folder/pic.png", "png"),
            (".hidden.md", "# hidden"),
            (".obsidian/config.json", "{}"),
        ]);
        // A symlink is visible to read_dir but must never be followed or listed.
        std::os::unix::fs::symlink(tmp.path().join("alpha.md"), tmp.path().join("leaves.md"))
            .expect("symlink");

        let files = tmp.load().files();
        assert_eq!(
            files.iter().map(|f| f.rel.as_str()).collect::<Vec<_>>(),
            vec![
                "alpha.md",
                "folder/Beta.excalidraw",
                "folder/pic.png",
                "Zeta.md",
            ],
            "case-insensitive path order, no dot-entries and no symlinks"
        );
        let board = &files[1];
        assert_eq!(board.name, "Beta.excalidraw");
        assert_eq!(board.folder, "folder");
        let root_note = &files[0];
        assert_eq!(root_note.name, "alpha.md");
        assert_eq!(root_note.folder, "");
    }

    #[test]
    fn from_sources_builds_links_tags_and_folders_without_a_filesystem() {
        let sources = [
            NoteSource {
                rel: "Home.md",
                bytes: b"to [[projects/Alpha]] and [[Gone]] #Start",
            },
            NoteSource {
                rel: "projects/Alpha.md",
                bytes: b"back to [[Home]] #deep",
            },
        ];
        let v = Vault::from_sources("virtual-vault", &sources);

        assert_eq!(v.notes.len(), 2);
        let home = v.resolve("home").expect("Home resolves case-insensitively");
        let alpha = v
            .resolve("projects/alpha")
            .expect("path-qualified link resolves");
        assert_eq!(v.note(home).links, vec![alpha]);
        assert_eq!(v.note(alpha).backlinks, vec![home]);
        assert_eq!(v.broken_links().len(), 1);
        assert_eq!(v.broken_links()[0].target, "Gone");
        assert_eq!(v.broken_links()[0].referrers, vec![home]);
        assert_eq!(v.notes_with_tag("start"), &[home]);
        assert_eq!(v.notes_with_tag("#deep"), &[alpha]);
        assert_eq!(v.dirs, vec![String::new(), "projects".to_owned()]);
        assert_eq!(v.folders(), vec![String::new(), "projects".to_owned()]);
        assert_eq!(v.root, PathBuf::from("virtual-vault"));
        assert_eq!(
            v.note(alpha).path,
            PathBuf::from("virtual-vault/projects/Alpha.md")
        );
    }

    #[test]
    fn from_sources_indexes_like_a_filesystem_load() {
        let files = [
            (
                "Alpha.md",
                "# Alpha\n\nSee [[Beta]] and [[missing note]]. #root\n",
            ),
            (
                "projects/Beta.md",
                "# Beta\n\n[[projects/alpha/note]] and [[Delta]]\n",
            ),
            ("projects/alpha/note.md", "# Note\n\n[[Alpha]] #nested\n"),
            ("Delta.md", "# Delta\n\n[[Alpha|the start]]\n"),
        ];
        let sources: Vec<NoteSource<'_>> = files
            .iter()
            .map(|(rel, body)| NoteSource {
                rel,
                bytes: body.as_bytes(),
            })
            .collect();
        let memory = Vault::from_sources("virtual-vault", &sources);

        let tmp = TempVault::new(&files);
        let disk = tmp.load();

        let rels = |vault: &Vault, ids: &[usize]| -> Vec<String> {
            ids.iter().map(|&id| vault.note(id).rel.clone()).collect()
        };
        assert_eq!(memory.notes.len(), disk.notes.len());
        assert_eq!(memory.dirs, disk.dirs);
        assert_eq!(memory.folders(), disk.folders());
        assert_eq!(memory.skipped_count(), disk.skipped_count());
        assert_eq!(memory.broken_links(), disk.broken_links());
        for (a, b) in memory.notes.iter().zip(&disk.notes) {
            assert_eq!(a.rel, b.rel);
            assert_eq!(a.title, b.title);
            assert_eq!(a.source, b.source);
            assert_eq!(a.tags, b.tags);
            assert_eq!(rels(&memory, &a.links), rels(&disk, &b.links));
            assert_eq!(rels(&memory, &a.backlinks), rels(&disk, &b.backlinks));
        }
        for target in ["Alpha", "beta", "projects/alpha/note", "missing note"] {
            assert_eq!(
                memory.resolve(target).map(|id| memory.note(id).rel.clone()),
                disk.resolve(target).map(|id| disk.note(id).rel.clone()),
                "resolve({target})"
            );
        }
        assert_eq!(memory.tag_index().len(), disk.tag_index().len());
        for (key, entry) in memory.tag_index() {
            let other = disk.tag_index().get(key).expect("same tag key");
            assert_eq!(entry.tag, other.tag);
            assert_eq!(rels(&memory, &entry.notes), rels(&disk, &other.notes));
        }
    }

    #[test]
    fn from_sources_ignores_what_a_walk_would_hide_and_counts_unreadable_notes() {
        let sources = [
            NoteSource {
                rel: "bad.md",
                bytes: &[0xff, 0xfe, 0xfd],
            },
            NoteSource {
                rel: ".hidden.md",
                bytes: b"hidden file",
            },
            NoteSource {
                rel: "notes/.trash/x.md",
                bytes: b"hidden folder",
            },
            NoteSource {
                rel: "drawing.png",
                bytes: b"not a note",
            },
            NoteSource {
                rel: "Kept.md",
                bytes: b"kept",
            },
        ];
        let v = Vault::from_sources("virtual-vault", &sources);

        assert_eq!(v.notes.len(), 1);
        assert_eq!(v.notes[0].rel, "Kept.md");
        assert_eq!(v.skipped_count(), 1, "invalid UTF-8 is a skipped note");
        assert!(
            v.dirs.iter().all(|dir| dir.is_empty()),
            "hidden folders stay out"
        );
    }

    #[test]
    fn links_resolve_by_title_path_and_case() {
        let tmp = TempVault::new(&[
            (
                "Alpha.md",
                "to [[Beta]] and [[folder/Gamma.md]] and [[delta|Dee]]",
            ),
            ("Beta.md", "back to [[alpha]]"),
            ("folder/Gamma.md", "gamma"),
            ("delta.md", "delta"),
        ]);
        let v = tmp.load();
        let alpha = v.resolve("Alpha").expect("Alpha");
        assert_eq!(v.note(alpha).links.len(), 3);
        assert!(v.note(alpha).links.contains(&v.resolve("Beta").unwrap()));
        assert!(v.note(alpha).links.contains(&v.resolve("gamma").unwrap()));
        assert!(v.note(alpha).links.contains(&v.resolve("delta").unwrap()));
        let beta = v.resolve("BETA").unwrap();
        assert_eq!(v.note(beta).backlinks, vec![alpha]);
    }

    #[test]
    fn created_notes_get_unique_names() {
        let tmp = TempVault::new(&[]);
        let v = tmp.load();
        let a = v.create_note("Untitled").unwrap();
        let b = v.create_note("Untitled").unwrap();
        assert_eq!(a.file_name().unwrap(), "Untitled.md");
        assert_eq!(b.file_name().unwrap(), "Untitled 2.md");
        assert!(fs::read_to_string(&a).unwrap().starts_with("# Untitled"));
    }

    #[test]
    fn duplicate_titles_resolve_deterministically_and_path_wins() {
        let tmp = TempVault::new(&[
            ("a/_Index_.md", "a index"),
            ("b/_Index_.md", "b index"),
            (
                "Home.md",
                "go [[_Index_]] and [[b/_Index_]] and [[a/_Index_]]",
            ),
        ]);
        let v = tmp.load();
        let a = v.resolve("a/_Index_").expect("a path");
        let b = v.resolve("b/_Index_").expect("b path");
        assert_ne!(a, b);
        assert_eq!(v.note(a).folder(), "a");
        assert_eq!(v.note(b).folder(), "b");
        // Bare duplicate: smallest rel wins ("a/_Index_.md" < "b/_Index_.md").
        let bare = v.resolve("_Index_").expect("bare");
        assert_eq!(bare, a);
        // Suffix path still finds the right folder.
        assert_eq!(v.resolve("b/_Index_").unwrap(), b);
        // Wrong folder never falls back to a same-titled note.
        assert_eq!(v.resolve("c/_Index_"), None);
        // Home links: bare goes to `a`, both paths stay distinct.
        let home = v.resolve("Home").unwrap();
        let links = &v.note(home).links;
        assert!(links.contains(&a) && links.contains(&b), "{links:?}");
        // Duplicates are labelled with their folder.
        assert!(v.is_duplicate(a) && v.is_duplicate(b));
        assert_eq!(v.display_label(a), "a/_Index_");
        assert_eq!(v.display_label(b), "b/_Index_");
        assert!(!v.is_duplicate(home));
        assert_eq!(v.display_label(home), "Home");
    }

    #[test]
    fn ambiguous_path_suffix_resolves_to_nothing() {
        let tmp = TempVault::new(&[
            ("one/shared/note.md", "one"),
            ("two/shared/note.md", "two"),
            ("Home.md", "see [[shared/note]]"),
        ]);
        let mut v = tmp.load();
        assert_eq!(
            v.resolve("shared/note"),
            None,
            "two suffix matches are ambiguous"
        );
        let home = v.resolve("Home").unwrap();
        assert!(v.note(home).links.is_empty());
        let broken: Vec<&str> = v.broken_links().iter().map(|b| b.target.as_str()).collect();
        assert_eq!(broken, vec!["shared/note"]);
        // Folder-rename replay resolves through the old layout and must also
        // treat the ambiguous suffix as missing, leaving the link untouched.
        assert!(v.link_referrers_for_folder("one").is_empty());
        v.rename_folder("one", "moved").unwrap();
        assert!(
            v.rewrite_inbound_links_for_folder("one", "moved", None)
                .is_empty()
        );
        assert_eq!(
            fs::read_to_string(tmp.path().join("Home.md")).unwrap(),
            "see [[shared/note]]"
        );

        // A suffix that names exactly one note still resolves.
        let unique = TempVault::new(&[
            ("one/shared/note.md", "one"),
            ("Home.md", "see [[shared/note]]"),
        ]);
        let v = unique.load();
        assert_eq!(
            v.resolve("shared/note").map(|id| v.note(id).rel.clone()),
            Some("one/shared/note.md".to_owned())
        );
        assert!(v.broken_links().is_empty());
    }

    #[test]
    fn property_wikilinks_are_indexed_and_rewritten_byte_preserving() {
        let source = "---\ntitle: Home\nrelated: \"[[Old]]\"\nquoted: '[[Old|Alias]]'\nkeep: 01\n---\n\nBody [[Old]].\n";
        let tmp = TempVault::new(&[("Home.md", source), ("Old.md", "# Old\n")]);
        let mut v = tmp.load();
        let home = v.resolve("Home").unwrap();
        let old = v.resolve("Old").unwrap();
        assert!(v.note(home).links.contains(&old));
        assert_eq!(v.note(old).backlinks, vec![home]);
        let inbound = v.link_referrers(old);
        assert_eq!(inbound.len(), 1);
        assert_eq!(inbound[0].0, home);
        assert_eq!(inbound[0].1, vec!["Old".to_owned()]);

        v.rename_note(old, "New").expect("rename");
        let new_stem = v.notes[old].stem().to_owned();
        assert!(v.rewrite_inbound_links(&inbound, &new_stem).is_empty());
        let rewritten = fs::read_to_string(tmp.path().join("Home.md")).unwrap();
        assert_eq!(
            rewritten,
            "---\ntitle: Home\nrelated: \"[[New]]\"\nquoted: '[[New|Alias]]'\nkeep: 01\n---\n\nBody [[New]].\n",
            "only link targets change; YAML quotes and other bytes stay put"
        );
        assert!(v.broken_links().is_empty(), "{:?}", v.broken_links());
    }

    #[test]
    fn self_links_stay_on_their_own_duplicate() {
        let tmp = TempVault::new(&[("a/_Index_.md", "a [[#Local]]"), ("b/_Index_.md", "b")]);
        let v = tmp.load();
        let a = v.resolve("a/_Index_").unwrap();
        let b = v.resolve("b/_Index_").unwrap();
        // The self-link produces no self-edge, and the other duplicate must
        // have no link from `a` via the bare title.
        assert!(v.note(a).links.is_empty(), "{:?}", v.note(a).links);
        assert!(v.note(b).backlinks.is_empty());
    }

    #[test]
    fn folders_group_notes_and_creation_targets_a_folder() {
        let tmp = TempVault::new(&[
            ("Welcome.md", "root"),
            ("projects/alpha/note.md", "alpha"),
            ("projects/alpha/overview.md", "over"),
            ("projects/beta/note.md", "beta"),
            (".hidden/notes/hidden.md", "hidden"),
            ("nested/readme.md", "nested readme"),
            ("README.md", "root readme"),
        ]);
        let v = tmp.load();
        // Dot-dirs stay ignored.
        assert!(v.resolve("hidden").is_none());
        let folders = v.folders();
        assert_eq!(folders[0], "", "{folders:?}");
        assert!(folders.contains(&"projects/alpha".to_owned()));
        assert!(folders.contains(&"nested".to_owned()));
        let groups = v.group_by_folder(&v.notes.iter().map(|n| n.id).collect::<Vec<_>>());
        let root_group = groups
            .iter()
            .find(|(f, _)| f.is_empty())
            .expect("root group");
        assert!(root_group.1.iter().any(|&id| v.note(id).title == "Welcome"));
        let alpha = groups
            .iter()
            .find(|(f, _)| f == "projects/alpha")
            .expect("alpha group");
        assert_eq!(alpha.1.len(), 2);
        // Case-variant readme duplicates are distinguishable; the bare title
        // goes to the smallest rel ("nested/…" < "README…" case-insensitively).
        let bare = v
            .resolve("README")
            .expect("bare readme resolves deterministically");
        assert_eq!(v.note(bare).rel, "nested/readme.md");
        assert!(v.is_duplicate(bare));
        assert_eq!(v.display_label(bare), "nested/readme");
        let root_readme = v.resolve("nested/README").expect("nested path");
        assert_eq!(v.note(root_readme).rel, "nested/readme.md");
        let root_id = v.notes.iter().find(|n| n.rel == "README.md").unwrap().id;
        assert!(v.is_duplicate(root_id));
        assert_eq!(v.display_label(root_id), "README (root)");
        // Creation in a folder is independent of the root.
        let created = v.create_note_in("Draft", "projects/alpha").unwrap();
        assert!(created.ends_with("projects/alpha/Draft.md"));
        let again = v.create_note_in("Draft", "projects/alpha").unwrap();
        assert!(again.ends_with("projects/alpha/Draft 2.md"));
        let root_created = v.create_note("Draft").unwrap();
        assert!(root_created.ends_with("Draft.md"));
    }

    #[test]
    fn unicode_titles_search_resolve_and_duplicate_labels() {
        // X-02: CJK, accented Latin and RTL titles are just path segments.
        // Resolution is exact after Unicode lower-casing (never locale
        // stemming), and search is a substring match over the same strings.
        let tmp = TempVault::new(&[
            ("日本語.md", "日本語のノート [[Café]] [[مرحبا]]"),
            ("Café.md", "accented"),
            ("مرحبا.md", "right to left"),
            ("a/日本語.md", "duplicate in a"),
            ("b/日本語.md", "duplicate in b"),
        ]);
        let v = tmp.load();
        assert!(v.resolve("日本語").is_some(), "CJK title resolves");
        assert!(v.resolve("日本語のノート").is_none());
        assert!(v.resolve("café").is_some(), "accented title is case-folded");
        assert!(v.resolve("CAFÉ").is_some());
        assert!(v.resolve("مرحبا").is_some(), "RTL title resolves");
        assert_eq!(v.search("日本").len(), 3, "CJK substring search");
        assert_eq!(v.search("café").len(), 2);
        assert_eq!(v.search("مرحبا").len(), 2);

        // Duplicate CJK titles disambiguate by folder exactly like ASCII ones.
        for folder in ["a", "b"] {
            let id = v
                .resolve(&format!("{folder}/日本語"))
                .unwrap_or_else(|| panic!("{folder} resolves"));
            assert!(v.is_duplicate(id), "{folder} is a duplicate");
            assert_eq!(v.display_label(id), format!("{folder}/日本語"));
        }
        let bare = v.resolve("日本語").expect("bare duplicate");
        assert_eq!(v.note(bare).rel, "a/日本語.md");
    }

    #[test]
    fn broken_links_are_cached_grouped_and_update_after_create() {
        let tmp = TempVault::new(&[
            ("Home.md", "[[Missing]] and [[gone/Else#Part]] and [[Beta]]"),
            ("Beta.md", "also [[Missing]] and [[Missing]]"),
            ("Else.md", "fine"),
        ]);
        let v = tmp.load();
        let broken = v.broken_links();
        assert_eq!(broken.len(), 2, "{broken:?}");
        assert_eq!(broken[0].target, "gone/Else", "{broken:?}");
        assert_eq!(broken[1].target, "Missing");
        let home = v.resolve("Home").unwrap();
        let beta = v.resolve("Beta").unwrap();
        let mut referrers = broken[1].referrers.clone();
        referrers.sort_unstable();
        assert_eq!(
            referrers,
            {
                let mut ids = vec![home, beta];
                ids.sort_unstable();
                ids
            },
            "both referrers are recorded once"
        );
        // Creating the target on disk and rescanning clears it.
        v.create_note("Missing").unwrap();
        let v = tmp.load();
        assert_eq!(v.broken_links().len(), 1);
        assert_eq!(v.broken_links()[0].target, "gone/Else");
    }

    #[test]
    fn existing_board_and_attachment_embeds_are_not_broken_links() {
        let tmp = TempVault::new(&[
            (
                "Home.md",
                "![[Plan.excalidraw]] then ![[assets/pic.png]] and [[Plan.excalidraw]]\n\
                 plus ![[pic.png]] and [[Missing]] and ![[Gone.excalidraw]]",
            ),
            ("Plan.excalidraw", "{}"),
            ("assets/pic.png", "not really a png"),
        ]);
        let v = tmp.load();
        let broken: Vec<&str> = v.broken_links().iter().map(|b| b.target.as_str()).collect();
        assert_eq!(broken.len(), 2, "{broken:?}");
        assert!(
            broken.contains(&"Missing"),
            "a missing note stays broken: {broken:?}"
        );
        assert!(
            broken.contains(&"Gone.excalidraw"),
            "a missing board stays broken: {broken:?}"
        );
        assert!(
            !broken.contains(&"Plan.excalidraw"),
            "a board on disk is not a broken link: {broken:?}"
        );
        assert!(
            !broken.contains(&"assets/pic.png") && !broken.contains(&"pic.png"),
            "an attachment on disk is not a broken link: {broken:?}"
        );
    }

    #[test]
    fn suggestions_rank_titles_and_show_duplicates_by_folder() {
        let tmp = TempVault::new(&[
            ("Home.md", "home"),
            ("a/Index.md", "a"),
            ("b/Index.md", "b"),
            ("India.md", "i"),
        ]);
        let v = tmp.load();
        let hits = v.suggest_links("ind", 8);
        // Both `Index` duplicates and `India` are title-prefix matches; the
        // duplicates carry their folder in `display_label`.
        let labels: Vec<String> = hits.iter().map(|&id| v.display_label(id)).collect();
        assert!(labels.contains(&"a/Index".to_owned()), "{labels:?}");
        assert!(labels.contains(&"b/Index".to_owned()), "{labels:?}");
        // Case-insensitive and capped.
        assert!(
            v.suggest_links("HOME", 8)
                .iter()
                .any(|&id| id == v.resolve("Home").unwrap())
        );
        assert_eq!(v.suggest_links("", 2).len(), 2);
        assert!(v.suggest_links("zzz", 8).is_empty());
    }

    #[test]
    fn rename_rewrite_preserves_alias_heading_and_duplicate_choice() {
        let tmp = TempVault::new(&[
            ("Home.md", "See [[Alpha]] and [[Alpha#Top|the top]]"),
            ("Second.md", "Back to [[alpha|A]]"),
            ("Alpha.md", "# Top\nbody"),
        ]);
        let mut v = tmp.load();
        let alpha = v.resolve("Alpha").expect("Alpha");
        let inbound = v.link_referrers(alpha);
        assert_eq!(inbound.len(), 2, "{inbound:?}");
        v.rename_note(alpha, "Beta").expect("rename");
        let new_stem = v.notes[alpha].stem().to_owned();
        let failures = v.rewrite_inbound_links(&inbound, &new_stem);
        assert!(failures.is_empty(), "{failures:?}");
        assert_eq!(
            fs::read_to_string(tmp.path().join("Home.md")).unwrap(),
            "See [[Beta]] and [[Beta#Top|the top]]"
        );
        assert_eq!(
            fs::read_to_string(tmp.path().join("Second.md")).unwrap(),
            "Back to [[Beta|A]]"
        );
        assert!(v.broken_links().is_empty(), "{:?}", v.broken_links());
    }

    #[test]
    fn duplicate_bare_title_is_rewritten_only_when_it_resolved_here() {
        let tmp = TempVault::new(&[
            ("a/Index.md", "a"),
            ("b/Index.md", "b"),
            ("Home.md", "bare [[Index]] and path [[b/Index]]"),
        ]);
        let mut v = tmp.load();
        let b = v.resolve("b/Index").expect("b index");
        let inbound = v.link_referrers(b);
        assert_eq!(inbound.len(), 1);
        assert_eq!(inbound[0].1, vec!["b/Index".to_owned()]);
        v.rename_note(b, "Bee").expect("rename");
        let new_stem = v.notes[b].stem().to_owned();
        assert!(v.rewrite_inbound_links(&inbound, &new_stem).is_empty());
        let home = fs::read_to_string(tmp.path().join("Home.md")).unwrap();
        assert_eq!(
            home, "bare [[Index]] and path [[b/Bee]]",
            "a bare link that resolved to the other duplicate stays put"
        );
    }

    #[test]
    fn rename_rewrite_preserves_table_escaped_alias_and_backlink_label() {
        let tmp = TempVault::new(&[
            ("Home.md", "| [[Alpha\\|the A]] | and [[Alpha]] |"),
            ("Alpha.md", "# Alpha\n"),
        ]);
        let mut v = tmp.load();
        let alpha = v.resolve("Alpha").expect("Alpha");
        let home = v.resolve("Home").expect("Home");
        assert_eq!(v.note(home).links, vec![alpha]);
        assert_eq!(v.note(alpha).backlinks, vec![home]);
        let inbound = v.link_referrers(alpha);
        v.rename_note(alpha, "Beta").expect("rename");
        let new_stem = v.notes[alpha].stem().to_owned();
        assert!(v.rewrite_inbound_links(&inbound, &new_stem).is_empty());
        assert_eq!(
            fs::read_to_string(tmp.path().join("Home.md")).unwrap(),
            "| [[Beta\\|the A]] | and [[Beta]] |",
            "the table escape style is preserved on rewrite"
        );
        // The snippet/backlink label is the alias, without the escape byte.
        let snippet = v.snippet(home, alpha);
        assert!(snippet.contains("the A"), "{snippet}");

        // The folder rewrite preserves the same escape style.
        let folder = TempVault::new(&[
            ("old/Note.md", "# Note\n"),
            ("Home.md", "| [[old/Note\\|Alias]] |"),
        ]);
        let mut folder_vault = folder.load();
        folder_vault.rename_folder("old", "new").unwrap();
        assert!(
            folder_vault
                .rewrite_inbound_links_for_folder("old", "new", None)
                .is_empty()
        );
        assert_eq!(
            fs::read_to_string(folder.path().join("Home.md")).unwrap(),
            "| [[new/Note\\|Alias]] |"
        );
    }

    #[test]
    fn folder_rename_rewrites_qualified_heading_alias_and_bare_links() {
        let tmp = TempVault::new(&[
            ("old/one.md", "# One\nbody"),
            ("old/two.md", "# Two\nbody"),
            (
                "Home.md",
                "[[old/one|alias]] and [[old/two#Two]] and bare [[two]]",
            ),
        ]);
        let mut v = tmp.load();
        let referrers = v.link_referrers_for_folder("old");
        assert_eq!(referrers.len(), 1, "{referrers:?}");
        v.rename_folder("old", "new").expect("rename folder");
        let failures = v.rewrite_inbound_links_for_folder("old", "new", None);
        assert!(failures.is_empty(), "{failures:?}");
        assert_eq!(
            fs::read_to_string(tmp.path().join("Home.md")).unwrap(),
            "[[new/one|alias]] and [[new/two#Two]] and bare [[new/two]]"
        );
        assert!(v.resolve("new/one").is_some());
        assert!(v.resolve("new/two").is_some());
        assert!(v.broken_links().is_empty(), "{:?}", v.broken_links());
    }

    #[test]
    fn leaving_folder_links_alone_keeps_them_dangling() {
        let tmp = TempVault::new(&[
            ("old/one.md", "# One\nbody"),
            ("old/two.md", "# Two\nbody"),
            ("Home.md", "[[old/one|alias]] and [[old/two#Two]]"),
        ]);
        let mut v = tmp.load();
        v.rename_folder("old", "new").expect("rename folder");
        // The Leave option skips rewriting entirely.
        let home = fs::read_to_string(tmp.path().join("Home.md")).unwrap();
        assert_eq!(home, "[[old/one|alias]] and [[old/two#Two]]");
        let broken: Vec<&str> = v.broken_links().iter().map(|b| b.target.as_str()).collect();
        assert!(broken.contains(&"old/one"), "{broken:?}");
        assert!(broken.contains(&"old/two"), "{broken:?}");
    }

    #[test]
    fn folder_rename_handles_nested_paths_and_respects_bare_duplicate_choice() {
        let tmp = TempVault::new(&[
            ("old/child/deep.md", "# Deep\nbody"),
            ("elsewhere/deep.md", "other"),
            ("Home.md", "[[old/child/deep#Deep|d]] and bare [[deep]]"),
        ]);
        let mut v = tmp.load();
        // The bare title resolves to the smaller-rel duplicate outside the
        // folder, so it must stay bare even though a moved note shares it.
        assert_eq!(
            v.resolve("deep")
                .map(|id| v.notes[id].rel.clone())
                .as_deref(),
            Some("elsewhere/deep.md")
        );
        v.rename_folder("old", "new").expect("rename folder");
        assert!(
            v.rewrite_inbound_links_for_folder("old", "new", None)
                .is_empty()
        );
        assert_eq!(
            fs::read_to_string(tmp.path().join("Home.md")).unwrap(),
            "[[new/child/deep#Deep|d]] and bare [[deep]]"
        );
        assert!(v.resolve("new/child/deep").is_some());
    }

    #[test]
    fn note_crud_rename_delete_and_move() {
        let tmp = TempVault::new(&[
            ("notes/alpha.md", "alpha body"),
            ("notes/beta.md", "beta body"),
            ("other/gamma.md", "gamma body"),
        ]);
        let mut v = tmp.load();
        let alpha = v.resolve("notes/alpha").unwrap();
        // Rename keeps the folder and the file contents.
        let renamed = v.rename_note(alpha, "Alpha Two").unwrap();
        assert!(renamed.ends_with("notes/Alpha Two.md"));
        assert_eq!(fs::read_to_string(&renamed).unwrap(), "alpha body");
        // Renaming onto an existing name must fail rather than overwrite.
        assert_eq!(
            v.rename_note(alpha, "beta").unwrap_err().kind(),
            std::io::ErrorKind::AlreadyExists
        );
        // Move into another folder; moving onto an existing name fails.
        let moved = v.move_note(alpha, "other").unwrap();
        assert!(moved.ends_with("other/Alpha Two.md"));
        let beta = v.resolve("notes/beta").unwrap();
        assert!(v.move_note(beta, "missing").is_err());
        // Delete removes the file.
        v.delete_note(beta).unwrap();
        assert!(!tmp.path().join("notes/beta.md").exists());
        // Sanitise: illegal characters become dashes.
        let third = v.resolve("other/gamma").unwrap();
        let sanitised = v.rename_note(third, "a/b:c").unwrap();
        assert!(sanitised.ends_with("other/a-b-c.md"));
    }

    #[test]
    fn folder_crud_create_rename_and_delete_empty_only() {
        let tmp = TempVault::new(&[("projects/alpha/note.md", "n")]);
        let mut v = tmp.load();
        // Create under a folder and at the root; duplicates and dot names fail.
        let created = v.create_folder("projects", "Beta").unwrap();
        assert!(created.ends_with("projects/Beta"));
        assert!(v.create_folder("projects", "Beta").is_err());
        assert!(v.create_folder("", ".hidden").is_err());
        // Rename moves the directory.
        let renamed = v.rename_folder("projects/Beta", "Gamma").unwrap();
        assert!(renamed.ends_with("projects/Gamma"));
        // Delete is empty-only: populated folders fail, empty ones succeed.
        assert!(v.delete_folder("projects/Gamma").is_ok());
        assert!(v.delete_folder("projects/alpha").is_err());
        assert!(v.delete_folder("").is_err());
        assert!(v.rename_folder("", "x").is_err());
    }

    #[test]
    fn note_and_folder_names_are_rewritten_into_the_portable_table() {
        let tmp = TempVault::new(&[]);
        let mut v = tmp.load();
        // CON is a Windows device name; NFD café must be written as NFC; a
        // control character must not reach the filesystem. These used to be
        // accepted by the sanitizer and then rejected by the sync inventory
        // for the whole vault.
        let cases = [
            ("CON", "CON-"),
            ("cafe\u{0301}", "café"),
            ("tab\there", "tab-here"),
        ];
        for (input, stem) in cases {
            assert!(
                v.create_note(input)
                    .unwrap()
                    .ends_with(format!("{stem}.md")),
                "note {input:?}"
            );
            assert!(
                v.create_folder("", input).unwrap().ends_with(stem),
                "folder {input:?}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn note_create_and_move_refuse_a_link_out_of_the_vault() {
        let tmp = TempVault::new(&[("Home.md", "home")]);
        let outside = TempVault::new(&[]);
        std::os::unix::fs::symlink(outside.path(), tmp.path().join("Link")).unwrap();
        let mut v = tmp.load();
        for folder in ["Link", "Link/Deep"] {
            let error = v.create_note_in("Escape", folder).unwrap_err();
            assert_eq!(
                error.kind(),
                std::io::ErrorKind::PermissionDenied,
                "{folder}"
            );
            let error = v
                .create_note_with_body_in("Escape", folder, "body")
                .unwrap_err();
            assert_eq!(
                error.kind(),
                std::io::ErrorKind::PermissionDenied,
                "{folder}"
            );
            let error = v.create_board_in("Escape", folder).unwrap_err();
            assert_eq!(
                error.kind(),
                std::io::ErrorKind::PermissionDenied,
                "{folder}"
            );
            let error = v.create_kanban_in(folder).unwrap_err();
            assert_eq!(
                error.kind(),
                std::io::ErrorKind::PermissionDenied,
                "{folder}"
            );
        }
        assert!(
            fs::read_dir(outside.path()).unwrap().next().is_none(),
            "nothing written or made outside the vault"
        );

        let home = v.resolve("Home").expect("Home");
        for folder in ["Link", "Link/Deep"] {
            let error = v.move_note(home, folder).unwrap_err();
            assert_eq!(
                error.kind(),
                std::io::ErrorKind::PermissionDenied,
                "{folder}"
            );
        }
        assert_eq!(
            fs::read_to_string(tmp.path().join("Home.md")).unwrap(),
            "home",
            "the refused move leaves the note in place"
        );
        assert!(!outside.path().join("Home.md").exists());
    }

    #[cfg(unix)]
    #[test]
    fn folder_create_and_rename_refuse_a_link_out_of_the_vault() {
        let tmp = TempVault::new(&[]);
        let outside = TempVault::new(&[]);
        std::os::unix::fs::symlink(outside.path(), tmp.path().join("Link")).unwrap();
        let mut v = tmp.load();
        let err = v.create_folder("Link", "New").unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::PermissionDenied);
        assert!(
            fs::read_dir(outside.path()).unwrap().next().is_none(),
            "nothing written outside"
        );

        // Renaming the link itself, or a folder reached through it, is refused.
        for (folder, new_name) in [("Link", "Moved"), ("Link/Child", "Moved")] {
            let err = v.rename_folder(folder, new_name).unwrap_err();
            assert_eq!(
                err.kind(),
                std::io::ErrorKind::PermissionDenied,
                "{folder} -> {new_name}"
            );
        }
        assert!(!outside.path().join("Moved").exists());
    }
}

#[cfg(test)]
mod rename_case_tests {
    use super::*;
    use crate::testing::TempVault;

    // #292: read_dir names keep their case even on a case-insensitive disk,
    // where `Path::exists()` would still see the old spelling.
    fn disk_names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    // #292: a case-only note rename flips the case on disk and in the index.
    #[test]
    fn case_only_note_rename_flips_the_file_and_updates_the_index() {
        let tmp = TempVault::new(&[("leaves.md", "leaves body")]);
        let mut v = tmp.load();
        let id = v.resolve("leaves").expect("leaves");
        let renamed = v.rename_note(id, "Leaves").expect("case-only note rename");
        assert_eq!(renamed, tmp.path().join("Leaves.md"));
        assert_eq!(disk_names(tmp.path()), vec!["Leaves.md"]);
        assert_eq!(fs::read_to_string(&renamed).unwrap(), "leaves body");
        // Resolve by title still finds it; the index carries the new case.
        assert_eq!(v.resolve("Leaves"), Some(id));
        assert_eq!(v.note(id).rel, "Leaves.md");
        assert_eq!(v.note(id).title, "Leaves");
        // A reload sees only the renamed note, never a temp left over.
        let reloaded = Vault::load(tmp.path()).expect("reload");
        assert_eq!(reloaded.notes.len(), 1);
        assert_eq!(reloaded.notes[0].rel, "Leaves.md");
        assert_eq!(reloaded.resolve("Leaves"), Some(0));
    }

    // #292: a case-only folder rename moves its notes to the new spelling.
    #[test]
    fn case_only_folder_rename_moves_notes_under_the_new_case() {
        let tmp = TempVault::new(&[("journal/Day 1.md", "day")]);
        let mut v = tmp.load();
        let id = v.resolve("journal/Day 1").expect("Day 1");
        let renamed = v
            .rename_folder("journal", "Journal")
            .expect("case-only folder rename");
        assert_eq!(renamed, tmp.path().join("Journal"));
        assert_eq!(disk_names(tmp.path()), vec!["Journal"]);
        assert!(tmp.path().join("Journal/Day 1.md").is_file());
        assert_eq!(v.note(id).rel, "Journal/Day 1.md");
        assert_eq!(v.resolve("Journal/Day 1"), Some(id));
        assert!(v.dirs.iter().any(|d| d == "Journal"));
        let reloaded = Vault::load(tmp.path()).expect("reload");
        assert_eq!(reloaded.notes.len(), 1);
        assert_eq!(reloaded.notes[0].rel, "Journal/Day 1.md");
        assert!(reloaded.dirs.iter().any(|d| d == "Journal"));
        assert!(!reloaded.dirs.iter().any(|d| d == "journal"));
    }

    // #292: boards get the same identity check and hidden temp hop.
    #[test]
    fn case_only_board_rename_flips_the_file_name() {
        const BOARD: &str =
            r#"{"type":"excalidraw","version":2,"elements":[],"appState":{},"files":{}}"#;
        let tmp = TempVault::new(&[("plans.excalidraw", BOARD)]);
        let v = tmp.load();
        let old = tmp.path().join("plans.excalidraw");
        let new = v
            .rename_board(&old, "Plans")
            .expect("case-only board rename");
        assert_eq!(new, tmp.path().join("Plans.excalidraw"));
        assert_eq!(disk_names(tmp.path()), vec!["Plans.excalidraw"]);
        assert_eq!(fs::read_to_string(&new).unwrap(), BOARD);
        let reloaded = Vault::load(tmp.path()).expect("reload");
        assert!(reloaded.notes.is_empty(), "no temp board is indexed");
    }

    // #292: a genuine clash must still be refused. Two case-variant files
    // cannot coexist on a case-insensitive disk, so skip the assertion there.
    #[test]
    fn a_separate_file_at_the_case_variant_target_is_still_refused() {
        let probe = TempVault::new(&[("probe-a", "first")]);
        let upper = probe.path().join("probe-A");
        if !upper.exists() {
            fs::write(&upper, "second").expect("probe");
        }
        let case_insensitive = fs::read_to_string(&upper).unwrap() == "first";
        drop(probe);
        if case_insensitive {
            return;
        }
        let tmp = TempVault::new(&[("leaves.md", "leaves"), ("Leaves.md", "other")]);
        let mut v = tmp.load();
        // Both titles are `leaves`; resolve picks the smaller rel ("Leaves"),
        // so pick the source note by its path instead.
        let id = v
            .notes
            .iter()
            .find(|note| note.rel == "leaves.md")
            .expect("leaves")
            .id;
        assert_eq!(
            v.rename_note(id, "Leaves").unwrap_err().kind(),
            std::io::ErrorKind::AlreadyExists
        );
        assert_eq!(
            fs::read_to_string(tmp.path().join("leaves.md")).unwrap(),
            "leaves"
        );
        assert_eq!(
            fs::read_to_string(tmp.path().join("Leaves.md")).unwrap(),
            "other"
        );
    }

    // #292: the temp hop itself runs on every platform. On a case-sensitive
    // disk the plain rename already flips the case, so this covers the
    // hop's temp choice and cleanup for CI hosts that never see the bug.
    #[test]
    fn rename_through_temp_moves_the_file_and_leaves_no_temp() {
        let tmp = TempVault::new(&[("leaves.md", "body")]);
        let source = tmp.path().join("leaves.md");
        let target = tmp.path().join("Leaves.md");
        let store = FsStore::new(tmp.path());
        rename_through_temp(&store, &source, &target).expect("temp hop");
        assert_eq!(disk_names(tmp.path()), vec!["Leaves.md"]);
        assert_eq!(fs::read_to_string(&target).unwrap(), "body");
    }

    // #292: a symlink at the target is someone else's and stays refused,
    // even though following it would land on the source's own inode.
    #[cfg(unix)]
    #[test]
    fn a_symlink_at_the_case_variant_target_is_refused() {
        // #292: a case-variant symlink cannot even be created on a
        // case-insensitive disk (the name collides with the source), so the
        // refusal is covered only where the scenario exists.
        let probe = TempVault::new(&[("probe-a", "first")]);
        let upper = probe.path().join("probe-A");
        if !upper.exists() {
            fs::write(&upper, "second").expect("probe");
        }
        let case_insensitive = fs::read_to_string(&upper).unwrap() == "first";
        drop(probe);
        if case_insensitive {
            return;
        }
        let tmp = TempVault::new(&[("leaves.md", "leaves")]);
        std::os::unix::fs::symlink("leaves.md", tmp.path().join("Leaves.md")).unwrap();
        let mut v = tmp.load();
        let id = v.resolve("leaves").expect("leaves");
        assert_eq!(
            v.rename_note(id, "Leaves").unwrap_err().kind(),
            std::io::ErrorKind::AlreadyExists
        );
        assert!(
            fs::symlink_metadata(tmp.path().join("Leaves.md"))
                .expect("symlink kept")
                .file_type()
                .is_symlink()
        );
    }

    // #292: a hard link under a different name is a real target, not a
    // case-only rename of the same file, so it is refused like any other.
    #[cfg(unix)]
    #[test]
    fn a_hard_link_with_a_different_name_is_still_refused() {
        let tmp = TempVault::new(&[("leaves.md", "leaves")]);
        let hard = tmp.path().join("other.md");
        fs::hard_link(tmp.path().join("leaves.md"), &hard).unwrap();
        let mut v = tmp.load();
        let id = v.resolve("leaves").expect("leaves");
        assert_eq!(
            v.rename_note(id, "other").unwrap_err().kind(),
            std::io::ErrorKind::AlreadyExists
        );
        // The link is untouched: both names still see one body.
        assert_eq!(fs::read_to_string(&hard).unwrap(), "leaves");
        assert_eq!(disk_names(tmp.path()), vec!["leaves.md", "other.md"]);
    }
}

#[cfg(test)]
mod trash_tests {
    use super::*;
    use crate::testing::TempVault;

    #[test]
    fn deleted_notes_go_to_hidden_trash_and_restore_with_links() {
        let tmp = TempVault::new(&[
            ("Alpha.md", "# Alpha\n\nSee [[Beta]].\n"),
            ("notes/Beta.md", "# Beta\n\nBack to [[Alpha]].\n"),
        ]);
        let mut v = tmp.load();
        let alpha = v.resolve("Alpha").expect("Alpha");

        let rel = v
            .delete_note_to_trash(alpha, 1_700_000_000)
            .expect("trash Alpha");
        assert!(rel.starts_with(".muninn-trash/"), "{rel}");
        assert!(rel.ends_with("/Alpha.md"), "{rel}");
        assert!(!tmp.path().join("Alpha.md").exists(), "move, not delete");
        let trashed = tmp.path().join(&rel);
        assert_eq!(
            fs::read_to_string(&trashed).expect("trashed body"),
            "# Alpha\n\nSee [[Beta]].\n"
        );

        // Dot-directories are skipped, so the trashed note never reappears as
        // a live note in a fresh scan.
        let after = tmp.load();
        assert_eq!(after.notes.len(), 1);
        assert!(after.resolve("Alpha").is_none(), "trash is invisible");
        assert_eq!(after.skipped_count(), 0);

        // Undo is a rename back: content and both link directions survive.
        v.restore_note(&rel).expect("restore Alpha");
        assert!(tmp.path().join("Alpha.md").is_file());
        assert!(!trashed.exists(), "trash copy is moved, not copied");
        let reloaded = tmp.load();
        let alpha = reloaded.resolve("Alpha").expect("restored Alpha");
        let beta = reloaded.resolve("Beta").expect("Beta");
        assert_eq!(reloaded.note(alpha).source, "# Alpha\n\nSee [[Beta]].\n");
        assert!(reloaded.note(alpha).links.contains(&beta));
        assert!(reloaded.note(beta).links.contains(&alpha));
    }

    #[test]
    fn trash_preserves_nested_paths_and_is_unique_per_delete() {
        let tmp = TempVault::new(&[("projects/alpha/note.md", "alpha")]);
        let mut v = tmp.load();
        let id = v.resolve("projects/alpha/note").expect("nested note");
        let stamp = 1_700_000_000;
        let first = v.delete_note_to_trash(id, stamp).expect("first delete");
        assert_eq!(
            first, ".muninn-trash/1700000000/projects/alpha/note.md",
            "nested path kept under the passed stamp"
        );

        let path = tmp.path().join("projects/alpha/note.md");
        fs::write(&path, "alpha again").unwrap();
        let mut v = tmp.load();
        let id = v.resolve("projects/alpha/note").expect("recreated note");
        let second = v.delete_note_to_trash(id, stamp).expect("second delete");
        assert_eq!(
            second, ".muninn-trash/1700000000-2/projects/alpha/note.md",
            "same-stamp deletes get distinct slots"
        );
        assert!(tmp.path().join(&first).is_file());
        assert!(tmp.path().join(&second).is_file());
    }

    #[test]
    fn trash_slots_use_the_passed_clock_not_the_wall_clock() {
        let tmp = TempVault::new(&[("One.md", "one"), ("Two.md", "two")]);
        let mut v = tmp.load();
        let one = v.resolve("One").expect("One");

        let first = v
            .delete_note_to_trash(one, 1_600_000_000)
            .expect("first delete");
        // Ids shift after a delete, so look Two up again.
        let two = v.resolve("Two").expect("Two");
        // A second stamp a minute later must land in its own slot rather than
        // wherever the machine clock happens to be.
        let second = v
            .delete_note_to_trash(two, 1_600_000_060)
            .expect("second delete");

        assert_eq!(first, ".muninn-trash/1600000000/One.md");
        assert_eq!(second, ".muninn-trash/1600000060/Two.md");
        assert!(tmp.path().join(&first).is_file());
        assert!(tmp.path().join(&second).is_file());
        assert_eq!(v.notes.len(), 0);
    }

    #[test]
    fn restore_refuses_to_overwrite_an_existing_note() {
        let tmp = TempVault::new(&[("Alpha.md", "original")]);
        let mut v = tmp.load();
        let alpha = v.resolve("Alpha").expect("Alpha");
        let rel = v.delete_note_to_trash(alpha, 1_700_000_000).expect("trash");
        fs::write(tmp.path().join("Alpha.md"), "recreated").unwrap();

        let error = v.restore_note(&rel).expect_err("existing target");
        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
        assert!(!error.to_string().is_empty());
        assert_eq!(
            fs::read_to_string(tmp.path().join("Alpha.md")).unwrap(),
            "recreated",
            "the live note is never overwritten"
        );
        assert!(
            tmp.path().join(&rel).is_file(),
            "the trashed copy survives a refused restore"
        );
    }

    #[test]
    fn restore_rejects_paths_outside_the_trash() {
        let tmp = TempVault::new(&[("Alpha.md", "alpha")]);
        let mut v = tmp.load();
        for bad in [
            "Alpha.md",
            ".muninn-trash/",
            ".muninn-trash/1/../../Alpha.md",
            ".muninn-trash/../Alpha.md",
        ] {
            assert!(v.restore_note(bad).is_err(), "must reject {bad}");
        }
        assert!(tmp.path().join("Alpha.md").is_file());
    }
}

#[cfg(test)]
mod trash_listing_tests {
    use super::*;
    use crate::testing::{TempVault, memory_vault};

    #[test]
    fn list_trash_reports_nested_paths_newest_first_and_ignores_malformed() {
        let tmp = TempVault::new(&[
            ("root.md", "root"),
            ("projects/alpha/note.md", "nested"),
            ("other.md", "other"),
        ]);
        let mut v = tmp.load();
        let root = v.resolve("root").expect("root");
        let first = v
            .delete_note_to_trash(root, 1_600_000_000)
            .expect("root trash");
        let nested = v.resolve("projects/alpha/note").expect("nested");
        v.delete_note_to_trash(nested, 1_700_000_000)
            .expect("nested trash");
        let other = v.resolve("other").expect("other");
        let newest = v
            .delete_note_to_trash(other, 1_700_000_000)
            .expect("same-second trash");

        let trash = tmp.path().join(Vault::TRASH_DIR);
        // A manually placed non-note file in a valid slot is listed too.
        fs::create_dir_all(trash.join("1500000000/assets")).expect("manual slot");
        fs::write(trash.join("1500000000/assets/file.bin"), b"abc").expect("manual file");
        // Malformed slots, a stray top-level file and an invalid suffix stay out.
        fs::create_dir_all(trash.join("not-a-slot")).expect("bad slot");
        fs::write(trash.join("not-a-slot/x.md"), "bad").expect("bad nested");
        fs::create_dir_all(trash.join("1800000000-bad")).expect("bad suffix");
        fs::write(trash.join("1800000000-bad/y.md"), "bad").expect("bad suffix file");
        fs::write(trash.join("1800000001"), "stray").expect("stray file");

        let entries = v.list_trash();
        assert_eq!(entries.len(), 4, "{entries:?}");
        assert_eq!(entries[0].slot, "1700000000-2");
        assert_eq!(entries[0].original, "other.md");
        assert_eq!(entries[0].rel, newest);
        assert_eq!(entries[0].deleted_at, 1_700_000_000);
        assert_eq!(entries[0].size_bytes, 5);
        assert!(entries[0].is_note);

        assert_eq!(entries[1].slot, "1700000000");
        assert_eq!(entries[1].original, "projects/alpha/note.md");
        assert_eq!(entries[1].deleted_at, 1_700_000_000);
        assert_eq!(entries[1].size_bytes, 6);
        assert!(entries[1].is_note);

        assert_eq!(entries[2].slot, "1600000000");
        assert_eq!(entries[2].original, "root.md");
        assert_eq!(entries[2].rel, first);

        assert_eq!(entries[3].slot, "1500000000");
        assert_eq!(entries[3].original, "assets/file.bin");
        assert_eq!(entries[3].size_bytes, 3);
        assert!(!entries[3].is_note);

        assert_eq!(v.trash_count(), v.trash_size().0);
        assert!(
            v.trash_count() > entries.len(),
            "malformed files still count toward usage"
        );
    }

    #[test]
    fn restore_trash_entry_refuses_overwrite_and_reindexes() {
        let tmp = TempVault::new(&[
            ("Alpha.md", "original"),
            ("notes/Beta.md", "# Beta\n\n[[Alpha]]\n"),
        ]);
        let mut v = tmp.load();
        let alpha = v.resolve("Alpha").expect("Alpha");
        let rel = v.delete_note_to_trash(alpha, 1_700_000_000).expect("trash");
        let entries = v.list_trash();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].rel, rel);

        fs::write(tmp.path().join("Alpha.md"), "recreated").unwrap();
        let error = v
            .restore_trash_entry(&entries[0].rel)
            .expect_err("existing target");
        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(
            fs::read_to_string(tmp.path().join("Alpha.md")).unwrap(),
            "recreated"
        );
        assert!(tmp.path().join(&rel).is_file(), "trash copy survives");

        fs::remove_file(tmp.path().join("Alpha.md")).unwrap();
        v.restore_trash_entry(&entries[0].rel).expect("restore");
        assert_eq!(
            fs::read_to_string(tmp.path().join("Alpha.md")).unwrap(),
            "original"
        );
        assert!(!tmp.path().join(&rel).exists());
        let restored = v.resolve("Alpha").expect("reindexed Alpha");
        assert_eq!(v.note(restored).source, "original");
        assert!(v.list_trash().is_empty());

        for bad in [
            "Alpha.md",
            ".muninn-trash/bad/Alpha.md",
            ".muninn-trash/1700000000/../Alpha.md",
            ".muninn-trash/1700000000/",
            ".muninn-trash/1700000000/./Alpha.md",
        ] {
            let error = v.restore_trash_entry(bad).expect_err("must reject");
            assert_eq!(error.kind(), io::ErrorKind::InvalidInput, "{bad}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn restore_trash_refuses_a_symlinked_destination_folder() {
        let tmp = TempVault::new(&[("Note.md", "# Note\n")]);
        let outside = tmp.path().with_extension("outside-restore");
        fs::create_dir_all(&outside).unwrap();
        std::os::unix::fs::symlink(&outside, tmp.path().join("notes")).unwrap();
        let trash = tmp.path().join(".muninn-trash/1700000000/notes/Alpha.md");
        fs::create_dir_all(trash.parent().unwrap()).unwrap();
        fs::write(&trash, "# Alpha\n").unwrap();
        let mut vault = tmp.load();
        let error = vault
            .restore_note(".muninn-trash/1700000000/notes/Alpha.md")
            .expect_err("symlink destination must be refused");
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        assert!(!outside.join("Alpha.md").exists());
        assert!(trash.is_file(), "the trash copy stays inside the vault");
        let _ = fs::remove_dir_all(&outside);
    }

    #[test]
    fn memory_store_lists_and_restores_a_locked_envelope_verbatim() {
        let envelope = "MUNINN-NOTE-LOCK v999\nopaque-locked-bytes\r\nline2";
        let (store, mut vault) = memory_vault(
            "/mem",
            &[
                ("projects/alpha/Secret.md", envelope.as_bytes()),
                ("Keep.md", b"# Keep\n"),
            ],
        );
        let secret = vault.resolve("projects/alpha/Secret").expect("Secret");
        let rel = vault
            .delete_note_to_trash(secret, 1_700_000_000)
            .expect("memory trash");
        let entries = vault.list_trash();
        assert_eq!(entries.len(), 1, "{entries:?}");
        assert_eq!(entries[0].rel, rel);
        assert_eq!(entries[0].slot, "1700000000");
        assert_eq!(entries[0].original, "projects/alpha/Secret.md");
        assert_eq!(entries[0].deleted_at, 1_700_000_000);
        assert_eq!(entries[0].size_bytes, envelope.len() as u64);
        assert!(entries[0].is_note);
        assert!(vault.resolve("projects/alpha/Secret").is_none());

        vault
            .restore_trash_entry(&entries[0].rel)
            .expect("restore locked");
        assert_eq!(
            store.read_bytes("projects/alpha/Secret.md").as_deref(),
            Some(envelope.as_bytes())
        );
        let restored = vault
            .resolve("projects/alpha/Secret")
            .expect("reindexed Secret");
        assert!(vault.note(restored).is_locked());
        assert_eq!(vault.note(restored).source, envelope);
        assert!(vault.list_trash().is_empty());
    }
}

/// The fixed trash budget is separate from the undo/restore contract above:
/// these build timestamp slots directly, because the cap needs hundreds of
/// deletes that a per-note test loop would make needlessly slow.
#[cfg(test)]
mod trash_budget_tests {
    use super::*;
    use crate::testing::TempVault;

    /// Fill `slots` timestamp folders, one file each.
    fn fill(root: &Path, slots: usize, bytes_each: Option<u64>) -> PathBuf {
        let trash = root.join(Vault::TRASH_DIR);
        fs::create_dir_all(&trash).expect("trash");
        for i in 0..slots {
            let slot = trash.join(format!("{:010}", i + 1));
            fs::create_dir_all(&slot).expect("slot");
            let file = fs::File::create(slot.join("Old.md")).expect("trash file");
            if let Some(bytes) = bytes_each {
                file.set_len(bytes).expect("sparse trash file");
            }
        }
        trash
    }

    #[test]
    fn prune_keeps_the_entry_cap_and_drops_the_oldest_slots() {
        let tmp = TempVault::new(&[("keep.md", "keep")]);
        let vault = tmp.load();
        let extra = 3;
        fill(tmp.path(), Vault::TRASH_MAX_ENTRIES + extra, None);
        assert_eq!(vault.trash_size().0, Vault::TRASH_MAX_ENTRIES + extra);

        vault.prune_trash();

        assert_eq!(vault.trash_size().0, Vault::TRASH_MAX_ENTRIES);
        let trash = tmp.path().join(Vault::TRASH_DIR);
        assert!(!trash.join(format!("{:010}", 1)).exists(), "oldest gone");
        assert!(!trash.join(format!("{:010}", extra)).exists());
        assert!(
            trash
                .join(format!("{:010}", Vault::TRASH_MAX_ENTRIES + extra))
                .is_dir(),
            "the newest slot is kept"
        );
    }

    #[test]
    fn prune_keeps_the_byte_cap_and_drops_the_oldest_slot() {
        let tmp = TempVault::new(&[("keep.md", "keep")]);
        let vault = tmp.load();
        let megabyte = 1024 * 1024;
        let slots = (Vault::TRASH_MAX_BYTES / megabyte + 1) as usize;
        fill(tmp.path(), slots, Some(megabyte));
        assert!(vault.trash_size().1 > Vault::TRASH_MAX_BYTES);

        vault.prune_trash();

        assert!(vault.trash_size().1 <= Vault::TRASH_MAX_BYTES);
        assert!(vault.trash_size().0 < slots, "one slot was pruned");
        assert!(
            !tmp.path()
                .join(Vault::TRASH_DIR)
                .join(format!("{:010}", 1))
                .exists(),
            "oldest gone"
        );
    }

    #[test]
    fn empty_trash_clears_the_budget_without_touching_live_files() {
        let tmp = TempVault::new(&[("keep.md", "keep")]);
        let vault = tmp.load();
        fill(tmp.path(), 2, None);
        assert_eq!(vault.trash_size().0, 2);

        vault.empty_trash().expect("empty");

        assert_eq!(vault.trash_size(), (0, 0));
        assert!(!tmp.path().join(Vault::TRASH_DIR).exists());
        assert!(tmp.path().join("keep.md").is_file(), "live file untouched");
    }

    #[test]
    fn an_over_budget_trash_never_fails_a_delete() {
        let tmp = TempVault::new(&[("gone.md", "gone"), ("keep.md", "keep")]);
        let mut vault = tmp.load();
        fill(tmp.path(), Vault::TRASH_MAX_ENTRIES + 5, None);
        let id = vault.resolve("gone").expect("gone");

        let rel = vault
            .delete_note_to_trash(id, 1_700_000_000)
            .expect("a full trash never fails the delete");

        assert!(!tmp.path().join("gone.md").exists());
        assert!(tmp.path().join(&rel).is_file(), "the new delete is kept");
        assert!(vault.trash_size().0 <= Vault::TRASH_MAX_ENTRIES, "pruned");
    }

    #[test]
    fn an_over_budget_just_deleted_slot_survives_for_undo() {
        let tmp = TempVault::new(&[("Big.md", "big")]);
        let mut vault = tmp.load();
        let id = vault.resolve("Big").expect("Big");
        // Make the note sparse and larger than the whole budget after the
        // scan, so no huge buffer is read by the vault.
        let file = fs::OpenOptions::new()
            .write(true)
            .open(tmp.path().join("Big.md"))
            .unwrap();
        file.set_len(Vault::TRASH_MAX_BYTES + 1).unwrap();
        drop(file);

        let rel = vault
            .delete_note_to_trash(id, 1_700_000_000)
            .expect("delete over-budget note");
        let trashed = tmp.path().join(&rel);
        assert!(
            trashed.is_file(),
            "the just-deleted slot must not be pruned"
        );
        assert_eq!(vault.trash_size().0, 1);
        assert!(vault.trash_size().1 > Vault::TRASH_MAX_BYTES);

        // Undo still finds its target. Shrink the sparse test file first so
        // the post-restore rescan does not read 100 MiB of zeroes.
        fs::write(&trashed, "big").unwrap();
        vault
            .restore_note(&rel)
            .expect("undo restores the newest slot");
        assert!(tmp.path().join("Big.md").is_file());
    }

    #[test]
    fn prune_keeps_a_lone_over_budget_newest_slot_and_frees_it_on_the_next_delete() {
        let tmp = TempVault::new(&[("keep.md", "keep"), ("next.md", "next")]);
        let mut vault = tmp.load();
        fill(tmp.path(), 1, Some(Vault::TRASH_MAX_BYTES + 1));
        let lone = tmp.path().join(Vault::TRASH_DIR).join("0000000001");
        assert!(lone.is_dir());

        vault.prune_trash();
        assert!(
            lone.is_dir(),
            "the newest over-budget slot survives a standalone prune"
        );

        // The next delete protects its own slot and now frees the previous one.
        let id = vault.resolve("next").expect("next");
        let rel = vault
            .delete_note_to_trash(id, 1_700_000_000)
            .expect("next delete");
        assert!(tmp.path().join(&rel).is_file());
        assert!(!lone.exists(), "the older over-budget slot is pruned now");
        assert_eq!(vault.trash_size().0, 1);
    }
}

#[cfg(test)]
mod load_error_tests {
    use super::*;
    use crate::testing::TempVault;

    #[test]
    fn a_file_as_the_vault_root_is_an_error() {
        let tmp = TempVault::new(&[("not-a-folder.md", "# file")]);
        let file = tmp.path().join("not-a-folder.md");
        let error = match Vault::load(&file) {
            Ok(_) => panic!("a file must not load as a vault"),
            Err(error) => error,
        };
        assert_eq!(error.kind(), io::ErrorKind::NotADirectory);
    }

    #[test]
    fn an_unreadable_root_is_an_error_not_an_empty_vault() {
        let tmp = TempVault::new(&[("Alpha.md", "# Alpha\n")]);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(tmp.path(), fs::Permissions::from_mode(0o000)).expect("chmod");
            // Root ignores mode bits (containers often run as root). Detect
            // that case and fall back to the non-directory test above for the
            // error path; the assertion still runs as a normal user.
            let readable_as_root = fs::read_dir(tmp.path()).is_ok();
            let loaded = Vault::load(tmp.path());
            fs::set_permissions(tmp.path(), fs::Permissions::from_mode(0o700)).expect("chmod");
            if readable_as_root {
                return;
            }
            let error = match loaded {
                Ok(_) => panic!("an unreadable root must not look empty"),
                Err(error) => error,
            };
            assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        }
        #[cfg(not(unix))]
        let _ = tmp;
    }

    #[test]
    fn a_missing_root_is_created_empty() {
        let tmp = TempVault::new(&[]);
        let root = tmp.path().join("brand/new");
        let v = Vault::load(&root).expect("missing root is created");
        assert!(root.is_dir());
        assert!(v.notes.is_empty());
        assert_eq!(v.skipped_count(), 0);
    }

    #[test]
    fn invalid_utf8_notes_are_skipped_and_counted() {
        let tmp = TempVault::new(&[("Good.md", "# Good\n")]);
        fs::write(tmp.path().join("Broken.md"), [0xff, 0xfe, 0x00, 0x01]).expect("bytes");

        let v = tmp.load();
        assert_eq!(v.notes.len(), 1);
        assert!(v.resolve("Good").is_some());
        assert!(v.resolve("Broken").is_none());
        assert_eq!(v.skipped_count(), 1);
    }
}

/// Atomic-write guarantees live in their own module so the existing tests
/// module keeps its size and baseline.
#[cfg(test)]
mod atomic_write_tests {
    use super::*;
    use crate::testing::TempVault;

    /// Every `.tmp` file left in `dir` (the atomic-write temp files are hidden).
    fn temp_files(dir: &Path) -> Vec<PathBuf> {
        fs::read_dir(dir)
            .expect("read dir")
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "tmp"))
            .collect()
    }

    #[test]
    fn atomic_write_leaves_old_or_new_and_cleans_temp() {
        let tmp = TempVault::new(&[("note.md", "old")]);
        let path = tmp.path().join("note.md");

        atomic_write(&path, b"new body").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "new body");
        assert!(
            temp_files(tmp.path()).is_empty(),
            "{:?}",
            temp_files(tmp.path())
        );

        // Rename onto an existing directory fails after the temp file was
        // fully written and fsynced: the destination stays untouched and no
        // partial temp survives. This is the injection point for the
        // kill-9/rename-failure contract (old bytes or new bytes, never both).
        let blocked = tmp.path().join("blocked.md");
        fs::create_dir(&blocked).unwrap();
        assert!(atomic_write(&blocked, b"never lands").is_err());
        assert!(blocked.is_dir());
        assert!(
            temp_files(tmp.path()).is_empty(),
            "{:?}",
            temp_files(tmp.path())
        );
    }

    #[test]
    fn create_note_in_writes_atomically_and_leaves_no_temp() {
        let tmp = TempVault::new(&[]);
        let v = tmp.load();
        let created = v.create_note_in("Atomic", "notes").unwrap();

        assert_eq!(fs::read_to_string(&created).unwrap(), "# Atomic\n\n");
        let dir = created.parent().unwrap();
        assert!(temp_files(dir).is_empty(), "{:?}", temp_files(dir));

        // A second create still gets a unique name and leaves no temp behind.
        let again = v.create_note_in("Atomic", "notes").unwrap();
        assert_eq!(again.file_name().unwrap(), "Atomic 2.md");
        assert!(temp_files(dir).is_empty(), "{:?}", temp_files(dir));
    }

    #[test]
    fn concurrent_note_and_board_creates_never_overwrite_each_other() {
        let tmp = TempVault::new(&[]);
        let vault = std::sync::Arc::new(tmp.load());
        let threads = 8;
        let created: Vec<(PathBuf, PathBuf)> = std::thread::scope(|scope| {
            let handles: Vec<_> = (0..threads)
                .map(|_| {
                    let vault = std::sync::Arc::clone(&vault);
                    scope.spawn(move || {
                        let note = vault.create_note_in("Race", "").unwrap();
                        let board = vault.create_board_in("Race", "").unwrap();
                        (note, board)
                    })
                })
                .collect();
            handles
                .into_iter()
                .map(|handle| handle.join().expect("create thread"))
                .collect()
        });
        let mut notes: Vec<String> = created
            .iter()
            .map(|(note, _)| note.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        let mut boards: Vec<String> = created
            .iter()
            .map(|(_, board)| board.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        notes.sort();
        notes.dedup();
        boards.sort();
        boards.dedup();
        assert_eq!(notes.len(), threads, "note names are unique: {notes:?}");
        assert_eq!(boards.len(), threads, "board names are unique: {boards:?}");
        for (note, board) in &created {
            assert!(note.is_file() && !fs::read_to_string(note).unwrap().is_empty());
            assert!(crate::Board::from_json(&fs::read_to_string(board).unwrap()).is_ok());
        }
    }

    #[test]
    fn failed_write_keeps_in_memory_source() {
        let tmp = TempVault::new(&[("note.md", "old")]);
        let mut v = tmp.load();
        let id = v.resolve("note").unwrap();
        let path = v.note(id).path.clone();
        // Block the rename: the destination is now a directory.
        fs::remove_file(&path).unwrap();
        fs::create_dir(&path).unwrap();

        assert!(v.write_note(id, "new text").is_err());

        assert_eq!(v.note(id).source, "old");
        assert!(
            temp_files(tmp.path()).is_empty(),
            "{:?}",
            temp_files(tmp.path())
        );
    }
}

/// Board slice 8: `Vault::create_board_in`.
#[cfg(test)]
mod board_create_tests {
    use std::fs;

    use crate::testing::TempVault;
    use crate::{Board, Vault};

    fn vault(tmp: &TempVault) -> Vault {
        Vault::load(tmp.path()).unwrap()
    }

    #[test]
    fn a_new_board_is_an_empty_scene_and_never_overwrites() {
        let tmp = TempVault::new(&[("Untitled board.excalidraw", "keep")]);
        let v = vault(&tmp);
        let a = v.create_board_in("Untitled board", "").unwrap();
        let b = v.create_board_in("Untitled board", "").unwrap();
        assert_eq!(a, tmp.path().join("Untitled board 2.excalidraw"));
        assert_eq!(b, tmp.path().join("Untitled board 3.excalidraw"));
        assert_eq!(
            fs::read_to_string(tmp.path().join("Untitled board.excalidraw")).unwrap(),
            "keep"
        );
        let board = Board::from_json(&fs::read_to_string(&a).unwrap()).unwrap();
        assert_eq!(board.live_elements().count(), 0);
    }

    #[test]
    fn a_new_board_stays_inside_the_vault() {
        let tmp = TempVault::new(&[]);
        let v = vault(&tmp);
        let p = v.create_board_in("Plan", "../../Out/./.hidden/In").unwrap();
        assert!(p.starts_with(tmp.path()), "{p:?}");
        assert_eq!(p, tmp.path().join("Out/In/Plan.excalidraw"));
    }

    #[cfg(unix)]
    #[test]
    fn a_new_board_is_refused_in_a_folder_that_links_out_of_the_vault() {
        let tmp = TempVault::new(&[]);
        let outside = TempVault::new(&[]);
        std::os::unix::fs::symlink(outside.path(), tmp.path().join("Link")).unwrap();
        let v = vault(&tmp);
        let err = v.create_board_in("B", "Link").unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::PermissionDenied);
        assert!(
            fs::read_dir(outside.path()).unwrap().next().is_none(),
            "nothing written outside"
        );
    }

    /// GK P2: containment is checked before any folder is made, so a
    /// subfolder of a link that points out of the vault is not created
    /// outside it on the way to being refused.
    #[cfg(unix)]
    #[test]
    fn a_refused_board_folder_is_not_created_outside_the_vault() {
        let tmp = TempVault::new(&[]);
        let outside = TempVault::new(&[]);
        std::os::unix::fs::symlink(outside.path(), tmp.path().join("Link")).unwrap();
        let v = vault(&tmp);
        let err = v.create_board_in("B", "Link/New/Deeper").unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::PermissionDenied);
        assert!(
            !outside.path().join("New").exists(),
            "no folder made outside the vault"
        );
    }
}

/// Board rename: `Vault::rename_board`, `board_name` and the embed rewrite.
#[cfg(test)]
mod board_rename_tests {
    use std::fs;
    use std::io::ErrorKind;

    use crate::testing::TempVault;
    use crate::{Vault, board_name};

    const EMPTY: &str =
        r#"{"type":"excalidraw","version":2,"elements":[],"appState":{},"files":{}}"#;

    fn vault(tmp: &TempVault) -> Vault {
        Vault::load(tmp.path()).unwrap()
    }

    #[test]
    fn a_board_is_renamed_in_place_with_its_bytes_and_the_extension_implicit() {
        let tmp = TempVault::new(&[("Ideas/Untitled board.excalidraw", EMPTY)]);
        let v = vault(&tmp);
        let old = tmp.path().join("Ideas/Untitled board.excalidraw");
        let new = v.rename_board(&old, "Roadmap").unwrap();
        assert_eq!(new, tmp.path().join("Ideas/Roadmap.excalidraw"));
        assert!(!old.exists(), "the old file is gone");
        assert_eq!(fs::read_to_string(&new).unwrap(), EMPTY, "same bytes");
        // Typing the extension does not double it.
        let again = v.rename_board(&new, "Plan.excalidraw").unwrap();
        assert_eq!(again, tmp.path().join("Ideas/Plan.excalidraw"));
        // The same name is a no-op, not a collision with itself.
        assert_eq!(v.rename_board(&again, " Plan ").unwrap(), again);
    }

    #[test]
    fn a_board_rename_never_overwrites_another_file() {
        let tmp = TempVault::new(&[("A.excalidraw", EMPTY), ("B.excalidraw", "keep")]);
        let v = vault(&tmp);
        let err = v
            .rename_board(&tmp.path().join("A.excalidraw"), "B")
            .unwrap_err();
        assert_eq!(err.kind(), ErrorKind::AlreadyExists);
        assert_eq!(
            fs::read_to_string(tmp.path().join("B.excalidraw")).unwrap(),
            "keep"
        );
        assert!(tmp.path().join("A.excalidraw").is_file());
    }

    /// GK B-1: `board_name` compared the last 11 bytes with `.excalidraw`
    /// by slicing, which panicked when that cut fell inside a multibyte
    /// character (`é ünïcode` is 12 bytes; the cut at byte 1 is inside `é`).
    /// Every name of 11–14 bytes built from 2-, 3- and 4-byte characters,
    /// with and without a typed extension, is accepted unchanged.
    #[test]
    fn multibyte_board_names_of_11_to_14_bytes_are_accepted_without_panicking() {
        let mut names = vec!["é ünïcode".to_owned(), "ünïcode ñé".to_owned()];
        for total in 11..=14 {
            for wide in ['é', '€', '😀'] {
                for pad in 0..wide.len_utf8() {
                    let mut name = "a".repeat(pad);
                    while name.len() + wide.len_utf8() <= total {
                        name.push(wide);
                    }
                    name.push_str(&"b".repeat(total - name.len()));
                    names.push(name);
                }
            }
        }
        let mid_char = names
            .iter()
            .filter(|n| n.len() >= 11 && !n.is_char_boundary(n.len() - 11))
            .count();
        assert!(
            mid_char >= 8,
            "the cut lands inside a character ({mid_char})"
        );
        for name in &names {
            assert!((11..=14).contains(&name.len()), "{name:?}");
            assert_eq!(board_name(name).unwrap(), *name, "{name:?}");
            for ext in [".excalidraw", ".EXCALIDRAW", " .excalidraw"] {
                let typed = format!("{name}{ext}");
                assert_eq!(board_name(&typed).unwrap(), *name, "{typed:?}");
            }
        }
        // A multibyte name that only looks like the extension is kept whole.
        assert_eq!(board_name("ｅxcalidraw").unwrap(), "ｅxcalidraw");
        assert_eq!(board_name("é.excalidraw").unwrap(), "é");
        // And the rename itself goes through with it.
        let tmp = TempVault::new(&[("Ideas/Untitled board.excalidraw", EMPTY)]);
        let v = vault(&tmp);
        let old = tmp.path().join("Ideas/Untitled board.excalidraw");
        let new = v.rename_board(&old, "é ünïcode").unwrap();
        assert_eq!(new, tmp.path().join("Ideas/é ünïcode.excalidraw"));
        assert_eq!(fs::read_to_string(&new).unwrap(), EMPTY);
    }

    /// The B-1 sweep: every other path that takes a name the user typed
    /// (new note, note rename, new folder, folder rename, New board, link
    /// suggestions) handles multibyte names of the same awkward lengths.
    #[test]
    fn multibyte_names_through_every_name_taking_path() {
        let tmp = TempVault::new(&[("Home.md", "# Home\n")]);
        let mut v = vault(&tmp);
        let note = v.create_note_in("é ünïcode", "").unwrap();
        assert_eq!(note, tmp.path().join("é ünïcode.md"));
        v = vault(&tmp);
        let id = v.resolve("é ünïcode").expect("the new note resolves");
        let renamed = v.rename_note(id, "ünïcode ñé").unwrap();
        assert!(renamed.ends_with("ünïcode ñé.md"), "{renamed:?}");
        v = vault(&tmp);
        assert!(!v.suggest_links("ünï", 5).is_empty(), "suggestions find it");
        assert!(v.suggest_links("é", 5).len() <= 5);
        let folder = v.create_folder("", "😀 ünïcode").unwrap();
        assert!(folder.is_dir());
        v = vault(&tmp);
        let moved = v.rename_folder("😀 ünïcode", "€€€ ünï").unwrap();
        assert!(moved.ends_with("€€€ ünï"), "{moved:?}");
        let board = v.create_board_in("é ünïcode", "€€€ ünï").unwrap();
        assert_eq!(board, tmp.path().join("€€€ ünï/é ünïcode.excalidraw"));
        let again = v.create_board_in("é ünïcode", "€€€ ünï").unwrap();
        assert_eq!(again, tmp.path().join("€€€ ünï/é ünïcode 2.excalidraw"));
    }

    #[test]
    fn invalid_board_names_are_refused_not_rewritten() {
        for bad in [
            "",
            "   ",
            ".excalidraw",
            "a/b",
            "a\\b",
            "..",
            ".hidden",
            "x:y",
            "what?",
            "tab\there",
            "trailing.",
            "CON",
            "nul.excalidraw",
        ] {
            let err = board_name(bad).expect_err(bad);
            assert_eq!(err.kind(), ErrorKind::InvalidInput, "{bad:?}");
        }
        assert_eq!(board_name("  Road map  ").unwrap(), "Road map");
        assert_eq!(board_name("Plan.EXCALIDRAW").unwrap(), "Plan");
        assert_eq!(board_name("v1.2 plan").unwrap(), "v1.2 plan");
        let tmp = TempVault::new(&[("A.excalidraw", EMPTY)]);
        let v = vault(&tmp);
        let a = tmp.path().join("A.excalidraw");
        assert_eq!(
            v.rename_board(&a, "../Out").unwrap_err().kind(),
            ErrorKind::InvalidInput
        );
        assert!(a.is_file(), "a refused rename leaves the board alone");
    }

    #[cfg(unix)]
    #[test]
    fn a_board_outside_the_vault_or_behind_a_link_is_not_renamed() {
        let tmp = TempVault::new(&[]);
        let outside = TempVault::new(&[("Far.excalidraw", EMPTY)]);
        std::os::unix::fs::symlink(outside.path(), tmp.path().join("Link")).unwrap();
        std::os::unix::fs::symlink(
            outside.path().join("Far.excalidraw"),
            tmp.path().join("Alias.excalidraw"),
        )
        .unwrap();
        let v = vault(&tmp);
        for path in [
            tmp.path().join("Link/Far.excalidraw"),
            tmp.path().join("Alias.excalidraw"),
            outside.path().join("Far.excalidraw"),
        ] {
            let err = v.rename_board(&path, "Moved").unwrap_err();
            assert_eq!(err.kind(), ErrorKind::PermissionDenied, "{path:?}");
        }
        assert!(outside.path().join("Far.excalidraw").is_file());
        assert!(!outside.path().join("Moved.excalidraw").exists());
        assert!(!tmp.path().join("Moved.excalidraw").exists());
    }

    #[test]
    fn embeds_and_links_to_a_renamed_board_follow_it() {
        let tmp = TempVault::new(&[
            ("Ideas/Plan.excalidraw", EMPTY),
            ("Other/Plan.excalidraw", EMPTY),
            (
                "Ideas/Note.md",
                "See ![[Plan.excalidraw]] and ![[Plan.excalidraw|the plan]], [[Plan.excalidraw]].\n",
            ),
            (
                "Home.md",
                "![[Ideas/Plan.excalidraw]] ![[Other/Plan.excalidraw]] [[Plan]]\n",
            ),
        ]);
        let mut v = vault(&tmp);
        let old = tmp.path().join("Ideas/Plan.excalidraw");
        let inbound = v.board_embed_referrers(&old);
        assert_eq!(inbound.len(), 2, "{inbound:?}");
        let new = v.rename_board(&old, "Roadmap").unwrap();
        let failures = v.rewrite_board_embeds(&inbound, &new);
        assert!(failures.is_empty());
        assert_eq!(
            fs::read_to_string(tmp.path().join("Ideas/Note.md")).unwrap(),
            "See ![[Roadmap.excalidraw]] and ![[Roadmap.excalidraw|the plan]], [[Roadmap.excalidraw]].\n"
        );
        assert_eq!(
            fs::read_to_string(tmp.path().join("Home.md")).unwrap(),
            "![[Ideas/Roadmap.excalidraw]] ![[Other/Plan.excalidraw]] [[Plan]]\n",
            "the other Plan board and the note link [[Plan]] are left alone"
        );
        let note = v.notes.iter().find(|n| n.rel == "Home.md").unwrap();
        assert!(
            note.source.contains("Ideas/Roadmap.excalidraw"),
            "the index follows"
        );
    }
}

#[cfg(test)]
mod locked_note_tests {
    use std::fs;

    use crate::testing::TempVault;
    use crate::{Vault, note_lock};

    fn vault(tmp: &TempVault) -> Vault {
        Vault::load(tmp.path()).unwrap()
    }

    #[test]
    fn the_index_marks_a_locked_note_and_reindex_picks_up_an_external_lock() {
        let envelope = note_lock::lock("secret body", "pw", "Secret").expect("lock");
        let tmp = TempVault::new(&[
            ("Secret.md", envelope.as_str()),
            ("Plain.md", "# Plain\n\nnot locked\n"),
        ]);
        let mut v = vault(&tmp);
        let secret = v
            .notes
            .iter()
            .find(|n| n.rel == "Secret.md")
            .expect("listed");
        assert!(secret.is_locked(), "the envelope is cached as locked");
        assert_eq!(secret.lock_id(), "Secret");
        let plain = v
            .notes
            .iter()
            .find(|n| n.rel == "Plain.md")
            .expect("listed");
        assert!(!plain.is_locked());

        // Writing the envelope through the vault replaces the file and
        // reindexes; the cached flag follows the new source.
        let now_locked = note_lock::lock("# Plain\n\nnow locked\n", "pw", "Plain").expect("lock");
        let plain_id = v
            .notes
            .iter()
            .find(|n| n.rel == "Plain.md")
            .expect("listed")
            .id;
        v.write_note(plain_id, &now_locked).expect("write envelope");
        assert!(
            v.notes[plain_id].is_locked(),
            "a write through the vault refreshes the flag"
        );

        // A fresh scan of the same folder (the watcher's reload) agrees, and an
        // unlock is picked up the same way.
        fs::write(tmp.path().join("Secret.md"), "# Secret\n\nunlocked again\n").unwrap();
        let v = Vault::load(tmp.path()).expect("reload");
        let secret = v
            .notes
            .iter()
            .find(|n| n.rel == "Secret.md")
            .expect("listed");
        assert!(!secret.is_locked(), "an unlock is seen by the next scan");
        let plain = v
            .notes
            .iter()
            .find(|n| n.rel == "Plain.md")
            .expect("listed");
        assert!(plain.is_locked());
    }

    #[test]
    fn a_locked_note_is_found_by_title_only_and_keeps_its_backlinks() {
        let body = "# Secret\n\nTOP SECRET BODY #private\n\n[[Plain]]\n";
        let envelope = note_lock::lock(body, "pw", "Secret").expect("lock");
        let tmp = TempVault::new(&[
            ("Secret.md", envelope.as_str()),
            ("Plain.md", "# Plain\n\nsee [[Secret]] for more\n"),
        ]);
        let v = vault(&tmp);
        let secret = v.resolve("Secret").expect("Secret");
        let plain = v.resolve("Plain").expect("Plain");

        assert_eq!(
            v.search("secret").first(),
            Some(&secret),
            "the title still matches, ahead of the referrer's body"
        );
        assert!(
            v.search("top secret").is_empty(),
            "the body is ciphertext and is not searched"
        );
        assert!(v.note(secret).tags().is_empty(), "no tags from an envelope");
        assert!(
            v.note(secret).links.is_empty(),
            "no outgoing links from an envelope"
        );
        assert_eq!(
            v.note(secret).backlinks,
            vec![plain],
            "a plaintext referrer still resolves to the locked title"
        );
        assert_eq!(v.note(plain).links, vec![secret]);
        assert_eq!(
            v.snippet(secret, plain),
            "",
            "a locked note has no excerpt to show"
        );
        assert!(
            v.snippet(plain, secret).contains("see Secret"),
            "the plaintext referrer's snippet still works"
        );
    }

    #[test]
    fn the_unlock_overlay_indexes_the_body_tags_links_and_kanban() {
        let body = "---\nkanban-plugin: board\n---\n\n## To do\n\n- [ ] card #plan\n\n[[Plain]]\n";
        let envelope = note_lock::lock(body, "pw", "Secret").expect("lock");
        let tmp = TempVault::new(&[
            ("Secret.md", envelope.as_str()),
            ("Plain.md", "# Plain\n\nnothing here\n"),
        ]);
        let mut v = vault(&tmp);
        let secret = v.resolve("Secret").expect("Secret");
        let plain = v.resolve("Plain").expect("Plain");

        assert!(!v.note(secret).is_unlocked());
        assert!(!v.note(secret).is_kanban());

        v.set_unlocked_source(secret, body.to_owned());
        assert!(v.note(secret).is_unlocked());
        assert_eq!(
            v.note(secret).readable_source(),
            Some(body),
            "the overlay is the readable source"
        );
        assert!(
            v.search("card").contains(&secret),
            "the body is searchable while unlocked"
        );
        assert_eq!(
            v.note(secret).tags().to_vec(),
            ["plan"],
            "tags come from the overlay"
        );
        assert_eq!(v.note(secret).links, vec![plain], "outgoing links too");
        assert!(v.note(secret).is_kanban(), "kanban comes from the overlay");
        assert_eq!(v.notes_with_tag("plan").to_vec(), vec![secret]);

        v.clear_unlocked_source(secret);
        assert!(!v.note(secret).is_unlocked());
        assert!(v.note(secret).readable_source().is_none());
        assert!(
            !v.search("card").contains(&secret),
            "the body is gone again"
        );
        assert!(v.note(secret).tags().is_empty(), "tags are gone again");
        assert!(v.note(secret).links.is_empty(), "links are gone again");
        assert!(
            !v.note(secret).is_kanban(),
            "kanban detection is gone again"
        );
        assert!(v.notes_with_tag("plan").is_empty());
    }

    #[test]
    fn a_sealed_write_keeps_the_overlay_and_a_plaintext_write_clears_it() {
        let first = "# Secret\n\nfirst body #stale\n";
        let envelope = note_lock::lock(first, "pw", "Secret").expect("lock");
        let tmp = TempVault::new(&[
            ("Secret.md", envelope.as_str()),
            ("Plain.md", "# Plain\n\nnothing here\n"),
        ]);
        let mut v = vault(&tmp);
        let secret = v.resolve("Secret").expect("Secret");
        let plain = v.resolve("Plain").expect("Plain");
        v.set_unlocked_source(secret, first.to_owned());
        assert!(v.note(secret).is_unlocked());

        // A save of an unlocked note writes a fresh envelope plus the exact
        // plaintext that was sealed, so the index follows the new body.
        let second = "# Secret\n\nsecond body #fresh\n\n[[Plain]]\n";
        let sealed = note_lock::lock(second, "pw", "Secret").expect("lock");
        v.write_locked_note(secret, &sealed, second)
            .expect("sealed write");
        assert!(v.note(secret).is_locked(), "the written source is sealed");
        assert!(
            v.note(secret).is_unlocked(),
            "the session overlay is the sealed text"
        );
        assert_eq!(v.notes[secret].source, sealed);
        assert_eq!(v.note(secret).readable_source(), Some(second));
        assert!(
            v.search("second body").contains(&secret),
            "the index follows the sealed body"
        );
        assert!(
            !v.search("first body").contains(&secret),
            "the pre-save body is gone"
        );
        assert_eq!(v.note(secret).tags().to_vec(), ["fresh"]);
        assert_eq!(v.note(secret).links, vec![plain]);

        // Writing ordinary text unlocks the note; there is no overlay left to
        // keep, and the note's own source is readable.
        v.write_note(secret, "# Secret\n\nplain again\n")
            .expect("plaintext write");
        assert!(!v.note(secret).is_locked());
        assert!(!v.note(secret).is_unlocked());
        assert_eq!(
            v.note(secret).readable_source(),
            Some("# Secret\n\nplain again\n")
        );

        // An envelope written without its plaintext cannot keep the index
        // honest, so `write_note` drops the overlay: locked, not unlocked.
        let again = note_lock::lock("# Secret\n\nsealed blindly\n", "pw", "Secret").expect("lock");
        v.set_unlocked_source(secret, "# Secret\n\nstale overlay\n".to_owned());
        v.write_note(secret, &again).expect("envelope only");
        assert!(v.note(secret).is_locked());
        assert!(
            !v.note(secret).is_unlocked(),
            "no plaintext means no overlay"
        );
        assert!(v.note(secret).readable_source().is_none());
        assert!(!v.search("sealed blindly").contains(&secret));
    }

    #[test]
    fn write_locked_note_if_unmodified_refuses_a_stale_state() {
        let body = "# Secret\n\nheld body #held\n";
        let envelope = note_lock::lock(body, "pw", "Secret").expect("lock");
        let tmp = TempVault::new(&[("Secret.md", envelope.as_str())]);
        let mut v = vault(&tmp);
        let secret = v.resolve("Secret").expect("Secret");
        v.set_unlocked_source(secret, body.to_owned());
        let expected = v.disk_state(secret).expect("state");

        // Another writer replaced the file after the caller captured its state.
        let theirs = note_lock::lock("# Secret\n\ntheirs, longer than held\n", "pw", "Secret")
            .expect("lock");
        fs::write(tmp.path().join("Secret.md"), &theirs).unwrap();

        let sealed = note_lock::lock("# Secret\n\nmine\n", "pw", "Secret").expect("lock");
        assert!(
            !v.write_locked_note_if_unmodified(secret, &sealed, "# Secret\n\nmine\n", expected)
                .expect("no io error")
        );
        assert_eq!(
            fs::read_to_string(tmp.path().join("Secret.md")).unwrap(),
            theirs,
            "the file is untouched"
        );
        assert_eq!(
            v.note(secret).readable_source(),
            Some(body),
            "the overlay still holds the last sealed text"
        );
        assert!(v.note(secret).is_unlocked());
    }

    #[test]
    fn write_locked_note_refuses_a_plaintext_body() {
        let envelope = note_lock::lock("# Secret\n\nsealed\n", "pw", "Secret").expect("lock");
        let tmp = TempVault::new(&[("Secret.md", envelope.as_str())]);
        let mut v = vault(&tmp);
        let secret = v.resolve("Secret").expect("Secret");

        let error = v
            .write_locked_note(
                secret,
                "# Secret\n\nplain leak\n",
                "# Secret\n\nplain leak\n",
            )
            .expect_err("a plaintext body is refused");
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput);
        assert_eq!(
            fs::read_to_string(tmp.path().join("Secret.md")).unwrap(),
            envelope,
            "nothing was written"
        );
        assert!(v.note(secret).readable_source().is_none());
    }

    #[test]
    fn the_unlock_overlay_is_redacted_in_debug_output() {
        let envelope =
            note_lock::lock("# Secret\n\nTOP SECRET BODY\n", "pw", "Secret").expect("lock");
        let tmp = TempVault::new(&[("Secret.md", envelope.as_str())]);
        let mut v = vault(&tmp);
        let secret = v.resolve("Secret").expect("Secret");
        v.set_unlocked_source(secret, "# Secret\n\nTOP SECRET BODY\n".to_owned());

        let debug = format!("{:?}", v.note(secret));
        assert!(
            !debug.contains("TOP SECRET BODY"),
            "a Debug print must not leak the plaintext: {debug}"
        );
        assert!(
            debug.contains("redacted"),
            "the overlay says it is redacted: {debug}"
        );
    }
}

#[cfg(test)]
mod memory_store_tests {
    //! The write-sink contract, exercised with no filesystem at all.
    //!
    //! These tests drive every `Vault` mutation through [`MemoryStore`]. They
    //! are what a browser (OPFS) store is validated against in slice 6b: the
    //! same calls, the same observable results, without a temp folder.
    use super::*;
    use crate::store::MemoryStore;
    use std::sync::Arc;

    fn memory(root: &str, files: &[(&str, &[u8])]) -> (Arc<MemoryStore>, Vault) {
        crate::testing::memory_vault(root, files)
    }

    fn names(store: &MemoryStore, rel: &str) -> Vec<String> {
        store
            .read_dir(&store.root().join(rel))
            .expect("read dir")
            .into_iter()
            .map(|entry| entry.name.to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn a_memory_vault_creates_writes_renames_moves_trashes_and_restores() {
        let (store, v) = memory(
            "/mem-mutations",
            &[("Home.md", b"# Home\n\nSee [[Untitled]].\n")],
        );
        assert_eq!(v.notes.len(), 1);

        // Create: the file lands in the store, and a reload indexes it once.
        let created = v.create_note_in("Untitled", "").expect("create note");
        assert_eq!(created, PathBuf::from("/mem-mutations/Untitled.md"));
        assert!(store.is_file(&created), "create writes through the store");
        let mut v = Vault::open(Arc::clone(&store) as Arc<dyn VaultStore>).expect("reload");
        assert_eq!(v.notes.len(), 2);
        let id = v.resolve("Untitled").expect("created note indexed");

        // Write: bytes and the index move together.
        let body = "# Untitled\n\nBack to [[Home]].\n";
        v.write_note(id, body).expect("write");
        assert_eq!(store.read_to_string(&created).unwrap(), body);
        assert_eq!(v.note(id).source, body);
        let home = v.resolve("Home").expect("Home");
        assert!(v.note(home).backlinks.contains(&id));
        assert!(v.note(id).links.contains(&home));

        // Rename in place: the store's spelling follows the note.
        let renamed = v.rename_note(id, "Journal entry").expect("rename");
        assert_eq!(renamed, PathBuf::from("/mem-mutations/Journal entry.md"));
        assert!(!store.is_file(&created), "the old spelling is gone");
        assert!(store.is_file(&renamed));

        // Move into a new folder: the note and the folder both follow.
        v.create_folder("", "Journal").expect("create folder");
        let moved = v.move_note(id, "Journal").expect("move");
        assert_eq!(
            moved,
            PathBuf::from("/mem-mutations/Journal/Journal entry.md")
        );
        assert!(store.is_file(&moved));
        assert_eq!(v.note(id).rel, "Journal/Journal entry.md");
        assert!(v.folders().iter().any(|folder| folder == "Journal"));

        // Trash: a real move into the hidden slot, enumerated by the budget.
        let trash_rel = v.delete_note_to_trash(id, 1_700_000_000).expect("trash");
        assert_eq!(
            trash_rel,
            ".muninn-trash/1700000000/Journal/Journal entry.md"
        );
        assert!(store.is_file(&Path::new("/mem-mutations").join(&trash_rel)));
        assert_eq!(v.notes.len(), 1);
        assert_eq!(v.trash_size(), (1, body.len() as u64));

        // Restore: a rename back plus a reload from the same store.
        let restored = v.restore_note(&trash_rel).expect("restore");
        assert_eq!(
            restored,
            PathBuf::from("/mem-mutations/Journal/Journal entry.md")
        );
        assert!(store.is_file(&restored));
        assert_eq!(v.trash_size(), (0, 0));
        assert_eq!(v.notes.len(), 2);
        let id = v.resolve("Journal entry").expect("restored indexed");
        assert_eq!(v.note(id).source, body);
        assert!(v.note(id).links.contains(&v.resolve("Home").expect("Home")));

        // Folder rename: the subtree and every note path follow.
        let target = v.rename_folder("Journal", "Diary").expect("rename folder");
        assert_eq!(target, PathBuf::from("/mem-mutations/Diary"));
        assert_eq!(v.note(id).rel, "Diary/Journal entry.md");
        assert!(store.is_file(Path::new("/mem-mutations/Diary/Journal entry.md")));
        assert!(names(&store, "").iter().any(|name| name == "Diary"));
        assert!(!names(&store, "").iter().any(|name| name == "Journal"));
    }

    #[test]
    fn a_memory_vault_case_only_rename_flips_the_store_spelling() {
        let (store, mut v) = memory("/mem-case", &[("leaves.md", b"# leaves\n")]);
        let id = v.resolve("leaves").expect("leaves");

        let target = v.rename_note(id, "Leaves").expect("case-only rename");

        // A plain rename would be a no-op on this case-insensitive store (the
        // two spellings are one identity), so the observed new spelling is the
        // temp hop landing.
        assert_eq!(target, PathBuf::from("/mem-case/Leaves.md"));
        assert_eq!(v.note(id).rel, "Leaves.md");
        assert_eq!(names(&store, ""), ["Leaves.md"]);
        assert!(
            names(&store, "")
                .iter()
                .all(|name| !name.starts_with(".muninn-tmp-")),
            "the hop leaves no temp behind"
        );
        assert_eq!(
            store
                .read_to_string(Path::new("/mem-case/Leaves.md"))
                .unwrap(),
            "# leaves\n"
        );

        // The reload (which a restore/scan performs) sees the new spelling.
        let reloaded = Vault::open(Arc::clone(&store) as Arc<dyn VaultStore>).expect("reload");
        assert_eq!(reloaded.notes[0].rel, "Leaves.md");
        assert_eq!(reloaded.resolve("leaves"), Some(0));
    }

    #[test]
    fn a_memory_vault_guarded_write_refuses_an_external_store_change() {
        let (store, mut v) = memory("/mem-guard", &[("Note.md", b"# Note\n\nmine\n")]);
        let id = v.resolve("Note").expect("Note");
        let expected = v.disk_state(id).expect("state");

        // Another writer replaces the file: longer, then same length. The
        // store's logical stamp makes both visible, including the write a
        // coarse native timestamp could miss.
        store.put_file("Note.md", b"# Note\n\ntheirs, much longer\n");
        assert!(
            !v.write_note_if_unmodified(id, "# Note\n\nmine again\n", expected)
                .expect("no io error"),
            "a stale identity refuses the write"
        );
        assert_eq!(
            store.read_to_string(&store.root().join("Note.md")).unwrap(),
            "# Note\n\ntheirs, much longer\n"
        );
        assert_eq!(
            v.note(id).source,
            "# Note\n\nmine\n",
            "the model is untouched"
        );

        let expected = v.disk_state(id).expect("state");
        store.put_file("Note.md", b"# Note\n\nTHEIRS\n");
        assert!(
            !v.write_note_if_unmodified(id, "# Note\n\nmine\n", expected)
                .expect("no io error"),
            "same-length external write is still a change"
        );

        // The current identity writes through.
        let expected = v.disk_state(id).expect("state");
        assert!(
            v.write_note_if_unmodified(id, "# Note\n\nmine\n", expected)
                .expect("no io error")
        );
        assert_eq!(
            store.read_to_string(&store.root().join("Note.md")).unwrap(),
            "# Note\n\nmine\n"
        );
    }

    #[test]
    fn a_source_vault_keeps_one_file_per_case_insensitive_path() {
        // The store models a case-insensitive volume, so two spellings of one
        // path are one file; the first source wins, exactly as the note index
        // and the store agree.
        let sources = [
            NoteSource {
                rel: "Home.md",
                bytes: b"first",
            },
            NoteSource {
                rel: "home.md",
                bytes: b"second",
            },
        ];
        let v = Vault::from_sources("/mem-case-sources", &sources);
        assert_eq!(v.notes.len(), 1);
        assert_eq!(v.notes[0].rel, "Home.md");
        assert_eq!(v.notes[0].source, "first");
    }

    #[test]
    fn a_source_vault_lists_boards_and_sizes_attachments_from_store_bytes() {
        const BOARD: &str =
            r#"{"type":"excalidraw","version":2,"elements":[],"appState":{},"files":{}}"#;
        const PIC: &[u8] = b"\x89PNG-not-really-a-picture";
        let sources = [
            NoteSource {
                rel: "Home.md",
                bytes: b"# Home\n\n![[Plan.excalidraw]] and ![[assets/pic.png]]\n",
            },
            NoteSource {
                rel: "Plan.excalidraw",
                bytes: BOARD.as_bytes(),
            },
            NoteSource {
                rel: "assets/pic.png",
                bytes: PIC,
            },
        ];
        let v = Vault::from_sources("/sample", &sources);
        assert_eq!(v.notes.len(), 1, "only the .md source is a note");
        assert!(v.dirs.iter().any(|dir| dir == "assets"));

        let boards = v.boards();
        assert_eq!(boards.len(), 1, "the .excalidraw source is a board");
        assert_eq!(boards[0].rel, "Plan.excalidraw");
        assert_eq!(boards[0].title, "Plan");
        assert_eq!(boards[0].path, PathBuf::from("/sample/Plan.excalidraw"));

        let home = v.resolve("Home").expect("Home");
        assert_eq!(
            v.attachment_path("assets/pic.png", home),
            Some(PathBuf::from("/sample/assets/pic.png"))
        );
        let attachments = v.attachments(&v.note(home).source, home);
        assert_eq!(attachments.len(), 2);
        let pic = attachments
            .iter()
            .find(|attachment| attachment.name == "pic.png")
            .expect("the image embed resolves");
        assert_eq!(pic.size, Some(PIC.len() as u64));
        assert_eq!(
            pic.path.as_deref(),
            Some(Path::new("/sample/assets/pic.png"))
        );

        // The embed is not a broken link now that the store can answer for it,
        // and the board bytes are readable through the same handle.
        assert!(v.broken_links().is_empty(), "{:?}", v.broken_links());
        assert_eq!(v.store().read_to_string(&boards[0].path).unwrap(), BOARD);
    }

    #[test]
    fn a_source_vault_trashes_and_restores_through_its_store() {
        let sources = [NoteSource {
            rel: "Alpha.md",
            bytes: b"# Alpha\n\nSee [[Beta]].\n",
        }];
        let mut v = Vault::from_sources("/source-trash", &sources);
        let id = v.resolve("Alpha").expect("Alpha");
        let trash_rel = v.delete_note_to_trash(id, 1_700_000_000).expect("trash");
        assert_eq!(v.notes.len(), 0);

        let restored = v.restore_note(&trash_rel).expect("restore");
        assert_eq!(restored, PathBuf::from("/source-trash/Alpha.md"));
        assert_eq!(v.notes.len(), 1, "the reload reads the store, not a folder");
        assert_eq!(v.notes[0].source, "# Alpha\n\nSee [[Beta]].\n");
    }

    #[test]
    fn a_memory_vault_trash_budget_enumerates_and_prunes_oldest_first() {
        let store = Arc::new(MemoryStore::new("/mem-prune"));
        store.put_file("Live.md", b"# Live\n");
        // One file in each of 501 timestamp slots, one past the entry budget.
        for stamp in 0..501u64 {
            store.put_file(&format!(".muninn-trash/{stamp}/Old.md"), b"x");
        }
        let mut v = Vault::open(Arc::clone(&store) as Arc<dyn VaultStore>).expect("memory vault");
        assert_eq!(v.trash_size(), (501, 501));
        assert!(!v.dirs.iter().any(|dir| dir.contains("muninn-trash")));

        // Deleting runs the budget: 502 entries, so the two oldest slots go.
        let id = v.resolve("Live").expect("Live");
        let rel = v.delete_note_to_trash(id, 1_700_000_000).expect("trash");
        assert_eq!(
            v.trash_size(),
            (500, 506),
            "the new file replaces the two pruned ones"
        );
        assert!(!store.is_dir(Path::new("/mem-prune/.muninn-trash/0")));
        assert!(!store.is_dir(Path::new("/mem-prune/.muninn-trash/1")));
        assert!(store.is_dir(Path::new("/mem-prune/.muninn-trash/2")));
        assert!(store.is_file(&Path::new("/mem-prune").join(&rel)));
        assert_eq!(v.notes.len(), 0, "live notes are never pruned");
    }

    #[test]
    fn normalise_target_strips_interleaved_dot_slash_and_leading_slashes() {
        assert_eq!(normalise_target(""), "");
        assert_eq!(normalise_target("."), ".");
        assert_eq!(normalise_target("./"), "");
        assert_eq!(normalise_target("/"), "");
        assert_eq!(normalise_target("//a"), "a");
        assert_eq!(normalise_target("././a"), "a");
        assert_eq!(normalise_target("/./a"), "a");
        assert_eq!(normalise_target("/././a"), "a");
        assert_eq!(normalise_target("a/./b"), "a/./b");
        assert_eq!(normalise_target("  ./sub/Note.md#Head "), "sub/Note");
        assert_eq!(normalise_target("/./Sub/Note.MD#Head"), "Sub/Note");
        assert_eq!(normalise_target(r"\.\a.md"), "a");
        assert_eq!(normalise_target("folder/"), "folder");
    }

    #[test]
    fn vault_resolves_leading_slash_dot_slash_wikilink() {
        let store = Arc::new(MemoryStore::new("/mem-dotslash"));
        store.put_file("Home.md", b"# Home\n\nSee [[/./a]].\n");
        store.put_file("a.md", b"# A\n");
        let v = Vault::open(store as Arc<dyn VaultStore>).expect("memory vault");
        let home = v.resolve("Home").expect("Home");
        let a = v.resolve("/./a").expect("/./a resolves to a");
        assert_eq!(v.note(a).rel, "a.md");
        assert!(v.note(home).links.contains(&a));
        assert!(v.broken.is_empty());
    }
}
