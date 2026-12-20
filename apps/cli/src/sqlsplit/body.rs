//! Where a statement *ends* when it defines a routine.
//!
//! A trigger, procedure, function or event body is a list of statements, so
//! it contains semicolons that do not end the `CREATE`. Each dialect marks
//! the body's extent differently:
//!
//! - **MySQL, SQLite, BigQuery, Spanner, and PostgreSQL's SQL-standard
//!   `BEGIN ATOMIC`** wrap it in `BEGIN … END`, which may nest. A `;` ends
//!   the statement only once every block is closed again.
//! - **PostgreSQL** functions usually quote the body (`AS $$ … $$`); the
//!   lexer already skips that, so nothing here is needed for it.
//! - **SQL Server** has no terminator for a routine at all: the body runs to
//!   the end of the batch, i.e. the next `GO` line or the end of the input
//!   (exactly what `sqlcmd` does). Counting blocks would be wrong there —
//!   `IF … BEGIN … END` is legal at the end of a body.
//!
//! Only a statement whose leading words name a routine is treated this way.
//! An ordinary `BEGIN` (transaction control) still ends at its `;`.

/// How the statement currently being scanned is terminated.
pub(super) enum Body {
    /// Still reading the leading words to find out.
    Pending(Vec<String>),
    /// Ends at the next top-level `;`.
    Plain,
    /// A routine whose body is in `BEGIN … END` blocks, `depth` of them open.
    Blocks(usize),
    /// A SQL Server routine: ends at `GO` or the end of input.
    Batch,
}

/// Leading words that may come between `CREATE`/`ALTER` and the kind of
/// object being defined.
const MODIFIERS: &[&str] = &[
    "OR",
    "REPLACE",
    "ALTER",
    "TEMP",
    "TEMPORARY",
    "AGGREGATE",
    "CONSTRAINT",
    "SQL",
    "SECURITY",
    "INVOKER",
    "CURRENT_USER",
];

/// Object kinds whose definition carries a statement body.
const ROUTINES: &[&str] = &["TRIGGER", "PROCEDURE", "PROC", "FUNCTION", "EVENT"];

/// `END <word>` pairs that close a block this module never counted as open
/// (`IF … END IF`, `LOOP … END LOOP`, …), so they leave the depth alone.
const UNCOUNTED_ENDS: &[&str] = &["IF", "LOOP", "WHILE", "REPEAT", "FOR"];

/// Words after `BEGIN` that make it transaction control rather than a block.
const TRANSACTION: &[&str] = &["TRAN", "TRANSACTION", "WORK", "DISTRIBUTED"];

impl Body {
    pub(super) fn new() -> Self {
        Body::Pending(Vec::new())
    }

    /// True if a top-level `;` at this point ends the statement.
    pub(super) fn ends_at_semicolon(&self) -> bool {
        matches!(self, Body::Pending(_) | Body::Plain | Body::Blocks(0))
    }

    /// Account for one top-level keyword-like `word` (upper-cased), with the
    /// word that follows it as `next`. Returns true when `next` belongs to
    /// this one (`END IF`, `END CASE`) and must not be fed in on its own.
    pub(super) fn word(&mut self, word: &str, next: Option<&str>, server: bool) -> bool {
        match self {
            Body::Pending(words) => {
                words.push(word.to_string());
                if let Some(decided) = classify(words, server) {
                    *self = decided;
                }
                false
            }
            Body::Blocks(depth) => match word {
                "BEGIN" if !next.is_some_and(|n| TRANSACTION.contains(&n)) => {
                    *depth += 1;
                    false
                }
                "CASE" => {
                    *depth += 1;
                    false
                }
                "END" => match next {
                    Some(n) if UNCOUNTED_ENDS.contains(&n) => true,
                    Some("CASE" | "TRY" | "CATCH") => {
                        *depth = depth.saturating_sub(1);
                        true
                    }
                    _ => {
                        *depth = depth.saturating_sub(1);
                        false
                    }
                },
                _ => false,
            },
            Body::Plain | Body::Batch => false,
        }
    }
}

/// Decide from a statement's leading words whether it defines a routine, or
/// `None` if more words are needed.
fn classify(words: &[String], server: bool) -> Option<Body> {
    let first = words.first()?;
    if first != "CREATE" && first != "ALTER" {
        return Some(Body::Plain);
    }
    // `DEFINER = user@host` may spell the account as bare words.
    let mut account_words = 0;
    for w in &words[1..] {
        if ROUTINES.contains(&w.as_str()) {
            return Some(if server { Body::Batch } else { Body::Blocks(0) });
        }
        if w == "DEFINER" {
            account_words = 2;
        } else if account_words > 0 {
            account_words -= 1;
        } else if !MODIFIERS.contains(&w.as_str()) {
            return Some(Body::Plain);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kind(sql: &str, server: bool) -> &'static str {
        let words: Vec<String> = sql.split_whitespace().map(str::to_string).collect();
        match classify(&words, server) {
            None => "pending",
            Some(Body::Plain) => "plain",
            Some(Body::Blocks(_)) => "blocks",
            Some(Body::Batch) => "batch",
            Some(Body::Pending(_)) => unreachable!(),
        }
    }

    #[test]
    fn recognises_routine_definitions() {
        assert_eq!(kind("CREATE TRIGGER t", false), "blocks");
        assert_eq!(kind("CREATE OR REPLACE FUNCTION f", false), "blocks");
        assert_eq!(
            kind("CREATE DEFINER CURRENT_USER PROCEDURE p", false),
            "blocks"
        );
        assert_eq!(
            kind("CREATE DEFINER ROOT LOCALHOST EVENT e", false),
            "blocks"
        );
        assert_eq!(kind("CREATE TEMP TRIGGER t", false), "blocks");
        assert_eq!(kind("CREATE OR ALTER PROC p", true), "batch");
        assert_eq!(kind("ALTER PROCEDURE p", true), "batch");
    }

    #[test]
    fn everything_else_is_plain() {
        assert_eq!(kind("CREATE TABLE trigger_log", false), "plain");
        assert_eq!(kind("CREATE TABLE t FUNCTION", false), "plain");
        assert_eq!(kind("ALTER TABLE t", false), "plain");
        assert_eq!(kind("BEGIN", false), "plain");
        assert_eq!(kind("INSERT INTO t", false), "plain");
        assert_eq!(kind("CREATE OR", false), "pending");
    }
}
