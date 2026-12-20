//! Minimal SQL comment highlighter for the Studio's editor.
//!
//! The editor is a plain `text_editor`, so a `--` comment used to render
//! exactly like executable SQL — the one distinction a reader most needs when
//! scanning a pasted script. This highlights comments (and only comments), so
//! the feature costs no new dependency: `iced_highlighter`'s full syntect
//! grammar would pull in a large syntax/theme bundle to solve a much narrower
//! problem.
//!
//! Two forms are recognized, matching [`db_tabula::sqlsplit`]'s lexer (the
//! CLI's statement splitter) so what looks like a comment here is what the
//! backend also treats as one:
//!
//! - `-- …` to end of line
//! - `/* … */`, which may span lines and nests per the SQL standard
//!
//! A `--` inside a string literal or a quoted identifier is *not* a comment,
//! so those regions are tracked and skipped. Dialect-specific quoting is
//! deliberately not modelled: the editor's content can be any dialect (the
//! source picker changes per parse), so this accepts the union of `'…'`,
//! `"…"`, and `` `…` `` — over-accepting a quote form costs at most an
//! unhighlighted comment, while under-accepting would paint live SQL as a
//! comment, which is the more misleading error.

use std::ops::Range;

use iced::advanced::text::highlighter::{self, Highlighter};
use iced::Font;

/// What [`SqlHighlighter`] emits: the one span kind it recognizes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Span {
    Comment,
}

/// Settings for [`SqlHighlighter`]. Empty: the highlighter has nothing to
/// configure, but the trait requires a `PartialEq + Clone` settings type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Settings;

/// Highlights SQL comments, line by line.
///
/// `iced` drives highlighters sequentially and rewinds them with
/// [`Highlighter::change_line`] when an edit invalidates the lines after it.
/// Block comments span lines, so the open/closed state *entering* each line is
/// recorded in `depth_at_line` and truncated on rewind — that is what lets a
/// line re-highlight correctly without re-scanning the document from the top.
#[derive(Debug)]
pub struct SqlHighlighter {
    /// Block-comment nesting depth entering line `i`. `depth_at_line[i]` is
    /// known once line `i` has been highlighted at least once.
    depth_at_line: Vec<usize>,
    /// Index of the next line to highlight.
    current: usize,
}

impl SqlHighlighter {
    /// Scan one line, returning its comment spans and the block-comment depth
    /// at the line's end.
    fn scan(line: &str, mut depth: usize) -> (Vec<(Range<usize>, Span)>, usize) {
        let bytes = line.as_bytes();
        let mut spans = Vec::new();
        let mut i = 0usize;
        // Start of the comment run currently open on this line, if any. A
        // block comment continuing from a previous line starts at column 0.
        let mut comment_start = (depth > 0).then_some(0usize);

        while i < bytes.len() {
            if depth > 0 {
                // Inside a block comment: only `*/` (close) and `/*` (nest)
                // matter — quotes have no meaning here.
                if bytes[i] == b'*' && bytes.get(i + 1) == Some(&b'/') {
                    depth -= 1;
                    i += 2;
                    if depth == 0 {
                        let start = comment_start.take().unwrap_or(0);
                        spans.push((start..i, Span::Comment));
                    }
                    continue;
                }
                if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'*') {
                    depth += 1;
                    i += 2;
                    continue;
                }
                i += 1;
                continue;
            }

            match bytes[i] {
                // Line comment: everything to end of line.
                b'-' if bytes.get(i + 1) == Some(&b'-') => {
                    spans.push((i..bytes.len(), Span::Comment));
                    return (spans, depth);
                }
                b'/' if bytes.get(i + 1) == Some(&b'*') => {
                    comment_start = Some(i);
                    depth += 1;
                    i += 2;
                }
                // Quoted region: skip it so a `--` inside cannot open a
                // comment. An unterminated quote runs to end of line, which
                // matches how the text looks to the reader mid-edit.
                q @ (b'\'' | b'"' | b'`') => {
                    i += 1;
                    while i < bytes.len() {
                        if bytes[i] == q {
                            // A doubled quote is an escaped quote, not the end.
                            if bytes.get(i + 1) == Some(&q) {
                                i += 2;
                                continue;
                            }
                            i += 1;
                            break;
                        }
                        i += 1;
                    }
                }
                _ => i += 1,
            }
        }

        // A block comment still open at end of line highlights to the end.
        if depth > 0 {
            let start = comment_start.unwrap_or(0);
            if start < bytes.len() {
                spans.push((start..bytes.len(), Span::Comment));
            }
        }
        (spans, depth)
    }
}

impl Highlighter for SqlHighlighter {
    type Settings = Settings;
    type Highlight = Span;
    type Iterator<'a> = std::vec::IntoIter<(Range<usize>, Span)>;

    fn new(_settings: &Self::Settings) -> Self {
        SqlHighlighter {
            depth_at_line: Vec::new(),
            current: 0,
        }
    }

    fn update(&mut self, _new_settings: &Self::Settings) {
        self.depth_at_line.clear();
        self.current = 0;
    }

    fn change_line(&mut self, line: usize) {
        // Everything from `line` on is stale: drop the recorded entry states
        // so they are recomputed as the lines are fed back in.
        self.depth_at_line.truncate(line);
        self.current = line;
    }

    fn highlight_line(&mut self, line: &str) -> Self::Iterator<'_> {
        let depth = self.depth_at_line.get(self.current).copied().unwrap_or(0);
        let (spans, next_depth) = Self::scan(line, depth);

