//! Kanban slice 4: editing cards on the Kanban page, with undo, redo and an
//! explicit save.
//!
//! Every action is one edit through `muninn_core::Kanban`'s splice API, so it
//! changes only its own lines (`docs/kanban-format.md` section 10):
//!
//! - **Add card** (a lane's **+ Add card**) and **Insert card before / after**
//!   (a card's menu) open an editor where the card will go. Committing text
//!   that is not blank writes `- [ ] text` there; Add card puts it at the end
//!   of the lane. Blank text adds nothing.
//! - **Edit** (a double click on a card, or Edit in its menu) edits the card
//!   in place. The checkbox character and the block id stay. Committing blank
//!   text keeps the card as it was (Delete removes one).
//! - In the editor Enter commits, Shift+Enter breaks the line and Esc
//!   cancels, also after a click elsewhere took its focus (Esc on the page
//!   closes the open field and stays on the page). Leaving the page, picking
//!   another kanban, saving and quitting commit it. While it is open it owns
//!   the keyboard, focused or not, so `⌘Z` / `⇧⌘Z` are the field's own undo
//!   and redo of the typing, never a commit first.
//! - **Delete** removes the card's lines. **Duplicate** writes a copy of the
//!   card's text right after it, without its block id (a block id names one
//!   card). **Split card** makes each line of a multi-line card its own card,
//!   in order: the first keeps the card's checkbox and block id, and the
//!   lines lose their leading spaces and tabs. A card made by Duplicate or
//!   Split is done when the card it came from is done.
//! - The **checkbox** flips the done mark: one character.
//! - **Done lanes**: a card added to, or duplicated or split inside, a done
//!   lane is born done (`- [x]`). The lane menu's **Mark all cards done**
//!   marks every open card in the lane done, each one character.
//! - **Undo / redo** (`⌘Z`, `⇧⌘Z` / `⌘Y`, and the Ctrl chords) cover every
//!   action above. Each history entry is the whole note text before or after
//!   it, so undo puts back the exact previous bytes. Up to
//!   [`muninn_core::HISTORY_LIMIT`] entries and about
//!   [`muninn_core::HISTORY_BYTES`] per open kanban, as on Board.
//! - **Saving**: `⌘S` / `Ctrl+S` writes the note once through
//!   `Vault::write_note` (the vault's atomic writer), and only inside the
//!   open vault. The file's text is compared with what the page last read or
//!   wrote, not just its `(mtime, len)`: a file that changed on disk since it
//!   was read is not written over, even when another app kept its length and
//!   modified time. The save is refused and the page flags it (slice 7,
//!   `kanban_sync.rs`, which also adds autosave; with `"kanban_autosave":
//!   false` nothing is written until `⌘S`).
//! - **Unsaved edits are never dropped**, as on Board: leaving the page keeps
//!   them in memory, and coming back does not re-read the file over them.
//!   Picking another kanban saves first; when that save fails the page stays
//!   on the edited kanban. Switching vaults and quitting save first too and
//!   are refused, with the reason, when the save fails.
//! - An action the model refuses (an `io::Error`, for example text it can't
//!   place inside the card) changes nothing, in memory or on disk, and the
//!   Kanban page says why. A refused editor stays open with its text.
//! - The page draws the cards as they were when it was built. An action on a
//!   card commits an open editor first; when that adds a card at or above the
//!   one clicked, the action follows the clicked card down one place.
//! - **The selected card is named by content**, not place: a block id when it
//!   has one, else its text and its copy in the lane. Undo, redo, a re-read
//!   and the watcher's reload put the selection back on it; when its text
//!   changed but its lane still holds the same cards, it keeps the place.
//!   Known limit: two cards with the same text and no block id are told apart
//!   only by lane order, so a re-read that reorders or retypes one can move
//!   the selection to its twin. Copy link to card gives a card an id.

use std::collections::VecDeque;
use std::io;

use muninn_core::{HISTORY_BYTES, HISTORY_LIMIT, Kanban};
use muninn_i18n::{Key as TextKey, could_not_do, could_not_reload_note, t};
use rune::{KeyEvent, TextEdit};

