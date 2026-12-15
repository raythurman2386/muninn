//! #480: the open vault stays visible in the chrome on every working page,
//! and tapping it opens Settings › Vaults.
//!
//! Desktop puts a one-line "Vault: <name>" control in the topbar subtitle;
//! compact phone layouts get a full-width 48 pt strip directly below the
//! topbar. This suite pins the resolver precedence, the navigation action,
//! persistence across all five modes, immediate updates after a vault change,
//! phone geometry at 320/360 with 200% text, and the desktop 840/1180 topbar.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use muninn_core::testing::TempVault;
use muninn_i18n::{Key as TextKey, Lang, MsgKey, active_vault_label, phrase, set_lang, t, t_in};
use muninn_ui::{
    AppPrivateVaults, Density, LanguageChoice, Mode, SAF_GRANT_READ, SAF_GRANT_WRITE, SafVault,
    Settings, SettingsTab, State, ThemeMode, on_key, poll, view,
};
use rune::{ElementInfo, Env, Runtime};

const SMOKE: &str = include_str!("../../muninn-core/tests/fixtures/board/smoke.excalidraw");
const BOARD: &str = "\
---
kanban-plugin: board
---

## To do

- [ ] Ship

## Done

- [x] Finished
";
const LONG_VAULT: &str =
    "A very long vault name that must truncate safely on a narrow phone and in the topbar";

static NEXT: AtomicUsize = AtomicUsize::new(0);

fn unique_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "muninn-active-vault-{tag}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("temp dir");
    muninn_core::testing::remove_on_thread_exit(&dir);
    dir
}

fn with_lang<T>(lang: Lang, f: impl FnOnce() -> T) -> T {
    let before = Lang::current();
    set_lang(lang);
    let out = f();
    set_lang(before);
    out
}

fn state_at(root: PathBuf, settings: Settings, tag: &str) -> State {
    State::with_settings(
        root,
        unique_dir(&format!("{tag}-state")),
        unique_dir(&format!("{tag}-config")),
        settings,
    )
}

fn runtime(state: State, size: (f32, f32)) -> Runtime<State> {
    let mut rt = Runtime::new(state, view, size, Env::new(true, 1.0));
    rt.poll = Some(poll);
    rt.on_key = Some(on_key);
    rt.frame(0.0);
    frames(&mut rt, 4);
    rt
}

fn frames(rt: &mut Runtime<State>, n: usize) {
    for _ in 0..n {
        rt.frame(1.0 / 60.0);
    }
}

fn click(rt: &mut Runtime<State>, key: &str) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing {key}"));
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    frames(rt, 6);
}

fn element<'a>(elements: &'a [ElementInfo], key: &str) -> &'a ElementInfo {
    elements
        .iter()
        .find(|element| !element.exiting && element.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("missing element {key}"))
}

fn active_vault(rt: &Runtime<State>) -> ElementInfo {
    element(&rt.elements(), "active-vault").clone()
}

fn active_vault_text(rt: &Runtime<State>) -> String {
    element(&rt.elements(), "active-vault-name")
        .text
        .clone()
        .expect("active-vault draws its label")
}

fn right(rect: [f32; 4]) -> f32 {
    rect[0] + rect[2]
}

fn bottom(rect: [f32; 4]) -> f32 {
    rect[1] + rect[3]
}

fn long_vault_state(tag: &str, lang: Lang) -> (PathBuf, State) {
    let base = unique_dir(tag);
    let root = base.join(LONG_VAULT);
    fs::create_dir_all(&root).expect("long vault folder");
    fs::write(root.join("Alpha.md"), "# Alpha\n").expect("note");
    let settings = Settings {
        theme: ThemeMode::Dark,
        ui_language: LanguageChoice::Language(lang),
        density: Density::Comfortable,
        ..Settings::default()
    };
    let state = state_at(root.clone(), settings, tag);
    (base, state)
}

// ---- Resolver --------------------------------------------------------------

