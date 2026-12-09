package dev.rune

import android.app.Activity
import android.content.Intent
import android.content.IntentSender
import android.os.SystemClock
import java.lang.ref.WeakReference
import com.google.android.gms.auth.api.identity.AuthorizationRequest
import com.google.android.gms.auth.api.identity.AuthorizationResult
import com.google.android.gms.auth.api.identity.Identity
import com.google.android.gms.common.ConnectionResult
import com.google.android.gms.common.api.ApiException
import com.google.android.gms.common.api.Scope

/**
 * Muninn: Google Identity Services authorization on Android.
 *
 * Uses Play services' `AuthorizationClient` instead of a browser redirect.
 * Google matches the installed app to its Android OAuth client by package name
 * (`com.muninn.android`) and signing certificate SHA-1, so this code passes no
 * client id, no redirect URI and no client secret. `authorize` returns the
 * access token on-device; when Google needs consent it returns a
 * `PendingIntent`, which [RuneActivity] launches with
 * `startIntentSenderForResult` and routes back through [onActivityResult].
 *
 * The token goes straight to Rust through [nativeInstallAccessToken]; it is
 * never logged, written to a file or placed in an Intent. Failures (cancel,
 * missing/outdated Play services, `DEVELOPER_ERROR`, no network) become a
 * readable status in Rust that the Sync tab renders; nothing here crashes the
 * activity, and a failed attempt can be retried.
 *
 * The scope is the value of the server client's `DriveScopes.DRIVE_APPDATA`
 * constant. The Android Play services artifacts do not ship that class; a
 * `com.google.android.gms.common.api.Scope` with the same string is the
 * supported spelling. See `vendor/aar/README.md`.
 */
object MuninnAuthorization {
    /** Request code for the consent `PendingIntent`. */
    const val REQUEST_CODE: Int = 0x5256

    /**
     * The running activity, kept weakly. Rust calls [requestFromNative] from a
     * sync worker; the consent screen and its result need the activity, but
     * the worker must not keep it alive after a configuration change.
     */
    private var activityRef: WeakReference<Activity>? = null

    /** Whether the native side holds this object and can call back into it. */
    private var bridgeInstalled: Boolean = false

    private const val DRIVE_APPDATA_SCOPE: String =
        "https://www.googleapis.com/auth/drive.appdata"

    /**
     * `AuthorizationResult` carries no expiry and the access token is opaque
     * (`ya29...`), so assume Google's usual one hour minus a safety margin.
     * Android reauthorizes before this instant rather than refreshing mid-run.
     */
    private const val TOKEN_LIFETIME_MILLIS: Long = 55L * 60L * 1000L

    /**
     * A consent screen the user left alone should not block a retry forever.
     *
     * Invariant: every path that refuses a request must call [fail] so the
     * waiting Rust worker aborts at once instead of waiting out its own
     * timeout. A silent return is only acceptable from a callback that has no
     * waiter (the user dismissed an old consent screen).
     */
    private const val IN_FLIGHT_TIMEOUT_MILLIS: Long = 5L * 60L * 1000L

    @Volatile
    private var inFlightSince: Long = 0L

    /**
     * One id per started attempt; a Task/consent callback that belongs to a
     * superseded attempt must not fail the attempt the person is waiting on.
     * Written only from the UI thread (see [authorize]).
     */
    @Volatile
    private var attemptId: Long = 0L

    /** The attempt whose consent screen is open, or 0 when none is. */
    @Volatile
    private var consentAttempt: Long = 0L

    /**
     * Register the activity and hand Rust a handle to this bridge.
     *
     * Called once from [RuneActivity.onCreate], before Rune's native init, so
     * the sync worker can ask for authorization through
     * [nativeInstallBridge] instead of a launch intent.
     */
    fun install(activity: Activity) {
        activityRef = WeakReference(activity)
        if (!bridgeInstalled) {
            bridgeInstalled = runCatching { nativeInstallBridge(this) }.getOrDefault(false)
        }
    }

    /**
     * The registered activity, but only if it can still host a consent screen.
     * Resolving it at use time (never capturing it in a Task listener) keeps a
     * destroyed activity from being retained or asked to start an intent.
     */
    private fun liveActivity(): Activity? {
        val activity = activityRef?.get() ?: return null
        return activity.takeUnless { it.isFinishing || it.isDestroyed }
    }

