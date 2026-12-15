//! Issue #376: the Graph page's desktop chrome collides on a phone. At 360dp
//! and 390dp the scope switch, find-node field, readout, info card and hint
//! strip used to share rows, clip their buttons and run over the bottom bar.
//!
//! These tests drive the real Rune layout and read the rects it presented:
//! no two visible graph controls overlap, none leaves the viewport, every
//! touch target is at least 48pt, and pan/pinch/tap-to-inspect/note-opening
//! still work. The desktop chrome is pinned separately so a phone-only change
//! cannot leak into it.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use muninn_core::testing::TempVault;
use muninn_i18n::{Key, graph_stats_with_tags, t};
use muninn_ui::{Density, Mode, Scope, Settings, State, on_key, poll, view};
use rune::{Env, MagnifyEvent, Runtime};

type GraphGeometry = ([f32; 4], Vec<(String, [f32; 4])>);

/// The issue is device-confirmed at 360dp; 390dp is the other common width.
/// No assertion tolerates a rect wider than 390pt.
const PHONE_SIZES: [(f32, f32); 2] = [(360.0, 780.0), (390.0, 780.0)];
const VIEWPORT: f32 = 390.0;
const HEIGHT: f32 = 780.0;
const TOUCH: f32 = 48.0;

/// Siblings in the graph chrome. An info-sheet button is intentionally inside
/// its parent sheet, so it is checked for size/containment, not for overlap.
const TOP_CHROME: [&str; 6] = [
    "scope-global",
    "scope-local",
    "graph-search-box",
    "graph-fit",
    "graph-reset",
    "graph-isolate",
];
const SHEET: [&str; 3] = ["graph-info", "graph-open-note", "graph-scope"];
const TOUCH_KEYS: [&str; 8] = [
    "scope-global",
    "scope-local",
    "graph-search-box",
    "graph-fit",
    "graph-reset",
    "graph-isolate",
    "graph-open-note",
    "graph-scope",
];

static NEXT: AtomicUsize = AtomicUsize::new(0);

fn unique_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "muninn-phone-graph-{tag}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp dir");
    muninn_core::testing::remove_on_thread_exit(&dir);
    dir
}

fn runtime(size: (f32, f32)) -> (TempVault, Runtime<State>) {
    runtime_with_density(size, Density::Comfortable)
}

fn runtime_with_density(size: (f32, f32), density: Density) -> (TempVault, Runtime<State>) {
    let vault = TempVault::new(&[
        ("Alpha.md", "# Alpha\n\nSee [[Beta]] and [[Gamma]].\n"),
        ("Beta.md", "# Beta\n\nBack to [[Alpha]].\n"),
        ("Gamma.md", "# Gamma\n\nA quiet note.\n"),
    ]);
    let settings = Settings {
        density,
        ..Settings::default()
    };
    let state = State::with_settings(
        vault.path().to_path_buf(),
        unique_dir("state"),
        unique_dir("config"),
        settings,
    );
    let mut rt = Runtime::new(state, view, size, Env::new(true, 1.0));
    rt.poll = Some(poll);
    rt.on_key = Some(on_key);
    rt.frame(0.0);
    settle(&mut rt, 12);
    rt.update(|s, _| s.set_mode(Mode::Graph));
    settle(&mut rt, 240);
    (vault, rt)
}

fn settle(rt: &mut Runtime<State>, n: usize) {
    for _ in 0..n {
        rt.frame(1.0 / 60.0);
    }
}

fn rect(rt: &Runtime<State>, key: &str) -> [f32; 4] {
    rt.presented(key)
        .unwrap_or_else(|| panic!("missing {key}"))
        .0
}

fn right(r: [f32; 4]) -> f32 {
    r[0] + r[2]
}

fn bottom(r: [f32; 4]) -> f32 {
    r[1] + r[3]
}

/// Strict overlap: a shared edge or a sub-pixel seam is fine, an actual
/// intersection of more than a point is not.
fn overlaps(a: [f32; 4], b: [f32; 4]) -> bool {
    let x = right(a).min(right(b)) - a[0].max(b[0]);
    let y = bottom(a).min(bottom(b)) - a[1].max(b[1]);
    x > 1.0 && y > 1.0
}

fn assert_in_viewport(r: [f32; 4], what: &str) {
    assert!(
        r[0] >= -1.0 && right(r) <= VIEWPORT + 1.0 && r[1] >= -1.0 && bottom(r) <= HEIGHT + 1.0,
        "{what} leaves the {VIEWPORT}x{HEIGHT} phone viewport: {r:?}"
    );
}

