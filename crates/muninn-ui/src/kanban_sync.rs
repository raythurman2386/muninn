//! Kanban slice 7: the Kanban page is as safe as Board, through the disk
//! rule they share (`doc_sync.rs`).
//!
//! - **Autosave.** With `"kanban_autosave"` on (the default, as Board's),
//!   unsaved edits on the page are saved once they have rested for the
//!   autosave delay (at least [`AUTOSAVE_MIN`]), or at most every
//!   [`AUTOSAVE_MAX_AGE`] while they keep changing, through the same guarded
//!   save as `⌘S`. Nothing is saved half-way: not while a card editor or
//!   lane field is open, a drag is under way, or the page is flagged. A
//!   refused save is not retried on its own. Off, slice 4's explicit save
//!   is unchanged.
//! - **Watcher.** Every `WATCH_INTERVAL` on the Kanban page the shown
//!   kanban's file is compared (modified time and length) with what the
//!   page last read or wrote, and the vault watcher's reloads ask the same
//!   rule ([`State::kanban_follow_disk`]). Clean and idle: re-read, keeping
//!   the selected card where it still exists and the scroll. Unsaved edits,
//!   or text typed in an open card editor or lane field: flagged, never
//!   re-read. An open field with nothing typed, or a drag: looked at again
//!   once it is over.
//! - **Conflict bar** (in the page header): Keep mine writes the edits over
//!   the file (recreating it when it is gone), Save copy writes them to a
//!   new `Name (conflict YYYYMMDD-HHMMSS).md` beside it and shows that, and
//!   Load theirs (Discard when the file is gone) drops them for what is on
//!   disk. A file renamed outside Muninn is followed when the vault rescan
//!   finds one new note holding exactly the text the page last read.
//! - **Recovery copy.** Unsaved edits, with the open field's text applied as
//!   its commit would, are copied to the SAF-05 store notes and boards use,
//!   once they rest ([`RECOVERY_IDLE`]) or every [`RECOVERY_MAX_AGE`] while
//!   they do not, so a crash, SIGTERM or logout loses at most that. The next
//!   launch lists it; Restore opens it on the Kanban page, unsaved, and
//!   flagged when the file is gone or holds something else.
//! - **Quit.** Closing saves the kanban; when it can't, its recovery copy is
//!   brought up to date. Only when that fails too is the quit refused, with
//!   the reason and Save copy on the page.

use std::io;
use std::time::Duration;

use muninn_core::Kanban;
use muninn_i18n::{
    Key as TextKey, could_not_persist_kanban_recovery, could_not_reload_note,
    kanban_could_not_save_copy, kanban_quit_refused, refusing_unsafe_recovery_path, t,
};

use crate::board_view::BoardStatus;
#[cfg(feature = "native")]
use crate::doc_sync::DiskRule;
use crate::doc_sync::{
    AUTOSAVE_MAX_AGE, AUTOSAVE_MIN, RECOVERY_IDLE, RECOVERY_MAX_AGE, Rest, file_state,
    inside_vault, quit_rule, save_new_copy,
};
use crate::kanban_edit::apply_card_field;
use crate::kanban_lanes::{LaneField, apply_lane_field};
use crate::kanban_view::ShownKanban;
use crate::recovery::RecoverySlot;
use crate::state::{WATCH_INTERVAL, conflict_stamp, safe_rel};
use crate::{Mode, State};

impl State {
    /// The open card editor's or lane field's text, when committing it would
    /// change the kanban: typed work that is not in the model yet.
    pub(crate) fn kanban_typed(&self) -> Option<String> {
        if let Some(slot) = self.kanban_card {
            let text = &self.kanban_card_field.text;
            let changed = !text.trim().is_empty()
                && (slot.new
                    || self
                        .kanban_card_at(slot.lane, slot.index)
                        .is_none_or(|card| card.text() != text));
            return changed.then(|| text.clone());
        }
        let slot = self.kanban_lane_edit?;
        let typed = self.kanban_lane_field.text.trim();
        let lane = self.kanban_board().and_then(|b| b.lanes().get(slot.lane));
        let changed = match slot.field {
            LaneField::New => !typed.is_empty(),
            LaneField::Rename => !typed.is_empty() && lane.is_none_or(|lane| lane.title() != typed),
            LaneField::Limit => {
                let now = lane.and_then(muninn_core::Lane::limit);
                typed != now.map(|n| n.to_string()).unwrap_or_default()
            }
        };
        changed.then(|| self.kanban_lane_field.text.clone())
    }

