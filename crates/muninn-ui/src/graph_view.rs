//! The graph canvas: world, edges, keyed nodes, camera gestures and floating controls.

use std::cmp::Reverse;
use std::collections::HashSet;

use rune::{
    Color, Cursor, Drag, El, LineCap, MagnifyEvent, Phase, PointerButton, Shape, Spring, Tx,
    WheelEvent, canvas, col, effect, el, icon, row, text, text_input,
};
use rune_kit::Kit;
use rune_theme_opencode::icons as ic;

use muninn_graph::{GNode, NODE_H, NODE_W, WORLD, cards_fit, marker_extent};
use muninn_i18n::{
    Key as TextKey, filter_by_tag, graph_links, graph_node_parent, graph_stats_with_tags,
    note_label_root, notes, t,
};

use crate::settings::GraphEffects;
use crate::view::PAGE_PAD_X_COMPACT;
use crate::{BurnMark, BurnSpace, Scope, State};

/// Neighbour dimming eases on selection, so a click reads as a change of
/// emphasis rather than a repaint. Reduced motion lands it at once.
const HIGHLIGHT_SPRING: Spring = Spring::new(0.24, 0.0);

/// Below this zoom (Global scope only) nodes render as dots instead of
/// labelled chips: at fit-zoom for hundreds of notes full cards are dense,
/// unreadable, and dominate the instance count. The sample vault fits near
/// zoom 0.9 so it keeps chips and its snapshots do not change.
///
/// Zoom is not the only signal (#190): the layout switches to marker spacing
/// as soon as full cards cannot all fit (`cards_fit`), which happens at 111
/// notes. A vault in the 116–118 band fits near 0.61–0.62 — above this zoom —
/// yet the settled layout only guarantees dot spacing, so drawing every card
/// there stacked 141–153 card pairs over a dot-packed world. Global therefore
/// goes dots-only when either the zoom or the density says so.
const LOD_ZOOM: f32 = 0.6;
/// Above `cards_fit` (111+ nodes), Global stays in dots at fit zoom (~0.4–0.62)
/// so dot-packed layouts never stack cards (#190), then reveals non-overlapping
/// cards once the user zooms in to inspect an area (#540).
const DENSE_CARD_ZOOM: f32 = 0.85;
/// Clearance kept between greedily revealed cards in a zoomed-in dense graph
/// (#540), so newly revealed labels never touch over dot-spaced layouts.
const DENSE_CARD_CLEARANCE: f32 = 4.0;
/// Local has only one hop around the selection, so labels stay useful a
/// little longer; below this only the selection keeps its card.
const LOCAL_LOD_ZOOM: f32 = 0.55;
/// Cap animated electric edge slots on dense graphs. Cold edges are ranked
/// last, so the selection's own edges always get an arc.
const EDGE_FX_BUDGET: usize = 48;
/// Effect-slot mark prefixes, high half only: the low half carries the node id
/// or the slot's rank as a seed. `muninn-app`'s compositor switches on these.
pub const FX_EDGE_COLD: u32 = 0x4d45_0000;
pub const FX_EDGE_HOT: u32 = 0x4d46_0000;
pub const FX_NODE_SEL: u32 = 0x4d47_0000;
pub const FX_NODE_NEAR: u32 = 0x4d48_0000;
/// The delete burn (one at a time, so no id in the low half).
pub const FX_BURN: u32 = 0x4d49_0000;
/// World size of a low-zoom dot marker (screen size is `DOT * zoom`, so
/// about 12px at typical Global fit zoom).
const DOT: f32 = 28.0;
/// Clearance kept between a drawn dot and the packed envelope: a dot may never
/// be wider than the spacing the settled layout guarantees (#190).
const DOT_PACK_PAD: f32 = 1.0;

/// Whether Global or Local draws this frame as dots only.
///
/// Global is density-aware (#190, #540): while `cards_fit` (≤110 nodes), cards
/// appear from `LOD_ZOOM` (0.6). Above `cards_fit`, the layout packs to the
/// [marker envelope], so Global stays in dots at fit zoom (~0.4–0.62) and
/// reveals an overlap-safe subset of cards once zoomed to `DENSE_CARD_ZOOM`.
/// Local has a handful of notes, so its zoom threshold is unchanged.
///
/// [marker envelope]: muninn_graph::marker_extent
fn graph_dots_only(scope: Scope, zoom: f32, visible: usize) -> bool {
    match scope {
        Scope::Global => {
            let threshold = if cards_fit(visible) {
                LOD_ZOOM
            } else {
                DENSE_CARD_ZOOM
            };
            zoom < threshold
        }
        Scope::Local => zoom < LOCAL_LOD_ZOOM,
    }
}

pub fn graph(s: &State, k: &Kit) -> El {
    let visible = s.visible_notes();
    // #294: edges index nodes, so tag-node indices follow the visible notes.
    let visible_nodes = s.visible_nodes();
    let edges = s.graph.visible_edges(&visible_nodes);
    let viewport = viewport_rect(s);
    let dots_only = graph_dots_only(s.scope, s.cam.zoom(), visible_nodes.len());
    let revealed = dense_revealed_cards(s, &visible, &visible_nodes, dots_only, viewport);
    let mut world = el()
        .key("graph-world")
        .size(WORLD[0], WORLD[1])
        .pin(Some(0.0), Some(0.0), None, None)
        .live_offset(&s.cam.live_pan)
        .live_scale(&s.cam.live_zoom)
        .child(grid(s, k))
        .child(edge_canvas(s, k, &edges, viewport));
    // A burn in window points (a sidebar row) is painted over the window by
    // `view`, not here: its rect is not in the graph's world.
    if let Some(burn) = s
        .burn
        .as_ref()
        .filter(|burn| burn.alive(s.now) && burn.space == BurnSpace::Graph)
    {
        world = world.child(burn_ghost(s, k, burn));
        world = world.child(burn_effect(s, burn));
    }
    world = nodes_world(
        world,
        s,
        k,
        &visible,
        &visible_nodes,
        dots_only,
        revealed.as_ref(),
        viewport,
    );

    let mut canvas_el = el()
        .key("graph-canvas")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .min_w(0.0)
        .clip_soft(0.0)
        .fill(k.c.bg_base)
        .cursor(Cursor::Grab)
        .on_drawn_layout_tx(|s: &mut State, r: [f32; 4], tx: &mut Tx| {
            s.graph_canvas_rect.set(r);
            let size = [r[2], r[3]];
            if (s.canvas[0] - size[0]).abs() > 0.5 || (s.canvas[1] - size[1]).abs() > 0.5 {
                s.canvas = size;
                if s.needs_fit || s.auto_fit {
                    s.refit();
                }
                tx.instant();
            }
        })
        .on_wheel(|s: &mut State, e: WheelEvent, tx: &mut Tx| {
            let visible_count = s.visible_nodes().len();
            let before_dots = graph_dots_only(s.scope, s.cam.zoom(), visible_count);
            s.auto_fit = false;
            s.needs_fit = false;
            if e.mods.shift {
                // Shift+wheel keeps the old pan behaviour (mostly horizontal
                // on a notched mouse wheel); it never zooms.
                s.cam.pan_by(e.dx, e.dy);
            } else {
                // Plain wheel zooms at the pointer, as the hint promises.
                // Ctrl/Cmd/Alt+wheel (and trackpad pinch-as-wheel) take the
                // same branch. Direction follows the vertical delta, falling
                // back to the horizontal one for sideways-only wheels.
                let delta = if e.dy.abs() > f32::EPSILON {
                    e.dy
                } else {
                    e.dx
                };
                let factor = if delta < 0.0 { 1.08 } else { 0.93 };
                s.cam.zoom_at([e.x, e.y], factor);
            }
            let after_dots = graph_dots_only(s.scope, s.cam.zoom(), visible_count);
            if before_dots == after_dots {
                tx.live_only();
            }
            true
        })
        .on_magnify(|s: &mut State, e: MagnifyEvent, tx: &mut Tx| {
            let visible_count = s.visible_nodes().len();
            let before_dots = graph_dots_only(s.scope, s.cam.zoom(), visible_count);
            s.auto_fit = false;
            s.needs_fit = false;
            s.cam.zoom_at([e.x, e.y], 1.0 + e.delta);
            let after_dots = graph_dots_only(s.scope, s.cam.zoom(), visible_count);
            if before_dots == after_dots {
                tx.live_only();
            }
            true
        })
        .pointer_buttons([PointerButton::Primary])
        .on_drag(|s: &mut State, d: &mut Drag, tx: &mut Tx| {
            s.drag_canvas(d);
            if d.phase != Phase::Up {
                tx.live_only();
            }
        })
        .on_double_press(|s: &mut State| s.fit_graph())
        .child(world);

    if visible.is_empty() {
        canvas_el = canvas_el.child(
            col()
                .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .center()
                .child(
                    text(t(TextKey::GraphPageEmpty))
                        .font(k.ty.ui)
                        .color(k.c.text_faint),
                ),
        );
    }

    let wake_chrome = |el: El| {
        el.on_drawn_layout_tx(|_: &mut State, _: [f32; 4], tx: &mut Tx| {
            tx.wake_after(std::time::Duration::ZERO);
        })
    };
    // A text-scale change can wrap the controls without a canvas resize; a
    // tiny width that follows the type scale wakes poll once it changes.
    let scale_watch = el()
        .key("graph-scale-watch")
        .pin(Some(0.0), Some(0.0), None, None)
        .size(k.ty.ui.size, 1.0)
        .fill(k.c.bg_base)
        .a11y_hidden()
        .on_drawn_layout_tx(|_: &mut State, _: [f32; 4], tx: &mut Tx| {
            tx.request_poll();
        });
    let mut chrome = canvas_el.child(scale_watch);
    chrome = chrome.child(wake_chrome(
        controls(s, k).drawn_rect_into(&s.graph_controls_rect),
    ));
    // #376: on a phone the find-node field gets its own full-width row. It
    // stays a pinned sibling of the controls so the canvas keeps pan/pinch.
    if s.compact() {
        chrome = chrome.child(wake_chrome(
            graph_search(s, k).drawn_rect_into(&s.graph_search_rect),
        ));
    }
    // The readout and the long keyboard strip cannot share the canvas with
    // the controls and the info sheet. They are desktop chrome (or a roomy
    // tablet at 100% text); a narrow or 200% touch canvas collapses them so
    // they never collide with the wrapped controls, info card or each other.
    let crowded_touch =
        s.touch_chrome() && (crate::view::main_width(s) < 900.0 || k.ty.ui.size / 13.0 > 1.5);
    if !s.compact() && !crowded_touch {
        chrome = chrome.child(wake_chrome(
            stats(
                s,
                k,
                visible.len(),
                visible_nodes.len() - visible.len(),
                edges.len(),
            )
            .drawn_rect_into(&s.graph_stats_rect),
        ));
    }
    chrome = chrome.child(info(s, k));
    if !s.compact() && !crowded_touch {
        chrome = chrome.child(hint(s, k));
    }
    chrome
}