    /**
     * Entry point Rust calls through JNI. The worker runs off the UI thread,
     * so move the actual request onto the activity's thread; Play services
     * returns silently when the grant is still valid or opens its consent
     * screen when it is not.
     */
    fun requestFromNative() {
        val activity = liveActivity()
        if (activity == null) {
            fail("Google sign-in needs the app window; reopen Muninn and try again.")
            return
        }
        activity.runOnUiThread {
            // Reset on the UI thread, where authorize() sets and reads it, so a
            // native request cannot race a callback clearing the same marker.
            // A deliberate new native request outranks a stale in-flight marker:
            // Rust only calls this after `begin_attempt`, which is a fresh wait.
            inFlightSince = 0L
            authorize(activity)
        }
    }

    /** Ask Play services for a Drive app-data token, resolving consent if needed. */
    fun authorize(activity: Activity) {
        val now = SystemClock.elapsedRealtime()
        if (inFlightSince != 0L && now - inFlightSince < IN_FLIGHT_TIMEOUT_MILLIS) {
            // Never return silently: Rust owns a worker blocked on this
            // attempt, and only fail() wakes it before the backstop timeout.
            fail("Google sign-in is already in progress; finish it, or wait a moment and try again.")
            return
        }
        inFlightSince = now
        // UI thread only, like the rest of authorize(). The listener below must
        // not hold the Activity: resolve it again when the answer arrives.
        val attempt = ++attemptId

        val request = try {
            AuthorizationRequest.builder()
                .setRequestedScopes(listOf(Scope(DRIVE_APPDATA_SCOPE)))
                .build()
        } catch (_: Throwable) {
            fail("Could not build the Google authorization request.")
            return
        }

        try {
            // Context overload, not the Activity overload: the Activity form
            // registers a connectionless lifecycle helper and makes Play
            // services load androidx.fragment.app.FragmentActivity, which a
            // Rune host (plain android.app.Activity) does not ship. Context
            // returns the same consent PendingIntent, which we launch from the
            // Activity below.
            Identity.getAuthorizationClient(activity.applicationContext)
                .authorize(request)
                .addOnSuccessListener { result ->
                    // A result from a superseded attempt has no waiter: the
                    // newer request's own answer owns the bridge.
                    if (attempt != attemptId) return@addOnSuccessListener
                    try {
                        resolveOrDeliver(result)
                    } catch (error: Throwable) {
                        failIfCurrent(attempt, describe(error))
                    }
                }
                .addOnFailureListener { error -> failIfCurrent(attempt, describe(error)) }
        } catch (error: Throwable) {
            // Catch Throwable, not Exception: a missing optional Play services
            // class arrives as NoClassDefFoundError, and stage 9a's contract is
            // a readable retryable state rather than a process crash. The
            // class name (and a linkage error's missing-class message) is the
            // diagnostic; it never contains token material.
            fail(unavailable(error))
        }
    }

    /**
     * Route the consent screen's result back into Play services.
     *
     * Returns true when [requestCode] belongs to authorization, so
     * [RuneActivity] can keep its document-picker handling separate.
     */
    fun onActivityResult(
        activity: Activity,
        requestCode: Int,
        resultCode: Int,
        data: Intent?,
    ): Boolean {
        if (requestCode != REQUEST_CODE) return false
        // The consent screen belongs to the attempt that opened it; if a newer
        // request superseded it, its own callback owns the state now.
        val attempt = consentAttempt.also { consentAttempt = 0L }
        if (attempt != 0L && attempt != attemptId) {
            return true
        }
        val owner = if (attempt != 0L) attempt else attemptId
        if (data == null) {
            // A refusal with no Intent is the user backing out of the consent
            // screen. Anything that carries an Intent still goes through Play
            // services below: it may hold a real ApiException (for example
            // UNREGISTERED_ON_API_CONSOLE), which must not be reported as a
            // cancel.
            if (resultCode != Activity.RESULT_OK) {
                failIfCurrent(owner, "Google sign-in was cancelled.")
            } else {
                failIfCurrent(owner, "Google sign-in returned no result; try again.")
            }
            return true
        }
        val result = try {
            Identity.getAuthorizationClient(activity.applicationContext)
                .getAuthorizationResultFromIntent(data)
        } catch (error: Throwable) {
            // A refusal that still carried an Intent can surface as a
            // non-ApiException. Keep it a cancel instead of the generic
            // describe() copy; ApiExceptions still name their real cause.
            if (resultCode != Activity.RESULT_OK && error !is ApiException) {
                failIfCurrent(owner, "Google sign-in was cancelled.")
            } else {
                failIfCurrent(owner, describe(error))
            }
            return true
        }
        deliver(result)
        return true
    }

