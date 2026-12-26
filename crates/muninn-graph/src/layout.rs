//! A deterministic force-directed layout for a vault's link graph.
//!
//! Disconnected notes and components have no link springs, so they would drift
//! far from the main cluster under pairwise repulsion and stretch the fitted
//! graph around empty space (#542). They get a stronger pull toward the largest
//! component's centroid; a connected vault takes the original force path.
//!
//! Nodes start on a golden-angle spiral seeded by their vault-relative path,
//! so the same vault lays out the same way every launch (duplicate titles in
//! different folders seed to different angles). Repulsion, link springs,
//! gravity and damping then settle it. Note nodes occupy indices
//! `[0, notes.len())` so their index is their note id; #294 tag nodes follow
//! them and join notes with edges. Positions survive a save or a new node
//! because [`Graph::sync`] keeps them by `rel` (a note's path or `#<tag>`),
//! not by title.
//!
//! Vaults up to [`EXHAUSTIVE_LIMIT`] notes use the original all-pairs passes,
//! so their layout is unchanged. Larger vaults bucket nodes into a uniform
//! grid; cells are scanned in a fixed order and repulsion strength is
//! normalised by density, which keeps a 2000-note graph both fast and finite
//! instead of pinning every node at `MAX_SPEED`.
//!
//! Dense vaults also seed inside the world instead of clamping a spiral that is
//! wider than the world against the walls, and they settle under a heat-aware
//! dormancy rule: once heat has decayed to zero and no node still moves faster
//! than `0.4 pt/step`, the simulation stops (`Graph::step` returns false) with a
//! bounded, sub-pixel residual. Heat is a progress-aware schedule, not a fixed
//! timer: it cools slowly while the layout still moves at least `0.25 pt/step`
//! per node on average (capped at 250 steps — about four seconds at 60 fps) and
//! at the original rate once it does not, so a large vault keeps arranging
//! itself while it measurably improves but always stops. A dense blob is eased
//! back inside `0.84` of each half-extent, so the longer settle uses the world's
//! usable area instead of piling nodes on the hard edge clamp.
//! [`Graph::reheat`] wakes it again. Vaults below the density-scaled link
//! regime (about 60 notes) keep the original fixed timer and never take these
//! branches, so the 15-note sample's settled positions stay bit-identical.
//!
//! A vault dense enough that its drawn footprint cannot all fit at the force
//! equilibrium is packed when its heat runs out: the last overlaps are pushed
//! apart to the drawn footprint (cards while they fit, the density-scaled
//! [`marker_extent`] above that), then the layout freezes. Without that final
//! pack the two-pass separation loses a tug-of-war with the forces every step
//! and the settled graph keeps cards or markers on top of each other (#136).
//!
//! The footprint has no density cutoff (#190): at every N a marker packs to
//! `min(DOT_SEP, sqrt(SEP_FULL_FILL × world area / n))`, the same envelope the
//! separation and packing use and the UI's dot size is capped to. A blob that
//! the forces have pressed against the walls cannot make room by growing, so
//! the bounded pack also compacts a wall-bound blob toward a target bbox
//! instead of only growing it.
//!
//! Link length, spring stiffness and repulsion scale with density as well
//! (#190). A fixed 175 pt link asks for more area than the fixed world has at a
//! few hundred notes, so the rest length becomes
//! `min(175, 0.88 × sqrt(world area / n))` and the spring and repulsion are
//! raised while that length is below its cap. Vaults of about 60 notes or fewer
//! still see the original 175 pt / 0.008 / 13,000 constants, so the 15-note
//! sample's force field is untouched.
//!
//! A dense layout can sit in a limit cycle above the dormancy gate (seen on
//! macOS arm64). A stall guard stops it: positions are compared over a 300-step
//! window and frozen when the layout ends where it began — unless the packed
//! envelope is still violated — with a 3,600-step hard bound as the backstop,
//! so no density can keep the window awake forever (#144). The hard bound is
//! the last resort: it records a freeze that still overlaps, and the pack runs
//! first so a fixture it can pack never reaches it.

use std::collections::{HashMap, HashSet};

use muninn_core::Vault;

/// The fixed world the layout lives in, in points.
pub const WORLD: [f32; 2] = [1800.0, 1300.0];
pub const NODE_W: f32 = 136.0;
pub const NODE_H: f32 = 38.0;

/// Repulsion for vaults whose links are still the original [`LINK_LEN`] (at
/// most ~59 notes). Keeping this branch exact is what leaves the 15-note sample
/// bit-identical.
const REPULSION: f32 = 13000.0;
/// Repulsion once links are density-scaled. Shortened links alone leave the
/// graph's local structure too tight for the world: the springs pull linked
/// notes together faster than the old 13,000 can keep the blob open, and the
/// settled edges then cross the canvas (measured p90 ~1,030 / ~870 pt at 600 /
/// 1,000 notes before this retune). Balancing the shorter links against a
/// stronger repulsion keeps the graph spread over the world while its edges stay
/// short: with the fixed 175 pt link this constant would destabilise small
/// vaults, so it applies only where [`link_len`] has already shrunk. 34,200 is
/// measured against the stride and hub fixtures; nearby values are chaotic
/// (31,500 and 34,400 fail to settle the fixture suite in this harness), so this
/// one is pinned by the tests.
const REPULSION_DENSE: f32 = 34200.0;
/// Small vaults keep the exhaustive 800 cutoff (this constant is unchanged);
/// above this many nodes it tapers with `1/sqrt(n)` so a 2000-note world can
/// afford the pass (800 exceeds the world, leaving no pair pruning). The
/// omitted far wake stays below gravity at ordinary displacements while the
/// grid keeps the result deterministic. (Repulsion and link length were later
/// retuned for spacing, so the settled graph does move from its pre-tuning
/// self; only this cutoff is the pre-grid value.)
const EXHAUSTIVE_LIMIT: usize = 200;
const REPULSION_CUTOFF_SMALL: f32 = 800.0;
const REPULSION_CUTOFF_MIN: f32 = 220.0;
/// A 5×5 cell window covers a cutoff when the cell is half of it.
const REPULSION_CELL_DIVISOR: f32 = 2.0;
/// A node card may grow to 1.18× for a hub (see the UI), which stays inside
/// the separation pads below.
const SEP_PAD_X: f32 = 40.0;
const SEP_PAD_Y: f32 = 22.0;
/// Separation only acts when both spans overlap, so cells are the overlap
/// reach in each axis: a 3×3 window is the whole candidate set.
const SEP_CELL_X: f32 = NODE_W + SEP_PAD_X;
const SEP_CELL_Y: f32 = NODE_H + SEP_PAD_Y;
const SEP_AREA: f32 = SEP_CELL_X * SEP_CELL_Y;
/// Above this fraction of [`WORLD`], full-size cards cannot all fit. The
/// separation envelope shrinks with density so a large vault can settle into
/// a stable packing instead of kicking cards across the world forever; the
/// view draws those densities as dots (see `LOD_ZOOM`).
const SEP_FULL_FILL: f32 = 0.35;
/// The largest card the view draws: a hub grows to 1.18× (see the UI).
const CARD_W: f32 = NODE_W * 1.18;
const CARD_H: f32 = NODE_H * 1.18;
/// Clearance the settled packing leaves between two cards, so a packed pair
/// cannot read as touching after rounding.
const SETTLE_PAD: f32 = 1.0;
/// A pair closer than the envelope by less than this is touching, not
/// overlapping: f32 rounding on a packed pair must not keep the pack awake.
const TOUCH_EPS: f32 = 0.01;
/// The pack moves a pair until its overlap is below this — half the touching
/// epsilon, so the settled centre distance keeps a real margin above
/// `envelope − TOUCH_EPS` instead of landing exactly on it.
const PACK_MOVE_EPS: f32 = TOUCH_EPS * 0.5;
/// The largest low-zoom marker the view draws (28 pt × up to 1.6, see the UI).
const DOT_SEP: f32 = 45.0;
/// A wall-bound blob is compacted toward this fraction of the world's bbox
/// area, rather than grown: at 600+ notes the forces press the blob against
/// both walls, where local nudges and `SETTLE_GROW` only make it wider.
const PACK_TARGET_FILL: f32 = 0.70;
/// A node this close to a wall counts as wall-clamped when choosing between
/// compaction and growth.
const PACK_WALL_EPS: f32 = 0.5;
/// Upper bound on the packing passes a cooling layout may spend. A compact
/// blob with a few dozen overlaps packs clean in tens of passes; the cap is
/// the guarantee that a pathological start still terminates, deterministically.
/// Each pass is [`PACK_SWEEPS_PER_PASS`] directional sweeps, and every
/// [`SETTLE_GROW_EVERY`] passes re-spaces the blob (see [`pack_overlaps`]).
const SETTLE_PASSES: usize = 512;
/// Sweeps per packing pass: forward, reversed, forward, reversed. A single
/// direction biases every pair toward the nodes visited last, and one
/// forward+reverse pair still left a dense hub short inside the pass cap; two
/// pairs unjam it without raising [`SETTLE_PASSES`].
const PACK_SWEEPS_PER_PASS: usize = 4;
/// The pack re-spaces a stalled blob this often: every
/// [`SETTLE_GROW_EVERY`] passes it is either compacted (wall-bound) or given
/// more room (free), so the local pair pushes cannot stall at a wall.
const SETTLE_GROW_EVERY: usize = 64;
/// How many wall-row lifts [`Graph::pack_cards`] may try when the radial pack
/// leaves a row of cards pressed flat against a wall (see `lift_wall_rows`).
/// Each round lifts every still-collinear pinned pair one card off the wall and
/// repacks, so a few rounds clear a jam that needs several rows.
const CARD_UNJAM_ROUNDS: usize = 8;
/// Two cards within this much of the same row/column count as collinear; the
/// radial pack can only push such a pair along the shared axis.
const CARD_COLLINEAR_EPS: f32 = 0.5;
/// A free blob is given more room this often by scaling the whole layout about
/// the world centre by this much. A wall-bound blob is instead compacted
/// toward [`PACK_TARGET_FILL`].
const SETTLE_GROW: f32 = 1.04;
/// Spring stiffness for vaults whose links are still the original
/// [`LINK_LEN`] (at most ~59 notes): the original force, which keeps the
/// 15-note sample bit-identical.
const SPRING: f32 = 0.008;
/// Spring stiffness once links are density-scaled. With the shorter rest length
/// and [`REPULSION_DENSE`], the original 0.008 is too soft to hold the network
/// together: measured, a 150-note stride layout presses 12 nodes into the walls
/// (the 2% limit is 3), while 600/1,000-note hubs stretch their edges. Stiffening
/// the spring with the repulsion keeps the graph cohesive and off the walls.
const SPRING_DENSE: f32 = 0.030;
/// The longest rest length a link springs to: small vaults keep the original
/// 175 pt link, and above about 60 notes the length shrinks with density
/// (see [`link_len`]) so a degree-8 graph does not ask for more area than the
/// fixed world has (#190).
const LINK_LEN: f32 = 175.0;
/// Fraction of the world's area per node that a link's square must fit within.
/// `0.88` leaves room for the marker envelope and springs between neighbours:
/// `0.88 × sqrt(world area / n)` gives 110/78/55/43/30 pt links at
/// 150/300/600/1000/2000 notes, and clamps to [`LINK_LEN`] below ~60 notes.
const LINK_WORLD_FRACTION: f32 = 0.88;
const GRAVITY: f32 = 0.0016;
/// Stronger centre pull for nodes outside the largest connected component.
/// Without link springs an isolated note only feels pairwise repulsion, so the
/// ordinary gravity lets it drift hundreds of points away and stretches fit
/// bounds around empty space (#542). Pulling detached notes and orphan islands
/// toward the main component's centroid keeps them compact near the cluster
/// while the main component keeps the exact original force field.
const ORPHAN_GRAVITY: f32 = 0.048;
/// Velocity retained per step. Small vaults keep the original constant so their
/// settled positions stay bit-identical; dense vaults are damped a little more
/// so the spring/repulsion/separation tail loses energy instead of orbiting.
const DAMPING: f32 = 0.86;
const DAMPING_DENSE: f32 = 0.80;
const MAX_SPEED: f32 = 26.0;
/// Dense vaults are not allowed to fling a node across the world in one step;
/// the lower cap keeps a pile at a wall from oscillating at the full speed.
const MAX_SPEED_DENSE: f32 = 18.0;
/// Below this speed (squared) a cooled dense layout is treated as dormant: the
/// remaining creep is sub-pixel and invisible, so the simulation stops instead
/// of waking the window forever. `0.4 pt/step` is bounded residual motion.
const DORMANT_SPEED_SQ: f32 = 0.16;
/// Mean per-node movement (points per step) above which the settle is still
/// visibly arranging the graph, so the heat schedule keeps it running. Below
/// this the layout has stopped improving enough to see and cools at the
/// original rate. A quarter point per step is 15 pt/s at 60 fps — the point at
/// which a card moves by its own line height in about three seconds.
const SETTLE_PROGRESS_SPEED: f32 = 0.25;
/// Heat lost per step while the layout is still making visible progress.
/// `0.004` is the schedule's cap: a layout that never stops improving runs
/// `1 / 0.004 = 250` steps — about four seconds at 60 fps — before the heat
/// timer reaches zero and the existing pack and stall guard take over. The
/// unit is frames, not seconds: `Graph::step` is driven once per poll frame
/// (see `muninn-ui`'s `graph_step`), and the forces it integrates are
/// per-step, so a 120 Hz display gets the same 250-step budget and the same
/// trajectory as a 60 Hz one, just faster.
const HEAT_DECAY_PROGRESS: f32 = 0.004;
/// Heat lost per step once motion has fallen below [`SETTLE_PROGRESS_SPEED`]:
/// the original fixed timer, so a vault that genuinely settles quickly still
/// cools and packs in about the same 84 steps as before. The timer always
/// decays — progress only chooses the rate — so the settle terminates
/// deterministically even when a fixture limit-cycles instead of improving.
const HEAT_DECAY_IDLE: f32 = 0.012;
/// Dense steps per stall probe. A layout that ends a window where it began is
/// cycling, not settling, even if its instantaneous speed never drops below
/// [`DORMANT_SPEED_SQ`] (reported on macOS arm64 above the marker-pack limit,
/// #144).
const SETTLE_PROBE_FRAMES: u16 = 300;
/// Net movement (points) under which a probe window counts as stalled. Over
/// 300 steps this is 0.007 pt/step, far below anything visible.
const SETTLE_PROBE_STEP: f32 = 2.0;
/// Hard bound on dense settling once the heat timer runs out; the backstop for
/// a cycle whose amplitude is too large for the probe window to read as still.
/// The progress-aware schedule reaches zero by 250 steps, and the slowest
/// observed fixture (2,000 notes) is quiet at 251; the bound still catches a
/// pathological cycle that survives the timer.
const SETTLE_MAX_DENSE_FRAMES: u32 = 3600;
const EDGE: f32 = 78.0;
/// Fraction of a world half-extent past which a dense node's centre is eased
/// back toward the centre. A blob whose bbox reaches `0.84` of each
/// half-extent fills `0.84² ≈ 0.71` of the world, safely inside the spread
/// band's 0.75 ceiling: a settle that keeps improving (see
/// [`HEAT_DECAY_PROGRESS`]) would otherwise grow until the node centres hit the
/// hard `EDGE` clamp, leaving 6–9 % of nodes wall-clamped at 300–600 notes. The
/// exhaustively laid-out small vaults never take this branch, so their layouts
/// stay bit-identical.
const WALL_PRESSURE_INNER: f32 = 0.84;

/// #294: what a graph node stands for. Note nodes come first, in vault order,
/// so their node index equals their note id; tag nodes follow, one per entry in
/// [`Vault::tag_index`]. Both kinds take part in the same physics unchanged.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NodeKind {
    /// A vault note. [`GNode::note`] is the note id.
    Note,
    /// A tag from the vault index, without its `#`.
    Tag(String),
}

impl NodeKind {
    /// The tag text when this is a tag node.
    #[must_use]
    pub fn tag(&self) -> Option<&str> {
        match self {
            Self::Note => None,
            Self::Tag(tag) => Some(tag),
        }
    }
}

