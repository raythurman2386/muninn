package dev.rune

import android.app.Activity
import android.content.ActivityNotFoundException
import android.content.Intent
import android.content.pm.PackageManager
import android.content.res.Configuration
import android.graphics.Color
import android.graphics.drawable.ColorDrawable
import android.os.Build
import android.os.Bundle
import android.util.Log
import android.view.View
import android.view.Window
import android.view.WindowManager
import android.widget.FrameLayout
import android.window.OnBackInvokedCallback
import android.window.OnBackInvokedDispatcher

/**
 * Default [Activity] hosting a full-screen edge-to-edge [RuneView].
 *
 * Reads the Rust shared library name from activity manifest meta-data `dev.rune.lib_name`
 * (defaulting to `rune_app`), requests [Window.FEATURE_NO_TITLE] so no system action bar covers
 * the edge-to-edge surface even when an app omits a `NoActionBar` theme, configures
 * `SOFT_INPUT_ADJUST_NOTHING` so soft keyboards report [dev.rune.RuneView] IME overlap without
 * resizing the layout viewport, forwards dark mode and lifecycle events, and delegates Back
 * presses to Rune (as `Key::Escape`). When Back is unconsumed, task-root activities move to the
 * back (preserving app state across launcher re-entry) while non-root activities finish.
 */
open class RuneActivity : Activity() {

    protected lateinit var runeView: RuneView
        private set

    private var lastDark: Boolean = false
    private var backCallback: Any? = null
    private var pendingPickRequestId: Long? = null

    /** Override to supply the Rust cdylib name without manifest meta-data. */
    protected open fun nativeLibraryName(): String {
        @Suppress("DEPRECATION")
        val info = packageManager.getActivityInfo(componentName, PackageManager.GET_META_DATA)
        return info.metaData?.getString(META_LIB_NAME) ?: DEFAULT_LIB_NAME
    }

    private fun isDark(config: Configuration): Boolean {
        return (config.uiMode and Configuration.UI_MODE_NIGHT_MASK) == Configuration.UI_MODE_NIGHT_YES
    }

    @Suppress("DEPRECATION")
    private fun configureEdgeToEdge() {
        window.setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_ADJUST_NOTHING)
        if (Build.VERSION.SDK_INT >= 30) {
            window.setDecorFitsSystemWindows(false)
        } else {
            window.decorView.systemUiVisibility = (
                View.SYSTEM_UI_FLAG_LAYOUT_STABLE
                    or View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN
                    or View.SYSTEM_UI_FLAG_LAYOUT_HIDE_NAVIGATION
                )
        }
        window.statusBarColor = Color.TRANSPARENT
        window.navigationBarColor = Color.TRANSPARENT
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        requestWindowFeature(Window.FEATURE_NO_TITLE)
        configureEdgeToEdge()
        // Muninn patch: paint the saved theme's surface before Rune's first
        // frame so launch does not flash a fixed black/white window. Never set
        // this on the SurfaceView itself: its background draws over the GPU
        // surface and hides the whole UI.
        window.setBackgroundDrawable(ColorDrawable(MuninnLaunchTheme.surfaceColor(this)))
        lastDark = isDark(resources.configuration)
        // Muninn patch: the GPU surface is black until Rune's first frame.
        // Cover it with the saved theme's surface in the window layer, then
        // remove the cover once that frame has been submitted.
        val container = FrameLayout(this)
        container.foreground = ColorDrawable(MuninnLaunchTheme.surfaceColor(this))
        // Muninn patch: the OAuth client is public, but the credential store
        // needs the Keystore-held data key installed in the Rust process.
        // install() loads the native library itself, so do this BEFORE the
        // RuneView constructor triggers nativeInit: init() captures the
        // credential store once, and a later key would leave every Connect
        // with "credentials unavailable". A Keystore failure means "signed
        // out, sign in again" — never a crash or a stopped note UI.
        runCatching { MuninnKeystore.install(this) }
        runeView = RuneView(this, nativeLibraryName())
        // Two vsyncs: `nativeFrame` only queues the GPU work, so give the
        // compositor a beat before uncovering the surface. `onFirstFrame`
        // fires on the second drawn frame, not on a no-draw tick.
        runeView.onFirstFrame = {
            container.postDelayed({ container.foreground = null }, 32)
        }
        // Safety net: never leave the cover in place if frames stop.
        runeView.postDelayed({ container.foreground = null }, 400)
        runeView.onDocumentPick = { requestId, intent ->
            launchDocumentPicker(requestId, intent)
        }
        container.addView(runeView)
        setContentView(container)
        actionBar?.hide()

