//! Aligned, fixed-width table rendering for terminal output.
//!
//! Pure string formatting: given header labels and string cells, produce a
//! column-aligned table. Widths are measured in **display columns** (East
//! Asian Width via `unicode-width`), so CJK text and emoji — 2 columns per
//! glyph — align exactly, and combining marks count as 0. Long cells are
//! truncated with `…`; the header is emphasized and the rule dimmed when
//! color is on.
//!
//! Cells are sanitized before layout: any C0 control or DEL in the data is
//! replaced with its Control Pictures glyph (`\n` → `␊`, `\t` → `␉`, ESC →
//! `␛`, …). This serves two purposes at once — embedded newlines/tabs can no
//! longer break the column alignment, and a value containing an ANSI escape
//! sequence cannot restyle or corrupt the reader's terminal. The machine
//! formats (CSV/JSON) are not sanitized; this is display-only.

use unicode_width::UnicodeWidthChar;

use crate::ui::style;

/// Rendering options for [`render`].
#[derive(Clone, Copy, Debug)]
pub struct TableOptions {
    /// Apply ANSI styling to the header and rule.
    pub color: bool,
    /// Maximum display columns per table column before truncating with `…`
    /// (min 3).
    pub max_col_width: usize,
}

/// The display width of one char in terminal columns. Controls are gone by
/// the time this runs (see [`sanitize_cell`]), so `None` (which
/// `unicode-width` returns only for controls) is treated as 0.
fn char_width(c: char) -> usize {
    c.width().unwrap_or(0)
}

/// The display width of `s` in terminal columns: CJK/emoji count 2,
/// combining marks 0.
pub fn display_width(s: &str) -> usize {
    s.chars().map(char_width).sum()
}

/// Replace every C0 control and DEL with its Control Pictures glyph
/// (U+2400 + code, DEL → `␡`), first collapsing `\r\n` into a single `\n` so
/// CRLF data shows one `␊`, not `␍␊`. The pictures are all width-1, so
/// sanitized text measures and pads exactly.
pub fn sanitize_cell(s: &str) -> String {
    map_controls(&s.replace("\r\n", "\n"), true)
}

/// Like [`sanitize_cell`], but keep `\n` as a real newline (for the vertical
/// record format, where multi-line values are rendered as continuation lines
/// instead of flattened). Every other control — including ESC, so ANSI
/// injection stays neutralized — still becomes its picture glyph.
pub fn sanitize_keep_newlines(s: &str) -> String {
    map_controls(&s.replace("\r\n", "\n"), false)
}

fn map_controls(s: &str, include_newline: bool) -> String {
    s.chars()
        .map(|c| match c {
            '\n' if !include_newline => '\n',
            '\x7f' => '\u{2421}',
            c if (c as u32) < 0x20 => char::from_u32(0x2400 + c as u32).expect("C0 picture"),
            c => c,
        })
        .collect()
}

/// Truncate `s` to at most `max` display columns, ending with `…` when
/// anything was cut. Never splits a double-width glyph: if the next glyph
/// would overflow the budget, truncation happens before it.
fn truncate(s: &str, max: usize) -> String {
    if display_width(s) <= max {
        return s.to_string();
    }
    let budget = max.saturating_sub(1); // reserve one column for `…`
    let mut out = String::new();
    let mut used = 0usize;
    for c in s.chars() {
        let w = char_width(c);
        if used + w > budget {
            break;
        }
        out.push(c);
        used += w;
    }
    out.push('…');
    out
}

/// Right-pad `s` with spaces to `target` display columns.
pub fn pad(s: &str, target: usize) -> String {
    let mut out = s.to_string();
    for _ in display_width(s)..target {
        out.push(' ');
    }
    out
}

