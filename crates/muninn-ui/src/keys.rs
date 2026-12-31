//! Keyboard shortcuts shared by the shell and the text fields.

use rune::{Key, KeyEvent, Tx};

use crate::{Mode, State};

/// Whether this platform labels the primary command modifier with `⌘`.
/// Native builds use their compile-time target; web builds ask Rune for the
/// browser's runtime platform, since wasm cannot know macOS at compile time.
pub(crate) fn mac_chords() -> bool {
    #[cfg(target_arch = "wasm32")]
    {
        matches!(rune::KeyPlatform::current(), rune::KeyPlatform::Mac)
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        cfg!(target_os = "macos")
    }
}

/// One platform chord label: macOS keeps its glyph form, Linux and Windows use
/// the spelled `Ctrl` form. Keycap geometry and raw chord data stay unchanged;
/// only the label drawn to the user goes through here.
pub(crate) fn chord_label(mac: &'static str, other: &'static str) -> &'static str {
    if mac_chords() { mac } else { other }
}

pub fn on_key(s: &mut State, e: &KeyEvent, tx: &mut Tx) -> bool {
    // #40 recheck B1: a Board key's edit reaches the recovery copy without
    // waiting for more input.
    if s.mode == crate::Mode::Board {
        tx.wake_after(crate::board_safety::BOARD_EDIT_WAKE);
    }
    shortcut(s, e, tx)
}

