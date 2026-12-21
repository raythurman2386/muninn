package dev.rune

/**
 * Muninn: Android lifecycle hand-off to the Rust host (#513).
 *
 * Android can stop and kill a backgrounded process without calling
 * `onDestroy`, so `RuneView.onPause`/`RuneView.onStop` ask the Rust host to
 * run the existing close-path flush (`State::flush_before_quit`) before frames
 * stop. [requestFlush] sets a process-wide flag in
 * `crates/muninn-android/src/jni.rs`; `muninn-android::poll` drains it on the
 * synchronous frame and saves the open note, board, Kanban and settings.
 *
 * The call is best-effort: if the library is not loaded or the JNI lookup
 * fails, backgrounding still proceeds instead of crashing the activity.
 */
object MuninnLifecycle {
    /** Called by [RuneView] before pausing; sets the Rust host's flush flag. */
    fun requestFlush() {
        runCatching { nativeRequestFlush() }
    }

    /**
     * `MuninnLifecycle.nativeRequestFlush(): void`
     *
     * Rust sets an `AtomicBool` that `muninn-android::poll` swaps false and
     * treats as a request to run `State::flush_before_quit()`.
     */
    @JvmStatic
    private external fun nativeRequestFlush()
}