#[test]
fn resolver_reads_desktop_and_app_private_names() {
    // Desktop: the basename of the open folder.
    let vault = TempVault::new(&[("Alpha.md", "# Alpha\n")]);
    let state = state_at(vault.path().to_path_buf(), Settings::default(), "desktop");
    let basename = vault
        .path()
        .file_name()
        .and_then(|name| name.to_str())
        .expect("temp vault basename")
        .to_owned();
    assert_eq!(state.active_vault_name(), basename);

    // App-private default: the localized default label, never the folder name.
    let base = unique_dir("private-default");
    let files = base.join("files");
    let default = files.join("Muninn");
    let parent = files.join("vaults");
    let ideas = parent.join("Ideas");
    for dir in [&default, &parent, &ideas] {
        fs::create_dir_all(dir).expect("vault folder");
        fs::write(dir.join("Note.md"), "# Note\n").expect("note");
    }
    let mut state = state_at(default.clone(), Settings::default(), "private-default");
    state.install_app_private_vaults(AppPrivateVaults::new(default.clone(), parent.clone()));
    for lang in Lang::SHIPPED {
        assert_eq!(
            with_lang(*lang, || state.active_vault_name()),
            t_in(*lang, TextKey::SettingsVaultsPrivateDefault),
            "{} default app-private vault label",
            lang.tag()
        );
    }
    assert_ne!(
        with_lang(Lang::EnUs, || state.active_vault_name()),
        "Muninn",
        "the default vault uses its catalogued label, not its folder name"
    );

    // Named app-private vaults: the folder name below the layout parent.
    assert!(state.switch_app_private_vault(&ideas));
    assert_eq!(state.active_vault_name(), "Ideas");

    // Root and non-UTF-8 paths fall back to the lossy full path.
    let mut state = state_at(vault.path().to_path_buf(), Settings::default(), "fallbacks");
    state.vault.root = PathBuf::from("/");
    assert_eq!(state.active_vault_name(), "/");
    #[cfg(unix)]
    {
        use std::ffi::OsString;
        use std::os::unix::ffi::OsStringExt;

        let odd = PathBuf::from(OsString::from_vec(b"vault-\xff-name".to_vec()));
        state.vault.root = odd.clone();
        assert_eq!(state.active_vault_name(), odd.to_string_lossy());
    }
}

#[test]
fn resolver_prefers_saf_and_falls_back_when_its_label_is_missing() {
    let live_uri = "content://com.android.externalstorage.documents/tree/primary%3AMuninn";
    let empty_uri = "content://com.android.externalstorage.documents/tree/primary%3AEmpty";
    let vault = TempVault::new(&[("Alpha.md", "# Alpha\n")]);
    let base = unique_dir("saf-resolve");
    let default = base.join("files/Muninn");
    let parent = base.join("files/vaults");
    for dir in [&default, &parent] {
        fs::create_dir_all(dir).expect("vault folder");
        fs::write(dir.join("Note.md"), "# Note\n").expect("note");
    }
    let settings = Settings {
        last_vault: Some(default.clone()),
        saf_vaults: vec![
            SafVault {
                uri: live_uri.to_owned(),
                label: "  Muninn folder  ".to_owned(),
                provider: "com.android.externalstorage.documents".to_owned(),
                grant: SAF_GRANT_READ | SAF_GRANT_WRITE,
                last_opened: Some(2),
            },
            SafVault {
                uri: empty_uri.to_owned(),
                label: "   ".to_owned(),
                provider: "com.android.externalstorage.documents".to_owned(),
                grant: SAF_GRANT_READ | SAF_GRANT_WRITE,
                last_opened: Some(1),
            },
        ],
        ..Settings::default()
    };
    let mut state = state_at(default.clone(), settings, "saf-resolve");
    state.install_app_private_vaults(AppPrivateVaults::new(default, parent));
    state.saf_open = Some(live_uri.to_owned());

    // SAF wins over the app-private layout and trims its descriptor label.
    assert_eq!(state.active_vault_name(), "Muninn folder");

    // An empty descriptor label uses the catalogued untitled fallback.
    state.saf_open = Some(empty_uri.to_owned());
    for lang in Lang::SHIPPED {
        assert_eq!(
            with_lang(*lang, || state.active_vault_name()),
            t_in(*lang, TextKey::SettingsVaultsSafUntitled),
            "{} SAF empty-label fallback",
            lang.tag()
        );
    }

    // A SAF URI with no matching descriptor has the same honest fallback.
    state.saf_open =
        Some("content://com.android.externalstorage.documents/tree/primary%3AMissing".to_owned());
    assert_eq!(
        state.active_vault_name(),
        t_in(Lang::EnUs, TextKey::SettingsVaultsSafUntitled)
    );

    // Clearing the SAF marker returns to the desktop folder name.
    state.saf_open = None;
    state.vault.root = vault.path().to_path_buf();
    let basename = vault
        .path()
        .file_name()
        .and_then(|name| name.to_str())
        .expect("temp vault basename")
        .to_owned();
    assert_eq!(state.active_vault_name(), basename);
}