    /// What a watcher may do with the shown kanban when its file changed on
    /// disk; the rule Board's watchers follow ([`DiskRule`]).
    #[cfg(feature = "native")]
    pub(crate) fn kanban_disk_rule(&self) -> Option<DiskRule> {
        let shown = self.kanban.as_ref()?;
        let busy = self.kanban_card.is_some()
            || self.kanban_lane_edit.is_some()
            || self.kanban_drag.is_some();
        Some(DiskRule::of(
            shown.dirty() || self.kanban_typed().is_some(),
            busy,
        ))
    }

    /// Both watchers (the kanban watcher, and the vault watcher's reload
    /// through `refresh_kanban`) apply the disk rule to the shown kanban
    /// here. `true` when something on the page changed.
    ///
    /// native: no file watcher in a browser build; slice 5's source seam is
    /// where a web change signal will arrive.
    #[cfg(feature = "native")]
    pub(crate) fn kanban_follow_disk(&mut self) -> bool {
        // Never reload across a sync batch: the run may be applying files.
        if self.sync_is_running() {
            return false;
        }
        let Some(rule) = self.kanban_disk_rule() else {
            return false;
        };
        let renamed = self.kanban_renamed();
        let root = self.vault.root.clone();
        let Some(shown) = &mut self.kanban else {
            return false;
        };
        let path = root.join(&shown.rel);
        let now = file_state(&path);
        if now.is_some() && now == shown.disk && shown.conflict.is_none() {
            return false;
        }
        match rule {
            DiskRule::Later => false,
            DiskRule::Flag => {
                if let Some(rel) = renamed {
                    return self.follow_kanban_rename(rel);
                }
                let was = shown.conflict;
                shown.check_disk(&path);
                let flagged = shown.conflict != was;
                if flagged {
                    self.log_event("watch", "shown kanban changed on disk; kept unsaved");
                }
                flagged
            }
            DiskRule::Reload => {
                // A removed file leaves with the vault watcher's rescan,
                // unless it was renamed: a held drag drops that rescan's
                // refresh, so follow the new name here rather than wait for
                // an event that already went by.
                let rel = shown.rel.clone();
                let Some(read) = self.read_kanban(rel) else {
                    return match renamed {
                        Some(rel) => self.follow_kanban_rename(rel),
                        None => false,
                    };
                };
                let Some(shown) = &mut self.kanban else {
                    return false;
                };
                if read.saved == shown.saved && !read.dirty() {
                    shown.disk = read.disk;
                    return false;
                }
                let kept = self.selected_card();
                self.kanban = Some(read);
                // The re-read replaces the board: a menu or Delete lane
                // confirmation closes with it, and the selected card is found
                // again by its content.
                self.kanban_board_installed(kept);
                self.log_event("watch", "reloaded the shown kanban");
                true
            }
        }
    }

    #[cfg(not(feature = "native"))]
    pub(crate) fn kanban_follow_disk(&mut self) -> bool {
        false
    }

    /// Follow the shown kanban to `rel`, the name the vault found it under
    /// after it was renamed outside Muninn. The recovery copy is moved to the
    /// new key before the old one is forgotten: a crash in between leaves the
    /// edits under one of the two names, never under neither. A failed move
    /// keeps the old copy and the next recovery tick writes the new one.
    #[cfg(feature = "native")]
    fn follow_kanban_rename(&mut self, rel: String) -> bool {
        let root = self.vault.root.clone();
        let Some(shown) = &mut self.kanban else {
            return false;
        };
        let old = shown.rel.clone();
        shown.disk = file_state(&root.join(&rel));
        shown.rel.clone_from(&rel);
        shown.conflict = None;
        // The copy is keyed by the path; the move below updates the record.
        shown.recovered = None;
        self.kanban_rel = Some(rel.clone());
        match self.recovery.load_slot(&old, RecoverySlot::Kanban) {
            Ok(text)
                if self
                    .recovery
                    .save_slot(&rel, RecoverySlot::Kanban, &text)
                    .is_ok() =>
            {
                self.forget_kanban_recovery(&old);
            }
            Ok(_) => {
                // The new copy could not be written: keep the old one (the
                // edits stay recoverable) and let the next tick retry.
                self.log_event("watch", "could not move the kanban recovery copy");
            }
            Err(_) => {
                // The old copy could not be read (it is usually just gone):
                // clearing its record would be safe only if nothing is there,
                // so leave it. The new copy is written by the next tick.
            }
        }
        self.log_event("watch", "followed the shown kanban's rename");
        true
    }

