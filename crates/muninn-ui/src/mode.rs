//! Mode state machine: which main-column page is shown (Write, Read, Graph,
//! Board or Kanban), the graph's scope (Global or Local), and the transitions
//! between them.
//!
//! `Mode` and `Scope` are plain enums whose fields live on
//! [`crate::State`](crate::State); this module owns their transitions so the
//! "what does Graph assume" rules (reheat, focus fallback, last-note memory)
//! sit in one place.

use crate::State;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Editor,
    Preview,
    Graph,
    /// The whiteboard page (`.excalidraw` files). Like Graph, it is not a
    /// note mode: leaving it returns to the last of Write/Read.
    Board,
    /// A kanban note shown as a board of cards. An app mode like Board:
    /// leaving it returns to the last of Write/Read.
    Kanban,
}

impl Mode {
    /// Stable settings-file spelling. Array-indexed so serialising the
    /// variants does not repeat the same match shape used elsewhere. Older
    /// settings files only ever contain the first three keys.
    pub(crate) fn as_key(self) -> &'static str {
        const KEYS: [&str; 5] = ["editor", "preview", "graph", "board", "kanban"];
        KEYS[self as usize]
    }

    /// Write and Read show the open note; Graph, Board and Kanban replace it.
    #[must_use]
    pub fn is_note_mode(self) -> bool {
        matches!(self, Mode::Editor | Mode::Preview)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    Global,
    Local,
}

impl Scope {
    pub(crate) fn as_key(self) -> &'static str {
        const KEYS: [&str; 2] = ["global", "local"];
        KEYS[self as usize]
    }
}

impl State {
    pub fn set_mode(&mut self, mode: Mode) {
        // #439: the Vault index is a page over the note surface; any real mode
        // change leaves it, including a same-mode no-op.
        self.close_vault_index();
        if mode == self.mode {
            return;
        }
        // Slice 6: leaving Board commits an open text editor; Kanban slice
        // 4: leaving the Kanban page commits its card editor.
        self.commit_board_text();
        self.commit_card_edit();
        // Kanban slice 6: a press held on the page ends with it.
        self.kanban_drag = None;
        // Kanban slice 9: a date/time picker belongs to the visible page.
        if mode != Mode::Kanban {
            self.close_picker();
            // Slice 13: Board Find, the filter panel and its fields belong to
            // the Kanban page; none may keep the keyboard on another page.
            self.close_kanban_find();
            self.close_kanban_filter();
        } else {
            // The note find bar searches the Write buffer, which is not
            // mounted here; the Kanban page's own Find bar replaces it.
            self.find = None;
        }
        // #43: a rename field in the Board title goes with it.
        self.board_rename_left_board(mode);
        // #73: the note-link prompt belongs to the Board canvas; #188: so
        // does the header's board picker.
        if mode != Mode::Board {
            self.cancel_board_note_link();
            self.close_board_picker();
        }
        self.pending_heading = None;
        self.pending_top = false;
        self.clear_complete();
        if mode.is_note_mode() && self.mode.is_note_mode() {
            self.last_note_mode = mode;
        }
        if mode == Mode::Graph {
            self.needs_fit = true;
            self.auto_fit = true;
            self.smooth_fit = false;
            self.graph.reheat();
            // #303: entering the graph repacks its drawn card set once the
            // reheat settles.
            self.graph_cards_changed();
            if self
                .graph_focus
                .is_none_or(|id| id >= self.vault.notes.len())
            {
                self.graph_focus = self
                    .selected
                    .or_else(|| self.vault.notes.first().map(|note| note.id));
            }
        } else {
            // A glide belongs to the visible graph; leaving it must not resume
            // mid-flight when the user comes back.
            self.camera_glide = None;
            self.graph_hover = None;
            self.graph_tag_hover = None;
        }
        // The same for a Board camera glide: land it before the page's view is
        // written to settings.
        if mode != Mode::Board {
            self.land_board_camera();
        }
        if mode == Mode::Board {
            // The file is the source of truth: list what is on disk now.
            self.refresh_boards();
        }
        if mode == Mode::Kanban {
            // Typed text reaches the file first, then the board is read from it.
            self.flush();
            self.refresh_kanban();
        }
        if mode == Mode::Editor {
            self.focus_editor();
        } else {
            // Leaving the editor must not leave a stale focused flag behind:
            // F2/Delete read it, and the field is no longer mounted.
            self.editor.focused = false;
        }
        self.mode = mode;
        // Phones have no Ctrl+5 and no sidebar row to pick from: entering the
        // Kanban mode with nothing open should show the first board in the
        // vault (the desktop keeps its explicit "select a note" empty page).
        if self.compact() && mode == Mode::Kanban && self.kanban.is_none() {
            let first = self
                .vault
                .notes
                .iter()
                .find(|note| note.is_kanban() && !note.is_locked())
                .map(|note| note.id);
            if let Some(id) = first {
                self.open_kanban(id);
            }
        }
        // #112: Focus belongs to the note page. Opening Graph, Board or Kanban
        // leaves it, so coming back to Write shows the usual chrome rather
        // than a page that quietly hid it.
        if !mode.is_note_mode() {
            self.leave_focus_mode();
        }
        // Slice 8 (GK MF1): entering Board collapses the sidebar, so a field
        // in it must not keep the keyboard while out of sight.
        if !self.sidebar_shown() {
            self.release_sidebar_fields();
        }
        // #282: newer Rune rescues focus to the next tab stop when the
        // focused field unmounts. A switch away from Write/Read would leave a
        // sidebar button owning Enter/Space; clear focus on the next poll.
        if mode == Mode::Editor {
            // A switch back within the same frame must not blur the editor
            // `focus_editor` is about to hand the keyboard to.
            self.mode_blur_pending = false;
        } else {
            self.mode_blur_pending = true;
        }
        // LIF-01: the last mode is part of the restored session.
        self.save_settings();
    }

