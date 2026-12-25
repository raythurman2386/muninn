//! #429: reduced motion must settle the graph, not leave its seed spiral.
//!
//! [`muninn_graph::Graph`] seeds nodes on a golden-angle spiral about 27 pt
//! apart, while the drawn cards are up to 160×45 pt. Freezing the seeds under
//! reduced motion therefore stacked cards on each other (the reported 25
//! overlapping pairs). The reduced-motion path now runs the identical settle in
//! quiet batches, so this test drives the real Rune layout with the sample
//! vault (18 notes, 2 tags), Welcome selected, at two desktop sizes, with and
//! without reduced motion, and reads the footprint the frame actually draws.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use muninn_core::testing::{TempVault, remove_on_thread_exit};
use muninn_ui::{Density, Mode, ReduceMotion, Scope, Settings, State, on_key, poll, view};

type GraphBaseline = (Vec<[f32; 2]>, [f32; 4], Vec<(String, [f32; 4])>);
use rune::{Env, Runtime};

static NEXT: AtomicUsize = AtomicUsize::new(0);

fn unique_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "muninn-graph-layout-{tag}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("temp dir");
    remove_on_thread_exit(&dir);
    dir
}

/// The repository's sample vault, copied into a temp folder so a test run can
/// never write to the tracked files. Its 18 notes carry the two tags the
/// sample index has, which is the shape the issue reports.
fn sample_vault() -> TempVault {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../vault");
    let mut files = Vec::new();
    for entry in fs::read_dir(&root).expect("sample vault") {
        let path = entry.expect("entry").path();
        if path.extension().and_then(|ext| ext.to_str()) == Some("md") {
            let name = path
                .file_name()
                .expect("file name")
                .to_string_lossy()
                .into_owned();
            files.push((name, fs::read_to_string(&path).expect("note body")));
        }
    }
    files.sort();
    assert_eq!(files.len(), 18, "the sample vault has 18 notes");
    let refs: Vec<(&str, &str)> = files
        .iter()
        .map(|(name, body)| (name.as_str(), body.as_str()))
        .collect();
    TempVault::new(&refs)
}

fn runtime(tmp: &TempVault, size: (f32, f32), mode: ReduceMotion) -> Runtime<State> {
    runtime_with_density(tmp, size, mode, Density::Comfortable)
}

fn runtime_with_density(
    tmp: &TempVault,
    size: (f32, f32),
    mode: ReduceMotion,
    density: Density,
) -> Runtime<State> {
    let settings = Settings {
        reduce_motion: mode,
        density,
        ..Settings::default()
    };
    let mut state = State::with_settings(
        tmp.path().to_path_buf(),
        unique_dir("state"),
        unique_dir("config"),
        settings,
    );
    // The test process may inherit MUNINN_REDUCED_MOTION; the setting under
    // test must be the one that decides.
    state.reduced_motion_env = false;
    let mut rt = Runtime::new(state, view, size, Env::new(true, 2.0));
    rt.poll = Some(poll);
    rt.on_key = Some(on_key);
    rt.frame(0.0);
    rt
}

fn positions(rt: &Runtime<State>) -> Vec<[f32; 2]> {
    rt.state.graph.nodes.iter().map(|node| node.pos).collect()
}

/// How many drawn node pairs overlap, and the smallest gap between two drawn
/// rects (positive when apart, negative when they overlap). A pair is apart
/// when either axis has clearance.
fn overlap_report(s: &State) -> (usize, f32) {
    let nodes: Vec<(usize, [f32; 2], [f32; 2])> = s
        .visible_nodes()
        .into_iter()
        .filter_map(|id| muninn_ui::node_footprint(s, id).map(|(pos, size)| (id, pos, size)))
        .collect();
    let mut overlapping = 0;
    let mut min_gap = f32::INFINITY;
    for (i, &(_, pos_a, size_a)) in nodes.iter().enumerate() {
        for &(_, pos_b, size_b) in &nodes[i + 1..] {
            let gap_x = (pos_a[0] - pos_b[0]).abs() - (size_a[0] + size_b[0]) / 2.0;
            let gap_y = (pos_a[1] - pos_b[1]).abs() - (size_a[1] + size_b[1]) / 2.0;
            let gap = gap_x.max(gap_y);
            min_gap = min_gap.min(gap);
            if gap < 0.0 {
                overlapping += 1;
            }
        }
    }
    (overlapping, if nodes.len() < 2 { 0.0 } else { min_gap })
}