    /// The vault-relative path the shown kanban was renamed to outside
    /// Muninn: its own file is gone and exactly one other kanban note in the
    /// vault holds the text the page last read or wrote. A page restored from
    /// a recovery copy over a missing file has no such text, so nothing
    /// matches (an unrelated empty note must not become its new home).
    pub(crate) fn kanban_renamed(&self) -> Option<String> {
        let shown = self.kanban.as_ref()?;
        if shown.saved.trim().is_empty() {
            return None;
        }
        if self.vault.store().exists(&self.vault.root.join(&shown.rel)) {
            return None;
        }
        let mut same =
            self.vault.notes.iter().filter(|note| {
                note.rel != shown.rel && note.is_kanban() && note.source == shown.saved
            });
        let found = same.next()?;
        same.next().is_none().then(|| found.rel.clone())
    }

    /// A selected card that is no longer on the page is unselected.
    pub(crate) fn prune_kanban_selection(&mut self) {
        let Some((lane, index)) = self.kanban_selected else {
            return;
        };
        if self.kanban_card_at(lane, index).is_none() {
            self.kanban_selected = None;
        }
    }

    /// Per frame, every `WATCH_INTERVAL` on the Kanban page: notice another
    /// app's change to the shown kanban. `true` when the page changed.
    #[cfg(feature = "native")]
    pub(crate) fn kanban_watch_tick(&mut self, t: f64) -> bool {
        if self.mode != Mode::Kanban || t - self.last_kanban_watch < WATCH_INTERVAL {
            return false;
        }
        self.last_kanban_watch = t;
        self.kanban_follow_disk()
    }

    #[cfg(not(feature = "native"))]
    pub(crate) fn kanban_watch_tick(&mut self, _t: f64) -> bool {
        false
    }

    /// Per frame: autosave the shown kanban once its edits have rested.
    /// `true` when its status changed (saved or refused).
    pub(crate) fn kanban_autosave_tick(&mut self, t: f64) -> bool {
        // Never write across a sync batch: the run may be applying files.
        if self.sync_is_running() {
            return false;
        }
        let delay = self.autosave_delay().max(AUTOSAVE_MIN);
        let busy = !self.settings.kanban_autosave
            || self.mode != Mode::Kanban
            || self.kanban_card.is_some()
            || self.kanban_lane_edit.is_some()
            || self.kanban_drag.is_some();
        let Some(shown) = &self.kanban else {
            self.kanban_autosave_wait = None;
            return false;
        };
        if shown.status != BoardStatus::Unsaved || shown.conflict.is_some() {
            self.kanban_autosave_wait = None;
            return false;
        }
        if busy {
            return false;
        }
        let wait = &mut self.kanban_autosave_wait;
        if Rest::wait(wait, shown.generation, t, delay, AUTOSAVE_MAX_AGE).is_some() {
            return false;
        }
        self.kanban_autosave_wait = None;
        let saved = self.save_kanban();
        let what = if saved {
            "autosaved"
        } else {
            "autosave refused; kept unsaved"
        };
        self.log_event("kanban", what);
        true
    }