#[derive(Clone, Debug)]
pub struct GNode {
    /// The note id for a note node; `None` for a tag node.
    pub note: Option<usize>,
    /// The drawn label: a note title or `#<tag>`.
    pub title: String,
    /// Vault-relative path for a note, `#<tag>` for a tag: the stable identity
    /// that keeps positions across a sync.
    pub rel: String,
    pub pos: [f32; 2],
    pub vel: [f32; 2],
    /// Held still while the pointer drags it.
    pub fixed: bool,
    pub kind: NodeKind,
}

pub struct Graph {
    pub nodes: Vec<GNode>,
    /// Undirected, deduplicated links, as pairs of **node indices**. Note
    /// indices are note ids; tag indices are `notes.len() + ordinal`.
    pub edges: Vec<(usize, usize)>,
    /// Nodes outside the largest connected component, true for orphan notes
    /// and disconnected islands. Empty when the graph is one component, so the
    /// common layout path stays bit-identical (#542).
    orphans: Vec<bool>,
    /// The topology `orphans` was computed from, so the cache is valid even
    /// when the mask is empty and catches direct public-field edits.
    orphans_nodes: usize,
    orphans_edges: Vec<(usize, usize)>,
    /// Extra energy while the layout settles.
    pub heat: f32,
    /// A cooled near-full layout has run its final card packing: positions are
    /// frozen until something changes, so the packed state cannot drift back
    /// into overlap.
    packed: bool,
    /// #144: positions at the start of the current stall probe, and how many
    /// dense steps it has run.
    probe: Vec<[f32; 2]>,
    probe_frames: u16,
    /// Dense steps since the heat timer reached zero; the hard bound's clock.
    dense_frames: u32,
    /// The stall guard froze this dense layout; positions stay put until a
    /// reheat, sync or reset.
    frozen: bool,
    /// The freeze was the last resort: the packed envelope was still violated.
    /// Recorded rather than hidden; fixtures the pack can clear never set it.
    frozen_overlapping: bool,
    /// The last [`Graph::step`] ended a settle: heat spent, nothing visibly
    /// moved, and no packed pair still owed. A reduced-motion quiet settle
    /// reads this to know when to stop its batch and paint. Reset by a reheat,
    /// a reset and a sync that changes the graph.
    quiet: bool,
}

#[derive(Clone, Copy)]
struct StepParams {
    centre: [f32; 2],
    damping: f32,
    max_speed: f32,
    /// Dense vaults zero a velocity component that would leave the world; the
    /// small-vault path keeps the original clamp-only behaviour.
    wall: bool,
}

/// #294: tag nodes in index order, one per vault tag, with their edges.
///
/// Kept apart from [`Graph::sync`] so the note-node pass stays the original
/// loop: tags never change a note's index, seed or position. `old` carries the
/// positions of nodes from the previous sync, keyed by `rel`.
fn tag_nodes(
    vault: &Vault,
    old: &HashMap<String, ([f32; 2], [f32; 2])>,
    note_count: usize,
    count: usize,
) -> (Vec<GNode>, Vec<(usize, usize)>, bool) {
    let mut nodes = Vec::new();
    let mut edges = Vec::new();
    let mut reseeded = false;
    for (ordinal, entry) in vault.tag_index().values().enumerate() {
        let index = note_count + ordinal;
        let rel = format!("#{}", entry.tag);
        let (pos, vel) = match old.get(&rel).copied() {
            Some(kept) => kept,
            None => {
                reseeded = true;
                (seed(index, &rel, count), [0.0; 2])
            }
        };
        nodes.push(GNode {
            note: None,
            title: rel.clone(),
            rel,
            pos,
            vel,
            fixed: false,
            kind: NodeKind::Tag(entry.tag.clone()),
        });
        for &id in &entry.notes {
            edges.push((id.min(index), id.max(index)));
        }
    }
    (nodes, edges, reseeded)
}

/// Add link-spring forces to `force` (one pass over the deduplicated edges).
///
/// The rest length is density-scaled ([`link_len`]), so the springs and
/// repulsion agree about how much world the graph has; the link length is
/// computed once per pass rather than per edge.
fn add_springs(force: &mut [[f32; 2]], nodes: &[GNode], edges: &[(usize, usize)]) {
    let len = link_len(nodes.len());
    let spring = spring_stiffness(nodes.len());
    for &(a, b) in edges {
        pair_force(force, nodes, a, b, PairForce::Spring(len, spring));
    }
}

/// Mark nodes outside the largest connected component for #542. Returns an
/// empty vector when every node is connected, so a connected vault takes the
/// original gravity path bit-for-bit. Ties keep the component with the lowest
/// node index, keeping deterministic focus for a vault of isolated notes.
fn orphan_mask(nodes: &[GNode], edges: &[(usize, usize)]) -> Vec<bool> {
    let count = nodes.len();
    if count < 2 {
        return Vec::new();
    }
    let mut adjacency = vec![Vec::new(); count];
    for &(a, b) in edges {
        if a < count && b < count && a != b {
            adjacency[a].push(b);
            adjacency[b].push(a);
        }
    }
    let mut seen = vec![false; count];
    let mut components: Vec<Vec<usize>> = Vec::new();
    for start in 0..count {
        if seen[start] {
            continue;
        }
        let mut stack = vec![start];
        seen[start] = true;
        let mut component = Vec::new();
        while let Some(node) = stack.pop() {
            component.push(node);
            for &next in &adjacency[node] {
                if !seen[next] {
                    seen[next] = true;
                    stack.push(next);
                }
            }
        }
        components.push(component);
    }
    if components.len() <= 1 {
        return Vec::new();
    }
    let mut main_index = 0;
    for (index, component) in components.iter().enumerate().skip(1) {
        if component.len() > components[main_index].len() {
            main_index = index;
        }
    }
    let mut orphans = vec![true; count];
    for &node in &components[main_index] {
        orphans[node] = false;
    }
    orphans
}

/// The spring stiffness for this density. While links are still [`LINK_LEN`]
/// the original [`SPRING`] keeps small vaults — including the 15-note sample —
/// exact; shorter links need [`SPRING_DENSE`] to stay cohesive against
/// [`REPULSION_DENSE`] (see those constants).
fn spring_stiffness(n: usize) -> f32 {
    if link_len(n) < LINK_LEN {
        SPRING_DENSE
    } else {
        SPRING
    }
}

/// Ease a dense blob's node centres back inside the soft world envelope.
///
/// The hard clamp at [`EDGE`] stops a node but does not push the graph back:
/// a long-running settle keeps expanding until node centres pile up on the
/// clamp, so 6–9 % of a 300–600-note vault ends up wall-clamped. A force-only
/// pressure cannot hold that line because the separation pass moves positions
/// directly (by up to a marker radius per overlapping pair), so this eases the
/// position itself, like the separation pass does. The envelope is a fraction
/// of each half-extent ([`WALL_PRESSURE_INNER`]), so a blob whose bbox reaches
/// it fills that fraction squared of the world — inside the spread band the
/// tests gate. It is one-way: nodes inside the envelope are untouched, so the
/// layout can still shift, rotate and contract freely.
fn ease_off_the_walls(nodes: &mut [GNode]) {
    let c = crate::camera::world_centre();
    for node in nodes {
        for axis in 0..2 {
            let half = WORLD[axis] * 0.5 * WALL_PRESSURE_INNER;
            let offset = node.pos[axis] - c[axis];
            node.pos[axis] = c[axis] + offset.clamp(-half, half);
        }
    }
}

/// Integrate the force pass, pulling detached components toward the main
/// component's centroid with [`ORPHAN_GRAVITY`]. Connected vaults run the
/// original per-node integration unchanged.
fn integrate_all(nodes: &mut [GNode], force: &[[f32; 2]], p: StepParams, orphans: &[bool]) {
    if orphans.is_empty() {
        for (i, node) in nodes.iter_mut().enumerate() {
            integrate(node, force[i], p, p.centre, GRAVITY);
        }
        return;
    }
    let mut sum = [0.0f32; 2];
    let mut count = 0u32;
    for (index, node) in nodes.iter().enumerate() {
        if !orphans[index] {
            sum[0] += node.pos[0];
            sum[1] += node.pos[1];
            count += 1;
        }
    }
    let centre = if count == 0 {
        p.centre
    } else {
        [sum[0] / count as f32, sum[1] / count as f32]
    };
    for (i, node) in nodes.iter_mut().enumerate() {
        if orphans[i] {
            integrate(node, force[i], p, centre, ORPHAN_GRAVITY);
        } else {
            integrate(node, force[i], p, p.centre, GRAVITY);
        }
    }
}

/// Integrate one node: gravity, damping, speed cap, wall absorption (dense
/// only) and the world clamp.
fn integrate(node: &mut GNode, force: [f32; 2], p: StepParams, centre: [f32; 2], gravity: f32) {
    if node.fixed {
        node.vel = [0.0; 2];
        return;
    }
    let gx = (centre[0] - node.pos[0]) * gravity;
    let gy = (centre[1] - node.pos[1]) * gravity;
    node.vel[0] = (node.vel[0] + force[0] + gx) * p.damping;
    node.vel[1] = (node.vel[1] + force[1] + gy) * p.damping;
    let speed = (node.vel[0] * node.vel[0] + node.vel[1] * node.vel[1]).sqrt();
    if speed > p.max_speed {
        node.vel[0] *= p.max_speed / speed;
        node.vel[1] *= p.max_speed / speed;
    }
    let max_x = WORLD[0] - EDGE;
    let max_y = WORLD[1] - EDGE;
    if p.wall {
        // A wall is not a spring: without this the clamped position is static
        // while velocity keeps pointing out of the world, which pins a pile at
        // the edge at `MAX_SPEED` forever.
        if node.pos[0] + node.vel[0] <= EDGE || node.pos[0] + node.vel[0] >= max_x {
            node.vel[0] = 0.0;
        }
        if node.pos[1] + node.vel[1] <= EDGE || node.pos[1] + node.vel[1] >= max_y {
            node.vel[1] = 0.0;
        }
    }
    node.pos[0] = (node.pos[0] + node.vel[0]).clamp(EDGE, max_x);
    node.pos[1] = (node.pos[1] + node.vel[1]).clamp(EDGE, max_y);
}

/// The visible-motion gate: did any node move more than 0.04 pt in an axis?
fn moved_since(nodes: &[GNode], before: &[[f32; 2]]) -> bool {
    nodes.iter().zip(before).any(|(node, old)| {
        (node.pos[0] - old[0]).abs() > 0.04 || (node.pos[1] - old[1]).abs() > 0.04
    })
}

/// Mean per-node displacement since `before`, in points per step: the settle
/// schedule's progress signal. It reads positions, not velocities, so the
/// separation pass and the dense position damping are included — what the
/// schedule asks is whether the *layout* is still visibly moving, not whether
/// the force integrator wrote a velocity.
fn mean_motion(nodes: &[GNode], before: &[[f32; 2]]) -> f32 {
    if nodes.is_empty() {
        return 0.0;
    }
    let total: f32 = nodes
        .iter()
        .zip(before)
        .map(|(node, old)| {
            let dx = node.pos[0] - old[0];
            let dy = node.pos[1] - old[1];
            (dx * dx + dy * dy).sqrt()
        })
        .sum();
    total / nodes.len() as f32
}

impl Graph {
    #[must_use]
    pub fn new(vault: &Vault) -> Graph {
        let mut graph = Graph {
            nodes: Vec::new(),
            edges: Vec::new(),
            orphans: Vec::new(),
            orphans_nodes: 0,
            orphans_edges: Vec::new(),
            heat: 1.0,
            packed: false,
            probe: Vec::new(),
            probe_frames: 0,
            dense_frames: 0,
            frozen: false,
            frozen_overlapping: false,
            quiet: false,
        };
        graph.sync(vault);
        graph.heat = 1.0;
        graph
    }

    /// Rebuild nodes and links from the vault, keeping the positions of notes
    /// and tags that remain. Positions are keyed by `rel` (`#<tag>` for a tag)
    /// so duplicate titles keep distinct nodes and a tag keeps its place when
    /// another tag sorts ahead of it.
    pub fn sync(&mut self, vault: &Vault) {
        let old: HashMap<String, ([f32; 2], [f32; 2])> = self
            .nodes
            .iter()
            .map(|n| (n.rel.clone(), (n.pos, n.vel)))
            .collect();
        let old_edges = self.edges.clone();
        let old_len = self.nodes.len();
        self.nodes.clear();
        let note_count = vault.notes.len();
        let count = note_count + vault.tag_index().len();
        // A renamed note (or a tag whose rel changed) has no old position, so
        // it starts again on the seed spiral. The counts and edges can be
        // identical, so they alone cannot decide whether to reheat; without
        // this flag a rename would leave the moved node overlapping at heat 0.
        let mut reseeded = false;
        for note in &vault.notes {
            let (pos, vel) = match old.get(&note.rel).copied() {
                Some(kept) => kept,
                None => {
                    reseeded = true;
                    (seed(note.id, &note.rel, note_count), [0.0; 2])
                }
            };
            self.nodes.push(GNode {
                note: Some(note.id),
                title: note.title.clone(),
                rel: note.rel.clone(),
                pos,
                vel,
                fixed: false,
                kind: NodeKind::Note,
            });
        }
        let mut seen = HashSet::new();
        self.edges.clear();
        for note in &vault.notes {
            for &to in &note.links {
                let pair = (note.id.min(to), note.id.max(to));
                if pair.0 != pair.1 && seen.insert(pair) {
                    self.edges.push(pair);
                }
            }
        }
        // #294: one tag node per index entry, appended after every note, with
        // an edge to each note carrying it. A note id is already a node index,
        // so the physics needs no special case for the new endpoints.
        let (tags, tag_edges, tags_reseeded) = tag_nodes(vault, &old, note_count, count);
        self.nodes.extend(tags);
        self.edges.extend(tag_edges);
        self.rebuild_orphans();
        if old_len != self.nodes.len() || old_edges != self.edges || reseeded || tags_reseeded {
            self.heat = 1.0;
            self.packed = false;
            self.probe.clear();
            self.probe_frames = 0;
            self.dense_frames = 0;
            self.frozen = false;
            self.frozen_overlapping = false;
            self.quiet = false;
        }
    }

    /// A note node by note id. Tag nodes have no note id.
    #[must_use]
    pub fn node(&self, note: usize) -> Option<&GNode> {
        // Note nodes are built in Vault order, so `nodes[note]` is the note
        // almost always; fall back to a scan if that ever breaks.
        if let Some(found) = self.nodes.get(note)
            && found.note == Some(note)
        {
            return Some(found);
        }
        self.nodes.iter().find(|n| n.note == Some(note))
    }

    /// Any node by node index, including tag nodes.
    #[must_use]
    pub fn node_at(&self, index: usize) -> Option<&GNode> {
        self.nodes.get(index)
    }

    /// Mutable form of [`Graph::node_at`]; used by tag-node dragging.
    pub fn node_mut_at(&mut self, index: usize) -> Option<&mut GNode> {
        self.nodes.get_mut(index)
    }

    /// Recompute the orphan mask and remember the topology it came from.
    fn rebuild_orphans(&mut self) {
        self.orphans = orphan_mask(&self.nodes, &self.edges);
        self.orphans_nodes = self.nodes.len();
        self.orphans_edges = self.edges.clone();
    }

