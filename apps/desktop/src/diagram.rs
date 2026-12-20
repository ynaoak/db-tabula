//! The Studio ER diagram model: table nodes and FK edges built from a parsed
//! `Schema`, a layered left-to-right auto-layout, and the pan/zoom/fit
//! viewport state. The canvas program that renders and interacts with this
//! model lives in `diagram_canvas.rs`.

use std::collections::HashMap;

use core_wasm::ir::Schema;
use core_wasm::layout::graph::{self, GraphLayoutOptions, LayerAlign, LayoutBox};
use core_wasm::layout::LayoutDirection;
use iced::widget::canvas;
use iced::{Color, Point, Rectangle, Size, Vector};

use crate::textwidth::{display_cols, truncate_cols};

// ─── Geometry constants ─────────────────────────────────────────────────────

/// Height of a node's header band.
pub const HEADER_H: f32 = 26.0;
/// Height of one column row inside a node.
pub const ROW_H: f32 = 18.0;
/// Horizontal padding inside a node.
pub const PAD_X: f32 = 10.0;
/// Corner radius of a node.
pub const NODE_RADIUS: f32 = 6.0;
/// Node width bounds (the estimated text width is clamped into this range).
const NODE_W_MIN: f32 = 160.0;
const NODE_W_MAX: f32 = 280.0;
/// Maximum column rows drawn per node before collapsing into "+N more".
const MAX_ROWS: usize = 12;
/// Horizontal gap between layout layers.
const LAYER_GAP_X: f32 = 90.0;
/// Vertical gap between nodes stacked in the same layer.
const NODE_GAP_Y: f32 = 24.0;
/// Padding between an area's box and the tables inside it.
pub const AREA_PAD: f32 = 14.0;
/// Room above an area's tables for its name.
pub const AREA_LABEL_H: f32 = 18.0;
/// Margin kept around the graph when fitting it to the viewport.
const FIT_MARGIN: f32 = 40.0;
/// Zoom bounds.
pub const MIN_SCALE: f32 = 0.25;
pub const MAX_SCALE: f32 = 2.5;

/// Approximate advance width of one monospace glyph at row-text size,
/// used only to estimate node widths (no text measuring on layout).
const MONO_CHAR_W: f32 = 6.9;
/// Approximate advance width of one bold UI glyph at header-text size.
const HEADER_CHAR_W: f32 = 7.6;

// ─── Model ──────────────────────────────────────────────────────────────────

/// Key marker for a column row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Marker {
    /// Primary-key column (gold dot).
    Pk,
    /// Foreign-key column (info-blue dot).
    Fk,
    /// Plain column.
    Plain,
}

/// One rendered column line inside a node.
#[derive(Debug, Clone)]
pub struct RowLine {
    pub name: String,
    /// Short (possibly truncated) native type, drawn right-aligned and dim.
    pub ty: String,
    pub marker: Marker,
}

/// A table node in the diagram, positioned in world coordinates.
#[derive(Debug, Clone)]
pub struct Node {
    /// The table name, drawn in the header band.
    pub title: String,
    /// The displayed column rows (at most [`MAX_ROWS`]).
    pub rows: Vec<RowLine>,
    /// How many further columns were collapsed into a "+N more" line.
    pub more: usize,
    /// Top-left corner, world coordinates.
    pub pos: Point,
    pub size: Size,
    /// Index into [`Diagram::areas`] of the subject area this table belongs
    /// to, if any.
    pub area: Option<usize>,
}

impl Node {
    /// The node's bounding rectangle in world coordinates.
    pub fn rect(&self) -> Rectangle {
        Rectangle::new(self.pos, self.size)
    }

    /// The node's center in world coordinates.
    pub fn center(&self) -> Point {
        Point::new(
            self.pos.x + self.size.width / 2.0,
            self.pos.y + self.size.height / 2.0,
        )
    }
}