/// Chrome insets on a phone. The first row is one touch target tall; the
/// search field takes the next full-width row so it never shares a row with
/// the scope switch. The bottom sheet is pinned inside the canvas, which
/// already ends above the phone navigation bar.
const PHONE_TOUCH: f32 = 48.0;
const PHONE_SEARCH_TOP: f32 = 74.0;

/// Append the visible nodes (rings first, then cards/dots) to the world.
#[allow(clippy::too_many_arguments)]
fn nodes_world(
    mut world: El,
    s: &State,
    k: &Kit,
    visible: &[usize],
    visible_nodes: &[usize],
    dots_only: bool,
    revealed: Option<&HashSet<usize>>,
    viewport: [f32; 4],
) -> El {
    for &id in visible {
        let Some(node) = s.graph.node(id) else {
            continue;
        };
        // Off-screen cards cost layout instances for nothing; the selection
        // and keyboard focus survive culling so their rings stay meaningful.
        let focused = s.graph_focus == Some(id);
        if is_culled(node.pos, NODE_W, NODE_H, viewport) && s.selected != Some(id) && !focused {
            continue;
        }
        // Global keeps neighbours labelled at low zoom; Local keeps only the
        // selection. Isolate dims every non-neighbour to a dot.
        let as_dot = node_is_dot(s, id, dots_only, focused, revealed);
        let (w, h) = node_size(s, id, as_dot);
        if focused {
            world = world.child(focus_ring(k, node.pos, w, h));
        }
        if s.graph_effects() == GraphEffects::Electric {
            if s.selected == Some(id) {
                world = world.child(node_electric(id, node.pos, w, h, true));
            } else if s.selected.is_some() && is_neighbour(s, id) {
                world = world.child(node_electric(id, node.pos, w, h, false));
            }
        }
        world = world.child(if as_dot {
            node_dot(s, k, id, node.pos)
        } else {
            node_button(s, k, id, node.pos)
        });
    }
    // #294: tag nodes follow the notes, under the same declutter rules.
    world = tags_world(
        world,
        s,
        k,
        visible,
        visible_nodes,
        dots_only,
        revealed,
        viewport,
    );
    world
}

/// #294: draw the tag nodes — the node indices in `visible_nodes` past the
/// note ids — as cards, or as dots where the same rules would dot a note
/// down. A tag the selected note carries keeps its card; every tag still
/// filters on a click and drags by index.
#[allow(clippy::too_many_arguments)]
fn tags_world(
    mut world: El,
    s: &State,
    k: &Kit,
    visible: &[usize],
    visible_nodes: &[usize],
    dots_only: bool,
    revealed: Option<&HashSet<usize>>,
    viewport: [f32; 4],
) -> El {
    for &index in visible_nodes.iter().skip(visible.len()) {
        let Some(node) = s.graph.node_at(index) else {
            continue;
        };
        let Some(tag) = node.kind.tag() else {
            continue;
        };
        if is_culled(node.pos, NODE_W, NODE_H, viewport) {
            continue;
        }
        // #294: the declutter that dots a note dots a tag too — a zoomed-out
        // graph, an isolated one whose selection does not carry the tag, or a
        // zoomed-in dense graph where another card already claims the space.
        let carried = s.selected_note_carries(tag);
        let isolated = s.graph_isolate && s.selected.is_some() && !carried;
        let as_dot = isolated
            || (!carried && (dots_only || revealed.is_some_and(|set| !set.contains(&index))));
        if as_dot {
            world = world.child(tag_dot(s, k, index, node));
        } else {
            world = world.child(tag_node(s, k, index, node));
        }
    }
    world
}

fn grid(s: &State, k: &Kit) -> El {
    rune::memo("graph-grid", crate::omarchy::kit_id(s, k.dark), move || {
        let color = k.alpha(k.c.text_base, 0.055);
        let mut shape = Shape::new();
        let mut y = 24.0;
        while y < WORLD[1] {
            let mut x = 24.0;
            while x < WORLD[0] {
                shape = shape.line([x, y], [x + 0.01, y], 2.2, LineCap::Round, color);
                x += 48.0;
            }
            y += 48.0;
        }
        canvas(shape)
            .size(WORLD[0], WORLD[1])
            .pin(Some(0.0), Some(0.0), None, None)
    })
}

/// Visual emphasis tier for a graph edge (#541).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum EdgeEmphasis {
    /// Unrelated edge while a node is selected or hovered: dimmed to match
    /// unrelated nodes.
    Dimmed = 0,
    /// Unfocused default, or an edge between two nodes inside the active
    /// neighbourhood (e.g. a neighbour-to-neighbour link or carried tag link).
    Neighbourhood = 1,
    /// Directly incident to the active (hovered or selected) node.
    Incident = 2,
}

/// The node index (note or tag) currently driving neighbourhood emphasis:
/// hovering a node previews its neighbourhood before a click; otherwise the
/// selected note drives dimming.
fn highlight_focus(s: &State) -> Option<usize> {
    s.graph_hover
        .filter(|&idx| idx < s.graph.nodes.len())
        .or(s.selected)
}

/// Whether `node_idx` (a note id or tag node index) belongs to the 1-hop
/// neighbourhood of `focus` (including `focus` itself).
fn in_focus_neighbourhood(s: &State, focus: usize, node_idx: usize) -> bool {
    if focus == node_idx {
        return true;
    }
    let note_count = s.vault.notes.len();
    if focus < note_count {
        if node_idx < note_count {
            let note = &s.vault.notes[focus];
            note.links.contains(&node_idx) || note.backlinks.contains(&node_idx)
        } else {
            s.graph
                .node_at(node_idx)
                .and_then(|n| n.kind.tag())
                .is_some_and(|tag| s.vault.notes_with_tag(tag).contains(&focus))
        }
    } else if node_idx < note_count {
        s.graph
            .node_at(focus)
            .and_then(|n| n.kind.tag())
            .is_some_and(|tag| s.vault.notes_with_tag(tag).contains(&node_idx))
    } else {
        false
    }
}

/// Classify an edge `(a, b)` relative to the current hover/selection focus.
fn edge_emphasis(s: &State, a: usize, b: usize) -> EdgeEmphasis {
    let Some(focus) = highlight_focus(s) else {
        return EdgeEmphasis::Neighbourhood;
    };
    if a == focus || b == focus {
        EdgeEmphasis::Incident
    } else if in_focus_neighbourhood(s, focus, a) && in_focus_neighbourhood(s, focus, b) {
        EdgeEmphasis::Neighbourhood
    } else {
        EdgeEmphasis::Dimmed
    }
}

fn edge_style(k: &Kit, emphasis: EdgeEmphasis) -> (f32, Color) {
    match emphasis {
        EdgeEmphasis::Incident => (1.7, k.alpha(k.c.text_accent, 0.72)),
        EdgeEmphasis::Neighbourhood => (1.15, k.alpha(k.c.text_muted, 0.55)),
        EdgeEmphasis::Dimmed => (0.9, k.alpha(k.c.text_muted, 0.14)),
    }
}

fn edge_canvas(s: &State, k: &Kit, edges: &[(usize, usize)], viewport: [f32; 4]) -> El {
    // Arcs only where the cards themselves are drawn: below LOD the graph is a
    // field of dots and a web of lightning would swallow it.
    let electric = s.graph_effects() == GraphEffects::Electric && s.cam.zoom() >= LOD_ZOOM;
    let mut shape = Shape::new();
    let mut fx_slots = Vec::new();
    // Prefer incident edges when budgeting FX layers, so the arcs the user is
    // looking at are the ones that survive the cap.
    let mut ranked: Vec<(EdgeEmphasis, usize, usize)> = edges
        .iter()
        .copied()
        .map(|(a, b)| (edge_emphasis(s, a, b), a, b))
        .collect();
    ranked.sort_by_key(|a| std::cmp::Reverse(a.0));

    let mut plain_lines: Vec<(EdgeEmphasis, [f32; 2], [f32; 2])> = Vec::new();
    let mut fx_used = 0usize;
    for (emphasis, a, b) in ranked {
        // #294: edges hold node indices, including tag-node indices, so their
        // endpoints are read by index rather than by note id.
        let (Some(from), Some(to)) = (s.graph.node_at(a), s.graph.node_at(b)) else {
            continue;
        };
        // Skip segments with both ends off-screen; Rune clips the rest.
        if is_culled(from.pos, 1.0, 1.0, viewport) && is_culled(to.pos, 1.0, 1.0, viewport) {
            continue;
        }
        let touches = emphasis == EdgeEmphasis::Incident;
        let arc = electric && fx_used < EDGE_FX_BUDGET;
        // An edge that gets a lightning arc does not also draw its plain line:
        // the arc is the edge, and the line underneath would read as a ghost
        // behind it. Edges past the FX budget keep their line so they stay.
        if !arc {
            plain_lines.push((emphasis, from.pos, to.pos));
        }

        if arc {
            // The arc is drawn in the slot's local space: `effect_data` carries
            // the two endpoints as 0..1 fractions of the slot rect.
            let minx = from.pos[0].min(to.pos[0]);
            let miny = from.pos[1].min(to.pos[1]);
            let w = (from.pos[0] - to.pos[0]).abs().max(2.0);
            let h = (from.pos[1] - to.pos[1]).abs().max(2.0);
            let data = [
                (from.pos[0] - minx) / w,
                (from.pos[1] - miny) / h,
                (to.pos[0] - minx) / w,
                (to.pos[1] - miny) / h,
            ];
            // A stable per-edge seed: the bolt's path and strike timing must
            // not re-roll when a selection re-ranks the edges (hot-first) and
            // shifts every rank. Hashing the node pair keeps it fixed while the
            // selection changes only the hot/cold colour, not the shape.
            let lo = a.min(b);
            let hi = a.max(b);
            let seed = lo.wrapping_mul(0x9e37_79b9) ^ hi.wrapping_mul(0x85eb_ca6b);
            fx_slots.push(
                effect(if touches {
                    FX_EDGE_HOT | (seed as u32 & 0xffff)
                } else {
                    FX_EDGE_COLD | (seed as u32 & 0xffff)
                })
                .effect_data(data)
                .effect_bleed(10.0)
                .pin(Some(minx), Some(miny), None, None)
                .size(w, h),
            );
            fx_used += 1;
        }
    }

    // Paint dimmed edges first and incident edges last so highlighted
    // connections sit crisply above the dimmed background.
    for (emphasis, from, to) in plain_lines.into_iter().rev() {
        let (width, color) = edge_style(k, emphasis);
        shape = shape.line(from, to, width, LineCap::Round, color);
    }

    let mut canvas_el =
        canvas(shape)
            .size(WORLD[0], WORLD[1])
            .pin(Some(0.0), Some(0.0), None, None);
    for slot in fx_slots {
        canvas_el = canvas_el.child(slot);
    }
    canvas_el
}

