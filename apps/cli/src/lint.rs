//! CLI-side helpers for the `lint` subcommand — schema design review.
//!
//! The rule engine itself lives in the schema core
//! ([`core_wasm::lint`]); this module parses the input, runs the
//! recommended rule set, and renders [`Finding`]s for the terminal
//! (one line per finding) or as JSON for CI.

use core_wasm::ir::Severity;
use core_wasm::lint::{Finding, RuleMeta};

use crate::error::{Error, Result};

/// Parse `input` in the `from` dialect and lint it with the recommended
/// ("default") rule configuration, returning the findings sorted
/// errors-first (the engine's order).
pub fn run(input: &str, from: &str) -> Result<Vec<Finding>> {
    let schema = core_wasm::parsers::dispatch(input, from)
        .map_err(|e| Error::config(format!("parse ({from}): {e}")))?;
    Ok(lint_schema(&schema))
}

/// Lint an already-built schema — the shared tail of [`run`] and of linting a
/// live database, so a file and a server are held to exactly the same rules.
pub fn lint_schema(schema: &core_wasm::ir::Schema) -> Vec<Finding> {
    let config = core_wasm::lint::default_config();
    core_wasm::lint::lint(schema, &config)
}

/// The built-in rule catalog, for `--list-rules`.
pub fn catalog() -> Vec<RuleMeta> {
    core_wasm::lint::rule_catalog()
}

/// The terminal glyph for a severity: `✗` error, `⚠` warning, `ℹ` info.
pub fn glyph(severity: &Severity) -> &'static str {
    match severity {
        Severity::Error => "✗",
        Severity::Warning => "⚠",
        Severity::Info => "ℹ",
    }
}

/// Render one finding as a single human-readable line:
/// glyph + rule id + message + `(table[.column])` location when known.
pub fn render(finding: &Finding) -> String {
    let location = match (&finding.table, &finding.column) {
        (Some(t), Some(c)) => format!("  ({t}.{c})"),
        (Some(t), None) => format!("  ({t})"),
        (None, Some(c)) => format!("  ({c})"),
        (None, None) => String::new(),
    };
    format!(
        "{} {}  {}{location}",
        glyph(&finding.severity),
        finding.rule,
        finding.message
    )
}

/// Finding counts by severity, for the summary line and exit-code logic.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counts {
    pub errors: usize,
    pub warnings: usize,
    pub infos: usize,
}

impl Counts {
    /// Tally `findings` by severity.
    pub fn tally(findings: &[Finding]) -> Counts {
        let mut counts = Counts::default();
        for f in findings {
            match f.severity {
                Severity::Error => counts.errors += 1,
                Severity::Warning => counts.warnings += 1,
                Severity::Info => counts.infos += 1,
            }
        }
        counts
    }

    /// Whether the lint should fail (exit non-zero): any error, or — under
    /// `--strict` — any warning.
    pub fn failed(&self, strict: bool) -> bool {
        self.errors > 0 || (strict && self.warnings > 0)
    }

    /// The stderr summary line, e.g. `5 finding(s): 1 error, 3 warning(s), 1 info`.
    pub fn summary(&self) -> String {
        format!(
            "{} finding(s): {} error(s), {} warning(s), {} info",
            self.errors + self.warnings + self.infos,
            self.errors,
            self.warnings,
            self.infos
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn finding(severity: Severity, table: Option<&str>, column: Option<&str>) -> Finding {
        Finding {
            rule: "test-rule".into(),
            severity,
            message: "something looks off".into(),
            table: table.map(str::to_string),
            column: column.map(str::to_string),
            hint: None,
        }
    }

    #[test]
    fn renders_glyph_rule_message_and_location() {
        let line = render(&finding(Severity::Error, Some("users"), Some("id")));
        assert_eq!(line, "✗ test-rule  something looks off  (users.id)");
        let line = render(&finding(Severity::Warning, Some("users"), None));
        assert_eq!(line, "⚠ test-rule  something looks off  (users)");
        let line = render(&finding(Severity::Info, None, None));
        assert_eq!(line, "ℹ test-rule  something looks off");
    }

    #[test]
    fn counts_tally_and_gate_exit() {
        let findings = vec![
            finding(Severity::Warning, None, None),
            finding(Severity::Info, None, None),
            finding(Severity::Warning, None, None),
        ];
        let counts = Counts::tally(&findings);
        assert_eq!(
            counts,
            Counts {
                errors: 0,
                warnings: 2,
                infos: 1
            }
        );
        assert!(!counts.failed(false), "warnings pass by default");
        assert!(counts.failed(true), "warnings fail under --strict");

        let with_error = Counts {
            errors: 1,
            ..counts
        };
        assert!(with_error.failed(false), "errors always fail");
    }

    #[test]
    fn lints_a_parsed_schema_end_to_end() {
        // A deliberately rough table: no primary key trips at least one
        // recommended rule.
        let findings = run("CREATE TABLE t (v TEXT);", "postgres").expect("parse + lint");
        assert!(
            !findings.is_empty(),
            "a keyless single-column table should produce findings"
        );
    }

    #[test]
    fn rejects_unknown_dialect() {
        assert!(run("CREATE TABLE t (id INT);", "nope").is_err());
    }

    #[test]
    fn catalog_is_nonempty_and_findings_serialize() {
        assert!(!catalog().is_empty());
        let json = serde_json::to_string(&[finding(Severity::Error, Some("t"), None)])
            .expect("findings serialize");
        assert!(json.contains("test-rule"));
    }
}
