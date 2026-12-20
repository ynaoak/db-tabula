//! Split a SQL script into its top-level statements — psql-style batch
//! execution for `query -f file.sql`.
//!
//! Splitting on `;` naively breaks on semicolons inside string literals,
//! quoted identifiers, and comments, so this is a small lexer that tracks
//! exactly that state and nothing more. It never rewrites text: each returned
//! statement is a verbatim slice of the input (trimmed), so nothing the
//! driver sees is normalized, and a script the lexer cannot fully understand
//! still splits conservatively (an unterminated quote swallows the rest of
//! the input into one statement rather than mis-splitting inside it).
//!
//! Which quoting forms exist depends on the dialect, and honoring a form a
//! dialect does not have would *cause* mis-splits (e.g. treating `[` as a
//! quote opener in PostgreSQL would swallow an array subscript). The rules
//! per [`Dialect`]:
//!
//! - `'…'` strings and `"…"` identifiers: every dialect. `''`/`""` doubling
//!   is the escape.
//! - Backslash escapes inside `'…'`: MySQL (its default mode treats `\'` as
//!   an escaped quote, so a standard lexer would end the string early).
//! - `` `…` `` identifiers: MySQL, SQLite, BigQuery, Spanner.
//! - `[…]` identifiers: SQL Server and SQLite (which accepts both).
//! - `$tag$ … $tag$` dollar quoting: PostgreSQL.
//! - `--` line comments and `/* … */` block comments (nested per SQL
//!   standard): every dialect.
//! - A line holding only `GO` ends a batch: SQL Server.
//!
//! On top of quoting, a routine definition (`CREATE TRIGGER`, `PROCEDURE`,
//! `FUNCTION`, `EVENT`) keeps the semicolons inside its body — see [`body`].

mod body;

use crate::model::Dialect;
use body::Body;

/// Quoting capabilities of one dialect, derived from [`Dialect`].
struct Caps {
    backslash_in_strings: bool,
    backticks: bool,
    brackets: bool,
    dollar_quotes: bool,
}

fn caps(dialect: Dialect) -> Caps {
    Caps {
        backslash_in_strings: matches!(dialect, Dialect::MySql),
        backticks: matches!(
            dialect,
            Dialect::MySql | Dialect::Sqlite | Dialect::BigQuery | Dialect::Spanner
        ),
        brackets: matches!(dialect, Dialect::SqlServer | Dialect::Sqlite),
        dollar_quotes: matches!(dialect, Dialect::Postgres),
    }
}

/// Split `sql` into top-level statements for `dialect`, dropping empty ones
/// (a trailing `;`, or `;;`). Statements come back trimmed but otherwise
/// verbatim — comments between statements stay attached to the statement
/// that follows the semicolon they precede.
///
/// A routine definition keeps its body's semicolons (see [`body`]), and on
/// SQL Server a line holding only `GO` ends a batch the way `sqlcmd` reads it.
pub fn split_statements(sql: &str, dialect: Dialect) -> Vec<String> {
    scan(sql, dialect).statements
}

/// One lexing pass over a script.
struct Scan {
    statements: Vec<String>,
    /// The text after the last statement that was explicitly terminated, or
    /// `None` if none was.
    tail: Option<String>,
}

