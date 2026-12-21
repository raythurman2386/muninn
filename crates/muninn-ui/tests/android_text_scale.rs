//! Issue #512: Android `Configuration.fontScale` reaches the shared view.
//!
//! The pinned Rune Android host reports `Cx::system_text_scale()` as 1.0, so
//! Kotlin forwards `fontScale` through JNI into `muninn-ui`'s host override.
//! These headless tests install that same override and check that 200% system
//! text reaches phone and touch-tablet layouts (Settings, the phone drawer,
//! Board chrome, Kanban, Graph and the modal dialogs) without clipping visible
//! text or pushing chrome outside the window.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard};

use muninn_core::testing::TempVault;
use muninn_i18n::Lang;
use muninn_ui::system_text_scale::{clear_host_scale, host_scale, set_host_scale};
use muninn_ui::{
    Density, LanguageChoice, Mode, Settings, SettingsTab, State, ThemeMode, on_key, poll, view,
};
use rune::{ElementInfo, Env, Runtime};

const SMOKE: &str = include_str!("../../muninn-core/tests/fixtures/board/smoke.excalidraw");
const BOARD: &str = "\
---
kanban-plugin: board
---

## To do

- [ ] Ship the locale pack
- [ ] A much longer card title that wraps inside its card when the language grows
- [x] Finished card

## Done

- [x] Something already done
";

const PHONE: (f32, f32) = (360.0, 780.0);
const TABLET: (f32, f32) = (600.0, 960.0);
const TOLERANCE: f32 = 1.0;

static NEXT: AtomicUsize = AtomicUsize::new(0);
static HOST_SCALE_LOCK: Mutex<()> = Mutex::new(());

/// Serializes tests that write the process-wide host override and restores the
/// previous value on drop, including after a failed assertion.
struct HostScale {
    _lock: MutexGuard<'static, ()>,
    previous: Option<f32>,
}

impl HostScale {
    fn set(scale: f32) -> Self {
        let lock = HOST_SCALE_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let previous = host_scale();
        let _ = set_host_scale(scale);
        Self {
            _lock: lock,
            previous,
        }
    }
}

impl Drop for HostScale {
    fn drop(&mut self) {
        match self.previous {
            Some(scale) => {
                let _ = set_host_scale(scale);
            }
            None => {
                let _ = clear_host_scale();
            }
        }
    }
}

fn unique_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "muninn-android-text-scale-{tag}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp dir");
    muninn_core::testing::remove_on_thread_exit(&dir);
    dir
}

fn frames(rt: &mut Runtime<State>, count: usize) {
    for _ in 0..count {
        rt.frame(1.0 / 60.0);
    }
}

fn runtime_with(size: (f32, f32), tag: &str) -> (TempVault, Runtime<State>, PathBuf) {
    let vault = TempVault::new(&[
        ("Alpha.md", "# Alpha\n\nSee [[Beta]] and [[Gamma]].\n"),
        ("Beta.md", "# Beta\n\nBack to [[Alpha]].\n"),
        ("Gamma.md", "# Gamma\n\nA quiet note.\n"),
        ("Board.md", BOARD),
        ("Sketch.excalidraw", SMOKE),
    ]);
    let board = vault.path().join("Sketch.excalidraw");
    let settings = Settings {
        theme: ThemeMode::Dark,
        ui_language: LanguageChoice::Language(Lang::EnUs),
        density: Density::Comfortable,
        ..Settings::default()
    };
    let state = State::with_settings(
        vault.path().to_path_buf(),
        unique_dir(&format!("{tag}-state")),
        unique_dir(&format!("{tag}-config")),
        settings,
    );
    let mut rt = Runtime::new(state, view, size, Env::new(true, 1.0));
    // Android's native host advertises coarse touch controls.
    rt.set_touch_controls(true);
    rt.poll = Some(poll);
    rt.on_key = Some(on_key);
    rt.frame(0.0);
    frames(&mut rt, 4);
    (vault, rt, board)
}

fn runtime(size: (f32, f32), tag: &str) -> (TempVault, Runtime<State>, PathBuf) {
    runtime_with(size, tag)
}