        if (Build.VERSION.SDK_INT >= 33) {
            val cb = OnBackInvokedCallback {
                if (!runeView.handleBack()) {
                    onUnhandledBack()
                }
            }
            backCallback = cb
            onBackInvokedDispatcher.registerOnBackInvokedCallback(
                OnBackInvokedDispatcher.PRIORITY_DEFAULT,
                cb,
            )
        }

        handleMuninnIntent(intent)
    }

    /**
     * Muninn patch: a `singleTop` launch reuses the running activity, where a
     * stage-9a authorization trigger arrives. Google's answer now comes back
     * through `startIntentSenderForResult`, not a custom-scheme intent, so
     * nothing here writes redirect files.
     */
    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        handleMuninnIntent(intent)
    }

    /** Stage 9a test/entry hook for the Play services authorization bridge. */
    private fun handleMuninnIntent(intent: Intent?) {
        if (intent?.action != MuninnAuthorization.ACTION_AUTHORIZE_DRIVE) return
        // Resolving the GMS types can throw NoClassDefFoundError on a device
        // without Play services. The bridge's contract is a readable state and
        // a retry, never a crash in the note UI.
        runCatching { MuninnAuthorization.authorize(this) }
            .onFailure { logAuthorizationUnavailable(it) }
    }

    /**
     * Token-free diagnostic for a bridge failure. Only the exception class is
     * logged: a message could in principle carry request material.
     */
    private fun logAuthorizationUnavailable(error: Throwable) {
        Log.w("Muninn", "Google authorization unavailable: ${error.javaClass.name}")
    }

    override fun onResume() {
        super.onResume()
        runeView.onResume()
    }

    override fun onPause() {
        runeView.onPause()
        super.onPause()
    }

    override fun onConfigurationChanged(newConfig: Configuration) {
        super.onConfigurationChanged(newConfig)
        val dark = isDark(newConfig)
        if (dark != lastDark) {
            lastDark = dark
            runeView.onDarkModeChanged(dark)
        }
    }

    /** Starts a Storage Access Framework picker intent on behalf of [runeView]. */
    @Suppress("DEPRECATION")
    protected open fun launchDocumentPicker(requestId: Long, intent: Intent) {
        pendingPickRequestId = requestId
        try {
            startActivityForResult(intent, REQUEST_CODE_DOCUMENT_PICK)
        } catch (e: ActivityNotFoundException) {
            pendingPickRequestId = null
            runeView.deliverDocumentPickError(
                requestId,
                e.message ?: "no Android document picker activity is available",
            )
        } catch (e: SecurityException) {
            pendingPickRequestId = null
            runeView.deliverDocumentPickError(
                requestId,
                e.message ?: "permission denied launching Android document picker",
            )
        }
    }

    @Suppress("DEPRECATION")
    @Deprecated("Deprecated in Android 11; used to keep dev.rune free of AndroidX dependencies.")
    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        // Same linkage guard as the launch path: resolving the authorization
        // result types must not take the activity down on a bare device.
        val authorizationHandled = runCatching {
            MuninnAuthorization.onActivityResult(this, requestCode, resultCode, data)
        }
            .onFailure { logAuthorizationUnavailable(it) }
            .getOrDefault(false)
        if (authorizationHandled) {
            return
        }
        if (requestCode == REQUEST_CODE_DOCUMENT_PICK) {
            val requestId = pendingPickRequestId
            pendingPickRequestId = null
            if (requestId != null) {
                runeView.onDocumentPickActivityResult(requestId, resultCode, data)
                return
            }
        }
        super.onActivityResult(requestCode, resultCode, data)
    }

    /**
     * Called when Rune did not consume a Back press.
     *
     * Matches Android 12+'s root-activity Back behaviour: moves a task-root activity to the back
     * so the activity, [runeView], and Rust app state survive returning from the launcher, and
     * finishes non-root activities (or falls back to [finish] if the task cannot be moved).
     */
    protected open fun onUnhandledBack() {
        if (isTaskRoot && moveTaskToBack(true)) {
            return
        }
        finish()
    }

    @Suppress("DEPRECATION")
    @Deprecated("Deprecated in Android 13; kept for API < 33 fallback.")
    override fun onBackPressed() {
        if (!runeView.handleBack()) {
            onUnhandledBack()
        }
    }

    override fun onDestroy() {
        if (Build.VERSION.SDK_INT >= 33) {
            (backCallback as? OnBackInvokedCallback)?.let { cb ->
                onBackInvokedDispatcher.unregisterOnBackInvokedCallback(cb)
            }
            backCallback = null
        }
        runeView.onDestroy()
        super.onDestroy()
    }

    companion object {
        const val META_LIB_NAME: String = "dev.rune.lib_name"
        const val DEFAULT_LIB_NAME: String = "rune_app"
        private const val REQUEST_CODE_DOCUMENT_PICK: Int = 0x5255
    }
}