    /// Push the layout one fixed step; true only when a node (or separation)
    /// actually moved this step.
    ///
    /// `heat` is a “how long since it was reheated” timer whose decay is
    /// progress-aware (#303): it cools slowly while the mean node motion is
    /// above the progress threshold and at the original fixed rate once it is
    /// not. Heat alone is **not** visible state: pollers must not report
    /// “changed” just because heat has not reached zero yet. Callers that need
    /// the cooling timer read [`Graph::heat`] directly.
    ///
    /// Above the exhaustive-layout limit nodes a cooled layout goes dormant
    /// when the fastest node is below `0.4 pt/step`; from then on this
    /// returns false without integrating (positions are frozen). A vault dense
    /// enough to owe a packing is instead packed once when its heat runs out,
    /// and then frozen the same way. [`Graph::reheat`] resumes it, as does a
    /// sync that adds/removes nodes or links.
    pub fn step(&mut self) -> bool {
        if self.nodes.is_empty() {
            // Nothing to settle, and heat must not keep a reduced-motion poll
            // awake forever.
            self.heat = 0.0;
            self.quiet = true;
            return false;
        }
        if self.dormant() {
            for node in &mut self.nodes {
                node.vel = [0.0; 2];
            }
            self.quiet = true;
            return false;
        }
        // `nodes` and `edges` are public for callers that inspect or extend the
        // graph directly; rebuild the mask if either topology changed.
        if self.orphans_nodes != self.nodes.len() || self.orphans_edges != self.edges {
            self.rebuild_orphans();
        }
        let dense = self.nodes.len() > EXHAUSTIVE_LIMIT;
        let params = StepParams {
            centre: crate::camera::world_centre(),
            damping: if dense { DAMPING_DENSE } else { DAMPING },
            max_speed: if dense { MAX_SPEED_DENSE } else { MAX_SPEED },
            wall: dense,
        };
        let before: Vec<[f32; 2]> = self.nodes.iter().map(|n| n.pos).collect();
        let mut force = repulsion_force(&self.nodes);
        add_springs(&mut force, &self.nodes, &self.edges);
        integrate_all(&mut self.nodes, &force, params, &self.orphans);
        separate(&mut self.nodes);
        if dense {
            ease_off_the_walls(&mut self.nodes);
        }
        if dense {
            // Position-based damping for dense vaults: separation moves positions
            // after the force pass, so a node at a wall otherwise re-applies its
            // pre-separation outward velocity every step while separation pushes
            // it back — a limit cycle that never falls under the motion gate.
            // Deriving velocity from the actual displacement lets the correction
            // absorb it; the free-flight case is unchanged (displacement is the
            // velocity the force pass just wrote).
            for (node, old) in self.nodes.iter_mut().zip(&before) {
                if !node.fixed {
                    node.vel = [node.pos[0] - old[0], node.pos[1] - old[1]];
                }
            }
        }
        self.heat = (self.heat - self.heat_decay(&before)).max(0.0);
        // Only visible motion counts: sub-pixel creep from the spring vs.
        // separation tug-of-war or damped velocity tails is invisible and
        // must not keep waking the window (Rune: "returned true but nothing
        // changed"). The threshold matches the old speed gate (0.04 pt/step)
        // so mid-settling motion still reports while the tail stays quiet.
        let mut moved = moved_since(&self.nodes, &before);
        if self.cooling() {
            moved |= self.pack();
        }
        // #144/#190: any cooled layout in the scaled-link regime has to stop.
        // Above ~60 notes the density-scaled link length changes the force
        // balance, and the small-vault path (n <= EXHAUSTIVE_LIMIT) has no
        // dormancy gate of its own; on Windows a 116-note layout cycled past
        // 12,000 frames. The guard is motion/stillness based, so it freezes a
        // layout that is already still without moving it; the 15-note sample
        // keeps the unscaled link and never enters this branch.
        if self.heat == 0.0 && !self.frozen && link_len(self.nodes.len()) < LINK_LEN {
            self.guard_stall();
        }
        // #429: the visible end of a settle, for the reduced-motion quiet
        // schedule. `moved` is the same visible-motion gate the wake path uses,
        // so a wall-clamped residual velocity that never moves is quiet.
        self.quiet = self.frozen || (self.heat == 0.0 && !moved && !self.overlaps_owed());
        moved
    }

    /// Settle up to `budget` steps in one go, stopping as soon as the layout is
    /// quiet.
    ///
    /// Reduced motion still has to reach the layout a normal settle reaches:
    /// the seed is a golden-angle spiral about 27 pt apart, not the settled
    /// graph with its card-spaced footprint. This runs the very same
    /// [`Graph::step`] the animated path runs, so the force integration, the
    /// progress-aware heat schedule, the final pack and the dormancy gates are
    /// identical; it only spends several steps in one poll frame instead of
    /// one per frame (the caller repaints just the frame the settle lands on).
    ///
    /// The loop stops at [`Graph::is_quiet`], so a layout that is already
    /// settled costs nothing, and a limit-cycling vault (#144) is still bounded
    /// by the same heat, pack and stall budgets as a normal settle: `budget`
    /// chunks the work per call, it does not raise the total bound. When the
    /// layout is quiet the node velocities are zeroed, exactly as the dormant
    /// `step` leaves them, so a later [`Graph::reheat`] starts from rest.
    ///
    /// Returns whether any node moved during the budget.
    pub fn settle_quietly(&mut self, budget: usize) -> bool {
        let mut moved = false;
        for _ in 0..budget {
            if self.is_quiet() {
                break;
            }
            moved |= self.step();
        }
        if self.is_quiet() {
            for node in &mut self.nodes {
                node.vel = [0.0; 2];
            }
        }
        moved
    }

    /// The end of a settle as the motion the eye can see: the last step spent
    /// the heat, moved nothing visible, and no packed pair is still owed.
    ///
    /// `Graph::dormant` is narrower: a small vault that was already clean at
    /// heat zero never runs a pack that sets `packed`, so it is never dormant
    /// even though its residual creep is invisible (and a node clamped against
    /// a wall can carry a stale outward velocity without moving). A
    /// reduced-motion quiet settle has to stop on that tail because it paints
    /// only its last frame, so it reads this instead.
    #[must_use]
    pub fn is_quiet(&self) -> bool {
        self.quiet
    }

    /// Heat lost this step. While the layout still moves at least
    /// [`SETTLE_PROGRESS_SPEED`] per node on average it cools at
    /// [`HEAT_DECAY_PROGRESS`] (250 steps to zero, the schedule's cap); once
    /// the motion is below that it cools at the original
    /// [`HEAT_DECAY_IDLE`] rate. The timer always runs down, so a layout that
    /// keeps limit-cycling is stopped by the same cap as one that improves.
    ///
    /// Only the density-scaled link regime (the same `link_len < LINK_LEN`
    /// condition the stall guard uses, about 60 notes and up) reads progress:
    /// a small vault keeps the original fixed timer and the explicit
    /// bit-identical layout (#190), because it genuinely settles within it.
    fn heat_decay(&self, before: &[[f32; 2]]) -> f32 {
        if link_len(self.nodes.len()) < LINK_LEN
            && mean_motion(&self.nodes, before) >= SETTLE_PROGRESS_SPEED
        {
            HEAT_DECAY_PROGRESS
        } else {
            HEAT_DECAY_IDLE
        }
    }

    /// Once the cooling timer has run out a near-full layout still overlaps a
    /// little: the force equilibrium is tighter than the separation envelope,
    /// and the two-pass projection cannot win against it every step. Pack the
    /// remains away once (deterministic, bounded) and freeze; without the
    /// freeze the forces would pull the cards back into overlap and the layout
    /// would jitter forever. [#136]
    ///
    /// The pack schedule itself is the bound (#190): it runs at most
    /// [`SETTLE_PASSES`] passes with the fixed compaction/growth schedule and
    /// then leaves the result to the overlap-aware gate. `packed` keeps its old
    /// meaning for small vaults — set only when the pack moved something — so
    /// their settling path stays bit-identical. A dense pack that moved nothing
    /// but still leaves overlaps is marked packed too, so a jammed wall cannot
    /// re-run the whole schedule every cooled step until the hard bound.
    fn pack(&mut self) -> bool {
        let Some(extent) = settle_extent(self.nodes.len()) else {
            return false;
        };
        let moved = pack_overlaps(&mut self.nodes, extent);
        let dense = self.nodes.len() > EXHAUSTIVE_LIMIT;
        let scaled = link_len(self.nodes.len()) < LINK_LEN;
        // `packed` means "this heat cycle's final pack has run", not "it moved
        // something": a cooled layout already inside its envelope has nothing
        // to pack, and leaving the flag false would keep a scaled-link vault
        // integrating until the 300-step stall probe — long enough for the
        // forces to undo a card pack that landed in between. A dense pack that
        // moved nothing but still leaves overlaps is marked packed too, so a
        // jammed wall cannot re-run the whole schedule every cooled step until
        // the hard bound. Vaults below the scaled-link regime keep the old
        // meaning (set only when the pack moved something) so their settling
        // stays bit-identical.
        if moved || dense || (scaled && !envelope_violated(&self.nodes, extent)) {
            self.packed = true;
        }
        if moved {
            for node in &mut self.nodes {
                node.vel = [0.0; 2];
            }
        }
        moved
    }

    /// Cooled and unheld: the settled layout may owe a packing. There is no
    /// density cutoff — every N ≥ 2 has a [`settle_extent`] (#190).
    fn cooling(&self) -> bool {
        self.heat == 0.0
            && !self.packed
            && !self.nodes.iter().any(|node| node.fixed)
            && settle_extent(self.nodes.len()).is_some()
    }

    /// Stop a dense layout that is not making progress (#144).
    ///
    /// The speed gate assumes a settling layout slows down; some densities sit
    /// in a limit cycle above the gate instead, and the window never sleeps.
    /// Two cheap, deterministic bounds:
    ///
    /// - **Probe:** every [`SETTLE_PROBE_FRAMES`] steps, compare positions with
    ///   the window's start. Net movement under [`SETTLE_PROBE_STEP`] means the
    ///   layout is cycling in place (or creeping invisibly), so freeze it.
    /// - **Hard bound:** after [`SETTLE_MAX_DENSE_FRAMES`] cooled steps, freeze
    ///   regardless, which catches a cycle too wide for the probe to read as
    ///   still.
    ///
    /// A held node (a drag) suspends both, like the pack.
    fn guard_stall(&mut self) {
        if self.nodes.iter().any(|node| node.fixed) {
            return;
        }
        self.dense_frames = self.dense_frames.saturating_add(1);
        self.probe_frames = self.probe_frames.saturating_add(1);
        if self.probe.len() != self.nodes.len() || self.probe_frames >= SETTLE_PROBE_FRAMES {
            let still = self.probe.len() == self.nodes.len()
                && self.nodes.iter().zip(&self.probe).all(|(node, old)| {
                    (node.pos[0] - old[0]).abs() <= SETTLE_PROBE_STEP
                        && (node.pos[1] - old[1]).abs() <= SETTLE_PROBE_STEP
                });
            self.probe.clear();
            self.probe.extend(self.nodes.iter().map(|node| node.pos));
            self.probe_frames = 0;
            // A layout that is still but still overlaps is not settled: the
            // pack needs its budget first (#190). The hard bound below still
            // stops it if packing cannot meet the envelope.
            if still && !self.overlaps_owed() {
                self.freeze();
                return;
            }
        }
        if self.dense_frames >= SETTLE_MAX_DENSE_FRAMES {
            self.freeze();
        }
    }

    /// Freeze positions and speeds until the next reheat, sync or reset.
    fn freeze(&mut self) {
        self.frozen = true;
        self.frozen_overlapping = self.overlaps_owed();
        for node in &mut self.nodes {
            node.vel = [0.0; 2];
        }
    }

    /// True when pairs are still closer than the packing footprint, with no
    /// node held. A held node (a drag) is outside the guarantee, like the pack
    /// itself. A clean dense layout is not dormant-blocked even before a pack
    /// runs: it owes nothing.
    fn overlaps_owed(&self) -> bool {
        if self.nodes.iter().any(|node| node.fixed) {
            return false;
        }
        let Some(extent) = settle_extent(self.nodes.len()) else {
            return false;
        };
        envelope_violated(&self.nodes, extent)
    }

    /// A cooled layout that owes nothing more is dormant: positions are frozen
    /// and `step` reports no change. Dense vaults stop at the motion gate (their
    /// residual creep is sub-pixel), when the stall guard freezes them, or, for
    /// a packed near-full vault, outright.
    ///
    /// Since #190 the motion gate is overlap-aware: a still dense layout whose
    /// pairs still violate its [`settle_extent`] is not dormant, so it spends
    /// its bounded pack before stopping instead of freezing on top of itself.
    /// A held node keeps the old motion-gate behaviour.
    fn dormant(&self) -> bool {
        if self.heat != 0.0 {
            return false;
        }
        if self.nodes.len() > EXHAUSTIVE_LIMIT {
            if self.frozen {
                return true;
            }
            return self.max_speed_sq() <= DORMANT_SPEED_SQ && !self.overlaps_owed();
        }
        // The stall guard is the only dormancy a small scaled-link layout has;
        // once it freezes, `step` must stop integrating it (#190 Windows).
        if self.frozen {
            return true;
        }
        if self.nodes.iter().any(|node| node.fixed) {
            return false;
        }
        // A cooled small layout that owes no packing is done. `packed` alone
        // is not enough: the final pack may have moved nothing (so `pack`
        // leaves it false) while the forces keep tugging at a layout that no
        // longer overlaps. The old poller stopped at heat zero anyway; making
        // the layout dormant here lets the quiet signal say so, instead of
        // waking forever on an invisible limit cycle.
        self.packed || !self.overlaps_owed()
    }

    /// Bounds of the given **node indices** (notes and tags), for the camera.
    #[must_use]
    pub fn bounds(&self, visible: &[usize]) -> Option<[f32; 4]> {
        let mut b: Option<[f32; 4]> = None;
        for &id in visible {
            let Some(node) = self.nodes.get(id) else {
                continue;
            };
            let (x, y) = (node.pos[0], node.pos[1]);
            b = Some(match b {
                None => [
                    x - NODE_W / 2.0,
                    y - NODE_H / 2.0,
                    x + NODE_W / 2.0,
                    y + NODE_H / 2.0,
                ],
                Some([x0, y0, x1, y1]) => [
                    x0.min(x - NODE_W / 2.0),
                    y0.min(y - NODE_H / 2.0),
                    x1.max(x + NODE_W / 2.0),
                    y1.max(y + NODE_H / 2.0),
                ],
            });
        }
        b
    }

    /// Links with both ends visible, in a stable order. `visible` holds node
    /// indices: note ids for notes, `notes.len() + ordinal` for tags.
    #[must_use]
    pub fn visible_edges(&self, visible: &[usize]) -> Vec<(usize, usize)> {
        // Global scope passes every node in index order: every edge is
        // visible, so skip the set allocation a per-frame rebuild would pay.
        if visible.len() == self.nodes.len()
            && visible.iter().enumerate().all(|(index, &id)| index == id)
        {
            return self.edges.clone();
        }
        let set: HashSet<usize> = visible.iter().copied().collect();
        self.edges
            .iter()
            .copied()
            .filter(|&(a, b)| set.contains(&a) && set.contains(&b))
            .collect()
    }

    /// Let the layout settle again, e.g. after a drag or a scope change.
    pub fn reheat(&mut self) {
        self.heat = 1.0;
        self.packed = false;
        self.probe.clear();
        self.probe_frames = 0;
        self.dense_frames = 0;
        self.frozen = false;
        self.frozen_overlapping = false;
        self.quiet = false;
    }

    /// Pack just `ids` (node indices — notes and tags) to [`card_extent`].
    ///
    /// The view draws 160×45 pt cards for a Local neighbourhood, and for the
    /// selection and its neighbours in Global, even where the settled layout
    /// only guarantees marker spacing (#303). A 256-node vault therefore
    /// settles clean at the marker envelope while its drawn set shows ~90
    /// overlapping card pairs. This is the one-shot projection of that set back
    /// onto card spacing: the subset is packed with the same deterministic
    /// overlap schedule the settle pack uses, seeded from the
    /// positions it already has, and only changed nodes are written back.
    ///
    /// The radial pack can only push a pair along its own centre line, so a
    /// subset with more cards along a wall than fit there would stay jammed; a
    /// bounded `lift_wall_rows` fallback lifts such a row one card into the
    /// world and repacks it. It only runs while overlapping pairs remain, so
    /// an ordinary set keeps the minimal radial move.
    ///
    /// Nothing else moves: no force pass, no heat change, no reheat. The moved
    /// nodes' velocities are zeroed so the correction cannot ring, and the
    /// layout's own settle state (`packed`/`frozen`) is left alone — at card
    /// spacing every pair is further apart than its marker envelope required,
    /// so the dormancy and overlap gates still read clean. A held node (a drag)
    /// is outside the guarantee, as it is for the settle pack: nothing is
    /// packed while any listed node is held.
    ///
    /// Deterministic: the subset is sorted and deduplicated by node index and
    /// the pack is the fixed sweep/growth schedule, so the same graph and the
    /// same ids always land on the same positions.
    ///
    /// Returns whether any node moved.
    pub fn pack_cards(&mut self, ids: &[usize]) -> bool {
        let mut picked: Vec<usize> = ids
            .iter()
            .copied()
            .filter(|&index| index < self.nodes.len())
            .collect();
        picked.sort_unstable();
        picked.dedup();
        if picked.len() < 2 || picked.iter().any(|&index| self.nodes[index].fixed) {
            return false;
        }
        let mut subset: Vec<GNode> = picked
            .iter()
            .map(|&index| self.nodes[index].clone())
            .collect();
        let env = card_extent();
        let mut touched = pack_overlaps(&mut subset, env);
        // The radial pack pushes a pair along its own centre line, so a row of
        // cards pressed flat against a wall can never leave that line: more
        // cards than fit along the wall stay overlapping forever. Lift a
        // collinear, wall-pinned pair off the wall (one card height, toward the
        // roomier side), repack, and repeat a bounded number of times.
        for _ in 0..CARD_UNJAM_ROUNDS {
            if !envelope_violated(&subset, env) || !lift_wall_rows(&mut subset, env) {
                break;
            }
            touched = true;
            pack_overlaps(&mut subset, env);
        }
        if !touched {
            return false;
        }
        let mut moved = false;
        for (node, &index) in subset.iter().zip(&picked) {
            let target = &mut self.nodes[index];
            if target.pos != node.pos {
                target.pos = node.pos;
                target.vel = [0.0; 2];
                moved = true;
            }
        }
        moved
    }

