//! View model and data logic for the query-results grid: client-side
//! sorting, filtering, row limiting, cell selection, and CSV/JSON export.
//! Rendering stays in `grid.rs`; this module is widget-free so every rule
//! (smart sort, NULL placement, quoting) can be unit-tested directly.

use std::cmp::Ordering;
use std::path::{Path, PathBuf};

use crate::db_ops::GridData;
use crate::studio_files::file_name;

// ─── Sort / filter / selection state ────────────────────────────────────────

/// Sort direction for a grid column.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortDir {
    Asc,
    Desc,
}

/// Interactions emitted by the grid renderer (`grid.rs`).
#[derive(Debug, Clone)]
pub enum Event {
    /// A header cell was clicked: cycle ascending → descending → original.
    SortColumn(usize),
    /// A data cell was clicked: select it (original row index + column).
    /// While edit mode is on, a second click within the double-click window
    /// opens the in-cell editor (see `grid_edit.rs`).
    SelectCell { row: usize, col: usize },
    /// The in-cell editor's text changed.
    EditDraft(String),
    /// The in-cell editor committed its value (Enter).
    EditSubmit,
}

/// Client-side view state layered over a [`GridData`] result. The underlying
/// rows are never reordered or dropped — sorting and filtering only produce
/// a display order (see [`GridView::indices`]), so the original order is
/// always recoverable (the third header click) and raw values stay intact
/// for the copy paths.
#[derive(Debug, Default)]
pub struct GridView {
    /// The sorted column and direction, if any.
    pub sort: Option<(usize, SortDir)>,
    /// Case-insensitive substring filter across all cells of a row.
    pub filter: String,
    /// Selected cell as (original row index, column index) — stable across
    /// re-sorting and re-filtering of the display copy.
    pub selected: Option<(usize, usize)>,
}

impl GridView {
    /// Clear sort, filter, and selection — called when a new result lands.
    pub fn reset(&mut self) {
        *self = GridView::default();
    }

    /// Whether a non-empty filter is active (drives the "N of M" footer).
    pub fn is_filtering(&self) -> bool {
        !self.filter.trim().is_empty()
    }

    /// Cycle the sort state for `col`: ascending → descending → none
    /// (original order). Clicking a different column starts ascending.
    pub fn toggle_sort(&mut self, col: usize) {
        self.sort = match self.sort {
            Some((c, SortDir::Asc)) if c == col => Some((col, SortDir::Desc)),
            Some((c, SortDir::Desc)) if c == col => None,
            _ => Some((col, SortDir::Asc)),
        };
    }

    /// Original row indices in display order: filter first, then a stable
    /// smart sort (so no sort = original order, and ties keep it too).
    /// Copy and export both consume these indices — what you see is what
    /// you copy/export.
    pub fn indices(&self, grid: &GridData) -> Vec<usize> {
        let needle = self.filter.trim().to_lowercase();
        let mut ids: Vec<usize> = (0..grid.rows.len())
            .filter(|&i| needle.is_empty() || row_matches(&grid.rows[i], &needle))
            .collect();
        if let Some((col, dir)) = self.sort {
            ids.sort_by(|&a, &b| cmp_cells(cell(grid, a, col), cell(grid, b, col), dir));
        }
        ids
    }
}

/// The cell at (original `row`, `col`), as a borrowed value (`None` = NULL).
fn cell(grid: &GridData, row: usize, col: usize) -> Option<&str> {
    grid.rows
        .get(row)
        .and_then(|r| r.get(col))
        .and_then(|c| c.as_deref())
}

/// Case-insensitive substring match across every cell of a row; NULL cells
/// never match.
fn row_matches(row: &[Option<String>], needle_lower: &str) -> bool {
    row.iter()
        .flatten()
        .any(|v| v.to_lowercase().contains(needle_lower))
}

/// Compare two cells for sorting: NULLs sort last regardless of direction;
/// the direction applies to real values only.
fn cmp_cells(a: Option<&str>, b: Option<&str>, dir: SortDir) -> Ordering {
    match (a, b) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Greater,
        (Some(_), None) => Ordering::Less,
        (Some(x), Some(y)) => {
            let ord = smart_cmp(x, y);
            match dir {
                SortDir::Asc => ord,
                SortDir::Desc => ord.reverse(),
            }
        }
    }
}

/// Smart value compare: numeric when both sides parse as `f64`, otherwise a
/// case-insensitive string compare.
fn smart_cmp(a: &str, b: &str) -> Ordering {
    if let (Ok(x), Ok(y)) = (a.trim().parse::<f64>(), b.trim().parse::<f64>()) {
        x.total_cmp(&y)
    } else {
        a.to_lowercase().cmp(&b.to_lowercase())
    }
}

