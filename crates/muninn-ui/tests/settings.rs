//! M3 DES-01/LIF-01: settings persistence, session restore, vault switching,
//! the recent-vault MRU, first-run welcome and the Help overlay.
//!
//! Settings tests use explicit config/state roots so the user's real
//! `~/.config/muninn/settings.json` is never touched.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use muninn_core::testing::TempVault;
use muninn_ui::{
    Density, GraphEffectIntensity, GraphEffects, Mode, Scope, Settings, SettingsTab, State,
    ThemeMode, on_key, poll, view,
};
use rune::{Env, Key, KeyEvent, Mods, Runtime};

static NEXT: AtomicUsize = AtomicUsize::new(0);

fn unique_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "muninn-lif-{tag}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("temp dir");
    dir
}

fn vault_fixture() -> TempVault {
    // A four-note fixture (and an explicit `to_vec`) keeps this helper distinct
    // from the other suites' three-note `temp_vault` builders.
    let notes = [
        ("Alpha.md", "# Alpha\n\nSee [[Beta]].\n"),
        ("Beta.md", "# Beta\n\nBack to [[Alpha]].\n"),
        ("folder/Gamma.md", "# Gamma\n\nNested.\n"),
        ("Later.md", "# Later\n\nA later note.\n"),
    ];
    let notes = notes.to_vec();
    TempVault::new(&notes)
}

fn state_at(root: PathBuf, config: &Path, state_home: &Path) -> State {
    State::with_settings(
        root,
        state_home.to_path_buf(),
        config.to_path_buf(),
        Settings::load_from(config),
    )
}

fn command(c: char) -> KeyEvent {
    KeyEvent {
        key: Key::Command(c),
        mods: Mods {
            cmd: true,
            ..Mods::default()
        },
    }
}

fn escape() -> KeyEvent {
    KeyEvent {
        key: Key::Escape,
        mods: Mods::default(),
    }
}

#[test]
fn settings_round_trip_restores_theme_collapsed_note_and_mode() {
    let vault = vault_fixture();
    let config = unique_dir("restore-config");
    let state_home = unique_dir("restore-state");

    let settings = Settings {
        theme: ThemeMode::Dark,
        collapsed: vec!["folder".to_owned()],
        last_vault: Some(vault.path().to_path_buf()),
        selected_rel: Some("folder/Gamma.md".to_owned()),
        mode: Mode::Preview,
        scope: Scope::Local,
        ..Settings::default()
    };
    let state = State::with_settings(
        vault.path().to_path_buf(),
        state_home.clone(),
        config.clone(),
        settings,
    );

    assert_eq!(state.theme, ThemeMode::Dark, "theme restored");
    assert!(state.is_collapsed("folder"), "collapsed folder restored");
    let selected = state.selected.expect("a note is open");
    assert_eq!(state.vault.notes[selected].rel, "folder/Gamma.md");
    assert_eq!(state.mode, Mode::Preview);
    assert_eq!(state.scope, Scope::Local);

    let _ = fs::remove_dir_all(&config);
    let _ = fs::remove_dir_all(&state_home);
}

#[test]
fn toggles_and_note_opens_are_persisted_immediately() {
    let vault = vault_fixture();
    let config = unique_dir("persist-config");
    let state_home = unique_dir("persist-state");
    let mut state = state_at(vault.path().to_path_buf(), &config, &state_home);

    state.set_theme(ThemeMode::Dark);
    state.toggle_folder("folder");
    let beta = state.vault.resolve("Beta").expect("Beta");
    state.load_note(beta, true);
    state.set_mode(Mode::Graph);
    state.set_scope(Scope::Local);

    // Read the file back without a second State so the assertion covers the
    // write path, not just in-memory fields.
    let saved = Settings::load_from(&config);
    assert_eq!(saved.theme, ThemeMode::Dark);
    assert!(saved.collapsed.iter().any(|folder| folder == "folder"));
    assert_eq!(saved.selected_rel.as_deref(), Some("Beta.md"));
    assert_eq!(saved.mode, Mode::Graph);
    assert_eq!(saved.scope, Scope::Local);
    assert_eq!(
        saved.last_vault.as_deref(),
        Some(vault.path()),
        "opening a note keeps the vault in settings"
    );

    let _ = fs::remove_dir_all(&config);
    let _ = fs::remove_dir_all(&state_home);
}

#[test]
fn corrupt_settings_fall_back_to_defaults_without_failing_startup() {
    let vault = vault_fixture();
    let config = unique_dir("corrupt-config");
    let state_home = unique_dir("corrupt-state");
    let path = config.join("muninn").join("settings.json");
    fs::create_dir_all(path.parent().expect("parent")).expect("settings dir");
    fs::write(&path, "{ broken json").expect("garbage");

    assert_eq!(Settings::load_from(&config), Settings::default());
    let state = state_at(vault.path().to_path_buf(), &config, &state_home);
    assert_eq!(
        state.theme,
        ThemeMode::Omarchy,
        "omarchy is the default theme source"
    );
    assert!(!state.is_collapsed("folder"));
    assert!(state.selected.is_some(), "the vault still opens");
    assert!(state.startup_error.is_none());

    let _ = fs::remove_dir_all(&config);
    let _ = fs::remove_dir_all(&state_home);
}