/// World-space rectangle currently on screen, expanded so cards straddling
/// the edge are kept.
fn viewport_rect(s: &State) -> [f32; 4] {
    let a = s.cam.world([0.0, 0.0]);
    let b = s.cam.world(s.canvas);
    let m = NODE_W;
    [
        a[0].min(b[0]) - m,
        a[1].min(b[1]) - m,
        a[0].max(b[0]) + m,
        a[1].max(b[1]) + m,
    ]
}

fn is_culled(pos: [f32; 2], w: f32, h: f32, viewport: [f32; 4]) -> bool {
    pos[0] + w / 2.0 < viewport[0]
        || pos[0] - w / 2.0 > viewport[2]
        || pos[1] + h / 2.0 < viewport[1]
        || pos[1] - h / 2.0 > viewport[3]
}

/// True when `id` is the selection or a direct neighbour of it.
fn is_neighbour(s: &State, id: usize) -> bool {
    s.selected.is_none_or(|sel| {
        sel == id
            || s.vault.notes[sel].links.contains(&id)
            || s.vault.notes[sel].backlinks.contains(&id)
    })
}

/// #545: the number of unique notes linked to or from `id`, matching the
/// undirected, deduplicated edge set the layout draws (self-links excluded).
/// Summing `links` and `backlinks` counted every reciprocal link twice.
fn degree(s: &State, id: usize) -> usize {
    note_degree(&s.vault.notes[id])
}

/// Size of the union of `links` and `backlinks`, both of which the vault keeps
/// unique and sorted, so a merge walk counts it without allocating per frame.
fn note_degree(note: &muninn_core::Note) -> usize {
    let (a, b) = (&note.links, &note.backlinks);
    let (mut i, mut j, mut count) = (0, 0, 0);
    while i < a.len() || j < b.len() {
        let next = match (a.get(i), b.get(j)) {
            (Some(&x), Some(&y)) if x == y => {
                i += 1;
                j += 1;
                x
            }
            (Some(&x), Some(&y)) if x < y => {
                i += 1;
                x
            }
            (Some(&x), None) => {
                i += 1;
                x
            }
            (_, Some(&y)) => {
                j += 1;
                y
            }
            (None, None) => unreachable!(),
        };
        if next != note.id {
            count += 1;
        }
    }
    count
}

/// Hub cards grow to 1.18×. The layout's separation envelope keeps 28pt of
/// horizontal and 15pt of vertical slack, so the largest card still fits.
fn card_scale(degree: usize) -> f32 {
    1.0 + (degree.min(9) as f32) * 0.02
}

fn card_size(degree: usize) -> (f32, f32) {
    let scale = card_scale(degree);
    (NODE_W * scale, NODE_H * scale)
}

/// A dot's world size: the degree-scaled marker, capped at the envelope the
/// layout packed to ([`marker_extent`]) minus a small pad, so no zoom can draw
/// a dot wider than its neighbours are spaced. Below card country the envelope
/// is the full 45 pt, so ordinary dots are unchanged.
fn dot_size(n: usize, degree: usize) -> f32 {
    let wanted = DOT * (1.0 + (degree.min(12) as f32) * 0.05);
    let cap = (marker_extent(n) - DOT_PACK_PAD).max(1.0);
    wanted.min(cap)
}

fn rects_overlap(a: ([f32; 2], [f32; 2]), b: ([f32; 2], [f32; 2]), clearance: f32) -> bool {
    (a.0[0] - b.0[0]).abs() < (a.1[0] + b.1[0]) / 2.0 + clearance
        && (a.0[1] - b.0[1]).abs() < (a.1[1] + b.1[1]) / 2.0 + clearance
}

/// #540: in a zoomed-in dense Global graph (`!cards_fit` and `!dots_only`),
/// choose an overlap-safe subset of visible nodes to promote from dots to
/// cards. Priority goes to the selected neighbourhood (and carried tags),
/// followed by higher-degree hubs in deterministic id order so panning never
/// causes label flicker.
fn dense_revealed_cards(
    s: &State,
    visible_notes: &[usize],
    visible_nodes: &[usize],
    dots_only: bool,
    viewport: [f32; 4],
) -> Option<HashSet<usize>> {
    if s.scope != Scope::Global || dots_only || cards_fit(visible_nodes.len()) {
        return None;
    }
    let mut revealed = HashSet::new();
    let mut placed: Vec<([f32; 2], [f32; 2])> = Vec::new();

    // 1. Always-card priority tier: selection and its direct neighbours.
    for &id in visible_notes {
        let Some(node) = s.graph.node(id) else {
            continue;
        };
        let priority = s.selected == Some(id) || (s.selected.is_some() && is_neighbour(s, id));
        if priority {
            let (w, h) = card_size(degree(s, id));
            revealed.insert(id);
            placed.push((node.pos, [w, h]));
        }
    }
    for &index in visible_nodes.iter().skip(visible_notes.len()) {
        let Some(node) = s.graph.node_at(index) else {
            continue;
        };
        if node
            .kind
            .tag()
            .is_some_and(|tag| s.selected_note_carries(tag))
        {
            revealed.insert(index);
            placed.push((node.pos, [NODE_W, NODE_H]));
        }
    }

    // 2. Remaining visible non-isolated notes, hubs first.
    let mut note_candidates: Vec<(Reverse<usize>, usize)> = visible_notes
        .iter()
        .copied()
        .filter(|&id| {
            if revealed.contains(&id) {
                return false;
            }
            let focused = s.graph_focus == Some(id);
            let isolated =
                s.graph_isolate && s.selected.is_some() && !is_neighbour(s, id) && !focused;
            if isolated {
                return false;
            }
            s.graph
                .node(id)
                .is_some_and(|n| !is_culled(n.pos, NODE_W, NODE_H, viewport))
        })
        .map(|id| (Reverse(degree(s, id)), id))
        .collect();
    note_candidates.sort_unstable();

    for (_, id) in note_candidates {
        let Some(node) = s.graph.node(id) else {
            continue;
        };
        let (w, h) = card_size(degree(s, id));
        let candidate = (node.pos, [w, h]);
        if !placed
            .iter()
            .any(|&other| rects_overlap(candidate, other, DENSE_CARD_CLEARANCE))
        {
            revealed.insert(id);
            placed.push(candidate);
        }
    }

    // 3. Remaining visible non-isolated tag nodes, largest tag groups first.
    if !(s.graph_isolate && s.selected.is_some()) {
        let mut tag_candidates: Vec<(Reverse<usize>, usize)> = visible_nodes
            .iter()
            .skip(visible_notes.len())
            .copied()
            .filter_map(|index| {
                if revealed.contains(&index) {
                    return None;
                }
                let node = s.graph.node_at(index)?;
                let tag = node.kind.tag()?;
                if is_culled(node.pos, NODE_W, NODE_H, viewport) {
                    return None;
                }
                Some((Reverse(s.vault.notes_with_tag(tag).len()), index))
            })
            .collect();
        tag_candidates.sort_unstable();

        for (_, index) in tag_candidates {
            let Some(node) = s.graph.node_at(index) else {
                continue;
            };
            let candidate = (node.pos, [NODE_W, NODE_H]);
            if !placed
                .iter()
                .any(|&other| rects_overlap(candidate, other, DENSE_CARD_CLEARANCE))
            {
                revealed.insert(index);
                placed.push(candidate);
            }
        }
    }

    Some(revealed)
}

/// Whether the node is drawn as a low-zoom dot rather than a card this frame.
fn node_is_dot(
    s: &State,
    id: usize,
    dots_only: bool,
    focused: bool,
    revealed: Option<&HashSet<usize>>,
) -> bool {
    let isolated = s.graph_isolate && s.selected.is_some() && !is_neighbour(s, id) && !focused;
    if isolated {
        return true;
    }
    let priority = s.selected == Some(id)
        || (s.scope == Scope::Global && s.selected.is_some() && is_neighbour(s, id));
    if priority {
        return false;
    }
    if dots_only {
        return true;
    }
    if let Some(set) = revealed {
        return !set.contains(&id);
    }
    false
}

