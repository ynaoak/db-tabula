//! Deterministic ER-diagram layout engine.
//!
//! Turns the Schema IR into positioned table nodes and foreign-key edges that
//! the WebGL renderer draws. The algorithm is a simple **layered** layout:
//! tables are assigned to layers by their longest foreign-key dependency chain,
//! then packed left-to-right within each layer and stacked top-to-bottom. It is
//! pure and deterministic, so it can be unit-tested without a renderer.

use serde::{Deserialize, Serialize};

use crate::ir::{Schema, Table};

mod coords;
pub mod graph;
mod ordering;

// Visual metrics (logical px). The renderer may scale these.
const CHAR_W: f32 = 7.5;
const HEADER_H: f32 = 30.0;
const ROW_H: f32 = 20.0;
const PAD_W: f32 = 28.0;
const PAD_H: f32 = 12.0;
const MIN_W: f32 = 160.0;
const MAX_W: f32 = 360.0;
const COL_GAP: f32 = 64.0;
const ROW_GAP: f32 = 80.0;
const MARGIN: f32 = 40.0;

/// Fallback colours for subject areas that don't specify one (cycled by index).
const AREA_PALETTE: [&str; 8] = [
    "#1d4ed8", "#059669", "#b45309", "#7c3aed", "#be123c", "#0891b2", "#4d7c0f", "#a21caf",
];

/// The colour a subject area is drawn in: its own, or the palette entry for
/// its position. Shared by every renderer so an area is the same colour in the
/// browser and on the desktop.
pub fn area_color(index: usize, area: &crate::ir::SubjectArea) -> String {
    area.color
        .clone()
        .unwrap_or_else(|| AREA_PALETTE[index % AREA_PALETTE.len()].to_string())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutNode {
    pub table: String,
    pub schema: Option<String>,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    /// Column display lines (`name: type`), in order — drawn as rows.
    pub columns: Vec<String>,
    /// Names of columns that are part of the primary key.
    pub primary_key: Vec<String>,
    /// Names of columns that participate in a foreign key.
    pub foreign_key_columns: Vec<String>,
    /// Subject area this table belongs to, if any (for colour-coding).
    pub area: Option<String>,
    /// Resolved display colour for the subject area (`#rrggbb`), if any.
    pub area_color: Option<String>,
    /// The table's own comment, when the schema carries one.
    #[serde(default)]
    pub comment: Option<String>,
    /// Per-column comments, aligned with `columns`; empty string for none.
    ///
    /// Parallel to `columns` rather than folded into the display line so the
    /// renderer can style a comment differently from the column it belongs to,
    /// and drop it entirely when comments are hidden.
    #[serde(default)]
    pub column_comments: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutEdge {
    pub from: String,
    pub to: String,
    pub from_columns: Vec<String>,
    pub to_columns: Vec<String>,
    /// `false` for a soft (non-constraint) reference — drawn dashed.
    pub enforced: bool,
    /// Whether the child (FK-holding) end is a "many" side.
    ///
    /// A foreign key is many-to-one unless its own columns are unique, in
    /// which case each parent row can be referenced at most once and the
    /// relationship is one-to-one. Derived here rather than in the renderer
    /// because it is a fact about the schema, not about drawing — the desktop
    /// diagram needs the same answer.
    pub from_many: bool,
    /// Whether a child row may reference no parent at all: true when any FK
    /// column is nullable. This is what distinguishes `0..1` from `1..1` at
    /// the parent end in crow's-foot notation.
    pub optional: bool,
    /// Bends the layout routed this edge through, from `from` to `to`.
    ///
    /// Present only for an edge that spans more than one layer: those are
    /// the edges that would otherwise be drawn straight through the tables in
    /// between, and these points keep them in the channel the layout cleared
    /// for them. They describe the layout as computed — a renderer should
    /// drop them once either endpoint is moved by hand, and a bend the user
    /// placed always wins over them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub waypoints: Vec<Waypoint>,
}

/// A point an edge is routed through, in world coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Waypoint {
    pub x: f32,
    pub y: f32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutResult {
    pub nodes: Vec<LayoutNode>,
    pub edges: Vec<LayoutEdge>,
    pub width: f32,
    pub height: f32,
}

/// Orientation of the layered layout.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LayoutDirection {
    /// Layers stack top-to-bottom; referenced (parent) tables sit above. Default.
    #[default]
    Vertical,
    /// Layers run left-to-right; referenced (parent) tables sit to the left.
    Horizontal,
}

impl LayoutDirection {
    /// Parse a direction label (`"horizontal"`/`"lr"` → Horizontal, else Vertical).
    pub fn from_label(s: &str) -> LayoutDirection {
        match s {
            "horizontal" | "lr" | "leftRight" => LayoutDirection::Horizontal,
            _ => LayoutDirection::Vertical,
        }
    }
}

/// Compute an ER-diagram layout for a schema (vertical orientation).
pub fn layout(schema: &Schema) -> LayoutResult {
    layout_with(schema, LayoutDirection::Vertical)
}

/// Knobs that change the shape of the result, not just its contents.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct LayoutOptions {
    pub direction: LayoutDirection,
    /// Reserve room for comment lines inside each node.
    ///
    /// This has to be a layout input rather than something the renderer does
    /// on its own: comments make nodes taller, and the packing that keeps
    /// nodes from overlapping is computed here.
    pub show_comments: bool,
    /// Lay each subject area out as its own block instead of grouping tables
    /// by what they reference.
    ///
    /// Off by default: the reference structure is the one every schema has.
    /// When areas exist they are usually the boundaries a reader actually
    /// thinks in, and keeping each area together turns its outline from a
    /// box stretched across the whole diagram into a tidy block. References
    /// between areas are still drawn; they just stop pulling areas apart.
    pub group_by_area: bool,
}

