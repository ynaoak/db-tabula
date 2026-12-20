//! The renderer-agnostic half of the ER layout: which layer a table lands in,
//! where it sits, and how a long edge is routed.
//!
//! Two front ends draw these diagrams, and they disagree about everything
//! *visual*. The desktop canvas caps a node at twelve rows and collapses the
//! rest into "+N more", measures CJK glyphs as two columns, and shows native
//! types; the web node shows canonical types, every column, and optionally
//! comments. None of that belongs in a shared engine, and none of it is
//! shared here. Hand this module one box size per table plus the edges
//! between them, and it answers with coordinates.
//!
//! ## The pipeline
//!
//! 1. **Partition.** Tables are split into connected components — or, when
//!    asked, into subject areas — and each is laid out on its own. Unrelated
//!    clusters no longer interleave across one long layer, and a table with no
//!    references at all goes into a grid of its own instead of crowding the
//!    first row.
//! 2. **Layer** each part by longest reference path.
//! 3. **Split long edges.** An edge spanning several layers becomes a chain of
//!    placeholder nodes, one per layer it crosses. They are what lets the
//!    next two steps see the edge at all.
//! 4. **Order** each layer to reduce crossings (`ordering`). With every edge
//!    now joining adjacent layers, the crossing count it minimises is exact.
//! 5. **Assign coordinates** (`coords`): pull each node toward its
//!    neighbours, so a child sits under its parent and a long edge runs
//!    straight through a channel kept clear for it.
//! 6. **Pack** the parts side by side, the grid last, and align.
//!
//! The placeholders' final positions are returned as each edge's **route** —
//! the bend points that keep it in its channel instead of cutting through the
//! tables in between.

use super::coords::{self, Item};
use super::ordering;
use super::LayoutDirection;

/// The only thing placement needs to know about a table: how big its box is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LayoutBox {
    pub width: f32,
    pub height: f32,
}

/// Where a box ended up — its top-left corner, in world coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placement {
    pub x: f32,
    pub y: f32,
}

/// A bend an edge should pass through, in world coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RoutePoint {
    pub x: f32,
    pub y: f32,
}

/// Where the drawing sits relative to the origin.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum LayerAlign {
    /// The drawing starts at the margin, so it grows right and down from the
    /// origin and no coordinate goes negative.
    #[default]
    Start,
    /// The drawing is centred on zero along the layer axis, so it reads as one
    /// block around the origin.
    Center,
}

/// Spacing and orientation. Nothing here depends on what a table contains.
#[derive(Debug, Clone, Copy)]
pub struct GraphLayoutOptions {
    pub direction: LayoutDirection,
    /// Horizontal gap — between side-by-side boxes when laying out vertically,
    /// between layers when laying out horizontally.
    ///
    /// The two gaps are named for the screen axis they act on rather than the
    /// role they play, because the direction decides which role that is. A
    /// caller that wants "64 across, 80 down" gets exactly that either way.
    pub x_gap: f32,
    /// Vertical gap — the mirror of [`Self::x_gap`].
    pub y_gap: f32,
    /// Blank border kept around the whole drawing. Counts toward the reported
    /// width and height; the start of a [`LayerAlign::Center`] drawing is
    /// centred on zero instead.
    pub margin: f32,
    pub align: LayerAlign,
}

/// Placed boxes, routed edges, and the extent of the drawing.
#[derive(Debug, Clone, PartialEq)]
pub struct GraphLayout {
    /// One placement per input box, in the same order.
    pub placements: Vec<Placement>,
    /// One route per input edge, in the same order: the bends to draw it
    /// through, from its `from` end to its `to` end. Empty when the edge joins
    /// adjacent layers, is a self-reference, or crosses between two parts.
    pub routes: Vec<Vec<RoutePoint>>,
    pub width: f32,
    pub height: f32,
}

/// Separate clusters sit further apart than tables inside one, so the gap
/// between them reads as "unrelated" rather than "next table".
const PART_GAP_FACTOR: f32 = 2.0;
/// Unreferenced tables share a row up to this many before the grid starts
/// wrapping; a handful in a line reads better than a 2×2 block.
const GRID_MIN_ROW: usize = 6;

