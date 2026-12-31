//! Overlay state machine: the command palette, Settings page and Help page,
//! plus the one dismissal stack every overlay shares.
//!
//! `Layer` names the order Escape dismisses them in; `State::topmost_layer`
//! reports the topmost open layer and `State::dismiss_layer` closes it. The
//! fields behind each variant stay on [`crate::State`](crate::State) so its
//! invariants (focus, persistence) do not scatter across files; only the
//! layer's *types* and the *push*/peel behaviour live here.

use crate::settings::{AUTOSAVE_MAX_DELAY, AUTOSAVE_MIN_DELAY};
use crate::{Mode, State};
use muninn_i18n::{Key as TextKey, t};

/// One dismissible layer of the UI, in Escape-dismissal order. See
/// [`State::topmost_layer`] / [`State::dismiss_layer`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layer {
    Palette,
    /// The Trash browser modal. Above Help and the note pages it can open
    /// over, below the palette and the Empty trash confirmation.
    Trash,
    /// The Version history browser modal. Above Help and the note pages it
    /// can open over, below the palette and Trash in Escape order.
    History,
    /// Appearance's language listbox. Above the Settings page it belongs to,
    /// so Escape dismisses the dropdown first and leaves the page open.
    SettingsLanguageSelect,
    Settings,
    Help,
    /// #439: the read-only Vault index page. A page like Help: below Help and
    /// Settings in the stack, above every prompt and menu over the note.
    VaultIndex,
    /// The Properties editor modal for the open note. Above the note surface
    /// and menus, below the palette/Help/Settings pages.
    PropertiesEdit,
    Complete,
    Find,
    KanbanFind,
    KanbanFilter,
    KanbanSettings,
    BrokenPanel,
    RenameConfirm,
    MoveConfirm,
    FolderRenameConfirm,
    /// Slice 16: the Kanban page's conflict bar, above a menu: while the
    /// file changed under unsaved edits, its three choices outrank the page.
    KanbanConflict,
    Menu,
    /// #134: the lock/unlock password prompt. Above a menu (it is opened from
    /// one) and below Settings/Help, which replace the page it sits over.
    NoteLock,
    /// Issue #188: the Board page's header picker, a modal list.
    BoardPicker,
    KanbanPicker,
    /// The Kanban page's archive page, above the lanes it replaces.
    ArchivePage,
    NewNote,
    RenameNote,
    NewFolder,
    RenameFolder,
    DeleteConfirm,
    MovePicker,
    /// Phone-only: the note's links bottom sheet.
    LinksSheet,
    /// Phone-only: the notes drawer. Below every real modal, so Escape closes
    /// a page or prompt first and the drawer only when nothing else is open.
    PhoneDrawer,
}

/// The Settings page's tabs, in tab-bar order.
///
/// The selected tab is ephemeral: it lives on [`State::settings_tab`], is not
/// written to `settings.json`, and resets to [`SettingsTab::Vaults`] each
/// time Settings opens.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SettingsTab {
    /// Open, create and switch vaults.
    #[default]
    Vaults,
    /// Autosave delay and the default note template.
    Editor,
    /// Theme.
    Appearance,
    /// Graph motion (and, with the graph-effects work, the effects picker).
    Graph,
    /// Vault sync: the provider binding, its credential and the manual
    /// Sync Now run.
    Sync,
    /// Kanban slice 14: app-wide kanban defaults (`kanban_defaults`).
    Kanban,
}

impl SettingsTab {
    pub const ALL: [SettingsTab; 6] = [
        SettingsTab::Vaults,
        SettingsTab::Editor,
        SettingsTab::Appearance,
        SettingsTab::Graph,
        SettingsTab::Sync,
        SettingsTab::Kanban,
    ];

    /// The tab's label, from the catalog (#155).
    pub fn label(self) -> &'static str {
        t(match self {
            SettingsTab::Vaults => TextKey::SettingsTabVaults,
            SettingsTab::Editor => TextKey::SettingsTabEditor,
            SettingsTab::Appearance => TextKey::SettingsTabAppearance,
            SettingsTab::Graph => TextKey::SettingsTabGraph,
            SettingsTab::Sync => TextKey::SettingsTabSync,
            SettingsTab::Kanban => TextKey::SettingsTabKanban,
        })
    }

    /// Position in [`SettingsTab::ALL`], for the tab bar's selected segment.
    pub fn index(self) -> usize {
        Self::ALL.iter().position(|tab| *tab == self).unwrap_or(0)
    }
}

/// The command palette's own state. The input text lives on
/// [`State::palette_field`] so the text field's `on_edit` callback can always
/// hand Rune a valid field, even in the frame after Escape unmounts the card.
/// `selected` indexes [`State::palette_items`]; `query` is the snapshot the
/// highlight belongs to, so typing resets it to the first row.
#[derive(Clone, Debug)]
pub struct PaletteState {
    /// Highlighted row, an index into the current item list.
    pub selected: usize,
    /// Query the highlight belongs to; a change resets it to row zero.
    pub(crate) query: String,
    /// Ask `poll` to scroll the highlighted row into view next frame.
    pub reveal: bool,
}

