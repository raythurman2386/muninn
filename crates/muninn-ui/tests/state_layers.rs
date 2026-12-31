//! Explicit dismissal layers: Escape must peel exactly one layer per press,
//! in the documented stack order, and `Layer::dismiss_layer` must close it.
//!
//! The open_* helpers replace each other (opening Settings dismisses Help),
//! so stacking is done with direct field writes — the same fields the view
//! reads — which is how the flags could ever be true at once.

use muninn_core::testing::TempVault;
use muninn_ui::{
    ContextMenu, FolderPrompt, FolderRename, FolderRenameConfirm, Layer, MenuTarget, MoveConfirm,
    NamePrompt, RenameConfirm, RenamePrompt, SettingsTab, State,
};

fn state() -> (TempVault, State) {
    let vault = TempVault::new(&[("Alpha.md", "# Alpha\n")]);
    let state = State::with_state_home(
        vault.path().to_path_buf(),
        vault.path().with_extension("state"),
    );
    (vault, state)
}

fn set_layer(state: &mut State, layer: Layer, on: bool) {
    match layer {
        Layer::Palette => {
            if on {
                state.open_palette();
            } else {
                state.close_palette();
            }
        }
        Layer::Trash => {
            state.trash_open = on;
            if !on {
                state.trash_entries.clear();
            }
        }
        Layer::History => {
            state.history_browser = on.then(|| muninn_ui::HistoryBrowser {
                rel: "Alpha.md".to_owned(),
                versions: Vec::new(),
                selected: 0,
            });
        }
        Layer::SettingsLanguageSelect => {
            if on {
                state.settings_open = true;
                state.settings_tab = SettingsTab::Appearance;
                state.language_select_open = true;
            } else {
                state.close_language_select();
            }
        }
        Layer::Settings => state.settings_open = on,
        Layer::Help => state.help = on,
        Layer::VaultIndex => state.vault_index_open = on,
        Layer::PropertiesEdit => {
            if on {
                assert!(state.open_properties_edit(), "Alpha is a readable note");
            } else {
                state.cancel_properties_edit();
            }
        }
        // #134: the prompt is written directly, so setting the layer does not
        // run `begin_lock_note` (which dismisses the palette and the menu).
        Layer::NoteLock => {
            state.lock_prompt = on.then(|| muninn_ui::LockPrompt {
                id: 0,
                kind: muninn_ui::LockPromptKind::Lock,
                password: rune::TextEdit::new("").secure(),
                confirm: rune::TextEdit::new("").secure(),
                error: None,
            });
        }
        Layer::Complete => {
            if on {
                state.complete = Some(muninn_ui::LinkComplete {
                    open: Some(0),
                    at: 0,
                    query: String::new(),
                    items: Vec::new(),
                    index: 0,
                    card: false,
                });
            } else {
                state.complete = None;
            }
        }
        Layer::Find => {
            if on {
                state.find = Some(muninn_ui::FindState::default());
            } else {
                state.find = None;
            }
        }
        Layer::KanbanFind => {
            state.kanban_find = on.then_some(muninn_ui::KanbanFindState::default());
        }
        Layer::KanbanFilter => state.kanban_filter.open = on,
        Layer::KanbanSettings => state.kanban_settings_open = on,
        Layer::BrokenPanel => state.broken_panel = on,
        Layer::RenameConfirm => {
            if on {
                state.rename_confirm = Some(RenameConfirm {
                    id: 0,
                    name: "Alpha".to_owned(),
                    referrers: 0,
                    rewrite: true,
                });
            } else {
                state.rename_confirm = None;
            }
        }
        Layer::MoveConfirm => {
            if on {
                state.move_confirm = Some(MoveConfirm {
                    id: 0,
                    folder: "folder".to_owned(),
                    referrers: 0,
                    rewrite: true,
                });
            } else {
                state.move_confirm = None;
            }
        }
        Layer::FolderRenameConfirm => {
            if on {
                state.folder_rename_confirm = Some(FolderRenameConfirm {
                    folder: "folder".to_owned(),
                    name: "renamed".to_owned(),
                    referrers: 0,
                    rewrite: true,
                });
            } else {
                state.folder_rename_confirm = None;
            }
        }
        Layer::Menu => {
            if on {
                state.menu = Some(ContextMenu {
                    target: MenuTarget::Note(0),
                    x: 0.0,
                    y: 0.0,
                });
            } else {
                state.menu = None;
            }
        }
        Layer::BoardPicker => state.board_picker = on.then_some(0),
        // A Kanban conflict needs a shown kanban, which this state has not:
        // `kanban_conflict_is_a_layer_above_the_menu` sets one up.
        Layer::KanbanConflict => {}
        Layer::KanbanPicker => {
            state.kanban_picker = on.then_some(muninn_ui::KanbanPicker {
                kind: muninn_ui::PickerKind::Date,
                card: (0, 0),
                insert: None,
                year: 2026,
                month: 11,
                day: 12,
                hour: 0,
                minute: 0,
            });
        }
        Layer::ArchivePage => state.kanban_archive_open = on,
        Layer::NewNote => {
            if on {
                state.new_note_prompt = Some(NamePrompt {
                    folder: String::new(),
                });
            } else {
                state.new_note_prompt = None;
            }
        }
        Layer::RenameNote => {
            if on {
                state.rename_prompt = Some(RenamePrompt { id: 0 });
            } else {
                state.rename_prompt = None;
            }
        }
        Layer::NewFolder => {
            if on {
                state.new_folder_prompt = Some(FolderPrompt {
                    parent: String::new(),
                });
            } else {
                state.new_folder_prompt = None;
            }
        }
        Layer::RenameFolder => {
            if on {
                state.rename_folder_prompt = Some(FolderRename {
                    folder: "folder".to_owned(),
                });
            } else {
                state.rename_folder_prompt = None;
            }
        }
        Layer::DeleteConfirm => {
            if on {
                state.delete_confirm = Some(muninn_ui::DeleteConfirm::Note(0));
            } else {
                state.delete_confirm = None;
            }
        }
        Layer::MovePicker => {
            state.move_picker = if on { Some(0) } else { None };
        }
        Layer::LinksSheet => state.links_sheet = on,
        Layer::PhoneDrawer => state.phone_drawer = on,
    }
}