/// Lay out the boxes.
///
/// `edges` are `(from, to)` index pairs — `from` references `to`, so `to` is
/// the parent and lands in an earlier layer. `seed` fixes the starting order
/// and every tie-break; it must list every box index exactly once. Pass
/// indices sorted by table name for a name-stable diagram, or `0..n` to keep
/// declaration order.
///
/// `groups`, when given, assigns boxes to groups (one entry per box): each
/// group is laid out as its own block, edges between groups do not affect the
/// layout, and ungrouped boxes are partitioned by connectivity as usual.
pub fn place(
    boxes: &[LayoutBox],
    edges: &[(usize, usize)],
    seed: &[usize],
    groups: Option<&[Option<usize>]>,
    options: GraphLayoutOptions,
) -> GraphLayout {
    let mut routes = vec![Vec::new(); edges.len()];
    if boxes.is_empty() {
        return GraphLayout {
            placements: Vec::new(),
            routes,
            width: 0.0,
            height: 0.0,
        };
    }
    // A short or duplicated seed would leave some boxes at the origin, on top
    // of each other, which is easy to miss in a picture and impossible to
    // explain. Worth catching in a debug build rather than shipping the
    // overlap.
    debug_assert_eq!(
        seed.len(),
        boxes.len(),
        "the seed must list every box exactly once"
    );

    let axes = Axes::new(&options);
    let mut rank = vec![usize::MAX; boxes.len()];
    for (r, &i) in seed.iter().enumerate() {
        if i < rank.len() {
            rank[i] = r;
        }
    }

    let (parts, isolated) = partition(boxes.len(), edges, groups, &rank);

    // Lay out every part in its own (along, cross) frame, then pack.
    let mut local: Vec<(f32, f32)> = vec![(0.0, 0.0); boxes.len()];
    let mut blocks: Vec<Block> = Vec::new();
    for members in &parts {
        blocks.push(layout_part(
            members,
            edges,
            boxes,
            &axes,
            &mut local,
            &mut routes,
        ));
    }
    if !isolated.is_empty() {
        blocks.push(layout_grid(&isolated, boxes, &axes, &mut local));
    }

    let part_gap = axes.along_gap * PART_GAP_FACTOR;
    let mut along_cursor = 0.0_f32;
    let mut cross_span = 0.0_f32;
    let mut block_offset: Vec<f32> = Vec::with_capacity(blocks.len());
    for block in &blocks {
        block_offset.push(along_cursor);
        along_cursor += block.along_span + part_gap;
        cross_span = cross_span.max(block.cross_span);
    }
    let along_span = (along_cursor - part_gap).max(0.0);

    let along0 = match options.align {
        LayerAlign::Start => options.margin,
        LayerAlign::Center => -along_span / 2.0,
    };
    let cross0 = options.margin;

    let mut placements = vec![Placement { x: 0.0, y: 0.0 }; boxes.len()];
    for (block, offset) in blocks.iter().zip(&block_offset) {
        for &i in &block.members {
            let (a, c) = local[i];
            let (x, y) = axes.to_xy(along0 + offset + a, cross0 + c);
            placements[i] = Placement { x, y };
        }
        for &edge in &block.routed {
            for point in &mut routes[edge] {
                let (x, y) = axes.to_xy(along0 + offset + point.x, cross0 + point.y);
                *point = RoutePoint { x, y };
            }
        }
    }

    let (width, height) = axes.to_xy(
        2.0 * options.margin + along_span,
        2.0 * options.margin + cross_span,
    );
    GraphLayout {
        placements,
        routes,
        width,
        height,
    }
}

/// Direction-dependent bookkeeping: which screen axis a layer runs along, and
/// which gap applies where.
struct Axes {
    horizontal: bool,
    along_gap: f32,
    between_gap: f32,
}

impl Axes {
    fn new(options: &GraphLayoutOptions) -> Self {
        let horizontal = options.direction == LayoutDirection::Horizontal;
        // Along a layer, a vertical diagram advances in x and a horizontal one
        // in y; between layers it is the other way round.
        let (along_gap, between_gap) = if horizontal {
            (options.y_gap, options.x_gap)
        } else {
            (options.x_gap, options.y_gap)
        };
        Self {
            horizontal,
            along_gap,
            between_gap,
        }
    }

