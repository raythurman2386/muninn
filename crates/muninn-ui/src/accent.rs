//! User-selectable accent colour, with WCAG-compliant primary inks.
//!
//! Muninn's kits derive their accent from a theme (OpenCode's blue, or an
//! Omarchy palette's `accent`). A user who wants a different accent cannot get
//! one by changing the theme: every preset would change too. This module is
//! the small override applied to **every** kit in
//! [`crate::omarchy::resolve_kit`], just before the general contrast repair.
//!
//! Each preset has one filled surface ([`AccentChoice::surface`], painted as
//! `bg_accent` behind `submit_fg`) and one ink per appearance
//! ([`AccentChoice::ink`]): a light tint on dark themes, the surface itself on
//! light themes. The filled surfaces are chosen so white text clears the
//! normal-text floor on them; the inks are then repaired with
//! [`crate::contrast::at_least`] against the surfaces text and icons actually
//! sit on ([`apply`]). Repair moves ink only in OKLab lightness, so a preset
//! keeps its hue instead of turning into a grey.
//!
//! [`AccentChoice::Blue`] reproduces today's OpenCode accent tokens byte for
//! byte, so an upgrade does not change the picture until the user picks a new
//! accent. The one exception is the light theme's `border_focus`: OpenCode's
//! `#7698fd` is only 2.44:1 on `layer_02`, so it is darkened along its own hue
//! to clear the 3:1 non-text floor.

use muninn_i18n::{Key as TextKey, t};
use rune::Color;
use rune_kit::Kit;

use crate::contrast::{TEXT, UI, on_surfaces};

/// The accent the user picked in Settings › Appearance.
///
/// Serialized as `"accent": "blue" | "emerald" | "amber" | "rose" | "violet"`.
/// A missing or unknown value — including every file written before this
/// setting existed — loads as [`AccentChoice::Blue`], today's look.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AccentChoice {
    /// OpenCode's blue: the default, and the palette every older file had.
    #[default]
    Blue,
    /// A green accent in the emerald family.
    Emerald,
    /// A warm amber accent.
    Amber,
    /// A rose / pink accent.
    Rose,
    /// A violet accent.
    Violet,
}

impl AccentChoice {
    /// Every choice in the order the settings segmented control shows them.
    pub const ALL: [AccentChoice; 5] = [
        AccentChoice::Blue,
        AccentChoice::Emerald,
        AccentChoice::Amber,
        AccentChoice::Rose,
        AccentChoice::Violet,
    ];

    /// Position in [`AccentChoice::ALL`], for the segmented control.
    #[must_use]
    pub fn id(self) -> u8 {
        match self {
            AccentChoice::Blue => 0,
            AccentChoice::Emerald => 1,
            AccentChoice::Amber => 2,
            AccentChoice::Rose => 3,
            AccentChoice::Violet => 4,
        }
    }

    /// The stored spelling of this choice.
    #[must_use]
    pub fn as_key(self) -> &'static str {
        match self {
            AccentChoice::Blue => "blue",
            AccentChoice::Emerald => "emerald",
            AccentChoice::Amber => "amber",
            AccentChoice::Rose => "rose",
            AccentChoice::Violet => "violet",
        }
    }

    /// The picker's label, in the current UI language.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            AccentChoice::Blue => t(TextKey::SettingsAppearanceAccentBlue),
            AccentChoice::Emerald => t(TextKey::SettingsAppearanceAccentEmerald),
            AccentChoice::Amber => t(TextKey::SettingsAppearanceAccentAmber),
            AccentChoice::Rose => t(TextKey::SettingsAppearanceAccentRose),
            AccentChoice::Violet => t(TextKey::SettingsAppearanceAccentViolet),
        }
    }

    /// Parse a persisted `accent` value. Missing and unknown values fall back
    /// to [`AccentChoice::Blue`], as a settings file from an older build does.
    #[must_use]
    pub fn from_key(value: Option<&str>) -> AccentChoice {
        match value {
            Some("emerald") => AccentChoice::Emerald,
            Some("amber") => AccentChoice::Amber,
            Some("rose") => AccentChoice::Rose,
            Some("violet") => AccentChoice::Violet,
            _ => AccentChoice::Blue,
        }
    }

    /// The filled accent surface (`bg_accent`), also the accent ink on light
    /// themes. Every value carries white `submit_fg` over 4.5:1.
    #[must_use]
    pub fn surface(self) -> Color {
        match self {
            AccentChoice::Blue => hex("#3b5cf6"),
            AccentChoice::Emerald => hex("#047857"),
            AccentChoice::Amber => hex("#b45309"),
            AccentChoice::Rose => hex("#be123c"),
            AccentChoice::Violet => hex("#6d28d9"),
        }
    }

    /// The accent ink before the contrast repair: a pale tint on dark themes,
    /// the accent surface on light themes.
    #[must_use]
    pub fn ink(self, dark: bool) -> Color {
        if dark {
            match self {
                AccentChoice::Blue => hex("#a2bcff"),
                AccentChoice::Emerald => hex("#6ee7b7"),
                AccentChoice::Amber => hex("#fcd34d"),
                AccentChoice::Rose => hex("#fda4af"),
                AccentChoice::Violet => hex("#c4b5fd"),
            }
        } else {
            self.surface()
        }
    }

    /// OpenCode's light focus ring was authored lighter than its accent ink;
    /// keep that hue for the default choice rather than a second flat token.
    fn focus_ink(self, dark: bool) -> Color {
        if !dark && self == AccentChoice::Blue {
            hex("#7698fd")
        } else {
            self.ink(dark)
        }
    }
}

fn hex(value: &str) -> Color {
    rune::color::hex(value).expect("an accent token is valid hex")
}