    /// Largest per-node speed, squared. Used by the dense-vault dormancy gate.
    fn max_speed_sq(&self) -> f32 {
        self.nodes
            .iter()
            .map(|n| n.vel[0] * n.vel[0] + n.vel[1] * n.vel[1])
            .fold(0.0, f32::max)
    }

    /// Put every node back on its starting spiral and settle from there.
    pub fn reset(&mut self) {
        let count = self.nodes.len();
        for (i, node) in self.nodes.iter_mut().enumerate() {
            node.pos = seed(i, &node.rel, count);
            node.vel = [0.0; 2];
            node.fixed = false;
        }
        self.heat = 1.0;
        self.packed = false;
        self.probe.clear();
        self.probe_frames = 0;
        self.dense_frames = 0;
        self.frozen = false;
        self.frozen_overlapping = false;
        self.quiet = false;
    }

    /// True when the hard bound froze a dense layout whose packed envelope was
    /// still violated. The freeze is still the last resort — it just says so.
    #[must_use]
    pub fn frozen_overlapping(&self) -> bool {
        self.frozen_overlapping
    }

    /// True once this heat cycle's final pack has run. The pack is a one-shot
    /// layout correction, so the frame that ran it has a large deliberate move
    /// even though the layout is settled; measurements that track residual
    /// motion read this to tell a pack jump from a force creep.
    #[must_use]
    pub fn is_packed(&self) -> bool {
        self.packed
    }
}

/// A uniform bucket grid over [`WORLD`]. Cells hold node indices in node
/// order, so a scan is deterministic: no hash iteration enters the result.
struct Grid {
    cell: [f32; 2],
    cols: usize,
    rows: usize,
    cells: Vec<Vec<usize>>,
}

impl Grid {
    fn build(nodes: &[GNode], cell: [f32; 2]) -> Grid {
        let cols = (WORLD[0] / cell[0]).ceil().max(1.0) as usize;
        let rows = (WORLD[1] / cell[1]).ceil().max(1.0) as usize;
        let mut grid = Grid {
            cell,
            cols,
            rows,
            cells: vec![Vec::new(); cols * rows],
        };
        for (index, node) in nodes.iter().enumerate() {
            let (x, y) = grid.coord(node.pos);
            grid.cells[y * cols + x].push(index);
        }
        grid
    }

    fn coord(&self, pos: [f32; 2]) -> (usize, usize) {
        let x = ((pos[0] / self.cell[0]).floor() as isize).clamp(0, self.cols as isize - 1);
        let y = ((pos[1] / self.cell[1]).floor() as isize).clamp(0, self.rows as isize - 1);
        (x as usize, y as usize)
    }
}

fn repulsion_cutoff(n: usize) -> f32 {
    if n <= EXHAUSTIVE_LIMIT {
        return REPULSION_CUTOFF_SMALL;
    }
    (REPULSION_CUTOFF_SMALL * (EXHAUSTIVE_LIMIT as f32 / n as f32).sqrt()).max(REPULSION_CUTOFF_MIN)
}

/// Repulsive pressure is summed over all neighbours; a fixed constant would
/// grow with density and overpower springs and gravity. Keeping the total
/// roughly constant is what lets a large vault settle instead of pinning
/// every node at `MAX_SPEED`.
///
/// The base strength is density-scaled with the link length: while links are
/// still [`LINK_LEN`] the original [`REPULSION`] keeps small vaults exact; once
/// [`link_len`] shrinks, [`REPULSION_DENSE`] keeps the shortened springs from
/// collapsing the graph into long, canvas-crossing edges (#190).
fn repulsion_strength(n: usize) -> f32 {
    let base = if link_len(n) < LINK_LEN {
        REPULSION_DENSE
    } else {
        REPULSION
    };
    base * (EXHAUSTIVE_LIMIT as f32 / n.max(EXHAUSTIVE_LIMIT) as f32)
}

fn add_repulsion(force: &mut [[f32; 2]], nodes: &[GNode], i: usize, j: usize, strength: f32) {
    pair_force(force, nodes, i, j, PairForce::Repel(strength));
}

/// The two force kernels share their delta/unit-vector arithmetic; keeping one
/// function makes the float operations identical for the exhaustive path while
/// avoiding a near-clone.
#[derive(Clone, Copy)]
enum PairForce {
    /// A link spring with its density-scaled rest length and stiffness.
    Spring(f32, f32),
    /// Inverse-square repulsion with the original 36 pt² floor.
    Repel(f32),
}

/// Apply one pair force from `i` to `j`; a negative magnitude pushes apart.
fn pair_force(force: &mut [[f32; 2]], nodes: &[GNode], i: usize, j: usize, kind: PairForce) {
    let dx = nodes[j].pos[0] - nodes[i].pos[0];
    let dy = nodes[j].pos[1] - nodes[i].pos[1];
    let raw = dx * dx + dy * dy;
    let (d, f) = match kind {
        PairForce::Spring(len, spring) => {
            let d = raw.sqrt().max(0.01);
            (d, (d - len) * spring)
        }
        PairForce::Repel(strength) => {
            let d2 = raw.max(36.0);
            (d2.sqrt(), -strength / d2)
        }
    };
    push_pair(force, i, j, dx / d, dy / d, f);
}

/// Apply one equal-and-opposite pair force along the unit vector `(ux, uy)`:
/// `i` is pushed by `+f`, `j` by `-f`.
fn push_pair(force: &mut [[f32; 2]], i: usize, j: usize, ux: f32, uy: f32, f: f32) {
    force[i][0] += ux * f;
    force[i][1] += uy * f;
    force[j][0] -= ux * f;
    force[j][1] -= uy * f;
}

/// The original all-pairs pass. Small vaults use it so their settled
/// positions (and snapshots) stay byte-identical; it is also the reference
/// the grid path is tested against.
fn pairwise_repulsion(nodes: &[GNode]) -> Vec<[f32; 2]> {
    let mut force = vec![[0.0f32; 2]; nodes.len()];
    let cutoff_sq = repulsion_cutoff(nodes.len()).powi(2);
    let strength = repulsion_strength(nodes.len());
    for i in 0..nodes.len() {
        for j in i + 1..nodes.len() {
            let dx = nodes[j].pos[0] - nodes[i].pos[0];
            let dy = nodes[j].pos[1] - nodes[i].pos[1];
            if dx * dx + dy * dy <= cutoff_sq {
                add_repulsion(&mut force, nodes, i, j, strength);
            }
        }
    }
    force
}

/// Pairwise repulsion over a uniform grid. Cells hold node indices in node
/// order and are visited in a fixed order, so the result is deterministic;
/// the summation order differs from [`pairwise_repulsion`] only, within
/// float rounding.
fn repulsion_force(nodes: &[GNode]) -> Vec<[f32; 2]> {
    if nodes.len() <= EXHAUSTIVE_LIMIT {
        return pairwise_repulsion(nodes);
    }
    let mut force = vec![[0.0f32; 2]; nodes.len()];
    let cutoff = repulsion_cutoff(nodes.len());
    let cutoff_sq = cutoff * cutoff;
    let strength = repulsion_strength(nodes.len());
    let cell = cutoff / REPULSION_CELL_DIVISOR;
    let grid = Grid::build(nodes, [cell; 2]);
    let reach = REPULSION_CELL_DIVISOR.ceil() as isize;
    let mut neighbours = Vec::new();
    for i in 0..nodes.len() {
        let (cx, cy) = grid.coord(nodes[i].pos);
        neighbours.clear();
        for gy in cy as isize - reach..=cy as isize + reach {
            if gy < 0 || gy >= grid.rows as isize {
                continue;
            }
            for gx in cx as isize - reach..=cx as isize + reach {
                if gx < 0 || gx >= grid.cols as isize {
                    continue;
                }
                for &j in &grid.cells[gy as usize * grid.cols + gx as usize] {
                    if j <= i {
                        continue;
                    }
                    let dx = nodes[j].pos[0] - nodes[i].pos[0];
                    let dy = nodes[j].pos[1] - nodes[i].pos[1];
                    if dx * dx + dy * dy <= cutoff_sq {
                        neighbours.push(j);
                    }
                }
            }
        }
        for &j in &neighbours {
            add_repulsion(&mut force, nodes, i, j, strength);
        }
    }
    force
}

/// Keep the wide node cards out of each other's labels. Two passes of
/// rectangle separation per step, along the axis with the smaller overlap.
///
/// The grid holds positions from the start of a pass. A pair that only moves
/// into overlap during that pass is caught by the next pass; the old
/// exhaustive scan saw it in the same pass, so this is a documented, bounded
/// approximation rather than an exact reordering.
fn separate(nodes: &mut [GNode]) -> bool {
    let extent = separation_extent(nodes.len());
    if nodes.len() <= EXHAUSTIVE_LIMIT {
        return separate_exhaustive(nodes, extent, 0.0);
    }
    // Dense cards are drawn as dots, so a sub-visible overlap is not worth a
    // position change. Chasing it is what keeps the tail above the 0.04 pt
    // motion gate forever; the threshold is below that gate for one pair.
    let min_overlap = 0.04;
    let mut moved = false;
    let mut candidates = Vec::new();
    for _ in 0..6 {
        if !separate_grid_pass(nodes, extent, min_overlap, &mut candidates) {
            break;
        }
        moved = true;
    }
    moved
}

fn separate_grid_pass(
    nodes: &mut [GNode],
    extent: [f32; 2],
    min_overlap: f32,
    candidates: &mut Vec<usize>,
) -> bool {
    let grid = Grid::build(nodes, extent);
    let mut moved = false;
    for i in 0..nodes.len() {
        candidates.clear();
        collect_overlaps(nodes, i, &grid, extent, min_overlap, candidates);
        candidates.sort_unstable();
        for &j in candidates.iter() {
            moved |= separate_pair(nodes, i, j, extent, min_overlap);
        }
    }
    moved
}

fn collect_overlaps(
    nodes: &[GNode],
    i: usize,
    grid: &Grid,
    extent: [f32; 2],
    min_overlap: f32,
    out: &mut Vec<usize>,
) {
    let (cx, cy) = grid.coord(nodes[i].pos);
    let y0 = cy.saturating_sub(1);
    let y1 = (cy + 1).min(grid.rows - 1);
    let x0 = cx.saturating_sub(1);
    let x1 = (cx + 1).min(grid.cols - 1);
    for gy in y0..=y1 {
        for gx in x0..=x1 {
            for &j in &grid.cells[gy * grid.cols + gx] {
                if j <= i {
                    continue;
                }
                let dx = nodes[j].pos[0] - nodes[i].pos[0];
                let dy = nodes[j].pos[1] - nodes[i].pos[1];
                if dx.abs() < extent[0] - min_overlap && dy.abs() < extent[1] - min_overlap {
                    out.push(j);
                }
            }
        }
    }
}

/// The original all-pairs separation pass, kept for small vaults so their
/// layout is unchanged.
fn separate_exhaustive(nodes: &mut [GNode], extent: [f32; 2], min_overlap: f32) -> bool {
    let mut moved = false;
    for _ in 0..2 {
        let mut pass_moved = false;
        for i in 0..nodes.len() {
            for j in i + 1..nodes.len() {
                if separate_pair(nodes, i, j, extent, min_overlap) {
                    moved = true;
                    pass_moved = true;
                }
            }
        }
        if !pass_moved {
            break;
        }
    }
    moved
}

/// Whether full cards still fit inside `SEP_FULL_FILL` of the world. Below
/// this density the layout keeps the original card envelope; above it, the
/// isotropic marker envelope takes over.
///
/// The view reads this too (#190): Global draws cards only while the settled
/// layout can keep card spacing, so a vault in the 116–118 band no longer draws
/// every card over a dot-packed layout.
#[must_use]
pub fn cards_fit(n: usize) -> bool {
    n as f32 * (CARD_W + SETTLE_PAD) * (CARD_H + SETTLE_PAD) <= SEP_FULL_FILL * WORLD[0] * WORLD[1]
}

/// The rest length a link springs to at this density.
///
/// The world is fixed while a real vault's link count is not, so a fixed 175 pt
/// link asks for more area than the world has: a degree-8 graph at 175 pt wants
/// a square nearly the width of the world for links alone, and the excess is
/// paid in wall clamping and edges that cross the whole canvas. Scaling the
/// link with the square root of the area per node keeps the graph's natural
/// scale in proportion to the world:
///
/// ```text
/// 150 → 110 pt   300 → 78 pt   600 → 55 pt
/// 1000 → 43 pt  2000 → 30 pt
/// ```
///
/// Below about 60 notes the formula is above `LINK_LEN`, so it clamps to 175
/// and small vaults — including the 15-note sample — keep their original
/// structure.
#[must_use]
pub fn link_len(n: usize) -> f32 {
    if n == 0 {
        return LINK_LEN;
    }
    let area = WORLD[0] * WORLD[1] / n as f32;
    (LINK_WORLD_FRACTION * area.sqrt()).min(LINK_LEN)
}

/// The density-scaled footprint every marker must have: full marker spacing
/// while it fits, then the square root of the area left per node. There is no
/// cutoff: the envelope shrinks with density instead of disappearing at 405
/// notes, so packing, separation and the drawn dot all use one number (#190).
///
/// The UI caps a drawn dot (plus a small pad) at this value, so a dot can never
/// be wider than the spacing the settled layout guarantees.
#[must_use]
pub fn marker_extent(n: usize) -> f32 {
    if n == 0 {
        return DOT_SEP;
    }
    let area = SEP_FULL_FILL * WORLD[0] * WORLD[1] / n as f32;
    area.sqrt().min(DOT_SEP)
}

/// Full card separation while cards fit; below that, shrink both axes so the
/// available world area per node is respected. Above card country the envelope
/// is the isotropic [`marker_extent`] — the old 176×60 card shrink left a
/// 49×17 reach at 1,000 notes, far below the 28 pt dot it was separating.
fn separation_extent(n: usize) -> [f32; 2] {
    if n == 0 {
        return [SEP_CELL_X, SEP_CELL_Y];
    }
    if cards_fit(n) {
        let fill = n as f32 * SEP_AREA / (WORLD[0] * WORLD[1]);
        let scale = if fill <= SEP_FULL_FILL {
            1.0
        } else {
            (SEP_FULL_FILL / fill).sqrt()
        };
        return [SEP_CELL_X * scale, SEP_CELL_Y * scale];
    }
    let marker = marker_extent(n);
    [marker, marker]
}

/// The footprint a drawn card is packed to: the largest card the view draws
/// plus the settle pad. The view's cards scale from 136×38 to 160.5×44.8 by
/// degree (see `graph_view.rs`), so spacing at this envelope keeps even two hub
/// cards apart.
#[must_use]
pub fn card_extent() -> [f32; 2] {
    [CARD_W + SETTLE_PAD, CARD_H + SETTLE_PAD]
}

/// The envelope a settled layout must respect, or `None` only for a lone node.
/// Full cards while they fit, [`marker_extent`] above that: the view draws those
/// densities as dots (see `LOD_ZOOM`), and demanding card spacing would only
/// wedge the packing.
fn settle_extent(n: usize) -> Option<[f32; 2]> {
    if n < 2 {
        return None;
    }
    if cards_fit(n) {
        return Some(card_extent());
    }
    let marker = marker_extent(n);
    Some([marker, marker])
}