    fn along(&self, b: &LayoutBox) -> f32 {
        if self.horizontal {
            b.height
        } else {
            b.width
        }
    }

    fn across(&self, b: &LayoutBox) -> f32 {
        if self.horizontal {
            b.width
        } else {
            b.height
        }
    }

    fn to_xy(&self, along: f32, cross: f32) -> (f32, f32) {
        if self.horizontal {
            (cross, along)
        } else {
            (along, cross)
        }
    }
}

/// One packed unit: a part, or the grid of unreferenced tables. Coordinates of
/// its members (and the route points of its edges, temporarily stored as
/// `(along, cross)` in `x`/`y`) are relative to the block's own origin.
struct Block {
    members: Vec<usize>,
    routed: Vec<usize>,
    along_span: f32,
    cross_span: f32,
}

/// Split the boxes into parts laid out independently, plus the unreferenced
/// boxes that go into the grid. Parts come back in drawing order: groups by
/// group id, then components largest first; members in seed order.
fn partition(
    count: usize,
    edges: &[(usize, usize)],
    groups: Option<&[Option<usize>]>,
    rank: &[usize],
) -> (Vec<Vec<usize>>, Vec<usize>) {
    let group_of = |i: usize| groups.and_then(|g| g.get(i).copied().flatten());

    let mut parent: Vec<usize> = (0..count).collect();
    fn find(parent: &mut [usize], mut i: usize) -> usize {
        while parent[i] != i {
            parent[i] = parent[parent[i]];
            i = parent[i];
        }
        i
    }
    let union = |parent: &mut Vec<usize>, a: usize, b: usize| {
        let (ra, rb) = (find(parent, a), find(parent, b));
        if ra != rb {
            // The lower-ranked root wins, so a part's identity — and with it
            // every tie-break below — does not depend on edge order.
            if rank[ra] <= rank[rb] {
                parent[rb] = ra;
            } else {
                parent[ra] = rb;
            }
        }
    };

    let mut linked = vec![false; count];
    for &(a, b) in edges {
        if a >= count || b >= count || a == b {
            continue;
        }
        // Inside a grouping, only edges within one group (or among ungrouped
        // tables) hold a part together; an edge between groups is drawn but
        // does not pull them into one block.
        if group_of(a) == group_of(b) {
            union(&mut parent, a, b);
            linked[a] = true;
            linked[b] = true;
        }
    }
    let mut first_in_group: std::collections::BTreeMap<usize, usize> = Default::default();
    for i in 0..count {
        if let Some(g) = group_of(i) {
            let head = *first_in_group.entry(g).or_insert(i);
            union(&mut parent, head, i);
        }
    }

    let mut by_root: std::collections::HashMap<usize, Vec<usize>> = Default::default();
    for i in 0..count {
        let root = find(&mut parent, i);
        by_root.entry(root).or_default().push(i);
    }

    let mut grouped: Vec<(usize, Vec<usize>)> = Vec::new();
    let mut components: Vec<Vec<usize>> = Vec::new();
    let mut isolated: Vec<usize> = Vec::new();
    for (_, mut members) in by_root {
        members.sort_by_key(|&i| rank[i]);
        let head = members[0];
        if let Some(g) = group_of(head) {
            grouped.push((g, members));
        } else if members.len() == 1 && !linked[head] {
            isolated.push(head);
        } else {
            components.push(members);
        }
    }
    grouped.sort_by_key(|(g, _)| *g);
    components.sort_by(|a, b| b.len().cmp(&a.len()).then(rank[a[0]].cmp(&rank[b[0]])));
    isolated.sort_by_key(|&i| rank[i]);

    let mut parts: Vec<Vec<usize>> = grouped.into_iter().map(|(_, m)| m).collect();
    parts.extend(components);
    (parts, isolated)
}

/// A chain of placeholders standing in for one long edge.
struct Chain {
    edge: usize,
    /// Placeholders from the edge's `from` end toward its `to` end.
    dummies: Vec<usize>,
}