// ---- Navigation ------------------------------------------------------------

#[test]
fn tapping_active_vault_opens_settings_vaults_on_desktop_and_phone() {
    for size in [(1180.0, 780.0), (360.0, 780.0)] {
        let vault = TempVault::new(&[("Alpha.md", "# Alpha\n")]);
        let settings = Settings {
            ui_language: LanguageChoice::Language(Lang::EnUs),
            ..Settings::default()
        };
        let state = state_at(vault.path().to_path_buf(), settings, "tap");
        let mut rt = runtime(state, size);
        assert!(!rt.state.settings_open);
        click(&mut rt, "active-vault");
        assert!(rt.state.settings_open, "Settings opens at {size:?}");
        assert_eq!(rt.state.settings_tab, SettingsTab::Vaults);
        assert!(rt.find("settings-panel").is_some());
        assert!(
            rt.find("settings-tab-vaults").is_some(),
            "the Vaults tab body is mounted at {size:?}"
        );
    }
}

#[test]
fn open_settings_vaults_forces_vaults_and_closes_phone_surfaces() {
    let vault = TempVault::new(&[("Alpha.md", "# Alpha\n")]);
    let settings = Settings {
        ui_language: LanguageChoice::Language(Lang::EnUs),
        ..Settings::default()
    };
    let state = state_at(vault.path().to_path_buf(), settings, "force");
    let mut rt = runtime(state, (360.0, 780.0));

    // If Settings is already open on another tab, the action switches tabs.
    rt.update(|s, _| {
        s.open_settings();
        s.set_settings_tab(SettingsTab::Sync);
    });
    frames(&mut rt, 4);
    rt.update(|s, _| s.open_settings_vaults());
    frames(&mut rt, 6);
    assert!(rt.state.settings_open);
    assert_eq!(rt.state.settings_tab, SettingsTab::Vaults);
    assert!(rt.find("settings-tab-vaults").is_some());

    // The phone drawer is dismissed when the action opens Settings.
    rt.update(|s, _| {
        s.close_settings();
        s.toggle_phone_drawer();
    });
    frames(&mut rt, 4);
    assert!(rt.state.phone_drawer);
    rt.update(|s, _| s.open_settings_vaults());
    frames(&mut rt, 6);
    assert!(!rt.state.phone_drawer, "the drawer closes");
    assert!(rt.state.settings_open);
    assert_eq!(rt.state.settings_tab, SettingsTab::Vaults);

    // The Vault index page is closed as well.
    rt.update(|s, _| {
        s.close_settings();
        s.open_vault_index();
    });
    frames(&mut rt, 4);
    assert!(rt.state.vault_index_open);
    rt.update(|s, _| s.open_settings_vaults());
    frames(&mut rt, 6);
    assert!(!rt.state.vault_index_open, "the vault index closes");
    assert!(rt.state.settings_open);
    assert_eq!(rt.state.settings_tab, SettingsTab::Vaults);
    assert!(rt.find("settings-tab-vaults").is_some());
}

// ---- Visibility and persistence -------------------------------------------

