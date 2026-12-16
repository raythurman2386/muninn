//! Issue #482: touch tablets (>=600 dp) keep the desktop shell but take touch
//! chrome. A touch-only tablet needs a visible command-palette entry, 48 dp
//! palette rows, and 48 dp topbar, Board, Graph, Kanban and Settings controls.
//! Non-touch desktops at the same sizes and the compact phone shell stay as
//! they were.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use muninn_core::testing::TempVault;
use muninn_ui::{
    Mode, PaletteAction, PaletteItem, Settings, SettingsTab, State, on_key, poll, view,
};
use rune::{Env, Key, KeyEvent, Mods, Runtime};

const TABLETS: [(f32, f32); 2] = [(800.0, 1280.0), (1280.0, 800.0)];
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

static NEXT: AtomicUsize = AtomicUsize::new(0);

fn unique_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "muninn-tablet-touch-{tag}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp dir");
    muninn_core::testing::remove_on_thread_exit(&dir);
    dir
}

fn runtime(size: (f32, f32), touch: bool, tag: &str) -> (TempVault, Runtime<State>) {
    runtime_with_settings(size, touch, tag, Settings::default())
}

fn runtime_with_settings(
    size: (f32, f32),
    touch: bool,
    tag: &str,
    settings: Settings,
) -> (TempVault, Runtime<State>) {
    let vault = TempVault::new(&[
        ("Alpha.md", "# Alpha\n\nSee [[Beta]].\n"),
        ("Beta.md", "# Beta\n\nBack to [[Alpha]].\n"),
        ("Board.md", BOARD),
        ("Sketch.excalidraw", SMOKE),
    ]);
    let state = State::with_settings(
        vault.path().to_path_buf(),
        unique_dir(&format!("{tag}-state")),
        unique_dir(&format!("{tag}-config")),
        settings,
    );
    let mut rt = Runtime::new(state, view, size, Env::new(true, 1.0));
    if touch {
        rt.set_touch_controls(true);
    }
    rt.poll = Some(poll);
    rt.on_key = Some(on_key);
    rt.frame(0.0);
    frames(&mut rt, 4);
    (vault, rt)
}

fn frames(rt: &mut Runtime<State>, n: usize) {
    for _ in 0..n {
        rt.frame(1.0 / 60.0);
    }
}

fn click(rt: &mut Runtime<State>, key: &str) {
    let touch = rt.state.touch.get();
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing {key}"));
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    if touch {
        // Synthetic headless pointer events use the mouse posture; keep the
        // tablet's touch posture like Android does across a tap.
        rt.set_touch_controls(true);
    }
    frames(rt, 4);
}

fn keep_touch(rt: &mut Runtime<State>) {
    if rt.state.touch.get() {
        rt.set_touch_controls(true);
    }
}

fn type_text(rt: &mut Runtime<State>, text: &str) {
    for ch in text.chars() {
        rt.key(KeyEvent {
            key: Key::Text(ch.to_string()),
            mods: Mods::default(),
        });
        rt.frame(1.0 / 60.0);
    }
    keep_touch(rt);
    frames(rt, 2);
}

fn enter(rt: &mut Runtime<State>) {
    rt.key(KeyEvent {
        key: Key::Enter,
        mods: Mods::default(),
    });
    keep_touch(rt);
    frames(rt, 4);
}

/// Find by leaf key or by key path (`settings-tabs/segment0`), matching the
/// Rune runtime's own lookup rules.
fn element_rect(rt: &Runtime<State>, key: &str) -> [f32; 4] {
    let suffix = format!("/{key}");
    rt.elements()
        .into_iter()
        .find(|element| {
            !element.exiting
                && (element.key.as_deref() == Some(key)
                    || element.path == key
                    || element.path.ends_with(&suffix))
        })
        .unwrap_or_else(|| panic!("missing {key}"))
        .rect
}

fn assert_touch(rt: &Runtime<State>, key: &str) {
    let rect = element_rect(rt, key);
    assert!(
        rect[2] >= 47.5 && rect[3] >= 47.5,
        "{key} must be at least 48 dp on a touch tablet: {rect:?}"
    );
}

fn assert_size(rt: &Runtime<State>, key: &str, width: Option<f32>, height: f32) {
    let rect = element_rect(rt, key);
    assert!(
        (rect[3] - height).abs() <= 1.0,
        "{key} changed height on desktop: {rect:?}, want {height}"
    );
    if let Some(width) = width {
        assert!(
            (rect[2] - width).abs() <= 1.0,
            "{key} changed width on desktop: {rect:?}, want {width}"
        );
    }
}

fn open_kanban(rt: &mut Runtime<State>) {
    rt.update(|s, _| {
        let id = s.vault.resolve("Board").expect("Board");
        s.open_kanban(id);
    });
    frames(rt, 10);
}