/// Layer, split, order, and position one part. Writes each member's
/// `(along, cross)` into `local` and each long edge's route into `routes`.
fn layout_part(
    members: &[usize],
    edges: &[(usize, usize)],
    boxes: &[LayoutBox],
    axes: &Axes,
    local: &mut [(f32, f32)],
    routes: &mut [Vec<RoutePoint>],
) -> Block {
    let m = members.len();
    let mut slot: std::collections::HashMap<usize, usize> = Default::default();
    for (k, &i) in members.iter().enumerate() {
        slot.insert(i, k);
    }
    let local_edges: Vec<(usize, usize, usize)> = edges
        .iter()
        .enumerate()
        .filter_map(|(e, &(a, b))| Some((*slot.get(&a)?, *slot.get(&b)?, e)))
        .collect();

    let pairs: Vec<(usize, usize)> = local_edges.iter().map(|&(a, b, _)| (a, b)).collect();
    let (mut layer, max_layer) = assign_layers(m, &pairs);

    // ── Split long edges into one-layer segments ────────────────────────────
    let mut items: Vec<Item> = members
        .iter()
        .map(|&i| Item {
            size: axes.along(&boxes[i]),
            dummy: false,
        })
        .collect();
    let mut segments: Vec<(usize, usize)> = Vec::new();
    let mut chains: Vec<Chain> = Vec::new();
    for &(f, t, e) in &local_edges {
        if f == t || layer[f] == layer[t] {
            continue;
        }
        let (top, bottom) = if layer[f] < layer[t] { (f, t) } else { (t, f) };
        let mut prev = top;
        let mut dummies = Vec::new();
        for l in layer[top] + 1..layer[bottom] {
            let d = items.len();
            items.push(Item {
                size: 0.0,
                dummy: true,
            });
            layer.push(l);
            segments.push((prev, d));
            dummies.push(d);
            prev = d;
        }
        segments.push((prev, bottom));
        if !dummies.is_empty() {
            if top != f {
                dummies.reverse();
            }
            chains.push(Chain { edge: e, dummies });
        }
    }

    // ── Order and position ──────────────────────────────────────────────────
    let seed: Vec<usize> = (0..items.len()).collect();
    let order = ordering::order_within_layers(&layer, max_layer, &segments, &seed);
    let mut upper = vec![Vec::new(); items.len()];
    let mut lower = vec![Vec::new(); items.len()];
    for &(a, b) in &segments {
        let (u, d) = if layer[a] < layer[b] { (a, b) } else { (b, a) };
        lower[u].push(d);
        upper[d].push(u);
    }
    let centre = coords::assign(&items, &order, &upper, &lower, axes.along_gap);

    // Layer bands across the other axis: as thick as the layer's thickest
    // table. Every layer holds at least one table, so none is zero.
    let mut thickness = vec![0.0_f32; max_layer + 1];
    for (k, &i) in members.iter().enumerate() {
        thickness[layer[k]] = thickness[layer[k]].max(axes.across(&boxes[i]));
    }
    let mut band_start = vec![0.0_f32; max_layer + 1];
    for l in 1..=max_layer {
        band_start[l] = band_start[l - 1] + thickness[l - 1] + axes.between_gap;
    }
    let cross_span = band_start[max_layer] + thickness[max_layer];

    for (k, &i) in members.iter().enumerate() {
        local[i] = (centre[k] - items[k].size / 2.0, band_start[layer[k]]);
    }

    // A placeholder becomes two bends — where the edge enters its layer's band
    // and where it leaves — at the same position along the layer. Inside the
    // band the edge is then a straight run down a channel kept clear of
    // tables, and between bands there are no tables to hit.
    let mut routed = Vec::new();
    for chain in &chains {
        let (from, _) = edges[chain.edge];
        let descending = slot
            .get(&from)
            .map(|&k| layer[k] < layer[chain.dummies[0]])
            .unwrap_or(true);
        let mut points = Vec::with_capacity(chain.dummies.len() * 2);
        for &d in &chain.dummies {
            let l = layer[d];
            let near = band_start[l];
            let far = band_start[l] + thickness[l];
            let (first, second) = if descending { (near, far) } else { (far, near) };
            // Stored as (along, cross) until the block is packed.
            points.push(RoutePoint {
                x: centre[d],
                y: first,
            });
            points.push(RoutePoint {
                x: centre[d],
                y: second,
            });
        }
        routes[chain.edge] = points;
        routed.push(chain.edge);
    }

    let along_span = items
        .iter()
        .zip(&centre)
        .map(|(item, c)| c + item.size / 2.0)
        .fold(0.0_f32, f32::max);
    Block {
        members: members.to_vec(),
        routed,
        along_span,
        cross_span,
    }
}

