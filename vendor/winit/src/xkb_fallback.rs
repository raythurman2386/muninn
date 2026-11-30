//! Process-wide flag set when the X11 backend could not load libxkbcommon-x11
//! and fell back instead of panicking. Muninn reads this to show an in-app
//! notice; a maps heuristic is not used, because native Wayland never loads
//! the `-x11` module even when the keyboard works.

use std::sync::atomic::{AtomicBool, Ordering};

static XKB_X11_KEYBOARD_UNAVAILABLE: AtomicBool = AtomicBool::new(false);

/// Whether the X11 backend fell back because `libxkbcommon-x11` could not be
/// loaded. Always `false` until that fallback runs in this process.
pub fn xkb_x11_keyboard_unavailable() -> bool {
    XKB_X11_KEYBOARD_UNAVAILABLE.load(Ordering::Relaxed)
}

pub(crate) fn note_libxkbcommon_x11_unavailable() {
    XKB_X11_KEYBOARD_UNAVAILABLE.store(true, Ordering::Relaxed);
}

#[cfg(test)]
pub(crate) fn reset_for_test() {
    XKB_X11_KEYBOARD_UNAVAILABLE.store(false, Ordering::Relaxed);
}
