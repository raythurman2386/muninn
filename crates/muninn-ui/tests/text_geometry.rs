//! #192/#193: translated copy must fit at the app's narrow and default sizes.
//!
//! The pseudo language is longer than English (it brackets every catalog
//! string), so it is the growth proxy a language pack will resemble; Spanish
//! is the first real pack and proves the shipped copy fits. This renders every
//! copy-heavy surface at 840×640 and 1180×780 in **both** languages and reads
//! the runtime's laid-out geometry: a text element's `visible` rect is its
//! rect intersected with every ancestor clip, so `visible` smaller than the
//! part a scroll viewport allows means a box, card or column clipped its text.
//! A non-scrolled text element must also sit inside the window. The 200% text
//! sweep also runs Appearance at 320×700 and 360×780 (#461).
//!
//! Legitimate clipping, and only this:
//!
//! - an exiting element (`ElementInfo::exiting`): its transition still moves it;
//! - text inside a scroll viewport (`*-scroll`): the viewport's rectangle is
//!   the allowance, so content scrolled off-screen or wider than a horizontal
//!   viewport (Kanban lanes) passes, while a card *inside* the viewport that
//!   clips its own text still fails;
//! - intentional ellipsis/truncation: Rune lays truncated text out to the
//!   box's width, so `rect` already fits and there is no clip to exempt. Rune
//!   exposes no `truncated` flag on `ElementInfo`; if one lands, this harness
//!   should name it rather than infer it.
//!
//! `clipped_text` is unit-tested against a synthetic view below: the check
//! fails on a deliberately too-narrow clipped text and passes the same text
//! unclipped, so a green screen run is not a pass-only assertion.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use muninn_core::testing::TempVault;
use muninn_i18n::Lang;
use muninn_ui::{
    Density, LanguageChoice, Mode, Settings, SettingsTab, State, ThemeMode, on_key, poll, view,
};
use rune::{Color, Cx, El, ElementInfo, Env, Runtime, col, text};

const WINDOW_SIZES: [(f32, f32); 2] = [(840.0, 640.0), (1180.0, 780.0)];

/// #461: the Appearance page is phone-first, so its 200% run also covers the
/// two narrowest phone widths. Other scenes keep the desktop sizes: their
/// phone shells are audited by `phone_shell` and `phone_text`.
const PHONE_SIZES: [(f32, f32); 2] = [(320.0, 700.0), (360.0, 780.0)];
const TOLERANCE: f32 = 1.0;

const SKETCH: &str = include_str!("../../muninn-core/tests/fixtures/board/smoke.excalidraw");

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

static NEXT: AtomicUsize = AtomicUsize::new(0);

fn unique_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "muninn-geometry-{tag}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp dir");
    muninn_core::testing::remove_on_thread_exit(&dir);
    dir
}

/// A scene rendered under one language. Each one is a full frame: the window
/// chrome is always there, and the overlay replaces the main column.
#[derive(Clone, Copy, Debug)]
enum Scene {
    Editor,
    Read,
    Help,
    Settings(SettingsTab),
    Palette,
    Kanban,
    Graph,
    Board,
    /// #134: the lock prompt, whose lost-password warning is the longest
    /// paragraph this layer can show.
    LockPrompt,
}

impl Scene {
    fn name(self) -> String {
        match self {
            Scene::Editor => "editor and sidebar".to_owned(),
            Scene::Read => "Read".to_owned(),
            Scene::Help => "Help".to_owned(),
            Scene::Settings(tab) => format!("Settings › {tab:?}"),
            Scene::Palette => "command palette".to_owned(),
            Scene::Kanban => "Kanban".to_owned(),
            Scene::Graph => "Graph".to_owned(),
            Scene::Board => "Board".to_owned(),
            Scene::LockPrompt => "lock prompt".to_owned(),
        }
    }
}

fn runtime(scene: Scene, size: (f32, f32), lang: Lang) -> (TempVault, Runtime<State>) {
    runtime_with_density(scene, size, lang, Density::Comfortable)
}

fn runtime_with_density(
    scene: Scene,
    size: (f32, f32),
    lang: Lang,
    density: Density,
) -> (TempVault, Runtime<State>) {
    let vault = TempVault::new(&[
        ("Alpha.md", "# Alpha\n\nA note with some body text.\n"),
        ("Board.md", BOARD),
        ("Sketch.excalidraw", SKETCH),
    ]);
    let config = unique_dir("config");
    let state_home = unique_dir("state");
    let settings = Settings {
        theme: ThemeMode::Dark,
        // Pseudo is the longest catalog and is longer than any wave-1
        // translation. Spanish and French are real packs: they must fit too,
        // so the harness runs all three. A German worst-string fixture for
        // #195 belongs here, beside this setting, once its pack exists.
        ui_language: LanguageChoice::Language(lang),
        density,
        ..Settings::default()
    };
    let state = State::with_settings(vault.path().to_path_buf(), state_home, config, settings);
    let mut rt = Runtime::new(state, view, size, Env::new(true, 1.0));
    rt.poll = Some(poll);
    rt.on_key = Some(on_key);
    rt.frame(0.0);
    match scene {
        Scene::Editor => {}
        Scene::Read => {
            let id = rt.state.vault.resolve("Alpha").expect("Alpha note");
            rt.update(move |s, _| {
                s.load_note(id, false);
                s.set_mode(Mode::Preview);
            });
        }
        Scene::Help => {
            rt.update(|s, _| s.open_help());
        }
        Scene::Settings(tab) => {
            rt.update(|s, _| {
                s.open_settings();
                s.set_settings_tab(tab);
            });
        }
        Scene::Palette => {
            rt.update(|s, _| s.open_palette());
        }
        Scene::Kanban => {
            let id = rt.state.vault.resolve("Board").expect("Board note");
            rt.update(move |s, _| s.open_kanban(id));
        }
        Scene::Graph => {
            let id = rt.state.vault.resolve("Alpha").expect("Alpha note");
            rt.update(move |s, _| {
                s.load_note(id, false);
                s.set_mode(Mode::Graph);
            });
        }
        Scene::Board => {
            let path = vault.path().join("Sketch.excalidraw");
            rt.update(move |s, _| s.open_board_at(path));
        }
        Scene::LockPrompt => {
            let id = rt.state.vault.resolve("Alpha").expect("Alpha note");
            rt.update(move |s, _| s.begin_lock_note(id));
        }
    }
    for _ in 0..12 {
        rt.frame(1.0 / 60.0);
    }
    (vault, rt)
}