/// Compute an ER-diagram layout for a schema with an explicit orientation.
pub fn layout_with(schema: &Schema, direction: LayoutDirection) -> LayoutResult {
    layout_opts(
        schema,
        LayoutOptions {
            direction,
            ..LayoutOptions::default()
        },
    )
}

/// Compute a layout with the full option set.
pub fn layout_opts(schema: &Schema, options: LayoutOptions) -> LayoutResult {
    let direction = options.direction;
    if schema.tables.is_empty() {
        return LayoutResult::default();
    }

    // ── 0. Resolve each table's subject area + colour ────────────────────────
    // Map table name → (area name, colour). Areas without an explicit colour
    // get one from a fixed palette by area index so the diagram is colourful
    // and stable regardless of where the grouping came from.
    let mut area_of: std::collections::HashMap<&str, (&str, String)> =
        std::collections::HashMap::new();
    for (i, area) in schema.subject_areas.iter().enumerate() {
        let color = area_color(i, area);
        for table in &area.tables {
            area_of.insert(table.as_str(), (area.name.as_str(), color.clone()));
        }
    }

    // ── 1. Node boxes (size from columns) ────────────────────────────────────
    let mut nodes: Vec<LayoutNode> = schema
        .tables
        .iter()
        .map(|t| {
            let pk: Vec<String> = t
                .primary_key
                .as_ref()
                .map(|p| p.columns.clone())
                .unwrap_or_default();
            let fk_cols: Vec<String> = t
                .foreign_keys
                .iter()
                .flat_map(|fk| fk.columns.clone())
                .collect();
            let columns: Vec<String> = t
                .columns
                .iter()
                .map(|c| format!("{}: {}", c.name, type_label(&c.canonical_type)))
                .collect();

            let column_comments: Vec<String> = t
                .columns
                .iter()
                .map(|c| c.comment.clone().unwrap_or_default())
                .collect();

            // Comments widen and lengthen a node, so they are measured only
            // when they will actually be drawn — otherwise turning them off
            // would leave every table sized for text nobody can see.
            let comment_lines: Vec<&str> = if options.show_comments {
                t.comment
                    .iter()
                    .map(String::as_str)
                    .chain(
                        column_comments
                            .iter()
                            .map(String::as_str)
                            .filter(|c| !c.is_empty()),
                    )
                    .collect()
            } else {
                Vec::new()
            };

            let longest = columns
                .iter()
                .map(|c| c.chars().count())
                .chain(comment_lines.iter().map(|c| c.chars().count()))
                .chain(std::iter::once(t.name.chars().count()))
                .max()
                .unwrap_or(0) as f32;
            let width = (longest * CHAR_W + PAD_W).clamp(MIN_W, MAX_W);
            let height = HEADER_H + (columns.len() + comment_lines.len()) as f32 * ROW_H + PAD_H;

            let (area, area_color) = match area_of.get(t.name.as_str()) {
                Some((name, color)) => (Some(name.to_string()), Some(color.clone())),
                None => (None, None),
            };

            LayoutNode {
                table: t.name.clone(),
                schema: t.schema.clone(),
                x: 0.0,
                y: 0.0,
                width,
                height,
                columns,
                primary_key: pk,
                foreign_key_columns: fk_cols,
                area,
                area_color,
                comment: t.comment.clone(),
                column_comments,
            }
        })
        .collect();

    // ── 2. Graph placement (layers, crossing reduction, coordinates) ────────
    // Everything from here to the coordinates is the renderer-agnostic half,
    // shared with the desktop canvas — see `graph`. This module's job is the
    // node boxes above and the edges below; their arrangement is not specific
    // to how a table is drawn.
    let names: Vec<&str> = schema.tables.iter().map(|t| t.name.as_str()).collect();
    // First occurrence wins, so two same-named tables from different schemas
    // resolve the same way everywhere in this function.
    let mut index_of: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
    for (i, n) in names.iter().enumerate() {
        index_of.entry(*n).or_insert(i);
    }
    // Every foreign key with a target in this schema, in one list that both
    // the placement below and the edge list after it read from — so the k-th
    // route the engine returns is unambiguously the k-th edge emitted.
    let mut fks: Vec<(usize, usize, &crate::ir::ForeignKey)> = Vec::new();
    for (i, t) in schema.tables.iter().enumerate() {
        for fk in &t.foreign_keys {
            if let Some(&j) = index_of.get(fk.ref_table.as_str()) {
                fks.push((i, j, fk));
            }
        }
    }
    let fk_pairs: Vec<(usize, usize)> = fks.iter().map(|&(i, j, _)| (i, j)).collect();
    // Alphabetical order is the seed and the tie-break, not the answer: it
    // ignores the edges, so two children of one parent can land at opposite
    // ends of a layer with everything between them crossed.
    let mut seed: Vec<usize> = (0..schema.tables.len()).collect();
    seed.sort_by(|&a, &b| names[a].cmp(names[b]).then(a.cmp(&b)));

    let groups: Option<Vec<Option<usize>>> = options.group_by_area.then(|| {
        let mut area_index: std::collections::HashMap<&str, usize> =
            std::collections::HashMap::new();
        for (k, area) in schema.subject_areas.iter().enumerate() {
            for table in &area.tables {
                // A table listed in two areas belongs to the first.
                area_index.entry(table.as_str()).or_insert(k);
            }
        }
        names.iter().map(|n| area_index.get(n).copied()).collect()
    });

    let placed = graph::place(
        &nodes
            .iter()
            .map(|n| graph::LayoutBox {
                width: n.width,
                height: n.height,
            })
            .collect::<Vec<_>>(),
        &fk_pairs,
        &seed,
        groups.as_deref(),
        graph::GraphLayoutOptions {
            direction,
            x_gap: COL_GAP,
            y_gap: ROW_GAP,
            margin: MARGIN,
            align: graph::LayerAlign::Start,
        },
    );
    for (node, p) in nodes.iter_mut().zip(&placed.placements) {
        node.x = p.x;
        node.y = p.y;
    }
    let (total_w, total_h) = (placed.width, placed.height);

    // ── 4. Edges from foreign keys (skip dangling references) ────────────────
    let mut edges: Vec<LayoutEdge> = Vec::with_capacity(fks.len());
    for (k, &(i, _, fk)) in fks.iter().enumerate() {
        let t = &schema.tables[i];
        let hint = find_hint(schema, &t.name, &fk.columns);
        edges.push(LayoutEdge {
            from: t.name.clone(),
            to: fk.ref_table.clone(),
            from_columns: fk.columns.clone(),
            to_columns: fk.ref_columns.clone(),
            enforced: fk.enforced,
            // A written-down cardinality wins: the author knows the business
            // rule the DDL could not express.
            from_many: hint
                .map(|h| h.many)
                .unwrap_or_else(|| !columns_are_unique(t, &fk.columns)),
            optional: hint
                .map(|h| h.optional)
                .unwrap_or_else(|| columns_are_nullable(t, &fk.columns)),
            waypoints: placed.routes[k]
                .iter()
                .map(|p| Waypoint { x: p.x, y: p.y })
                .collect(),
        });
    }

    LayoutResult {
        nodes,
        edges,
        width: total_w.max(MARGIN * 2.0),
        height: total_h.max(MARGIN * 2.0),
    }
}