/// A foreign-key edge from a source column row to a target table's header.
#[derive(Debug, Clone)]
pub struct Edge {
    /// Index of the referencing node.
    pub from: usize,
    /// Row index of the FK column inside the source node, when it is among
    /// the displayed rows (edges from collapsed columns anchor mid-node).
    pub from_row: Option<usize>,
    /// Index of the referenced node.
    pub to: usize,
    /// Bends the auto-layout routed this edge through, in world coordinates,
    /// from the referencing node toward the referenced one. Empty unless the
    /// edge spans several layers; cleared once either endpoint is dragged,
    /// because the channel it was routed through no longer lines up.
    pub route: Vec<Point>,
}

/// Viewport / interaction events published by the diagram canvas, applied to
/// the model by [`Diagram::apply`].
#[derive(Debug, Clone)]
pub enum Event {
    /// Pan: a new viewport translation.
    Panned(Vector),
    /// Zoom around the cursor: a new scale plus the matching translation.
    Zoomed { scale: f32, translation: Vector },
    /// A node was dragged to a new world position.
    NodeMoved { index: usize, position: Point },
    /// A fit was requested and the canvas reported its current size.
    FitRequested(Size),
}

/// The ER diagram: nodes, edges, and the pan/zoom viewport.
/// A subject area: a named, coloured group of tables, drawn as a tinted box
/// around its members.
#[derive(Debug, Clone)]
pub struct Area {
    pub name: String,
    pub color: Color,
}

pub struct Diagram {
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
    /// The schema's subject areas, in declaration order.
    pub areas: Vec<Area>,
    /// Viewport translation (screen = world × scale + translation).
    pub translation: Vector,
    /// Viewport scale, clamped to [`MIN_SCALE`]..=[`MAX_SCALE`].
    pub scale: f32,
    /// Set when a fit should run as soon as the canvas can report its size
    /// (after a parse, or when the Fit button is pressed).
    needs_fit: bool,
    /// Cached node/edge geometry (the heavy layer). Cleared whenever the
    /// model or viewport changes.
    ///
    /// Why not cache world-space geometry once and re-transform it per frame?
    /// iced 0.14's `canvas::Cache` bakes a finished `Geometry`, and
    /// `canvas::Program::draw` can only hand that `Geometry` back to the
    /// widget, which draws it verbatim (`renderer.draw_geometry`) — there is
    /// no API to apply a translate/scale to an already-cached `Geometry`
    /// (`Frame::paste` only accepts drafts, and the renderer transform stack
    /// isn't reachable from a `Program`). So the viewport transform must be
    /// baked into the frame at build time, and any pan/zoom/drag necessarily
    /// rebuilds this layer — the documented fallback: the scene cache still
    /// avoids rebuilds on unrelated redraws (cursor movement, focus, etc.),
    /// and the backdrop below never rebuilds during interaction at all.
    pub scene: canvas::Cache,
    /// Cached viewport-independent backdrop (the background fill). Survives
    /// pan/zoom/drag; cleared only on theme switches (size changes
    /// invalidate any `canvas::Cache` automatically).
    pub backdrop: canvas::Cache,
}

impl Default for Diagram {
    fn default() -> Self {
        Self {
            nodes: Vec::new(),
            edges: Vec::new(),
            areas: Vec::new(),
            translation: Vector::new(0.0, 0.0),
            scale: 1.0,
            needs_fit: false,
            scene: canvas::Cache::new(),
            backdrop: canvas::Cache::new(),
        }
    }
}

impl Diagram {
    /// Build a diagram from a parsed schema: derive nodes and FK edges, run
    /// the layered auto-layout, and schedule an auto-fit for the next frame.
    #[cfg(test)]
    pub fn from_schema(schema: &Schema) -> Self {
        Self::from_schema_with(schema, false)
    }

    /// [`Self::from_schema`], optionally laying each subject area out as its
    /// own block (the shared engine's grouping — the same arrangement as the
    /// browser's "Areas" toggle).
    pub fn from_schema_with(schema: &Schema, group_by_area: bool) -> Self {
        let mut nodes: Vec<Node> = schema.tables.iter().map(node_from_table).collect();
        let areas = areas_from_schema(schema, &mut nodes);
        let mut edges = edges_from_schema(schema);
        let groups: Option<Vec<Option<usize>>> =
            (group_by_area && !areas.is_empty()).then(|| nodes.iter().map(|n| n.area).collect());
        layout(&mut nodes, &mut edges, groups.as_deref());
        Self {
            nodes,
            edges,
            areas,
            needs_fit: true,
            ..Self::default()
        }
    }