#[derive(Debug)]
struct Clipped {
    text: String,
    key: Option<String>,
    role: &'static str,
    rect: [f32; 4],
    visible: [f32; 4],
    allowed: [f32; 4],
    why: &'static str,
    ancestors: String,
}

fn ancestry(elements: &[ElementInfo], index: usize) -> String {
    let mut out = String::new();
    let mut parent = elements[index].parent;
    while let Some(i) = parent {
        out.push_str(&format!(
            " {}:{:?}",
            elements[i].key.as_deref().unwrap_or(elements[i].role),
            elements[i].rect
        ));
        parent = elements[i].parent;
    }
    out
}

fn intersect(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    let left = a[0].max(b[0]);
    let top = a[1].max(b[1]);
    let right = (a[0] + a[2]).min(b[0] + b[2]);
    let bottom = (a[1] + a[3]).min(b[1] + b[3]);
    [left, top, (right - left).max(0.0), (bottom - top).max(0.0)]
}

fn is_scroll(element: &ElementInfo) -> bool {
    element
        .key
        .as_deref()
        .is_some_and(|key| key.ends_with("-scroll"))
}

/// The part of `rect` that ancestor scroll viewports allow.
fn scroll_allowance(elements: &[ElementInfo], index: usize, rect: [f32; 4]) -> Option<[f32; 4]> {
    let mut allowed = None;
    let mut parent = elements[index].parent;
    while let Some(i) = parent {
        if is_scroll(&elements[i]) {
            let next = elements[i].rect;
            allowed = Some(allowed.map_or(next, |current: [f32; 4]| intersect(current, next)));
        }
        parent = elements[i].parent;
    }
    allowed.map(|clip| intersect(rect, clip))
}

fn same(a: [f32; 4], b: [f32; 4]) -> bool {
    (a[0] - b[0]).abs() <= TOLERANCE
        && (a[1] - b[1]).abs() <= TOLERANCE
        && (a[2] - b[2]).abs() <= TOLERANCE
        && (a[3] - b[3]).abs() <= TOLERANCE
}

fn presented_rect(rt: &Runtime<State>, key: &str) -> [f32; 4] {
    rt.presented(key)
        .unwrap_or_else(|| panic!("missing {key}"))
        .0
}

fn maybe_rect(rt: &Runtime<State>, key: &str) -> Option<[f32; 4]> {
    rt.presented(key).map(|(rect, _)| rect)
}

fn graph_node_rects(rt: &Runtime<State>) -> Vec<(String, [f32; 4])> {
    let mut nodes: Vec<_> = rt
        .elements()
        .into_iter()
        .filter(|element| !element.exiting)
        .filter_map(|element| {
            let key = element
                .key
                .as_ref()
                .filter(|key| key.starts_with("graph-node-"))?
                .clone();
            Some((key, element.rect))
        })
        .collect();
    nodes.sort_by(|a, b| a.0.cmp(&b.0));
    nodes
}

fn element_index(elements: &[ElementInfo], key: &str) -> usize {
    elements
        .iter()
        .position(|element| !element.exiting && element.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("missing element {key}"))
}

fn element_rect(elements: &[ElementInfo], key: &str) -> [f32; 4] {
    elements[element_index(elements, key)].rect
}

fn keyed_rect_with_prefix(elements: &[ElementInfo], prefix: &str) -> ([f32; 4], String) {
    let element = elements
        .iter()
        .find(|element| {
            !element.exiting
                && element
                    .key
                    .as_deref()
                    .is_some_and(|key| key.starts_with(prefix))
        })
        .unwrap_or_else(|| panic!("missing element prefix {prefix}"));
    (element.rect, element.key.clone().unwrap_or_default())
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

fn text_descendants(elements: &[ElementInfo], ancestor: usize) -> Vec<ElementInfo> {
    elements
        .iter()
        .enumerate()
        .filter(|(index, element)| {
            !element.exiting
                && element.role == "text"
                && element.text.is_some()
                && is_descendant(elements, *index, ancestor)
        })
        .map(|(_, element)| element.clone())
        .collect()
}

fn direct_children(elements: &[ElementInfo], parent: usize) -> Vec<ElementInfo> {
    elements
        .iter()
        .filter(|element| !element.exiting && element.parent == Some(parent))
        .cloned()
        .collect()
}

/// Visible text whose drawn box is clipped beyond what a scroll viewport
/// allows, or lies outside the window.
fn clipped_text(elements: &[ElementInfo], window: (f32, f32)) -> Vec<Clipped> {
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
        let (allowed, why) = match scroll {
            Some(allowed) => (
                allowed,
                "clipped beyond the scroll viewport that contains it",
            ),
            None => (element.rect, "clipped by a non-scroll ancestor"),
        };
        if !same(element.visible, allowed) {
            out.push(Clipped {
                text: text.to_owned(),
                key: element.key.clone(),
                role: element.role,
                rect: element.rect,
                visible: element.visible,
                allowed,
                why,
                ancestors: ancestry(elements, index),
            });
            continue;
        }
        if scroll.is_none() {
            let [x, y, w, h] = element.rect;
            let inside = x >= -TOLERANCE
                && y >= -TOLERANCE
                && x + w <= window.0 + TOLERANCE
                && y + h <= window.1 + TOLERANCE;
            if !inside {
                out.push(Clipped {
                    text: text.to_owned(),
                    key: element.key.clone(),
                    role: element.role,
                    rect: element.rect,
                    visible: element.visible,
                    allowed,
                    why: "outside the window",
                    ancestors: ancestry(elements, index),
                });
            }
        }
    }
    out
}