/// Unreferenced tables, in seed order, in rows along the layer axis.
///
/// A row holds at least [`GRID_MIN_ROW`] (so a few unrelated tables still sit
/// in one line, as before) and otherwise about √n, which keeps a schema of
/// hundreds of standalone tables roughly square instead of a single row
/// thousands of pixels long.
fn layout_grid(
    members: &[usize],
    boxes: &[LayoutBox],
    axes: &Axes,
    local: &mut [(f32, f32)],
) -> Block {
    let n = members.len();
    let per_row = ((n as f32).sqrt().ceil() as usize)
        .max(n.min(GRID_MIN_ROW))
        .max(1);
    let mut cross = 0.0_f32;
    let mut along_span = 0.0_f32;
    for (r, row) in members.chunks(per_row).enumerate() {
        if r > 0 {
            cross += axes.between_gap;
        }
        let mut along = 0.0_f32;
        let mut thickness = 0.0_f32;
        for (k, &i) in row.iter().enumerate() {
            if k > 0 {
                along += axes.along_gap;
            }
            local[i] = (along, cross);
            along += axes.along(&boxes[i]);
            thickness = thickness.max(axes.across(&boxes[i]));
        }
        along_span = along_span.max(along);
        cross += thickness;
    }
    Block {
        members: members.to_vec(),
        routed: Vec::new(),
        along_span,
        cross_span: cross,
    }
}

/// Longest-path layering over the reference graph: a table with no outgoing
/// references sits in layer 0, and every other one sits a layer past the
/// deepest table it references.
fn assign_layers(count: usize, edges: &[(usize, usize)]) -> (Vec<usize>, usize) {
    let mut refs: Vec<Vec<usize>> = vec![Vec::new(); count];
    for &(from, to) in edges {
        // A self-reference is drawn inside one box, and an index past the end
        // is a caller's dangling edge — neither is a layering constraint.
        if from != to && from < count && to < count {
            refs[from].push(to);
        }
    }

    let mut depth: Vec<Option<usize>> = vec![None; count];
    let mut on_stack = vec![false; count];
    for start in 0..count {
        depth_of(start, &refs, &mut depth, &mut on_stack);
    }

    let layers: Vec<usize> = depth.iter().map(|d| d.unwrap_or(0)).collect();
    let max_layer = layers.iter().copied().max().unwrap_or(0);
    (layers, max_layer)
}

/// Memoised depth of `node`, with cycles broken by **skipping** an edge back
/// to a table already on the traversal stack.
///
/// A cycle has no honest longest path, so something has to give. Skipping the
/// back-edge leaves the cycle's members on adjacent layers; the alternative —
/// scoring the back-edge as depth zero and adding one for it — pushes them a
/// layer further down for no reason a reader could see. Either way the result
/// depends on which member is visited first, which is why the seed order is
/// fixed by the caller.
fn depth_of(
    node: usize,
    refs: &[Vec<usize>],
    depth: &mut [Option<usize>],
    on_stack: &mut [bool],
) -> usize {
    if let Some(d) = depth[node] {
        return d;
    }
    if on_stack[node] {
        return 0;
    }
    on_stack[node] = true;
    let mut d = 0;
    for &referenced in &refs[node] {
        if on_stack[referenced] {
            continue;
        }
        d = d.max(depth_of(referenced, refs, depth, on_stack) + 1);
    }
    on_stack[node] = false;
    depth[node] = Some(d);
    d
}

#[cfg(test)]
mod tests {
    use super::*;

    fn boxes(n: usize) -> Vec<LayoutBox> {
        vec![
            LayoutBox {
                width: 100.0,
                height: 50.0,
            };
            n
        ]
    }