fn open_board(rt: &mut Runtime<State>, vault: &TempVault) {
    let path = vault.path().join("Sketch.excalidraw");
    rt.update(move |s, _| s.open_board_at(path));
    frames(rt, 8);
}

/// Every visible palette entry is a 48 dp target on a touch tablet.
fn palette_rows(rt: &Runtime<State>) -> Vec<[f32; 4]> {
    rt.elements()
        .into_iter()
        .filter(|element| {
            !element.exiting
                && element
                    .key
                    .as_deref()
                    .is_some_and(|key| key.starts_with("palette-item-"))
        })
        .map(|element| element.rect)
        .collect()
}

#[test]
fn touch_tablet_palette_entry_is_visible_and_rows_are_touch_sized() {
    for size in TABLETS {
        let (_vault, mut rt) = runtime(size, true, "palette");
        assert!(!rt.state.compact(), "{size:?} keeps the tablet shell");
        assert!(
            rt.state.touch.get(),
            "touch posture is recorded at {size:?}"
        );
        assert!(
            rt.find("sidebar").is_some(),
            "a tablet keeps its permanent sidebar at {size:?}"
        );
        assert!(
            rt.find("phone-nav").is_none(),
            "a tablet is not the phone bottom-bar shell at {size:?}"
        );

        assert_touch(&rt, "phone-palette");
        click(&mut rt, "phone-palette");
        assert!(
            rt.state.palette_open(),
            "the visible entry opens the palette"
        );
        let rows = palette_rows(&rt);
        assert!(!rows.is_empty(), "the palette draws rows at {size:?}");
        for rect in rows {
            assert!(
                rect[3] >= 47.5,
                "a palette row is below 48 dp at {size:?}: {rect:?}"
            );
        }
        let items = rt.state.palette_items();
        for action in [
            PaletteAction::InsertDate,
            PaletteAction::InsertTime,
            PaletteAction::OpenVaultIndex,
        ] {
            assert!(
                items.contains(&PaletteItem::Action(action)),
                "{action:?} is reachable in the tablet palette at {size:?}"
            );
        }
    }
}

#[test]
fn touch_tablet_palette_runs_insert_date_time_and_opens_vault_index() {
    for size in TABLETS {
        let (_vault, mut rt) = runtime(size, true, "actions");
        let before = rt.state.editor.text.clone();
        click(&mut rt, "phone-palette");
        type_text(&mut rt, "insert date");
        enter(&mut rt);
        assert!(!rt.state.palette_open(), "Insert date closes the palette");
        assert_ne!(
            rt.state.editor.text, before,
            "Insert date inserts into the note at {size:?}"
        );

        let after_date = rt.state.editor.text.clone();
        click(&mut rt, "phone-palette");
        type_text(&mut rt, "insert time");
        enter(&mut rt);
        assert!(!rt.state.palette_open(), "Insert time closes the palette");
        assert_ne!(
            rt.state.editor.text, after_date,
            "Insert time inserts into the note at {size:?}"
        );

        click(&mut rt, "phone-palette");
        type_text(&mut rt, "vault index");
        enter(&mut rt);
        assert!(rt.state.vault_index_open, "Vault index opens at {size:?}");
        assert!(rt.find("vault-index-panel").is_some());
        let row = rt
            .elements()
            .into_iter()
            .find(|element| {
                !element.exiting
                    && element
                        .key
                        .as_deref()
                        .is_some_and(|key| key.starts_with("vault-index-note-"))
            })
            .expect("a vault-index row");
        assert!(
            row.rect[3] >= 47.5,
            "a vault-index row is a touch target at {size:?}: {:?}",
            row.rect
        );
        assert_touch(&rt, "vault-index-close");
        assert_touch(&rt, "vault-index-refresh");
    }
}

#[test]
fn touch_tablet_topbar_controls_are_touch_sized() {
    for size in TABLETS {
        let (_vault, rt) = runtime(size, true, "topbar");
        for key in [
            "sidebar-toggle",
            "focus-toggle",
            "history-back",
            "history-forward",
            "phone-palette",
            "mode-editor",
            "mode-preview",
            "mode-graph",
            "mode-board",
            "mode-kanban",
            "mode-switch",
            "active-vault",
        ] {
            assert_touch(&rt, key);
        }
        let topbar = element_rect(&rt, "topbar");
        for key in [
            "sidebar-toggle",
            "history-back",
            "history-forward",
            "phone-palette",
            "mode-switch",
        ] {
            let rect = element_rect(&rt, key);
            assert!(
                rect[0] >= topbar[0] - 1.0
                    && rect[0] + rect[2] <= topbar[0] + topbar[2] + 1.0
                    && rect[1] >= topbar[1] - 1.0
                    && rect[1] + rect[3] <= topbar[1] + topbar[3] + 1.0,
                "{key} leaves the tablet topbar at {size:?}: {rect:?} in {topbar:?}"
            );
        }
        assert!(
            topbar[0] >= -1.0 && topbar[0] + topbar[2] <= size.0 + 1.0,
            "the topbar leaves the tablet viewport at {size:?}: {topbar:?}"
        );
    }
}

