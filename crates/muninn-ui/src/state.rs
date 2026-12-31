//! Application state: the open vault, note, editor, graph and camera.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::ffi::OsStr;
#[cfg(feature = "native")]
use std::ffi::OsString;
use std::fs;
use std::io;
#[cfg(feature = "native")]
use std::io::Write as _;
use std::path::{Path, PathBuf};
#[cfg(feature = "native")]
use std::process::{Command, Stdio};
use std::sync::Arc;
#[cfg(feature = "native")]
use std::sync::mpsc;
#[cfg(feature = "native")]
use std::time::Instant;
use std::time::{Duration, SystemTime};

// Native-only: `SystemBrowser`, used by the release banner's Release notes.
#[cfg(feature = "native")]
use muninn_sync::BrowserOpener as _;

use muninn_core::{
    CivilDate, CivilTime, Frontmatter, FrontmatterEditError, FrontmatterValue, HistoryStore,
    HistoryVersion, HtmlOptions, HtmlTheme, KanbanView, NoteSource, ScanJob, StateHome, TrashEntry,
    Vault, VaultStore, atomic_copy, jump_offset, remove_property,
    render_vault_note_html_with_options, set_property, unclosed_link, unclosed_tag,
};
use muninn_graph::{Camera as GraphCamera, Graph, WORLD, cards_fit};
use muninn_i18n::{
    Key as TextKey, LocaleTag, attachment_not_in_vault, cannot_import, cannot_open_without_note,
    could_not_add_note_template, could_not_create_folder, could_not_create_note,
    could_not_create_vault, could_not_delete_folder, could_not_delete_note, could_not_empty_trash,
    could_not_import_into, could_not_move_note, could_not_open_file, could_not_open_vault,
    could_not_persist_kanban_recovery, could_not_persist_recovery, could_not_read_note_state,
    could_not_read_recovery, could_not_read_vault, could_not_recreate_note,
    could_not_recreate_note_folder, could_not_reload_note, could_not_rename_folder,
    could_not_rename_note, could_not_restore, could_not_reveal_file, could_not_save,
    could_not_save_copy, import_partly_refused, import_refused, links_not_updated,
    moved_links_failed, note_not_in_vault, refused_already_exists, refused_not_a_file,
    refused_unsupported_type, refusing_unsafe_recovery_path, renamed_links_failed, scan_cancelled,
    t,
};
// Native-only: the desktop opener's failure wording.
#[cfg(feature = "native")]
use muninn_i18n::{not_a_file, path_gone};
use rune::{Drag, FileDialogOptions, Key, KeyEvent, Phase, TextEdit};

use crate::accent::AccentChoice;
use crate::camera::{Camera, CameraGlide};
use crate::lock_session::{LockRevs, NoteSessions, RevStatus, UnlockError};
use crate::mode::{Mode, Scope};
use crate::recovery::{RecoveryEntry, RecoverySlot, RecoveryStore, state_home};
#[cfg(feature = "native")]
use crate::self_update::{Downloader, SelfUpdateMessage, detect_verifiers, perform};
use crate::settings::{
    DEFAULT_DAILY_NOTES_FOLDER, DEFAULT_TEMPLATES_FOLDER, Density, GraphEffectIntensity,
    GraphEffects, LanguageChoice, PropertiesVisibility, ReduceMotion, Settings, ThemeMode,
    clamp_note_template, config_home, normalise_note_folder,
};
use crate::watch::{self, VaultSnapshot};

/// What a sidebar context menu acts on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MenuTarget {
    Note(usize),
    Folder(String),
    /// A board row (#43 rename), in the Board panel or the notes sidebar.
    Board(PathBuf, crate::BoardPlace),
    /// Kanban slice 4: a card (lane, index) and a lane on the Kanban page.
    Card(usize, usize),
    Lane(usize),
    /// Kanban slice 5: Delete lane's confirmation, and Move to list…'s lane
    /// picker for a card.
    DeleteLane(usize),
    MoveCard(usize, usize),
    /// Kanban slice 12: the lane picker for Restore on archive card `index`.
    ArchiveRestore(usize),
}

impl MenuTarget {
    fn note(id: usize) -> Self {
        Self::Note(id)
    }
    fn folder(folder: &str) -> Self {
        Self::Folder(folder.to_owned())
    }

    /// The lane this target sits in, for the view that draws its menu.
    pub(crate) fn lane(&self) -> Option<usize> {
        match self {
            Self::Card(lane, _)
            | Self::Lane(lane)
            | Self::DeleteLane(lane)
            | Self::MoveCard(lane, _) => Some(*lane),
            _ => None,
        }
    }
}

/// Slice 15: whether a menu item opens one of the Board's in-place fields (the
/// card editor, a date or time picker, the lane title field or Card limit).
/// The List and Table views draw the menus but not those fields, so the action
/// switches to the Board first.
fn opens_board_field(target: &MenuTarget, action: &str) -> bool {
    matches!(
        (target, action),
        (
            MenuTarget::Card(..),
            "edit" | "insert_before" | "insert_after" | "add_date" | "add_time",
        ) | (
            MenuTarget::Lane(..),
            "add_card" | "insert_lane_before" | "insert_lane_after" | "rename_lane" | "lane_limit",
        )
    )
}

/// Open right-click menu, anchored in window points.
#[derive(Clone, Debug)]
pub struct ContextMenu {
    pub target: MenuTarget,
    pub x: f32,
    pub y: f32,
}

/// Name being typed for a new note in `folder`.
#[derive(Clone, Debug)]
pub struct NamePrompt {
    pub folder: String,
}

/// Name being typed for an existing note's rename.
#[derive(Clone, Debug)]
pub struct RenamePrompt {
    pub id: usize,
}

/// Name being typed for a new folder under `parent`.
#[derive(Clone, Debug)]
pub struct FolderPrompt {
    pub parent: String,
}

/// New last segment being typed for an existing folder.
#[derive(Clone, Debug)]
pub struct FolderRename {
    pub folder: String,
}

/// Inline delete confirmation for a note or folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DeleteConfirm {
    Note(usize),
    Folder(String),
}

/// Per-note encryption (#134): which password the open prompt asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LockPromptKind {
    /// Seal the note's editor buffer under a new password.
    Lock,
    /// Open the locked note with its existing password.
    Unlock,
}

/// The lock/unlock password prompt.
///
/// The two fields are [`TextEdit::secure`] (masked, no undo or clipboard), and
/// the password is dropped with the prompt: [`State::submit_lock_prompt`]
/// hands it to `muninn_core::lock` / [`State::unlock_note`] and nothing keeps
/// a copy. Deliberately not `Clone`: duplicating the prompt would duplicate
/// the password buffers. `error` carries a catalog key, so the view words the
/// failure without turning a wrong password into a hint.
pub struct LockPrompt {
    /// The note being locked or unlocked.
    pub id: usize,
    pub kind: LockPromptKind,
    pub password: TextEdit,
    pub confirm: TextEdit,
    pub error: Option<TextKey>,
}

/// One row of the flat Properties editor modal.
pub struct PropertyEditRow {
    /// The editable key field (unused for a read-only row).
    pub key: TextEdit,
    /// The editable scalar value field (unused for a read-only row).
    pub value: TextEdit,
    /// The key as read from the note, or `None` for a newly added row.
    pub original_key: Option<String>,
    /// The parsed value as loaded, for change detection.
    pub original_value: String,
    /// An unsupported/nested YAML shape shown read-only and preserved.
    pub read_only: bool,
    /// Original YAML lines for a read-only row, as written.
    pub raw: String,
    /// Marked for removal on Save; kept in the list so Undo can restore it.
    pub remove: bool,
}

/// State for the accessible Properties editor modal.
///
/// The edit works on the current readable editor buffer, not a separate
/// parser document: Save splices all changed flat keys into that text with
/// the byte-preserving core helpers, then writes it through the guarded
/// atomic vault path in one step. Unsupported shapes stay untouched.
pub struct PropertiesEdit {
    /// The note the modal was opened for.
    pub id: usize,
    pub rows: Vec<PropertyEditRow>,
    pub error: Option<TextKey>,
    /// Keyed trigger that receives focus when the modal closes.
    pub return_key: Option<String>,
    pub return_editor_focus: bool,
    pub return_search_focus: bool,
}

/// A note file's on-disk identity: `(mtime, length)`.
pub type DiskState = (Option<SystemTime>, u64);

/// Wall-clock stopwatch for scan work. A browser build has no monotone clock
/// in std worth trusting and never shows the timing, so it measures nothing
/// rather than paying for a stub.
#[derive(Clone, Copy)]
struct ScanTimer {
    #[cfg(feature = "native")]
    started: Instant,
}

impl ScanTimer {
    fn now() -> Self {
        Self {
            #[cfg(feature = "native")]
            started: Instant::now(),
        }
    }

    fn elapsed_ms(self) -> f64 {
        #[cfg(feature = "native")]
        {
            self.started.elapsed().as_secs_f64() * 1_000.0
        }
        #[cfg(not(feature = "native"))]
        {
            0.0
        }
    }
}

/// Autosave backoff sentinel used while a conflict is pending. It is larger
/// than any runtime timestamp, so `poll` never treats it as a due save.
const CONFLICT_PAUSED: f64 = f64::MAX;

/// SAF-03: how often `poll` compares vault metadata with the last snapshot.
/// 1.5 s keeps external edits visible within roughly two seconds while the
/// ~2,000 raw `metadata` calls per tick stay imperceptible (~1–3 ms warm).
pub(crate) const WATCH_INTERVAL: f64 = 1.5;

/// SAF-05: trailing idle window before a dirty buffer is copied to the XDG
/// recovery file. Shorter than the 0.55 s autosave window so a crash during
/// that window still leaves the text recoverable.
const RECOVERY_DEBOUNCE: f64 = 0.2;

/// How long a view change rests before it is written to `settings.json`.
const SETTINGS_IDLE: f64 = 0.5;

/// SAF-05: a continuous typist never goes idle, so force a copy at least this
/// often. Combined with the idle debounce this bounds crash loss to about a
/// second of typing.
const RECOVERY_MAX_AGE: f64 = 1.0;

/// Why a guarded save refused to overwrite the open note.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConflictReason {
    /// Another writer changed the file after it was loaded or last saved.
    Modified,
    /// The file disappeared after it was loaded or last saved.
    Deleted,
}

/// A pending external change to the open note.
///
/// While this is present autosave is paused: the user must choose a
/// resolution, so the buffer is never silently replaced and the other
/// writer's file is never clobbered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConflictState {
    pub note_id: usize,
    /// The identity this editor last saw. `None` when it could not be
    /// captured (for example the file was already gone at load time).
    pub expected: Option<DiskState>,
    /// What the disk looked like when the save was refused.
    pub observed: Option<DiskState>,
    pub reason: ConflictReason,
}

impl ConflictState {
    #[must_use]
    pub fn message(&self) -> &'static str {
        match self.reason {
            ConflictReason::Modified => t(TextKey::ConflictExternalChange),
            ConflictReason::Deleted => t(TextKey::ConflictFileDeleted),
        }
    }
}

/// C-01: an unsaved buffer parked by path when the user navigates to another
/// note. It keeps everything needed to restore the draft, including its saved
/// baseline, guarded-write identity and pending conflict, even when the file
/// on disk changed while the note was out of the editor.
#[derive(Clone, Debug)]
struct ParkedDraft {
    text: String,
    saved: String,
    expected_disk: Option<DiskState>,
    conflict: Option<ConflictState>,
    dirty_at: Option<f64>,
    /// The note was a locked envelope when the draft was parked. Such a draft
    /// must never be written to RecoveryStore as plaintext.
    locked: bool,
    /// This draft has a banner row even though RecoveryStore has no sidecar
    /// for it (the save failed or the note was locked). The row is merged back
    /// after every recovery scan until the draft is restored or discarded.
    retained_recovery: bool,
}

/// H-03: one unlocked note's session plaintext plus the exact envelope source
/// it was opened from. Reinstalling across a reopen is only valid while the
/// note's new disk source still equals `envelope`; an external replacement
/// must invalidate both the overlay and the session.
struct UnlockedOverlay {
    rel: String,
    text: String,
    envelope: String,
}

/// The last note moved to the vault-local trash this session.
///
/// `trash_rel` is vault-relative (`.muninn-trash/<timestamp>/<original path>`)
/// so Undo still works after a reload. The toast expires on the next note
/// action; the file itself stays in the trash until restored.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrashUndo {
    /// Human label shown in the status bar (`Alpha` or `folder/Alpha`).
    pub label: String,
    pub trash_rel: String,
}

/// One per-note export format and the catalog keys its dialog and status use.
#[derive(Clone, Copy)]
struct NoteExportSpec {
    html: bool,
    extension: &'static str,
    dialog_title: TextKey,
    filter_label: TextKey,
    filter_extensions: &'static [&'static str],
    success_key: TextKey,
}

const EXPORT_MARKDOWN: NoteExportSpec = NoteExportSpec {
    html: false,
    extension: "md",
    dialog_title: TextKey::ExportDialogTitleMarkdown,
    filter_label: TextKey::ExportFilterMarkdown,
    filter_extensions: &["md"],
    success_key: TextKey::StatusNoteExportedMarkdown,
};

const EXPORT_HTML: NoteExportSpec = NoteExportSpec {
    html: true,
    extension: "html",
    dialog_title: TextKey::ExportDialogTitleHtml,
    filter_label: TextKey::ExportFilterHtml,
    filter_extensions: &["html"],
    success_key: TextKey::StatusNoteExportedHtml,
};

/// The bytes for one note export, refusing unknown or locked-closed notes so
/// an envelope can never leave as plaintext.
fn note_export_bytes(vault: &Vault, id: usize, spec: NoteExportSpec) -> Result<Vec<u8>, TextKey> {
    let Some(note) = vault.notes.get(id) else {
        return Err(TextKey::ErrorExportNoNote);
    };
    let locked = note.is_locked();
    let Some(source) = note.readable_source() else {
        return Err(if locked {
            TextKey::ErrorExportLocked
        } else {
            TextKey::ErrorExportNoNote
        });
    };
    if !spec.html {
        return Ok(source.as_bytes().to_vec());
    }
    render_vault_note_html_with_options(
        vault,
        id,
        HtmlOptions {
            frontmatter: true,
            theme: HtmlTheme::Auto,
        },
    )
    .map(String::into_bytes)
    .ok_or(if locked {
        TextKey::ErrorExportLocked
    } else {
        TextKey::ErrorExportNoNote
    })
}

/// Add the contextual per-note export actions for a readable selected note.
fn push_note_export_actions(
    actions: &mut Vec<PaletteAction>,
    selected_note: Option<&muninn_core::Note>,
) {
    if selected_note.is_some_and(|note| note.readable_source().is_some()) {
        actions.push(PaletteAction::ExportNoteMarkdown);
        actions.push(PaletteAction::ExportNoteHtml);
    }
}

/// Which coordinate space a [`BurnMark`] is measured in. See
/// [`BurnMark::space`].
///
/// The graph draws its burn inside the panned and zoomed world; a sidebar row
/// is drawn in window points and is not moved by the camera, so the same two
/// numbers mean very different places.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BurnSpace {
    /// Graph world points: the burn rides the camera with the node.
    Graph,
    /// Window points: the note row's own drawn rect.
    Row,
}

/// The footprint of a note deleted this session, kept briefly so the surface it
/// left can burn it out instead of it vanishing between two frames.
///
/// Recorded before [`State::confirm_delete`] reloads the vault and rebuilds the
/// graph (graph ids are positions in a scan and do not survive the reload): in
/// Graph mode from the layout that drew the node, otherwise from the sidebar
/// row that drew the note (#135). [`Self::space`] says which of the two the
/// rect is in; the graph burn is anchored in the world, the row burn in the
/// window.
#[derive(Clone, Debug, PartialEq)]
pub struct BurnMark {
    /// Vault-relative path of the deleted note, for logging and tests.
    pub rel: String,
    /// Label the surface drew, so the ghost reads as the note that left.
    pub label: String,
    /// Centre of the card or row at deletion, in [`Self::space`]'s points.
    pub pos: [f32; 2],
    /// Card or row size at deletion, so the burn covers its footprint.
    pub size: [f32; 2],
    /// Runtime clock (`State::now`) the deletion landed.
    pub started: f64,
    /// Which points [`Self::pos`] and [`Self::size`] are measured in.
    pub space: BurnSpace,
}

impl BurnMark {
    /// How long the burn stays on screen. Short on purpose: deletion feedback
    /// should not become a screen element of its own.
    pub const LIFE: f64 = 0.85;

    /// Progress through the burn, `0.0` at the deletion and `1.0` when it ends.
    #[must_use]
    pub fn progress(&self, now: f64) -> f32 {
        ((now - self.started) / Self::LIFE).clamp(0.0, 1.0) as f32
    }

    /// Whether the burn is still worth a frame at `now`.
    #[must_use]
    pub fn alive(&self, now: f64) -> bool {
        now - self.started < Self::LIFE
    }

    /// A burn over the sidebar row drawn at `rect` (`[x, y, w, h]` in window
    /// points), for a delete that happened outside the graph (#135).
    ///
    /// The row's rect is stored as its centre and size so the same ghost and
    /// fire helpers serve the graph card and the list row.
    pub(crate) fn over_row(rect: [f32; 4], rel: String, label: String, started: f64) -> Self {
        Self {
            rel,
            label,
            pos: [rect[0] + rect[2] / 2.0, rect[1] + rect[3] / 2.0],
            size: [rect[2], rect[3]],
            started,
            space: BurnSpace::Row,
        }
    }
}

/// M2 NAV-03: one point in the note-navigation history.
///
/// History is path-based, not id-based, so it survives a vault reload (ids are
/// positions in the scan and change when files appear or disappear).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistoryEntry {
    pub path: PathBuf,
    /// Caret byte offset when the note was left; restored on Back/Forward.
    pub caret: usize,
}

/// M2 EDT-01: the in-note find bar.
#[derive(Clone, Debug, Default)]
pub struct FindState {
    /// The query the matches were computed for (mirrors `field.text`).
    pub query: String,
    /// Byte offsets of each match start in `editor.text`, in document order.
    pub matches: Vec<usize>,
    /// Match end offsets, parallel to `matches` (needed to move the selection).
    end: Vec<usize>,
    /// Index of the current match in `matches`.
    pub index: usize,
    /// The bar's single-line field; focused while the bar is open.
    pub field: TextEdit,
    /// Editor text the matches were computed against.
    hay: String,
    /// Whether the query has been non-empty at least once. Clearing it then
    /// closes the bar (opening it empty must not close it immediately).
    had_query: bool,
}

/// M2 EDT-03: inline `[[` autocomplete, or the explicit insert-link picker.
#[derive(Clone, Debug)]
pub struct LinkComplete {
    /// Byte offset of the `[[` being completed; `None` for the Cmd+P picker.
    pub open: Option<usize>,
    /// Where the picker inserts on accept (the caret when it opened).
    pub at: usize,
    /// Text after `[[`, or the picker's typed filter.
    pub query: String,
    /// Candidate note ids, best first, capped at eight.
    pub items: Vec<usize>,
    pub index: usize,
    /// The `[[` is in the kanban card editor. Otherwise it is in the Write editor.
    pub card: bool,
}

/// Kanban slice 10: the card editor's `#` tag completion.
#[derive(Clone, Debug)]
pub struct TagComplete {
    /// Byte offset of the `#` being completed.
    pub open: usize,
    /// The caret when the list opened; the typed `#query` is what it replaces.
    pub at: usize,
    /// Text after `#`.
    pub query: String,
    /// Candidate tags as stored in the vault, best first, capped at eight.
    pub items: Vec<String>,
    pub index: usize,
    /// Where the list opened: the kanban card editor or the Write editor.
    /// The accept path inserts into that same field.
    pub card: bool,
}

/// How many recently opened notes the empty palette shows.
pub(crate) const PALETTE_RECENT_MAX: usize = 6;

/// Overlay types live in [`crate::overlay`]; this re-export keeps the
/// pre-extraction import paths stable for `lib.rs` `pub use` consumers.
use crate::overlay::{PaletteAction, PaletteItem, PaletteState};

/// M2 SAF-06: rename confirmation with the inbound-link choice.
#[derive(Clone, Debug)]
pub struct RenameConfirm {
    pub id: usize,
    pub name: String,
    /// Notes whose links currently resolve to this note.
    pub referrers: usize,
    /// Rewrite inbound wikilinks to the new stem (default on).
    pub rewrite: bool,
}

/// M2 SAF-06: move confirmation with the inbound-link choice.
#[derive(Clone, Debug)]
pub struct MoveConfirm {
    pub id: usize,
    pub folder: String,
    pub referrers: usize,
    pub rewrite: bool,
}

/// M2 SAF-06: folder rename confirmation with the inbound-link choice.
#[derive(Clone, Debug)]
pub struct FolderRenameConfirm {
    pub folder: String,
    pub name: String,
    /// Notes whose links currently resolve to a note under this folder.
    pub referrers: usize,
    /// Rewrite inbound wikilinks to the renamed stems (default on).
    pub rewrite: bool,
}

/// M2 NAV-03: how many history entries are kept. Deep enough for a session's
/// reading path, bounded so a long-running window cannot grow without limit.
pub(crate) const HISTORY_CAP: usize = 100;

/// DES-03: layout steps a reduced-motion poll frame spends on the quiet
/// settle, scaled by the graph's node count. A step's cost grows with the
/// nodes (measured p95 about 4.8 ms on the 2,000-note vault), so a fixed 12
/// steps would spend about 58 ms on one unpainted frame there. Small graphs
/// keep the old 12-step batch (the whole settle lands in about 21 frames at
/// 60 Hz); 200–1,000 notes take 3; over 1,000 take 1, so a frame stays near a
/// normal step's budget. The batch changes pacing, not the trajectory or bound.
fn quiet_batch(nodes: usize) -> usize {
    if nodes > 1000 {
        1
    } else if nodes > 200 {
        3
    } else {
        12
    }
}

/// Count prose words in Markdown source: skip YAML frontmatter, fenced code
/// blocks and URL targets, and ignore Markdown punctuation around words.
fn prose_word_count(text: &str) -> usize {
    let body_start = Frontmatter::parse(text).body_start();
    let body = text.get(body_start..).unwrap_or(text);
    let mut words = 0usize;
    let mut fence: Option<&str> = None;
    for raw_line in body.lines() {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        let trimmed = line.trim_start();
        if let Some(marker) = fence {
            if trimmed.starts_with(marker) {
                fence = None;
            }
            continue;
        }
        if trimmed.starts_with("```") {
            fence = Some("```");
            continue;
        }
        if trimmed.starts_with("~~~") {
            fence = Some("~~~");
            continue;
        }
        for raw in line.split_whitespace() {
            if let Some(at) = raw.find("](") {
                let label = raw[..at]
                    .trim_matches(|c: char| !(c.is_alphanumeric() || c == '_' || c == '-'));
                if label.chars().any(char::is_alphanumeric) {
                    words += 1;
                }
                continue;
            }
            if raw.contains("://") || raw.starts_with("www.") || raw.starts_with("mailto:") {
                continue;
            }
            let word = raw.trim_matches(|c: char| {
                !(c.is_alphanumeric() || c == '_' || c == '-' || c == '’' || c == '\'')
            });
            if word.chars().any(char::is_alphanumeric) {
                words += 1;
            }
        }
    }
    words
}

/// M2 EDT-02: how many notes keep their editor state (text, caret and Rune's
/// undo stack). Rune bounds one note's history at 128 steps or 1 MiB, so this
/// caps the aggregate snapshot cache at about 24 MiB worst case while covering
/// a normal session's visits.
const NOTE_EDITOR_CAP: usize = 24;

/// Up to this many note files a scan is synchronous: a progress bar for a
/// sub-frame load would flash for no reason. Larger vaults read their bodies in
/// bounded chunks from [`crate::poll`], one frame at a time.
pub(crate) const SCAN_SYNC_LIMIT: usize = 100;

/// Note bodies read per granule inside one poll tick's [`SCAN_BUDGET`]. The
/// budget, not this count, bounds a frame: 50 notes read in 0.25–0.5 ms warm
/// (about 6 ms page-cache-cold), so a tick reads several granules before it
/// yields.
pub(crate) const SCAN_CHUNK: usize = 50;

/// Wall-clock budget for reading note bodies in one poll tick while a large
/// vault's startup scan runs. Measured warm reads cost 0.25–0.5 ms per
/// 50-note granule (about 6 ms page-cache-cold), so a count-only chunk either
/// stalls a cold frame or takes hundreds of frames on a big vault: at 10,000
/// notes, 50 per tick meant 200 polls. Reading to a deadline cut that to seven
/// polls and startup wall time from about 4.9 s to about 1.0 s, while a frame
/// still spends at most this budget plus one granule reading.
pub(crate) const SCAN_BUDGET: Duration = Duration::from_millis(8);

/// File types drag-and-drop imports: Markdown becomes a note, document and
/// office formats convert into one, and images stay attachments. Only `.md`
/// files and converted documents reach the sidebar/index; the vault scan
/// deliberately ignores every other extension.
///
/// A PDF is a document now (#189): it converts to a note, not an opaque
/// attachment. Images keep the attachment-only path.
pub const IMPORT_EXTENSIONS: &[&str] = &[
    "md", "png", "jpg", "jpeg", "gif", "webp", // notes and attachments
    "doc", "docm", "docx", "odt", "ods", "odp", // word processing and sheets
    "pdf", "ppt", "pptm", "pptx", "rtf", "epub", "xls", "xlsb", "xlsm", "xlsx", "csv",
];

/// Which system handler a path should reach.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileAction {
    /// Hand the file to its default application.
    Open,
    /// Open the containing folder in the file manager.
    Reveal,
}

/// What one [`State::import_files`] call did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ImportReport {
    /// Destination paths written into the vault, in input order.
    pub imported: Vec<PathBuf>,
    /// How many of [`ImportReport::imported`] are Markdown notes.
    pub notes: usize,
    /// Documents queued for conversion on the worker. They are written into
    /// the vault once the conversion lands.
    pub queued: usize,
    /// Why individual files were refused (`name: reason`), never overwritten.
    pub refused: Vec<String>,
}

impl ImportReport {
    /// This call changed what the user will see: files were written, or a
    /// document started converting into a note.
    #[must_use]
    pub fn changed(&self) -> bool {
        !self.imported.is_empty() || self.queued > 0
    }
}

/// X-01: the Rune revision pinned in the workspace `Cargo.toml`. Logged at
/// startup and shown in diagnostics; update it with the pin together.
pub(crate) const RUNE_REV: &str = "f3e914e";

/// The app-private vault layout a phone host installs (#469).
///
/// Android has no user-visible folder to type or pick, so the host owns the
/// layout: one seeded default vault and a parent folder for the named vaults
/// the person adds. The shared UI reads the layout to draw Settings › Vaults
/// and refuses any path outside it, which keeps a settings file from opening an
/// arbitrary OS folder on the phone. Desktop and web never install one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppPrivateVaults {
    /// The vault seeded on first run (`files/Muninn`).
    default_root: PathBuf,
    /// The folder whose direct children are the named vaults
    /// (`files/vaults`). It is created only when the first named vault is.
    parent: PathBuf,
}

impl AppPrivateVaults {
    #[must_use]
    pub fn new(default_root: PathBuf, parent: PathBuf) -> Self {
        Self {
            default_root,
            parent,
        }
    }

    #[must_use]
    pub fn default_root(&self) -> &Path {
        &self.default_root
    }

    #[must_use]
    pub fn parent(&self) -> &Path {
        &self.parent
    }

    /// Is `path` the default vault or a direct child of the named parent?
    ///
    /// Lexical on purpose: every path the UI hands back came from this layout,
    /// and a lexical check keeps a deleted folder from being accepted just
    /// because it cannot be canonicalised.
    #[must_use]
    pub fn owns(&self, path: &Path) -> bool {
        path == self.default_root
            || path.parent().is_some_and(|parent| parent == self.parent) && path != self.parent
    }
}

/// One vault in the app-private layout, for Settings › Vaults.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppPrivateVault {
    /// The folder name; `None` for the seeded default vault, whose label is
    /// catalogued copy rather than a name the person chose.
    pub name: Option<String>,
    pub path: PathBuf,
}

impl AppPrivateVault {
    #[must_use]
    pub fn is_default(&self) -> bool {
        self.name.is_none()
    }
}

/// The open local version history modal for one note.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistoryBrowser {
    /// Vault-relative note path the listed versions belong to.
    pub rel: String,
    /// Snapshots of `rel`, newest first (the order `HistoryStore::list` uses).
    pub versions: Vec<HistoryVersion>,
    /// Highlighted row, clamped to the list. Zero when the list is empty.
    pub selected: usize,
}

/// The per-vault local history backend. The home keeps the browser's
/// `now_secs` clock (the desktop uses the trait default), and the store is
/// rebuilt on every vault switch, store install and import install so records
/// from two vaults never mix.
struct HistoryBackend {
    home: Arc<dyn StateHome>,
    store: HistoryStore,
}

/// Build the native or registered state home for this vault and open its
/// history store. A browser with no registered state home returns `None`, and
/// every history call is then a quiet no-op.
fn build_history_backend(state_home: &Path, vault_root: &Path) -> Option<HistoryBackend> {
    #[cfg(feature = "native")]
    let home: Option<Arc<dyn StateHome>> = Some(Arc::new(
        crate::history_home::NativeStateHome::new(state_home),
    ));
    #[cfg(not(feature = "native"))]
    let home: Option<Arc<dyn StateHome>> = {
        let _ = state_home;
        crate::state_home::registered()
    };
    history_backend_from_home(home, vault_root)
}

fn history_backend_from_home(
    home: Option<Arc<dyn StateHome>>,
    vault_root: &Path,
) -> Option<HistoryBackend> {
    let home = home?;
    let vault_id = crate::recovery::vault_id(vault_root);
    let store = HistoryStore::new(Arc::clone(&home), &vault_id).ok()?;
    Some(HistoryBackend { home, store })
}

pub struct State {
    pub vault: Vault,
    pub selected: Option<usize>,
    pub selected_path: Option<PathBuf>,
    pub editor: TextEdit,
    /// M2 EDT-02: per-note editor state keyed by vault path. Cloning a
    /// [`TextEdit`] shares Rune's immutable history (`TextEdit: Clone` keeps
    /// one history until the next edit), so restoring the clone brings back
    /// undo/redo as well as text and caret.
    note_editors: HashMap<PathBuf, TextEdit>,
    /// Least-recently-used order for [`State::note_editors`].
    note_editors_order: Vec<PathBuf>,
    /// C-01: dirty or conflicted buffers parked by path when navigation moved
    /// to another note. They are restored on return and cleared with the note
    /// or session that owned them.
    parked_drafts: HashMap<PathBuf, ParkedDraft>,
    /// The text last read from or written to disk.
    pub saved: String,
    pub search: TextEdit,
    /// #294: the tag (without `#`) filtering the sidebar's note list. One
    /// active filter, like the board's tag filter; a typed search wins when
    /// the field is not empty.
    pub note_tag_filter: Option<String>,
    /// M2 NAV-01: highlighted row in the search results, an index into
    /// [`State::search_results`]. `None` means Enter opens the first result.
    pub search_selected: Option<usize>,
    /// The query `search_selected` belongs to; a change clears the selection.
    search_query: String,
    /// M2 EDT-01: open in-note find bar, if any.
    pub find: Option<FindState>,
    /// M2 EDT-03: open wikilink completion or insert-link picker.
    pub complete: Option<LinkComplete>,
    /// Inline completion dismissed with Escape at `(open offset, caret)`; it
    /// stays closed until either moves.
    pub(crate) complete_dismissed: Option<(usize, usize)>,
    /// Kanban slice 10: the card editor's open `#` tag completion.
    pub tag_complete: Option<TagComplete>,
    /// A tag completion dismissed with Escape at `(open offset, caret)`.
    pub(crate) tag_complete_dismissed: Option<(usize, usize)>,
    /// M2 NAV-02: the broken-links dashboard is open.
    pub broken_panel: bool,
    /// M2 EDT-04: heading a Read-mode open should scroll to on the next frame.
    pub pending_heading: Option<String>,
    /// M2 EDT-04: a heading link whose heading is absent scrolls Read mode to
    /// the top instead of doing nothing.
    pub pending_top: bool,
    /// M2 SAF-06: rename waiting on the link-impact choice.
    pub rename_confirm: Option<RenameConfirm>,
    /// M2 SAF-06: move waiting on the link-impact choice.
    pub move_confirm: Option<MoveConfirm>,
    /// M2 SAF-06: folder rename waiting on the link-impact choice.
    pub folder_rename_confirm: Option<FolderRenameConfirm>,
    /// M2 NAV-03: note-navigation history. Tabs were considered for M2 and
    /// deliberately rejected: one editor plus Back/Forward covers the
    /// "return to what I was reading" case without a tab-strip state model,
    /// per-tab dirty buffers, or a second focus owner.
    pub history: Vec<HistoryEntry>,
    /// Index of the current note in [`State::history`].
    pub history_index: usize,
    pub mode: Mode,
    pub last_note_mode: Mode,
    /// #282: a mode switch unmounted a focused text field. The next poll
    /// releases Rune's focus before the rescue can move it to a sidebar
    /// control; see `mode::State::set_mode`.
    pub(crate) mode_blur_pending: bool,
    /// Board mode: the vault's boards as last read from disk
    /// ([`State::refresh_boards`]), and the one picked in the list.
    pub boards: Vec<crate::BoardSummary>,
    pub board_selected: Option<PathBuf>,
    /// Board slice 3: the board on the canvas and its camera.
    pub board_open: Option<crate::board_view::OpenBoard>,
    /// Views of boards opened earlier this session, by path.
    pub board_views: HashMap<PathBuf, crate::BoardView>,
    /// Issue #188: the header's board picker. `Some(row)` while its list is
    /// open, highlighting that row (`0` is the first board; `boards.len()` is
    /// the New board footer); `None` when closed. Never written to settings.
    pub board_picker: Option<usize>,
    /// The last session's board, applied on the first board refresh.
    pub board_restore: Option<crate::BoardSession>,
    /// Kanban slice 2: the kanban note Kanban mode falls back to when the
    /// selected note is not one (vault-relative, saved in settings), and the
    /// one on the page, read when the mode, selection or vault changes.
    pub kanban_rel: Option<String>,
    pub kanban: Option<crate::ShownKanban>,
    /// Kanban slice 4: where the card editor is open, and its field.
    pub kanban_card: Option<crate::CardSlot>,
    pub kanban_card_field: TextEdit,
    /// Kanban slice 5: where the lane field is open, and its field.
    pub kanban_lane_edit: Option<crate::LaneSlot>,
    pub kanban_lane_field: TextEdit,
    /// Kanban slice 9: the date/time picker under a card or the card editor,
    /// and the two time fields it edits.
    pub kanban_picker: Option<crate::KanbanPicker>,
    /// Slice 9: the card editor's text, trigger start and whether an accept
    /// set it. An accepted marker survives the token and suppresses the undo;
    /// an Escape marker is cleared by the next edit.
    pub kanban_picker_dismissed: Option<(String, usize, bool)>,
    pub kanban_hour_field: TextEdit,
    pub kanban_minute_field: TextEdit,
    /// Kanban slice 5: the card (lane, index) the arrow keys act on.
    pub kanban_selected: Option<(usize, usize)>,
    /// Kanban slice 12: the Archive page is open instead of the lanes.
    pub kanban_archive_open: bool,
    /// Kanban slice 13: board Find, and the board's ephemeral filter.
    pub kanban_find: Option<crate::kanban_search::KanbanFindState>,
    pub kanban_filter: crate::kanban_search::KanbanFilter,
    /// The card selected before the filter first hid it, so clearing the
    /// filter can put the selection back (clamped to a card that still
    /// exists). `None` when no filter has hidden a selection.
    pub kanban_filter_saved: Option<(usize, usize)>,
    /// Kanban slice 14: the Board settings panel, and its text fields (one per
    /// text key, in both the app tab and the board panel).
    pub kanban_settings_open: bool,
    pub(crate) kanban_app_text: std::collections::BTreeMap<&'static str, TextEdit>,
    pub(crate) kanban_board_text: std::collections::BTreeMap<&'static str, TextEdit>,
    /// The new key typed in the `linked-page-metadata` list editor (app and
    /// board contexts keep one each).
    pub(crate) kanban_app_new_metadata: TextEdit,
    pub(crate) kanban_board_new_metadata: TextEdit,
    /// Kanban slice 15: the view the header switcher picked for the shown
    /// board. `None` follows the file's `kanban-plugin` value; it is never
    /// saved in settings and never written to the file.
    pub kanban_view: Option<muninn_core::KanbanView>,
    /// Kanban slice 6: the card or lane pressed and held (cleared whenever
    /// the board changes), and where lanes and cards were laid out (the drop
    /// spot is measured against them).
    pub(crate) kanban_drag: Option<crate::kanban_drag::KanbanDrag>,
    pub(crate) kanban_rects: crate::kanban_drag::KanbanRects,
    /// Kanban slice 7: the shown kanban's edits waiting to rest before
    /// autosave writes them (keyed by its change count) …
    pub(crate) kanban_autosave_wait: Option<crate::doc_sync::Rest<u64>>,
    /// … and before its recovery copy is written (keyed by that count and
    /// the open field's typed text).
    pub(crate) kanban_recovery_wait: Option<crate::doc_sync::Rest<(u64, Option<String>)>>,
    /// When the kanban watcher last looked at the shown kanban's file.
    pub(crate) last_kanban_watch: f64,
    /// Board slice 4: the picked drawing tool (`None`: a drag selects or moves, slice 5).
    pub board_tool: Option<crate::BoardTool>,
    /// The hand tool (`H`): a drag on the canvas pans instead of selecting.
    pub board_hand: bool,
    /// Issue #69: the palette's stroke colour, used by the next element drawn
    /// and written to a selection. Excalidraw's string (`#rrggbb`).
    pub board_stroke: &'static str,
    /// Issue #69: the palette's fill colour; `transparent` for no fill.
    pub board_fill: &'static str,
    /// Issue #69: whether the palette panel is open beside the toolbar.
    pub board_palette: bool,
    /// Ids, seeds and nonces for drawn elements.
    pub board_ids: muninn_core::IdSource,
    /// Slice 6: the text element whose in-canvas editor is open.
    pub board_text: Option<crate::board_text::BoardTextTarget>,
    /// Slice 6: the in-canvas text editor's field.
    pub board_text_field: TextEdit,
    /// Slice 6: the click that closed a text editor; its drag is ignored.
    pub board_text_swallow: bool,
    /// Slice 8 (#73): the note-link prompt, and its field.
    pub board_note_link: Option<crate::BoardNoteLink>,
    pub board_note_link_field: TextEdit,
    /// #40 review M1: the uncommitted editor text in the last recovery copy.
    pub(crate) board_recovered_text: Option<String>,
    /// Slice 7: the board recovery copy waits for the drawing (and any text
    /// being typed) to rest: `((generation, typed text), first change, last
    /// change)` of what is not copied yet.
    pub(crate) board_recovery_wait: Option<crate::doc_sync::Rest<(u64, Option<String>)>>,
    /// Slice 7: a view change (held arrow pan, zoom, a stroke) is written to
    /// `settings.json` once things rest, not once per event. When it was
    /// last asked for.
    pub(crate) settings_due: Option<f64>,
    /// Slice 7 autosave: `(generation, first change, last change)` of the
    /// open board's drawing not saved yet.
    pub(crate) board_autosave_wait: Option<crate::doc_sync::Rest<u64>>,
    /// Slice 7 board watcher: each listed board's file metadata at the last
    /// look, and when that was.
    pub(crate) board_stats: std::collections::BTreeMap<PathBuf, Option<crate::watch::FileState>>,
    pub(crate) last_board_watch: f64,
    /// Slice 7: the vault's boards for the sidebar's Boards section, listed
    /// (file names only, nothing parsed) whenever the vault is (re)scanned.
    pub sidebar_boards: Vec<muninn_core::BoardFile>,
    pub scope: Scope,
    pub graph: Graph,
    pub cam: Camera,
    /// An in-flight camera glide. Kept in `State` (not an `El`) so `poll` can step it
    /// and a headless test can watch it move; `None` in reduced motion.
    pub(crate) camera_glide: Option<CameraGlide>,
    /// A scope switch follows the settling layout by retargeting its glide.
    /// Entering the graph and Reset still fit at once (snapshot-stable first frame).
    pub(crate) smooth_fit: bool,
    /// Keyboard focus in the graph, deliberately separate from `selected`:
    /// arrows move the focus ring, Enter opens the focused note.
    pub graph_focus: Option<usize>,
    /// #294: the tag whose node the pointer is over, shown in the graph info
    /// card instead of a note's link count. Tag nodes take no keyboard focus.
    pub graph_tag_hover: Option<String>,
    /// #541: the graph node index (note or tag) currently under the pointer,
    /// previewing its neighbourhood before a click.
    pub graph_hover: Option<usize>,
    /// Search-to-node field in the graph controls.
    pub graph_query: TextEdit,
    /// Isolate mode: non-neighbours stay as faint dots.
    pub graph_isolate: bool,
    /// #303: the derived drawn set, or the settled layout under it, still owes
    /// a card pack; `poll` applies it once the layout is cool and still.
    graph_cards_dirty: bool,
    /// The graph canvas's measured size, in points.
    pub canvas: [f32; 2],
    /// The graph canvas and chrome rects as last drawn, in window points;
    /// fitted framing keeps nodes inside the area those overlays leave free.
    pub(crate) graph_canvas_rect: rune::Live<[f32; 4]>,
    pub(crate) graph_controls_rect: rune::Live<[f32; 4]>,
    pub(crate) graph_search_rect: rune::Live<[f32; 4]>,
    pub(crate) graph_stats_rect: rune::Live<[f32; 4]>,
    /// The chrome insets the last fit used, so poll refits when overlays change.
    pub(crate) graph_fit_inset_applied: [f32; 4],
    /// The window's content size in points. `view` writes these from
    /// `Cx::window_size()` before building, so the compact breakpoint is
    /// correct on the first frame; a `Cell` keeps builders reading `&State`.
    pub window_width: std::cell::Cell<f32>,
    pub window_height: std::cell::Cell<f32>,
    /// The system text-size preference Rune reports, clamped for layout. Read
    /// once per frame at the root and applied to the type scale.
    pub system_text_scale: std::cell::Cell<f32>,
    /// The OS locale Rune reported (`Cx::locale`/`system_languages`), probed
    /// once and cached so a `System` language choice follows it.
    pub(crate) detected_locale: std::cell::Cell<Option<muninn_i18n::LocaleTag>>,
    pub(crate) locale_probed: std::cell::Cell<bool>,
    /// The resolved Omarchy/OpenCode [`Kit`], cached for the frame inputs it
    /// depends on so repeated frames do not re-read and re-parse the palette.
    pub(crate) kit_cache: std::cell::RefCell<Option<(u64, rune_kit::Kit)>>,
    /// Phone-only: the links bottom sheet is open.
    pub links_sheet: bool,
    /// The sidebar grouping for one vault revision and filter, so a frame that
    /// changes neither reuses it instead of walking every folder again.
    #[allow(clippy::type_complexity)]
    pub(crate) sidebar_group_cache:
        std::cell::RefCell<Option<(u64, usize, u64, Option<String>, Vec<(String, Vec<usize>)>)>>,
    pub needs_fit: bool,
    /// Keep the settling layout centred and in view until the camera is touched.
    pub auto_fit: bool,
    pub pan_at_press: [f32; 2],
    pub dragging: Option<(usize, [f32; 2])>,
    /// Which palette source the window follows (see [`ThemeMode`]).
    pub theme: ThemeMode,
    /// User-picked accent, mirrored from settings the way `theme` is. The kit
    /// handed to `view` already carries it (`omarchy::resolve_kit` applies it),
    /// so the UI reads this only to show the selected swatch.
    pub accent: AccentChoice,
    /// Omarchy palette file watched for live theme switches.
    pub omarchy_path: PathBuf,
    /// Content hash of the palette file at the last check (0 when missing).
    pub omarchy_rev: u64,
    /// Last seen palette metadata: the cheap trigger so `poll` only re-reads
    /// and re-hashes the file when it actually changed.
    pub omarchy_mtime: Option<SystemTime>,
    pub omarchy_len: u64,
    /// Skip the palette file entirely (tests, and `MUNINN_OMARCHY_COLORS=""`).
    pub omarchy_disabled: bool,
    /// Whether the last resolved kit came from a usable Omarchy palette. Kept
    /// so `is_following` does not re-read the file on every frame.
    pub(crate) omarchy_live: std::cell::Cell<bool>,
    /// Whether [`State::omarchy_live`] has been written by a kit resolve yet.
    pub(crate) omarchy_live_known: std::cell::Cell<bool>,
    /// Scroll the sidebar to this note on the next frame.
    pub reveal: Option<usize>,
    pub error: Option<String>,
    /// A successful but non-note-changing action worth one status line, such as
    /// importing images (which the sidebar cannot show). Cleared by the next
    /// import; errors still outrank it in the status bar.
    pub notice: Option<String>,
    /// Set by the desktop app when the vendored winit X11 backend falls back
    /// because `libxkbcommon-x11` could not be loaded. The status-bar notice
    /// is driven from this flag, not from `/proc/self/maps`.
    pub xkb_x11_keyboard_unavailable: bool,
    /// True once the XKB fallback notice has actually been shown. Not set
    /// when another notice is already visible, so a later poll can still
    /// surface the real fallback.
    pub xkb_fallback_notice_shown: bool,
    /// When true, http(s)/mailto links open through [`muninn_core::open_host_url`]
    /// so AppImage-bundled libraries are not inherited by the browser. The
    /// desktop app turns this on on Linux only; macOS and Windows keep Rune's
    /// opener. Headless tests leave it off and keep using `Tx::open_url` so
    /// `take_url_requests` still works.
    pub open_external_urls_via_host: bool,
    /// Identity `(mtime, length)` this editor expects on disk for the open
    /// note. Captured on load and after every successful save.
    pub expected_disk: Option<DiskState>,
    /// Pending external change; autosave pauses until the user resolves it.
    pub conflict: Option<ConflictState>,
    pub last_save: Option<f64>,
    pub dirty_at: Option<f64>,
    pub now: f64,
    /// Collapsed sidebar folders (vault-relative, `""` for the root).
    pub collapsed: HashSet<String>,
    /// #561: whether the Read properties section is collapsed. Session-only,
    /// like Focus mode; the note on disk is never touched.
    pub properties_collapsed: bool,
    /// Open right-click menu, if any.
    pub menu: Option<ContextMenu>,
    /// Board slice 8: whether the notes sidebar shows outside Board (the
    /// user's own choice; on at launch) and on Board (off at launch, so the
    /// canvas gets the room; reopening it there holds for the session).
    pub sidebar_open: bool,
    pub sidebar_open_board: bool,
    /// Phone-only: the notes sidebar is a drawer, not a permanent column.
    pub phone_drawer: bool,
    /// #112: Focus mode is on. Session-only (never written to settings): the
    /// chrome hides, Write dims every paragraph but the caret's, and the caret's
    /// line stays centred. Read shows it too; Graph, Board and Kanban never do.
    pub focus_mode: bool,
    /// Set when Focus changes so this frame's poll does not snap the chrome
    /// transitions the key just started (Rune merges poll tx after on_key).
    pub focus_animating: bool,
    /// The caret position [`State::focus_centre_tick`] last centred, so one
    /// request is made per move and a wheel scroll is left alone.
    pub(crate) focus_caret_seen: Option<usize>,
    /// Inline name field for a note being created. Empty/cancel creates nothing.
    pub new_note_prompt: Option<NamePrompt>,
    pub new_note_field: TextEdit,
    /// Vault-relative template note chosen for the pending `new_note_prompt`,
    /// if it was opened from the template picker rather than the plain New note.
    pub(crate) new_note_template: Option<String>,
    /// Inline rename field for a note.
    pub rename_prompt: Option<RenamePrompt>,
    pub rename_field: TextEdit,
    /// Per-note encryption (#134): the open lock/unlock password prompt.
    pub lock_prompt: Option<LockPrompt>,
    /// The open flat Properties editor modal, if any.
    pub(crate) properties_edit: Option<PropertiesEdit>,
    /// #561: whether the Read links rail's Outline section is collapsed.
    pub outline_collapsed: bool,
    /// #43: a board being renamed, and its inline name field.
    pub board_rename: Option<crate::BoardRename>,
    pub board_rename_field: TextEdit,
    /// Inline name field for a folder being created.
    pub new_folder_prompt: Option<FolderPrompt>,
    pub new_folder_field: TextEdit,
    /// Inline rename field for a folder.
    pub rename_folder_prompt: Option<FolderRename>,
    pub rename_folder_field: TextEdit,
    /// Inline delete confirmation.
    pub delete_confirm: Option<DeleteConfirm>,
    /// Note being moved: the sidebar shows folder targets under its row.
    pub move_picker: Option<usize>,
    /// Why the vault could not be scanned at startup, if it could not. The
    /// view shows this instead of "No notes yet" and offers Retry.
    pub startup_error: Option<String>,
    /// Last note moved to the trash, offered as Undo in the status bar.
    pub trash_undo: Option<TrashUndo>,
    /// The note deleted last, kept for [`BurnMark::LIFE`] so the surface it left
    /// can burn it out: its graph node in Graph mode, its sidebar row elsewhere.
    /// `None` until the first deletion and after it ends.
    pub burn: Option<BurnMark>,
    /// #135: where each sidebar note row last drew, in window points, written
    /// by the row itself (`El::drawn_rect_into`) and read when a delete needs
    /// the row's rect to burn. Keyed by note id, which is a scan position: an
    /// entry only matters for the frame before its note is deleted.
    pub(crate) note_row_rects: std::cell::RefCell<HashMap<usize, rune::Live<[f32; 4]>>>,
    /// #293: the note row held in a sidebar drag, and the folder header under
    /// the pointer. Only the drag module writes it; the view reads it to
    /// highlight the header that would receive the drop.
    pub(crate) sidebar_drag: Option<crate::sidebar_drag::SidebarDrag>,
    /// #293: each folder header's drawn rect, bound by the header itself with
    /// `El::drawn_rect_into`, so a drag can hit-test without new geometry.
    pub(crate) folder_header_rects: std::cell::RefCell<HashMap<String, rune::Live<[f32; 4]>>>,
    /// #293: the headers drawn in the current view. A folder the search filter
    /// hid keeps its rect, but must not become a drop target through it.
    pub(crate) drawn_folder_headers: std::cell::RefCell<HashSet<String>>,
    /// #135: the notes list viewport (`note-scroll`) as drawn last, so a row
    /// scrolled out of it does not pin its burn over the rest of the window.
    pub(crate) note_list_rect: rune::Live<[f32; 4]>,
    /// Theme accent in linear RGB, published by `view` for the FX compositor
    /// (which runs outside the view's borrow of `State`).
    pub fx_accent: std::cell::Cell<[f32; 3]>,
    /// Theme muted text in linear RGB, for the calmer cold edges and
    /// neighbour borders.
    pub fx_muted: std::cell::Cell<[f32; 3]>,
    /// Version history for this vault (state directory, never the vault).
    /// `None` when a browser has no registered state home; history calls then
    /// stay a no-op instead of panicking.
    history_backend: Option<HistoryBackend>,
    /// Locked notes whose pre-lock plaintext history could not be removed;
    /// the palette offers a retry until cleanup succeeds.
    pub(crate) pending_history_cleanup: BTreeSet<String>,
    /// SAF-05 recovery files for this vault (XDG state, never the vault).
    pub(crate) recovery: RecoveryStore,
    /// Per-note encryption (#133): the notes unlocked in this window, each with
    /// its derived key. Never the password, never serialized.
    pub(crate) lock_sessions: NoteSessions,
    /// Per-note encryption (#133): the newest envelope revision seen per note,
    /// in the XDG state directory, so a rollback is caught after a restart too.
    pub(crate) lock_revs: LockRevs,
    /// Dirty buffers found at startup; the banner lists and restores these.
    pub recovered: Vec<RecoveryEntry>,
    /// Trailing-debounce clock for the next recovery write.
    recovery_at: Option<f64>,
    /// When the current dirty spell was first seen or last copied, so a
    /// continuous typist still gets a fresh copy at least every second.
    recovery_written_at: Option<f64>,
    /// Text the debounce timer is currently counting down for.
    recovery_pending_text: Option<String>,
    /// `rel` and text of the newest persisted recovery copy, so unchanged
    /// buffers are not rewritten every tick.
    recovery_rel: Option<String>,
    recovery_text: Option<String>,
    /// SAF-03 baseline: metadata picture of the vault at the last check.
    pub(crate) watched: Option<VaultSnapshot>,
    last_watch: f64,
    /// XDG state root, kept so a vault switch can re-key crash recovery.
    pub(crate) state_home: PathBuf,
    /// XDG config root; `None` in tests means settings are never read or written.
    settings_home: Option<PathBuf>,
    /// Loaded preferences. Fields mirrored by `State` are refreshed on every
    /// save, so this stays the source for values the UI does not own (recent
    /// vaults, autosave delay).
    pub(crate) settings: Settings,
    /// Cost of the scan work at startup, shown in the status bar. The fast
    /// path is synchronous; a large vault is scanned in chunks (see
    /// [`State::scan`]) and this accumulates only the measured walk, read and
    /// reindex time, never the app boot and frame pacing between chunks.
    load_ms: f64,
    /// Chunked startup scan still reading note bodies. While this is `Some`,
    /// `vault` is an empty placeholder — a partial index is never exposed.
    scan: Option<ScanJob>,
    /// Scan work accumulated so far on the chunked path: the walk, every read
    /// and the final reindex. [`State::load_ms`] takes this when the last chunk
    /// lands, so a slow first frame is not reported as scanning.
    scan_work_ms: f64,
    /// Per-poll read budget for the chunked scan. Production always runs with
    /// [`SCAN_BUDGET`]; only [`State::set_scan_budget`] changes it, for tests
    /// that need a loading-page state to outlive one frame.
    scan_budget: Duration,
    /// Wall-clock start of the chunked scan, logged as `wall_ms` beside the
    /// work-based `load_ms`.
    scan_started: Option<ScanTimer>,
    /// Note to reopen when the chunked scan completes (session restore).
    restore_after_scan: Option<String>,
    /// Invisible, focused key catcher for the loading screen: a focused text
    /// field sees Escape before the window shortcut table, so the progress view
    /// can cancel without owning `keys.rs`.
    pub(crate) scan_field: TextEdit,
    /// The vault folder did not exist before startup and is still empty.
    pub welcome: bool,
    /// DES-01: in-window keyboard-shortcuts overlay.
    pub help: bool,
    /// v0.5: the in-window Settings page. It replaces the main column like
    /// Help while the sidebar stays, and is a dismissible layer for Escape.
    pub settings_open: bool,
    /// #439: the read-only Vault index page. It replaces the main column like
    /// Settings and Help, and its rows are cached so a frame never walks the
    /// vault. Rebuilt while open on vault changes; empty and free while closed.
    pub vault_index_open: bool,
    pub vault_index_rows: Vec<crate::vault_index::VaultIndexRow>,
    /// Trash browser modal is open.
    pub trash_open: bool,
    /// Cached trash entries shown in the Trash modal, newest deletion first.
    pub trash_entries: Vec<TrashEntry>,
    /// Focus targets remembered when the Trash modal opened, restored on close.
    trash_return_editor: bool,
    trash_return_search: bool,
    /// Version history browser modal, when open.
    pub history_browser: Option<HistoryBrowser>,
    /// Focus targets remembered when the version history modal opened.
    history_return_editor: bool,
    history_return_search: bool,
    /// The Settings page's selected tab. Ephemeral: never persisted, and
    /// reset to the first tab whenever Settings opens.
    pub settings_tab: crate::overlay::SettingsTab,
    /// Appearance › Language's dropdown is open. Session UI only: the Select
    /// listbox is mounted at the root so it owns the keyboard while it is up.
    pub language_select_open: bool,
    /// Where focus was when the Settings page opened, so closing it returns
    /// typing to the same field.
    pub(crate) settings_return_editor: bool,
    pub(crate) settings_return_search: bool,
    /// v0.5: the Settings page's default-note-template textarea buffer. It
    /// mirrors [`Settings::note_template`]; edits persist through
    /// [`State::set_note_template`].
    pub note_template_field: TextEdit,
    /// #433: Settings › Editor's Insert date/time text fields. They mirror
    /// `settings.insert_dates`; edits persist through the same setters.
    pub insert_date_format_field: TextEdit,
    pub insert_time_format_field: TextEdit,
    pub insert_weekday_names_field: TextEdit,
    pub insert_month_names_field: TextEdit,
    /// v0.5: command palette (notes and actions in one input).
    pub palette: Option<PaletteState>,
    /// The palette's persistent input field; focused while it is open.
    pub palette_field: TextEdit,
    /// The palette is showing the template picker instead of actions/notes.
    pub(crate) template_picker: bool,
    /// Editor/search focus at the moment the palette opened, restored on Esc.
    pub(crate) palette_focus: (bool, bool),
    /// The Settings Vaults path field. On a phone host with
    /// [`AppPrivateVaults`] it is the new-vault *name* field instead.
    pub vault_field: TextEdit,
    /// #469: the phone host's app-private vault layout, if this build has one.
    app_private_vaults: Option<AppPrivateVaults>,
    /// #471: the tree URI of the open vault when the open vault is an Android
    /// folder vault. `None` for the desktop, the browser and the app-private
    /// phone vaults.
    pub saf_open: Option<String>,
    /// #471: a folder picker is waiting for its activity result. Ignored second
    /// requests and cleared by the host's outcome.
    pub(crate) saf_picking: bool,
    /// #471: draw the folder-vault surface on this state. Only a host that
    /// registered [`SafVaultHooks`](crate::SafVaultHooks) sets it, so a desktop,
    /// web or unrelated test state never draws rows it cannot drive.
    pub(crate) saf_surface: bool,
    /// #471: the tree URI a switch in flight is installing. The adopt tail
    /// reads it, so a folder-vault switch fills [`State::saf_open`] and keeps a
    /// synthetic root out of `recent_vaults`.
    pub(crate) pending_saf: Option<String>,
    /// X-01: append-only session log (`$XDG_STATE_HOME/muninn/session.log`).
    pub(crate) log_path: PathBuf,
    /// X-01: `--trace-autosave` logs every autosave tick as well as the normal events.
    pub trace: bool,
    /// DES-03: `MUNINN_REDUCED_MOTION=1` was set at startup. It forces
    /// reduced motion on whatever the Settings choice is; read the resolved
    /// value through [`State::reduced_motion`], never this field.
    pub reduced_motion_env: bool,
    /// The OS reduce-motion preference as of the last view, which is the only
    /// place Rune reports it. `Cell` because `view` borrows `State` shared.
    pub(crate) system_reduced_motion: std::cell::Cell<bool>,
    /// Rune's current safe-area insets `[top, right, bottom, left]` and the
    /// software-keyboard overlap, published by `view` every frame. A phone
    /// layout pads its root so no control sits under system bars or the IME.
    pub safe_area: std::cell::Cell<[f32; 4]>,
    pub keyboard_inset: std::cell::Cell<f32>,
    pub touch: std::cell::Cell<bool>,
    /// Whether the last layout tick ran with reduced motion, so
    /// [`State::graph_step`] can reheat once when it turns off.
    graph_was_reduced: bool,
    /// A reduced-motion quiet settle still has steps to spend. Heat can reach
    /// zero before the forces are quiet (a small vault has no pack to run, so
    /// it never becomes dormant), and those remaining sub-threshold steps must
    /// finish before the one painted frame. Kept apart from `graph.heat` so
    /// `poll` keeps asking for frames and the #303 pack waits for the real end.
    graph_quiet_busy: bool,
    /// native: sync session (worker, credentials, transports).
    #[cfg(feature = "native")]
    pub sync_ui: crate::sync_ui::SyncUi,
    /// The browser's GitHub sync form and status (#240 slice 8b). Inert on the
    /// desktop: the Sync tab draws [`State::sync_ui`], and no browser host is
    /// registered, so `web_sync_now` reports the honest unavailable status.
    pub web_sync: crate::web_sync::WebSyncUi,
    /// The Android host's Drive-only sync form and worker. Inert unless the
    /// host installed `android_sync` hooks at boot; a desktop or web build
    /// that unifies the feature never selects this surface.
    #[cfg(feature = "android-sync")]
    pub android_sync: crate::android_sync::AndroidSync,
    /// #234: the newer stable release offered by the last completed check.
    /// `None` when no banner should draw (current, skipped, failed or off).
    /// native: release check.
    #[cfg(feature = "native")]
    pub update_available: Option<crate::update::AvailableUpdate>,
    /// #234: the worker channel for an in-flight release check. The worker
    /// sends exactly one [`CheckOutcome`](crate::update::CheckOutcome); `poll`
    /// drains it on the UI thread. `None` when no check is in flight.
    /// native: release check.
    #[cfg(feature = "native")]
    pub update_rx: Option<mpsc::Receiver<crate::update::CheckOutcome>>,
    /// #234: a release check is in flight. Guards against a second worker.
    /// native: release check.
    #[cfg(feature = "native")]
    pub update_checking: bool,
    /// #254: the worker channel for an in-flight self-update. The worker
    /// sends [`SelfUpdateMessage`]s; `poll` drains them on the UI thread.
    /// `None` when no update is in flight.
    /// native: self-update.
    #[cfg(feature = "native")]
    pub self_update_rx: Option<mpsc::Receiver<crate::self_update::SelfUpdateMessage>>,
    /// #254: the phase the running self-update reported last.
    /// native: self-update.
    #[cfg(feature = "native")]
    pub self_update_phase: Option<crate::self_update::Phase>,
    /// #254: a self-update is in flight. Guards against a second worker.
    /// native: self-update.
    #[cfg(feature = "native")]
    pub self_update_running: bool,
    /// #189: finished document conversions, drained in [`crate::poll`].
    /// native: document import.
    #[cfg(feature = "native")]
    pub(crate) import_inbox:
        Option<std::sync::mpsc::Receiver<crate::import_document::ImportMessage>>,
    /// Documents waiting behind the one converting, in drop order.
    /// native: document import.
    #[cfg(feature = "native")]
    pub(crate) import_queue: Vec<crate::import_document::ImportQueueItem>,
    /// Cancel flag for a scanned-PDF OCR import.
    /// native: document import.
    #[cfg(feature = "native")]
    pub(crate) import_cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// True only while the import worker is running OCR (not a plain convert).
    /// native: document import.
    #[cfg(feature = "native")]
    pub(crate) import_ocr_active: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// Vault root that owns the active document import.
    /// native: document import.
    #[cfg(feature = "native")]
    pub(crate) import_vault: Option<PathBuf>,
    /// Display name of the active document import for terminal failure copy.
    /// native: document import.
    #[cfg(feature = "native")]
    pub(crate) import_active_name: Option<String>,
    /// OCR worker messages, drained in [`crate::poll`].
    /// ocr: OCR.
    #[cfg(feature = "ocr")]
    pub(crate) ocr_inbox: Option<std::sync::mpsc::Receiver<muninn_ocr::IndexEvent>>,
    /// Pause and cancel flags for the OCR worker.
    /// ocr: OCR.
    #[cfg(feature = "ocr")]
    pub(crate) ocr_control: Option<muninn_ocr::IndexControl>,
    /// Model download result, drained in [`crate::poll`].
    /// ocr: OCR.
    #[cfg(feature = "ocr")]
    pub(crate) ocr_download: Option<std::sync::mpsc::Receiver<crate::ocr_index::DownloadMessage>>,
    /// Last OCR progress shown in settings.
    /// ocr: OCR.
    #[cfg(feature = "ocr")]
    pub(crate) ocr_status: crate::ocr_index::OcrStatus,
    /// Derived attachment text loaded once per vault and refreshed when OCR writes.
    /// ocr: OCR search.
    #[cfg(feature = "ocr")]
    pub(crate) ocr_search: Vec<muninn_core::DerivedAttachment>,
    /// Current SHA-256 of each image attachment, loaded with [`Self::ocr_search`].
    /// ocr: OCR search.
    #[cfg(feature = "ocr")]
    pub(crate) ocr_hashes: std::collections::BTreeMap<String, String>,
    /// `(len, mtime)` last hashed for each image, so a search refresh can skip unchanged files.
    /// native: OCR search.
    #[cfg(feature = "ocr")]
    pub(crate) ocr_hash_stamp:
        std::collections::BTreeMap<String, (u64, Option<std::time::SystemTime>)>,
    /// Whether the in-memory OCR search index matches the open vault.
    /// ocr: OCR search.
    #[cfg(feature = "ocr")]
    pub(crate) ocr_search_ready: bool,
    /// Android reports charging and battery here. Desktop leaves this unrestricted.
    /// ocr: OCR power.
    #[cfg(feature = "ocr")]
    pub(crate) ocr_power_limited: bool,
    /// Whether the phone is charging. Ignored when [`Self::ocr_power_limited`] is false.
    #[cfg(feature = "ocr")]
    pub(crate) ocr_charging: bool,
    /// Battery percent, 0-100. Ignored when power is unrestricted.
    #[cfg(feature = "ocr")]
    pub(crate) ocr_battery_percent: u8,
    /// A Recognize now press runs OCR until the current queue finishes.
    #[cfg(feature = "ocr")]
    pub(crate) ocr_on_demand: bool,
    /// Recognize now was pressed while a worker was active: carry the
    /// battery exception into the pending follow-up plan.
    #[cfg(feature = "ocr")]
    pub(crate) ocr_on_demand_pending: bool,
    /// In-flight background search-hash refresh for a logical store (SAF).
    #[cfg(feature = "ocr")]
    pub(crate) ocr_refresh: Option<(
        u64,
        std::sync::mpsc::Receiver<crate::ocr_index::OcrRefreshResult>,
    )>,
    /// Invalidates an in-flight search refresh when the vault or images change.
    #[cfg(feature = "ocr")]
    pub(crate) ocr_search_generation: u64,
    /// Last model-folder check, reused while the catalog files keep the same size and mtime.
    /// Hashing the ONNX files on every frame stalls the window.
    /// ocr: OCR.
    #[cfg(feature = "ocr")]
    pub(crate) ocr_health: std::cell::RefCell<Option<crate::ocr_index::ModelHealthCache>>,
    /// OCR should plan again after a vault open, file change, or explicit request.
    /// Idle polls do not plan.
    /// ocr: OCR.
    #[cfg(feature = "ocr")]
    pub(crate) ocr_plan_requested: bool,
    /// Hash of the editor text last seen by OCR. The first value is the loaded note.
    /// ocr: OCR.
    #[cfg(feature = "ocr")]
    pub(crate) ocr_text_hash: Option<u64>,
    /// `State::now` when the editor text last changed.
    /// ocr: OCR.
    #[cfg(feature = "ocr")]
    pub(crate) ocr_last_input: Option<f64>,
    /// Content-addressed image decoder. The host installs its waker in setup.
    pub(crate) image_cache: std::sync::Arc<rune::ImageCache>,
    /// Bumped when a decode finishes so the reader rebuilds.
    pub(crate) image_epoch: std::cell::Cell<u64>,
    /// Images still decoding, keyed so a finished handle can publish its result.
    pub(crate) image_pending: std::cell::RefCell<Vec<(String, rune::Image)>>,
    /// Decoded pictures kept alive for the reader. The cache holds only weak
    /// references, so the last handle has to stay here.
    pub(crate) image_ready: std::cell::RefCell<std::collections::HashMap<String, rune::Image>>,
    /// Least-recently-used order for [`Self::image_ready`].
    pub(crate) image_ready_order: std::cell::RefCell<std::collections::VecDeque<String>>,
    /// Sources whose decode failed. Remembered so a broken file is not decoded
    /// again on every frame.
    pub(crate) image_failed: std::cell::RefCell<std::collections::HashSet<String>>,
    /// The optional tray icon ([`crate::tray`]).
    /// native: tray.
    #[cfg(feature = "native")]
    pub(crate) tray: crate::tray::TrayLink,
    /// Start Muninn at login ([`crate::autostart`]).
    /// native: autostart.
    #[cfg(feature = "native")]
    pub(crate) autostart: crate::autostart::AutostartLink,
    /// Whether this build can offer Start at login (a packaged MSIX build
    /// cannot). Set when the host installs its autostart port.
    pub autostart_available: bool,
    /// The global show-Muninn shortcut ([`crate::global_shortcut`]).
    pub(crate) shortcut: crate::global_shortcut::ShortcutLink,
    /// This window's share of Rune's background math renderer: its wake when
    /// a render finishes, and the rows it waits on (`rune_kit::math::Client`).
    pub math: rune_kit::math::Client,
}

impl State {
    pub fn new(root: PathBuf) -> State {
        let settings = Settings::load();
        #[cfg_attr(not(feature = "native"), allow(unused_mut))]
        let mut state = Self::with_settings(root, state_home(), config_home(), settings);
        // native: the desktop sync session (worker, credentials, transports).
        #[cfg(feature = "native")]
        {
            let github = state.settings.sync.github_client_id.clone();
            let google = state.settings.sync.google_client_id.clone();
            state.sync_ui = crate::sync_ui::SyncUi::native();
            state.sync_ui.github_client_id.replace_text(&github);
            state.sync_ui.google_client_id.replace_text(&google);
            // `build` rehydrated the memory-store SyncUi; the native one needs
            // the same treatment before the host starts and writes its status.
            state.reflect_sync_binding();
            state.resume_tailnet_host();
        }
        state
    }

    /// Turn verbose session logging on or off.
    pub fn set_trace(&mut self, trace: bool) {
        self.trace = trace;
        if trace {
            self.log_event("trace", "enabled");
        }
    }

    /// Build a state rooted in `root` with an explicit XDG state home. The
    /// application always uses [`State::new`]; tests use this to keep recovery
    /// copies inside their own temp directory instead of the user's.
    ///
    /// Settings persistence is deliberately disabled here: tests must never
    /// read or overwrite the user's real `~/.config/muninn/settings.json`.
    pub fn with_state_home(root: PathBuf, state_home: PathBuf) -> State {
        Self::build(root, state_home, None, Settings::default())
    }

    /// Build a state with explicit config and state roots, applying `settings`.
    /// This is the constructor behind [`State::new`] and the one tests use to
    /// exercise session restore without touching the user's files.
    pub fn with_settings(
        root: PathBuf,
        state_home: PathBuf,
        config_home: PathBuf,
        settings: Settings,
    ) -> State {
        Self::build(root, state_home, Some(config_home), settings)
    }

    fn build(
        root: PathBuf,
        state_home: PathBuf,
        settings_home: Option<PathBuf>,
        settings: Settings,
    ) -> State {
        // A vault folder that had to be created is the first-run signal. Capture
        // it before the scan, which creates a missing root.
        let existed = root.is_dir();
        let restore_vault = settings
            .last_vault
            .as_deref()
            .is_some_and(|path| same_path(path, &root));
        let restore_rel = settings.selected_rel.clone();
        let restore_after_scan = if restore_vault {
            restore_rel.clone()
        } else {
            None
        };
        let theme = settings.theme;
        let accent = settings.accent;
        let collapsed: HashSet<String> = settings.collapsed.iter().cloned().collect();
        let restore_mode = settings.mode;
        let restore_scope = settings.scope;
        let reduced_motion_env = reduced_motion_from_env();
        let log_path = state_home.join("muninn").join("session.log");
        let note_template_field = TextEdit::new(&settings.note_template);
        let insert_date_format_field = TextEdit::new(&settings.insert_dates.date_format);
        let insert_time_format_field = TextEdit::new(&settings.insert_dates.time_format);
        let insert_weekday_names_field = TextEdit::new(&settings.insert_dates.weekday_names);
        let insert_month_names_field = TextEdit::new(&settings.insert_dates.month_names);
        // Slice 14: one text field per text setting, in both settings surfaces.
        let app_effective = muninn_core::KanbanEffective::resolve(None, &settings.kanban_defaults);
        let mut kanban_app_text = BTreeMap::new();
        let mut kanban_board_text = BTreeMap::new();
        for entry in muninn_core::KANBAN_KEYS {
            if entry.kind != muninn_core::KanbanSettingKind::Text {
                continue;
            }
            let text = match app_effective.get(entry.key) {
                Some(muninn_core::KanbanSettingValue::Text(text)) => text,
                _ => String::new(),
            };
            kanban_app_text.insert(entry.key, TextEdit::new(&text));
            kanban_board_text.insert(entry.key, TextEdit::new(&text));
        }
        let started = ScanTimer::now();
        let mut scan = None;
        let scan_result = Vault::scan_start(&root);
        // The walk is scan work too; the chunked path seeds its accumulator
        // with it so both paths report the same thing.
        let walk_ms = started.elapsed_ms();
        let (vault, startup_error) = match scan_result {
            Ok(mut job) if job.total() <= SCAN_SYNC_LIMIT => {
                job.read_chunk(usize::MAX);
                (job.finish(), None)
            }
            Ok(job) => {
                // Large vault: keep the placeholder empty and read in `poll`.
                scan = Some(job);
                (Vault::empty(root.clone()), None)
            }
            Err(e) => {
                eprintln!("muninn: cannot read {}: {e}", root.display());
                (Vault::empty(root.clone()), Some(could_not_read_vault(e)))
            }
        };
        let loading = scan.is_some();
        let scan_work_ms = if loading { walk_ms } else { 0.0 };
        let load_ms = if loading { 0.0 } else { started.elapsed_ms() };
        let welcome = !existed && startup_error.is_none() && !loading && vault.notes.is_empty();
        // Key recovery by the canonical root *after* the load above: a missing
        // root is created by the load, and the next launch must derive the same
        // vault id (canonicalization succeeds then). A symlinked path would
        // otherwise write copies under one id and look for them under another.
        let recovery = RecoveryStore::at(&state_home, &root);
        let history_backend = build_history_backend(&state_home, &root);
        let mut recovered = recovery.scan();
        // A locked note never keeps a plaintext recovery copy (#132); the
        // chunked path sweeps again once the real vault is installed.
        crate::recovery::clear_locked(&vault, &recovery, &mut recovered);
        let first = vault.notes.first().map(|n| n.id);
        let graph = Graph::new(&vault);
        let mut state = State {
            vault,
            selected: None,
            selected_path: None,
            editor: TextEdit::new(""),
            note_editors: HashMap::new(),
            note_editors_order: Vec::new(),
            parked_drafts: HashMap::new(),
            saved: String::new(),
            search: TextEdit::new(""),
            note_tag_filter: None,
            search_selected: None,
            search_query: String::new(),
            find: None,
            complete: None,
            complete_dismissed: None,
            tag_complete: None,
            tag_complete_dismissed: None,
            broken_panel: false,
            pending_heading: None,
            pending_top: false,
            rename_confirm: None,
            move_confirm: None,
            folder_rename_confirm: None,
            history: Vec::new(),
            history_index: 0,
            mode: Mode::Editor,
            last_note_mode: Mode::Editor,
            mode_blur_pending: false,
            boards: Vec::new(),
            board_selected: None,
            board_open: None,
            board_views: HashMap::new(),
            board_picker: None,
            board_restore: if restore_vault {
                settings.board.clone()
            } else {
                None
            },
            kanban_rel: if restore_vault {
                settings.kanban.clone()
            } else {
                None
            },
            kanban: None,
            kanban_card: None,
            kanban_card_field: TextEdit::default(),
            kanban_lane_edit: None,
            kanban_lane_field: TextEdit::default(),
            kanban_picker: None,
            kanban_picker_dismissed: None,
            kanban_hour_field: TextEdit::default(),
            kanban_minute_field: TextEdit::default(),
            kanban_selected: None,
            kanban_archive_open: false,
            kanban_find: None,
            kanban_filter: crate::kanban_search::KanbanFilter::default(),
            kanban_filter_saved: None,
            kanban_settings_open: false,
            kanban_app_text,
            kanban_board_text,
            kanban_app_new_metadata: TextEdit::default(),
            kanban_board_new_metadata: TextEdit::default(),
            kanban_view: None,
            kanban_drag: None,
            kanban_rects: crate::kanban_drag::KanbanRects::default(),
            kanban_autosave_wait: None,
            kanban_recovery_wait: None,
            last_kanban_watch: 0.0,
            board_tool: None,
            board_hand: false,
            board_stroke: muninn_core::Ink::DEFAULT.stroke,
            board_fill: muninn_core::Ink::DEFAULT.background,
            board_palette: false,
            board_ids: muninn_core::IdSource::new(crate::board_tools::id_seed()),
            board_text: None,
            board_text_field: TextEdit::default(),
            board_text_swallow: false,
            board_note_link: None,
            board_note_link_field: TextEdit::new(""),
            board_recovered_text: None,
            board_recovery_wait: None,
            settings_due: None,
            board_autosave_wait: None,
            board_stats: std::collections::BTreeMap::new(),
            last_board_watch: 0.0,
            sidebar_boards: Vec::new(),
            scope: Scope::Global,
            graph,
            cam: Camera::new(),
            camera_glide: None,
            smooth_fit: false,
            graph_focus: None,
            graph_tag_hover: None,
            graph_hover: None,
            graph_query: TextEdit::new(""),
            graph_isolate: false,
            graph_cards_dirty: false,
            canvas: [900.0, 620.0],
            graph_canvas_rect: rune::Live::new([0.0; 4]),
            graph_controls_rect: rune::Live::new([0.0; 4]),
            graph_search_rect: rune::Live::new([0.0; 4]),
            graph_stats_rect: rune::Live::new([0.0; 4]),
            graph_fit_inset_applied: [0.0; 4],
            window_width: std::cell::Cell::new(1180.0),
            window_height: std::cell::Cell::new(780.0),
            system_text_scale: std::cell::Cell::new(1.0),
            detected_locale: std::cell::Cell::new(None),
            locale_probed: std::cell::Cell::new(false),
            kit_cache: std::cell::RefCell::new(None),
            links_sheet: false,
            sidebar_group_cache: std::cell::RefCell::new(None),
            needs_fit: true,
            auto_fit: true,
            pan_at_press: [0.0; 2],
            dragging: None,
            theme,
            accent,
            omarchy_path: crate::omarchy::colors_path(),
            omarchy_rev: 0,
            omarchy_mtime: None,
            omarchy_len: 0,
            omarchy_disabled: false,
            omarchy_live: std::cell::Cell::new(false),
            omarchy_live_known: std::cell::Cell::new(false),
            reveal: None,
            error: None,
            notice: None,
            xkb_x11_keyboard_unavailable: false,
            xkb_fallback_notice_shown: false,
            open_external_urls_via_host: false,
            expected_disk: None,
            conflict: None,
            last_save: None,
            dirty_at: None,
            now: 0.0,
            collapsed,
            properties_collapsed: false,
            menu: None,
            sidebar_open: true,
            sidebar_open_board: false,
            phone_drawer: false,
            focus_mode: false,
            focus_animating: false,
            focus_caret_seen: None,
            new_note_prompt: None,
            new_note_field: TextEdit::new(""),
            new_note_template: None,
            rename_prompt: None,
            rename_field: TextEdit::new(""),
            lock_prompt: None,
            properties_edit: None,
            outline_collapsed: false,
            board_rename: None,
            board_rename_field: TextEdit::new(""),
            new_folder_prompt: None,
            new_folder_field: TextEdit::new(""),
            rename_folder_prompt: None,
            rename_folder_field: TextEdit::new(""),
            delete_confirm: None,
            move_picker: None,
            startup_error,
            trash_undo: None,
            burn: None,
            note_row_rects: std::cell::RefCell::new(HashMap::new()),
            sidebar_drag: None,
            folder_header_rects: std::cell::RefCell::new(HashMap::new()),
            drawn_folder_headers: std::cell::RefCell::new(HashSet::new()),
            note_list_rect: rune::Live::new([0.0; 4]),
            fx_accent: std::cell::Cell::new([0.35, 0.55, 0.95]),
            fx_muted: std::cell::Cell::new([0.45, 0.48, 0.55]),
            history_backend,
            pending_history_cleanup: BTreeSet::new(),
            recovery,
            lock_sessions: NoteSessions::default(),
            lock_revs: LockRevs::at(&state_home, &root),
            recovered,
            recovery_at: None,
            recovery_written_at: None,
            recovery_pending_text: None,
            recovery_rel: None,
            recovery_text: None,
            watched: None,
            last_watch: 0.0,
            state_home,
            settings_home,
            settings,
            load_ms,
            scan,
            scan_work_ms,
            scan_budget: SCAN_BUDGET,
            scan_started: loading.then_some(started),
            restore_after_scan,
            scan_field: {
                let mut field = TextEdit::new("");
                field.focused = loading;
                field
            },
            welcome,
            help: false,
            settings_open: false,
            vault_index_open: false,
            vault_index_rows: Vec::new(),
            trash_open: false,
            trash_entries: Vec::new(),
            trash_return_editor: false,
            trash_return_search: false,
            history_browser: None,
            history_return_editor: false,
            history_return_search: false,
            settings_tab: crate::overlay::SettingsTab::Vaults,
            language_select_open: false,
            settings_return_editor: false,
            settings_return_search: false,
            note_template_field,
            insert_date_format_field,
            insert_time_format_field,
            insert_weekday_names_field,
            insert_month_names_field,
            palette: None,
            palette_field: TextEdit::new(""),
            template_picker: false,
            palette_focus: (false, false),
            vault_field: TextEdit::new(""),
            app_private_vaults: None,
            saf_open: None,
            saf_picking: false,
            saf_surface: false,
            pending_saf: None,
            log_path,
            trace: false,
            reduced_motion_env,
            system_reduced_motion: std::cell::Cell::new(false),
            safe_area: std::cell::Cell::new([0.0; 4]),
            keyboard_inset: std::cell::Cell::new(0.0),
            touch: std::cell::Cell::new(false),
            graph_was_reduced: false,
            graph_quiet_busy: false,
            // native: sync session.
            #[cfg(feature = "native")]
            sync_ui: crate::sync_ui::SyncUi::memory(),
            // The browser's sync form and status; inert on the desktop.
            web_sync: crate::web_sync::WebSyncUi::new(),
            // The Android host's surface; inert unless its hooks are installed.
            #[cfg(feature = "android-sync")]
            android_sync: crate::android_sync::AndroidSync::new(),
            // native: release check.
            #[cfg(feature = "native")]
            update_available: None,
            #[cfg(feature = "native")]
            update_rx: None,
            #[cfg(feature = "native")]
            update_checking: false,
            // native: self-update.
            #[cfg(feature = "native")]
            self_update_rx: None,
            #[cfg(feature = "native")]
            self_update_phase: None,
            #[cfg(feature = "native")]
            self_update_running: false,
            // native: document import.
            #[cfg(feature = "native")]
            import_inbox: None,
            #[cfg(feature = "native")]
            import_queue: Vec::new(),
            #[cfg(feature = "native")]
            import_cancel: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            #[cfg(feature = "native")]
            import_ocr_active: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            #[cfg(feature = "native")]
            import_vault: None,
            #[cfg(feature = "native")]
            import_active_name: None,
            #[cfg(feature = "ocr")]
            ocr_inbox: None,
            #[cfg(feature = "ocr")]
            ocr_control: None,
            #[cfg(feature = "ocr")]
            ocr_download: None,
            #[cfg(feature = "ocr")]
            ocr_status: crate::ocr_index::OcrStatus::default(),
            #[cfg(feature = "ocr")]
            ocr_search: Vec::new(),
            #[cfg(feature = "ocr")]
            ocr_hashes: std::collections::BTreeMap::new(),
            #[cfg(feature = "ocr")]
            ocr_hash_stamp: std::collections::BTreeMap::new(),
            #[cfg(feature = "ocr")]
            ocr_search_ready: false,
            #[cfg(feature = "ocr")]
            ocr_power_limited: crate::ocr_index::ocr_power_limited_default(),
            #[cfg(feature = "ocr")]
            ocr_charging: false,
            #[cfg(feature = "ocr")]
            ocr_battery_percent: 0,
            #[cfg(feature = "ocr")]
            ocr_on_demand: false,
            #[cfg(feature = "ocr")]
            ocr_on_demand_pending: false,
            #[cfg(feature = "ocr")]
            ocr_refresh: None,
            #[cfg(feature = "ocr")]
            ocr_search_generation: 0,
            #[cfg(feature = "ocr")]
            ocr_health: std::cell::RefCell::new(None),
            #[cfg(feature = "ocr")]
            ocr_plan_requested: false,
            #[cfg(feature = "ocr")]
            ocr_text_hash: None,
            #[cfg(feature = "ocr")]
            ocr_last_input: None,
            image_cache: std::sync::Arc::new(rune::ImageCache::new(std::sync::Arc::new(|| {}))),
            image_epoch: std::cell::Cell::new(0),
            image_pending: std::cell::RefCell::new(Vec::new()),
            image_ready: std::cell::RefCell::new(std::collections::HashMap::new()),
            image_ready_order: std::cell::RefCell::new(std::collections::VecDeque::new()),
            image_failed: std::cell::RefCell::new(std::collections::HashSet::new()),
            // native: tray and autostart.
            #[cfg(feature = "native")]
            tray: crate::tray::TrayLink::default(),
            #[cfg(feature = "native")]
            autostart: crate::autostart::AutostartLink::default(),
            autostart_available: false,
            shortcut: crate::global_shortcut::ShortcutLink::default(),
            math: rune_kit::math::Client::default(),
        };
        // The document-read seam (`doc_sync::read_text`) resolves a path by its
        // vault's store. Register before the startup note load: a kanban note or
        // a board opened here reads through the same store the vault does.
        crate::doc_sync::register_store(&state.vault.store());
        // X-01: one startup line with the build, the vault path and counts.
        // Keys only: note bodies and titles never reach the log.
        state.log_event(
            "startup",
            &format!(
                "muninn={} rune={} vault={} notes={} dirs={} skipped={} load_ms={:.1}{}",
                env!("CARGO_PKG_VERSION"),
                RUNE_REV,
                state.vault.root.display(),
                state.vault.notes.len(),
                state.vault.dirs.len(),
                state.vault.skipped_count(),
                state.load_ms,
                if state.startup_error.is_some() {
                    " error=unreadable"
                } else if state.loading() {
                    " scan=pending"
                } else {
                    ""
                }
            ),
        );
        if let Some(job) = state.scan.as_ref() {
            state.log_event("scan-start", &format!("total={}", job.total()));
        } else {
            // A big vault lists its boards when its chunked scan finishes.
            state.list_sidebar_boards();
        }
        // LIF-01: reopen the note that was open last time, but only when this is
        // the same vault. A `--vault` override gets that vault's first note
        // instead of a path that happens to exist in another vault.
        let restored = restore_vault
            .then_some(restore_rel)
            .flatten()
            .and_then(|rel| {
                state
                    .vault
                    .notes
                    .iter()
                    .find(|note| note.rel == rel)
                    .map(|note| note.id)
            });
        if let Some(id) = restored.or(first) {
            state.load_note(id, false);
        }
        state.set_scope(restore_scope);
        state.set_mode(restore_mode);
        if state.mode == Mode::Editor && !state.loading() {
            state.focus_editor();
        }
        if state.settings_home.is_some() {
            let root = state.vault.root.clone();
            state.settings.push_recent(&root);
            state.settings.last_vault = Some(root);
            state.save_settings();
        }
        if !state.loading() {
            state.refresh_watch();
        }
        // native: the Sync tab starts on its defaults; show what this vault is
        // actually bound to instead of "Not connected".
        #[cfg(feature = "native")]
        state.reflect_sync_binding();
        // Apply the saved language before the first frame, so a non-app host
        // (a test, an embedding) draws the persisted choice too. The app also
        // calls `apply_saved_language` in `init` to make the order explicit:
        // it runs before the tray and UI are built.
        state.apply_saved_language();
        // The browser's Sync tab starts on its saved repository and reports the
        // stored token as saved; the token itself never reaches the form. After
        // the language, so its first status line is in the saved language.
        #[cfg(not(feature = "native"))]
        state.reflect_web_sync();
        #[cfg(feature = "ocr")]
        if !state.loading() {
            state.request_ocr_plan();
        }
        state
    }

    /// Persist the current theme, folder collapse, vault, note and mode/scope.
    ///
    /// Saves are immediate and best-effort: the file is a few hundred bytes,
    /// and a failed settings write must never interrupt editing. Callers are
    /// the mutators below plus the app's `on_close` hook.
    /// Write `settings.json` once things rest (a held arrow key pans
    /// many times a second); [`State::save_settings`] writes now.
    pub(crate) fn save_settings_soon(&mut self) {
        self.settings_due = Some(self.now);
    }

    /// Per frame: the settings write asked for by [`State::save_settings_soon`].
    pub(crate) fn settings_tick(&mut self, t: f64) {
        if self.settings_due.is_some_and(|at| t - at >= SETTINGS_IDLE) {
            self.settings_due = None;
            self.save_settings();
        }
    }

    pub fn save_settings(&self) -> bool {
        let Some(config_home) = self.settings_home.as_ref() else {
            return false;
        };
        let mut settings = self.settings.clone();
        settings.theme = self.theme;
        settings.collapsed = {
            let mut folders: Vec<String> = self.collapsed.iter().cloned().collect();
            folders.sort();
            folders
        };
        settings.last_vault = Some(self.vault.root.clone());
        // While a chunked scan runs there is no selection yet; keep the note the
        // session would restore instead of overwriting it with `None`.
        settings.selected_rel = self
            .selected_rel()
            .map(str::to_owned)
            .or_else(|| self.restore_after_scan.clone());
        settings.mode = self.mode;
        settings.scope = self.scope;
        settings.board = self.board_session();
        settings.kanban = self.kanban_rel.clone();
        match settings.save_to(config_home) {
            Ok(()) => true,
            Err(e) => {
                // Settings are a convenience; logging keeps the failure visible
                // without turning it into an editor error bar.
                eprintln!("muninn: could not save settings: {e}");
                false
            }
        }
    }

    // ---- #234: notify-only release check ----------------------------------

    /// The newer stable release the last completed check offered, if the
    /// banner should be drawn.
    /// native: release check.
    #[cfg(feature = "native")]
    #[must_use]
    pub fn update_available(&self) -> Option<&crate::update::AvailableUpdate> {
        self.update_available.as_ref()
    }

    /// Settings › Updates › Check for updates (the saved choice).
    #[must_use]
    pub fn check_for_updates(&self) -> bool {
        self.settings.check_for_updates
    }

    /// Start one release check on a worker thread when the persisted schedule
    /// says one is due. Called from `init`, never from `view` or `poll`.
    ///
    /// `now` is Unix seconds and the jitter is `now % JITTER_MAX_SECS`, so a
    /// fleet of installs does not all ask GitHub at the same moment; both are
    /// passed to [`crate::update::should_check`]. A disabled setting or an
    /// already-running check makes this a no-op. The worker catches a panic
    /// and a failed send is ignored: the UI only ever sees a `CheckOutcome`.
    /// native: release check.
    #[cfg(feature = "native")]
    pub fn start_update_check(&mut self) {
        if !self.settings.check_for_updates || self.update_checking {
            return;
        }
        let now = unix_now();
        let jitter = now % crate::update::JITTER_MAX_SECS;
        if !crate::update::should_check(
            now,
            self.settings.last_update_check,
            self.settings.update_next_check,
            true,
            jitter,
        ) {
            return;
        }
        self.update_checking = true;
        let (sender, receiver) = mpsc::channel();
        self.update_rx = Some(receiver);
        let etag = self.settings.update_etag.clone();
        std::thread::spawn(move || {
            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let client = crate::update::ReleasesClient::github(crate::update::DEFAULT_TIMEOUT);
                match semver::Version::parse(env!("CARGO_PKG_VERSION")) {
                    Ok(current) => client.check(&current, etag.as_deref()),
                    Err(_) => crate::update::CheckOutcome::Failed,
                }
            }))
            .unwrap_or(crate::update::CheckOutcome::Failed);
            // The UI may have gone away (a test, a closed window): drop it.
            let _ = sender.send(outcome);
        });
    }

    /// Apply one completed check on the UI thread. `now` and `jitter` are the
    /// values a startup check would have used, so tests drive the same
    /// schedule without touching the clock or the network.
    ///
    /// Every branch stays silent: a failure only increments the backoff, it
    /// never becomes a status-bar error. A check that completes after the user
    /// turned checks off is discarded without showing or scheduling anything.
    /// An offered release is hidden when its version equals `skip_version` or
    /// the previously seen `last_seen_version`, while `last_seen_version` is
    /// still advanced in either case.
    /// native: release check.
    #[cfg(feature = "native")]
    pub fn apply_update_outcome(
        &mut self,
        outcome: crate::update::CheckOutcome,
        now: u64,
        jitter: u64,
    ) {
        self.update_checking = false;
        self.update_rx = None;
        if !self.settings.check_for_updates {
            self.update_available = None;
            return;
        }
        match outcome {
            crate::update::CheckOutcome::Available(update) => {
                self.settings.update_etag = update.etag.clone();
                self.settings.last_update_check = Some(now);
                let (failures, next) = crate::update::success_resets(now, jitter);
                self.settings.update_failures = failures;
                self.settings.update_next_check = next;
                // The core's dedupe: a release already seen or explicitly
                // skipped stays hidden, but last_seen_version still advances so
                // it is not offered again after a reload either.
                let seen =
                    self.settings.last_seen_version.as_deref() == Some(update.version.as_str());
                let skipped =
                    self.settings.skip_version.as_deref() == Some(update.version.as_str());
                self.settings.last_seen_version = Some(update.version.clone());
                self.update_available = if seen || skipped { None } else { Some(update) };
            }
            crate::update::CheckOutcome::UpToDate { etag } => {
                self.settings.update_etag = etag;
                self.settings.last_update_check = Some(now);
                let (failures, next) = crate::update::success_resets(now, jitter);
                self.settings.update_failures = failures;
                self.settings.update_next_check = next;
                self.update_available = None;
            }
            crate::update::CheckOutcome::NotModified => {
                self.settings.last_update_check = Some(now);
                let (failures, next) = crate::update::success_resets(now, jitter);
                self.settings.update_failures = failures;
                self.settings.update_next_check = next;
                self.update_available = None;
            }
            crate::update::CheckOutcome::Failed => {
                self.settings.update_failures = self.settings.update_failures.saturating_add(1);
                self.settings.update_next_check = Some(crate::update::backoff_until(
                    now,
                    self.settings.update_failures,
                ));
                self.update_available = None;
            }
        }
        self.save_settings_soon();
    }

    /// Drain a finished check, once per frame from [`crate::poll`]. At most
    /// four messages are read per frame so a stuck worker cannot block a
    /// frame. Returns true when the banner, checking state or persisted
    /// schedule changed.
    /// native: release check.
    #[cfg(feature = "native")]
    pub(crate) fn poll_update(&mut self) -> bool {
        let mut outcomes = Vec::new();
        let mut disconnected = false;
        if let Some(receiver) = self.update_rx.as_ref() {
            loop {
                match receiver.try_recv() {
                    Ok(outcome) => {
                        outcomes.push(outcome);
                        if outcomes.len() >= 4 {
                            break;
                        }
                    }
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        disconnected = true;
                        break;
                    }
                }
            }
        } else {
            return false;
        }
        if outcomes.is_empty() {
            if disconnected {
                // A worker vanished without a message: free the slot rather
                // than looking busy forever.
                self.update_rx = None;
                self.update_checking = false;
                return true;
            }
            return false;
        }
        let now = unix_now();
        let jitter = now % crate::update::JITTER_MAX_SECS;
        for outcome in outcomes {
            self.apply_update_outcome(outcome, now, jitter);
        }
        true
    }

    // ---- #254: verified self-update --------------------------------------

    /// Whether the offered release can update this installation in place.
    ///
    /// Only tarball (`install.sh`) and AppImage installs qualify, and only on
    /// Unix. `.deb`, AUR and unknown installs keep their package manager.
    /// native: self-update.
    #[cfg(feature = "native")]
    #[must_use]
    pub fn self_update_supported(&self) -> bool {
        cfg!(unix)
            && self.update_available.as_ref().is_some_and(|update| {
                update.writable
                    && matches!(
                        update.method,
                        crate::InstallMethod::Tarball | crate::InstallMethod::AppImage
                    )
            })
    }

    /// Record that the updated build reached its first visible frame, so the
    /// next launch will not roll it back.
    /// native: self-update.
    #[cfg(feature = "native")]
    pub fn confirm_self_update_launch(&self) {
        crate::self_update::confirm_pending_launch(&self.state_home.join("muninn"));
    }

    /// The phase the running self-update reported last.
    /// native: self-update.
    #[cfg(feature = "native")]
    #[must_use]
    pub fn self_update_phase(&self) -> Option<crate::self_update::Phase> {
        self.self_update_phase
    }

    /// Whether a self-update worker is in flight.
    /// native: self-update.
    #[cfg(feature = "native")]
    #[must_use]
    pub fn self_update_running(&self) -> bool {
        self.self_update_running
    }

    /// Start the explicit **Update** action on a worker thread.
    ///
    /// This is only reachable from the banner, and only for a supported
    /// install: nothing starts an update automatically. The worker parses the
    /// running version, captures the executable and `$APPIMAGE`, and calls
    /// [`perform`] with the app state root (`<state_home>/muninn`) so the
    /// engine keeps its one rollback copy under `update/muninn.previous`.
    /// Every phase and the single result arrive as [`SelfUpdateMessage`]s;
    /// the UI thread never blocks. A panic becomes one failure message.
    /// native: self-update.
    #[cfg(feature = "native")]
    pub fn start_self_update(&mut self) {
        if !self.self_update_supported() || self.self_update_running {
            return;
        }
        let Some(update) = self.update_available.clone() else {
            return;
        };
        let current = match semver::Version::parse(env!("CARGO_PKG_VERSION")) {
            Ok(current) => current,
            Err(error) => {
                self.notice = Some(muninn_i18n::update_failed(&error.to_string()));
                return;
            }
        };
        let exe = match std::env::current_exe() {
            Ok(exe) => exe,
            Err(error) => {
                self.notice = Some(muninn_i18n::update_failed(&error.to_string()));
                return;
            }
        };
        let appimage = std::env::var_os("APPIMAGE")
            .filter(|value| !value.is_empty())
            .map(PathBuf::from);
        let app_state_root = self.state_home.join("muninn");

        self.self_update_running = true;
        self.self_update_phase = Some(crate::self_update::Phase::Downloading);
        let (sender, receiver) = mpsc::channel();
        self.self_update_rx = Some(receiver);
        std::thread::spawn(move || {
            let progress_sender = sender.clone();
            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let downloader = Downloader::new(Duration::from_secs(300));
                let verifiers = detect_verifiers();
                let mut progress = |phase: crate::self_update::Phase| {
                    let _ = progress_sender.send(SelfUpdateMessage::Phase(phase));
                };
                perform(
                    &update,
                    &current,
                    &exe,
                    appimage.as_deref(),
                    &app_state_root,
                    &downloader,
                    &verifiers,
                    &mut progress,
                )
                .map_err(|error| error.to_string())
            }));
            let message = match outcome {
                Ok(result) => SelfUpdateMessage::Finished(result),
                Err(_) => {
                    SelfUpdateMessage::Finished(Err(t(TextKey::UpdateInterrupted).to_owned()))
                }
            };
            // The window may have gone away; a dropped receiver is fine.
            let _ = sender.send(message);
        });
    }

    /// Apply one worker message on the UI thread.
    ///
    /// A phase is visible in the banner. A successful install clears the
    /// banner and reports the restart in the status bar; the engine has
    /// already written the binary and rollback copy, so nothing else is
    /// persisted here. A failure keeps the banner so **Update** can be tried
    /// again, and shortens the engine detail for the status bar.
    /// native: self-update.
    #[cfg(feature = "native")]
    pub fn apply_self_update_message(&mut self, message: SelfUpdateMessage) {
        match message {
            SelfUpdateMessage::Phase(phase) => {
                self.self_update_phase = Some(phase);
                self.self_update_running = true;
            }
            SelfUpdateMessage::Finished(Ok(applied)) => {
                self.self_update_running = false;
                self.self_update_phase = None;
                self.self_update_rx = None;
                self.update_available = None;
                let mut notice = muninn_i18n::update_installed(&applied.version);
                if let Some(warning) = applied.warning {
                    let warning = truncate_update_detail(&warning);
                    if !warning.is_empty() {
                        notice.push(' ');
                        notice.push_str(&warning);
                    }
                }
                self.notice = Some(notice);
            }
            SelfUpdateMessage::Finished(Err(error)) => {
                self.self_update_running = false;
                self.self_update_phase = None;
                self.self_update_rx = None;
                self.notice = Some(muninn_i18n::update_failed(&truncate_update_detail(&error)));
            }
        }
    }

    /// Drain finished self-update messages, once per frame from
    /// [`crate::poll`]. At most four messages are read per frame. Returns true
    /// when the phase, the banner or the status notice changed.
    /// native: self-update.
    #[cfg(feature = "native")]
    pub fn poll_self_update(&mut self) -> bool {
        let mut messages = Vec::new();
        let mut disconnected = false;
        if let Some(receiver) = self.self_update_rx.as_ref() {
            loop {
                match receiver.try_recv() {
                    Ok(message) => {
                        messages.push(message);
                        if messages.len() >= 4 {
                            break;
                        }
                    }
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        disconnected = true;
                        break;
                    }
                }
            }
        }
        if messages.is_empty() {
            if disconnected && (self.self_update_running || self.self_update_phase.is_some()) {
                // The worker vanished without its one result message. Do not
                // leave the banner looking busy forever.
                self.self_update_rx = None;
                self.self_update_running = false;
                self.self_update_phase = None;
                self.notice = Some(muninn_i18n::update_failed(t(TextKey::UpdateInterrupted)));
                return true;
            }
            return false;
        }
        for message in messages {
            self.apply_self_update_message(message);
        }
        true
    }

    /// Hide the banner and remember the release as skipped, so it never
    /// returns until a newer version appears.
    /// native: release check.
    #[cfg(feature = "native")]
    pub fn dismiss_update(&mut self) {
        let Some(update) = self.update_available.take() else {
            return;
        };
        self.settings.skip_version = Some(update.version);
        self.save_settings();
    }

    /// Open the offered release page in the system browser. A failure becomes
    /// the ordinary status notice; nothing is opened or logged without an
    /// offered update.
    /// native: release check (system browser).
    #[cfg(feature = "native")]
    pub fn open_update_page(&mut self) {
        let Some(update) = self.update_available.as_ref() else {
            return;
        };
        let url = update.url.clone();
        if muninn_sync::SystemBrowser.open(&url).is_err() {
            self.notice = Some(t(TextKey::UpdateOpenFailed).to_owned());
        }
    }

    /// Settings › Updates › Check for updates. Saving the choice is immediate;
    /// turning it off clears the banner, while a request already in flight is
    /// allowed to finish and is ignored by [`State::apply_update_outcome`].
    ///
    /// Turning it on resets the schedule and the failure count, so the next
    /// launch checks immediately; the toggle itself makes no request.
    pub fn set_check_for_updates(&mut self, on: bool) {
        self.settings.check_for_updates = on;
        if on {
            self.settings.last_update_check = None;
            self.settings.update_next_check = None;
            self.settings.update_failures = 0;
        } else {
            // native: clearing the banner only exists with the checker.
            #[cfg(feature = "native")]
            {
                self.update_available = None;
            }
        }
        self.save_settings();
    }

    // ---- X-01: session log and diagnostics --------------------------------

    /// The append-only session log path.
    #[must_use]
    pub fn session_log_path(&self) -> &Path {
        &self.log_path
    }

    /// Append one timestamped event line. Best-effort: a read-only state
    /// directory must never interrupt editing or saving.
    ///
    /// Callers pass keys (vault-relative names, counts, results), never note
    /// bodies, so the log is safe to attach to a bug report.
    ///
    /// native: a browser build has no session-log file yet.
    #[cfg(feature = "native")]
    pub(crate) fn log_event(&self, event: &str, detail: &str) {
        let line = if detail.is_empty() {
            format!("{} {event}", conflict_stamp())
        } else {
            format!("{} {event} {detail}", conflict_stamp())
        };
        if let Some(parent) = self.log_path.parent()
            && fs::create_dir_all(parent).is_err()
        {
            return;
        }
        if let Ok(mut file) = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.log_path)
        {
            let _ = writeln!(file, "{line}");
        }
    }

    #[cfg(not(feature = "native"))]
    pub(crate) fn log_event(&self, _event: &str, _detail: &str) {}

    /// Log a verbose event only with `--trace-autosave`.
    pub fn trace_log(&self, event: &str, detail: &str) {
        if self.trace {
            self.log_event(event, detail);
        }
    }

    /// Log a successful vault open with counts and the synchronous scan time.
    fn log_open(&self, started: ScanTimer) {
        self.log_event(
            "open",
            &format!(
                "{} notes={} dirs={} skipped={} load_ms={:.1}",
                self.vault.root.display(),
                self.vault.notes.len(),
                self.vault.dirs.len(),
                self.vault.skipped_count(),
                started.elapsed_ms(),
            ),
        );
    }

    /// Log a failed save with the note key and the OS error, never its text.
    fn log_save_failure(&self, error: &io::Error) {
        let rel = self.selected_rel().unwrap_or("(no note)");
        self.log_event("save-failed", &format!("{rel}: {error}"));
    }

    /// Shared post-write bookkeeping: drop the recovery copy and trace the
    /// autosave tick with the note key only, never its text.
    fn after_save(&mut self, rel: &str) {
        self.clear_recovery(rel);
        // Write's save clears only the editor slot. The Kanban page has its
        // own file for the same note; validate it now rather than at its next
        // tick, so a crash just after this save cannot lose the card edit.
        let kanban_pending = self
            .kanban
            .as_ref()
            .is_some_and(|shown| shown.rel == rel && shown.dirty());
        if kanban_pending && let Err(e) = self.kanban_recovery_tick() {
            self.error = Some(could_not_persist_kanban_recovery(e));
        }
        self.trace_log("autosave", rel);
    }

    /// The newest `count` complete log lines (oldest first).
    ///
    /// native: no session-log file in a browser build.
    #[cfg(feature = "native")]
    #[must_use]
    pub fn log_tail(&self, count: usize) -> Vec<String> {
        let Ok(text) = fs::read_to_string(&self.log_path) else {
            return Vec::new();
        };
        let lines: Vec<&str> = text.lines().collect();
        lines[lines.len().saturating_sub(count)..]
            .iter()
            .map(|line| (*line).to_owned())
            .collect()
    }

    #[cfg(not(feature = "native"))]
    #[must_use]
    pub fn log_tail(&self, _count: usize) -> Vec<String> {
        Vec::new()
    }

    /// X-01 diagnostics shown in the Help overlay (and copied to the
    /// clipboard): build, vault counts, log path and the last five lines.
    #[must_use]
    pub fn diagnostics(&self) -> String {
        let mut out = format!(
            "Muninn {} · rune {}\nvault {} · {} notes · {} folders · {} skipped\nlog {}\n",
            env!("CARGO_PKG_VERSION"),
            RUNE_REV,
            self.vault.root.display(),
            self.vault.notes.len(),
            self.vault.folders().len(),
            self.vault.skipped_count(),
            self.log_path.display(),
        );
        let tail = self.log_tail(5);
        if tail.is_empty() {
            out.push_str("(no log lines yet)");
        } else {
            out.push_str("last log lines:\n");
            for line in tail {
                out.push_str(&line);
                out.push('\n');
            }
        }
        out
    }

    /// Idle seconds before autosave. Preferences may store any finite value in
    /// the documented range; the default is 0.55 s.
    #[must_use]
    pub fn autosave_delay(&self) -> f64 {
        if self.settings.autosave_delay.is_finite() {
            self.settings.autosave_delay.clamp(0.05, 10.0)
        } else {
            crate::settings::DEFAULT_AUTOSAVE_DELAY
        }
    }

    /// Startup scan duration, in milliseconds.
    #[must_use]
    pub fn load_ms(&self) -> f64 {
        self.load_ms
    }

    /// Focus the vault-path field in the Settings page's Vaults section.
    pub fn begin_vault_prompt(&mut self) {
        self.begin_inline_prompt();
        self.vault_field.replace_text("");
        self.vault_field.focused = true;
    }

    pub fn cancel_vault_prompt(&mut self) {
        self.vault_field.focused = false;
    }

    /// Open the path typed into [`State::vault_field`].
    pub fn submit_vault_path(&mut self) {
        let raw = self.vault_field.text.clone();
        if self.open_vault(&raw) {
            self.cancel_vault_prompt();
            self.close_settings();
        }
    }

    /// Create the typed folder when missing and open it as an empty vault.
    /// `Vault::load` already creates a missing root, so this is the same path
    /// as Open… with a name that tells the user what will happen.
    ///
    /// On a phone host with [`AppPrivateVaults`] the same field holds a vault
    /// *name*: the folder is created below the app-private parent, never at a
    /// path the person typed.
    pub fn submit_new_vault(&mut self) {
        let raw = self.vault_field.text.clone();
        let created = if self.app_private_vaults.is_some() {
            self.create_app_private_vault(&raw)
        } else {
            self.create_vault(&raw)
        };
        if created {
            self.cancel_vault_prompt();
            self.close_settings();
        }
    }

    /// Open a vault by a path typed by the user (`~` and `~/x` are expanded).
    pub fn open_vault(&mut self, raw: &str) -> bool {
        self.open_typed_vault(raw, TextKey::ErrorEnterVaultPath, false)
    }

    /// Create (when missing) and open a folder as a vault.
    pub fn create_vault(&mut self, raw: &str) -> bool {
        self.open_typed_vault(raw, TextKey::ErrorEnterNewVaultPath, true)
    }

    /// The shared body of Open and New: trim, refuse an empty field, then
    /// switch to the typed folder (natively, creating it first when asked).
    fn open_typed_vault(&mut self, raw: &str, empty: TextKey, create: bool) -> bool {
        let raw = raw.trim();
        if raw.is_empty() {
            self.error = Some(t(empty).to_owned());
            return false;
        }
        #[cfg(feature = "native")]
        {
            let path = expand_path(raw);
            if create && let Err(e) = fs::create_dir_all(&path) {
                self.error = Some(could_not_create_vault(e));
                return false;
            }
            self.switch_vault(path)
        }
        // Android and web keep one host-owned vault: no typed folder can
        // replace it, so a programmatic call must not switch to an OS folder.
        #[cfg(not(feature = "native"))]
        {
            let _ = (expand_path(raw), create);
            self.error = Some(t(TextKey::ErrorVaultFolderUnsupported).to_owned());
            false
        }
    }

    /// Install the phone host's app-private vault layout (#469).
    ///
    /// The presence of a layout is what makes Settings › Vaults draw the
    /// app-private list and the new-vault field instead of the desktop path
    /// card, so a host installs it before the first frame.
    pub fn install_app_private_vaults(&mut self, layout: AppPrivateVaults) {
        self.app_private_vaults = Some(layout);
    }

    /// The app-private vault layout, or `None` on desktop and web.
    #[must_use]
    pub fn app_private_vaults(&self) -> Option<&AppPrivateVaults> {
        self.app_private_vaults.as_ref()
    }

    /// The open vault's display name for the persistent chrome indicator.
    ///
    /// Derived per frame from the state, never cached: a SAF descriptor can
    /// change, an app-private vault's human name is its folder under the
    /// layout (not a directory walk), and the browser has one site-private
    /// vault.
    #[must_use]
    pub fn active_vault_name(&self) -> String {
        self.active_vault_name_for_storage(crate::view::vault_storage_mode(self))
    }

    /// Resolver behind [`Self::active_vault_name`], with an explicit storage
    /// mode so the browser branch stays testable in a native build.
    pub(crate) fn active_vault_name_for_storage(
        &self,
        storage: crate::view::VaultStorage,
    ) -> String {
        if let Some(uri) = self.saf_open.as_deref() {
            if let Some(vault) = self
                .settings
                .saf_vaults
                .iter()
                .find(|vault| vault.uri == uri)
            {
                let label = vault.label.trim();
                if !label.is_empty() {
                    return label.to_owned();
                }
            }
            return t(TextKey::SettingsVaultsSafUntitled).to_owned();
        }
        if let Some(layout) = self.app_private_vaults.as_ref() {
            let root = &self.vault.root;
            if root.as_path() == layout.default_root() || same_path(root, layout.default_root()) {
                return t(TextKey::SettingsVaultsPrivateDefault).to_owned();
            }
            return basename_or_path(root);
        }
        if storage == crate::view::VaultStorage::WebPrivate {
            return t(TextKey::SettingsVaultsWebName).to_owned();
        }
        basename_or_path(&self.vault.root)
    }

    /// The default vault followed by every named vault folder, sorted by name.
    ///
    /// The filesystem is the source of truth: a folder exists here because the
    /// person created it, whether or not this session ever opened it. The
    /// default is always listed so there is a visible way back to it.
    #[must_use]
    pub fn app_private_vault_list(&self) -> Vec<AppPrivateVault> {
        let Some(layout) = self.app_private_vaults.as_ref() else {
            return Vec::new();
        };
        let mut named = Vec::new();
        if let Ok(entries) = fs::read_dir(layout.parent()) {
            for entry in entries.flatten() {
                if !entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                    continue;
                }
                let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                    continue;
                };
                if name.starts_with('.') {
                    continue;
                }
                named.push(AppPrivateVault {
                    name: Some(name),
                    path: entry.path(),
                });
            }
        }
        named.sort_by_key(|vault| vault.name.as_deref().unwrap_or_default().to_lowercase());
        let mut vaults = vec![AppPrivateVault {
            name: None,
            path: layout.default_root().to_path_buf(),
        }];
        vaults.append(&mut named);
        vaults
    }

    /// Is `path` the vault that is open now?
    #[must_use]
    pub fn is_current_vault(&self, path: &Path) -> bool {
        same_path(&self.vault.root, path)
    }

    /// Switch to a vault the app-private layout owns.
    ///
    /// The ownership check is the phone's replacement for a typed path: a
    /// stale settings file or a caller cannot open an arbitrary OS folder
    /// through this surface.
    pub fn switch_app_private_vault(&mut self, path: &Path) -> bool {
        let Some(layout) = self.app_private_vaults.as_ref() else {
            return false;
        };
        if !layout.owns(path) || !path.is_dir() {
            self.error = Some(t(TextKey::ErrorVaultMissing).to_owned());
            return false;
        }
        self.switch_vault(path.to_path_buf())
    }

    /// Create `raw` as a named app-private vault, then open it.
    ///
    /// A name, not a path: separators, control characters and dot names are
    /// refused so the folder stays one directory below the layout's parent,
    /// and an existing name is never reused or emptied. A vault that fails to
    /// open is removed again, so a refused switch leaves no half-made folder.
    pub fn create_app_private_vault(&mut self, raw: &str) -> bool {
        let Some(layout) = self.app_private_vaults.as_ref().cloned() else {
            self.error = Some(t(TextKey::ErrorVaultFolderUnsupported).to_owned());
            return false;
        };
        let name = match private_vault_name(raw) {
            Ok(name) => name,
            Err(key) => {
                self.error = Some(t(key).to_owned());
                return false;
            }
        };
        let path = layout.parent().join(&name);
        if path.exists() {
            self.error = Some(t(TextKey::ErrorVaultNameTaken).to_owned());
            return false;
        }
        if let Err(error) = fs::create_dir_all(&path) {
            self.error = Some(could_not_create_vault(error));
            return false;
        }
        if self.switch_vault(path.clone()) {
            true
        } else {
            // Only an empty folder this call just made is removed.
            let _ = fs::remove_dir(&path);
            false
        }
    }

    /// Drop recent entries that are gone or outside the app-private layout.
    ///
    /// A vault deleted on disk must stop offering itself in Settings, and a
    /// path from a previous install must not survive into the phone's list.
    /// Returns whether the list changed; the caller saves settings.
    pub fn prune_recent_vaults(&mut self) -> bool {
        let Some(layout) = self.app_private_vaults.as_ref() else {
            return false;
        };
        let before = self.settings.recent_vaults.len();
        self.settings
            .recent_vaults
            .retain(|path| path.is_dir() && layout.owns(path));
        let changed = self.settings.recent_vaults.len() != before;
        if changed {
            self.save_settings();
        }
        changed
    }

    /// Replace the open vault, resetting the graph, history and recovery store.
    /// The old vault is only abandoned after the new one scans successfully and
    /// only when the current buffer is clean: switching must never silently
    /// discard an unresolved conflict or a save that failed.
    ///
    /// A folder is one kind of store: this is
    /// [`State::switch_vault_with_store`] over an
    /// [`FsStore`](muninn_core::FsStore), so both switches share the guards and
    /// the adoption tail instead of drifting apart.
    pub fn switch_vault(&mut self, root: PathBuf) -> bool {
        self.switch_vault_with_store(Arc::new(muninn_core::FsStore::new(root)))
    }

    /// Replace the open vault with one built over a caller-supplied store, the
    /// store-backed sibling of [`State::switch_vault`].
    ///
    /// This is the seam for a host whose vault is not a local folder: the
    /// browser's OPFS store today, a SAF tree in a later slice. It runs the same
    /// guards as [`State::switch_vault`] and then the same adoption tail —
    /// *including* re-keying the crash-recovery store, the lock high-water
    /// record and the unlock sessions — so no recovery copy or revision mark
    /// can bleed from the vault that was open into the one being installed.
    ///
    /// [`State::install_store`] deliberately keeps the old keying: it installs
    /// the bytes behind one root (a rescan, or a browser host's first load), it
    /// does not switch vaults.
    ///
    /// Returns `false` when a guard refuses the switch or the store cannot be
    /// opened; the old vault and its keyed records are then untouched.
    pub fn switch_vault_with_store(&mut self, store: Arc<dyn VaultStore>) -> bool {
        if !self.prepare_vault_switch() {
            return false;
        }
        let root = store.root().to_path_buf();
        let started = ScanTimer::now();
        match Vault::open(store) {
            Ok(vault) => {
                self.adopt_switched_vault(vault, started);
                true
            }
            Err(e) => {
                self.log_event("open-failed", &format!("{}: {e}", root.display()));
                self.error = Some(could_not_open_vault(e));
                false
            }
        }
    }

    /// The guards every explicit vault switch runs before the old vault is let
    /// go: flush, refuse a dirty buffer or an unsaved board/kanban, and drop a
    /// password prompt that belonged to the old vault. `self.error` explains a
    /// refusal.
    fn prepare_vault_switch(&mut self) -> bool {
        if !self.flush_or_refuse_with(TextKey::ErrorSaveNoteBeforeSwitch) {
            return false;
        }
        // C-01: parked dirty buffers belong to this vault; switching vaults
        // would drop them, so refuse until they are resolved too.
        if !self.parked_drafts.is_empty() {
            self.error = Some(t(TextKey::ErrorSaveNoteBeforeSwitch).to_owned());
            return false;
        }
        // The open board saves into the vault it came from, before that
        // vault is let go; a board that cannot be saved blocks the switch.
        if !self.save_board() {
            self.error = Some(t(TextKey::ErrorSaveBoardBeforeSwitch).to_owned());
            return false;
        }
        // Kanban slice 4: the same for unsaved kanban edits.
        if !self.save_kanban() {
            self.error = Some(t(TextKey::ErrorSaveKanbanBeforeSwitch).to_owned());
            return false;
        }
        // Per-note encryption (#134): a password prompt belongs to the vault
        // it was opened over, so it never outlives the switch.
        self.cancel_lock_prompt();
        true
    }

    /// The tail an explicit switch runs once the new vault scanned: adopt it,
    /// reset every surface that belonged to the old vault, and re-key the
    /// state-directory records to the new root.
    ///
    /// The re-keying is the part that must not be skipped: recovery copies and
    /// lock revisions are filed under a vault id derived from the root, and an
    /// unlocked session holds a key for a note in one vault.
    fn adopt_switched_vault(&mut self, vault: Vault, started: ScanTimer) {
        // A document import belongs to the vault that queued it; never let
        // its completion land in the successor vault.
        #[cfg(feature = "native")]
        self.cancel_imports_for_switch();
        // A successful explicit switch abandons any chunked startup scan
        // for the old vault; otherwise its completion would overwrite
        // the newly installed vault.
        self.scan = None;
        self.scan_started = None;
        self.restore_after_scan = None;
        self.scan_field.focused = false;
        self.vault = vault;
        self.clear_preview_images();
        // A switch replaces the bytes behind the read seam too (Android SAF,
        // OPFS, a folder): the new store must answer board and note reads for
        // its root, as a rescan or store install does in install_scanned_vault.
        crate::doc_sync::register_store(&self.vault.store());
        self.prune_note_lists();
        self.list_sidebar_boards();
        self.log_open(started);
        self.selected = None;
        self.selected_path = None;
        self.history.clear();
        self.history_index = 0;
        self.note_editors.clear();
        self.note_editors_order.clear();
        self.parked_drafts.clear();
        self.graph = Graph::new(&self.vault);
        self.graph_cards_changed();
        self.cam = Camera::new();
        self.graph_focus = None;
        self.graph_tag_hover = None;
        self.graph_hover = None;
        self.needs_fit = true;
        self.auto_fit = true;
        self.dragging = None;
        self.conflict = None;
        self.expected_disk = None;
        self.dirty_at = None;
        self.trash_undo = None;
        self.trash_open = false;
        self.trash_entries.clear();
        self.trash_return_editor = false;
        self.trash_return_search = false;
        self.history_browser = None;
        self.history_return_editor = false;
        self.history_return_search = false;
        self.pending_history_cleanup.clear();
        self.startup_error = None;
        self.error = None;
        self.welcome = false;
        self.broken_panel = false;
        let recovery = RecoveryStore::at(&self.state_home, &self.vault.root);
        self.recovered = recovery.scan();
        self.recovery = recovery;
        // Version history is keyed by the vault id, so a switch reopens it
        // under the new root's id and drops any browser open for the old one.
        self.history_backend = build_history_backend(&self.state_home, &self.vault.root);
        // Per-note encryption (#133): an unlocked note belongs to the
        // vault it was opened from, and its high-water record is that
        // vault's too.
        self.lock_sessions.clear();
        self.lock_revs = LockRevs::at(&self.state_home, &self.vault.root);
        self.sweep_locked_recovery();
        // #471: the switch in flight may be installing an Android folder
        // vault. Its synthetic root is the durable identity `last_vault` keeps
        // for the next launch, but it is not a local folder, so it stays out of
        // the recent-vault path list. Any other switch clears the folder-vault
        // marker.
        let saf = self.pending_saf.take();
        self.saf_open = saf.clone();
        let root = self.vault.root.clone();
        if saf.is_none() {
            self.settings.push_recent(&root);
        }
        self.settings.last_vault = Some(root);
        self.settings.selected_rel = None;
        // Boards belong to the vault: drop the old one's list, pick,
        // open board, remembered views and pending restore.
        self.clear_boards();
        self.refresh_boards();
        self.clear_kanban();
        let first = self.vault.notes.first().map(|note| note.id);
        if let Some(id) = first {
            self.load_note(id, false);
        } else {
            self.clear_open_note();
        }
        self.save_settings();
        self.refresh_watch();
        self.refresh_vault_index();
        // native: Settings › Sync belongs to the vault, not the window.
        #[cfg(feature = "native")]
        self.reflect_sync_binding();
        #[cfg(feature = "native")]
        self.resume_tailnet_host();
        #[cfg(feature = "ocr")]
        self.ocr_on_vault_switch();
    }

    /// The recent-vault MRU, newest first.
    #[must_use]
    pub fn recent_vaults(&self) -> &[PathBuf] {
        &self.settings.recent_vaults
    }

    /// Open the recent vault at `index` (as shown in Settings).
    pub fn open_recent_vault(&mut self, index: usize) -> bool {
        // Only the desktop build lets a person choose an OS folder. Android
        // and web vaults are host-owned; a stored path cannot be reopened.
        if !cfg!(feature = "native") {
            return false;
        }
        let Some(path) = self.settings.recent_vaults.get(index).cloned() else {
            return false;
        };
        self.switch_vault(path)
    }

    /// The Markdown inserted at the top of every new note. Empty (the
    /// default) keeps the plain `# Title` body.
    #[must_use]
    pub fn note_template(&self) -> &str {
        &self.settings.note_template
    }

    /// Persist a new default note template, clamped to 4096 characters. The
    /// settings textarea is kept in sync, so a pasted over-long value shows
    /// exactly what will be stored. Called after each edit; there is no Save
    /// button.
    pub fn set_note_template(&mut self, template: &str) {
        let template = clamp_note_template(template);
        if self.note_template_field.text != template {
            self.note_template_field.replace_text(template.as_str());
        }
        self.settings.note_template = template;
        self.save_settings();
    }

    // ---- v0.5: command palette ---------------------------------------------

    /// Is the palette open? (The field itself is `palette.is_some()`.)
    #[must_use]
    pub fn palette_open(&self) -> bool {
        self.palette.is_some()
    }

    /// The highlighted row, clamped to the current list.
    #[must_use]
    pub fn palette_selected(&self) -> usize {
        self.palette.as_ref().map_or(0, |palette| palette.selected)
    }

    /// Whether the selected note can open the Properties editor: a readable,
    /// unlocked plain note on Write/Read with no page or modal over it.
    fn can_edit_properties(&self) -> bool {
        self.mode.is_note_mode()
            && !self.settings_open
            && !self.help
            && !self.vault_index_open
            && !self.broken_panel
            && !self.trash_open
            && self
                .selected
                .and_then(|id| self.vault.notes.get(id))
                .is_some_and(|note| note.readable_source().is_some() && !note.is_locked())
    }

    /// The palette's current rows: actions and notes, searched by one query.
    ///
    /// An empty query deliberately shows only the fixed action list and notes
    /// opened this session (the history's newest entries), never the whole
    /// vault. Typing searches notes through [`State::search_results_for`], so
    /// titles rank above body-only matches, then the matching actions.
    #[must_use]
    pub fn palette_items(&self) -> Vec<PaletteItem> {
        self.palette_items_with_hits().0
    }

    /// The palette's action rows for the current note and mode, in order.
    fn palette_actions(&self, selected_note: Option<&muninn_core::Note>) -> Vec<PaletteAction> {
        let mut actions = PaletteAction::ALL.to_vec();
        // #240 slice 6e / #468: export/import exist only where a host
        // registered its archive destination (the browser's download, the
        // phone's SAF pickers, or desktop's native file dialogs), so a browser
        // tab that never mounted storage does not offer dead rows.
        if crate::vault_transfer::available() {
            actions.push(PaletteAction::ExportVault);
            actions.push(PaletteAction::ImportVault);
        }
        if self.can_convert_to_kanban() {
            actions.push(PaletteAction::ConvertToKanban);
        }
        if !self.pending_history_cleanup.is_empty() {
            actions.push(PaletteAction::RetryHistoryCleanup);
        }
        // The pin and copy rows live in ALL so the palette's fixed action order
        // stays stable, but a contextual command is only offered when valid.
        actions.retain(|action| match action {
            PaletteAction::TogglePin => selected_note.is_some(),
            PaletteAction::CopyNoteAsMarkdown => selected_note
                .is_some_and(|note| note.readable_source().is_some() && !note.is_locked()),
            PaletteAction::EditProperties => self.can_edit_properties(),
            PaletteAction::OpenHistory => selected_note.is_some() && self.history_backend.is_some(),
            _ => true,
        });
        // #433: Insert date/time are note commands, so they are offered only
        // on a note page with a readable note. Preview switches to Write;
        // Graph, Board and Kanban have no Write buffer to insert into.
        if self.mode.is_note_mode()
            && selected_note.is_some_and(|note| note.readable_source().is_some())
        {
            actions.push(PaletteAction::InsertDate);
            actions.push(PaletteAction::InsertTime);
            push_note_export_actions(&mut actions, selected_note);
        }
        // #134: lock/unlock is note-specific, so it is offered only while the
        // selected note can take it. A locked note that is unlocked in this
        // window can be locked again; only a locked note with no session asks
        // for its password.
        match selected_note {
            Some(note) if note.readable_source().is_none() => {
                actions.push(PaletteAction::UnlockNote);
            }
            Some(_) => actions.push(PaletteAction::LockNote),
            None => {}
        }
        actions
    }

    /// Palette rows plus the image-hit snapshot they index into, so a view
    /// build filters and builds snippets once instead of once per image row.
    pub(crate) fn palette_items_with_hits(
        &self,
    ) -> (Vec<PaletteItem>, Vec<muninn_core::AttachmentHit>) {
        if self.palette.is_none() {
            return (Vec::new(), Vec::new());
        }
        let query = self.palette_field.text.trim().to_lowercase();
        if self.template_picker {
            let items = self
                .template_notes()
                .into_iter()
                .filter(|(title, rel)| {
                    query.is_empty()
                        || title.to_lowercase().contains(&query)
                        || rel.to_lowercase().contains(&query)
                })
                .map(|(_, rel)| PaletteItem::Template(rel))
                .collect();
            return (items, Vec::new());
        }
        let selected_note = self.selected.and_then(|id| self.vault.notes.get(id));
        let actions = self.palette_actions(selected_note);
        // Kanban slice 3: every kanban note by name (the index caches which
        // notes are kanbans), filtered by the query like the actions.
        // Kanban is closed for a locked note (v1), even while this session
        // holds its plaintext; offering it would open nothing.
        let kanbans = self
            .vault
            .notes
            .iter()
            .filter(|note| {
                note.is_kanban() && !note.is_locked() && note.title.to_lowercase().contains(&query)
            })
            .map(|note| PaletteItem::Kanban(note.id));
        let mut items = Vec::new();
        let mut image_hits = Vec::new();
        if query.is_empty() {
            items.extend(actions.into_iter().map(PaletteItem::Action));
            items.extend(self.recent_note_ids().into_iter().map(PaletteItem::Recent));
            items.extend(kanbans);
        } else {
            items.extend(
                self.palette_note_ids(&query)
                    .into_iter()
                    .map(PaletteItem::Note),
            );
            image_hits = self.search_image_hits_for(&query);
            items.extend((0..image_hits.len()).map(PaletteItem::Image));
            items.extend(kanbans);
            items.extend(
                actions
                    .into_iter()
                    .filter(|action| action.matches(&query))
                    .map(PaletteItem::Action),
            );
        }
        (items, image_hits)
    }

    /// Notes matching a palette query: fuzzy title/path quick-open hits first,
    /// then structured search-v2 body/operator hits, with pinned matches ahead
    /// of the rest and duplicates dropped.
    fn palette_note_ids(&self, query: &str) -> Vec<usize> {
        if query.is_empty() {
            return Vec::new();
        }
        let mut seen = HashSet::new();
        let mut ids = Vec::new();
        for hit in self.vault.quick_open(query) {
            if seen.insert(hit.id) {
                ids.push(hit.id);
            }
        }
        for hit in self.vault.search_v2(query) {
            if seen.insert(hit.id) {
                ids.push(hit.id);
            }
        }
        let pinned: HashSet<usize> = self.pinned_note_ids().into_iter().collect();
        if !pinned.is_empty() {
            let (mut ahead, mut rest): (Vec<usize>, Vec<usize>) =
                ids.into_iter().partition(|id| pinned.contains(id));
            ahead.append(&mut rest);
            ids = ahead;
        }
        ids
    }

    /// Newest-first notes for the empty palette: pinned notes first, then the
    /// vault's persistent recent list, then this session's history, deduped.
    fn recent_note_ids(&self) -> Vec<usize> {
        let vault = self.current_vault_key();
        let persisted: Vec<usize> = self
            .settings
            .recents_for(&vault)
            .iter()
            .filter_map(|rel| self.note_by_rel(rel))
            .collect();
        let history = self
            .history
            .len()
            .checked_sub(1)
            .into_iter()
            .flat_map(|last| {
                self.history[..=self.history_index.min(last)]
                    .iter()
                    .rev()
                    .filter_map(|entry| self.note_at_path(&entry.path))
            });
        let mut seen = HashSet::new();
        self.pinned_note_ids()
            .into_iter()
            .chain(persisted)
            .chain(history)
            .filter(|id| seen.insert(*id))
            .take(PALETTE_RECENT_MAX)
            .collect()
    }

    /// Keep the highlight inside the current list and reset it when the query
    /// changes. `poll` calls this after the field has committed a character.
    pub fn palette_tick(&mut self) -> bool {
        if self.palette.is_none() {
            return false;
        }
        let mut changed = false;
        {
            let palette = self.palette.as_mut().expect("palette checked above");
            if palette.query != self.palette_field.text {
                palette.query.clone_from(&self.palette_field.text);
                palette.selected = 0;
                palette.reveal = true;
                changed = true;
            }
        }
        let len = self.palette_items().len();
        let palette = self.palette.as_mut().expect("palette checked above");
        if len == 0 {
            if palette.selected != 0 {
                palette.selected = 0;
                changed = true;
            }
        } else if palette.selected >= len {
            palette.selected = len - 1;
            changed = true;
        }
        changed
    }

    /// Up/Down: move the highlight by `delta`, wrapping at both ends.
    pub fn palette_step(&mut self, delta: isize) {
        self.palette_tick();
        let len = self.palette_items().len();
        if len == 0 {
            return;
        }
        let palette = self.palette.as_mut().expect("palette is open");
        palette.selected = (palette.selected as isize + delta).rem_euclid(len as isize) as usize;
        palette.reveal = true;
    }

    /// Offer the highlighted row to `poll` so it can scroll it into view.
    pub(crate) fn palette_take_reveal(&mut self) -> Option<String> {
        let palette = self.palette.as_mut()?;
        if !std::mem::take(&mut palette.reveal) {
            return None;
        }
        Some(format!("palette-item-{}", palette.selected))
    }

    /// Enter in the palette: run the highlighted row.
    pub fn palette_run(&mut self, tx: &mut rune::Tx) {
        self.palette_tick();
        let index = self.palette_selected();
        self.palette_run_index(index, tx);
    }

    /// Run the row at `index` (also used by pointer presses on a row).
    pub fn palette_run_index(&mut self, index: usize, tx: &mut rune::Tx) {
        let Some(item) = self.palette_items().get(index).cloned() else {
            return;
        };
        let palette_query = self.palette_field.text.clone();
        // Running a row is a navigation, not an Escape: do not hand the
        // keyboard back to the field that opened the palette. Rune may route
        // a queued shell chord after this handler, and restoring search focus
        // here would let that chord win over the new page's blur.
        self.dismiss_palette();
        match item {
            PaletteItem::Recent(id) | PaletteItem::Note(id) => self.open_note(id),
            PaletteItem::Action(action) => self.palette_run_action(action, tx),
            PaletteItem::Kanban(id) => self.open_kanban(id),
            PaletteItem::Image(index) => {
                if let Some(hit) = self
                    .search_image_hits_for(&palette_query)
                    .get(index)
                    .cloned()
                {
                    self.open_image_hit(&hit);
                }
            }
            PaletteItem::Template(rel) => self.begin_new_note_from_template(&rel),
        }
        // Rune rescues focus when the modal's field unmounts; a poll-time
        // `tx.blur()` is too early for that. Drop it here, in the key/press
        // handler, unless the chosen action deliberately took a text field.
        if !self.is_typing() {
            tx.blur();
        }
    }

    fn palette_run_action(&mut self, action: PaletteAction, tx: &mut rune::Tx) {
        if self.palette_run_plain_action(action) {
            return;
        }
        self.palette_run_tx_action(action, tx);
    }

    fn palette_run_plain_action(&mut self, action: PaletteAction) -> bool {
        match action {
            PaletteAction::OpenLocalGraph => self.open_local_graph(),
            PaletteAction::SwitchVault => {
                self.open_settings();
                // Only the native build has a path field to focus; elsewhere
                // the Vaults tab explains the host-owned vault instead.
                #[cfg(feature = "native")]
                self.begin_vault_prompt();
            }
            PaletteAction::OpenSettings => self.open_settings(),
            PaletteAction::OpenVaultIndex => self.open_vault_index(),
            PaletteAction::NewNote => self.new_note(),
            PaletteAction::TogglePreview => self.toggle_preview(),
            PaletteAction::ToggleGraph => self.toggle_graph(),
            PaletteAction::ToggleBoard => self.toggle_board(),
            PaletteAction::ToggleKanban => self.toggle_kanban(),
            PaletteAction::ToggleFocusMode => self.toggle_focus_mode(),
            PaletteAction::NewKanban => self.new_kanban(),
            PaletteAction::ConvertToKanban => self.convert_to_kanban(),
            PaletteAction::LockNote => {
                if let Some(id) = self.selected {
                    self.begin_lock_note(id);
                }
            }
            PaletteAction::UnlockNote => {
                if let Some(id) = self.selected {
                    self.begin_unlock_note(id);
                }
            }
            PaletteAction::InsertDate => crate::insert_date::insert_date(self),
            PaletteAction::InsertTime => crate::insert_date::insert_time(self),
            PaletteAction::EditProperties => {
                self.open_properties_edit();
            }
            PaletteAction::OpenDailyNote => self.open_daily_note(),
            PaletteAction::RetryHistoryCleanup => {
                self.retry_history_cleanup();
            }
            PaletteAction::NewFromTemplate => self.open_template_picker(),
            PaletteAction::TogglePin => {
                if let Some(id) = self.selected {
                    self.toggle_pin(id);
                }
            }
            PaletteAction::OpenHelp => self.open_help(),
            PaletteAction::OpenSettingsVaults => {
                self.open_settings_tab(crate::overlay::SettingsTab::Vaults);
            }
            PaletteAction::OpenSettingsEditor => {
                self.open_settings_tab(crate::overlay::SettingsTab::Editor);
            }
            PaletteAction::OpenSettingsAppearance => {
                self.open_settings_tab(crate::overlay::SettingsTab::Appearance);
            }
            _ => return false,
        }
        true
    }

    fn palette_run_tx_action(&mut self, action: PaletteAction, tx: &mut rune::Tx) {
        match action {
            // native: document import opens a desktop file dialog.
            #[cfg(feature = "native")]
            PaletteAction::ImportDocument => self.open_import_document(tx),
            PaletteAction::ExportVault => {
                // The host opens its own save target: a browser download or a
                // single-file SAF picker, both through the frame's transaction.
                self.export_vault(tx);
            }
            PaletteAction::ImportVault => {
                self.import_vault(tx);
            }
            PaletteAction::ToggleSidebar => {
                self.toggle_sidebar();
                if self.reduced_motion() {
                    tx.instant();
                }
            }
            PaletteAction::CopyNoteAsMarkdown => {
                self.copy_note_as_markdown(tx);
            }
            PaletteAction::ExportNoteMarkdown
            | PaletteAction::ExportNoteHtml
            | PaletteAction::OpenTrash
            | PaletteAction::OpenHistory => self.run_export_or_trash(action, tx),
            _ => {}
        }
    }

    fn run_export_or_trash(&mut self, action: PaletteAction, tx: &mut rune::Tx) {
        match action {
            PaletteAction::ExportNoteMarkdown => self.export_note_markdown(tx),
            PaletteAction::ExportNoteHtml => self.export_note_html(tx),
            PaletteAction::OpenTrash => self.open_trash(),
            PaletteAction::OpenHistory => self.open_history(),
            _ => {}
        }
    }

    /// Open the template picker as a modal palette listing `.md` notes under
    /// the configured templates folder. The palette's own input, arrows, Enter,
    /// click and Escape supply the picker's keyboard and pointer controls.
    pub fn open_template_picker(&mut self) {
        self.open_palette();
        self.template_picker = true;
        // Escape returns to the note editor when the picker sits over Write,
        // even when it was entered from the command palette's action list.
        if self.mode == Mode::Editor && self.selected.is_some() {
            self.palette_focus = (true, false);
        }
    }

    /// Copy the selected plain, unlocked note's Markdown to the clipboard.
    /// Locked notes are refused so their plaintext never reaches the clipboard
    /// from this action. Returns whether text was copied.
    pub fn copy_note_as_markdown(&mut self, tx: &mut rune::Tx) -> bool {
        let Some(id) = self.selected else {
            return false;
        };
        let Some(note) = self.vault.notes.get(id) else {
            return false;
        };
        if note.is_locked() || note.readable_source().is_none() {
            return false;
        }
        let text = self.editor.text.clone();
        tx.copy(text);
        self.notice = Some(t(TextKey::StatusNoteCopied).to_owned());
        true
    }

    /// Sanitise a note title into a safe export file name (`<stem>.<ext>`).
    ///
    /// Path separators, Windows-forbidden characters and control characters
    /// are stripped; trailing dots/spaces are trimmed; an empty result uses
    /// the catalogued fallback title.
    #[must_use]
    pub fn export_file_name(title: &str, extension: &str) -> String {
        let cleaned: String = title
            .chars()
            .filter(|ch| {
                !ch.is_control()
                    && !matches!(ch, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
            })
            .collect();
        let stem = cleaned.trim().trim_end_matches(['.', ' ']).trim();
        let stem = if stem.is_empty() || stem == "." || stem == ".." {
            t(TextKey::ExportFallbackTitle)
        } else {
            stem
        };
        format!("{stem}.{extension}")
    }

    /// The Markdown bytes exported for note `id`: its readable source, or an
    /// error key for a missing or locked-closed note.
    pub fn export_note_markdown_bytes(&self, id: usize) -> Result<Vec<u8>, TextKey> {
        note_export_bytes(&self.vault, id, EXPORT_MARKDOWN)
    }

    /// The offline single-file HTML document exported for note `id`, or an
    /// error key for a missing or locked-closed note.
    pub fn export_note_html_bytes(&self, id: usize) -> Result<Vec<u8>, TextKey> {
        note_export_bytes(&self.vault, id, EXPORT_HTML)
    }

    fn begin_export_note(&mut self, tx: &mut rune::Tx, spec: NoteExportSpec) {
        if !self.mode.is_note_mode() {
            self.notice = None;
            self.error = Some(t(TextKey::ErrorExportNoNote).to_owned());
            return;
        }
        let Some(id) = self.selected else {
            self.notice = None;
            self.error = Some(t(TextKey::ErrorExportNoNote).to_owned());
            return;
        };
        let Some(note) = self.vault.notes.get(id) else {
            self.notice = None;
            self.error = Some(t(TextKey::ErrorExportNoNote).to_owned());
            return;
        };
        if note.readable_source().is_none() {
            let key = if note.is_locked() {
                TextKey::ErrorExportLocked
            } else {
                TextKey::ErrorExportNoNote
            };
            self.notice = None;
            self.error = Some(t(key).to_owned());
            return;
        }
        // Export the current saved file: flush first and refuse over a conflict
        // or failed save, so the exported bytes match what the user sees.
        if !self.flush_or_refuse_with(TextKey::ErrorSaveNoteBeforeExport) {
            return;
        }
        let Some(note) = self.vault.notes.get(id) else {
            self.notice = None;
            self.error = Some(t(TextKey::ErrorExportNoNote).to_owned());
            return;
        };
        if note.readable_source().is_none() {
            self.notice = None;
            self.error = Some(t(TextKey::ErrorExportLocked).to_owned());
            return;
        }
        let title = note.title.clone();
        // Bind the export to this vault and this note before the picker opens:
        // a vault switch or a disk reload while the picker is pending must not
        // substitute a same-named note from another vault.
        let bytes = match note_export_bytes(&self.vault, id, spec) {
            Ok(bytes) => bytes,
            Err(key) => {
                self.notice = None;
                self.error = Some(t(key).to_owned());
                return;
            }
        };
        let file_name = Self::export_file_name(&title, spec.extension);
        let options = FileDialogOptions {
            title: t(spec.dialog_title).to_owned(),
            file_name: Some(file_name),
            ..Default::default()
        }
        .filter(t(spec.filter_label), spec.filter_extensions);
        tx.pick_save_file(options, move |state: &mut State, result, tx| {
            let handle = match result {
                Ok(Some(handle)) => handle,
                // The person closed the picker: nothing happened, say nothing.
                Ok(None) => return,
                Err(error) => {
                    eprintln!("muninn: the note export save picker failed: {error}");
                    state.notice = None;
                    state.error = Some(t(TextKey::ErrorExportNote).to_owned());
                    tx.instant();
                    return;
                }
            };
            match handle.write_bytes(&bytes) {
                Ok(()) => {
                    state.error = None;
                    state.notice = Some(t(spec.success_key).to_owned());
                    tx.instant();
                }
                Err(error) => {
                    eprintln!("muninn: could not write the exported note: {error}");
                    state.notice = None;
                    state.error = Some(t(TextKey::ErrorExportNote).to_owned());
                    tx.instant();
                }
            }
        });
    }

    /// Open Rune's save dialog and export the selected readable note as raw
    /// Markdown. Locked-closed notes are refused; an unlocked locked note
    /// exports its session plaintext overlay.
    pub fn export_note_markdown(&mut self, tx: &mut rune::Tx) {
        self.begin_export_note(tx, EXPORT_MARKDOWN);
    }

    /// Open Rune's save dialog and export the selected readable note as a
    /// single-file offline HTML document (attachment paths are vault-root-relative).
    pub fn export_note_html(&mut self, tx: &mut rune::Tx) {
        self.begin_export_note(tx, EXPORT_HTML);
    }

    /// Dismiss the first-run welcome banner without creating a note.
    pub fn dismiss_welcome(&mut self) {
        self.welcome = false;
    }

    /// M2 EDT-02: keep the live editor under the note being left. The clone
    /// shares Rune's immutable history, so the next `replace_text` on the live
    /// editor cannot erase the snapshot's undo stack.
    fn stash_editor(&mut self) {
        let Some(path) = self.selected_path.clone() else {
            return;
        };
        let mut snapshot = self.editor.clone();
        // Focus belongs to the window, not to a note parked in the cache.
        snapshot.focused = false;
        self.note_editors.insert(path.clone(), snapshot);
        self.note_editors_order.retain(|p| p != &path);
        self.note_editors_order.push(path);
        while self.note_editors_order.len() > NOTE_EDITOR_CAP {
            let oldest = self.note_editors_order.remove(0);
            self.note_editors.remove(&oldest);
        }
    }

    /// C-01: park the current dirty/conflicted editor buffer by path before
    /// navigating away. The buffer, its saved baseline, guarded-write identity
    /// and conflict travel together, so returning restores the exact draft
    /// even if the disk file changed meanwhile.
    fn park_current_draft(&mut self, path: PathBuf) {
        let locked = self
            .selected
            .and_then(|id| self.vault.notes.get(id))
            .is_some_and(|note| note.is_locked());
        let draft = ParkedDraft {
            text: self.editor.text.clone(),
            saved: self.saved.clone(),
            expected_disk: self.expected_disk,
            conflict: self.conflict.take(),
            dirty_at: self.dirty_at,
            locked,
            retained_recovery: false,
        };
        self.parked_drafts.insert(path, draft);
    }

    /// Take the snapshot for `path`, but only when its text still matches the
    /// bytes the vault is about to show. A mismatch means the file changed
    /// under us (external edit, conflict resolution, a discarded dirty buffer),
    /// so restoring the old stack would resurrect history for text that is no
    /// longer there.
    fn take_editor(&mut self, path: &PathBuf, source: &str) -> Option<TextEdit> {
        let snapshot = self.note_editors.remove(path)?;
        (snapshot.text == source).then_some(snapshot)
    }

    /// Move a parked snapshot when the open note itself is renamed or moved.
    fn rekey_editor(&mut self, from: Option<&PathBuf>, to: &PathBuf) {
        let Some(from) = from.filter(|old| *old != to) else {
            return;
        };
        if let Some(snapshot) = self.note_editors.remove(from) {
            self.note_editors.insert(to.clone(), snapshot);
            for path in &mut self.note_editors_order {
                if path.as_path() == from.as_path() {
                    *path = to.clone();
                }
            }
        }
        if let Some(draft) = self.parked_drafts.remove(from) {
            self.parked_drafts.insert(to.clone(), draft);
        }
    }

    /// Drop one note's snapshot (conflict reload or a closed note).
    fn forget_editor(&mut self, path: &PathBuf) {
        self.note_editors.remove(path);
        self.note_editors_order.retain(|p| p != path);
        self.parked_drafts.remove(path);
    }

    /// Drop snapshots whose files are no longer in the vault: deleted notes and
    /// paths left behind by a rename.
    fn prune_editors(&mut self) {
        let live: HashSet<PathBuf> = self.vault.notes.iter().map(|n| n.path.clone()).collect();
        self.note_editors.retain(|path, _| live.contains(path));
        self.note_editors_order.retain(|path| live.contains(path));
    }

    /// C-01: is `id`'s note holding a dirty/conflicted parked draft? A rename,
    /// move or delete of such a note is refused rather than orphaning the
    /// draft under its old path.
    fn parked_draft_blocks_note(&self, id: usize) -> bool {
        self.vault
            .notes
            .get(id)
            .is_some_and(|note| self.parked_drafts.contains_key(&note.path))
    }

    /// C-01: does any parked draft live inside `folder` (or the vault root)?
    fn parked_draft_blocks_folder(&self, folder: &str) -> bool {
        let folder = folder.trim_matches('/');
        let base = if folder.is_empty() {
            self.vault.root.clone()
        } else {
            self.vault.root.join(folder)
        };
        self.parked_drafts
            .keys()
            .any(|path| path.starts_with(&base))
    }

    /// Vault-relative paths of every parked draft, for sync protection and
    /// tests. Sorted so callers see a deterministic set.
    #[must_use]
    #[cfg(any(feature = "native", feature = "android-sync"))]
    pub(crate) fn parked_draft_rels(&self) -> Vec<String> {
        let mut rels: Vec<String> = self
            .parked_drafts
            .keys()
            .map(|path| {
                muninn_core::rel_path(path, &self.vault.root)
                    .unwrap_or_else(|| muninn_core::slash_path(path))
            })
            .collect();
        rels.sort();
        rels
    }

    /// Whether any dirty or conflicted buffer is currently parked.
    #[must_use]
    pub(crate) fn has_parked_drafts(&self) -> bool {
        !self.parked_drafts.is_empty()
    }

    fn remove_parked_draft_rel(&mut self, rel: &str) {
        let root = &self.vault.root;
        self.parked_drafts
            .retain(|path, _| muninn_core::rel_path(path, root).as_deref() != Some(rel));
    }

    fn parked_draft_for_rel(&self, rel: &str) -> Option<(PathBuf, ParkedDraft)> {
        self.parked_drafts
            .iter()
            .find(|(path, _)| muninn_core::rel_path(path, &self.vault.root).as_deref() == Some(rel))
            .map(|(path, draft)| (path.clone(), draft.clone()))
    }

    fn has_retained_recovery(&self, rel: &str) -> bool {
        self.parked_drafts.iter().any(|(path, draft)| {
            draft.retained_recovery
                && muninn_core::rel_path(path, &self.vault.root).as_deref() == Some(rel)
        })
    }

    /// Rebuild the banner rows from disk and merge every memory-only retained
    /// draft back in. A later successful recovery save must not make an earlier
    /// locked/failed draft unreachable to Dismiss or Restore.
    fn refresh_recovered_rows(&mut self) {
        let mut rows = self.recovery.scan();
        let ts = self.now.max(0.0) as u64;
        let retained: Vec<String> = self
            .parked_drafts
            .iter()
            .filter(|(_, draft)| draft.retained_recovery)
            .filter_map(|(path, _)| muninn_core::rel_path(path, &self.vault.root))
            .collect();
        for rel in retained {
            if !rows
                .iter()
                .any(|entry| entry.rel == rel && entry.slot == RecoverySlot::Editor)
            {
                rows.push(RecoveryEntry {
                    rel,
                    ts,
                    slot: RecoverySlot::Editor,
                });
            }
        }
        rows.sort_by(|a, b| {
            a.ts.cmp(&b.ts)
                .then_with(|| a.rel.cmp(&b.rel))
                .then_with(|| a.slot.cmp(&b.slot))
        });
        self.recovered = rows;
    }

    pub fn load_note(&mut self, id: usize, focus: bool) {
        if self.selected == Some(id) {
            // #372: a pick from the phone drawer loads the note behind it;
            // dismiss the drawer and the Links sheet so the page is actually on
            // screen.
            self.close_phone_surfaces_for_navigation();
            // Opening or switching notes is the next note action: a pending
            // Undo toast expires here (the file stays in the trash).
            self.trash_undo = None;
            if focus && self.mode == Mode::Editor {
                self.focus_editor();
            }
            return;
        }
        // C-01: try the normal guarded save first. If the buffer still cannot
        // be saved (pending conflict, IO failure, sync, locked note), refuse
        // plain note navigation; the one exception is the Kanban page's own
        // Save copy, which deliberately selects the new copy while parking the
        // dirty Write buffer for its original note.
        self.flush();
        let unresolved = self.dirty() || self.conflict.is_some();
        if unresolved {
            let target_shown_kanban = self.vault.notes.get(id).is_some_and(|note| {
                self.kanban
                    .as_ref()
                    .is_some_and(|shown| shown.rel == note.rel)
            });
            if !target_shown_kanban {
                self.error = Some(t(TextKey::ErrorSaveNoteBeforeRestore).to_owned());
                self.log_event("save-refused", "load-note refused: unsaved changes");
                return;
            }
        }
        // #372: a pick from the phone drawer loads the note behind it; dismiss
        // the drawer and the Links sheet so the page is actually on screen.
        self.close_phone_surfaces_for_navigation();
        // Opening or switching notes is the next note action: a pending Undo
        // toast expires here (the file stays in the trash).
        self.trash_undo = None;
        // Remember where the caret was in the note we are leaving before the
        // editor starts showing the next one.
        self.sync_history_caret();
        // M2 EDT-02: keep the note's text, caret and Rune undo stack for the
        // next visit. Stashing after `flush` means a successful autosave has
        // already made the snapshot match the file the vault will reload.
        self.stash_editor();
        let parked_unsaved = unresolved;
        if unresolved {
            let Some(path) = self.selected_path.clone() else {
                return;
            };
            self.park_current_draft(path);
            // Clear the active view so `load_note_at` can perform the swap;
            // the parked draft carries the conflict and dirty state instead.
            self.selected = None;
            self.selected_path = None;
            self.expected_disk = None;
            self.dirty_at = None;
            self.conflict = None;
        }
        self.load_note_at(id, focus);
        if parked_unsaved && self.error.is_none() {
            self.error = Some(t(TextKey::ErrorSaveNoteBeforeRestore).to_owned());
        }
        if let Some(path) = self.selected_path.clone() {
            self.record_history(path);
        }
    }

    /// The actual note swap, shared by [`State::load_note`] and history
    /// navigation. History-recording callers push afterwards; Back/Forward
    /// call this directly so moving through history does not rewrite it.
    fn load_note_at(&mut self, id: usize, focus: bool) {
        // C-01: an unresolved dirty buffer or pending conflict is never
        // replaced by a note swap. Callers flush first; this is the last guard
        // for same-note reloads and any future caller.
        if self.dirty() || self.conflict.is_some() {
            self.error = Some(t(TextKey::ErrorSaveNoteBeforeRestore).to_owned());
            return;
        }
        let note = &self.vault.notes[id];
        // Per-note encryption (#134): a locked note's readable text is the
        // session overlay when it has one. Without it the file on disk is the
        // envelope, which is not the note's text: the buffer starts empty and
        // the view shows the locked-note page instead of the editor.
        let (source, path) = (note.readable_source().map(str::to_owned), note.path.clone());
        if source.is_none() && self.parked_drafts.contains_key(&path) {
            self.error = Some(t(TextKey::ErrorSaveNoteBeforeRestore).to_owned());
            self.log_event(
                "save-refused",
                "load-note refused: parked draft belongs to a locked note",
            );
            return;
        }
        self.cancel_properties_edit();
        self.clear_complete();
        self.pending_heading = None;
        self.pending_top = false;
        // C-01: a dirty/conflicted draft parked from this path comes back with
        // its exact buffer, saved baseline, disk identity and conflict. A
        // locked note without a session refused above rather than dropping
        // its parked draft or showing it past the lock page.
        let parked = self
            .parked_drafts
            .remove(&path)
            .filter(|_| source.is_some());
        let restored_draft = parked.is_some();
        if let Some(draft) = parked {
            self.restore_parked_draft(id, &path, draft);
        } else if let Some(source) = source {
            self.restore_note_source(&path, source);
        } else {
            self.reset_locked_note_buffer(&path);
        }
        self.selected = Some(id);
        self.selected_path = Some(path);
        self.reveal = Some(id);
        // #303: Local draws the new note's neighbourhood as cards; Global's
        // labelled cards follow the new selection.
        self.graph_cards_changed();
        self.error = None;
        if !restored_draft {
            self.refresh_disk_state_after_load(id);
        }
        if focus && self.mode == Mode::Editor {
            self.focus_editor();
        }
        self.sync_kanban_after_load(id);
        // LIF-01: session restore is path-based, so record the note as soon as
        // it is showing. History navigation and recovery also land here.
        self.prune_note_lists();
        if let Some(rel) = self.vault.notes.get(id).map(|note| note.rel.clone()) {
            self.record_recent_note(&rel);
        }
        self.save_settings();
    }

    fn restore_parked_draft(&mut self, id: usize, path: &PathBuf, draft: ParkedDraft) {
        let snapshot = self
            .note_editors
            .remove(path)
            .filter(|snapshot| snapshot.text == draft.text);
        if let Some(mut snapshot) = snapshot {
            snapshot.focused = false;
            self.editor = snapshot;
        } else {
            self.editor.replace_text(draft.text.clone());
            self.editor.anchor = 0;
            self.editor.focus = 0;
        }
        self.saved = draft.saved;
        self.expected_disk = draft.expected_disk;
        self.dirty_at = draft.dirty_at;
        self.conflict = draft.conflict.map(|mut conflict| {
            conflict.note_id = id;
            conflict
        });
    }

    fn restore_note_source(&mut self, path: &PathBuf, source: String) {
        // M2 EDT-02: a revisited note comes back with its text, caret and
        // undo stack. Fresh or externally changed notes start with empty
        // history.
        if let Some(mut snapshot) = self.take_editor(path, &source) {
            snapshot.focused = false;
            self.editor = snapshot;
        } else {
            self.editor.replace_text(source.clone());
            // Open at the top; a new note moves the caret to its end when it is created.
            self.editor.anchor = 0;
            self.editor.focus = 0;
        }
        self.saved = source;
    }

    fn reset_locked_note_buffer(&mut self, path: &PathBuf) {
        // No plaintext in this session: the envelope must never reach the
        // buffer, and a parked snapshot would bring back the plaintext of
        // a session that already ended.
        self.forget_editor(path);
        self.editor = TextEdit::new("");
        self.saved.clear();
    }

    fn refresh_disk_state_after_load(&mut self, id: usize) {
        self.dirty_at = None;
        self.conflict = None;
        match self.vault.disk_state(id) {
            Ok(state) => self.expected_disk = Some(state),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                // The index still lists it but the file vanished. Surface
                // the same conflict the save path would, instead of
                // writing blind.
                self.expected_disk = None;
                self.conflict = Some(ConflictState {
                    note_id: id,
                    expected: None,
                    observed: None,
                    reason: ConflictReason::Deleted,
                });
                self.dirty_at = Some(CONFLICT_PAUSED);
            }
            Err(e) => {
                self.expected_disk = None;
                self.error = Some(could_not_read_note_state(e));
            }
        }
    }

    fn sync_kanban_after_load(&mut self, id: usize) {
        // Kanban slice 2: Back/Forward and reloads on the Kanban page show
        // the newly selected kanban, or keep the last one.
        if self.mode != Mode::Kanban {
            return;
        }
        // Per-note encryption (#134, v1): a locked note has nothing the
        // page may parse or save, so drop a board it was showing and do
        // not read this note. The lock page (or the empty state) shows.
        let rel = self.vault.notes[id].rel.clone();
        let readable = self.vault.notes[id].readable_source().is_some();
        if !readable {
            if self.kanban.as_ref().is_some_and(|shown| shown.rel == rel) {
                self.clear_kanban();
            }
        } else {
            self.refresh_kanban();
        }
    }

    pub fn open_from_list(&mut self, id: usize) {
        // #439: a note picked from the index (or the sidebar) leaves the page.
        self.close_vault_index();
        // #372: the drawer and sheet cover whatever the pick opens. Do this
        // before the kanban branch too, as that one returns without loading a
        // note.
        self.close_phone_surfaces_for_navigation();
        // Kanban slice 3 (F6): on the Kanban page a kanban note picked from
        // the list is shown there; any other note leaves it as below.
        if self.mode == Mode::Kanban
            && self
                .vault
                .notes
                .get(id)
                .is_some_and(|note| note.is_kanban() && !note.is_locked())
        {
            self.open_kanban(id);
            return;
        }
        // A note picked from the sidebar while Graph or Board is up opens in
        // Write, as the graph always has.
        if !self.mode.is_note_mode() {
            self.mode = Mode::Editor;
            self.camera_glide = None;
        }
        self.load_note(id, true);
    }

    /// A pick from the sidebar search (⌘K, then Enter or a click on a
    /// result). A kanban note opens on the Kanban page from any mode, with
    /// the keyboard on the page; any other note opens as from the list.
    pub fn open_from_search(&mut self, id: usize) {
        // #439: a search result is a real surface; the index page goes first.
        self.close_vault_index();
        // #372: a result picked from the drawer opens a kanban note without
        // going through `load_note`, so dismiss the phone surfaces here too.
        self.close_phone_surfaces_for_navigation();
        if self
            .vault
            .notes
            .get(id)
            .is_some_and(|note| note.is_kanban() && !note.is_locked())
        {
            self.open_kanban(id);
        } else {
            self.open_from_list(id);
        }
    }

    pub fn open_from_link(&mut self, id: usize) {
        self.load_note(id, self.mode == Mode::Editor);
    }

    pub fn open_note(&mut self, id: usize) {
        // #439: opening a note is a real surface; leave the page first.
        self.close_vault_index();
        self.mode = Mode::Editor;
        self.camera_glide = None;
        self.load_note(id, true);
    }

    pub fn select_graph_node(&mut self, id: usize) {
        // A pointer selection is also where the keyboard focus ring sits, and
        // the camera glides to the note instead of jumping there.
        self.graph_focus = Some(id);
        self.load_note(id, false);
        if self.scope == Scope::Local {
            // #544: selecting another note in Local scope swaps the visible
            // one-hop neighbourhood; ease to fit the new set (and keep
            // following if the card pack adjusts positions).
            self.needs_fit = true;
            self.auto_fit = true;
            self.smooth_fit = true;
            self.glide_graph_fit();
        } else {
            self.center_graph_on(id);
        }
    }

    // ---- M2 NAV-03: Back / Forward note history -----------------------------

    /// Save the live caret into the current history entry. Called before the
    /// editor loads another note (and before Back/Forward moves away).
    fn sync_history_caret(&mut self) {
        let Some(path) = self.selected_path.as_ref() else {
            return;
        };
        if let Some(entry) = self.history.get_mut(self.history_index)
            && &entry.path == path
        {
            entry.caret = floor_char_boundary(&self.editor.text, self.editor.focus);
        }
    }

    /// Push `path` as the newest history point.
    ///
    /// Consecutive visits to the same note collapse (a reload keeps its place),
    /// a new open drops the abandoned forward branch, and the list is capped at
    /// [`HISTORY_CAP`] entries.
    fn record_history(&mut self, path: PathBuf) {
        if let Some(entry) = self.history.get_mut(self.history_index)
            && entry.path == path
        {
            entry.caret = floor_char_boundary(&self.editor.text, self.editor.focus);
            return;
        }
        self.history.truncate(self.history_index + 1);
        self.history.push(HistoryEntry { path, caret: 0 });
        if self.history.len() > HISTORY_CAP {
            let excess = self.history.len() - HISTORY_CAP;
            self.history.drain(0..excess);
        }
        self.history_index = self.history.len() - 1;
    }

    /// Open the previous note in history. Returns false when there is none.
    pub fn back(&mut self) -> bool {
        self.navigate_history(-1)
    }

    /// Open the next note in history. Returns false when there is none.
    pub fn forward(&mut self) -> bool {
        self.navigate_history(1)
    }

    #[must_use]
    pub fn can_back(&self) -> bool {
        self.history.get(..self.history_index).is_some_and(|past| {
            past.iter()
                .any(|entry| self.note_at_path(&entry.path).is_some())
        })
    }

    #[must_use]
    pub fn can_forward(&self) -> bool {
        self.history
            .get(self.history_index + 1..)
            .is_some_and(|rest| {
                rest.iter()
                    .any(|entry| self.note_at_path(&entry.path).is_some())
            })
    }

    fn note_at_path(&self, path: &PathBuf) -> Option<usize> {
        self.vault
            .notes
            .iter()
            .find(|note| &note.path == path)
            .map(|note| note.id)
    }

    /// Move `delta` entries through history, skipping notes whose files are
    /// gone (a deleted note must not trap Back/Forward).
    fn navigate_history(&mut self, delta: isize) -> bool {
        if self.history.is_empty() {
            return false;
        }
        self.sync_history_caret();
        let len = self.history.len() as isize;
        let mut cursor = self.history_index as isize + delta;
        while (0..len).contains(&cursor) {
            let (path, caret) = {
                let entry = &self.history[cursor as usize];
                (entry.path.clone(), entry.caret)
            };
            if let Some(id) = self.note_at_path(&path) {
                if self.selected != Some(id) {
                    // C-01: flush before moving the history cursor or replacing
                    // the editor; a refused save leaves the current note,
                    // cursor and caret exactly where they were.
                    if !self.flush_or_refuse() {
                        return false;
                    }
                    self.history_index = cursor as usize;
                    // History lands on a note behind the vault index page; the
                    // page would cover the editor it just loaded.
                    self.close_vault_index();
                    self.stash_editor();
                    self.load_note_at(id, true);
                } else {
                    self.history_index = cursor as usize;
                }
                let caret = floor_char_boundary(&self.editor.text, caret);
                self.editor.anchor = caret;
                self.editor.focus = caret;
                return true;
            }
            cursor += delta;
        }
        false
    }

    // ---- M2 NAV-01: keyboard search results ---------------------------------

    /// The current search result order. Ranking stays title-first in
    /// [`Vault::search`]; this is only the id list the selection indexes into.
    ///
    /// M2 deliberately keeps the row subtitle (link counts / duplicate folder)
    /// instead of adding a body snippet: the sidebar is not query-aware enough
    /// to make an excerpt worth the extra rebuild work yet.
    #[must_use]
    pub fn search_results(&self) -> Vec<usize> {
        self.search_results_for(&self.search.text)
    }

    /// Drop the query typed into the phone drawer's search field.
    ///
    /// The drawer is the phone's whole notes surface, so its filter belongs to
    /// that surface: closing it must not leave a stale query behind to filter
    /// the next open. Desktop keeps its sidebar search through Escape and its
    /// own toggle, so this is a no-op there. The tag filter is a separate
    /// control and stays untouched.
    pub(crate) fn clear_drawer_search(&mut self) {
        if !self.compact() {
            return;
        }
        self.search.replace_text("");
        self.search_query.clear();
        self.search_selected = None;
    }

    /// #294: filter the sidebar's note list by a tag (without `#`). The
    /// summary row above the list names it and offers Clear; clicking a tag
    /// link in Read or a tag node in the graph calls this.
    ///
    /// Only one filter is active at a time: setting a tag clears the search
    /// field's text, just as a board tag chip closes Board Find.
    pub fn set_note_tag_filter(&mut self, tag: &str) {
        // #294: a tag click and a typed query never filter at once.
        self.search.replace_text("");
        self.search_query.clear();
        self.search_selected = None;
        self.note_tag_filter = Some(tag.trim().trim_start_matches('#').to_owned());
    }

    /// #294: drop the sidebar's tag filter and show the full folder list
    /// again. The Clear control calls this; Esc in the sidebar does not, just
    /// as Esc on the board leaves its filter alone.
    pub fn clear_note_tag_filter(&mut self) {
        self.note_tag_filter = None;
    }

    /// #294: the notes the sidebar lists. A tag filter supplies its cached
    /// note ids while the search field is empty; typed search still wins.
    #[must_use]
    pub fn sidebar_notes(&self) -> Vec<usize> {
        if let Some(tag) = &self.note_tag_filter
            && self.search.text.trim().is_empty()
        {
            return self.vault.notes_with_tag(tag).to_vec();
        }
        self.search_results()
    }

    /// Rank notes for an arbitrary query. A non-empty query uses the structured
    /// search-v2 index (operators, diacritics, ranked snippets); an empty one
    /// keeps the all-notes title order the sidebar has always shown.
    #[must_use]
    pub fn search_results_for(&self, query: &str) -> Vec<usize> {
        if query.trim().is_empty() {
            return self.vault.search("");
        }
        self.vault
            .search_v2(query)
            .into_iter()
            .map(|hit| hit.id)
            .collect()
    }

    /// Structured search-v2 hits (ids, snippets and highlight ranges) for a
    /// non-empty query. Empty returns no snippets.
    #[must_use]
    pub fn search_hits_for(&self, query: &str) -> Vec<muninn_core::SearchResult> {
        if query.trim().is_empty() {
            return Vec::new();
        }
        self.vault.search_v2(query)
    }

    /// Image hits for `query`. Empty when OCR is off or the cache is empty.
    #[must_use]
    pub fn search_image_hits_for(&self, query: &str) -> Vec<muninn_core::AttachmentHit> {
        #[cfg(feature = "ocr")]
        {
            if !self.settings.recognize_text_in_images || !self.ocr_search_ready {
                return Vec::new();
            }
            self.vault
                .search_attachments(query, &self.ocr_search, &self.ocr_hashes)
        }
        #[cfg(not(feature = "ocr"))]
        {
            let _ = query;
            Vec::new()
        }
    }

    /// Image hits for the sidebar query.
    #[must_use]
    pub fn search_image_hits(&self) -> Vec<muninn_core::AttachmentHit> {
        self.search_image_hits_for(&self.search.text)
    }

    /// Builds without OCR have no image cache, so an image hit cannot be opened.
    #[cfg(not(feature = "ocr"))]
    pub fn open_image_hit(&mut self, _hit: &muninn_core::AttachmentHit) {}

    /// Move the search highlight by `delta`, wrapping at both ends. The first
    /// Down selects the first row; the first Up selects the last.
    pub fn search_step(&mut self, delta: isize) {
        self.search_tick();
        let len = self.search_results().len() + self.search_image_hits().len();
        if len == 0 {
            self.search_selected = None;
            return;
        }
        let next = match self.search_selected {
            Some(index) if index < len => index as isize + delta,
            _ if delta < 0 => len as isize - 1,
            _ => 0,
        };
        self.search_selected = Some(next.rem_euclid(len as isize) as usize);
    }

    /// Enter in the search field: open the highlighted row, or the first
    /// result when nothing is highlighted.
    pub fn open_search_selected(&mut self) {
        self.search_tick();
        let results = self.search_results();
        let images = self.search_image_hits();
        let len = results.len() + images.len();
        if let Some(index) = self
            .search_selected
            .filter(|index| *index < len)
            .or(if len == 0 { None } else { Some(0) })
        {
            self.search_selected = Some(index);
            if index < results.len() {
                self.open_from_search(results[index]);
            } else {
                self.open_image_hit(&images[index - results.len()]);
            }
        }
    }

    /// Drop the highlight when the query changes. `poll` calls this once a
    /// frame, so typing (which runs after the key event) resets on the next
    /// frame instead of pointing at a row from the previous query.
    pub fn search_tick(&mut self) -> bool {
        if self.search_query == self.search.text {
            return false;
        }
        self.search_query.clone_from(&self.search.text);
        self.search_selected.take().is_some()
    }

    // ---- M2 EDT-01: find in the open note -----------------------------------

    /// Cmd/Ctrl+F: open the find bar, or refocus it when it is already open.
    ///
    /// Find works on the Write buffer. In Read (Preview) it switches to Write
    /// first, preserving any existing query/matches; Graph and Board also have
    /// no visible Write buffer, so they switch to Write too. A Kanban page has
    /// its own Find bar and never opens the note bar.
    pub fn open_find(&mut self) {
        if matches!(self.mode, Mode::Preview | Mode::Graph | Mode::Board) {
            self.set_mode(Mode::Editor);
        }
        if self.mode != Mode::Editor {
            return;
        }
        self.clear_complete();
        if let Some(find) = self.find.as_mut() {
            find.field.focused = true;
        } else {
            let mut field = TextEdit::new("");
            field.focused = true;
            self.find = Some(FindState {
                field,
                ..FindState::default()
            });
        }
        self.editor.focused = false;
        self.search.focused = false;
        self.find_tick();
    }

    /// Escape: close the bar, clear its highlight and hand typing back to the
    /// editor. A later Cmd/Ctrl+F reopens an empty bar (M2 keeps no query
    /// history).
    pub fn close_find(&mut self) {
        self.find = None;
        // In Kanban the note editor is not mounted: focusing it would leave
        // the page's arrows and Alt-arrows without a keyboard owner. Keep the
        // page focused instead; note modes return to Write as before.
        if self.mode == Mode::Kanban {
            self.set_text_focus(false, false);
        } else {
            self.set_text_focus(true, false);
        }
    }

    pub fn find_next(&mut self) {
        self.find_step(1);
    }

    pub fn find_prev(&mut self) {
        self.find_step(-1);
    }

    fn find_step(&mut self, delta: isize) {
        self.find_tick();
        let Some(find) = self.find.as_mut() else {
            return;
        };
        if find.matches.is_empty() {
            return;
        }
        let len = find.matches.len() as isize;
        find.index = (find.index as isize + delta).rem_euclid(len) as usize;
        let (start, end) = (find.matches[find.index], find.end[find.index]);
        self.editor.anchor = start;
        self.editor.focus = end;
    }

    /// Recompute matches when the query or the note's text changed.
    ///
    /// This runs from `poll` (once a frame, after the field has committed the
    /// typed character) rather than from the view, which only borrows `State`.
    /// That keeps a text edit and its match list in the same state object and
    /// avoids threading an owned match list through every sidebar rebuild.
    /// Returns true when something visible changed.
    pub fn find_tick(&mut self) -> bool {
        let Some(current) = self.find.as_ref() else {
            return false;
        };
        let query = current.field.text.clone();
        if query.trim().is_empty() && current.had_query {
            self.close_find();
            return true;
        }
        let Some(find) = self.find.as_mut() else {
            return false;
        };
        if query.trim().is_empty() {
            let changed = !find.matches.is_empty();
            find.query.clear();
            find.matches.clear();
            find.end.clear();
            find.index = 0;
            find.hay.clone_from(&self.editor.text);
            return changed;
        }
        find.had_query = true;
        if find.query == query && find.hay == self.editor.text {
            return false;
        }
        let (matches, ends) = find_matches(&self.editor.text, &query);
        find.query = query;
        find.hay.clone_from(&self.editor.text);
        find.matches = matches;
        find.end = ends;
        find.index = 0;
        if let Some((&start, &end)) = find.matches.first().zip(find.end.first()) {
            // Highlight by moving the editor's selection to the match.
            self.editor.anchor = start;
            self.editor.focus = end;
        }
        true
    }

    // ---- M2 EDT-03: wikilink completion -------------------------------------

    /// The text and caret autocomplete should follow: the kanban card editor
    /// when it is focused, otherwise the Write editor.
    fn completion_source(&self) -> Option<(String, usize, bool)> {
        if self.mode == Mode::Kanban && self.kanban_card.is_some() && self.kanban_card_field.focused
        {
            let text = self.kanban_card_field.text.clone();
            let caret = self.kanban_card_field.focus.min(text.len());
            return Some((text, caret, true));
        }
        if self.editor.focused && self.find.is_none() && self.selected.is_some() {
            let text = self.editor.text.clone();
            let caret = self.editor.focus.min(text.len());
            return Some((text, caret, false));
        }
        None
    }

    /// Detect an open `[[…` or `#…` at the caret, or refresh its candidate
    /// list.
    ///
    /// Runs from `poll` once a frame, like the find bar's match list, because
    /// the view only borrows `State`. The explicit Cmd+P picker is not
    /// detected here: its query is typed into the picker, not the note.
    /// A focused kanban card editor and the Write editor offer the same lists:
    /// `[[` notes and `#` tags. EDT-03's link list and #294's tag list are
    /// different unclosed marks, so they never open for one another.
    /// Returns true when something the user can see changed.
    pub fn complete_tick(&mut self) -> bool {
        if let Some(c) = &self.tag_complete {
            let open = c.open;
            let query = c.query.clone();
            let Some((text, caret, is_card)) = self.completion_source() else {
                self.tag_complete = None;
                return true;
            };
            // #294: the tag list follows its own editor, Write or a card,
            // exactly as EDT-03's link list does.
            if is_card != c.card {
                self.tag_complete = None;
                return true;
            }
            return match unclosed_tag(&text, caret) {
                Some((mark, current)) if mark == open => {
                    if current == query {
                        false
                    } else {
                        let items = self.vault.suggest_tags(&current, 8);
                        if items.is_empty() {
                            self.tag_complete = None;
                            return true;
                        }
                        if let Some(c) = self.tag_complete.as_mut() {
                            c.query = current;
                            c.items = items;
                            c.index = 0;
                        }
                        true
                    }
                }
                _ => {
                    self.tag_complete = None;
                    true
                }
            };
        }
        if let Some(c) = &self.complete {
            let Some(open) = c.open else {
                return false;
            };
            let card = c.card;
            let query = c.query.clone();
            let Some((text, caret, is_card)) = self.completion_source() else {
                self.complete = None;
                return true;
            };
            if is_card != card {
                self.complete = None;
                return true;
            }
            return match unclosed_link(&text, caret) {
                Some((mark, current)) if mark == open => {
                    if current == query {
                        false
                    } else {
                        let items = self.vault.suggest_links(&current, 8);
                        if items.is_empty() {
                            self.complete = None;
                            return true;
                        }
                        if let Some(c) = self.complete.as_mut() {
                            c.query = current;
                            c.items = items;
                            c.index = 0;
                        }
                        true
                    }
                }
                _ => {
                    self.complete = None;
                    true
                }
            };
        }
        let Some((text, caret, card)) = self.completion_source() else {
            return false;
        };
        if let Some((open, query)) = unclosed_link(&text, caret) {
            if self.complete_dismissed == Some((open, caret)) {
                return false;
            }
            self.complete_dismissed = None;
            let items = self.vault.suggest_links(&query, 8);
            if items.is_empty() {
                return false;
            }
            self.complete = Some(LinkComplete {
                open: Some(open),
                at: caret,
                query,
                items,
                index: 0,
                card,
            });
            return true;
        }
        // #294: Write completes tags too — only the insertion target differs.
        let Some((open, query)) = unclosed_tag(&text, caret) else {
            return false;
        };
        if self.tag_complete_dismissed == Some((open, caret)) {
            return false;
        }
        self.tag_complete_dismissed = None;
        let items = self.vault.suggest_tags(&query, 8);
        if items.is_empty() {
            return false;
        }
        self.tag_complete = Some(TagComplete {
            open,
            at: caret,
            query,
            items,
            index: 0,
            card,
        });
        true
    }

    /// Cmd/Ctrl+P: show the insert-link picker at the caret even without `[[`.
    /// This is deliberately not a command palette or feed search: it lists
    /// notes and inserts a wikilink.
    pub fn open_link_picker(&mut self) {
        if self.selected.is_none() {
            return;
        }
        // Inserting edits the note, so a picker opened from Read or Graph
        // returns to Write first.
        self.set_mode(Mode::Editor);
        self.find = None;
        self.focus_editor();
        let at = self.editor.focus.min(self.editor.text.len());
        let items = self.vault.suggest_links("", 8);
        self.complete = Some(LinkComplete {
            open: None,
            at,
            query: String::new(),
            items,
            index: 0,
            card: false,
        });
        self.complete_dismissed = None;
        self.tag_complete = None;
        self.tag_complete_dismissed = None;
    }

    /// Keys claimed while a completion or the picker is open. Up/Down move the
    /// highlight, Enter/Tab accept, Escape dismisses. Typing filters only in
    /// the explicit picker; in inline mode the note itself receives the text
    /// and `complete_tick` follows the query. The card editor's tag list
    /// shares these keys; only the accepted text differs (`#tag`).
    pub fn complete_key(&mut self, e: &KeyEvent) -> bool {
        let tag = self.tag_complete.is_some();
        let current_note = self
            .complete
            .as_ref()
            .and_then(|c| c.items.get(c.index).copied());
        let current_tag = self
            .tag_complete
            .as_ref()
            .and_then(|c| c.items.get(c.index))
            .cloned();
        if !tag && self.complete.is_none() {
            return false;
        }
        let picker = self.complete.as_ref().is_some_and(|c| c.open.is_none());
        // An inline list with no candidates is not drawn; do not claim keys
        // for it (typing `#zz` must not swallow Enter or arrows).
        let empty = if tag {
            current_tag.is_none()
        } else {
            current_note.is_none()
        };
        if !picker && empty {
            if tag {
                self.tag_complete = None;
            } else {
                self.complete = None;
            }
            return false;
        }
        match &e.key {
            Key::Escape => {
                self.dismiss_complete();
                true
            }
            Key::Enter | Key::Tab => {
                if tag {
                    if let Some(tag) = current_tag {
                        self.tag_complete_choose(&tag);
                    } else {
                        self.dismiss_complete();
                    }
                } else if let Some(id) = current_note {
                    self.complete_choose(id);
                } else {
                    self.dismiss_complete();
                }
                true
            }
            Key::Up => {
                self.complete_step(-1);
                true
            }
            Key::Down => {
                self.complete_step(1);
                true
            }
            Key::Backspace if picker => {
                if let Some(c) = self.complete.as_mut() {
                    c.query.pop();
                    c.index = 0;
                    let query = c.query.clone();
                    c.items = self.vault.suggest_links(&query, 8);
                }
                true
            }
            Key::Text(text) if picker && !e.mods.cmd && !e.mods.ctrl && !e.mods.alt => {
                if let Some(c) = self.complete.as_mut() {
                    c.query.push_str(text);
                    c.index = 0;
                    let query = c.query.clone();
                    c.items = self.vault.suggest_links(&query, 8);
                }
                true
            }
            _ => false,
        }
    }

    /// Move the highlighted suggestion, wrapping at both ends.
    pub fn complete_step(&mut self, delta: isize) -> bool {
        if let Some(c) = self.tag_complete.as_mut() {
            if c.items.is_empty() {
                return false;
            }
            let len = c.items.len() as isize;
            c.index = (c.index as isize + delta).rem_euclid(len) as usize;
            return true;
        }
        let Some(c) = self.complete.as_mut() else {
            return false;
        };
        if c.items.is_empty() {
            return false;
        }
        let len = c.items.len() as isize;
        c.index = (c.index as isize + delta).rem_euclid(len) as usize;
        true
    }

    /// Insert `[[stem]]` for `id`, replacing the open `[[query` or inserting at
    /// the picker's caret. Pointer clicks use this too. A completion opened
    /// from the kanban card editor inserts there instead of into Write.
    pub fn complete_choose(&mut self, id: usize) -> bool {
        let Some(c) = self.complete.take() else {
            return false;
        };
        let Some(note) = self.vault.notes.get(id) else {
            return false;
        };
        let text = format!("[[{}]]", note.stem());
        let card = c.card;
        let field = if card {
            &mut self.kanban_card_field
        } else {
            &mut self.editor
        };
        match c.open {
            Some(open) => {
                let caret = field.focus.min(field.text.len());
                field.set_selection(open.min(caret), caret);
                field.insert(&text);
            }
            None => {
                field.set_caret(c.at.min(field.text.len()));
                field.insert(&text);
            }
        }
        self.complete_dismissed = None;
        if !card {
            self.dirty_at.get_or_insert(self.now);
        }
        true
    }

    /// Insert `#tag`, replacing the typed `#query` in the editor that opened
    /// the list: the kanban card editor or Write (#294). The pointer uses this
    /// too. Escape leaves the typed `#` alone.
    pub fn tag_complete_choose(&mut self, tag: &str) -> bool {
        let Some(c) = self.tag_complete.take() else {
            return false;
        };
        let text = format!("#{}", tag.strip_prefix('#').unwrap_or(tag));
        let card = c.card;
        let field = if card {
            &mut self.kanban_card_field
        } else {
            &mut self.editor
        };
        let caret = field.focus.min(field.text.len());
        // The list opens wherever the caret is, which can be mid-token
        // (`#work` with the caret after `#wo`). Replace the token's whole
        // tail, not only the text before the caret, or `#work` becomes
        // `#workrk`.
        let tail = field.text[caret..]
            .find(|c: char| !muninn_core::is_tag_char(c))
            .map_or(field.text.len(), |len| caret + len);
        field.set_selection(c.open.min(caret), tail);
        field.insert(&text);
        // The accepted tag is a complete word at the caret. Rune f3e914e runs
        // the completion detector again in the same frame, so remember the
        // dismissal here as Escape does or the list reopens over `#work`.
        self.tag_complete_dismissed = Some((c.open, field.focus));
        if !card {
            self.dirty_at.get_or_insert(self.now);
        }
        true
    }

    /// Escape: close the list. Inline completion remembers where it was
    /// dismissed so the next frame does not immediately reopen it.
    pub fn dismiss_complete(&mut self) {
        if let Some(c) = self.tag_complete.take() {
            let caret = self
                .kanban_card_field
                .focus
                .min(self.kanban_card_field.text.len());
            self.tag_complete_dismissed = Some((c.open, caret));
        }
        if let Some(c) = self.complete.take()
            && let Some(open) = c.open
        {
            let caret = if c.card {
                self.kanban_card_field
                    .focus
                    .min(self.kanban_card_field.text.len())
            } else {
                self.editor.focus.min(self.editor.text.len())
            };
            self.complete_dismissed = Some((open, caret));
        }
    }

    /// Close both lists and forget where Escape dismissed them (a mode or
    /// note change, not a dismissal the next frame should honour).
    pub(crate) fn clear_complete(&mut self) {
        self.complete = None;
        self.complete_dismissed = None;
        self.tag_complete = None;
        self.tag_complete_dismissed = None;
    }

    pub fn focus_editor(&mut self) {
        self.dismiss_palette();
        // #134: a locked note that is not unlocked has no editor drawn (the
        // lock page replaces it). Focusing the hidden buffer would leave
        // `is_typing` true over the page and swallow the shell's chords.
        if self.selected.is_some_and(|id| {
            self.vault
                .notes
                .get(id)
                .is_some_and(|note| note.readable_source().is_none())
        }) {
            self.set_text_focus(false, false);
            return;
        }
        self.set_text_focus(true, false);
    }

    pub fn focus_search(&mut self) {
        self.clear_complete();
        self.dismiss_palette();
        self.reveal_sidebar();
        self.set_text_focus(false, true);
    }

    /// Clear both text-field focus flags in the same event as a shell blur.
    ///
    /// EDT-06: Escape made the runtime blur its focus, but `editor.focused`
    /// stayed true until the next frame, so the typing gate in `keys.rs` kept
    /// F2/Delete disabled. The editor's input handler calls this first.
    pub fn blur_text(&mut self) {
        self.set_text_focus(false, false);
    }

    /// One owner for the mutually exclusive editor/search focus flags.
    pub(crate) fn set_text_focus(&mut self, editor: bool, search: bool) {
        self.editor.focused = editor;
        self.search.focused = search;
    }

    /// M2 EDT-05: Enter inside the editor.
    ///
    /// An unclosed `[[` is closed first (`]]`, caret left inside), matching the
    /// completion flow that the user is still typing. Task list items continue
    /// with a fresh unchecked box and the same bullet/indentation, blockquotes
    /// continue with their `>` prefix, and ordinary Markdown list items
    /// continue their marker with the same indentation (numbered items advance
    /// by one); Enter on an empty marker removes it and ends the block.
    /// Everywhere else it inserts a plain newline, as Rune's plain field did
    /// before.
    pub fn editor_enter(&mut self) {
        let (anchor, focus) = self.editor.range();
        if anchor != focus {
            self.editor.insert("\n");
            return;
        }
        let caret = floor_char_boundary(&self.editor.text, focus);
        if unclosed_link(&self.editor.text, caret).is_some() {
            self.editor.insert("]]");
            self.editor.anchor = caret;
            self.editor.focus = caret;
            return;
        }
        let line_start = self.editor.text[..caret].rfind('\n').map_or(0, |at| at + 1);
        let line_end = self.editor.text[caret..]
            .find('\n')
            .map_or(self.editor.text.len(), |at| caret + at);
        let line = self.editor.text[line_start..line_end].to_owned();
        if enter_task_line(&mut self.editor, &line, line_start, line_end, caret)
            || enter_quote_line(&mut self.editor, &line, line_start, line_end, caret)
            || enter_list_line(&mut self.editor, &line, line_start, line_end, caret)
        {
            return;
        }
        self.editor.insert("\n");
    }

    /// M2 EDT-05: Tab indents by four spaces at the caret (replacing any
    /// selection) instead of moving focus out of the note.
    pub fn editor_tab(&mut self) {
        self.editor.insert("    ");
    }

    /// Shift+Tab outdents the caret's line by one level: a leading tab or up
    /// to four leading spaces, never below column zero. List items lose their
    /// marker indentation the same way.
    pub fn editor_shift_tab(&mut self) {
        let caret = floor_char_boundary(&self.editor.text, self.editor.focus);
        let line_start = self.editor.text[..caret].rfind('\n').map_or(0, |at| at + 1);
        let rest = &self.editor.text[line_start..];
        let remove_len = if rest.starts_with('\t') {
            1
        } else {
            rest.bytes().take_while(|&byte| byte == b' ').count().min(4)
        };
        if remove_len == 0 {
            return;
        }
        let remove_end = line_start + remove_len;
        let adjust = |pos: usize| -> usize {
            if pos >= remove_end {
                pos - remove_len
            } else if pos > line_start {
                line_start
            } else {
                pos
            }
        };
        let anchor = adjust(self.editor.anchor);
        let focus = adjust(self.editor.focus);
        self.editor.set_selection(line_start, remove_end);
        self.editor.insert("");
        let len = self.editor.text.len();
        self.editor.set_selection(anchor.min(len), focus.min(len));
    }

    /// #111: paste into the Write editor.
    ///
    /// A single http(s) URL over a non-empty selection replaces the selection
    /// with `[selection](url)`; rich clipboard text (HTML) becomes Markdown
    /// through `crate::paste::html_to_markdown`. Both land in
    /// `State.editor` as one undo step, so the ordinary autosave/`⌘S` path
    /// saves them. Returns `false` for anything else, leaving Rune's plain
    /// paste — and already-Markdown plain text — untouched.
    pub fn editor_paste(&mut self, content: &rune::ClipboardContent) -> bool {
        crate::paste::paste_into(&mut self.editor, content)
    }

    /// DES-03: one layout tick. Reduced motion does not animate the settle, so
    /// it runs the same steps in a quiet batch and paints only the frame that
    /// lands: the graph leaves its golden-angle seed spiral (which overlapped
    /// its cards) and reaches the same settled layout a normal settle reaches,
    /// without repainting the intermediate motion.
    ///
    /// When the resolved value turns off (the Settings choice, or the OS
    /// preference under System), the layout is reheated once. Without that, a
    /// vault over the dense-layout limit could stay dormant on its settled
    /// positions instead of taking the normal motion path again.
    pub(crate) fn graph_step(&mut self) -> bool {
        let reduced = self.reduced_motion();
        let resumed = self.graph_was_reduced && !reduced;
        self.graph_was_reduced = reduced;
        if reduced {
            // A reheat (entering the graph, a scope switch, a reset, a sync)
            // always starts the quiet schedule again. `heat` alone is not the
            // end marker: a small vault can reach zero heat and still spend a
            // few sub-pixel steps before its forces go quiet, and those must
            // finish before the one painted frame.
            if !self.graph.is_quiet() {
                self.graph_quiet_busy = true;
            }
            if !self.graph_quiet_busy {
                return false;
            }
            let batch = quiet_batch(self.graph.nodes.len());
            self.graph.settle_quietly(batch);
            if self.graph.is_quiet() {
                // The quiet settle just landed. The drawn card set owes its
                // #303 pack, and this is the one frame that paints the settled
                // layout; every earlier batched frame reported nothing.
                self.graph_quiet_busy = false;
                self.graph_cards_changed();
                return true;
            }
            return false;
        }
        self.graph_quiet_busy = false;
        if resumed {
            self.graph.reheat();
            self.graph_cards_changed();
        }
        self.graph.step()
    }

    /// Set the palette source and persist the choice. The theme button calls
    /// this (cycling through the sources); startup applies it before the first
    /// frame.
    pub fn set_theme(&mut self, theme: ThemeMode) {
        if self.theme == theme {
            // Still repaint: a pinned or followed palette may have changed
            // underneath (e.g. a system appearance flip), and the button is
            // the user's cue that the mode was confirmed.
            self.save_settings();
            return;
        }
        self.theme = theme;
        self.save_settings();
    }

    /// The accent from Settings. The resolved kit already paints with it; this
    /// mirror is only for the Settings swatches and state assertions.
    #[must_use]
    pub fn accent(&self) -> AccentChoice {
        self.settings.accent
    }

    /// Set and persist the accent. The next `view` resolves the chosen kit, so
    /// every palette source (OpenCode, follow-system and Omarchy) repaints.
    pub fn set_accent(&mut self, choice: AccentChoice) {
        self.accent = choice;
        self.settings.accent = choice;
        self.save_settings();
    }

    /// The spacing density from Settings › Appearance.
    #[must_use]
    pub fn density(&self) -> Density {
        self.settings.density
    }

    /// Set and persist the interface density, and repaint now.
    pub fn set_density(&mut self, density: Density) {
        self.settings.density = density;
        self.save_settings();
    }

    /// How Read mode presents frontmatter (Settings › Editor).
    #[must_use]
    pub fn properties_visibility(&self) -> PropertiesVisibility {
        self.settings.properties_visibility
    }

    /// Set and persist the Read properties visibility (#561).
    pub fn set_properties_visibility(&mut self, visibility: PropertiesVisibility) {
        if self.settings.properties_visibility == visibility {
            return;
        }
        self.settings.properties_visibility = visibility;
        self.save_settings();
    }

    /// Collapse or expand the Read properties section for this session (#561).
    pub fn toggle_properties_collapsed(&mut self) {
        self.properties_collapsed = !self.properties_collapsed;
    }

    /// Collapse or expand the Read links rail's Outline section for this session.
    pub fn toggle_outline_collapsed(&mut self) {
        self.outline_collapsed = !self.outline_collapsed;
    }

    /// Open the flat Properties editor for the selected readable note.
    ///
    /// Refuses locked notes (sealing a property edit again needs the lock flow)
    /// and notes outside Write/Read with a catalogued error in [`State::error`].
    pub fn open_properties_edit(&mut self) -> bool {
        self.menu = None;
        self.error = None;
        let Some(id) = self.selected else {
            self.error = Some(t(TextKey::PropertiesErrorNoNote).to_owned());
            return false;
        };
        if !self.mode.is_note_mode() {
            self.error = Some(t(TextKey::PropertiesErrorNoNote).to_owned());
            return false;
        }
        let Some(note) = self.vault.notes.get(id) else {
            self.error = Some(t(TextKey::PropertiesErrorNoNote).to_owned());
            return false;
        };
        if note.is_locked() {
            self.error = Some(t(TextKey::PropertiesErrorLocked).to_owned());
            return false;
        }
        if note.readable_source().is_none() {
            self.error = Some(t(TextKey::PropertiesErrorNoNote).to_owned());
            return false;
        }
        let rows = property_edit_rows(&self.editor.text);
        let has_rows = !rows.is_empty();
        let return_key = if self.mode == Mode::Preview && has_rows {
            Some("properties-edit-button".to_owned())
        } else if self.mode == Mode::Editor {
            Some("editor".to_owned())
        } else {
            None
        };
        let return_editor_focus = self.mode == Mode::Editor;
        if let Some(find) = self.find.as_mut() {
            find.field.focused = false;
        }
        self.editor.focused = false;
        self.search.focused = false;
        let mut edit = PropertiesEdit {
            id,
            rows,
            error: None,
            return_key,
            return_editor_focus,
            return_search_focus: false,
        };
        if let Some(row) = edit
            .rows
            .iter_mut()
            .find(|row| !row.read_only && !row.remove)
        {
            row.key.focused = true;
        }
        self.properties_edit = Some(edit);
        true
    }

    /// Escape or Cancel: close the Properties editor and restore text focus.
    pub fn cancel_properties_edit(&mut self) {
        let Some(edit) = self.properties_edit.take() else {
            return;
        };
        self.editor.focused = edit.return_editor_focus && self.mode == Mode::Editor;
        self.search.focused = edit.return_search_focus && self.mode.is_note_mode();
        self.error = None;
    }

    /// Whether the Properties editor modal is open.
    #[must_use]
    pub fn properties_edit_open(&self) -> bool {
        self.properties_edit.is_some()
    }

    /// Whether the open Properties modal has edits not yet saved.
    pub(crate) fn properties_edit_pending(&self) -> bool {
        let Some(edit) = self.properties_edit.as_ref() else {
            return false;
        };
        edit.rows.iter().any(|row| {
            if row.read_only {
                return false;
            }
            match row.original_key.as_deref() {
                Some(original) => {
                    row.remove || row.key.text != original || row.value.text != row.original_value
                }
                None => !row.key.text.is_empty() || !row.value.text.is_empty(),
            }
        })
    }

    /// The catalog key of the Properties editor's current inline error.
    #[must_use]
    pub fn properties_edit_error(&self) -> Option<TextKey> {
        self.properties_edit.as_ref().and_then(|edit| edit.error)
    }

    /// Number of rows currently shown in the Properties editor.
    #[must_use]
    pub fn property_row_count(&self) -> usize {
        self.properties_edit
            .as_ref()
            .map_or(0, |edit| edit.rows.len())
    }

    /// Whether row `index` is an unsupported read-only YAML shape.
    #[must_use]
    pub fn property_row_is_read_only(&self, index: usize) -> bool {
        self.properties_edit
            .as_ref()
            .and_then(|edit| edit.rows.get(index))
            .is_some_and(|row| row.read_only)
    }

    /// Original YAML text for a read-only row, if that is what `index` is.
    #[must_use]
    pub fn property_row_raw(&self, index: usize) -> Option<&str> {
        self.properties_edit
            .as_ref()
            .and_then(|edit| edit.rows.get(index))
            .filter(|row| row.read_only)
            .map(|row| row.raw.as_str())
    }

    /// Key and value text of row `index`, for tests and the modal view.
    #[must_use]
    pub fn property_row_text(&self, index: usize) -> Option<(String, String)> {
        self.properties_edit
            .as_ref()
            .and_then(|edit| edit.rows.get(index))
            .map(|row| (row.key.text.clone(), row.value.text.clone()))
    }

    /// Append an empty new-property row and focus its key field.
    pub fn add_property_row(&mut self) {
        let Some(edit) = self.properties_edit.as_mut() else {
            return;
        };
        for row in &mut edit.rows {
            row.key.focused = false;
            row.value.focused = false;
        }
        let mut key = TextEdit::new("");
        key.focused = true;
        edit.rows.push(PropertyEditRow {
            key,
            value: TextEdit::new(""),
            original_key: None,
            original_value: String::new(),
            read_only: false,
            raw: String::new(),
            remove: false,
        });
    }

    /// Append a new-property row with `key` and `value` already typed.
    pub fn add_property_row_with(&mut self, key: &str, value: &str) -> bool {
        if self.properties_edit.is_none() {
            return false;
        }
        self.add_property_row();
        self.set_property_row(self.property_row_count().saturating_sub(1), key, value)
    }

    /// Replace the key and value fields of row `index`. Read-only rows refuse.
    pub fn set_property_row(&mut self, index: usize, key: &str, value: &str) -> bool {
        let Some(edit) = self.properties_edit.as_mut() else {
            return false;
        };
        let Some(row) = edit.rows.get_mut(index) else {
            return false;
        };
        if row.read_only {
            return false;
        }
        row.key.replace_text(key);
        row.value.replace_text(value);
        row.key.focused = false;
        row.value.focused = false;
        true
    }

    /// Mark row `index` for removal, or restore a row already marked.
    pub fn set_property_row_removed(&mut self, index: usize, removed: bool) -> bool {
        let Some(edit) = self.properties_edit.as_mut() else {
            return false;
        };
        let Some(row) = edit.rows.get_mut(index) else {
            return false;
        };
        if row.read_only {
            return false;
        }
        row.remove = removed;
        true
    }

    /// Mark an editable row for removal (new rows disappear on Save).
    pub fn remove_property_row(&mut self, index: usize) -> bool {
        self.set_property_row_removed(index, true)
    }

    /// Restore a row previously marked for removal.
    pub fn restore_property_row(&mut self, index: usize) -> bool {
        self.set_property_row_removed(index, false)
    }

    fn fail_properties_edit(&mut self, key: TextKey) -> bool {
        self.error = Some(t(key).to_owned());
        if let Some(edit) = self.properties_edit.as_mut() {
            edit.error = Some(key);
        }
        false
    }

    /// Save the Properties editor: splice all changed rows into the current
    /// readable editor text with the core byte-preserving helpers, then write
    /// it once through the guarded atomic vault path.
    ///
    /// A clean or dirty editor buffer is handled the same way: the splice is
    /// applied to the current buffer text and saved once, so a dirty draft is
    /// never overwritten. Invalid keys, duplicate targets, unsupported shapes,
    /// a closed/opened lock state, a pending conflict, a running sync or a
    /// failed guarded write all leave the editor and the file untouched.
    fn property_edit_target_error(&self, id: usize) -> Option<TextKey> {
        if self.selected != Some(id) {
            return Some(TextKey::PropertiesErrorNoNote);
        }
        let Some(note) = self.vault.notes.get(id) else {
            return Some(TextKey::PropertiesErrorNoNote);
        };
        if note.is_locked() {
            return Some(TextKey::PropertiesErrorLocked);
        }
        if note.readable_source().is_none() {
            return Some(TextKey::PropertiesErrorNoNote);
        }
        if self.sync_running() {
            return Some(TextKey::PropertiesErrorSync);
        }
        if self.conflict.is_some() {
            return Some(TextKey::PropertiesErrorConflict);
        }
        None
    }

    fn write_property_edit(&mut self, id: usize, text: String) -> bool {
        let expected = match self.expected_disk {
            Some(state) => state,
            None => match self.vault.disk_state(id) {
                Ok(state) => {
                    self.expected_disk = Some(state);
                    state
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    self.raise_conflict(id, ConflictReason::Deleted, None);
                    return self.fail_properties_edit(TextKey::PropertiesErrorConflict);
                }
                Err(_) => {
                    return self.fail_properties_edit(TextKey::PropertiesErrorSaveFailed);
                }
            },
        };
        let preimage = self.history_preimage(id);
        match self.vault.write_note_if_unmodified(id, &text, expected) {
            Ok(true) => {
                self.record_history_preimage(preimage);
                let old_anchor = self.editor.anchor;
                let old_focus = self.editor.focus;
                self.editor.replace_text(text.clone());
                let len = self.editor.text.len();
                self.editor
                    .set_selection(old_anchor.min(len), old_focus.min(len));
                self.saved = text;
                self.last_save = Some(self.now);
                self.dirty_at = None;
                self.error = None;
                self.expected_disk = self.vault.disk_state(id).ok();
                self.graph.sync(&self.vault);
                self.graph_cards_changed();
                if let Some(rel) = self.selected_rel().map(str::to_owned) {
                    self.after_save(&rel);
                }
                self.refresh_watch();
                self.cancel_properties_edit();
                true
            }
            Ok(false) => {
                let observed = self.vault.disk_state(id).ok();
                self.raise_conflict(id, ConflictReason::Modified, observed);
                self.fail_properties_edit(TextKey::PropertiesErrorConflict)
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                self.raise_conflict(id, ConflictReason::Deleted, None);
                self.fail_properties_edit(TextKey::PropertiesErrorConflict)
            }
            Err(error) => {
                self.log_save_failure(&error);
                if let Some(edit) = self.properties_edit.as_mut() {
                    edit.error = Some(TextKey::PropertiesErrorSaveFailed);
                }
                self.error = Some(could_not_save(error));
                false
            }
        }
    }

    /// Save the Properties editor: splice all changed rows into the current
    /// readable editor text with the core byte-preserving helpers, then write
    /// it once through the guarded atomic vault path.
    ///
    /// A clean or dirty editor buffer is handled the same way: the splice is
    /// applied to the current buffer text and saved once, so a dirty draft is
    /// never overwritten. Invalid keys, duplicate targets, unsupported shapes,
    /// a closed/opened lock state, a pending conflict, a running sync or a
    /// failed guarded write all leave the editor and the file untouched.
    pub fn submit_properties_edit(&mut self) -> bool {
        let Some(edit) = self.properties_edit.as_ref() else {
            return false;
        };
        let id = edit.id;
        let specs: Vec<PropertyEditSpec> = edit
            .rows
            .iter()
            .map(|row| PropertyEditSpec {
                original_key: row.original_key.clone(),
                key: row.key.text.clone(),
                value: row.value.text.clone(),
                original_value: row.original_value.clone(),
                read_only: row.read_only,
                remove: row.remove,
            })
            .collect();
        if let Some(error) = self.property_edit_target_error(id) {
            return self.fail_properties_edit(error);
        }
        if let Some(error) = property_edit_validation_error(&specs) {
            return self.fail_properties_edit(error);
        }
        let text = match apply_property_edits(&specs, &self.editor.text) {
            Ok(text) => text,
            Err(error) => return self.fail_properties_edit(error),
        };
        if text == self.editor.text {
            self.cancel_properties_edit();
            return true;
        }
        self.write_property_edit(id, text)
    }

    /// Content spacing at the current density. Comfortable returns `base`
    /// unchanged, so the original layout stays byte-identical; touch targets,
    /// safe areas, reading widths and graph geometry must never use this.
    #[must_use]
    pub(crate) fn spaced(&self, base: f32) -> f32 {
        self.settings.density.spacing(base)
    }

    /// Open or close the Appearance › Language dropdown. The listbox is a root
    /// layer while this is true; a stale flag cannot reopen it on another tab.
    pub fn set_language_select_open(&mut self, open: bool) {
        self.language_select_open = open;
    }

    /// The Select's trigger press toggles its own listbox.
    pub fn toggle_language_select(&mut self) {
        self.language_select_open = !self.language_select_open;
    }

    /// Escape or an outside press dismisses the listbox.
    pub fn close_language_select(&mut self) {
        self.language_select_open = false;
    }

    /// The UI language choice from Settings (not the resolved language).
    #[must_use]
    pub fn ui_language(&self) -> LanguageChoice {
        self.settings.ui_language
    }

    /// Set and persist the UI language, and switch the running app now.
    ///
    /// `System` resolves through the OS locale (with English as the fallback);
    /// an explicit choice stays selected across restarts. The switch sets both
    /// language seams — the process default for the tray and any worker, and
    /// this thread's override for the UI, which is about to redraw — and
    /// already-selected copy in the tray is rebuilt (`sync_tray` only refreshes
    /// when the menu changed). Rune's text shaping follows the tag through
    /// `rune::text::set_language`; the next frame renders the new catalog.
    ///
    /// Rune at the pinned revision has no `rune::labels::set_locale` (it lands
    /// in a later revision), so Rune's own field and spellcheck menus stay
    /// English until the Rune pin moves. See `docs/i18n.md`.
    pub fn set_ui_language(&mut self, choice: LanguageChoice) {
        self.settings.ui_language = choice;
        let detected = self
            .detected_locale
            .get()
            .or_else(muninn_i18n::system_locale);
        self.apply_language(detected);
        // Cached status lines are built sentences: the old language must not
        // survive a switch. Recompute the ones whose inputs we still have.
        self.relocalize_cached_status();
        self.save_settings();
        // native: rebuild the tray menu now: its labels are catalog copy, and
        // the menu only changes when `sync_tray` sees different text.
        #[cfg(feature = "native")]
        self.sync_tray();
    }

    /// Probe Rune's OS locale once and, for a `System` language choice, apply
    /// it. Rune exposes the browser/OS preferred languages on hosts where the
    /// environment is empty (web and Android); the environment stays the
    /// fallback. Cached in a `Cell` so only the first frame pays for it.
    pub fn probe_system_locale(&self, cx: &mut rune::Cx<State>) {
        if self.locale_probed.replace(true) {
            return;
        }
        let detected = cx
            .locale()
            .and_then(muninn_i18n::LocaleTag::parse)
            .or_else(|| {
                cx.system_languages()
                    .iter()
                    .find_map(|tag| muninn_i18n::LocaleTag::parse(tag))
            })
            .or_else(muninn_i18n::system_locale);
        self.detected_locale.set(detected);
        if self.settings.ui_language == LanguageChoice::System {
            self.apply_language(detected);
        }
    }

    fn relocalize_cached_status(&mut self) {
        #[cfg(feature = "native")]
        self.relocalize_sync_status();
        #[cfg(feature = "android-sync")]
        self.relocalize_android_sync_status();
    }

    /// The sidebar's folder grouping for the current vault revision and
    /// filter. Reused across frames that change neither.
    pub fn sidebar_groups(&self, results: &[usize], filtering: bool) -> Vec<(String, Vec<usize>)> {
        let mut folders_hasher = std::collections::hash_map::DefaultHasher::new();
        std::hash::Hash::hash(&self.vault.folders(), &mut folders_hasher);
        let key = (
            self.vault.revision(),
            self.vault.notes.len(),
            std::hash::Hasher::finish(&folders_hasher),
        );
        let filter = filtering.then(|| {
            format!(
                "{}|{}",
                self.search.text,
                self.note_tag_filter.as_deref().unwrap_or("")
            )
        });
        if let Some((revision, len, folders, cached_filter, groups)) =
            &*self.sidebar_group_cache.borrow()
            && *revision == key.0
            && *len == key.1
            && *folders == key.2
            && *cached_filter == filter
        {
            return groups.clone();
        }
        let groups: Vec<(String, Vec<usize>)> = if filtering {
            self.vault.group_by_folder(results)
        } else {
            self.vault
                .folders()
                .into_iter()
                .map(|folder| {
                    let ids = self.vault.notes_in_folder(&folder);
                    (folder, ids)
                })
                .collect()
        };
        *self.sidebar_group_cache.borrow_mut() =
            Some((key.0, key.1, key.2, filter, groups.clone()));
        groups
    }

    /// Apply the saved language without writing settings back.
    ///
    /// [`State::new`]/[`State::with_settings`] call this before returning, and
    /// `muninn-app` calls it again in `init` before the tray and window exist.
    /// It never persists `System` as a tag: the saved file keeps the choice.
    pub fn apply_saved_language(&mut self) {
        self.apply_language(muninn_i18n::system_locale());
    }

    /// Resolve `self.settings.ui_language` against `detected` and set both
    /// language seams. Private because the public paths differ in persistence:
    /// [`State::set_ui_language`] writes the choice, [`State::apply_saved_language`]
    /// does not. Tests exercise [`LanguageChoice::resolve`] for the System path.
    fn apply_language(&self, detected: Option<LocaleTag>) {
        let lang = self.settings.ui_language.resolve(detected);
        muninn_i18n::set_process_lang(lang);
        muninn_i18n::set_lang(lang);
        // #160: shaping, CJK fallback and Rune's native menus follow the UI
        // language. The direction seam is wired here (all shipped packs are
        // LTR); no view sets `El::dir` yet, so layout is unchanged.
        rune::text::set_language(Some(lang.tag()));
        rune::labels::set_locale(lang.tag());
        rune::labels::set_direction(if lang.is_rtl() {
            rune::Direction::Rtl
        } else {
            rune::Direction::Ltr
        });
    }

    /// The Reduce motion choice from Settings (not the resolved value).
    #[must_use]
    pub fn reduce_motion(&self) -> ReduceMotion {
        self.settings.reduce_motion
    }

    /// Set the Reduce motion choice and persist it. Takes effect on the next
    /// frame: the layout stops stepping, a camera glide in flight lands, and
    /// Rune transitions (hover, selection, presence) stop travelling.
    pub fn set_reduce_motion(&mut self, mode: ReduceMotion) {
        self.settings.reduce_motion = mode;
        self.save_settings();
    }

    /// Whether motion is reduced right now: the single resolved value that the
    /// graph layout, the camera, graph press colours, Rune's own transitions
    /// (and the graph effects) all read. See [`ReduceMotion::resolve`] for how
    /// `MUNINN_REDUCED_MOTION`, the Settings choice and the OS preference
    /// combine.
    #[must_use]
    pub fn reduced_motion(&self) -> bool {
        self.settings
            .reduce_motion
            .resolve(self.reduced_motion_env, self.system_reduced_motion.get())
    }

    /// The graph effect preset (Settings › Graph). Read by the graph view when
    /// building edges and node borders, and by the FX compositor.
    #[must_use]
    pub fn graph_effects(&self) -> GraphEffects {
        self.settings.graph_effects
    }

    /// Set and persist the graph effect preset. Takes effect on the next frame:
    /// the graph view adds or drops its effect slots, so the picture changes
    /// without a restart.
    pub fn set_graph_effects(&mut self, effects: GraphEffects) {
        if self.settings.graph_effects == effects {
            return;
        }
        self.settings.graph_effects = effects;
        self.save_settings();
    }

    /// How strong the graph effects are (Settings › Graph). Read by the FX
    /// compositor, which scales the Electric preset and the delete burn by
    /// [`GraphEffectIntensity::scale`].
    #[must_use]
    pub fn effect_intensity(&self) -> GraphEffectIntensity {
        self.settings.graph_effect_intensity
    }

    /// Set and persist the graph effect intensity. Takes effect on the next
    /// frame: the graph view keeps its effect slots, so only their shape and
    /// glow change.
    pub fn set_effect_intensity(&mut self, intensity: GraphEffectIntensity) {
        if self.settings.graph_effect_intensity == intensity {
            return;
        }
        self.settings.graph_effect_intensity = intensity;
        self.save_settings();
    }

    /// #135: the live drawn rect of note `id`'s sidebar row, in window points.
    ///
    /// The row binds it with [`rune::El::drawn_rect_into`], which writes only
    /// when the rect moves (a scroll included) and runs no handler, so keeping
    /// every row's place current costs no view rebuild. Created on first use:
    /// a note whose row has never been drawn keeps the zero rect and gets no
    /// burn.
    pub(crate) fn note_row_rect(&self, id: usize) -> rune::Live<[f32; 4]> {
        self.note_row_rects
            .borrow_mut()
            .entry(id)
            .or_insert_with(|| rune::Live::new([0.0; 4]))
            .clone()
    }

    /// #135: where to burn note `id`'s sidebar row, if it is on screen.
    ///
    /// A delete that is not a graph node's (the notes sidebar on any page)
    /// burns the row the note left instead. The rect comes from the row's own
    /// last draw, so it follows the list's scroll and the sidebar's width; it
    /// is only used while the row is wholly inside the notes viewport and the
    /// folder/query that showed it still does, since a burn pinned at a stale
    /// point would light up over other chrome.
    fn sidebar_burn_rect(&self, id: usize) -> Option<[f32; 4]> {
        if !self.sidebar_visible() {
            return None;
        }
        let rect = self.note_row_rects.borrow().get(&id).map(rune::Live::get)?;
        let [x, y, w, h] = rect;
        if w < 1.0 || h < 1.0 {
            return None;
        }
        // The list only draws this row while its group is open and, for a
        // query, while the note matches it; otherwise the live rect is the
        // one from before the list moved on.
        let filtering = !self.search.text.trim().is_empty();
        let folder = self.vault.notes.get(id)?.folder();
        let shown = if filtering {
            self.search_results().contains(&id)
        } else {
            !self.is_collapsed(folder)
        };
        if !shown {
            return None;
        }
        let view = self.note_list_rect.get();
        let inside = x >= view[0] - 0.5
            && y >= view[1] - 0.5
            && x + w <= view[0] + view[2] + 0.5
            && y + h <= view[1] + view[3] + 0.5;
        inside.then_some(rect)
    }

    /// #135: the burn for note `id`'s sidebar row, if the row is on screen.
    ///
    /// `label` is the row's title, so the ghost fades the same words the list
    /// drew.
    fn note_row_burn(&self, id: usize, label: &str) -> Option<BurnMark> {
        let rect = self.sidebar_burn_rect(id)?;
        Some(BurnMark::over_row(
            rect,
            self.vault.notes.get(id)?.rel.clone(),
            label.to_owned(),
            self.now,
        ))
    }

    /// Per frame: retire the delete burn once its short life is over. Returns
    /// true while the burn is on screen (the view's slot data changes every
    /// frame, so the window must keep drawing).
    pub(crate) fn burn_tick(&mut self, now: f64) -> bool {
        match self.burn.as_ref() {
            Some(burn) if burn.alive(now) => true,
            Some(_) => {
                self.burn = None;
                true
            }
            None => false,
        }
    }

    /// Record the OS reduce-motion preference. `view` calls this every frame
    /// with what Rune reports; a host without a Rune view may call it too.
    pub fn set_system_reduced_motion(&self, reduced: bool) {
        self.system_reduced_motion.set(reduced);
    }

    /// Record the host's safe-area insets, software-keyboard overlap and
    /// pointer posture. `view` calls this every frame before building the
    /// tree; the cells let widget builders read them with only `&State`.
    pub fn set_insets(&self, safe: [f32; 4], keyboard: f32, touch: bool) {
        self.safe_area.set(safe);
        self.keyboard_inset.set(keyboard);
        self.touch.set(touch);
    }

    /// Advance the theme button's cycle. With no Omarchy palette, Omarchy is
    /// indistinguishable from System, so it is skipped: System → Dark →
    /// Light → System.
    pub fn cycle_theme(&mut self) {
        let omarchy = crate::omarchy::available(self);
        self.set_theme(self.theme.next_visible(omarchy));
    }

    /// The Omarchy palette file that `poll` watches. Overridable in tests and
    /// by `MUNINN_OMARCHY_COLORS` (which `crate::omarchy::colors_path` reads
    /// once at startup); a test points this at a fixture file instead.
    pub fn set_omarchy_path(&mut self, path: PathBuf) {
        self.omarchy_path = path;
    }

    /// Never look up the shared Omarchy palette (tests, embedded use).
    pub fn disable_omarchy_theme(&mut self) {
        self.omarchy_disabled = true;
    }

    /// `poll` hook: cheap mtime/length check, then content-hash compare.
    /// Returns true when the palette content actually changed, so the theme
    /// switch is a visible change (`omarchy-theme-set` rewrites the file).
    /// The first check only adopts the current signature as the baseline:
    /// first paint reads the file fresh anyway, so boot is not a "change"
    /// (and must not wake the window for `poll`'s callers).
    pub fn omarchy_tick(&mut self) -> bool {
        if self.omarchy_disabled || self.theme != ThemeMode::Omarchy {
            return false;
        }
        let (mtime, len, hash) = crate::omarchy::signature(&self.omarchy_path);
        if self.omarchy_mtime.is_none() && self.omarchy_len == 0 && self.omarchy_rev == 0 {
            self.omarchy_mtime = mtime;
            self.omarchy_len = len;
            self.omarchy_rev = hash;
            return false;
        }
        if mtime == self.omarchy_mtime && len == self.omarchy_len {
            return false;
        }
        self.omarchy_mtime = mtime;
        self.omarchy_len = len;
        if hash == self.omarchy_rev {
            // Some tools rewrite the file with identical bytes; nothing to show.
            return false;
        }
        self.omarchy_rev = hash;
        true
    }

    /// Fit the visible nodes without giving up the "follow the layout" mode.
    /// Returns true when the camera pan/zoom actually changed beyond a
    /// sub-pixel threshold, so pollers can report only visible changes.
    /// The threshold absorbs the layout's invisible spring-vs-separation
    /// creep (a few thousandths of a point per step).
    pub fn refit(&mut self) -> bool {
        self.refit_with(false)
    }

    /// The auto-fit path: retarget a running glide instead of snapping, so a
    /// scope switch eases into its final framing as the layout settles.
    pub(crate) fn refit_glide(&mut self) -> bool {
        self.refit_with(true)
    }

    /// Insets `[left, top, right, bottom]` covered by the graph's chrome:
    /// top controls/search/stats and the bottom info card/hint. The top is
    /// measured from the rects those elements last drew into their `Live`s, so
    /// wrapped desktop controls and the phone's two rows are exact. The bottom
    /// reserves the tallest info card across densities, keeping density a
    /// chrome-spacing preference instead of moving the framed graph.
    #[must_use]
    pub fn graph_fit_insets(&self) -> [f32; 4] {
        let canvas = self.graph_canvas_rect.get();
        if canvas[2] <= 0.0 || canvas[3] <= 0.0 {
            return [0.0; 4];
        }
        let canvas_right = canvas[0] + canvas[2];
        let overlaps_x = |r: [f32; 4]| {
            r[2] > 0.0 && r[3] > 0.0 && r[0] < canvas_right && r[0] + r[2] > canvas[0]
        };
        let mut top = 0.0_f32;
        let mut consider_top = |r: [f32; 4]| {
            if overlaps_x(r) {
                top = top.max(r[1] + r[3] - canvas[1]);
            }
        };
        consider_top(self.graph_controls_rect.get());
        if self.compact() {
            consider_top(self.graph_search_rect.get());
        } else {
            consider_top(self.graph_stats_rect.get());
        }
        let has_info = self.selected.is_some() || self.graph_tag_hover.is_some();
        let text = self.system_text_scale.get().clamp(1.0, 2.0);
        let bottom: f32 = if has_info {
            if self.compact() {
                156.0 + (text - 1.0) * 52.0
            } else if self.touch_chrome() {
                190.0 + (text - 1.0) * 100.0
            } else {
                164.0 + (text - 1.0) * 92.0
            }
        } else if self.compact() {
            0.0
        } else {
            40.0
        };
        let max_inset = (canvas[3] - 40.0).max(0.0);
        let top = top.clamp(0.0, max_inset);
        let bottom = bottom.clamp(0.0, (max_inset - top).max(0.0));
        [0.0, top, 0.0, bottom]
    }

    fn refit_with(&mut self, smooth: bool) -> bool {
        let before = (self.cam.pan(), self.cam.zoom());
        let visible = self.visible_nodes();
        let insets = self.graph_fit_insets();
        self.graph_fit_inset_applied = insets;
        if let Some(bounds) = self.graph.bounds(&visible) {
            let target = GraphCamera::fitted_to_inset(bounds, self.canvas, insets)
                .or_else(|| GraphCamera::fitted_to(bounds, self.canvas));
            if let Some(target) = target {
                if smooth {
                    self.ease_camera_to(target);
                } else {
                    self.cam.set(target.pan(), target.zoom());
                }
            }
        }
        self.needs_fit = false;
        let after = (self.cam.pan(), self.cam.zoom());
        (before.0[0] - after.0[0]).abs() > 0.5
            || (before.0[1] - after.0[1]).abs() > 0.5
            || (before.1 - after.1).abs() > 0.005
    }

    pub fn fit_graph(&mut self) {
        self.auto_fit = false;
        self.refit();
    }

    pub fn reset_graph(&mut self) {
        self.graph.reset();
        // #303: new positions settle under the same drawn set.
        self.graph_cards_changed();
        self.needs_fit = true;
        self.auto_fit = true;
        self.smooth_fit = false;
    }

    /// M3 GRP-02: graph-only keyboard commands. Kept on `State` so the window
    /// shortcut table stays a table and the canvas's keys are testable without
    /// a window.
    pub fn graph_key(&mut self, e: &KeyEvent) -> bool {
        if self.mode != Mode::Graph || e.mods.cmd || e.mods.ctrl || e.mods.alt {
            return false;
        }
        match &e.key {
            Key::Left => self.graph_focus_step(-1.0, 0.0),
            Key::Right => self.graph_focus_step(1.0, 0.0),
            Key::Up => self.graph_focus_step(0.0, -1.0),
            Key::Down => self.graph_focus_step(0.0, 1.0),
            Key::Enter => {
                let Some(id) = self.graph_focus else {
                    return false;
                };
                if self.selected == Some(id) {
                    // The focused note is already open: Enter brings it back
                    // to the centre with a glide instead of reloading it and
                    // leaving the graph.
                    self.center_graph_on(id);
                } else {
                    self.open_note(id);
                }
            }
            Key::Text(t) => match t.as_str() {
                "+" | "=" => self.zoom_graph(1.25),
                "-" | "_" => self.zoom_graph(0.8),
                "0" | "f" | "F" => self.fit_graph(),
                "i" | "I" => self.toggle_graph_isolate(),
                _ => return false,
            },
            _ => return false,
        }
        true
    }

    /// Move the focus ring to the nearest visible node in a screen direction.
    ///
    /// The score is squared distance plus twice the squared sideways offset,
    /// so a modestly farther but on-axis node wins over a near off-axis one.
    /// Ties go to the lower note id. With no node in that half-plane (e.g.
    /// Left from the leftmost node) the stable sorted order wraps instead, as
    /// documented in the README.
    pub fn graph_focus_step(&mut self, dx: f32, dy: f32) {
        let visible = self.visible_notes();
        if visible.is_empty() {
            self.graph_focus = None;
            return;
        }
        let current = self
            .graph_focus
            .filter(|id| visible.contains(id))
            .or_else(|| self.selected.filter(|id| visible.contains(id)));
        let Some(current) = current else {
            self.graph_focus = Some(visible[0]);
            self.graph_cards_changed();
            return;
        };
        let Some(origin) = self.graph.node(current).map(|node| node.pos) else {
            self.graph_focus = Some(visible[0]);
            self.graph_cards_changed();
            return;
        };
        let mut best: Option<(f32, usize)> = None;
        for &id in &visible {
            if id == current {
                continue;
            }
            let Some(node) = self.graph.node(id) else {
                continue;
            };
            let ddx = node.pos[0] - origin[0];
            let ddy = node.pos[1] - origin[1];
            let along = ddx * dx + ddy * dy;
            if along <= 0.5 {
                continue;
            }
            let sideways = (ddx * dy - ddy * dx).abs();
            let score = ddx * ddx + ddy * ddy + 2.0 * sideways * sideways;
            let better = match best {
                None => true,
                Some((best_score, best_id)) => match score.total_cmp(&best_score) {
                    std::cmp::Ordering::Less => true,
                    std::cmp::Ordering::Equal => id < best_id,
                    std::cmp::Ordering::Greater => false,
                },
            };
            if better {
                best = Some((score, id));
            }
        }
        let next = if let Some((_, id)) = best {
            id
        } else {
            let mut sorted = visible;
            sorted.sort_unstable();
            let index = sorted.binary_search(&current).unwrap_or(0);
            let step = if dx + dy < 0.0 { sorted.len() - 1 } else { 1 };
            sorted[(index + step) % sorted.len()]
        };
        self.graph_focus = Some(next);
        self.graph_cards_changed();
        self.keep_graph_focus_visible();
    }

    /// Glide the camera so `id` is comfortably on screen (zooming in to at
    /// least 0.9, never out). Reduced motion snaps at once.
    pub fn center_graph_on(&mut self, id: usize) {
        let Some(pos) = self.graph.node(id).map(|node| node.pos) else {
            return;
        };
        let target = self.cam.inner().focused_on(pos, self.canvas, 0.9);
        self.glide_camera_to(target);
    }

    /// Ease the camera toward a fit of the visible notes, used when the scope
    /// or the visible set changes without a layout reset.
    pub(crate) fn glide_graph_fit(&mut self) {
        let visible = self.visible_nodes();
        let Some(bounds) = self.graph.bounds(&visible) else {
            return;
        };
        let insets = self.graph_fit_insets();
        self.graph_fit_inset_applied = insets;
        let target = GraphCamera::fitted_to_inset(bounds, self.canvas, insets)
            .or_else(|| GraphCamera::fitted_to(bounds, self.canvas));
        if let Some(target) = target {
            self.ease_camera_to(target);
        }
    }

    /// Start a camera glide to `target`, or land it at once when motion is
    /// reduced, the graph is not on screen, or there is nowhere to go. Explicit
    /// navigation (a click, search reveal or scope button) stops auto-fit.
    fn glide_camera_to(&mut self, target: GraphCamera) {
        self.auto_fit = false;
        self.needs_fit = false;
        self.smooth_fit = false;
        self.ease_camera_to(target);
    }

    /// Move the camera to `target`: a spring glide in normal motion, or an
    /// immediate set under reduced motion. An in-flight glide is retargeted,
    /// which lets `refit` follow a settling layout without restarting.
    fn ease_camera_to(&mut self, target: GraphCamera) {
        let current = self.cam.inner();
        let still = (current.pan()[0] - target.pan()[0]).abs() < 0.5
            && (current.pan()[1] - target.pan()[1]).abs() < 0.5
            && (current.zoom() - target.zoom()).abs() < 0.005;
        if self.reduced_motion() || self.mode != Mode::Graph || still {
            self.camera_glide = None;
            self.cam.set(target.pan(), target.zoom());
        } else if let Some(glide) = &mut self.camera_glide {
            glide.retarget(target);
        } else {
            self.camera_glide = Some(CameraGlide::new(current, target, self.now));
        }
    }

    /// Step an in-flight camera glide at `now`. Returns true when the visible
    /// camera moved, so `poll` only reports a frame the user can see.
    pub(crate) fn advance_camera_glide(&mut self) -> bool {
        let Some(mut glide) = self.camera_glide else {
            return false;
        };
        // A wheel, drag or direct camera set wins over a glide in flight.
        if !same_camera(self.cam.inner(), glide.pose()) {
            self.camera_glide = None;
            return false;
        }
        // A reduced-motion switch mid-flight must not keep waking the window.
        if self.reduced_motion() {
            let target = glide.target();
            self.camera_glide = None;
            let before = (self.cam.pan(), self.cam.zoom());
            self.cam.set(target.pan(), target.zoom());
            let after = (self.cam.pan(), self.cam.zoom());
            return camera_moved(before, after);
        }
        let (next, done) = glide.advance(self.now);
        let before = (self.cam.pan(), self.cam.zoom());
        self.cam.set(next.pan(), next.zoom());
        if done {
            self.camera_glide = None;
        } else {
            self.camera_glide = Some(glide);
        }
        let after = (self.cam.pan(), self.cam.zoom());
        camera_moved(before, after)
    }

    /// Whether a camera glide still has frames left to draw. `poll` asks Rune
    /// for the next frame only while this is true, so reduced motion (which
    /// never starts a glide) leaves the window asleep.
    #[must_use]
    pub fn camera_gliding(&self) -> bool {
        self.camera_glide.is_some()
    }

    fn keep_graph_focus_visible(&mut self) {
        let Some(id) = self.graph_focus else {
            return;
        };
        let Some(node) = self.graph.node(id) else {
            return;
        };
        let point = self.cam.screen(node.pos);
        let margin = 48.0;
        if point[0] >= margin
            && point[0] <= self.canvas[0] - margin
            && point[1] >= margin
            && point[1] <= self.canvas[1] - margin
        {
            return;
        }
        self.center_graph_on(id);
    }

    pub fn zoom_graph(&mut self, factor: f32) {
        self.auto_fit = false;
        self.needs_fit = false;
        self.cam
            .zoom_at([self.canvas[0] / 2.0, self.canvas[1] / 2.0], factor);
    }

    pub fn toggle_graph_isolate(&mut self) {
        self.graph_isolate = !self.graph_isolate;
        // #303: isolate changes which of the drawn cards stay labelled.
        self.graph_cards_changed();
    }

    /// The note the graph search field points at: title-exact, then title
    /// prefix, then title substring, then path substring; ties by note id.
    #[must_use]
    pub fn graph_search_match(&self) -> Option<usize> {
        let query = self.graph_query.text.trim().to_lowercase();
        if query.is_empty() {
            return None;
        }
        let mut best: Option<(u8, usize)> = None;
        for note in &self.vault.notes {
            let title = note.title.to_lowercase();
            let rank = if title == query {
                0
            } else if title.starts_with(&query) {
                1
            } else if title.contains(&query) {
                2
            } else if note.rel.to_lowercase().contains(&query) {
                3
            } else {
                continue;
            };
            let better = best.is_none_or(|(best_rank, best_id)| {
                rank < best_rank || (rank == best_rank && note.id < best_id)
            });
            if better {
                best = Some((rank, note.id));
            }
        }
        best.map(|(_, id)| id)
    }

    /// GRP-03: search-to-node. Selects the match, focuses it, and centres it
    /// (or frames its Local neighbourhood when Local scope is active).
    pub fn reveal_graph_search(&mut self) -> bool {
        let Some(id) = self.graph_search_match() else {
            return false;
        };
        self.select_graph_node(id);
        true
    }

    #[must_use]
    pub fn local_notes(&self) -> Vec<usize> {
        let Some(id) = self.selected else {
            return Vec::new();
        };
        let Some(note) = self.vault.notes.get(id) else {
            return Vec::new();
        };
        let mut ids = Vec::with_capacity(note.links.len() + note.backlinks.len() + 1);
        ids.push(id);
        ids.extend(note.links.iter().copied());
        ids.extend(note.backlinks.iter().copied());
        ids.sort_unstable();
        ids.dedup();
        ids
    }

    #[must_use]
    pub fn visible_notes(&self) -> Vec<usize> {
        if self.scope == Scope::Global {
            return self.vault.notes.iter().map(|n| n.id).collect();
        }
        self.local_notes()
    }

    /// #294: note ids plus the tag-node indices those notes carry. Tags obey
    /// the scope: a local graph shows only the neighbourhood's tags, so
    /// [`Graph::visible_edges`] also drops a tag edge whose note end is out
    /// of scope. Keyboard navigation keeps using [`State::visible_notes`]
    /// (notes only).
    #[must_use]
    pub fn visible_nodes(&self) -> Vec<usize> {
        let mut nodes = self.visible_notes();
        let in_scope: HashSet<usize> = nodes.iter().copied().collect();
        let base = self.vault.notes.len();
        for (ordinal, entry) in self.vault.tag_index().values().enumerate() {
            if entry.notes.iter().any(|id| in_scope.contains(id)) {
                nodes.push(base + ordinal);
            }
        }
        nodes
    }

    /// #294: whether the selected note carries `tag`. Isolate mode dots a tag
    /// the selection does not carry, exactly as it dots a non-neighbour note.
    pub(crate) fn selected_note_carries(&self, tag: &str) -> bool {
        self.selected
            .is_some_and(|id| self.vault.notes_with_tag(tag).contains(&id))
    }

    /// #303: the node indices the graph draws as cards, ascending, or empty
    /// when the layout already guarantees card spacing for them.
    ///
    /// Below the card/dot boundary the settle pack spaced *every* node at the
    /// card envelope, in both scopes, so the view has nothing to project.
    /// Above it the settled layout only guarantees marker spacing and the view
    /// still labels:
    ///
    /// - **Local:** every visible note and the tags those notes carry — the
    ///   whole neighbourhood, since Local draws it as cards from its LOD zoom
    ///   and that is where the refit lands once the set is card-spaced;
    /// - **Global:** the selection, its note neighbours and the tags the
    ///   selection carries (the cards Global keeps while everything else is a
    ///   dot), plus the keyboard focus while Isolate mode is on.
    ///
    /// The set depends on the scope, selection, isolate/focus and the vault —
    /// never on the zoom, so a wheel or pinch can never trigger a pack.
    #[must_use]
    pub(crate) fn drawn_cards(&self) -> Vec<usize> {
        if cards_fit(self.graph.nodes.len()) {
            return Vec::new();
        }
        let mut cards = match self.scope {
            Scope::Local => self.visible_nodes(),
            Scope::Global => {
                let mut cards = Vec::new();
                if let Some(id) = self.selected
                    && let Some(note) = self.vault.notes.get(id)
                {
                    cards.push(id);
                    cards.extend(note.links.iter().copied());
                    cards.extend(note.backlinks.iter().copied());
                    let base = self.vault.notes.len();
                    for (ordinal, entry) in self.vault.tag_index().values().enumerate() {
                        if entry.notes.contains(&id) {
                            cards.push(base + ordinal);
                        }
                    }
                }
                if self.graph_isolate
                    && let Some(focus) = self.graph_focus
                {
                    cards.push(focus);
                }
                cards
            }
        };
        cards.retain(|&index| index < self.graph.nodes.len());
        cards.sort_unstable();
        cards.dedup();
        cards
    }

    /// #303: mark the drawn card set, or the settled layout under it, as owing
    /// a pack. Cheap (a flag); the pack itself runs from [`State::graph_cards_tick`]
    /// once the layout is cool and still.
    pub(crate) fn graph_cards_changed(&mut self) {
        self.graph_cards_dirty = true;
    }

    /// True while the graph still owes quiet work: a layout that has not
    /// reached its quiet tail (heat cooling, sub-pixel steps left in a
    /// reduced-motion quiet settle), or the drawn card set waiting for a pack.
    /// Heat alone is not visible, so [`crate::poll`] reads this to keep asking
    /// for frames (not to report a change): a reduced-motion settle runs in
    /// batches and only its landing frame repaints, so without the wake it
    /// would stop after the first unbatched frame. Once quiet this is false, so
    /// the window sleeps.
    pub(crate) fn graph_busy(&self) -> bool {
        !self.graph.is_quiet() || self.graph_cards_dirty || self.graph_quiet_busy
    }

    /// True while a reduced-motion quiet settle is batching; its intermediate
    /// positions are not painted, so an initial fit waits for the landing
    /// frame.
    #[must_use]
    pub(crate) fn graph_quiet_settling(&self) -> bool {
        self.graph_quiet_busy
    }

    /// #303: pack the drawn card set to card spacing, once the layout has
    /// stopped for it.
    ///
    /// The pack is a projection of the positions the layout settled on, so
    /// running it while the forces are hot (a scope switch reheats) would only
    /// give them something new to pull back into overlap. The flag therefore
    /// survives until a cool, quiet frame: `moved` is this frame's
    /// [`State::graph_step`] result, so a frame that moved anything is still
    /// settling. A reduced-motion quiet settle runs in batches and reports only
    /// its landing frame; the pack then lands on the following still frame, on
    /// the same schedule as a normal settle. Returns whether a node moved, so
    /// `poll` redraws the one frame it lands on.
    pub(crate) fn graph_cards_tick(&mut self, moved: bool) -> bool {
        if !self.graph_cards_dirty || self.mode != Mode::Graph {
            return false;
        }
        if self.graph.heat != 0.0 || moved || self.graph_quiet_busy {
            return false;
        }
        self.graph_cards_dirty = false;
        let cards = self.drawn_cards();
        self.graph.pack_cards(&cards)
    }

    #[must_use]
    pub fn visible_edge_count(&self) -> usize {
        self.graph.visible_edges(&self.visible_nodes()).len()
    }

    #[must_use]
    pub fn dirty(&self) -> bool {
        self.selected.is_some() && self.editor.text != self.saved
    }

    /// Prose words in the open note: body text after YAML frontmatter, with
    /// fenced code blocks and bare/inline URL targets excluded. Markdown
    /// syntax characters attached to a word do not create extra words.
    #[must_use]
    pub fn words(&self) -> usize {
        prose_word_count(&self.editor.text)
    }

    /// Estimated reading time in whole minutes at about 200 words per minute
    /// (an empty note is 0 minutes; any prose is at least 1).
    #[must_use]
    pub fn reading_minutes(&self) -> usize {
        let words = self.words();
        if words == 0 { 0 } else { words.div_ceil(200) }
    }

    #[must_use]
    pub fn link_total(&self) -> usize {
        self.vault.notes.iter().map(|n| n.links.len()).sum()
    }

    /// Whether any host's sync engine currently owns the vault for a batch.
    /// M-06 uses this to refuse lock writes that would race the provider.
    fn sync_running(&self) -> bool {
        #[cfg(feature = "native")]
        if self.sync_ui.phase.is_running() {
            return true;
        }
        if self.web_sync.phase.is_running() {
            return true;
        }
        #[cfg(feature = "android-sync")]
        if matches!(
            self.android_sync.phase,
            crate::android_sync::AndroidSyncPhase::Running
        ) {
            return true;
        }
        false
    }

    /// Write the open note if its text changed, and refresh the vault's links.
    ///
    /// The write is guarded by the file identity captured when the note was
    /// loaded (or last saved). If another writer changed or deleted the file,
    /// nothing is overwritten: autosave pauses and [`State::conflict`] holds a
    /// typed, user-resolvable conflict instead of a generic error.
    pub fn save_now(&mut self) -> bool {
        // native: never write across a sync batch.
        #[cfg(feature = "native")]
        if self.sync_ui.phase.is_running() {
            return false;
        }
        let Some(id) = self.selected else {
            return false;
        };
        let text = self.editor.text.clone();
        if text == self.saved {
            self.dirty_at = None;
            return false;
        }
        if self.conflict.is_some() {
            // Autosave must stay quiet until the user picks a resolution. The
            // sentinel keeps `poll` from treating an explicit save shortcut
            // (which lands here) as a reason to resume retrying.
            self.dirty_at = Some(CONFLICT_PAUSED);
            return false;
        }
        let expected = match self.expected_disk {
            Some(state) => state,
            None => match self.ensure_save_disk(id) {
                Ok(state) => state,
                Err(done) => return done,
            },
        };
        // Per-note encryption (#133): a locked note's buffer is plaintext in
        // memory only, so every save seals it and writes the envelope. The
        // sealed write also carries the exact plaintext, so the index follows
        // the new body in the same reindex. With no session (locked again) or
        // a failed seal nothing is written and the buffer stays dirty; #134
        // says why in the status bar.
        let sealed = if self.vault.notes[id].is_locked() {
            match self.seal_for_write(id, &text) {
                Some(sealed) => Some(sealed),
                None => {
                    self.error = Some(t(TextKey::LockRefusedSave).to_owned());
                    return false;
                }
            }
        } else {
            None
        };
        // Record the exact current disk bytes (the envelope for a locked
        // note) before overwriting; a failed write never records a snapshot.
        let preimage = self.history_preimage(id);
        let written = match sealed.as_ref() {
            Some((envelope, _)) => self
                .vault
                .write_locked_note_if_unmodified(id, envelope, &text, expected),
            None => self.vault.write_note_if_unmodified(id, &text, expected),
        };
        match written {
            Ok(true) => {
                self.record_history_preimage(preimage);
                self.record_saved_note(id, text, sealed);
                if let Some(rel) = self.selected_rel().map(str::to_owned) {
                    self.after_save(&rel);
                }
                self.refresh_watch();
                true
            }
            // Another writer got there first. Keep the buffer and let the bar
            // offer keep-mine / load-theirs / save-copy.
            Ok(false) => {
                let observed = self.vault.disk_state(id).ok();
                self.raise_conflict(id, ConflictReason::Modified, observed);
                true
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                self.raise_conflict(id, ConflictReason::Deleted, None);
                true
            }
            // The save failed before touching `saved`, so the editor keeps its
            // dirty state and the in-memory note still matches the old file.
            Err(e) => {
                self.log_save_failure(&e);
                self.error = Some(could_not_save(e));
                false
            }
        }
    }

    fn ensure_save_disk(&mut self, id: usize) -> Result<DiskState, bool> {
        match self.vault.disk_state(id) {
            Ok(state) => {
                self.expected_disk = Some(state);
                Ok(state)
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                self.raise_conflict(id, ConflictReason::Deleted, None);
                Err(true)
            }
            Err(e) => {
                self.error = Some(could_not_save(e));
                Err(false)
            }
        }
    }

    fn note_rel(&self, id: usize) -> Option<String> {
        self.vault.notes.get(id).map(|note| note.rel.clone())
    }

    fn record_saved_note(&mut self, id: usize, text: String, sealed: Option<(String, u64)>) {
        // H-01: the session sealed a new revision and it is now on disk, so
        // raise the local rollback mark before the session key can be released
        // by a lock, expiry or restart.
        if let Some((_, rev)) = sealed
            && let Some(rel) = self.note_rel(id)
        {
            self.record_lock_rev(&rel, rev);
        }
        // `saved` stays the plaintext buffer, so dirty detection keeps working:
        // an unlocked note is compared with what was typed, not with the
        // envelope it was sealed into.
        self.saved = text;
        self.last_save = Some(self.now);
        self.dirty_at = None;
        self.error = None;
        self.expected_disk = self.vault.disk_state(id).ok();
        self.graph.sync(&self.vault);
        self.graph_cards_changed();
    }

    /// TRU-01: user-initiated retry after an IO error. Resets the autosave
    /// backoff so the attempt happens now rather than after another idle
    /// window.
    pub fn retry_save(&mut self) -> bool {
        self.dirty_at = None;
        self.save_now()
    }

    /// The close and quit flush (the open note, boards and settings), which
    /// Rune's quit skips. Shared by the window close path, the tray's Quit and
    /// the last window closing.
    ///
    /// Board slice 4: unsaved drawing is saved on the close path too. When it
    /// cannot be saved (the file changed or vanished), its recovery copy is
    /// brought up to date instead, as a note's is. A dirty locked note has no
    /// recovery copy, so a refused save refuses the quit. Returns `false` only
    /// when neither worked: the caller must not quit then (see
    /// `board_safety.rs`), and [`State::error`] says why.
    ///
    /// Kanban slice 7: unsaved kanban edits follow the board's rule
    /// (`kanban_sync.rs`): saved, else kept in their recovery copy; only
    /// when neither works, or the open card's text is refused, is the quit
    /// refused, with the reason on the Kanban page.
    pub fn flush_before_quit(&mut self) -> bool {
        let note = self.flush_note_before_quit();
        let board = self.flush_board_before_quit();
        let kanban = self.flush_kanban_before_quit();
        // A board camera glide is a session thing, not a saved pose.
        self.land_board_camera();
        self.save_settings();
        note && board && kanban
    }

    /// The open-note part of the close flush, with the same saved-or-recoverable
    /// rule as the board.
    ///
    /// `save_now` refuses while a sync is running (native) and can fail on IO
    /// or a lock. If the buffer is still dirty, it is kept in the crash
    /// recovery copy unless the note is locked: a locked note never writes a
    /// plaintext sidecar (#132), so its unsaved edits would be lost. In that
    /// case the quit is refused and [`State::error`] says why.
    ///
    /// C-01: parked drafts (the only copy of a dirty buffer left by Kanban
    /// Save-copy navigation) follow the same rule: every plain draft is saved
    /// or kept in its recovery copy, while a parked locked draft must save
    /// (never a plaintext recovery file) or the quit is refused.
    fn flush_note_before_quit(&mut self) -> bool {
        let active = self.flush_active_note_before_quit();
        let active_error = if active { None } else { self.error.take() };
        let parked = self.flush_parked_drafts_before_quit();
        if !active {
            self.error = active_error;
            return false;
        }
        parked
    }

    fn flush_active_note_before_quit(&mut self) -> bool {
        let was_dirty = self.dirty();
        self.save_now();
        if !was_dirty || !self.dirty() {
            return true;
        }
        if self.selected_is_locked() {
            self.error = Some(t(TextKey::LockRefusedSave).to_owned());
            self.log_event(
                "lock",
                "quit refused: a dirty locked note cannot be recovered",
            );
            return false;
        }
        match self.persist_recovery() {
            Ok(()) => {
                self.log_event("recovery", "dirty note kept in its recovery copy on quit");
                true
            }
            Err(error) => {
                self.error = Some(could_not_persist_recovery(error));
                false
            }
        }
    }

    fn flush_parked_drafts_before_quit(&mut self) -> bool {
        let paths: Vec<PathBuf> = self.parked_drafts.keys().cloned().collect();
        let mut preserved = true;
        for path in paths {
            let Some(draft) = self.parked_drafts.get(&path).cloned() else {
                continue;
            };
            let rel = muninn_core::rel_path(&path, &self.vault.root)
                .unwrap_or_else(|| muninn_core::slash_path(&path));
            if draft.conflict.is_none() && draft.text == draft.saved {
                self.parked_drafts.remove(&path);
                continue;
            }
            let note_id = self
                .vault
                .notes
                .iter()
                .find(|note| note.path == path || note.rel == rel)
                .map(|note| note.id);
            let locked = draft.locked || note_id.is_some_and(|id| self.vault.notes[id].is_locked());
            if note_id.is_some_and(|id| self.save_parked_draft(id, &rel, &draft)) {
                self.parked_drafts.remove(&path);
                self.clear_recovery(&rel);
                continue;
            }
            if locked {
                self.error = Some(t(TextKey::LockRefusedSave).to_owned());
                self.log_event(
                    "lock",
                    &format!("quit refused: a parked locked draft for {rel} cannot be saved"),
                );
                preserved = false;
                continue;
            }
            match self.recovery.save(&rel, &draft.text) {
                Ok(()) => {
                    self.log_event(
                        "recovery",
                        &format!("parked dirty note kept in its recovery copy on quit: {rel}"),
                    );
                }
                Err(error) => {
                    self.error = Some(could_not_persist_recovery(error));
                    preserved = false;
                }
            }
        }
        preserved
    }

    /// Save one parked draft through the same guarded write the open-note save
    /// uses, including sealing when the note is locked and has a session.
    /// Returns `false` for a pending conflict, a stale disk identity, a lock
    /// without a session, or an IO failure so the caller can fall back to a
    /// plaintext recovery copy (or refuse a locked draft).
    fn save_parked_draft(&mut self, id: usize, rel: &str, draft: &ParkedDraft) -> bool {
        if draft.conflict.is_some() || draft.text == draft.saved {
            return false;
        }
        let Some(expected) = draft
            .expected_disk
            .or_else(|| self.vault.disk_state(id).ok())
        else {
            return false;
        };
        let preimage = self.history_preimage(id);
        if self
            .vault
            .notes
            .get(id)
            .is_some_and(|note| note.is_locked())
        {
            let Some((envelope, rev)) = self.seal_for_write(id, &draft.text) else {
                return false;
            };
            match self
                .vault
                .write_locked_note_if_unmodified(id, &envelope, &draft.text, expected)
            {
                Ok(true) => {
                    self.record_history_preimage(preimage);
                    self.record_lock_rev(rel, rev);
                    true
                }
                Ok(false) | Err(_) => false,
            }
        } else {
            match self
                .vault
                .write_note_if_unmodified(id, &draft.text, expected)
            {
                Ok(true) => {
                    self.record_history_preimage(preimage);
                    true
                }
                Ok(false) | Err(_) => false,
            }
        }
    }

    // ---- SAF-05: dirty-buffer crash recovery ---------------------------------

    /// Where the editor's recovery copy for `rel` lives. Exposed for tests
    /// and support.
    #[must_use]
    pub fn recovery_path(&self, rel: &str) -> PathBuf {
        self.recovery.path_for(rel)
    }

    /// Where the Kanban page's recovery copy for `rel` lives. A different
    /// file from [`State::recovery_path`], so Write's copy cannot replace it.
    #[must_use]
    pub fn kanban_recovery_path(&self, rel: &str) -> PathBuf {
        self.recovery.path_for_slot(rel, RecoverySlot::Kanban)
    }

    /// Is `rel` a locked note in the current index? Reads the cached flag, so
    /// it never decrypts. The lookup is a linear scan, so this is for the
    /// load/write/kanban paths; the per-frame editor guard uses
    /// `selected_is_locked`, which indexes the selected note directly.
    pub(crate) fn rel_is_locked(&self, rel: &str) -> bool {
        self.note_id(rel)
            .and_then(|id| self.vault.notes.get(id))
            .is_some_and(|note| note.is_locked())
    }

    /// Is the open note a locked envelope? `selected_rel`'s lookup without the
    /// extra scan: the selected id indexes the note directly.
    fn selected_is_locked(&self) -> bool {
        self.selected
            .and_then(|id| self.vault.notes.get(id))
            .is_some_and(|note| note.is_locked())
    }

    /// Per-note encryption (#132): drop every recovery copy (both slots) for a
    /// note whose source is a locked envelope, and forget the editor-slot
    /// bookkeeping when that is the copy we were tracking. Called whenever a
    /// vault becomes live, so a note locked after its copy was written never
    /// leaves plaintext in the state directory.
    pub(crate) fn sweep_locked_recovery(&mut self) {
        crate::recovery::clear_locked(&self.vault, &self.recovery, &mut self.recovered);
        let rel = self.recovery_rel.clone();
        if let Some(rel) = rel
            && self.rel_is_locked(&rel)
        {
            self.recovery_rel = None;
            self.recovery_text = None;
            self.recovery_pending_text = None;
            self.recovery_at = None;
            self.recovery_written_at = None;
        }
    }

    /// One recovery tick: once the buffer has been idle for
    /// [`RECOVERY_DEBOUNCE`], copy it to the state directory. Clean buffers
    /// only clear their own file; they are never written.
    pub(crate) fn recovery_tick(&mut self, t: f64) {
        // A locked note's buffer is plaintext in memory only (#132): clear any
        // copy from before the note was locked and never write one. Its edits
        // are still autosaved; only the crash sidecar is suppressed.
        if self.selected_is_locked() {
            self.recovery_at = None;
            self.recovery_written_at = None;
            self.recovery_pending_text = None;
            if let Some(rel) = self.selected_rel().map(str::to_owned)
                && (self.recovery_rel.as_deref() == Some(rel.as_str())
                    || self.recovered.iter().any(|entry| entry.rel == rel))
            {
                // Only touch the disk when a copy is known to exist: this runs
                // on every poll while a locked note is open. An orphan `.txt`
                // with no sidecar is not in `recovered` and is left to the
                // load/switch sweep in `sweep_locked_recovery`.
                self.clear_recovery(&rel);
            }
            return;
        }
        if !self.dirty() {
            self.recovery_at = None;
            self.recovery_written_at = None;
            self.recovery_pending_text = None;
            if let Some(rel) = self.recovery_rel.clone()
                && self.selected_rel() == Some(rel.as_str())
            {
                self.clear_recovery(&rel);
            }
            return;
        }
        let Some(rel) = self.selected_rel().map(str::to_owned) else {
            return;
        };
        let text = self.editor.text.clone();
        if self.recovery_rel.as_deref() == Some(rel.as_str())
            && self.recovery_text.as_deref() == Some(text.as_str())
        {
            self.recovery_at = None;
            self.recovery_pending_text = None;
            return;
        }
        // A changed buffer restarts the idle window. While it keeps changing,
        // RECOVERY_MAX_AGE guarantees a copy at least once a second.
        if self.recovery_pending_text.as_deref() != Some(text.as_str()) {
            if self.recovery_written_at.is_none() {
                self.recovery_written_at = Some(t);
            }
            self.recovery_pending_text = Some(text);
            self.recovery_at = Some(t);
        }
        let idle = self
            .recovery_at
            .is_some_and(|at| t - at >= RECOVERY_DEBOUNCE);
        let stale = self
            .recovery_written_at
            .is_some_and(|at| t - at >= RECOVERY_MAX_AGE);
        if idle || stale {
            self.recovery_at = None;
            match self.persist_recovery() {
                Ok(()) => self.recovery_written_at = Some(t),
                Err(e) => {
                    // Retry at the max-age cadence, not every frame.
                    self.recovery_written_at = Some(t);
                    self.error = Some(could_not_persist_recovery(e));
                }
            }
        }
    }

    fn persist_recovery(&mut self) -> io::Result<()> {
        let Some(rel) = self.selected_rel().map(str::to_owned) else {
            return Ok(());
        };
        // Second guard (#132): the tick refuses a locked note, and so does the
        // write itself, so no path can leave plaintext in the state directory.
        if self.selected_is_locked() {
            self.clear_recovery(&rel);
            return Ok(());
        }
        if !self.dirty() {
            return Ok(());
        }
        let text = self.editor.text.clone();
        // The editor slot only. The Kanban page keeps its own file, so this
        // write cannot replace the card edit or make the page believe a
        // copy is current when that file now holds Write's text.
        self.recovery.save(&rel, &text)?;
        self.recovery_rel = Some(rel);
        self.recovery_text = Some(text);
        Ok(())
    }

    pub(crate) fn clear_recovery(&mut self, rel: &str) {
        self.clear_recovery_slot(rel, RecoverySlot::Editor);
    }

    pub(crate) fn clear_recovery_slot(&mut self, rel: &str, slot: RecoverySlot) {
        self.recovery.clear_slot(rel, slot);
        self.recovered
            .retain(|entry| !(entry.rel == rel && entry.slot == slot));
        if slot == RecoverySlot::Editor && self.recovery_rel.as_deref() == Some(rel) {
            self.recovery_rel = None;
            self.recovery_text = None;
        }
    }

    // ---- Per-note encryption (#133): unlocked sessions -----------------------

    /// Unlock the note `id` with `password` and keep only the derived key.
    ///
    /// The plaintext is returned for the caller to put in the editor buffer;
    /// nothing is written to disk here, and the password is dropped as soon as
    /// the key is derived. The envelope's revision is compared with this
    /// vault's high-water record first, so an envelope rolled back to an older
    /// revision keeps the note locked instead of decrypting stale content.
    ///
    /// # Errors
    ///
    /// [`UnlockError::MissingNote`] when `id` is not in the vault,
    /// [`UnlockError::Lock`] for a note that is not locked
    /// ([`muninn_core::LockError::NotLocked`]) or an envelope that does not
    /// open, [`UnlockError::Rollback`] for an older revision, and
    /// [`UnlockError::Storage`] when the high-water record cannot be written.
    /// A rollback or a storage failure stores no key, so the note stays locked.
    pub fn unlock_note(&mut self, id: usize, password: &str) -> Result<String, UnlockError> {
        let Some(note) = self.vault.notes.get(id) else {
            return Err(UnlockError::MissingNote);
        };
        if !note.is_locked() {
            return Err(UnlockError::Lock(muninn_core::LockError::NotLocked));
        }
        let rel = note.rel.clone();
        let lock_id = note.lock_id().to_owned();
        let source = note.source.clone();
        let (key, text) = muninn_core::unlock_session(&source, password, &lock_id)?;
        if self.lock_revs.check(&rel, key.rev()) == RevStatus::Older {
            return Err(UnlockError::Rollback {
                found: key.rev(),
                recorded: self.lock_revs.recorded(&rel),
            });
        }
        self.lock_revs
            .record(&rel, key.rev())
            .map_err(UnlockError::Storage)?;
        self.lock_sessions.insert(rel, key, self.now);
        // Index the plaintext while the session lasts, so search, tags, links
        // and snippets see the note again without `Note.source` ever holding
        // it. `forget_unlocked_note` and the idle sweep drop this overlay.
        self.vault.set_unlocked_source(id, text.clone());
        #[cfg(feature = "ocr")]
        self.reload_ocr_search();
        Ok(text)
    }

    /// Seal a note's plaintext as the next envelope revision with the key
    /// [`State::unlock_note`] kept.
    ///
    /// This is the save path's seal, not a write: the caller stores the
    /// returned envelope (`Vault::write_note`) and this method touches no
    /// file. Sealing renews the note's session clock, so saving keeps an
    /// unlocked note open. `None` when the note has no session in this window
    /// (locked, or from another vault).
    ///
    /// # Errors
    ///
    /// [`muninn_core::LockError::Crypto`] when the OS random source or the
    /// cipher cannot run. The session's revision is unchanged then, so the
    /// next attempt writes the same revision number.
    pub fn seal_note(
        &mut self,
        id: usize,
        text: &str,
    ) -> Option<Result<String, muninn_core::LockError>> {
        let rel = self.vault.notes.get(id)?.rel.clone();
        let now = self.now;
        self.lock_sessions
            .get_mut(&rel, now)
            .map(|key| key.seal(text))
    }

    /// [`State::seal_note`] for a write: the envelope plus the revision it was
    /// sealed at, or `None` when the note has no session or the seal failed.
    ///
    /// The caller must not write `text` in that case: it would replace a locked
    /// note's envelope with its plaintext. The failure is logged by note key
    /// only; the user-facing message ships with the lock UI.
    fn seal_for_write(&mut self, id: usize, text: &str) -> Option<(String, u64)> {
        let rel = self.vault.notes.get(id)?.rel.clone();
        let now = self.now;
        let sealed = match self.lock_sessions.get_mut(&rel, now) {
            Some(key) => key
                .seal(text)
                .map(|envelope| (envelope, key.rev()))
                .map_err(|error| error.to_string()),
            None => Err("no unlocked session".to_owned()),
        };
        match sealed {
            Ok(sealed) => Some(sealed),
            Err(error) => {
                self.log_event("seal-failed", &format!("{rel}: {error}"));
                None
            }
        }
    }

    /// H-01: raise the local rollback mark after a sealed write succeeds. A
    /// persistence failure is logged and the in-memory mark still only rises.
    fn record_lock_rev(&mut self, rel: &str, rev: u64) {
        if let Err(error) = self.lock_revs.record(rel, rev) {
            self.log_event("lock-revs-record-failed", &format!("{rel}: {error}"));
        }
    }

    /// The note's `rel` for a log line, never its text.
    fn note_key(&self, id: usize) -> &str {
        self.vault
            .notes
            .get(id)
            .map_or("(no note)", |note| note.rel.as_str())
    }

    // ---- Per-note encryption (#134): the lock / unlock password prompt -----

    /// Ask for the password that seals note `id`, showing it first.
    pub fn begin_lock_note(&mut self, id: usize) {
        self.begin_lock_prompt(id, LockPromptKind::Lock);
    }

    /// Ask for the password that opens note `id`, showing it first.
    pub fn begin_unlock_note(&mut self, id: usize) {
        self.begin_lock_prompt(id, LockPromptKind::Unlock);
    }

    /// Open the prompt over the note it acts on.
    ///
    /// The note is loaded first so the buffer behind the modal is the one the
    /// prompt will seal (Lock) or replace (Unlock). Both fields are secure from
    /// the start: no undo, clipboard or IME, and the text is zeroized with
    /// them. The password field takes the keyboard; the editor and search box
    /// must not keep it behind the modal.
    fn begin_lock_prompt(&mut self, id: usize, kind: LockPromptKind) {
        self.menu = None;
        self.load_note(id, false);
        // C-01: if the current buffer could not be saved, `load_note` refused
        // the swap; do not open a prompt that would act on the wrong note.
        if self.selected != Some(id) {
            return;
        }
        self.dismiss_palette();
        let mut password = TextEdit::new("").secure();
        password.focused = true;
        self.editor.focused = false;
        self.search.focused = false;
        self.lock_prompt = Some(LockPrompt {
            id,
            kind,
            password,
            confirm: TextEdit::new("").secure(),
            error: None,
        });
    }

    /// Escape or Cancel: close the prompt and drop both fields (the secure
    /// `TextEdit` zeroizes them when they are freed).
    pub fn cancel_lock_prompt(&mut self) {
        let Some(mut prompt) = self.lock_prompt.take() else {
            return;
        };
        prompt.password.focused = false;
        prompt.confirm.focused = false;
    }

    /// Enter in the prompt: validate, then seal the note or open it.
    ///
    /// The password is used and then dropped; only the derived key survives
    /// (in the window's session map) after an unlock. A refusal keeps the
    /// prompt open with the reason and clears only the field the user has to
    /// retype: nothing is written until the note is actually sealed.
    pub fn submit_lock_prompt(&mut self) {
        let Some(prompt) = self.lock_prompt.as_ref() else {
            return;
        };
        let (id, kind) = (prompt.id, prompt.kind);
        let password = prompt.password.text.clone();
        if password.is_empty() {
            self.set_lock_prompt_error(TextKey::LockPasswordEmpty, false);
            return;
        }
        if kind == LockPromptKind::Lock && prompt.confirm.text != password {
            self.set_lock_prompt_error(TextKey::LockPasswordMismatch, true);
            return;
        }
        if kind == LockPromptKind::Lock {
            self.apply_lock_note(id, &password);
        } else {
            self.apply_unlock_note(id, &password);
        }
    }

    /// Keep the prompt open with `error`, clearing the password field (empty)
    /// or the confirmation (mismatch).
    fn set_lock_prompt_error(&mut self, error: TextKey, clear_confirm: bool) {
        let Some(prompt) = self.lock_prompt.as_mut() else {
            return;
        };
        prompt.error = Some(error);
        if clear_confirm {
            prompt.confirm.replace_text("");
            prompt.confirm.focused = true;
            prompt.password.focused = false;
        } else {
            prompt.password.replace_text("");
        }
    }

    /// Seal the editor buffer (never the plaintext on disk) and show the note
    /// locked again.
    fn apply_lock_note(&mut self, id: usize, password: &str) {
        // M-06: a lock writes an envelope to the vault. Never do that across a
        // running sync batch; keep the prompt open so the user can retry after
        // the run ends.
        if self.sync_running() {
            self.log_event("lock", "refused: sync is running");
            self.lock_prompt_error(TextKey::SyncStatusWaitForRun);
            return;
        }
        // C-01: save first, and refuse the lock if the buffer could not be
        // saved (a conflict or IO error must not be overwritten by sealing the
        // in-memory text over the file's guarded state).
        if !self.flush_or_refuse_with(TextKey::LockRefusedSave) {
            self.lock_prompt_error(TextKey::LockRefusedSave);
            return;
        }
        let Some(note_id) = self
            .vault
            .notes
            .get(id)
            .map(|note| note.lock_id().to_owned())
        else {
            return;
        };
        let text = self.editor.text.clone();
        let envelope = match muninn_core::lock(&text, password, &note_id) {
            Ok(envelope) => envelope,
            Err(error) => {
                self.log_event("lock", &format!("{}: {error}", self.note_key(id)));
                self.lock_prompt_error(TextKey::LockRefusedSave);
                return;
            }
        };
        let expected = match self.expected_disk {
            Some(state) => Some(state),
            None => self.vault.disk_state(id).ok(),
        };
        let Some(expected) = expected else {
            self.lock_prompt_error(TextKey::LockRefusedSave);
            return;
        };
        match self.vault.write_note_if_unmodified(id, &envelope, expected) {
            Ok(true) => {
                // The vault write reindexed from the envelope: the body, tags
                // and outgoing links are gone from search already. Drop the
                // session/key/overlay and the buffer, then show the locked page.
                self.forget_unlocked_note(id);
                self.load_note_at(id, false);
                // Locking must not leave the pre-lock plaintext versions in
                // local history; later saves record envelope snapshots again.
                // A failed cleanup keeps the encrypted file but warns honestly
                // and records the note for a palette retry.
                let mut cleanup_failed = false;
                if let Some(rel) = self.note_rel(id) {
                    match self.clear_history_after_lock(&rel) {
                        Ok(_) => {
                            self.pending_history_cleanup.remove(&rel);
                        }
                        Err(error) => {
                            cleanup_failed = true;
                            self.log_event(
                                "history-failed",
                                &format!("{rel}: lock cleanup failed: {error}"),
                            );
                            self.pending_history_cleanup.insert(rel);
                        }
                    }
                }
                self.refresh_history();
                self.graph.sync(&self.vault);
                self.graph_cards_changed();
                self.refresh_watch();
                self.lock_prompt = None;
                if cleanup_failed {
                    self.error = Some(t(TextKey::LockHistoryCleanupFailed).to_owned());
                    self.log_event(
                        "lock",
                        &format!(
                            "{}: locked; plaintext history cleanup failed",
                            self.note_key(id)
                        ),
                    );
                } else {
                    self.error = None;
                    self.log_event("lock", &format!("{}: locked", self.note_key(id)));
                }
            }
            Ok(false) => {
                // Another writer changed the file first; nothing was written.
                self.lock_prompt_error(TextKey::LockRefusedSave);
            }
            Err(error) => {
                self.log_event("lock", &format!("{}: {error}", self.note_key(id)));
                self.lock_prompt_error(TextKey::LockRefusedSave);
            }
        }
    }

    /// Open the note with `password` and put its plaintext in the editor.
    fn apply_unlock_note(&mut self, id: usize, password: &str) {
        match self.unlock_note(id, password) {
            Ok(_) => {
                self.lock_prompt = None;
                // Reload even though the note is already selected: the buffer
                // was empty while it was locked, and `load_note` returns early
                // for the current selection.
                self.load_note_at(id, true);
                self.error = None;
                self.log_event("lock", &format!("{}: unlocked", self.note_key(id)));
            }
            Err(error) => {
                let key = match error {
                    UnlockError::Lock(muninn_core::LockError::AuthenticationFailed) => {
                        TextKey::UnlockWrongPassword
                    }
                    UnlockError::Lock(muninn_core::LockError::UnsupportedVersion) => {
                        TextKey::UnlockUnsupportedVersion
                    }
                    UnlockError::Lock(muninn_core::LockError::Malformed)
                    | UnlockError::Lock(muninn_core::LockError::NotLocked) => {
                        TextKey::UnlockMalformed
                    }
                    UnlockError::Lock(muninn_core::LockError::WrongNote) => {
                        TextKey::UnlockWrongNote
                    }
                    UnlockError::Rollback { .. } => TextKey::UnlockRollback,
                    // `LockError` is non-exhaustive: anything else (crypto,
                    // empty input, a future variant) is not something the user
                    // can act on, so it reads as a plain failure.
                    UnlockError::MissingNote | UnlockError::Storage(_) | UnlockError::Lock(_) => {
                        TextKey::UnlockFailed
                    }
                };
                self.log_event(
                    "unlock",
                    &format!("{}: refused ({})", self.note_key(id), key.id()),
                );
                self.lock_prompt_error(key);
            }
        }
    }

    /// Set the open prompt's error and clear its password field.
    fn lock_prompt_error(&mut self, error: TextKey) {
        if let Some(prompt) = self.lock_prompt.as_mut() {
            prompt.error = Some(error);
            prompt.password.replace_text("");
            prompt.password.focused = true;
            prompt.confirm.focused = false;
        }
    }

    /// Is the note at `rel` unlocked in this window? Reads session state only:
    /// no key derivation and no file access.
    #[must_use]
    pub fn is_note_unlocked(&self, rel: &str) -> bool {
        self.lock_sessions.contains(rel)
    }

    /// Re-lock one note: drop its session key and every in-memory copy of its
    /// plaintext, including a recovery copy left from before it was locked and
    /// the vault's index overlay (the buffer purge does both).
    pub fn forget_unlocked_note(&mut self, id: usize) {
        let Some(rel) = self.vault.notes.get(id).map(|note| note.rel.clone()) else {
            return;
        };
        self.lock_sessions.remove(&rel);
        self.purge_unlocked_buffer(id);
        #[cfg(feature = "ocr")]
        {
            self.ocr_search_ready = false;
            self.cancel_ocr();
            self.request_ocr_plan();
        }
    }

    /// Drop a note's plaintext buffers now that its session has ended.
    ///
    /// The parked [`TextEdit`] is removed, not merely emptied: restoring it on
    /// the next visit would bring back the plaintext and its undo history. A
    /// selected note gets a **fresh** `TextEdit` for the same reason —
    /// `replace_text` would keep the cleared text in the undo stack.
    fn purge_unlocked_buffer(&mut self, id: usize) {
        let Some((rel, path)) = self
            .vault
            .notes
            .get(id)
            .map(|note| (note.rel.clone(), note.path.clone()))
        else {
            return;
        };
        self.forget_editor(&path);
        if self.selected == Some(id) {
            // `expected_disk` is deliberately kept: the purge writes nothing,
            // so that identity still describes the file, and a later save must
            // still be able to report an external change instead of adopting
            // whatever is on disk now.
            self.editor = TextEdit::new("");
            self.saved.clear();
            self.dirty_at = None;
            self.conflict = None;
        }
        // A locked note never writes a recovery copy (#132); a plaintext
        // version of this note may have left one behind, so clear it.
        if self.recovery_rel.as_deref() == Some(rel.as_str())
            || self.recovered.iter().any(|entry| entry.rel == rel)
        {
            self.clear_recovery(&rel);
        }
        // Drop the index overlay too, so the body, tags and outgoing links are
        // gone from search and the caches. Guarded inside the vault: the note
        // may already have been deleted.
        self.vault.clear_unlocked_source(id);
    }

    /// End every note session that has been idle for
    /// [`crate::lock_session::SESSION_IDLE_SECS`]. Returns whether anything
    /// expired, because the caller has to repaint: the editor buffer is gone.
    ///
    /// A dirty buffer counts as use, even when autosave is paused by a
    /// conflict: typing into an unlocked note must not be interrupted at the
    /// fifteen-minute mark. The clock is renewed before the expiry sweep, so
    /// that edit is never immediately expired.
    pub(crate) fn lock_session_tick(&mut self, now: f64) -> bool {
        if self.dirty()
            && let Some(rel) = self.selected_rel().map(str::to_owned)
        {
            self.lock_sessions.touch(&rel, now);
        }
        let parked_dirty: Vec<String> = self
            .parked_drafts
            .iter()
            .filter(|(_, draft)| draft.text != draft.saved || draft.conflict.is_some())
            .filter_map(|(path, _)| muninn_core::rel_path(path, &self.vault.root))
            .collect();
        for rel in parked_dirty {
            self.lock_sessions.touch(&rel, now);
        }
        let expired = self.lock_sessions.expire(now);
        if expired.is_empty() {
            return false;
        }
        for rel in &expired {
            // `expire` already dropped the key; only the buffers are left.
            if let Some(id) = self.note_id(rel) {
                self.purge_unlocked_buffer(id);
            } else {
                // The note may have vanished while a parked draft of its
                // plaintext remained; drop that too when the session ends.
                let path = self.vault.root.join(rel);
                self.forget_editor(&path);
            }
        }
        #[cfg(feature = "native")]
        {
            self.cancel_ocr();
            self.request_ocr_plan();
        }
        true
    }

    /// Dismiss the startup banner by discarding every listed copy. This is the
    /// explicit "I do not want these edits" action; it never touches the notes.
    pub fn dismiss_recovery(&mut self) -> bool {
        let entries: Vec<(String, RecoverySlot)> = self
            .recovered
            .iter()
            .map(|entry| (entry.rel.clone(), entry.slot))
            .collect();
        for (rel, slot) in entries {
            // Only an Editor row that represents a memory-only retained draft
            // owns its parked draft. Dismissing an unrelated Kanban copy for
            // the same note must leave a newer parked Write buffer alone.
            let retained = slot == RecoverySlot::Editor && self.has_retained_recovery(&rel);
            self.clear_recovery_slot(&rel, slot);
            if retained {
                self.remove_parked_draft_rel(&rel);
            }
        }
        self.recovered.clear();
        true
    }

    /// Throw away the recovery copies for `rel` (and their banner rows).
    pub fn discard_recovery(&mut self, rel: &str) -> bool {
        let retained = self.has_retained_recovery(rel);
        self.clear_recovery_slot(rel, RecoverySlot::Editor);
        self.clear_recovery_slot(rel, RecoverySlot::Kanban);
        if retained {
            self.remove_parked_draft_rel(rel);
        }
        true
    }

    /// Load one recovered buffer into the editor as dirty. If the note no
    /// longer exists it is recreated at its original vault-relative path.
    ///
    /// When only the Kanban page's copy exists, that is what comes back.
    /// When both slots exist, this loads the editor's; the banner passes
    /// the slot so the card edit can be restored on its own.
    pub fn restore_recovery(&mut self, rel: &str) -> bool {
        let slot = if self.recovery.load(rel).is_ok() {
            RecoverySlot::Editor
        } else if self.recovery.load_slot(rel, RecoverySlot::Kanban).is_ok() {
            RecoverySlot::Kanban
        } else {
            RecoverySlot::Editor
        };
        self.restore_recovery_slot(rel, slot)
    }

    /// Load one slot's copy. The other slot for the same note stays on disk
    /// and on the banner.
    pub fn restore_recovery_slot(&mut self, rel: &str, slot: RecoverySlot) -> bool {
        if slot == RecoverySlot::Kanban {
            return match self.recovery.load_slot(rel, slot) {
                Ok(text)
                    if muninn_core::is_kanban(&text)
                        && muninn_core::Kanban::parse(&text).is_ok() =>
                {
                    self.restore_kanban_recovery(rel, &text, RecoverySlot::Kanban)
                }
                Ok(_) => false,
                Err(e) => {
                    self.error = Some(could_not_read_recovery(e));
                    false
                }
            };
        }
        let parked_draft = self.parked_draft_for_rel(rel);
        if let Some((_, draft)) = &parked_draft
            && draft.locked
        {
            self.error = Some(t(TextKey::LockRefusedSave).to_owned());
            return false;
        }
        if let Some((_, draft)) = &parked_draft
            && self.vault.notes.iter().all(|note| note.rel != rel)
        {
            return self.restore_missing_note_text(rel, &draft.text);
        }
        // Per-note encryption (#133): a banner row can outlive a note that
        // another writer locked during this session, and its `.txt` is the
        // plaintext buffer. Never restore it into the vault or the editor;
        // drop it the way the load/switch sweep would.
        if self.rel_is_locked(rel) {
            self.log_event("recovery", &format!("refused locked {rel}"));
            self.clear_recovery_slot(rel, RecoverySlot::Editor);
            self.clear_recovery_slot(rel, RecoverySlot::Kanban);
            return false;
        }
        // #38 review B2: a board's copy opens on Board, never as a note.
        if crate::board_safety::is_board_rel(rel) {
            return self.restore_board_recovery(rel);
        }
        let existing_id = self.vault.notes.iter().find(|n| n.rel == rel).map(|n| n.id);
        if parked_draft.is_some()
            && let Some(id) = existing_id
        {
            return self.restore_parked_recovery_note(rel, id);
        }
        // A kanban note's editor copy opens on the Kanban page when that is
        // the only copy (the slot both used to share). When the page already
        // has its own copy, this text is Write's buffer: it goes into the
        // editor below and the card edit stays where it is.
        if self.recovery.load_slot(rel, RecoverySlot::Kanban).is_err()
            && let Ok(text) = self.recovery.load(rel)
            && muninn_core::is_kanban(&text)
            && muninn_core::Kanban::parse(&text).is_ok()
        {
            return self.restore_kanban_recovery(rel, &text, RecoverySlot::Editor);
        }
        let Some(id) = existing_id else {
            return self.restore_missing_note(rel);
        };
        // Read the copy before flushing: a flush of the same note may save the
        // current buffer and clear the file we are about to load.
        let text = match self.recovery.load(rel) {
            Ok(text) => text,
            Err(e) => {
                self.error = Some(could_not_read_recovery(e));
                return false;
            }
        };
        // Never silently replace a different dirty buffer that is still open.
        if !self.flush_or_refuse_with(TextKey::ErrorSaveNoteBeforeRestore) {
            return false;
        }
        let path = self.vault.notes[id].path.clone();
        // An explicit restore replaces any older parked draft of this note.
        self.parked_drafts.remove(&path);
        // H-02: the note body comes from the vault's store, not std::fs, so a
        // logical browser/SAF vault restores against its real bytes.
        let source = self
            .vault
            .store()
            .read_to_string(&path)
            .unwrap_or_else(|_| self.vault.notes[id].source.clone());
        self.selected = Some(id);
        self.selected_path = Some(path);
        self.graph_cards_changed();
        self.editor.replace_text(text.clone());
        self.editor.anchor = 0;
        self.editor.focus = 0;
        self.saved = source;
        self.expected_disk = self.vault.disk_state(id).ok();
        if self.conflict.as_ref().is_some_and(|c| c.note_id == id) {
            self.conflict = None;
        }
        self.dirty_at = Some(self.now);
        self.error = None;
        // The persisted copy and the buffer now agree; do not rewrite it just
        // because the debounce clock restarted.
        self.recovery_rel = Some(rel.to_owned());
        self.recovery_text = Some(text);
        self.recovery_at = None;
        self.recovery_written_at = Some(self.now);
        self.recovery_pending_text = None;
        // A flush above may have cleared the copy for this very note. Keep the
        // restored buffer recoverable until it is saved again.
        let buffer = self.editor.text.clone();
        if let Err(e) = self.recovery.save(rel, &buffer) {
            self.error = Some(could_not_persist_recovery(e));
        }
        self.log_event("recovery", &format!("restored {rel}"));
        self.recovered
            .retain(|entry| !(entry.rel == rel && entry.slot == RecoverySlot::Editor));
        true
    }

    /// Restore a draft held only in `parked_drafts` after its note reappeared
    /// in the index. Opening goes through the normal guarded note swap so a
    /// different unsaved buffer is never replaced.
    fn restore_parked_recovery_note(&mut self, rel: &str, id: usize) -> bool {
        if !self.flush_or_refuse_with(TextKey::ErrorSaveNoteBeforeRestore) {
            return false;
        }
        let target = self.vault.notes[id].path.clone();
        self.load_note_at(id, false);
        if self.selected != Some(id) || self.parked_drafts.contains_key(&target) {
            return false;
        }
        let text = self.editor.text.clone();
        self.recovery_rel = Some(rel.to_owned());
        self.recovery_text = Some(text.clone());
        self.recovery_at = None;
        self.recovery_written_at = Some(self.now);
        self.recovery_pending_text = None;
        if let Err(e) = self.recovery.save(rel, &text) {
            self.error = Some(could_not_persist_recovery(e));
        }
        self.log_event("recovery", &format!("restored {rel}"));
        self.recovered
            .retain(|entry| !(entry.rel == rel && entry.slot == RecoverySlot::Editor));
        true
    }

    /// Restore every listed buffer, each from its own slot. Each restored
    /// note is flushed to disk before the next one opens, so the last one
    /// stays in the editor.
    pub fn restore_all_recovery(&mut self) -> bool {
        let mut entries: Vec<(String, RecoverySlot)> = self
            .recovered
            .iter()
            .map(|entry| (entry.rel.clone(), entry.slot))
            .collect();
        // The card edit is restored before Write's buffer. Write's text for
        // a kanban note is usually still a kanban, and restoring it first
        // would take the page (and, before the guard above, the file).
        entries.sort_by_key(|(_, slot)| match slot {
            RecoverySlot::Kanban => 0,
            RecoverySlot::Editor => 1,
        });
        let mut restored = true;
        for (rel, slot) in entries {
            restored &= self.restore_recovery_slot(&rel, slot);
        }
        restored
    }

    fn restore_missing_note(&mut self, rel: &str) -> bool {
        let text = match self.recovery.load(rel) {
            Ok(text) => text,
            Err(e) => {
                self.error = Some(could_not_read_recovery(e));
                return false;
            }
        };
        self.restore_missing_note_text(rel, &text)
    }

    fn restore_missing_note_text(&mut self, rel: &str, text: &str) -> bool {
        // C-01: rebuilding a missing note ends in a reload; refuse if the open
        // buffer could not be saved so the recovery copy is not wasted.
        if !self.flush_or_refuse_with(TextKey::ErrorSaveNoteBeforeRestore) {
            return false;
        }
        if !safe_rel(rel) {
            self.error = Some(refusing_unsafe_recovery_path(rel));
            return false;
        }
        let path = self.vault.root.join(rel);
        // H-02: a sidecar's rel is untrusted (it lives in the state dir).
        // Refuse paths outside the vault, including through a symlinked folder
        // on a local filesystem, before creating folders or the note.
        if !self.restore_path_inside_vault(&path) {
            self.error = Some(refusing_unsafe_recovery_path(rel));
            return false;
        }
        let store = self.vault.store();
        if let Some(parent) = path.parent()
            && let Err(e) = store.create_dir_all(parent)
        {
            self.error = Some(could_not_recreate_note_folder(e));
            return false;
        }
        // `create_dir_all` may have followed a symlink planted inside the
        // vault; check containment again now that the parents exist.
        if !self.restore_path_inside_vault(&path) {
            self.error = Some(refusing_unsafe_recovery_path(rel));
            return false;
        }
        if let Err(e) = store.create_new(&path, text.as_bytes()) {
            self.error = Some(if e.kind() == io::ErrorKind::AlreadyExists {
                muninn_i18n::already_exists(rel)
            } else {
                could_not_recreate_note(e)
            });
            return false;
        }
        // The text is on disk now, so this copy has served its purpose.
        self.clear_recovery(rel);
        // An explicit recovery restore supersedes any older parked draft for
        // this path, so the reload shows the restored text.
        self.remove_parked_draft_rel(rel);
        self.reload(Some(path));
        true
    }

    /// H-02: is `path` safely below the vault root for a recovery restore?
    ///
    /// Lexically it must be a normal relative path. A local filesystem store
    /// additionally resolves symlinks through `doc_sync::inside_vault`; a
    /// logical store has no host symlinks, so the lexical rule is complete
    /// (matching `doc_sync`'s browser branch) and must not be sent to the
    /// native filesystem's `canonicalize` on a synthetic root.
    fn restore_path_inside_vault(&self, path: &Path) -> bool {
        let root = &self.vault.root;
        let Ok(rel) = path.strip_prefix(root) else {
            return false;
        };
        if rel.as_os_str().is_empty()
            || !rel
                .components()
                .all(|part| matches!(part, std::path::Component::Normal(_)))
        {
            return false;
        }
        if self.vault.store().capabilities().local_path {
            crate::doc_sync::inside_vault(root, path)
        } else {
            true
        }
    }

    // ---- SAF-03: external-change watcher (metadata polling) ------------------

    /// Re-baseline the watcher after this process writes to the vault, so our
    /// own atomic writes are not mistaken for somebody else's edits.
    pub(crate) fn refresh_watch(&mut self) {
        let next = watch::snapshot(&self.vault);
        #[cfg(feature = "native")]
        if self
            .watched
            .as_ref()
            .is_some_and(|previous| previous.images != next.images)
        {
            self.clear_preview_images();
            self.note_ocr_images_changed();
        }
        self.watched = Some(next);
    }

    /// Compare vault metadata with the last snapshot every
    /// [`WATCH_INTERVAL`] seconds.
    ///
    /// Safe behaviour:
    /// - A dirty note that changed under us raises a conflict and keeps the
    ///   buffer untouched.
    /// - Any other change (new/deleted note, folder change, a clean note's
    ///   content) reloads the vault and re-scans the sidebar/graph while
    ///   preserving selection, mode, scope and collapsed folders.
    /// - While the open buffer is dirty, an unrelated change first flushes
    ///   that buffer through the normal guarded save and then reloads. If the
    ///   save cannot complete, the old baseline is kept and the reload waits
    ///   for a clean tick (or a conflict resolution) instead of discarding the
    ///   buffer.
    pub(crate) fn watch_tick(&mut self, t: f64) -> bool {
        if t - self.last_watch < WATCH_INTERVAL {
            return false;
        }
        self.last_watch = t;
        // native: never reload across a sync batch.
        #[cfg(feature = "native")]
        if self.sync_ui.phase.is_running() {
            return false;
        }
        let snapshot = watch::snapshot(&self.vault);
        let Some(previous) = self.watched.take() else {
            self.watched = Some(snapshot);
            return false;
        };
        if previous == snapshot {
            self.watched = Some(snapshot);
            return false;
        }
        if previous.notes == snapshot.notes
            && previous.dirs == snapshot.dirs
            && previous.images != snapshot.images
        {
            self.watched = Some(snapshot);
            self.clear_preview_images();
            #[cfg(feature = "ocr")]
            self.note_ocr_images_changed();
            return true;
        }
        // A pending conflict already owns the next user action; do not stack
        // another one or reload underneath the resolution bar.
        if self.conflict.is_some() {
            if previous.images != snapshot.images {
                self.clear_preview_images();
                #[cfg(feature = "ocr")]
                self.note_ocr_images_changed();
            }
            self.watched = Some(snapshot);
            return false;
        }
        if self.properties_edit_pending() {
            // Keep the pending Properties rows on screen; retry after the modal
            // is saved or cancelled instead of discarding them under the user.
            self.watched = Some(previous);
            return false;
        }
        if let Some(id) = self.selected {
            let rel = self.vault.notes[id].rel.clone();
            let before = previous.note(&rel);
            let after = snapshot.note(&rel);
            if before != after && self.dirty() {
                let reason = if after.is_none() {
                    ConflictReason::Deleted
                } else {
                    ConflictReason::Modified
                };
                self.raise_conflict(id, reason, after);
                self.watched = Some(snapshot);
                return true;
            }
        }
        if self.dirty() {
            // The change is elsewhere (the selected note was checked above).
            // Save the buffer first, then reload; if the save cannot complete
            // (conflict or IO error) keep the old baseline so the pending
            // change is still picked up once the buffer is clean.
            self.flush();
            if self.dirty() {
                self.watched = Some(previous);
                return false;
            }
        }
        let select = self.selected_path.clone();
        let (editor_focused, search_focused) = (self.editor.focused, self.search.focused);
        self.reload(select);
        self.editor.focused = editor_focused;
        self.search.focused = search_focused;
        self.log_event("watch", &format!("reload notes={}", self.vault.notes.len()));
        true
    }

    pub(crate) fn selected_rel(&self) -> Option<&str> {
        let id = self.selected?;
        self.vault.notes.get(id).map(|note| note.rel.as_str())
    }

    /// Conflict resolution 1/3: overwrite the other writer's file with the
    /// editor buffer through the atomic write path.
    pub fn resolve_conflict_keep_mine(&mut self) -> bool {
        let Some(conflict) = self.conflict.take() else {
            return false;
        };
        // The editor buffer must belong to the note the conflict names; never
        // write one note's text into another note's file.
        let buffer_matches = self.selected == Some(conflict.note_id)
            && self.vault.notes.get(conflict.note_id).is_some_and(|note| {
                self.selected_path
                    .as_ref()
                    .is_some_and(|path| path == &note.path)
            });
        if !buffer_matches {
            self.conflict = Some(conflict);
            self.error = Some(t(TextKey::ErrorSaveNoteBeforeRestore).to_owned());
            return false;
        }
        let text = self.editor.text.clone();
        // Per-note encryption (#133): keeping the buffer of a locked note
        // means writing a fresh envelope, never the plaintext. Without a
        // session the conflict stays up and nothing is written.
        let locked = self
            .vault
            .notes
            .get(conflict.note_id)
            .is_some_and(|note| note.is_locked());
        // M-06: never write a conflict resolution across a running sync batch,
        // least of all a sealed envelope the sync snapshot could race.
        if self.sync_running() {
            self.error = Some(t(TextKey::SyncStatusWaitForRun).to_owned());
            self.conflict = Some(conflict);
            return false;
        }
        let sealed = if locked {
            match self.seal_for_write(conflict.note_id, &text) {
                Some(sealed) => Some(sealed),
                None => {
                    self.conflict = Some(conflict);
                    return false;
                }
            }
        } else {
            None
        };
        self.write_conflict_keep_mine(conflict, text, sealed)
    }

    fn write_conflict_keep_mine(
        &mut self,
        conflict: ConflictState,
        text: String,
        sealed: Option<(String, u64)>,
    ) -> bool {
        let id = conflict.note_id;
        // The other writer's bytes (an envelope for a locked note) are the
        // preimage of this overwrite; record them only when it lands.
        let preimage = self.history_preimage(id);
        let written = match sealed.as_ref() {
            // The sealed write also installs the exact plaintext as the
            // session overlay, so the index reflects this conflict resolution.
            Some((envelope, _)) => self.vault.write_locked_note(id, envelope, &text),
            None => self.vault.write_note(id, &text),
        };
        match written {
            Ok(()) => {
                self.record_history_preimage(preimage);
                self.record_saved_note(id, text, sealed);
                // Plaintext, as after a sealed autosave: dirty detection keeps
                // comparing the buffer with what the user typed.
                if let Some(rel) = self.note_rel(id) {
                    self.clear_recovery(&rel);
                }
                self.refresh_watch();
                true
            }
            Err(e) => {
                self.error = Some(could_not_save(e));
                self.conflict = Some(conflict);
                false
            }
        }
    }

    /// Conflict resolution 2/3: discard the buffer and load the disk bytes.
    /// If the file was deleted, leave the empty no-note state.
    pub fn resolve_conflict_load_theirs(&mut self) -> bool {
        let Some(conflict) = self.conflict.take() else {
            return false;
        };
        // Per-note encryption (#133): the disk bytes are an envelope, and the
        // ordinary reload would put them in the editor buffer. Drop the
        // session and show the locked-note page instead; the user unlocks it
        // again to read what is on disk.
        let locked = self
            .vault
            .notes
            .get(conflict.note_id)
            .is_some_and(|note| note.is_locked());
        if locked {
            self.forget_unlocked_note(conflict.note_id);
            self.load_note_at(conflict.note_id, false);
            return true;
        }
        match self.load_disk_into_editor(conflict.note_id) {
            Ok(()) => true,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                self.clear_open_note();
                self.refresh_index_only();
                true
            }
            Err(e) => {
                self.error = Some(could_not_reload_note(e));
                self.conflict = Some(conflict);
                false
            }
        }
    }

    /// Conflict resolution 3/3: write the buffer to a sibling
    /// `Title (conflict YYYYMMDD-HHMMSS).md`, then load the original disk
    /// bytes into the editor.
    pub fn resolve_conflict_save_copy(&mut self) -> bool {
        let Some(conflict) = self.conflict.take() else {
            return false;
        };
        let Some(note) = self.vault.notes.get(conflict.note_id) else {
            self.clear_open_note();
            return true;
        };
        // Per-note encryption (#133): a plaintext sibling would put the body
        // outside the envelope, and a copy sealed under the original note id
        // would not open under its new name anyway (v2 binds `note=`). A
        // same-key copy under a new id (`seal_as`) is a later refinement, so
        // refuse here and leave the conflict for the other two resolutions.
        let locked = note.is_locked();
        let mine = self.editor.text.clone();
        if locked {
            self.conflict = Some(conflict);
            return false;
        }
        let title = format!("{} (conflict {})", note.title, conflict_stamp());
        let folder = note.folder().to_owned();
        let original = note.path.clone();
        // H-02/M-01: write the full typed body through the vault's atomic store
        // in one step. Creating the default stub first and then writing it with
        // std::fs bypassed OPFS/SAF and could leave an empty orphan copy.
        if let Err(e) = self.vault.create_note_with_body_in(&title, &folder, &mine) {
            self.error = Some(could_not_save_copy(e));
            self.conflict = Some(conflict);
            return false;
        }
        // The copy is now the buffer's home. Show what the original holds; if
        // it disappeared, fall back to the empty state and index the copy.
        match self.load_disk_into_editor(conflict.note_id) {
            Ok(()) => {
                // Re-scan so the copy appears in the sidebar, keeping the
                // original open (its bytes now equal the editor buffer).
                self.reload(Some(original));
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                self.clear_open_note();
                self.refresh_index_only();
            }
            Err(e) => {
                self.error = Some(could_not_reload_note(e));
                self.conflict = Some(conflict);
                return false;
            }
        }
        true
    }

    /// Read the note file back into the editor, replacing the buffer and the
    /// expected disk identity.
    pub(crate) fn load_disk_into_editor(&mut self, note_id: usize) -> io::Result<()> {
        let path = self
            .vault
            .notes
            .get(note_id)
            .map(|note| note.path.clone())
            .ok_or_else(|| {
                io::Error::new(io::ErrorKind::NotFound, t(TextKey::NoteNoLongerIndexed))
            })?;
        // H-02: read through the vault's store so conflict "Load theirs" works
        // on logical (OPFS/SAF) vaults instead of calling std::fs on a path the
        // host cannot open.
        let source = self.vault.store().read_to_string(&path)?;
        // EDT-02: resolving a conflict by loading the disk bytes discards the
        // buffer's undo stack; the parked snapshot must go with it.
        self.forget_editor(&path);
        self.editor.replace_text(source.clone());
        self.editor.anchor = 0;
        self.editor.focus = 0;
        self.saved = source.clone();
        self.expected_disk = self.vault.disk_state(note_id).ok();
        if let Some(note) = self.vault.notes.get_mut(note_id) {
            note.source = source;
        }
        self.vault.reindex();
        self.graph.sync(&self.vault);
        self.graph_cards_changed();
        self.dirty_at = None;
        self.error = None;
        if let Some(rel) = self.vault.notes.get(note_id).map(|n| n.rel.clone()) {
            self.clear_recovery(&rel);
        }
        self.refresh_watch();
        Ok(())
    }

    fn raise_conflict(
        &mut self,
        note_id: usize,
        reason: ConflictReason,
        observed: Option<DiskState>,
    ) {
        let kind = match reason {
            ConflictReason::Modified => "modified",
            ConflictReason::Deleted => "deleted",
        };
        let rel = self
            .vault
            .notes
            .get(note_id)
            .map_or("(missing)", |note| note.rel.as_str())
            .to_owned();
        self.log_event("conflict", &format!("{rel} {kind}"));
        self.conflict = Some(ConflictState {
            note_id,
            expected: self.expected_disk,
            observed,
            reason,
        });
        self.dirty_at = Some(CONFLICT_PAUSED);
        self.error = None;
    }

    fn clear_open_note(&mut self) {
        if let Some(path) = self.selected_path.clone() {
            self.forget_editor(&path);
        }
        self.selected = None;
        self.graph_cards_changed();
        self.selected_path = None;
        self.editor.replace_text("");
        self.saved.clear();
        self.expected_disk = None;
        self.conflict = None;
        self.dirty_at = None;
    }

    /// H-03: snapshot the plaintext overlay of every locked note that has a
    /// live session in this window. The vault holds overlays in memory only,
    /// so a reopen built from disk envelopes would otherwise lose them while
    /// `lock_sessions` still believes the notes are unlocked.
    fn unlocked_overlays(&self) -> Vec<UnlockedOverlay> {
        self.vault
            .notes
            .iter()
            .filter(|note| note.is_locked() && self.lock_sessions.contains(&note.rel))
            .filter_map(|note| {
                note.readable_source().map(|text| UnlockedOverlay {
                    rel: note.rel.clone(),
                    text: text.to_owned(),
                    envelope: note.source.clone(),
                })
            })
            .collect()
    }

    /// H-03: reinstall the snapshotted overlays on a freshly opened vault and
    /// drop sessions for notes that no longer exist, are no longer locked, or
    /// whose stored envelope changed while unlocked. Only notes whose new disk
    /// source still equals the original envelope keep their overlay/session.
    fn reinstall_unlocked_overlays(&mut self, overlays: Vec<UnlockedOverlay>) {
        let live_locked: HashSet<String> = self
            .vault
            .notes
            .iter()
            .filter(|note| note.is_locked())
            .map(|note| note.rel.clone())
            .collect();
        self.lock_sessions
            .retain_rels(|rel| live_locked.contains(rel));
        for overlay in overlays {
            if !self.lock_sessions.contains(&overlay.rel) {
                continue;
            }
            let matched = self
                .vault
                .notes
                .iter()
                .find(|note| {
                    note.rel == overlay.rel && note.is_locked() && note.source == overlay.envelope
                })
                .map(|note| note.id);
            if let Some(id) = matched {
                self.vault.set_unlocked_source(id, overlay.text);
                continue;
            }
            let path = self
                .vault
                .notes
                .iter()
                .find(|note| note.rel == overlay.rel)
                .map(|note| note.path.clone())
                .unwrap_or_else(|| self.vault.root.join(&overlay.rel));
            self.lock_sessions.remove(&overlay.rel);
            self.forget_editor(&path);
            self.clear_recovery(&overlay.rel);
            self.log_event(
                "lock",
                &format!("{}: overlay dropped after envelope change", overlay.rel),
            );
        }
    }

    /// H-04: after a reopen replaced the positional note ids, point `selected`
    /// (and a pending conflict) back at the same note by path/rel. If the note
    /// vanished, clear the selection and editor so the stale id can never
    /// address a different file.
    fn rebind_selected_after_reopen(
        &mut self,
        selected_rel: Option<String>,
        selected_path: Option<PathBuf>,
        conflict_rel: Option<String>,
        selected_locked: bool,
    ) {
        let id = selected_rel
            .as_deref()
            .and_then(|rel| {
                self.vault
                    .notes
                    .iter()
                    .find(|note| note.rel == rel)
                    .map(|note| note.id)
            })
            .or_else(|| {
                selected_path.as_ref().and_then(|path| {
                    self.vault
                        .notes
                        .iter()
                        .find(|note| &note.path == path)
                        .map(|note| note.id)
                })
            });
        match id {
            Some(id) => {
                self.selected = Some(id);
                self.selected_path = Some(self.vault.notes[id].path.clone());
                if self.conflict.is_some() {
                    let new_conflict = conflict_rel.as_deref().and_then(|rel| {
                        self.vault
                            .notes
                            .iter()
                            .find(|note| note.rel == rel)
                            .map(|note| note.id)
                    });
                    match new_conflict {
                        Some(note_id) => {
                            if let Some(conflict) = self.conflict.as_mut() {
                                conflict.note_id = note_id;
                            }
                        }
                        None => {
                            self.conflict = None;
                            self.dirty_at = None;
                        }
                    }
                }
            }
            None => {
                let has_open = self.selected.is_some() || self.selected_path.is_some();
                let preserve_unsaved = self.selected.is_some()
                    && (self.editor.text != self.saved || self.conflict.is_some());
                let mut saved_recovery = false;
                let mut retained_draft: Option<(PathBuf, ParkedDraft)> = None;
                if has_open && preserve_unsaved {
                    let rel = selected_rel.clone().or_else(|| {
                        selected_path
                            .as_ref()
                            .and_then(|path| muninn_core::rel_path(path, &self.vault.root))
                    });
                    let path = selected_path
                        .clone()
                        .or_else(|| rel.as_ref().map(|rel| self.vault.root.join(rel)));
                    let mut draft = ParkedDraft {
                        text: self.editor.text.clone(),
                        saved: self.saved.clone(),
                        expected_disk: self.expected_disk,
                        conflict: self.conflict.clone(),
                        dirty_at: self.dirty_at,
                        locked: selected_locked,
                        retained_recovery: false,
                    };
                    // A locked note's plaintext draft must never go to the
                    // recovery store. An unlocked one goes there when possible;
                    // if reading/writing the store fails, keep the draft in
                    // path-keyed memory and expose it through the recovery
                    // banner/action instead of clearing it silently.
                    let mut retain = selected_locked;
                    if !selected_locked {
                        if let Some(rel) = rel.as_deref() {
                            match self.recovery.save(rel, &draft.text) {
                                Ok(()) => saved_recovery = true,
                                Err(error) => {
                                    self.error = Some(could_not_persist_recovery(error));
                                    retain = true;
                                }
                            }
                        } else {
                            retain = true;
                        }
                    }
                    draft.retained_recovery = retain;
                    if retain && let Some(path) = path {
                        retained_draft = Some((path, draft));
                    }
                }
                if has_open {
                    self.clear_open_note();
                } else {
                    self.conflict = None;
                    self.dirty_at = None;
                }
                let mut retained_saved = false;
                if let Some((path, draft)) = retained_draft {
                    self.parked_drafts.insert(path, draft);
                    retained_saved = true;
                }
                if saved_recovery || retained_saved {
                    self.refresh_recovered_rows();
                }
            }
        }
    }

    /// Re-scan the vault without changing what the editor shows or selects.
    ///
    /// H-03/H-04: the reopened vault is a fresh index from disk envelopes, so
    /// live unlocked-note overlays are snapshotted and reinstalled, and the
    /// positional selection (and conflict note id) is rebound by path/rel
    /// instead of being left pointing at whatever note now owns the old id.
    /// `refresh_index_only` keeps the editor buffer, so a clean selected note
    /// whose file changed during the run would still show and save the
    /// pre-sync text. Reload just that clean editor from the refreshed index.
    pub(crate) fn refresh_clean_selected_note(&mut self) {
        if self.conflict.is_some() || self.dirty() {
            return;
        }
        let Some(id) = self.selected else {
            return;
        };
        let Some(note) = self.vault.notes.get(id) else {
            return;
        };
        let changed = note
            .readable_source()
            .is_some_and(|source| source != self.saved);
        if !changed || note.is_locked() {
            return;
        }
        if let Err(error) = self.load_disk_into_editor(id) {
            self.error = Some(muninn_i18n::could_not_reload_note(error));
        }
    }

    pub(crate) fn refresh_index_only(&mut self) {
        // Re-read through the vault's own store: an `FsStore` is the same
        // filesystem walk as before, while a browser vault keeps its OPFS
        // mirror instead of falling back to a native root.
        let overlays = self.unlocked_overlays();
        let selected_rel = self
            .selected
            .and_then(|id| self.vault.notes.get(id))
            .map(|note| note.rel.clone());
        let selected_path = self.selected_path.clone().or_else(|| {
            self.selected
                .and_then(|id| self.vault.notes.get(id))
                .map(|note| note.path.clone())
        });
        let conflict_rel = self
            .conflict
            .as_ref()
            .and_then(|conflict| self.vault.notes.get(conflict.note_id))
            .map(|note| note.rel.clone());
        let selected_locked = self
            .selected
            .and_then(|id| self.vault.notes.get(id))
            .is_some_and(|note| note.is_locked());
        if let Ok(vault) = Vault::open(self.vault.store()) {
            self.vault = vault;
            self.clear_preview_images();
            crate::doc_sync::register_store(&self.vault.store());
            self.reinstall_unlocked_overlays(overlays);
            self.rebind_selected_after_reopen(
                selected_rel,
                selected_path,
                conflict_rel,
                selected_locked,
            );
            self.prune_editors();
            self.list_sidebar_boards();
            self.graph.sync(&self.vault);
            self.graph_cards_changed();
            self.refresh_watch();
            self.refresh_vault_index();
            self.refresh_trash();
            self.refresh_history();
        }
    }

    /// #439 Refresh: re-read the vault through the path-safe reload path.
    ///
    /// Note ids are positional, so an external add, delete or rename can make
    /// the old id point at another file. Saves the buffer first, then reloads
    /// and re-resolves the selection by path; a failed save leaves the old
    /// vault and buffer untouched. A vault over [`SCAN_SYNC_LIMIT`] uses the
    /// chunked startup scan instead of reading every body on this frame.
    pub(crate) fn rescan_vault_index_from_disk(&mut self) {
        if !self.flush_or_refuse() {
            return;
        }
        if self.vault.notes.len() > SCAN_SYNC_LIMIT {
            self.start_index_rescan();
            return;
        }
        self.reload(self.selected_path.clone());
    }

    /// Begin the chunked scan behind a large vault's index refresh, keeping the
    /// open note by path for the install. A scan whose walk now fits under
    /// [`SCAN_SYNC_LIMIT`] falls back to the ordinary synchronous reload.
    fn start_index_rescan(&mut self) -> bool {
        if !self.save_board() {
            self.error = Some(t(TextKey::ErrorSaveBoardBeforeRescan).to_owned());
            return false;
        }
        let started = ScanTimer::now();
        let restore = self.selected_rel().map(str::to_owned);
        match Vault::scan_start_with(self.vault.store()) {
            Ok(job) => {
                let total = job.total();
                let walk_ms = started.elapsed_ms();
                if total <= SCAN_SYNC_LIMIT {
                    self.reload(self.selected_path.clone());
                    return true;
                }
                self.restore_after_scan = restore;
                self.scan_field.focused = true;
                self.scan = Some(job);
                self.scan_work_ms = walk_ms;
                self.scan_started = Some(started);
                self.log_event("scan-start", &format!("total={total}"));
                true
            }
            Err(e) => {
                self.error = Some(could_not_read_vault(e));
                false
            }
        }
    }

    pub(crate) fn flush(&mut self) {
        self.save_now();
    }

    /// C-01: save the open note and report whether it is clean enough to
    /// navigate away from or mutate the vault under. A conflict, a running
    /// sync, a lock refusal or an IO failure leaves the buffer dirty; the
    /// caller must then refuse its action instead of replacing or reloading
    /// the editor. `why` is the catalogued refusal shown in the status bar so
    /// the user knows why nothing happened; a pending conflict bar stays up.
    fn flush_or_refuse_with(&mut self, why: TextKey) -> bool {
        self.flush();
        if !self.dirty() && self.conflict.is_none() {
            return true;
        }
        self.error = Some(t(why).to_owned());
        self.log_event("save-refused", why.id());
        false
    }

    /// C-01's default refusal for navigation and note mutations. The current
    /// buffer and any conflict remain untouched for the user to resolve.
    fn flush_or_refuse(&mut self) -> bool {
        self.flush_or_refuse_with(TextKey::ErrorSaveNoteBeforeRestore)
    }

    pub(crate) fn reload(&mut self, select: Option<PathBuf>) {
        // C-01: a reopen replaces the editor and index. Never do that over a
        // buffer that could not be saved; callers such as board rename and the
        // watcher rely on this guard to keep the dirty buffer/conflict intact.
        if self.properties_edit_pending() {
            self.error = Some(t(TextKey::ErrorSaveNoteBeforeRestore).to_owned());
            return;
        }
        if !self.flush_or_refuse() {
            return;
        }
        let path = select.or_else(|| self.selected_path.clone());
        // H-03: keep unlocked plaintext overlays across the disk-envelope
        // reopen; the fresh vault starts with no overlays.
        let overlays = self.unlocked_overlays();
        // EDT-02: park the editor before the selection resets below; a same-note
        // reload replaces it only if the reloaded text still matches.
        self.stash_editor();
        // The vault's store, not a fresh filesystem load: a browser build
        // re-reads its OPFS mirror, and the native `FsStore` walk is unchanged.
        match Vault::open(self.vault.store()) {
            Ok(v) => {
                self.vault = v;
                self.clear_preview_images();
                crate::doc_sync::register_store(&self.vault.store());
                self.reinstall_unlocked_overlays(overlays);
                self.list_sidebar_boards();
                self.graph.sync(&self.vault);
                self.graph_cards_changed();
                if self.mode == Mode::Board {
                    self.refresh_boards();
                }
                // A later successful scan proves the startup failure is gone.
                self.startup_error = None;
                // Reloads keep the note by path identity; save its caret before
                // the id-based selection is rebuilt below.
                self.sync_history_caret();
                self.selected = None;
                self.selected_path = None;
                self.prune_note_lists();
                let id = path
                    .and_then(|p| self.vault.notes.iter().find(|n| n.path == p).map(|n| n.id))
                    .or_else(|| self.vault.notes.first().map(|n| n.id));
                if let Some(id) = id {
                    self.load_note(id, true);
                } else {
                    self.editor.replace_text("");
                    self.saved.clear();
                    self.save_settings();
                }
                self.prune_editors();
                self.needs_fit = true;
                self.search.focused = false;
                self.refresh_watch();
                self.refresh_vault_index();
                self.refresh_trash();
                self.refresh_history();
                #[cfg(feature = "ocr")]
                self.note_ocr_images_changed();
            }
            Err(e) => self.error = Some(could_not_read_vault(e)),
        }
    }

    /// Retry the startup scan after [`State::startup_error`]. A small vault is
    /// scanned synchronously; a large one starts the same chunked path as
    /// startup, and `poll` completes it. On failure the error is refreshed.
    ///
    /// The open board is saved first, like before a board or vault switch; a
    /// board that cannot be saved refuses the rescan, so the drawing is never
    /// dropped by the vault the scan installs.
    pub fn retry_startup(&mut self) -> bool {
        if !self.save_board() {
            self.error = Some(t(TextKey::ErrorSaveBoardBeforeRescan).to_owned());
            return false;
        }
        let started = ScanTimer::now();
        match Vault::scan_start_with(self.vault.store()) {
            Ok(mut job) => {
                let total = job.total();
                let walk_ms = started.elapsed_ms();
                if total <= SCAN_SYNC_LIMIT {
                    job.read_chunk(usize::MAX);
                    let vault = job.finish();
                    // Same semantics as the synchronous startup scan: walk,
                    // reads and reindex, but not the install.
                    self.load_ms = started.elapsed_ms();
                    return self.install_scanned_vault(vault);
                } else {
                    self.startup_error = None;
                    self.error = None;
                    self.restore_after_scan = None;
                    self.scan_field.focused = true;
                    self.scan = Some(job);
                    self.scan_work_ms = walk_ms;
                    self.scan_started = Some(started);
                    self.log_event("scan-start", &format!("total={total}"));
                }
                true
            }
            Err(e) => {
                self.startup_error = Some(could_not_read_vault(e));
                false
            }
        }
    }

    /// True while the startup scan is still reading note bodies. The view shows
    /// the progress page and `poll` advances the scan; no partial vault is
    /// exposed.
    #[must_use]
    pub fn loading(&self) -> bool {
        self.scan.is_some()
    }

    /// Progress as `(files done, files total)` while loading.
    #[must_use]
    pub fn load_progress(&self) -> Option<(usize, usize)> {
        self.scan.as_ref().map(|job| (job.done(), job.total()))
    }

    /// Test-only: set how much reading one poll tick may do before yielding.
    ///
    /// Production always runs with [`SCAN_BUDGET`] and never calls this. A test
    /// may pass [`Duration::ZERO`] to restore the one-[`SCAN_CHUNK`]-granule
    /// cadence, so loading-page states (cancel, quit or write settings while
    /// scanning) stay reachable with a small fixture. This is a test hook, not
    /// configuration.
    #[doc(hidden)]
    pub fn set_scan_budget(&mut self, budget: Duration) {
        self.scan_budget = budget;
    }

    /// Read note bodies for up to [`SCAN_BUDGET`] — several [`SCAN_CHUNK`]
    /// granules — and install the vault when the last file lands. Returns true
    /// when something visible changed (progress or the finished vault), so
    /// `poll` can wake the window.
    pub(crate) fn scan_tick(&mut self) -> bool {
        let Some(job) = self.scan.as_mut() else {
            return false;
        };
        let read_started = ScanTimer::now();
        #[cfg(feature = "native")]
        let deadline = Instant::now() + self.scan_budget;
        loop {
            job.read_chunk(SCAN_CHUNK);
            #[cfg(feature = "native")]
            if job.is_done() || Instant::now() >= deadline {
                break;
            }
            // Without a monotone clock, one chunk per tick is the budget.
            #[cfg(not(feature = "native"))]
            if job.is_done() {
                break;
            }
        }
        // One measurement per tick: the whole read loop, counted once.
        self.scan_work_ms += read_started.elapsed_ms();
        if !job.is_done() {
            return true;
        }
        let Some(job) = self.scan.take() else {
            return false;
        };
        let total = job.total();
        let finish_started = ScanTimer::now();
        let vault = job.finish();
        // The reindex runs once, after the last read. It is scan work; the
        // install below is not, matching the synchronous path and a vault open.
        self.scan_work_ms += finish_started.elapsed_ms();
        self.load_ms = self.scan_work_ms;
        let wall_ms = self
            .scan_started
            .take()
            .map_or(0.0, |started| started.elapsed_ms());
        if !self.install_scanned_vault(vault) {
            self.log_event("scan-aborted", "the open board could not be saved");
            return true;
        }
        self.log_event(
            "scan-complete",
            &format!(
                "notes={} total={} load_ms={:.1} wall_ms={:.1}",
                self.vault.notes.len(),
                total,
                self.load_ms,
                wall_ms
            ),
        );
        true
    }

    /// Escape on the loading screen: abandon the scan and leave the app on the
    /// startup error page with Retry. The placeholder vault stays empty — a
    /// half-read index is never installed.
    pub fn cancel_scan(&mut self) -> bool {
        let Some(job) = self.scan.take() else {
            return false;
        };
        let (done, total) = (job.done(), job.total());
        self.scan_started = None;
        self.restore_after_scan = None;
        self.scan_field.focused = false;
        self.startup_error = Some(scan_cancelled(done, total));
        self.log_event("scan-cancelled", &format!("done={done} total={total}"));
        true
    }

    /// Replace the placeholder with a finished scan: build the graph, reopen
    /// the session's note (or the first one) and start watching the folder.
    ///
    /// Unsaved drawing is saved into its own vault first. If that save fails
    /// the scan is abandoned (false): the open board, its drawing and the
    /// current vault stay as they are, as when a board or vault switch is
    /// refused.
    fn install_scanned_vault(&mut self, vault: Vault) -> bool {
        // The scan re-reads the vault that is already open (startup or Retry),
        // so the open board and its view stay: clearing them here would also
        // write `board: null` to settings below and lose the restore. Only a
        // scan of another root starts the boards over.
        let same_vault = vault.root == self.vault.root;
        if !self.save_board() {
            self.restore_after_scan = None;
            self.scan_field.focused = false;
            self.error = Some(t(TextKey::ErrorSaveBoardBeforeRescan).to_owned());
            return false;
        }
        // C-01: installing a fresh index resets the editor below; never do
        // that while the open note still has unsaved edits (unless the caller
        // already saved them through the guarded flush).
        if !self.flush_or_refuse() {
            self.restore_after_scan = None;
            self.scan_field.focused = false;
            return false;
        }
        // H-03: snapshot unlocked plaintext overlays before the fresh index
        // replaces the vault that carries them.
        let overlays = self.unlocked_overlays();
        let (selected_rel, selected_path, had_selection) = self.scanned_selection();
        self.reset_installed_vault(vault, overlays, same_vault);
        let restore = self.restore_after_scan.take();
        let id = self.rebind_scan_selection(
            selected_rel.as_deref(),
            selected_path.as_ref(),
            had_selection,
            restore,
        );
        if let Some(id) = id {
            self.load_note(id, false);
        } else {
            self.clear_open_note();
        }
        self.finish_scanned_vault_install();
        true
    }

    fn scanned_selection(&self) -> (Option<String>, Option<PathBuf>, bool) {
        // H-04: keep the open note by path/rel across a re-index, just like a
        // reload, instead of letting its positional id land on another file.
        let selected_rel = self
            .selected
            .and_then(|id| self.vault.notes.get(id))
            .map(|note| note.rel.clone());
        let selected_path = self.selected_path.clone().or_else(|| {
            self.selected
                .and_then(|id| self.vault.notes.get(id))
                .map(|note| note.path.clone())
        });
        let had_selection = selected_rel.is_some() || selected_path.is_some();
        (selected_rel, selected_path, had_selection)
    }

    fn reset_installed_vault(
        &mut self,
        vault: Vault,
        overlays: Vec<UnlockedOverlay>,
        same_vault: bool,
    ) {
        #[cfg(feature = "native")]
        self.cancel_imports_for_switch();
        self.vault = vault;
        self.clear_preview_images();
        // A rescan, store switch or import install replaces the bytes behind
        // the read seam. Re-key the vault's version history to the installed
        // root as well, so records cannot bleed between vaults.
        self.history_backend = build_history_backend(&self.state_home, &self.vault.root);
        self.history_browser = None;
        self.history_return_editor = false;
        self.history_return_search = false;
        // A rescan or a browser store install replaces the bytes behind the
        // read seam too. The newest store for a root wins, and the old entry is
        // a weak handle that drops with the vault it belonged to.
        crate::doc_sync::register_store(&self.vault.store());
        self.reinstall_unlocked_overlays(overlays);
        self.prune_note_lists();
        self.list_sidebar_boards();
        self.scan_field.focused = false;
        self.startup_error = None;
        self.error = None;
        self.selected = None;
        self.selected_path = None;
        self.history.clear();
        self.history_index = 0;
        self.note_editors.clear();
        self.note_editors_order.clear();
        self.graph = Graph::new(&self.vault);
        self.graph_cards_changed();
        self.cam = Camera::new();
        self.graph_focus = None;
        self.graph_tag_hover = None;
        self.graph_hover = None;
        self.needs_fit = true;
        self.auto_fit = true;
        self.dragging = None;
        self.conflict = None;
        self.expected_disk = None;
        self.dirty_at = None;
        self.trash_undo = None;
        self.broken_panel = false;
        // The chunked path had no note bodies at startup, so this is where a
        // locked note's stale plaintext recovery copy is cleared (#132).
        self.sweep_locked_recovery();
        #[cfg(feature = "ocr")]
        {
            self.ocr_search_ready = false;
        }
        if !same_vault {
            self.clear_boards();
            self.clear_kanban();
            self.parked_drafts.clear();
        }
        self.refresh_boards();
    }

    fn rebind_scan_selection(
        &self,
        selected_rel: Option<&str>,
        selected_path: Option<&PathBuf>,
        had_selection: bool,
        restore: Option<String>,
    ) -> Option<usize> {
        let rebound = selected_rel
            .and_then(|rel| {
                self.vault
                    .notes
                    .iter()
                    .find(|note| note.rel == rel)
                    .map(|note| note.id)
            })
            .or_else(|| {
                selected_path.and_then(|path| {
                    self.vault
                        .notes
                        .iter()
                        .find(|note| &note.path == path)
                        .map(|note| note.id)
                })
            });
        rebound.or_else(|| {
            if had_selection {
                // The previously open note vanished in the new index; do not
                // silently select another file under its old id.
                None
            } else {
                restore
                    .and_then(|rel| {
                        self.vault
                            .notes
                            .iter()
                            .find(|note| note.rel == rel)
                            .map(|note| note.id)
                    })
                    .or_else(|| self.vault.notes.first().map(|note| note.id))
            }
        })
    }

    fn finish_scanned_vault_install(&mut self) {
        // #287: mirror the synchronous startup path, which focuses the
        // editor for the restored session (State::build calls
        // focus_editor when the mode is Editor). Without this a vault
        // over SCAN_SYNC_LIMIT notes launched into an unfocused editor.
        if self.mode == Mode::Editor {
            self.focus_editor();
        }
        let root = self.vault.root.clone();
        // #471: an Android folder vault's root is a synthetic tree identity,
        // not a local folder; Refresh re-indexes through it, and it must not
        // enter the recent-vault path list.
        if self.saf_open.is_none() {
            self.settings.push_recent(&root);
        }
        self.settings.last_vault = Some(root);
        self.save_settings();
        self.refresh_watch();
        self.refresh_vault_index();
        #[cfg(feature = "ocr")]
        self.request_ocr_plan();
        // native: a finished (or retried) startup scan replaces the vault:
        // rehydrate the Sync form from the binding saved for this canonical root.
        #[cfg(feature = "native")]
        {
            self.reflect_sync_binding();
            self.resume_tailnet_host();
        }
    }

    /// Install a vault built from caller-supplied bytes instead of a folder
    /// scan — the read seam a browser host uses (#240 slices 5–6).
    ///
    /// [`Vault::from_sources`] builds the index; the rest is the tail of a
    /// finished startup scan, so the graph, the first note and the placeholder's
    /// startup error are exactly what a scanned vault would produce. Nothing is
    /// written: `self.vault.root` stays the path note saves target, where a host
    /// with no write sink (the demo) gets the ordinary honest save errors.
    ///
    /// Returns `false` only when an unsaved board refuses to be replaced, as a
    /// rescan does.
    pub fn install_sources(&mut self, sources: &[NoteSource<'_>]) -> bool {
        let vault = Vault::from_sources(self.vault.root.clone(), sources);
        self.install_scanned_vault(vault)
    }

    /// Install a vault read through a caller-supplied store, the write-capable
    /// sibling of [`State::install_sources`] (#240 slice 6b).
    ///
    /// [`Vault::open`] indexes the bytes the store holds; the store stays the
    /// vault's read *and* write sink, so note saves, renames, moves and trash
    /// land where the host put them (OPFS in the browser). The rest is the tail
    /// of a finished startup scan, exactly as [`State::install_sources`] runs
    /// it. Errors are the store's own: a missing or unreadable root, or a
    /// read-only store that refuses to create a root it did not find.
    ///
    /// This installs the bytes behind one root; it does not switch vaults, so
    /// the recovery and lock records keep their keying. A host that is opening
    /// a *different* vault through a store wants
    /// [`State::switch_vault_with_store`], which re-keys them.
    pub fn install_store(&mut self, store: Arc<dyn VaultStore>) -> Result<(), String> {
        let vault = Vault::open(store).map_err(could_not_open_vault)?;
        if self.install_scanned_vault(vault) {
            Ok(())
        } else {
            Err(t(TextKey::ErrorSaveBoardBeforeRescan).to_owned())
        }
    }

    /// Begin naming a note in the current folder. Nothing is created until
    /// the field is submitted with a non-empty name; the new note then starts
    /// with the configured default template (see [`Self::set_note_template`]).
    pub fn new_note(&mut self) {
        let folder = self.current_folder();
        self.begin_new_note(&folder);
    }

    /// Begin naming a note in `folder`. Nothing is created until the field
    /// is submitted with a non-empty name.
    pub fn new_note_in(&mut self, folder: &str) {
        self.begin_new_note(folder);
    }

    /// Open the inline name field for `folder`, expanding it so the field
    /// stays visible. A plain New note never inherits an earlier template pick.
    pub fn begin_new_note(&mut self, folder: &str) {
        // #439: the index page is a surface over the note; creating one has to
        // leave it so the inline field and the new note are on screen.
        self.close_vault_index();
        self.begin_inline_prompt();
        self.new_note_template = None;
        self.collapsed.remove(folder);
        self.new_note_field.replace_text("");
        self.new_note_field.focused = true;
        self.new_note_prompt = Some(NamePrompt {
            folder: folder.to_owned(),
        });
    }

    /// Choose a file template from the picker and open the normal new-note
    /// title prompt; submission creates the note from that template in the
    /// current folder.
    pub fn begin_new_note_from_template(&mut self, template_rel: &str) {
        let folder = self.current_folder();
        self.begin_new_note(&folder);
        self.new_note_template = Some(template_rel.to_owned());
    }

    /// Shared start for the sidebar's inline fields: close the pointer menu and
    /// hand the keyboard to a prompt instead of the editor or search box.
    fn begin_inline_prompt(&mut self) {
        self.cancel_rename_board();
        self.reveal_sidebar();
        self.dismiss_palette();
        self.menu = None;
        self.vault_field.focused = false;
        self.editor.focused = false;
        self.search.focused = false;
    }

    /// Create the prompted note if the name is non-empty; an empty field
    /// cancels and creates nothing.
    pub fn submit_new_note(&mut self) {
        let Some(prompt) = self.new_note_prompt.take() else {
            return;
        };
        let Some(name) = finish_name_field(&mut self.new_note_field) else {
            self.new_note_template = None;
            return;
        };
        let template = self.new_note_template.take();
        self.create_note_with_template(&name, &prompt.folder, template.as_deref());
    }

    pub fn cancel_new_note(&mut self) {
        self.new_note_prompt = None;
        self.new_note_template = None;
        self.new_note_field.focused = false;
    }

    pub fn begin_rename_note(&mut self, id: usize) {
        self.menu = None;
        let Some((title, refused)) = self.vault.notes.get(id).map(|note| {
            (
                note.title.clone(),
                note.is_locked() && note.readable_source().is_none(),
            )
        }) else {
            return;
        };
        if refused {
            // #134: the envelope binds the filename, so a rename has to
            // re-encrypt, and only an unlocked note has the plaintext to seal.
            self.error = Some(t(TextKey::LockRefusedRename).to_owned());
            return;
        }
        self.rename_field.replace_text(title.as_str());
        self.rename_field.focused = true;
        self.editor.focused = false;
        self.search.focused = false;
        self.rename_prompt = Some(RenamePrompt { id });
    }

    pub fn cancel_rename_note(&mut self) {
        self.rename_prompt = None;
        self.rename_field.focused = false;
    }

    pub fn submit_rename_note(&mut self) {
        let Some(prompt) = self.rename_prompt.take() else {
            return;
        };
        let Some(name) = finish_name_field(&mut self.rename_field) else {
            return;
        };
        if !self.flush_or_refuse() {
            self.rename_prompt = Some(prompt);
            return;
        }
        // SAF-06: count inbound links before mutating; the rewrite itself reads
        // the pre-mutation resolution so duplicate bare titles stay correct.
        let referrers = self.vault.link_referrers(prompt.id).len();
        if referrers == 0 {
            self.apply_rename(prompt.id, &name, false);
        } else {
            self.rename_confirm = Some(RenameConfirm {
                id: prompt.id,
                name,
                referrers,
                rewrite: true,
            });
        }
    }

    /// SAF-06: flip the rename dialog's rewrite choice.
    pub fn toggle_rename_rewrite(&mut self) {
        if let Some(confirm) = self.rename_confirm.as_mut() {
            flip_rewrite(&mut confirm.rewrite);
        }
    }

    pub fn cancel_rename_confirm(&mut self) {
        self.rename_confirm = None;
    }

    /// SAF-06: rename now, rewriting (or deliberately leaving) inbound links.
    pub fn confirm_rename_note(&mut self) {
        if let Some(RenameConfirm {
            id, name, rewrite, ..
        }) = self.rename_confirm.take()
        {
            self.apply_rename(id, &name, rewrite);
        }
    }

    fn apply_rename(&mut self, id: usize, name: &str, rewrite: bool) {
        // C-01: the confirm dialog can outlive the flush that opened it; never
        // mutate the vault or reload over a buffer that is still dirty.
        if !self.flush_or_refuse() {
            return;
        }
        if self.parked_draft_blocks_note(id) {
            self.error = Some(t(TextKey::ErrorSaveNoteBeforeRestore).to_owned());
            return;
        }
        if self
            .vault
            .notes
            .get(id)
            .is_some_and(|note| note.is_locked())
        {
            self.apply_rename_locked(id, name, rewrite);
            return;
        }
        let was_selected = self.selected == Some(id);
        let old_path = was_selected.then(|| self.selected_path.clone()).flatten();
        let old_rel = self.vault.notes.get(id).map(|note| note.rel.clone());
        let inbound = if rewrite {
            self.vault.link_referrers(id)
        } else {
            Vec::new()
        };
        // A kanban with unsaved edits must not be rewritten: the rewrite
        // would replace the file the page is still editing. Slice 7's
        // conflict bar takes this case over later.
        let skipped = self
            .unsaved_kanban_id()
            .filter(|kid| inbound.iter().any(|(from, _)| from == kid));
        let preimage = self.history_preimage(id);
        match self.vault.rename_note(id, name) {
            Ok(path) => {
                let new_rel = self.vault.notes.get(id).map(|note| note.rel.clone());
                if let (Some(old), Some(new)) = (old_rel.as_deref(), new_rel.as_deref()) {
                    self.migrate_history_note(old, new);
                    self.retarget_note_lists_note(old, new);
                    self.retarget_open_kanban(old, new, id);
                    self.record_history_preimage_at(preimage, new);
                } else {
                    self.record_history_preimage(preimage);
                }
                self.error = None;
                let failures = if rewrite {
                    let stem = self
                        .vault
                        .notes
                        .get(id)
                        .map(|note| note.stem().to_owned())
                        .unwrap_or_default();
                    let write: Vec<_> = inbound
                        .iter()
                        .filter(|(from, _)| Some(*from) != skipped)
                        .cloned()
                        .collect();
                    self.vault.rewrite_inbound_links(&write, &stem)
                } else {
                    Vec::new()
                };
                // The vault updated in place; reload resyncs ids (tests use
                // paths) and rebuilds graph titles keyed by rel.
                let select = if was_selected {
                    // EDT-02: the open note's parked undo stack follows its new
                    // path instead of being dropped as a stale entry.
                    self.rekey_editor(old_path.as_ref(), &path);
                    self.selected_path = Some(path.clone());
                    Some(path)
                } else {
                    self.selected_path.clone()
                };
                let skipped_name = skipped.and_then(|skipped_id| {
                    self.vault
                        .notes
                        .get(skipped_id)
                        .map(|note| note.title.clone())
                        .filter(|title| !title.is_empty())
                });
                self.reload(select);
                if skipped.is_some() {
                    self.notice = Some(links_not_updated(skipped_name.as_deref()));
                }
                if !failures.is_empty() {
                    self.error = Some(renamed_links_failed(
                        failures.len(),
                        &self.format_rewrite_failures(&failures),
                    ));
                }
            }
            Err(e) => self.error = Some(could_not_rename_note(e)),
        }
    }

    /// Rename a locked note that is unlocked in this window (#134).
    ///
    /// The envelope authenticates the note id, so the file cannot simply be
    /// renamed: it is sealed again under the target id *before* the file
    /// moves, then the new envelope is written. Every failure before the
    /// write puts the key back under the old path and leaves the file where
    /// it was; a failed write renames the file back, so the old envelope is
    /// valid again. After the file is correct the local high-water record
    /// follows it; a failure there is logged, never turned into a failed
    /// rename.
    fn apply_rename_locked(&mut self, id: usize, name: &str, rewrite: bool) {
        // M-06: a locked rename re-encrypts and writes the envelope; refuse
        // while a sync batch owns the vault.
        if self.sync_running() {
            self.log_event("lock-rename", "refused: sync is running");
            self.error = Some(t(TextKey::SyncStatusWaitForRun).to_owned());
            return;
        }
        let was_selected = self.selected == Some(id);
        let old_path = was_selected.then(|| self.selected_path.clone()).flatten();
        let Some(note) = self.vault.notes.get(id) else {
            return;
        };
        let old_rel = note.rel.clone();
        let old_title = note.title.clone();
        // A locked note with no session has no plaintext to seal, so the
        // prompt/picker refuses earlier; this is the same guard for a direct
        // call through the confirm dialog.
        let Some(text) = note.readable_source().map(str::to_owned) else {
            self.error = Some(t(TextKey::LockRefusedRename).to_owned());
            return;
        };
        let inbound = if rewrite {
            self.vault.link_referrers(id)
        } else {
            Vec::new()
        };
        let skipped = self
            .unsaved_kanban_id()
            .filter(|kid| inbound.iter().any(|(from, _)| from == kid));
        let new_rel = match self.vault.rename_target_rel(id, name) {
            Some(rel) => rel,
            None => return,
        };
        let new_id = muninn_core::note_id(&new_rel).to_owned();

        let Some(mut key) = self.lock_sessions.take(&old_rel) else {
            self.error = Some(t(TextKey::LockRefusedRename).to_owned());
            return;
        };
        let envelope = match key.seal_as(&new_id, &text) {
            Ok(envelope) => envelope,
            Err(error) => {
                self.log_event("lock-rename-seal-failed", &format!("{old_rel}: {error}"));
                self.lock_sessions.insert(old_rel, key, self.now);
                self.error = Some(t(TextKey::LockRefusedSave).to_owned());
                return;
            }
        };
        let preimage = self.history_preimage(id);
        let path = match self.vault.rename_note(id, name) {
            Ok(path) => path,
            Err(error) => {
                self.lock_sessions.insert(old_rel, key, self.now);
                self.error = Some(could_not_rename_note(error));
                return;
            }
        };
        if let Err(error) = self.vault.write_locked_note(id, &envelope, &text) {
            self.log_event("lock-rename-write-failed", &format!("{old_rel}: {error}"));
            if let Err(rollback) = self.vault.rename_note(id, &old_title) {
                self.log_event(
                    "lock-rename-rollback-failed",
                    &format!("{old_rel}: {rollback}"),
                );
            }
            self.lock_sessions.insert(old_rel, key, self.now);
            self.error = Some(t(TextKey::LockRefusedSave).to_owned());
            return;
        }
        let new_rel = self
            .vault
            .notes
            .get(id)
            .map(|note| note.rel.clone())
            .unwrap_or(new_rel);
        self.migrate_history_note(&old_rel, &new_rel);
        self.retarget_note_lists_note(&old_rel, &new_rel);
        self.record_history_preimage_at(preimage, &new_rel);
        if let Err(error) = key.rebind(&new_id) {
            self.log_event("lock-rename-rebind-failed", &format!("{new_rel}: {error}"));
        }
        let rev = key.rev();
        self.lock_sessions.insert(new_rel.clone(), key, self.now);
        if let Err(error) = self.lock_revs.move_rel(&old_rel, &new_rel) {
            self.log_event(
                "lock-revs-move-failed",
                &format!("{old_rel} -> {new_rel}: {error}"),
            );
        }
        if let Err(error) = self.lock_revs.record(&new_rel, rev) {
            self.log_event("lock-revs-record-failed", &format!("{new_rel}: {error}"));
        }
        self.error = None;
        // The rest is the plain-text rename path: the kanban pages follow the
        // file, inbound links (in plain notes) are rewritten, and the reload
        // resyncs ids and graph titles.
        if was_selected && old_rel != new_rel {
            self.retarget_open_kanban(&old_rel, &new_rel, id);
        }
        let failures = if rewrite {
            let stem = self
                .vault
                .notes
                .get(id)
                .map(|note| note.stem().to_owned())
                .unwrap_or_default();
            let write: Vec<_> = inbound
                .iter()
                .filter(|(from, _)| Some(*from) != skipped)
                .cloned()
                .collect();
            self.vault.rewrite_inbound_links(&write, &stem)
        } else {
            Vec::new()
        };
        let select = if was_selected {
            self.rekey_editor(old_path.as_ref(), &path);
            self.selected_path = Some(path.clone());
            Some(path)
        } else {
            self.selected_path.clone()
        };
        let skipped_name = skipped.and_then(|skipped_id| {
            self.vault
                .notes
                .get(skipped_id)
                .map(|note| note.title.clone())
                .filter(|title| !title.is_empty())
        });
        self.reload(select);
        self.restore_unlocked_after_reload(&new_rel, &text);
        if skipped.is_some() {
            self.notice = Some(links_not_updated(skipped_name.as_deref()));
        }
        if !failures.is_empty() {
            self.error = Some(renamed_links_failed(
                failures.len(),
                &self.format_rewrite_failures(&failures),
            ));
        }
    }

    /// Put an unlocked locked note's overlay back after [`State::reload`].
    ///
    /// A reload rebuilds every note from disk, and a locked note's file is the
    /// envelope: the plaintext overlay that makes it readable and searchable
    /// in this session is session state, not a file, so it has to be
    /// re-installed under the new path. The key is already under that path.
    fn restore_unlocked_after_reload(&mut self, rel: &str, text: &str) {
        let Some(id) = self
            .vault
            .notes
            .iter()
            .find(|note| note.rel == rel)
            .map(|note| note.id)
        else {
            return;
        };
        self.vault.set_unlocked_source(id, text.to_owned());
        if self.selected == Some(id) {
            self.load_note_at(id, false);
        }
    }

    /// The open kanban's note, when the page holds edits that are not on disk
    /// (including an open card editor or lane field).
    fn unsaved_kanban_id(&self) -> Option<usize> {
        if !self.kanban_dirty() {
            return None;
        }
        let rel = self.kanban.as_ref()?.rel.as_str();
        self.note_id(rel)
    }

    /// The open kanban was renamed: the path saved in settings, and the page's
    /// own path, follow the file. The in-memory board is kept.
    fn retarget_open_kanban(&mut self, old_rel: &str, new_rel: &str, id: usize) {
        let moved = self.kanban_rel.as_deref() == Some(old_rel)
            || self
                .kanban
                .as_ref()
                .is_some_and(|shown| shown.rel == old_rel);
        if !moved {
            return;
        }
        if self.kanban_rel.as_deref() == Some(old_rel) {
            self.kanban_rel = Some(new_rel.to_owned());
        }
        if let Some(shown) = &mut self.kanban
            && shown.rel == old_rel
        {
            shown.rel = new_rel.to_owned();
            shown.disk = self.vault.disk_state(id).ok();
        }
        self.save_settings();
    }

    pub(crate) fn format_rewrite_failures(&self, failures: &[(usize, io::Error)]) -> String {
        failures
            .iter()
            .map(|(id, error)| {
                let rel = self
                    .vault
                    .notes
                    .get(*id)
                    .map_or("(unknown note)", |note| note.rel.as_str());
                format!("{rel}: {error}")
            })
            .collect::<Vec<_>>()
            .join("; ")
    }

    pub fn delete_note(&mut self, id: usize) {
        self.delete_confirm = Some(DeleteConfirm::Note(id));
        self.menu = None;
    }

    pub fn confirm_delete(&mut self) {
        let Some(target) = self.delete_confirm.take() else {
            return;
        };
        // C-01: deleting a note or folder reloads the vault, so the open
        // buffer must be saved first. Refuse the deletion rather than drop it.
        if !self.flush_or_refuse() {
            self.delete_confirm = Some(target);
            return;
        }
        let blocked = match &target {
            DeleteConfirm::Note(id) => self.parked_draft_blocks_note(*id),
            DeleteConfirm::Folder(folder) => self.parked_draft_blocks_folder(folder),
        };
        if blocked {
            self.error = Some(t(TextKey::ErrorSaveNoteBeforeRestore).to_owned());
            self.delete_confirm = Some(target);
            return;
        }
        match target {
            DeleteConfirm::Note(id) => {
                let Some(label) = self
                    .vault
                    .notes
                    .get(id)
                    .map(|_| self.vault.display_label(id))
                else {
                    return;
                };
                let was_selected = self.selected == Some(id);
                let burn = self.delete_burn_mark(id, &label);
                let preimage = self.history_preimage(id);
                match self.vault.delete_note_to_trash(id, unix_now()) {
                    Ok(trash_rel) => {
                        self.record_history_preimage(preimage);
                        self.error = None;
                        self.log_event("trash", &trash_rel);
                        if was_selected {
                            self.selected = None;
                            self.selected_path = None;
                            self.editor.replace_text("");
                            self.saved.clear();
                        }
                        // Reload first: opening the next note expires any
                        // previous Undo, so record this deletion afterwards.
                        self.reload(None);
                        self.burn = burn;
                        self.trash_undo = Some(TrashUndo { label, trash_rel });
                    }
                    Err(e) => self.error = Some(could_not_delete_note(e)),
                }
            }
            DeleteConfirm::Folder(folder) => {
                self.trash_undo = None;
                match self.vault.delete_folder(&folder) {
                    Ok(()) => self.reload(self.selected_path.clone()),
                    Err(e) => self.error = Some(could_not_delete_folder(e)),
                }
            }
        }
    }

    fn delete_burn_mark(&self, id: usize, label: &str) -> Option<BurnMark> {
        // Record where to burn before the reload throws the graph ids
        // and the row order away. Graph mode burns the node's world
        // footprint; every other page deletes from the notes sidebar,
        // so it burns the note's own row at its last drawn window rect
        // (#135). Board elements, Kanban cards and folders are not note
        // rows and do not come through here: they stay out of scope.
        // Off and Reduce motion skip the burn on every surface, as
        // before.
        if self.graph_effects() == GraphEffects::Off || self.reduced_motion() {
            None
        } else if self.mode == Mode::Graph {
            crate::graph_view::node_footprint(self, id)
                .map(|(pos, size)| BurnMark {
                    rel: self.vault.notes[id].rel.clone(),
                    label: label.to_owned(),
                    pos,
                    size,
                    started: self.now,
                    space: BurnSpace::Graph,
                })
                // A note the graph filters out (Local scope, a query)
                // has no node to burn, but its sidebar row is drawn on
                // the Graph page too.
                .or_else(|| self.note_row_burn(id, label))
        } else {
            self.note_row_burn(id, label)
        }
    }

    /// Restore the last trashed note and reload. Fails (keeping the toast) if
    /// a note with the same path was recreated after the delete; restoring
    /// never overwrites.
    pub fn undo_trash(&mut self) -> bool {
        let Some(undo) = self.trash_undo.take() else {
            return false;
        };
        // C-01: Undo reloads the vault to show the restored note; refuse it
        // when the current buffer could not be saved.
        if !self.flush_or_refuse() {
            self.trash_undo = Some(undo);
            return false;
        }
        match self.vault.restore_note(&undo.trash_rel) {
            Ok(path) => {
                self.error = None;
                self.log_event("restore", &undo.trash_rel);
                self.reload(Some(path));
                true
            }
            Err(e) => {
                self.error = Some(could_not_restore(&undo.label, e));
                self.trash_undo = Some(undo);
                false
            }
        }
    }

    /// Files and bytes currently in the vault-local trash, shown in Help and
    /// used by the core's fixed 500-file / 100 MB budget.
    #[must_use]
    pub fn trash_size(&self) -> (usize, u64) {
        self.vault.trash_size()
    }

    /// Permanently empty the vault-local trash. Live notes are untouched, and
    /// the Undo toast is dropped because its file no longer exists.
    pub fn empty_trash(&mut self) -> bool {
        let (files, bytes) = self.vault.trash_size();
        match self.vault.empty_trash() {
            Ok(()) => {
                self.trash_undo = None;
                self.error = None;
                self.notice = Some(t(TextKey::StatusTrashEmptied).to_owned());
                self.log_event("trash-empty", &format!("files={files} bytes={bytes}"));
                self.refresh_trash();
                true
            }
            Err(e) => {
                self.error = Some(could_not_empty_trash(e));
                self.refresh_trash();
                false
            }
        }
    }

    // ---- Competitive R3: local version history -------------------------------

    /// Whether this session has a usable version-history store. A browser tab
    /// with no registered state home reports `false`; the desktop always has
    /// its XDG state directory.
    #[must_use]
    pub fn history_available(&self) -> bool {
        self.history_backend.is_some()
    }

    /// Whether the version history modal is open.
    #[must_use]
    pub fn history_open(&self) -> bool {
        self.history_browser.is_some()
    }

    /// The note path the open history modal is showing, if any.
    #[must_use]
    pub fn history_rel(&self) -> Option<&str> {
        self.history_browser
            .as_ref()
            .map(|modal| modal.rel.as_str())
    }

    /// The listed versions of the open history modal, newest first.
    #[must_use]
    pub fn history_entries(&self) -> &[HistoryVersion] {
        match self.history_browser.as_ref() {
            Some(modal) => modal.versions.as_slice(),
            None => &[],
        }
    }

    /// The highlighted history row, clamped while the modal is open.
    #[must_use]
    pub fn history_selected(&self) -> Option<usize> {
        self.history_browser.as_ref().map(|modal| modal.selected)
    }

    /// The raw snapshot bytes of one history version of `rel`, or `None` when
    /// the store is disabled or the version was pruned.
    #[must_use]
    pub fn history_version_bytes(&self, rel: &str, version: &HistoryVersion) -> Option<Vec<u8>> {
        self.history_backend
            .as_ref()
            .and_then(|backend| backend.store.read(rel, version))
    }

    /// All versions recorded for `rel`, newest first. Empty when history is
    /// disabled or the note has never been snapshotted.
    #[must_use]
    pub fn history_versions(&self, rel: &str) -> Vec<HistoryVersion> {
        self.history_backend
            .as_ref()
            .map(|backend| backend.store.list(rel))
            .unwrap_or_default()
    }

    fn record_history_bytes(&self, rel: &str, bytes: &[u8]) {
        let Some(backend) = self.history_backend.as_ref() else {
            return;
        };
        let now = backend.home.now_secs();
        if let Err(error) = backend.store.record(rel, bytes, now) {
            // History is best-effort: a read-only state home never blocks a
            // save, but the failure is visible in the session log.
            self.log_event("history-failed", &format!("{rel}: {error}"));
        }
    }

    /// Follow a note's history when the note is renamed or moved.
    fn migrate_history_note(&mut self, old_rel: &str, new_rel: &str) {
        if old_rel == new_rel {
            return;
        }
        let Some(backend) = self.history_backend.as_ref() else {
            return;
        };
        match backend.store.rename_note(old_rel, new_rel) {
            Ok(_) => self.retarget_pending_history_cleanup_note(old_rel, new_rel),
            Err(error) => {
                // The rename can publish the new keys and then fail removing
                // the old ones. Keep both paths pending when this note was
                // already awaiting lock cleanup; never enqueue a note that was
                // not pending.
                if self.pending_history_cleanup.contains(old_rel) {
                    self.pending_history_cleanup.insert(new_rel.to_owned());
                }
                self.log_event(
                    "history-failed",
                    &format!("rename {old_rel} -> {new_rel}: {error}"),
                );
            }
        }
    }

    /// Follow the history of every note under a renamed folder.
    fn migrate_history_folder(&mut self, old_folder: &str, new_folder: &str) {
        let Some(backend) = self.history_backend.as_ref() else {
            return;
        };
        let report = backend.store.rename_folder_report(old_folder, new_folder);
        if let Some(error) = report.error {
            let old_folder = old_folder.trim_matches('/');
            let new_folder = new_folder.trim_matches('/');
            let old_prefix = format!("{old_folder}/");
            let new_prefix = if new_folder.is_empty() {
                String::new()
            } else {
                format!("{new_folder}/")
            };
            if !old_folder.is_empty() {
                for rel in report.published_rels {
                    if let Some(rest) = rel.strip_prefix(&old_prefix)
                        && self.pending_history_cleanup.contains(&rel)
                    {
                        self.pending_history_cleanup
                            .insert(format!("{new_prefix}{rest}"));
                    }
                }
            }
            self.log_event(
                "history-failed",
                &format!("rename folder {old_folder} -> {new_folder}: {error}"),
            );
        } else {
            self.retarget_pending_history_cleanup_folder(old_folder, new_folder);
        }
    }

    fn retarget_pending_history_cleanup_note(&mut self, old_rel: &str, new_rel: &str) {
        if old_rel == new_rel {
            return;
        }
        if self.pending_history_cleanup.remove(old_rel) {
            self.pending_history_cleanup.insert(new_rel.to_owned());
        }
    }

    fn retarget_pending_history_cleanup_folder(&mut self, old_folder: &str, new_folder: &str) {
        let old_folder = old_folder.trim_matches('/');
        if old_folder.is_empty() {
            return;
        }
        let old_prefix = format!("{old_folder}/");
        let new_folder = new_folder.trim_matches('/');
        let new_prefix = if new_folder.is_empty() {
            String::new()
        } else {
            format!("{new_folder}/")
        };
        let moved: Vec<(String, String)> = self
            .pending_history_cleanup
            .iter()
            .filter_map(|rel| {
                rel.strip_prefix(&old_prefix)
                    .map(|rest| (rel.clone(), format!("{new_prefix}{rest}")))
            })
            .collect();
        for (old_rel, new_rel) in moved {
            self.pending_history_cleanup.remove(&old_rel);
            self.pending_history_cleanup.insert(new_rel);
        }
    }

    /// Remove a newly locked note's earlier plaintext history. Every removable
    /// version is attempted; an error is returned so the lock caller can warn
    /// that plaintext history remains and offer a cleanup retry.
    fn clear_history_after_lock(&self, rel: &str) -> io::Result<usize> {
        let Some(backend) = self.history_backend.as_ref() else {
            return Ok(0);
        };
        let removed = backend.store.remove_note(rel)?;
        if removed > 0 {
            self.log_event(
                "history-locked",
                &format!("{rel}: removed {removed} pre-lock version(s)"),
            );
        }
        Ok(removed)
    }

    /// Whether a locked note still has plaintext history waiting for cleanup
    /// after a failed lock-time removal.
    #[must_use]
    pub fn history_cleanup_pending(&self) -> bool {
        !self.pending_history_cleanup.is_empty()
    }

    /// Retry clearing the pre-lock plaintext history of every locked note whose
    /// earlier cleanup failed. Returns whether all pending cleanups succeeded.
    pub fn retry_history_cleanup(&mut self) -> bool {
        let pending: Vec<String> = self.pending_history_cleanup.iter().cloned().collect();
        if pending.is_empty() {
            return true;
        }
        let Some(backend) = self.history_backend.as_ref() else {
            self.error = Some(t(TextKey::HistoryUnavailable).to_owned());
            return false;
        };
        let mut failed = Vec::new();
        for rel in pending {
            match backend.store.remove_note(&rel) {
                Ok(removed) => {
                    if removed > 0 {
                        self.log_event(
                            "history-locked",
                            &format!("{rel}: removed {removed} pre-lock version(s)"),
                        );
                    }
                }
                Err(error) => {
                    self.log_event("history-failed", &format!("{rel}: {error}"));
                    failed.push(rel);
                }
            }
        }
        self.pending_history_cleanup = failed.into_iter().collect();
        if self.pending_history_cleanup.is_empty() {
            self.error = None;
            self.notice = Some(t(TextKey::HistoryCleanupDone).to_owned());
            true
        } else {
            self.error = Some(t(TextKey::LockHistoryCleanupFailed).to_owned());
            false
        }
    }

    fn history_preimage(&self, id: usize) -> Option<(String, Vec<u8>)> {
        let note = self.vault.notes.get(id)?;
        let bytes = self.vault.store().read_bytes(&note.path).ok()?;
        Some((note.rel.clone(), bytes))
    }

    fn record_history_preimage(&self, preimage: Option<(String, Vec<u8>)>) {
        if let Some((rel, bytes)) = preimage {
            self.record_history_bytes(&rel, &bytes);
        }
    }

    fn record_history_preimage_at(&self, preimage: Option<(String, Vec<u8>)>, rel: &str) {
        if let Some((_, bytes)) = preimage {
            self.record_history_bytes(rel, &bytes);
        }
    }

    /// Follow a renamed or moved note in the pinned and recent lists.
    fn retarget_note_lists_note(&mut self, old_rel: &str, new_rel: &str) {
        if old_rel == new_rel {
            return;
        }
        let key = self.current_vault_key();
        let mut changed = false;
        for map in [
            &mut self.settings.pinned_notes,
            &mut self.settings.recent_notes,
        ] {
            let Some(list) = map.get_mut(&key) else {
                continue;
            };
            let before = list.clone();
            for entry in list.iter_mut() {
                if entry == old_rel {
                    *entry = new_rel.to_owned();
                }
            }
            let mut seen = HashSet::new();
            list.retain(|entry| seen.insert(entry.clone()));
            changed |= *list != before;
        }
        if changed {
            self.save_settings();
        }
    }

    /// Follow every pinned/recent note under a renamed folder.
    fn retarget_note_lists_folder(&mut self, old_folder: &str, new_folder: &str) {
        let old_prefix = format!("{}/", old_folder.trim_matches('/'));
        if old_prefix == "/" {
            return;
        }
        let new_prefix = if new_folder.trim_matches('/').is_empty() {
            String::new()
        } else {
            format!("{}/", new_folder.trim_matches('/'))
        };
        let key = self.current_vault_key();
        let mut changed = false;
        for map in [
            &mut self.settings.pinned_notes,
            &mut self.settings.recent_notes,
        ] {
            let Some(list) = map.get_mut(&key) else {
                continue;
            };
            let before = list.clone();
            for entry in list.iter_mut() {
                if let Some(rest) = entry.strip_prefix(&old_prefix) {
                    *entry = format!("{new_prefix}{rest}");
                }
            }
            let mut seen = HashSet::new();
            list.retain(|entry| seen.insert(entry.clone()));
            changed |= *list != before;
        }
        if changed {
            self.save_settings();
        }
    }

    /// Open version history for the selected note.
    pub fn open_history(&mut self) {
        let Some(id) = self.selected else {
            self.notice = None;
            self.error = Some(t(TextKey::HistoryNoNote).to_owned());
            return;
        };
        self.open_history_for(id);
    }

    /// Open version history for note `id` (used by the palette and the note
    /// context menu).
    pub fn open_history_for(&mut self, id: usize) {
        let Some(rel) = self.vault.notes.get(id).map(|note| note.rel.clone()) else {
            self.notice = None;
            self.error = Some(t(TextKey::HistoryNoNote).to_owned());
            return;
        };
        if self.history_backend.is_none() {
            self.notice = None;
            self.error = Some(t(TextKey::HistoryUnavailable).to_owned());
            return;
        }
        self.close_phone_surfaces_for_navigation();
        self.dismiss_palette();
        self.close_settings();
        self.close_vault_index();
        self.close_trash();
        crate::view::close_trash_confirm();
        self.menu = None;
        self.history_return_editor =
            self.editor.focused || (self.mode == Mode::Editor && self.selected.is_some());
        self.history_return_search = self.search.focused;
        self.history_browser = Some(HistoryBrowser {
            rel,
            versions: Vec::new(),
            selected: 0,
        });
        self.refresh_history();
        self.blur_text();
    }

    /// Close the version history modal and return focus where it opened.
    pub fn close_history(&mut self) {
        if self.history_browser.take().is_none() {
            return;
        }
        let editor = std::mem::take(&mut self.history_return_editor);
        let search = std::mem::take(&mut self.history_return_search);
        if editor {
            self.focus_editor();
        } else if search {
            self.focus_search();
        }
    }

    /// Rebuild the modal's listed versions from the vault's history store.
    pub fn refresh_history(&mut self) {
        let Some(rel) = self.history_browser.as_ref().map(|modal| modal.rel.clone()) else {
            return;
        };
        let versions = self
            .history_backend
            .as_ref()
            .map(|backend| backend.store.list(&rel))
            .unwrap_or_default();
        if let Some(modal) = self.history_browser.as_mut() {
            let last = versions.len().saturating_sub(1);
            modal.selected = modal.selected.min(last);
            modal.versions = versions;
        }
    }

    /// Highlight row `index` in the history modal, clamped to the list.
    pub fn history_select(&mut self, index: usize) {
        if let Some(modal) = self.history_browser.as_mut()
            && !modal.versions.is_empty()
        {
            modal.selected = index.min(modal.versions.len() - 1);
        }
    }

    /// Restore the version at `index` (newest first) in the open history
    /// modal. The current on-disk bytes are snapshotted first so the restore
    /// itself can be undone from the same list.
    pub fn restore_history_version(&mut self, index: usize) -> bool {
        let Some((rel, version)) = self.history_browser.as_ref().and_then(|modal| {
            modal
                .versions
                .get(index)
                .cloned()
                .map(|version| (modal.rel.clone(), version))
        }) else {
            self.notice = None;
            self.error = Some(t(TextKey::HistoryRestoreMissing).to_owned());
            self.refresh_history();
            return false;
        };
        self.history_select(index);
        self.restore_history_version_for(&rel, &version)
    }

    fn restore_history_version_for(&mut self, rel: &str, version: &HistoryVersion) -> bool {
        self.notice = None;
        if self.sync_running() {
            self.error = Some(t(TextKey::SyncStatusWaitForRun).to_owned());
            return false;
        }
        let Some(id) = self
            .vault
            .notes
            .iter()
            .find(|note| note.rel == rel)
            .map(|note| note.id)
        else {
            self.error = Some(t(TextKey::NoteNoLongerIndexed).to_owned());
            return false;
        };
        // Locked notes keep envelope bytes only. Restoring one safely would
        // have to preserve the session and rollback mark; refuse with a clear
        // status instead of risking a plaintext write or a broken envelope.
        if self.vault.notes[id].is_locked() {
            self.error = Some(t(TextKey::HistoryRestoreLocked).to_owned());
            return false;
        }
        // Capture the selected version before flushing: a dirty save records a
        // new preimage, and at the per-note cap that prune could otherwise
        // delete the very version the user asked to restore.
        let Some(bytes) = self
            .history_backend
            .as_ref()
            .and_then(|backend| backend.store.read(rel, version))
        else {
            self.error = Some(t(TextKey::HistoryRestoreMissing).to_owned());
            self.refresh_history();
            return false;
        };
        let Ok(restored) = String::from_utf8(bytes) else {
            self.error = Some(t(TextKey::HistoryRestoreInvalid).to_owned());
            return false;
        };
        if !self.flush_or_refuse_with(TextKey::ErrorSaveNoteBeforeHistoryRestore) {
            self.notice = None;
            return false;
        }
        let path = match self.vault.notes.get(id) {
            Some(note) => note.path.clone(),
            None => {
                self.error = Some(t(TextKey::NoteNoLongerIndexed).to_owned());
                return false;
            }
        };
        let expected = if self.selected == Some(id) {
            match self.expected_disk {
                Some(state) => Some(state),
                None => self.vault.disk_state(id).ok(),
            }
        } else {
            self.vault.disk_state(id).ok()
        };
        let Some(expected) = expected else {
            self.error = Some(t(TextKey::HistoryRestoreMissing).to_owned());
            self.refresh_history();
            return false;
        };
        // Snapshot the current on-disk bytes before overwriting, so restoring
        // this version can itself be undone from the list. Locked notes are
        // refused above; plain notes hold their exact UTF-8 bytes.
        let preimage = self.history_preimage(id);
        self.record_history_preimage(preimage);
        match self.vault.write_note_if_unmodified(id, &restored, expected) {
            Ok(true) => {
                self.log_event(
                    "history-restore",
                    &format!("{rel} {}-{}", version.saved_at, version.seq),
                );
                self.error = None;
                self.reload(Some(path));
                if self.error.is_some() {
                    self.refresh_history();
                    return false;
                }
                self.refresh_history();
                self.notice = Some(t(TextKey::HistoryRestored).to_owned());
                true
            }
            Ok(false) => {
                // Only the active editor may carry a conflict resolution bar.
                // Restoring a nonselected note must not attach its conflict to
                // whatever other buffer is currently open, or Keep mine could
                // write that buffer's text into this note.
                let active_target = self.selected == Some(id)
                    && self.selected_path.as_deref() == Some(path.as_path());
                if active_target {
                    let observed = self.vault.disk_state(id).ok();
                    self.raise_conflict(id, ConflictReason::Modified, observed);
                }
                self.error = Some(t(TextKey::HistoryRestoreConflict).to_owned());
                self.refresh_history();
                false
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                self.error = Some(t(TextKey::HistoryRestoreMissing).to_owned());
                self.refresh_history();
                false
            }
            Err(error) => {
                self.log_event("history-restore-failed", &format!("{rel}: {error}"));
                self.error = Some(t(TextKey::HistoryRestoreFailed).to_owned());
                self.refresh_history();
                false
            }
        }
    }

    /// Open the Trash browser modal and refresh its list from the vault.
    ///
    /// The modal is a dismissible layer above Help and the note pages; it
    /// closes the palette, Settings and the Vault index, and leaves Help open
    /// underneath so closing Trash returns to Help when it was opened there.
    pub fn open_trash(&mut self) {
        self.close_phone_surfaces_for_navigation();
        self.dismiss_palette();
        self.close_settings();
        self.close_history();
        self.close_vault_index();
        crate::view::close_trash_confirm();
        self.menu = None;
        self.trash_return_editor =
            self.editor.focused || (self.mode == Mode::Editor && self.selected.is_some());
        self.trash_return_search = self.search.focused;
        self.trash_open = true;
        self.refresh_trash();
        self.blur_text();
    }

    /// Close the Trash browser modal and return focus to where it opened.
    pub fn close_trash(&mut self) {
        if !self.trash_open {
            return;
        }
        self.trash_open = false;
        self.trash_entries.clear();
        crate::view::close_trash_confirm();
        let editor = std::mem::take(&mut self.trash_return_editor);
        let search = std::mem::take(&mut self.trash_return_search);
        // Help stays open underneath when Trash was opened there; its
        // focus_return names the Open trash control.
        if !self.help {
            if editor {
                self.focus_editor();
            } else if search {
                self.focus_search();
            }
        }
    }

    /// Rebuild the Trash browser rows from [`Vault::list_trash`]. Clears the
    /// cache while the modal is closed.
    pub fn refresh_trash(&mut self) {
        self.trash_entries = if self.trash_open {
            self.vault.list_trash()
        } else {
            Vec::new()
        };
    }

    /// Restore one trash entry (`.muninn-trash/<slot>/<original path>`).
    ///
    /// Saves the open buffer first and refuses over unsaved/conflicted edits.
    /// The bytes are moved back verbatim (a locked envelope stays locked),
    /// the vault is reloaded with the selection rebound, and the result is
    /// reported in the status bar. Returns whether the restore landed.
    pub fn restore_trash_entry(&mut self, trash_rel: &str) -> bool {
        let label = self
            .trash_entries
            .iter()
            .find(|entry| entry.rel == trash_rel)
            .map(|entry| entry.original.clone())
            .unwrap_or_else(|| trash_rel.to_owned());
        if !self.flush_or_refuse_with(TextKey::ErrorSaveNoteBeforeTrashRestore) {
            return false;
        }
        match self.vault.restore_trash_entry(trash_rel) {
            Ok(path) => {
                self.error = None;
                self.log_event("restore", trash_rel);
                self.reload(Some(path));
                if self.error.is_none() {
                    self.notice = Some(t(TextKey::StatusTrashRestored).to_owned());
                }
                self.refresh_trash();
                self.error.is_none()
            }
            Err(e) => {
                self.error = Some(could_not_restore(&label, e));
                self.notice = None;
                self.refresh_trash();
                false
            }
        }
    }

    /// Restore every trash entry, stopping at the first refusal. The open
    /// buffer is guarded once before any move; a later overwrite leaves the
    /// already-restored files restored and reports the failing entry.
    pub fn restore_all_trash(&mut self) -> bool {
        let entries = self.vault.list_trash();
        if entries.is_empty() {
            return false;
        }
        if !self.flush_or_refuse_with(TextKey::ErrorSaveNoteBeforeTrashRestore) {
            return false;
        }
        let count = entries.len();
        let mut last_path = None;
        for entry in entries {
            match self.vault.restore_trash_entry(&entry.rel) {
                Ok(path) => last_path = Some(path),
                Err(e) => {
                    if let Some(path) = last_path {
                        self.reload(Some(path));
                    }
                    self.error = Some(could_not_restore(&entry.original, e));
                    self.notice = None;
                    self.refresh_trash();
                    return false;
                }
            }
        }
        self.error = None;
        self.log_event("restore-all", &format!("count={count}"));
        if let Some(path) = last_path {
            self.reload(Some(path));
        }
        if self.error.is_none() {
            self.notice = Some(t(TextKey::StatusTrashRestoredAll).to_owned());
        }
        self.refresh_trash();
        self.error.is_none()
    }

    pub fn cancel_delete(&mut self) {
        self.delete_confirm = None;
    }

    pub fn begin_move_note(&mut self, id: usize) {
        self.menu = None;
        // #134: a locked note's id includes its folder, so moving it means
        // re-encrypting; an unlocked note has the plaintext to seal.
        if self
            .vault
            .notes
            .get(id)
            .is_some_and(|note| note.is_locked() && note.readable_source().is_none())
        {
            self.error = Some(t(TextKey::LockRefusedRename).to_owned());
            return;
        }
        self.move_picker = Some(id);
    }

    pub fn cancel_move(&mut self) {
        self.move_picker = None;
    }

    pub fn move_note_to(&mut self, id: usize, folder: &str) {
        self.move_picker = None;
        if !self.flush_or_refuse() {
            self.move_picker = Some(id);
            return;
        }
        let referrers = self.vault.link_referrers(id).len();
        if referrers == 0 {
            self.apply_move(id, folder, false);
        } else {
            self.move_confirm = Some(MoveConfirm {
                id,
                folder: folder.to_owned(),
                referrers,
                rewrite: true,
            });
        }
    }

    /// SAF-06: flip the move dialog's rewrite choice.
    pub fn toggle_move_rewrite(&mut self) {
        if let Some(confirm) = self.move_confirm.as_mut() {
            flip_rewrite(&mut confirm.rewrite);
        }
    }

    pub fn cancel_move_confirm(&mut self) {
        self.move_confirm = None;
    }

    /// SAF-06: move now, rewriting (or deliberately leaving) inbound links.
    pub fn confirm_move_note(&mut self) {
        if let Some(MoveConfirm {
            id,
            folder,
            rewrite,
            ..
        }) = self.move_confirm.take()
        {
            self.apply_move(id, &folder, rewrite);
        }
    }

    fn apply_move(&mut self, id: usize, folder: &str, rewrite: bool) {
        // C-01: the move confirm dialog can outlive its first flush; never
        // mutate or reload over a dirty buffer.
        if !self.flush_or_refuse() {
            return;
        }
        if self.parked_draft_blocks_note(id) {
            self.error = Some(t(TextKey::ErrorSaveNoteBeforeRestore).to_owned());
            return;
        }
        if self
            .vault
            .notes
            .get(id)
            .is_some_and(|note| note.is_locked())
        {
            self.apply_move_locked(id, folder, rewrite);
            return;
        }
        let was_selected = self.selected == Some(id);
        let old_path = was_selected.then(|| self.selected_path.clone()).flatten();
        let old_rel = self.vault.notes.get(id).map(|note| note.rel.clone());
        let inbound = if rewrite {
            self.vault.link_referrers(id)
        } else {
            Vec::new()
        };
        let preimage = self.history_preimage(id);
        match self.vault.move_note(id, folder) {
            Ok(path) => {
                let new_rel = self.vault.notes.get(id).map(|note| note.rel.clone());
                if let (Some(old), Some(new)) = (old_rel.as_deref(), new_rel.as_deref()) {
                    self.migrate_history_note(old, new);
                    self.retarget_note_lists_note(old, new);
                    self.record_history_preimage_at(preimage, new);
                } else {
                    self.record_history_preimage(preimage);
                }
                self.error = None;
                let failures = if rewrite {
                    let stem = self
                        .vault
                        .notes
                        .get(id)
                        .map(|note| note.stem().to_owned())
                        .unwrap_or_default();
                    self.vault.rewrite_inbound_links(&inbound, &stem)
                } else {
                    Vec::new()
                };
                if was_selected {
                    self.rekey_editor(old_path.as_ref(), &path);
                    self.selected_path = Some(path.clone());
                }
                self.reload(Some(path));
                if !failures.is_empty() {
                    self.error = Some(moved_links_failed(
                        failures.len(),
                        &self.format_rewrite_failures(&failures),
                    ));
                }
            }
            Err(e) => self.error = Some(could_not_move_note(e)),
        }
    }

    /// Move a locked note that is unlocked in this window (#134). The envelope
    /// binds the note id, folder included, so the file is re-encrypted under
    /// the target id before it moves. Failures put the key back under the old
    /// path; a failed write moves the file back to its old folder, which makes
    /// the old envelope valid again. See [`State::apply_rename_locked`].
    fn apply_move_locked(&mut self, id: usize, folder: &str, rewrite: bool) {
        // M-06: a locked move re-encrypts and writes the envelope; refuse while
        // a sync batch owns the vault.
        if self.sync_running() {
            self.log_event("lock-move", "refused: sync is running");
            self.error = Some(t(TextKey::SyncStatusWaitForRun).to_owned());
            return;
        }
        let was_selected = self.selected == Some(id);
        let old_path = was_selected.then(|| self.selected_path.clone()).flatten();
        let Some(note) = self.vault.notes.get(id) else {
            return;
        };
        let old_rel = note.rel.clone();
        let old_folder = note.folder().to_owned();
        let Some(text) = note.readable_source().map(str::to_owned) else {
            self.error = Some(t(TextKey::LockRefusedRename).to_owned());
            return;
        };
        let new_rel = match self.vault.move_target_rel(id, folder) {
            Some(rel) => rel,
            None => return,
        };
        let new_id = muninn_core::note_id(&new_rel).to_owned();
        let inbound = if rewrite {
            self.vault.link_referrers(id)
        } else {
            Vec::new()
        };

        let Some(mut key) = self.lock_sessions.take(&old_rel) else {
            self.error = Some(t(TextKey::LockRefusedRename).to_owned());
            return;
        };
        let envelope = match key.seal_as(&new_id, &text) {
            Ok(envelope) => envelope,
            Err(error) => {
                self.log_event("lock-move-seal-failed", &format!("{old_rel}: {error}"));
                self.lock_sessions.insert(old_rel, key, self.now);
                self.error = Some(t(TextKey::LockRefusedSave).to_owned());
                return;
            }
        };
        let preimage = self.history_preimage(id);
        let Some((path, mut key)) = self.write_moved_locked_note(
            id,
            folder,
            old_rel.clone(),
            &old_folder,
            key,
            &envelope,
            &text,
        ) else {
            return;
        };
        let new_rel = self
            .vault
            .notes
            .get(id)
            .map(|note| note.rel.clone())
            .unwrap_or(new_rel);
        self.migrate_history_note(&old_rel, &new_rel);
        self.retarget_note_lists_note(&old_rel, &new_rel);
        self.record_history_preimage_at(preimage, &new_rel);
        if let Err(error) = key.rebind(&new_id) {
            self.log_event("lock-move-rebind-failed", &format!("{new_rel}: {error}"));
        }
        let rev = key.rev();
        self.lock_sessions.insert(new_rel.clone(), key, self.now);
        if let Err(error) = self.lock_revs.move_rel(&old_rel, &new_rel) {
            self.log_event(
                "lock-revs-move-failed",
                &format!("{old_rel} -> {new_rel}: {error}"),
            );
        }
        if let Err(error) = self.lock_revs.record(&new_rel, rev) {
            self.log_event("lock-revs-record-failed", &format!("{new_rel}: {error}"));
        }
        self.error = None;
        let failures = if rewrite {
            let stem = self
                .vault
                .notes
                .get(id)
                .map(|note| note.stem().to_owned())
                .unwrap_or_default();
            self.vault.rewrite_inbound_links(&inbound, &stem)
        } else {
            Vec::new()
        };
        if was_selected {
            self.rekey_editor(old_path.as_ref(), &path);
            self.selected_path = Some(path.clone());
        }
        self.reload(Some(path));
        self.restore_unlocked_after_reload(&new_rel, &text);
        if !failures.is_empty() {
            self.error = Some(moved_links_failed(
                failures.len(),
                &self.format_rewrite_failures(&failures),
            ));
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn write_moved_locked_note(
        &mut self,
        id: usize,
        folder: &str,
        old_rel: String,
        old_folder: &str,
        key: muninn_core::SessionKey,
        envelope: &str,
        text: &str,
    ) -> Option<(PathBuf, muninn_core::SessionKey)> {
        let path = match self.vault.move_note(id, folder) {
            Ok(path) => path,
            Err(error) => {
                self.lock_sessions.insert(old_rel, key, self.now);
                self.error = Some(could_not_move_note(error));
                return None;
            }
        };
        if let Err(error) = self.vault.write_locked_note(id, envelope, text) {
            self.log_event("lock-move-write-failed", &format!("{old_rel}: {error}"));
            if let Err(rollback) = self.vault.move_note(id, old_folder) {
                self.log_event(
                    "lock-move-rollback-failed",
                    &format!("{old_rel}: {rollback}"),
                );
            }
            self.lock_sessions.insert(old_rel, key, self.now);
            self.error = Some(t(TextKey::LockRefusedSave).to_owned());
            return None;
        }
        Some((path, key))
    }

    pub fn begin_new_folder(&mut self, parent: &str) {
        self.begin_inline_prompt();
        self.collapsed.remove(parent);
        self.new_folder_field.replace_text("");
        self.new_folder_field.focused = true;
        self.new_folder_prompt = Some(FolderPrompt {
            parent: parent.to_owned(),
        });
    }

    pub fn submit_new_folder(&mut self) {
        let Some(prompt) = self.new_folder_prompt.take() else {
            return;
        };
        let Some(name) = finish_name_field(&mut self.new_folder_field) else {
            return;
        };
        if !self.flush_or_refuse() {
            self.new_folder_prompt = Some(prompt);
            return;
        }
        match self.vault.create_folder(&prompt.parent, &name) {
            Ok(_) => {
                self.error = None;
                self.refresh_watch();
                // An empty folder has no notes so grouping won't show it;
                // keep the parent expanded so the next inline field is visible.
            }
            Err(e) => self.error = Some(could_not_create_folder(e)),
        }
    }

    pub fn cancel_new_folder(&mut self) {
        self.new_folder_prompt = None;
        self.new_folder_field.focused = false;
    }

    pub fn begin_rename_folder(&mut self, folder: &str) {
        self.begin_inline_prompt();
        let current = folder.rsplit('/').next().unwrap_or(folder).to_owned();
        self.rename_folder_field.replace_text(current.as_str());
        self.rename_folder_field.focused = true;
        self.rename_folder_prompt = Some(FolderRename {
            folder: folder.to_owned(),
        });
    }

    pub fn cancel_rename_folder(&mut self) {
        self.rename_folder_prompt = None;
        self.rename_folder_field.focused = false;
    }

    pub fn submit_rename_folder(&mut self) {
        let Some(prompt) = self.rename_folder_prompt.take() else {
            return;
        };
        // #134: renaming the folder would change every note's lock id under it
        // without re-encrypting anything, so a locked note anywhere in the
        // subtree refuses the whole action.
        if self.folder_has_locked_note(&prompt.folder) {
            self.rename_folder_field.focused = false;
            self.error = Some(t(TextKey::LockRefusedFolderRename).to_owned());
            return;
        }
        let Some(name) = finish_name_field(&mut self.rename_folder_field) else {
            return;
        };
        if !self.flush_or_refuse() {
            self.rename_folder_prompt = Some(prompt);
            return;
        }
        // SAF-06: count links that resolve under this folder before mutating;
        // the rewrite itself replays pre-rename resolution after the move.
        let referrers = self.vault.link_referrers_for_folder(&prompt.folder).len();
        if referrers == 0 {
            self.apply_rename_folder(&prompt.folder, &name, false);
        } else {
            self.folder_rename_confirm = Some(FolderRenameConfirm {
                folder: prompt.folder,
                name,
                referrers,
                rewrite: true,
            });
        }
    }

    /// SAF-06: flip the folder-rename dialog's rewrite choice.
    pub fn toggle_folder_rename_rewrite(&mut self) {
        if let Some(confirm) = self.folder_rename_confirm.as_mut() {
            flip_rewrite(&mut confirm.rewrite);
        }
    }

    pub fn cancel_folder_rename_confirm(&mut self) {
        self.folder_rename_confirm = None;
    }

    /// Does `folder` (or any folder below it) hold a locked note?
    ///
    /// A folder rename moves every file under it, which changes their note ids
    /// while the envelopes still authenticate the old ones. Re-encrypting is
    /// not possible for a locked note without a session, so the action is
    /// refused for the whole subtree.
    fn folder_has_locked_note(&self, folder: &str) -> bool {
        let folder = folder.trim_matches('/');
        self.vault.notes.iter().any(|note| {
            if !note.is_locked() {
                return false;
            }
            let at = note.folder();
            folder.is_empty() || at == folder || at.starts_with(&format!("{folder}/"))
        })
    }

    /// SAF-06: rename the folder now, rewriting (or deliberately leaving)
    /// inbound links. The rename is not rolled back if a link file write
    /// fails; the failure is reported instead.
    pub fn confirm_folder_rename(&mut self) {
        if let Some(FolderRenameConfirm {
            folder,
            name,
            rewrite,
            ..
        }) = self.folder_rename_confirm.take()
        {
            self.apply_rename_folder(&folder, &name, rewrite);
        }
    }

    fn apply_rename_folder(&mut self, folder: &str, name: &str, rewrite: bool) {
        let folder = folder.trim_matches('/');
        // The confirm dialog can outlive the folder's contents (a watch reload
        // can add a locked note), so the same refusal is repeated here.
        if self.folder_has_locked_note(folder) {
            self.error = Some(t(TextKey::LockRefusedFolderRename).to_owned());
            return;
        }
        // C-01: the confirm dialog can outlive the flush that opened it.
        if !self.flush_or_refuse() {
            return;
        }
        if self.parked_draft_blocks_folder(folder) {
            self.error = Some(t(TextKey::ErrorSaveNoteBeforeRestore).to_owned());
            return;
        }
        let old_path = self.selected_path.clone();
        let skipped = self.folder_rename_skip(folder, rewrite);
        let skipped_name = skipped.and_then(|skipped_id| {
            self.vault
                .notes
                .get(skipped_id)
                .map(|note| note.title.clone())
                .filter(|title| !title.is_empty())
        });
        match self.vault.rename_folder(folder, name) {
            Ok(path) => {
                self.error = None;
                let new_folder = path
                    .strip_prefix(&self.vault.root)
                    .map(|p| p.to_string_lossy().replace('\\', "/"))
                    .unwrap_or_default();
                self.migrate_history_folder(folder, &new_folder);
                self.retarget_note_lists_folder(folder, &new_folder);
                let failures = if rewrite && !new_folder.is_empty() {
                    self.vault
                        .rewrite_inbound_links_for_folder(folder, &new_folder, skipped)
                } else {
                    Vec::new()
                };
                let select = self.folder_rename_selection(old_path.as_ref(), folder, &new_folder);
                if let (Some(old), Some(new)) = (old_path.as_ref(), select.as_ref()) {
                    self.rekey_editor(Some(old), new);
                }
                // Format before reload: reopening can reorder ids, and these
                // failures name notes in the rewritten (pre-reload) vault.
                let failure_message = (!failures.is_empty()).then(|| {
                    renamed_links_failed(failures.len(), &self.format_rewrite_failures(&failures))
                });
                self.reload(select);
                if skipped.is_some() {
                    self.notice = Some(links_not_updated(skipped_name.as_deref()));
                }
                if failure_message.is_some() {
                    self.error = failure_message;
                }
            }
            Err(e) => self.error = Some(could_not_rename_folder(e)),
        }
    }

    fn folder_rename_skip(&self, folder: &str, rewrite: bool) -> Option<usize> {
        if !rewrite {
            return None;
        }
        // Same rule as a note rename: a kanban with unsaved edits is not
        // rewritten, or the write would replace the file the page is editing.
        self.unsaved_kanban_id()
            .filter(|kid| self.vault.link_referrers_for_folder(folder).contains(kid))
    }

    fn folder_rename_selection(
        &self,
        old_path: Option<&PathBuf>,
        folder: &str,
        new_folder: &str,
    ) -> Option<PathBuf> {
        // Keep the open note selected across the folder move by mapping
        // its old path through the same prefix change.
        old_path.map(|old| {
            let rel = old
                .strip_prefix(&self.vault.root)
                .map(|p| p.to_string_lossy().replace('\\', "/"))
                .unwrap_or_default();
            match rel.strip_prefix(&format!("{folder}/")) {
                Some(rest) => self.vault.root.join(format!("{new_folder}/{rest}")),
                None => old.clone(),
            }
        })
    }

    pub fn delete_folder(&mut self, folder: &str) {
        self.delete_confirm = Some(DeleteConfirm::Folder(folder.to_owned()));
        self.menu = None;
    }

    pub fn open_note_menu(&mut self, id: usize, x: f32, y: f32) {
        self.menu = Some(ContextMenu {
            target: MenuTarget::note(id),
            x,
            y,
        });
    }

    pub fn open_folder_menu(&mut self, folder: &str, x: f32, y: f32) {
        self.menu = Some(ContextMenu {
            target: MenuTarget::folder(folder),
            x,
            y,
        });
    }

    /// #43: right-click on a board row (`place` says which list it is in).
    pub fn open_board_menu(&mut self, path: PathBuf, place: crate::BoardPlace, x: f32, y: f32) {
        self.menu = Some(ContextMenu {
            target: MenuTarget::Board(path, place),
            x,
            y,
        });
    }

    pub fn close_menu(&mut self) {
        self.menu = None;
    }

    pub fn pick_menu(&mut self, action: &str) {
        let Some(menu) = self.menu.take() else {
            return;
        };
        // Slice 15: the List and Table views draw the card and lane menus but
        // not the board's in-place fields. An item that opens one switches to
        // the Board first, where the editor or picker is drawn and useful.
        if opens_board_field(&menu.target, action) {
            self.set_kanban_view(KanbanView::Board);
            if self.kanban_view() != KanbanView::Board {
                // A refused commit kept the view (and its reason on screen).
                return;
            }
        }
        match menu.target {
            MenuTarget::Note(id) => {
                if !self.pick_note_menu(id, action) {
                    self.pick_kanban_menu(MenuTarget::Note(id), action);
                }
            }
            MenuTarget::Folder(folder) => {
                if !self.pick_folder_menu(&folder, action) {
                    self.pick_kanban_menu(MenuTarget::Folder(folder), action);
                }
            }
            MenuTarget::Board(path, place) => {
                if action == "rename" {
                    self.begin_rename_board(path, place);
                } else {
                    self.pick_kanban_menu(MenuTarget::Board(path, place), action);
                }
            }
            MenuTarget::Card(lane, index) => {
                if !self.pick_card_menu(lane, index, action) {
                    self.pick_kanban_menu(MenuTarget::Card(lane, index), action);
                }
            }
            MenuTarget::Lane(lane) => {
                if !self.pick_lane_menu(lane, action) {
                    self.pick_kanban_menu(MenuTarget::Lane(lane), action);
                }
            }
            target => self.pick_kanban_menu(target, action),
        }
    }

    fn pick_note_menu(&mut self, id: usize, action: &str) -> bool {
        match action {
            "rename" => self.begin_rename_note(id),
            "delete" => self.delete_note(id),
            "move" => self.begin_move_note(id),
            "reveal" => {
                self.reveal_note(id);
            }
            "open_external" => {
                let _ = self.open_note_externally(id);
            }
            "history" => self.open_history_for(id),
            "lock" => self.begin_lock_note(id),
            "unlock" => self.begin_unlock_note(id),
            "pin" => {
                let _ = self.pin_note(id);
            }
            "unpin" => {
                let _ = self.unpin_note(id);
            }
            _ => return false,
        }
        true
    }

    fn pick_folder_menu(&mut self, folder: &str, action: &str) -> bool {
        match action {
            "new_note" => self.begin_new_note(folder),
            "new_folder" => self.begin_new_folder(folder),
            "rename" => self.begin_rename_folder(folder),
            "delete" => self.delete_folder(folder),
            _ => return false,
        }
        true
    }

    fn pick_card_menu(&mut self, lane: usize, index: usize, action: &str) -> bool {
        match action {
            "edit" => self.begin_edit_card(lane, index),
            "insert_before" => self.begin_insert_card(lane, index),
            "insert_after" => self.begin_insert_card(lane, index + 1),
            "duplicate" => self.duplicate_card(lane, index),
            "toggle_done" => self.toggle_card_done(lane, index),
            "split" => self.split_card(lane, index),
            "add_date" => self.open_card_date_picker(lane, index),
            "add_time" => self.open_card_time_picker(lane, index),
            "copy_link" => {
                let _ = self.copy_card_link(lane, index);
            }
            "new_note" => self.new_note_from_card(lane, index),
            "archive" => self.archive_card(lane, index),
            "delete" => self.delete_card(lane, index),
            _ => return false,
        }
        true
    }

    fn pick_lane_menu(&mut self, lane: usize, action: &str) -> bool {
        match action {
            "add_card" => self.begin_add_card(lane),
            "mark_done" => self.mark_lane_done(lane),
            _ => return false,
        }
        true
    }

    /// Folder new notes target by default: the selected note's folder, or
    /// the vault root when nothing is selected.
    #[must_use]
    pub fn current_folder(&self) -> String {
        if let Some(id) = self.selected
            && let Some(note) = self.vault.notes.get(id)
        {
            return note.folder().to_owned();
        }
        String::new()
    }

    /// Collapse or expand one sidebar folder.
    pub fn toggle_folder(&mut self, folder: &str) {
        if !self.collapsed.remove(folder) {
            self.collapsed.insert(folder.to_owned());
        }
        self.save_settings();
    }

    #[must_use]
    pub fn is_collapsed(&self, folder: &str) -> bool {
        self.collapsed.contains(folder)
    }

    pub fn create_note_named(&mut self, title: &str) {
        let folder = self.current_folder();
        self.create_note_named_in(title, &folder);
    }

    /// Create `title` directly in `folder`, then open it in the editor.
    pub fn create_note_named_in(&mut self, title: &str, folder: &str) {
        self.create_note_with_template(title, folder, None);
    }

    /// The one atomic note-creation path. Generic notes use the configured
    /// `note_template`; a file template supplies its own expanded body. The
    /// body is written complete through the vault store's exclusive create,
    /// never as a stub followed by a second write.
    fn create_note_with_template(&mut self, title: &str, folder: &str, template_rel: Option<&str>) {
        // C-01: creating a note reloads the vault and selects the new file;
        // refuse while the current buffer could not be saved.
        if !self.flush_or_refuse() {
            return;
        }
        // The new note becomes the visible page; the index must not cover the
        // editor it opens.
        self.close_vault_index();
        let (date, time) = crate::kanban_dates::local_now();
        let date_text = crate::insert_date::iso_date(date);
        let time_text = crate::insert_date::clock_time(time);
        let title_text = title.trim();
        let (body, cursor) = if let Some(rel) = template_rel {
            let template = match self.read_template_note(rel) {
                Ok(Some(text)) => text,
                Ok(None) => {
                    self.error = Some(could_not_add_note_template(io::Error::new(
                        io::ErrorKind::NotFound,
                        format!("template {rel}"),
                    )));
                    return;
                }
                Err(error) => {
                    self.error = Some(could_not_add_note_template(error));
                    return;
                }
            };
            let expansion = crate::insert_date::expand_template_at(
                &template, title_text, &date_text, &time_text,
            );
            (expansion.body, expansion.cursor)
        } else {
            let template = self.settings.note_template.as_str();
            let mut expansion = if template.is_empty() {
                crate::insert_date::TemplateExpansion {
                    body: String::new(),
                    cursor: None,
                }
            } else {
                crate::insert_date::expand_template_at(template, title_text, &date_text, &time_text)
            };
            if !template.is_empty() && !expansion.body.ends_with('\n') {
                expansion.body.push('\n');
            }
            expansion.body.push_str(&format!("# {title_text}\n\n"));
            (expansion.body, expansion.cursor)
        };
        match self.vault.create_note_with_body_in(title, folder, &body) {
            Ok(path) => {
                self.reload(Some(path));
                self.mode = Mode::Editor;
                self.focus_editor();
                let caret = floor_char_boundary(
                    &self.editor.text,
                    cursor.unwrap_or(self.editor.text.len()),
                )
                .min(self.editor.text.len());
                self.editor.anchor = caret;
                self.editor.focus = caret;
            }
            Err(e) => self.error = Some(could_not_create_note(e)),
        }
    }

    /// Read a file template's body through the vault store. Locked notes are
    /// skipped so an envelope is never used as template text.
    fn read_template_note(&self, rel: &str) -> io::Result<Option<String>> {
        let Some(note) = self.vault.notes.iter().find(|note| note.rel == rel) else {
            return Ok(None);
        };
        if note.is_locked() {
            return Ok(None);
        }
        self.vault.store().read_to_string(&note.path).map(Some)
    }

    /// The template notes under the configured templates folder, sorted by
    /// path. Each item is `(title, vault-relative path)`.
    #[must_use]
    pub fn template_notes(&self) -> Vec<(String, String)> {
        let folder = normalise_note_folder(
            Some(&self.settings.templates_folder),
            DEFAULT_TEMPLATES_FOLDER,
        );
        let prefix = format!("{folder}/");
        let mut notes: Vec<&muninn_core::Note> = self
            .vault
            .notes
            .iter()
            .filter(|note| {
                !note.is_locked()
                    && note.rel.ends_with(".md")
                    && (note.folder() == folder.as_str() || note.folder().starts_with(&prefix))
            })
            .collect();
        notes.sort_by(|a, b| {
            a.rel
                .to_lowercase()
                .cmp(&b.rel.to_lowercase())
                .then_with(|| a.rel.cmp(&b.rel))
        });
        notes
            .into_iter()
            .map(|note| (note.title.clone(), note.rel.clone()))
            .collect()
    }

    /// Today's daily-note title (`YYYY-MM-DD`, English/ASCII).
    #[must_use]
    pub fn daily_note_title(date: CivilDate) -> String {
        crate::insert_date::iso_date(date)
    }

    /// Open today's daily note, creating it when missing from the host clock.
    /// See [`Self::open_daily_note_at`] for a fixed clock.
    pub fn open_daily_note(&mut self) {
        let (date, time) = crate::kanban_dates::local_now();
        self.open_daily_note_at(date, time);
    }

    /// Open (or idempotently create) the daily note for `date` at `time`.
    ///
    /// The note is named `YYYY-MM-DD.md` inside the configured daily folder.
    /// When `<templates_folder>/Daily.md` exists its expanded body is created
    /// in one atomic `VaultStore` write; otherwise the configured
    /// `note_template` (when set) plus the date heading is used.
    pub fn open_daily_note_at(&mut self, date: CivilDate, time: CivilTime) {
        if !self.flush_or_refuse() {
            return;
        }
        self.close_vault_index();
        if self.settings_open {
            self.close_settings();
        }
        self.help = false;
        let title = Self::daily_note_title(date);
        let folder = normalise_note_folder(
            Some(&self.settings.daily_notes_folder),
            DEFAULT_DAILY_NOTES_FOLDER,
        );
        let rel = format!("{folder}/{title}.md");
        if let Some(id) = self.note_by_rel(&rel) {
            self.open_note(id);
            return;
        }
        let path = self.vault_path_for_rel(&rel);
        if self.vault.store().exists(&path) {
            self.reload(Some(path));
            if let Some(id) = self.note_by_rel(&rel) {
                self.open_note(id);
            } else {
                self.error = Some(t(TextKey::NoteNoLongerIndexed).to_owned());
            }
            return;
        }
        let date_text = crate::insert_date::iso_date(date);
        let time_text = crate::insert_date::clock_time(time);
        let templates_folder = normalise_note_folder(
            Some(&self.settings.templates_folder),
            DEFAULT_TEMPLATES_FOLDER,
        );
        let template_rel = format!("{templates_folder}/Daily.md");
        let (body, cursor) = match self.read_template_note(&template_rel) {
            Ok(Some(template)) => {
                let expansion = crate::insert_date::expand_template_at(
                    &template, &title, &date_text, &time_text,
                );
                (expansion.body, expansion.cursor)
            }
            Ok(None) | Err(_) => {
                let template = self.settings.note_template.as_str();
                let mut expansion = if template.is_empty() {
                    crate::insert_date::TemplateExpansion {
                        body: String::new(),
                        cursor: None,
                    }
                } else {
                    crate::insert_date::expand_template_at(template, &title, &date_text, &time_text)
                };
                if !template.is_empty() && !expansion.body.ends_with('\n') {
                    expansion.body.push('\n');
                }
                expansion.body.push_str(&format!("# {title}\n\n"));
                (expansion.body, expansion.cursor)
            }
        };
        match self.vault.create_note_with_body_in(&title, &folder, &body) {
            Ok(path) => {
                self.reload(Some(path));
                self.mode = Mode::Editor;
                self.focus_editor();
                let caret = floor_char_boundary(
                    &self.editor.text,
                    cursor.unwrap_or(self.editor.text.len()),
                )
                .min(self.editor.text.len());
                self.editor.anchor = caret;
                self.editor.focus = caret;
            }
            Err(e) => self.error = Some(could_not_create_note(e)),
        }
    }

    fn vault_path_for_rel(&self, rel: &str) -> PathBuf {
        rel.split('/')
            .fold(self.vault.root.clone(), |path, part| path.join(part))
    }

    /// Stable identity of the open vault used to key pinned/recent note lists.
    #[must_use]
    pub fn current_vault_key(&self) -> String {
        crate::recovery::vault_id(&self.vault.root)
    }

    fn note_by_rel(&self, rel: &str) -> Option<usize> {
        self.vault
            .notes
            .iter()
            .find(|note| note.rel == rel)
            .map(|note| note.id)
    }

    /// Pinned notes of the open vault that still exist, in pin order.
    #[must_use]
    pub fn pinned_note_ids(&self) -> Vec<usize> {
        let key = self.current_vault_key();
        let mut ids = Vec::new();
        for rel in self.settings.pinned_for(&key) {
            if let Some(id) = self.note_by_rel(rel)
                && !ids.contains(&id)
            {
                ids.push(id);
            }
        }
        ids
    }

    /// Whether note `id` is pinned in the open vault.
    #[must_use]
    pub fn is_pinned(&self, id: usize) -> bool {
        let key = self.current_vault_key();
        self.vault.notes.get(id).is_some_and(|note| {
            self.settings
                .pinned_for(&key)
                .iter()
                .any(|rel| rel == &note.rel)
        })
    }

    /// Pin note `id` by its vault-relative path (no note bytes change).
    pub fn pin_note(&mut self, id: usize) -> bool {
        let Some(rel) = self.vault.notes.get(id).map(|note| note.rel.clone()) else {
            return false;
        };
        let key = self.current_vault_key();
        if self.settings.pin_note(&key, &rel) {
            self.save_settings();
            true
        } else {
            false
        }
    }

    /// Unpin note `id` by its vault-relative path.
    pub fn unpin_note(&mut self, id: usize) -> bool {
        let Some(rel) = self.vault.notes.get(id).map(|note| note.rel.clone()) else {
            return false;
        };
        let key = self.current_vault_key();
        if self.settings.unpin_note(&key, &rel) {
            self.save_settings();
            true
        } else {
            false
        }
    }

    /// Pin or unpin `id`; returns whether it is pinned afterwards.
    pub fn toggle_pin(&mut self, id: usize) -> bool {
        if self.is_pinned(id) {
            self.unpin_note(id);
            false
        } else {
            self.pin_note(id);
            true
        }
    }

    fn record_recent_note(&mut self, rel: &str) {
        let key = self.current_vault_key();
        self.settings.push_recent_note(&key, rel);
    }

    /// Drop pinned/recent paths for the open vault that no longer name a note.
    /// Returns whether the stored lists changed (the caller saves when needed).
    pub fn prune_note_lists(&mut self) -> bool {
        let key = self.current_vault_key();
        let live: HashSet<String> = self
            .vault
            .notes
            .iter()
            .map(|note| note.rel.clone())
            .collect();
        let mut changed = false;
        let mut pinned_empty = false;
        if let Some(list) = self.settings.pinned_notes.get_mut(&key) {
            let before = list.len();
            list.retain(|rel| live.contains(rel.as_str()));
            changed |= list.len() != before;
            pinned_empty = list.is_empty();
        }
        if pinned_empty {
            self.settings.pinned_notes.remove(&key);
        }
        let mut recent_empty = false;
        if let Some(list) = self.settings.recent_notes.get_mut(&key) {
            let before = list.len();
            list.retain(|rel| live.contains(rel.as_str()));
            changed |= list.len() != before;
            recent_empty = list.is_empty();
        }
        if recent_empty {
            self.settings.recent_notes.remove(&key);
        }
        changed
    }

    pub fn open_link(&mut self, url: &str, tx: &mut rune::Tx) {
        if let Some(rest) = url.strip_prefix("note:") {
            // EDT-04: `note:stem#Heading` opens the note and then places the
            // caret (Write) or scrolls the reader (Read) to that heading.
            let (target, heading) = match rest.split_once('#') {
                Some((target, heading)) => (target, Some(heading)),
                None => (rest, None),
            };
            if let Some(id) = self.vault.resolve(target) {
                self.open_from_link(id);
                if let Some(heading) = heading.filter(|h| !h.trim().is_empty()) {
                    self.goto_heading(heading, tx);
                }
            }
        } else if let Some(raw) = url.strip_prefix("missing:") {
            self.create_missing_link(raw);
        } else if let Some(tag) = url.strip_prefix("tag:") {
            // #294: a tag link only filters the sidebar; it never resolves or
            // creates a note, and it does not leave the reader.
            self.set_note_tag_filter(tag);
        } else {
            self.open_external_url(url, tx);
        }
    }

    /// Open an http(s) or mailto link. On Linux the live app uses the
    /// host-library-path helper; macOS and Windows keep Rune's opener
    /// (`NSWorkspace` / `ShellExecuteW`). Headless tests queue the request
    /// on `tx` so `Runtime::take_url_requests` still observes it.
    pub fn open_external_url(&self, url: &str, tx: &mut rune::Tx) {
        #[cfg(all(not(target_family = "wasm"), target_os = "linux"))]
        if self.open_external_urls_via_host {
            let _ = tx;
            let _ = muninn_core::open_host_url(url);
            return;
        }
        if tx.open_url(url).is_err() {
            // External links are best-effort: the platform may have no opener.
        }
    }

    // ---- Attachments: open, reveal and drag-drop import ----------------------

    /// Open a file with the platform handler (`xdg-open` on Linux).
    ///
    /// Rune's `Tx::open_url` refuses `file:` links, so the OS opener is spawned
    /// directly. The exported path is canonicalised first: only an existing
    /// file is handed out, and failures become a status error instead of a
    /// panic or a silent no-op.
    pub fn open_externally(&mut self, path: &Path) -> bool {
        self.run_file_action(FileAction::Open, path)
    }

    /// Open the containing folder in the file manager.
    pub fn reveal_in_file_manager(&mut self, path: &Path) -> bool {
        self.run_file_action(FileAction::Reveal, path)
    }

    /// Open a note with its default external application.
    ///
    /// A locked note is refused: handing the envelope to an external editor
    /// would let the user type over ciphertext and destroy the note.
    pub fn open_note_externally(&mut self, id: usize) -> bool {
        if self
            .vault
            .notes
            .get(id)
            .is_some_and(|note| note.is_locked())
        {
            return false;
        }
        self.note_file_action(id, FileAction::Open)
    }

    /// Reveal a note in the file manager.
    pub fn reveal_note(&mut self, id: usize) -> bool {
        self.note_file_action(id, FileAction::Reveal)
    }

    fn note_file_action(&mut self, id: usize, action: FileAction) -> bool {
        match self.vault.notes.get(id).map(|note| note.path.clone()) {
            Some(path) => self.run_file_action(action, &path),
            None => {
                self.error = Some(note_not_in_vault(id));
                false
            }
        }
    }

    /// Open an attachment named by a note embed (`![[assets/pic.png]]`). The
    /// target is resolved against the selected note before the platform opener
    /// runs, so a stale embed reports a clear error.
    pub fn open_attachment(&mut self, target: &str) -> bool {
        let Some(current) = self.selected else {
            self.error = Some(cannot_open_without_note(target));
            return false;
        };
        let Some(path) = self.vault.attachment_path(target, current) else {
            self.error = Some(attachment_not_in_vault(target));
            return false;
        };
        // #471: a SAF tree has no local path, so the file manager and the
        // desktop opener cannot reach it. The host hands the provider's
        // document URI to `ACTION_VIEW` instead.
        if self.is_saf_vault() {
            if crate::saf_vaults::view_attachment(&self.vault.root, &path) {
                return true;
            }
            self.error = Some(t(TextKey::SettingsVaultsSafAttachmentFailed).to_owned());
            return false;
        }
        self.open_externally(&path)
    }

    /// native: a browser cannot spawn a desktop opener; the caller gets the
    /// same status error a missing program would produce.
    #[cfg(feature = "native")]
    fn run_file_action(&mut self, action: FileAction, path: &Path) -> bool {
        let absolute = match fs::canonicalize(path) {
            Ok(path) if path.is_file() => path,
            Ok(_) => {
                self.error = Some(not_a_file(path.display()));
                return false;
            }
            Err(_) => {
                self.error = Some(path_gone(path.display()));
                return false;
            }
        };
        let (program, args) = match file_action_command(action, &absolute) {
            Ok(command) => command,
            Err(message) => {
                self.error = Some(message);
                return false;
            }
        };
        let verb = match action {
            FileAction::Open => "open",
            FileAction::Reveal => "reveal",
        };
        // Fire and forget: a spawned opener returns at once and must not block a
        // frame. A missing program is the one failure worth surfacing.
        let mut command = Command::new(&program);
        command
            .args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        #[cfg(not(target_family = "wasm"))]
        muninn_core::apply_host_library_path(&mut command);
        match command.spawn() {
            Ok(_) => {
                self.trace_log(&format!("{verb}-external"), &absolute.display().to_string());
                true
            }
            Err(error) => {
                self.error = Some(match action {
                    FileAction::Open => {
                        could_not_open_file(absolute.display(), error, opener_hint())
                    }
                    FileAction::Reveal => {
                        could_not_reveal_file(absolute.display(), error, opener_hint())
                    }
                });
                false
            }
        }
    }

    #[cfg(not(feature = "native"))]
    fn run_file_action(&mut self, action: FileAction, path: &Path) -> bool {
        let error = io::Error::new(
            io::ErrorKind::Unsupported,
            "a browser build cannot open files with a desktop application",
        );
        self.error = Some(match action {
            FileAction::Open => could_not_open_file(path.display(), error, opener_hint()),
            FileAction::Reveal => could_not_reveal_file(path.display(), error, opener_hint()),
        });
        false
    }

    /// native: a document format is queued for conversion on a worker. The
    /// no-native UI copies only what the Markdown/attachment path understands.
    #[cfg(feature = "native")]
    fn queue_document_import(&mut self, source: &Path, folder: &str, extension: &str) -> bool {
        if crate::import_document::DOCUMENT_EXTENSIONS.contains(&extension) {
            self.queue_import(source.to_path_buf(), folder.to_owned());
            true
        } else {
            false
        }
    }

    #[cfg(not(feature = "native"))]
    fn queue_document_import(&mut self, _source: &Path, _folder: &str, _extension: &str) -> bool {
        false
    }

    /// Import dropped files into the current folder, then reload the vault.
    ///
    /// Markdown becomes a note, document formats (including PDF) convert into
    /// a new note on a worker thread, and images stay attachments the scan
    /// deliberately ignores. Every written file goes through a hidden temp
    /// file and rename (the same crash-safe pattern as note saves) and an
    /// existing file is never overwritten: the refusal names the file.
    pub fn import_files(&mut self, paths: &[PathBuf]) -> ImportReport {
        let mut report = ImportReport::default();
        if paths.is_empty() {
            return report;
        }
        self.notice = None;
        // C-01: an import ends in a reload, so refuse before writing any files
        // if the open buffer cannot be saved. The status bar says why.
        if !self.flush_or_refuse_with(TextKey::ErrorSaveNoteBeforeImport) {
            return report;
        }
        self.error = None;
        let folder = self.current_folder();
        let dest_dir = if folder.is_empty() {
            self.vault.root.clone()
        } else {
            self.vault.root.join(&folder)
        };
        if let Err(error) = fs::create_dir_all(&dest_dir) {
            self.error = Some(could_not_import_into(dest_dir.display(), error));
            return report;
        }
        let mut first_note: Option<PathBuf> = None;
        for source in paths {
            let name = source
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| source.display().to_string());
            if !source.is_file() {
                report.refused.push(refused_not_a_file(&name));
                continue;
            }
            let extension = source
                .extension()
                .and_then(OsStr::to_str)
                .map(str::to_ascii_lowercase);
            let Some(extension) =
                extension.filter(|extension| IMPORT_EXTENSIONS.contains(&extension.as_str()))
            else {
                report.refused.push(refused_unsupported_type(&name));
                continue;
            };
            // #189: a document becomes a note. The conversion is local, so the
            // original is copied beside the note and the body embeds it.
            if self.queue_document_import(source, &folder, &extension) {
                report.queued += 1;
                continue;
            }
            let some_name = source.file_name().unwrap_or(OsStr::new(""));
            let dest = dest_dir.join(some_name);
            if dest.exists() {
                report.refused.push(refused_already_exists(&name));
                continue;
            }
            match atomic_copy(source, &dest) {
                Ok(()) => {
                    report.imported.push(dest.clone());
                    if extension == "md" {
                        report.notes += 1;
                        if first_note.is_none() {
                            first_note = Some(dest);
                        }
                    }
                }
                Err(error) => report.refused.push(format!("{name}: {error}")),
            }
        }
        if let Some(first_note) = first_note {
            // The open buffer was saved or refused above; land on the first
            // imported note so the drop has a visible result.
            self.reload(Some(first_note));
        }
        if report.refused.is_empty() {
            if report.queued == 0 {
                self.notice = Some(import_notice(&report));
            }
            self.trace_log(
                "import",
                &format!(
                    "files={} notes={} queued={}",
                    report.imported.len(),
                    report.notes,
                    report.queued
                ),
            );
        } else {
            self.notice = report.changed().then(|| import_notice(&report));
            self.error = Some(if report.imported.is_empty() && report.queued == 0 {
                import_refused(&report.refused.join("; "))
            } else {
                import_partly_refused(
                    report.imported.len() + report.queued,
                    report.imported.len() + report.queued + report.refused.len(),
                    &report.refused.join("; "),
                )
            });
        }
        report
    }

    /// Explain a drag full of files the drop target does not accept.
    pub fn reject_drop(&mut self, paths: &[PathBuf]) {
        let names: Vec<String> = paths
            .iter()
            .take(3)
            .map(|path| {
                path.file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_else(|| path.display().to_string())
            })
            .collect();
        self.notice = None;
        self.error = Some(cannot_import(&names.join(", ")));
    }

    /// Create a note for an unresolved link. A path-qualified target names its
    /// folder; a bare one is created in the current note's folder (see
    /// `create_note_named`). Shared by reader clicks and the broken-links
    /// dashboard.
    pub fn create_missing_link(&mut self, raw: &str) {
        let normalised = raw.replace('\\', "/");
        if let Some((folder, title)) = normalised.rsplit_once('/')
            && !title.is_empty()
        {
            self.create_note_named_in(title, folder);
        } else {
            self.create_note_named(raw);
        }
    }

    /// Click an entry in the links-rail Outline: jump through the same
    /// heading resolution and Read scroll path as a deep link.
    pub fn jump_to_heading(&mut self, heading: &str, tx: &mut rune::Tx) {
        self.goto_heading(heading, tx);
    }

    /// Jump from an Outline row identified by its exact source offset, so
    /// duplicate heading text (for example two `## Notes`) targets the entry
    /// that was clicked in both Write and Read modes.
    pub fn jump_to_outline_heading(&mut self, offset: usize, heading: &str, tx: &mut rune::Tx) {
        self.pending_heading = None;
        self.pending_top = false;
        match self.mode {
            Mode::Editor => {
                let at = offset.min(self.editor.text.len());
                self.editor.anchor = at;
                self.editor.focus = at;
            }
            Mode::Preview => {
                let ordinal = muninn_core::headings(&self.editor.text)
                    .into_iter()
                    .take_while(|(at, _)| *at < offset)
                    .filter(|(_, name)| name == heading)
                    .count();
                let key = self.selected.and_then(|id| {
                    let (source, _) = crate::view::reader_preview_source(self, id);
                    muninn_core::headings(&source)
                        .into_iter()
                        .filter(|(_, name)| name == heading)
                        .nth(ordinal)
                        .map(|(at, _)| format!("heading-{at}"))
                });
                match key {
                    Some(key) => {
                        self.pending_heading = Some(heading.to_owned());
                        tx.scroll_into_view_in("preview-scroll", key);
                    }
                    None => {
                        self.pending_top = true;
                        tx.scroll_to_y("preview-scroll", 0.0);
                    }
                }
            }
            Mode::Graph | Mode::Board | Mode::Kanban => {}
        }
    }

    /// EDT-04: place the caret on `heading` in Write mode, or scroll the reader
    /// in Read mode. A fragment that starts with `^` is a block id. A missing
    /// heading or block is not an error: the note opens at the top instead.
    fn goto_heading(&mut self, heading: &str, tx: &mut rune::Tx) {
        self.pending_heading = None;
        self.pending_top = false;
        let offset = jump_offset(&self.editor.text, heading);
        match self.mode {
            Mode::Preview => {
                // The reader shows only the body (frontmatter split off before
                // rewriting), whose byte offsets differ from the note's, so
                // resolve the key against that same body source. Block keys are
                // `heading-<preview offset>` (EDT-04, #556).
                let key = self.selected.and_then(|id| {
                    let (source, _) = crate::view::reader_preview_source(self, id);
                    jump_offset(&source, heading).map(|offset| format!("heading-{offset}"))
                });
                match key {
                    Some(key) => {
                        self.pending_heading = Some(heading.to_owned());
                        tx.scroll_into_view_in("preview-scroll", key);
                    }
                    None => {
                        self.pending_top = true;
                        tx.scroll_to_y("preview-scroll", 0.0);
                    }
                }
            }
            Mode::Editor => {
                let offset = offset.unwrap_or(0);
                self.editor.anchor = offset;
                self.editor.focus = offset;
            }
            Mode::Graph | Mode::Board | Mode::Kanban => {}
        }
    }

    // ---- M2 NAV-02: broken-links dashboard ----------------------------------

    #[must_use]
    pub fn broken_count(&self) -> usize {
        self.vault.broken_links().len()
    }

    pub fn open_broken_links(&mut self) {
        self.broken_panel = true;
        self.menu = None;
        self.blur_text();
    }

    pub fn close_broken_links(&mut self) {
        self.broken_panel = false;
    }

    /// Create the note a missing target names, then leave the dashboard for it.
    pub fn open_broken_target(&mut self, target: &str) {
        self.broken_panel = false;
        self.create_missing_link(target);
    }

    /// Open a note that refers to a missing target.
    pub fn open_broken_referrer(&mut self, id: usize) {
        self.broken_panel = false;
        self.open_from_list(id);
    }

    /// Drag a note node by note id. #294: tag nodes are dragged by their node
    /// index through [`State::drag_node_at`] instead.
    pub fn drag_node(&mut self, id: usize, drag: &Drag) {
        let Some(index) = self
            .graph
            .nodes
            .iter()
            .position(|node| node.note == Some(id))
        else {
            return;
        };
        self.drag_node_at(index, drag);
    }

    /// Drag any node — note or tag — by node index. The physics and the
    /// drag bookkeeping are identical for both kinds (#294).
    pub fn drag_node_at(&mut self, index: usize, drag: &Drag) {
        let zoom = self.cam.zoom().max(0.01);
        let start = self
            .dragging
            .and_then(|(held, start)| (held == index).then_some(start));
        match drag.phase {
            Phase::Down => {
                self.auto_fit = false;
                self.needs_fit = false;
                if let Some(node) = self.graph.node_mut_at(index) {
                    node.fixed = true;
                    node.vel = [0.0; 2];
                    self.dragging = Some((index, node.pos));
                }
            }
            Phase::Move => {
                if let Some((_, start)) = self.dragging.filter(|(held, _)| *held == index)
                    && let Some(node) = self.graph.node_mut_at(index)
                {
                    node.pos = [
                        (start[0] + drag.dx / zoom).clamp(70.0, WORLD[0] - 70.0),
                        (start[1] + drag.dy / zoom).clamp(60.0, WORLD[1] - 60.0),
                    ];
                }
            }
            Phase::Up => {
                if let Some(node) = self.graph.node_mut_at(index) {
                    node.fixed = false;
                }
                // A press that never moved the node — an ordinary click on a
                // card or dot — is not a drag: the layout is already settled, so
                // reheating it there re-arranged the graph on every selection
                // and made the view's final card pack wait out a whole settle
                // (#303). Only a drag that left the node somewhere new needs
                // the forces to resume; a cancel restores it, so it does not.
                let moved = start
                    .zip(self.graph.node_at(index).map(|node| node.pos))
                    .is_some_and(|(start, now)| now != start);
                self.dragging = None;
                if drag.cancelled()
                    && let Some(start) = start
                    && let Some(node) = self.graph.node_mut_at(index)
                {
                    node.pos = start;
                }
                if moved && !drag.cancelled() {
                    self.graph_cards_changed();
                    self.graph.reheat();
                }
            }
        }
    }

    pub fn drag_canvas(&mut self, drag: &Drag) {
        if drag.phase == Phase::Down {
            self.auto_fit = false;
            self.needs_fit = false;
            self.pan_at_press = self.cam.pan();
        }
        let pan = if drag.cancelled() {
            self.pan_at_press
        } else {
            [
                self.pan_at_press[0] + drag.dx,
                self.pan_at_press[1] + drag.dy,
            ]
        };
        self.cam.set(pan, self.cam.zoom());
    }
}

/// LIF-01: compare two vault paths, following symlinks when both exist. A
/// missing path compares literally, which is the best available answer before
/// the first scan creates it.
pub(crate) fn same_path(a: &Path, b: &Path) -> bool {
    let canonical = |path: &Path| fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    canonical(a) == canonical(b)
}

/// A vault folder's basename, falling back to the lossy full path when the
/// root has no UTF-8 file name (for example `/` or a non-UTF-8 folder).
fn basename_or_path(root: &Path) -> String {
    if let Some(std::path::Component::Normal(name)) = root.components().next_back()
        && let Some(name) = name.to_str()
        && !name.trim().is_empty()
    {
        return name.trim().to_owned();
    }
    root.to_string_lossy().trim().to_owned()
}

/// Expand a user-typed vault path: `~` and `~/…` use `$HOME` (or
/// `%USERPROFILE%`); everything else is left as typed, so relative paths stay
/// relative to the process directory.
///
/// native: a browser has no home directory to expand into.
#[cfg(feature = "native")]
fn expand_path(raw: &str) -> PathBuf {
    let raw = raw.trim();
    let home = || {
        std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .map(PathBuf::from)
    };
    if raw == "~"
        && let Some(home) = home()
    {
        return home;
    }
    if let Some(rest) = raw.strip_prefix("~/")
        && let Some(home) = home()
    {
        return home.join(rest);
    }
    PathBuf::from(raw)
}

#[cfg(not(feature = "native"))]
fn expand_path(raw: &str) -> PathBuf {
    PathBuf::from(raw.trim())
}

/// Validate a name typed into Settings › Vaults on a phone host (#469).
///
/// The name becomes exactly one folder below the app-private parent, so a
/// separator, a dot name or a control character would escape or hide it. The
/// length cap keeps one vault from making a hostile 4,000-character row.
fn private_vault_name(raw: &str) -> Result<String, TextKey> {
    let name = raw.trim();
    if name.is_empty() {
        return Err(TextKey::ErrorVaultNameEmpty);
    }
    let forbidden = name == "."
        || name == ".."
        || name.starts_with('.')
        || name.chars().count() > 64
        || name.chars().any(|c| {
            c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
        });
    if forbidden {
        return Err(TextKey::ErrorVaultNameInvalid);
    }
    Ok(name.to_owned())
}

/// Case-insensitive, non-overlapping match starts and ends, in bytes of
/// `text`. The haystack is folded character by character with a byte-origin
/// map so Unicode case folding (including a character that lowers to more than
/// one) still reports offsets into the original note.
pub(crate) fn find_matches(text: &str, query: &str) -> (Vec<usize>, Vec<usize>) {
    let needle = query.to_lowercase();
    if needle.is_empty() {
        return (Vec::new(), Vec::new());
    }
    let mut folded = String::with_capacity(text.len());
    let mut origin = Vec::with_capacity(text.len() + 1);
    let mut buf = [0u8; 4];
    for (offset, ch) in text.char_indices() {
        for lower in ch.to_lowercase() {
            let bytes = lower.encode_utf8(&mut buf);
            for _ in 0..bytes.len() {
                origin.push(offset);
            }
            folded.push_str(bytes);
        }
    }
    origin.push(text.len());
    let mut starts = Vec::new();
    let mut ends = Vec::new();
    let mut from = 0;
    while let Some(found) = folded[from..].find(&needle) {
        let start = from + found;
        let stop = start + needle.len();
        starts.push(origin[start]);
        ends.push(origin[stop]);
        from = stop;
    }
    (starts, ends)
}

/// The platform command that opens or reveals `path`.
///
/// native: a browser build has no desktop opener (`run_file_action` owns the
/// unsupported error there).
#[cfg(feature = "native")]
/// Kept separate from the runner so the command shape is
/// testable without launching anything. Linux/BSD: `xdg-open` (the file for
/// Open, its parent folder for Reveal). macOS: `open` / `open -R`. Windows:
/// `cmd /C start ""` / `explorer /select,`. Any other target returns a message
/// rather than guessing.
pub fn file_action_command(
    action: FileAction,
    path: &Path,
) -> Result<(String, Vec<OsString>), String> {
    #[cfg(target_os = "macos")]
    {
        let mut args = match action {
            FileAction::Open => Vec::new(),
            FileAction::Reveal => vec![OsString::from("-R")],
        };
        args.push(path.as_os_str().to_owned());
        Ok(("open".to_owned(), args))
    }
    #[cfg(target_os = "windows")]
    {
        match action {
            FileAction::Open => Ok((
                "cmd".to_owned(),
                vec![
                    OsString::from("/C"),
                    OsString::from("start"),
                    OsString::from(""),
                    path.as_os_str().to_owned(),
                ],
            )),
            FileAction::Reveal => Ok((
                "explorer".to_owned(),
                vec![OsString::from(format!("/select,{}", path.display()))],
            )),
        }
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let target = match action {
            FileAction::Open => path.to_path_buf(),
            FileAction::Reveal => path
                .parent()
                .map_or_else(|| path.to_path_buf(), Path::to_path_buf),
        };
        Ok(("xdg-open".to_owned(), vec![target.into_os_string()]))
    }
    #[cfg(not(any(unix, target_os = "windows")))]
    {
        let _ = (action, path);
        Err(muninn_i18n::no_file_opener().to_owned())
    }
}

/// The install hint appended when spawning the opener fails.
fn opener_hint() -> &'static str {
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        t(TextKey::ErrorOpenerHintUnix)
    }
    #[cfg(target_os = "macos")]
    {
        t(TextKey::ErrorOpenerHintMacos)
    }
    #[cfg(target_os = "windows")]
    {
        t(TextKey::ErrorOpenerHintWindows)
    }
    #[cfg(not(any(unix, target_os = "windows")))]
    {
        t(TextKey::ErrorOpenerHintOther)
    }
}

/// Copy `source` to `dest` through a hidden sibling temp file + rename, so a
/// failed or interrupted import never leaves a partial attachment behind and
/// never replaces an existing file.
/// One status line for an import: counts, and why the sidebar may stay empty.
fn import_notice(report: &ImportReport) -> String {
    muninn_i18n::import_notice(
        report.imported.len(),
        report.notes,
        report.imported.len() > report.notes,
    )
}

/// Clamp a byte offset to `text` and step back to the nearest character
/// boundary. Carets kept in history can outlive a shorter reloaded note.
fn floor_char_boundary(text: &str, at: usize) -> usize {
    let mut at = at.min(text.len());
    while at > 0 && !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

/// Task list continuation: an empty checkbox marker ends the task, otherwise
/// the next line repeats the indentation and bullet with a fresh `[ ] `.
fn enter_task_line(
    editor: &mut TextEdit,
    line: &str,
    line_start: usize,
    line_end: usize,
    caret: usize,
) -> bool {
    let Some((indent_len, marker_len, bullet)) = task_prefix(line) else {
        return false;
    };
    let content_start = line_start + indent_len + marker_len;
    if caret < content_start {
        editor.insert("\n");
        return true;
    }
    if editor.text[content_start..line_end].trim().is_empty() {
        editor.set_selection(line_start, line_end);
        editor.insert("");
        editor.anchor = line_start;
        editor.focus = line_start;
        return true;
    }
    let indent = &line[..indent_len];
    editor.insert(&format!("\n{indent}{bullet}[ ] "));
    true
}

/// Blockquote continuation: an empty quote marker ends the quote, otherwise
/// the next line repeats the indentation and `>` prefix.
fn enter_quote_line(
    editor: &mut TextEdit,
    line: &str,
    line_start: usize,
    line_end: usize,
    caret: usize,
) -> bool {
    let Some((indent_len, prefix_len)) = quote_prefix(line) else {
        return false;
    };
    let content_start = line_start + indent_len + prefix_len;
    if caret < content_start {
        editor.insert("\n");
        return true;
    }
    if editor.text[content_start..line_end].trim().is_empty() {
        editor.set_selection(line_start, line_end);
        editor.insert("");
        editor.anchor = line_start;
        editor.focus = line_start;
        return true;
    }
    let indent = &line[..indent_len];
    let prefix = &line[indent_len..indent_len + prefix_len];
    let space = if prefix.ends_with(' ') { "" } else { " " };
    editor.insert(&format!("\n{indent}{prefix}{space}"));
    true
}

/// Ordinary Markdown list continuation (`- `, `* `, `+ `, `N. `).
fn enter_list_line(
    editor: &mut TextEdit,
    line: &str,
    line_start: usize,
    line_end: usize,
    caret: usize,
) -> bool {
    let Some((indent_len, marker_len, next_marker)) = list_prefix(line) else {
        return false;
    };
    let content_start = line_start + indent_len + marker_len;
    if caret < content_start {
        editor.insert("\n");
        return true;
    }
    if editor.text[content_start..line_end].trim().is_empty() {
        editor.set_selection(line_start, content_start);
        editor.insert("");
        editor.anchor = line_start;
        editor.focus = line_start;
        return true;
    }
    let indent = &line[..indent_len];
    editor.insert(&format!("\n{indent}{next_marker}"));
    true
}

/// A task-list prefix at the start of `line`: indentation byte length,
/// content start (indent + bullet + checkbox + spacing), and the bullet
/// (`"- "`, `"* "` or `"+ "`). Continued tasks always use an unchecked box.
fn task_prefix(line: &str) -> Option<(usize, usize, &'static str)> {
    let indent_len = line.len() - line.trim_start_matches([' ', '\t']).len();
    let rest = &line[indent_len..];
    let bullet = ["- ", "* ", "+ "]
        .into_iter()
        .find(|marker| rest.starts_with(*marker))?;
    let after = &rest[bullet.len()..];
    let marker_len =
        if after.starts_with("[ ]") || after.starts_with("[x]") || after.starts_with("[X]") {
            let tail = &after[3..];
            if tail.is_empty() {
                3
            } else if tail.starts_with(' ') {
                4
            } else {
                return None;
            }
        } else {
            return None;
        };
    Some((indent_len, bullet.len() + marker_len, bullet))
}

/// A blockquote prefix at the start of `line` (after indentation): its indent
/// byte length and the prefix length covering one or more `>` markers and the
/// optional spaces after them.
fn quote_prefix(line: &str) -> Option<(usize, usize)> {
    let indent_len = line.len() - line.trim_start_matches([' ', '\t']).len();
    let rest = &line[indent_len..];
    if !rest.starts_with('>') {
        return None;
    }
    let bytes = rest.as_bytes();
    let mut used = 0usize;
    while used < bytes.len() && bytes[used] == b'>' {
        used += 1;
        if used < bytes.len() && bytes[used] == b' ' {
            used += 1;
        }
    }
    Some((indent_len, used))
}

/// M2 EDT-05: a Markdown list prefix at the start of `line`: indentation byte
/// length, marker byte length, and the marker a continued item repeats
/// (numbered items advance by one). Supports `- `, `* `, `+ ` and `N. `.
fn list_prefix(line: &str) -> Option<(usize, usize, String)> {
    let indent_len = line.len() - line.trim_start_matches([' ', '\t']).len();
    let rest = &line[indent_len..];
    for marker in ["- ", "* ", "+ "] {
        if rest.starts_with(marker) {
            return Some((indent_len, marker.len(), marker.to_owned()));
        }
    }
    let digits = rest.bytes().take_while(|b| b.is_ascii_digit()).count();
    if digits > 0 && rest[digits..].starts_with(". ") {
        let number = rest[..digits].parse::<u64>().unwrap_or(0);
        return Some((
            indent_len,
            digits + 2,
            format!("{}. ", number.saturating_add(1)),
        ));
    }
    None
}

/// One row's values copied out of the modal before validation and apply.
struct PropertyEditSpec {
    original_key: Option<String>,
    key: String,
    value: String,
    original_value: String,
    read_only: bool,
    remove: bool,
}

/// Check target uniqueness and non-empty keys before touching any bytes.
fn property_edit_validation_error(rows: &[PropertyEditSpec]) -> Option<TextKey> {
    let original_keys: HashSet<&str> = rows
        .iter()
        .filter_map(|row| row.original_key.as_deref())
        .collect();
    let mut target_keys: HashSet<&str> = HashSet::new();
    for row in rows {
        if row.read_only || row.remove {
            continue;
        }
        if row.original_key.is_none() && row.key.is_empty() && row.value.is_empty() {
            continue;
        }
        if row.key.is_empty() {
            return Some(TextKey::PropertiesErrorInvalidKey);
        }
        let key_changed = row.original_key.as_deref() != Some(row.key.as_str());
        if key_changed && original_keys.contains(row.key.as_str()) {
            return Some(TextKey::PropertiesErrorDuplicateKey);
        }
        if !target_keys.insert(row.key.as_str()) {
            return Some(TextKey::PropertiesErrorDuplicateKey);
        }
    }
    None
}

/// Apply every changed row in order to a copy of the source. A rename sets
/// the new key first and then removes the old key, so a failure never leaves
/// a partially edited string behind (the caller keeps the original).
fn apply_property_edits(rows: &[PropertyEditSpec], source: &str) -> Result<String, TextKey> {
    let mut text = source.to_owned();
    for row in rows {
        if row.read_only {
            continue;
        }
        let Some(old_key) = row.original_key.as_deref() else {
            if row.remove || (row.key.is_empty() && row.value.is_empty()) {
                continue;
            }
            text = set_property(&text, &row.key, &row.value).map_err(properties_edit_error_key)?;
            continue;
        };
        if row.remove {
            text = remove_property(&text, old_key).map_err(properties_edit_error_key)?;
            continue;
        }
        let key_changed = row.key != old_key;
        let value_changed = row.value != row.original_value;
        if key_changed {
            text = set_property(&text, &row.key, &row.value).map_err(properties_edit_error_key)?;
            text = remove_property(&text, old_key).map_err(properties_edit_error_key)?;
        } else if value_changed {
            text = set_property(&text, &row.key, &row.value).map_err(properties_edit_error_key)?;
        }
    }
    Ok(text)
}

/// Build the editable rows for the Properties modal from the note's leading
/// frontmatter. Uses the core parser for values and the byte-preserving
/// setter/remover as a probe: a key either can be rewritten as a flat line
/// (editable) or is nested/duplicated/an unsupported shape (read-only raw).
fn property_edit_rows(source: &str) -> Vec<PropertyEditRow> {
    let front = Frontmatter::parse(source);
    let Some(lines) = crate::view::raw_frontmatter_lines(source) else {
        return Vec::new();
    };
    let mut entries: Vec<(String, Vec<String>)> = Vec::new();
    for line in lines {
        let trimmed = line.trim();
        let indented = line.starts_with([' ', '\t']);
        let key_colon = (!indented
            && !trimmed.is_empty()
            && !trimmed.starts_with('#')
            && !trimmed.starts_with('-'))
        .then(|| line.find(':'))
        .flatten()
        .filter(|&colon| {
            line.as_bytes().get(colon + 1) != Some(&b':')
                && !line[..colon].trim().is_empty()
                && !line[..colon].trim().contains(char::is_whitespace)
        });
        if let Some(colon) = key_colon {
            entries.push((line[..colon].trim().to_owned(), vec![line.to_owned()]));
        } else if let Some((_, raw)) = entries.last_mut() {
            raw.push(line.to_owned());
        }
    }
    entries
        .into_iter()
        .map(|(key, raw)| {
            let parsed = front.get(&key);
            let probe_ok = set_property(source, &key, "muninn_probe").is_ok()
                && remove_property(source, &key).is_ok();
            if probe_ok && let Some(FrontmatterValue::Text(text)) = parsed {
                PropertyEditRow {
                    key: TextEdit::new(key.clone()),
                    value: TextEdit::new(text.clone()),
                    original_key: Some(key),
                    original_value: text.clone(),
                    read_only: false,
                    raw: String::new(),
                    remove: false,
                }
            } else {
                PropertyEditRow {
                    key: TextEdit::new(""),
                    value: TextEdit::new(""),
                    original_key: Some(key),
                    original_value: String::new(),
                    read_only: true,
                    raw: raw.join("\n"),
                    remove: false,
                }
            }
        })
        .collect()
}

/// Map a core frontmatter edit refusal to the modal's catalogued message.
fn properties_edit_error_key(error: FrontmatterEditError) -> TextKey {
    match error {
        FrontmatterEditError::InvalidKey => TextKey::PropertiesErrorInvalidKey,
        FrontmatterEditError::DuplicateKey => TextKey::PropertiesErrorDuplicateKey,
        FrontmatterEditError::UnsupportedShape => TextKey::PropertiesErrorUnsupportedShape,
        // `FrontmatterEditError` is non-exhaustive; a future refusal is still
        // an unsupported shape the flat editor will not rewrite.
        _ => TextKey::PropertiesErrorUnsupportedShape,
    }
}

/// SAF-06: flip one confirmation dialog's rewrite checkbox.
fn flip_rewrite(rewrite: &mut bool) {
    *rewrite = !*rewrite;
}

/// Trim a submitted inline name and clear its focus. `None` means the field
/// was empty (cancel), so no note or folder is created.
fn finish_name_field(field: &mut TextEdit) -> Option<String> {
    let name = field.text.trim().to_owned();
    field.focused = false;
    if name.is_empty() { None } else { Some(name) }
}

/// A vault-relative note path that cannot escape the vault root. Used only
/// when recreating a note whose file disappeared while its recovery copy
/// survived.
pub(crate) fn safe_rel(rel: &str) -> bool {
    !rel.is_empty()
        && !rel.starts_with('/')
        && !rel.contains('\\')
        && !rel
            .split('/')
            .any(|part| part.is_empty() || part == "." || part == "..")
}

/// Whether a camera pose change is big enough to count as visible motion.
fn camera_moved(before: ([f32; 2], f32), after: ([f32; 2], f32)) -> bool {
    (before.0[0] - after.0[0]).abs() > 0.05
        || (before.0[1] - after.0[1]).abs() > 0.05
        || (before.1 - after.1).abs() > 0.0005
}

/// Whether two poses are the same within sub-pixel travel tolerance.
fn same_camera(a: GraphCamera, b: GraphCamera) -> bool {
    (a.pan()[0] - b.pan()[0]).abs() < 0.01
        && (a.pan()[1] - b.pan()[1]).abs() < 0.01
        && (a.zoom() - b.zoom()).abs() < 0.0001
}

/// DES-03: whether `MUNINN_REDUCED_MOTION` asks for the reduced-motion mode.
///
/// native: the browser reads Rune's reported preference, not an env var.
#[cfg(feature = "native")]
fn reduced_motion_from_env() -> bool {
    flag_on(std::env::var_os("MUNINN_REDUCED_MOTION").as_deref())
}

#[cfg(not(feature = "native"))]
fn reduced_motion_from_env() -> bool {
    false
}

/// A documented boolean environment flag: `1`, `true`, `yes` or `on`
/// (case-insensitive) is on; anything else, including unset, is off.
#[cfg(feature = "native")]
fn flag_on(value: Option<&OsStr>) -> bool {
    value.is_some_and(|value| {
        matches!(
            value.to_string_lossy().trim().to_ascii_lowercase().as_str(),
            "1" | "true" | "yes" | "on"
        )
    })
}

/// UTC `YYYYMMDD-HHMMSS`, used to give a conflict copy a unique, sortable name.
pub(crate) fn conflict_stamp() -> String {
    let secs = wall_secs();
    let days = i64::try_from(secs / 86_400).unwrap_or(0);
    let rem = secs % 86_400;
    let (hour, minute, second) = (rem / 3_600, (rem % 3_600) / 60, rem % 60);
    // Howard Hinnant's `civil_from_days`.
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let mut year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = mp + if mp < 10 { 3 } else { -9 };
    if month <= 2 {
        year += 1;
    }
    format!("{year:04}{month:02}{day:02}-{hour:02}{minute:02}{second:02}")
}

/// Keep an engine detail short enough for the status bar, on a character
/// boundary so multi-byte text cannot be cut mid-scalar.
/// native: self-update status detail.
#[cfg(feature = "native")]
fn truncate_update_detail(detail: &str) -> String {
    const MAX_CHARS: usize = 200;
    let mut text = detail.trim().to_owned();
    if text.chars().count() > MAX_CHARS {
        text = text.chars().take(MAX_CHARS).collect();
        text.push('…');
    }
    text
}

/// Unix seconds, saturating to zero before the epoch or on a broken clock.
/// The update schedule only needs a monotone-enough wall clock.
fn unix_now() -> u64 {
    wall_secs()
}

/// Unix seconds from the wall clock.
///
/// The browser build mints no native timestamps yet (the demo is read-only),
/// and a wasm clock would only ever be a zero-based stub; zero is the
/// documented pre-epoch fallback until a web store needs real stamps.
fn wall_secs() -> u64 {
    #[cfg(feature = "native")]
    {
        SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |duration| duration.as_secs())
    }
    #[cfg(not(feature = "native"))]
    {
        0
    }
}

/// Unix milliseconds from the wall clock (the same browser fallback).
pub(crate) fn wall_ms() -> i64 {
    #[cfg(feature = "native")]
    {
        SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |duration| {
                i64::try_from(duration.as_millis()).unwrap_or(i64::MAX)
            })
    }
    #[cfg(not(feature = "native"))]
    {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn theme_button_cycles_without_an_omarchy_stop() {
        let dir = std::env::temp_dir().join(format!("muninn-theme-cycle-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut s = State::with_state_home(dir.clone(), dir.join("state"));
        s.disable_omarchy_theme();
        // The default mode still persists as Omarchy, but with no palette it
        // looks like System: the first click has to reach a real choice.
        assert_eq!(s.theme, ThemeMode::Omarchy);
        s.cycle_theme();
        assert_eq!(s.theme, ThemeMode::Dark);
        s.cycle_theme();
        assert_eq!(s.theme, ThemeMode::Light);
        s.cycle_theme();
        assert_eq!(s.theme, ThemeMode::Follow);
        s.cycle_theme();
        assert_eq!(s.theme, ThemeMode::Dark);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn omarchy_reappears_when_a_palette_file_is_installed() {
        let dir = std::env::temp_dir().join(format!("muninn-omarchy-file-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        let mut s = State::with_state_home(dir.clone(), dir.join("state"));
        // The host this test runs on may itself have an Omarchy palette.
        s.set_omarchy_path(dir.join("missing.toml"));
        assert!(!crate::omarchy::available(&s));
        assert!(!crate::omarchy::is_following(&s));

        let palette = dir.join("colors.toml");
        std::fs::write(
            &palette,
            "background = \"#141414\"\nforeground = \"#e1e1e1\"\naccent = \"#34d399\"\n",
        )
        .expect("palette");
        s.set_omarchy_path(palette);
        assert!(crate::omarchy::available(&s));
        assert!(crate::omarchy::is_following(&s));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reduced_motion_flag_accepts_documented_values() {
        for on in ["1", "true", "TRUE", " yes ", "On"] {
            assert!(flag_on(Some(OsStr::new(on))), "{on:?} should be on");
        }
        for off in ["", "0", "false", "no", "off", "2"] {
            assert!(!flag_on(Some(OsStr::new(off))), "{off:?} should be off");
        }
        assert!(!flag_on(None));
    }

    #[test]
    fn refresh_index_only_rebinds_selection_and_keeps_the_unlocked_overlay() {
        let dir = std::env::temp_dir().join(format!(
            "muninn-refresh-rebind-{}-{}",
            std::process::id(),
            wall_ms()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("vault dir");
        std::fs::write(dir.join("B.md"), "# B\n").expect("B");
        let secret_body = "# Secret\n\nTOP SECRET BODY #private\n\n[[B]]\n";
        let envelope = muninn_core::lock(secret_body, "pw", "Secret").expect("lock");
        std::fs::write(dir.join("Secret.md"), envelope).expect("Secret");
        let mut s = State::with_state_home(dir.clone(), dir.join("state"));
        s.disable_omarchy_theme();
        let old_b = s.vault.resolve("B").expect("B");
        let secret = s.vault.resolve("Secret").expect("Secret");
        assert_eq!(s.selected, Some(old_b), "B starts selected");
        assert_eq!(s.unlock_note(secret, "pw").expect("unlock"), secret_body);
        s.editor.replace_text("# B\n\nunsaved B\n");
        assert!(s.dirty());
        // A pending conflict points at the old positional id too.
        s.conflict = Some(ConflictState {
            note_id: old_b,
            expected: s.expected_disk,
            observed: None,
            reason: ConflictReason::Modified,
        });

        // A new note sorting before B shifts every positional id.
        std::fs::write(dir.join("A.md"), "# A\n").expect("A");
        s.refresh_index_only();

        let new_b = s.selected.expect("selection survives");
        assert_eq!(
            s.vault.notes[new_b].rel, "B.md",
            "selection follows the path"
        );
        assert_ne!(new_b, old_b, "the id really changed");
        assert_eq!(s.vault.notes[new_b].path, dir.join("B.md"));
        assert_eq!(s.conflict.as_ref().map(|c| c.note_id), Some(new_b));
        assert_eq!(s.editor.text, "# B\n\nunsaved B\n", "dirty buffer survives");
        assert!(s.dirty());

        // H-03: the unlocked note still has its overlay, tags, links and search.
        let secret = s.vault.resolve("Secret").expect("Secret still indexed");
        assert_eq!(s.vault.notes[secret].readable_source(), Some(secret_body));
        assert_eq!(s.vault.notes[secret].tags().to_vec(), ["private"]);
        assert_eq!(s.vault.notes[secret].links, vec![new_b]);
        assert!(s.vault.search("TOP SECRET BODY").contains(&secret));
        assert!(s.is_note_unlocked("Secret.md"));

        // Once the conflict is resolved, saving addresses B, never A.
        s.conflict = None;
        s.dirty_at = None;
        assert!(s.save_now());
        assert_eq!(
            std::fs::read_to_string(dir.join("B.md")).expect("B"),
            "# B\n\nunsaved B\n"
        );
        assert_eq!(
            std::fs::read_to_string(dir.join("A.md")).expect("A"),
            "# A\n"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(feature = "native")]
    #[test]
    fn a_lock_action_is_refused_while_sync_runs() {
        let dir = std::env::temp_dir().join(format!(
            "muninn-lock-sync-{}-{}",
            std::process::id(),
            wall_ms()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("vault dir");
        let body = "# Plain\n\nkeep plaintext\n";
        std::fs::write(dir.join("Plain.md"), body).expect("Plain");
        let mut s = State::with_state_home(dir.clone(), dir.join("state"));
        s.disable_omarchy_theme();
        let id = s.vault.resolve("Plain").expect("Plain");
        s.load_note(id, false);
        s.begin_lock_note(id);
        assert!(s.lock_prompt.is_some());
        s.sync_ui.phase = crate::sync_ui::SyncPhase::Running;
        s.apply_lock_note(id, "pw");
        assert_eq!(
            std::fs::read_to_string(dir.join("Plain.md")).expect("Plain"),
            body,
            "no envelope may be written during sync"
        );
        assert!(!s.vault.notes[id].is_locked());
        assert_eq!(
            s.lock_prompt.as_ref().and_then(|p| p.error),
            Some(TextKey::SyncStatusWaitForRun),
            "the prompt explains the refusal"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn history_backend_is_disabled_without_a_home_and_scopes_by_vault() {
        let none = history_backend_from_home(None, Path::new("/muninn-vault-a"));
        assert!(none.is_none(), "no state home disables history quietly");
        let home: Arc<dyn StateHome> = Arc::new(muninn_core::MemoryStateHome::new());
        let a = history_backend_from_home(Some(Arc::clone(&home)), Path::new("/muninn-vault-a"))
            .expect("vault A");
        a.store.record("Note.md", b"a", 10).unwrap();
        let b =
            history_backend_from_home(Some(home), Path::new("/muninn-vault-b")).expect("vault B");
        assert!(b.store.list("Note.md").is_empty());
        assert_eq!(a.store.list("Note.md").len(), 1);
    }
}

#[cfg(test)]
mod lock_quit_tests;
#[cfg(test)]
mod reviewer_tests;

#[cfg(test)]
mod store_switch_tests;