/// Run until the layout has cooled to zero heat, let the final pack and camera
/// fit land, then report whether it is also holding still.
///
/// The reduced-motion path must land quiet and stay there. The animated
/// small-vault path has no stall guard (its links are unscaled), so the 20-node
/// sample can keep a sub-pixel limit cycle after the pack; the issue does not
/// change that path, so its hold is reported rather than required.
fn settle(rt: &mut Runtime<State>) -> bool {
    let mut cooled = false;
    for _ in 0..6000 {
        rt.frame(1.0 / 60.0);
        if rt.state.graph.heat == 0.0 {
            cooled = true;
            break;
        }
    }
    assert!(cooled, "the layout must cool within 6,000 frames");
    // The cooled step runs the pack; a second of frames lets it and the fit
    // land before a footprint is read.
    for _ in 0..60 {
        rt.frame(1.0 / 60.0);
    }
    let held = positions(rt);
    for _ in 0..60 {
        rt.frame(1.0 / 60.0);
    }
    positions(rt) == held
}

#[test]
fn every_drawn_node_is_at_least_a_point_apart_after_settling() {
    let sizes = [(1280.0, 640.0), (840.0, 640.0)];
    for (width, height) in sizes {
        for mode in [ReduceMotion::On, ReduceMotion::Off] {
            let tmp = sample_vault();
            let mut rt = runtime(&tmp, (width, height), mode);
            let welcome = rt.state.vault.resolve("Welcome").expect("Welcome");
            rt.update(|s, _| {
                s.load_note(welcome, false);
                s.scope = Scope::Global;
                s.set_mode(Mode::Graph);
            });
            assert_eq!(rt.state.selected, Some(welcome), "Welcome is selected");
            assert_eq!(rt.state.vault.notes.len(), 18, "18 sample notes");
            assert_eq!(rt.state.vault.tag_index().len(), 2, "two sample tags");
            let visible = rt.state.visible_nodes();
            assert_eq!(
                visible.len(),
                20,
                "{width}x{height} {mode:?}: 18 notes and 2 tag nodes are drawn"
            );

            let seeds = positions(&rt);
            let held = settle(&mut rt);
            assert_eq!(
                rt.state.graph.heat, 0.0,
                "{width}x{height} {mode:?}: the settle runs heat to zero"
            );
            assert_ne!(
                positions(&rt),
                seeds,
                "{width}x{height} {mode:?}: the graph must leave its seed spiral"
            );
            if mode == ReduceMotion::On {
                assert!(
                    held,
                    "{width}x{height} {mode:?}: a quiet settle must land and hold"
                );
            }

            let (overlapping, min_gap) = overlap_report(&rt.state);
            assert_eq!(
                overlapping, 0,
                "{width}x{height} {mode:?}: {overlapping} drawn node pairs overlap \
                 (min gap {min_gap:.2} pt)"
            );
            // The pack leaves SETTLE_PAD (1 pt) between card extents and its
            // move epsilon is 0.005 pt; 0.9 absorbs f32 rounding without
            // pinning an exact cross-platform coordinate.
            assert!(
                min_gap >= 0.9,
                "{width}x{height} {mode:?}: drawn nodes are only {min_gap:.2} pt apart, \
                 expected at least 1"
            );
        }
    }
}