fn inside_window(rect: [f32; 4], size: (f32, f32), what: &str) {
    assert!(
        rect[0] >= -TOLERANCE
            && rect[1] >= -TOLERANCE
            && rect[0] + rect[2] <= size.0 + TOLERANCE
            && rect[1] + rect[3] <= size.1 + TOLERANCE,
        "{what} leaves the {}x{} window: {rect:?}",
        size.0,
        size.1
    );
}

fn intersect(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    let left = a[0].max(b[0]);
    let top = a[1].max(b[1]);
    let right = (a[0] + a[2]).min(b[0] + b[2]);
    let bottom = (a[1] + a[3]).min(b[1] + b[3]);
    [left, top, (right - left).max(0.0), (bottom - top).max(0.0)]
}

fn same(a: [f32; 4], b: [f32; 4]) -> bool {
    (a[0] - b[0]).abs() <= TOLERANCE
        && (a[1] - b[1]).abs() <= TOLERANCE
        && (a[2] - b[2]).abs() <= TOLERANCE
        && (a[3] - b[3]).abs() <= TOLERANCE
}

fn is_scroll(element: &ElementInfo) -> bool {
    element
        .key
        .as_deref()
        .is_some_and(|key| key.ends_with("-scroll"))
}

/// The Kanban board/table viewports scroll horizontally by design; every other
/// `-scroll` viewport in this file scrolls vertically and must still reject
/// text that runs past its right edge.
fn scrolls_horizontally(element: &ElementInfo) -> bool {
    matches!(
        element.key.as_deref(),
        Some("kanban-scroll" | "kanban-table-scroll")
    )
}

fn scroll_allowance(
    elements: &[ElementInfo],
    index: usize,
    rect: [f32; 4],
) -> Option<([f32; 4], bool)> {
    let mut allowed = rect;
    let mut saw_scroll = false;
    let mut horizontal = false;
    let mut parent = elements[index].parent;
    while let Some(i) = parent {
        if is_scroll(&elements[i]) {
            saw_scroll = true;
            let clip = elements[i].rect;
            if scrolls_horizontally(&elements[i]) {
                horizontal = true;
                allowed = intersect(allowed, clip);
            } else {
                // Vertical scrolling may move text above/below the viewport,
                // never past its left or right edge.
                let top = allowed[1].max(clip[1]);
                let bottom = (allowed[1] + allowed[3]).min(clip[1] + clip[3]);
                allowed[1] = top;
                allowed[3] = (bottom - top).max(0.0);
            }
        }
        parent = elements[i].parent;
    }
    saw_scroll.then_some((allowed, horizontal))
}

fn clipped_text(elements: &[ElementInfo], window: (f32, f32)) -> Vec<String> {
    let mut out = Vec::new();
    for (index, element) in elements.iter().enumerate() {
        if element.exiting || element.virtual_extent {
            continue;
        }
        let Some(text) = element.text.as_deref() else {
            continue;
        };
        if text.trim().is_empty() {
            continue;
        }
        let scroll = scroll_allowance(elements, index, element.rect);
        let scrolls = scroll.is_some();
        let (allowed, horizontal_scroll) = scroll.unwrap_or((element.rect, false));
        if !same(element.visible, allowed) {
            out.push(format!(
                "{text:?} key={:?} rect={:?} visible={:?} allowed={allowed:?}",
                element.key, element.rect, element.visible
            ));
            continue;
        }
        let [x, y, w, h] = element.rect;
        let horizontal_ok = horizontal_scroll || (x >= -TOLERANCE && x + w <= window.0 + TOLERANCE);
        let vertical_ok = scrolls || (y >= -TOLERANCE && y + h <= window.1 + TOLERANCE);
        if !horizontal_ok || !vertical_ok {
            out.push(format!(
                "{text:?} key={:?} rect={:?} outside {}x{} window",
                element.key, element.rect, window.0, window.1
            ));
        }
    }
    out
}