    /// When `poll` must run again for the Kanban page's timed work, so a
    /// resting window still does it: soon while an autosave or a recovery
    /// copy is pending, and at the watcher's next look while the page shows.
    pub(crate) fn kanban_wake(&self, t: f64) -> Option<Duration> {
        const PENDING: f64 = 0.25;
        let unwritten = self.kanban.as_ref().is_some_and(|shown| {
            let autosave = self.settings.kanban_autosave
                && shown.status == BoardStatus::Unsaved
                && shown.conflict.is_none();
            let copy = shown.dirty() && shown.recovered != Some((shown.generation, None));
            autosave || copy
        });
        let pending = unwritten
            || self.kanban_autosave_wait.is_some()
            || self.kanban_recovery_wait.is_some()
            // Slice 14: an app-wide text default waits for its idle write.
            || self.settings_due.is_some();
        let watch = (self.mode == Mode::Kanban)
            .then(|| (WATCH_INTERVAL - (t - self.last_kanban_watch)).max(0.0));
        let next = match (pending.then_some(PENDING), watch) {
            (Some(a), Some(b)) => a.min(b),
            (a, b) => a.or(b)?,
        };
        Some(Duration::from_secs_f64(next))
    }

    /// The kanban's text with the open card editor's or lane field's text
    /// applied as committing it would, for the recovery copy. `Err` when the
    /// model refuses that text (it stays in the field, unsaved).
    fn kanban_pending_text(&self) -> io::Result<Option<String>> {
        let Some(board) = self.kanban_board() else {
            return Ok(None);
        };
        if self.kanban_typed().is_none() {
            return Ok(Some(board.source().to_owned()));
        }
        let mut next: Kanban = board.clone();
        if let Some(slot) = self.kanban_card {
            apply_card_field(&mut next, slot, &self.kanban_card_field.text)?;
        } else if let Some(slot) = self.kanban_lane_edit {
            apply_lane_field(&mut next, slot, self.kanban_lane_field.text.trim())?;
        }
        Ok(Some(next.source().to_owned()))
    }

    /// Keep the shown kanban's recovery copy in step: written when it holds
    /// unsaved edits (or typed text) not copied yet, removed once it holds
    /// none. Errors leave the edits in memory.
    pub(crate) fn kanban_recovery_tick(&mut self) -> io::Result<()> {
        let typed = self.kanban_typed();
        let Some(shown) = &self.kanban else {
            return Ok(());
        };
        let rel = shown.rel.clone();
        let dirty = shown.dirty();
        let typed_some = typed.is_some();
        let key = (shown.generation, typed);
        let copied = shown.recovered.as_ref() == Some(&key);
        let had_copy = shown.recovered.is_some();
        // Nothing borrows `self.kanban` past this point, so the guard below can
        // clear the copy.
        //
        // A locked note is never a kanban (its source is an envelope), and its
        // plaintext must never reach the state directory (#132): drop any copy
        // from before the note was locked and write nothing.
        if self.rel_is_locked(&rel) {
            self.forget_kanban_recovery(&rel);
            return Ok(());
        }
        if dirty || typed_some {
            if copied {
                return Ok(());
            }
            // A field the model refuses has no text to copy, but edits
            // committed before it still do: copy the committed board's own
            // text rather than fail the tick (the refused text stays in the
            // field, and quitting is refused while it is there). A clean
            // board has nothing to recover, so it writes no copy.
            let text = match self.kanban_pending_text() {
                Ok(Some(text)) => text,
                Ok(None) => return Ok(()),
                Err(_) if dirty => match self.kanban_board() {
                    Some(board) => board.source().to_owned(),
                    None => return Ok(()),
                },
                Err(_) => return Ok(()),
            };
            self.recovery.save_slot(&rel, RecoverySlot::Kanban, &text)?;
            if let Some(shown) = &mut self.kanban {
                shown.recovered = Some(key);
            }
            return Ok(());
        }
        if had_copy {
            self.recovery.clear_slot(&rel, RecoverySlot::Kanban);
            self.recovered
                .retain(|entry| !(entry.rel == rel && entry.slot == RecoverySlot::Kanban));
            if let Some(shown) = &mut self.kanban {
                shown.recovered = None;
            }
        }
        Ok(())
    }

    /// Forget the Kanban page's recovery copy for `rel`: its own file, the
    /// startup banner's row for that slot, and the page's record when it
    /// names that rel. Write's copy of the same note is a different file and
    /// stays put.
    pub(crate) fn forget_kanban_recovery(&mut self, rel: &str) {
        self.clear_recovery_slot(rel, RecoverySlot::Kanban);
        if let Some(shown) = &mut self.kanban
            && shown.rel == rel
        {
            shown.recovered = None;
        }
    }