#[test]
fn vaults_switch_by_path_and_recent_vaults_stay_mru() {
    let first = vault_fixture();
    let second = unique_dir("second-vault");
    fs::write(second.join("Second.md"), "second vault").expect("note");
    let config = unique_dir("vault-config");
    let state_home = unique_dir("vault-state");
    let mut state = state_at(first.path().to_path_buf(), &config, &state_home);

    assert!(state.open_vault(&second.to_string_lossy()), "open by path");
    assert_eq!(state.vault.root, second);
    assert_eq!(state.recent_vaults().first(), Some(&second));

    assert!(state.open_vault(&first.path().to_string_lossy()));
    assert_eq!(state.recent_vaults()[0], first.path().to_path_buf());
    assert_eq!(state.recent_vaults()[1], second);

    // Reopening an older vault promotes it without duplicating the entry.
    assert!(state.open_recent_vault(1));
    assert_eq!(state.vault.root, second);
    assert_eq!(state.recent_vaults()[0], second);
    assert_eq!(
        state
            .recent_vaults()
            .iter()
            .filter(|path| path.as_path() == second.as_path())
            .count(),
        1
    );

    // The Settings path field's Open action uses the same switch path.
    state.begin_vault_prompt();
    state
        .vault_field
        .replace_text(first.path().to_string_lossy().as_ref());
    state.submit_vault_path();
    assert_eq!(state.vault.root, first.path());
    assert!(!state.vault_field.focused);

    let _ = fs::remove_dir_all(&config);
    let _ = fs::remove_dir_all(&state_home);
}

#[test]
fn a_missing_vault_is_created_and_shows_the_first_run_welcome() {
    let config = unique_dir("welcome-config");
    let state_home = unique_dir("welcome-state");
    let root = state_home.join("fresh-vault");
    assert!(!root.exists());

    let state = State::with_settings(
        root.clone(),
        state_home.clone(),
        config.clone(),
        Settings::default(),
    );
    assert!(root.is_dir(), "Vault::load creates a missing root");
    assert!(state.vault.notes.is_empty());
    assert!(state.welcome, "first-run banner is armed");
    assert!(state.startup_error.is_none());

    // Creating a vault from the menu also accepts a folder that does not exist.
    let mut state = state;
    let created = state_home.join("menu-vault");
    assert!(state.create_vault(&created.to_string_lossy()));
    assert!(created.is_dir());
    assert_eq!(state.vault.root, created);

    let _ = fs::remove_dir_all(&config);
    let _ = fs::remove_dir_all(&state_home);
}

#[cfg(feature = "native")]
#[test]
fn settings_vaults_section_opens_and_creates_vaults() {
    let vault = vault_fixture();
    let config = unique_dir("chip-config");
    let state_home = unique_dir("chip-state");
    let settings = Settings {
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
        (1180.0, 780.0),
        Env::new(true, 2.0),
    );
    rt.poll = Some(poll);
    rt.on_key = Some(on_key);
    rt.frame(0.0);

    // The sidebar no longer carries a vault chip: Settings is the vault surface.
    assert!(
        rt.find("vault-chip").is_none(),
        "the sidebar vault chip row is gone"
    );

    rt.key(command(','));
    for _ in 0..8 {
        rt.frame(1.0 / 60.0);
    }
    assert!(rt.state.settings_open);
    assert!(rt.find("settings-panel").is_some(), "the page is mounted");
    assert!(
        rt.find("vault-prompt").is_some(),
        "the typed-path card lives in the Vaults section"
    );
    assert!(rt.find("vault-path").is_some());
    for key in ["vault-open", "vault-create", "vault-cancel"] {
        assert!(rt.find(key).is_some(), "{key} lives in Settings");
    }
    // Native builds keep the user-chosen folder card and never the non-native
    // storage explainer. `vault_storage_tests` pins the other build modes.
    assert!(
        rt.find("settings-vault-storage").is_none(),
        "the path card replaces the storage explainer"
    );
    assert!(
        rt.find("settings-recents").is_some(),
        "Settings is the single place to manage recent vaults"
    );

    // Open vault by typed path: submit closes Settings and switches vaults.
    let opened = unique_dir("settings-open-vault");
    rt.update(|s, _| {
        s.vault_field
            .replace_text(opened.to_string_lossy().as_ref())
    });
    for _ in 0..4 {
        rt.frame(1.0 / 60.0);
    }
    let (x, y) = rt.find("vault-open").expect("Open vault");
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    for _ in 0..4 {
        rt.frame(1.0 / 60.0);
    }
    assert!(!rt.state.settings_open, "a successful open closes Settings");
    assert_eq!(rt.state.vault.root, opened);

    // New vault creates a missing folder and closes Settings the same way.
    rt.key(command(','));
    for _ in 0..8 {
        rt.frame(1.0 / 60.0);
    }
    let created = state_home.join("settings-new-vault");
    rt.update(|s, _| {
        s.vault_field
            .replace_text(created.to_string_lossy().as_ref())
    });
    for _ in 0..4 {
        rt.frame(1.0 / 60.0);
    }
    let (x, y) = rt.find("vault-create").expect("New vault");
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    for _ in 0..4 {
        rt.frame(1.0 / 60.0);
    }
    assert!(!rt.state.settings_open);
    assert!(created.is_dir(), "New vault creates the missing folder");
    assert_eq!(rt.state.vault.root, created);

    // Esc from the focused path field closes Settings instead of only blurring.
    rt.key(command(','));
    for _ in 0..8 {
        rt.frame(1.0 / 60.0);
    }
    let (x, y) = rt.find("vault-path").expect("vault path field");
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    for _ in 0..4 {
        rt.frame(1.0 / 60.0);
    }
    assert!(rt.state.vault_field.focused, "the path field owns typing");
    rt.key(escape());
    for _ in 0..4 {
        rt.frame(1.0 / 60.0);
    }
    assert!(!rt.state.settings_open, "Escape closes Settings");
    assert!(
        !rt.state.vault_field.focused,
        "the hidden field drops focus"
    );

    let _ = fs::remove_dir_all(&config);
    let _ = fs::remove_dir_all(&state_home);
    let _ = fs::remove_dir_all(&opened);
}