/// Pack every overlapping pair out to `extent`. Each pair moves the smallest
/// distance along its own centre-to-centre line that clears both rectangles, so
/// a pile spreads evenly instead of stacking along one axis.
///
/// Each pass is [`PACK_SWEEPS_PER_PASS`] directional sweeps. A sweep visits
/// every node in a fixed order and takes its candidates from a [`Grid`] cell of
/// the envelope (a 3×3 window, the same candidate set the separation pass
/// uses), then sorts them, so the O(n²) pair scan is gone and the result stays
/// deterministic. The grid holds sweep-start positions: a pair pushed into
/// overlap mid-sweep is caught by the next sweep, exactly like the separation
/// pass's documented bound.
///
/// The pack has a fixed schedule and budget ([`SETTLE_PASSES`] passes, fixed
/// pair order). Every [`SETTLE_GROW_EVERY`] passes a stalled blob is re-spaced:
/// card country grows a free blob about the world centre (which escapes a jam
/// that local nudging cannot), and marker country — or any wall-bound blob —
/// is **compacted or spread** toward [`PACK_TARGET_FILL`] of the world about its
/// centroid. Growth alone cannot make room at 600+ notes because the blob is
/// wall-bound; compaction is what turns an unruly spread into a packable bbox.
fn pack_overlaps(nodes: &mut [GNode], extent: [f32; 2]) -> bool {
    if !envelope_violated(nodes, extent) {
        return false;
    }
    let mut moved = false;
    let mut candidates = Vec::new();
    for pass in 0..SETTLE_PASSES {
        if pass > 0 && pass % SETTLE_GROW_EVERY == 0 {
            moved |= respace(nodes, extent);
        }
        if pack_pass(nodes, extent, &mut candidates) {
            moved = true;
            continue;
        }
        // A pass that moves nothing is either clean or jammed (typically with
        // part of the blob clamped at a wall). A clean layout stops here; a
        // jammed one is re-spaced once more and given another pass. The pass
        // budget still bounds the whole schedule.
        if !envelope_violated(nodes, extent) {
            break;
        }
        if pass + 1 >= SETTLE_PASSES || !respace(nodes, extent) {
            break;
        }
        moved = true;
    }
    moved
}

/// One grid-backed radial packing pass: [`PACK_SWEEPS_PER_PASS`] directional
/// sweeps, each visiting every node in a fixed order and taking candidates from
/// a 3×3 [`Grid`] window. Alternating direction cancels the systematic bias of
/// a single order (the first nodes always give way to the last), which is what
/// lets a dense hub unjam inside [`SETTLE_PASSES`]; the grid holds sweep-start
/// positions, and a pair pushed into overlap mid-sweep is caught by the next
/// one — the same documented bound as the separation pass.
fn pack_pass(nodes: &mut [GNode], extent: [f32; 2], candidates: &mut Vec<usize>) -> bool {
    let mut moved = false;
    for sweep in 0..PACK_SWEEPS_PER_PASS {
        moved |= pack_sweep(nodes, extent, candidates, sweep % 2 == 1);
    }
    moved
}

/// One directional sweep. Nodes are moved in index order (or its reverse); a
/// moved node's stale grid cell is corrected by the next sweep.
fn pack_sweep(
    nodes: &mut [GNode],
    extent: [f32; 2],
    candidates: &mut Vec<usize>,
    reverse: bool,
) -> bool {
    let grid = Grid::build(nodes, extent);
    let mut moved = false;
    for step in 0..nodes.len() {
        let i = if reverse {
            nodes.len() - 1 - step
        } else {
            step
        };
        candidates.clear();
        collect_overlaps(nodes, i, &grid, extent, PACK_MOVE_EPS, candidates);
        candidates.sort_unstable();
        for &j in candidates.iter() {
            moved |= separate_pair_radial(nodes, i, j, extent, PACK_MOVE_EPS);
        }
    }
    moved
}

/// Lift collinear cards off a wall the radial pack cannot push them away from.
///
/// [`separate_pair_radial`] pushes a pair along its centre-to-centre line, so
/// two cards on the same row at a wall get a purely horizontal push. Once more
/// cards sit on that row than fit along the wall, those pushes cancel out and
/// the pair stays overlapped. Moving the later card one card-height into the
/// world (the roomier direction) gives the next pack pass room to separate the
/// row. The same applies to a column against a side wall. Deterministic: pairs
/// are visited in a fixed order and ties choose the side with more room.
///
/// Returns whether any card moved.
fn lift_wall_rows(nodes: &mut [GNode], extent: [f32; 2]) -> bool {
    let mut lifted = false;
    let mut candidates = Vec::new();
    let grid = Grid::build(nodes, extent);
    for i in 0..nodes.len() {
        candidates.clear();
        collect_overlaps(nodes, i, &grid, extent, TOUCH_EPS, &mut candidates);
        candidates.sort_unstable();
        for &j in &candidates {
            let (dx, dy) = (
                nodes[j].pos[0] - nodes[i].pos[0],
                nodes[j].pos[1] - nodes[i].pos[1],
            );
            // Bottom or top wall, same row: lift vertically into the world.
            let (wall_y_lo, wall_y_hi) = (EDGE + PACK_WALL_EPS, WORLD[1] - EDGE - PACK_WALL_EPS);
            if dy.abs() <= CARD_COLLINEAR_EPS
                && ((nodes[i].pos[1] <= wall_y_lo && nodes[j].pos[1] <= wall_y_lo)
                    || (nodes[i].pos[1] >= wall_y_hi && nodes[j].pos[1] >= wall_y_hi))
            {
                let room_up = nodes[j].pos[1] - EDGE;
                let room_down = WORLD[1] - EDGE - nodes[j].pos[1];
                if room_up.max(room_down) >= extent[1] - dy.abs() {
                    let step = extent[1] - dy.abs() + PACK_MOVE_EPS;
                    nodes[j].pos[1] = (nodes[j].pos[1]
                        + if room_up >= room_down { -step } else { step })
                    .clamp(EDGE, WORLD[1] - EDGE);
                    lifted = true;
                }
                continue;
            }
            // Left or right wall, same column: lift horizontally.
            let (wall_x_lo, wall_x_hi) = (EDGE + PACK_WALL_EPS, WORLD[0] - EDGE - PACK_WALL_EPS);
            if dx.abs() <= CARD_COLLINEAR_EPS
                && ((nodes[i].pos[0] <= wall_x_lo && nodes[j].pos[0] <= wall_x_lo)
                    || (nodes[i].pos[0] >= wall_x_hi && nodes[j].pos[0] >= wall_x_hi))
            {
                let room_left = nodes[j].pos[0] - EDGE;
                let room_right = WORLD[0] - EDGE - nodes[j].pos[0];
                if room_left.max(room_right) >= extent[0] - dx.abs() {
                    let step = extent[0] - dx.abs() + PACK_MOVE_EPS;
                    nodes[j].pos[0] = (nodes[j].pos[0]
                        + if room_left >= room_right { -step } else { step })
                    .clamp(EDGE, WORLD[0] - EDGE);
                    lifted = true;
                }
            }
        }
    }
    lifted
}

/// Re-space a stalled pack: compact a wall-bound blob toward a target bbox,
/// otherwise grow a free one about the world centre. Returns whether any
/// position changed.
fn respace(nodes: &mut [GNode], extent: [f32; 2]) -> bool {
    let Some([x0, y0, x1, y1]) = bbox(nodes) else {
        return false;
    };
    let width = (x1 - x0).max(1.0);
    let height = (y1 - y0).max(1.0);
    let usable_w = WORLD[0] - EDGE * 2.0;
    let usable_h = WORLD[1] - EDGE * 2.0;
    let wall_bound = nodes.iter().any(|node| {
        node.pos[0] <= EDGE + PACK_WALL_EPS
            || node.pos[0] >= WORLD[0] - EDGE - PACK_WALL_EPS
            || node.pos[1] <= EDGE + PACK_WALL_EPS
            || node.pos[1] >= WORLD[1] - EDGE - PACK_WALL_EPS
    }) || width >= usable_w - PACK_WALL_EPS
        || height >= usable_h - PACK_WALL_EPS;

    // Card country grows a free blob (the cards need room), but a marker blob
    // never does: its cells already fit in the target bbox, and growing one is
    // what walked a wall-bound marker blob back into the walls (compaction,
    // growth, compaction — seen on a 2,000-note hub, #190). Marker country
    // always re-spaces toward the target bbox, which shrinks an over-spread
    // blob and gives a small one exactly the room its cells need.
    //
    // The axes are scaled independently. A uniform scale cannot reach a target
    // bbox that is wider than the blob's own aspect once the shorter axis hits
    // the wall clamp; it undershoots, leaving the cells too dense to unjam.
    // Scaling each axis toward its target dimension reaches PACK_TARGET_FILL
    // exactly and never turns an expansion into an overlap (both axes only
    // grow).
    let (centre, scale_x, scale_y) = if !wall_bound && cards_fit(nodes.len()) {
        let grow = SETTLE_GROW;
        (crate::camera::world_centre(), grow, grow)
    } else {
        let target_area = (PACK_TARGET_FILL * WORLD[0] * WORLD[1])
            .max(nodes.len() as f32 * extent[0] * extent[1]);
        let aspect = usable_w / usable_h;
        let target_w = (target_area * aspect).sqrt().min(usable_w);
        let target_h = (target_area / target_w).min(usable_h);
        let scale_x = (target_w / width).clamp(0.25, 2.0);
        let scale_y = (target_h / height).clamp(0.25, 2.0);
        (centroid(nodes), scale_x, scale_y)
    };
    if (scale_x - 1.0).abs() < 1e-4 && (scale_y - 1.0).abs() < 1e-4 {
        return false;
    }
    for node in nodes.iter_mut() {
        node.pos[0] =
            (centre[0] + (node.pos[0] - centre[0]) * scale_x).clamp(EDGE, WORLD[0] - EDGE);
        node.pos[1] =
            (centre[1] + (node.pos[1] - centre[1]) * scale_y).clamp(EDGE, WORLD[1] - EDGE);
    }
    true
}

/// The bounding box of the nodes' centres, or `None` when there are none.
fn bbox(nodes: &[GNode]) -> Option<[f32; 4]> {
    let mut boxed: Option<[f32; 4]> = None;
    for node in nodes {
        boxed = Some(match boxed {
            None => [node.pos[0], node.pos[1], node.pos[0], node.pos[1]],
            Some([x0, y0, x1, y1]) => [
                x0.min(node.pos[0]),
                y0.min(node.pos[1]),
                x1.max(node.pos[0]),
                y1.max(node.pos[1]),
            ],
        });
    }
    boxed
}

/// The mean position of the nodes (the blob's centre for compaction).
fn centroid(nodes: &[GNode]) -> [f32; 2] {
    let mut sum = [0.0f32; 2];
    for node in nodes {
        sum[0] += node.pos[0];
        sum[1] += node.pos[1];
    }
    let n = nodes.len().max(1) as f32;
    [sum[0] / n, sum[1] / n]
}

/// True when any pair still violates `extent` by more than the touching
/// epsilon. Uses the same grid candidate set as the pack, so it is O(n) and
/// safe to poll from the dormancy gate at 2,000 notes.
fn envelope_violated(nodes: &[GNode], extent: [f32; 2]) -> bool {
    if nodes.len() < 2 {
        return false;
    }
    let grid = Grid::build(nodes, extent);
    let mut candidates = Vec::new();
    for i in 0..nodes.len() {
        candidates.clear();
        collect_overlaps(nodes, i, &grid, extent, TOUCH_EPS, &mut candidates);
        if !candidates.is_empty() {
            return true;
        }
    }
    false
}

/// The minimal move along the centre-to-centre direction that clears the two
/// rectangles, split evenly (or given wholly to the free node when one is held)
/// and clamped to the world.
fn separate_pair_radial(
    nodes: &mut [GNode],
    i: usize,
    j: usize,
    extent: [f32; 2],
    min_overlap: f32,
) -> bool {
    let (share_i, share_j) = match (nodes[i].fixed, nodes[j].fixed) {
        (true, true) => return false,
        (true, false) => (0.0, 1.0),
        (false, true) => (1.0, 0.0),
        (false, false) => (0.5, 0.5),
    };
    let dx = nodes[j].pos[0] - nodes[i].pos[0];
    let dy = nodes[j].pos[1] - nodes[i].pos[1];
    let ox = extent[0] - dx.abs();
    let oy = extent[1] - dy.abs();
    if ox <= min_overlap || oy <= min_overlap {
        return false;
    }
    let d = (dx * dx + dy * dy).sqrt();
    let (ux, uy) = if d < 1e-3 {
        (1.0f32, 0.0f32)
    } else {
        (dx / d, dy / d)
    };
    let tx = if ux.abs() > 1e-6 {
        ox / ux.abs()
    } else {
        f32::INFINITY
    };
    let ty = if uy.abs() > 1e-6 {
        oy / uy.abs()
    } else {
        f32::INFINITY
    };
    let t = tx.min(ty);
    if !t.is_finite() {
        return false;
    }
    let before = [nodes[i].pos, nodes[j].pos];
    nodes[i].pos[0] = (nodes[i].pos[0] - ux * t * share_i).clamp(EDGE, WORLD[0] - EDGE);
    nodes[i].pos[1] = (nodes[i].pos[1] - uy * t * share_i).clamp(EDGE, WORLD[1] - EDGE);
    nodes[j].pos[0] = (nodes[j].pos[0] + ux * t * share_j).clamp(EDGE, WORLD[0] - EDGE);
    nodes[j].pos[1] = (nodes[j].pos[1] + uy * t * share_j).clamp(EDGE, WORLD[1] - EDGE);
    nodes[i].pos != before[0] || nodes[j].pos != before[1]
}

/// Separate one pair, if it overlaps. Returns true when a position changed.
fn separate_pair(
    nodes: &mut [GNode],
    i: usize,
    j: usize,
    extent: [f32; 2],
    min_overlap: f32,
) -> bool {
    let dx = nodes[j].pos[0] - nodes[i].pos[0];
    let dy = nodes[j].pos[1] - nodes[i].pos[1];
    let ox = extent[0] - dx.abs();
    let oy = extent[1] - dy.abs();
    if ox <= min_overlap || oy <= min_overlap {
        return false;
    }
    let (share_i, share_j) = match (nodes[i].fixed, nodes[j].fixed) {
        (true, true) => return false,
        (true, false) => (0.0, 1.0),
        (false, true) => (1.0, 0.0),
        (false, false) => (0.5, 0.5),
    };
    // `u` points from j to i along the axis of smaller overlap.
    let (ux, uy, amount) = if ox < oy {
        (if dx >= 0.0 { -1.0 } else { 1.0 }, 0.0, ox)
    } else {
        (0.0, if dy >= 0.0 { -1.0 } else { 1.0 }, oy)
    };
    nodes[i].pos[0] = (nodes[i].pos[0] + ux * amount * share_i).clamp(EDGE, WORLD[0] - EDGE);
    nodes[i].pos[1] = (nodes[i].pos[1] + uy * amount * share_i).clamp(EDGE, WORLD[1] - EDGE);
    nodes[j].pos[0] = (nodes[j].pos[0] - ux * amount * share_j).clamp(EDGE, WORLD[0] - EDGE);
    nodes[j].pos[1] = (nodes[j].pos[1] - uy * amount * share_j).clamp(EDGE, WORLD[1] - EDGE);
    true
}

fn seed(index: usize, rel: &str, count: usize) -> [f32; 2] {
    let c = crate::camera::world_centre();
    let angle = index as f32 * 2.399_963_2 + (hash(rel) % 1000) as f32 / 1000.0 * 0.9;
    let radius = (74.0 + 27.0 * (index as f32).sqrt()) * seed_scale(count);
    [
        c[0] + angle.cos() * radius * 1.16,
        c[1] + angle.sin() * radius * 0.86,
    ]
}