use crate::board_view::BoardStatus;
use crate::doc_sync::inside_vault;
use crate::{Mode, State};

/// Where the card editor is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct CardSlot {
    pub lane: usize,
    /// The card edited, or the index a new card will have.
    pub index: usize,
    /// A card not in the file yet.
    pub new: bool,
}

/// What closing the card editor did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CardCommit {
    /// No editor was open.
    Closed,
    /// The editor closed; with the slot of the card it added, if it added one.
    Done(Option<CardSlot>),
    /// The model refused the text: the editor stays open with it.
    Refused,
    /// Slice 5: the lane field closed after adding a lane at this index, so
    /// lanes drawn at or after it moved right one.
    LaneAdded(usize),
}

impl CardCommit {
    /// Where the card drawn at `lane`/`index` before this commit is now:
    /// down one when a card was added at or above it in its lane, right one
    /// when a lane was added at or before its lane. `None` when refused.
    pub(crate) fn follow(self, lane: usize, index: usize) -> Option<(usize, usize)> {
        match self {
            Self::Refused => None,
            Self::Done(Some(added)) if added.lane == lane && added.index <= index => {
                Some((lane, index + 1))
            }
            Self::LaneAdded(at) if at <= lane => Some((lane + 1, index)),
            Self::Closed | Self::Done(_) | Self::LaneAdded(_) => Some((lane, index)),
        }
    }
}

/// A card named by what it is rather than by where it is, so the selection
/// can be put back on it after the board is replaced by a re-read, an undo or
/// a redo. A block id is unique; without one the card is its text, and `nth`
/// picks between cards of the same text in its lane (the module docs give
/// that duplicate-text limit).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CardRef {
    lane: usize,
    /// Where the card was: the fallback when its content cannot be found.
    index: usize,
    /// Cards in the lane then; the fallback needs the lane unchanged.
    count: usize,
    block_id: Option<String>,
    text: String,
    nth: usize,
}

impl CardRef {
    /// Whether `card` is this one. When both sides have a block id that id
    /// decides. When either side lacks one (Copy link just gave or lost it,
    /// or another writer rewrote the card) the text still names the card.
    fn same_card(&self, card: &muninn_core::Card) -> bool {
        match (&self.block_id, card.block_id()) {
            (Some(id), Some(other)) => id == other,
            _ => card.text() == self.text,
        }
    }
}

/// Undo and redo for the kanban on the page: whole note texts, newest last.
#[derive(Clone, Debug, Default)]
pub struct KanbanHistory {
    undo: VecDeque<String>,
    redo: Vec<String>,
    /// The text key whose typing has one entry in `undo` (slice 14): further
    /// changes to it replace the board without recording another copy, so a
    /// typed field is one undo step and does not evict card edits.
    coalescing: Option<&'static str>,
}

impl KanbanHistory {
    /// Remember the text before an edit. A new edit clears redo.
    fn record(&mut self, before: String) {
        self.redo.clear();
        self.coalescing = None;
        self.undo.push_back(before);
        let mut bytes: usize = self.undo.iter().map(String::len).sum();
        while self.undo.len() > 1 && (self.undo.len() > HISTORY_LIMIT || bytes > HISTORY_BYTES) {
            if let Some(old) = self.undo.pop_front() {
                bytes -= old.len();
            }
        }
    }

    /// Remember `before` unless the last entry is this typing run's: a text
    /// setting's changes coalesce into one entry until another edit, undo,
    /// redo or surface change ends the run.
    fn record_coalesced(&mut self, key: &'static str, before: String) {
        if self.coalescing == Some(key) {
            return;
        }
        self.record(before);
        self.coalescing = Some(key);
    }

    /// End a typing run, so the next change to the same key is a new entry.
    fn end_run(&mut self) {
        self.coalescing = None;
    }
}

impl State {
    /// Whether the kanban on the page holds edits that are not on disk, or
    /// has its card editor or lane field open.
    #[must_use]
    pub fn kanban_dirty(&self) -> bool {
        self.kanban_card.is_some()
            || self.kanban_lane_edit.is_some()
            || self.kanban.as_ref().is_some_and(|k| k.dirty())
    }