    /// The box drawn behind an area's members, in world coordinates: their
    /// bounding rectangle plus room for the label. `None` for an area with no
    /// member on the diagram. Computed on demand so it follows dragged nodes.
    pub fn area_rect(&self, area: usize) -> Option<Rectangle> {
        let mut members = self.nodes.iter().filter(|n| n.area == Some(area));
        let first = members.next()?.rect();
        let bounds = members.fold(first, |acc, n| acc.union(&n.rect()));
        Some(Rectangle::new(
            Point::new(bounds.x - AREA_PAD, bounds.y - AREA_PAD - AREA_LABEL_H),
            Size::new(
                bounds.width + 2.0 * AREA_PAD,
                bounds.height + 2.0 * AREA_PAD + AREA_LABEL_H,
            ),
        ))
    }

    /// Whether there is nothing to draw (no parse yet, or an empty schema).
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// Whether an auto-fit is pending (the canvas polls this every frame and
    /// answers with [`Event::FitRequested`] carrying its real size).
    pub fn wants_fit(&self) -> bool {
        self.needs_fit && !self.is_empty()
    }

    /// Schedule a fit-to-viewport for the next frame.
    pub fn request_fit(&mut self) {
        self.needs_fit = true;
    }

    /// Force the next draw to regenerate all geometry (theme switch, etc.).
    pub fn redraw(&mut self) {
        self.scene.clear();
        self.backdrop.clear();
    }

    /// Convert a canvas-local point to world coordinates.
    pub fn to_world(&self, local: Point) -> Point {
        Point::new(
            (local.x - self.translation.x) / self.scale,
            (local.y - self.translation.y) / self.scale,
        )
    }

    /// The topmost node containing `world`, if any (front-to-back: later
    /// nodes draw on top, so scan in reverse).
    pub fn hit_test(&self, world: Point) -> Option<usize> {
        self.nodes
            .iter()
            .enumerate()
            .rev()
            .find(|(_, n)| n.rect().contains(world))
            .map(|(i, _)| i)
    }

    /// Apply a canvas event to the model and invalidate the cached geometry.
    pub fn apply(&mut self, event: Event) {
        match event {
            Event::Panned(translation) => self.translation = translation,
            Event::Zoomed { scale, translation } => {
                self.scale = scale.clamp(MIN_SCALE, MAX_SCALE);
                self.translation = translation;
            }
            Event::NodeMoved { index, position } => {
                if let Some(node) = self.nodes.get_mut(index) {
                    node.pos = position;
                }
                for edge in &mut self.edges {
                    if edge.from == index || edge.to == index {
                        edge.route.clear();
                    }
                }
            }
            Event::FitRequested(size) => self.fit(size),
        }
        // Every event above changes the model or the viewport, both baked
        // into the scene layer; the backdrop is viewport-independent and
        // deliberately survives (see the field docs on `scene`).
        self.scene.clear();
    }

    /// Recompute translation and scale so the whole graph fits `viewport`
    /// with a margin. Zooms out as far as needed but never past 100%.
    fn fit(&mut self, viewport: Size) {
        self.needs_fit = false;
        let Some(bounds) = self.world_bounds() else {
            return;
        };
        let fit_w = (viewport.width - 2.0 * FIT_MARGIN).max(1.0);
        let fit_h = (viewport.height - 2.0 * FIT_MARGIN).max(1.0);
        let scale = (fit_w / bounds.width.max(1.0))
            .min(fit_h / bounds.height.max(1.0))
            .clamp(MIN_SCALE, 1.0);
        let center = bounds.center();
        self.scale = scale;
        self.translation = Vector::new(
            viewport.width / 2.0 - center.x * scale,
            viewport.height / 2.0 - center.y * scale,
        );
    }