/// The footprint the node is drawn at: a dot below the scope's LOD, a scaled
/// card otherwise.
fn node_size(s: &State, id: usize, as_dot: bool) -> (f32, f32) {
    if as_dot {
        let side = dot_size(s.graph.nodes.len(), degree(s, id));
        (side, side)
    } else {
        card_size(degree(s, id))
    }
}

/// The node's world centre and size as it is drawn right now.
///
/// The delete burn needs this before [`State::confirm_delete`] reloads the
/// vault (which drops the node and rebuilds every id), so it lives here rather
/// than in the delete path: the same LOD and card-size rules decide both. The
/// #303 regression test reads it the same way, so a footprint assertion can
/// never drift from what the frame draws.
pub fn node_footprint(s: &State, id: usize) -> Option<([f32; 2], [f32; 2])> {
    let node = s.graph.node(id)?;
    let visible = s.visible_notes();
    let visible_nodes = s.visible_nodes();
    let dots_only = graph_dots_only(s.scope, s.cam.zoom(), visible_nodes.len());
    let revealed = dense_revealed_cards(s, &visible, &visible_nodes, dots_only, viewport_rect(s));
    let focused = s.graph_focus == Some(id);
    let as_dot = node_is_dot(s, id, dots_only, focused, revealed.as_ref());
    let (w, h) = node_size(s, id, as_dot);
    Some((node.pos, [w, h]))
}

/// Electric border around a node: `hot` marks the selection, direct
/// neighbours get the calmer charged variant. The compositor paints both.
fn node_electric(id: usize, pos: [f32; 2], w: f32, h: f32, hot: bool) -> El {
    let pad = if hot { 10.0 } else { 6.0 };
    let mark = (if hot { FX_NODE_SEL } else { FX_NODE_NEAR }) | (id as u32 & 0xffff);
    effect(mark)
        .effect_data([if hot { 1.0 } else { 0.0 }, 0.0, 0.0, 0.0])
        .effect_bleed(if hot { 14.0 } else { 10.0 })
        .pin(
            Some(pos[0] - w / 2.0 - pad),
            Some(pos[1] - h / 2.0 - pad),
            None,
            None,
        )
        .size(w + pad * 2.0, h + pad * 2.0)
}

/// The deleted note's card or row, fading under the burn. It is a plain
/// element, not an effect: the fire is [`burn_effect`]'s job, and this keeps
/// the node's or row's place readable for the moment it takes to go.
///
/// Pinned in the burn's own space: the graph world for a node, the window for a
/// sidebar row (#135). Callers place it in that space.
pub(crate) fn burn_ghost(s: &State, k: &Kit, burn: &BurnMark) -> El {
    let fade = 1.0 - burn.progress(s.now).powi(2);
    let [w, h] = burn.size;
    let [x, y] = burn.pos;
    row()
        .key("burn-ghost")
        .pin(Some(x - w / 2.0), Some(y - h / 2.0), None, None)
        .size(w, h)
        .px(9.0)
        .gap(7.0)
        .center_y()
        .radius(9.0)
        .fill(k.alpha(k.c.layer_02, 0.5 * fade))
        .border(1.0, k.alpha(k.c.border_base, 0.35 * fade))
        .child(
            text(burn.label.clone())
                .font(rune::TextStyle::new(12.0, 500.0))
                .color(k.alpha(k.c.text_base, fade))
                .truncate()
                .grow(1.0),
        )
}

/// The fire slot over the deleted node or row. `effect_data[0]` is the burn's
/// progress, which cools and fades the embers in the compositor.
///
/// The compositor paints `El::effect` slots anywhere in the tree, so the same
/// slot works over the graph world and over a sidebar row.
pub(crate) fn burn_effect(s: &State, burn: &BurnMark) -> El {
    let [w, h] = burn.size;
    let [x, y] = burn.pos;
    let progress = burn.progress(s.now);
    effect(FX_BURN)
        .effect_data([progress, 0.0, 0.0, 0.0])
        .effect_bleed(16.0)
        .pin(Some(x - w / 2.0 - 6.0), Some(y - h / 2.0 - 6.0), None, None)
        .size(w + 12.0, h + 12.0)
}

/// GRP-02: an outline outside the card, distinct from the selection's filled
/// accent card and shadow. Non-interactive; the card keeps its own gestures.
fn focus_ring(k: &Kit, pos: [f32; 2], w: f32, h: f32) -> El {
    const INSET: f32 = 3.0;
    el().key("graph-focus-ring")
        .pin(
            Some(pos[0] - w / 2.0 - INSET),
            Some(pos[1] - h / 2.0 - INSET),
            None,
            None,
        )
        .size(w + INSET * 2.0, h + INSET * 2.0)
        .radius(12.0)
        .fill(Color::TRANSPARENT)
        .border(1.5, k.c.text_accent)
}

fn node_button(s: &State, k: &Kit, id: usize, pos: [f32; 2]) -> El {
    let note = &s.vault.notes[id];
    let selected = s.selected == Some(id);
    let dim = highlight_focus(s).is_some_and(|f| !in_focus_neighbourhood(s, f, id));
    let accent = k.c.text_accent;
    let fill = if selected {
        k.c.layer_02.mix(accent, 0.18)
    } else if dim {
        k.c.layer_01
    } else {
        k.c.layer_02
    };
    let border = if selected {
        accent
    } else if dim {
        k.c.border_muted
    } else {
        k.c.border_base
    };
    let ink = if selected {
        accent
    } else if dim {
        k.c.text_faint
    } else {
        k.c.text_base
    };
    let degree = degree(s, id);
    let dot = if degree == 0 {
        k.c.text_faint
    } else if selected {
        accent
    } else {
        k.alpha(accent, if dim { 0.25 } else { 0.7 })
    };
    // Duplicate titles share a graph label; the parent keeps the node
    // readable in the 136pt card (full path is in the info card below).
    let label = if s.vault.is_duplicate(id) {
        let parent = note.parent();
        if parent.is_empty() {
            note_label_root(&note.title)
        } else {
            graph_node_parent(&note.title, parent)
        }
    } else {
        note.title.clone()
    };
    let (w, h) = card_size(degree);
    let scale = card_scale(degree);
    let marker = 6.0 * scale;
    let mut node = row()
        .key(format!("graph-node-{id}"))
        .pin(Some(pos[0] - w / 2.0), Some(pos[1] - h / 2.0), None, None)
        .size(w, h)
        .px(9.0)
        .gap(7.0)
        .radius(9.0 * scale)
        .center_y()
        .fill(fill)
        .border(1.0, border)
        .hover(k.c.hover)
        .press(k.c.pressed)
        .cursor(Cursor::Pointer)
        .on_hover_change(move |s: &mut State, on: bool, tx: &mut Tx| {
            if on {
                s.graph_hover = Some(id);
                graph_press_motion(s, tx);
            } else if s.graph_hover == Some(id) {
                s.graph_hover = None;
                graph_press_motion(s, tx);
            }
        })
        .on_press_tx(move |s: &mut State, tx: &mut Tx| {
            s.select_graph_node(id);
            graph_press_motion(s, tx);
        })
        .on_double_press(move |s: &mut State| s.open_note(id))
        .on_drag(move |s: &mut State, d: &mut Drag, _: &mut Tx| s.drag_node(id, d))
        .child(el().size(marker, marker).radius(marker / 2.0).fill(dot))
        .child(
            text(label)
                .font(rune::TextStyle::new(12.0 + (scale - 1.0) * 8.0, 500.0))
                .color(ink)
                .truncate()
                .grow(1.0),
        );
    node = if selected {
        node.shadow(0.0, 12.0, k.alpha(accent, 0.28))
    } else {
        node.shadow(1.0, 4.0, k.alpha(k.c.black, 0.3))
    };
    node
}

/// Low-zoom marker: same key and gestures as [`node_button`], one filled
/// circle instead of a labelled card. Colour keeps the chip's degree and
/// dim encoding (isolated faint, linked accent, dimmed faint border).
fn node_dot(s: &State, k: &Kit, id: usize, pos: [f32; 2]) -> El {
    let dim = highlight_focus(s).is_some_and(|f| !in_focus_neighbourhood(s, f, id));
    let accent = k.c.text_accent;
    let degree = degree(s, id);
    let fill = if degree == 0 {
        k.c.text_faint
    } else if dim {
        k.alpha(accent, 0.25)
    } else {
        k.alpha(accent, 0.7)
    };
    let side = dot_size(s.graph.nodes.len(), degree);
    el().key(format!("graph-node-{id}"))
        .pin(
            Some(pos[0] - side / 2.0),
            Some(pos[1] - side / 2.0),
            None,
            None,
        )
        .size(side, side)
        .radius(side / 2.0)
        .fill(fill)
        .border(
            1.0,
            if dim {
                k.c.border_muted
            } else {
                k.c.border_base
            },
        )
        .hover(k.c.hover)
        .press(k.c.pressed)
        .cursor(Cursor::Pointer)
        .on_hover_change(move |s: &mut State, on: bool, tx: &mut Tx| {
            if on {
                s.graph_hover = Some(id);
                graph_press_motion(s, tx);
            } else if s.graph_hover == Some(id) {
                s.graph_hover = None;
                graph_press_motion(s, tx);
            }
        })
        .on_press_tx(move |s: &mut State, tx: &mut Tx| {
            s.select_graph_node(id);
            graph_press_motion(s, tx);
        })
        .on_double_press(move |s: &mut State| s.open_note(id))
        .on_drag(move |s: &mut State, d: &mut Drag, _: &mut Tx| s.drag_node(id, d))
}

