//! Host-supplied system text scale.
//!
//! Rune reports the OS text scale through `Cx::system_text_scale()` on desktop,
//! iOS and web, and the shared view reads it there. Rune's pinned Android host
//! (`f3e914e`) does not sample Android's `Configuration.fontScale`, so the
//! Android Kotlin bridge forwards the scale through JNI to
//! [`set_host_scale`].
//!
//! This seam is inert on every other host: until a host installs an override,
//! [`effective`] returns Rune's own value unchanged. Invalid host input
//! (non-finite, zero or negative) is sanitized to 1.0; the view clamps the
//! resolved value to 1.0-2.0 for layout.

use std::sync::atomic::{AtomicU32, Ordering};

/// `0` is the "no override" sentinel. A sanitized scale is finite and positive,
/// so its IEEE-754 bits are never zero (`-0.0` is rejected by [`sanitize`]).
static HOST_SCALE_BITS: AtomicU32 = AtomicU32::new(0);

/// Sanitize a host-reported text scale, falling back to 1.0 for zero, negative,
/// NaN or infinite values.
pub fn sanitize(scale: f32) -> f32 {
    if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    }
}

/// Install or update the host-reported system text scale on the shared view.
///
/// Returns whether the stored override changed, so a host can request a frame
/// only when the scale moved. Android calls this at startup and from
/// `onConfigurationChanged`; desktop, iOS, web and headless runs never call it.
pub fn set_host_scale(scale: f32) -> bool {
    let bits = sanitize(scale).to_bits();
    HOST_SCALE_BITS.swap(bits, Ordering::AcqRel) != bits
}

/// Remove the host override so [`effective`] falls back to Rune's reported
/// value. Returns the previous override, if any.
pub fn clear_host_scale() -> Option<f32> {
    let previous = HOST_SCALE_BITS.swap(0, Ordering::AcqRel);
    (previous != 0).then(|| f32::from_bits(previous))
}

/// The currently installed host override, if any.
pub fn host_scale() -> Option<f32> {
    let bits = HOST_SCALE_BITS.load(Ordering::Acquire);
    (bits != 0).then(|| f32::from_bits(bits))
}

/// Resolve the system text scale for the shared view: a host override wins,
/// otherwise Rune's own value is used unchanged.
pub fn effective(rune_scale: f32) -> f32 {
    host_scale().unwrap_or(rune_scale)
}

/// Whether an installed host override differs from the scale the last view
/// committed, so a host's `poll` can report a visible change and rebuild the
/// view when the OS font scale changes.
pub fn pending_change(rendered: f32) -> bool {
    host_scale().is_some_and(|scale| scale.clamp(1.0, 2.0).to_bits() != rendered.to_bits())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_scales_fall_back_to_one_and_positive_values_pass_through() {
        for invalid in [0.0, -0.0, -1.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert_eq!(sanitize(invalid), 1.0, "{invalid}");
        }
        assert_eq!(sanitize(1.5), 1.5);
        assert_eq!(sanitize(2.0), 2.0);
    }

    #[test]
    fn override_wins_over_rune_and_clear_restores_it() {
        // This module's tests share the process-global override, so serialize
        // them and always clear it before returning, even on a failed assert.
        static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _guard = LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let _reset = ResetHostScale;
        assert!(clear_host_scale().is_none());
        assert_eq!(effective(1.25), 1.25, "no override leaves Rune unchanged");
        assert!(set_host_scale(2.0));
        assert!(
            !set_host_scale(2.0),
            "an unchanged scale is reported as no-op"
        );
        assert_eq!(host_scale(), Some(2.0));
        assert_eq!(effective(1.25), 2.0);
        assert!(set_host_scale(f32::NAN));
        assert_eq!(host_scale(), Some(1.0), "invalid input installs 1.0");
        assert_eq!(clear_host_scale(), Some(1.0));
        assert_eq!(effective(1.25), 1.25);
    }

    struct ResetHostScale;

    impl Drop for ResetHostScale {
        fn drop(&mut self) {
            clear_host_scale();
        }
    }
}