/// v0.5: one action the command palette can run.
///
/// Actions are a fixed list: the palette searches them with the same input as
/// notes, but they never move with the vault. Every action is a thin call into
/// an existing state method so the palette stays a view over the app, not a
/// second command layer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PaletteAction {
    OpenLocalGraph,
    SwitchVault,
    /// Opens the Settings page (v0.5).
    OpenSettings,
    /// #439: opens the read-only Vault index page listing every file with its
    /// folder path. It is a page, not a sixth mode, so the phone bottom bar
    /// keeps its five destinations.
    OpenVaultIndex,
    NewNote,
    TogglePreview,
    ToggleGraph,
    /// Enter Board, or go back to the last note mode. Its hint is ⌘4, which
    /// enters Board.
    ToggleBoard,
    /// Enter Kanban, or go back to the last note mode. Its hint is ⌘5.
    ToggleKanban,
    /// #112: hide the note page's chrome and centre the caret's line, or bring
    /// the chrome back. Its hint is ⇧⌘F.
    ToggleFocusMode,
    /// Write `Untitled Kanban.md` and open it on the Kanban page.
    NewKanban,
    /// #240 slice 6e: download the browser vault as a zip archive. Offered only
    /// while a browser host registered the export hook, so it is not in
    /// [`PaletteAction::ALL`].
    ExportVault,
    /// #240 slice 6e: import a zip archive (or one Markdown file) into the
    /// browser vault. Offered only while a browser host registered the import
    /// hook, so it is not in [`PaletteAction::ALL`].
    ImportVault,
    /// #189: open Rune's file dialog and convert the chosen document into a
    /// new note in the current folder. Its hint is ⌘I.
    /// native: document import.
    #[cfg(feature = "native")]
    ImportDocument,
    /// Write the New Kanban layout into the selected note. Offered only
    /// while that note is empty, so it is not in [`PaletteAction::ALL`].
    ConvertToKanban,
    /// #134: seal the selected plain note under a password. Note-specific like
    /// [`PaletteAction::ConvertToKanban`], so it is not in
    /// [`PaletteAction::ALL`].
    LockNote,
    /// #134: open the selected locked note with its password. Offered only
    /// over a locked note, so it is not in [`PaletteAction::ALL`].
    UnlockNote,
    /// #433: write today's date at the caret. Note-specific like
    /// [`PaletteAction::ConvertToKanban`], so it is not in
    /// [`PaletteAction::ALL`].
    InsertDate,
    /// #433: write the current time at the caret. Note-specific, so it is not
    /// in [`PaletteAction::ALL`].
    InsertTime,
    /// Open the flat Properties editor for the selected readable note. Offered
    /// only in Write/Read for an unlocked note, and filtered out otherwise.
    EditProperties,
    /// Open (creating when needed) today's `YYYY-MM-DD.md` daily note.
    OpenDailyNote,
    /// Open the file-template picker for the configured templates folder.
    NewFromTemplate,
    /// Pin or unpin the selected note. Listed in `ALL` but filtered out when no
    /// note is selected.
    TogglePin,
    /// Show or hide the notes sidebar.
    ToggleSidebar,
    /// Open the in-window help and shortcut overlay.
    OpenHelp,
    /// Open Settings directly on the Vaults tab.
    OpenSettingsVaults,
    /// Open Settings directly on the Editor tab.
    OpenSettingsEditor,
    /// Open Settings directly on the Appearance tab.
    OpenSettingsAppearance,
    /// Copy the open readable note's Markdown to the clipboard. Filtered out
    /// when there is no readable, unlocked note.
    CopyNoteAsMarkdown,
    /// Open the Trash browser modal.
    OpenTrash,
    /// Open the selected note's local version history modal.
    OpenHistory,
    /// Retry removing plaintext history after a lock-time cleanup failed.
    /// Offered only while cleanup is pending, so it is not in `ALL`.
    RetryHistoryCleanup,
    /// Export the selected readable note as raw Markdown. Filtered to note
    /// modes with a readable note; locked-closed notes are refused.
    ExportNoteMarkdown,
    /// Export the selected readable note as a self-contained offline HTML
    /// document. Filtered to note modes with a readable note.
    ExportNoteHtml,
}

impl PaletteAction {
    /// Every action always offered, in the order shown before a query is
    /// typed. [`PaletteAction::ConvertToKanban`] follows them when offered.
    #[cfg(feature = "native")]
    pub const ALL: [PaletteAction; 24] = [
        PaletteAction::OpenLocalGraph,
        PaletteAction::SwitchVault,
        PaletteAction::OpenSettings,
        PaletteAction::OpenSettingsVaults,
        PaletteAction::OpenSettingsEditor,
        PaletteAction::OpenSettingsAppearance,
        PaletteAction::OpenVaultIndex,
        PaletteAction::OpenTrash,
        PaletteAction::OpenHistory,
        PaletteAction::NewNote,
        PaletteAction::OpenDailyNote,
        PaletteAction::NewFromTemplate,
        PaletteAction::ImportDocument,
        PaletteAction::TogglePreview,
        PaletteAction::ToggleGraph,
        PaletteAction::ToggleBoard,
        PaletteAction::ToggleKanban,
        PaletteAction::ToggleFocusMode,
        PaletteAction::TogglePin,
        PaletteAction::ToggleSidebar,
        PaletteAction::OpenHelp,
        PaletteAction::CopyNoteAsMarkdown,
        PaletteAction::NewKanban,
        PaletteAction::EditProperties,
    ];