        // Record the depth entering the *next* line.
        let next = self.current + 1;
        if self.depth_at_line.len() <= next {
            self.depth_at_line.resize(next + 1, 0);
        }
        self.depth_at_line[next] = next_depth;
        self.current = next;

        spans.into_iter()
    }

    fn current_line(&self) -> usize {
        self.current
    }
}

/// Render a [`Span`] as a text format.
///
/// Comments take the theme's dedicated `comment` hue rather than its dim
/// grey. That distinction is the whole point of the feature: dimmed grey on
/// grey differs only in lightness, and at code size two greys are genuinely
/// hard to tell apart — the green reads as "comment" at a glance, the way it
/// does in every other editor.
pub fn format(span: &Span, theme: &iced::Theme) -> highlighter::Format<Font> {
    match span {
        Span::Comment => highlighter::Format {
            color: Some(crate::theme::tokens(theme).comment),
            font: None,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Scan one standalone line (no block comment carried in).
    fn spans(line: &str) -> Vec<Range<usize>> {
        SqlHighlighter::scan(line, 0)
            .0
            .into_iter()
            .map(|(r, _)| r)
            .collect()
    }

    #[test]
    fn highlights_a_line_comment_to_end_of_line() {
        assert_eq!(spans("SELECT 1; -- pick one"), vec![10..21]);
        // A whole-line comment starts at column 0.
        assert_eq!(spans("-- header"), vec![0..9]);
        // No comment, no spans.
        assert!(spans("SELECT 1").is_empty());
    }

    /// The distinction that makes this worth lexing rather than string-
    /// searching: a `--` inside a literal is data, not a comment.
    #[test]
    fn ignores_dashes_inside_quotes() {
        assert!(spans("SELECT '-- not a comment'").is_empty());
        assert!(spans(r#"SELECT "-- not a comment""#).is_empty());
        assert!(spans("SELECT `-- not a comment`").is_empty());
        // …but a real comment after the literal still counts.
        assert_eq!(spans("SELECT '--' -- yes"), vec![12..18]);
        // A doubled quote escapes, so the literal continues past it.
        assert!(spans("SELECT 'it''s -- fine'").is_empty());
    }

    #[test]
    fn highlights_a_single_line_block_comment() {
        assert_eq!(spans("SELECT /* mid */ 1"), vec![7..16]);
    }

    /// Block comments span lines: the depth carried out of one line is the
    /// depth carried into the next, which is what `depth_at_line` stores.
    #[test]
    fn block_comment_spans_lines() {
        let (s1, d1) = SqlHighlighter::scan("SELECT /* start", 0);
        assert_eq!(
            s1.into_iter().map(|(r, _)| r).collect::<Vec<_>>(),
            vec![7..15]
        );
        assert_eq!(d1, 1);

        // A middle line is entirely comment.
        let (s2, d2) = SqlHighlighter::scan("still comment", d1);
        assert_eq!(
            s2.into_iter().map(|(r, _)| r).collect::<Vec<_>>(),
            vec![0..13]
        );
        assert_eq!(d2, 1);

        // The closing line highlights up to and including `*/`.
        let (s3, d3) = SqlHighlighter::scan("end */ SELECT 1", d2);
        assert_eq!(
            s3.into_iter().map(|(r, _)| r).collect::<Vec<_>>(),
            vec![0..6]
        );
        assert_eq!(d3, 0);
    }

    /// Nesting per the SQL standard: the first `*/` closes only the inner
    /// comment, so the outer one keeps going.
    #[test]
    fn block_comments_nest() {
        let (_, d) = SqlHighlighter::scan("/* outer /* inner */", 0);
        assert_eq!(d, 1, "inner close must not end the outer comment");
        let (_, d) = SqlHighlighter::scan("still in */", d);
        assert_eq!(d, 0);
    }

    /// Quote characters inside a block comment are not quotes — a stray
    /// apostrophe in prose must not swallow the rest of the comment.
    #[test]
    fn quotes_inside_a_block_comment_are_inert() {
        let (spans, depth) = SqlHighlighter::scan("/* it's fine */ SELECT 1", 0);
        assert_eq!(
            spans.into_iter().map(|(r, _)| r).collect::<Vec<_>>(),
            vec![0..15]
        );
        assert_eq!(depth, 0);
    }

    /// The rewind contract `iced` relies on: after `change_line(n)`, feeding
    /// line `n` again must reproduce the same spans it had before.
    #[test]
    fn rewinding_reproduces_the_same_spans() {
        let lines = ["SELECT 1, -- a", "/* b", "c */ 2"];
        let mut h = SqlHighlighter::new(&Settings);
        let first: Vec<Vec<Range<usize>>> = lines
            .iter()
            .map(|l| h.highlight_line(l).map(|(r, _)| r).collect())
            .collect();

        h.change_line(1);
        assert_eq!(h.current_line(), 1);
        let again: Vec<Vec<Range<usize>>> = lines[1..]
            .iter()
            .map(|l| h.highlight_line(l).map(|(r, _)| r).collect())
            .collect();
        assert_eq!(&first[1..], &again[..]);
    }

    /// Multi-byte text must not panic or split a character: ranges are byte
    /// offsets, and a Japanese comment is a realistic input here.
    #[test]
    fn handles_multibyte_text() {
        let line = "SELECT 名前 FROM 社員; -- 日本語コメント";
        let s = spans(line);
        assert_eq!(s.len(), 1);
        let r = s[0].clone();
        // The range must land on character boundaries and cover the comment.
        assert!(line.is_char_boundary(r.start) && line.is_char_boundary(r.end));
        assert_eq!(&line[r], "-- 日本語コメント");
    }
}
