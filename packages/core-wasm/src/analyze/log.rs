//! Query-log parsing: turn raw log text into a flat [`Vec<LogEntry>`].
//!
//! Three input shapes are auto-detected **per-entry** (mixed logs — e.g. a
//! MySQL slow log with a stray plain `;`-terminated statement pasted in — are
//! tolerated):
//!
//! 1. **MySQL slow query log.** A run of `#`-prefixed header lines (`# Time:
//!    ...`, `# User@Host: ...`, `# Query_time: 1.234567  Lock_time: ...`)
//!    followed by the SQL statement itself, which may span multiple lines and
//!    is terminated by a line ending in `;`. `Query_time` (seconds) is
//!    converted to milliseconds. Administrative lines that MySQL interleaves
//!    before the real statement — `SET timestamp=...;` and `USE db;` — are
//!    skipped rather than treated as the statement.
//! 2. **PostgreSQL log lines** produced by `log_min_duration_statement` (or
//!    similar): a single line containing `duration: <N> ms  statement: <sql>`
//!    or the prepared-statement form `duration: <N> ms  execute <name>:
//!    <sql>`. Each such line is a complete entry (this format is not treated
//!    as spanning multiple lines).
//! 3. **Plain SQL script**: anything that isn't recognised as (1) or (2) is
//!    buffered and split into statements on `;`, honouring single/double
//!    quoted strings, `--` line comments and `/* */` block comments so that a
//!    semicolon inside a string literal or comment doesn't split a statement.
//!    These entries have no `duration_ms`.
//!
//! The detection heuristic is intentionally simple: a line starting with `#`
//! switches into "building a MySQL entry" mode; a line matching the
//! `duration: ... ms` pattern (outside of that mode) is parsed as a
//! standalone Postgres entry; everything else accumulates as plain SQL text,
//! flushed at the very end. Real-world logs are noisy — anything that doesn't
//! fit (an unterminated MySQL statement at EOF, a `duration:` line with no
//! recognisable `statement:`/`execute ...:` suffix, etc.) is silently
//! dropped rather than surfaced as an error. Because log-formatted entries
//! are emitted as they're recognised and plain-SQL entries are only flushed
//! once at the end, overall entry order is preserved *within* a format but
//! not necessarily across formats in a mixed log — harmless for digesting,
//! since grouping doesn't depend on order.

use serde::{Deserialize, Serialize};

/// A single parsed statement, with its duration when the source log recorded
/// one (plain SQL scripts never carry a duration).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LogEntry {
    pub sql: String,
    pub duration_ms: Option<f64>,
}

/// Parse a query log (MySQL slow log / Postgres log / plain SQL script, or a
/// mix) into a flat list of entries. See the module docs for the exact
/// heuristics.
pub fn parse_log(text: &str) -> Vec<LogEntry> {
    let mut entries = Vec::new();

    // State for an in-progress MySQL slow-log entry.
    let mut mysql_pending = false;
    let mut mysql_duration_ms: Option<f64> = None;
    let mut mysql_buf = String::new();

    // Everything that isn't recognised as MySQL-slow-log or Postgres-log
    // syntax is accumulated here and split into statements at the end.
    let mut plain_buf = String::new();

    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }

        if trimmed.starts_with('#') {
            mysql_pending = true;
            if let Some(secs) = extract_float_after(trimmed, "Query_time:") {
                mysql_duration_ms = Some(secs * 1000.0);
            }
            continue;
        }

        if mysql_pending {
            let upper = trimmed.to_ascii_uppercase();
            if upper.starts_with("SET TIMESTAMP") || upper.starts_with("USE ") {
                // Administrative line preceding the real statement — skip it,
                // but stay in "pending" mode.
                continue;
            }
            if !mysql_buf.is_empty() {
                mysql_buf.push(' ');
            }
            mysql_buf.push_str(trimmed);
            if trimmed.ends_with(';') {
                let mut sql = mysql_buf.clone();
                sql.pop(); // drop the trailing `;`
                let sql = sql.trim().to_string();
                if !sql.is_empty() {
                    entries.push(LogEntry {
                        sql,
                        duration_ms: mysql_duration_ms,
                    });
                }
                mysql_buf.clear();
                mysql_duration_ms = None;
                mysql_pending = false;
            }
            continue;
        }

        if let Some((duration_ms, sql)) = try_parse_pg_line(trimmed) {
            entries.push(LogEntry {
                sql,
                duration_ms: Some(duration_ms),
            });
            continue;
        }

        plain_buf.push_str(line);
        plain_buf.push('\n');
    }

    // An unterminated MySQL entry at EOF (no trailing `;` ever seen) is
    // dropped silently, per the module's "noisy logs are fine" contract.

    for sql in split_sql_statements(&plain_buf) {
        entries.push(LogEntry {
            sql,
            duration_ms: None,
        });
    }

    entries
}