#[test]
fn touch_tablet_board_tools_swatches_and_zoom_are_touch_sized() {
    for size in TABLETS {
        let (vault, mut rt) = runtime(size, true, "board");
        open_board(&mut rt, &vault);
        assert_eq!(rt.state.mode, Mode::Board);
        for key in [
            "board-tool-hand",
            "board-tool-select",
            "board-tool-link-note",
            "board-tool-rectangle",
            "board-tool-diamond",
            "board-tool-ellipse",
            "board-tool-arrow",
            "board-tool-line",
            "board-tool-freedraw",
            "board-tool-text",
            "board-palette-toggle",
            "board-zoom-out",
            "board-zoom-in",
            "board-fit",
        ] {
            assert_touch(&rt, key);
        }
        let toolbar = element_rect(&rt, "board-toolbar");
        assert!(
            toolbar[0] >= -1.0 && toolbar[0] + toolbar[2] <= size.0 + 1.0,
            "the Board toolbar leaves the viewport at {size:?}: {toolbar:?}"
        );

        rt.update(|s, _| s.toggle_board_palette());
        frames(&mut rt, 4);
        assert!(rt.find("board-palette").is_some());
        for key in [
            "board-stroke-black",
            "board-stroke-red",
            "board-stroke-purple",
            "board-fill-transparent",
            "board-fill-blue",
        ] {
            assert_touch(&rt, key);
        }
    }
}

#[test]
fn touch_tablet_graph_controls_and_chips_are_touch_sized() {
    for size in TABLETS {
        let (_vault, mut rt) = runtime(size, true, "graph");
        rt.update(|s, _| {
            s.set_mode(Mode::Graph);
        });
        frames(&mut rt, 24);
        for key in [
            "scope-global",
            "scope-local",
            "graph-search-box",
            "graph-fit",
            "graph-reset",
            "graph-isolate",
        ] {
            assert_touch(&rt, key);
        }
        rt.update(|s, _| {
            let id = s.vault.resolve("Alpha").expect("Alpha");
            s.selected = Some(id);
        });
        frames(&mut rt, 8);
        assert!(rt.find("graph-info").is_some());
        for key in ["graph-open-note", "graph-scope"] {
            assert_touch(&rt, key);
        }
    }
}

#[test]
fn touch_tablet_kanban_header_and_actions_are_touch_sized() {
    for size in TABLETS {
        let (_vault, mut rt) = runtime(size, true, "kanban");
        open_kanban(&mut rt);
        assert_eq!(rt.state.mode, Mode::Kanban);
        for key in [
            "kanban-filter-toggle",
            "kanban-archive",
            "kanban-view-switch",
            "kanban-view-board",
            "kanban-view-list",
            "kanban-view-table",
            "kanban-settings",
            "kanban-open-markdown",
            "kanban-lane-0-menu",
            "kanban-card-0-0-mark",
            "kanban-card-0-0-menu",
        ] {
            assert_touch(&rt, key);
        }
        let header = element_rect(&rt, "kanban-header");
        let width = header[0] + header[2];
        for key in [
            "kanban-filter-toggle",
            "kanban-archive",
            "kanban-view-switch",
            "kanban-settings",
            "kanban-open-markdown",
        ] {
            let rect = element_rect(&rt, key);
            assert!(
                rect[0] >= -1.0 && rect[0] + rect[2] <= width + 1.0,
                "{key} leaves the Kanban header at {size:?}: {rect:?}"
            );
        }

        click(&mut rt, "kanban-settings");
        assert!(rt.find("kanban-settings-panel").is_some());
        assert_touch(&rt, "kanban-settings-close");
    }
}