    /// The same list without native document import or a folder to switch to.
    #[cfg(not(feature = "native"))]
    pub const ALL: [PaletteAction; 22] = [
        PaletteAction::OpenLocalGraph,
        PaletteAction::OpenSettings,
        PaletteAction::OpenSettingsVaults,
        PaletteAction::OpenSettingsEditor,
        PaletteAction::OpenSettingsAppearance,
        PaletteAction::OpenVaultIndex,
        PaletteAction::OpenTrash,
        PaletteAction::OpenHistory,
        PaletteAction::NewNote,
        PaletteAction::OpenDailyNote,
        PaletteAction::NewFromTemplate,
        PaletteAction::TogglePreview,
        PaletteAction::ToggleGraph,
        PaletteAction::ToggleBoard,
        PaletteAction::ToggleKanban,
        PaletteAction::ToggleFocusMode,
        PaletteAction::TogglePin,
        PaletteAction::ToggleSidebar,
        PaletteAction::OpenHelp,
        PaletteAction::CopyNoteAsMarkdown,
        PaletteAction::NewKanban,
        PaletteAction::EditProperties,
    ];

    /// The row's main label.
    #[must_use]
    pub fn label(self) -> &'static str {
        t(match self {
            PaletteAction::OpenLocalGraph => TextKey::PaletteActionOpenLocalGraph,
            PaletteAction::SwitchVault => TextKey::PaletteActionSwitchVault,
            PaletteAction::OpenSettings => TextKey::PaletteActionOpenSettings,
            PaletteAction::OpenVaultIndex => TextKey::VaultIndexOpen,
            PaletteAction::NewNote => TextKey::PaletteActionNewNote,
            #[cfg(feature = "native")]
            PaletteAction::ImportDocument => TextKey::PaletteActionImportDocument,
            PaletteAction::TogglePreview => TextKey::PaletteActionTogglePreview,
            PaletteAction::ToggleGraph => TextKey::PaletteActionToggleGraph,
            PaletteAction::ToggleBoard => TextKey::PaletteActionToggleBoard,
            PaletteAction::ToggleKanban => TextKey::PaletteActionToggleKanban,
            PaletteAction::ToggleFocusMode => TextKey::PaletteActionToggleFocusMode,
            PaletteAction::NewKanban => TextKey::PaletteActionNewKanban,
            PaletteAction::ExportVault => TextKey::PaletteActionExportVault,
            PaletteAction::ImportVault => TextKey::PaletteActionImportVault,
            PaletteAction::ConvertToKanban => TextKey::PaletteActionConvertToKanban,
            PaletteAction::LockNote => TextKey::PaletteActionLockNote,
            PaletteAction::UnlockNote => TextKey::PaletteActionUnlockNote,
            PaletteAction::InsertDate => TextKey::PaletteActionInsertDate,
            PaletteAction::InsertTime => TextKey::PaletteActionInsertTime,
            PaletteAction::OpenDailyNote => TextKey::PaletteActionOpenDailyNote,
            PaletteAction::NewFromTemplate => TextKey::PaletteActionNewFromTemplate,
            PaletteAction::TogglePin => TextKey::PaletteActionTogglePin,
            PaletteAction::ToggleSidebar => TextKey::PaletteActionToggleSidebar,
            PaletteAction::OpenHelp => TextKey::PaletteActionOpenHelp,
            PaletteAction::OpenSettingsVaults => TextKey::PaletteActionOpenSettingsVaults,
            PaletteAction::OpenSettingsEditor => TextKey::PaletteActionOpenSettingsEditor,
            PaletteAction::OpenSettingsAppearance => TextKey::PaletteActionOpenSettingsAppearance,
            PaletteAction::CopyNoteAsMarkdown => TextKey::PaletteActionCopyNoteAsMarkdown,
            PaletteAction::OpenTrash => TextKey::PaletteActionOpenTrash,
            PaletteAction::OpenHistory => TextKey::PaletteActionOpenHistory,
            PaletteAction::RetryHistoryCleanup => TextKey::PaletteActionRetryHistoryCleanup,
            PaletteAction::ExportNoteMarkdown => TextKey::PaletteActionExportNoteMarkdown,
            PaletteAction::ExportNoteHtml => TextKey::PaletteActionExportNoteHtml,
            PaletteAction::EditProperties => TextKey::PaletteActionEditProperties,
        })
    }

    /// The shortcut or affordance the action mirrors, drawn on the right.
    ///
    /// The catalog holds the copy; keycap chords (`⌘N`, `⌘4`, …) stay literals
    /// because they are keyboard geometry, not words (#155).
    #[must_use]
    pub fn hint(self) -> &'static str {
        match self {
            PaletteAction::OpenLocalGraph => t(TextKey::PaletteHintGraphLocal),
            PaletteAction::SwitchVault => t(TextKey::PaletteHintVaults),
            PaletteAction::OpenSettings => t(TextKey::PaletteHintHelp),
            PaletteAction::OpenVaultIndex => t(TextKey::VaultIndexHint),
            PaletteAction::NewNote => crate::keys::chord_label("⌘N", "Ctrl+N"),
            #[cfg(feature = "native")]
            PaletteAction::ImportDocument => crate::import_document::IMPORT_CHORD,
            PaletteAction::TogglePreview => crate::keys::chord_label("⌘E", "Ctrl+E"),
            PaletteAction::ToggleGraph => crate::keys::chord_label("⌘G", "Ctrl+G"),
            PaletteAction::ToggleBoard => crate::keys::chord_label("⌘4", "Ctrl+4"),
            PaletteAction::ToggleKanban => crate::keys::chord_label("⌘5", "Ctrl+5"),
            PaletteAction::ToggleFocusMode => crate::focus::FOCUS_CHORD,
            PaletteAction::NewKanban | PaletteAction::ConvertToKanban => {
                t(TextKey::PaletteHintKanban)
            }
            // #240 slice 6e: a vault archive is a vault operation; the hint
            // names the surface, not a keycap.
            PaletteAction::ExportVault | PaletteAction::ImportVault => {
                t(TextKey::PaletteHintVaults)
            }
            // #134: the lock actions have no chord; their prompt asks for a
            // password, so the field's label is the affordance shown.
            PaletteAction::LockNote | PaletteAction::UnlockNote => t(TextKey::LockPassword),
            PaletteAction::InsertDate => crate::insert_date::INSERT_DATE_CHORD,
            PaletteAction::InsertTime => crate::insert_date::INSERT_TIME_CHORD,
            PaletteAction::OpenDailyNote => t(TextKey::PaletteHintDaily),
            PaletteAction::NewFromTemplate => t(TextKey::PaletteHintTemplates),
            PaletteAction::TogglePin => t(TextKey::PaletteHintPin),
            PaletteAction::ToggleSidebar => t(TextKey::PaletteHintSidebar),
            PaletteAction::OpenHelp => t(TextKey::PaletteHintHelp),
            PaletteAction::OpenSettingsVaults => t(TextKey::PaletteHintVaults),
            PaletteAction::OpenSettingsEditor => t(TextKey::PaletteHintEditor),
            PaletteAction::OpenSettingsAppearance => t(TextKey::PaletteHintAppearance),
            PaletteAction::CopyNoteAsMarkdown => t(TextKey::PaletteHintCopy),
            PaletteAction::OpenTrash => t(TextKey::TrashTitle),
            PaletteAction::OpenHistory => t(TextKey::PaletteHintHistory),
            PaletteAction::RetryHistoryCleanup => t(TextKey::HistoryTitle),
            PaletteAction::ExportNoteMarkdown => t(TextKey::PaletteHintExportMarkdown),
            PaletteAction::ExportNoteHtml => t(TextKey::PaletteHintExportHtml),
            PaletteAction::EditProperties => t(TextKey::PaletteHintEditProperties),
        }
    }

    /// Extra words that should find the action even when they are not in its
    /// label (`preferences`, `create`, `editor`, …).
    ///
    /// The synonyms are catalog data, not just the label: a translated UI has
    /// to find its own actions in its own words (#155).
    fn keywords(self) -> &'static str {
        t(match self {
            PaletteAction::OpenLocalGraph => TextKey::PaletteKeywordsOpenLocalGraph,
            PaletteAction::SwitchVault => TextKey::PaletteKeywordsSwitchVault,
            PaletteAction::OpenSettings => TextKey::PaletteKeywordsOpenSettings,
            PaletteAction::OpenVaultIndex => TextKey::VaultIndexKeywords,
            PaletteAction::NewNote => TextKey::PaletteKeywordsNewNote,
            #[cfg(feature = "native")]
            PaletteAction::ImportDocument => TextKey::PaletteKeywordsImportDocument,
            PaletteAction::TogglePreview => TextKey::PaletteKeywordsTogglePreview,
            PaletteAction::ToggleGraph => TextKey::PaletteKeywordsToggleGraph,
            PaletteAction::ToggleBoard => TextKey::PaletteKeywordsToggleBoard,
            PaletteAction::ToggleKanban => TextKey::PaletteKeywordsToggleKanban,
            PaletteAction::ToggleFocusMode => TextKey::PaletteKeywordsToggleFocusMode,
            PaletteAction::NewKanban => TextKey::PaletteKeywordsNewKanban,
            PaletteAction::ExportVault => TextKey::PaletteKeywordsExportVault,
            PaletteAction::ImportVault => TextKey::PaletteKeywordsImportVault,
            PaletteAction::ConvertToKanban => TextKey::PaletteKeywordsConvertToKanban,
            PaletteAction::LockNote => TextKey::PaletteKeywordsLockNote,
            PaletteAction::UnlockNote => TextKey::PaletteKeywordsUnlockNote,
            PaletteAction::InsertDate => TextKey::PaletteKeywordsInsertDate,
            PaletteAction::InsertTime => TextKey::PaletteKeywordsInsertTime,
            PaletteAction::OpenDailyNote => TextKey::PaletteKeywordsOpenDailyNote,
            PaletteAction::NewFromTemplate => TextKey::PaletteKeywordsNewFromTemplate,
            PaletteAction::TogglePin => TextKey::PaletteKeywordsTogglePin,
            PaletteAction::ToggleSidebar => TextKey::PaletteKeywordsToggleSidebar,
            PaletteAction::OpenHelp => TextKey::PaletteKeywordsOpenHelp,
            PaletteAction::OpenSettingsVaults => TextKey::PaletteKeywordsOpenSettingsVaults,
            PaletteAction::OpenSettingsEditor => TextKey::PaletteKeywordsOpenSettingsEditor,
            PaletteAction::OpenSettingsAppearance => TextKey::PaletteKeywordsOpenSettingsAppearance,
            PaletteAction::CopyNoteAsMarkdown => TextKey::PaletteKeywordsCopyNoteAsMarkdown,
            PaletteAction::OpenTrash => TextKey::PaletteKeywordsOpenTrash,
            PaletteAction::OpenHistory => TextKey::PaletteKeywordsHistory,
            PaletteAction::RetryHistoryCleanup => TextKey::PaletteKeywordsRetryHistoryCleanup,
            PaletteAction::ExportNoteMarkdown => TextKey::PaletteKeywordsExportNoteMarkdown,
            PaletteAction::ExportNoteHtml => TextKey::PaletteKeywordsExportNoteHtml,
            PaletteAction::EditProperties => TextKey::PaletteKeywordsEditProperties,
        })
    }

    pub(crate) fn matches(self, query: &str) -> bool {
        self.label().to_lowercase().contains(query)
            || self.hint().to_lowercase().contains(query)
            || self.keywords().contains(query)
    }
}