fn report(scene: Scene, size: (f32, f32), found: &[Clipped]) -> String {
    let mut message = format!(
        "{} at {}×{} clips {} visible string(s):\n",
        scene.name(),
        size.0,
        size.1,
        found.len()
    );
    for finding in found.iter().take(20) {
        message.push_str(&format!(
            "  {:?} role={} key={:?}\n    rect={:?} visible={:?} allowed={:?} ({})\n    ancestors: {}\n",
            finding.text,
            finding.role,
            finding.key,
            finding.rect,
            finding.visible,
            finding.allowed,
            finding.why,
            finding.ancestors
        ));
    }
    message
}

#[test]
fn every_copy_heavy_screen_fits_its_clips_at_both_sizes() {
    let scenes = [
        Scene::Editor,
        Scene::Help,
        Scene::Palette,
        Scene::Kanban,
        Scene::Settings(SettingsTab::Vaults),
        Scene::Settings(SettingsTab::Editor),
        Scene::Settings(SettingsTab::Appearance),
        Scene::Settings(SettingsTab::Graph),
        Scene::Settings(SettingsTab::Sync),
        Scene::Settings(SettingsTab::Kanban),
        Scene::LockPrompt,
    ];
    // Pseudo is the growth proxy; Spanish and French are the shipped packs.
    // All must fit at both sizes, and the pack runs are real copy, not an
    // allowlist.
    for lang in [Lang::Pseudo, Lang::Es, Lang::Fr, Lang::De, Lang::PtBr] {
        for size in WINDOW_SIZES {
            for scene in scenes {
                let (_vault, rt) = runtime(scene, size, lang);
                let found = clipped_text(&rt.elements(), size);
                assert!(
                    found.is_empty(),
                    "[{}] {}",
                    lang.tag(),
                    report(scene, size, &found)
                );
            }
        }
    }
}

