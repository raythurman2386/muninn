//! Settings › Appearance: the accent swatches and the Theme/Accent pairing.
//!
//! The palette itself lives in `accent.rs` (owned by the colour worker); these
//! tests cover the UI contract — five named swatches, immediate persistence,
//! and the two colour cards sharing a row only when the column has room.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use muninn_core::testing::TempVault;
use muninn_i18n::{Key, t};
use muninn_ui::accent::AccentChoice;
use muninn_ui::{Settings, SettingsTab, State, ThemeMode, on_key, poll, resolve_kit, view};
use rune::{Env, Runtime};

static NEXT: AtomicUsize = AtomicUsize::new(0);

fn unique_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "muninn-accent-{tag}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("temp dir");
    dir
}

fn fixture(tag: &str, width: f32, height: f32) -> (TempVault, PathBuf, PathBuf, Runtime<State>) {
    let vault = TempVault::new(&[("Alpha.md", "# Alpha\n")]);
    let config = unique_dir(&format!("{tag}-config"));
    let state_home = unique_dir(&format!("{tag}-state"));
    let settings = Settings {
        // A pinned theme keeps the theme control mounted instead of the
        // "Following Omarchy" note, so the row geometry is comparable.
        theme: ThemeMode::Dark,
        last_vault: Some(vault.path().to_path_buf()),
        ..Settings::default()
    };
    let mut rt = Runtime::new(
        State::with_settings(
            vault.path().to_path_buf(),
            state_home.clone(),
            config.clone(),
            settings,
        ),
        view,
        (width, height),
        Env::new(true, 1.0),
    );
    rt.poll = Some(poll);
    rt.on_key = Some(on_key);
    rt.frame(0.0);
    rt.update(|s, _| {
        s.open_settings();
        s.set_settings_tab(SettingsTab::Appearance);
    });
    for _ in 0..6 {
        rt.frame(1.0 / 60.0);
    }
    (vault, config, state_home, rt)
}

fn frames(rt: &mut Runtime<State>, n: usize) {
    for _ in 0..n {
        rt.frame(1.0 / 60.0);
    }
}

fn click(rt: &mut Runtime<State>, key: &str) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("{key} is on screen"));
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    frames(rt, 3);
}

#[test]
fn the_five_swatches_are_named_and_choosing_one_persists_the_accent() {
    let (_vault, config, state_home, mut rt) = fixture("swatch", 1180.0, 780.0);

    for (index, choice) in AccentChoice::ALL.iter().enumerate() {
        let key = format!("settings-accent/option{index}");
        assert!(rt.find(&key).is_some(), "{key} is visible");
        let elements = rt.elements();
        let swatch = elements
            .iter()
            .find(|element| element.key.as_deref() == Some(key.as_str()))
            .expect("swatch element");
        assert_eq!(
            swatch.label.as_deref(),
            Some(choice.label()),
            "{key} is named by its localized label"
        );
        assert_eq!(
            swatch.help.as_deref(),
            Some(choice.label()),
            "{key} has the same label as help"
        );
    }
    let texts: Vec<String> = rt
        .elements()
        .into_iter()
        .flat_map(|element| [element.text, element.label])
        .flatten()
        .collect();
    for choice in AccentChoice::ALL {
        assert!(
            texts.iter().any(|text| text == choice.label()),
            "{} is drawn beside its swatch: {texts:?}",
            choice.as_key()
        );
    }
    assert_eq!(rt.state.accent, AccentChoice::Blue, "default accent");

    click(&mut rt, "settings-accent/option3"); // Rose
    assert_eq!(rt.state.accent, AccentChoice::Rose);
    assert_eq!(
        Settings::load_from(&config).accent,
        AccentChoice::Rose,
        "the pick is written to settings.json straight away"
    );
    let raw = fs::read_to_string(config.join("muninn/settings.json")).expect("settings file");
    assert!(
        raw.contains("\"accent\": \"rose\""),
        "the persisted key is stable: {raw}"
    );
    // The kit handed to the view carries the pick; the view never re-derives it.
    assert_eq!(
        resolve_kit(&rt.state, true).c.bg_accent,
        AccentChoice::Rose.surface()
    );

    // A fresh state mirrors the persisted choice.
    let restored = State::with_settings(
        rt.state.vault.root.clone(),
        state_home.clone(),
        config.clone(),
        Settings::load_from(&config),
    );
    assert_eq!(restored.accent, AccentChoice::Rose);

    let _ = fs::remove_dir_all(&config);
    let _ = fs::remove_dir_all(&state_home);
}