pub fn shortcut(s: &mut State, e: &KeyEvent, tx: &mut Tx) -> bool {
    // The Empty trash confirmation sits above Help while it is up; Escape
    // cancels it and leaves the Help page open. The modal owns the same
    // dismissal in the window, so both paths agree.
    if e.key == Key::Escape && (s.help || s.trash_open) && crate::view::trash_confirm_open(s) {
        crate::view::close_trash_confirm();
        return true;
    }
    // Escape dismisses the topmost layer (see `Layer` / `State::topmost_layer`)
    // before falling through to the graph escape below. Text fields handle
    // Escape first and never reach here.
    if e.key == Key::Escape
        && let Some(layer) = s.topmost_layer()
    {
        s.dismiss_layer(layer);
        return true;
    }
    // The Properties editor is a modal: while it is up every non-Escape key
    // belongs to its fields and controls, not the shell behind it.
    if s.properties_edit.is_some() {
        return false;
    }
    #[cfg(feature = "native")]
    if e.key == Key::Escape && s.import_cancellable() {
        s.cancel_import();
        return true;
    }
    // The Trash and version history modals own the keyboard while they are
    // up: only the palette and Help chords leave them; Rune handles
    // Tab/Enter/Space on their controls.
    if let Some(handled) = modal_chord(s, e) {
        return handled;
    }
    if e.key == Key::Escape && s.mode == Mode::Graph {
        s.toggle_graph();
        return true;
    }
    if e.key == Key::Escape && s.mode == Mode::Kanban {
        // A card editor or lane field that lost its focus is still open: Esc
        // cancels it and the page stays. Esc only leaves with none open,
        // never committing the field's text by leaving.
        if s.cancel_kanban_field() {
            return true;
        }
        s.toggle_kanban();
        return true;
    }
    // Esc on Board drops the drawing tool; with none picked it leaves Board
    // the way it leaves the graph.
    if e.key == Key::Escape && s.mode == Mode::Board {
        if !s.board_escape() {
            s.toggle_board();
        }
        return true;
    }
    // M3 GRP-02: arrows, Enter and the zoom/fit/isolate keys are graph-only;
    // State owns them so the canvas can be tested without a window. The
    // palette takes precedence while it is open (its input owns arrows).
    // A focused text field (the sidebar search, a prompt) owns typing, so
    // neither canvas reads letters, digits or arrows meant for it.
    if !s.is_typing() && s.mode == Mode::Graph && s.graph_key(e) {
        return true;
    }
    // Board slice 5: undo, redo and select all on the open board, before
    // the note chords (⌘Z is the editor's otherwise, ⌘A its select-all).
    if !s.is_typing() && crate::board_edit::board_command(s, e) {
        return true;
    }
    // Kanban slice 4: undo and redo on the Kanban page, the same way.
    if !s.is_typing() && crate::kanban_edit::kanban_command(s, e) {
        return true;
    }
    // Kanban slice 5: arrows pick a card, Alt+arrows move it, Space/Enter
    // flip the selected card's done mark (slice 16).
    if !s.is_typing() && crate::kanban_lanes::kanban_key(s, e, tx) {
        return true;
    }
    // Board slice 3: zoom, fit and arrow-pan keys on the open board; slice 4
    // adds the tool letters, slice 5 Delete, arrows nudging and Esc.
    if !s.is_typing() && s.mode == Mode::Board && s.board_key(e) {
        return true;
    }
    // v0.5: Cmd/Ctrl+Shift+P opens the command palette from anywhere,
    // including the editor. Cmd/Ctrl+P stays the insert-link picker below.
    if e.is_command('p') && e.mods.shift {
        s.toggle_palette();
        return true;
    }
    // #112: Cmd/Ctrl+Shift+F toggles Focus mode. It is the note editor's
    // chord, never another text field's: the search box, the find bar, a
    // prompt or the palette keep what they are typing. Checked before the
    // palette's "another command chord closes it" rule below, so the chord
    // pressed inside the palette is ignored instead of closing it and hiding
    // the chrome behind it.
    if e.is_command('f') && e.mods.shift && (!s.is_typing() || s.editor.focused) {
        s.toggle_focus_mode();
        // The chrome comes and goes at once when motion is reduced, like the
        // sidebar toggle above.
        if s.reduced_motion() {
            tx.instant();
        }
        return true;
    }
    // The palette owns typing, but a different command chord means the user is
    // done searching: close it before that command runs.
    if s.palette.is_some() && e.mods.cmd {
        s.close_palette();
    }
    // F2 renames the selected note, Delete asks to delete it. When a text
    // field is focused, Delete edits text instead, so skip both then. Settings,
    // Help and the Vault index are pages over the note surface: their visible
    // keyboard owner is the page, so hidden-note commands must not run behind
    // them (mirroring the Focus command's page guard).
    let typing = s.is_typing();
    let page_owns_note = s.settings_open
        || s.help
        || s.vault_index_open
        || s.trash_open
        || s.history_browser.is_some()
        || s.properties_edit.is_some();
    // DES-01: Cmd/Ctrl+? opens Help from anywhere, including the editor (it is
    // a command chord, not typed text). Plain `?` also works when no text field
    // owns the keyboard; inside the editor `?` stays a literal question mark.
    if e.is_command('?') {
        s.toggle_help();
        return true;
    }
    if !typing {
        // Slice 8: Cmd/Ctrl+\\ shows or hides the notes sidebar (Board keeps
        // its own state). Not from a text field: there it is the field's.
        if e.is_command('\\') {
            s.toggle_sidebar();
            // The canvas and its chrome move at once, not with a glide.
            tx.instant();
            return true;
        }
        if e.key == Key::Text("?".to_owned()) {
            s.toggle_help();
            return true;
        }
        // #43: on Board, F2 renames the open board (in its header title).
        if e.key == Key::Function(2)
            && s.mode == Mode::Board
            && !page_owns_note
            && s.begin_rename_open_board()
        {
            return true;
        }
        if e.key == Key::Function(2)
            && let Some(id) = s.selected
        {
            if page_owns_note {
                return true;
            }
            s.begin_rename_note(id);
            return true;
        }
        if e.key == Key::Delete
            && let Some(id) = s.selected
        {
            if page_owns_note {
                return true;
            }
            s.delete_note(id);
            return true;
        }
    }
    if e.is_command('k') {
        s.focus_search();
    } else if e.is_command('p') {
        // M2 EDT-03: the insert-link picker (NOT feed find or a command
        // palette). Cmd/Ctrl+K stays search focus.
        if !page_owns_note {
            s.open_link_picker();
        }
    } else if e.is_command('f') {
        // M2 EDT-01: find inside the open note. Kanban slice 13: on the
        // Kanban page the same chord opens the board's own Find bar, which
        // searches the parsed board rather than the (unmounted) Write buffer.
        // On a Kanban page with no board it does nothing: the note bar would
        // be hidden and would leave the page without a keyboard owner.
        if page_owns_note {
            // A page over the note has no visible note find bar.
        } else if s.mode == Mode::Kanban {
            s.open_kanban_find();
        } else {
            s.open_find();
        }
    } else if e.is_command('[') {
        // M2 NAV-03: browser-standard Back. Chosen over Alt+Left because
        // Option+Left is word-wise caret movement inside text fields on macOS.
        s.back();
    } else if e.is_command(']') {
        s.forward();
    } else if e.is_command('n') {
        if !page_owns_note {
            s.new_note();
        }
    } else if import_document_chord(s, e, tx) {
        // Handled by the native helper (⌘I / Ctrl+I).
    } else if e.is_command('s') {
        s.save_now();
        // Board slice 4: on Board the chord also saves the open board;
        // Kanban slice 4: on the Kanban page, the kanban.
        if s.mode == Mode::Board {
            s.save_board();
        } else if s.mode == Mode::Kanban {
            s.save_kanban();
        }
    } else if insert_date_chord(e) {
        // #433: ⇧⌘D writes today's date at the caret.
        crate::insert_date::insert_date(s);
    } else if insert_time_chord(e) {
        // #433: ⇧⌘T writes the current time at the caret.
        crate::insert_date::insert_time(s);
    } else if e.is_command('e') {
        if !page_owns_note {
            s.toggle_preview();
        }
    } else if e.is_command('g') {
        s.toggle_graph();
    } else if e.is_command('l') {
        s.toggle_scope();
    } else if e.is_command(',') {
        // v0.5: platform-standard preferences chord (VSCode style). Settings
        // is a page now, so the same chord closes it; the fields on the page
        // own ordinary typing, as Board settings fields do.
        s.toggle_settings();
    } else if e.is_command('1') {
        s.set_mode(Mode::Editor);
    } else if e.is_command('2') {
        s.set_mode(Mode::Preview);
    } else if e.is_command('3') {
        s.set_mode(Mode::Graph);
    } else if e.is_command('4') {
        s.set_mode(Mode::Board);
    } else if e.is_command('5') {
        s.set_mode(Mode::Kanban);
    } else {
        return false;
    }
    true
}

