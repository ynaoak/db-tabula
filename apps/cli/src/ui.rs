//! Terminal output styling for the CLI.
//!
//! Status/diagnostic lines get color and a leading glyph; **data** output (SQL,
//! CSV, introspected schemas) is always written plain so it pipes cleanly.
//! Color is enabled only on a TTY, when `NO_COLOR` is unset, and unless
//! `--no-color` was passed.

use std::io::IsTerminal;

/// Wrap `text` in the SGR `code` when `enabled`, otherwise return it unchanged.
pub fn style(enabled: bool, code: &str, text: &str) -> String {
    if enabled {
        format!("\x1b[{code}m{text}\x1b[0m")
    } else {
        text.to_string()
    }
}

/// A small styled-output helper.
pub struct Ui {
    color: bool,
}

impl Ui {
    /// Build a `Ui`, auto-detecting color support. `no_color` forces it off.
    pub fn new(no_color: bool) -> Self {
        let color =
            !no_color && std::env::var_os("NO_COLOR").is_none() && std::io::stdout().is_terminal();
        Ui { color }
    }

    fn paint(&self, code: &str, text: &str) -> String {
        style(self.color, code, text)
    }

    /// Whether colored output is enabled (for callers that render their own
    /// styled output, e.g. tables).
    pub fn color_enabled(&self) -> bool {
        self.color
    }

    /// Success line → stdout (green ✓). Writes to stdout: do not use this for
    /// a command whose stdout is carrying data (e.g. piped SQL/CSV) — use
    /// [`Ui::note`] instead so the status line goes to stderr.
    pub fn success(&self, msg: impl AsRef<str>) {
        println!("{} {}", self.paint("32;1", "✓"), msg.as_ref());
    }

    /// Informational line → stdout (cyan •). Writes to stdout: do not use
    /// this for a command whose stdout is carrying data (e.g. piped
    /// SQL/CSV) — use [`Ui::note`] instead so the status line goes to
    /// stderr.
    pub fn info(&self, msg: impl AsRef<str>) {
        println!("{} {}", self.paint("36", "•"), msg.as_ref());
    }

    /// Status note → stderr (use when stdout is carrying data).
    pub fn note(&self, msg: impl AsRef<str>) {
        eprintln!("{} {}", self.paint("32;1", "✓"), msg.as_ref());
    }

    /// Warning → stderr (yellow ⚠).
    pub fn warn(&self, msg: impl AsRef<str>) {
        eprintln!("{} {}", self.paint("33;1", "⚠"), msg.as_ref());
    }

    /// Advisory note → stderr (cyan ℹ). For diagnostics that are worth reading
    /// but do not signal a problem, so they do not compete with [`Ui::warn`].
    pub fn hint(&self, msg: impl AsRef<str>) {
        eprintln!("{} {}", self.paint("36;1", "ℹ"), msg.as_ref());
    }

    /// Error → stderr (red).
    pub fn error(&self, msg: impl AsRef<str>) {
        eprintln!("{} {}", self.paint("31;1", "error:"), msg.as_ref());
    }

    /// A pass/fail result row → stdout.
    pub fn item(&self, ok: bool, name: &str, detail: &str) {
        let mark = if ok {
            self.paint("32;1", "✓")
        } else {
            self.paint("31;1", "✗")
        };
        println!("{mark} {name} — {detail}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn style_wraps_only_when_enabled() {
        assert_eq!(style(true, "31", "x"), "\x1b[31mx\x1b[0m");
        assert_eq!(style(false, "31", "x"), "x");
    }
}