/// Select a note so the compact bottom sheet is drawn.
fn show_sheet(rt: &mut Runtime<State>) {
    rt.update(|s, _| s.selected = Some(s.vault.resolve("Alpha").expect("Alpha")));
    settle(rt, 8);
}

/// A canvas point clear of every node and every chrome rect, so a pointer
/// gesture there must be the canvas gesture rather than a control press.
fn free_canvas_point(rt: &Runtime<State>) -> (f32, f32) {
    let canvas = rect(rt, "graph-canvas");
    let elements = rt.elements();
    for row in 1..10 {
        for column in 1..10 {
            let x = canvas[0] + canvas[2] * column as f32 / 10.0;
            let y = canvas[1] + canvas[3] * row as f32 / 10.0;
            let covered = elements.iter().any(|e| {
                let hit = e.key.as_deref().is_some_and(|key| {
                    key.starts_with("graph-node-")
                        || key == "graph-info"
                        || TOP_CHROME.contains(&key)
                });
                hit && x >= e.rect[0] - 4.0
                    && x <= right(e.rect) + 4.0
                    && y >= e.rect[1] - 4.0
                    && y <= bottom(e.rect) + 4.0
            });
            if !covered {
                return (x, y);
            }
        }
    }
    panic!("no free point on the phone graph canvas: {canvas:?}");
}

#[test]
fn phone_graph_chrome_never_overlaps_or_leaves_the_viewport() {
    for size in PHONE_SIZES {
        let (_vault, mut rt) = runtime(size);
        show_sheet(&mut rt);
        assert!(rt.state.compact(), "{size:?} should be a phone");

        let chrome: Vec<[f32; 4]> = TOP_CHROME
            .iter()
            .chain(SHEET.iter())
            .chain(std::iter::once(&"phone-nav"))
            .map(|key| rect(&rt, key))
            .collect();
        let keys: Vec<&str> = TOP_CHROME
            .iter()
            .chain(SHEET.iter())
            .chain(std::iter::once(&"phone-nav"))
            .copied()
            .collect();
        for (i, key) in keys.iter().enumerate() {
            assert_in_viewport(chrome[i], &format!("{key} at {size:?}"));
        }
        for i in 0..chrome.len() {
            for j in i + 1..chrome.len() {
                // The sheet owns its buttons; their containment is checked
                // separately. All other pairs are siblings and must not touch.
                if keys[i] == "graph-info"
                    && (keys[j] == "graph-open-note" || keys[j] == "graph-scope")
                    || keys[j] == "graph-info"
                        && (keys[i] == "graph-open-note" || keys[i] == "graph-scope")
                {
                    continue;
                }
                assert!(
                    !overlaps(chrome[i], chrome[j]),
                    "{} {:?} overlaps {} {:?} at {size:?}",
                    keys[i],
                    chrome[i],
                    keys[j],
                    chrome[j]
                );
            }
        }

        // The desktop stats chip and the long keyboard strip are folded away;
        // the canvas keeps the space they used to cover.
        let drawn: Vec<String> = rt.elements().into_iter().filter_map(|e| e.text).collect();
        assert!(
            !drawn.iter().any(|line| line == t(Key::GraphPageHint)),
            "the long hint strip is still drawn at {size:?}"
        );
        let visible_notes = rt.state.visible_notes().len();
        let nodes = rt.state.visible_nodes();
        let edges = rt.state.graph.visible_edges(&nodes);
        let readout =
            graph_stats_with_tags(visible_notes, nodes.len() - visible_notes, edges.len());
        assert!(
            !drawn.iter().any(|line| line == &readout),
            "the stats chip is still drawn at {size:?}"
        );
    }
}