const ESCAPE_ORDER: [Layer; 30] = [
    Layer::Palette,
    Layer::Trash,
    Layer::History,
    Layer::SettingsLanguageSelect,
    Layer::Settings,
    Layer::Help,
    Layer::VaultIndex,
    Layer::PropertiesEdit,
    Layer::NoteLock,
    Layer::Complete,
    Layer::Find,
    Layer::KanbanFind,
    Layer::KanbanFilter,
    Layer::KanbanSettings,
    Layer::BrokenPanel,
    Layer::RenameConfirm,
    Layer::MoveConfirm,
    Layer::FolderRenameConfirm,
    Layer::Menu,
    Layer::BoardPicker,
    Layer::KanbanPicker,
    Layer::ArchivePage,
    Layer::NewNote,
    Layer::RenameNote,
    Layer::NewFolder,
    Layer::RenameFolder,
    Layer::DeleteConfirm,
    Layer::MovePicker,
    Layer::LinksSheet,
    Layer::PhoneDrawer,
];

#[test]
fn escape_peels_layers_in_documented_order() {
    let (_vault, mut state) = state();
    // The two phone-only sheets only exist below the compact breakpoint.
    state.window_width.set(390.0);
    for layer in ESCAPE_ORDER {
        set_layer(&mut state, layer, true);
    }
    for layer in ESCAPE_ORDER {
        assert_eq!(
            state.topmost_layer(),
            Some(layer),
            "topmost layer should be {layer:?}"
        );
        state.dismiss_layer(layer);
    }
    assert_eq!(state.topmost_layer(), None, "all layers dismissed");
}

#[test]
fn dismissing_a_layer_does_not_close_others() {
    let (_vault, mut state) = state();
    set_layer(&mut state, Layer::Find, true);
    set_layer(&mut state, Layer::Help, true);
    // Help sits below Find in the stack order? No: Help is above Complete,
    // which is above Find — so Help is on top of Find.
    assert_eq!(state.topmost_layer(), Some(Layer::Help));
    state.dismiss_layer(Layer::Help);
    assert_eq!(state.topmost_layer(), Some(Layer::Find));
    state.dismiss_layer(Layer::Find);
    assert_eq!(state.topmost_layer(), None);
}

#[test]
fn a_kanban_conflict_is_dismissed_before_an_open_menu() {
    let vault = TempVault::new(&[(
        "Board.md",
        "---\nkanban-plugin: board\n---\n\n## To do\n\n- [ ] a\n",
    )]);
    let mut state = State::with_state_home(
        vault.path().to_path_buf(),
        vault.path().with_extension("state"),
    );
    let id = state.vault.resolve("Board").expect("Board");
    state.open_kanban(id);
    set_layer(&mut state, Layer::Menu, true);
    state.kanban.as_mut().expect("a kanban").conflict = Some(muninn_ui::DocConflict::Changed);
    assert_eq!(state.topmost_layer(), Some(Layer::KanbanConflict));
    state.dismiss_layer(Layer::KanbanConflict);
    assert!(
        state.kanban.as_ref().expect("a kanban").conflict.is_some(),
        "Escape puts the bar away; the conflict and its save block stay"
    );
    assert_eq!(
        state.topmost_layer(),
        Some(Layer::Menu),
        "the menu was under it"
    );
}

#[test]
fn typing_ownership_is_one_name() {
    let (_vault, mut state) = state();
    // Construction focuses the editor (the note is loaded and typing lands
    // in it), so the idle baseline here includes the editor.
    assert!(state.is_typing(), "fresh state focuses the editor");
    state.blur_text();
    assert!(!state.is_typing());

    state.editor.focused = true;
    assert!(state.is_typing(), "editor owns the keyboard");
    state.editor.focused = false;
    assert!(!state.is_typing());

    state.search.focused = true;
    assert!(state.is_typing(), "search owns the keyboard");
    state.search.focused = false;

    set_layer(&mut state, Layer::Palette, true);
    assert!(state.is_typing(), "palette owns the keyboard");
    set_layer(&mut state, Layer::Palette, false);
    assert!(!state.is_typing());
}
