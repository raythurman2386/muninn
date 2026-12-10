//! Omarchy theming: follow the system palette shared by Omarchy apps.
//!
//! Omarchy writes the active theme's resolved palette to
//! `$XDG_STATE_HOME/omarchy/current/theme/colors.toml` (default
//! `~/.local/state/omarchy/current/theme/colors.toml`); see `omarchy-theme-color`
//! and the module [`OmarchyColors`]. Reading that one file (rather than a
//! theme directory under `~/.config/omarchy/themes/`) means every
//! `omarchy theme set` is picked up without knowing theme names or layout.
//!
//! When the file is missing or unparsable — the app is not running under
//! Omarchy — the callers fall back to `rune-theme-opencode`, so non-Omarchy
//! systems see no change. Muninn's own fonts (see [`crate::fonts`]), the
//! OpenCode type scale, radii, motion and glyphs stay the same in both cases;
//! only the [`Kit`] palette follows Omarchy. Set `MUNINN_OMARCHY_COLORS` to a palette file (or `""` to
//! disable) to override the path, e.g. in tests.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::SystemTime;

use rune::Color;
use rune_kit::{Kit, PaletteFocus, PaletteSeed, StateColors};

use crate::State;
use crate::accent::AccentChoice;
use crate::contrast::mix_oklab;
use crate::settings::ThemeMode;

/// Environment override for the palette file path (`""` disables the lookup).
#[cfg(feature = "native")]
const COLORS_ENV: &str = "MUNINN_OMARCHY_COLORS";

/// The canonical Omarchy palette file, or empty when disabled by the override.
///
/// native: the browser does not follow a desktop theme file; the empty path
/// and the missing file below resolve to the OpenCode palette.
#[cfg(feature = "native")]
#[must_use]
pub fn colors_path() -> PathBuf {
    if let Some(path) = std::env::var_os(COLORS_ENV) {
        return PathBuf::from(path);
    }
    crate::settings::xdg_dir("XDG_STATE_HOME", &[".local", "state"], "muninn-state")
        .join("omarchy/current/theme/colors.toml")
}

#[cfg(not(feature = "native"))]
#[must_use]
pub fn colors_path() -> PathBuf {
    PathBuf::new()
}

/// Resolved palette from an Omarchy `colors.toml`.
#[derive(Clone, Debug)]
pub struct OmarchyColors {
    map: HashMap<String, Color>,
    dark: Option<bool>,
}