/// #294: a tag node. Same card footprint and gestures as a note node, but its
/// label is `#tag`, a click filters the sidebar instead of loading a note, and
/// hovering it puts the tag and its note count in the info card. There is no
/// double-press (nothing to open) and it takes no keyboard focus.
fn tag_node(s: &State, k: &Kit, index: usize, node: &GNode) -> El {
    let tag = node
        .kind
        .tag()
        .expect("a tag node carries its tag in its kind");
    let dim = highlight_focus(s).is_some_and(|f| !in_focus_neighbourhood(s, f, index));
    let accent = k.c.text_accent;
    let filter = tag.to_owned();
    let hover = filter.clone();
    row()
        .key(format!("graph-node-{index}"))
        .pin(
            Some(node.pos[0] - NODE_W / 2.0),
            Some(node.pos[1] - NODE_H / 2.0),
            None,
            None,
        )
        .size(NODE_W, NODE_H)
        .px(9.0)
        .gap(7.0)
        .radius(9.0)
        .center_y()
        .fill(k.alpha(accent, if dim { 0.05 } else { 0.12 }))
        .border(
            1.0,
            if dim {
                k.c.border_muted
            } else {
                k.alpha(accent, 0.5)
            },
        )
        .hover(k.c.hover)
        .press(k.c.pressed)
        .cursor(Cursor::Pointer)
        .role("button")
        .label(filter_by_tag(tag))
        .on_hover_change(move |s: &mut State, on: bool, tx: &mut Tx| {
            if on {
                s.graph_tag_hover = Some(hover.clone());
                s.graph_hover = Some(index);
                graph_press_motion(s, tx);
            } else {
                if s.graph_tag_hover.as_deref() == Some(hover.as_str()) {
                    s.graph_tag_hover = None;
                }
                if s.graph_hover == Some(index) {
                    s.graph_hover = None;
                    graph_press_motion(s, tx);
                }
            }
        })
        .on_press_tx(move |s: &mut State, tx: &mut Tx| {
            s.set_note_tag_filter(&filter);
            graph_press_motion(s, tx);
        })
        .on_drag(move |s: &mut State, d: &mut Drag, _: &mut Tx| s.drag_node_at(index, d))
        .child(el().size(6.0, 6.0).radius(3.0).fill(if dim {
            k.alpha(accent, 0.25)
        } else {
            accent
        }))
        .child(
            text(format!("#{tag}"))
                .font(rune::TextStyle::new(12.0, 500.0))
                .color(if dim { k.c.text_faint } else { accent })
                .truncate()
                .grow(1.0),
        )
}

/// #294: a tag node drawn as a dot, the same treatment a note gets when the
/// graph is zoomed out or isolated. It still filters on a click and still
/// drags by index; it takes no keyboard focus and shows no hover card.
fn tag_dot(s: &State, k: &Kit, index: usize, node: &GNode) -> El {
    let tag = node
        .kind
        .tag()
        .expect("a tag node carries its tag in its kind")
        .to_owned();
    // Like `node_dot`: a tag outside the active focus neighbourhood dims down.
    let dim = highlight_focus(s).is_some_and(|f| !in_focus_neighbourhood(s, f, index));
    let accent = k.c.text_accent;
    let degree = s.vault.notes_with_tag(&tag).len();
    let side = dot_size(s.graph.nodes.len(), degree);
    let filter = tag;
    el().key(format!("graph-node-{index}"))
        .pin(
            Some(node.pos[0] - side / 2.0),
            Some(node.pos[1] - side / 2.0),
            None,
            None,
        )
        .size(side, side)
        .radius(side / 2.0)
        .fill(if dim {
            k.alpha(accent, 0.25)
        } else {
            k.alpha(accent, 0.7)
        })
        .border(
            1.0,
            if dim {
                k.c.border_muted
            } else {
                k.c.border_base
            },
        )
        .hover(k.c.hover)
        .press(k.c.pressed)
        .cursor(Cursor::Pointer)
        .on_hover_change(move |s: &mut State, on: bool, tx: &mut Tx| {
            if on {
                s.graph_hover = Some(index);
                graph_press_motion(s, tx);
            } else if s.graph_hover == Some(index) {
                s.graph_hover = None;
                graph_press_motion(s, tx);
            }
        })
        .on_press_tx(move |s: &mut State, tx: &mut Tx| {
            s.set_note_tag_filter(&filter);
            graph_press_motion(s, tx);
        })
        .on_drag(move |s: &mut State, d: &mut Drag, _: &mut Tx| s.drag_node_at(index, d))
}

/// Colour spring for a graph press. Reduced motion lands the dim/selection
/// change in the same frame, matching the camera's snap.
fn graph_press_motion(s: &State, tx: &mut Tx) {
    tx.color_motion(HIGHLIGHT_SPRING);
    if s.reduced_motion() {
        tx.instant();
    }
}

fn controls(s: &State, k: &Kit) -> El {
    if s.compact() {
        return phone_controls(s, k);
    }
    let width = (crate::view::main_width(s) - 28.0).max(120.0);
    row()
        .pin(Some(14.0), Some(14.0), None, None)
        .max_w(width)
        .min_w(0.0)
        .flex_wrap()
        // At 200% text this row already fills a small canvas; scaling its gap
        // would push the Reset action out of view.
        .gap(6.0)
        .child(scope_switch(s, k))
        .child(graph_search(s, k))
        .child(chip(
            s,
            k,
            t(TextKey::GraphActionFit),
            &ic::EXPAND,
            "graph-fit",
            false,
            |s: &mut State| s.fit_graph(),
        ))
        .child(chip(
            s,
            k,
            t(TextKey::GraphActionReset),
            &ic::REFRESH,
            "graph-reset",
            false,
            |s: &mut State| s.reset_graph(),
        ))
        .child(chip(
            s,
            k,
            t(TextKey::GraphActionIsolate),
            &ic::SHARE,
            "graph-isolate",
            s.graph_isolate,
            |s: &mut State| s.toggle_graph_isolate(),
        ))
}

/// GRP-03: type a title or path, Enter selects the best match and centres it.
fn graph_search(s: &State, k: &Kit) -> El {
    if s.compact() {
        return phone_graph_search(s, k);
    }
    let touch = s.touch_chrome();
    let width = (crate::view::main_width(s) - 44.0).clamp(120.0, 174.0);
    search_shell(
        s,
        k,
        row()
            .h(if touch { PHONE_TOUCH } else { 30.0 })
            .w(width)
            .max_w(width)
            .min_w(0.0)
            .shrink()
            .px(s.spaced(8.0))
            .gap(s.spaced(6.0))
            .radius(7.0)
            .center_y(),
        12.0,
    )
}

/// #376: only the scope switch and the three icon actions fit one phone row.
/// Find-node gets its own full-width row below; the keys and actions are the
/// same as on desktop.
fn phone_controls(s: &State, k: &Kit) -> El {
    row()
        .pin(
            Some(PAGE_PAD_X_COMPACT),
            Some(PAGE_PAD_X_COMPACT),
            Some(PAGE_PAD_X_COMPACT),
            None,
        )
        .gap(s.spaced(6.0))
        .child(scope_switch(s, k))
        .child(phone_chip(s, k, phone_fit(false), |s: &mut State| {
            s.fit_graph()
        }))
        .child(phone_chip(s, k, phone_fit(true), |s: &mut State| {
            s.reset_graph()
        }))
        .child(phone_chip(
            s,
            k,
            PhoneChip {
                key: "graph-isolate",
                label: t(TextKey::GraphActionIsolate),
                glyph: &ic::SHARE,
                on: s.graph_isolate,
                wide: false,
            },
            |s: &mut State| s.toggle_graph_isolate(),
        ))
}

/// The fit/reset specs differ only in label, glyph and key.
fn phone_fit(reset: bool) -> PhoneChip<'static> {
    if reset {
        PhoneChip {
            key: "graph-reset",
            label: t(TextKey::GraphActionReset),
            glyph: &ic::REFRESH,
            on: false,
            wide: false,
        }
    } else {
        PhoneChip {
            key: "graph-fit",
            label: t(TextKey::GraphActionFit),
            glyph: &ic::EXPAND,
            on: false,
            wide: false,
        }
    }
}

/// A phone takes the find-node field out of the control row and gives it a
/// full-width touch-sized row of its own. The field keeps its desktop key,
/// accessible name and submit behaviour.
fn phone_graph_search(s: &State, k: &Kit) -> El {
    search_shell(
        s,
        k,
        row()
            .pin(
                Some(PAGE_PAD_X_COMPACT),
                Some(PHONE_SEARCH_TOP),
                Some(PAGE_PAD_X_COMPACT),
                None,
            )
            .h(PHONE_TOUCH)
            .px(s.spaced(10.0))
            .gap(s.spaced(8.0))
            .radius(10.0)
            .center_y(),
        16.0,
    )
}

/// The find-node box: only its shell size and glyph size differ between the
/// desktop field and the phone's full-width row.
fn search_shell(s: &State, k: &Kit, shell: El, glyph: f32) -> El {
    shell
        .key("graph-search-box")
        .fill(k.alpha(k.c.layer_02, 0.96))
        .border(
            1.0,
            if s.graph_query.focused {
                k.c.border_focus
            } else {
                k.c.border_base
            },
        )
        .cursor(Cursor::Text)
        .child(
            icon(&ic::MAGNIFYING_GLASS, glyph).color(if s.graph_query.focused {
                k.c.text_accent
            } else {
                k.c.icon_muted
            }),
        )
        .child(graph_search_field(s, k))
}

/// The shared find-node field: identical behaviour in both layouts.
fn graph_search_field(s: &State, k: &Kit) -> El {
    text_input(&s.graph_query, k.ty.ui_compact)
        .key("graph-search")
        .label(t(TextKey::GraphPageFindNode))
        .grow(1.0)
        .color(k.c.text_base)
        .caret(k.c.text_accent, k.selection())
        .placeholder(t(TextKey::GraphPageFindPlaceholder), k.c.text_faint)
        .on_edit(|s: &mut State| &mut s.graph_query)
        .on_submit(|s: &mut State, tx: &mut Tx| {
            s.reveal_graph_search();
            graph_press_motion(s, tx);
            // Return keys to the canvas so arrows/I work immediately.
            tx.blur();
        })
}