/// Put `choice` on `kit`: set the four accent-derived palette fields, then
/// raise the inks to their WCAG floors on the surfaces they paint on.
///
/// `bg_accent` is the filled surface (white `submit_fg` sits on it).
/// `text_accent` is text (floor [`TEXT`]); `icon_accent` and `border_focus` are
/// non-text UI (floor [`UI`]). All three inks are checked against `bg_base`,
/// `layer_01` and `layer_02` — the surfaces an accent link, icon or focus ring
/// can sit on. `dark` selects the preset's light or dark ink; the caller has
/// that answer from the resolved kit. Repair preserves the preset's hue by
/// moving only OKLab lightness.
pub fn apply(kit: &mut Kit, choice: AccentChoice, dark: bool) {
    let behind = [kit.c.bg_base, kit.c.layer_01, kit.c.layer_02];
    let c = &mut kit.c;
    c.bg_accent = choice.surface();
    c.text_accent = on_surfaces(choice.ink(dark), &behind, TEXT);
    c.icon_accent = on_surfaces(choice.ink(dark), &behind, UI);
    c.border_focus = on_surfaces(choice.focus_ink(dark), &behind, UI);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contrast::{at_least, meets, ratio};

    fn kit(dark: bool) -> Kit {
        rune_theme_opencode::kit(dark).clone()
    }

    #[test]
    fn default_blue_keeps_todays_accent_tokens() {
        let mut dark = kit(true);
        apply(&mut dark, AccentChoice::Blue, true);
        assert_eq!(dark.c.bg_accent, hex("#3b5cf6"));
        assert_eq!(dark.c.text_accent, hex("#a2bcff"));
        assert_eq!(dark.c.icon_accent, hex("#a2bcff"));
        assert_eq!(dark.c.border_focus, hex("#a2bcff"));

        let mut light = kit(false);
        apply(&mut light, AccentChoice::Blue, false);
        assert_eq!(light.c.bg_accent, hex("#3b5cf6"));
        assert_eq!(light.c.text_accent, hex("#3b5cf6"));
        assert_eq!(light.c.icon_accent, hex("#3b5cf6"));
        // The light focus ring was below the UI floor; it is repaired in place
        // rather than replaced by a neutral.
        assert_ne!(light.c.border_focus, hex("#7698fd"));
        let hue = |c: Color| {
            let lab = c.to_oklab();
            lab[2].atan2(lab[1])
        };
        assert!(
            (hue(light.c.border_focus) - hue(hex("#7698fd"))).abs() < 0.05,
            "the repaired focus ring {} kept the default blue hue",
            light.c.border_focus.hex(),
        );
    }

    #[test]
    fn every_preset_clears_both_floors_on_every_surface_in_both_themes() {
        for dark in [true, false] {
            for choice in AccentChoice::ALL {
                let mut k = kit(dark);
                apply(&mut k, choice, dark);
                for surface in [k.c.bg_base, k.c.layer_01, k.c.layer_02] {
                    assert!(
                        meets(k.c.text_accent, surface, TEXT),
                        "{choice:?} dark={dark} text_accent {} on {} is {:.2}",
                        k.c.text_accent.hex(),
                        surface.hex(),
                        ratio(k.c.text_accent, surface),
                    );
                    assert!(
                        meets(k.c.icon_accent, surface, UI),
                        "{choice:?} dark={dark} icon_accent {} on {} is {:.2}",
                        k.c.icon_accent.hex(),
                        surface.hex(),
                        ratio(k.c.icon_accent, surface),
                    );
                    assert!(
                        meets(k.c.border_focus, surface, UI),
                        "{choice:?} dark={dark} border_focus {} on {} is {:.2}",
                        k.c.border_focus.hex(),
                        surface.hex(),
                        ratio(k.c.border_focus, surface),
                    );
                }
                assert!(
                    meets(Color::WHITE, k.c.bg_accent, TEXT),
                    "{choice:?} white on bg_accent {} is {:.2}",
                    k.c.bg_accent.hex(),
                    ratio(Color::WHITE, k.c.bg_accent),
                );
            }
        }
    }

    #[test]
    fn repair_keeps_the_chosen_hue() {
        for dark in [true, false] {
            for choice in AccentChoice::ALL {
                let mut k = kit(dark);
                apply(&mut k, choice, dark);
                let hue = |c: Color| {
                    let lab = c.to_oklab();
                    lab[2].atan2(lab[1])
                };
                let delta = (hue(k.c.text_accent) - hue(choice.ink(dark))).abs();
                assert!(
                    delta < 0.05,
                    "{choice:?} dark={dark} text hue moved by {delta:.3} rad"
                );
            }
        }
    }

    #[test]
    fn a_preset_that_already_passes_is_untouched_by_the_repair() {
        // Blue's dark ink needs no repair on the OpenCode surfaces.
        let ink = hex("#a2bcff");
        let behind = [hex("#161616"), hex("#242424"), hex("#2e2e2e")];
        let repaired = on_surfaces(ink, &behind, TEXT);
        assert_eq!(repaired, ink);
        assert_eq!(at_least(ink, behind[2], TEXT), ink);
    }

    #[test]
    fn keys_round_trip_and_unknown_values_fall_back_to_blue() {
        for choice in AccentChoice::ALL {
            assert_eq!(AccentChoice::from_key(Some(choice.as_key())), choice);
        }
        for value in [None, Some(""), Some("teal"), Some("BLUE"), Some("3")] {
            assert_eq!(AccentChoice::from_key(value), AccentChoice::Blue);
        }
        assert_eq!(AccentChoice::ALL.len(), 5);
    }
}