#[test]
fn help_overlay_opens_with_command_question_and_escape_closes() {
    let vault = vault_fixture();
    let state_home = unique_dir("help-state");
    let mut rt = Runtime::new(
        State::with_state_home(vault.path().to_path_buf(), state_home.clone()),
        view,
        (1180.0, 780.0),
        Env::new(true, 2.0),
    );
    rt.poll = Some(poll);
    rt.on_key = Some(on_key);
    rt.frame(0.0);

    rt.key(command('?'));
    rt.frame(1.0 / 60.0);
    assert!(rt.state.help, "Cmd+? opens Help");
    assert!(rt.find("help-panel").is_some(), "the overlay is mounted");
    assert!(rt.find("help-report-issue").is_some());

    rt.key(escape());
    rt.frame(1.0 / 60.0);
    assert!(!rt.state.help, "Escape closes Help");
    assert!(rt.find("help-panel").is_none());

    let _ = fs::remove_dir_all(&state_home);
}

#[test]
fn opening_settings_replaces_the_help_page() {
    let vault = vault_fixture();
    let state_home = unique_dir("settings-over-help-state");
    let mut rt = Runtime::new(
        State::with_state_home(vault.path().to_path_buf(), state_home.clone()),
        view,
        (1180.0, 780.0),
        Env::new(true, 2.0),
    );
    rt.poll = Some(poll);
    rt.on_key = Some(on_key);
    rt.frame(0.0);

    rt.key(command('?'));
    rt.frame(1.0 / 60.0);
    assert!(rt.state.help, "Cmd+? opens Help");
    assert!(rt.find("help-panel").is_some());

    rt.key(command(','));
    for _ in 0..4 {
        rt.frame(1.0 / 60.0);
    }
    assert!(rt.state.settings_open, "Cmd+, opens Settings");
    assert!(!rt.state.help, "Settings dismisses Help");
    assert!(rt.find("help-panel").is_none());
    assert!(rt.find("settings-panel").is_some());

    let _ = fs::remove_dir_all(&state_home);
}

#[test]
fn settings_page_opens_by_shortcut_changes_persist_and_returns_focus() {
    let vault = vault_fixture();
    let config = unique_dir("modal-config");
    let state_home = unique_dir("modal-state");
    let settings = Settings {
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
        (1180.0, 780.0),
        Env::new(true, 2.0),
    );
    rt.poll = Some(poll);
    rt.on_key = Some(on_key);
    // Hosts running Omarchy have a fourth theme stop; this test asserts the
    // three-stop control a non-Omarchy user sees.
    rt.state.disable_omarchy_theme();
    rt.frame(0.0);

    // Typing focus is the invoker: the page must take it and give it back.
    rt.state.focus_editor();
    rt.frame(1.0 / 60.0);
    assert!(rt.state.editor.focused);

    rt.key(command(','));
    for _ in 0..8 {
        rt.frame(1.0 / 60.0);
    }
    assert!(rt.state.settings_open, "Ctrl/Cmd+, opens Settings");
    assert!(rt.find("settings-panel").is_some(), "the page is mounted");
    assert!(
        !rt.state.editor.focused,
        "the page's controls own the keyboard while open"
    );
    // A page replaces the main column; the sidebar and its controls stay.
    assert!(
        rt.find("search-box").is_some(),
        "the sidebar remains beside the Settings page"
    );
    assert!(
        rt.find("settings-dialog").is_none(),
        "Settings is no longer a dialog"
    );

    // Theme lives on the Appearance tab (the third tab). With no Omarchy
    // palette the control has three stops, so Light is the last one.
    let (x, y) = rt.find("settings-tabs/segment2").expect("Appearance tab");
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    for _ in 0..4 {
        rt.frame(1.0 / 60.0);
    }
    let (x, y) = rt.find("settings-theme/segment2").expect("Light segment");
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.theme, ThemeMode::Light);

    // Autosave steps by 0.05 s and is clamped by the setter. It lives on the
    // Editor tab (the second tab).
    let (x, y) = rt.find("settings-tabs/segment1").expect("Editor tab");
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    for _ in 0..4 {
        rt.frame(1.0 / 60.0);
    }
    let (x, y) = rt.find("settings-autosave-plus").expect("autosave +");
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(1.0 / 60.0);

    let saved = Settings::load_from(&config);
    assert_eq!(saved.theme, ThemeMode::Light, "theme persisted immediately");
    assert!(
        (saved.autosave_delay - 0.60).abs() < 1e-6,
        "autosave delay persisted: {}",
        saved.autosave_delay
    );

    rt.key(escape());
    for _ in 0..4 {
        rt.frame(1.0 / 60.0);
    }
    assert!(!rt.state.settings_open, "Escape closes Settings");
    assert!(rt.find("settings-panel").is_none());
    assert!(
        rt.state.editor.focused,
        "Escape returns typing focus to the editor"
    );

    let _ = fs::remove_dir_all(&config);
    let _ = fs::remove_dir_all(&state_home);
}