#[test]
fn touch_tablet_settings_controls_are_touch_sized() {
    for size in TABLETS {
        let settings = Settings {
            theme: muninn_ui::ThemeMode::Light,
            ..Settings::default()
        };
        let (_vault, mut rt) = runtime_with_settings(size, true, "settings", settings);
        assert_touch(&rt, "settings-open");
        assert_touch(&rt, "help-open");
        click(&mut rt, "settings-open");
        assert!(rt.state.settings_open);
        assert!(rt.find("settings-panel").is_some());
        assert_touch(&rt, "settings-close");
        assert_touch(&rt, "settings-tabs/segment0");
        click(&mut rt, "settings-tabs/segment2");
        assert_eq!(rt.state.settings_tab, SettingsTab::Appearance);
        for key in [
            "settings-language",
            "settings-theme/segment0",
            "settings-theme/segment1",
            "settings-theme/segment2",
            "settings-density/option0",
            "settings-density/option1",
            "settings-density/option2",
        ] {
            assert_touch(&rt, key);
        }
        for element in rt.elements() {
            if element
                .key
                .as_deref()
                .is_some_and(|key| key.starts_with("settings-"))
            {
                assert!(
                    element.rect[0] + element.rect[2] <= size.0 + 1.0,
                    "{:?} overflows the tablet at {size:?}: {:?}",
                    element.key,
                    element.rect
                );
            }
        }
    }
}

#[test]
fn desktop_non_touch_layout_is_unchanged_at_tablet_sizes() {
    for size in TABLETS {
        let (vault, mut rt) = runtime(size, false, "desktop");
        assert!(!rt.state.compact(), "{size:?} is desktop");
        assert!(!rt.state.touch_chrome(), "{size:?} is not touch");
        assert!(rt.find("phone-palette").is_none());
        assert!(rt.find("phone-nav").is_none());
        assert!(rt.find("sidebar").is_some());

        for (key, width, height) in [
            ("sidebar-toggle", Some(26.0), 26.0),
            ("focus-toggle", Some(26.0), 26.0),
            ("history-back", Some(26.0), 26.0),
            ("mode-switch", None, 32.0),
            ("mode-editor", None, 26.0),
        ] {
            assert_size(&rt, key, width, height);
        }

        rt.update(|s, _| s.open_palette());
        frames(&mut rt, 4);
        assert_size(&rt, "palette-item-0", None, 42.0);
        rt.update(|s, _| s.close_palette());
        frames(&mut rt, 2);

        open_board(&mut rt, &vault);
        assert_size(&rt, "board-tool-rectangle", Some(30.0), 30.0);
        assert_size(&rt, "board-palette-toggle", Some(30.0), 30.0);
        assert_size(&rt, "board-zoom-in", Some(24.0), 24.0);
        assert_size(&rt, "board-fit", Some(24.0), 24.0);
        rt.update(|s, _| s.toggle_board_palette());
        frames(&mut rt, 4);
        assert_size(&rt, "board-stroke-black", Some(24.0), 24.0);

        rt.update(|s, _| {
            s.set_mode(Mode::Graph);
        });
        frames(&mut rt, 24);
        assert_size(&rt, "scope-global", None, 24.0);
        assert_size(&rt, "graph-search-box", Some(174.0), 30.0);
        assert_size(&rt, "graph-fit", None, 30.0);
        rt.update(|s, _| {
            let id = s.vault.resolve("Alpha").expect("Alpha");
            s.selected = Some(id);
        });
        frames(&mut rt, 8);
        assert_size(&rt, "graph-open-note", None, 30.0);

        rt.update(|s, _| s.set_mode(Mode::Editor));
        frames(&mut rt, 4);
        open_kanban(&mut rt);
        assert_size(&rt, "kanban-view-switch", None, 28.0);
        assert_size(&rt, "kanban-view-board", None, 24.0);
        assert_size(&rt, "kanban-open-markdown", None, 28.0);
        assert_size(&rt, "kanban-card-0-0-mark", Some(14.0), 14.0);

        rt.update(|s, _| s.open_settings());
        frames(&mut rt, 6);
        assert_size(&rt, "settings-close", None, 28.0);
        assert_size(&rt, "settings-tabs/segment0", None, 30.0);
    }
}

#[test]
fn phone_compact_shell_stays_unchanged_with_touch_controls() {
    for touch in [false, true] {
        let (_vault, mut rt) = runtime((390.0, 780.0), touch, "phone");
        assert!(rt.state.compact());
        assert!(rt.find("phone-nav").is_some());
        assert!(rt.find("phone-notes").is_some());
        assert!(rt.find("sidebar").is_none());
        assert_touch(&rt, "phone-palette");
        assert_touch(&rt, "phone-notes");
        assert_touch(&rt, "mode-editor");

        click(&mut rt, "phone-palette");
        assert!(rt.state.palette_open());
        for rect in palette_rows(&rt) {
            assert!(
                rect[3] >= 47.5,
                "phone palette rows stay touch sized: {rect:?}"
            );
        }
        rt.update(|s, _| s.close_palette());
        frames(&mut rt, 2);

        let (vault, mut rt) = runtime((390.0, 780.0), touch, "phone-board");
        open_board(&mut rt, &vault);
        assert!(rt.find("board-tool-hand").is_some());
        assert!(
            rt.find("board-tool-rectangle").is_none(),
            "the phone Board stays view-only"
        );
    }
}