fn scope_switch(s: &State, k: &Kit) -> El {
    let touch = s.touch_chrome();
    row()
        .h(if touch { PHONE_TOUCH } else { 30.0 })
        .padding(if touch { 0.0 } else { s.spaced(3.0) })
        .gap(s.spaced(2.0))
        .radius(if touch { 10.0 } else { 7.0 })
        .fill(k.alpha(k.c.layer_02, 0.96))
        .border(1.0, k.c.border_base)
        .child(scope_button(
            s,
            k,
            t(TextKey::GraphScopeGlobal),
            Scope::Global,
            s.scope,
            "scope-global",
            touch,
        ))
        .child(scope_button(
            s,
            k,
            t(TextKey::GraphScopeLocal),
            Scope::Local,
            s.scope,
            "scope-local",
            touch,
        ))
}

fn scope_button(
    s: &State,
    k: &Kit,
    label: &str,
    scope: Scope,
    active: Scope,
    key: &str,
    touch: bool,
) -> El {
    let on = scope == active;
    let mut button = row()
        .key(key)
        .h(if touch { PHONE_TOUCH } else { 24.0 })
        .px(s.spaced(9.0))
        .radius(if touch { 8.0 } else { 5.0 })
        .center_y()
        .fill(if on { k.c.layer_03 } else { Color::TRANSPARENT })
        .hover(k.c.hover)
        .cursor(Cursor::Pointer)
        .role("button")
        .label(label.to_owned())
        .help(label.to_owned())
        .focusable(true)
        .focus_selected(on)
        .focus_ring(2.0, 1.0, k.c.text_accent)
        .press_on_return()
        .on_press_tx(move |s: &mut State, tx: &mut Tx| {
            s.set_scope(scope);
            graph_press_motion(s, tx);
        });
    if touch {
        // "Local" is narrower than 48pt at this font; pad it to a full touch
        // target instead of leaving a short edge on the scope switch.
        button = button.min_w(PHONE_TOUCH);
    }
    button.child(text(label).font(k.ty.small_medium).color(if on {
        k.c.text_base
    } else {
        k.c.text_muted
    }))
}

/// A control chip. `on` is the toggle state; plain chips pass false.
fn chip(
    s: &State,
    k: &Kit,
    label: &str,
    glyph: &'static rune::Icon,
    key: &str,
    on: bool,
    press: impl Fn(&mut State) + 'static,
) -> El {
    let touch = s.touch_chrome();
    let (fill, edge) = chip_tint(k, on);
    row()
        .key(key)
        .h(if touch { PHONE_TOUCH } else { 30.0 })
        .px(if touch { s.spaced(9.0) } else { 9.0 })
        .gap(if touch { s.spaced(6.0) } else { 6.0 })
        .radius(if touch { 10.0 } else { 7.0 })
        .center_y()
        .fill(fill)
        .border(1.0, edge)
        .hover(k.c.hover)
        .press(k.c.pressed)
        .cursor(Cursor::Pointer)
        .role("button")
        .label(label.to_owned())
        .help(label.to_owned())
        .focusable(true)
        .focus_selected(on)
        .focus_ring(2.0, 1.0, k.c.text_accent)
        .press_on_return()
        .on_press(press)
        .child(icon(glyph, 12.0).color(if on { k.c.text_accent } else { k.c.icon_muted }))
        .child(text(label).font(k.ty.small_medium).color(if on {
            k.c.text_base
        } else {
            k.c.text_muted
        }))
}

/// Fill and border shared by the desktop and phone action chips.
fn chip_tint(k: &Kit, on: bool) -> (Color, Color) {
    if on {
        (k.c.layer_03, k.c.text_accent)
    } else {
        (k.alpha(k.c.layer_02, 0.96), k.c.border_base)
    }
}

/// Spec for a phone action: the same key and catalog label in the top row and
/// in the sheet, with `wide` choosing the labelled sheet variant.
struct PhoneChip<'a> {
    key: &'a str,
    label: &'a str,
    glyph: &'static rune::Icon,
    on: bool,
    wide: bool,
}

/// A 48pt phone action. Icon-only in the top row; labelled and sharing the
/// row width in the sheet, so the two sheet buttons cannot clip or collide.
fn phone_chip(s: &State, k: &Kit, spec: PhoneChip<'_>, press: impl Fn(&mut State) + 'static) -> El {
    // A sheet button sits on the sheet's own layer-02 fill, so it needs the
    // lighter layer-03 to stay visible; top-row chips use the normal tint.
    let (fill, edge) = if spec.wide {
        (k.c.layer_03, k.c.border_base)
    } else {
        chip_tint(k, spec.on)
    };
    let button = row()
        .key(spec.key)
        .label(spec.label)
        .role("button")
        .h(PHONE_TOUCH)
        .px(s.spaced(if spec.wide { 10.0 } else { 0.0 }))
        .gap(s.spaced(if spec.wide { 6.0 } else { 0.0 }))
        .center_y()
        .radius(10.0)
        .fill(fill)
        .border(1.0, edge)
        .hover(k.c.hover)
        .press(k.c.pressed)
        .cursor(Cursor::Pointer)
        .focusable(true)
        .focus_ring(2.0, 1.0, k.c.text_accent)
        .press_on_return()
        .on_press(press)
        .child(icon(spec.glyph, if spec.wide { 14.0 } else { 16.0 }).color(
            if spec.wide || spec.on {
                k.c.text_accent
            } else {
                k.c.icon_muted
            },
        ));
    if spec.wide {
        return button.grow(1.0).min_w(0.0).child(
            text(spec.label)
                .font(k.ty.small_medium)
                .color(k.c.text_base)
                .truncate(),
        );
    }
    button.w(PHONE_TOUCH).center()
}

fn stats(s: &State, k: &Kit, notes: usize, tags: usize, edges: usize) -> El {
    let width = (crate::view::main_width(s) - 28.0).max(120.0);
    row()
        .key("graph-stats")
        .pin(None, Some(14.0), Some(14.0), None)
        .h(30.0)
        .max_w(width)
        .min_w(0.0)
        .px(s.spaced(10.0))
        .gap(s.spaced(6.0))
        .radius(7.0)
        .center_y()
        .fill(k.alpha(k.c.layer_02, 0.94))
        .border(1.0, k.c.border_base)
        .child(icon(&ic::SHARE, 12.0).color(k.c.icon_faint))
        .child(
            text(graph_stats_with_tags(notes, tags, edges))
                .font(crate::view::caption(k))
                .color(k.c.text_muted)
                .min_w(0.0)
                .truncate(),
        )
}

/// The shell of the selected-node card. Desktop keeps its 248pt corner card;
/// the phone variant becomes a full-width sheet pinned above the nav bar.
fn info_card(s: &State, compact: bool, k: &Kit) -> El {
    let card = col().key("graph-info");
    if compact {
        card.pin(
            Some(PAGE_PAD_X_COMPACT),
            None,
            Some(PAGE_PAD_X_COMPACT),
            Some(PAGE_PAD_X_COMPACT),
        )
        .px(s.spaced(12.0))
        .py(s.spaced(10.0))
        .gap(s.spaced(4.0))
        .radius(12.0)
    } else {
        card.pin(Some(14.0), None, None, Some(14.0))
            .w(if s.touch_chrome() { 272.0 } else { 248.0 })
            .px(s.spaced(13.0))
            .py(s.spaced(11.0))
            .gap(s.spaced(5.0))
            .radius(10.0)
    }
    .fill(k.alpha(k.c.layer_02, 0.97))
    .border(1.0, k.c.border_base)
    .shadow(10.0, 26.0, k.alpha(k.c.black, 0.34))
}

/// #294: hovering a tag node replaces the note info card's links count with
/// the tag and the number of notes carrying it.
fn tag_info(s: &State, k: &Kit, tag: &str, count: usize) -> El {
    info_card(s, false, k)
        .child(
            text(format!("#{tag}"))
                .font(k.ty.ui_medium)
                .color(k.c.text_base)
                .truncate(),
        )
        .child(
            text(notes(count))
                .font(crate::view::caption(k))
                .color(k.c.text_muted),
        )
        .child(
            text(filter_by_tag(tag))
                .font(crate::view::caption(k))
                .color(k.c.text_faint),
        )
}

fn info(s: &State, k: &Kit) -> El {
    if s.compact() {
        return info_compact(s, k);
    }
    if let Some(tag) = &s.graph_tag_hover {
        return tag_info(s, k, tag, s.vault.notes_with_tag(tag).len());
    }
    let Some(id) = s.selected else { return el() };
    let note = &s.vault.notes[id];
    let stats = graph_links(note.links.len(), note.backlinks.len());
    info_card(s, false, k)
        .child(
            text(t(TextKey::GraphPageSelected))
                .font(rune::TextStyle::new(9.0, 650.0).tracking(0.9))
                .color(k.c.text_faint),
        )
        .child(
            text(note.title.clone())
                .font(k.ty.ui_medium)
                .color(k.c.text_base)
                .truncate(),
        )
        .child(
            text(note.rel.clone())
                .font(crate::view::caption(k))
                .color(k.c.text_faint)
                .truncate(),
        )
        .child(
            text(stats)
                .font(crate::view::caption(k))
                .color(k.c.text_muted),
        )
        .child(
            row()
                .mt(s.spaced(4.0))
                .gap(s.spaced(6.0))
                .min_w(0.0)
                .flex_wrap()
                .child(chip(
                    s,
                    k,
                    t(TextKey::GraphActionOpenNote),
                    &ic::OPEN_FILE,
                    "graph-open-note",
                    false,
                    move |s: &mut State| s.open_note(id),
                ))
                .child(if s.scope == Scope::Local {
                    chip(
                        s,
                        k,
                        t(TextKey::GraphScopeGlobal),
                        &ic::SHARE,
                        "graph-scope",
                        false,
                        move |s: &mut State| s.set_scope(Scope::Global),
                    )
                } else {
                    chip(
                        s,
                        k,
                        t(TextKey::GraphScopeLocal),
                        &ic::SHARE,
                        "graph-scope",
                        false,
                        move |s: &mut State| s.set_scope(Scope::Local),
                    )
                }),
        )
}