fn assert_clean(rt: &Runtime<State>, size: (f32, f32), what: &str) {
    let found = clipped_text(&rt.elements(), size);
    assert!(
        found.is_empty(),
        "{what} at {}x{} has {} clipped visible string(s):\n{}",
        size.0,
        size.1,
        found.len(),
        found.join("\n")
    );
}

fn assert_chrome(rt: &Runtime<State>, size: (f32, f32), what: &str, keys: &[&str]) {
    for key in keys {
        let rect = rt
            .presented(key)
            .unwrap_or_else(|| panic!("missing {key}"))
            .0;
        inside_window(rect, size, &format!("{what} {key}"));
    }
}

fn is_descendant(elements: &[ElementInfo], index: usize, ancestor: usize) -> bool {
    let mut parent = elements[index].parent;
    while let Some(i) = parent {
        if i == ancestor {
            return true;
        }
        parent = elements[i].parent;
    }
    false
}

/// Issue #512: at 200% text a two-line note row must grow with its type rather
/// than letting the title and subtitle spill into the rows above and below.
fn assert_note_rows_hold_text(rt: &Runtime<State>, what: &str) {
    let elements = rt.elements();
    let rows: Vec<usize> = elements
        .iter()
        .enumerate()
        .filter(|(_, element)| {
            !element.exiting
                && element
                    .key
                    .as_deref()
                    .and_then(|key| key.strip_prefix("note-row-"))
                    .is_some_and(|id| id.parse::<usize>().is_ok())
        })
        .map(|(index, _)| index)
        .collect();
    assert!(rows.len() >= 2, "{what}: need two note rows");
    for row_index in rows {
        let row = elements[row_index].rect;
        assert!(
            row[3] >= 48.0,
            "{what}: note row lost its 48 pt floor: {row:?}"
        );
        let mut texts: Vec<[f32; 4]> = elements
            .iter()
            .enumerate()
            .filter(|(index, element)| {
                !element.exiting
                    && element.role == "text"
                    && element
                        .text
                        .as_deref()
                        .is_some_and(|text| !text.trim().is_empty())
                    && is_descendant(&elements, *index, row_index)
            })
            .map(|(_, element)| element.rect)
            .collect();
        assert!(!texts.is_empty(), "{what}: note row has no text");
        texts.sort_by(|a, b| a[1].total_cmp(&b[1]));
        for text in &texts {
            assert!(
                text[1] >= row[1] - TOLERANCE && text[1] + text[3] <= row[1] + row[3] + TOLERANCE,
                "{what}: note row text {text:?} escapes its row {row:?}"
            );
        }
        for pair in texts.windows(2) {
            assert!(
                pair[0][1] + pair[0][3] <= pair[1][1] + TOLERANCE,
                "{what}: note row lines overlap: {:?} and {:?}",
                pair[0],
                pair[1]
            );
        }
    }
}

#[test]
fn host_override_drives_the_view_typography_sanitizes_and_clamps() {
    let _host = HostScale::set(1.0);
    let (_vault, mut rt, _) = runtime(PHONE, "host-override");
    frames(&mut rt, 6);
    let base = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("topbar-title"))
        .and_then(|e| e.text_style)
        .expect("title text style")
        .size;

    assert!(
        set_host_scale(2.0),
        "the first 2.0 install changes the scale"
    );
    frames(&mut rt, 12);
    assert!((rt.state.system_text_scale.get() - 2.0).abs() < 1e-6);
    let scaled = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("topbar-title"))
        .and_then(|e| e.text_style)
        .expect("title text style")
        .size;
    assert!(
        scaled >= base * 1.8,
        "host 200% text scale grew the type: {base} -> {scaled}"
    );

    assert!(!set_host_scale(2.0), "the same scale is a no-op");
    assert!(set_host_scale(3.5));
    frames(&mut rt, 6);
    assert!(
        (rt.state.system_text_scale.get() - 2.0).abs() < 1e-6,
        "the shared view clamps large host scales to 2.0"
    );

    for (index, invalid) in [0.0, -1.0, f32::NAN, f32::INFINITY].into_iter().enumerate() {
        assert_eq!(
            set_host_scale(invalid),
            index == 0,
            "{invalid}: only the first invalid value changes the stored 1.0"
        );
        frames(&mut rt, 6);
        assert!(
            (rt.state.system_text_scale.get() - 1.0).abs() < 1e-6,
            "{invalid} sanitizes to 1.0"
        );
    }

    // Clearing the host override returns to Rune's own platform value.
    assert!(clear_host_scale().is_some());
    rt.set_system_text_scale(1.25);
    frames(&mut rt, 6);
    assert!(
        (rt.state.system_text_scale.get() - 1.25).abs() < 1e-6,
        "no host override keeps Rune's reported scale"
    );
}