fn type_label(ct: &crate::ir::CanonicalType) -> String {
    crate::emitters::tabula::type_name(ct)
}

// ─── Tests ─────────────────────────────────────────────────────────────────

/// The hint for this foreign key, if the source carried one.
///
/// Matched on the *first* FK column: an annotation names one column, and for a
/// composite key that is enough to identify which relationship is meant.
fn find_hint<'a>(
    schema: &'a Schema,
    table: &str,
    columns: &[String],
) -> Option<&'a crate::ir::RelationHint> {
    let first = columns.first()?;
    schema
        .relation_hints
        .iter()
        .find(|h| h.table.eq_ignore_ascii_case(table) && h.column.eq_ignore_ascii_case(first))
}

/// Whether `columns` are guaranteed unique in `table` — as its whole primary
/// key, or as the exact column list of a unique index.
///
/// "Exact" matters: a unique index on `(a, b)` does not make `a` alone
/// unique, so a FK on `a` is still a many side.
fn columns_are_unique(table: &Table, columns: &[String]) -> bool {
    let same = |other: &[String]| {
        other.len() == columns.len()
            && other
                .iter()
                .zip(columns)
                .all(|(a, b)| a.eq_ignore_ascii_case(b))
    };
    if let Some(pk) = &table.primary_key {
        if same(&pk.columns) {
            return true;
        }
    }
    table
        .indexes
        .iter()
        .any(|ix| ix.unique && same(&ix.columns))
}

