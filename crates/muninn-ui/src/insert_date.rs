//! The Insert date and Insert time commands (#433).
//!
//! Both commands write the configured date or time at the caret of the open
//! note, as one undo step, and leave the editor focused. The format and the
//! names come from Settings › Editor ([`muninn_core::InsertDateSettings`]);
//! an empty name string follows the app language.
//!
//! The clock is the host's: a browser has no `std` wall clock, so it reads the
//! registered state home's `Date.now()` (the same source the recovery stamps
//! use). Every other host reads `SystemTime`. Rust has no time-zone API, so
//! Rune's `LocalTime` turns the epoch into local fields, exactly as the Kanban
//! date picker does.

use crate::{Mode, State};

/// The Insert date chord as this platform labels it. A browser tab has no
/// chord: Ctrl/Cmd+Shift+D is a browser global, so the palette action is the
/// only way in on wasm32.
#[cfg(target_arch = "wasm32")]
pub const INSERT_DATE_CHORD: &str = "";
#[cfg(not(target_arch = "wasm32"))]
pub const INSERT_DATE_CHORD: &str = if cfg!(target_os = "macos") {
    "⇧⌘D"
} else {
    "Ctrl+Shift+D"
};

/// The Insert time chord as this platform labels it. A browser tab has no
/// chord: Ctrl/Cmd+Shift+T is a browser global, so the palette action is the
/// only way in on wasm32.
#[cfg(target_arch = "wasm32")]
pub const INSERT_TIME_CHORD: &str = "";
#[cfg(not(target_arch = "wasm32"))]
pub const INSERT_TIME_CHORD: &str = if cfg!(target_os = "macos") {
    "⇧⌘T"
} else {
    "Ctrl+Shift+T"
};

/// Unix milliseconds from the host's wall clock.
///
/// On wasm32 the registered state home answers from `Date.now()`; if the state
/// home failed to mount, the browser clock is still available directly, so a
/// writable OPFS vault does not insert 1970. Elsewhere `SystemTime` does. A
/// clock before 1970 or an unrepresentable value maps to zero, the same
/// harmless fallback the Kanban clock uses.
#[must_use]
pub fn now_epoch_ms() -> i64 {
    #[cfg(target_arch = "wasm32")]
    {
        let millis = match crate::state_home::registered() {
            Some(home) => home.now_secs().saturating_mul(1000),
            None => {
                let now = js_sys::Date::now();
                if now.is_finite() && now >= 0.0 {
                    now as u64
                } else {
                    0
                }
            }
        };
        i64::try_from(millis).unwrap_or(i64::MAX)
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |elapsed| {
                i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX)
            })
    }
}

/// Insert today's date at the caret.
pub fn insert_date(s: &mut State) {
    let Some((date, _)) = prepare(s) else {
        return;
    };
    let text = s.settings.insert_dates.date_text(date);
    insert_stamp(s, &text);
}

/// Insert the current time at the caret.
pub fn insert_time(s: &mut State) {
    let Some((_, time)) = prepare(s) else {
        return;
    };
    let text = s.settings.insert_dates.time_text(time);
    insert_stamp(s, &text);
}

/// The note commands are available: a readable selected note, and a note mode.
///
/// Preview switches to Write first. Graph, Board and Kanban have no Write
/// buffer on screen, so the commands do nothing there. Settings is a page over
/// Write, so it closes before the text lands.
fn prepare(s: &mut State) -> Option<(muninn_core::CivilDate, muninn_core::CivilTime)> {
    let readable = s
        .selected
        .and_then(|id| s.vault.notes.get(id))
        .is_some_and(|note| note.readable_source().is_some());
    if !readable {
        return None;
    }
    match s.mode {
        Mode::Preview => s.set_mode(Mode::Editor),
        Mode::Editor => {}
        Mode::Graph | Mode::Board | Mode::Kanban => return None,
    }
    if s.settings_open {
        s.close_settings();
    }
    // #439: the vault index is a page over the note; the timestamp lands in
    // the note behind it, which has to be the visible page again.
    if s.vault_index_open {
        s.close_vault_index();
    }
    Some(crate::kanban_dates::local_now())
}

/// Write `text` at the caret as one undo step and hand the keyboard back to
/// the editor. The open Find bar re-reads the note so its matches include the
/// new text.
pub fn insert_stamp(s: &mut State, text: &str) {
    let caret = s.editor.focus.min(s.editor.text.len());
    s.editor.set_caret(caret);
    s.editor.insert(text);
    s.dirty_at.get_or_insert(s.now);
    s.focus_editor();
    s.find_tick();
}

impl State {
    /// Persist the Insert date format. The field keeps exactly what was typed;
    /// a blank format falls back when the command writes.
    pub fn set_insert_date_format(&mut self, format: &str) {
        self.settings.insert_dates.date_format = format.to_owned();
        self.save_settings_soon();
    }

    /// Persist the Insert time format.
    pub fn set_insert_time_format(&mut self, format: &str) {
        self.settings.insert_dates.time_format = format.to_owned();
        self.save_settings_soon();
    }

    /// Persist the seven weekday names, Sunday first.
    pub fn set_insert_weekday_names(&mut self, names: &str) {
        self.settings.insert_dates.weekday_names = names.to_owned();
        self.save_settings_soon();
    }

    /// Persist the twelve month names, January first.
    pub fn set_insert_month_names(&mut self, names: &str) {
        self.settings.insert_dates.month_names = names.to_owned();
        self.save_settings_soon();
    }
}
