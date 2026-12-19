//! Issue #482: touch tablets (>=600 dp) keep the desktop shell but take touch
//! chrome. A touch-only tablet needs a visible command-palette entry, 48 dp
//! palette rows, and 48 dp topbar, Board, Graph, Kanban and Settings controls.
//! Non-touch desktops at the same sizes and the compact phone shell stay as
//! they were.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use muninn_core::KanbanView;
use muninn_core::testing::TempVault;
use muninn_i18n::{Lang, active_vault_label};
use muninn_ui::{
    AppPrivateVaults, Density, LanguageChoice, Mode, PaletteAction, PaletteItem, Settings,
    SettingsTab, State, on_key, poll, view,
};
use rune::{ElementInfo, Env, Key, KeyEvent, Mods, Runtime};

const TABLETS: [(f32, f32); 4] = [
    (600.0, 960.0),
    (960.0, 600.0),
    (800.0, 1280.0),
    (1280.0, 800.0),
];
const SMOKE: &str = include_str!("../../muninn-core/tests/fixtures/board/smoke.excalidraw");
const BOARD: &str = "\
---
kanban-plugin: board
---

## To do

- [ ] Ship
    - [ ] Pack
    - [x] Label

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

/// Let Rune's layout springs settle before measuring geometry or sizes.
fn settle(rt: &mut Runtime<State>) {
    frames(rt, 30);
}

/// A plain synthetic press, exactly as headless pointer input reports it: it
/// also switches Rune's primary pointer to the mouse posture, so a test that
/// wants to observe the touch -> pointer transition sees it unmasked.
fn click(rt: &mut Runtime<State>, key: &str) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing {key}"));
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    frames(rt, 4);
}

/// A synthetic finger tap on a touch device: like Android after a real touch,
/// a tap does not leave the device in its mouse posture. This is explicit to
/// the touch suites; `click` above never restores it.
fn touch_tap(rt: &mut Runtime<State>, key: &str) {
    let touch = rt.state.touch.get();
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing {key}"));
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    if touch {
        rt.set_touch_controls(true);
    }
    frames(rt, 4);
}

fn type_text(rt: &mut Runtime<State>, text: &str) {
    for ch in text.chars() {
        rt.key(KeyEvent {
            key: Key::Text(ch.to_string()),
            mods: Mods::default(),
        });
        rt.frame(1.0 / 60.0);
    }
    frames(rt, 2);
}

fn enter(rt: &mut Runtime<State>) {
    rt.key(KeyEvent {
        key: Key::Enter,
        mods: Mods::default(),
    });
    frames(rt, 4);
}

fn press_key(rt: &mut Runtime<State>, key: Key) {
    rt.key(KeyEvent {
        key,
        mods: Mods::default(),
    });
    frames(rt, 2);
}

fn focused(rt: &Runtime<State>) -> Option<String> {
    rt.elements()
        .into_iter()
        .find(|element| element.focused && !element.exiting)
        .and_then(|element| element.key)
}

/// Tab until `key` owns the keyboard.
fn tab_to(rt: &mut Runtime<State>, key: &str) {
    for _ in 0..240 {
        if focused(rt).as_deref() == Some(key) {
            return;
        }
        press_key(rt, Key::Tab);
    }
    panic!("Tab never reached {key}; focused {:?}", focused(rt));
}

fn assert_in_window(rt: &Runtime<State>, key: &str, size: (f32, f32)) {
    let rect = element_rect(rt, key);
    assert!(
        rect[0] >= -1.0
            && rect[1] >= -1.0
            && rect[0] + rect[2] <= size.0 + 1.0
            && rect[1] + rect[3] <= size.1 + 1.0,
        "{key} leaves the {size:?} viewport: {rect:?}"
    );
}

fn assert_in_rect(rt: &Runtime<State>, key: &str, outer: [f32; 4], what: &str) {
    let rect = element_rect(rt, key);
    assert!(
        rect[0] >= outer[0] - 1.0
            && rect[1] >= outer[1] - 1.0
            && rect[0] + rect[2] <= outer[0] + outer[2] + 1.0
            && rect[1] + rect[3] <= outer[1] + outer[3] + 1.0,
        "{key} leaves {what} {outer:?}: {rect:?}"
    );
}

fn element_by_key(rt: &Runtime<State>, key: &str) -> (usize, ElementInfo, Vec<ElementInfo>) {
    let elements = rt.elements();
    let suffix = format!("/{key}");
    let index = elements
        .iter()
        .position(|element| {
            !element.exiting
                && (element.key.as_deref() == Some(key)
                    || element.path == key
                    || element.path.ends_with(&suffix))
        })
        .unwrap_or_else(|| panic!("missing {key}"));
    let children: Vec<_> = elements
        .iter()
        .filter(|element| !element.exiting && element.parent == Some(index))
        .cloned()
        .collect();
    (index, elements[index].clone(), children)
}