/// Issue #432: density scales content padding and gaps only. For the same
/// scene, size and language, Compact and Spacious must report exactly the
/// findings Comfortable does; the spacing may move text, but it must never
/// make a box clip a string that fits at Comfortable.
#[test]
fn density_only_changes_spacing_not_which_text_fits() {
    let scenes = [
        Scene::Editor,
        Scene::Help,
        Scene::Palette,
        Scene::Kanban,
        Scene::Settings(SettingsTab::Vaults),
        Scene::Settings(SettingsTab::Editor),
        Scene::Settings(SettingsTab::Appearance),
        Scene::Settings(SettingsTab::Graph),
        Scene::Settings(SettingsTab::Sync),
        Scene::Settings(SettingsTab::Kanban),
        Scene::LockPrompt,
    ];
    let signature = |found: &[Clipped]| {
        let mut rows: Vec<(String, Option<String>, &'static str)> = found
            .iter()
            .map(|finding| (finding.text.clone(), finding.key.clone(), finding.why))
            .collect();
        rows.sort();
        rows
    };
    for lang in [Lang::EnUs, Lang::Pseudo] {
        for size in WINDOW_SIZES {
            for scene in scenes {
                let (_vault, rt) = runtime_with_density(scene, size, lang, Density::Comfortable);
                let baseline = signature(&clipped_text(&rt.elements(), size));
                for density in [Density::Compact, Density::Spacious] {
                    let (_vault, rt) = runtime_with_density(scene, size, lang, density);
                    let found = signature(&clipped_text(&rt.elements(), size));
                    assert_eq!(
                        found,
                        baseline,
                        "[{}] {} at {}×{} changed its clipped text under {density:?}",
                        lang.tag(),
                        scene.name(),
                        size.0,
                        size.1
                    );
                }
            }
        }
    }
}

/// Issue #432: changing density from Settings repaints the live view. Each
/// mode has at least one representative content rect that moves with Compact
/// and Spacious, while graph world/node geometry and fixed targets stay put.
#[test]
fn every_mode_content_rect_changes_with_density_live() {
    let desktop = WINDOW_SIZES[1];
    let phone = (360.0, 780.0);
    let cases = [
        (Scene::Editor, desktop, "editor"),
        (Scene::Read, desktop, "heading-0"),
        (Scene::Graph, desktop, "graph-info"),
        (Scene::Board, phone, "board-zoom-out"),
        (Scene::Kanban, desktop, "kanban-card-0-0"),
        (
            Scene::Settings(SettingsTab::Appearance),
            phone,
            "settings-language",
        ),
    ];
    for (scene, size, key) in cases {
        let (_vault, mut rt) = runtime(scene, size, Lang::EnUs);
        if matches!(scene, Scene::Graph) {
            for _ in 0..240 {
                rt.frame(1.0 / 60.0);
            }
        }
        let comfortable = presented_rect(&rt, key);
        let sidebar = maybe_rect(&rt, "sidebar");
        let phone_nav = maybe_rect(&rt, "phone-nav");
        let graph_world = maybe_rect(&rt, "graph-world");
        let graph_nodes = graph_node_rects(&rt);
        let board_target = maybe_rect(&rt, "board-zoom-out").map(|r| (r[2], r[3]));
        let density_height = maybe_rect(&rt, "settings-density/option0").map(|r| r[3]);
        if graph_world.is_some() {
            assert!(
                !graph_nodes.is_empty(),
                "{} drew no graph nodes to lock down",
                scene.name()
            );
        }

        let mut compact = [0.0; 4];
        let mut spacious = [0.0; 4];
        for density in [Density::Compact, Density::Spacious] {
            rt.update(|s, _| s.set_density(density));
            for _ in 0..24 {
                rt.frame(1.0 / 60.0);
            }
            let rect = presented_rect(&rt, key);
            if density == Density::Compact {
                compact = rect;
            } else {
                spacious = rect;
            }
            if let Some(before) = sidebar {
                assert!(
                    same(presented_rect(&rt, "sidebar"), before),
                    "{} sidebar moved under {density:?}",
                    scene.name()
                );
            }
            if let (Some(before), Some(now)) = (phone_nav, maybe_rect(&rt, "phone-nav")) {
                assert!(
                    same(now, before),
                    "{} phone-nav moved under {density:?}",
                    scene.name()
                );
            }
            if let Some(before) = graph_world {
                assert!(
                    same(presented_rect(&rt, "graph-world"), before),
                    "Graph world geometry changed under {density:?}"
                );
                let nodes = graph_node_rects(&rt);
                assert_eq!(
                    nodes.len(),
                    graph_nodes.len(),
                    "Graph node count changed under {density:?}"
                );
                for ((key_a, rect_a), (key_b, rect_b)) in graph_nodes.iter().zip(&nodes) {
                    assert_eq!(key_a, key_b, "Graph node keys changed under {density:?}");
                    assert!(
                        same(*rect_a, *rect_b),
                        "Graph node {key_a} moved under {density:?}: {rect_a:?} to {rect_b:?}"
                    );
                }
            }
            if let Some((width, height)) = board_target {
                let now = presented_rect(&rt, "board-zoom-out");
                assert!(
                    (now[2] - width).abs() <= TOLERANCE && (now[3] - height).abs() <= TOLERANCE,
                    "board-zoom-out target resized under {density:?}: {now:?}"
                );
            }
            if let Some(height) = density_height {
                let now = presented_rect(&rt, "settings-density/option0");
                assert!(
                    (now[3] - height).abs() <= TOLERANCE,
                    "density choice lost its target height under {density:?}: {now:?}"
                );
            }
        }
        assert!(
            !same(compact, spacious),
            "{} {key} did not move between Compact {compact:?} and Spacious {spacious:?}",
            scene.name()
        );
        assert!(
            !same(comfortable, spacious),
            "{} {key} did not move from Comfortable {comfortable:?} to Spacious {spacious:?}",
            scene.name()
        );
    }
}

/// Issue #483: density scales the internal padding and gaps of the chrome and
/// menus, not just the page bodies. Each density has the same fixed shell and
/// target geometry, while every measured gap and inset follows
/// `Density::spacing`.
#[test]
fn density_scales_chrome_inner_spacing_and_keeps_fixed_geometry() {
    let desktop = WINDOW_SIZES[1];
    let phone = (360.0, 780.0);

    // Desktop Editor: topbar, mode switch, status bar and the sidebar note row.
    let (_vault, mut rt) = runtime(Scene::Editor, desktop, Lang::EnUs);
    let mut samples = Vec::new();
    for density in Density::ALL {
        rt.update(|s, _| s.set_density(density));
        for _ in 0..24 {
            rt.frame(1.0 / 60.0);
        }
        let elements = rt.elements();
        let topbar = element_rect(&elements, "topbar");
        let sidebar_toggle = element_rect(&elements, "sidebar-toggle");
        let back = element_rect(&elements, "history-back");
        let forward = element_rect(&elements, "history-forward");
        let switch = element_rect(&elements, "mode-switch");
        let mode_editor_index = element_index(&elements, "mode-editor");
        let mode_editor = elements[mode_editor_index].rect;
        let mode_children = direct_children(&elements, mode_editor_index);
        let mode_text = mode_children
            .iter()
            .find(|child| child.role == "text" && child.text.is_some())
            .expect("the mode button's label");
        let mode_icon = mode_children
            .iter()
            .find(|child| child.role != "text" && child.text.is_none() && child.rect[2] > 0.0)
            .expect("the mode button's glyph");
        let status_bar = element_rect(&elements, "status-bar");
        let (indicator, _) = keyed_rect_with_prefix(&elements, "status-state-");
        let dot = element_rect(&elements, "status-dot");
        let status_text = element_rect(&elements, "status-text");
        let note_row_index = element_index(&elements, "note-row-0");
        let note_row = elements[note_row_index].rect;
        let note_children = direct_children(&elements, note_row_index);
        let note_dot = note_children.first().expect("the note row's dot").rect;
        let note_texts = text_descendants(&elements, note_row_index);
        assert!(
            note_texts.len() >= 2,
            "the note row draws a title and a subtitle"
        );
        let title = note_texts[0].rect;
        samples.push((
            density,
            sidebar_toggle[0] - topbar[0],
            forward[0] - (back[0] + back[2]),
            mode_editor[0] - switch[0],
            mode_text.rect[0] - (mode_icon.rect[0] + mode_icon.rect[2]),
            indicator[0] - status_bar[0],
            status_text[0] - (dot[0] + dot[2]),
            note_dot[0] - note_row[0],
            title[0] - (note_dot[0] + note_dot[2]),
            [
                topbar[3],
                back[2],
                back[3],
                switch[3],
                mode_editor[3],
                status_bar[3],
                note_row[3],
            ],
        ));
    }
    let fixed = samples[0].9;
    for sample in &samples {
        assert!(
            sample
                .9
                .iter()
                .zip(fixed.iter())
                .all(|(a, b)| (a - b).abs() <= 0.01),
            "fixed chrome geometry moved under {:?}: {:?} vs {:?}",
            sample.0,
            sample.9,
            fixed
        );
        assert!(
            (sample.9[0] - 58.0).abs() <= 0.5,
            "topbar height changed under {:?}: {}",
            sample.0,
            sample.9[0]
        );
        assert!(
            (sample.9[3] - 32.0).abs() <= 0.5 && (sample.9[4] - 26.0).abs() <= 0.5,
            "mode switch heights changed under {:?}: {:?}",
            sample.0,
            (&sample.9[3], &sample.9[4])
        );
        assert!(
            (sample.9[5] - 36.0).abs() <= 0.5,
            "status bar height changed under {:?}: {}",
            sample.0,
            sample.9[5]
        );
        assert!(
            (sample.9[6] - 48.0).abs() <= 0.5,
            "note row height changed under {:?}: {}",
            sample.0,
            sample.9[6]
        );
    }
    let names = [
        "topbar padding",
        "topbar gap",
        "mode switch padding",
        "mode button gap",
        "status bar padding",
        "status indicator gap",
        "note row inset",
        "note row inner gap",
    ];
    for (index, name) in names.iter().enumerate() {
        let values: Vec<f32> = samples
            .iter()
            .map(|sample| match index {
                0 => sample.1,
                1 => sample.2,
                2 => sample.3,
                3 => sample.4,
                4 => sample.5,
                5 => sample.6,
                6 => sample.7,
                _ => sample.8,
            })
            .collect();
        if index == 2 {
            // A base of 3 rounds to 3 for Compact and Comfortable; the
            // spacious step still grows and the mode button gap proves the
            // Compact/Comfortable difference below.
            assert!(
                values[0] <= values[1] && values[1] < values[2],
                "{name} did not grow into Spacious: {values:?}"
            );
        } else {
            assert!(
                values[0] < values[1] && values[1] < values[2],
                "{name} did not scale across Compact/Comfortable/Spacious: {values:?}"
            );
        }
    }
    for (density, sample) in samples.iter().map(|s| (s.0, s)) {
        assert!(
            (sample.3 - density.spacing(3.0)).abs() <= 0.1,
            "mode switch padding at {density:?}: {}",
            sample.3
        );
        assert!(
            (sample.4 - density.spacing(6.0)).abs() <= 0.1,
            "mode button gap at {density:?}: {}",
            sample.4
        );
        assert!(
            (sample.5 - density.spacing(20.0)).abs() <= 0.1,
            "status bar padding at {density:?}: {}",
            sample.5
        );
        assert!(
            (sample.6 - density.spacing(7.0)).abs() <= 0.1,
            "status indicator gap at {density:?}: {}",
            sample.6
        );
        assert!(
            (sample.7 - density.spacing(20.0)).abs() <= 0.1,
            "note row inset at {density:?}: {}",
            sample.7
        );
        assert!(
            (sample.8 - density.spacing(9.0)).abs() <= 0.1,
            "note row inner gap at {density:?}: {}",
            sample.8
        );
    }

    // Phone navigation: internal bar gap and button icon/label gap scale while
    // the 56/52 pt heights stay fixed.
    let (_vault, mut rt) = runtime(Scene::Editor, phone, Lang::EnUs);
    let mut phone_samples = Vec::new();
    for density in Density::ALL {
        rt.update(|s, _| s.set_density(density));
        for _ in 0..24 {
            rt.frame(1.0 / 60.0);
        }
        let elements = rt.elements();
        let nav = element_rect(&elements, "phone-nav");
        let button_index = element_index(&elements, "mode-editor");
        let button = elements[button_index].rect;
        let next = element_rect(&elements, "mode-preview");
        let children = direct_children(&elements, button_index);
        let text = children
            .iter()
            .find(|child| child.role == "text" && child.text.is_some())
            .expect("the mode button's label");
        let icon = children
            .iter()
            .find(|child| child.role != "text" && child.text.is_none() && child.rect[2] > 0.0)
            .expect("the mode button's glyph");
        phone_samples.push((
            density,
            next[0] - (button[0] + button[2]),
            text.rect[1] - (icon.rect[1] + icon.rect[3]),
            nav[3],
            button[3],
        ));
    }
    for sample in &phone_samples {
        assert!(
            (sample.3 - 56.0).abs() <= 0.5,
            "phone nav height changed under {:?}: {}",
            sample.0,
            sample.3
        );
        assert!(
            (sample.4 - 52.0).abs() <= 0.5,
            "phone nav button height changed under {:?}: {}",
            sample.0,
            sample.4
        );
    }
    assert!(
        phone_samples[0].1 < phone_samples[1].1 && phone_samples[1].1 < phone_samples[2].1,
        "phone nav bar gap did not scale: {:?}",
        phone_samples.iter().map(|s| s.1).collect::<Vec<_>>()
    );
    for (density, sample) in phone_samples.iter().map(|s| (s.0, s)) {
        assert!(
            (sample.1 - density.spacing(8.0)).abs() <= 0.1,
            "phone nav bar gap at {density:?}: {}",
            sample.1
        );
        assert!(
            (sample.2 - density.spacing(2.0)).abs() <= 0.25,
            "phone nav button gap at {density:?}: {}",
            sample.2
        );
    }

    // Palette row and inline context-menu row: inner insets scale, the 30 pt
    // menu row target does not.
    let (_vault, mut rt) = runtime(Scene::Palette, desktop, Lang::EnUs);
    let mut palette_offsets = Vec::new();
    for density in Density::ALL {
        rt.update(|s, _| s.set_density(density));
        for _ in 0..24 {
            rt.frame(1.0 / 60.0);
        }
        let elements = rt.elements();
        let row_index = element_index(&elements, "palette-item-0");
        let row = elements[row_index].rect;
        let text = text_descendants(&elements, row_index)
            .into_iter()
            .next()
            .expect("the palette row's title");
        palette_offsets.push((density, text.rect[0] - row[0]));
    }
    for density in Density::ALL {
        let palette = palette_offsets
            .iter()
            .find(|sample| sample.0 == density)
            .expect("palette sample");
        assert!(
            (palette.1 - (density.spacing(14.0) + 6.0 + density.spacing(10.0))).abs() <= 0.1,
            "palette row inset at {density:?}: {}",
            palette.1
        );
    }
    assert!(
        palette_offsets[0].1 < palette_offsets[1].1 && palette_offsets[1].1 < palette_offsets[2].1
    );

    let (_vault, mut rt) = runtime(Scene::Editor, desktop, Lang::EnUs);
    rt.update(|s, _| s.open_note_menu(0, 120.0, 120.0));
    for _ in 0..12 {
        rt.frame(1.0 / 60.0);
    }
    let mut menu_samples = Vec::new();
    for density in Density::ALL {
        rt.update(|s, _| s.set_density(density));
        for _ in 0..24 {
            rt.frame(1.0 / 60.0);
        }
        let elements = rt.elements();
        let menu = element_rect(&elements, "context-menu");
        let row_index = element_index(&elements, "menu-rename");
        let row = elements[row_index].rect;
        let text = text_descendants(&elements, row_index)
            .into_iter()
            .next()
            .expect("the menu row's label");
        menu_samples.push((density, row[0] - menu[0], text.rect[0] - row[0], row[3]));
    }
    for (density, sample) in menu_samples.iter().map(|s| (s.0, s)) {
        assert!(
            (sample.1 - density.spacing(20.0)).abs() <= 0.1,
            "context-menu left inset at {density:?}: {}",
            sample.1
        );
        assert!(
            (sample.2 - density.spacing(10.0)).abs() <= 0.1,
            "context-menu row inset at {density:?}: {}",
            sample.2
        );
        assert!(
            (sample.3 - 30.0).abs() <= 0.5,
            "context-menu row height moved under {density:?}: {}",
            sample.3
        );
    }

    // The 200% text sweep stays clean for every density on the surfaces whose
    // chrome spacing changed here.
    for density in Density::ALL {
        for (scene, size) in [(Scene::Editor, desktop), (Scene::Palette, desktop)] {
            let rt = runtime_200pct(scene, size, Lang::EnUs, density);
            let found = clipped_text(&rt.elements(), size);
            assert!(
                found.is_empty(),
                "[{}] 200% {density:?} {}",
                scene.name(),
                report(scene, size, &found)
            );
        }
    }
}

/// Issue #499: Compact is materially denser than Comfortable in the note
/// editor's Write/Read page padding and in the Notes list, while the fixed
/// reading widths, 48 pt note row target and shell geometry stay put.
#[test]
fn compact_is_materially_denser_in_note_editor_and_notes_list() {
    assert_eq!(Density::Compact.scale(), 0.65);
    assert_eq!(Density::Comfortable.scale(), 1.0);
    assert_eq!(Density::Spacious.scale(), 1.2);
    assert!((Density::Compact.spacing(52.0) - 33.8).abs() < 1e-3);
    assert!((Density::Compact.spacing(36.0) - 23.4).abs() < 1e-3);

    // Wide enough for both fixed reading widths to bind, so the test asserts
    // they do not change with density.
    let wide = (1600.0, 900.0);

    // Write (Editor) plus the Notes list in the same desktop frame.
    let (_vault, mut rt) = runtime(Scene::Editor, wide, Lang::EnUs);
    let measure_editor = |rt: &Runtime<State>| {
        let elements = rt.elements();
        let row_index = element_index(&elements, "note-row-0");
        let row = elements[row_index].rect;
        let dot = direct_children(&elements, row_index)
            .first()
            .expect("the note row's dot")
            .rect;
        let texts = text_descendants(&elements, row_index);
        assert!(
            texts.len() >= 2,
            "the note row draws a title and a subtitle"
        );
        let title = texts[0].rect;
        let row1 = element_rect(&elements, "note-row-1");
        let body = element_rect(&elements, "editor-body");
        let editor = element_rect(&elements, "editor");
        (
            row[3],
            dot[0] - row[0],
            title[0] - (dot[0] + dot[2]),
            row1[1] - (row[1] + row[3]),
            editor[0] - body[0],
            editor[1] - body[1],
            body[2],
            editor[2],
            element_rect(&elements, "sidebar"),
            element_rect(&elements, "topbar"),
        )
    };
    let comfortable = measure_editor(&rt);
    rt.update(|s, _| s.set_density(Density::Compact));
    for _ in 0..24 {
        rt.frame(1.0 / 60.0);
    }
    let compact = measure_editor(&rt);

    // Notes list: same 48 pt row target, visibly tighter insets and rhythm.
    assert!(
        (comfortable.0 - 48.0).abs() <= 0.5,
        "Comfortable note row height: {}",
        comfortable.0
    );
    assert!(
        (compact.0 - comfortable.0).abs() <= 0.01,
        "Compact note row height changed: {} vs {}",
        compact.0,
        comfortable.0
    );
    assert!(
        (comfortable.1 - 20.0).abs() <= 0.1,
        "Comfortable note row inset: {}",
        comfortable.1
    );
    assert!(
        (compact.1 - Density::Compact.spacing(20.0)).abs() <= 0.1,
        "Compact note row inset: {}",
        compact.1
    );
    assert!(
        compact.1 <= comfortable.1 * 0.75,
        "Compact note row inset is not materially tighter: {} vs {}",
        compact.1,
        comfortable.1
    );
    assert!(
        (comfortable.2 - 9.0).abs() <= 0.1,
        "Comfortable note row inner gap: {}",
        comfortable.2
    );
    assert!(
        (compact.2 - Density::Compact.spacing(9.0)).abs() <= 0.1,
        "Compact note row inner gap: {}",
        compact.2
    );
    assert!(
        compact.2 <= comfortable.2 * 0.75,
        "Compact note row inner gap is not materially tighter: {} vs {}",
        compact.2,
        comfortable.2
    );
    assert!(
        (comfortable.3 - 2.0).abs() <= 0.25,
        "Comfortable list gap: {}",
        comfortable.3
    );
    assert!(
        (compact.3 - Density::Compact.spacing(2.0)).abs() <= 0.25,
        "Compact list gap: {}",
        compact.3
    );
    assert!(
        compact.3 <= comfortable.3 * 0.75,
        "Compact list gap is not materially tighter: {} vs {}",
        compact.3,
        comfortable.3
    );

    // Write page: gutter and top padding shrink; the 780 pt reading width
    // stays fixed and the editor content widens.
    assert!(
        (comfortable.6 - 780.0).abs() <= 0.5,
        "Comfortable Write reading width: {}",
        comfortable.6
    );
    assert!(
        (compact.6 - 780.0).abs() <= 0.5,
        "Compact Write reading width changed: {}",
        compact.6
    );
    assert!(
        (comfortable.4 - 52.0).abs() <= 0.5,
        "Comfortable Write gutter: {}",
        comfortable.4
    );
    assert!(
        (compact.4 - Density::Compact.spacing(52.0)).abs() <= 0.5,
        "Compact Write gutter: {}",
        compact.4
    );
    assert!(
        compact.4 <= comfortable.4 * 0.7,
        "Compact Write gutter is not materially tighter: {} vs {}",
        compact.4,
        comfortable.4
    );
    assert!(
        (comfortable.5 - 36.0).abs() <= 0.5,
        "Comfortable Write top padding: {}",
        comfortable.5
    );
    assert!(
        (compact.5 - Density::Compact.spacing(36.0)).abs() <= 0.5,
        "Compact Write top padding: {}",
        compact.5
    );
    assert!(
        compact.5 <= comfortable.5 * 0.7,
        "Compact Write top padding is not materially tighter: {} vs {}",
        compact.5,
        comfortable.5
    );
    assert!(
        compact.7 > comfortable.7 + 20.0,
        "Compact editor content did not widen: {} vs {}",
        compact.7,
        comfortable.7
    );
    assert!(
        same(compact.8, comfortable.8),
        "the sidebar moved under Compact: {:?} vs {:?}",
        compact.8,
        comfortable.8
    );
    assert!(
        same(compact.9, comfortable.9),
        "the topbar moved under Compact: {:?} vs {:?}",
        compact.9,
        comfortable.9
    );

    // Read page: the heading's shift matches the padding change exactly, which
    // also keeps the centered 744 pt reading column's width fixed.
    let (_vault, mut rt) = runtime(Scene::Read, wide, Lang::EnUs);
    let measure_read = |rt: &Runtime<State>| {
        let elements = rt.elements();
        element_rect(&elements, "heading-0")
    };
    let comfortable = measure_read(&rt);
    rt.update(|s, _| s.set_density(Density::Compact));
    for _ in 0..24 {
        rt.frame(1.0 / 60.0);
    }
    let compact = measure_read(&rt);
    let gutter_shrink = comfortable[0] - compact[0];
    let top_shrink = comfortable[1] - compact[1];
    let expected_gutter = 52.0 - Density::Compact.spacing(52.0);
    let expected_top = 36.0 - Density::Compact.spacing(36.0);
    assert!(
        (gutter_shrink - expected_gutter).abs() <= 0.6 && gutter_shrink >= 15.0,
        "Read gutter did not shrink by the Compact padding: {gutter_shrink} vs {expected_gutter}"
    );
    assert!(
        (top_shrink - expected_top).abs() <= 0.6 && top_shrink >= 10.0,
        "Read top padding did not shrink by the Compact padding: {top_shrink} vs {expected_top}"
    );
}

/// The same clips, at the 200% system text scale the OS accessibility setting
/// reaches. `scale_type` scales every named role, so any call site that
/// re-applied a literal line height would keep the 100% value and squeeze the
/// glyphs: this asserts both that nothing is clipped and that every drawn line
/// is at least as tall as its font.
fn runtime_200pct(scene: Scene, size: (f32, f32), lang: Lang, density: Density) -> Runtime<State> {
    let (_vault, mut rt) = runtime_with_density(scene, size, lang, density);
    rt.set_system_text_scale(2.0);
    for _ in 0..12 {
        rt.frame(1.0 / 60.0);
    }
    rt
}

fn clip_signature(found: &[Clipped]) -> Vec<(String, Option<String>, &'static str)> {
    let mut rows: Vec<_> = found
        .iter()
        .map(|f| (f.text.clone(), f.key.clone(), f.why))
        .collect();
    rows.sort();
    rows
}

fn assert_density_clips(
    scene: Scene,
    size: (f32, f32),
    lang: Lang,
    density: Density,
    found: &[Clipped],
) {
    // Read, Kanban, Graph and Board join this sweep with the density work.
    // Their 200% chrome can already be wider than a small canvas at
    // Comfortable, so those scenes must not gain clips under another density.
    if matches!(
        scene,
        Scene::Read | Scene::Kanban | Scene::Graph | Scene::Board
    ) {
        if density != Density::Comfortable {
            let base = runtime_200pct(scene, size, lang, Density::Comfortable);
            let baseline = clipped_text(&base.elements(), size);
            assert_eq!(
                clip_signature(found),
                clip_signature(&baseline),
                "[{}] 200% {density:?} {} changed its clipped text: {:?} vs {:?}",
                lang.tag(),
                scene.name(),
                clip_signature(found),
                clip_signature(&baseline)
            );
        }
    } else {
        assert!(
            found.is_empty(),
            "[{}] 200% {density:?} {}",
            lang.tag(),
            report(scene, size, found)
        );
    }
}

fn check_200pct_case(scene: Scene, size: (f32, f32), lang: Lang, density: Density) {
    let rt = runtime_200pct(scene, size, lang, density);
    let elements = rt.elements();
    let found = clipped_text(&elements, size);
    assert_density_clips(scene, size, lang, density, &found);
    let cramped: Vec<String> = elements
        .iter()
        .filter_map(|e| {
            let key = e.key.as_deref()?;
            // The named roles whose call sites used to re-apply a literal line
            // height: topbar ui_medium on 20, editor body on 25, caption on 16.
            if !matches!(key, "topbar-title" | "editor" | "lock-prompt-note") {
                return None;
            }
            let style = e.text_style.as_ref()?;
            (style.line_height < style.size - TOLERANCE).then(|| {
                format!(
                    "{key} size={} line={} rect={:?}",
                    style.size, style.line_height, e.rect
                )
            })
        })
        .collect();
    assert!(
        cramped.is_empty(),
        "[{}] 200% {density:?} {} at {}×{} has {}/{:?} text lines shorter than their glyphs",
        lang.tag(),
        scene.name(),
        size.0,
        size.1,
        cramped.len(),
        cramped
    );
    assert!(
        elements
            .iter()
            .any(|e| e.key.as_deref() == Some("topbar-title") && e.text_style.is_some())
            || !matches!(scene, Scene::Editor | Scene::LockPrompt),
        "[{}] 200% {density:?} {} drew no title to check",
        lang.tag(),
        scene.name()
    );
    let required = match scene {
        Scene::Editor => Some("editor"),
        Scene::LockPrompt => Some("lock-prompt-note"),
        _ => None,
    };
    if let Some(key) = required {
        assert!(
            elements
                .iter()
                .any(|e| e.key.as_deref() == Some(key) && e.text_style.is_some()),
            "[{}] 200% {density:?} {} drew no {key} to check",
            lang.tag(),
            scene.name()
        );
    }
}

#[test]
fn every_copy_heavy_screen_fits_its_clips_at_200_percent_text() {
    let scenes = [
        Scene::Editor,
        Scene::Read,
        Scene::Help,
        Scene::Palette,
        Scene::Kanban,
        Scene::Graph,
        Scene::Board,
        Scene::Settings(SettingsTab::Vaults),
        Scene::Settings(SettingsTab::Editor),
        Scene::Settings(SettingsTab::Appearance),
        Scene::Settings(SettingsTab::Sync),
        Scene::LockPrompt,
    ];
    // #461: Appearance was excluded while #459/#460 were open; its phone
    // widths join this sweep now that the header, language trigger and theme
    // segments keep their targets at 200%.
    let runs: Vec<(Scene, (f32, f32))> = scenes
        .iter()
        .flat_map(|scene| WINDOW_SIZES.iter().map(move |size| (*scene, *size)))
        .chain(
            PHONE_SIZES
                .iter()
                .map(|size| (Scene::Settings(SettingsTab::Appearance), *size)),
        )
        .collect();
    for lang in [Lang::EnUs, Lang::Pseudo] {
        for density in Density::ALL {
            for &(scene, size) in &runs {
                check_200pct_case(scene, size, lang, density);
            }
        }
    }
}

/// Issue #516: Read's headings form a clear descending hierarchy above the
/// body, H4 keeps the primary text colour instead of Rune's muted default, and
/// long headings wrap cleanly at phone widths.
#[test]
fn read_headings_descend_above_body_and_stay_unclipped_on_phones() {
    const NOTE: &str = "\
# Chapter heading that wraps across lines on a phone

## Section heading that wraps across lines on a phone

### Subsection heading that wraps across lines on a phone

#### Detail heading that wraps across lines on a phone

Body paragraph for the size baseline.
";
    for size in PHONE_SIZES {
        let vault = TempVault::new(&[("Headings.md", NOTE)]);
        let state = State::with_settings(
            vault.path().to_path_buf(),
            unique_dir("state"),
            unique_dir("config"),
            Settings {
                theme: ThemeMode::Dark,
                ..Settings::default()
            },
        );
        let mut rt = Runtime::new(state, view, size, Env::new(true, 1.0));
        rt.poll = Some(poll);
        rt.on_key = Some(on_key);
        rt.frame(0.0);
        let id = rt.state.vault.resolve("Headings").expect("Headings note");
        rt.update(move |s, _| {
            s.load_note(id, false);
            s.set_mode(Mode::Preview);
        });
        for _ in 0..12 {
            rt.frame(1.0 / 60.0);
        }
        let elements = rt.elements();
        let found = clipped_text(&elements, size);
        assert!(
            found.is_empty(),
            "Read at {}×{} clips heading text: {}",
            size.0,
            size.1,
            report(Scene::Read, size, &found)
        );

        let heading = |level: u32| {
            elements
                .iter()
                .find(|e| !e.exiting && e.role == "heading" && e.level == Some(level))
                .unwrap_or_else(|| panic!("missing H{level} at {size:?}"))
        };
        let body = elements
            .iter()
            .find(|e| {
                !e.exiting
                    && e.text
                        .as_deref()
                        .is_some_and(|text| text.contains("Body paragraph"))
            })
            .expect("body paragraph");
        let body_size = body.text_style.as_ref().expect("body style").size;
        let body_ink = body.text_color.expect("body ink");
        let mut sizes = Vec::new();
        for level in 1..=4 {
            let heading = heading(level);
            let style = heading.text_style.as_ref().expect("heading style");
            assert!(
                style.size > body_size,
                "H{level} size {} is not larger than the {body_size} pt body at {size:?}",
                style.size
            );
            assert!(
                style.line_height >= style.size,
                "H{level} line height {} is shorter than its {} pt text at {size:?}",
                style.line_height,
                style.size
            );
            assert_eq!(
                heading.text_color,
                Some(body_ink),
                "H{level} should use the primary text colour, not muted"
            );
            sizes.push(style.size);
        }
        assert!(
            sizes.windows(2).all(|pair| pair[0] > pair[1]),
            "heading sizes must descend H1 > H2 > H3 > H4 at {size:?}, got {sizes:?}"
        );
    }
}

/// The check bites: the same long text is reported when a clipping parent is
/// too narrow, and passes when it is not clipped.
#[test]
fn a_deliberately_clipped_text_is_reported() {
    fn clipped_view(_: &(), _: &mut Cx<()>) -> El {
        col().w_full().h_full().child(
            col()
                .key("clip-box")
                .w(150.0)
                .h(28.0)
                .fill(Color::BLACK)
                .clip_soft(0.0)
                .child(text("This sentence is deliberately much too long for its box").wrap()),
        )
    }
    fn open_view(_: &(), _: &mut Cx<()>) -> El {
        col().w_full().h_full().child(
            col()
                .key("clip-box")
                .w(150.0)
                .h(28.0)
                .fill(Color::BLACK)
                .child(text("This sentence is deliberately much too long for its box").wrap()),
        )
    }

    let mut clipped = Runtime::new((), clipped_view, (300.0, 200.0), Env::new(true, 1.0));
    clipped.frame(0.0);
    let found = clipped_text(&clipped.elements(), (300.0, 200.0));
    assert!(
        found
            .iter()
            .any(|finding| finding.text.contains("deliberately")),
        "a too-narrow clip must be reported, got {found:?}"
    );

    let mut open = Runtime::new((), open_view, (300.0, 200.0), Env::new(true, 1.0));
    open.frame(0.0);
    let found = clipped_text(&open.elements(), (300.0, 200.0));
    assert!(
        !found
            .iter()
            .any(|finding| finding.text.contains("deliberately")),
        "unclipped text is not a finding, got {found:?}"
    );
}