/// Whether any of `columns` is nullable — i.e. the child row may point at no
/// parent. A column the table does not declare is treated as nullable, since
/// nothing establishes otherwise.
fn columns_are_nullable(table: &Table, columns: &[String]) -> bool {
    columns.iter().any(|name| {
        table
            .columns
            .iter()
            .find(|c| c.name.eq_ignore_ascii_case(name))
            .is_none_or(|c| c.nullable)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parsers::sql_pg;

    /// Crow's-foot semantics have to come from the schema, not from the
    /// drawing code — these pin the derivation.
    #[test]
    fn a_plain_foreign_key_is_a_mandatory_many_side() {
        let sql = "
            CREATE TABLE users (id INT PRIMARY KEY);
            CREATE TABLE posts (id INT PRIMARY KEY, author_id INT NOT NULL
                REFERENCES users(id));
        ";
        let r = layout(&sql_pg::parse(sql).expect("parse"));
        let e = &r.edges[0];
        assert!(e.from_many, "many posts per user");
        assert!(!e.optional, "NOT NULL: every post has an author");
    }

    #[test]
    fn a_nullable_foreign_key_is_optional() {
        let sql = "
            CREATE TABLE users (id INT PRIMARY KEY);
            CREATE TABLE posts (id INT PRIMARY KEY, author_id INT
                REFERENCES users(id));
        ";
        let r = layout(&sql_pg::parse(sql).expect("parse"));
        assert!(r.edges[0].optional, "nullable: a post may have no author");
    }

    #[test]
    fn a_unique_foreign_key_is_a_one_side() {
        let sql = "
            CREATE TABLE users (id INT PRIMARY KEY);
            CREATE TABLE profiles (user_id INT NOT NULL UNIQUE
                REFERENCES users(id));
        ";
        let r = layout(&sql_pg::parse(sql).expect("parse"));
        assert!(!r.edges[0].from_many, "unique FK is one-to-one");
    }

    #[test]
    fn a_foreign_key_that_is_the_whole_primary_key_is_a_one_side() {
        let sql = "
            CREATE TABLE users (id INT PRIMARY KEY);
            CREATE TABLE profiles (user_id INT PRIMARY KEY
                REFERENCES users(id));
        ";
        let r = layout(&sql_pg::parse(sql).expect("parse"));
        assert!(!r.edges[0].from_many);
    }

    /// A unique index on (a, b) does not make `a` alone unique, so a FK on
    /// `a` is still a many side. Getting this wrong would silently redraw a
    /// one-to-many as a one-to-one.
    #[test]
    fn a_partial_prefix_of_a_unique_index_is_still_many() {
        let sql = "
            CREATE TABLE users (id INT PRIMARY KEY);
            CREATE TABLE memberships (user_id INT NOT NULL REFERENCES users(id),
                team_id INT NOT NULL, CONSTRAINT uq UNIQUE (user_id, team_id));
        ";
        let r = layout(&sql_pg::parse(sql).expect("parse"));
        let e = r
            .edges
            .iter()
            .find(|e| e.to == "users")
            .expect("fk to users");
        assert!(
            e.from_many,
            "one row per (user, team) still allows many per user"
        );
    }

    #[test]
    fn a_composite_foreign_key_is_optional_when_any_column_is_nullable() {
        let sql = "
            CREATE TABLE t (a INT NOT NULL, b INT NOT NULL, PRIMARY KEY (a, b));
            CREATE TABLE c (a INT NOT NULL, b INT,
                CONSTRAINT fk FOREIGN KEY (a, b) REFERENCES t(a, b));
        ";
        let r = layout(&sql_pg::parse(sql).expect("parse"));
        assert!(r.edges[0].optional);
    }

    /// The half no DDL can state: whether a parent must have a child. A
    /// NOT NULL FK derives to a mandatory *parent* end, but the child side is
    /// only ever `0..N` from the schema alone — an annotation is the only way
    /// to say `1..N`.
    #[test]
    fn a_written_cardinality_overrides_what_the_schema_implies() {
        let sql = "
            CREATE TABLE users (id INT PRIMARY KEY);
            -- @rel posts.author_id 1..1
            CREATE TABLE posts (id INT PRIMARY KEY, author_id INT REFERENCES users(id));
        ";
        let schema = sql_pg::parse(sql).expect("parse");
        assert_eq!(schema.relation_hints.len(), 1);
        let r = layout(&schema);
        let e = &r.edges[0];
        // Derived would be many (not unique) and optional (nullable); the
        // annotation says one and mandatory.
        assert!(!e.from_many);
        assert!(!e.optional);
    }

    #[test]
    fn an_unannotated_foreign_key_still_uses_the_derivation() {
        let sql = "
            CREATE TABLE users (id INT PRIMARY KEY);
            -- @rel other.col 1..1
            CREATE TABLE posts (id INT PRIMARY KEY, author_id INT NOT NULL
                REFERENCES users(id));
        ";
        let r = layout(&sql_pg::parse(sql).expect("parse"));
        assert!(r.edges[0].from_many, "the hint names a different column");
        assert!(!r.edges[0].optional);
    }

    #[test]
    fn a_hint_matches_a_composite_key_on_its_first_column() {
        let sql = "
            CREATE TABLE t (a INT NOT NULL, b INT NOT NULL, PRIMARY KEY (a, b));
            -- @rel c.a 0..1
            CREATE TABLE c (a INT NOT NULL, b INT NOT NULL,
                CONSTRAINT fk FOREIGN KEY (a, b) REFERENCES t(a, b));
        ";
        let r = layout(&sql_pg::parse(sql).expect("parse"));
        assert!(!r.edges[0].from_many);
        assert!(r.edges[0].optional);
    }

    #[test]
    fn comments_reach_the_node_even_when_hidden() {
        let sql = "CREATE TABLE users (id INT PRIMARY KEY);
                   COMMENT ON TABLE users IS 'people';
                   COMMENT ON COLUMN users.id IS 'the key';";
        let r = layout(&sql_pg::parse(sql).expect("parse"));
        let n = &r.nodes[0];
        assert_eq!(n.comment.as_deref(), Some("people"));
        assert_eq!(n.column_comments, vec!["the key".to_string()]);
    }

    /// Showing comments makes nodes taller — which is why it is a layout
    /// input: the packing that keeps nodes apart is computed here.
    #[test]
    fn showing_comments_makes_a_node_taller() {
        let sql = "CREATE TABLE users (id INT PRIMARY KEY);
                   COMMENT ON TABLE users IS 'people';
                   COMMENT ON COLUMN users.id IS 'the key';";
        let schema = sql_pg::parse(sql).expect("parse");
        let hidden = layout_opts(&schema, LayoutOptions::default());
        let shown = layout_opts(
            &schema,
            LayoutOptions {
                show_comments: true,
                ..Default::default()
            },
        );
        assert!(
            shown.nodes[0].height > hidden.nodes[0].height,
            "{} !> {}",
            shown.nodes[0].height,
            hidden.nodes[0].height
        );
    }

    #[test]
    fn a_table_without_comments_is_the_same_size_either_way() {
        let schema = sql_pg::parse("CREATE TABLE users (id INT PRIMARY KEY);").expect("parse");
        let hidden = layout_opts(&schema, LayoutOptions::default());
        let shown = layout_opts(
            &schema,
            LayoutOptions {
                show_comments: true,
                ..Default::default()
            },
        );
        assert_eq!(shown.nodes[0].height, hidden.nodes[0].height);
    }

    #[test]
    fn empty_schema_is_empty() {
        let r = layout(&Schema::default());
        assert!(r.nodes.is_empty() && r.edges.is_empty());
    }

    #[test]
    fn layers_by_fk_depth_and_emits_edges() {
        let sql = "
            CREATE TABLE users (id INT PRIMARY KEY, email VARCHAR(255));
            CREATE TABLE posts (id INT PRIMARY KEY, author_id INT NOT NULL,
                CONSTRAINT fk FOREIGN KEY (author_id) REFERENCES users(id));
        ";
        let schema = sql_pg::parse(sql).expect("parse");
        let r = layout(&schema);
        assert_eq!(r.nodes.len(), 2);
        assert_eq!(r.edges.len(), 1);

        let users = r.nodes.iter().find(|n| n.table == "users").unwrap();
        let posts = r.nodes.iter().find(|n| n.table == "posts").unwrap();
        // posts references users → users sits in an earlier (higher) layer.
        assert!(users.y < posts.y, "referenced table should be above");
        assert!(users.width >= MIN_W && users.height > HEADER_H);
        assert_eq!(users.primary_key, vec!["id"]);
        assert!(posts.foreign_key_columns.contains(&"author_id".to_string()));

        let e = &r.edges[0];
        assert_eq!(e.from, "posts");
        assert_eq!(e.to, "users");
        assert_eq!(e.from_columns, vec!["author_id"]);
        assert!(r.width > 0.0 && r.height > 0.0);
    }

    #[test]
    fn horizontal_places_referenced_table_to_the_left() {
        let sql = "
            CREATE TABLE users (id INT PRIMARY KEY, email VARCHAR(255));
            CREATE TABLE posts (id INT PRIMARY KEY, author_id INT NOT NULL,
                CONSTRAINT fk FOREIGN KEY (author_id) REFERENCES users(id));
        ";
        let schema = sql_pg::parse(sql).expect("parse");
        let r = layout_with(&schema, LayoutDirection::Horizontal);
        let users = r.nodes.iter().find(|n| n.table == "users").unwrap();
        let posts = r.nodes.iter().find(|n| n.table == "posts").unwrap();
        // posts references users → users sits in an earlier (left) layer.
        assert!(users.x < posts.x, "referenced table should be to the left");
        // In horizontal mode the two tables share the same vertical band start.
        assert_eq!(users.y, posts.y);
        assert!(r.width > 0.0 && r.height > 0.0);
    }

    #[test]
    fn assigns_subject_area_and_palette_colour() {
        let mut schema = sql_pg::parse(
            "CREATE TABLE users (id INT PRIMARY KEY); CREATE TABLE posts (id INT PRIMARY KEY);",
        )
        .expect("parse");
        schema.subject_areas.push(crate::ir::SubjectArea {
            name: "core".into(),
            color: None,
            tables: vec!["users".into()],
        });
        let r = layout(&schema);
        let users = r.nodes.iter().find(|n| n.table == "users").unwrap();
        let posts = r.nodes.iter().find(|n| n.table == "posts").unwrap();
        assert_eq!(users.area.as_deref(), Some("core"));
        assert_eq!(users.area_color.as_deref(), Some("#1d4ed8")); // palette[0]
        assert!(posts.area.is_none()); // ungrouped
    }

    #[test]
    fn crossing_edges_are_untangled_within_a_layer() {
        // `one` references `beta` and `two` references `alpha`; both parents
        // hang off a shared `root`, so everything is one cluster and only the
        // ordering can keep the two edges from crossing.
        let sql = "
            CREATE TABLE root  (id INT PRIMARY KEY);
            CREATE TABLE alpha (id INT PRIMARY KEY, r INT NOT NULL,
                CONSTRAINT fa FOREIGN KEY (r) REFERENCES root(id));
            CREATE TABLE beta  (id INT PRIMARY KEY, r INT NOT NULL,
                CONSTRAINT fb FOREIGN KEY (r) REFERENCES root(id));
            CREATE TABLE one (id INT PRIMARY KEY, b INT NOT NULL,
                CONSTRAINT fk1 FOREIGN KEY (b) REFERENCES beta(id));
            CREATE TABLE two (id INT PRIMARY KEY, a INT NOT NULL,
                CONSTRAINT fk2 FOREIGN KEY (a) REFERENCES alpha(id));
        ";
        let schema = sql_pg::parse(sql).expect("parse");
        let r = layout(&schema);
        let x = |name: &str| r.nodes.iter().find(|n| n.table == name).unwrap().x;
        assert_eq!(
            x("alpha") < x("beta"),
            x("two") < x("one"),
            "children must follow their parents: alpha={} beta={} two={} one={}",
            x("alpha"),
            x("beta"),
            x("two"),
            x("one")
        );
    }

    #[test]
    fn a_long_edge_carries_its_route() {
        // `leaf` references `root` directly as well as through `mid`, so that
        // reference spans two layers and must be routed around `mid`'s layer.
        let sql = "
            CREATE TABLE root (id INT PRIMARY KEY);
            CREATE TABLE mid  (id INT PRIMARY KEY, r INT NOT NULL,
                CONSTRAINT fm FOREIGN KEY (r) REFERENCES root(id));
            CREATE TABLE leaf (id INT PRIMARY KEY, m INT NOT NULL, r INT NOT NULL,
                CONSTRAINT fl1 FOREIGN KEY (m) REFERENCES mid(id),
                CONSTRAINT fl2 FOREIGN KEY (r) REFERENCES root(id));
        ";
        let r = layout(&sql_pg::parse(sql).expect("parse"));
        let long = r
            .edges
            .iter()
            .find(|e| e.from == "leaf" && e.to == "root")
            .unwrap();
        assert_eq!(long.waypoints.len(), 2, "one layer crossed, two bends");
        for e in r
            .edges
            .iter()
            .filter(|e| e.to != "root" || e.from != "leaf")
        {
            assert!(e.waypoints.is_empty(), "{} → {} is direct", e.from, e.to);
        }
        // And it is not serialised for the edges that have none.
        let json = serde_json::to_string(&r.edges).unwrap();
        assert_eq!(json.matches("waypoints").count(), 1, "{json}");
    }

    #[test]
    fn grouping_by_area_keeps_each_area_together() {
        let mut schema = sql_pg::parse(
            "CREATE TABLE a1 (id INT PRIMARY KEY);
             CREATE TABLE b1 (id INT PRIMARY KEY, x INT,
                 CONSTRAINT f1 FOREIGN KEY (x) REFERENCES a1(id));
             CREATE TABLE a2 (id INT PRIMARY KEY, y INT,
                 CONSTRAINT f2 FOREIGN KEY (y) REFERENCES a1(id));
             CREATE TABLE b2 (id INT PRIMARY KEY, z INT,
                 CONSTRAINT f3 FOREIGN KEY (z) REFERENCES b1(id));",
        )
        .expect("parse");
        for (name, tables) in [("A", ["a1", "a2"]), ("B", ["b1", "b2"])] {
            schema.subject_areas.push(crate::ir::SubjectArea {
                name: name.into(),
                color: None,
                tables: tables.iter().map(|t| t.to_string()).collect(),
            });
        }
        let grouped = layout_opts(
            &schema,
            LayoutOptions {
                group_by_area: true,
                ..LayoutOptions::default()
            },
        );
        let right = |n: &str| {
            let node = grouped.nodes.iter().find(|x| x.table == n).unwrap();
            node.x + node.width
        };
        let left = |n: &str| grouped.nodes.iter().find(|x| x.table == n).unwrap().x;
        assert!(
            right("a1").max(right("a2")) < left("b1").min(left("b2")),
            "area A must be entirely left of area B"
        );
        // Every reference is still drawn.
        assert_eq!(grouped.edges.len(), 3);
    }

    #[test]
    fn tables_without_foreign_keys_stay_in_name_order() {
        // Nothing can cross, so the ordering pass must leave the predictable
        // alphabetical arrangement alone.
        let schema = sql_pg::parse(
            "CREATE TABLE gamma (id INT PRIMARY KEY);
             CREATE TABLE alpha (id INT PRIMARY KEY);
             CREATE TABLE beta  (id INT PRIMARY KEY);",
        )
        .expect("parse");
        let r = layout(&schema);
        let mut by_x: Vec<(&str, f32)> = r.nodes.iter().map(|n| (n.table.as_str(), n.x)).collect();
        by_x.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap());
        assert_eq!(
            by_x.iter().map(|(n, _)| *n).collect::<Vec<_>>(),
            vec!["alpha", "beta", "gamma"]
        );
    }

    #[test]
    fn self_reference_does_not_loop() {
        let sql = "CREATE TABLE node (id INT PRIMARY KEY, parent_id INT,
            CONSTRAINT fk FOREIGN KEY (parent_id) REFERENCES node(id));";
        let schema = sql_pg::parse(sql).expect("parse");
        let r = layout(&schema);
        assert_eq!(r.nodes.len(), 1);
        assert_eq!(r.edges.len(), 1);
    }

    // ─── Scale tests ────────────────────────────────────────────────────────

    /// Build a Schema IR directly (no SQL parser) with `n` tables.
    /// When `fk_stride > 0`, table[i] gets a FK to table[i - fk_stride] for i >=
    /// fk_stride, creating a layered dependency graph with depth n/fk_stride.
    fn make_scale_schema(n: usize, fk_stride: usize) -> crate::ir::Schema {
        use crate::ir::{CanonicalType, Column, ForeignKey, IntSize, PrimaryKey, Schema, Table};
        let id_col = Column {
            name: "id".into(),
            canonical_type: CanonicalType::Int {
                size: IntSize::Regular,
                signed: true,
            },
            native_type: "integer".into(),
            nullable: false,
            default: None,
            is_auto_increment: true,
            generated: None,
            comment: None,
        };
        let tables = (0..n)
            .map(|i| {
                let fks = if fk_stride > 0 && i >= fk_stride {
                    vec![ForeignKey {
                        name: None,
                        columns: vec!["ref_id".into()],
                        ref_table: format!("t{:04}", i - fk_stride),
                        ref_schema: None,
                        ref_columns: vec!["id".into()],
                        on_delete: None,
                        on_update: None,
                        enforced: true,
                    }]
                } else {
                    vec![]
                };
                Table {
                    name: format!("t{i:04}"),
                    schema: None,
                    columns: vec![
                        id_col.clone(),
                        Column {
                            name: format!("label_{i}"),
                            canonical_type: CanonicalType::Text { max: Some(255) },
                            native_type: "varchar(255)".into(),
                            nullable: true,
                            default: None,
                            is_auto_increment: false,
                            generated: None,
                            comment: None,
                        },
                    ],
                    primary_key: Some(PrimaryKey {
                        columns: vec!["id".into()],
                        name: None,
                    }),
                    indexes: vec![],
                    foreign_keys: fks,
                    checks: vec![],
                    comment: None,
                }
            })
            .collect();
        Schema {
            tables,
            ..Schema::default()
        }
    }

    #[test]
    fn layout_300_tables_flat() {
        let schema = make_scale_schema(300, 0);
        let r = layout(&schema);

        assert_eq!(r.nodes.len(), 300, "all 300 nodes present");
        for n in &r.nodes {
            assert!(n.width >= MIN_W, "node width must be ≥ MIN_W: {}", n.width);
            assert!(
                n.height > HEADER_H,
                "node height must be > HEADER_H: {}",
                n.height
            );
            assert!(n.x >= 0.0, "x must be non-negative");
            assert!(n.y >= 0.0, "y must be non-negative");
        }
        assert!(r.width > 0.0 && r.height > 0.0);
        assert!(r.edges.is_empty());
    }

    #[test]
    fn layout_300_tables_with_fk_chains() {
        // fk_stride=10 → tables[10..] reference tables[0..], max depth = 29 layers
        let schema = make_scale_schema(300, 10);
        let r = layout(&schema);

        assert_eq!(r.nodes.len(), 300);
        assert_eq!(
            r.edges.len(),
            290,
            "tables 10..299 each have one FK = 290 edges"
        );
        // All nodes must have non-zero area.
        assert!(r.nodes.iter().all(|n| n.width > 0.0 && n.height > 0.0));
        // Root nodes (t0000..t0009) should be at the top (smallest y in vertical mode).
        let root_max_y = r
            .nodes
            .iter()
            .filter(|n| n.table.starts_with("t000"))
            .map(|n| n.y as i64)
            .max()
            .unwrap();
        let leaf_min_y = r
            .nodes
            .iter()
            .filter(|n| n.table.starts_with("t029"))
            .map(|n| n.y as i64)
            .min()
            .unwrap();
        assert!(
            root_max_y < leaf_min_y,
            "roots should be above deepest leaves"
        );
    }

    #[test]
    fn layout_300_tables_horizontal() {
        let schema = make_scale_schema(300, 10);
        let r = layout_with(&schema, LayoutDirection::Horizontal);

        assert_eq!(r.nodes.len(), 300);
        // Root tables (t0000..t0009) should be to the left.
        let root_max_x = r
            .nodes
            .iter()
            .filter(|n| n.table.starts_with("t000"))
            .map(|n| n.x as i64)
            .max()
            .unwrap();
        let leaf_min_x = r
            .nodes
            .iter()
            .filter(|n| n.table.starts_with("t029"))
            .map(|n| n.x as i64)
            .min()
            .unwrap();
        assert!(
            root_max_x < leaf_min_x,
            "roots should be to the left of deepest leaves"
        );
    }

    #[test]
    fn no_two_nodes_overlap() {
        // Checked as rectangles, which is what "overlap" means. (This used to
        // assert that every standalone table had a distinct x, which held only
        // while they all sat in one long row; they now wrap into a grid, where
        // sharing a column is the point.)
        for schema in [
            make_scale_schema(20, 0),
            make_scale_schema(120, 7),
            make_scale_schema(300, 10),
        ] {
            for direction in [LayoutDirection::Vertical, LayoutDirection::Horizontal] {
                assert_no_overlap(&layout_with(&schema, direction).nodes);
            }
        }
    }

    fn assert_no_overlap(nodes: &[LayoutNode]) {
        for (i, a) in nodes.iter().enumerate() {
            for b in &nodes[i + 1..] {
                let apart = a.x + a.width <= b.x
                    || b.x + b.width <= a.x
                    || a.y + a.height <= b.y
                    || b.y + b.height <= a.y;
                assert!(apart, "{} overlaps {}", a.table, b.table);
            }
        }
    }
}