    fn opts(direction: LayoutDirection, align: LayerAlign, margin: f32) -> GraphLayoutOptions {
        GraphLayoutOptions {
            direction,
            x_gap: 64.0,
            y_gap: 24.0,
            margin,
            align,
        }
    }

    #[test]
    fn nothing_in_nothing_out() {
        let out = place(
            &[],
            &[],
            &[],
            None,
            opts(LayoutDirection::Vertical, LayerAlign::Start, 40.0),
        );
        assert!(out.placements.is_empty());
        assert_eq!((out.width, out.height), (0.0, 0.0));
    }

    #[test]
    fn a_start_aligned_graph_begins_at_the_margin_and_reports_it_on_both_sides() {
        let out = place(
            &boxes(1),
            &[],
            &[0],
            None,
            opts(LayoutDirection::Vertical, LayerAlign::Start, 40.0),
        );
        assert_eq!(out.placements[0], Placement { x: 40.0, y: 40.0 });
        assert_eq!((out.width, out.height), (180.0, 130.0)); // 2×40 + 100, 2×40 + 50
    }

    #[test]
    fn a_centre_aligned_layer_straddles_zero() {
        // Two boxes stacked in one layer, laid out left-to-right: the run
        // should be centred on y = 0 rather than starting there.
        let out = place(
            &boxes(2),
            &[],
            &[0, 1],
            None,
            opts(LayoutDirection::Horizontal, LayerAlign::Center, 0.0),
        );
        let top = out.placements[0].y;
        let bottom = out.placements[1].y + 50.0;
        assert!(
            top < 0.0 && bottom > 0.0,
            "run must straddle zero: {top}..{bottom}"
        );
        assert!((top + bottom).abs() < f32::EPSILON, "and be centred on it");
        // Same layer → same cross-axis coordinate.
        assert_eq!(out.placements[0].x, out.placements[1].x);
    }

    #[test]
    fn direction_swaps_which_axis_the_layers_advance_along() {
        let edges = [(1, 0)]; // 1 references 0, so 0 is the parent
        let v = place(
            &boxes(2),
            &edges,
            &[0, 1],
            None,
            opts(LayoutDirection::Vertical, LayerAlign::Start, 40.0),
        );
        assert!(v.placements[0].y < v.placements[1].y, "parent above");
        assert_eq!(v.placements[0].x, v.placements[1].x, "layers share x");

        let h = place(
            &boxes(2),
            &edges,
            &[0, 1],
            None,
            opts(LayoutDirection::Horizontal, LayerAlign::Start, 40.0),
        );
        assert!(h.placements[0].x < h.placements[1].x, "parent to the left");
        assert_eq!(h.placements[0].y, h.placements[1].y, "layers share y");
    }

    #[test]
    fn a_cycle_leaves_its_members_on_adjacent_layers() {
        // 0 → 1 → 0. There is no longest path through a cycle, so the
        // back-edge is skipped rather than scored: the two sit one layer
        // apart. Scoring it instead would push them to layers 1 and 2, adding
        // an empty layer 0 and a gap a reader could not explain.
        let out = place(
            &boxes(2),
            &[(0, 1), (1, 0)],
            &[0, 1],
            None,
            opts(LayoutDirection::Horizontal, LayerAlign::Start, 40.0),
        );
        let gap = out.placements[0].x - out.placements[1].x;
        assert_eq!(gap, 100.0 + 64.0, "exactly one layer apart");
        assert_eq!(
            out.placements[1].x, 40.0,
            "and the first layer still starts at the margin"
        );
    }

    #[test]
    fn a_self_reference_is_not_a_layering_constraint() {
        let out = place(
            &boxes(1),
            &[(0, 0)],
            &[0],
            None,
            opts(LayoutDirection::Vertical, LayerAlign::Start, 40.0),
        );
        assert_eq!(out.placements[0], Placement { x: 40.0, y: 40.0 });
    }

    #[test]
    fn an_edge_past_the_end_is_ignored_rather_than_panicking() {
        let out = place(
            &boxes(2),
            &[(0, 9), (7, 1)],
            &[0, 1],
            None,
            opts(LayoutDirection::Vertical, LayerAlign::Start, 40.0),
        );
        assert_eq!(out.placements.len(), 2);
    }