    /// The bounding rectangle of every node — and every area box, whose
    /// padding and label reach past its tables — in world coordinates.
    fn world_bounds(&self) -> Option<Rectangle> {
        let first = self.nodes.first()?.rect();
        let nodes = self
            .nodes
            .iter()
            .skip(1)
            .fold(first, |acc, n| acc.union(&n.rect()));
        Some(
            (0..self.areas.len())
                .filter_map(|a| self.area_rect(a))
                .fold(nodes, |acc, r| acc.union(&r)),
        )
    }
}

// ─── Building nodes and edges ───────────────────────────────────────────────

/// Truncate `s` to `max` monospace display columns (CJK/fullwidth glyphs
/// count as two), appending an ellipsis when cut.
fn shorten(s: &str, max: usize) -> String {
    truncate_cols(s, max)
}

/// Build one node from a table: header + up to [`MAX_ROWS`] column rows,
/// sized from an estimated max text width clamped to 160..=280.
fn node_from_table(table: &core_wasm::ir::Table) -> Node {
    let pk_cols: Vec<&String> = table
        .primary_key
        .as_ref()
        .map(|pk| pk.columns.iter().collect())
        .unwrap_or_default();
    let fk_cols: Vec<&String> = table
        .foreign_keys
        .iter()
        .flat_map(|fk| fk.columns.iter())
        .collect();

    let shown = table.columns.len().min(MAX_ROWS);
    let rows: Vec<RowLine> = table.columns[..shown]
        .iter()
        .map(|col| {
            let marker = if pk_cols.contains(&&col.name) {
                Marker::Pk
            } else if fk_cols.contains(&&col.name) {
                Marker::Fk
            } else {
                Marker::Plain
            };
            RowLine {
                name: shorten(&col.name, 22),
                ty: shorten(&col.native_type, 14),
                marker,
            }
        })
        .collect();
    let more = table.columns.len() - shown;

    // Width estimate: the widest of the header text and each row's
    // "marker + name … type" line, clamped into the allowed range. Widths
    // count display columns (CJK/fullwidth = 2) so wide glyphs don't overflow.
    let header_w = 2.0 * PAD_X + display_cols(&table.name) as f32 * HEADER_CHAR_W;
    let row_w = rows
        .iter()
        .map(|r| {
            2.0 * PAD_X
                + 12.0 // marker dot + gap
                + (display_cols(&r.name) + display_cols(&r.ty)) as f32 * MONO_CHAR_W
                + 16.0 // gap between name and type
        })
        .fold(0.0_f32, f32::max);
    let width = header_w.max(row_w).clamp(NODE_W_MIN, NODE_W_MAX);

    let extra = if more > 0 { 1.0 } else { 0.0 };
    let height = HEADER_H + (rows.len() as f32 + extra) * ROW_H + 6.0;

    Node {
        title: table.name.clone(),
        rows,
        more,
        pos: Point::ORIGIN,
        size: Size::new(width, height),
        area: None,
    }
}

/// The schema's subject areas, coloured as the browser colours them, with
/// each node pointed at the first area that lists its table.
fn areas_from_schema(schema: &Schema, nodes: &mut [Node]) -> Vec<Area> {
    let areas: Vec<Area> = schema
        .subject_areas
        .iter()
        .enumerate()
        .map(|(i, a)| Area {
            name: a.name.clone(),
            color: hex_color(&core_wasm::layout::area_color(i, a))
                .unwrap_or(Color::from_rgb(0.4, 0.4, 0.4)),
        })
        .collect();
    for node in nodes.iter_mut() {
        node.area = schema
            .subject_areas
            .iter()
            .position(|a| a.tables.iter().any(|t| t.eq_ignore_ascii_case(&node.title)));
    }
    areas
}

/// `#rrggbb` → a colour.
fn hex_color(hex: &str) -> Option<Color> {
    let h = hex.strip_prefix('#')?;
    if h.len() != 6 {
        return None;
    }
    let byte = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).ok();
    Some(Color::from_rgb8(byte(0)?, byte(2)?, byte(4)?))
}

