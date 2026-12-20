//! The ER diagram, as a standalone SVG.
//!
//! Positions come from [`crate::layout`], the same engine the interactive
//! canvas uses, so the picture in the docs is the picture in the editor.
//! Rendering it as SVG rather than an image keeps the file small, sharp at any
//! zoom, and searchable — a table name in the diagram is real text.

use crate::layout::{LayoutEdge, LayoutNode, LayoutResult};

use super::page::escape;

/// Height of a table's title bar.
const HEADER: f32 = 28.0;
/// Height of one column row.
const ROW: f32 = 18.0;
const PAD: f32 = 24.0;

/// Render a laid-out schema as an SVG document.
///
/// `link` maps a table name to an href, so the diagram doubles as navigation.
pub fn render(layout: &LayoutResult, link: impl Fn(&str) -> String) -> String {
    let w = layout.width + PAD * 2.0;
    let h = layout.height + PAD * 2.0;

    let mut out = String::new();
    out.push_str(&format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {w:.0} {h:.0}\" \
         width=\"{w:.0}\" height=\"{h:.0}\" class=\"er\" role=\"img\" \
         aria-label=\"Entity relationship diagram\">\n"
    ));
    out.push_str(
        "<style>\
         .er .tbl{fill:var(--card);stroke:var(--line)}\
         .er .hdr{fill:var(--accent-soft)}\
         .er .name{font:600 12px var(--sans);fill:var(--fg)}\
         .er .col{font:11px var(--mono);fill:var(--muted)}\
         .er .pk{fill:var(--accent);font-weight:600}\
         .er .edge{stroke:var(--line-strong);fill:none}\
         .er a:hover .tbl{stroke:var(--accent)}\
         </style>\n",
    );

    // Edges first so the boxes sit on top of the lines.
    for edge in &layout.edges {
        if let Some(path) = edge_path(layout, edge) {
            out.push_str(&path);
        }
    }
    for node in &layout.nodes {
        out.push_str(&node_box(node, &link));
    }
    out.push_str("</svg>\n");
    out
}

fn node_box(node: &LayoutNode, link: &impl Fn(&str) -> String) -> String {
    let x = node.x + PAD;
    let y = node.y + PAD;
    // An empty href is not "no link" — it is a link to the current document,
    // so clicking the box would reload the page. A table with no page gets no
    // anchor at all.
    let href = link(&node.table);
    let mut out = if href.is_empty() {
        "<g>".to_string()
    } else {
        format!("<a href=\"{}\">", escape(&href))
    };
    out.push_str(&format!(
        "<rect class=\"tbl\" x=\"{x:.1}\" y=\"{y:.1}\" width=\"{:.1}\" height=\"{:.1}\" rx=\"6\"/>",
        node.width, node.height
    ));
    out.push_str(&format!(
        "<path class=\"hdr\" d=\"M{x:.1} {:.1} a6 6 0 0 1 6-6 h{:.1} a6 6 0 0 1 6 6 v{:.1} h{:.1} z\"/>",
        y + 6.0,
        node.width - 12.0,
        HEADER - 6.0,
        -node.width
    ));
    out.push_str(&format!(
        "<text class=\"name\" x=\"{:.1}\" y=\"{:.1}\">{}</text>",
        x + 10.0,
        y + 19.0,
        escape(&node.table)
    ));

    for (i, column) in node.columns.iter().enumerate() {
        let cy = y + HEADER + ROW * (i as f32) + 13.0;
        // A row that would spill past the box is dropped rather than drawn
        // outside it; the table's own page lists every column anyway.
        if cy > y + node.height - 2.0 {
            break;
        }
        // The layout renders a row as `name: type`, while `primary_key` holds
        // bare column names — so the label's name half is what to compare.
        let label = column.split(':').next().unwrap_or(column).trim();
        let key = node
            .primary_key
            .iter()
            .any(|c| c.eq_ignore_ascii_case(label));
        let class = if key { "col pk" } else { "col" };
        out.push_str(&format!(
            "<text class=\"{class}\" x=\"{:.1}\" y=\"{cy:.1}\">{}</text>",
            x + 10.0,
            escape(column)
        ));
    }
    out.push_str(if href.is_empty() { "</g>\n" } else { "</a>\n" });
    out
}