#[test]
fn active_vault_is_visible_in_all_five_modes_on_desktop_and_phone() {
    for size in [(1180.0, 780.0), (360.0, 780.0)] {
        let vault = TempVault::new(&[
            ("Alpha.md", "# Alpha\n\nSee [[Beta]].\n"),
            ("Beta.md", "# Beta\n"),
            ("Board.md", BOARD),
            ("Draw.excalidraw", SMOKE),
        ]);
        let settings = Settings {
            ui_language: LanguageChoice::Language(Lang::EnUs),
            ..Settings::default()
        };
        let state = state_at(vault.path().to_path_buf(), settings, "modes");
        let mut rt = runtime(state, size);
        let basename = vault
            .path()
            .file_name()
            .and_then(|name| name.to_str())
            .expect("temp vault basename")
            .to_owned();
        let expected = with_lang(Lang::EnUs, || active_vault_label(&basename));
        let board_note = rt.state.vault.resolve("Board").expect("Board note");
        let board_path = rt.state.vault.root.join("Draw.excalidraw");

        for mode in [
            Mode::Editor,
            Mode::Preview,
            Mode::Graph,
            Mode::Board,
            Mode::Kanban,
        ] {
            let board_path = board_path.clone();
            rt.update(move |s, _| {
                match mode {
                    Mode::Kanban => s.open_kanban(board_note),
                    Mode::Board => s.open_board_at(board_path),
                    _ => s.set_mode(mode),
                }
                // Keep the Board page (and every other page here) on the
                // collapsed-sidebar layout the topbar still has to belong to.
                if s.sidebar_shown() {
                    s.toggle_sidebar();
                }
            });
            frames(&mut rt, 8);
            let button = active_vault(&rt);
            assert_eq!(button.role, "button", "{mode:?} at {size:?}");
            assert!(button.focusable, "{mode:?} at {size:?}");
            assert_eq!(
                button.label.as_deref(),
                Some(expected.as_str()),
                "{mode:?} at {size:?}"
            );
            assert_eq!(active_vault_text(&rt), expected, "{mode:?} at {size:?}");
            if size.0 < 600.0 {
                assert!(
                    button.rect[3] >= 47.5,
                    "phone strip target at {mode:?} {size:?}: {:?}",
                    button.rect
                );
                assert!(
                    button.rect[0] >= -1.0 && right(button.rect) <= size.0 + 1.0,
                    "phone strip leaves the viewport at {mode:?} {size:?}: {:?}",
                    button.rect
                );
            } else {
                assert!(rt.find("phone-nav").is_none());
            }
        }
    }
}

#[test]
fn active_vault_updates_immediately_after_desktop_saf_and_app_private_switches() {
    // Desktop folder switch.
    let first = TempVault::new(&[("Alpha.md", "# Alpha\n")]);
    let second = TempVault::new(&[("Beta.md", "# Beta\n")]);
    let settings = Settings {
        ui_language: LanguageChoice::Language(Lang::EnUs),
        ..Settings::default()
    };
    let state = state_at(
        first.path().to_path_buf(),
        settings.clone(),
        "desktop-switch",
    );
    let mut rt = runtime(state, (1180.0, 780.0));
    let first_name = first
        .path()
        .file_name()
        .and_then(|name| name.to_str())
        .expect("first basename")
        .to_owned();
    let second_name = second
        .path()
        .file_name()
        .and_then(|name| name.to_str())
        .expect("second basename")
        .to_owned();
    assert_eq!(
        active_vault_text(&rt),
        with_lang(Lang::EnUs, || active_vault_label(&first_name))
    );
    let second_root = second.path().to_path_buf();
    rt.update(move |s, _| assert!(s.switch_vault(second_root)));
    frames(&mut rt, 8);
    assert_eq!(
        active_vault_text(&rt),
        with_lang(Lang::EnUs, || active_vault_label(&second_name)),
        "a desktop switch repaints the active vault"
    );

    // SAF marker appears and clears without re-entering the window.
    let live_uri = "content://com.android.externalstorage.documents/tree/primary%3AMuninn";
    let saf_settings = Settings {
        ui_language: LanguageChoice::Language(Lang::EnUs),
        saf_vaults: vec![SafVault {
            uri: live_uri.to_owned(),
            label: "Folder notes".to_owned(),
            provider: "com.android.externalstorage.documents".to_owned(),
            grant: SAF_GRANT_READ | SAF_GRANT_WRITE,
            last_opened: Some(1),
        }],
        ..Settings::default()
    };
    let state = state_at(first.path().to_path_buf(), saf_settings, "saf-switch");
    let mut rt = runtime(state, (1180.0, 780.0));
    let uri = live_uri.to_owned();
    rt.update(move |s, _| s.saf_open = Some(uri));
    frames(&mut rt, 8);
    assert_eq!(
        active_vault_text(&rt),
        with_lang(Lang::EnUs, || active_vault_label("Folder notes"))
    );
    rt.update(|s, _| s.saf_open = None);
    frames(&mut rt, 8);
    assert_eq!(
        active_vault_text(&rt),
        with_lang(Lang::EnUs, || active_vault_label(&first_name)),
        "clearing the SAF marker returns to the desktop name"
    );

    // App-private switch from the default vault to a named one and back.
    let base = unique_dir("private-switch");
    let files = base.join("files");
    let default = files.join("Muninn");
    let parent = files.join("vaults");
    let ideas = parent.join("Ideas");
    for dir in [&default, &parent, &ideas] {
        fs::create_dir_all(dir).expect("vault folder");
        fs::write(dir.join("Note.md"), "# Note\n").expect("note");
    }
    let mut state = state_at(default.clone(), settings, "private-switch");
    state.install_app_private_vaults(AppPrivateVaults::new(default.clone(), parent));
    let mut rt = runtime(state, (360.0, 780.0));
    assert_eq!(
        active_vault_text(&rt),
        with_lang(Lang::EnUs, || active_vault_label(t(
            TextKey::SettingsVaultsPrivateDefault
        )))
    );
    let ideas_path = ideas.clone();
    rt.update(move |s, _| assert!(s.switch_app_private_vault(&ideas_path)));
    frames(&mut rt, 8);
    assert_eq!(
        active_vault_text(&rt),
        with_lang(Lang::EnUs, || active_vault_label("Ideas")),
        "a named app-private switch repaints the strip"
    );
    let default_path = default.clone();
    rt.update(move |s, _| assert!(s.switch_app_private_vault(&default_path)));
    frames(&mut rt, 8);
    assert_eq!(
        active_vault_text(&rt),
        with_lang(Lang::EnUs, || active_vault_label(t(
            TextKey::SettingsVaultsPrivateDefault
        ))),
        "switching back to the default repaints its localized label"
    );
}