#[test]
fn android_200_percent_settings_fits_phone_and_touch_tablet() {
    let _host = HostScale::set(2.0);
    for (size, tag) in [(PHONE, "settings-phone"), (TABLET, "settings-tablet")] {
        let (_vault, mut rt, _) = runtime(size, tag);
        assert!((rt.state.system_text_scale.get() - 2.0).abs() < 1e-6);
        rt.update(|s, _| s.open_settings());
        for tab in [
            SettingsTab::Vaults,
            SettingsTab::Editor,
            SettingsTab::Appearance,
            SettingsTab::Graph,
            SettingsTab::Sync,
            SettingsTab::Kanban,
        ] {
            rt.update(|s, _| s.set_settings_tab(tab));
            frames(&mut rt, 8);
            assert!(
                rt.find("settings-panel").is_some(),
                "Settings panel is mounted at {size:?} {tab:?}"
            );
            assert_chrome(&rt, size, "Settings", &["settings-panel", "settings-close"]);
            assert_clean(&rt, size, &format!("Settings {tab:?}"));
        }
    }
}

#[test]
fn android_200_percent_phone_drawer_keeps_controls_and_text_inside() {
    let _host = HostScale::set(2.0);
    let (_vault, mut rt, _) = runtime(PHONE, "drawer-200");
    rt.update(|s, _| s.toggle_phone_drawer());
    frames(&mut rt, 8);
    assert!(rt.find("phone-drawer").is_some(), "the drawer is open");
    assert_chrome(
        &rt,
        PHONE,
        "phone drawer",
        &[
            "phone-drawer",
            "phone-drawer-close",
            "note-menu-0",
            "folder-new-root",
            "folder-create-root",
            "help-open",
            "settings-open",
            "search-box",
            "new-note",
        ],
    );
    for key in [
        "phone-drawer-close",
        "note-menu-0",
        "folder-new-root",
        "folder-create-root",
        "help-open",
        "settings-open",
        "new-note",
    ] {
        let rect = rt
            .presented(key)
            .unwrap_or_else(|| panic!("missing {key}"))
            .0;
        assert!(
            rect[2] >= 47.5 && rect[3] >= 47.5,
            "{key} lost its 48 dp target at 200%: {rect:?}"
        );
    }
    assert_clean(&rt, PHONE, "phone drawer");
    assert_note_rows_hold_text(&rt, "phone drawer at 200%");
}

#[test]
fn android_200_percent_note_rows_grow_on_phone_and_touch_tablet() {
    let _host = HostScale::set(2.0);
    for (size, tag) in [(PHONE, "note-rows-phone"), (TABLET, "note-rows-tablet")] {
        let (_vault, mut rt, _) = runtime(size, tag);
        if size == PHONE {
            rt.update(|s, _| s.toggle_phone_drawer());
        }
        frames(&mut rt, 8);
        assert_note_rows_hold_text(&rt, &format!("{tag} at 200%"));
    }
}