    pub fn toggle_graph(&mut self) {
        if self.mode == Mode::Graph {
            self.set_mode(self.last_note_mode);
        } else {
            self.set_mode(Mode::Graph);
        }
    }

    /// The palette's Toggle Board: enter Board, or go back to the last note
    /// mode. ⌘4 only enters Board (like ⌘3 for Graph); Esc leaves it.
    pub fn toggle_board(&mut self) {
        if self.mode == Mode::Board {
            self.set_mode(self.last_note_mode);
        } else {
            self.set_mode(Mode::Board);
        }
    }

    /// The palette's Toggle Kanban, as Toggle Board. ⌘5 only enters Kanban;
    /// Esc leaves it.
    pub fn toggle_kanban(&mut self) {
        if self.mode == Mode::Kanban {
            self.set_mode(self.last_note_mode);
        } else {
            self.set_mode(Mode::Kanban);
        }
    }

    pub fn toggle_preview(&mut self) {
        if !self.mode.is_note_mode() {
            self.set_mode(self.last_note_mode);
        } else if self.mode == Mode::Editor {
            self.set_mode(Mode::Preview);
        } else {
            self.set_mode(Mode::Editor);
        }
    }

    pub fn open_local_graph(&mut self) {
        // #544: route through `set_scope` before `set_mode` so invoking this
        // from Graph mode still reheats, repacks, glides to fit, and persists
        // the scope, while entering Graph from another mode keeps its initial
        // snap-fit.
        self.set_scope(Scope::Local);
        self.set_mode(Mode::Graph);
    }

    pub fn set_scope(&mut self, scope: Scope) {
        if self.scope == scope {
            return;
        }
        let was_graph = self.mode == Mode::Graph;
        self.scope = scope;
        self.graph.reheat();
        // #303: the new scope draws a different card set.
        self.graph_cards_changed();
        if was_graph {
            // Ease to the new scope's fit instead of swapping the whole
            // canvas in one frame, and keep following the settling layout so
            // the glide lands on the final framing. The nodes that leave or
            // dim fade through Rune's transitions on the same press commit.
            self.needs_fit = true;
            self.auto_fit = true;
            self.smooth_fit = true;
            self.glide_graph_fit();
        } else {
            self.needs_fit = true;
            self.auto_fit = true;
            self.smooth_fit = false;
        }
        // LIF-01: restore Global/Local with the rest of the session.
        self.save_settings();
    }

    pub fn toggle_scope(&mut self) {
        self.set_scope(if self.scope == Scope::Global {
            Scope::Local
        } else {
            Scope::Global
        });
    }
}
