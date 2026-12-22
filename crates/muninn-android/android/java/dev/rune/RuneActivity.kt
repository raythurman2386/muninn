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
import android.view.WindowInsetsController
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
    private var coverContainer: FrameLayout? = null
    private val removeCoverAfterFrame = Runnable { coverContainer?.foreground = null }
    private val removeCoverFallback = Runnable { coverContainer?.foreground = null }

    /** Override to supply the Rust cdylib name without manifest meta-data. */
    protected open fun nativeLibraryName(): String {
        @Suppress("DEPRECATION")
        val info = packageManager.getActivityInfo(componentName, PackageManager.GET_META_DATA)
        return info.metaData?.getString(META_LIB_NAME) ?: DEFAULT_LIB_NAME
    }

    /**
     * The view once [onCreate] has built it. Lifecycle callbacks can arrive
     * after a failed or aborted `onCreate` (and after `onDestroy`), when the
     * `lateinit` field was never assigned.
     */
    private fun runeViewOrNull(): RuneView? = if (::runeView.isInitialized) runeView else null

    /**
     * Muninn patch: the status and navigation bar icons must contrast with the
     * app surface, not with the device theme. Without this the bars stay at the
     * system default (dark icons), which vanish on Muninn's dark surface when
     * the device is in light mode (and the reverse).
     */
    @Suppress("DEPRECATION")
    private fun applySystemBarAppearance(dark: Boolean) {
        val lightBars = WindowInsetsController.APPEARANCE_LIGHT_STATUS_BARS or
            WindowInsetsController.APPEARANCE_LIGHT_NAVIGATION_BARS
        if (Build.VERSION.SDK_INT >= 30) {
            window.insetsController?.setSystemBarsAppearance(
                if (dark) 0 else lightBars,
                lightBars,
            )
        } else {
            val flags = View.SYSTEM_UI_FLAG_LIGHT_STATUS_BAR or View.SYSTEM_UI_FLAG_LIGHT_NAVIGATION_BAR
            val decor = window.decorView
            decor.systemUiVisibility = if (dark) {
                decor.systemUiVisibility and flags.inv()
            } else {
                decor.systemUiVisibility or flags
            }
        }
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
        lastDark = MuninnLaunchTheme.isDark(this)
        // Muninn patch: the GPU surface is black until Rune's first frame.
        // Cover it with the saved theme's surface in the window layer, then
        // remove the cover once that frame has been submitted.
        val container = FrameLayout(this)
        container.foreground = ColorDrawable(MuninnLaunchTheme.surfaceColor(this))
        coverContainer = container
        // Muninn patch: the OAuth client is public, but the credential store
        // needs the Keystore-held data key installed in the Rust process.
        // install() loads the native library itself, so do this BEFORE the
        // RuneView constructor triggers nativeInit: init() captures the
        // credential store once, and a later key would leave every Connect
        // with "credentials unavailable". A Keystore failure means "signed
        // out, sign in again" — never a crash or a stopped note UI.
        runCatching { MuninnKeystore.install(this) }
        // Stage 9b: Rust asks this bridge for a Drive token through JNI. The
        // activity is registered before native init so the first Connect can
        // reach Play services; the bridge itself keeps only a weak reference.
        runCatching { MuninnAuthorization.install(this) }
        runeView = RuneView(this, nativeLibraryName())
        // Muninn patch (#512): forward the OS font scale to the shared view
        // before the first frame. Installing after RuneView guarantees the
        // native library is loaded; a missing bridge stays a caught failure.
        runCatching { MuninnTextScale.install(this) }
        // OCR on Android waits for charging unless Recognize now is pressed.
        // Report the battery after the native library is loaded.
        runCatching { MuninnPower.install(this) }
        // Stage 4b: remember the application context and hand the SAF tree
        // wrapper to the Rust bridge. Stage 4c (#471): also give it a way to
        // start `ACTION_OPEN_DOCUMENT_TREE`, so Settings › Vaults can open a
        // folder the person owns. Installing after RuneView guarantees the
        // native library is loaded even when the Keystore handshake above
        // failed and skipped its own load; a missing bridge stays a caught
        // failure, never a crash before the first note is drawn.
        runCatching {
            dev.muninn.SafVault.install(applicationContext)
            dev.muninn.SafVault.attachTreePicker { intent -> launchTreePicker(intent) }
        }
        // Two vsyncs: `nativeFrame` only queues the GPU work, so give the
        // compositor a beat before uncovering the surface. `onFirstFrame`
        // fires on the second drawn frame, not on a no-draw tick.
        runeView.onFirstFrame = {
            container.postDelayed(removeCoverAfterFrame, 32)
        }
        // Safety net: never leave the cover in place if frames stop.
        container.postDelayed(removeCoverFallback, 400)
        runeView.onDocumentPick = { requestId, intent ->
            launchDocumentPicker(requestId, intent)
        }
        container.addView(runeView)
        setContentView(container)
        actionBar?.hide()
        applySystemBarAppearance(lastDark)

        if (Build.VERSION.SDK_INT >= 33) {
            val cb = OnBackInvokedCallback {
                if (runeViewOrNull()?.handleBack() != true) {
                    onUnhandledBack()
                }
            }
            backCallback = cb
            onBackInvokedDispatcher.registerOnBackInvokedCallback(
                OnBackInvokedDispatcher.PRIORITY_DEFAULT,
                cb,
            )
        }

    }

    override fun onResume() {
        super.onResume()
        runeViewOrNull()?.onResume()
        runCatching { MuninnPower.install(this) }
    }

    override fun onPause() {
        runeViewOrNull()?.onPause()
        super.onPause()
    }

    override fun onStop() {
        // Muninn patch (#513): Android may kill a stopped process without
        // calling onDestroy. RuneView runs the same host flush as onPause when
        // it is still resumed, so both documented save points are covered.
        runeViewOrNull()?.onStop()
        super.onStop()
    }

    override fun onConfigurationChanged(newConfig: Configuration) {
        super.onConfigurationChanged(newConfig)
        val dark = MuninnLaunchTheme.isDark(this)
        if (dark != lastDark) {
            lastDark = dark
            runeViewOrNull()?.onDarkModeChanged(dark)
        }
        applySystemBarAppearance(dark)
        // Muninn patch (#512): the manifest handles fontScale changes in
        // place. Update the shared view's override and ask Rune for a frame so
        // typography and memoized chrome rebuild with the new scale.
        runCatching {
            if (MuninnTextScale.update(newConfig)) {
                runeViewOrNull()?.scheduleFrame()
            }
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
            runeViewOrNull()?.deliverDocumentPickError(
                requestId,
                e.message ?: "no Android document picker activity is available",
            )
        } catch (e: SecurityException) {
            pendingPickRequestId = null
            runeViewOrNull()?.deliverDocumentPickError(
                requestId,
                e.message ?: "permission denied launching Android document picker",
            )
        }
    }

    /**
     * Starts the Storage Access Framework folder dialog for
     * `dev.muninn.SafVault` (#471). Returns false when no picker accepted the
     * intent; the wrapper then reports the failure to Rust instead of leaving
     * the Settings row waiting.
     */
    private fun launchTreePicker(intent: Intent): Boolean = try {
        startActivityForResult(intent, REQUEST_CODE_TREE_PICK)
        true
    } catch (_: ActivityNotFoundException) {
        false
    } catch (_: SecurityException) {
        false
    }

    /**
     * Token-free diagnostic for a bridge failure. Only the exception class is
     * logged: a message could in principle carry request material.
     */
    private fun logAuthorizationUnavailable(error: Throwable) {
        Log.w("Muninn", "Google authorization unavailable: ${error.javaClass.name}")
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
        if (requestCode == REQUEST_CODE_TREE_PICK) {
            // #471: the folder picker's answer is validated (and its grant read
            // back) in the wrapper, then queued for Rust's poll.
            runCatching { dev.muninn.SafVault.onTreePickResult(resultCode, data) }
            return
        }
        if (requestCode == REQUEST_CODE_DOCUMENT_PICK) {
            val requestId = pendingPickRequestId
            pendingPickRequestId = null
            if (requestId != null) {
                runeViewOrNull()?.onDocumentPickActivityResult(requestId, resultCode, data)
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
        if (runeViewOrNull()?.handleBack() != true) {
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
        // Drop the delayed cover-removal posts: they target the container and
        // would outlive the activity (and crash on a detached view hierarchy).
        coverContainer?.let { container ->
            container.removeCallbacks(removeCoverAfterFrame)
            container.removeCallbacks(removeCoverFallback)
        }
        coverContainer = null
        // #471: the launcher captures this activity; do not keep it alive past
        // the view hierarchy it starts dialogs from.
        runCatching { dev.muninn.SafVault.detachTreePicker() }
        runeViewOrNull()?.onDestroy()
        super.onDestroy()
    }

    companion object {
        const val META_LIB_NAME: String = "dev.rune.lib_name"
        const val DEFAULT_LIB_NAME: String = "rune_app"
        private const val REQUEST_CODE_DOCUMENT_PICK: Int = 0x5255
        private const val REQUEST_CODE_TREE_PICK: Int = 0x5257
    }
}