/// One row in the command palette. Notes keep their vault id; the view looks
/// up the title, folder and link counts from the live vault.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PaletteItem {
    /// A note already opened this session, shown while the input is empty.
    Recent(usize),
    /// A note matching the typed query (title-first, via `Vault::search`).
    Note(usize),
    Action(PaletteAction),
    /// A kanban note by name; it opens on the Kanban page.
    Kanban(usize),
    /// An image whose recognized text matched the query. The index is into
    /// the current image-hit list for that query.
    Image(usize),
    /// A file template from the configured templates folder, by vault-relative
    /// path. Shown only while the template picker is active.
    Template(String),
}

impl PaletteItem {
    /// The group header this item belongs under.
    #[must_use]
    pub fn section(&self) -> &'static str {
        t(match self {
            PaletteItem::Recent(_) => TextKey::PaletteSectionRecent,
            PaletteItem::Note(_) => TextKey::PaletteSectionNotes,
            PaletteItem::Action(_) => TextKey::PaletteSectionActions,
            PaletteItem::Kanban(_) => TextKey::PaletteSectionKanbans,
            PaletteItem::Image(_) => TextKey::SearchFoundInImages,
            PaletteItem::Template(_) => TextKey::PaletteSectionTemplates,
        })
    }
}

impl State {
    /// Whether a text field owns the keyboard right now.
    ///
    /// F2/Delete (and bare `?`) are suppressed while this is true so Delete
    /// edits text instead of prompting, and a literal question mark stays one
    /// inside the editor. One name for what `keys.rs` used to enumerate
    /// inline in a thirteen-condition chain.
    #[must_use]
    pub fn is_typing(&self) -> bool {
        self.editor.focused
            || self.search.focused
            || self.palette.is_some()
            || self.find.is_some()
            || self.complete.is_some()
            || self.tag_complete.is_some()
            || self.broken_panel
            || self.rename_confirm.is_some()
            || self.move_confirm.is_some()
            || self.folder_rename_confirm.is_some()
            || self.new_note_prompt.is_some()
            || self.rename_prompt.is_some()
            // #134: the password prompt is modal, so it owns the keyboard even
            // if a click blurred both secure fields: nothing behind it may run
            // a shell chord.
            || self.lock_prompt.is_some()
            || self.properties_edit.is_some()
            || self.new_folder_prompt.is_some()
            || self.rename_folder_prompt.is_some()
            || self.board_rename.is_some()
            || self.board_note_link.is_some()
            || self.board_text.is_some()
            // A card editor or lane field left open (its text refused) waits
            // on the Kanban page; it doesn't hold the keyboard elsewhere, nor
            // once a click elsewhere on the page took its focus. Board Find
            // holds it only while its field has focus: a click on the board
            // leaves the bar open but gives the arrows back.
            || (self.mode == crate::Mode::Kanban
                && (self
                    .kanban_find
                    .as_ref()
                    .is_some_and(|find| find.field.focused)
                    || self.kanban_filter_field_focused()
                    || (self.kanban_card.is_some() && self.kanban_card_field.focused)
                    || (self.kanban_lane_edit.is_some() && self.kanban_lane_field.focused)
                    || self.kanban_hour_field.focused
                    || self.kanban_minute_field.focused
                    // Slice 14: the Board settings panel's text fields own
                    // typing (and undo) while they are focused.
                    || self.kanban_settings_open
                        && (self
                            .kanban_board_text
                            .values()
                            .any(|field| field.focused)
                            || self.kanban_board_new_metadata.focused)))
    }