/// Keep the starting spiral inside the world once it is wider than the world.
///
/// A 2000-note spiral reaches ~1100 pt below the centre, so without this most
/// nodes start clamped against the top and bottom walls; the pile's own
/// repulsion then holds them there and the layout never settles. The scale is
/// exactly `1.0` up to [`EXHAUSTIVE_LIMIT`], so small vaults (the sample and the
/// snapshot tests) keep their original seeds.
fn seed_scale(count: usize) -> f32 {
    if count <= EXHAUSTIVE_LIMIT {
        return 1.0;
    }
    let max_radius = 74.0 + 27.0 * ((count - 1) as f32).sqrt();
    let available = ((WORLD[0] * 0.5 - EDGE) / 1.16).min((WORLD[1] * 0.5 - EDGE) / 0.86);
    (available / max_radius).clamp(0.15, 1.0)
}

fn hash(s: &str) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for b in s.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100_0000_01b3);
    }
    h
}

#[cfg(test)]
mod tests {
    use super::*;
    use muninn_core::testing::TempVault;

    fn vault() -> TempVault {
        TempVault::new(&[
            ("A.md", "[[B]] [[C]]"),
            ("B.md", "[[A]]"),
            ("C.md", "[[B]] [[D]]"),
            ("D.md", "[[C]] [[A]]"),
        ])
    }

    #[test]
    fn edges_are_undirected_and_deduplicated() {
        let tmp = vault();
        let v = tmp.load();
        let g = Graph::new(&v);
        // A-B, A-C, B-C, C-D, A-D are all one pair each; reciprocal links collapse.
        assert_eq!(g.edges.len(), 5, "{:?}", g.edges);
        assert_eq!(g.nodes.len(), 4);
    }

    #[test]
    fn layout_is_deterministic() {
        let tmp = vault();
        let v = tmp.load();
        let mut one = Graph::new(&v);
        let mut two = Graph::new(&v);
        for _ in 0..120 {
            one.step();
            two.step();
        }
        for (a, b) in one.nodes.iter().zip(&two.nodes) {
            assert_eq!(a.title, b.title);
            assert!(
                (a.pos[0] - b.pos[0]).abs() < 1e-4,
                "{:?} {:?}",
                a.pos,
                b.pos
            );
            assert!((a.pos[1] - b.pos[1]).abs() < 1e-4);
        }
    }

    /// A rename keeps the note and link counts, so only the reseed flag can
    /// tell `sync` that the node has a new rel and a fresh seed position.
    #[test]
    fn a_rename_reseeds_and_reheats_at_equal_counts() {
        let tmp = TempVault::new(&[("Old.md", "# Old\n"), ("Other.md", "# Other\n")]);
        let v = tmp.load();
        let mut g = Graph::new(&v);
        while !g.is_quiet() {
            g.settle_quietly(64);
        }
        assert_eq!(g.heat, 0.0, "the fixture starts settled");

        std::fs::rename(tmp.path().join("Old.md"), tmp.path().join("New.md"))
            .expect("rename fixture");
        let v2 = tmp.load();
        assert_eq!(v2.notes.len(), v.notes.len());
        g.sync(&v2);
        assert_eq!(g.nodes.len(), v2.notes.len(), "same node count");
        assert!(
            g.heat > 0.0,
            "the reseeded node must reheat instead of staying frozen at its old position"
        );
    }

    /// #429: the reduced-motion quiet settle must land exactly where the
    /// frame-by-frame settle lands. It runs the same `step`, only batched, so
    /// it may not change the trajectory (the caller paints one frame), and it
    /// must stop on the same quiet tail instead of spending its whole budget.
    #[test]
    fn quiet_settling_matches_a_normal_settle_and_lands_quiet() {
        let tmp = vault();
        let v = tmp.load();
        let mut quiet = Graph::new(&v);
        let mut normal = Graph::new(&v);

        let mut chunks = 0;
        while !quiet.is_quiet() {
            quiet.settle_quietly(12);
            chunks += 1;
            assert!(chunks < 1000, "the quiet settle must terminate");
        }
        // The stop condition reads the layout, not the batch size, so a
        // one-step schedule stops on the same step and reaches the same place.
        while !normal.is_quiet() {
            normal.step();
        }

        assert_eq!(quiet.heat, 0.0, "heat runs out");
        assert!(quiet.is_quiet(), "and the layout is quiet");
        for (a, b) in quiet.nodes.iter().zip(&normal.nodes) {
            assert_eq!(
                a.pos, b.pos,
                "{}: quiet and normal positions differ",
                a.title
            );
            assert_eq!(a.vel, [0.0; 2], "{}: a quiet node is at rest", a.title);
        }
        assert!(
            !envelope_violated(&quiet.nodes, card_extent()),
            "the settled layout is at card spacing"
        );
    }

    #[test]
    fn layout_finishes_and_stays_in_the_world() {
        let tmp = vault();
        let v = tmp.load();
        let mut g = Graph::new(&v);
        for _ in 0..600 {
            g.step();
        }
        assert!(!g.step() || g.heat == 0.0);
        for node in &g.nodes {
            assert!(node.pos[0] >= EDGE && node.pos[0] <= WORLD[0] - EDGE);
            assert!(node.pos[1] >= EDGE && node.pos[1] <= WORLD[1] - EDGE);
        }
    }

    #[test]
    fn bounds_and_visible_edges_follow_the_selection() {
        let tmp = vault();
        let v = tmp.load();
        let g = Graph::new(&v);
        let a = v.resolve("A").unwrap();
        let b = v.resolve("B").unwrap();
        let c = v.resolve("C").unwrap();
        let bounds = g.bounds(&[a, b]).unwrap();
        assert!(bounds[2] > bounds[0]);
        let edges = g.visible_edges(&[a, b, c]);
        assert!(edges.contains(&(a.min(b), a.max(b))));
        assert_eq!(g.visible_edges(&[a]), Vec::new());
    }
}

#[cfg(test)]
mod orphan_tests {
    use super::*;
    use muninn_core::testing::TempVault;

    /// #542: an isolated note or a disconnected island has no springs holding
    /// it to the main cluster, so ordinary gravity lets pairwise repulsion drive
    /// it far away and stretch the fitted graph around empty space. They must
    /// stay near the main component instead.
    #[test]
    fn isolated_notes_and_disconnected_islands_stay_near_the_cluster() {
        let tmp = TempVault::new(&[
            ("A.md", "[[B]] [[C]]"),
            ("B.md", "[[A]] [[C]]"),
            ("C.md", "[[A]] [[D]]"),
            ("D.md", "[[C]]"),
            ("Orphan.md", "# Orphan\n"),
            ("Island A.md", "[[Island B]]"),
            ("Island B.md", "[[Island A]]"),
        ]);
        let v = tmp.load();
        let mut g = Graph::new(&v);
        let mut chunks = 0;
        while !g.is_quiet() {
            g.settle_quietly(64);
            chunks += 1;
            assert!(chunks < 1000, "orphan layout must settle");
        }
        let is_main = |rel: &str| matches!(rel, "A.md" | "B.md" | "C.md" | "D.md");
        let main: Vec<&GNode> = g.nodes.iter().filter(|n| is_main(&n.rel)).collect();
        assert_eq!(main.len(), 4, "the fixture has a four-note main component");
        let mut centre = [0.0f32; 2];
        for node in &main {
            centre[0] += node.pos[0];
            centre[1] += node.pos[1];
        }
        centre[0] /= main.len() as f32;
        centre[1] /= main.len() as f32;
        let distance =
            |pos: [f32; 2]| ((pos[0] - centre[0]).powi(2) + (pos[1] - centre[1]).powi(2)).sqrt();
        let radius = main
            .iter()
            .map(|node| distance(node.pos))
            .fold(0.0f32, f32::max);
        for node in g.nodes.iter().filter(|n| !is_main(&n.rel)) {
            let d = distance(node.pos);
            assert!(
                d <= radius * 1.1,
                "{} drifted {d:.1} pt from the main centre, beyond the {radius:.1} pt cluster radius",
                node.rel
            );
        }
    }
    #[test]
    fn direct_structural_edits_refresh_the_orphan_mask() {
        let tmp = TempVault::new(&[("A.md", "[[B]]"), ("B.md", "[[A]]"), ("C.md", "# Alone\n")]);
        let v = tmp.load();
        let mut g = Graph::new(&v);
        assert_eq!(g.orphans, [false, false, true], "C starts disconnected");
        g.edges.push((1, 2));
        g.reheat();
        assert!(g.step());
        assert!(
            g.orphans.is_empty(),
            "an edge-only edit reconnects the graph"
        );

        let extra = g.nodes[0].clone();
        g.nodes.push(extra);
        g.reheat();
        assert!(g.step(), "the edited graph steps without panicking");
        assert_eq!(g.orphans.len(), g.nodes.len());
        assert!(g.orphans.last().copied().unwrap_or(false));
    }
}

#[cfg(test)]
mod dense {
    use super::*;
    use muninn_core::testing::big_vault;

    #[test]
    fn dense_layout_goes_dormant_with_bounded_residual() {
        // Above EXHAUSTIVE_LIMIT, so the dense settling rules apply. One node is
        // held (as during a drag) so the settle pack does not run: this test is
        // about the residual creep the heat-aware dormancy gate bounds, and the
        // pack replaces that path for dense vaults it can pack. Holding a node
        // is how the pack is suppressed without depending on the density
        // threshold, whose frame count differs by platform float path.
        let tmp = big_vault(260);
        let v = tmp.load();
        let mut g = Graph::new(&v);
        g.nodes[0].fixed = true;
        let mut quiet = 0;
        let mut last_delta = 0.0f32;
        let mut dormant_at = None;
        for frame in 1..=4000 {
            let before: Vec<[f32; 2]> = g.nodes.iter().map(|node| node.pos).collect();
            let moved = g.step();
            let delta = g
                .nodes
                .iter()
                .zip(&before)
                .fold(0.0f32, |max, (node, old)| {
                    max.max((node.pos[0] - old[0]).abs())
                        .max((node.pos[1] - old[1]).abs())
                });
            if moved {
                quiet = 0;
                last_delta = delta;
            } else {
                quiet += 1;
                if quiet == 30 {
                    dormant_at = Some(frame);
                    break;
                }
            }
        }
        let frame = dormant_at.expect("dense layout must quiesce within 4000 frames");
        assert!(
            last_delta < 0.5,
            "residual motion at dormancy must be sub-pixel, got {last_delta} pt at frame {frame}"
        );
        // Heat-aware dormancy stops integration; reheat resumes it.
        assert_eq!(g.heat, 0.0);
        g.reheat();
        let _ = g.step();
        assert!(g.heat > 0.0 && g.heat < 1.0, "reheat must resume the step");
    }

    #[test]
    fn dense_seeds_stay_inside_the_world() {
        // The old spiral reached ~1100 pt below centre at 2000 notes and wedged
        // most nodes against a wall. Scaling only above EXHAUSTIVE_LIMIT keeps
        // the small-vault sample exact.
        for count in [201usize, 500, 2000] {
            for index in [0usize, count / 2, count - 1] {
                let p = seed(index, "folder/note", count);
                assert!(p[0] > EDGE && p[0] < WORLD[0] - EDGE, "{count}: {p:?}");
                assert!(p[1] > EDGE && p[1] < WORLD[1] - EDGE, "{count}: {p:?}");
            }
        }
        // At and below the exhaustive limit the scale is exactly 1.0.
        assert_eq!(seed_scale(EXHAUSTIVE_LIMIT), 1.0);
        assert_eq!(seed(5, "x", EXHAUSTIVE_LIMIT), seed(5, "x", 2));
    }
}

/// #136: a settled, dense layout must not draw two nodes on top of each other.
///
/// The measurement is the one the issue used on a settled `--tree` dump, in
/// world space: a screen-space pair overlaps exactly when the same pair overlaps
/// in world space (the camera scales positions and card sizes together), and
/// `CARD_W`×`CARD_H` is the largest card the view can draw, so a settled layout
/// that clears it can never show overlapping cards at any zoom.
#[cfg(test)]
mod settle {
    use super::*;
    use muninn_core::testing::{TempVault, big_vault, linked_vault};

    /// A small deterministic generator for the vault shape #303 measured: 201
    /// notes in the nine directories the user's vault has, one ~50-link hub, a
    /// p50 degree of 0, and 55 tags over ~180 incidences. Counts come from the
    /// report at `/home/ret/Development/muninn-graph-debug`; only the shape is
    /// reproduced, no vault content.
    struct Lcg(u64);

    impl Lcg {
        fn next(&mut self) -> u64 {
            self.0 = self
                .0
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            self.0 >> 33
        }
        fn below(&mut self, n: usize) -> usize {
            (self.next() % n as u64) as usize
        }
        fn chance(&mut self, p: f64) -> bool {
            (self.next() as f64 / (1u64 << 31) as f64) < p
        }
    }

    fn shaped_vault(tags: usize, incidences: usize) -> TempVault {
        const DIRS: [usize; 9] = [92, 37, 35, 25, 4, 4, 2, 1, 1];
        let mut rng = Lcg(0x5eed_1234);
        let mut dir_of = Vec::new();
        for (dir, &size) in DIRS.iter().enumerate() {
            for _ in 0..size {
                dir_of.push(dir);
            }
        }
        let n = dir_of.len();
        let mut links: Vec<Vec<usize>> = vec![Vec::new(); n];
        let add = |links: &mut [Vec<usize>], a: usize, b: usize| {
            if a != b {
                links[a].push(b);
                links[b].push(a);
            }
        };
        // The dominant hub (the real vault has one note of degree ~95).
        for _ in 0..50 {
            let to = rng.below(n);
            add(&mut links, 0, to);
        }
        // Two medium hubs, ~18 links each.
        for hub in [93usize, 130] {
            for _ in 0..18 {
                add(&mut links, hub, rng.below(n));
            }
        }
        // Local structure: same-directory neighbours, sometimes.
        for i in 1..n {
            if dir_of[i] == dir_of[i - 1] && rng.chance(0.45) {
                add(&mut links, i, i - 1);
            }
            if dir_of[i] == dir_of[i - 1] && i + 1 < n && rng.chance(0.2) {
                add(&mut links, i, i + 1);
            }
            if rng.chance(0.12) {
                add(&mut links, i, rng.below(n));
            }
        }
        // Tags: Zipf-ish incidences, deduplicated per note, no empty tag.
        let mut tag_notes: Vec<Vec<usize>> = vec![Vec::new(); tags];
        let mut total = 0;
        for notes in &mut tag_notes {
            notes.push(rng.below(n));
            total += 1;
        }
        let mut guard = 0;
        while total < incidences && guard < 100_000 {
            guard += 1;
            let rank = ((rng.next() as f64 / (1u64 << 31) as f64).powi(2) * tags as f64) as usize;
            let tag = rank.min(tags - 1);
            let note = rng.below(n);
            if !tag_notes[tag].contains(&note) {
                tag_notes[tag].push(note);
                total += 1;
            }
        }
        let files: Vec<(String, String)> = (0..n)
            .map(|i| {
                let mut body = format!("# Note {i:03}\n\n");
                for &to in &links[i] {
                    body.push_str(&format!("[[Note {to:03}]] "));
                }
                body.push('\n');
                for (tag, notes) in tag_notes.iter().enumerate() {
                    if notes.contains(&i) {
                        body.push_str(&format!("#t{tag:02} "));
                    }
                }
                body.push('\n');
                (format!("d{:02}/Note {i:03}.md", dir_of[i]), body)
            })
            .collect();
        let refs: Vec<(&str, &str)> = files
            .iter()
            .map(|(name, body)| (name.as_str(), body.as_str()))
            .collect();
        TempVault::new(&refs)
    }

    /// The nodes the Local scope draws for a selection, in node-index order:
    /// the note, its links and backlinks, and every tag one of those notes
    /// carries (tag nodes follow the notes, as in `State::visible_nodes`).
    fn local_card_set(g: &Graph, v: &muninn_core::Vault, selected: usize) -> Vec<usize> {
        let mut notes = vec![selected];
        notes.extend(v.notes[selected].links.iter().copied());
        notes.extend(v.notes[selected].backlinks.iter().copied());
        notes.sort_unstable();
        notes.dedup();
        let mut ids = notes.clone();
        let base = v.notes.len();
        for (ordinal, entry) in v.tag_index().values().enumerate() {
            if entry.notes.iter().any(|id| notes.contains(id)) {
                ids.push(base + ordinal);
            }
        }
        ids.retain(|&index| index < g.nodes.len());
        ids
    }