#[test]
fn vault_prompt_text_stays_inside_the_page() {
    // The hint (and any vault error) lives in the Settings Vaults card, which
    // now fills the page's scroll body, so an unwrapped line would paint past
    // the card and the main column.
    for (width, height) in [(1180.0, 780.0), (840.0, 640.0)] {
        let vault = vault_fixture();
        let config = unique_dir("prompt-config");
        let state_home = unique_dir("prompt-state");
        let settings = Settings {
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
            Env::new(true, 2.0),
        );
        rt.poll = Some(poll);
        rt.on_key = Some(on_key);
        rt.frame(0.0);
        rt.update(|s, _| s.open_settings());
        for _ in 0..4 {
            rt.frame(1.0 / 60.0);
        }
        assert!(rt.state.settings_open);

        let page = rt.presented("settings-panel").expect("settings page").0;
        let page_right = page[0] + page[2];
        let card = rt.presented("vault-prompt").expect("prompt card").0;
        let card_right = card[0] + card[2];
        assert!(
            card_right <= page_right + 1.0,
            "the prompt card overflows the page at {width}pt window: page {page:?} card {card:?}"
        );
        let elements = rt.elements();
        let hint = elements
            .iter()
            .find(|element| {
                element
                    .text
                    .as_deref()
                    .is_some_and(|text| text.starts_with("Paste a folder path"))
            })
            .expect("hint line");
        let hint_right = hint.rect[0] + hint.rect[2];
        assert!(
            hint_right <= card_right + 1.0,
            "hint overflows the card at {width}pt window: card {card:?} hint {:?}",
            hint.rect
        );
        for key in ["vault-open", "vault-create", "vault-cancel"] {
            let rect = rt.presented(key).expect(key).0;
            assert!(
                rect[0] + rect[2] <= card_right + 1.0,
                "{key} overflows the card at {width}pt window: card {card:?} rect {rect:?}"
            );
        }

        // Vault errors (path plus OS reason) can be longer than the card, so
        // the error line must wrap too instead of painting past the page.
        rt.update(|s, _| {
            s.error = Some(muninn_i18n::could_not_create_vault(format!(
                "/very/long/path/without/spaces/{}/notes denied (os error 13)",
                "a".repeat(180)
            )));
        });
        for _ in 0..4 {
            rt.frame(1.0 / 60.0);
        }
        let elements = rt.elements();
        let error = elements
            .iter()
            .find(|element| element.key.as_deref() == Some("vault-prompt-error"))
            .expect("error line");
        assert!(
            error.rect[0] + error.rect[2] <= page_right + 1.0,
            "error overflows the page at {width}pt window: page {page:?} error {:?}",
            error.rect
        );
        assert!(
            error.rect[3] > 24.0,
            "error is one unwrapped line at {width}pt window: error {:?}",
            error.rect
        );

        let _ = fs::remove_dir_all(&config);
        let _ = fs::remove_dir_all(&state_home);
    }
}

#[test]
fn sidebar_gear_opens_the_page_and_the_toggle_chord_closes_it() {
    let vault = vault_fixture();
    let config = unique_dir("gear-config");
    let state_home = unique_dir("gear-state");
    let settings = Settings {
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
        (1180.0, 780.0),
        Env::new(true, 2.0),
    );
    rt.poll = Some(poll);
    rt.on_key = Some(on_key);
    rt.frame(0.0);

    let (x, y) = rt.find("settings-open").expect("sidebar gear");
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    for _ in 0..8 {
        rt.frame(1.0 / 60.0);
    }
    assert!(rt.state.settings_open, "the gear opens Settings");
    assert!(rt.find("settings-panel").is_some(), "the page is mounted");
    assert!(rt.find("settings-dialog").is_none(), "not a dialog");
    assert!(rt.find("search-box").is_some(), "the sidebar stays");

    // Cmd/Ctrl+, is a toggle, so it puts the page away as well.
    rt.key(command(','));
    for _ in 0..4 {
        rt.frame(1.0 / 60.0);
    }
    assert!(!rt.state.settings_open, "the same chord closes Settings");
    assert!(rt.find("settings-panel").is_none());

    // Close dismisses the page the same way and leaves nothing behind.
    let (x, y) = rt.find("settings-open").expect("sidebar gear");
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    for _ in 0..4 {
        rt.frame(1.0 / 60.0);
    }
    assert!(rt.state.settings_open);
    let (x, y) = rt.find("settings-close").expect("Close");
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    for _ in 0..4 {
        rt.frame(1.0 / 60.0);
    }
    assert!(!rt.state.settings_open, "Close dismisses Settings");
    assert!(rt.find("settings-panel").is_none());

    let _ = fs::remove_dir_all(&config);
    let _ = fs::remove_dir_all(&state_home);
}