// ---- Geometry and accessibility -------------------------------------------

#[test]
fn phone_strip_fits_320_and_360_with_long_pseudo_name_at_200_percent_text() {
    let expected = with_lang(Lang::Pseudo, || {
        phrase(Lang::Pseudo, MsgKey::ActiveVaultLabel, &[LONG_VAULT])
    });
    for size in [(320.0, 700.0), (360.0, 780.0)] {
        let (_base, state) = long_vault_state("phone-long", Lang::Pseudo);
        let mut rt = runtime(state, size);
        let base_rect = active_vault(&rt).rect;
        assert!(
            base_rect[3] >= 47.5,
            "strip target at {size:?}: {base_rect:?}"
        );
        assert!(
            base_rect[0] >= -1.0 && right(base_rect) <= size.0 + 1.0,
            "strip leaves the viewport at {size:?}: {base_rect:?}"
        );
        let topbar = element(&rt.elements(), "topbar").rect;
        assert!(
            base_rect[1] >= bottom(topbar) - 0.5,
            "strip sits below the topbar at {size:?}: topbar {topbar:?} strip {base_rect:?}"
        );
        for key in ["phone-notes", "phone-palette", "phone-settings"] {
            let action = element(&rt.elements(), key).rect;
            assert!(
                bottom(action) <= base_rect[1] + 0.5,
                "{key} overlaps the strip at {size:?}: action {action:?} strip {base_rect:?}"
            );
        }
        let name = element(&rt.elements(), "active-vault-name").clone();
        assert!(name.truncate, "the vault name truncates at {size:?}");
        assert_eq!(name.text.as_deref(), Some(expected.as_str()));
        let button = active_vault(&rt);
        assert_eq!(button.role, "button");
        assert!(button.focusable, "the strip is a Tab stop at {size:?}");
        assert_eq!(button.label.as_deref(), Some(expected.as_str()));
        assert_eq!(button.help.as_deref(), Some(expected.as_str()));

        // 200% text grows the strip instead of clipping or overlapping.
        rt.set_system_text_scale(2.0);
        frames(&mut rt, 10);
        let grown = active_vault(&rt).rect;
        assert!(
            grown[3] >= base_rect[3] - 0.5,
            "200% text shrank the strip at {size:?}: base {base_rect:?} grown {grown:?}"
        );
        assert!(
            grown[3] > base_rect[3] + 1.0,
            "200% text did not grow the strip at {size:?}: base {base_rect:?} grown {grown:?}"
        );
        assert!(
            grown[0] >= -1.0 && right(grown) <= size.0 + 1.0 && bottom(grown) <= size.1 + 1.0,
            "200% strip leaves the viewport at {size:?}: {grown:?}"
        );
        let topbar = element(&rt.elements(), "topbar").rect;
        assert!(
            grown[1] >= bottom(topbar) - 0.5,
            "200% strip sits below the topbar at {size:?}: topbar {topbar:?} strip {grown:?}"
        );
        let name = element(&rt.elements(), "active-vault-name").clone();
        assert!(name.truncate);
        assert!(
            name.rect[0] >= grown[0] - 0.5 && right(name.rect) <= right(grown) + 0.5,
            "long name leaves the strip at {size:?}: name {:?} strip {grown:?}",
            name.rect
        );
        assert!(
            bottom(name.rect) <= bottom(grown) + 0.5,
            "200% name is clipped by the strip at {size:?}: name {:?} strip {grown:?}",
            name.rect
        );
        for key in ["phone-notes", "phone-palette", "phone-settings"] {
            let action = element(&rt.elements(), key).rect;
            assert!(
                bottom(action) <= grown[1] + 0.5,
                "{key} overlaps the 200% strip at {size:?}: {action:?} {grown:?}"
            );
        }
        let nav = element(&rt.elements(), "phone-nav").rect;
        assert!(
            bottom(grown) <= nav[1] + 0.5,
            "strip overlaps the bottom bar at {size:?}: strip {grown:?} nav {nav:?}"
        );
    }
}