    /// + Add card: an editor at the end of `lane`.
    pub fn begin_add_card(&mut self, lane: usize) {
        let Some(lane) = self.settle_lane_edit(lane) else {
            return;
        };
        let Some(len) = self.kanban_lane_len(lane) else {
            return;
        };
        // Slice 14: `new-card-insertion-method`; append is the built-in.
        let index = if self.kanban_board_settings().new_card_insertion
            == muninn_core::NewCardInsertion::Prepend
        {
            0
        } else {
            len
        };
        self.open_card_field(
            CardSlot {
                lane,
                index,
                new: true,
            },
            String::new(),
        );
    }

    /// Insert card before / after: an editor that will add a card at `index`.
    pub fn begin_insert_card(&mut self, lane: usize, index: usize) {
        let Some((lane, index)) = self.settle_card_edit(lane, index) else {
            return;
        };
        if self.kanban_lane_len(lane).is_some_and(|len| index <= len) {
            self.open_card_field(
                CardSlot {
                    lane,
                    index,
                    new: true,
                },
                String::new(),
            );
        }
    }

    /// Edit: an editor on the card's markdown.
    pub fn begin_edit_card(&mut self, lane: usize, index: usize) {
        let Some((lane, index)) = self.settle_card_edit(lane, index) else {
            return;
        };
        let Some(text) = self
            .kanban_card_at(lane, index)
            .map(|c| c.text().to_owned())
        else {
            return;
        };
        self.open_card_field(
            CardSlot {
                lane,
                index,
                new: false,
            },
            text,
        );
    }

    fn open_card_field(&mut self, slot: CardSlot, text: String) {
        self.menu = None;
        self.close_picker();
        self.set_text_focus(false, false);
        let mut field = TextEdit::new(text);
        field.set_caret(field.text.len());
        field.focused = true;
        self.kanban_card_field = field;
        self.kanban_card = Some(slot);
    }

    /// Close the editor and apply its text as one edit. When the model
    /// refuses the text the editor stays open, holding it. Slice 5: an open
    /// lane field is committed the same way (only one of them is open).
    pub(crate) fn commit_card_edit(&mut self) -> CardCommit {
        if self.kanban_lane_edit.is_some() {
            return self.commit_lane_edit();
        }
        let Some(slot) = self.kanban_card else {
            return CardCommit::Closed;
        };
        let text = self.kanban_card_field.text.clone();
        let added = slot.new && !text.trim().is_empty();
        let what = if slot.new {
            t(TextKey::KanbanEditAddCard)
        } else {
            t(TextKey::KanbanEditEditCard)
        };
        let applied = text.trim().is_empty()
            || self.edit_kanban(what, |board| apply_card_field(board, slot, &text));
        if !applied {
            return CardCommit::Refused;
        }
        self.cancel_card_edit();
        let commit = CardCommit::Done(added.then_some(slot));
        self.kanban_selected = self.kanban_selected.and_then(|(l, i)| commit.follow(l, i));
        commit
    }

    /// Commit the editor before an action on the card drawn at `index` in
    /// `lane`, and find that card again: a card the commit added at or above
    /// it in the same lane moves it down one, and a lane added at or before
    /// its lane moves it right one. `None` when the commit was refused, so
    /// the action waits.
    pub(crate) fn settle_card_edit(&mut self, lane: usize, index: usize) -> Option<(usize, usize)> {
        self.commit_card_edit().follow(lane, index)
    }

    /// [`State::settle_card_edit`] for an action on a whole lane.
    pub(crate) fn settle_lane_edit(&mut self, lane: usize) -> Option<usize> {
        self.commit_card_edit()
            .follow(lane, 0)
            .map(|(lane, _)| lane)
    }

    /// Esc in the editor: close it, changing nothing.
    pub fn cancel_card_edit(&mut self) {
        self.kanban_card = None;
        self.kanban_card_field = TextEdit::default();
        self.close_picker();
        if let Some(shown) = &mut self.kanban {
            shown.error = None;
        }
    }