#[test]
fn settings_page_uses_the_main_column_and_wraps_its_tabs_when_narrow() {
    for (width, height) in [(1180.0, 780.0), (840.0, 640.0), (560.0, 600.0)] {
        let vault = vault_fixture();
        let config = unique_dir("page-layout-config");
        let state_home = unique_dir("page-layout-state");
        let settings = Settings {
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
            Env::new(true, 2.0),
        );
        rt.poll = Some(poll);
        rt.on_key = Some(on_key);
        rt.frame(0.0);
        rt.update(|s, _| s.open_settings());
        for _ in 0..6 {
            rt.frame(1.0 / 60.0);
        }

        let page = rt.presented("settings-panel").expect("settings page").0;
        if rt.state.compact() {
            // Below 600 pt the sidebar is a closed drawer: Settings owns the
            // full width instead of starting after a permanent column.
            assert!(page[0] <= 1.0, "the page fills the phone width: {page:?}");
        } else {
            let search = rt.presented("search-box").expect("sidebar search").0;
            assert!(
                page[0] >= search[0] + search[2] - 1.0,
                "the page starts after the sidebar at {width}pt: page {page:?} search {search:?}"
            );
        }
        assert!(
            page[3] >= height - 1.0,
            "the page fills the window height at {width}pt: page {page:?}"
        );
        assert!(
            page[0] + page[2] <= width + 1.0,
            "the page stays inside the window at {width}pt: page {page:?}"
        );
        assert!(rt.find("settings-scroll").is_some(), "the body scrolls");
        assert!(
            rt.find("settings-kanban-scroll").is_none(),
            "the Kanban tab no longer has a dialog-height scroll cap"
        );

        let mut rows: Vec<f32> = Vec::new();
        for index in 0..SettingsTab::ALL.len() {
            let (x, y) = rt
                .find(&format!("settings-tabs/segment{index}"))
                .unwrap_or_else(|| panic!("segment{index} at {width}pt"));
            assert!(
                x >= page[0] - 1.0 && x <= page[0] + page[2] + 1.0,
                "segment{index} leaves the page at {width}pt: ({x}, {y}) page {page:?}"
            );
            if !rows.iter().any(|row| (row - y).abs() < 2.0) {
                rows.push(y);
            }
            // Every Settings control stays inside the main column too.
        }
        for element in rt.elements() {
            let key = element.key.as_deref().unwrap_or("");
            if !key.starts_with("settings-") || key == "settings-open" {
                continue;
            }
            assert!(
                element.rect[0] + element.rect[2] <= width + 1.0,
                "{key} overflows a {width}pt window: {:?}",
                element.rect
            );
        }
        if rt.state.compact() {
            // The phone shell drops the permanent sidebar, so the page (and
            // its tab strip) gets the full width and the tabs share a row.
            assert_eq!(rows.len(), 1, "the tabs share one row on a phone: {rows:?}");
        } else if width < 840.0 {
            assert!(
                rows.len() > 1,
                "the six tabs wrap in a narrow column: rows {rows:?}"
            );
        } else {
            assert_eq!(rows.len(), 1, "the tabs share one row at {width}pt");
        }

        let _ = fs::remove_dir_all(&config);
        let _ = fs::remove_dir_all(&state_home);
    }
}

#[test]
fn graph_effects_defaults_to_classic_and_round_trips_through_settings_json() {
    let config = unique_dir("fx-round-trip");
    let path = config.join("muninn").join("settings.json");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    // A file written before the setting existed: no graph_effects key.
    fs::write(
        &path,
        r#"{
  "theme": "dark",
  "collapsed": [],
  "mode": "editor",
  "scope": "global",
  "autosave_delay": 0.55,
  "recent_vaults": [],
  "note_template": ""
}"#,
    )
    .unwrap();
    let loaded = Settings::load_from(&config);
    assert_eq!(
        loaded.graph_effects,
        GraphEffects::Classic,
        "an upgrade keeps today's graph look"
    );
    assert_eq!(Settings::default().graph_effects, GraphEffects::Classic);

    loaded.save_to(&config).expect("save");
    let text = fs::read_to_string(&path).expect("read");
    assert!(
        text.contains("\"graph_effects\": \"classic\""),
        "the default is written explicitly: {text}"
    );

    // A non-default choice round-trips, and the legacy `minimal` spelling
    // loads as Off and is written back canonically.
    let electric = Settings {
        graph_effects: GraphEffects::Electric,
        ..Settings::default()
    };
    electric.save_to(&config).expect("save");
    assert_eq!(
        Settings::load_from(&config).graph_effects,
        GraphEffects::Electric
    );
    let minimal = Settings::load_from(&config);
    assert_eq!(minimal.graph_effects, GraphEffects::Electric);
    fs::write(&path, r#"{ "graph_effects": "minimal", "theme": "dark" }"#).unwrap();
    assert_eq!(
        Settings::load_from(&config).graph_effects,
        GraphEffects::Off
    );

    let _ = fs::remove_dir_all(&config);
}

