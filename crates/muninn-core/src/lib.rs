//! The vault model behind Muninn.
//!
//! A vault is a plain folder of Markdown files. [`Vault`] scans it, parses the
//! `[[wikilinks]]` in each note (skipping code spans and fenced blocks), and builds the
//! outgoing and backlink indexes the rest of the app reads.
//!
//! Whiteboards are `.excalidraw` files ([`Board`]). They live in the vault
//! but are not notes: [`Vault::boards`] lists them separately.
//!
//! Kanban notes ([`Kanban`]) are notes. A `kanban-plugin` frontmatter key
//! marks one; [`Vault::kanbans`] lists those notes without taking them out of
//! the link index.
//!
//! This crate has no UI or runtime dependencies, so it is cheap to test and reusable from
//! tools, benchmarks and future front ends.

mod board;
mod frontmatter;
mod history;
#[cfg(not(target_family = "wasm"))]
mod host_process;
mod html;
mod kanban;
mod note;
mod note_lock;
pub mod portable;
mod preview;
mod search;
mod state_home;
mod store;
mod tags;
mod vault;
mod wikilink;

#[cfg(any(test, feature = "test-support"))]
pub mod store_conformance;

#[cfg(any(test, feature = "test-support"))]
pub mod testing;

pub use board::{
    BOARD_EXTENSION, Board, BoardFile, Change, DEFAULT_BACKGROUND, DEFAULT_STROKE, Element,
    HISTORY_BYTES, HISTORY_LIMIT, History, IdSource, Ink, MUNINN_SOURCE, NOTE_LINK_PREFIX,
    SCENE_VERSION, Shape, ShapeKind, TEXT_FONT_FAMILY, TEXT_FONT_SIZE, TEXT_LINE_HEIGHT, TextBody,
    index_after, list_boards, note_link, note_link_target,
};
pub use frontmatter::{
    Frontmatter, FrontmatterEditError, FrontmatterValue, remove_property, set_property,
};
pub use history::{
    FolderMoveReport, HISTORY_KEY_PREFIX, HistoryLimits, HistoryStore, HistoryVersion,
};
pub use html::{
    HtmlOptions, HtmlTheme, render_note_html, render_vault_note_html,
    render_vault_note_html_with_options,
};
pub use kanban::{
    ARCHIVE_DATE_FORMAT, ARCHIVE_DATE_POSITION, ARCHIVE_DATE_SEPARATOR, ARCHIVE_WITH_DATE, Archive,
    ArchiveDatePosition, ArchiveSettings, Card, CardOrder, CardText, ChecklistItem, CivilDate,
    CivilTime, DATE_DISPLAY_FORMAT, DATE_FORMAT, DATE_TRIGGER, DEFAULT_LANE_WIDTH, DateKind,
    DateNameOverrides, DateSettings, DateToken, DateWords, HIDE_DATE_IN_TITLE, HIDE_TAGS_IN_TITLE,
    InsertDateSettings, KANBAN_AUTOSAVE, KANBAN_KEYS, Kanban, KanbanBoardSettings, KanbanBuiltin,
    KanbanChoice, KanbanDefaults, KanbanEffective, KanbanFile, KanbanKey, KanbanNumber,
    KanbanPlugin, KanbanScope, KanbanSection, KanbanSettingKind, KanbanSettingValue, KanbanView,
    LANE_WIDTH, LINK_DATE_TO_DAILY_NOTE, LINKED_PAGE_METADATA, Lane, MAX_ARCHIVE_CARDS,
    MAX_LANE_WIDTH, MIN_LANE_WIDTH, MetadataCache, MetadataEntry, MetadataField, MetadataRow,
    MetadataSettings, NEW_CARD_INSERTION, NEW_LINE_TRIGGER, NEW_NOTE_FOLDER, NEW_NOTE_TEMPLATE,
    NewCardInsertion, NewLineTrigger, SHOW_ARCHIVE_BUTTON, SHOW_CHECKBOXES, SHOW_FILTER_BUTTON,
    SHOW_MISSING_METADATA, SHOW_OPEN_MARKDOWN_BUTTON, SHOW_RELATIVE_DATE, SHOW_TAGS_AT_BOTTOM,
    TAG_COLORS, TIME_FORMAT, TIME_TRIGGER, TagColor, TagSettings, TagToken, card_checklist,
    card_metadata, first_linked_note, format_date, format_date_for_display, format_date_for_file,
    format_date_with_names, format_time, format_time_for_display, format_time_for_file,
    format_time_with_names, in_code_at, inline_fields, is_kanban, is_tag_char, is_tag_text,
    kanban_key, kanban_keys_in, metadata_field_indices, metadata_fields, metadata_rows,
    note_metadata, scan_card_text, scan_tags, tag_colors,
};
pub use note::Note;
pub use note_lock::{
    LOCK_MAGIC, LOCK_VERSION, LockError, SessionKey, is_locked, lock, note_id, rebind_envelope,
    unlock, unlock_session,
};
// Fuzz-harness seam; see the `fuzzing` feature in Cargo.toml.
#[cfg(not(target_family = "wasm"))]
pub use host_process::{
    ChildLibraryPath, apply_child_library_path, apply_host_library_path, child_library_path,
    child_library_path_from, child_library_path_report, host_url_command, host_url_process,
    open_host_url,
};
#[cfg(feature = "fuzzing")]
pub use note_lock::parse_for_fuzzing;
pub use preview::{Attachment, is_inline_image};
pub use search::{
    AttachmentHit, AttachmentLine, DerivedAttachment, MatchField, QuickOpenHit, SearchClause,
    SearchMatch, SearchQuery, SearchResult, SearchScope, SearchTerm, fuzzy_score,
};
pub use state_home::{MemoryStateHome, StateHome};
pub use store::{
    EntryKind, FsStore, MemoryStore, StoreCapabilities, StoreEntry, StoreMeta, VaultStore,
    atomic_copy, atomic_write,
};
pub use tags::{note_tags, tag_key, unclosed_tag};
pub use vault::{
    BrokenLink, NoteSource, ScanJob, TagEntry, TrashEntry, Vault, VaultFile, board_name, rel_path,
    slash_path,
};
pub use wikilink::{
    WikiLink, block_anchors, block_offset, heading_offset, headings, jump_offset, parse_links,
    unclosed_link,
};