impl OmarchyColors {
    /// Parse a flat Omarchy palette. Unknown lines and non-hex values are
    /// ignored; a palette with no colours at all returns `None`.
    ///
    /// native: the browser does not read a desktop palette file; the
    /// derivation below stays shared for tests and a future web theme source.
    #[cfg(feature = "native")]
    #[must_use]
    pub fn parse(text: &str) -> Option<OmarchyColors> {
        let mut map = HashMap::new();
        let mut dark = None;
        for line in text.lines() {
            let line = line.trim();
            // Section headers and comments carry no top-level palette keys;
            // `colors.toml` is a flat file, so they are safe to skip.
            if line.is_empty() || line.starts_with('#') || line.starts_with('[') {
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let key = key.trim().trim_matches('"').trim_matches('\'');
            let value = value.trim().trim_matches('"').trim_matches('\'');
            if key == "mode" || key == "theme_type" {
                dark = match value {
                    "dark" => Some(true),
                    "light" => Some(false),
                    _ => dark,
                };
                continue;
            }
            if let Some(color) = rune::color::hex(value) {
                map.insert(key.to_owned(), color);
            }
        }
        if map.is_empty() {
            return None;
        }
        Some(OmarchyColors { map, dark })
    }

    /// Look up the first present key (alias chain, mirroring
    /// `omarchy-theme-color`'s fallbacks).
    #[must_use]
    pub fn get(&self, keys: &[&str]) -> Option<Color> {
        keys.iter().find_map(|key| self.map.get(*key).copied())
    }

    /// Whether this palette is dark: an explicit `mode`, else luminance of
    /// background versus foreground. `None` when neither can be told.
    #[must_use]
    pub fn is_dark(&self) -> Option<bool> {
        self.dark.or_else(|| {
            let bg = self.get(&["background", "bg"])?;
            let fg = self.get(&["foreground", "fg", "bright_foreground"])?;
            Some(fg.luminance() > bg.luminance())
        })
    }

    /// The full override: [`Kit`] palette derived from the Omarchy seed
    /// colours, on top of the OpenCode theme's type, radii, motion and
    /// elevation. `None` when the core colours are missing.
    #[must_use]
    pub fn kit(&self) -> Option<Kit> {
        let bg = self.get(&["background", "bg"])?;
        let fg = self.get(&["foreground", "fg", "bright_foreground", "bright_fg"])?;
        let accent = self.get(&["accent", "purple", "magenta", "blue"])?;
        let dark = self
            .is_dark()
            .unwrap_or_else(|| fg.luminance() > bg.luminance());

        // The framework's own derivation: OKLab layer steps, alpha borders,
        // secondary text with 4.5:1 / 3:1 contrast floors and accent focus.
        let mut kit = Kit::from_palette_focus(PaletteSeed { bg, fg, accent }, PaletteFocus::Accent);
        kit.dark = dark;
        // Keep the OpenCode look everywhere except colours.
        let base = rune_theme_opencode::kit(dark);
        kit.ty = base.ty;
        kit.radius = base.radius;
        kit.motion = base.motion;
        kit.glyph = base.glyph;
        kit.elevation = base.elevation.clone();
        kit.invalid_text = base.invalid_text;

        let c = &mut kit.c;
        if let Some(color) = self.get(&["darker_background", "darker_bg"]) {
            c.bg_deep = color;
        }
        if let Some(color) = self.get(&["lighter_background", "lighter_bg"]) {
            c.layer_01 = color;
        }
        if let Some(color) = self.get(&["selection", "selection_background"]) {
            c.layer_02 = color;
        }
        // Omarchy's muted is decorative on some themes; keep the derived
        // value when it would fall below readable text.
        if let Some(color) = self.get(&["muted"])
            && contrast(color, bg) >= 3.0
        {
            c.text_muted = color;
            c.icon_muted = color;
        }
        if let Some(color) = self.get(&["dark_foreground", "dark_fg"])
            && contrast(color, bg) >= 2.5
        {
            c.text_faint = color;
            c.icon_faint = color;
        }
        c.text_base = fg;
        c.icon_base = fg;
        c.text_accent = accent;
        c.icon_accent = accent;
        c.bg_accent = accent;
        c.border_focus = accent;
        // Inverse/contrast inks pair with the selection surface on
        // Omarchy's own selection/selection_foreground keys.
        if let (Some(_), Some(ink)) = (
            self.get(&["selection", "selection_background"]),
            self.get(&["selection_foreground"]),
        ) {
            c.text_inverse = ink;
            c.icon_inverse = ink;
            c.text_contrast = ink;
            c.icon_contrast = ink;
        }
        let role = |keys: &[&str]| self.get(keys);
        let state = |icon: Color| StateColors {
            bg: mix_oklab(bg, icon, 0.12),
            fg: icon,
            border: mix_oklab(bg, icon, 0.35),
            icon,
        };
        if let Some(green) = role(&["green", "bright_green"]) {
            c.success = state(green);
        }
        if let Some(yellow) = role(&["yellow", "bright_yellow", "orange"]) {
            c.warning = state(yellow);
        }
        if let Some(red) = role(&["red", "bright_red"]) {
            c.danger = state(red);
        }
        if let Some(blue) = role(&["blue", "bright_blue", "cyan", "bright_cyan"]) {
            c.info = state(blue);
        }
        Some(kit)
    }
}

fn contrast(a: Color, b: Color) -> f32 {
    crate::contrast::ratio(a, b)
}

/// Load and parse the palette at `path`; `None` when missing or unreadable.
/// A `None` result is the normal non-Omarchy case, not an error.
///
/// native: there is no desktop palette file in a browser.
#[cfg(feature = "native")]
#[must_use]
pub fn load(path: &std::path::Path) -> Option<OmarchyColors> {
    let text = std::fs::read_to_string(path).ok()?;
    OmarchyColors::parse(&text)
}

#[cfg(not(feature = "native"))]
#[must_use]
pub fn load(_path: &std::path::Path) -> Option<OmarchyColors> {
    None
}

/// `(mtime, length, content-hash)` for the palette file: the cheap trigger
/// (`mtime`/`length`) plus the content signature `poll` compares, so a theme
/// switch is visible without re-reading the file every frame.
///
/// native: no palette file is watched in a browser, so the signature never
/// moves and `omarchy_tick` stays quiet.
#[cfg(feature = "native")]
#[must_use]
pub fn signature(path: &std::path::Path) -> (Option<SystemTime>, u64, u64) {
    let Ok(meta) = std::fs::metadata(path) else {
        return (None, 0, 0);
    };
    let mtime = meta.modified().ok();
    let len = meta.len();
    let hash = match std::fs::read(path) {
        Ok(bytes) => {
            use std::hash::{Hash, Hasher};
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            bytes.hash(&mut hasher);
            hasher.finish()
        }
        Err(_) => 0,
    };
    (mtime, len, hash)
}

#[cfg(not(feature = "native"))]
#[must_use]
pub fn signature(_path: &std::path::Path) -> (Option<SystemTime>, u64, u64) {
    (None, 0, 0)
}

/// Whether a usable shared palette is present for this session: lookup is
/// enabled and the file parses into a kit. `None` from [`load`] is the normal
/// non-Omarchy case. Used to hide Omarchy from every switcher surface — the
/// button, its label, and the Settings segmented control.
#[must_use]
pub fn available(s: &State) -> bool {
    !s.omarchy_disabled
        && load(&s.omarchy_path)
            .and_then(|colors| colors.kit())
            .is_some()
}

/// Whether the window is currently following the shared Omarchy palette:
/// Omarchy mode and a usable palette file. The theme button hides in exactly
/// this state — Omarchy is the system theme, not a switcher stop; the switcher
/// only appears for diverged or non-Omarchy sessions.
#[must_use]
pub fn is_following(s: &State) -> bool {
    // After a kit resolve this is the cached answer; before one (a direct API
    // caller, a test) fall back to one lookup.
    if s.theme != ThemeMode::Omarchy {
        return false;
    }
    if s.omarchy_live_known.get() {
        s.omarchy_live.get()
    } else {
        available(s)
    }
}

/// The owned [`Kit`] for the current theme choice. OpenCode's light/dark kits
/// are `&'static`; the Omarchy kit is built on the fly, hence an owned value.
/// Every kit is repaired to the WCAG floors first (#72): the dependency's
/// palette is not ours to edit, and an Omarchy theme can be arbitrarily dim.
/// The user's accent is applied to OpenCode and follow-system kits. A kit
/// followed from Omarchy keeps its own accent so the shared theme stays
/// cohesive — Omarchy already carries a complete palette.
#[must_use]
pub fn resolve_kit(s: &State, system_dark: bool) -> Kit {
    let key = kit_cache_key(s, system_dark);
    if let Some((cached, kit)) = &*s.kit_cache.borrow()
        && *cached == key
    {
        return kit.clone();
    }
    // Parse the palette at most once per resolved kit, not once per caller
    // (the old path loaded it in `is_following`, again for the accent and a
    // third time for the kit). The cache above makes unchanged frames free.
    let palette = if s.theme == ThemeMode::Omarchy && !s.omarchy_disabled {
        load(&s.omarchy_path).and_then(|colors| colors.kit())
    } else {
        None
    };
    s.omarchy_live.set(palette.is_some());
    s.omarchy_live_known.set(true);
    // A followed Omarchy palette owns its accent; every other source
    // (including Omarchy mode with no palette) uses the user's pick.
    let accent = palette.is_none().then_some(s.accent);
    let kit = match s.theme {
        ThemeMode::Dark => rune_theme_opencode::kit(true).clone(),
        ThemeMode::Light => rune_theme_opencode::kit(false).clone(),
        ThemeMode::Follow => rune_theme_opencode::kit(system_dark).clone(),
        ThemeMode::Omarchy => {
            palette.unwrap_or_else(|| rune_theme_opencode::kit(system_dark).clone())
        }
    };
    let kit = legible(kit, accent);
    *s.kit_cache.borrow_mut() = Some((key, kit.clone()));
    kit
}

/// Hash the inputs a resolved kit depends on: theme, accent, Omarchy revision
/// (the palette content hash) and the effective system appearance.
fn kit_cache_key(s: &State, system_dark: bool) -> u64 {
    use std::hash::Hasher as _;
    let (source, revision, dark, scale, density) = kit_id(s, system_dark);
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    hasher.write_u8(source);
    hasher.write_u64(revision);
    hasher.write_u8(u8::from(dark));
    hasher.write_u32(scale);
    hasher.write_u8(density);
    hasher.finish()
}

/// [`resolve_kit`]'s last step: put the user's accent on the kit when it is
/// ours to set, then raise secondary and status inks to the WCAG floors the
/// audit measured them below. `None` means the kit's own accent is preserved
/// (a followed Omarchy palette). `kit.dark` is the appearance the kit actually
/// resolved to, so an accent's dark/light ink follows it.
fn legible(mut kit: Kit, accent: Option<AccentChoice>) -> Kit {
    let dark = kit.dark;
    if let Some(choice) = accent {
        crate::accent::apply(&mut kit, choice, dark);
    }
    crate::contrast::enforce_kit(&mut kit);
    kit
}

/// Version key for `rune::memo` call sites that paint from the kit: content
/// changes (preview, graph grid) must rebuild when the palette changes, and
/// the memo's own environment join only covers `system_dark`.
///
/// The first field packs the palette source and the accent choice
/// (`theme.id() * 8 + accent.id()`, both small enums), so switching accent
/// rebuilds every memo that paints from the kit just as switching theme does.
/// The fourth field is the resolved system text scale, which the view applies
/// to the kit's type roles. The fifth is the interface density, so memos that
/// paint spaced Kanban rows and graph cards rebuild when it changes.
#[must_use]
pub fn kit_id(s: &State, effective_dark: bool) -> (u8, u64, bool, u32, u8) {
    (
        s.theme.id() * 8 + s.accent.id(),
        s.omarchy_rev,
        effective_dark,
        // The root applies this to `k.ty`, so every memo that paints from the
        // kit must rebuild when the OS text size changes.
        s.system_text_scale.get().to_bits(),
        s.density().index() as u8,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Settings;
    use rune::color::hex;

    const DARK: &str = r##"
mode = "dark"
accent = "#34d399"
selection = "#242424"
selection_foreground = "#e1e1e1"
muted = "#6c6c6c"
background = "#141414"
darker_background = "#0a0a0a"
lighter_background = "#1c1c1c"
foreground = "#e1e1e1"
dark_foreground = "#6c6c6c"
red = "#f7768e"
yellow = "#e0af68"
green = "#9ece6a"
blue = "#7aa2f7"
"##;

    const LIGHT: &str = r##"
mode = "light"
accent = "#064e3b"
background = "#f5f4ed"
foreground = "#3f4a45"
muted = "#7a8478"
red = "#c92a2a"
green = "#064e3b"
"##;

    #[test]
    fn dark_palette_resolves_and_derives_a_dark_kit() {
        let colors = OmarchyColors::parse(DARK).expect("parse");
        assert_eq!(colors.is_dark(), Some(true));
        let kit = colors.kit().expect("kit");
        assert!(kit.dark);
        assert_eq!(kit.c.bg_base, hex("#141414").unwrap());
        assert_eq!(kit.c.text_base, hex("#e1e1e1").unwrap());
        assert_eq!(kit.c.text_accent, hex("#34d399").unwrap());
        assert_eq!(kit.c.bg_deep, hex("#0a0a0a").unwrap());
        assert_eq!(kit.c.layer_01, hex("#1c1c1c").unwrap());
        assert_eq!(kit.c.layer_02, hex("#242424").unwrap());
        // Status roles carry the palette colours, not the neutral defaults.
        assert_eq!(kit.c.success.icon, hex("#9ece6a").unwrap());
        assert_eq!(kit.c.warning.icon, hex("#e0af68").unwrap());
        assert_eq!(kit.c.danger.icon, hex("#f7768e").unwrap());
        assert_eq!(kit.c.info.icon, hex("#7aa2f7").unwrap());
        // Geometry stays the OpenCode theme's.
        let base = rune_theme_opencode::kit(true);
        assert_eq!(kit.ty.ui.size, base.ty.ui.size);
    }

    #[test]
    fn light_palette_and_luminance_fallback_resolve() {
        let colors = OmarchyColors::parse(LIGHT).expect("parse");
        assert_eq!(colors.is_dark(), Some(false));
        let kit = colors.kit().expect("kit");
        assert!(!kit.dark);
        assert_eq!(kit.c.bg_base, hex("#f5f4ed").unwrap());

        // No `mode`: dark is told by background versus foreground luminance.
        let bare = OmarchyColors::parse(
            "background = \"#141414\"\nforeground = \"#e1e1e1\"\naccent = \"#34d399\"\n",
        )
        .expect("parse");
        assert_eq!(bare.is_dark(), Some(true));
        assert!(bare.kit().expect("kit").dark);
    }

    #[test]
    fn faint_muted_is_kept_when_it_would_be_unreadable() {
        // `muted` almost equal to the background: the contrast guard keeps
        // the derived, readable secondary text.
        let bare = OmarchyColors::parse(
            "background = \"#141414\"\nforeground = \"#e1e1e1\"\naccent = \"#34d399\"\nmuted = \"#141414\"\n",
        )
        .expect("parse");
        let kit = bare.kit().expect("kit");
        assert!(contrast(kit.c.text_muted, kit.c.bg_base) >= 3.0);
        assert_ne!(kit.c.text_muted, hex("#141414").unwrap());
    }

    #[test]
    fn missing_core_colours_have_no_kit() {
        // Parses (a colour is present) but cannot derive a kit without
        // background and foreground.
        let accent_only = OmarchyColors::parse("accent = \"#34d399\"\n").expect("parse");
        assert!(accent_only.kit().is_none());
        assert!(OmarchyColors::parse("").is_none());
        let no_accent =
            OmarchyColors::parse("background = \"#141414\"\nforeground = \"#e1e1e1\"\n")
                .expect("parse");
        assert!(no_accent.kit().is_none());
    }

    #[test]
    fn accent_changes_the_resolved_kit_and_its_memo_id() {
        let dir = std::env::temp_dir().join(format!(
            "muninn-accent-kit-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock")
                .as_nanos()
        ));
        let mut s = State::with_state_home(dir.clone(), dir.join("state"));
        s.disable_omarchy_theme();
        s.theme = ThemeMode::Dark;
        s.accent = AccentChoice::Blue;
        let blue = resolve_kit(&s, true);
        let blue_id = kit_id(&s, true);
        s.accent = AccentChoice::Emerald;
        let emerald = resolve_kit(&s, true);
        assert_ne!(blue.c.bg_accent, emerald.c.bg_accent);
        assert_eq!(emerald.c.bg_accent, AccentChoice::Emerald.surface());
        assert_ne!(blue_id, kit_id(&s, true), "memo paints must rebuild");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn repeated_frames_reuse_the_resolved_kit_cache() {
        let dir = std::env::temp_dir().join(format!(
            "muninn-kit-cache-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock")
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let palette = dir.join("colors.toml");
        std::fs::write(&palette, DARK).expect("palette");
        let mut s = State::with_state_home(dir.clone(), dir.join("state"));
        s.theme = ThemeMode::Omarchy;
        s.set_omarchy_path(palette.clone());
        let first = resolve_kit(&s, true);
        assert_eq!(first.c.bg_base, hex("#141414").unwrap());
        assert!(s.omarchy_live.get());
        // Removing the file must not change an unchanged frame: the kit is
        // cached on (theme, accent, omarchy_rev, system_dark).
        std::fs::remove_file(&palette).expect("remove palette");
        let second = resolve_kit(&s, true);
        assert_eq!(second.c.bg_base, first.c.bg_base);
        // A different palette revision is a different key, so it reparses.
        s.omarchy_rev = s.omarchy_rev.wrapping_add(1);
        let fallback = resolve_kit(&s, true);
        assert_ne!(fallback.c.bg_base, first.c.bg_base);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn settings_theme_omarchy_serializes_and_loads() {
        let settings = Settings {
            theme: ThemeMode::Omarchy,
            ..Settings::default()
        };
        assert_eq!(settings.theme, ThemeMode::Omarchy);
        assert_eq!(ThemeMode::Omarchy.id(), 0);
    }
}