#[test]
fn graph_effect_intensity_defaults_to_balanced_and_round_trips_through_settings_json() {
    let config = unique_dir("fx-intensity-round-trip");
    let path = config.join("muninn").join("settings.json");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    // A file written before the setting existed: no graph_effect_intensity key.
    fs::write(
        &path,
        r#"{
  "theme": "dark",
  "graph_effects": "electric",
  "collapsed": [],
  "mode": "graph",
  "scope": "global"
}"#,
    )
    .unwrap();
    let loaded = Settings::load_from(&config);
    assert_eq!(
        loaded.graph_effect_intensity,
        GraphEffectIntensity::Balanced,
        "an upgrade keeps today's intensity"
    );
    assert_eq!(
        Settings::default().graph_effect_intensity,
        GraphEffectIntensity::Balanced
    );

    loaded.save_to(&config).expect("save");
    let text = fs::read_to_string(&path).expect("read");
    assert!(
        text.contains("\"graph_effect_intensity\": \"balanced\""),
        "the default is written explicitly: {text}"
    );

    // Every level round-trips, and Balanced is exactly the old picture.
    assert_eq!(GraphEffectIntensity::Balanced.scale(), 1.0);
    for level in GraphEffectIntensity::ALL {
        let settings = Settings {
            graph_effect_intensity: level,
            ..Settings::default()
        };
        settings.save_to(&config).expect("save");
        let text = fs::read_to_string(&path).expect("read");
        assert!(
            text.contains(&format!(
                "\"graph_effect_intensity\": \"{}\"",
                level.as_key()
            )),
            "{text}"
        );
        assert_eq!(
            Settings::load_from(&config).graph_effect_intensity,
            level,
            "{} round-trips",
            level.as_key()
        );
    }

    // A value this build does not know is the same as no value.
    fs::write(&path, r#"{ "graph_effect_intensity": "ludicrous" }"#).unwrap();
    assert_eq!(
        Settings::load_from(&config).graph_effect_intensity,
        GraphEffectIntensity::Balanced
    );

    let _ = fs::remove_dir_all(&config);
}

/// Issue #432: the density picker applies every choice on a phone and on a
/// desktop, writes it immediately, and can return to Comfortable.
#[test]
fn density_picker_cycles_every_choice_and_returns_to_comfortable_on_phone_and_desktop() {
    fn click(rt: &mut Runtime<State>, key: &str) {
        let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing {key}"));
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        for _ in 0..6 {
            rt.frame(1.0 / 60.0);
        }
    }

    for size in [(360.0, 780.0), (1180.0, 780.0)] {
        let vault = vault_fixture();
        let config = unique_dir("density-cycle-config");
        let state_home = unique_dir("density-cycle-state");
        let settings = Settings {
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
            size,
            Env::new(true, 2.0),
        );
        rt.poll = Some(poll);
        rt.on_key = Some(on_key);
        rt.frame(0.0);
        if rt.state.compact() {
            click(&mut rt, "phone-settings");
        } else {
            click(&mut rt, "settings-open");
        }
        click(&mut rt, "settings-tabs/segment2");
        assert_eq!(rt.state.density(), Density::Comfortable);

        for density in [
            Density::Compact,
            Density::Comfortable,
            Density::Spacious,
            Density::Comfortable,
        ] {
            let key = format!("settings-density/option{}", density.index());
            click(&mut rt, &key);
            assert_eq!(
                rt.state.density(),
                density,
                "{key} did not apply at {size:?}"
            );
            assert_eq!(
                Settings::load_from(&config).density,
                density,
                "{key} did not persist at {size:?}"
            );
        }

        let _ = fs::remove_dir_all(&config);
        let _ = fs::remove_dir_all(&state_home);
    }
}

#[test]
fn the_graph_tab_intensity_picker_applies_and_persists_immediately() {
    let vault = vault_fixture();
    let config = unique_dir("fx-intensity-picker-config");
    let state_home = unique_dir("fx-intensity-picker-state");
    let settings = Settings {
        theme: ThemeMode::Dark,
        last_vault: Some(vault.path().to_path_buf()),
        graph_effects: GraphEffects::Electric,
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
        (1180.0, 780.0),
        Env::new(true, 2.0),
    );
    rt.poll = Some(poll);
    rt.on_key = Some(on_key);
    rt.frame(0.0);
    rt.key(command(','));
    for _ in 0..8 {
        rt.frame(1.0 / 60.0);
    }
    // The Graph tab is the fourth: Vaults, Editor, Appearance, Graph.
    let (x, y) = rt.find("settings-tabs/segment3").expect("Graph tab");
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    for _ in 0..4 {
        rt.frame(1.0 / 60.0);
    }
    assert!(
        rt.find("settings-graph-effect-intensity").is_some(),
        "the intensity picker is on the Graph tab"
    );
    assert_eq!(rt.state.effect_intensity(), GraphEffectIntensity::Balanced);

    // Segments are Subtle, Balanced, Intense.
    let (x, y) = rt
        .find("settings-graph-effect-intensity/segment2")
        .expect("Intense segment");
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.effect_intensity(), GraphEffectIntensity::Intense);
    assert_eq!(
        Settings::load_from(&config).graph_effect_intensity,
        GraphEffectIntensity::Intense,
        "the choice is written immediately"
    );

    let (x, y) = rt
        .find("settings-graph-effect-intensity/segment0")
        .expect("Subtle segment");
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.effect_intensity(), GraphEffectIntensity::Subtle);
    assert_eq!(
        Settings::load_from(&config).graph_effect_intensity,
        GraphEffectIntensity::Subtle
    );

    // A fresh start restores the saved choice.
    let restored = State::with_settings(
        vault.path().to_path_buf(),
        state_home.clone(),
        config.clone(),
        Settings::load_from(&config),
    );
    assert_eq!(restored.effect_intensity(), GraphEffectIntensity::Subtle);

    let _ = fs::remove_dir_all(&config);
    let _ = fs::remove_dir_all(&state_home);
}

