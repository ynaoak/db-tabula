//! The interactive shell's *session logic* — everything except I/O.
//!
//! The `repl` command's loop (in `cmd/repl.rs`) owns the terminal (rustyline on
//! a TTY, plain line reads on a pipe) and the database client; this module
//! owns what a line of input *means*: does it continue the current
//! statement, complete it, or invoke a backslash meta command? Keeping that
//! pure makes the interaction rules unit-testable without a terminal.
//!
//! The rules are psql's:
//! - SQL accumulates across lines until [`crate::sqlsplit::is_complete`]
//!   says the buffer ends with a top-level `;` — a `;` inside a string,
//!   comment, or dollar quote does not execute.
//! - A line starting with `\` while the buffer is empty is a meta command.
//!   While a statement is open, `\` lines are part of the SQL (psql behaves
//!   the same way for multi-line strings containing backslashes).

use crate::model::Dialect;

/// A backslash meta command, parsed from one input line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Meta {
    /// `\q` — leave the shell.
    Quit,
    /// `\?` — show help.
    Help,
    /// `\dt` — list tables; `\dt+` adds row counts.
    Tables { counts: bool },
    /// `\d NAME` — describe one table (columns + indexes + foreign keys).
    Describe(String),
    /// `\x` — toggle vertical output.
    ToggleVertical,
    /// `\limit N` / `\limit off` — cap fetches (None = off).
    Limit(Option<usize>),
}

/// What one line of input amounts to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Input {
    /// The buffer is still open — show a continuation prompt.
    Pending,
    /// A complete SQL input to execute (the accumulated buffer, verbatim).
    Execute(String),
    /// A meta command.
    Meta(Meta),
    /// A meta-looking line that isn't one; the message says what's wrong.
    BadMeta(String),
}

/// Accumulates input lines into statements.
#[derive(Debug, Default)]
pub struct SessionBuffer {
    buffer: String,
}

impl SessionBuffer {
    /// True while a statement is open (affects the prompt).
    pub fn is_open(&self) -> bool {
        !self.buffer.trim().is_empty()
    }

    /// Drop whatever has accumulated (Ctrl-C in the terminal loop).
    pub fn clear(&mut self) {
        self.buffer.clear();
    }

    /// Feed one input line and decide what it means. On [`Input::Execute`]
    /// the buffer is handed back and reset.
    pub fn feed(&mut self, line: &str, dialect: Dialect) -> Input {
        if !self.is_open() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                self.buffer.clear();
                return Input::Pending;
            }
            if let Some(rest) = trimmed.strip_prefix('\\') {
                return parse_meta(rest);
            }
        }
        if !self.buffer.is_empty() {
            self.buffer.push('\n');
        }
        self.buffer.push_str(line);
        if crate::sqlsplit::is_complete(&self.buffer, dialect) {
            Input::Execute(std::mem::take(&mut self.buffer))
        } else {
            Input::Pending
        }
    }
}

/// Parse the text after a leading `\`.
fn parse_meta(rest: &str) -> Input {
    let mut words = rest.split_whitespace();
    let cmd = words.next().unwrap_or("");
    let arg = words.next();
    if words.next().is_some() {
        return Input::BadMeta(format!("\\{cmd}: too many arguments (see \\?)"));
    }
    match (cmd, arg) {
        ("q" | "quit", None) => Input::Meta(Meta::Quit),
        ("?" | "h" | "help", None) => Input::Meta(Meta::Help),
        ("dt", None) => Input::Meta(Meta::Tables { counts: false }),
        ("dt+", None) => Input::Meta(Meta::Tables { counts: true }),
        ("d", Some(table)) => Input::Meta(Meta::Describe(table.to_string())),
        ("d", None) => Input::Meta(Meta::Tables { counts: false }),
        ("x", None) => Input::Meta(Meta::ToggleVertical),
        ("limit", Some("off")) => Input::Meta(Meta::Limit(None)),
        ("limit", Some(n)) => match n.parse::<usize>() {
            Ok(n) => Input::Meta(Meta::Limit(Some(n))),
            Err(_) => Input::BadMeta(format!("\\limit: `{n}` is not a number (or `off`)")),
        },
        ("limit", None) => Input::BadMeta("\\limit needs a number or `off`".to_string()),
        _ => Input::BadMeta(format!("unknown command \\{rest} — try \\?")),
    }
}