    /// Per frame: the recovery copy, once the edits rest. Returns when
    /// `poll` must run again for it.
    pub(crate) fn kanban_recovery_poll(&mut self, t: f64) -> Option<Duration> {
        // A keystroke lands after the frame's poll: look again soon.
        let editing = (self.kanban_card.is_some() || self.kanban_lane_edit.is_some())
            .then(|| Duration::from_secs_f64(RECOVERY_IDLE));
        if self.kanban_drag.is_some() {
            return editing;
        }
        let typed = self.kanban_typed();
        if let Some(shown) = &self.kanban
            && (shown.dirty() || typed.is_some())
        {
            let key = (shown.generation, typed);
            if shown.recovered.as_ref() != Some(&key) {
                let wait = &mut self.kanban_recovery_wait;
                if let Some(due) = Rest::wait(wait, key, t, RECOVERY_IDLE, RECOVERY_MAX_AGE) {
                    return Some(Duration::from_secs_f64(due.max(0.0)));
                }
            }
        }
        self.kanban_recovery_wait = None;
        if let Err(e) = self.kanban_recovery_tick() {
            let message = could_not_persist_kanban_recovery(e);
            if self.error.as_deref() != Some(message.as_str()) {
                self.error = Some(message);
            }
        }
        editing
    }

    /// The close and quit flush for the kanban: save it, else bring its
    /// recovery copy up to date. `false` only when neither worked; the quit
    /// is then refused (the reason is in [`State::error`], on the page).
    pub(crate) fn flush_kanban_before_quit(&mut self) -> bool {
        let saved = self.save_kanban();
        if !saved && self.kanban_pending_text().is_err() {
            // Text the model refuses has no kanban to save or copy: slice 4's
            // refusal stands, and the editor keeps it.
            self.error = Some(t(TextKey::KanbanUiFieldRefused).to_owned());
            return false;
        }
        if !saved && let Some(shown) = &mut self.kanban {
            // MF1: a refused save proves the record may be stale. Force the
            // tick below to write and validate the Kanban slot rather than
            // trust `current`.
            shown.recovered = None;
        }
        let copied = self.kanban_recovery_tick();
        let typed = self.kanban_typed();
        let current = self.kanban.as_ref().is_some_and(|shown| {
            shown.recovered.as_ref() == Some(&(shown.generation, typed.clone()))
        });
        match quit_rule(saved, &copied, current, t(TextKey::ErrorDocumentKanban)) {
            Ok(()) => {
                if !saved {
                    self.log_event("kanban", "not saved; kept in the recovery copy");
                }
                true
            }
            Err(why) => {
                self.error = Some(kanban_quit_refused(&why));
                false
            }
        }
    }

    /// Whether closing now would lose nothing on the Kanban page: it is
    /// clean, or its recovery copy holds the latest edits.
    pub(crate) fn kanban_can_quit(&self) -> bool {
        let typed = self.kanban_typed();
        self.kanban.as_ref().is_none_or(|shown| {
            (!shown.dirty() && typed.is_none())
                || shown.recovered.as_ref() == Some(&(shown.generation, typed))
        })
    }