/// Collect FK edges from every table's `foreign_keys`, plus any cross-table
/// `schema.references` not already covered. Self-references are skipped
/// (a straight self-loop would degenerate to a point).
fn edges_from_schema(schema: &Schema) -> Vec<Edge> {
    let index: HashMap<String, usize> = schema
        .tables
        .iter()
        .enumerate()
        .map(|(i, t)| (t.name.to_lowercase(), i))
        .collect();
    let row_index = |table: usize, column: &str| -> Option<usize> {
        schema.tables[table]
            .columns
            .iter()
            .position(|c| c.name == column)
            .filter(|&i| i < MAX_ROWS)
    };

    let mut edges = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut push = |from: usize, to: usize, first_col: Option<&String>| {
        if from == to {
            return;
        }
        let key = (from, to, first_col.cloned().unwrap_or_default());
        if !seen.insert(key) {
            return;
        }
        edges.push(Edge {
            from,
            from_row: first_col.and_then(|c| row_index(from, c)),
            to,
            route: Vec::new(),
        });
    };

    for (i, table) in schema.tables.iter().enumerate() {
        for fk in &table.foreign_keys {
            if let Some(&to) = index.get(&fk.ref_table.to_lowercase()) {
                push(i, to, fk.columns.first());
            }
        }
    }
    for reference in &schema.references {
        let (Some(&from), Some(&to)) = (
            index.get(&reference.from_table.to_lowercase()),
            index.get(&reference.to_table.to_lowercase()),
        ) else {
            continue;
        };
        push(from, to, reference.from_columns.first());
    }
    edges
}

// ─── Layered layout ─────────────────────────────────────────────────────────