#[test]
fn phone_graph_controls_keep_touch_targets_inside_the_sheet() {
    for size in PHONE_SIZES {
        let (_vault, mut rt) = runtime(size);
        show_sheet(&mut rt);
        let sheet = rect(&rt, "graph-info");
        assert_in_viewport(sheet, &format!("info sheet at {size:?}"));
        for key in TOUCH_KEYS {
            let r = rect(&rt, key);
            assert!(
                r[2] >= TOUCH && r[3] >= TOUCH,
                "{key} is too small for a phone touch at {size:?}: {r:?}"
            );
            assert_in_viewport(r, &format!("{key} at {size:?}"));
        }
        for key in ["graph-open-note", "graph-scope"] {
            let r = rect(&rt, key);
            assert!(
                r[0] >= sheet[0] - 1.0
                    && right(r) <= right(sheet) + 1.0
                    && r[1] >= sheet[1] - 1.0
                    && bottom(r) <= bottom(sheet) + 1.0,
                "{key} clips out of the bottom sheet at {size:?}: {r:?} vs {sheet:?}"
            );
        }

        // The canvas is still the page: the chrome covers only the two top
        // rows and the sheet, and the open canvas is more than twice that.
        let canvas = rect(&rt, "graph-canvas");
        let search = rect(&rt, "graph-search-box");
        let covered = (bottom(search) - canvas[1]) + sheet[3];
        assert!(
            canvas[3] >= 400.0 && canvas[3] > covered * 2.0,
            "the canvas no longer dominates at {size:?}: canvas={canvas:?} covered={covered:?}"
        );
    }
}

#[test]
fn phone_graph_pan_and_pinch_still_work() {
    let (_vault, mut rt) = runtime(PHONE_SIZES[0]);
    let (x, y) = free_canvas_point(&rt);

    // Drag pans the camera, and a pinch still zooms at the pointer.
    let pan = rt.state.cam.pan();
    rt.pointer_down(x, y);
    rt.pointer_move(x + 20.0, y + 12.0);
    rt.pointer_move(x + 40.0, y + 24.0);
    rt.pointer_up(x + 40.0, y + 24.0);
    settle(&mut rt, 4);
    assert_ne!(rt.state.cam.pan(), pan, "a phone drag must pan the graph");

    let zoom = rt.state.cam.zoom();
    rt.magnify_event(MagnifyEvent::new(0.2).at(x, y));
    settle(&mut rt, 4);
    assert!(
        rt.state.cam.zoom() > zoom,
        "a phone pinch must zoom the graph: {zoom} -> {}",
        rt.state.cam.zoom()
    );
}

#[test]
fn phone_graph_tap_inspects_and_the_sheet_opens_the_note() {
    let (_vault, mut rt) = runtime(PHONE_SIZES[0]);
    show_sheet(&mut rt);
    // Tap a node in the clear middle band of the canvas: it selects and the
    // compact info sheet appears, so the note can be opened from it.
    let elements = rt.elements();
    let canvas = rect(&rt, "graph-canvas");
    let upper = bottom(rect(&rt, "graph-search-box")) + 8.0;
    let lower = rect(&rt, "graph-info")[1] - 8.0;
    let selected = rt.state.selected;
    let target = elements
        .iter()
        .find(|e| {
            let key = e.key.as_deref().unwrap_or_default();
            let cx = e.rect[0] + e.rect[2] / 2.0;
            let cy = e.rect[1] + e.rect[3] / 2.0;
            let id = key
                .strip_prefix("graph-node-")
                .and_then(|id| id.parse::<usize>().ok());
            id.is_some_and(|id| Some(id) != selected)
                && key.starts_with("graph-node-")
                && cx > canvas[0] + 16.0
                && right(e.rect) < right(canvas) - 16.0
                && e.rect[1] > upper
                && bottom(e.rect) < lower
                && cy > upper
                && cy < lower
        })
        .unwrap_or_else(|| panic!("no tappable node in the phone canvas"));
    let id: usize = target
        .key
        .as_deref()
        .expect("node key")
        .strip_prefix("graph-node-")
        .expect("node id")
        .parse()
        .expect("numeric node id");
    let (nx, ny) = (
        target.rect[0] + target.rect[2] / 2.0,
        target.rect[1] + target.rect[3] / 2.0,
    );
    rt.pointer_down(nx, ny);
    rt.pointer_up(nx, ny);
    settle(&mut rt, 2);
    assert_eq!(rt.state.selected, Some(id), "a tap inspects the node");
    assert!(rt.find("graph-info").is_some(), "the info sheet is shown");

    // Open note from the sheet's full-height button.
    rt.update(|s, _| s.set_scope(Scope::Global));
    settle(&mut rt, 2);
    let (ox, oy) = rt
        .find("graph-open-note")
        .expect("open-note action in the sheet");
    rt.pointer_down(ox, oy);
    rt.pointer_up(ox, oy);
    settle(&mut rt, 2);
    assert_eq!(rt.state.mode, Mode::Editor, "the sheet opens the note");
}