/// The `\?` help text.
pub const HELP: &str = "\
  \\d NAME     describe a table (columns, indexes, foreign keys)
  \\dt         list tables            \\dt+  with row counts
  \\x          toggle vertical output
  \\limit N    fetch at most N rows per statement (\\limit off to reset)
  \\q          quit
Statements run when they end with `;` — multi-line input is fine.";

#[cfg(test)]
mod tests {
    use super::*;

    fn feed(buf: &mut SessionBuffer, line: &str) -> Input {
        buf.feed(line, Dialect::Sqlite)
    }

    #[test]
    fn accumulates_until_semicolon() {
        let mut b = SessionBuffer::default();
        assert_eq!(feed(&mut b, "SELECT 1,"), Input::Pending);
        assert!(b.is_open());
        assert_eq!(
            feed(&mut b, "2;"),
            Input::Execute("SELECT 1,\n2;".to_string())
        );
        assert!(!b.is_open());
    }

    #[test]
    fn semicolon_inside_string_does_not_execute() {
        let mut b = SessionBuffer::default();
        assert_eq!(feed(&mut b, "SELECT 'a;"), Input::Pending);
        assert_eq!(
            feed(&mut b, "b';"),
            Input::Execute("SELECT 'a;\nb';".to_string())
        );
    }

    #[test]
    fn meta_commands_only_when_buffer_is_empty() {
        let mut b = SessionBuffer::default();
        assert_eq!(
            feed(&mut b, "\\dt"),
            Input::Meta(Meta::Tables { counts: false })
        );
        // Mid-statement, a backslash line is SQL text, not a command.
        assert_eq!(feed(&mut b, "SELECT 'x"), Input::Pending);
        assert_eq!(feed(&mut b, "\\dt"), Input::Pending);
        assert_eq!(
            feed(&mut b, "y';"),
            Input::Execute("SELECT 'x\n\\dt\ny';".to_string())
        );
    }

    #[test]
    fn parses_the_meta_vocabulary() {
        let mut b = SessionBuffer::default();
        assert_eq!(feed(&mut b, "\\q"), Input::Meta(Meta::Quit));
        assert_eq!(feed(&mut b, "\\?"), Input::Meta(Meta::Help));
        assert_eq!(
            feed(&mut b, "\\dt+"),
            Input::Meta(Meta::Tables { counts: true })
        );
        assert_eq!(
            feed(&mut b, "\\d users"),
            Input::Meta(Meta::Describe("users".to_string()))
        );
        assert_eq!(
            feed(&mut b, "\\d"),
            Input::Meta(Meta::Tables { counts: false })
        );
        assert_eq!(feed(&mut b, "\\x"), Input::Meta(Meta::ToggleVertical));
        assert_eq!(
            feed(&mut b, "\\limit 50"),
            Input::Meta(Meta::Limit(Some(50)))
        );
        assert_eq!(feed(&mut b, "\\limit off"), Input::Meta(Meta::Limit(None)));
    }

    #[test]
    fn bad_meta_lines_get_a_message_not_a_query() {
        let mut b = SessionBuffer::default();
        assert!(matches!(feed(&mut b, "\\nope"), Input::BadMeta(_)));
        assert!(matches!(feed(&mut b, "\\limit abc"), Input::BadMeta(_)));
        assert!(matches!(feed(&mut b, "\\d a b"), Input::BadMeta(_)));
        // The buffer stays untouched by bad meta lines.
        assert!(!b.is_open());
    }

    #[test]
    fn blank_lines_are_noise_only_outside_a_statement() {
        let mut b = SessionBuffer::default();
        assert_eq!(feed(&mut b, "   "), Input::Pending);
        assert!(!b.is_open());
        // Inside a statement, a blank line is kept (string content!).
        assert_eq!(feed(&mut b, "SELECT 'a"), Input::Pending);
        assert_eq!(feed(&mut b, ""), Input::Pending);
        assert_eq!(
            feed(&mut b, "b';"),
            Input::Execute("SELECT 'a\n\nb';".to_string())
        );
    }
}
