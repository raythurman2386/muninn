//! Per-frame work: autosave, crash-recovery copies, external-change watch and
//! graph settling.
//!
//! The Rune runtime warns when `poll` returns true while nothing visible
//! changed, so this returns true **only** when something the user can see
//! changed since the last frame: a save that reached disk (or surfaced a new
//! error), an external edit that raised a conflict, a vault reload, a graph
//! node that actually moved, a camera glide that moved the view, or a camera
//! fit that actually moved the view.
//! Merely being dirty, writing a recovery copy, or a layout that is not yet
//! quiet (including heat left to cool) is not a visible change and must not
//! wake the window for a repaint; a quiet settle asks for frames without
//! reporting one.

use rune::Tx;

use crate::{Mode, State};

/// How often `poll` wakes while a sync is in flight.
/// native: sync.
#[cfg(feature = "native")]
pub(crate) const SYNC_WAKE: std::time::Duration = std::time::Duration::from_millis(250);

pub fn poll(s: &mut State, t: f64, tx: &mut Tx) -> bool {
    s.now = t;
    // A host-installed system text scale (Android #512) is not one of Rune's
    // own runtime settings, so Rune does not mark the view dirty when it
    // changes. Report the difference here; the view applies the new scale and
    // `pending_change` clears on the next poll.
    let mut changed = crate::system_text_scale::pending_change(s.system_text_scale.get());
    // A large vault is still scanning: advance one bounded chunk and keep the
    // progress bar moving. Autosave/watch/graph all wait for a real vault, and
    // the status bar has nothing to save while the placeholder is empty.
    if s.loading() {
        let scan_changed = s.scan_tick();
        if scan_changed {
            tx.instant();
        }
        return changed || scan_changed;
    }
    // The phone's Links sheet belongs to the note it lists. A vanished
    // selection or a window that grew back to the desktop shell must not leave
    // it armed for the next note. The sheet is not drawn in either case, so
    // this is a quiet state fix rather than a wake.
    if s.links_sheet && (s.selected.is_none() || !s.compact()) {
        s.links_sheet = false;
    }
    // Math renders on a worker. The host's setup installed the waker that
    // wakes this window, and `changed` is true only when a render actually
    // finished since the last poll: then the rows that waited on it rebuild
    // with the new `math::version` and the equation replaces its source.
    if s.math.changed() {
        changed = true;
    }
    if s.image_tick() {
        changed = true;
    }
    if maybe_notice_xkb_fallback(s) {
        changed = true;
    }
    // #282: release a focused field before a mode switch's focus rescue can
    // hand the keyboard to a sidebar control. `blur_text` clears the app flags
    // too, so `is_typing` and F2/Delete cannot keep seeing the old field.
    if s.mode_blur_pending {
        s.mode_blur_pending = false;
        s.blur_text();
        tx.blur();
        changed = true;
    }
    // Per-note encryption (#133): an unlocked note that has been idle for
    // fifteen minutes is locked again here, before autosave can write its
    // plaintext buffer anywhere. The cleared editor is a visible change.
    if s.lock_session_tick(t) {
        changed = true;
    }
    // Board slice 6: the text editor commits once it loses the keyboard
    // (a click on the sidebar, a dialog), so it never strands Board keys.
    if s.board_text.is_some() && !s.board_text_field.focused {
        s.commit_board_text();
        changed = true;
    }
    // GK MF-B (#43): a board rename keeps the keyboard only while its field
    // is on screen.
    if s.board_rename_keep_on_screen() {
        changed = true;
    }
    // #73: a note-link prompt whose field lost the keyboard (a click on the
    // canvas, a dialog) closes instead of leaving an unfocused card behind.
    if s.board_note_link.is_some() && !s.board_note_link_field.focused {
        s.cancel_board_note_link();
        changed = true;
    }
    // Remember the open board for the next launch once a frame drew it; this
    // writes settings only, nothing on screen changes.
    s.board_shown_tick(tx);

    // M2: query-derived state (search highlight, in-note find matches) is
    // recomputed here, before this frame's commit, because the view only
    // borrows `State` and typing is committed after the key handler runs.
    if s.search_tick() {
        changed = true;
    }
    if s.find_tick() {
        changed = true;
    }
    if s.kanban_filter_tick() {
        changed = true;
    }
    if s.kanban_find_tick() {
        changed = true;
    }
    // native: drain a sync run's messages and status.
    #[cfg(feature = "native")]
    if s.poll_sync() {
        changed = true;
    }
    // android-sync: the same drain for the phone's Drive-only worker. Hooks
    // absent (desktop or web) means there is never a message.
    #[cfg(feature = "android-sync")]
    if s.poll_android_sync() {
        changed = true;
    }
    // native: a release check runs on a worker; apply its one outcome here so
    // the banner and settings change on the UI thread. It stays silent on
    // failure, so only a banner/state change wakes the window.
    #[cfg(feature = "native")]
    if s.poll_update() {
        changed = true;
    }
    // native: the explicit Update action downloads and installs on a worker;
    // land each phase and the one result here, on the UI thread.
    #[cfg(feature = "native")]
    if s.poll_self_update() {
        changed = true;
    }
    // native: a document converts on a worker; land the note here and keep the
    // window polling while a conversion or a queued document waits.
    #[cfg(feature = "native")]
    if s.poll_import() {
        changed = true;
    }
    #[cfg(feature = "native")]
    if s.import_busy() {
        tx.wake_after(crate::import_document::IMPORT_WAKE);
    }
    // native: OCR indexes image attachments on a worker; drain progress and
    // keep polling while a run or a model download is in flight.
    #[cfg(feature = "ocr")]
    if s.poll_ocr() {
        changed = true;
    }
    #[cfg(feature = "ocr")]
    if s.ocr_busy() {
        tx.wake_after(crate::ocr_index::OCR_WAKE);
    }
    // native: a hidden window (closed to the tray) only polls on a timer, so
    // keep checking while a run or sign-in is in flight; otherwise its result
    // and the tray's status row would wait for the window to show again.
    #[cfg(feature = "native")]
    if s.sync_busy() {
        tx.wake_after(SYNC_WAKE);
    }
    #[cfg(feature = "android-sync")]
    if s.android_sync_busy() {
        tx.wake_after(crate::android_sync::SYNC_WAKE);
    }
    // native: the tray's status row follows the sync status line. It is not
    // drawn in the window, so it never sets `changed`.
    #[cfg(feature = "native")]
    s.sync_tray();
    if s.complete_tick() {
        changed = true;
    }
    // v0.5: the palette highlights a row from its current list; keep the
    // selection valid after typing and scroll it into view.
    if s.palette_tick() {
        changed = true;
    }
    if let Some(key) = s.palette_take_reveal() {
        tx.scroll_into_view(key);
        changed = true;
    }

    // Watch first: an external edit to the dirty note must raise its conflict
    // before autosave gets a chance to report something less specific. The
    // watcher itself only touches metadata.
    if s.watch_tick(t) {
        changed = true;
    }

    // Omarchy: `omarchy-theme-set` rewrites the shared palette file; follow
    // the switch live without a restart.
    if s.omarchy_tick() {
        changed = true;
    }

    if s.dirty() {
        let since = *s.dirty_at.get_or_insert(t);
        if t - since >= s.autosave_delay() {
            let before_error = s.error.clone();
            let saved = s.save_now();
            // A save that reached disk flips the status bar from "Saving…"
            // to "Saved" and refreshes links; a new error replaces it with the
            // error text. A repeated save with no new result is invisible.
            if saved || s.error != before_error {
                changed = true;
            }
            if !saved && s.error.is_some() {
                // The write failed (dirty stays true). Back off for another
                // idle window instead of retrying — and reporting — every
                // frame until the user fixes the cause.
                s.dirty_at = Some(t);
            }
        }
    } else {
        s.dirty_at = None;
    }

    // Slice 7: boards another app changed, then autosave of the open board
    // (after the watcher, so a change on disk is flagged before a save).
    if s.board_watch_tick(t) {
        changed = true;
    }
    if s.board_autosave_tick(t) {
        changed = true;
    }
    // Kanban slice 7: the same for the Kanban page.
    if s.kanban_watch_tick(t) {
        changed = true;
    }
    if s.kanban_autosave_tick(t) {
        changed = true;
    }

    // Slice 7: a view change asked for a settings write; do it once the
    // view rests (one write per held key or stroke, not per event).
    s.settings_tick(t);

    // The delete burn plays where the node was and is gone after a short
    // life. Its slot data changes every frame it is alive, so report a change
    // and ask for the next frame instead of leaving a frozen ember on screen.
    if s.burn_tick(t) {
        changed = true;
    }
    if s.burn.is_some() {
        tx.wake_after(std::time::Duration::ZERO);
    }

    // #112: Focus mode holds the caret's line in the middle of the editor.
    // Asked for once per caret move, resolved from the layout this frame
    // commits, so a keystroke's new line is centred in the frame drawing it.
    if s.focus_centre_tick(tx) {
        changed = true;
    }

    // SAF-05: copy a dirty buffer to the XDG recovery file after a short idle.
    // This is invisible on screen, so it must not report a change.
    s.recovery_tick(t);
    // #38 review B2: the same for an unsaved board, after each change.
    // #40 recheck B1: the copy may still need a poll (typing at rest), and
    // slice 7 keeps the board watcher, autosave and settings write on time:
    // a resting window polls only at a wake it asked for.
    let recovery = s.board_recovery_poll(t);
    let kanban_recovery = s.kanban_recovery_poll(t);
    let wakes = [recovery, s.board_wake(t), kanban_recovery, s.kanban_wake(t)];
    if let Some(wake) = wakes.into_iter().flatten().min() {
        tx.wake_after(wake);
    }

    if s.mode == Mode::Board {
        // A fit, zoom or arrow-key pan eases over a few frames; ask for the
        // next frame only while that glide is in flight, so reduced motion
        // (which lands the camera at once) never wakes for it.
        if s.advance_board_camera() {
            changed = true;
        }
        if s.board_camera_gliding() {
            tx.wake_after(std::time::Duration::ZERO);
        }
    }
    if s.mode == Mode::Graph {
        // A node click or scope switch eases the camera over a few frames.
        // Ask for the next frame only while that glide is in flight, so
        // reduced motion (which lands the camera at once) never wakes for it.
        if s.advance_camera_glide() {
            changed = true;
        }
        // DES-03: `graph_step` honours `State::reduced_motion` (the same settle,
        // run in quiet batches with only its landing frame painted); pan, zoom
        // and the initial fit still work.
        let moved = s.graph_step();
        // #303: once the layout is cool and still, project the drawn card set
        // onto card spacing. It is an instant one-shot adjustment (not motion),
        // so it lands under reduced motion too, and it reports its own frame.
        let packed = s.graph_cards_tick(moved);
        if moved || packed {
            changed = true;
        }
        // A reduced-motion quiet settle is not painted while it runs, so heat
        // alone must not report a change, but the poll still has to come back
        // until it lands. Ask for the next frame while the settle or its card
        // pack is owed; a dormant graph asks for nothing.
        if s.graph_busy() {
            tx.wake_after(std::time::Duration::ZERO);
        }
        // Refit only when the layout moved, a card pack landed, or a fit is
        // pending. Heat alone (positions static) must not recompute bounds or
        // wake the view. A scope switch eases; entering the graph still fits at
        // once so the first frame (and snapshots) lands on the settled framing.
        // A reduced-motion quiet settle is deferred: its intermediate positions
        // are never painted, so the first fit has to use the batch's landing
        // frame instead of the overlapping seed spiral.
        let insets_changed = s.graph_fit_insets() != s.graph_fit_inset_applied;
        if s.auto_fit
            && !s.graph_quiet_settling()
            && (moved || packed || s.needs_fit || insets_changed)
        {
            let fit_changed = if s.smooth_fit {
                s.refit_glide()
            } else {
                s.refit()
            };
            if fit_changed {
                changed = true;
            }
        }
        // A glide can also start in the refit block above (an inset change
        // while smooth_fit is on); wake for it after that block.
        if s.camera_gliding() {
            tx.wake_after(std::time::Duration::ZERO);
        }
    }
    // Rune merges this tx into the same frame as `on_key` (#2406): a snap
    // would suppress the chrome transitions a Focus key just started.
    if changed && !s.focus_animating {
        tx.instant();
    }
    s.focus_animating = false;
    changed
}