fn scan(sql: &str, dialect: Dialect) -> Scan {
    let caps = caps(dialect);
    let server = matches!(dialect, Dialect::SqlServer);
    let chars: Vec<char> = sql.chars().collect();
    let mut statements = Vec::new();
    let mut start = 0usize; // index into `chars` where the current stmt began
    let mut terminated = None;
    let mut body = Body::new();
    let mut i = 0usize;

    let push = |statements: &mut Vec<String>, from: usize, to: usize| {
        let text: String = chars[from..to].iter().collect();
        let trimmed = text.trim();
        // A segment that is only comments/whitespace (a trailing `-- done`,
        // say) is not a statement — executing it is at best a no-op and at
        // worst a backend-dependent parse error.
        if !trimmed.is_empty() && has_content(trimmed) {
            statements.push(trimmed.to_string());
        }
    };

    while i < chars.len() {
        let c = chars[i];
        match c {
            ';' if body.ends_at_semicolon() => {
                push(&mut statements, start, i);
                i += 1;
                start = i;
                terminated = Some(i);
                body = Body::new();
            }
            '\'' => i = skip_quoted(&chars, i, '\'', caps.backslash_in_strings),
            '"' => i = skip_quoted(&chars, i, '"', false),
            '`' if caps.backticks => i = skip_quoted(&chars, i, '`', false),
            '[' if caps.brackets => {
                // `]]` doubling is SQL Server's escape; `skip_quoted` handles
                // it via the "doubled closer" rule with `]` as the closer.
                i = skip_bracketed(&chars, i);
            }
            '$' if caps.dollar_quotes => i = skip_dollar_quoted(&chars, i),
            '-' if chars.get(i + 1) == Some(&'-') => {
                while i < chars.len() && chars[i] != '\n' {
                    i += 1;
                }
            }
            '/' if chars.get(i + 1) == Some(&'*') => i = skip_block_comment(&chars, i),
            c if c.is_alphabetic() || c == '_' => {
                let end = word_end(&chars, i);
                let word: String = chars[i..end]
                    .iter()
                    .collect::<String>()
                    .to_ascii_uppercase();
                if server && word == "GO" {
                    if let Some(line_end) = go_line(&chars, i, end) {
                        push(&mut statements, start, i);
                        i = line_end;
                        start = i;
                        terminated = Some(i);
                        body = Body::new();
                        continue;
                    }
                }
                let qualified = i > 0 && matches!(chars[i - 1], '.' | '@' | '#' | ':');
                i = end;
                if !qualified {
                    let next = peek_word(&chars, end);
                    let next_word = next.as_ref().map(|(w, _)| w.as_str());
                    if body.word(&word, next_word, server) {
                        if let Some((_, after)) = next {
                            i = after;
                        }
                    }
                }
            }
            _ => i += 1,
        }
    }
    push(&mut statements, start, chars.len());
    Scan {
        statements,
        tail: terminated.map(|t| chars[t..].iter().collect()),
    }
}

/// The index just past the identifier-like word starting at `chars[from]`.
fn word_end(chars: &[char], from: usize) -> usize {
    let mut i = from;
    while i < chars.len() && (chars[i].is_alphanumeric() || chars[i] == '_') {
        i += 1;
    }
    i
}

/// The next word after `chars[from]`, skipping whitespace, upper-cased, with
/// the index just past it.
fn peek_word(chars: &[char], from: usize) -> Option<(String, usize)> {
    let mut i = from;
    while i < chars.len() && chars[i].is_whitespace() {
        i += 1;
    }
    let c = *chars.get(i)?;
    if !(c.is_alphabetic() || c == '_') {
        return None;
    }
    let end = word_end(chars, i);
    Some((
        chars[i..end]
            .iter()
            .collect::<String>()
            .to_ascii_uppercase(),
        end,
    ))
}

/// If the `GO` at `chars[word..end]` stands alone on its line (a trailing
/// `--` comment allowed), the index just past that line.
fn go_line(chars: &[char], word: usize, end: usize) -> Option<usize> {
    let mut b = word;
    while b > 0 && chars[b - 1] != '\n' {
        if !chars[b - 1].is_whitespace() {
            return None;
        }
        b -= 1;
    }
    let mut i = end;
    while i < chars.len() && chars[i] != '\n' {
        if chars[i] == '-' && chars.get(i + 1) == Some(&'-') {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
            break;
        }
        if !chars[i].is_whitespace() {
            return None;
        }
        i += 1;
    }
    Some((i + 1).min(chars.len()))
}

/// Skip a quote-delimited region opened at `chars[open]`. Handles the
/// doubled-quote escape (`''`) and, when `backslash` is set, `\x` escapes.
/// An unterminated region runs to the end of input (conservative: better to
/// under-split than to split inside a string).
fn skip_quoted(chars: &[char], open: usize, quote: char, backslash: bool) -> usize {
    let mut i = open + 1;
    while i < chars.len() {
        let c = chars[i];
        if backslash && c == '\\' {
            i += 2;
            continue;
        }
        if c == quote {
            if chars.get(i + 1) == Some(&quote) {
                i += 2; // doubled quote — an escaped quote, not the end
                continue;
            }
            return i + 1;
        }
        i += 1;
    }
    i
}