    /// DES-01: help overlay.
    pub fn open_help(&mut self) {
        // #372: the Help button lives in the sidebar, which is a drawer on a
        // phone. Help is a page behind it, so the phone surfaces go with it.
        self.close_phone_surfaces_for_navigation();
        self.close_trash();
        self.close_history();
        self.close_vault_index();
        crate::view::close_trash_confirm();
        self.help = true;
        self.dismiss_palette();
        self.menu = None;
        self.vault_field.focused = false;
        // The overlay owns the keyboard while it is up; typing must not edit the
        // hidden note underneath it.
        self.blur_text();
    }

    pub fn close_help(&mut self) {
        crate::view::close_trash_confirm();
        self.help = false;
    }

    pub fn toggle_help(&mut self) {
        if self.help {
            self.close_help();
        } else {
            self.open_help();
        }
    }

    /// v0.5: open the in-window Settings page.
    ///
    /// Settings replaces the main column while the sidebar stays, the same
    /// page pattern as Help and the Kanban Board settings panel. It records
    /// which text field was typing before taking the keyboard and gives it
    /// back on [`Self::close_settings`].
    pub fn open_settings(&mut self) {
        // #372: the gear lives in the sidebar, which is a drawer on a phone.
        // Dismiss the phone surfaces even when Settings is already up: the gear
        // can be pressed again with the drawer or Links sheet open over the
        // page.
        self.close_phone_surfaces_for_navigation();
        self.close_trash();
        self.close_history();
        self.close_vault_index();
        if self.settings_open {
            return;
        }
        self.settings_return_editor = self.editor.focused;
        self.settings_return_search = self.search.focused;
        self.settings_open = true;
        // #112: Settings is a page of its own; the note page's Focus mode does
        // not keep the sidebar hidden behind it.
        self.leave_focus_mode();
        // Slice 14: the app-wide Kanban tab and the page's Board settings
        // panel are one surface at a time, so the panel (and its text fields)
        // cannot be replaced while holding another board's values.
        self.close_kanban_settings();
        self.settings_tab = SettingsTab::default();
        // #471: Android can drop a folder grant while Muninn is closed. The
        // Vaults tab re-reads the live grants once, rather than on every frame,
        // so a lost grant reads as Reconnect.
        self.refresh_saf_grants();
        // Settings is the top layer; a help page or sidebar menu cannot stay
        // live underneath it.
        self.help = false;
        self.menu = None;
        self.vault_field.focused = false;
        self.set_text_focus(false, false);
    }