/// Render `headers` + `rows` as an aligned table. Each row is padded/truncated
/// to `headers.len()` columns. Returns the table text (trailing newline per
/// line); an empty string when there are no headers.
pub fn render(headers: &[String], rows: &[Vec<String>], opts: &TableOptions) -> String {
    if headers.is_empty() {
        return String::new();
    }
    let ncol = headers.len();
    let max = opts.max_col_width.max(3);

    let h: Vec<String> = headers
        .iter()
        .map(|s| truncate(&sanitize_cell(s), max))
        .collect();
    let body: Vec<Vec<String>> = rows
        .iter()
        .map(|r| {
            (0..ncol)
                .map(|i| {
                    truncate(
                        &sanitize_cell(r.get(i).map(String::as_str).unwrap_or("")),
                        max,
                    )
                })
                .collect()
        })
        .collect();

    let mut w = vec![0usize; ncol];
    for (i, cell) in h.iter().enumerate() {
        w[i] = display_width(cell);
    }
    for r in &body {
        for i in 0..ncol {
            w[i] = w[i].max(display_width(&r[i]));
        }
    }

    let mut out = String::new();

    let header = (0..ncol)
        .map(|i| style(opts.color, "1", &pad(&h[i], w[i])))
        .collect::<Vec<_>>()
        .join("  ");
    out.push_str(header.trim_end());
    out.push('\n');

    let rule = (0..ncol)
        .map(|i| "─".repeat(w[i]))
        .collect::<Vec<_>>()
        .join("  ");
    out.push_str(&style(opts.color, "2", &rule));
    out.push('\n');

    for r in &body {
        let line = (0..ncol)
            .map(|i| pad(&r[i], w[i]))
            .collect::<Vec<_>>()
            .join("  ");
        out.push_str(line.trim_end());
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opts() -> TableOptions {
        TableOptions {
            color: false,
            max_col_width: 40,
        }
    }

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn aligns_columns() {
        let out = render(
            &s(&["id", "name"]),
            &[s(&["1", "Ada"]), s(&["2", "NULL"])],
            &opts(),
        );
        assert_eq!(out, "id  name\n──  ────\n1   Ada\n2   NULL\n");
    }

    /// The columns after a CJK cell must line up: 田中太郎 is 8 display
    /// columns (4 chars × 2), so an ASCII cell in the same column pads to 8
    /// spaces — not to 4 characters.
    #[test]
    fn cjk_cells_align_by_display_width() {
        let out = render(
            &s(&["名前", "score"]),
            &[s(&["田中太郎", "10"]), s(&["ada", "9"])],
            &opts(),
        );
        // Column width = 8 display columns (田中太郎). 名前 is 4 → pad 4
        // spaces; ada is 3 → pad 5 spaces.
        assert_eq!(
            out,
            "名前      score\n────────  ─────\n田中太郎  10\nada       9\n"
        );
    }

    #[test]
    fn combining_marks_take_no_width() {
        // "é" as e + U+0301 is 2 chars but 1 display column.
        let e_combining = "e\u{301}";
        assert_eq!(display_width(e_combining), 1);
        let out = render(&s(&["c"]), &[s(&[e_combining]), s(&["xy"])], &opts());
        assert_eq!(out, format!("c\n──\n{e_combining}\nxy\n"));
    }

    #[test]
    fn truncates_wide_cells() {
        let mut o = opts();
        o.max_col_width = 5;
        let out = render(&s(&["v"]), &[s(&["abcdefgh"])], &o);
        // cell truncated to 5 columns incl. ellipsis; header padded then trimmed.
        assert_eq!(out, "v\n─────\nabcd…\n");
    }

    /// Truncation must count display columns and never split a double-width
    /// glyph: 4 CJK chars are 8 columns; a budget of 5 fits 2 glyphs (4
    /// columns) + `…`.
    #[test]
    fn truncates_by_display_width_without_splitting_glyphs() {
        let mut o = opts();
        o.max_col_width = 5;
        let out = render(&s(&["v"]), &[s(&["全角文字"])], &o);
        assert_eq!(out, "v\n─────\n全角…\n");
        // The truncated cell is exactly 5 columns.
        assert_eq!(display_width("全角…"), 5);
    }

    /// Data containing ANSI escapes or literal newlines/tabs must not be able
    /// to restyle the terminal or break the column layout — every control
    /// becomes its visible Control Pictures glyph.
    #[test]
    fn sanitizes_ansi_escapes_newlines_and_tabs() {
        let out = render(
            &s(&["v", "w"]),
            &[s(&["a\x1b[31mb", "x"]), s(&["l1\nl2", "y\tz"])],
            &opts(),
        );
        assert!(out.contains("a␛[31mb"), "ESC not neutralized: {out:?}");
        assert!(out.contains("l1␊l2"), "newline not neutralized: {out:?}");
        assert!(out.contains("y␉z"), "tab not neutralized: {out:?}");
        // No raw control characters survive anywhere in the output.
        assert!(!out.contains('\x1b') && !out.contains('\t'));
    }

    #[test]
    fn crlf_collapses_to_one_newline_picture() {
        assert_eq!(sanitize_cell("a\r\nb"), "a␊b");
        // A bare CR (no LF) is still shown.
        assert_eq!(sanitize_cell("a\rb"), "a␍b");
    }

    #[test]
    fn sanitize_keep_newlines_keeps_newlines_but_not_esc() {
        assert_eq!(sanitize_keep_newlines("a\nb\x1b[0m"), "a\nb␛[0m");
        assert_eq!(sanitize_keep_newlines("a\r\nb"), "a\nb");
    }

    /// A malicious header (column alias) is sanitized like any cell.
    #[test]
    fn sanitizes_headers_too() {
        let out = render(&s(&["evil\x1bname"]), &[s(&["1"])], &opts());
        assert!(out.contains("evil␛name"));
        assert!(!out.contains('\x1b'));
    }

    #[test]
    fn empty_headers_render_nothing() {
        assert_eq!(render(&[], &[], &opts()), "");
    }
}