    /// Esc on the page with a card editor or lane field open, focused or
    /// not: close it, changing nothing. `false` when neither is open, so Esc
    /// leaves the page. Esc must not commit the field by leaving.
    pub fn cancel_kanban_field(&mut self) -> bool {
        if self.kanban_card.is_some() {
            self.cancel_card_edit();
            return true;
        }
        if self.kanban_lane_edit.is_some() {
            self.cancel_lane_edit();
            return true;
        }
        false
    }

    pub fn delete_card(&mut self, lane: usize, index: usize) {
        self.edit_kanban(t(TextKey::KanbanEditDeleteCard), |board| {
            board.delete_card(lane, index)
        });
    }

    pub fn duplicate_card(&mut self, lane: usize, index: usize) {
        let Some(card) = self.kanban_card_at(lane, index) else {
            return;
        };
        let text = card.text().to_owned();
        let done = card.is_done() || self.kanban_lane_is_done(lane);
        self.edit_kanban(t(TextKey::KanbanEditDuplicateCard), |board| {
            // The text is literal: no trailing ` ^id` is read out of it.
            board.add_card_text(lane, index + 1, &text)?;
            if done {
                board.toggle_done(lane, index + 1)?;
            }
            Ok(())
        });
    }

    /// Split card: each non-blank line becomes a card, in order.
    pub fn split_card(&mut self, lane: usize, index: usize) {
        let Some(card) = self.kanban_card_at(lane, index) else {
            return;
        };
        let lines: Vec<String> = split_lines(card.text())
            .into_iter()
            .map(str::to_owned)
            .collect();
        let done = card.is_done() || self.kanban_lane_is_done(lane);
        let Some((first, rest)) = lines.split_first() else {
            return;
        };
        if rest.is_empty() {
            return;
        }
        self.edit_kanban(t(TextKey::KanbanEditSplitCard), |board| {
            board.edit_card(lane, index, first)?;
            for (n, line) in rest.iter().enumerate() {
                let at = index + 1 + n;
                // The line is literal: a trailing ` ^id` is not a new id.
                board.add_card_text(lane, at, line)?;
                if done {
                    board.toggle_done(lane, at)?;
                }
            }
            Ok(())
        });
    }

    /// The checkbox: flip the card's done mark.
    pub fn toggle_card_done(&mut self, lane: usize, index: usize) {
        let Some((lane, index)) = self.settle_card_edit(lane, index) else {
            return;
        };
        self.edit_kanban(t(TextKey::KanbanEditChangeDoneMark), |board| {
            board.toggle_done(lane, index)
        });
    }

    /// A nested checklist item's checkbox: flip that one character in the
    /// card's text. The outer card mark is untouched.
    pub fn toggle_card_task(&mut self, lane: usize, index: usize, line: usize) {
        let Some((lane, index)) = self.settle_card_edit(lane, index) else {
            return;
        };
        self.edit_kanban(t(TextKey::KanbanEditToggleChecklistItem), |board| {
            board.toggle_card_task(lane, index, line)
        });
    }

    /// Mark all cards done: every open card in `lane`.
    pub fn mark_lane_done(&mut self, lane: usize) {
        let open: Vec<usize> = self
            .kanban_board()
            .and_then(|board| board.lanes().get(lane))
            .map(|l| {
                l.cards()
                    .iter()
                    .enumerate()
                    .filter(|(_, card)| !card.is_done())
                    .map(|(i, _)| i)
                    .collect()
            })
            .unwrap_or_default();
        self.edit_kanban(t(TextKey::KanbanEditMarkCardsDone), |board| {
            open.iter().try_for_each(|&i| board.toggle_done(lane, i))
        });
    }

    /// Run `op` on a copy of the board and keep the copy only when it
    /// succeeds and changed something: one history entry. A refusal leaves
    /// the board as it was, says why on the page and returns `false`.
    pub(crate) fn edit_kanban(
        &mut self,
        what: &str,
        op: impl FnOnce(&mut Kanban) -> io::Result<()>,
    ) -> bool {
        self.edit_kanban_tagged(what, None, op)
    }