/// #376: the selected-node card becomes a bottom sheet on a phone. It spans
/// the canvas width above the navigation bar, wraps its actions in two
/// full-height buttons, and drops the desktop's fixed 248pt width and corner
/// pin that clipped the labels and collided with the hint strip.
fn info_compact(s: &State, k: &Kit) -> El {
    if let Some(tag) = &s.graph_tag_hover {
        return info_card(s, true, k)
            .child(
                text(format!("#{tag}"))
                    .font(k.ty.ui_medium)
                    .color(k.c.text_base)
                    .truncate(),
            )
            .child(
                text(notes(s.vault.notes_with_tag(tag).len()))
                    .font(crate::view::caption(k))
                    .color(k.c.text_muted),
            );
    }
    let Some(id) = s.selected else { return el() };
    let note = &s.vault.notes[id];
    let stats = graph_links(note.links.len(), note.backlinks.len());
    info_card(s, true, k)
        .child(
            row()
                .gap(s.spaced(6.0))
                .center_y()
                .child(
                    text(t(TextKey::GraphPageSelected))
                        .font(rune::TextStyle::new(9.0, 650.0).tracking(0.9))
                        .color(k.c.text_faint),
                )
                .child(
                    text(note.title.clone())
                        .font(k.ty.ui_medium)
                        .color(k.c.text_base)
                        .truncate()
                        .grow(1.0),
                ),
        )
        .child(
            text(note.rel.clone())
                .font(crate::view::caption(k))
                .color(k.c.text_faint)
                .truncate(),
        )
        .child(
            text(stats)
                .font(crate::view::caption(k))
                .color(k.c.text_muted),
        )
        .child(
            row()
                .mt(s.spaced(2.0))
                .gap(s.spaced(8.0))
                .min_w(0.0)
                .flex_wrap()
                .child(phone_chip(
                    s,
                    k,
                    PhoneChip {
                        key: "graph-open-note",
                        label: t(TextKey::GraphActionOpenNote),
                        glyph: &ic::OPEN_FILE,
                        on: false,
                        wide: true,
                    },
                    move |s: &mut State| s.open_note(id),
                ))
                .child(phone_chip(
                    s,
                    k,
                    PhoneChip {
                        key: "graph-scope",
                        label: if s.scope == Scope::Local {
                            t(TextKey::GraphScopeGlobal)
                        } else {
                            t(TextKey::GraphScopeLocal)
                        },
                        glyph: &ic::SHARE,
                        on: false,
                        wide: true,
                    },
                    if s.scope == Scope::Local {
                        |s: &mut State| s.set_scope(Scope::Global)
                    } else {
                        |s: &mut State| s.set_scope(Scope::Local)
                    },
                )),
        )
}