/// Find `label` in `line` and parse the run of `[0-9.]` characters that
/// immediately follows (skipping intervening spaces) as an `f64`.
fn extract_float_after(line: &str, label: &str) -> Option<f64> {
    let idx = line.find(label)?;
    let rest = line[idx + label.len()..].trim_start();
    let end = rest
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(rest.len());
    if end == 0 {
        return None;
    }
    rest[..end].parse::<f64>().ok()
}

/// Recognise a Postgres `duration: <N> ms  statement: <sql>` or
/// `duration: <N> ms  execute <name>: <sql>` log line. Returns
/// `(duration_ms, sql)` on a match.
fn try_parse_pg_line(line: &str) -> Option<(f64, String)> {
    const LABEL: &str = "duration:";
    let idx = line.find(LABEL)?;
    let after = line[idx + LABEL.len()..].trim_start();
    let end = after
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(after.len());
    if end == 0 {
        return None;
    }
    let duration_ms: f64 = after[..end].parse().ok()?;
    let rest = &after[end..];

    if let Some(si) = rest.find("statement:") {
        let sql = rest[si + "statement:".len()..].trim().to_string();
        if !sql.is_empty() {
            return Some((duration_ms, sql));
        }
        return None;
    }

    if let Some(ei) = rest.find("execute ") {
        let after_exec = &rest[ei + "execute ".len()..];
        let colon = after_exec.find(':')?;
        let sql = after_exec[colon + 1..].trim().to_string();
        if !sql.is_empty() {
            return Some((duration_ms, sql));
        }
    }

    None
}