#[test]
fn desktop_topbar_fits_active_vault_mode_switch_and_open_as_kanban() {
    let base = unique_dir("desktop-topbar");
    let root = base.join(LONG_VAULT);
    fs::create_dir_all(&root).expect("long vault folder");
    fs::write(root.join("Board.md"), BOARD).expect("kanban note");
    let settings = Settings {
        theme: ThemeMode::Dark,
        ui_language: LanguageChoice::Language(Lang::EnUs),
        ..Settings::default()
    };
    let expected = with_lang(Lang::EnUs, || active_vault_label(LONG_VAULT));
    for width in [840.0, 1180.0] {
        let state = state_at(root.clone(), settings.clone(), "desktop-topbar");
        let mut rt = runtime(state, (width, 780.0));
        let board = rt.state.vault.resolve("Board").expect("kanban note");
        rt.update(move |s, _| s.load_note(board, false));
        frames(&mut rt, 8);
        for scale in [1.0, 2.0] {
            if scale > 1.0 {
                rt.set_system_text_scale(scale);
                frames(&mut rt, 12);
            }
            let elements = rt.elements();
            let topbar = element(&elements, "topbar").rect;
            let active = element(&elements, "active-vault");
            let switch = element(&elements, "mode-switch").rect;
            let open_kanban = element(&elements, "open-as-kanban").rect;
            let name = element(&elements, "active-vault-name");
            assert_eq!(active.role, "button", "width {width} scale {scale}");
            assert!(active.focusable, "width {width} scale {scale}");
            assert_eq!(
                active.label.as_deref(),
                Some(expected.as_str()),
                "full accessible name at width {width} scale {scale}"
            );
            assert_eq!(active.help.as_deref(), Some(expected.as_str()));
            assert_eq!(name.text.as_deref(), Some(expected.as_str()));
            assert!(name.truncate, "desktop subtitle truncates");
            for (label, rect) in [
                ("topbar", topbar),
                ("active-vault", active.rect),
                ("name", name.rect),
                ("mode-switch", switch),
                ("open-as-kanban", open_kanban),
            ] {
                assert!(
                    rect[0] >= -1.0 && right(rect) <= width + 1.0,
                    "{label} leaves {width}px at scale {scale}: {rect:?}"
                );
            }
            assert!(
                right(active.rect) <= open_kanban[0] + 1.0 && right(open_kanban) <= switch[0] + 1.0,
                "topbar controls overlap at width {width} scale {scale}: \
                 active {:?} open {:?} switch {:?}",
                active.rect,
                open_kanban,
                switch
            );
            assert!(
                right(name.rect) <= right(active.rect) + 0.5,
                "vault name overflows its pressable at width {width} scale {scale}: \
                 name {:?} active {:?}",
                name.rect,
                active.rect
            );
        }
    }
}