/// If the X11 path fell back because libxkbcommon-x11 never loaded, tell the
/// user on the status bar. `warn!` is silent in Muninn, so this is the
/// in-app counterpart of the stderr line from the vendored winit fallback.
///
/// The flag is set by that fallback (copied onto [`State`] by the desktop
/// app). A `/proc/self/maps` heuristic is not used: native Wayland never
/// loads `libxkbcommon-x11`, and `DISPLAY` is set on most Wayland desktops
/// because of XWayland, so that check fired on every working Wayland session.
/// An XKB-extension setup failure does not set the flag, so it stays on
/// stderr only.
fn maybe_notice_xkb_fallback(s: &mut State) -> bool {
    if s.xkb_fallback_notice_shown {
        return false;
    }
    if s.notice.is_some() {
        // Another notice is visible: do not consume the chance to show the
        // real fallback once that notice clears.
        return false;
    }
    if !s.xkb_x11_keyboard_unavailable {
        return false;
    }
    s.notice = Some(muninn_i18n::xkb_keyboard_unavailable());
    s.xkb_fallback_notice_shown = true;
    true
}

#[cfg(all(test, feature = "native", target_os = "linux"))]
mod xkb_notice_tests {
    use super::maybe_notice_xkb_fallback;
    use crate::State;
    use muninn_core::testing::TempVault;