#[test]
fn the_graph_tab_effects_picker_applies_and_persists_immediately() {
    let vault = vault_fixture();
    let config = unique_dir("fx-picker-config");
    let state_home = unique_dir("fx-picker-state");
    let settings = Settings {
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
        (1180.0, 780.0),
        Env::new(true, 2.0),
    );
    rt.poll = Some(poll);
    rt.on_key = Some(on_key);
    rt.frame(0.0);
    rt.key(command(','));
    for _ in 0..8 {
        rt.frame(1.0 / 60.0);
    }
    // The Graph tab is the fourth: Vaults, Editor, Appearance, Graph.
    let (x, y) = rt.find("settings-tabs/segment3").expect("Graph tab");
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    for _ in 0..4 {
        rt.frame(1.0 / 60.0);
    }
    assert!(
        rt.find("settings-graph-effects").is_some(),
        "the picker is on the Graph tab"
    );
    assert_eq!(rt.state.graph_effects(), GraphEffects::Classic);

    // Segments are Classic, Electric, Off.
    let (x, y) = rt
        .find("settings-graph-effects/segment1")
        .expect("Electric segment");
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.graph_effects(), GraphEffects::Electric);
    assert_eq!(
        Settings::load_from(&config).graph_effects,
        GraphEffects::Electric,
        "the choice is written immediately"
    );

    let (x, y) = rt
        .find("settings-graph-effects/segment2")
        .expect("Off segment");
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.graph_effects(), GraphEffects::Off);
    assert_eq!(
        Settings::load_from(&config).graph_effects,
        GraphEffects::Off
    );

    // A fresh start restores the saved choice.
    let restored = State::with_settings(
        vault.path().to_path_buf(),
        state_home.clone(),
        config.clone(),
        Settings::load_from(&config),
    );
    assert_eq!(restored.graph_effects(), GraphEffects::Off);

    let _ = fs::remove_dir_all(&config);
    let _ = fs::remove_dir_all(&state_home);
}

#[test]
fn density_defaults_to_comfortable_and_comfortable_is_exactly_todays_spacing() {
    assert_eq!(Settings::default().density, Density::Comfortable);
    assert_eq!(Density::default(), Density::Comfortable);
    // Comfortable is the old spacing byte for byte; the other choices scale
    // without rounding, so small content gaps still respond to density.
    for base in [
        0.0, 3.0, 6.0, 8.0, 10.0, 12.0, 14.0, 16.0, 20.0, 28.0, 36.0, 52.0,
    ] {
        assert_eq!(Density::Comfortable.spacing(base), base);
    }
    assert_eq!(Density::Compact.spacing(10.0), 6.5);
    assert_eq!(Density::Spacious.spacing(10.0), 12.0);
}

#[test]
fn a_legacy_settings_file_with_no_density_loads_comfortable() {
    let config = unique_dir("density-legacy");
    let path = config.join("muninn").join("settings.json");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    // Every file written before the density setting existed has no key.
    fs::write(
        &path,
        r#"{
  "theme": "dark",
  "collapsed": [],
  "mode": "editor",
  "scope": "global"
}"#,
    )
    .unwrap();
    assert_eq!(Settings::load_from(&config).density, Density::Comfortable);

    // Saving writes the choice explicitly so the file documents it.
    Settings::load_from(&config).save_to(&config).expect("save");
    let text = fs::read_to_string(&path).expect("read");
    assert!(text.contains("\"density\": \"comfortable\""), "{text}");

    let _ = fs::remove_dir_all(&config);
}

