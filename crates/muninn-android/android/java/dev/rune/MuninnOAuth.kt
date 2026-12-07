package dev.rune

import android.content.Context
import android.content.Intent
import android.system.Os
import java.io.File
import java.io.FileOutputStream

/**
 * Muninn: the custom-scheme OAuth redirect handshake with Rust.
 *
 * The public Android OAuth client has no secret and cannot use a loopback
 * listener, so Google sends the browser back to
 * `[REDIRECT_SCHEME]:/oauth2redirect`. `RuneActivity` is `singleTop`, and this
 * object writes the whole redirect URI to `files/muninn-oauth/redirect.txt`;
 * `crates/muninn-android/src/oauth.rs` polls that file, checks the OAuth
 * `state` and writes `result.txt` once the code exchange is done.
 *
 * Own these constants together with `ANDROID_REDIRECT_SCHEME` and
 * `REDIRECT_PATH` in Rust and the intent filter in `AndroidManifest.xml`.
 * Only this package can write app-private files, but the state check in Rust
 * is what makes a stale or forged answer harmless.
 */
object MuninnOAuth {
    /** Must match `ANDROID_REDIRECT_SCHEME` in `src/clients.rs`. */
    const val REDIRECT_SCHEME: String =
        "com.googleusercontent.apps.39034215624-5eh3qto7g11571gj713u26de8su27nuq"

    private const val REDIRECT_PATH = "/oauth2redirect"
    private const val DIR = "muninn-oauth"
    private const val REDIRECT_FILE = "redirect.txt"
    private const val MODE_DIR = 0x1C0 // 0700
    private const val MODE_FILE = 0x180 // 0600

    /**
     * Stage `intent.data` for the waiting sign-in, if it is our redirect.
     *
     * The URI carries `state` and a short-lived code, so it is never logged.
     * A write failure only lets the sign-in time out; it never crashes the
     * activity.
     */
    fun deliver(context: Context, intent: Intent?) {
        val data = intent?.data ?: return
        if (data.scheme != REDIRECT_SCHEME || data.path != REDIRECT_PATH) return
        val dir = File(context.filesDir, DIR)
        val file = File(dir, REDIRECT_FILE)
        val temporary = File(dir, "$REDIRECT_FILE.tmp")
        try {
            if (!dir.exists() && !dir.mkdirs()) return
            Os.chmod(dir.absolutePath, MODE_DIR)
            // Write, fsync, chmod, then rename: Rust can never observe a
            // partial answer, and even the temporary file is owner-only.
            FileOutputStream(temporary).use { out ->
                out.write(data.toString().toByteArray(Charsets.UTF_8))
                out.fd.sync()
            }
            Os.chmod(temporary.absolutePath, MODE_FILE)
            if (!temporary.renameTo(file)) return
            Os.chmod(file.absolutePath, MODE_FILE)
        } catch (_: Exception) {
            // Sign-in times out; nothing here may crash the activity.
        } finally {
            if (temporary.exists()) temporary.delete()
        }
    }
}