    /// Overlapping pairs among `ids` at the card envelope, as the view draws
    /// them (the largest card is 1.18×, so the envelope is the safe comparand).
    fn card_overlaps(g: &Graph, ids: &[usize]) -> Vec<(usize, usize, f32, f32)> {
        let [w, h] = card_extent();
        let mut out = Vec::new();
        for (a, &i) in ids.iter().enumerate() {
            for &j in &ids[a + 1..] {
                let ox = w - (g.nodes[j].pos[0] - g.nodes[i].pos[0]).abs();
                let oy = h - (g.nodes[j].pos[1] - g.nodes[i].pos[1]).abs();
                if ox > TOUCH_EPS && oy > TOUCH_EPS {
                    out.push((i, j, ox, oy));
                }
            }
        }
        out
    }

    /// The N list the #190 footprint is measured over. 405 is the old
    /// arithmetic cutoff (404 fit, 405 did not); 600/1000 are the densities
    /// that used to be pressed against the walls while overlapping; 2000 is
    /// the perf-style case, gated separately.
    const DENSITIES: [usize; 5] = [150, 300, 405, 600, 1000];

    /// Whether a settled layout keeps every marker pair at the envelope.
    fn assert_packed(g: &Graph, n: usize) {
        let e = marker_extent(n);
        let bad = overlaps(g, e, e);
        assert!(
            bad.is_empty(),
            "{n} notes settle with {} overlapping marker pairs at {e:.3} pt: {:?}",
            bad.len(),
            &bad[..bad.len().min(4)]
        );
        let min_nn = min_nn(g);
        assert!(
            min_nn >= e - 0.01,
            "{n} notes: closest centre pair {min_nn:.3} pt is inside the {e:.3} pt envelope"
        );
    }

    /// The closest centre-to-centre distance in a settled layout.
    fn min_nn(g: &Graph) -> f32 {
        let mut min = f32::INFINITY;
        for i in 0..g.nodes.len() {
            for j in i + 1..g.nodes.len() {
                let dx = g.nodes[j].pos[0] - g.nodes[i].pos[0];
                let dy = g.nodes[j].pos[1] - g.nodes[i].pos[1];
                min = min.min((dx * dx + dy * dy).sqrt());
            }
        }
        min
    }

    /// Bbox area as a fraction of the world — the "fill" the issue measured.
    fn bbox_fill(g: &Graph) -> f32 {
        let Some([x0, y0, x1, y1]) = bbox(&g.nodes) else {
            return 0.0;
        };
        (x1 - x0) * (y1 - y0) / (WORLD[0] * WORLD[1])
    }

    /// The p50/p90/p99 of the settled edge lengths, in world points.
    fn edge_percentiles(g: &Graph) -> [f32; 3] {
        let mut lens: Vec<f32> = g
            .edges
            .iter()
            .map(|&(a, b)| {
                let dx = g.nodes[b].pos[0] - g.nodes[a].pos[0];
                let dy = g.nodes[b].pos[1] - g.nodes[a].pos[1];
                (dx * dx + dy * dy).sqrt()
            })
            .collect();
        lens.sort_by(f32::total_cmp);
        let at = |p: f32| {
            if lens.is_empty() {
                0.0
            } else {
                lens[((lens.len() - 1) as f32 * p).round() as usize]
            }
        };
        [at(0.50), at(0.90), at(0.99)]
    }

    /// Proper crossings between settled edges, ignoring pairs that share an
    /// endpoint. The fixture's edge clutter metric (issue #190); O(E²), so the
    /// spread test only calls it while the edge set is small enough to be cheap
    /// in a debug build.
    fn crossings(g: &Graph) -> usize {
        fn side(o: [f32; 2], p: [f32; 2], q: [f32; 2]) -> f32 {
            (p[0] - o[0]) * (q[1] - o[1]) - (p[1] - o[1]) * (q[0] - o[0])
        }
        let mut count = 0;
        for i in 0..g.edges.len() {
            let (a, b) = g.edges[i];
            for &(c, d) in &g.edges[i + 1..] {
                if a == c || a == d || b == c || b == d {
                    continue;
                }
                let (pa, pb, pc, pd) = (
                    g.nodes[a].pos,
                    g.nodes[b].pos,
                    g.nodes[c].pos,
                    g.nodes[d].pos,
                );
                if side(pc, pd, pa) * side(pc, pd, pb) < 0.0
                    && side(pa, pb, pc) * side(pa, pb, pd) < 0.0
                {
                    count += 1;
                }
            }
        }
        count
    }

    /// Nodes exactly on the world clamp (the integrator writes the wall value).
    fn wall_clamped(g: &Graph) -> usize {
        g.nodes
            .iter()
            .filter(|node| {
                node.pos[0] <= EDGE
                    || node.pos[0] >= WORLD[0] - EDGE
                    || node.pos[1] <= EDGE
                    || node.pos[1] >= WORLD[1] - EDGE
            })
            .count()
    }

    /// Run frames until thirty in a row report no change (the definition of
    /// settled the app's poll loop uses).
    fn settle(g: &mut Graph) -> usize {
        let mut quiet = 0;
        for frame in 1..=8000 {
            if g.step() {
                quiet = 0;
            } else {
                quiet += 1;
                if quiet == 30 {
                    return frame;
                }
            }
        }
        panic!("layout must settle within 8000 frames");
    }

    /// Overlapping pairs of footprints `w`×`h` (both axes must overlap).
    ///
    /// The comparand is `TOUCH_EPS` rather than zero: a packed pair lands with
    /// its edges exactly on the envelope, and f32 rounding then reports an
    /// overlap of ~1e-4 pt on some targets (macOS arm64) — a touching pair, not
    /// a drawn one.
    fn overlaps(g: &Graph, w: f32, h: f32) -> Vec<(usize, usize, f32, f32)> {
        /// Below this the pair is touching, not overlapping.
        const TOUCH_EPS: f32 = 0.01;
        let mut out = Vec::new();
        for i in 0..g.nodes.len() {
            for j in i + 1..g.nodes.len() {
                let ox = w - (g.nodes[j].pos[0] - g.nodes[i].pos[0]).abs();
                let oy = h - (g.nodes[j].pos[1] - g.nodes[i].pos[1]).abs();
                if ox > TOUCH_EPS && oy > TOUCH_EPS {
                    out.push((i, j, ox, oy));
                }
            }
        }
        out
    }

    fn assert_inside_world(g: &Graph) {
        for node in &g.nodes {
            assert!(
                node.pos[0] >= EDGE && node.pos[0] <= WORLD[0] - EDGE,
                "{} left the world at {:?}",
                node.rel,
                node.pos
            );
            assert!(
                node.pos[1] >= EDGE && node.pos[1] <= WORLD[1] - EDGE,
                "{} left the world at {:?}",
                node.rel,
                node.pos
            );
        }
    }

    #[test]
    fn a_dense_vault_settles_without_overlapping_cards() {
        // 90 notes: dense (above SEP_FULL_FILL, so the separation envelope
        // shrinks) yet still card country. This is the reported fixture. Since
        // #303 the settle is progress-aware: this fixture limit-cycles above
        // the progress threshold, so it runs the full 250-step schedule and
        // goes quiet 30 frames later — measured 280, hence the 320 bound (the
        // old fixed timer stopped at 114).
        let tmp = linked_vault(90);
        let v = tmp.load();
        let fill = v.notes.len() as f32 * SEP_AREA / (WORLD[0] * WORLD[1]);
        assert!(fill > SEP_FULL_FILL, "the fixture must be dense: {fill}");
        let mut g = Graph::new(&v);
        let frames = settle(&mut g);
        assert!(
            frames < 320,
            "a dense vault settles in a few seconds: {frames}"
        );
        assert_inside_world(&g);

        let bad = overlaps(&g, CARD_W, CARD_H);
        assert!(
            bad.is_empty(),
            "a settled dense vault draws overlapping cards: {bad:?}"
        );

        // Frozen, not oscillating: the settled positions do not move again.
        let frozen: Vec<[f32; 2]> = g.nodes.iter().map(|node| node.pos).collect();
        for _ in 0..30 {
            assert!(!g.step(), "a settled layout must report no change");
        }
        let after: Vec<[f32; 2]> = g.nodes.iter().map(|node| node.pos).collect();
        assert_eq!(after, frozen, "a settled layout must keep its positions");
    }

    /// #303: the settle keeps going while the shaped fixture is still
    /// visibly arranging, and stops at the schedule's cap.
    ///
    /// The old heat timer stopped this fixture at 84 frames, while its forces
    /// were still moving about 5 pt per node per step. The progress-aware
    /// schedule holds the slow decay as long as the mean motion stays above
    /// [`SETTLE_PROGRESS_SPEED`], so it runs all 250 steps, packs, and is
    /// dormant at frame 251; the 300-frame loop bounds "by the cap". The
    /// motion floor (>150) would fail for the old fixed 84-step timer and for
    /// any regression that lets a large vault stop before it has arranged
    /// itself. Two identical runs must agree exactly, including the dormant
    /// frame — the layout promises identical trajectories for identical input.
    #[test]
    fn a_shaped_vault_keeps_settling_until_progress_stops() {
        let tmp = shaped_vault(55, 182);
        let v = tmp.load();
        let mut runs = Vec::new();
        for run in 0..2 {
            let mut g = Graph::new(&v);
            assert_eq!(g.nodes.len(), 256, "201 notes + 55 tags");
            let mut motion = 0u32;
            let mut dormant_at = None;
            for frame in 1..=300 {
                if g.step() {
                    motion += 1;
                } else {
                    dormant_at = Some(frame);
                    break;
                }
            }
            let frame = dormant_at.unwrap_or_else(|| {
                panic!("run {run}: the 256-node fixture must be dormant by the 250-step cap")
            });
            assert!(
                motion > 150,
                "run {run}: stopped after only {motion} moving frames; the old fixed \
                 timer stopped at 84 while the layout was still arranging itself"
            );
            assert_eq!(
                frame,
                motion + 1,
                "run {run}: dormancy must be the step after the last moving one"
            );
            assert_eq!(g.heat, 0.0, "run {run}: the schedule must be spent");
            assert_inside_world(&g);
            let fill = bbox_fill(&g);
            assert!(
                (0.55..=0.75).contains(&fill),
                "run {run}: the settled blob fills {fill:.3} of the world, outside the \
                 0.55–0.75 band (the soft wall should hold it)"
            );
            assert_eq!(
                wall_clamped(&g),
                0,
                "run {run}: a longer settle must not press nodes into the hard wall clamp"
            );
            runs.push((
                motion,
                frame,
                g.nodes.iter().map(|node| node.pos).collect::<Vec<_>>(),
            ));
        }
        assert_eq!(
            runs[0].0, runs[1].0,
            "the settle length must be deterministic"
        );
        assert_eq!(
            runs[0].1, runs[1].1,
            "the dormant frame must be deterministic"
        );
        assert_eq!(runs[0].2, runs[1].2, "the trajectory must be deterministic");
    }

    #[test]
    fn dense_markers_settle_apart_at_scale() {
        // Past the card country the view draws dots (LOD_ZOOM), but the settled
        // positions still have to keep them apart: 260 notes used to settle with
        // dozens of overlapping markers.
        for tmp in [big_vault(260), linked_vault(300)] {
            let v = tmp.load();
            let mut g = Graph::new(&v);
            settle(&mut g);
            assert_inside_world(&g);
            let bad = overlaps(&g, DOT_SEP, DOT_SEP);
            assert!(
                bad.is_empty(),
                "{} notes settle with overlapping markers: {bad:?}",
                g.nodes.len()
            );
        }
    }

    #[test]
    fn a_vault_above_the_old_pack_limit_settles_clean_and_freezes() {
        // #144: 405 notes used to skip the settle pack entirely and sit in a
        // limit cycle on macOS arm64. #190 removed the cutoff, so 410 now packs
        // to its marker envelope, stops well inside the bound, and freezes.
        let tmp = big_vault(410);
        let v = tmp.load();
        let mut g = Graph::new(&v);
        let frames = settle(&mut g);
        assert!(
            frames < 6000,
            "a vault above the old pack limit must stop settling: {frames}"
        );
        assert_inside_world(&g);
        assert!(
            !g.frozen_overlapping(),
            "the pack must meet the envelope before the layout stops"
        );
        assert_packed(&g, 410);
        let frozen: Vec<[f32; 2]> = g.nodes.iter().map(|node| node.pos).collect();
        for _ in 0..30 {
            assert!(!g.step(), "a stalled layout must report no change");
        }
        let after: Vec<[f32; 2]> = g.nodes.iter().map(|node| node.pos).collect();
        assert_eq!(after, frozen, "the stall guard must freeze positions");
    }

    #[test]
    fn settling_is_deterministic_and_reheats() {
        let tmp = linked_vault(90);
        let v = tmp.load();
        let mut one = Graph::new(&v);
        let mut two = Graph::new(&v);
        settle(&mut one);
        settle(&mut two);
        for (a, b) in one.nodes.iter().zip(&two.nodes) {
            assert_eq!(a.pos, b.pos, "{} settled off its twin", a.rel);
        }

        // A reheat wakes the frozen layout, and the resumed run settles just as
        // deterministically (and just as overlap-free).
        for g in [&mut one, &mut two] {
            g.reheat();
            assert!(g.step(), "reheat must resume the step");
            settle(g);
        }
        for (a, b) in one.nodes.iter().zip(&two.nodes) {
            assert_eq!(a.pos, b.pos, "reheat must settle deterministically");
        }
        let bad = overlaps(&one, CARD_W, CARD_H);
        assert!(bad.is_empty(), "a reheated layout settles clean: {bad:?}");
    }

    /// #190: the footprint has no density cutoff. The table is the issue's
    /// counterfactual, ±0.1: 45.0 at 405, 36.9 at 600, 28.6 at 1000, 20.2 at
    /// 2000.
    #[test]
    fn marker_extent_is_density_scaled() {
        for (n, want) in [(405usize, 45.0f32), (600, 36.9), (1000, 28.6), (2000, 20.2)] {
            let got = marker_extent(n);
            assert!(
                (got - want).abs() <= 0.1,
                "marker_extent({n}) = {got:.3}, want {want} ±0.1"
            );
        }
        // Full marker spacing while it fits, then monotone shrink, never above
        // the drawn dot's largest size.
        assert!(marker_extent(1) <= DOT_SEP);
        assert!(marker_extent(150) <= DOT_SEP);
        let mut last = marker_extent(1);
        for n in [2usize, 100, 404, 405, 600, 1000, 2000, 5000] {
            let now = marker_extent(n);
            assert!(now <= last + 1e-6, "footprint grew at {n}");
            last = now;
        }
    }

    /// #190 slice 2: the density-scaled link rest length. The formula is
    /// `min(175, 0.88 × sqrt(world area / n))`: 150→110, 300→78, 405→66.9,
    /// 600→55, 1000→43, 2000→30 (the table rounds to whole points). Small
    /// vaults clamp to the original 175 pt, so the 15-note sample's springs are
    /// untouched.
    #[test]
    fn link_length_is_density_scaled() {
        for (n, want) in [
            (150usize, 110.0f32),
            (300, 78.0),
            (405, 66.9),
            (600, 55.0),
            (1000, 43.0),
            (2000, 30.0),
        ] {
            let got = link_len(n);
            assert!(
                (got - want).abs() <= 0.5,
                "link_len({n}) = {got:.3}, want {want} (rounded) ±0.5"
            );
        }
        // The clamp: the sample keeps the constant 175 pt rest length.
        assert_eq!(link_len(15), LINK_LEN);
        assert_eq!(link_len(59), LINK_LEN);
        assert!(link_len(60) < LINK_LEN);
        let mut last = link_len(1);
        for n in [
            2usize, 15, 59, 60, 100, 150, 300, 405, 600, 1000, 2000, 5000,
        ] {
            let now = link_len(n);
            assert!(now <= last + 1e-6, "link length grew at {n}");
            last = now;
        }
    }

    /// Every density packs to the same envelope separation uses; 405 is no
    /// worse than 404 (the old arithmetic cliff).
    #[test]
    fn dense_vaults_pack_to_the_marker_envelope() {
        for n in DENSITIES {
            let tmp = linked_vault(n);
            let v = tmp.load();
            let mut g = Graph::new(&v);
            settle(&mut g);
            assert_inside_world(&g);
            assert!(
                !g.frozen_overlapping(),
                "{n} notes froze with a violated envelope"
            );
            assert_packed(&g, n);
        }
    }