    private fun resolveOrDeliver(result: AuthorizationResult) {
        // Resolve now, not when the request started: a rotation may have
        // destroyed the activity that was registered at authorize() time.
        val activity = liveActivity()
        if (activity == null) {
            fail("Google sign-in needs the app window; reopen Muninn and try again.")
            return
        }
        if (!result.hasResolution()) {
            deliver(result)
            return
        }
        val pending = result.pendingIntent
        if (pending == null) {
            fail("Google returned no consent screen to open.")
            return
        }
        try {
            @Suppress("DEPRECATION")
            consentAttempt = attemptId
            activity.startIntentSenderForResult(
                pending.intentSender,
                REQUEST_CODE,
                null,
                0,
                0,
                0,
            )
        } catch (_: IntentSender.SendIntentException) {
            consentAttempt = 0L
            fail("Could not open the Google consent screen.")
        } catch (_: Throwable) {
            consentAttempt = 0L
            fail("Could not open the Google consent screen.")
        }
    }

    private fun deliver(result: AuthorizationResult) {
        val token = result.accessToken
        if (token.isNullOrEmpty()) {
            fail("Google returned no access token.")
            return
        }
        val expiresAtMillis = System.currentTimeMillis() + TOKEN_LIFETIME_MILLIS
        val accepted = try {
            nativeInstallAccessToken(token, expiresAtMillis)
        } catch (_: Throwable) {
            false
        }
        inFlightSince = 0L
        if (!accepted) {
            fail("The app could not hold the Google token; try again.")
        }
    }

    /** Report a failure only when it belongs to the newest attempt. */
    private fun failIfCurrent(attempt: Long, detail: String) {
        if (attempt != attemptId) return
        fail(detail)
    }

    private fun fail(detail: String) {
        inFlightSince = 0L
        // Rust owns the durable status the Sync tab renders; keep the bridge
        // token-free and silent, with no transient toast to duplicate it.
        runCatching { nativeAuthorizationFailed(detail) }
    }

    private fun unavailable(error: Throwable): String {
        val detail = if (error is LinkageError) error.message else null
        val reason = detail?.takeIf { it.isNotBlank() } ?: error.javaClass.simpleName
        return "Google Play services is unavailable for sign-in ($reason)."
    }

    private fun describe(error: Throwable): String {
        if (error !is ApiException) {
            return "Google sign-in failed; try again."
        }
        return when (error.statusCode) {
            ConnectionResult.DEVELOPER_ERROR ->
                "Google Play services rejected the app (DEVELOPER_ERROR); check the package and signing certificate."
            ConnectionResult.SERVICE_MISSING,
            ConnectionResult.SERVICE_DISABLED,
            ConnectionResult.SERVICE_INVALID ->
                "Google Play services is missing, disabled or invalid on this device."
            ConnectionResult.SERVICE_VERSION_UPDATE_REQUIRED,
            ConnectionResult.SERVICE_UPDATING ->
                "Google Play services is out of date; update it and try again."
            ConnectionResult.NETWORK_ERROR ->
                "Google sign-in needs a network connection; try again."
            ConnectionResult.INTERNAL_ERROR -> {
                // Status 8 carries Google's own diagnostic, including
                // `UNREGISTERED_ON_API_CONSOLE` when this package and signing
                // certificate are not registered for the Android OAuth
                // client. Keep the message so Rust can classify it and the
                // Sync tab can show the raw cause.
                val message = error.message?.takeIf { it.isNotBlank() } ?: "no detail"
                "Google sign-in failed (code 8, INTERNAL_ERROR): $message"
            }
            ConnectionResult.CANCELED ->
                "Google sign-in was cancelled."
            else ->
                "Google sign-in failed (code ${error.statusCode}); try again."
        }
    }

    /**
     * `MuninnAuthorization.nativeInstallBridge(MuninnAuthorization): boolean`
     *
     * Rust keeps one global reference to this object and calls
     * [requestFromNative] on it. Repeat installs are harmless.
     */
    @JvmStatic
    private external fun nativeInstallBridge(bridge: MuninnAuthorization): Boolean

    /**
     * `MuninnAuthorization.nativeInstallAccessToken(String, long): boolean`
     *
     * Rust copies the token into a zeroizing process-wide holder. A `false`
     * means the token was empty, too large or already expired, or JNI failed;
     * the caller turns that into a retryable status.
     */
    @JvmStatic
    private external fun nativeInstallAccessToken(
        accessToken: String,
        expiresAtMillis: Long,
    ): Boolean

    /** `MuninnAuthorization.nativeAuthorizationFailed(String)`: token-free status. */
    @JvmStatic
    private external fun nativeAuthorizationFailed(detail: String)
}