/// Position the nodes with the shared layout engine.
///
/// The arrangement — clusters, layers, order within a layer, coordinates, and
/// the routes of long edges — is `core_wasm::layout::graph`, the same code the
/// browser's diagram runs through. This function only supplies what is
/// specific to the desktop canvas: the measured box sizes, the left-to-right
/// orientation, this canvas's gaps, and a drawing centred on the origin (the
/// viewport fits around the graph, so it never needs a margin or non-negative
/// coordinates). Declaration order is the tie-break, so a handful of
/// unrelated tables still stack in the order they were written.
fn layout(nodes: &mut [Node], edges: &mut [Edge], groups: Option<&[Option<usize>]>) {
    if nodes.is_empty() {
        return;
    }
    let boxes: Vec<LayoutBox> = nodes
        .iter()
        .map(|n| LayoutBox {
            width: n.size.width,
            height: n.size.height,
        })
        .collect();
    let pairs: Vec<(usize, usize)> = edges.iter().map(|e| (e.from, e.to)).collect();
    let seed: Vec<usize> = (0..nodes.len()).collect();

    let placed = graph::place(
        &boxes,
        &pairs,
        &seed,
        groups,
        GraphLayoutOptions {
            direction: LayoutDirection::Horizontal,
            x_gap: LAYER_GAP_X,
            y_gap: NODE_GAP_Y,
            margin: 0.0,
            align: LayerAlign::Center,
        },
    );
    for (node, p) in nodes.iter_mut().zip(&placed.placements) {
        node.pos = Point::new(p.x, p.y);
    }
    for (edge, route) in edges.iter_mut().zip(&placed.routes) {
        edge.route = route.iter().map(|p| Point::new(p.x, p.y)).collect();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core_wasm::parsers::sql_pg;

    fn diagram(sql: &str) -> Diagram {
        Diagram::from_schema(&sql_pg::parse(sql).expect("parse"))
    }

    fn node<'a>(d: &'a Diagram, title: &str) -> &'a Node {
        d.nodes.iter().find(|n| n.title == title).expect(title)
    }

    #[test]
    fn a_referenced_table_sits_left_of_the_table_referencing_it() {
        let d = diagram(
            "CREATE TABLE users (id INT PRIMARY KEY);
             CREATE TABLE posts (id INT PRIMARY KEY, author_id INT NOT NULL,
                 CONSTRAINT fk FOREIGN KEY (author_id) REFERENCES users(id));",
        );
        assert!(node(&d, "users").pos.x < node(&d, "posts").pos.x);
        assert_eq!(d.edges.len(), 1);
    }

    #[test]
    fn a_layer_is_centred_on_the_origin() {
        // Three unreferenced tables share layer 0 and stack vertically; the
        // stack straddles y = 0 rather than starting there, which is what lets
        // the viewport fit around the graph without a margin.
        let d = diagram(
            "CREATE TABLE a (id INT PRIMARY KEY);
             CREATE TABLE b (id INT PRIMARY KEY);
             CREATE TABLE c (id INT PRIMARY KEY);",
        );
        let top = d.nodes.iter().map(|n| n.pos.y).fold(f32::MAX, f32::min);
        let bottom = d
            .nodes
            .iter()
            .map(|n| n.pos.y + n.size.height)
            .fold(f32::MIN, f32::max);
        assert!(
            top < 0.0 && bottom > 0.0,
            "{top}..{bottom} must straddle zero"
        );
        assert!((top + bottom).abs() < 0.01, "and be centred on it");
    }

    #[test]
    fn tables_without_references_keep_declaration_order() {
        // Nothing can cross, so the seed order — the order the tables were
        // declared in, not their names — must survive.
        let d = diagram(
            "CREATE TABLE gamma (id INT PRIMARY KEY);
             CREATE TABLE alpha (id INT PRIMARY KEY);
             CREATE TABLE beta  (id INT PRIMARY KEY);",
        );
        let mut by_y: Vec<(&str, f32)> = d
            .nodes
            .iter()
            .map(|n| (n.title.as_str(), n.pos.y))
            .collect();
        by_y.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap());
        assert_eq!(
            by_y.iter().map(|(t, _)| *t).collect::<Vec<_>>(),
            vec!["gamma", "alpha", "beta"]
        );
    }

    #[test]
    fn the_desktop_diagram_now_gets_crossing_reduction_too() {
        // `one` references `beta` and `two` references `alpha`, under a shared
        // `root`. In declaration order the two edges cross; the shared engine
        // reorders against the parents. The desktop's own copy of the layout
        // never did.
        let d = diagram(
            "CREATE TABLE root  (id INT PRIMARY KEY);
             CREATE TABLE alpha (id INT PRIMARY KEY, r INT NOT NULL,
                 CONSTRAINT fa FOREIGN KEY (r) REFERENCES root(id));
             CREATE TABLE beta  (id INT PRIMARY KEY, r INT NOT NULL,
                 CONSTRAINT fb FOREIGN KEY (r) REFERENCES root(id));
             CREATE TABLE one (id INT PRIMARY KEY, b INT NOT NULL,
                 CONSTRAINT fk1 FOREIGN KEY (b) REFERENCES beta(id));
             CREATE TABLE two (id INT PRIMARY KEY, a INT NOT NULL,
                 CONSTRAINT fk2 FOREIGN KEY (a) REFERENCES alpha(id));",
        );
        let y = |t: &str| node(&d, t).pos.y;
        assert_eq!(
            y("alpha") < y("beta"),
            y("two") < y("one"),
            "children must follow their parents"
        );
    }

    #[test]
    fn a_long_edge_is_routed_until_an_end_is_dragged() {
        // leaf → root skips mid's layer, so it is routed around it.
        let mut d = diagram(
            "CREATE TABLE root (id INT PRIMARY KEY);
             CREATE TABLE mid  (id INT PRIMARY KEY, r INT NOT NULL,
                 CONSTRAINT fm FOREIGN KEY (r) REFERENCES root(id));
             CREATE TABLE leaf (id INT PRIMARY KEY, m INT NOT NULL, r INT NOT NULL,
                 CONSTRAINT fl1 FOREIGN KEY (m) REFERENCES mid(id),
                 CONSTRAINT fl2 FOREIGN KEY (r) REFERENCES root(id));",
        );
        let index = |t: &str| d.nodes.iter().position(|n| n.title == t).unwrap();
        let (leaf, root) = (index("leaf"), index("root"));
        let long = d
            .edges
            .iter()
            .position(|e| e.from == leaf && e.to == root)
            .unwrap();
        assert_eq!(d.edges[long].route.len(), 2, "one layer crossed, two bends");
        let others_routed = d.edges.iter().filter(|e| !e.route.is_empty()).count();
        assert_eq!(others_routed, 1, "only the long edge is routed");

        let at = d.nodes[leaf].pos + Vector::new(0.0, 300.0);
        d.apply(Event::NodeMoved {
            index: leaf,
            position: at,
        });
        assert!(
            d.edges[long].route.is_empty(),
            "a route computed for the old position must not survive the drag"
        );
    }

    /// Two areas over four tables, with a reference crossing between them.
    const AREAS: &str = r#"
        Table a1 { id int [pk] }
        Table a2 { id int [pk]
                   a1_id int [ref: > a1.id] }
        Table b1 { id int [pk]
                   a1_id int [ref: > a1.id] }
        Table b2 { id int [pk]
                   b1_id int [ref: > b1.id] }
        TableGroup A { a1
                       a2 }
        TableGroup B { b1
                       b2 }
    "#;

    fn diagram_from_dbml(src: &str, group: bool) -> Diagram {
        let schema = core_wasm::parsers::dispatch(src, "dbml").expect("parse dbml");
        Diagram::from_schema_with(&schema, group)
    }

    #[test]
    fn areas_carry_their_colour_and_membership() {
        let d = diagram_from_dbml(AREAS, false);
        assert_eq!(d.areas.len(), 2);
        assert_eq!(d.areas[0].name, "A");
        // The browser's palette, so an area is the same colour everywhere.
        assert_eq!(d.areas[0].color, Color::from_rgb8(0x1d, 0x4e, 0xd8));
        assert_eq!(node(&d, "a2").area, Some(0));
        assert_eq!(node(&d, "b1").area, Some(1));
    }

    #[test]
    fn an_area_box_encloses_its_tables_and_follows_a_drag() {
        let mut d = diagram_from_dbml(AREAS, false);
        let rect = d.area_rect(0).expect("area A has members");
        for t in ["a1", "a2"] {
            let r = node(&d, t).rect();
            assert!(rect.x < r.x && rect.y < r.y, "{t}");
            assert!(rect.x + rect.width > r.x + r.width, "{t}");
            assert!(rect.y + rect.height > r.y + r.height, "{t}");
        }
        let index = d.nodes.iter().position(|n| n.title == "a2").unwrap();
        let far = Point::new(5_000.0, 5_000.0);
        d.apply(Event::NodeMoved {
            index,
            position: far,
        });
        let moved = d.area_rect(0).unwrap();
        assert!(
            moved.x + moved.width > 5_000.0,
            "the box grows to follow its table"
        );
    }

    #[test]
    fn grouping_keeps_each_area_in_its_own_block() {
        // Left to right, so areas stack top to bottom along the layer axis.
        let apart = |d: &Diagram| {
            let span = |area: usize| {
                d.nodes
                    .iter()
                    .filter(|n| n.area == Some(area))
                    .fold((f32::MAX, f32::MIN), |(lo, hi), n| {
                        (lo.min(n.pos.y), hi.max(n.pos.y + n.size.height))
                    })
            };
            let ((a_lo, a_hi), (b_lo, b_hi)) = (span(0), span(1));
            a_hi < b_lo || b_hi < a_lo
        };
        // The cross-area reference makes one cluster, so without grouping the
        // areas interleave — which is what the toggle is for.
        assert!(!apart(&diagram_from_dbml(AREAS, false)), "precondition");
        assert!(apart(&diagram_from_dbml(AREAS, true)));
    }

    #[test]
    fn a_schema_without_areas_has_none_to_draw() {
        let d = diagram(SHOP_FOR_AREAS);
        assert!(d.areas.is_empty());
        assert!(d.nodes.iter().all(|n| n.area.is_none()));
        assert!(d.area_rect(0).is_none());
    }

    const SHOP_FOR_AREAS: &str = "CREATE TABLE t (id INT PRIMARY KEY);";

    #[test]
    fn an_empty_schema_lays_out_without_panicking() {
        let d = Diagram::from_schema(&Schema::default());
        assert!(d.is_empty() && !d.wants_fit());
    }
}