/// #545: cards and dots size by unique-neighbour degree, so a reciprocal link
/// (A <-> B) must render exactly like a one-way link (A -> B) with the same one
/// neighbour rather than counting the link twice.
#[test]
fn reciprocal_links_size_cards_and_dots_like_one_unique_neighbour() {
    fn settled_graph(tmp: &TempVault) -> Runtime<State> {
        let mut rt = runtime(tmp, (1180.0, 780.0), ReduceMotion::On);
        // Select an unrelated note: Global keeps the selection (and its
        // neighbours) as cards at low zoom, while unrelated notes dot down.
        let c = rt.state.vault.resolve("C").expect("C must exist");
        rt.state.selected = Some(c);
        rt.update(|s, _| {
            s.scope = Scope::Global;
            s.set_mode(Mode::Graph);
        });
        for _ in 0..600 {
            rt.frame(1.0 / 60.0);
        }
        rt.state.auto_fit = false;
        rt.state.needs_fit = false;
        for _ in 0..20 {
            rt.frame(1.0 / 60.0);
        }
        rt
    }

    fn centred(rt: &mut Runtime<State>, title: &str, zoom: f32) -> [f32; 4] {
        let id = rt
            .state
            .vault
            .resolve(title)
            .unwrap_or_else(|| panic!("{title} must exist"));
        let pos = rt.state.graph.node(id).expect("node").pos;
        let c = muninn_graph::world_centre();
        let canvas = rt.state.canvas;
        let pan = [
            canvas[0] / 2.0 - c[0] - (pos[0] - c[0]) * zoom,
            canvas[1] / 2.0 - c[1] - (pos[1] - c[1]) * zoom,
        ];
        rt.update(|s, _| s.cam.set(pan, zoom));
        rt.frame(1.0 / 60.0);
        rt.frame(1.0 / 60.0);
        rt.presented(&format!("graph-node-{id}"))
            .unwrap_or_else(|| panic!("graph-node-{id} must be drawn"))
            .0
    }

    let reciprocal = TempVault::new(&[
        ("A.md", "# A\n\n[[B]]\n"),
        ("B.md", "# B\n\n[[A]]\n"),
        ("C.md", "# C\n\nA quiet note.\n"),
    ]);
    let unidirectional = TempVault::new(&[
        ("A.md", "# A\n\n[[B]]\n"),
        ("B.md", "# B\n\nA quiet note.\n"),
        ("C.md", "# C\n\nA quiet note.\n"),
    ]);
    let mut mutual = settled_graph(&reciprocal);
    let mut one_way = settled_graph(&unidirectional);

    // Zoom 1.0 keeps Global above the card LOD.
    let mutual_card = centred(&mut mutual, "A", 1.0);
    let one_way_card = centred(&mut one_way, "A", 1.0);
    assert!(
        (mutual_card[2] - one_way_card[2]).abs() < 0.05
            && (mutual_card[3] - one_way_card[3]).abs() < 0.05,
        "a reciprocal link must size its card like one unique neighbour: \
         {mutual_card:?} vs {one_way_card:?}"
    );

    // 0.3 is below the Global LOD cliff, so the same node is a dot.
    let mutual_dot = centred(&mut mutual, "A", 0.3);
    let one_way_dot = centred(&mut one_way, "A", 0.3);
    assert!(
        (mutual_dot[2] - mutual_dot[3]).abs() < 0.05,
        "dot must stay square: {mutual_dot:?}"
    );
    assert!(
        (mutual_dot[2] - one_way_dot[2]).abs() < 0.05,
        "a reciprocal link must size its dot like one unique neighbour: \
         {mutual_dot:?} vs {one_way_dot:?}"
    );
    assert!(
        mutual_dot[2] < mutual_card[2],
        "the low-zoom node must switch from a card to a dot: \
         {mutual_dot:?} vs {mutual_card:?}"
    );
}

#[test]
fn density_leaves_graph_world_and_node_rects_identical() {
    for size in [(840.0, 640.0), (360.0, 780.0)] {
        let mut baseline: Option<GraphBaseline> = None;
        for density in Density::ALL {
            let tmp = TempVault::new(&[
                ("Alpha.md", "# Alpha\n\nSee [[Beta]] and [[Gamma]].\n"),
                ("Beta.md", "# Beta\n\nBack to [[Alpha]].\n"),
                ("Gamma.md", "# Gamma\n\nA quiet note.\n"),
            ]);
            let mut rt = runtime_with_density(&tmp, size, ReduceMotion::On, density);
            rt.update(|s, _| {
                s.scope = Scope::Global;
                s.set_mode(Mode::Graph);
            });
            for _ in 0..240 {
                rt.frame(1.0 / 60.0);
            }
            let positions = positions(&rt);
            let world = rt.presented("graph-world").expect("graph world").0;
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
            let geometry = (positions, world, nodes);
            match &baseline {
                None => baseline = Some(geometry),
                Some(expected) => assert_eq!(
                    &geometry, expected,
                    "graph geometry moved under {density:?} at {size:?}"
                ),
            }
        }
    }
}
