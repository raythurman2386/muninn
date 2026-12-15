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