    /// Keep mine: write the edits to the kanban's own path even though the
    /// file changed or was removed. Still only inside the open vault.
    pub fn kanban_keep_mine(&mut self) -> bool {
        if self.sync_is_running() {
            return false;
        }
        if self.commit_card_edit() == crate::kanban_edit::CardCommit::Refused {
            return false;
        }
        let root = self.vault.root.clone();
        let store = self.vault.store();
        let Some(shown) = &mut self.kanban else {
            return false;
        };
        let Some(board) = &shown.board else {
            return false;
        };
        let path = root.join(&shown.rel);
        let (rel, source) = (shown.rel.clone(), board.source().to_owned());
        if !inside_vault(&root, &path) {
            shown.status = BoardStatus::Failed(t(TextKey::KanbanUiNotInsideVault).to_owned());
            return false;
        }
        let written = match self.vault.notes.iter().position(|note| note.rel == rel) {
            Some(id) if store.exists(&path) => {
                self.vault.write_note(id, &source).map(|()| Some(id))
            }
            _ => {
                // The folder comes from the vault's store too, so a kanban
                // whose folder vanished is recreated where its bytes live.
                let created = path
                    .parent()
                    .map_or(Ok(()), |parent| store.create_dir_all(parent))
                    .and_then(|()| board.save_to(&*store, &path));
                created.map(|()| None)
            }
        };
        let id = match written {
            Ok(Some(id)) => id,
            Ok(None) => {
                // A recreated file: index it again, keeping the page.
                self.refresh_index_only();
                let Some(id) = self.note_id(&rel) else {
                    return false;
                };
                id
            }
            Err(e) => {
                if let Some(shown) = &mut self.kanban {
                    shown.status = BoardStatus::Failed(e.to_string());
                }
                return false;
            }
        };
        self.finish_kanban_keep_mine(id, &rel, source)
    }

    fn finish_kanban_keep_mine(&mut self, id: usize, rel: &str, source: String) -> bool {
        if let Err(e) = self.kanban_written(id, source) {
            self.log_event(
                "kanban",
                &format!("kept mine, but could not reload Write: {e}"),
            );
            self.error = Some(could_not_reload_note(e));
        }
        if let Some(shown) = &mut self.kanban {
            shown.status = BoardStatus::Saved;
        }
        self.forget_kanban_recovery(rel);
        let _ = self.kanban_recovery_tick();
        self.log_event("kanban", "kept mine over the file on disk");
        true
    }

    /// Save copy: write the edits to a new note beside the kanban (or at the
    /// vault root when its folder is gone) and show that. The original file,
    /// whatever it holds now, is left alone.
    pub fn kanban_save_copy(&mut self) -> bool {
        if self.sync_is_running() {
            return false;
        }
        if self.commit_card_edit() == crate::kanban_edit::CardCommit::Refused {
            return false;
        }
        let root = self.vault.root.clone();
        let store = self.vault.store();
        let Some(shown) = &mut self.kanban else {
            return false;
        };
        let Some(board) = &shown.board else {
            return false;
        };
        let path = root.join(&shown.rel);
        if !inside_vault(&root, &path) {
            return false;
        }
        let source = board.source().to_owned();
        let copy = match save_new_copy(&*store, &root, &path, &conflict_stamp(), source.as_bytes())
        {
            Ok(copy) => copy,
            Err(e) => {
                shown.status = BoardStatus::Failed(kanban_could_not_save_copy(e));
                return false;
            }
        };
        let new =
            muninn_core::rel_path(&copy, &root).unwrap_or_else(|| muninn_core::slash_path(&copy));
        let old = std::mem::replace(&mut shown.rel, new.clone());
        shown.saved = source;
        shown.disk = file_state(&copy);
        shown.status = BoardStatus::Saved;
        shown.conflict = None;
        shown.recovered = None;
        self.kanban_rel = Some(new.clone());
        self.forget_kanban_recovery(&old);
        let selected_path = self.selected_path.clone();
        self.refresh_index_only();
        // The rescan above rebuilt the vault, so the old ids no longer name
        // the same notes (the new copy shifts them). Point the selection back
        // at the note it named by path, so `load_note` flushes and stashes
        // that note rather than an id the new scan may have reused.
        self.selected = selected_path
            .as_ref()
            .and_then(|path| self.vault.notes.iter().find(|n| &n.path == path))
            .map(|note| note.id);
        // As Board's Save copy makes the copy the open board, this page makes
        // it the selected note too: otherwise the next vault reload reads the
        // original back onto the page and leaves the copy behind. This goes
        // through the standard note load, not a bare editor reload: a dirty
        // Write buffer for another note is flushed or stashed rather than
        // dropped, and the editor's conflict bar is cleared with the note it
        // named, so a later Keep mine cannot write this kanban's text into
        // that note.
        if let Some(id) = self.note_id(&new) {
            self.load_note(id, false);
        }
        self.log_event("kanban", "saved a conflict copy");
        self.save_settings();
        true
    }