// ─── Row limit ──────────────────────────────────────────────────────────────

/// The Limit picker's options. The limit stops the fetch itself — the query
/// path streams rows and stops reading once the cap is reached
/// (`db_tabula::query::fetch_rows`), so a small limit against a huge table
/// does not pull the table through memory first. It is not a SQL `LIMIT`,
/// which cannot be injected reliably into arbitrary user SQL, so the server
/// may still do the full work; what it bounds is the wire and the client.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RowLimit {
    N100,
    #[default]
    N500,
    N1000,
    N5000,
    Unlimited,
}

impl RowLimit {
    /// All options, in picker order.
    pub fn all() -> Vec<RowLimit> {
        vec![
            RowLimit::N100,
            RowLimit::N500,
            RowLimit::N1000,
            RowLimit::N5000,
            RowLimit::Unlimited,
        ]
    }

    /// The numeric cap, or `None` for "No limit".
    pub fn to_count(self) -> Option<usize> {
        match self {
            RowLimit::N100 => Some(100),
            RowLimit::N500 => Some(500),
            RowLimit::N1000 => Some(1000),
            RowLimit::N5000 => Some(5000),
            RowLimit::Unlimited => None,
        }
    }
}

impl std::fmt::Display for RowLimit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            RowLimit::N100 => "100",
            RowLimit::N500 => "500",
            RowLimit::N1000 => "1000",
            RowLimit::N5000 => "5000",
            RowLimit::Unlimited => "No limit",
        })
    }
}

// ─── Export ─────────────────────────────────────────────────────────────────

/// RFC-4180-style CSV of `rows` (already in display order): a header row,
/// then one line per row. Fields containing a comma, quote, CR, or LF are
/// quoted with embedded quotes doubled; NULL becomes an empty field. Lines
/// end with `\n` (RFC 4180's *quoting* rules are what matters for consumers;
/// Unix newlines keep the file diff-friendly).
pub fn to_csv(columns: &[String], rows: &[Vec<Option<String>>]) -> String {
    let mut out = String::new();
    let header: Vec<String> = columns.iter().map(|c| csv_field(c)).collect();
    out.push_str(&header.join(","));
    out.push('\n');
    for row in rows {
        let fields: Vec<String> = row
            .iter()
            .map(|c| c.as_deref().map(csv_field).unwrap_or_default())
            .collect();
        out.push_str(&fields.join(","));
        out.push('\n');
    }
    out
}

/// Quote a CSV field when it contains a delimiter, quote, or line break,
/// doubling embedded quotes (RFC 4180) — after neutralizing spreadsheet
/// formula injection (see [`neutralize_formula`]).
fn csv_field(s: &str) -> String {
    let s = neutralize_formula(s);
    if s.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.into_owned()
    }
}

/// Prefix `'` to cells a spreadsheet would interpret as a formula (leading
/// `=`, `@`, `+`, `-`, tab, or CR), so exported data can't smuggle
/// `=HYPERLINK(...)`-style payloads into Excel/LibreOffice (OWASP
/// CSV-injection guidance). Cells that parse as plain numbers are left
/// untouched — a negative number like `-5` is data, not a formula.
fn neutralize_formula(s: &str) -> std::borrow::Cow<'_, str> {
    let risky = matches!(s.chars().next(), Some('=' | '@' | '+' | '-' | '\t' | '\r'));
    if risky && s.parse::<f64>().is_err() {
        std::borrow::Cow::Owned(format!("'{s}"))
    } else {
        std::borrow::Cow::Borrowed(s)
    }
}

/// JSON export of `rows` (already in display order): an array of objects
/// keyed by column name, NULL → `null`. Every value is a JSON **string** —
/// the grid only holds display strings (the driver stringified values at
/// fetch), and re-inferring types here could corrupt values like `"007"` or
/// `"1e999"`, so no numeric coercion is attempted.
pub fn to_json(columns: &[String], rows: &[Vec<Option<String>>]) -> String {
    let mut out = String::from("[");
    for (i, row) in rows.iter().enumerate() {
        out.push_str(if i == 0 { "\n  {" } else { ",\n  {" });
        for (j, (col, cell)) in columns.iter().zip(row).enumerate() {
            if j > 0 {
                out.push_str(", ");
            }
            out.push('"');
            out.push_str(&json_escape(col));
            out.push_str("\": ");
            match cell {
                Some(v) => {
                    out.push('"');
                    out.push_str(&json_escape(v));
                    out.push('"');
                }
                None => out.push_str("null"),
            }
        }
        out.push('}');
    }
    out.push_str("\n]\n");
    out
}

