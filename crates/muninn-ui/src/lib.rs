//! Muninn's state and Rune views: sidebar, editor, Markdown reader, graph canvas and boards.
//!
//! The binary in `muninn-app` only wires these into `rune::run`; everything that can be
//! tested headlessly lives here.

pub mod accent;
/// The Android host's Drive-only sync surface (stage 6-7). Compiled only when
/// the host asks for it; desktop and web builds never install its hooks, so
/// the module is inert even when workspace feature unification enables it.
#[cfg(feature = "android-sync")]
pub mod android_sync;
#[cfg(feature = "native")]
mod autostart;
mod board_camera;
mod board_edit;
mod board_new;
mod board_note_link;
mod board_palette;
mod board_rename;
mod board_safety;
mod board_scene;
mod board_sync;
mod board_text;
mod board_tools;
mod board_view;
mod camera;
pub mod contrast;
mod doc_sync;
mod focus;
pub mod fonts;
mod global_shortcut;
mod graph_view;
#[cfg(feature = "native")]
mod history_home;
mod image_view;
#[cfg(feature = "native")]
mod import_document;
mod insert_date;
mod kanban_archive;
mod kanban_dates;
mod kanban_drag;
mod kanban_edit;
mod kanban_lanes;
mod kanban_links;
mod kanban_metadata;
mod kanban_search;
mod kanban_settings;
mod kanban_sync;
mod kanban_tags;
mod kanban_view;
mod kanban_views;
mod kanban_wrap;
mod keys;
mod lock_session;
mod mode;
#[cfg(feature = "ocr")]
mod ocr_index;
#[cfg(feature = "ocr")]
pub use ocr_index::{OCR_LOW_BATTERY, ocr_may_run, ocr_plan_jobs, set_ocr_power};
#[cfg(feature = "native")]
pub mod desktop_transfer;
mod omarchy;
mod overlay;
mod paste;
mod poll;
mod recovery;
#[cfg(feature = "native")]
pub mod self_update;
mod settings;
mod sidebar_drag;
mod state;
#[cfg(not(feature = "native"))]
pub mod state_home;
/// Run-request and error-copy helpers shared by the desktop sync session and
/// the Android host. Native `muninn-sync` supplies the scope types on both.
#[cfg(any(feature = "native", feature = "android-sync"))]
mod sync_session;
#[cfg(feature = "native")]
mod sync_ui;
pub mod system_text_scale;
#[cfg(test)]
mod test_support;
#[cfg(feature = "native")]
mod tray;
#[cfg(feature = "native")]
pub mod update;
pub mod vault_index;
pub mod vault_transfer;
mod view;
mod watch;
// The browser's GitHub sync surface (#240 slice 8b). Compiled for both hosts so
// its storage and event logic is native-tested; the desktop's Settings tab
// draws its own `sync_ui` instead and never calls into this module.
pub mod web_sync;

// Android folder vaults (#471): the host seam and the Settings actions. A
// desktop or web build compiles it but registers no host, so Settings never
// draws the section and no tree can be opened there.
pub mod saf_vaults;

pub use muninn_core::HistoryVersion;