    /// Open Settings on a specific tab, switching an already-open page too.
    pub fn open_settings_tab(&mut self, tab: SettingsTab) {
        self.open_settings();
        if self.settings_tab != tab {
            self.set_settings_tab(tab);
        }
    }

    /// Open Settings on the Vaults tab. Unlike [`Self::open_settings`], an
    /// already-open Settings page on another tab switches to Vaults, so the
    /// chrome's active-vault control always lands on the vault chooser.
    pub fn open_settings_vaults(&mut self) {
        self.open_settings_tab(SettingsTab::Vaults);
    }

    /// Close the Settings page and return typing to the field that opened it.
    /// The vault-path field never keeps focus while hidden.
    pub fn close_settings(&mut self) {
        if !self.settings_open {
            return;
        }
        self.settings_open = false;
        // A listbox belongs to the page: never reopen it when the page is
        // opened again.
        self.close_language_select();
        self.vault_field.focused = false;
        // native: hide a revealed sync key and drop field focus.
        #[cfg(feature = "native")]
        self.sync_ui.blur();
        // Slice 14: a Kanban text default is written once typing rests; do it
        // now rather than leave it for the next idle frame.
        if self.settings_due.take().is_some() {
            self.save_settings();
        }
        if self.settings_return_search {
            self.focus_search();
        } else if self.settings_return_editor {
            self.focus_editor();
        }
        self.settings_return_editor = false;
        self.settings_return_search = false;
    }

    pub fn toggle_settings(&mut self) {
        if self.settings_open {
            self.close_settings();
        } else {
            self.open_settings();
        }
    }

    /// Switch the Settings page to `tab`. The vault-path field never keeps
    /// focus once its tab is hidden.
    pub fn set_settings_tab(&mut self, tab: SettingsTab) {
        if self.settings_tab != tab {
            self.close_language_select();
            self.vault_field.focused = false;
            // native: same rule for the Sync tab: no hidden field keeps focus,
            // and a revealed host key is hidden again.
            #[cfg(feature = "native")]
            if self.settings_tab == SettingsTab::Sync {
                self.sync_ui.blur();
            }
        }
        self.settings_tab = tab;
        if tab == SettingsTab::Kanban {
            self.refresh_kanban_setting_text();
        }
        if tab == SettingsTab::Vaults {
            self.refresh_saf_grants();
        }
    }

    /// Persist a new autosave idle window, clamped to the documented range.
    /// The segmented theme choices and the stepper both write immediately.
    pub fn set_autosave_delay(&mut self, seconds: f64) {
        if !seconds.is_finite() {
            return;
        }
        self.settings.autosave_delay = seconds.clamp(AUTOSAVE_MIN_DELAY, AUTOSAVE_MAX_DELAY);
        self.save_settings();
    }

    /// Nudge the autosave delay by `delta` seconds, rounded to the stepper's
    /// 0.05 s grid so repeated clicks do not accumulate float noise.
    pub fn nudge_autosave_delay(&mut self, delta: f64) {
        let next = (self.autosave_delay() + delta) * 20.0;
        self.set_autosave_delay(next.round() / 20.0);
    }

    /// Cmd/Ctrl+Shift+P: open the palette, or close it when it is already up.
    pub fn toggle_palette(&mut self) {
        if self.palette.is_some() {
            self.close_palette();
        } else {
            self.open_palette();
        }
    }

