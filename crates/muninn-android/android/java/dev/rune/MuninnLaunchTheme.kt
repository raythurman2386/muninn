package dev.rune

import android.content.Context
import android.content.res.Configuration
import org.json.JSONObject
import java.io.File

/**
 * Muninn patch: the surface colour used before Rune draws its first frame.
 *
 * Android paints the window before Rune's first frame. The window background
 * must use the surface of the *saved* theme, not a fixed colour, or launch
 * flashes black (or white) before the themed UI appears. Only the window is
 * painted here: a SurfaceView background would draw over its GPU surface and
 * hide the entire UI.
 *
 * The phone build omits muninn-ui's `native` feature, so there is no Omarchy
 * palette file: `resolve_kit` always uses OpenCode's kit, whose `bg_base` is
 * `#161616` in dark mode and `#ffffff` in light mode. The selected accent only
 * changes inks and focus rings, never `bg_base`, so the launch surface depends
 * solely on the resolved appearance. This mirrors `ThemeMode` and
 * `omarchy::resolve_kit` for the narrow first-frame case; Rust stays the source
 * of truth once the view draws.
 */
object MuninnLaunchTheme {
    private const val DARK_SURFACE = 0xff161616.toInt()
    private const val LIGHT_SURFACE = 0xffffffff.toInt()

    /** The saved theme's surface, as an ARGB int suitable for a drawable. */
    fun surfaceColor(context: Context): Int =
        if (isDark(context)) DARK_SURFACE else LIGHT_SURFACE

    /** The effective app darkness: a saved choice wins, Omarchy/System follow the device. */
    fun isDark(context: Context): Boolean {
        val settings = File(context.filesDir, "muninn-config/muninn/settings.json")
        val theme = try {
            JSONObject(settings.readText()).optString("theme", "omarchy")
        } catch (_: Exception) {
            // No settings yet (first launch): follow the system appearance.
            "omarchy"
        }
        return when (theme) {
            "dark" -> true
            "light" -> false
            // Omarchy has no palette file on Android and `system` follows the
            // device, so both resolve to the system appearance.
            else -> {
                val night = context.resources.configuration.uiMode and
                    Configuration.UI_MODE_NIGHT_MASK
                night == Configuration.UI_MODE_NIGHT_YES
            }
        }
    }
}