    /// [`State::edit_kanban`], with consecutive changes to `coalesce` sharing
    /// the newest history entry. Slice 14 uses it for a text setting, so one
    /// typed value is one undo step and does not copy the whole board into
    /// the 100-entry history per character.
    pub(crate) fn edit_kanban_tagged(
        &mut self,
        what: &str,
        coalesce: Option<&'static str>,
        op: impl FnOnce(&mut Kanban) -> io::Result<()>,
    ) -> bool {
        let Some(mut next) = self.kanban_board().cloned() else {
            return true;
        };
        if let Err(e) = op(&mut next) {
            self.log_event("kanban", &format!("could not {what}: {e}"));
            if let Some(shown) = &mut self.kanban {
                shown.error = Some(could_not_do(what, e));
            }
            return false;
        }
        let Some(shown) = &mut self.kanban else {
            return true;
        };
        shown.error = None;
        if shown.board.as_ref().map(Kanban::source) == Some(next.source()) {
            return true;
        }
        let replaced = if let Some(board) = shown.board.replace(next) {
            match coalesce {
                Some(key) => shown
                    .history
                    .record_coalesced(key, board.source().to_owned()),
                None => shown.history.record(board.source().to_owned()),
            }
            shown.mark_changed();
            true
        } else {
            false
        };
        if replaced {
            // A card or lane menu (and Delete lane's confirmation) names its
            // target by place, and this edit can move it: close it rather
            // than let a later Delete act on another card or lane.
            self.menu = None;
        }
        // A picker names a card by place, and an edit may have moved it.
        self.close_picker();
        // Slice 6: a press held on a card or lane may now point elsewhere.
        self.kanban_drag = None;
        true
    }

    /// `⌘Z` on the page: put back the text before the newest edit.
    pub fn undo_kanban(&mut self) {
        self.step_kanban_history(true);
    }

    /// `⇧⌘Z` / `⌘Y` on the page: apply the newest undone edit again.
    pub fn redo_kanban(&mut self) {
        self.step_kanban_history(false);
    }

    /// End a text setting's coalesced typing run (slice 14), so the next
    /// change to that key is a new undo step instead of joining the last one.
    pub fn end_kanban_text_run(&mut self) {
        if let Some(shown) = &mut self.kanban {
            shown.history.end_run();
        }
    }

    fn step_kanban_history(&mut self, undo: bool) {
        // An open card editor or lane field owns the chord, focused or not:
        // undo and redo are its own typing's, never a commit first (leaving
        // the page, saving and quitting are what commit the field).
        if self.undo_kanban_field(undo) {
            return;
        }
        // A menu or confirmation names cards and lanes by place, and the
        // undo can move them: it closes rather than act on another one.
        self.menu = None;
        let kept = self.selected_card();
        self.close_picker();
        let Some(shown) = &mut self.kanban else {
            return;
        };
        let Some(board) = &shown.board else {
            return;
        };
        let history = &mut shown.history;
        let Some(text) = (if undo {
            history.undo.pop_back()
        } else {
            history.redo.pop()
        }) else {
            return;
        };
        // Every entry was a parsed board's text, so it parses again.
        let Ok(next) = Kanban::parse(&text) else {
            return;
        };
        let current = board.source().to_owned();
        if undo {
            history.redo.push(current);
        } else {
            history.undo.push_back(current);
        }
        // Slice 14: the step ends a text setting's typing run, and a field
        // left showing the undone value would put it back on the next key.
        history.end_run();
        shown.board = Some(next);
        shown.error = None;
        shown.mark_changed();
        self.kanban_drag = None;
        // The text is another version of the board: keep the selection on
        // the same card when it is still there, else drop it.
        self.restore_kanban_selection(kept);
        // Both settings surfaces show the resolved value again. Undo can
        // change a footer key that a text field was showing.
        self.resync_kanban_setting_text();
    }