#[cfg(feature = "native")]
pub use autostart::{
    AUTOSTART_NAME, AutostartPort, NativeAutostart, WINDOWS_RUN_KEY, autostart_dir,
    autostart_supported, desktop_entry, desktop_entry_path, remove_desktop_entry,
    windows_disable_args, windows_enable_args, write_desktop_entry,
};
pub use board_camera::{BoardCam, BoardView};
pub use board_edit::{BoardEdit, Gesture, NUDGE, NUDGE_BIG};
pub use board_note_link::BoardNoteLink;
pub use board_rename::{BoardPlace, BoardRename};
pub use board_scene::{BoardScene, SceneText};
pub use board_text::{BoardTextTarget, measure_text};
pub use board_tools::{BoardTool, Draft, tool_for_key};
pub use board_view::{
    BoardConflict, BoardCounts, BoardSession, BoardStatus, BoardSummary, OpenBoard,
};
pub use contrast::{TEXT, UI, at_least, board_stroke, meets, over, ratio as contrast_ratio};
pub use doc_sync::DocConflict;
pub use global_shortcut::{SHOW_SHORTCUT, ShortcutPhase, ShortcutPort, show_shortcut_label};
pub use graph_view::node_footprint;
pub use image_view::{
    ImageReject, MAX_IMAGE_BYTES, encoded_image_allowed, image_bytes, image_placeholder,
};
#[cfg(feature = "native")]
pub use import_document::DOCUMENT_EXTENSIONS;
pub use kanban_dates::{KanbanPicker, PickerInsert, PickerKind};
pub use kanban_edit::{CardSlot, KanbanHistory};
pub use kanban_lanes::{CardStep, LaneField, LaneSlot};
pub use kanban_search::{
    KanbanDateFilter, KanbanDatePreset, KanbanDateRange, KanbanFilter, KanbanFindState, KanbanMatch,
};
pub use kanban_view::ShownKanban;
pub use keys::{on_key, shortcut};
pub use lock_session::UnlockError;
pub use mode::{Mode, Scope};
pub use omarchy::resolve_kit;
pub use overlay::{Layer, PaletteAction, PaletteItem, PaletteState, SettingsTab};
pub use poll::poll;
pub use recovery::{RecoveryEntry, RecoverySlot};
pub use saf_vaults::{SafOpenError, SafPickOutcome, SafVaultHooks, SafVaultState};
pub use settings::{
    DEFAULT_AUTOSAVE_DELAY, Density, GraphEffectIntensity, GraphEffects, LanguageChoice,
    PropertiesVisibility, RECENT_VAULTS_MAX, ReduceMotion, SAF_GRANT_READ, SAF_GRANT_WRITE,
    SAF_VAULTS_MAX, SafVault, Settings, ThemeMode, config_home,
};
#[cfg(feature = "native")]
pub use state::file_action_command;
pub use state::{
    AppPrivateVault, AppPrivateVaults, BurnMark, BurnSpace, ConflictReason, ConflictState,
    ContextMenu, DeleteConfirm, DiskState, FileAction, FindState, FolderPrompt, FolderRename,
    FolderRenameConfirm, HistoryBrowser, HistoryEntry, IMPORT_EXTENSIONS, ImportReport,
    LinkComplete, LockPrompt, LockPromptKind, MenuTarget, MoveConfirm, NamePrompt, RenameConfirm,
    RenamePrompt, State, TagComplete, TrashUndo,
};
#[cfg(feature = "native")]
pub use tray::{
    TRAY_NEW_NOTE, TRAY_QUIT, TRAY_SHOW, TRAY_SYNC_NOW, TRAY_SYNC_STATUS, TrayAction, TrayFactory,
    TrayPort, tray_action, tray_icon, tray_menu, tray_spec, tray_status_label, tray_supported,
};
#[cfg(feature = "native")]
pub use update::{AvailableUpdate, CheckOutcome, InstallMethod, InstallProbe, ReleasesClient};
pub use view::{display_path, view};

/// The XDG state root the desktop binary uses before it builds a [`State`].
/// The self-update launch marker lives below `app_state_home()/muninn`.
#[cfg(feature = "native")]
#[must_use]
pub fn app_state_home() -> std::path::PathBuf {
    crate::recovery::state_home()
}

/// Effect-slot marks the graph view mints and the `muninn-app` compositor paints.
///
/// Each is the high 16 bits of an `El::effect` mark; the low half carries the
/// node id or the slot's rank as the effect's seed.
pub mod fx_marks {
    pub use crate::graph_view::{FX_BURN, FX_EDGE_COLD, FX_EDGE_HOT, FX_NODE_NEAR, FX_NODE_SEL};
}