    #[test]
    fn a_405_note_vault_is_no_worse_than_404() {
        let mut counts = Vec::new();
        for n in [404usize, 405] {
            let tmp = linked_vault(n);
            let v = tmp.load();
            let mut g = Graph::new(&v);
            settle(&mut g);
            assert_inside_world(&g);
            let e = marker_extent(n);
            let bad = overlaps(&g, e, e);
            assert!(
                bad.is_empty(),
                "{n} notes overlap at their {e:.3} pt envelope: {} pairs",
                bad.len()
            );
            counts.push(bad.len());
        }
        assert!(
            counts[1] <= counts[0],
            "405 ({}) must be no worse than 404 ({})",
            counts[1],
            counts[0]
        );
    }

    /// The spread and edge gates from #190 slice 2: the settled bbox fills
    /// 0.55–0.75 of the world, at most 2% of nodes are wall-clamped, and
    /// settled links are short enough not to draw across the canvas.
    ///
    /// Measured on this fixture after #303's progress-aware settle (fill /
    /// walls / edge p50 / p90 / p99 / crossings per edge): 150 0.569 / 3 / 241
    /// / 418 / 473 / 9.9; 300 0.710 / 0 / 170 / 349 / 436 / 7.8; 405 0.721 / 0
    /// / 158 / 295 / 372 / 8.5; 600 0.734 / 0 / 133 / 245 / 328 / —; 1000
    /// 0.744 / 3 / 104 / 232 / 338 / —.
    ///
    /// The longer settle expands the blob, and `WALL_PRESSURE_INNER`'s soft
    /// envelope is what holds its bbox inside this band and its centres off the
    /// hard `EDGE` clamp (without it the same settle left 6–9 % of 300–600
    /// notes wall-clamped and fill at 0.80). The previous table, measured at
    /// the old 84-step timer, was: 150 0.576 / 3 / 252 / 429 / 491 / 10.2; 300
    /// 0.557 / 1 / 243 / 445 / 615 / 28.2; 405 0.695 / 1 / 371 / 711 / 1013 /
    /// 81.5; 600 0.715 / 0 / 260 / 517 / 723 / —; 1000 0.700 / 0 / 172 / 334
    /// / 474.
    ///
    /// The stride fixture is a 4-generator circulant (+1/+7/+13/+29): its +29
    /// links are chords between regions that a planar embedding cannot bring
    /// together, so at 84 steps 405 sat at p90 711 pt however the forces were
    /// tuned and this test gated it at a no-worse-than bound. The longer settle
    /// now lays those chords out with the rest (measured 295), so 405 passes
    /// 525 like the other densities; its 800 gate is kept only as the old
    /// platform-noise margin.
    #[test]
    fn dense_vaults_spread_without_pressing_the_walls() {
        for n in DENSITIES {
            let tmp = linked_vault(n);
            let v = tmp.load();
            let mut g = Graph::new(&v);
            settle(&mut g);
            let fill = bbox_fill(&g);
            assert!(
                (0.55..=0.75).contains(&fill),
                "{n} notes fill {fill:.3} of the world, outside the 0.55–0.75 band"
            );
            let walls = wall_clamped(&g);
            let limit = (g.nodes.len() as f32 * 0.02).ceil() as usize;
            assert!(
                walls <= limit,
                "{n} notes leave {walls} nodes wall-clamped (limit {limit})"
            );
            let [p50, p90, p99] = edge_percentiles(&g);
            let crossed = if g.edges.len() <= 1700 {
                let count = crossings(&g);
                format!("{:.1}", count as f32 / g.edges.len().max(1) as f32)
            } else {
                "—".to_owned()
            };
            println!(
                "{n} notes: fill {fill:.3}, walls {walls}, edge p50 {p50:.1} / \
                 p90 {p90:.1} / p99 {p99:.1}, crossings/edge {crossed}"
            );
            if n >= 300 {
                // Platform f32/libm noise moves the settled positions, and the
                // edge distribution with them. Each gate keeps a margin over
                // the measured value while still rejecting the pre-slice-2
                // layout (932/989/993/1005 pt at 300/405/600/1000):
                //   300  445 Linux (349 now)        → 525
                //   405  711 structural miss (295)   → 800
                //   600  517 Linux / 536 macOS (245) → 560
                //  1000  334 Linux (232)            → 420
                let gate = match n {
                    405 => 800.0,
                    600 => 560.0,
                    1000 => 420.0,
                    _ => 525.0,
                };
                assert!(
                    p90 <= gate,
                    "{n} notes settle with edge p90 {p90:.1} pt, over the {gate} gate"
                );
            }
        }
    }

    /// The hub shape at 1,000 notes is the other large-vault fixture: it must
    /// pack to its marker envelope, fill the same 0.55–0.75 band without
    /// pressing the walls, and keep its (much more local) edges short.
    #[test]
    fn a_hub_shaped_vault_packs_and_spreads_at_scale() {
        let tmp = big_vault(1000);
        let v = tmp.load();
        let mut g = Graph::new(&v);
        settle(&mut g);
        assert_inside_world(&g);
        assert!(
            !g.frozen_overlapping(),
            "the hub fixture froze with a violated envelope"
        );
        assert_packed(&g, 1000);
        let fill = bbox_fill(&g);
        assert!(
            (0.55..=0.75).contains(&fill),
            "hub 1,000 fills {fill:.3}, outside the 0.55–0.75 band"
        );
        let walls = wall_clamped(&g);
        let limit = (g.nodes.len() as f32 * 0.02).ceil() as usize;
        assert!(
            walls <= limit,
            "hub 1,000 leaves {walls} nodes wall-clamped (limit {limit})"
        );
        let [p50, p90, p99] = edge_percentiles(&g);
        println!(
            "hub 1,000: fill {fill:.3}, walls {walls}, edge p50 {p50:.1} / \
             p90 {p90:.1} / p99 {p99:.1}"
        );
        assert!(
            p90 <= 525.0,
            "hub 1,000 settles with edge p90 {p90:.1} pt, over the 525 gate"
        );
    }

    /// Determinism and reheat on the new N list: two identical vaults settle
    /// to the same positions, and a reheated settled layout does too, still
    /// inside the envelope.
    #[test]
    fn dense_settling_is_deterministic_and_reheats() {
        let tmp = linked_vault(405);
        let v = tmp.load();
        let mut one = Graph::new(&v);
        let mut two = Graph::new(&v);
        settle(&mut one);
        settle(&mut two);
        for (a, b) in one.nodes.iter().zip(&two.nodes) {
            assert_eq!(a.pos, b.pos, "{} settled off its twin", a.rel);
        }
        for g in [&mut one, &mut two] {
            g.reheat();
            assert!(g.step(), "reheat must resume the step");
            settle(g);
        }
        for (a, b) in one.nodes.iter().zip(&two.nodes) {
            assert_eq!(a.pos, b.pos, "reheat must settle deterministically");
        }
        assert_packed(&one, 405);
    }

    /// The small-vault path must not move: 15 notes never take a dense branch
    /// (the 90-note card test covers the boundary), so #190 must leave this
    /// regime and the final pack untouched.
    ///
    /// This used to pin a hash of the settled positions. Those positions start
    /// from `seed`'s `angle.cos()/sin()`, and libm may differ by an ULP across
    /// Linux/macOS/Windows, so a bit hash proves portability as much as it
    /// proves the pack. Instead this proves the portable claim directly: the
    /// fixture stays in card country, and the new pack is a bit-for-bit no-op
    /// on the settled sample.
    #[test]
    fn a_15_note_vault_layout_is_untouched_by_the_pack() {
        let tmp = linked_vault(15);
        let v = tmp.load();
        let mut g = Graph::new(&v);
        settle(&mut g);

        // The density-scaled marker envelope must not reach this regime: 15
        // notes keep the full card envelope.
        let extent = settle_extent(15).expect("15 notes are in card country");
        assert_eq!(extent, [CARD_W + SETTLE_PAD, CARD_H + SETTLE_PAD]);

        // Nor do the density-scaled force constants: the sample's springs and
        // repulsion are the original values by construction (#190 slice 2).
        assert_eq!(link_len(15), LINK_LEN);
        assert_eq!(spring_stiffness(15), SPRING);
        assert_eq!(repulsion_strength(15), REPULSION);

        // "The sample does not move" means the pack owes nothing here. Run the
        // real pack on a copy of the settled nodes and require a no-op, with
        // every f32 bit unchanged.
        let before: Vec<[f32; 2]> = g.nodes.iter().map(|node| node.pos).collect();
        let mut nodes = g.nodes.clone();
        assert!(
            !pack_overlaps(&mut nodes, extent),
            "the 15-note sample must not owe a packing"
        );
        for (index, (node, old)) in nodes.iter().zip(&before).enumerate() {
            assert_eq!(
                node.pos.map(f32::to_bits),
                old.map(f32::to_bits),
                "node {index} moved in the pack; small vaults must stay bit-identical"
            );
        }
    }

    /// The 2,000-note case, perf-gated: the grid pack must clear its 20.2 pt
    /// envelope within the settling bound, not freeze overlapping.
    ///
    /// Measured on this fixture (`--release`): 251 moving steps (the progress
    /// schedule's full 250-step cap plus the pack), quiet at 251, `settle()`'s
    /// 30-frame window reports 280; 0 overlaps at 20.24 pt, fill 0.703, 0
    /// wall-clamped. Before #303 the fixed timer stopped it at 84 steps with
    /// the forces still hot, and its natural quiet took ~2,600 steps.
    #[test]
    #[ignore = "perf: 2000-note settle; run with --release -- --include-ignored"]
    fn a_2000_note_vault_packs_to_its_envelope() {
        let tmp = linked_vault(2000);
        let v = tmp.load();
        let mut g = Graph::new(&v);
        let frames = settle(&mut g);
        println!(
            "2000-note settle: {frames} frames, {} overlaps at {:.3} pt, min NN {:.3}, \
             fill {:.3}, {} wall-clamped",
            overlaps(&g, marker_extent(2000), marker_extent(2000)).len(),
            marker_extent(2000),
            min_nn(&g),
            bbox_fill(&g),
            wall_clamped(&g),
        );
        assert!(
            !g.frozen_overlapping(),
            "2000 notes froze with a violated envelope at frame {frames}"
        );
        assert_inside_world(&g);
        assert_packed(&g, 2000);
    }

    /// #303: the drawn Local set of a user-shaped vault (201 notes + 55 tags,
    /// one ~50-link hub) settles at the marker envelope with ~90 overlapping
    /// cards in view; `pack_cards` must clear every card pair in that set,
    /// leave every node outside it alone, and land on the same positions on a
    /// second run.
    #[test]
    fn the_drawn_local_set_packs_to_card_spacing_above_the_card_boundary() {
        let tmp = shaped_vault(55, 182);
        let v = tmp.load();
        assert_eq!(v.notes.len(), 201, "the reported vault's note count");
        assert_eq!(v.tag_index().len(), 55, "its tag count");
        let mut g = Graph::new(&v);
        assert_eq!(g.nodes.len(), 256, "201 notes + 55 tag nodes");
        settle(&mut g);
        assert!(
            !cards_fit(g.nodes.len()),
            "256 nodes are past the card/dot boundary"
        );
        // The engine keeps its own contract: marker spacing, not card spacing.
        assert_packed(&g, g.nodes.len());

        let ids = local_card_set(&g, &v, 0);
        assert!(
            ids.len() > 60,
            "the hub's drawn set is dozens of cards, got {}",
            ids.len()
        );
        let before = card_overlaps(&g, &ids);
        assert!(
            !before.is_empty(),
            "the fixture must reproduce the drawn-card overlap ({})",
            before.len()
        );

        let settled: Vec<[f32; 2]> = g.nodes.iter().map(|node| node.pos).collect();
        assert!(g.pack_cards(&ids), "the snapshot's set needs a pack");
        let after = card_overlaps(&g, &ids);
        assert!(
            after.is_empty(),
            "{} drawn card pairs still overlap after the pack: {:?}",
            after.len(),
            &after[..after.len().min(4)]
        );
        for &index in &ids {
            if g.nodes[index].pos != settled[index] {
                assert_eq!(
                    g.nodes[index].vel, [0.0; 2],
                    "a moved card must not carry a velocity into the next step"
                );
            }
        }
        for (index, (old, node)) in settled.iter().zip(&g.nodes).enumerate() {
            if !ids.contains(&index) {
                assert_eq!(node.pos, *old, "node {index} outside the set moved");
            }
        }

        // Deterministic: the same vault settles to the same state, and the same
        // ids pack to the same positions.
        let mut twin = Graph::new(&v);
        settle(&mut twin);
        for (a, (old, node)) in settled.iter().zip(&twin.nodes).enumerate() {
            assert_eq!(node.pos, *old, "node {a} settled off its twin");
        }
        assert!(twin.pack_cards(&ids));
        for (a, b) in g.nodes.iter().zip(&twin.nodes) {
            assert_eq!(a.pos, b.pos, "{} packed off its twin", a.rel);
        }
    }
}

#[cfg(test)]
mod grid {
    use super::*;
    use muninn_core::testing::big_vault;
    #[test]
    fn grid_repulsion_matches_the_exhaustive_pass() {
        // Above EXHAUSTIVE_LIMIT, so `repulsion_force` takes the grid path.
        let tmp = big_vault(410);
        let v = tmp.load();
        let mut g = Graph::new(&v);
        // Spread the spiral into several grid cells before comparing.
        for _ in 0..40 {
            g.step();
        }
        let grid = repulsion_force(&g.nodes);
        let exhaustive = pairwise_repulsion(&g.nodes);
        for (i, (a, b)) in grid.iter().zip(&exhaustive).enumerate() {
            // Same candidate set and forces; only the float summation order
            // differs, so the tolerance is rounding, not approximation.
            assert!((a[0] - b[0]).abs() < 1e-3, "node {i}: {a:?} vs {b:?}");
            assert!((a[1] - b[1]).abs() < 1e-3, "node {i}: {a:?} vs {b:?}");
        }
    }
}

#[cfg(test)]
mod tag_node_tests {
    use super::*;
    use muninn_core::testing::TempVault;

    #[test]
    fn tag_nodes_follow_notes_with_edges_and_keep_rel_positions() {
        let tmp = TempVault::new(&[
            ("A.md", "#Beta\n\n[[B]]\n"),
            ("B.md", "#Beta\n"),
            ("C.md", "plain\n"),
        ]);
        let v = tmp.load();
        let mut g = Graph::new(&v);
        let a = v.resolve("A").unwrap();
        let b = v.resolve("B").unwrap();
        let beta = v.notes.len();
        assert_eq!(g.nodes.len(), beta + 1);
        assert!(
            g.nodes[..beta]
                .iter()
                .all(|n| n.kind == NodeKind::Note && n.note.is_some()),
            "note nodes keep indices [0, notes.len())"
        );
        assert_eq!(g.nodes[beta].rel, "#Beta");
        assert_eq!(g.nodes[beta].title, "#Beta");
        assert_eq!(g.nodes[beta].kind, NodeKind::Tag("Beta".to_owned()));
        assert_eq!(g.nodes[beta].note, None);
        assert_eq!(
            g.edges,
            vec![
                (a.min(b), a.max(b)),
                (a.min(beta), a.max(beta)),
                (b.min(beta), b.max(beta)),
            ],
            "edges are node indices, note links first then tag links"
        );
        for _ in 0..30 {
            g.step();
        }
        let kept = g.nodes[beta].pos;

        // An alphabetically earlier tag shifts #Beta to a different index;
        // the position still follows its `#Beta` rel, not its index or title.
        std::fs::write(tmp.path().join("C.md"), "#Alpha\n").expect("fixture write");
        let v2 = tmp.load();
        g.sync(&v2);
        let alpha = v2.notes.len();
        let beta2 = alpha + 1;
        assert_eq!(g.nodes[alpha].rel, "#Alpha");
        assert_eq!(g.nodes[beta2].rel, "#Beta");
        assert_eq!(g.nodes[beta2].kind.tag(), Some("Beta"));
        assert_eq!(g.nodes[beta2].pos, kept, "the tag kept its position");
        assert!(g.edges.contains(&(b.min(beta2), b.max(beta2))));
    }
}