    /// Open the palette from touch chrome (the topbar button or Focus-mode
    /// chip). A pointer press blurs the editor before the button's `on_press`
    /// runs, so [`Self::open_palette`] would remember `(false, false)`; instead
    /// remember whether the page underneath is Write over a readable note, so
    /// closing the palette returns the keyboard there.
    pub(crate) fn open_palette_from_chrome(&mut self) {
        self.open_palette();
        let editor = self.mode == Mode::Editor
            && !self.broken_panel
            && self
                .selected
                .and_then(|id| self.vault.notes.get(id))
                .is_some_and(|note| note.readable_source().is_some());
        self.palette_focus = (editor, false);
    }

    /// Show the palette over whatever is open. The field owns typing until the
    /// palette closes; the focus that was active is remembered for Escape.
    pub fn open_palette(&mut self) {
        self.close_trash();
        self.close_history();
        self.cancel_properties_edit();
        self.palette_focus = (self.editor.focused, self.search.focused);
        // The palette is a modal layer: nothing else may keep the keyboard or
        // sit above it.
        self.help = false;
        self.menu = None;
        self.vault_field.focused = false;
        self.complete = None;
        self.complete_dismissed = None;
        self.tag_complete = None;
        self.tag_complete_dismissed = None;
        if let Some(find) = self.find.as_mut() {
            find.field.focused = false;
        }
        self.palette_field.replace_text("");
        self.palette_field.focused = true;
        self.template_picker = false;
        self.set_text_focus(false, false);
        self.palette = Some(PaletteState {
            selected: 0,
            query: String::new(),
            reveal: false,
        });
    }

    /// Escape: drop the palette and hand the keyboard back to the field that
    /// had it (the editor or search box). Opening a prompt first clears both
    /// flags, so a prompt that replaces the palette keeps its own focus.
    pub fn close_palette(&mut self) {
        if self.palette.take().is_none() {
            self.template_picker = false;
            return;
        }
        self.template_picker = false;
        self.palette_field.focused = false;
        let (editor, search) = self.palette_focus;
        self.set_text_focus(editor, search);
    }

    /// Drop the palette without restoring focus, for a layer that is taking the
    /// keyboard instead (Help, an inline prompt, or a focus command).
    pub(crate) fn dismiss_palette(&mut self) {
        self.palette = None;
        self.template_picker = false;
        self.palette_field.focused = false;
    }

    /// The topmost open [`Layer`], or `None` when nothing is dismissed by
    /// Escape. This is the single ordering `keys.rs` follows; it mirrors the
    /// stacking the view draws (modals above pages, pages above inline
    /// prompts) so Escape always peels exactly one layer.
    #[must_use]
    pub fn topmost_layer(&self) -> Option<Layer> {
        if self.palette.is_some() {
            return Some(Layer::Palette);
        }
        if self.trash_open {
            return Some(Layer::Trash);
        }
        if self.history_browser.is_some() {
            return Some(Layer::History);
        }
        if self.language_select_open
            && self.settings_open
            && self.settings_tab == SettingsTab::Appearance
        {
            return Some(Layer::SettingsLanguageSelect);
        }
        if self.settings_open {
            return Some(Layer::Settings);
        }
        if self.help {
            return Some(Layer::Help);
        }
        if self.vault_index_open {
            return Some(Layer::VaultIndex);
        }
        if self.properties_edit.is_some() {
            return Some(Layer::PropertiesEdit);
        }
        // #134: the password prompt outranks the menu it was opened from, and
        // the page it covers; Settings and Help replace that page entirely.
        if self.lock_prompt.is_some() {
            return Some(Layer::NoteLock);
        }
        if self.complete.is_some() {
            return Some(Layer::Complete);
        }
        if self.find.is_some() {
            return Some(Layer::Find);
        }
        if self.kanban_find.is_some() {
            return Some(Layer::KanbanFind);
        }
        if self.kanban_filter.open {
            return Some(Layer::KanbanFilter);
        }
        if self.kanban_settings_open {
            return Some(Layer::KanbanSettings);
        }
        if self.broken_panel {
            return Some(Layer::BrokenPanel);
        }
        if self.rename_confirm.is_some() {
            return Some(Layer::RenameConfirm);
        }
        if self.move_confirm.is_some() {
            return Some(Layer::MoveConfirm);
        }
        if self.folder_rename_confirm.is_some() {
            return Some(Layer::FolderRenameConfirm);
        }
        // Slice 16: an unresolved conflict (one the page says outranks its
        // ordinary status) is dismissed before an open menu, and the page is
        // not left while it shows.
        if self.mode == crate::Mode::Kanban
            && self
                .kanban
                .as_ref()
                .is_some_and(|shown| shown.conflict.is_some() && !shown.conflict_hidden)
        {
            return Some(Layer::KanbanConflict);
        }
        if self.menu.is_some() {
            return Some(Layer::Menu);
        }
        if self.board_picker.is_some() {
            return Some(Layer::BoardPicker);
        }
        if self.kanban_picker.is_some() {
            return Some(Layer::KanbanPicker);
        }
        if self.kanban_archive_open {
            return Some(Layer::ArchivePage);
        }
        if self.new_note_prompt.is_some() {
            return Some(Layer::NewNote);
        }
        if self.rename_prompt.is_some() {
            return Some(Layer::RenameNote);
        }
        if self.new_folder_prompt.is_some() {
            return Some(Layer::NewFolder);
        }
        if self.rename_folder_prompt.is_some() {
            return Some(Layer::RenameFolder);
        }
        if self.delete_confirm.is_some() {
            return Some(Layer::DeleteConfirm);
        }
        if self.move_picker.is_some() {
            return Some(Layer::MovePicker);
        }
        // Phone-only sheets are the lowest dismissible layers: every page,
        // prompt and menu above takes Escape first.
        if self.compact() && self.links_sheet {
            return Some(Layer::LinksSheet);
        }
        if self.compact() && self.phone_drawer {
            return Some(Layer::PhoneDrawer);
        }
        None
    }