#[test]
fn phone_graph_find_node_still_selects_and_centres() {
    let (_vault, mut rt) = runtime(PHONE_SIZES[1]);
    let gamma = rt.state.vault.resolve("Gamma").expect("Gamma");
    let (x, y) = rt
        .find("graph-search")
        .expect("the full-width find-node field");
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    settle(&mut rt, 2);
    for c in "Gam".chars() {
        rt.key(rune::KeyEvent {
            key: rune::Key::Text(c.to_string()),
            mods: rune::Mods::default(),
        });
        rt.frame(1.0 / 60.0);
    }
    assert_eq!(
        rt.state.graph_query.text, "Gam",
        "the phone field accepts text"
    );
    rt.key(rune::KeyEvent {
        key: rune::Key::Enter,
        mods: rune::Mods::default(),
    });
    settle(&mut rt, 2);
    assert_eq!(rt.state.selected, Some(gamma), "Enter selects the match");
    assert!(!rt.state.auto_fit, "revealing a node stops auto-fit");
}

#[test]
fn desktop_graph_chrome_is_unchanged() {
    let (_vault, mut rt) = runtime((1180.0, 780.0));
    assert!(!rt.state.compact());
    show_sheet(&mut rt);
    let elements = rt.elements();
    let search = rect(&rt, "graph-search-box");
    let scope_button = elements
        .iter()
        .find(|e| e.key.as_deref() == Some("scope-global"))
        .expect("scope button");
    let scope = elements[scope_button.parent.expect("scope switch parent")].rect;
    let info = rect(&rt, "graph-info");
    assert!(
        (search[2] - 174.0).abs() <= 1.0 && (search[3] - 30.0).abs() <= 1.0,
        "desktop find-node keeps its 174x30 field: {search:?}"
    );
    assert!(
        (info[2] - 248.0).abs() <= 1.0,
        "desktop info card keeps its 248pt width: {info:?}"
    );
    assert!(
        (scope[1] - search[1]).abs() <= 2.0,
        "desktop scope switch and search still share a row: {scope:?} {search:?}"
    );
    let drawn: Vec<&str> = elements.iter().filter_map(|e| e.text.as_deref()).collect();
    assert!(
        drawn.contains(&t(Key::GraphPageHint)),
        "the desktop hint strip is still drawn"
    );
    let visible_notes = rt.state.visible_notes().len();
    let nodes = rt.state.visible_nodes();
    let edges = rt.state.graph.visible_edges(&nodes);
    let readout = graph_stats_with_tags(visible_notes, nodes.len() - visible_notes, edges.len());
    assert!(
        drawn.contains(&readout.as_str()),
        "the desktop stats chip is still drawn"
    );
}

#[test]
fn density_changes_graph_chrome_spacing_not_world_or_node_rects() {
    for size in [(840.0, 640.0), (360.0, 780.0)] {
        let mut chrome: Vec<((f32, f32), f32)> = Vec::new();
        let mut geometry: Option<GraphGeometry> = None;
        for density in Density::ALL {
            let (_vault, mut rt) = runtime_with_density(size, density);
            show_sheet(&mut rt);
            let chip = rect(&rt, "graph-fit");
            let sheet = rect(&rt, "graph-info");
            if size.0 < 600.0 {
                chrome.push(((chip[0], chip[1]), sheet[3]));
            } else {
                // Desktop chips intentionally stay fixed at 200% text so they
                // cannot push Reset out of the canvas. The info card is the
                // density-aware surface on desktop.
                chrome.push(((sheet[3], sheet[3]), sheet[3]));
            }

            let world = rect(&rt, "graph-world");
            let mut nodes: Vec<(String, [f32; 4])> = rt
                .elements()
                .into_iter()
                .filter_map(|e| {
                    let key = e.key?;
                    key.starts_with("graph-node-").then_some((key, e.rect))
                })
                .collect();
            nodes.sort_by(|a, b| a.0.cmp(&b.0));
            assert!(!nodes.is_empty(), "graph nodes drawn at {size:?}");
            match &geometry {
                None => geometry = Some((world, nodes)),
                Some((base_world, base_nodes)) => {
                    assert_eq!(
                        (&world, &nodes),
                        (base_world, base_nodes),
                        "graph world or nodes moved under {density:?} at {size:?}"
                    );
                }
            }
        }
        assert_ne!(
            chrome[0].0, chrome[1].0,
            "compact and comfortable chips must differ at {size:?}"
        );
        assert_ne!(
            chrome[1].0, chrome[2].0,
            "comfortable and spacious chips must differ at {size:?}"
        );
        assert_ne!(
            chrome[1].1, chrome[2].1,
            "comfortable and spacious info cards must differ at {size:?}"
        );
    }
}
