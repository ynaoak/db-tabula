//! Monospace display-width heuristics shared by the results grid and the ER
//! diagram: East Asian wide/fullwidth glyphs occupy two columns in a
//! monospace font, so sizing and truncation by `chars().count()` under-counts
//! CJK text and lets it overflow its cell or node.

/// Display columns a character occupies in a monospace font: 2 for East
/// Asian wide/fullwidth ranges (CJK, kana, hangul, fullwidth forms), else 1.
/// A coarse heuristic, but enough to size cells so CJK text doesn't overflow.
pub fn char_cols(c: char) -> usize {
    let cp = c as u32;
    let wide = matches!(
        cp,
        0x1100..=0x115F      // Hangul Jamo
        | 0x2E80..=0xA4CF    // CJK radicals … Yi
        | 0xAC00..=0xD7A3    // Hangul syllables
        | 0xF900..=0xFAFF    // CJK compatibility ideographs
        | 0xFF00..=0xFF60    // Fullwidth forms
        | 0xFFE0..=0xFFE6    // Fullwidth signs
        | 0x20000..=0x3FFFD  // CJK extensions
    );
    if wide {
        2
    } else {
        1
    }
}

/// Display width of a string, in monospace columns.
pub fn display_cols(s: &str) -> usize {
    s.chars().map(char_cols).sum()
}

/// Truncate `s` to at most `max` display columns, appending `…` when cut
/// (the ellipsis itself counts as one of the `max` columns).
pub fn truncate_cols(s: &str, max: usize) -> String {
    if display_cols(s) <= max {
        return s.to_string();
    }
    let mut out = String::new();
    let mut cols = 0;
    for c in s.chars() {
        let w = char_cols(c);
        if cols + w > max.saturating_sub(1) {
            break;
        }
        out.push(c);
        cols += w;
    }
    out.push('…');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ascii_is_one_column_each() {
        assert_eq!(display_cols("hello"), 5);
    }

    #[test]
    fn cjk_is_two_columns_each() {
        assert_eq!(display_cols("日本語"), 6);
        assert_eq!(display_cols("ユーザー"), 8);
    }

    #[test]
    fn truncate_counts_display_columns() {
        // 8 columns of CJK truncated to 5: 2 glyphs (4 cols) + ellipsis.
        assert_eq!(truncate_cols("日本語です", 5), "日本…");
        assert_eq!(truncate_cols("short", 10), "short");
    }
}