/// The palette and Help chords while a modal browser (Trash or version
/// history) owns the keyboard. `None` means no modal is up; `Some(false)`
/// means the modal swallowed an ordinary key.
fn modal_chord(s: &mut State, e: &KeyEvent) -> Option<bool> {
    let history = s.history_browser.is_some() && !s.trash_open;
    if !s.trash_open && !history {
        return None;
    }
    if e.is_command('p') && e.mods.shift {
        if history {
            s.close_history();
        } else {
            s.close_trash();
        }
        s.toggle_palette();
        return Some(true);
    }
    if e.is_command('?') {
        if history {
            s.close_history();
        } else {
            s.close_trash();
        }
        s.toggle_help();
        return Some(true);
    }
    Some(false)
}

/// #189: ⌘I / Ctrl+I imports a document through the desktop file dialog.
/// native: document import.
#[cfg(feature = "native")]
fn import_document_chord(s: &mut State, e: &KeyEvent, tx: &mut Tx) -> bool {
    if e.is_command('i') {
        s.open_import_document(tx);
        true
    } else {
        false
    }
}

#[cfg(not(feature = "native"))]
fn import_document_chord(_s: &mut State, _e: &KeyEvent, _tx: &mut Tx) -> bool {
    false
}

/// #433: ⇧⌘D / Ctrl+Shift+D. A browser tab claims that chord for itself
/// (bookmark all tabs), so wasm32 leaves it to the page and offers the command
/// only through the palette.
#[cfg(not(target_arch = "wasm32"))]
fn insert_date_chord(e: &KeyEvent) -> bool {
    e.mods.shift && e.is_command('d')
}

#[cfg(target_arch = "wasm32")]
fn insert_date_chord(_e: &KeyEvent) -> bool {
    false
}

/// #433: ⇧⌘T / Ctrl+Shift+T; a browser global on wasm32, for the same reason
/// as [`insert_date_chord`].
#[cfg(not(target_arch = "wasm32"))]
fn insert_time_chord(e: &KeyEvent) -> bool {
    e.mods.shift && e.is_command('t')
}

#[cfg(target_arch = "wasm32")]
fn insert_time_chord(_e: &KeyEvent) -> bool {
    false
}