/// Split `text` into statements on `;`, respecting single/double-quoted
/// strings (with `''`/`\'` escapes inside single quotes), `--` line comments
/// and `/* */` block comments. Empty statements (blank lines, trailing
/// semicolons) are dropped.
pub(crate) fn split_sql_statements(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let n = chars.len();
    let mut stmts = Vec::new();
    let mut buf = String::new();
    let mut i = 0;

    while i < n {
        let c = chars[i];
        match c {
            '\'' | '"' => {
                let quote = c;
                buf.push(c);
                i += 1;
                while i < n {
                    let cur = chars[i];
                    if quote == '\'' && cur == '\\' && i + 1 < n {
                        buf.push(cur);
                        buf.push(chars[i + 1]);
                        i += 2;
                        continue;
                    }
                    buf.push(cur);
                    if cur == quote {
                        if i + 1 < n && chars[i + 1] == quote {
                            buf.push(chars[i + 1]);
                            i += 2;
                            continue;
                        }
                        i += 1;
                        break;
                    }
                    i += 1;
                }
                continue;
            }
            '-' if i + 1 < n && chars[i + 1] == '-' => {
                while i < n && chars[i] != '\n' {
                    i += 1;
                }
                continue;
            }
            '/' if i + 1 < n && chars[i + 1] == '*' => {
                i += 2;
                while i + 1 < n && !(chars[i] == '*' && chars[i + 1] == '/') {
                    i += 1;
                }
                i = (i + 2).min(n);
                continue;
            }
            ';' => {
                let stmt = buf.trim().to_string();
                if !stmt.is_empty() {
                    stmts.push(stmt);
                }
                buf.clear();
                i += 1;
                continue;
            }
            _ => {
                buf.push(c);
                i += 1;
            }
        }
    }

    let stmt = buf.trim().to_string();
    if !stmt.is_empty() {
        stmts.push(stmt);
    }
    stmts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mysql_slow_log_multi_entry() {
        let log = "\
# Time: 2024-01-01T00:00:00.000000Z
# User@Host: root[root] @ localhost []
# Query_time: 1.234567  Lock_time: 0.000123 Rows_sent: 1  Rows_examined: 10
SET timestamp=1704067200;
SELECT * FROM users WHERE id = 1;
# Time: 2024-01-01T00:00:01.000000Z
# Query_time: 0.000456  Lock_time: 0.000012 Rows_sent: 1  Rows_examined: 1
USE mydb;
SELECT *
FROM orders
WHERE user_id = 1;
";
        let entries = parse_log(log);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].sql, "SELECT * FROM users WHERE id = 1");
        assert_eq!(entries[0].duration_ms, Some(1234.567));
        assert_eq!(entries[1].sql, "SELECT * FROM orders WHERE user_id = 1");
        assert_eq!(entries[1].duration_ms, Some(0.456));
    }

    #[test]
    fn mysql_slow_log_skips_set_timestamp_and_use() {
        let log = "\
# Query_time: 2.000000  Lock_time: 0.000000 Rows_sent: 0  Rows_examined: 0
SET timestamp=1700000000;
USE some_db;
DELETE FROM sessions WHERE expired = 1;
";
        let entries = parse_log(log);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].sql, "DELETE FROM sessions WHERE expired = 1");
        assert_eq!(entries[0].duration_ms, Some(2000.0));
    }

    #[test]
    fn mysql_slow_log_unterminated_entry_is_dropped() {
        let log = "\
# Query_time: 1.0  Lock_time: 0.0 Rows_sent: 0  Rows_examined: 0
SELECT * FROM t WHERE 1=1
";
        let entries = parse_log(log);
        assert!(entries.is_empty());
    }

    #[test]
    fn pg_duration_statement_form() {
        let log = "2024-01-01 00:00:00 UTC [123]: LOG:  duration: 12.345 ms  statement: SELECT * FROM foo WHERE id = 1";
        let entries = parse_log(log);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].sql, "SELECT * FROM foo WHERE id = 1");
        assert_eq!(entries[0].duration_ms, Some(12.345));
    }

    #[test]
    fn pg_duration_execute_form() {
        let log = "2024-01-01 00:00:00 UTC [123]: LOG:  duration: 0.5 ms  execute <unnamed>: SELECT * FROM foo WHERE id = $1";
        let entries = parse_log(log);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].sql, "SELECT * FROM foo WHERE id = $1");
        assert_eq!(entries[0].duration_ms, Some(0.5));
    }

    #[test]
    fn pg_duration_named_execute_form() {
        let log = "LOG:  duration: 3.2 ms  execute S_1: SELECT id FROM bar";
        let entries = parse_log(log);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].sql, "SELECT id FROM bar");
        assert_eq!(entries[0].duration_ms, Some(3.2));
    }

    #[test]
    fn plain_script_split_on_semicolons() {
        let script = "SELECT 1; SELECT 2;\nSELECT 3";
        let entries = parse_log(script);
        assert_eq!(entries.len(), 3);
        assert_eq!(entries[0].sql, "SELECT 1");
        assert_eq!(entries[1].sql, "SELECT 2");
        assert_eq!(entries[2].sql, "SELECT 3");
        assert!(entries.iter().all(|e| e.duration_ms.is_none()));
    }

    #[test]
    fn plain_script_respects_quoted_semicolons_and_comments() {
        let script = "SELECT 'a;b' AS x; -- trailing comment; not a split\nSELECT \"weird;name\" FROM t; /* block ; comment */ SELECT 2;";
        let entries = parse_log(script);
        assert_eq!(entries.len(), 3);
        assert_eq!(entries[0].sql, "SELECT 'a;b' AS x");
        assert_eq!(entries[1].sql, "SELECT \"weird;name\" FROM t");
        assert_eq!(entries[2].sql, "SELECT 2");
    }

    #[test]
    fn mixed_log_formats_tolerated() {
        let log = "\
# Query_time: 1.0  Lock_time: 0.0 Rows_sent: 0  Rows_examined: 0
SELECT * FROM a;
LOG:  duration: 2.0 ms  statement: SELECT * FROM b
SELECT * FROM c;
";
        let entries = parse_log(log);
        assert_eq!(entries.len(), 3);
        let sqls: Vec<&str> = entries.iter().map(|e| e.sql.as_str()).collect();
        assert!(sqls.contains(&"SELECT * FROM a"));
        assert!(sqls.contains(&"SELECT * FROM b"));
        assert!(sqls.contains(&"SELECT * FROM c"));
    }

    #[test]
    fn empty_input_yields_no_entries() {
        assert!(parse_log("").is_empty());
        assert!(parse_log("   \n\n  ").is_empty());
    }
}