fn text_children(rt: &Runtime<State>, key: &str) -> Vec<ElementInfo> {
    let (index, _, _) = element_by_key(rt, key);
    let elements = rt.elements();
    let mut texts = Vec::new();
    let mut stack = vec![index];
    while let Some(parent) = stack.pop() {
        for (i, element) in elements.iter().enumerate() {
            if !element.exiting && element.parent == Some(parent) {
                if element.role == "text" && element.text.is_some() {
                    texts.push(element.clone());
                }
                stack.push(i);
            }
        }
    }
    texts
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
    settle(rt);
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
        touch_tap(&mut rt, "phone-palette");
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
        touch_tap(&mut rt, "phone-palette");
        type_text(&mut rt, "insert date");
        enter(&mut rt);
        assert!(!rt.state.palette_open(), "Insert date closes the palette");
        assert_ne!(
            rt.state.editor.text, before,
            "Insert date inserts into the note at {size:?}"
        );

        let after_date = rt.state.editor.text.clone();
        touch_tap(&mut rt, "phone-palette");
        type_text(&mut rt, "insert time");
        enter(&mut rt);
        assert!(!rt.state.palette_open(), "Insert time closes the palette");
        assert_ne!(
            rt.state.editor.text, after_date,
            "Insert time inserts into the note at {size:?}"
        );

        touch_tap(&mut rt, "phone-palette");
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
            "board-undo",
            "board-redo",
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
        let canvas = element_rect(&rt, "board-canvas");
        assert!(
            toolbar[0] >= canvas[0] - 1.0
                && toolbar[1] >= canvas[1] - 1.0
                && toolbar[0] + toolbar[2] <= canvas[0] + canvas[2] + 1.0
                && toolbar[1] + toolbar[3] <= canvas[1] + canvas[3] + 1.0,
            "the Board toolbar leaves the canvas at {size:?}: {toolbar:?} in {canvas:?}"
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
fn touch_tablet_board_selection_actions_and_text_done_are_touch_sized() {
    for size in TABLETS {
        let (vault, mut rt) = runtime(size, true, "board-actions");
        open_board(&mut rt, &vault);
        rt.update(|s, _| {
            s.set_board_selection(vec!["text-ink".to_owned()]);
        });
        frames(&mut rt, 4);
        assert!(rt.find("board-selection-actions").is_some());
        for key in [
            "board-selection-edit-text",
            "board-selection-link-note",
            "board-selection-delete",
        ] {
            assert_touch(&rt, key);
            assert_in_window(&rt, key, size);
        }
        touch_tap(&mut rt, "board-selection-edit-text");
        frames(&mut rt, 4);
        assert!(rt.find("board-text-editor").is_some());
        assert_touch(&rt, "board-text-done");
        assert_in_window(&rt, "board-text-done", size);
        rt.update(|s, _| {
            s.commit_board_text();
        });
        frames(&mut rt, 2);
        assert!(rt.find("board-text-done").is_none());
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

        touch_tap(&mut rt, "kanban-settings");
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
        touch_tap(&mut rt, "settings-open");
        assert!(rt.state.settings_open);
        assert!(rt.find("settings-panel").is_some());
        assert_touch(&rt, "settings-close");
        assert_touch(&rt, "settings-tabs/segment0");
        touch_tap(&mut rt, "settings-tabs/segment2");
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
            rt.find("board-tool-rectangle").is_some(),
            "the phone Board is touch-editable"
        );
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
            "board-undo",
            "board-redo",
            "board-zoom-out",
            "board-zoom-in",
            "board-fit",
        ] {
            assert_touch(&rt, key);
        }
        touch_tap(&mut rt, "board-palette-toggle");
        assert!(rt.find("board-palette").is_some());
        for key in [
            "board-stroke-black",
            "board-stroke-purple",
            "board-fill-transparent",
            "board-fill-blue",
        ] {
            assert_touch(&rt, key);
        }
    }
}

