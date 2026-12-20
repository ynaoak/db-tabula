//! SQL pretty-printing.
//!
//! A thin wrapper over the [`sqlformat`] crate. Formatting is purely textual —
//! it does not parse against a dialect or consult a database — so it works
//! offline on any statement, including one this tool could not otherwise
//! parse.
//!
//! It lives in the shared core rather than in the CLI, where it started,
//! because all three front ends want it: the CLI's `format` command and
//! `csv --pretty`, the desktop studio, and the browser's SQL pane. `sqlformat`
//! is pure Rust with no I/O, so it compiles to wasm32 unchanged.

use sqlformat::{FormatOptions, Indent, QueryParams};

/// Pretty-print `sql` with `indent` spaces per level. When `uppercase`, SQL
/// keywords are upper-cased; otherwise their case is preserved.
pub fn pretty(sql: &str, indent: u8, uppercase: bool) -> String {
    let options = FormatOptions {
        indent: Indent::Spaces(indent),
        uppercase: Some(uppercase),
        lines_between_queries: 1,
        ..FormatOptions::default()
    };
    sqlformat::format(sql, &QueryParams::None, &options)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn breaks_a_statement_onto_multiple_lines() {
        let out = pretty("select a, b from t where a = 1 and b = 2", 2, true);
        assert!(out.contains("SELECT"));
        assert!(out.contains("FROM"));
        assert!(out.contains("WHERE"));
        // Reformatting introduces newlines for clauses.
        assert!(out.lines().count() > 1);
    }

    #[test]
    fn is_idempotent() {
        let once = pretty("insert into t (a,b) values (1,2);", 2, true);
        let twice = pretty(&once, 2, true);
        assert_eq!(once, twice);
    }

    #[test]
    fn preserves_keyword_case_when_not_uppercasing() {
        let out = pretty("select 1", 2, false);
        assert!(out.contains("select"));
        assert!(!out.contains("SELECT"));
    }
}