/// Escape a string for embedding in a JSON string literal.
fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                out.push_str(&format!("\\u{:04x}", c as u32));
            }
            c => out.push(c),
        }
    }
    out
}

/// Write `rows` to `path`, encoding by extension: `.json` exports JSON,
/// anything else CSV (the dialog's default is `results.csv`). Returns the
/// number of rows written; errors are display-ready ("Could not save …").
pub fn write_export(
    path: &Path,
    columns: &[String],
    rows: &[Vec<Option<String>>],
) -> Result<usize, String> {
    let json = path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("json"));
    let data = if json {
        to_json(columns, rows)
    } else {
        to_csv(columns, rows)
    };
    std::fs::write(path, data).map_err(|e| format!("Could not save {}: {e}", file_name(path)))?;
    Ok(rows.len())
}

/// Open a save dialog (default `results.csv`; picking a `.json` name switches
/// the encoding) and write the given display-order rows. `None` means the
/// dialog was cancelled.
pub async fn export_dialog(
    columns: Vec<String>,
    rows: Vec<Vec<Option<String>>>,
) -> Option<Result<(PathBuf, usize), String>> {
    let handle = rfd::AsyncFileDialog::new()
        .set_file_name("results.csv")
        .add_filter("CSV", &["csv"])
        .add_filter("JSON", &["json"])
        .save_file()
        .await?;
    let path = handle.path().to_path_buf();
    Some(write_export(&path, &columns, &rows).map(|n| (path, n)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid(rows: Vec<Vec<Option<&str>>>) -> GridData {
        let rows: Vec<Vec<Option<String>>> = rows
            .into_iter()
            .map(|r| r.into_iter().map(|c| c.map(str::to_string)).collect())
            .collect();
        GridData {
            columns: (0..rows.first().map_or(0, Vec::len))
                .map(|i| format!("c{i}"))
                .collect(),
            row_count: rows.len(),
            rows,
            limited: false,
        }
    }

    fn col0(g: &GridData, ids: &[usize]) -> Vec<Option<String>> {
        ids.iter().map(|&i| g.rows[i][0].clone()).collect()
    }

    #[test]
    fn sort_numeric_when_both_parse() {
        let g = grid(vec![vec![Some("10")], vec![Some("9")], vec![Some("100")]]);
        let mut v = GridView::default();
        v.toggle_sort(0); // asc
        assert_eq!(
            col0(&g, &v.indices(&g)),
            vec![Some("9".into()), Some("10".into()), Some("100".into())]
        );
        v.toggle_sort(0); // desc
        assert_eq!(
            col0(&g, &v.indices(&g)),
            vec![Some("100".into()), Some("10".into()), Some("9".into())]
        );
        v.toggle_sort(0); // restore original order
        assert_eq!(v.sort, None);
        assert_eq!(v.indices(&g), vec![0, 1, 2]);
    }

    #[test]
    fn sort_falls_back_to_case_insensitive_strings() {
        let g = grid(vec![
            vec![Some("banana")],
            vec![Some("Apple")],
            vec![Some("cherry")],
            vec![Some("10")], // one numeric among strings → string compare
        ]);
        let mut v = GridView::default();
        v.toggle_sort(0);
        assert_eq!(
            col0(&g, &v.indices(&g)),
            vec![
                Some("10".into()),
                Some("Apple".into()),
                Some("banana".into()),
                Some("cherry".into())
            ]
        );
    }

    #[test]
    fn nulls_sort_last_in_both_directions() {
        let g = grid(vec![
            vec![None],
            vec![Some("2")],
            vec![Some("1")],
            vec![None],
        ]);
        let mut v = GridView::default();
        v.toggle_sort(0); // asc
        assert_eq!(
            col0(&g, &v.indices(&g)),
            vec![Some("1".into()), Some("2".into()), None, None]
        );
        v.toggle_sort(0); // desc — NULLs still last
        assert_eq!(
            col0(&g, &v.indices(&g)),
            vec![Some("2".into()), Some("1".into()), None, None]
        );
    }

    #[test]
    fn filter_is_case_insensitive_and_skips_nulls() {
        let g = grid(vec![
            vec![Some("user1@example.com"), Some("Alice")],
            vec![None, Some("Bob")],
            vec![Some("USER2@example.com"), None],
        ]);
        let mut v = GridView {
            filter: "user".into(),
            ..GridView::default()
        };
        assert_eq!(v.indices(&g), vec![0, 2]);
        // NULL never matches, even when the needle could look like "null".
        v.filter = "null".into();
        assert_eq!(v.indices(&g), Vec::<usize>::new());
    }

    #[test]
    fn filter_composes_with_sort() {
        let g = grid(vec![
            vec![Some("b"), Some("keep")],
            vec![Some("a"), Some("drop")],
            vec![Some("c"), Some("keep")],
        ]);
        let mut v = GridView {
            filter: "keep".into(),
            ..GridView::default()
        };
        v.toggle_sort(0);
        v.toggle_sort(0); // desc
        assert_eq!(v.indices(&g), vec![2, 0]);
    }

    #[test]
    fn csv_quotes_delimiters_quotes_and_newlines() {
        let columns = vec!["a,b".to_string(), "plain".to_string()];
        let rows = vec![
            vec![
                Some("say \"hi\"".to_string()),
                Some("line1\nline2".to_string()),
            ],
            vec![None, Some("日本語, テスト".to_string())],
        ];
        let csv = to_csv(&columns, &rows);
        let mut lines = csv.lines();
        assert_eq!(lines.next(), Some("\"a,b\",plain"));
        // Embedded quotes doubled; the newline field spans two lines.
        assert_eq!(lines.next(), Some("\"say \"\"hi\"\"\",\"line1"));
        assert_eq!(lines.next(), Some("line2\""));
        // NULL → empty field; CJK with a comma is quoted, glyphs untouched.
        assert_eq!(lines.next(), Some(",\"日本語, テスト\""));
        assert_eq!(lines.next(), None);
    }

    #[test]
    fn csv_leaves_plain_and_cjk_fields_unquoted() {
        let columns = vec!["c".to_string()];
        let rows = vec![vec![Some("日本語テスト".to_string())]];
        assert_eq!(to_csv(&columns, &rows), "c\n日本語テスト\n");
    }

    #[test]
    fn csv_neutralizes_spreadsheet_formulas() {
        let columns = vec!["c".to_string()];
        let rows = vec![
            vec![Some("=HYPERLINK(\"http://evil\",\"x\")".to_string())],
            vec![Some("@SUM(A1)".to_string())],
            vec![Some("+cmd|' /C calc'!A0".to_string())],
            vec![Some("-2+3".to_string())],
        ];
        let csv = to_csv(&columns, &rows);
        let mut lines = csv.lines().skip(1);
        // Each formula-leading cell gains a `'` prefix (then RFC-4180 quoting
        // applies as usual to the ones containing commas/quotes).
        assert_eq!(
            lines.next(),
            Some("\"'=HYPERLINK(\"\"http://evil\"\",\"\"x\"\")\"")
        );
        assert_eq!(lines.next(), Some("'@SUM(A1)"));
        // Single quotes don't trigger RFC-4180 quoting — only the `'` prefix.
        assert_eq!(lines.next(), Some("'+cmd|' /C calc'!A0"));
        assert_eq!(lines.next(), Some("'-2+3"));
    }

    #[test]
    fn csv_keeps_plain_negative_numbers_as_data() {
        let columns = vec!["n".to_string()];
        let rows = vec![
            vec![Some("-5".to_string())],
            vec![Some("-3.14".to_string())],
            vec![Some("+7".to_string())],
        ];
        // Numeric cells are data, not formulas — no `'` prefix.
        assert_eq!(to_csv(&columns, &rows), "n\n-5\n-3.14\n+7\n");
    }

    #[test]
    fn json_exports_objects_with_null_and_escaping() {
        let columns = vec!["name".to_string(), "note".to_string()];
        let rows = vec![
            vec![Some("a\"b".to_string()), None],
            vec![Some("x".to_string()), Some("l1\nl2".to_string())],
        ];
        assert_eq!(
            to_json(&columns, &rows),
            "[\n  {\"name\": \"a\\\"b\", \"note\": null},\n  {\"name\": \"x\", \"note\": \"l1\\nl2\"}\n]\n"
        );
    }

    #[test]
    fn json_export_of_no_rows_is_an_empty_array() {
        assert_eq!(to_json(&["c".to_string()], &[]), "[\n]\n");
    }

    #[test]
    fn write_export_picks_format_by_extension() {
        let dir = std::env::temp_dir();
        let columns = vec!["c".to_string()];
        let rows = vec![vec![Some("v".to_string())]];

        let csv_path = dir.join("db_tabula_grid_test.csv");
        assert_eq!(write_export(&csv_path, &columns, &rows), Ok(1));
        assert_eq!(
            std::fs::read_to_string(&csv_path).expect("read csv"),
            "c\nv\n"
        );

        let json_path = dir.join("db_tabula_grid_test.JSON");
        assert_eq!(write_export(&json_path, &columns, &rows), Ok(1));
        assert!(std::fs::read_to_string(&json_path)
            .expect("read json")
            .starts_with("["));

        let _ = std::fs::remove_file(csv_path);
        let _ = std::fs::remove_file(json_path);
    }
}