    #[test]
    fn layers_are_ordered_to_reduce_crossings() {
        // A shared root (4) keeps everything in one part, so this is the
        // ordering at work rather than component packing. In seed order the
        // edges 2 → 1 and 3 → 0 cross between layers 1 and 2.
        let out = place(
            &boxes(5),
            &[(0, 4), (1, 4), (2, 1), (3, 0)],
            &[0, 1, 2, 3, 4],
            None,
            opts(LayoutDirection::Vertical, LayerAlign::Start, 40.0),
        );
        let x = |i: usize| out.placements[i].x;
        assert_eq!(
            x(0) < x(1),
            x(3) < x(2),
            "the children must sit in the same order as their parents"
        );
    }

    // ─── Parts and the grid ─────────────────────────────────────────────────

    fn span_along(out: &GraphLayout, members: &[usize]) -> (f32, f32) {
        members.iter().fold((f32::MAX, f32::MIN), |(lo, hi), &i| {
            (
                lo.min(out.placements[i].x),
                hi.max(out.placements[i].x + 100.0),
            )
        })
    }

    #[test]
    fn unrelated_clusters_are_kept_apart_rather_than_interleaved() {
        // Two separate families: 0 ← {1, 2} and 3 ← {4, 5}. In one shared
        // layer their children would alternate by seed order; as parts they
        // each get their own stretch of the axis.
        let out = place(
            &boxes(6),
            &[(1, 0), (2, 0), (4, 3), (5, 3)],
            &[0, 3, 1, 4, 2, 5],
            None,
            opts(LayoutDirection::Vertical, LayerAlign::Start, 40.0),
        );
        let (a_lo, a_hi) = span_along(&out, &[0, 1, 2]);
        let (b_lo, b_hi) = span_along(&out, &[3, 4, 5]);
        assert!(
            a_hi < b_lo || b_hi < a_lo,
            "{a_lo}..{a_hi} vs {b_lo}..{b_hi}"
        );
    }

    #[test]
    fn the_largest_cluster_comes_first() {
        let out = place(
            &boxes(5),
            &[(1, 0), (3, 2), (4, 2)],
            &[0, 1, 2, 3, 4],
            None,
            opts(LayoutDirection::Vertical, LayerAlign::Start, 40.0),
        );
        assert!(
            out.placements[2].x < out.placements[0].x,
            "the three-table family should be drawn before the pair"
        );
    }

    #[test]
    fn a_few_standalone_tables_stay_in_one_row() {
        let out = place(
            &boxes(4),
            &[],
            &[0, 1, 2, 3],
            None,
            opts(LayoutDirection::Vertical, LayerAlign::Start, 40.0),
        );
        assert!(out.placements.iter().all(|p| p.y == 40.0));
    }

    #[test]
    fn many_standalone_tables_wrap_into_a_grid() {
        // 40 unreferenced tables used to be one row 6,600 px long.
        let n = 40;
        let out = place(
            &boxes(n),
            &[],
            &(0..n).collect::<Vec<_>>(),
            None,
            opts(LayoutDirection::Vertical, LayerAlign::Start, 40.0),
        );
        let per_row = out.placements.iter().filter(|p| p.y == 40.0).count();
        assert_eq!(per_row, 7, "⌈√40⌉ to a row");
        assert!(out.width < out.height * 3.0, "{}×{}", out.width, out.height);
    }

    #[test]
    fn standalone_tables_follow_the_clusters() {
        let out = place(
            &boxes(3),
            &[(1, 0)],
            &[2, 0, 1],
            None,
            opts(LayoutDirection::Vertical, LayerAlign::Start, 40.0),
        );
        assert!(out.placements[2].x > out.placements[0].x);
        assert_eq!(out.placements[2].y, 40.0, "and start at the top");
    }

    // ─── Long edges ─────────────────────────────────────────────────────────