    /// Undo or redo in an open kanban field, when one is open. `false` when
    /// neither is (the page's own history then has the chord).
    fn undo_kanban_field(&mut self, undo: bool) -> bool {
        let field = if self.kanban_card.is_some() {
            &mut self.kanban_card_field
        } else if self.kanban_lane_edit.is_some() {
            &mut self.kanban_lane_field
        } else {
            return false;
        };
        if undo {
            field.undo();
        } else {
            field.redo();
        }
        true
    }

    /// `⌘S` on the page: commit the editor, then write the kanban once when
    /// it differs from the file. `false` when it could not be written (the
    /// reason is its status); `true` when written or nothing needed writing.
    pub fn save_kanban(&mut self) -> bool {
        if self.commit_card_edit() == CardCommit::Refused {
            if let Some(shown) = &mut self.kanban {
                let what = if self.kanban_lane_edit.is_some() {
                    t(TextKey::KanbanStatusLaneRefused)
                } else {
                    t(TextKey::KanbanStatusCardRefused)
                };
                shown.status = BoardStatus::Failed(what.to_owned());
            }
            return false;
        }
        let Some(shown) = &self.kanban else {
            return true;
        };
        let Some(board) = shown.board.as_ref().filter(|_| shown.dirty()) else {
            return true;
        };
        // Never write across a sync batch: the run may be applying files.
        // A clean Kanban still reports success so quit/close does not treat
        // the refusal as an unsaved-document failure.
        if self.sync_is_running() {
            return false;
        }
        let (rel, source, disk, saved) = (
            shown.rel.clone(),
            board.source().to_owned(),
            shown.disk,
            shown.saved.clone(),
        );
        let path = self.vault.root.join(&rel);
        // Slice 7, the shared disk rule: only inside the open vault, and only
        // over the file as it was read. The bytes are compared, not just
        // `(mtime, len)`: another app's edit can keep both and still change
        // the text. `flag`: the refusal is about the file on disk, so the
        // page flags it for the conflict bar.
        let written = match (self.note_id(&rel), disk) {
            _ if !inside_vault(&self.vault.root, &path) => {
                Err((t(TextKey::KanbanStatusNotInsideVault).to_owned(), false))
            }
            // Per-note encryption (#134, v1): the note's file is an envelope.
            // `board.source()` is plaintext, so writing it here would replace
            // the lock; refuse instead (the board should not have opened, this
            // is the last guard).
            (Some(id), _) if self.vault.notes[id].is_locked() => {
                Err((t(TextKey::LockRefusedSave).to_owned(), false))
            }
            (None, _) => Err((t(TextKey::KanbanStatusNoteGone).to_owned(), true)),
            (Some(_), None) => Err((t(TextKey::KanbanStatusFileUnchecked).to_owned(), true)),
            (Some(id), Some(_)) => match crate::doc_sync::read_text(&path) {
                Ok(text) if text == saved => match self.vault.write_note(id, &source) {
                    Ok(()) => Ok(id),
                    Err(e) if e.kind() == io::ErrorKind::NotFound => {
                        Err((t(TextKey::KanbanStatusFileRemoved).to_owned(), true))
                    }
                    Err(e) => Err((e.to_string(), false)),
                },
                Ok(_) => Err((t(TextKey::KanbanStatusFileChanged).to_owned(), true)),
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    Err((t(TextKey::KanbanStatusFileRemoved).to_owned(), true))
                }
                Err(e) => Err((e.to_string(), false)),
            },
        };
        let status = match written {
            Ok(id) => {
                if let Err(e) = self.kanban_written(id, source) {
                    self.log_event(
                        "kanban",
                        &format!("saved {rel}, but could not reload Write: {e}"),
                    );
                    self.error = Some(could_not_reload_note(e));
                } else {
                    self.log_event("kanban", &format!("saved {rel}"));
                }
                self.forget_kanban_recovery(&rel);
                BoardStatus::Saved
            }
            Err((e, flag)) => {
                self.log_event("kanban", &format!("{rel} not saved: {e}"));
                if flag && let Some(shown) = &mut self.kanban {
                    shown.check_disk(&path);
                }
                BoardStatus::Failed(e)
            }
        };
        let saved = status == BoardStatus::Saved;
        if let Some(shown) = &mut self.kanban {
            shown.status = status;
        }
        saved
    }

    /// After `source` was written to note `id`: the page holds it as the
    /// file's text, and the note's editor, links and watcher follow the new
    /// file. Text typed in Write and not saved is left as it is (its own
    /// guarded save then finds the file changed), never dropped. The error
    /// from refreshing the Write editor is returned to the caller, which
    /// surfaces it and keeps the kanban page's own save state updated.
    pub(crate) fn kanban_written(&mut self, id: usize, source: String) -> io::Result<()> {
        let refreshed = if self.selected == Some(id) && self.editor.text == self.saved {
            self.load_disk_into_editor(id)
        } else {
            self.graph.sync(&self.vault);
            self.refresh_watch();
            Ok(())
        };
        let disk = self.vault.disk_state(id).ok();
        if let Some(shown) = &mut self.kanban {
            shown.saved = source;
            shown.disk = disk;
            shown.conflict = None;
        }
        if refreshed.is_err() {
            self.graph.sync(&self.vault);
            self.graph_cards_changed();
            self.refresh_watch();
        }
        refreshed
    }

    pub(crate) fn kanban_board(&self) -> Option<&Kanban> {
        self.kanban.as_ref()?.board.as_ref()
    }

    /// The selected card, named by its content, before the board is
    /// replaced. `None` when no card is selected or it is not on the board.
    pub(crate) fn selected_card(&self) -> Option<CardRef> {
        let (lane, index) = self.kanban_selected?;
        let board = self.kanban_board()?;
        let cards = board.lanes().get(lane)?.cards();
        let card = cards.get(index)?;
        let want = CardRef {
            lane,
            index,
            count: cards.len(),
            block_id: card.block_id().map(str::to_owned),
            text: card.text().to_owned(),
            nth: 0,
        };
        // `restore_kanban_selection` searches in file order: a block id in
        // every lane, a text-only card in its own lane. Count the cards
        // before this one in exactly that order, so a duplicate id in an
        // earlier lane cannot make the restore pick the first copy.
        let mut nth = 0;
        for (at, lane_cards) in board.lanes().iter().enumerate().take(lane + 1) {
            let in_scope = want.block_id.is_some() || at == lane;
            for (i, other) in lane_cards.cards().iter().enumerate() {
                if at == lane && i == index {
                    return Some(CardRef { nth, ..want });
                }
                if in_scope && want.same_card(other) {
                    nth += 1;
                }
            }
        }
        None
    }

    /// A board (a different one, or the same one re-read) was put on the
    /// page. A menu or Delete lane confirmation names a place on the old
    /// board, and a press is held on it, so both end here; the selection
    /// moves to the same card, or clears. Every board install goes through
    /// this.
    pub(crate) fn kanban_board_installed(&mut self, selected: Option<CardRef>) {
        self.kanban_drag = None;
        self.menu = None;
        self.restore_kanban_selection(selected);
        // Slice 14: a board replaced under an open Board settings panel can
        // change a footer key a text field shows; a stale field would write
        // its old text back on the next key. Re-reads, watcher reloads and
        // recovery restores all land here.
        self.resync_kanban_setting_text();
    }

    /// Put the selection back on `card` after the board was replaced, or
    /// clear it when that card is gone. A block id is looked for in every
    /// lane (a re-read can move a lane); a card known only by its text stays
    /// in the lane it was selected in. When its content cannot be found, the
    /// old place is kept while that lane still has the same number of cards
    /// (a typo fixed under the card, say), else the selection clears.
    pub(crate) fn restore_kanban_selection(&mut self, card: Option<CardRef>) {
        let found = card.and_then(|want| {
            let board = self.kanban_board()?;
            let lanes = if want.block_id.is_some() {
                0..board.lanes().len()
            } else {
                want.lane..board.lanes().len().min(want.lane + 1)
            };
            let mut nth = want.nth;
            for lane in lanes {
                for (index, card) in board.lanes()[lane].cards().iter().enumerate() {
                    if want.same_card(card) {
                        if nth == 0 {
                            return Some((lane, index));
                        }
                        nth -= 1;
                    }
                }
            }
            let lane = board.lanes().get(want.lane)?;
            (lane.cards().len() == want.count && want.index < want.count)
                .then_some((want.lane, want.index))
        });
        self.kanban_selected = found;
    }

    pub(crate) fn kanban_lane_len(&self, lane: usize) -> Option<usize> {
        Some(self.kanban_board()?.lanes().get(lane)?.cards().len())
    }

    pub(crate) fn kanban_lane_is_done(&self, lane: usize) -> bool {
        self.kanban_board()
            .and_then(|board| board.lanes().get(lane))
            .is_some_and(|l| l.done_word().is_some())
    }

    pub(crate) fn kanban_card_at(&self, lane: usize, index: usize) -> Option<&muninn_core::Card> {
        self.kanban_board()?.lanes().get(lane)?.cards().get(index)
    }
}

