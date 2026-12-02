//! The fonts Muninn ships, shared by the native app and the browser build.
//!
//! Rune takes the font bytes and the two family names separately: every
//! `TextStyle` picks the `sans` or `mono` slot, and `AppSpec::families` says
//! which loaded family each slot names. Both slots use Vercel's Geist family —
//! Geist for UI and prose, Geist Mono for code and metadata — so the two read
//! as one system. The variable files cover the kit's 400–700 weights without
//! synthesising bold.
//!
//! Neither Geist face draws box-drawing characters, which notes use for ASCII
//! diagrams. OpenMono ships as a third, unnamed face: Rune falls back to it
//! for the glyphs Geist lacks. It is also SIL OFL 1.1; both licences sit next
//! to the files.

/// Bundled faces: Geist variable, Geist Mono variable, then the fallback.
pub const FONTS: &[&[u8]] = &[
    include_bytes!("../../../assets/fonts/Geist-Variable.ttf"),
    include_bytes!("../../../assets/fonts/GeistMono-Variable.ttf"),
    include_bytes!("../../../assets/fonts/OpenMono-Regular.ttf"),
];

/// `(sans, mono)` family names for Rune's two slots.
pub const FAMILIES: (&str, &str) = ("Geist", "Geist Mono");
