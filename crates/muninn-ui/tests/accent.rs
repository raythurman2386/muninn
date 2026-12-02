//! The user-selectable accent, from outside the crate: the public API a view
//! wires into Settings, the WCAG floors it promises, and the fact that
//! `resolve_kit` applies it to a real `State` rather than only to a bare kit.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use muninn_i18n::{Key, Lang, set_lang, t_in};
use muninn_ui::accent::{AccentChoice, apply};
use muninn_ui::contrast::{TEXT, UI, meets};
use muninn_ui::{Settings, State, ThemeMode, resolve_kit};

static NEXT: AtomicUsize = AtomicUsize::new(0);

fn temp(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "muninn-accent-{tag}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("temp dir");
    dir
}

#[test]
fn public_apply_clears_the_floors_for_every_preset_and_theme() {
    for dark in [true, false] {
        for choice in AccentChoice::ALL {
            let mut kit = rune_theme_opencode::kit(dark).clone();
            apply(&mut kit, choice, dark);
            for surface in [kit.c.bg_base, kit.c.layer_01, kit.c.layer_02] {
                assert!(meets(kit.c.text_accent, surface, TEXT), "text {choice:?}");
                assert!(meets(kit.c.icon_accent, surface, UI), "icon {choice:?}");
                assert!(meets(kit.c.border_focus, surface, UI), "focus {choice:?}");
            }
        }
    }
}

#[test]
fn a_state_with_a_saved_accent_resolves_a_kit_with_that_accent() {
    let root = temp("vault");
    let home = temp("home");
    let mut state = State::with_settings(
        root.clone(),
        home.clone(),
        home.clone(),
        Settings {
            theme: ThemeMode::Dark,
            accent: AccentChoice::Rose,
            ..Settings::default()
        },
    );
    state.accent = AccentChoice::Rose;
    state.disable_omarchy_theme();
    let kit = resolve_kit(&state, true);
    assert_eq!(kit.c.bg_accent, AccentChoice::Rose.surface());
    let _ = fs::remove_dir_all(&root);
    let _ = fs::remove_dir_all(&home);
}

#[test]
fn the_accent_survives_a_settings_save_and_load() {
    let home = temp("settings");
    let settings = Settings {
        accent: AccentChoice::Violet,
        ..Settings::default()
    };
    settings.save_to(&home).expect("save");
    let text = fs::read_to_string(home.join("muninn/settings.json")).expect("read");
    assert!(text.contains("\"accent\": \"violet\""), "{text}");
    assert_eq!(Settings::load_from(&home).accent, AccentChoice::Violet);
    let _ = fs::remove_dir_all(&home);
}

#[test]
fn preset_labels_are_translated_in_every_shipped_language() {
    let english = t_in(Lang::EnUs, Key::SettingsAppearanceAccentTitle);
    assert_eq!(english, "Accent colour");
    for lang in [Lang::Es, Lang::Fr, Lang::De, Lang::PtBr] {
        assert_ne!(t_in(lang, Key::SettingsAppearanceAccentTitle), english);
        assert_ne!(t_in(lang, Key::SettingsAppearanceAccentCaption), english);
        for choice in AccentChoice::ALL {
            let key = match choice {
                AccentChoice::Blue => Key::SettingsAppearanceAccentBlue,
                AccentChoice::Emerald => Key::SettingsAppearanceAccentEmerald,
                AccentChoice::Amber => Key::SettingsAppearanceAccentAmber,
                AccentChoice::Rose => Key::SettingsAppearanceAccentRose,
                AccentChoice::Violet => Key::SettingsAppearanceAccentViolet,
            };
            assert!(!t_in(lang, key).is_empty());
            assert_ne!(
                t_in(lang, key),
                t_in(Lang::EnUs, key),
                "{choice:?} in {lang:?}"
            );
        }
    }
    let before = Lang::current();
    set_lang(Lang::De);
    assert_eq!(AccentChoice::Blue.label(), "Blau");
    set_lang(before);
}
