package dev.rune

import android.content.Context
import android.content.res.Configuration

/**
 * Muninn patch: forward Android's system font scale to the shared UI.
 *
 * Rune's pinned Android host reports `Cx::system_text_scale()` as 1.0, so
 * `Configuration.fontScale` crosses this JNI bridge into `muninn-ui`'s
 * host override. Both sides sanitize the value: a missing, zero, negative,
 * NaN or infinite factor becomes 1.0, and the shared view clamps the final
 * scale to 1.0-2.0. The return value is whether the stored scale changed, so
 * [RuneActivity] requests a Rune frame only for a real change.
 */
object MuninnTextScale {
    private const val DEFAULT_SCALE: Float = 1f

    /** Forward the configuration present when the activity starts. */
    fun install(context: Context): Boolean =
        apply(context.resources.configuration.fontScale)

    /** Forward a live configuration change before requesting a frame. */
    fun update(config: Configuration): Boolean = apply(config.fontScale)

    private fun apply(raw: Float): Boolean {
        val scale = if (raw.isFinite() && raw > 0f) raw else DEFAULT_SCALE
        return runCatching { nativeSetHostTextScale(scale) }.getOrDefault(false)
    }

    /** `dev.rune.MuninnTextScale.nativeSetHostTextScale(float): boolean` */
    @JvmStatic
    private external fun nativeSetHostTextScale(factor: Float): Boolean
}