#[test]
fn every_density_round_trips_and_unknown_values_fall_back() {
    let config = unique_dir("density-round-trip");
    let path = config.join("muninn").join("settings.json");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    for density in Density::ALL {
        let settings = Settings {
            density,
            ..Settings::default()
        };
        settings.save_to(&config).expect("save");
        let text = fs::read_to_string(&path).expect("read");
        assert!(
            text.contains(&format!("\"density\": \"{}\"", density.as_key())),
            "{text}"
        );
        assert_eq!(Settings::load_from(&config).density, density);
        assert_eq!(Density::from_key(Some(density.as_key())), density);
    }

    // A value this build does not know is the same as no value.
    fs::write(&path, r#"{ "density": "ludicrous" }"#).unwrap();
    assert_eq!(Settings::load_from(&config).density, Density::Comfortable);
    assert_eq!(Density::from_key(None), Density::Comfortable);
    assert_eq!(Density::from_key(Some("")), Density::Comfortable);

    let _ = fs::remove_dir_all(&config);
}

#[test]
fn the_appearance_density_picker_applies_and_persists_immediately() {
    let vault = vault_fixture();
    let config = unique_dir("density-picker-config");
    let state_home = unique_dir("density-picker-state");
    let settings = Settings {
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
        (1180.0, 780.0),
        Env::new(true, 2.0),
    );
    rt.poll = Some(poll);
    rt.on_key = Some(on_key);
    rt.frame(0.0);
    rt.key(command(','));
    for _ in 0..8 {
        rt.frame(1.0 / 60.0);
    }
    // The Appearance tab is the third: Vaults, Editor, Appearance.
    let (x, y) = rt.find("settings-tabs/segment2").expect("Appearance tab");
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    for _ in 0..4 {
        rt.frame(1.0 / 60.0);
    }
    assert!(
        rt.find("settings-density/option1").is_some(),
        "the density radiogroup is on the Appearance tab"
    );
    assert_eq!(rt.state.density(), Density::Comfortable);

    // Options are Compact, Comfortable, Spacious.
    let (x, y) = rt
        .find("settings-density/option2")
        .expect("Spacious option");
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.density(), Density::Spacious);
    assert_eq!(
        Settings::load_from(&config).density,
        Density::Spacious,
        "the choice is written immediately"
    );

    let (x, y) = rt.find("settings-density/option0").expect("Compact option");
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.density(), Density::Compact);
    assert_eq!(Settings::load_from(&config).density, Density::Compact);

    // A fresh start restores the saved choice.
    let restored = State::with_settings(
        vault.path().to_path_buf(),
        state_home.clone(),
        config.clone(),
        Settings::load_from(&config),
    );
    assert_eq!(restored.density(), Density::Compact);

    let _ = fs::remove_dir_all(&config);
    let _ = fs::remove_dir_all(&state_home);
}

#[test]
fn settings_tab_sections_share_one_gap_and_card_padding() {
    for (width, height) in [(1180.0, 780.0), (390.0, 780.0)] {
        let vault = vault_fixture();
        let config = unique_dir("spacing-config");
        let state_home = unique_dir("spacing-state");
        let mut rt = Runtime::new(
            State::with_settings(
                vault.path().to_path_buf(),
                state_home.clone(),
                config.clone(),
                Settings {
                    theme: ThemeMode::Dark,
                    last_vault: Some(vault.path().to_path_buf()),
                    ..Settings::default()
                },
            ),
            view,
            (width, height),
            Env::new(true, 2.0),
        );
        rt.poll = Some(poll);
        rt.on_key = Some(on_key);
        rt.frame(0.0);
        rt.update(|s, _| s.open_settings());
        for _ in 0..6 {
            rt.frame(1.0 / 60.0);
        }
        let gap = if rt.state.compact() { 12.0 } else { 16.0 };
        let tab_keys = [
            "settings-tab-vaults",
            "settings-tab-editor",
            "settings-tab-appearance",
            "settings-tab-graph",
            "settings-tab-sync",
            "settings-tab-kanban",
        ];
        for (index, tab) in SettingsTab::ALL.iter().enumerate() {
            rt.update(|s, _| s.set_settings_tab(*tab));
            for _ in 0..4 {
                rt.frame(1.0 / 60.0);
            }
            let elements = rt.elements();
            let key = tab_keys[index];
            let root = elements
                .iter()
                .position(|e| e.key.as_deref() == Some(key) && !e.exiting)
                .unwrap_or_else(|| panic!("missing {key}"));
            let children: Vec<[f32; 4]> = elements
                .iter()
                .filter(|e| {
                    e.parent == Some(root) && !e.exiting && e.rect[2] > 0.0 && e.rect[3] > 0.0
                })
                .map(|e| e.rect)
                .collect();
            assert!(!children.is_empty(), "{key} has a card at {width}");
            for pair in children.windows(2) {
                let got = pair[1][1] - (pair[0][1] + pair[0][3]);
                assert!(
                    (got - gap).abs() <= 1.0,
                    "{key} card gap at {width}: {got} vs {gap}"
                );
            }
        }

        rt.update(|s, _| s.set_settings_tab(SettingsTab::Appearance));
        for _ in 0..4 {
            rt.frame(1.0 / 60.0);
        }
        let elements = rt.elements();
        let card_index = elements
            .iter()
            .position(|e| e.key.as_deref() == Some("settings-theme-card") && !e.exiting)
            .expect("theme card");
        let card = elements[card_index].rect;
        let children: Vec<[f32; 4]> = elements
            .iter()
            .filter(|e| {
                e.parent == Some(card_index) && !e.exiting && e.rect[2] > 0.0 && e.rect[3] > 0.0
            })
            .map(|e| e.rect)
            .collect();
        let first = children.first().expect("card heading");
        let last = children.last().expect("card control");
        assert!(
            (first[0] - card[0] - 16.0).abs() <= 0.6 && (first[1] - card[1] - 14.0).abs() <= 0.6,
            "settings card top/left padding at {width}: first {first:?} card {card:?}"
        );
        assert!(
            (card[1] + card[3] - (last[1] + last[3]) - 16.0).abs() <= 0.6,
            "settings card bottom padding at {width}: last {last:?} card {card:?}"
        );
        for pair in children.windows(2) {
            let got = pair[1][1] - (pair[0][1] + pair[0][3]);
            assert!(
                (got - 12.0).abs() <= 0.6,
                "settings card inner gap at {width}: {got}"
            );
        }
    }
}