    fn state() -> (TempVault, State) {
        let tmp = TempVault::new(&[("Note.md", "# Note\n\n")]);
        let s =
            State::with_state_home(tmp.path().to_path_buf(), tmp.path().with_extension("state"));
        (tmp, s)
    }

    #[test]
    fn notice_is_not_shown_unless_the_winit_fallback_flag_is_set() {
        let (_tmp, mut s) = state();
        assert!(!maybe_notice_xkb_fallback(&mut s));
        assert!(s.notice.is_none());
        assert!(!s.xkb_fallback_notice_shown);
    }

    #[test]
    fn notice_waits_if_another_notice_is_showing() {
        let (_tmp, mut s) = state();
        s.xkb_x11_keyboard_unavailable = true;
        s.notice = Some("already busy".to_owned());
        assert!(!maybe_notice_xkb_fallback(&mut s));
        assert_eq!(s.notice.as_deref(), Some("already busy"));
        assert!(
            !s.xkb_fallback_notice_shown,
            "the try-once guard must not be consumed while another notice is showing"
        );

        s.notice = None;
        assert!(maybe_notice_xkb_fallback(&mut s));
        let expected = muninn_i18n::xkb_keyboard_unavailable();
        assert_eq!(s.notice.as_deref(), Some(expected.as_str()));
        assert!(s.xkb_fallback_notice_shown);

        // Already shown: do not resurrect the notice after it is dismissed.
        s.notice = None;
        assert!(!maybe_notice_xkb_fallback(&mut s));
        assert!(s.notice.is_none());
    }
}