#[test]
fn android_200_percent_board_chrome_fits_phone_and_touch_tablet() {
    let _host = HostScale::set(2.0);
    for (size, tag) in [(PHONE, "board-phone"), (TABLET, "board-tablet")] {
        let (_vault, mut rt, board) = runtime(size, tag);
        rt.update(|s, _| s.open_board_at(board));
        frames(&mut rt, 120);
        rt.update(|s, _| s.toggle_board_palette());
        frames(&mut rt, 8);
        assert!(rt.find("board-toolbar").is_some(), "Board toolbar mounts");
        assert!(rt.find("board-palette").is_some(), "Board palette mounts");
        assert_chrome(
            &rt,
            size,
            "Board",
            &[
                "board-toolbar",
                "board-palette",
                "board-tool-hand",
                "board-tool-select",
                "board-tool-link-note",
                "board-tool-text",
                "board-palette-toggle",
                "board-zoom-out",
                "board-zoom-in",
                "board-fit",
                "board-undo",
                "board-redo",
            ],
        );
        for key in [
            "board-tool-hand",
            "board-tool-text",
            "board-palette-toggle",
            "board-undo",
        ] {
            let rect = rt
                .presented(key)
                .unwrap_or_else(|| panic!("missing {key}"))
                .0;
            assert!(
                rect[2] >= 47.5 && rect[3] >= 47.5,
                "{key} lost its touch target at {size:?}: {rect:?}"
            );
        }
        assert_clean(&rt, size, "Board chrome");
    }
}

#[test]
fn android_200_percent_kanban_and_graph_fit_phone_and_touch_tablet() {
    let _host = HostScale::set(2.0);
    for (size, tag) in [(PHONE, "kanban-phone"), (TABLET, "kanban-tablet")] {
        let (_vault, mut rt, _) = runtime(size, tag);
        let board = rt.state.vault.resolve("Board").expect("Board");
        rt.update(move |s, _| s.open_kanban(board));
        frames(&mut rt, 12);
        assert!(rt.find("kanban-header").is_some(), "Kanban header mounts");
        assert_chrome(
            &rt,
            size,
            "Kanban",
            &[
                "kanban-header",
                "kanban-filter-toggle",
                "kanban-archive",
                "kanban-view-switch",
                "kanban-view-board",
                "kanban-view-list",
                "kanban-view-table",
                "kanban-settings",
                "kanban-open-markdown",
            ],
        );
        assert_clean(&rt, size, "Kanban");
    }
    for (size, tag) in [(PHONE, "graph-phone"), (TABLET, "graph-tablet")] {
        let (_vault, mut rt, _) = runtime(size, tag);
        rt.update(|s, _| {
            s.set_mode(Mode::Graph);
            let id = s.vault.resolve("Alpha").expect("Alpha");
            s.selected = Some(id);
        });
        frames(&mut rt, 240);
        assert_chrome(
            &rt,
            size,
            "Graph",
            &[
                "scope-global",
                "scope-local",
                "graph-search-box",
                "graph-fit",
                "graph-reset",
                "graph-isolate",
                "graph-info",
                "graph-open-note",
                "graph-scope",
            ],
        );
        assert_clean(&rt, size, "Graph");
    }
}

#[test]
fn android_200_percent_dialogs_fit_phone_and_touch_tablet() {
    let _host = HostScale::set(2.0);
    for (size, tag) in [(PHONE, "dialog-phone"), (TABLET, "dialog-tablet")] {
        let (_vault, mut rt, _) = runtime(size, tag);
        rt.update(|s, _| s.open_palette());
        frames(&mut rt, 8);
        assert!(rt.find("palette").is_some(), "the command palette opens");
        assert_chrome(
            &rt,
            size,
            "command palette",
            &[
                "palette",
                "palette-search",
                "palette-input",
                "palette-scroll",
            ],
        );
        assert_clean(&rt, size, "command palette");
        rt.update(|s, _| s.close_palette());
        frames(&mut rt, 4);

        let alpha = rt.state.vault.resolve("Alpha").expect("Alpha");
        rt.update(move |s, _| s.begin_lock_note(alpha));
        frames(&mut rt, 8);
        assert!(rt.find("lock-prompt").is_some(), "the lock dialog opens");
        assert_chrome(
            &rt,
            size,
            "lock dialog",
            &[
                "lock-prompt",
                "lock-prompt-note",
                "lock-password-box",
                "lock-confirm-box",
                "lock-prompt-cancel",
                "lock-prompt-submit",
            ],
        );
        assert_clean(&rt, size, "lock dialog");
    }
}