    /// Load theirs (or Discard when the file is gone): drop the unsaved
    /// edits and their recovery copy for what is on disk.
    pub fn kanban_discard(&mut self) -> bool {
        let Some(rel) = self.kanban.as_ref().map(|shown| shown.rel.clone()) else {
            return false;
        };
        self.cancel_card_edit();
        self.cancel_lane_edit();
        self.kanban_drag = None;
        self.kanban = None;
        self.kanban_autosave_wait = None;
        self.kanban_recovery_wait = None;
        self.clear_recovery_slot(&rel, RecoverySlot::Kanban);
        self.log_event("kanban", "dropped the unsaved edits for the file on disk");
        self.refresh_kanban();
        self.prune_kanban_selection();
        true
    }

    /// Restore a kanban from its recovery copy (the startup banner's Restore
    /// for a kanban note's text): show it on the Kanban page, unsaved.
    pub(crate) fn restore_kanban_recovery(
        &mut self,
        rel: &str,
        text: &str,
        slot: RecoverySlot,
    ) -> bool {
        let root = self.vault.root.clone();
        let path = root.join(rel);
        if !safe_rel(rel) || !inside_vault(&root, &path) {
            self.error = Some(refusing_unsafe_recovery_path(rel));
            return false;
        }
        let Ok(board) = Kanban::parse(text) else {
            return false;
        };
        if self.kanban_dirty() && !self.save_kanban() {
            self.error = Some(t(TextKey::ErrorSaveKanbanBeforeRestore).to_owned());
            return false;
        }
        self.set_mode(Mode::Kanban);
        // A browser build's read is `Unsupported`, so the restored copy is
        // flagged as if the file were missing: a plain save cannot write over
        // what the page cannot see.
        let on_disk = crate::doc_sync::read_text(&path).ok();
        let same = on_disk.as_deref() == Some(text);
        let conflict = match &on_disk {
            None => Some(crate::DocConflict::Missing),
            Some(_) if !same => Some(crate::DocConflict::Changed),
            Some(_) => None,
        };
        let mut shown = ShownKanban {
            rel: rel.to_owned(),
            board: Some(board),
            saved: on_disk.unwrap_or_default(),
            // Unknown unless the file holds exactly the copy: a plain save
            // is refused and the conflict bar decides.
            disk: same.then(|| file_state(&path)).flatten(),
            status: BoardStatus::Clean,
            history: crate::KanbanHistory::default(),
            error: None,
            conflict,
            conflict_hidden: false,
            generation: 0,
            recovered: None,
        };
        shown.mark_changed();
        shown.recovered = Some((shown.generation, None));
        self.kanban = Some(shown);
        self.kanban_rel = Some(rel.to_owned());
        // The recovered board replaces whatever the page showed: a menu,
        // Delete lane confirmation or press that named the old board ends
        // with it, and nothing is selected on the restored one.
        self.kanban_board_installed(None);
        // A copy in the editor slot is the page's text only when the kanban
        // slot is empty (the file both used to share). Move that one file
        // over. An existing kanban copy is the card edit: Write's text,
        // even when it is still a kanban, must not replace it.
        if slot == RecoverySlot::Editor
            && self.recovery.load_slot(rel, RecoverySlot::Kanban).is_err()
            && self
                .recovery
                .save_slot(rel, RecoverySlot::Kanban, text)
                .is_ok()
        {
            self.clear_recovery_slot(rel, RecoverySlot::Editor);
        }
        self.recovered
            .retain(|entry| !(entry.rel == rel && entry.slot == slot));
        self.log_event("recovery", &format!("restored kanban {rel}"));
        true
    }

    /// The Write hand-off: the editor's unsaved text now lives on the Kanban
    /// page, so the editor shows the file's text again, clean.
    pub(crate) fn give_editor_text_to_kanban(&mut self) {
        let saved = self.saved.clone();
        self.editor.replace_text(saved);
        self.editor.anchor = 0;
        self.editor.focus = 0;
        self.dirty_at = None;
        if self
            .conflict
            .as_ref()
            .is_some_and(|c| Some(c.note_id) == self.selected)
        {
            self.conflict = None;
        }
    }
}