/// Skip a `[…]` bracketed identifier opened at `chars[open]`, honoring the
/// `]]` doubling escape.
fn skip_bracketed(chars: &[char], open: usize) -> usize {
    let mut i = open + 1;
    while i < chars.len() {
        if chars[i] == ']' {
            if chars.get(i + 1) == Some(&']') {
                i += 2;
                continue;
            }
            return i + 1;
        }
        i += 1;
    }
    i
}

/// Skip a PostgreSQL dollar-quoted string (`$$…$$` or `$tag$…$tag$`) opened
/// at `chars[open]`. If `chars[open]` does not actually start a dollar quote
/// (e.g. the `$1` of a bind parameter, or `a$b` in an identifier), advance
/// one char and let normal lexing continue.
fn skip_dollar_quoted(chars: &[char], open: usize) -> usize {
    // A dollar-quote opener is `$` + zero or more identifier chars + `$`.
    let mut j = open + 1;
    while j < chars.len() && (chars[j].is_alphanumeric() || chars[j] == '_') {
        j += 1;
    }
    if chars.get(j) != Some(&'$') {
        return open + 1; // not an opener (a $1 placeholder, etc.)
    }
    let tag: Vec<char> = chars[open..=j].to_vec(); // e.g. ['$','t','a','g','$']
    let mut i = j + 1;
    while i + tag.len() <= chars.len() {
        if chars[i..i + tag.len()] == tag[..] {
            return i + tag.len();
        }
        i += 1;
    }
    chars.len()
}

/// Skip a `/* … */` block comment opened at `chars[open]`, honoring nesting
/// (the SQL standard nests block comments; PostgreSQL and most engines
/// follow it, and for engines that do not, a nested opener inside a comment
/// is overwhelmingly a commented-out comment — under-splitting is the safe
/// direction either way).
fn skip_block_comment(chars: &[char], open: usize) -> usize {
    let mut depth = 0usize;
    let mut i = open;
    while i < chars.len() {
        if chars[i] == '/' && chars.get(i + 1) == Some(&'*') {
            depth += 1;
            i += 2;
        } else if chars[i] == '*' && chars.get(i + 1) == Some(&'/') {
            depth -= 1;
            i += 2;
            if depth == 0 {
                return i;
            }
        } else {
            i += 1;
        }
    }
    i
}

/// True if `sql` is a *complete* input: its last top-level significant
/// content is terminated by a `;`. The REPL uses this to decide between
/// executing the buffer and prompting for a continuation line — exactly
/// psql's rule (`SELECT 1` + Enter keeps reading; `SELECT 1;` executes).
///
/// The same lexer as [`split_statements`] drives this, so a `;` inside a
/// string, quoted identifier, dollar quote, or comment does not count, and
/// an unterminated quote makes the input incomplete (the string is still
/// open, so more lines are exactly what's needed). Likewise a routine whose
/// `BEGIN … END` body is still open keeps reading, and on SQL Server a `GO`
/// line completes the input just as a `;` does.
pub fn is_complete(sql: &str, dialect: Dialect) -> bool {
    match scan(sql, dialect).tail {
        Some(tail) => !has_content(&tail),
        None => false, // nothing terminated yet
    }
}

/// True if `text` contains anything besides whitespace and comments — i.e.
/// something a database could actually execute. Quote handling is not needed
/// here: a quote character is itself content.
fn has_content(text: &str) -> bool {
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0usize;
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() {
            i += 1;
        } else if c == '-' && chars.get(i + 1) == Some(&'-') {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
        } else if c == '/' && chars.get(i + 1) == Some(&'*') {
            i = skip_block_comment(&chars, i);
        } else {
            return true;
        }
    }
    false
}