#[test]
fn touch_tablet_board_toolbar_and_palette_wrap_with_sidebar_at_600_and_800() {
    let tools = [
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
    ];
    let swatches = [
        "board-stroke-black",
        "board-stroke-grey",
        "board-stroke-red",
        "board-stroke-orange",
        "board-stroke-yellow",
        "board-stroke-green",
        "board-stroke-blue",
        "board-stroke-purple",
        "board-fill-transparent",
        "board-fill-grey",
        "board-fill-red",
        "board-fill-orange",
        "board-fill-yellow",
        "board-fill-green",
        "board-fill-blue",
        "board-fill-purple",
    ];
    for size in [(600.0, 960.0), (800.0, 1280.0)] {
        for density in Density::ALL {
            let settings = Settings {
                density,
                ui_language: LanguageChoice::Language(Lang::EnUs),
                ..Settings::default()
            };
            let (vault, mut rt) = runtime_with_settings(size, true, "board-wrap", settings);
            open_board(&mut rt, &vault);
            rt.update(|s, _| {
                if !s.sidebar_shown() {
                    s.toggle_sidebar();
                }
            });
            frames(&mut rt, 6);
            assert!(rt.state.sidebar_shown(), "Board sidebar open at {size:?}");
            rt.update(|s, _| s.toggle_board_palette());
            frames(&mut rt, 4);

            for scale in [1.0, 2.0] {
                if scale > 1.0 {
                    rt.set_system_text_scale(scale);
                    frames(&mut rt, 10);
                }
                let toolbar = element_rect(&rt, "board-toolbar");
                let palette = element_rect(&rt, "board-palette");
                assert!(
                    toolbar[0] >= -1.0
                        && toolbar[0] + toolbar[2] <= size.0 + 1.0
                        && toolbar[1] >= -1.0
                        && toolbar[1] + toolbar[3] <= size.1 + 1.0,
                    "board toolbar leaves {size:?} at {density:?} scale {scale}: {toolbar:?}"
                );
                assert!(
                    palette[0] >= -1.0
                        && palette[0] + palette[2] <= size.0 + 1.0
                        && palette[1] >= -1.0
                        && palette[1] + palette[3] <= size.1 + 1.0,
                    "board palette leaves {size:?} at {density:?} scale {scale}: {palette:?}"
                );
                assert!(
                    palette[1] >= toolbar[1] + toolbar[3] - 0.5,
                    "the wrapped toolbar overlaps the palette at {size:?} {density:?} scale {scale}: \
                     toolbar {toolbar:?} palette {palette:?}"
                );
                for key in tools {
                    assert_in_window(&rt, key, size);
                    assert_in_rect(&rt, key, toolbar, "the board toolbar");
                    assert_touch(&rt, key);
                }
                for key in swatches {
                    assert_in_window(&rt, key, size);
                    assert_in_rect(&rt, key, palette, "the board palette");
                    assert_touch(&rt, key);
                }
                for row in ["board-stroke-row", "board-fill-row"] {
                    let labels = text_children(&rt, row);
                    assert!(
                        !labels.is_empty(),
                        "the {row} draws its Stroke/Fill label at {size:?}"
                    );
                    for label in labels {
                        assert!(
                            !label.text_cut,
                            "the {row} label clipped at {size:?} {density:?} scale {scale}: \
                             {:?} {:?}",
                            label.text, label.rect
                        );
                        let row_rect = element_rect(&rt, row);
                        assert!(
                            label.rect[0] >= row_rect[0] - 1.0
                                && label.rect[0] + label.rect[2] <= row_rect[0] + row_rect[2] + 1.0,
                            "the {row} label leaves its row at {size:?} {density:?} scale {scale}"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn touch_tablet_graph_controls_and_info_chips_fit_at_600_and_200_percent() {
    for (size, lang) in [
        ((600.0, 960.0), Lang::EnUs),
        ((600.0, 960.0), Lang::De),
        ((800.0, 1280.0), Lang::De),
    ] {
        let settings = Settings {
            ui_language: LanguageChoice::Language(lang),
            ..Settings::default()
        };
        let (_vault, mut rt) = runtime_with_settings(size, true, "graph-fit", settings);
        rt.update(|s, _| {
            if !s.sidebar_visible() {
                s.toggle_sidebar();
            }
            s.set_mode(Mode::Graph);
        });
        frames(&mut rt, 28);
        rt.update(|s, _| {
            let id = s.vault.resolve("Alpha").expect("Alpha");
            s.selected = Some(id);
        });
        frames(&mut rt, 12);
        for scale in [1.0, 2.0] {
            if scale > 1.0 {
                rt.set_system_text_scale(scale);
                frames(&mut rt, 12);
            }
            for key in [
                "scope-global",
                "scope-local",
                "graph-search-box",
                "graph-fit",
                "graph-reset",
                "graph-isolate",
                "graph-open-note",
                "graph-scope",
            ] {
                assert_in_window(&rt, key, size);
                assert_touch(&rt, key);
            }
            let info = element_rect(&rt, "graph-info");
            assert!(
                info[0] >= -1.0
                    && info[1] >= -1.0
                    && info[0] + info[2] <= size.0 + 1.0
                    && info[1] + info[3] <= size.1 + 1.0,
                "graph info card leaves {size:?} at {lang:?} scale {scale}: {info:?}"
            );
            let open = element_rect(&rt, "graph-open-note");
            let scope = element_rect(&rt, "graph-scope");
            for key in ["graph-open-note", "graph-scope"] {
                assert_in_rect(&rt, key, info, "the graph info card");
            }
            let overlap_x = (open[0] + open[2]).min(scope[0] + scope[2]) - open[0].max(scope[0]);
            let overlap_y = (open[1] + open[3]).min(scope[1] + scope[3]) - open[1].max(scope[1]);
            assert!(
                !(overlap_x > 1.0 && overlap_y > 1.0),
                "graph info chips collide at {size:?} {lang:?} scale {scale}: {open:?} {scope:?}"
            );
        }
    }
}

#[test]
fn touch_tablet_kanban_header_fits_at_600_and_200_percent_localized() {
    for (size, lang) in [
        ((600.0, 960.0), Lang::EnUs),
        ((600.0, 960.0), Lang::De),
        ((800.0, 1280.0), Lang::Pseudo),
        ((960.0, 600.0), Lang::Pseudo),
    ] {
        let settings = Settings {
            ui_language: LanguageChoice::Language(lang),
            ..Settings::default()
        };
        let (_vault, mut rt) = runtime_with_settings(size, true, "kanban-header-fit", settings);
        open_kanban(&mut rt);
        rt.update(|s, _| {
            if !s.sidebar_shown() {
                s.toggle_sidebar();
            }
        });
        rt.set_system_text_scale(2.0);
        frames(&mut rt, 12);
        let header = element_rect(&rt, "kanban-header");
        assert!(
            header[0] >= -1.0
                && header[1] >= -1.0
                && header[0] + header[2] <= size.0 + 1.0
                && header[1] + header[3] <= size.1 + 1.0,
            "the Kanban header leaves {size:?} at {lang:?}: {header:?}"
        );
        for key in [
            "kanban-filter-toggle",
            "kanban-archive",
            "kanban-view-switch",
            "kanban-view-board",
            "kanban-view-list",
            "kanban-view-table",
            "kanban-settings",
            "kanban-open-markdown",
        ] {
            assert_in_window(&rt, key, size);
            assert_in_rect(&rt, key, header, "the Kanban header");
            assert_touch(&rt, key);
        }
    }
}

#[test]
fn touch_tablet_settings_density_picker_fits_at_200_percent_and_long_locales() {
    for (size, lang) in [
        ((600.0, 960.0), Lang::Pseudo),
        ((800.0, 1280.0), Lang::De),
        ((1280.0, 800.0), Lang::Pseudo),
    ] {
        let settings = Settings {
            ui_language: LanguageChoice::Language(lang),
            ..Settings::default()
        };
        let (_vault, mut rt) = runtime_with_settings(size, true, "density-picker-fit", settings);
        rt.update(|s, _| {
            s.open_settings();
            s.set_settings_tab(SettingsTab::Appearance);
        });
        frames(&mut rt, 10);
        for scale in [1.0, 2.0] {
            if scale > 1.0 {
                rt.set_system_text_scale(scale);
                frames(&mut rt, 12);
            }
            let panel = element_rect(&rt, "settings-panel");
            assert!(
                panel[0] >= -1.0
                    && panel[1] >= -1.0
                    && panel[0] + panel[2] <= size.0 + 1.0
                    && panel[1] + panel[3] <= size.1 + 1.0,
                "settings panel leaves {size:?} at {lang:?} scale {scale}: {panel:?}"
            );
            for i in 0..6 {
                let key = format!("settings-tabs/segment{i}");
                assert_in_window(&rt, &key, size);
                assert_touch(&rt, &key);
            }
            let mut options = Vec::new();
            for (i, density) in Density::ALL.iter().enumerate() {
                let key = format!("settings-density/option{i}");
                assert_in_window(&rt, &key, size);
                assert_touch(&rt, &key);
                let rect = element_rect(&rt, &key);
                let (_, _, children) = element_by_key(&rt, &key);
                let label = children
                    .iter()
                    .find(|child| child.role == "text" && child.text.is_some())
                    .unwrap_or_else(|| panic!("missing label for {key} at {size:?}"));
                assert_eq!(label.text.as_deref(), Some(density.label()));
                assert!(
                    !label.text_cut,
                    "{key} label clipped at {size:?} {lang:?} scale {scale}: {:?}",
                    label.text_size
                );
                assert!(
                    label.rect[0] >= rect[0] - 1.0
                        && label.rect[0] + label.rect[2] <= rect[0] + rect[2] + 1.0
                        && label.rect[1] >= rect[1] - 1.0
                        && label.rect[1] + label.rect[3] <= rect[1] + rect[3] + 1.0,
                    "{key} label leaves its option at {size:?} {lang:?} scale {scale}: \
                     label {:?} option {rect:?}",
                    label.rect
                );
                options.push(rect);
            }
            if scale > 1.0 || rt.state.compact() {
                for pair in options.windows(2) {
                    assert!(
                        pair[1][1] >= pair[0][1] + pair[0][3] - 0.5,
                        "density rows overlap at {size:?} {lang:?} scale {scale}: {options:?}"
                    );
                }
            }
        }
    }
}

/// The mobile Vaults rows and the new-vault panel scale their content spacing
/// with density while their touch target heights stay fixed.
fn app_private_vault_runtime(
    density: Density,
    tag: &str,
) -> (Runtime<State>, PathBuf, PathBuf, PathBuf) {
    let base = unique_dir(tag);
    let default = base.join("files/Muninn");
    let parent = base.join("files/vaults");
    let ideas = parent.join("Ideas");
    for dir in [&default, &parent, &ideas] {
        fs::create_dir_all(dir).expect("vault folder");
    }
    fs::write(default.join("Note.md"), "# Default\n").expect("note");
    fs::write(ideas.join("Note.md"), "# Ideas\n").expect("note");
    let settings = Settings {
        density,
        ui_language: LanguageChoice::Language(Lang::EnUs),
        ..Settings::default()
    };
    let mut state = State::with_settings(
        default.clone(),
        unique_dir(&format!("{tag}-state")),
        unique_dir(&format!("{tag}-config")),
        settings,
    );
    state.install_app_private_vaults(AppPrivateVaults::new(default.clone(), parent));
    let mut rt = Runtime::new(state, view, (800.0, 1280.0), Env::new(true, 1.0));
    rt.set_touch_controls(true);
    rt.poll = Some(poll);
    rt.on_key = Some(on_key);
    rt.frame(0.0);
    frames(&mut rt, 4);
    rt.update(|s, _| {
        s.open_settings();
        s.set_settings_tab(SettingsTab::Vaults);
    });
    frames(&mut rt, 8);
    (rt, base, default, ideas)
}

#[test]
fn density_scales_vaults_rows_and_new_vault_panel_spacing_not_targets() {
    for density in Density::ALL {
        let (rt, _base, _default, _ideas) = app_private_vault_runtime(density, "vaults-density");
        let row0 = element_rect(&rt, "settings-app-vault-0");
        let row1 = element_rect(&rt, "settings-app-vault-1");
        assert!(
            (row0[3] - 48.0).abs() <= 0.6 && (row1[3] - 48.0).abs() <= 0.6,
            "app-private rows lost their fixed 48 pt target under {density:?}: {row0:?} {row1:?}"
        );
        let (_, _, children) = element_by_key(&rt, "settings-app-vault-0");
        let label = children
            .iter()
            .find(|child| child.role == "text" && child.text.is_some())
            .expect("row label");
        assert!(
            ((label.rect[0] - row0[0]) - density.spacing(8.0)).abs() <= 0.6,
            "app-private row inset under {density:?}: {}",
            label.rect[0] - row0[0]
        );
        let row_gap = row1[1] - (row0[1] + row0[3]);
        assert!(
            (row_gap - density.spacing(2.0)).abs() <= 0.6,
            "app-private row gap under {density:?}: {row_gap}"
        );

        let name = element_rect(&rt, "app-vault-name");
        let hint = element_rect(&rt, "app-vault-name-hint");
        assert!(
            (name[3] - 48.0).abs() <= 0.6,
            "new-vault name field lost its 48 pt target under {density:?}: {name:?}"
        );
        let name_gap = hint[1] - (name[1] + name[3]);
        assert!(
            (name_gap - density.spacing(6.0)).abs() <= 0.6,
            "new-vault panel gap under {density:?}: {name_gap}"
        );
        let create = element_rect(&rt, "app-vault-create");
        assert!(
            (create[3] - 48.0).abs() <= 0.6,
            "new-vault button lost its 48 pt target under {density:?}: {create:?}"
        );
        let (_, _, create_children) = element_by_key(&rt, "app-vault-create");
        let create_text = create_children
            .iter()
            .find(|child| child.role == "text" && child.text.is_some())
            .expect("create label");
        assert!(
            ((create_text.rect[0] - create[0]) - density.spacing(8.0)).abs() <= 0.6,
            "new-vault button inset under {density:?}: {}",
            create_text.rect[0] - create[0]
        );
    }
}

#[test]
fn density_scales_settings_lane_and_graph_search_box_spacing() {
    for density in Density::ALL {
        let settings = Settings {
            density,
            ui_language: LanguageChoice::Language(Lang::EnUs),
            ..Settings::default()
        };
        let (_vault, mut rt) =
            runtime_with_settings((360.0, 780.0), false, "lane-density", settings.clone());
        rt.update(|s, _| s.open_settings());
        frames(&mut rt, 8);
        let seg0 = element_rect(&rt, "settings-tabs/segment0");
        let seg1 = element_rect(&rt, "settings-tabs/segment1");
        assert!(
            (seg0[3] - 48.0).abs() <= 0.6,
            "settings lane segment height under {density:?}: {seg0:?}"
        );
        let (_, _, children) = element_by_key(&rt, "settings-tabs/segment0");
        let label = children
            .iter()
            .find(|child| child.role == "text" && child.text.is_some())
            .expect("lane label");
        assert!(
            ((label.rect[0] - seg0[0]) - density.spacing(12.0)).abs() <= 0.6,
            "settings lane segment inset under {density:?}: {}",
            label.rect[0] - seg0[0]
        );
        let gap = seg1[0] - (seg0[0] + seg0[2]);
        assert!(
            (gap - density.spacing(8.0)).abs() <= 0.6,
            "settings lane gap under {density:?}: {gap}"
        );

        let (_vault, mut rt) =
            runtime_with_settings((1180.0, 780.0), false, "search-density", settings);
        rt.update(|s, _| s.set_mode(Mode::Graph));
        frames(&mut rt, 16);
        let box_rect = element_rect(&rt, "graph-search-box");
        let (_, _, children) = element_by_key(&rt, "graph-search-box");
        let field = children
            .iter()
            .find(|child| {
                child
                    .key
                    .as_deref()
                    .is_some_and(|key| key == "graph-search" || key.ends_with("/graph-search"))
            })
            .expect("graph search field");
        let glyph = children
            .iter()
            .find(|child| child.key.as_deref() != Some("graph-search") && child.rect[2] > 0.0)
            .expect("graph search glyph");
        assert!(
            ((glyph.rect[0] - box_rect[0]) - density.spacing(8.0)).abs() <= 0.6,
            "graph search padding under {density:?}: {}",
            glyph.rect[0] - box_rect[0]
        );
        assert!(
            ((field.rect[0] - (glyph.rect[0] + glyph.rect[2])) - density.spacing(6.0)).abs() <= 0.6,
            "graph search gap under {density:?}: {}",
            field.rect[0] - (glyph.rect[0] + glyph.rect[2])
        );
    }
}

#[test]
fn active_vault_label_is_trimmed_in_chrome_and_settings_row() {
    let base = unique_dir("trim-consistency");
    let default = base.join("files/Muninn");
    let parent = base.join("files/vaults");
    // Windows strips trailing spaces from directory names, so keep the padded
    // leading space there and use both sides on Unix to cover trim().
    let folder = if cfg!(windows) {
        "  Ideas"
    } else {
        "  Ideas  "
    };
    let padded = parent.join(folder);
    for dir in [&default, &parent, &padded] {
        fs::create_dir_all(dir).expect("vault folder");
    }
    fs::write(default.join("Note.md"), "# Default\n").expect("note");
    fs::write(padded.join("Note.md"), "# Ideas\n").expect("note");
    let settings = Settings {
        ui_language: LanguageChoice::Language(Lang::EnUs),
        ..Settings::default()
    };
    let mut state = State::with_settings(
        padded.clone(),
        unique_dir("trim-state"),
        unique_dir("trim-config"),
        settings,
    );
    state.install_app_private_vaults(AppPrivateVaults::new(default, parent));
    let mut rt = Runtime::new(state, view, (800.0, 1280.0), Env::new(true, 1.0));
    rt.set_touch_controls(true);
    rt.poll = Some(poll);
    rt.on_key = Some(on_key);
    rt.frame(0.0);
    frames(&mut rt, 4);
    let expected = active_vault_label("Ideas");
    let chrome = element_by_key(&rt, "active-vault").1;
    assert_eq!(chrome.label.as_deref(), Some(expected.as_str()));
    assert_eq!(chrome.help.as_deref(), Some(expected.as_str()));
    let name = element_by_key(&rt, "active-vault-name").1;
    assert_eq!(name.text.as_deref(), Some(expected.as_str()));

    rt.update(|s, _| {
        s.open_settings();
        s.set_settings_tab(SettingsTab::Vaults);
    });
    frames(&mut rt, 8);
    let row = element_by_key(&rt, "settings-app-vault-1").1;
    assert_eq!(row.label.as_deref(), Some("Ideas"));
    let labels = text_children(&rt, "settings-app-vault-1");
    assert!(
        labels
            .iter()
            .any(|label| label.text.as_deref() == Some("Ideas")),
        "the Settings row draws the trimmed vault name: {labels:?}"
    );
    assert!(rt.find("settings-app-vault-1-current").is_some());
}

fn recent_row_key(rt: &Runtime<State>, label: &str) -> String {
    rt.elements()
        .into_iter()
        .find(|element| {
            !element.exiting
                && element
                    .key
                    .as_deref()
                    .is_some_and(|key| key.starts_with("settings-recent-"))
                && element.label.as_deref() == Some(label)
        })
        .and_then(|element| element.key)
        .unwrap_or_else(|| panic!("no recent vault row labelled {label}"))
}

#[test]
fn active_vault_and_vault_picker_work_from_the_keyboard() {
    let (_vault, mut rt) = runtime((800.0, 1280.0), true, "active-kbd");
    // Tab indents in the editor by design; Escape releases it to the shell.
    press_key(&mut rt, Key::Escape);
    frames(&mut rt, 4);
    assert_ne!(
        focused(&rt).as_deref(),
        Some("editor"),
        "Escape leaves the editor so Tab reaches the window chrome"
    );
    tab_to(&mut rt, "active-vault");
    press_key(&mut rt, Key::Enter);
    frames(&mut rt, 8);
    assert!(
        rt.state.settings_open,
        "Enter activates the focused active-vault control"
    );
    assert_eq!(rt.state.settings_tab, SettingsTab::Vaults);

    let current = TempVault::new(&[("Alpha.md", "# Alpha\n")]);
    let other = TempVault::new(&[("Beta.md", "# Beta\n")]);
    let settings = Settings {
        ui_language: LanguageChoice::Language(Lang::EnUs),
        last_vault: Some(current.path().to_path_buf()),
        recent_vaults: vec![other.path().to_path_buf(), current.path().to_path_buf()],
        ..Settings::default()
    };
    let state = State::with_settings(
        current.path().to_path_buf(),
        unique_dir("picker-kbd-state"),
        unique_dir("picker-kbd-config"),
        settings,
    );
    let mut rt = Runtime::new(state, view, (800.0, 1280.0), Env::new(true, 1.0));
    rt.set_touch_controls(true);
    rt.poll = Some(poll);
    rt.on_key = Some(on_key);
    rt.frame(0.0);
    frames(&mut rt, 4);
    rt.update(|s, _| s.open_settings_vaults());
    frames(&mut rt, 8);
    let other_label = muninn_ui::display_path(other.path());
    let row_key = recent_row_key(&rt, &other_label);
    tab_to(&mut rt, &row_key);
    press_key(&mut rt, Key::Text(" ".to_owned()));
    frames(&mut rt, 8);
    assert!(
        !rt.state.settings_open,
        "Space activates the focused vault option"
    );
    assert_eq!(rt.state.vault.root, other.path());

    // Enter also activates a focused option: open Settings again and switch back.
    rt.update(|s, _| s.open_settings_vaults());
    frames(&mut rt, 8);
    let current_label = muninn_ui::display_path(current.path());
    let back_key = recent_row_key(&rt, &current_label);
    tab_to(&mut rt, &back_key);
    press_key(&mut rt, Key::Enter);
    frames(&mut rt, 8);
    assert!(
        !rt.state.settings_open,
        "Enter activates the focused vault option"
    );
    assert_eq!(rt.state.vault.root, current.path());
}

#[test]
fn touch_pointer_transition_rebuilds_memoized_kanban_controls() {
    let (_vault, mut rt) = runtime((800.0, 1280.0), true, "memo-touch");
    open_kanban(&mut rt);
    for (view, tab) in [
        (KanbanView::Board, "kanban-view-board"),
        (KanbanView::List, "kanban-view-list"),
        (KanbanView::Table, "kanban-view-table"),
    ] {
        rt.update(|s, _| s.set_kanban_view(view));
        settle(&mut rt);
        let mark = element_rect(&rt, "kanban-card-0-0-mark");
        assert!(
            mark[2] >= 47.5 && mark[3] >= 47.5,
            "the {view:?} memo card mark starts touch sized: {mark:?}"
        );
        // A plain synthetic pointer press leaves Rune in mouse posture; the
        // helper must not hide that transition, and the memo must rebuild.
        click(&mut rt, tab);
        assert!(
            !rt.state.touch_chrome(),
            "the click left pointer posture for {view:?}"
        );
        settle(&mut rt);
        let mark = element_rect(&rt, "kanban-card-0-0-mark");
        assert!(
            mark[2] <= 15.5 && mark[3] <= 15.5,
            "the {view:?} memo rebuilt for pointer posture: {mark:?}"
        );
        rt.set_touch_controls(true);
        settle(&mut rt);
        let mark = element_rect(&rt, "kanban-card-0-0-mark");
        assert!(
            mark[2] >= 47.5 && mark[3] >= 47.5,
            "the {view:?} memo rebuilt back for touch posture: {mark:?}"
        );
    }
    rt.update(|s, _| s.set_kanban_view(KanbanView::Board));
    settle(&mut rt);
    let lane = element_rect(&rt, "kanban-lane-0");
    let card = element_rect(&rt, "kanban-card-0-0");
    let inset_comfortable = card[0] - lane[0];
    rt.update(|s, _| s.set_density(Density::Spacious));
    settle(&mut rt);
    let lane = element_rect(&rt, "kanban-lane-0");
    let card = element_rect(&rt, "kanban-card-0-0");
    let inset_spacious = card[0] - lane[0];
    assert!(
        inset_spacious > inset_comfortable + 1.0,
        "the memoized lane rebuilt under a density change: {inset_comfortable} -> {inset_spacious}"
    );
}

#[test]
fn touch_tablet_missed_shell_controls_are_48_dp_targets() {
    let (vault, mut rt) = runtime((800.0, 1280.0), true, "missed-shell");
    for key in [
        "folder-header-root",
        "folder-new-root",
        "folder-create-root",
        "folder-menu-root",
        "note-menu-0",
    ] {
        assert_touch(&rt, key);
    }
    open_board(&mut rt, &vault);
    for key in ["board-picker", "board-new"] {
        assert_touch(&rt, key);
    }
    touch_tap(&mut rt, "board-picker");
    assert!(rt.state.board_picker.is_some(), "the board picker opened");
    for key in ["board-row-0", "board-picker-new"] {
        assert_touch(&rt, key);
    }
    rt.update(|s, _| s.close_board_picker());
    frames(&mut rt, 4);
    rt.update(|s, _| {
        s.board_select_all();
        s.begin_board_note_link();
    });
    frames(&mut rt, 6);
    assert_touch(&rt, "board-note-link-field");
    rt.update(|s, _| s.cancel_board_note_link());
    frames(&mut rt, 4);
    rt.update(|s, _| {
        s.cancel_board_note_link();
        let _ = s.begin_rename_open_board();
    });
    frames(&mut rt, 6);
    assert_touch(&rt, "board-rename-name");
    rt.update(|s, _| s.cancel_rename_board());

    let (_vault, mut rt) = runtime((800.0, 1280.0), true, "missed-settings");
    rt.update(|s, _| s.open_settings());
    frames(&mut rt, 8);
    if rt.find("vault-prompt").is_some() {
        assert_in_window(&rt, "vault-prompt", (800.0, 1280.0));
        for key in ["vault-path", "vault-open", "vault-create", "vault-cancel"] {
            assert_touch(&rt, key);
        }
    }
    rt.update(|s, _| s.set_settings_tab(SettingsTab::Sync));
    frames(&mut rt, 8);
    for key in [
        "settings-sync-connect",
        "settings-sync-now",
        "settings-sync-cancel",
        "settings-sync-disconnect",
    ] {
        assert_touch(&rt, key);
    }
    rt.update(|s, _| {
        s.close_settings();
        s.open_help();
    });
    frames(&mut rt, 8);
    assert_touch(&rt, "help-close");
    for key in [
        "help-copy-diagnostics",
        "help-report-issue",
        "help-empty-trash",
    ] {
        assert_touch(&rt, key);
    }
}

#[test]
fn touch_tablet_missed_kanban_controls_are_48_dp_targets() {
    let (_vault, mut rt) = runtime((800.0, 1280.0), true, "missed-kanban");
    open_kanban(&mut rt);
    for key in [
        "kanban-lane-0-add",
        "kanban-add-lane",
        "kanban-card-0-0-task-0",
        "kanban-card-0-0-task-1",
    ] {
        assert_touch(&rt, key);
    }
    rt.update(|s, _| s.open_lane_menu(0));
    frames(&mut rt, 4);
    for key in ["menu-add_card", "menu-cancel"] {
        assert_touch(&rt, key);
    }
    rt.update(|s, _| s.close_menu());
    frames(&mut rt, 4);
    rt.update(|s, _| s.open_move_to_list(0, 0));
    frames(&mut rt, 4);
    for key in ["move-to-lane-1", "menu-cancel"] {
        assert_touch(&rt, key);
    }
    rt.update(|s, _| s.close_menu());
    frames(&mut rt, 4);

    rt.update(|s, _| {
        s.archive_card(0, 0);
        s.toggle_kanban_archive();
    });
    frames(&mut rt, 8);
    for key in [
        "kanban-archive-restore-0",
        "kanban-archive-lanes-0",
        "kanban-archive-delete-0",
        "kanban-archive-close",
    ] {
        assert_touch(&rt, key);
        assert_in_window(&rt, key, (800.0, 1280.0));
    }
    rt.update(|s, _| s.open_archive_restore(0));
    frames(&mut rt, 6);
    for key in [
        "kanban-archive-lane-0-0",
        "kanban-archive-lane-0-1",
        "kanban-archive-lanes-0-cancel",
    ] {
        assert_touch(&rt, key);
        assert!(element_by_key(&rt, key).1.focusable, "{key} is focusable");
    }
    rt.update(|s, _| {
        s.close_menu();
        s.close_kanban_archive();
    });
    frames(&mut rt, 4);

    rt.update(|s, _| s.open_card_date_picker(1, 0));
    frames(&mut rt, 8);
    let panel = element_rect(&rt, "kanban-picker");
    assert_in_window(&rt, "kanban-picker", (800.0, 1280.0));
    for key in [
        "kanban-picker-prev",
        "kanban-picker-next",
        "kanban-picker-today",
        "kanban-picker-cancel",
        "kanban-picker-set",
        "kanban-picker-day-1",
        "kanban-picker-day-15",
    ] {
        assert_touch(&rt, key);
        assert_in_rect(&rt, key, panel, "the date picker");
    }
    for day in 1..=7 {
        assert_touch(&rt, &format!("kanban-picker-day-{day}"));
    }
    rt.update(|s, _| s.dismiss_picker());
    frames(&mut rt, 4);
    rt.update(|s, _| s.open_card_time_picker(1, 0));
    frames(&mut rt, 8);
    for key in [
        "kanban-picker-hour",
        "kanban-picker-minute",
        "kanban-picker-now",
        "kanban-picker-cancel",
        "kanban-picker-set",
    ] {
        assert_touch(&rt, key);
    }
    rt.update(|s, _| s.dismiss_picker());
    frames(&mut rt, 4);

    rt.update(|s, _| s.toggle_kanban_filter());
    frames(&mut rt, 6);
    for key in [
        "kanban-filter-any-date",
        "kanban-filter-today",
        "kanban-filter-overdue",
        "kanban-filter-done-any",
        "kanban-filter-open",
        "kanban-filter-done",
        "kanban-filter-clear-all",
    ] {
        assert_touch(&rt, key);
        assert_in_window(&rt, key, (800.0, 1280.0));
    }
    rt.update(|s, _| s.close_kanban_filter());
    frames(&mut rt, 4);

    rt.update(|s, _| s.toggle_kanban_settings());
    frames(&mut rt, 8);
    assert_in_window(&rt, "kanban-settings-panel", (800.0, 1280.0));
    for key in [
        "kanban-settings-close",
        "kanban-setting-date-trigger-text",
        "kanban-setting-show-relative-date-switch",
        "kanban-setting-new-line-trigger-choice",
        "kanban-setting-lane-width-plus",
        "kanban-setting-lane-width-minus",
    ] {
        assert_touch(&rt, key);
    }
}

#[test]
fn touch_tablet_honours_safe_area_and_keyboard_insets() {
    let (vault, mut rt) = runtime((800.0, 1280.0), true, "insets");
    rt.set_safe_area([20.0, 12.0, 24.0, 8.0]);
    rt.set_keyboard_inset(160.0);
    settle(&mut rt);
    let topbar = element_rect(&rt, "topbar");
    let sidebar = element_rect(&rt, "sidebar");
    assert!(
        topbar[0] >= 8.0 - 1.0
            && topbar[1] >= 20.0 - 1.0
            && topbar[0] + topbar[2] <= 800.0 - 12.0 + 1.0,
        "topbar ignores the safe area: {topbar:?}"
    );
    assert!(
        sidebar[0] >= 8.0 - 1.0
            && sidebar[1] >= 20.0 - 1.0
            && sidebar[1] + sidebar[3] <= 1280.0 - 160.0 + 1.0,
        "sidebar ignores the safe area or keyboard: {sidebar:?}"
    );
    open_board(&mut rt, &vault);
    frames(&mut rt, 6);
    let controls = element_rect(&rt, "board-controls");
    assert!(
        controls[0] >= 8.0 - 1.0
            && controls[0] + controls[2] <= 800.0 - 12.0 + 1.0
            && controls[1] >= 20.0 - 1.0
            && controls[1] + controls[3] <= 1280.0 - 160.0 + 1.0,
        "board controls ignore the insets: {controls:?}"
    );
    rt.update(|s, _| s.open_settings());
    settle(&mut rt);
    let panel = element_rect(&rt, "settings-panel");
    assert!(
        panel[0] >= 8.0 - 1.0
            && panel[1] >= 20.0 - 1.0
            && panel[0] + panel[2] <= 800.0 - 12.0 + 1.0
            && panel[1] + panel[3] <= 1280.0 - 160.0 + 1.0,
        "settings panel ignores the insets: {panel:?}"
    );
}

#[test]
fn touch_tablet_board_sidebar_open_at_800_and_600_keeps_controls_inside() {
    for size in [(600.0, 960.0), (800.0, 1280.0)] {
        let (vault, mut rt) = runtime_with_settings(
            size,
            true,
            "board-sidebar-open",
            Settings {
                ui_language: LanguageChoice::Language(Lang::EnUs),
                density: Density::Spacious,
                ..Settings::default()
            },
        );
        open_board(&mut rt, &vault);
        rt.update(|s, _| {
            if !s.sidebar_shown() {
                s.toggle_sidebar();
            }
            if !s.board_palette {
                s.toggle_board_palette();
            }
        });
        frames(&mut rt, 8);
        assert!(rt.state.sidebar_shown());
        let toolbar = element_rect(&rt, "board-toolbar");
        let palette = element_rect(&rt, "board-palette");
        assert!(
            toolbar[0] >= -1.0
                && toolbar[0] + toolbar[2] <= size.0 + 1.0
                && toolbar[1] + toolbar[3] <= size.1 + 1.0,
            "toolbar leaves {size:?}: {toolbar:?}"
        );
        assert!(
            palette[0] >= -1.0
                && palette[0] + palette[2] <= size.0 + 1.0
                && palette[1] + palette[3] <= size.1 + 1.0,
            "palette leaves {size:?}: {palette:?}"
        );
        assert!(
            palette[1] >= toolbar[1] + toolbar[3] - 0.5,
            "palette overlaps toolbar at {size:?}: toolbar {toolbar:?} palette {palette:?}"
        );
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
            "board-stroke-purple",
            "board-fill-transparent",
            "board-fill-purple",
        ] {
            assert_in_window(&rt, key, size);
        }
    }
}