/// A cubic between the facing sides of two tables.
fn edge_path(layout: &LayoutResult, edge: &LayoutEdge) -> Option<String> {
    let from = layout.nodes.iter().find(|n| n.table == edge.from)?;
    let to = layout.nodes.iter().find(|n| n.table == edge.to)?;

    // Leave from whichever sides face each other, so a line never crosses the
    // box it starts in.
    let (fx, tx) = if from.x + from.width / 2.0 <= to.x + to.width / 2.0 {
        (from.x + from.width, to.x)
    } else {
        (from.x, to.x + to.width)
    };
    let fy = from.y + from.height / 2.0;
    let ty = to.y + to.height / 2.0;
    let dx = (tx - fx).abs().max(40.0) * 0.5;
    let (c1, c2) = if fx <= tx {
        (fx + dx, tx - dx)
    } else {
        (fx - dx, tx + dx)
    };

    Some(format!(
        "<path class=\"edge\" d=\"M{:.1} {:.1} C{:.1} {:.1} {:.1} {:.1} {:.1} {:.1}\"/>\n",
        fx + PAD,
        fy + PAD,
        c1 + PAD,
        fy + PAD,
        c2 + PAD,
        ty + PAD,
        tx + PAD,
        ty + PAD
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layout_of(sql: &str) -> LayoutResult {
        let schema = crate::parsers::dispatch(sql, "postgres").expect("parse");
        crate::layout::layout(&schema)
    }

    const BLOG: &str = "CREATE TABLE users (id BIGINT PRIMARY KEY, email TEXT);
                        CREATE TABLE posts (id BIGINT PRIMARY KEY,
                          author_id BIGINT REFERENCES users(id));";

    #[test]
    fn renders_a_box_per_table_and_a_path_per_reference() {
        let svg = render(&layout_of(BLOG), |t| format!("{t}.html"));
        assert_eq!(svg.matches("class=\"tbl\"").count(), 2, "{svg}");
        assert_eq!(svg.matches("class=\"edge\"").count(), 1);
        assert!(svg.starts_with("<svg"));
        assert!(svg.trim_end().ends_with("</svg>"));
    }

    #[test]
    fn table_names_are_real_text_and_link_to_their_page() {
        let svg = render(&layout_of(BLOG), |t| format!("tables/{t}.html"));
        assert!(svg.contains(">users</text>"), "{svg}");
        assert!(svg.contains("href=\"tables/users.html\""), "{svg}");
    }

    #[test]
    fn primary_key_columns_are_marked() {
        let svg = render(&layout_of(BLOG), |t| format!("{t}.html"));
        assert!(svg.contains("class=\"col pk\""), "{svg}");
    }

    /// A schema is user input; a table named `<script>` must not become one.
    #[test]
    fn identifiers_are_escaped() {
        let svg = render(&layout_of("CREATE TABLE \"a<b>&c\" (id INT);"), |t| {
            format!("{t}.html")
        });
        assert!(svg.contains("a&lt;b&gt;&amp;c"), "{svg}");
        assert!(!svg.contains("<b>"), "{svg}");
    }

    /// `href=""` reloads the current document rather than doing nothing.
    #[test]
    fn a_table_with_no_page_gets_no_anchor() {
        let svg = render(&layout_of(BLOG), |_| String::new());
        assert!(!svg.contains("href=\"\""), "{svg}");
        assert_eq!(svg.matches("class=\"tbl\"").count(), 2, "boxes still drawn");
    }

    #[test]
    fn an_empty_schema_still_renders_a_valid_document() {
        let svg = render(&layout_of("-- nothing"), |t| format!("{t}.html"));
        assert!(svg.starts_with("<svg"));
        assert!(svg.trim_end().ends_with("</svg>"));
        assert_eq!(svg.matches("class=\"tbl\"").count(), 0);
    }

    /// The viewBox has to contain the content, or half the diagram is cropped.
    #[test]
    fn the_viewbox_covers_every_table() {
        let layout = layout_of(BLOG);
        let svg = render(&layout, |t| format!("{t}.html"));
        let vb = svg
            .split("viewBox=\"")
            .nth(1)
            .and_then(|s| s.split('"').next())
            .expect("viewBox");
        let dims: Vec<f32> = vb.split_whitespace().map(|n| n.parse().unwrap()).collect();
        for node in &layout.nodes {
            assert!(
                node.x + node.width + PAD <= dims[2],
                "{vb} clips {}",
                node.table
            );
            assert!(
                node.y + node.height + PAD <= dims[3],
                "{vb} clips {}",
                node.table
            );
        }
    }
}