/// True if `statement` is transaction control (`BEGIN`, `START TRANSACTION`,
/// `COMMIT`, `ROLLBACK`, `SAVEPOINT`, `RELEASE`, `END`). Batch execution
/// runs each statement through a connection *pool*, where consecutive
/// statements may land on different connections — a `BEGIN` on one and its
/// `COMMIT` on another would silently not be a transaction at all, so the
/// caller refuses such scripts instead of corrupting their semantics.
pub fn is_transaction_control(statement: &str) -> bool {
    let first = statement
        .split_whitespace()
        .next()
        .unwrap_or("")
        .trim_end_matches(';')
        .to_ascii_uppercase();
    matches!(
        first.as_str(),
        "BEGIN" | "START" | "COMMIT" | "ROLLBACK" | "SAVEPOINT" | "RELEASE" | "END"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn split_pg(sql: &str) -> Vec<String> {
        split_statements(sql, Dialect::Postgres)
    }

    #[test]
    fn splits_plain_statements_and_drops_empties() {
        assert_eq!(
            split_pg("SELECT 1; SELECT 2;"),
            vec!["SELECT 1", "SELECT 2"]
        );
        assert_eq!(split_pg("SELECT 1;;  ;"), vec!["SELECT 1"]);
        assert_eq!(split_pg("SELECT 1"), vec!["SELECT 1"]);
        assert!(split_pg("   ").is_empty());
    }

    #[test]
    fn semicolons_inside_strings_and_identifiers_do_not_split() {
        assert_eq!(split_pg("SELECT 'a;b'; SELECT 1").len(), 2);
        assert_eq!(split_pg("SELECT 'a;b'")[0], "SELECT 'a;b'");
        assert_eq!(split_pg(r#"SELECT ";" FROM "t;x""#).len(), 1);
        // Doubled-quote escape: the string is `a';b`, not two statements.
        assert_eq!(split_pg("SELECT 'a'';b'").len(), 1);
    }

    #[test]
    fn semicolons_inside_comments_do_not_split() {
        assert_eq!(split_pg("SELECT 1 -- one; two\n; SELECT 2").len(), 2);
        assert_eq!(split_pg("SELECT 1 /* a;b */; SELECT 2").len(), 2);
        // Nested block comment.
        assert_eq!(split_pg("SELECT 1 /* x /* ; */ ; */; SELECT 2").len(), 2);
    }

    #[test]
    fn dollar_quoting_is_postgres_only() {
        let f = "CREATE FUNCTION f() RETURNS int AS $$ SELECT 1; $$ LANGUAGE sql; SELECT 2";
        assert_eq!(split_pg(f).len(), 2);
        let tagged = "SELECT $tag$ a;b $tag$; SELECT 2";
        assert_eq!(split_pg(tagged).len(), 2);
        // A bind placeholder `$1` is not a dollar-quote opener.
        assert_eq!(split_pg("SELECT $1; SELECT $2").len(), 2);
        // In MySQL `$$` has no meaning — the `;` inside splits.
        assert_eq!(
            split_statements("SELECT '$$'; SELECT 1", Dialect::MySql).len(),
            2
        );
    }

    #[test]
    fn backticks_and_brackets_follow_the_dialect() {
        assert_eq!(
            split_statements("SELECT `a;b`; SELECT 1", Dialect::MySql).len(),
            2
        );
        assert_eq!(
            split_statements("SELECT [a;b]; SELECT 1", Dialect::SqlServer).len(),
            2
        );
        // `]]` doubling inside a bracketed identifier.
        assert_eq!(
            split_statements("SELECT [a]];b]; SELECT 1", Dialect::SqlServer).len(),
            2
        );
        // PostgreSQL: `[` is an array subscript, never a quote — must not
        // swallow the rest of the script.
        assert_eq!(split_pg("SELECT a[1]; SELECT 2").len(), 2);
    }

    #[test]
    fn mysql_backslash_escape_does_not_end_the_string_early() {
        // In MySQL, \' is an escaped quote: the string is `a';b`.
        assert_eq!(
            split_statements(r"SELECT 'a\';b'; SELECT 1", Dialect::MySql).len(),
            2
        );
        // In PostgreSQL (standard strings), backslash is literal: the same
        // text closes the string at the second quote.
        assert_eq!(split_pg(r"SELECT 'a\'; SELECT 1").len(), 2);
    }

    #[test]
    fn unterminated_quote_swallows_the_rest_conservatively() {
        // Better one over-long statement than a split inside a string.
        assert_eq!(split_pg("SELECT 'oops; SELECT 2").len(), 1);
    }

    #[test]
    fn statements_come_back_verbatim() {
        let sql = "INSERT INTO t VALUES (1,'a;b');\n-- keep\nSELECT *\nFROM t;";
        let stmts = split_pg(sql);
        assert_eq!(stmts[0], "INSERT INTO t VALUES (1,'a;b')");
        assert_eq!(stmts[1], "-- keep\nSELECT *\nFROM t");
    }

    /// A comment-only segment is not a statement: a trailing `-- done` after
    /// the last `;` must be dropped, and comment-only input must split to
    /// nothing (so the caller can say "no statements" instead of executing a
    /// comment, which is a backend-dependent error or silent no-op).
    #[test]
    fn comment_only_segments_are_not_statements() {
        assert_eq!(split_pg("SELECT 1; -- done"), vec!["SELECT 1"]);
        assert_eq!(split_pg("SELECT 1; /* trailing */"), vec!["SELECT 1"]);
        assert!(split_pg("-- only\n/* comments */").is_empty());
        // But a comment *before* a statement stays attached, verbatim.
        assert_eq!(split_pg("-- keep\nSELECT 1"), vec!["-- keep\nSELECT 1"]);
    }

    /// The REPL's continue-or-execute rule.
    #[test]
    fn is_complete_follows_psql_semantics() {
        let c = |s: &str| is_complete(s, Dialect::Postgres);
        assert!(c("SELECT 1;"));
        assert!(c("SELECT 1; "));
        assert!(c("SELECT 1;\n-- trailing comment"));
        assert!(c("SELECT 1; SELECT 2;"));
        // No terminator yet — keep reading.
        assert!(!c("SELECT 1"));
        assert!(!c("SELECT 1; SELECT 2"));
        assert!(!c(""));
        // The `;` is inside a string / comment — still open.
        assert!(!c("SELECT 'a;"));
        assert!(!c("SELECT 'a;b'"));
        assert!(!c("SELECT 1 /* ; */"));
        assert!(!c("SELECT $tag$ x; $tag$"));
        // Unterminated dollar quote swallows the `;`.
        assert!(!c("SELECT $$ x;"));
        // MySQL: `\'` keeps the string open past the quote.
        assert!(!is_complete(r"SELECT 'a\';", Dialect::MySql));
        assert!(is_complete(r"SELECT 'a\'b';", Dialect::MySql));
    }

    #[test]
    fn a_trigger_body_stays_one_statement() {
        let sql = "CREATE TRIGGER t AFTER INSERT ON a FOR EACH ROW\nBEGIN\n  \
                   UPDATE b SET n = n + 1;\n  INSERT INTO log VALUES (NEW.id);\nEND;\n\
                   SELECT 1;";
        for dialect in [Dialect::Sqlite, Dialect::MySql] {
            let stmts = split_statements(sql, dialect);
            assert_eq!(stmts.len(), 2, "{dialect:?}: {stmts:?}");
            assert!(stmts[0].ends_with("END"), "{dialect:?}");
            assert_eq!(stmts[1], "SELECT 1");
        }
    }

    #[test]
    fn nested_blocks_and_mysql_control_flow_balance() {
        let sql = "CREATE DEFINER=`root`@`localhost` PROCEDURE p()\n\
                   BEGIN\n\
                     DECLARE x INT DEFAULT 0;\n\
                     lbl: LOOP\n\
                       IF x > 3 THEN LEAVE lbl; END IF;\n\
                       SET x = CASE WHEN x > 1 THEN x + 2 ELSE x + 1 END;\n\
                     END LOOP lbl;\n\
                     CASE x WHEN 4 THEN SELECT 'four'; ELSE BEGIN SELECT 'other'; END; END CASE;\n\
                     WHILE x > 0 DO SET x = x - 1; END WHILE;\n\
                   END;\n\
                   CALL p();";
        let stmts = split_statements(sql, Dialect::MySql);
        assert_eq!(stmts.len(), 2, "{stmts:?}");
        assert_eq!(stmts[1], "CALL p()");
    }

    #[test]
    fn a_standard_sql_body_in_postgres_stays_whole() {
        let sql = "CREATE PROCEDURE p() LANGUAGE sql BEGIN ATOMIC \
                   INSERT INTO a VALUES (1); INSERT INTO a VALUES (2); END; SELECT 1";
        assert_eq!(split_pg(sql).len(), 2);
    }

    #[test]
    fn transaction_control_and_qualified_names_are_not_blocks() {
        // A plain BEGIN is still its own statement.
        assert_eq!(split_pg("BEGIN; SELECT 1; COMMIT;").len(), 3);
        // A column called `end` (qualified) must not close the body early.
        let sql = "CREATE TRIGGER t BEFORE UPDATE ON a FOR EACH ROW BEGIN \
                   SET NEW.end = NOW(); SET NEW.begin = NOW(); END; SELECT 1";
        assert_eq!(split_statements(sql, Dialect::MySql).len(), 2);
        // Words that merely contain BEGIN/END do not count either.
        let sql = "CREATE TRIGGER t AFTER INSERT ON a BEGIN \
                   INSERT INTO begin_log(end_at) VALUES (1); END; SELECT 1";
        assert_eq!(split_statements(sql, Dialect::Sqlite).len(), 2);
    }

    #[test]
    fn a_sql_server_routine_runs_to_go_or_the_end() {
        let sql = "CREATE TABLE a (id int);\n\
                   GO\n\
                   CREATE PROCEDURE p AS\n\
                   SET NOCOUNT ON;\n\
                   IF 1 = 1 BEGIN SELECT 1; END\n\
                   SELECT 2;\n\
                   go -- end of the procedure\n\
                   EXEC p;";
        let stmts = split_statements(sql, Dialect::SqlServer);
        assert_eq!(stmts.len(), 3, "{stmts:?}");
        assert_eq!(stmts[0], "CREATE TABLE a (id int)");
        assert!(stmts[1].starts_with("CREATE PROCEDURE p AS"));
        assert!(stmts[1].ends_with("SELECT 2;"));
        assert_eq!(stmts[2], "EXEC p");
        // Without GO, the body is the rest of the input — as in sqlcmd.
        let tail = "CREATE PROC p AS SELECT 1; SELECT 2;";
        assert_eq!(split_statements(tail, Dialect::SqlServer).len(), 1);
        // GO only counts on its own line, and only on SQL Server.
        assert_eq!(
            split_statements("SELECT go FROM t; SELECT 1", Dialect::SqlServer).len(),
            2
        );
        assert_eq!(split_pg("SELECT 1\nGO\nSELECT 2").len(), 1);
    }

    #[test]
    fn the_repl_waits_for_an_open_body() {
        let c = |s: &str| is_complete(s, Dialect::MySql);
        assert!(!c("CREATE TRIGGER t AFTER INSERT ON a FOR EACH ROW BEGIN"));
        assert!(!c(
            "CREATE TRIGGER t AFTER INSERT ON a FOR EACH ROW BEGIN SELECT 1;"
        ));
        assert!(c(
            "CREATE TRIGGER t AFTER INSERT ON a FOR EACH ROW BEGIN SELECT 1; END;"
        ));
        assert!(!is_complete(
            "CREATE PROC p AS SELECT 1;",
            Dialect::SqlServer
        ));
        assert!(is_complete(
            "CREATE PROC p AS SELECT 1;\nGO",
            Dialect::SqlServer
        ));
        assert!(is_complete("SELECT 1\nGO\n", Dialect::SqlServer));
    }

    #[test]
    fn detects_transaction_control() {
        assert!(is_transaction_control("BEGIN"));
        assert!(is_transaction_control("start transaction"));
        assert!(is_transaction_control("Commit;"));
        assert!(is_transaction_control("ROLLBACK TO SAVEPOINT x"));
        assert!(!is_transaction_control("SELECT 'BEGIN'"));
        assert!(!is_transaction_control("INSERT INTO begin_log VALUES (1)"));
    }
}