#[test]
fn a_followed_omarchy_palette_keeps_its_own_accent_and_hides_the_panel() {
    let dir = unique_dir("omarchy-accent");
    let palette = dir.join("colors.toml");
    fs::write(
        &palette,
        "background = \"#141414\"\nforeground = \"#e1e1e1\"\naccent = \"#34d399\"\n",
    )
    .expect("palette");
    let settings = Settings {
        theme: ThemeMode::Omarchy,
        accent: AccentChoice::Rose,
        ..Settings::default()
    };
    let mut rt = Runtime::new(
        State::with_settings(
            unique_dir("omarchy-vault"),
            dir.clone(),
            dir.clone(),
            settings,
        ),
        view,
        (1180.0, 780.0),
        Env::new(true, 1.0),
    );
    rt.update(|s, _| s.set_omarchy_path(palette));
    rt.update(|s, _| {
        s.open_settings();
        s.set_settings_tab(SettingsTab::Appearance);
    });
    for _ in 0..6 {
        rt.frame(1.0 / 60.0);
    }

    assert!(rt.find("settings-theme-note").is_some(), "following note");
    assert!(
        rt.find("settings-accent-card").is_none(),
        "no second accent panel"
    );
    assert_eq!(
        resolve_kit(&rt.state, true).c.bg_accent,
        rune::color::hex("#34d399").expect("palette accent"),
        "Omarchy's own accent wins over the stored pick"
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn theme_and_accent_share_a_row_on_wide_layouts_and_stack_when_narrow() {
    for (width, height) in [(1180.0, 780.0), (840.0, 640.0), (560.0, 600.0)] {
        let (_vault, config, state_home, rt) = fixture("pair", width, height);
        let theme = rt.presented("settings-theme-card").expect("theme card").0;
        let accent = rt.presented("settings-accent-card").expect("accent card").0;
        if width >= 980.0 {
            assert!(
                (theme[1] - accent[1]).abs() < 12.0 && accent[0] > theme[0],
                "the two colour cards share a row at {width}pt: theme {theme:?} accent {accent:?}"
            );
        } else {
            assert!(
                accent[1] > theme[1] + theme[3],
                "the cards stack at {width}pt: theme {theme:?} accent {accent:?}"
            );
        }
        for index in 0..AccentChoice::ALL.len() {
            let key = format!("settings-accent/option{index}");
            let rect = rt.presented(&key).expect("swatch").0;
            assert!(
                rect[0] >= -1.0 && rect[0] + rect[2] <= width + 1.0,
                "{key} stays inside a {width}pt window: {rect:?}"
            );
        }

        let _ = fs::remove_dir_all(&config);
        let _ = fs::remove_dir_all(&state_home);
    }

    // The section title and caption come from the catalog, not hardcoded copy.
    let (_vault, config, state_home, rt) = fixture("copy", 1180.0, 780.0);
    let texts: Vec<String> = rt
        .elements()
        .into_iter()
        .flat_map(|element| [element.text, element.label])
        .flatten()
        .collect();
    assert!(
        texts
            .iter()
            .any(|text| text == t(Key::SettingsAppearanceAccentTitle))
    );
    assert!(
        texts
            .iter()
            .any(|text| text == t(Key::SettingsAppearanceAccentCaption))
    );
    let _ = fs::remove_dir_all(&config);
    let _ = fs::remove_dir_all(&state_home);
}