    /// Root 0; two descending lines 0 ← 1 ← 2 ← 3 and 0 ← 4 ← 5; and the long
    /// edge 3 → 0, which crosses the two middle layers where 1, 2, 4 and 5
    /// sit.
    fn long_edge_graph() -> (Vec<(usize, usize)>, GraphLayout) {
        let edges = vec![(1, 0), (4, 0), (2, 1), (5, 4), (3, 2), (3, 0)];
        let out = place(
            &boxes(6),
            &edges,
            &(0..6).collect::<Vec<_>>(),
            None,
            opts(LayoutDirection::Vertical, LayerAlign::Start, 40.0),
        );
        (edges, out)
    }

    #[test]
    fn only_a_long_edge_is_routed() {
        let (_, out) = long_edge_graph();
        for (k, route) in out.routes.iter().enumerate().take(5) {
            assert!(route.is_empty(), "edge {k} joins adjacent layers");
        }
        assert_eq!(out.routes[5].len(), 4, "two bends per layer crossed");
    }

    #[test]
    fn a_route_runs_from_the_from_end_to_the_to_end() {
        let (_, out) = long_edge_graph();
        // 3 is the deepest table and 0 the root, so the route climbs.
        let ys: Vec<f32> = out.routes[5].iter().map(|p| p.y).collect();
        assert!(ys.windows(2).all(|w| w[0] >= w[1]), "{ys:?}");
        assert!(ys[0] < out.placements[3].y, "starts above its source");
        assert!(ys[3] > out.placements[0].y + 50.0, "ends below its target");
    }

    #[test]
    fn a_route_stays_clear_of_every_table() {
        let (_, out) = long_edge_graph();
        let route = &out.routes[5];
        for pair in route.chunks(2) {
            // Each pair is the run through one layer's band, at one x.
            let (x, y0, y1) = (
                pair[0].x,
                pair[1].y.min(pair[0].y),
                pair[1].y.max(pair[0].y),
            );
            for (i, p) in out.placements.iter().enumerate() {
                let hits = x > p.x && x < p.x + 100.0 && y1 > p.y && y0 < p.y + 50.0;
                assert!(!hits, "the long edge runs through table {i}");
            }
        }
    }

    #[test]
    fn a_child_is_centred_under_its_only_parent() {
        let wide = [
            LayoutBox {
                width: 300.0,
                height: 50.0,
            },
            LayoutBox {
                width: 100.0,
                height: 50.0,
            },
        ];
        let out = place(
            &wide,
            &[(1, 0)],
            &[0, 1],
            None,
            opts(LayoutDirection::Vertical, LayerAlign::Start, 40.0),
        );
        let centre = |i: usize| out.placements[i].x + wide[i].width / 2.0;
        assert!(
            (centre(0) - centre(1)).abs() < 0.01,
            "{} vs {}",
            centre(0),
            centre(1)
        );
    }

    // ─── Groups ─────────────────────────────────────────────────────────────

    #[test]
    fn a_group_is_laid_out_as_one_block() {
        // Areas: {0, 2} and {1, 3}. The reference 1 → 0 crosses areas, so with
        // grouping on it no longer pulls the two areas into one part.
        let groups = [Some(0), Some(1), Some(0), Some(1)];
        let out = place(
            &boxes(4),
            &[(1, 0), (2, 0), (3, 1)],
            &[0, 1, 2, 3],
            Some(&groups),
            opts(LayoutDirection::Vertical, LayerAlign::Start, 40.0),
        );
        let (a_lo, a_hi) = span_along(&out, &[0, 2]);
        let (b_lo, b_hi) = span_along(&out, &[1, 3]);
        assert!(
            a_hi < b_lo,
            "area 0 first, then area 1: {a_lo}..{a_hi} vs {b_lo}..{b_hi}"
        );
        assert!(out.routes.iter().all(Vec::is_empty));
    }

    #[test]
    fn grouping_leaves_ungrouped_tables_to_connectivity() {
        let groups = [Some(0), None, None];
        let out = place(
            &boxes(3),
            &[(2, 1)],
            &[0, 1, 2],
            Some(&groups),
            opts(LayoutDirection::Vertical, LayerAlign::Start, 40.0),
        );
        assert!(
            out.placements[1].y < out.placements[2].y,
            "1 is still 2's parent"
        );
        assert!(
            out.placements[0].x < out.placements[1].x,
            "the group comes first"
        );
    }
}