/// The card editor's `text` applied to `board` at `slot`, as committing it
/// does: a new card (born done in a done lane), or the card's new text.
/// Blank text changes nothing.
pub(crate) fn apply_card_field(board: &mut Kanban, slot: CardSlot, text: &str) -> io::Result<()> {
    let CardSlot { lane, index, new } = slot;
    if text.trim().is_empty() {
        return Ok(());
    }
    if !new {
        return board.edit_card(lane, index, text);
    }
    let done = board
        .lanes()
        .get(lane)
        .is_some_and(|l| l.done_word().is_some());
    board.add_card(lane, index, text)?;
    if done {
        board.toggle_done(lane, index)?;
    }
    Ok(())
}

/// A card's lines for Split card: each line without its leading spaces and
/// tabs, blank lines dropped.
fn split_lines(text: &str) -> Vec<&str> {
    text.split('\n')
        .map(|line| line.trim_start_matches([' ', '\t']))
        .filter(|line| !line.trim().is_empty())
        .collect()
}

/// Undo and redo chords on the Kanban page, outside a text field.
pub(crate) fn kanban_command(s: &mut State, e: &KeyEvent) -> bool {
    if s.mode != Mode::Kanban || s.kanban.is_none() || !e.mods.cmd {
        return false;
    }
    let rune::Key::Command(c) = &e.key else {
        return false;
    };
    match c.to_ascii_lowercase() {
        'z' if e.mods.shift => s.redo_kanban(),
        'z' => s.undo_kanban(),
        'y' => s.redo_kanban(),
        _ => return false,
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_keeps_each_line_in_order_without_its_lead() {
        assert_eq!(
            split_lines("one\n  two\n\n\tthree 漢字\n   \nfour"),
            ["one", "two", "three 漢字", "four"]
        );
    }

    #[test]
    fn history_keeps_the_newest_entries() {
        let mut history = KanbanHistory::default();
        for n in 0..HISTORY_LIMIT + 5 {
            history.record(n.to_string());
        }
        assert_eq!(history.undo.len(), HISTORY_LIMIT);
        assert_eq!(history.undo.front().map(String::as_str), Some("5"));
        history.redo.push("r".to_owned());
        history.record("next".to_owned());
        assert!(history.redo.is_empty(), "a new edit clears redo");
    }

    #[test]
    fn a_typing_run_keeps_one_entry_and_another_key_starts_a_new_one() {
        let mut history = KanbanHistory::default();
        for (before, key) in [
            ("a", "date-trigger"),
            ("ab", "date-trigger"),
            ("abc", "date-trigger"),
            ("abcd", "date-trigger"),
        ] {
            history.record_coalesced(key, before.to_owned());
        }
        assert_eq!(history.undo.len(), 1, "typing four characters is one step");
        assert_eq!(history.undo.front().map(String::as_str), Some("a"));

        history.record_coalesced("time-trigger", "x".to_owned());
        assert_eq!(history.undo.len(), 2, "another key is another step");
        history.end_run();
        history.record_coalesced("time-trigger", "y".to_owned());
        assert_eq!(history.undo.len(), 3, "a new run after a gap is a new step");
    }
}