    /// Dismiss the given layer with the same semantics as pressing Escape on
    /// it (focus returns to the field that opened it where that was the
    /// behaviour). `Layer` is exhaustive, so a new dismissible layer forces a
    /// match arm here and a `topmost_layer` branch.
    pub fn dismiss_layer(&mut self, layer: Layer) {
        match layer {
            Layer::Palette => self.close_palette(),
            Layer::Trash => self.close_trash(),
            Layer::History => self.close_history(),
            Layer::SettingsLanguageSelect => self.close_language_select(),
            Layer::Settings => self.close_settings(),
            Layer::Help => self.close_help(),
            Layer::VaultIndex => self.close_vault_index(),
            Layer::PropertiesEdit => self.cancel_properties_edit(),
            Layer::Complete => self.dismiss_complete(),
            Layer::Find => self.close_find(),
            Layer::KanbanFind => self.close_kanban_find(),
            Layer::KanbanFilter => self.close_kanban_filter(),
            Layer::KanbanSettings => self.close_kanban_settings(),
            Layer::BrokenPanel => self.close_broken_links(),
            Layer::RenameConfirm => self.cancel_rename_confirm(),
            Layer::MoveConfirm => self.cancel_move_confirm(),
            Layer::FolderRenameConfirm => self.cancel_folder_rename_confirm(),
            Layer::NoteLock => self.cancel_lock_prompt(),
            Layer::Menu => self.close_menu(),
            Layer::BoardPicker => self.close_board_picker(),
            Layer::KanbanConflict => self.dismiss_kanban_conflict(),
            Layer::KanbanPicker => self.dismiss_picker(),
            Layer::ArchivePage => self.close_kanban_archive(),
            Layer::NewNote => self.cancel_new_note(),
            Layer::RenameNote => self.cancel_rename_note(),
            Layer::NewFolder => self.cancel_new_folder(),
            Layer::RenameFolder => self.cancel_rename_folder(),
            Layer::DeleteConfirm => self.cancel_delete(),
            Layer::MovePicker => self.cancel_move(),
            Layer::LinksSheet => self.close_links_sheet(),
            Layer::PhoneDrawer => self.toggle_phone_drawer(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #155: every action's copy is catalog data. `ConvertToKanban` is offered
    /// only over an empty note, so it is not in `ALL` and needs its own row.
    /// #134 adds the two note-lock actions, offered only over the matching
    /// note, the same way. #240 slice 6e adds the browser export/import pair,
    /// offered only while a browser host is registered.
    #[test]
    fn every_palette_action_has_label_hint_keywords_and_section() {
        let actions = PaletteAction::ALL.into_iter().chain([
            PaletteAction::ConvertToKanban,
            PaletteAction::LockNote,
            PaletteAction::UnlockNote,
            PaletteAction::ExportVault,
            PaletteAction::ImportVault,
            PaletteAction::InsertDate,
            PaletteAction::InsertTime,
            PaletteAction::ExportNoteMarkdown,
            PaletteAction::ExportNoteHtml,
        ]);
        for action in actions {
            assert!(!action.label().is_empty(), "{action:?} has no label");
            assert!(!action.hint().is_empty(), "{action:?} has no hint");
            assert!(!action.keywords().is_empty(), "{action:?} has no keywords");
            assert!(
                !PaletteItem::Action(action).section().is_empty(),
                "{action:?} has no section"
            );
        }
    }

    /// Only the desktop build has a folder to switch to; Android and web keep
    /// one host-owned vault and must not offer the action at all.
    #[test]
    fn switch_vault_is_offered_only_with_a_folder_vault() {
        assert_eq!(
            PaletteAction::ALL.contains(&PaletteAction::SwitchVault),
            cfg!(feature = "native")
        );
    }

    /// The search still reaches every action through its own keyword, not just
    /// its label: the synonyms survived the move into the catalog unchanged.
    #[test]
    fn keywords_still_find_their_action() {
        let actions = PaletteAction::ALL.into_iter().chain([
            PaletteAction::ConvertToKanban,
            PaletteAction::LockNote,
            PaletteAction::UnlockNote,
            PaletteAction::ExportVault,
            PaletteAction::ImportVault,
            PaletteAction::InsertDate,
            PaletteAction::InsertTime,
            PaletteAction::ExportNoteMarkdown,
            PaletteAction::ExportNoteHtml,
        ]);
        for action in actions {
            let keyword = action
                .keywords()
                .split_whitespace()
                .next()
                .expect("keywords are non-empty");
            assert!(
                action.matches(keyword),
                "{action:?} is not found by its own keyword {keyword:?}"
            );
        }
        // Two synonyms that appear in no label at all.
        assert!(PaletteAction::OpenSettings.matches("preferences"));
        assert!(PaletteAction::ToggleBoard.matches("whiteboard"));
    }
}
