//! Schema design-rule engine ("lint").
//!
//! Reviews a [`Schema`](crate::ir::Schema) against a configurable set of design
//! rules and returns a list of [`Finding`]s. Rules are toggled and tuned via a
//! [`LintConfig`] so each project can encode its own conventions (naming case,
//! required audit columns, indexing policy, …) and have schemas reviewed
//! against them automatically.
//!
//! The engine is pure (no I/O); the WASM layer in `lib.rs` is responsible for
//! (de)serialising config and findings as JSON.

pub mod rules;

use crate::ir::{Schema, Severity};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Per-rule configuration. Every built-in rule reads its enabled flag and
/// optional severity override from here; rules with knobs read them from
/// [`RuleConfig::options`].
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuleConfig {
    /// Whether the rule runs at all.
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Overrides the rule's built-in default severity when present.
    #[serde(default)]
    pub severity: Option<Severity>,
    /// Rule-specific options (shape depends on the rule). Defaults to `null`.
    #[serde(default)]
    pub options: serde_json::Value,
}

fn default_true() -> bool {
    true
}

impl Default for RuleConfig {
    fn default() -> Self {
        RuleConfig {
            enabled: true,
            severity: None,
            options: serde_json::Value::Null,
        }
    }
}

/// The full lint configuration: a map of rule id → [`RuleConfig`]. Rules absent
/// from the map fall back to their built-in defaults (see
/// [`rules::registry`]).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LintConfig {
    #[serde(default)]
    pub rules: BTreeMap<String, RuleConfig>,
}

impl LintConfig {
    /// The effective [`RuleConfig`] for `rule_id`, merging any user entry over
    /// the rule's built-in default. Returns `None` only for unknown rule ids.
    fn resolve(&self, rule_id: &str, default_enabled: bool) -> RuleConfig {
        match self.rules.get(rule_id) {
            Some(cfg) => cfg.clone(),
            None => RuleConfig {
                enabled: default_enabled,
                ..RuleConfig::default()
            },
        }
    }
}

/// A single rule violation found in a schema.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Finding {
    /// The rule id that produced this finding (e.g. `naming-convention-column`).
    pub rule: String,
    pub severity: Severity,
    pub message: String,
    /// The table the finding relates to, if any.
    pub table: Option<String>,
    /// The column the finding relates to, if any.
    pub column: Option<String>,
    /// An optional human-readable suggestion for how to fix it.
    pub hint: Option<String>,
}

/// Static metadata describing a built-in rule, surfaced to the UI so it can
/// render a settings panel without hard-coding the rule list.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuleMeta {
    pub id: &'static str,
    pub title: &'static str,
    pub description: &'static str,
    pub default_severity: Severity,
    pub default_enabled: bool,
    /// JSON describing configurable options (shape: `{ name, type, default,
    /// choices? }[]`), or `null` when the rule has none.
    pub options_schema: serde_json::Value,
}

impl RuleMeta {
    /// Build a default options object (`{ name: default }`) from
    /// [`RuleMeta::options_schema`]. Returns `null` for rules with no options.
    pub fn options_schema_defaults(&self) -> serde_json::Value {
        let Some(entries) = self.options_schema.as_array() else {
            return serde_json::Value::Null;
        };
        let mut obj = serde_json::Map::new();
        for entry in entries {
            if let (Some(name), Some(default)) = (
                entry.get("name").and_then(|n| n.as_str()),
                entry.get("default"),
            ) {
                obj.insert(name.to_string(), default.clone());
            }
        }
        serde_json::Value::Object(obj)
    }
}

/// Run every enabled rule against `schema` under `config`, returning all
/// findings sorted by severity (errors first) then table/column.
pub fn lint(schema: &Schema, config: &LintConfig) -> Vec<Finding> {
    let mut findings = Vec::new();
    for rule in rules::registry() {
        let cfg = config.resolve(rule.meta.id, rule.meta.default_enabled);
        if !cfg.enabled {
            continue;
        }
        let severity = cfg.severity.clone().unwrap_or(rule.meta.default_severity);
        (rule.run)(schema, &cfg.options, &severity, rule.meta.id, &mut findings);
    }
    findings.sort_by(|a, b| {
        severity_rank(&a.severity)
            .cmp(&severity_rank(&b.severity))
            .then_with(|| a.table.cmp(&b.table))
            .then_with(|| a.column.cmp(&b.column))
            .then_with(|| a.rule.cmp(&b.rule))
    });
    findings
}

fn severity_rank(s: &Severity) -> u8 {
    match s {
        Severity::Error => 0,
        Severity::Warning => 1,
        Severity::Info => 2,
    }
}

/// The metadata for every built-in rule, for the settings UI.
pub fn rule_catalog() -> Vec<RuleMeta> {
    rules::registry().into_iter().map(|r| r.meta).collect()
}

/// A config that enables only the rules whose `default_enabled` is `true`, with
/// their default severities — the "recommended" preset shipped to new projects.
pub fn default_config() -> LintConfig {
    let mut rules = BTreeMap::new();
    for r in rules::registry() {
        rules.insert(
            r.meta.id.to_string(),
            RuleConfig {
                enabled: r.meta.default_enabled,
                severity: Some(r.meta.default_severity.clone()),
                options: r.meta.options_schema_defaults(),
            },
        );
    }
    LintConfig { rules }
}