fn hint(s: &State, k: &Kit) -> El {
    let width = (crate::view::main_width(s) - 28.0).max(120.0);
    row()
        .key("graph-hint")
        .pin(None, None, Some(14.0), Some(14.0))
        .min_h(26.0)
        .max_w(width)
        .min_w(0.0)
        // The hint can already exceed a small canvas at 200% text; scaling its
        // gutters would change which words are clipped, so keep it fixed.
        .px(9.0)
        .radius(6.0)
        .center_y()
        .fill(k.alpha(k.c.bg_deep, 0.78))
        .child(
            text(t(TextKey::GraphPageHint))
                .font(crate::view::caption(k))
                .color(k.c.text_faint)
                .wrap()
                .min_w(0.0),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    use muninn_core::testing::linked_vault;

    /// #190: the drawn dot must never be wider than the layout's packed
    /// envelope, so the view cannot show dots overlapping a clean layout.
    #[test]
    fn a_dot_never_exceeds_the_packed_envelope() {
        for n in [15usize, 90, 405, 600, 1000, 2000] {
            let envelope = marker_extent(n);
            for degree in [0usize, 1, 4, 9, 12, 40] {
                let side = dot_size(n, degree);
                assert!(
                    side <= envelope - DOT_PACK_PAD + 1e-4,
                    "{n} notes, degree {degree}: dot {side:.2} exceeds envelope {envelope:.2}"
                );
            }
        }
        // Below card country the envelope is the full 45 pt marker, so an
        // ordinary dot keeps its long-standing 28 pt size.
        assert_eq!(dot_size(15, 0), DOT);
    }

    /// #545: reciprocal links count once, and a hub's degree is its number of
    /// unique neighbours.
    #[test]
    fn degree_counts_unique_neighbours() {
        let tmp = muninn_core::testing::TempVault::new(&[
            ("a.md", "# A\n\n[[b]]\n"),
            ("b.md", "# B\n\n[[a]]\n"),
            ("hub.md", "# Hub\n\n[[x]] [[y]] [[z]] [[hub]]\n"),
            ("x.md", "# X\n\n[[hub]]\n"),
            ("y.md", "# Y\n\n[[hub]]\n"),
            ("z.md", "# Z\n"),
        ]);
        let vault = tmp.load();
        let by = |rel: &str| {
            vault
                .notes
                .iter()
                .find(|n| n.rel == rel)
                .unwrap_or_else(|| panic!("note {rel}"))
        };
        let a = by("a.md");
        assert_eq!(
            (a.links.len(), a.backlinks.len()),
            (1, 1),
            "fixture is mutual"
        );
        assert_eq!(note_degree(a), 1, "A <-> B is one neighbour");
        assert_eq!(note_degree(by("b.md")), 1);
        assert_eq!(
            note_degree(by("hub.md")),
            3,
            "three unique neighbours, self-link ignored"
        );
        assert_eq!(note_degree(by("x.md")), 1);
        assert_eq!(note_degree(by("z.md")), 1);
    }

    /// #190 slice 2 + #540: Global LOD is density-aware at fit zoom, then
    /// graduates out of dots once the user zooms in (`DENSE_CARD_ZOOM`). The
    /// 116–118 band fits at 0.607/0.623 — above `LOD_ZOOM` yet still in marker
    /// country — so it draws dots at fit zoom, and reveals cards when zoomed in.
    #[test]
    fn global_lod_flips_on_density_before_the_zoom_cliff() {
        for (n, fit) in [(116usize, 0.607f32), (118, 0.623)] {
            assert!(!cards_fit(n), "{n} notes are marker country");
            assert!(fit >= LOD_ZOOM, "{n} fits above the zoom cliff at {fit}");
            assert!(
                graph_dots_only(Scope::Global, fit, n),
                "{n} notes at fit zoom {fit} must draw dots"
            );
            assert!(
                graph_dots_only(Scope::Global, DENSE_CARD_ZOOM - 0.01, n),
                "{n} notes stay in dots below DENSE_CARD_ZOOM"
            );
            assert!(
                !graph_dots_only(Scope::Global, DENSE_CARD_ZOOM, n),
                "#540: zooming into {n} notes at DENSE_CARD_ZOOM must reveal cards"
            );
            assert!(
                !graph_dots_only(Scope::Global, 1.5, n),
                "#540: zooming into {n} notes at 1.5x must reveal cards"
            );
        }
        // 90 notes still have room for cards, and its ~0.602 fit zoom keeps
        // them; the zoom rule still applies below the cliff.
        assert!(cards_fit(90));
        assert!(!graph_dots_only(Scope::Global, 0.602, 90));
        assert!(graph_dots_only(Scope::Global, 0.599, 90));

        // Local keeps its old zoom-only rule.
        assert!(!graph_dots_only(Scope::Local, 0.607, 116));
        assert!(graph_dots_only(Scope::Local, 0.549, 116));
    }

    /// Run the graph to the app's settled state (30 quiet frames).
    ///
    /// The budget is deliberately far above the ~120 frames Linux needs: the
    /// settle path is platform-sensitive (Windows needs more frames, and the
    /// layout crate already allows 8k–12k in its own long-running tests). The
    /// test still stops at the first 30 quiet frames, so a fast platform pays
    /// nothing for the headroom.
    fn settle(g: &mut muninn_graph::Graph) {
        let mut quiet = 0;
        for _ in 0..12_000 {
            if g.step() {
                quiet = 0;
            } else {
                quiet += 1;
                if quiet == 30 {
                    return;
                }
            }
        }
        panic!("layout must settle within 12,000 frames");
    }

    /// A graph state for `n` notes, settled and in Global scope.
    fn settled_state(tmp: &muninn_core::testing::TempVault) -> State {
        let state_home = tmp.path().with_extension("state");
        let mut s = State::with_state_home(tmp.path().to_path_buf(), state_home);
        // Above 100 notes the startup scan is chunked (as in the app); finish
        // it before reading the vault.
        while s.loading() {
            s.scan_tick();
        }
        s.scope = Scope::Global;
        s.graph_isolate = false;
        settle(&mut s.graph);
        s
    }

    /// Whether two axis-aligned footprints around node centres overlap.
    fn footprints_overlap(a: ([f32; 2], [f32; 2]), b: ([f32; 2], [f32; 2])) -> bool {
        (a.0[0] - b.0[0]).abs() < (a.1[0] + b.1[0]) / 2.0
            && (a.0[1] - b.0[1]).abs() < (a.1[1] + b.1[1]) / 2.0
    }

    /// The drawn footprints of `ids` as `node_footprint` would draw them.
    fn footprints(s: &State, ids: &[usize]) -> Vec<([f32; 2], [f32; 2])> {
        ids.iter()
            .map(|&id| node_footprint(s, id).expect("a visible node has a footprint"))
            .collect()
    }

    fn assert_no_overlaps(what: &str, shapes: &[([f32; 2], [f32; 2])]) {
        for i in 0..shapes.len() {
            for j in i + 1..shapes.len() {
                assert!(
                    !footprints_overlap(shapes[i], shapes[j]),
                    "{what}: footprints {:?} and {:?} overlap",
                    shapes[i],
                    shapes[j]
                );
            }
        }
    }

    /// #190 slice 2: in the 116–118 band only the selected neighbourhood keeps
    /// a card; every other visible note is a dot, and no two drawn dots overlap
    /// at fit zoom.
    #[test]
    fn the_116_to_118_band_draws_only_the_selected_neighbourhood() {
        for n in [116usize, 118] {
            let tmp = linked_vault(n);
            let mut s = settled_state(&tmp);
            let selected = s.vault.notes[0].id;
            s.selected = Some(selected);
            // The reported fit zooms for the band (issue #190 measurement).
            s.cam.set([0.0, 0.0], if n == 116 { 0.607 } else { 0.623 });
            let visible = s.visible_notes();
            let dots_only = graph_dots_only(s.scope, s.cam.zoom(), visible.len());
            assert!(dots_only, "{n} notes at fit zoom must draw dots");
            let mut cards = Vec::new();
            let mut dots = Vec::new();
            for &id in &visible {
                if node_is_dot(&s, id, dots_only, false, None) {
                    dots.push(id);
                } else {
                    cards.push(id);
                }
            }
            assert!(
                cards.len() <= 10,
                "{n} notes draw {} cards; only the selected neighbourhood (≤10) may",
                cards.len()
            );
            assert!(cards.contains(&selected), "the selection keeps its card");
            assert_eq!(
                cards.len() + dots.len(),
                visible.len(),
                "every visible note is drawn exactly once"
            );
            assert!(
                cards.len() < visible.len(),
                "{n} notes must not draw every card"
            );
            // Dots must not overlap: the layout packs at the marker envelope.
            // The few neighbourhood cards may still overlap each other — card
            // space is only reserved below `cards_fit`, and reserving it at
            // every density is an explicit non-goal of #190.
            assert_no_overlaps(&format!("{n} dots"), &footprints(&s, &dots));
        }
    }

    /// #190 slice 2: 90 notes are still card country, so Global draws all 90
    /// cards at its fit zoom and the packed layout keeps them apart.
    #[test]
    fn a_90_note_global_view_draws_every_card_without_overlap() {
        let tmp = linked_vault(90);
        let mut s = settled_state(&tmp);
        s.selected = None;
        s.cam.set([0.0, 0.0], 0.602);
        let visible = s.visible_notes();
        let dots_only = graph_dots_only(s.scope, s.cam.zoom(), visible.len());
        assert!(!dots_only, "90 notes keep cards at fit zoom");
        for &id in &visible {
            assert!(
                !node_is_dot(&s, id, dots_only, false, None),
                "no node is a dot at 90 notes"
            );
        }
        assert_eq!(visible.len(), 90);
        assert_no_overlaps("90 cards", &footprints(&s, &visible));
    }

    /// #540: zooming into a dense vault (160 notes) reveals non-overlapping
    /// cards beyond the selected neighbourhood, while staying dots at fit zoom.
    #[test]
    fn dense_vault_reveals_non_overlapping_cards_when_zoomed_in() {
        let tmp = linked_vault(160);
        let mut s = settled_state(&tmp);
        let selected = s.vault.notes[0].id;
        s.selected = Some(selected);
        let visible = s.visible_notes();
        let visible_nodes = s.visible_nodes();

        // At fit zoom (~0.5), only the selected neighbourhood gets cards.
        s.cam.set([0.0, 0.0], 0.5);
        let dots_fit = graph_dots_only(s.scope, s.cam.zoom(), visible_nodes.len());
        assert!(dots_fit, "160 notes at 0.5x stay in dots");
        let fit_cards: Vec<usize> = visible
            .iter()
            .copied()
            .filter(|&id| !node_is_dot(&s, id, dots_fit, false, None))
            .collect();
        assert!(fit_cards.len() <= 10);

        // Zoom in to 1.2x centred on the world: non-neighbour cards reveal
        // without overlapping each other.
        let world_centre = [WORLD[0] / 2.0, WORLD[1] / 2.0];
        let focused = muninn_graph::Camera::default().focused_on(world_centre, s.canvas, 1.2);
        s.cam.set(focused.pan(), focused.zoom());
        let dots_zoomed = graph_dots_only(s.scope, s.cam.zoom(), visible_nodes.len());
        assert!(!dots_zoomed, "160 notes at 1.2x exit dots-only");
        let revealed =
            dense_revealed_cards(&s, &visible, &visible_nodes, dots_zoomed, viewport_rect(&s))
                .expect("dense zoom reveal active");
        let extra_cards: Vec<usize> = visible
            .iter()
            .copied()
            .filter(|&id| {
                !node_is_dot(&s, id, dots_zoomed, false, Some(&revealed)) && !is_neighbour(&s, id)
            })
            .collect();
        assert!(
            !extra_cards.is_empty(),
            "zooming into a 160-note vault must reveal labels beyond the selection neighbourhood"
        );
        // No two newly revealed cards may overlap each other.
        assert_no_overlaps("dense zoomed cards", &footprints(&s, &extra_cards));
    }

    /// #540: `node_footprint` must use `visible_nodes().len()` (including tag
    /// nodes) just like `graph()`, so a vault whose notes+tags cross
    /// `cards_fit` agrees on dot vs card footprints.
    #[test]
    fn node_footprint_counts_tag_nodes_like_graph() {
        // 108 notes (cards_fit(108) == true) + 5 tags = 113 visible nodes
        // (cards_fit(113) == false).
        let files: Vec<(String, String)> = (0..108)
            .map(|i| {
                let tag = format!("#tag{}", i % 5);
                let body = format!("# Note {i:03}\n\n{tag}\n");
                (format!("Note {i:03}.md"), body)
            })
            .collect();
        let refs: Vec<(&str, &str)> = files
            .iter()
            .map(|(name, body)| (name.as_str(), body.as_str()))
            .collect();
        let tmp = muninn_core::testing::TempVault::new(&refs);
        let mut s = settled_state(&tmp);
        s.selected = Some(0);
        // Zoom 0.62 is between LOD_ZOOM (0.6) and DENSE_CARD_ZOOM (0.85):
        // 108 notes alone would draw cards, but 113 visible nodes draw dots.
        assert!(cards_fit(s.visible_notes().len()));
        assert!(!cards_fit(s.visible_nodes().len()));
        s.cam.set([0.0, 0.0], 0.62);
        let (_, size) = node_footprint(&s, 50).expect("footprint for non-selected note");
        assert!(
            size[0] < NODE_W,
            "node_footprint must draw a dot when notes+tags exceed cards_fit, got {size:?}"
        );
    }

    /// #541: selecting or hovering a node classifies edges into incident,
    /// in-neighbourhood, and dimmed, and dims unrelated edges below incident
    /// and base alpha/width.
    #[test]
    fn edge_emphasis_dims_unrelated_and_tracks_hover() {
        let tmp = muninn_core::testing::TempVault::new(&[
            ("A.md", "# A\n\n[[B]] [[C]] #work\n"),
            ("B.md", "# B\n\n[[C]] #work\n"),
            ("C.md", "# C\n"),
            ("D.md", "# D\n\n[[E]] #play\n"),
            ("E.md", "# E\n"),
        ]);
        let mut s = settled_state(&tmp);
        let a = s.vault.resolve("A").expect("A");
        let b = s.vault.resolve("B").expect("B");
        let c = s.vault.resolve("C").expect("C");
        let d = s.vault.resolve("D").expect("D");
        let e = s.vault.resolve("E").expect("E");
        let work_tag = s
            .graph
            .nodes
            .iter()
            .position(|n| n.kind.tag() == Some("work"))
            .expect("#work tag node");
        let play_tag = s
            .graph
            .nodes
            .iter()
            .position(|n| n.kind.tag() == Some("play"))
            .expect("#play tag node");

        // Unfocused: every edge uses normal Neighbourhood emphasis.
        s.selected = None;
        s.graph_hover = None;
        assert_eq!(edge_emphasis(&s, a, b), EdgeEmphasis::Neighbourhood);
        assert_eq!(edge_emphasis(&s, d, e), EdgeEmphasis::Neighbourhood);

        // Selecting A highlights incident edges, keeps B-C and B-#work in
        // neighbourhood, and dims unrelated D-E and D-#play.
        s.selected = Some(a);
        assert_eq!(edge_emphasis(&s, a, b), EdgeEmphasis::Incident);
        assert_eq!(edge_emphasis(&s, a, c), EdgeEmphasis::Incident);
        assert_eq!(edge_emphasis(&s, a, work_tag), EdgeEmphasis::Incident);
        assert_eq!(edge_emphasis(&s, b, c), EdgeEmphasis::Neighbourhood);
        assert_eq!(edge_emphasis(&s, b, work_tag), EdgeEmphasis::Neighbourhood);
        assert_eq!(edge_emphasis(&s, d, e), EdgeEmphasis::Dimmed);
        assert_eq!(edge_emphasis(&s, d, play_tag), EdgeEmphasis::Dimmed);

        // Hovering D previews D's neighbourhood while A remains selected.
        s.graph_hover = Some(d);
        assert_eq!(edge_emphasis(&s, d, e), EdgeEmphasis::Incident);
        assert_eq!(edge_emphasis(&s, d, play_tag), EdgeEmphasis::Incident);
        assert_eq!(edge_emphasis(&s, a, b), EdgeEmphasis::Dimmed);
        assert_eq!(edge_emphasis(&s, b, c), EdgeEmphasis::Dimmed);

        // Hovering #work highlights its incident note edges and dims D-E.
        s.graph_hover = Some(work_tag);
        assert_eq!(edge_emphasis(&s, a, work_tag), EdgeEmphasis::Incident);
        assert_eq!(edge_emphasis(&s, b, work_tag), EdgeEmphasis::Incident);
        assert_eq!(edge_emphasis(&s, a, b), EdgeEmphasis::Neighbourhood);
        assert_eq!(edge_emphasis(&s, d, e), EdgeEmphasis::Dimmed);

        // Visual style strictly steps down in width and alpha.
        let kit = rune_kit::Kit::neutral(true);
        let (w_inc, c_inc) = edge_style(&kit, EdgeEmphasis::Incident);
        let (w_nbr, c_nbr) = edge_style(&kit, EdgeEmphasis::Neighbourhood);
        let (w_dim, c_dim) = edge_style(&kit, EdgeEmphasis::Dimmed);
        assert!(w_inc > w_nbr && w_nbr > w_dim);
        assert!(c_inc.a > c_nbr.a && c_nbr.a > c_dim.a);
    }
}
