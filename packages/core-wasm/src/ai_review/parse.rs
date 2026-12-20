//! Reading, validating and de-duplicating a model's raw answer.

use super::digest::truncate_chars;
use crate::ir::{Schema, Severity};
use crate::lint::Finding;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

/// Longest `msg` / `fix`, in characters.
pub const TEXT_MAX: usize = 140;
/// Most findings kept overall.
pub const FINDINGS_MAX: usize = 20;

/// What a finding is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AiCategory {
    Naming,
    Normalization,
    Relationship,
    Type,
    Index,
    Constraint,
    Other,
}

impl AiCategory {
    /// The lower-case wire name (`"normalization"`).
    pub fn as_str(self) -> &'static str {
        match self {
            AiCategory::Naming => "naming",
            AiCategory::Normalization => "normalization",
            AiCategory::Relationship => "relationship",
            AiCategory::Type => "type",
            AiCategory::Index => "index",
            AiCategory::Constraint => "constraint",
            AiCategory::Other => "other",
        }
    }

    /// Parse a category name; unknown names become `Other`.
    pub fn from_name(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "naming" => AiCategory::Naming,
            "normalization" => AiCategory::Normalization,
            "relationship" => AiCategory::Relationship,
            "type" => AiCategory::Type,
            "index" => AiCategory::Index,
            "constraint" => AiCategory::Constraint,
            _ => AiCategory::Other,
        }
    }
}

/// A validated model finding, shaped like a lint `Finding` plus `source`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiFinding {
    /// `ai/<category>`, e.g. `ai/normalization`.
    pub rule: String,
    /// Only `info` or `warning`; `error` is reserved for deterministic rules.
    pub severity: Severity,
    pub message: String,
    pub table: Option<String>,
    pub column: Option<String>,
    /// The model's suggested fix.
    pub hint: Option<String>,
    /// Always `"ai"`.
    pub source: String,
}

impl AiFinding {
    /// The category encoded in `rule`.
    pub fn category(&self) -> AiCategory {
        AiCategory::from_name(self.rule.strip_prefix("ai/").unwrap_or(""))
    }

    fn key(&self) -> (String, String, String) {
        (
            self.rule.clone(),
            self.table.clone().unwrap_or_default().to_lowercase(),
            self.column.clone().unwrap_or_default().to_lowercase(),
        )
    }
}

/// Result of [`parse_response`] / [`merge_results`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParseResult {
    pub findings: Vec<AiFinding>,
    /// Entries discarded (malformed, hallucinated, duplicate, lint overlap, over the cap).
    pub dropped: usize,
    /// No JSON could be read: show the raw text instead.
    pub raw_fallback: bool,
}

/// The category a lint rule belongs to, for overlap removal.
pub fn lint_category(rule: &str) -> Option<AiCategory> {
    match rule {
        "naming-convention-table"
        | "naming-convention-column"
        | "boolean-naming"
        | "reserved-word" => Some(AiCategory::Naming),
        "foreign-key-index" | "redundant-index" => Some(AiCategory::Index),
        "nullable-foreign-key" => Some(AiCategory::Relationship),
        "table-no-primary-key" | "required-columns" => Some(AiCategory::Constraint),
        "unbounded-string" | "empty-enum" => Some(AiCategory::Type),
        _ => None,
    }
}

// ─── Extraction ────────────────────────────────────────────────────────────

/// Drop `<think>…</think>` blocks (a stray `</think>` removes everything
/// before it) and code-fence markers.
fn strip_noise(raw: &str) -> String {
    let mut s = raw.to_string();
    while let Some(close) = s.find("</think>") {
        let start = s[..close].rfind("<think>").unwrap_or(0);
        s.replace_range(start..close + "</think>".len(), "");
    }
    let kept: Vec<&str> = s
        .lines()
        .filter(|l| !l.trim_start().starts_with("```"))
        .collect();
    kept.join("\n").replace("```", "")
}

/// Byte index of the bracket closing the one at `start`, string-aware.
fn balanced_end(s: &str, start: usize) -> Option<usize> {
    let (mut depth, mut in_str, mut esc) = (0usize, false, false);
    for (i, &b) in s.as_bytes().iter().enumerate().skip(start) {
        if in_str {
            match (esc, b) {
                (true, _) => esc = false,
                (false, b'\\') => esc = true,
                (false, b'"') => in_str = false,
                _ => {}
            }
            continue;
        }
        match b {
            b'"' => in_str = true,
            b'{' | b'[' => depth += 1,
            b'}' | b']' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
    }
    None
}

/// The finding entries of a parsed JSON value, if it has the right shape.
fn items_of(v: Value) -> Option<Vec<Value>> {
    match v {
        Value::Object(mut m) => match m.remove("findings") {
            Some(Value::Array(a)) => Some(a),
            Some(_) => None,
            None => None,
        },
        Value::Array(a) if a.is_empty() || a.iter().any(Value::is_object) => Some(a),
        _ => None,
    }
}

/// Complete `{…}` entries of a truncated `findings` array.
fn salvage(text: &str) -> Option<Vec<Value>> {
    let from = text.find("\"findings\"").unwrap_or(0);
    let mut pos = from + text[from..].find('[')? + 1;
    let mut out = Vec::new();
    while let Some(off) = text[pos..].find('{') {
        let start = pos + off;
        let Some(end) = balanced_end(text, start) else {
            break;
        };
        if let Ok(v) = serde_json::from_str::<Value>(&text[start..=end]) {
            out.push(v);
        }
        pos = end + 1;
    }
    (!out.is_empty()).then_some(out)
}

fn extract_items(raw: &str) -> Option<Vec<Value>> {
    let text = strip_noise(raw);
    for (pos, _) in text.char_indices().filter(|(_, c)| matches!(c, '{' | '[')) {
        let Some(end) = balanced_end(&text, pos) else {
            continue;
        };
        if let Some(items) = serde_json::from_str::<Value>(&text[pos..=end])
            .ok()
            .and_then(items_of)
        {
            return Some(items);
        }
    }
    salvage(&text).or_else(|| lone_entry(&text))
}

/// A single bare finding object (no `findings` wrapper).
fn lone_entry(text: &str) -> Option<Vec<Value>> {
    let start = text.find('{')?;
    let v = serde_json::from_str::<Value>(&text[start..=balanced_end(text, start)?]).ok()?;
    v.get("msg").is_some().then(|| vec![v])
}

// ─── Validation ────────────────────────────────────────────────────────────

fn text_field(item: &Value, key: &str) -> Option<String> {
    let s = item
        .get(key)?
        .as_str()?
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    (!s.is_empty()).then(|| truncate_chars(&s, TEXT_MAX))
}

/// Canonical table name → (canonical column names by lower-case name).
type NameIndex = HashMap<String, (String, HashMap<String, String>)>;

fn name_index(schema: &Schema) -> NameIndex {
    let mut out = NameIndex::new();
    for t in &schema.tables {
        let cols = t
            .columns
            .iter()
            .map(|c| (c.name.to_lowercase(), c.name.clone()))
            .collect();
        out.entry(t.name.to_lowercase())
            .or_insert((t.name.clone(), cols));
    }
    out
}

/// Normalise one entry; `None` when it must be dropped.
fn normalise(item: &Value, names: &NameIndex) -> Option<AiFinding> {
    let message = text_field(item, "msg")?;
    let (table, cols) = names.get(&item.get("table")?.as_str()?.trim().to_lowercase())?;
    let column = match item.get("column").and_then(Value::as_str).map(str::trim) {
        Some(c) if !c.is_empty() => Some(cols.get(&c.to_lowercase())?.clone()),
        _ => None,
    };
    let cat = AiCategory::from_name(item.get("cat").and_then(Value::as_str).unwrap_or(""));
    let severity = match item
        .get("sev")
        .and_then(Value::as_str)
        .map(str::to_ascii_lowercase)
    {
        Some(s) if s.trim() == "warning" => Severity::Warning,
        _ => Severity::Info,
    };
    Some(AiFinding {
        rule: format!("ai/{}", cat.as_str()),
        severity,
        message,
        table: Some(table.clone()),
        column,
        hint: text_field(item, "fix"),
        source: "ai".into(),
    })
}

/// `(table, column, category)` triples the lint pass already reported.
fn lint_keys(lint: &[Finding]) -> HashSet<(String, String, AiCategory)> {
    lint.iter()
        .filter_map(|f| {
            let cat = lint_category(&f.rule)?;
            let table = f.table.clone().unwrap_or_default().to_lowercase();
            Some((
                table,
                f.column.clone().unwrap_or_default().to_lowercase(),
                cat,
            ))
        })
        .collect()
}

/// Parse a model's raw answer for one chunk.
///
/// Extracts the JSON (tolerating `<think>` blocks, code fences, surrounding
/// prose, a top-level array and a truncated tail), normalises each entry,
/// drops hallucinated tables/columns, removes duplicates and anything the lint
/// pass already reported, and caps the list at [`FINDINGS_MAX`]. When no JSON
/// can be read at all, `raw_fallback` is set so the UI can show the raw text.
pub fn parse_response(raw: &str, schema: &Schema, lint: &[Finding]) -> ParseResult {
    let Some(items) = extract_items(raw) else {
        return ParseResult {
            findings: Vec::new(),
            dropped: 0,
            raw_fallback: true,
        };
    };
    let names = name_index(schema);
    let known = lint_keys(lint);
    let mut seen = HashSet::new();
    let mut findings = Vec::new();
    let mut dropped = 0;
    for item in &items {
        let Some(f) = normalise(item, &names) else {
            dropped += 1;
            continue;
        };
        let overlap = known.contains(&(
            f.table.clone().unwrap_or_default().to_lowercase(),
            f.column.clone().unwrap_or_default().to_lowercase(),
            f.category(),
        ));
        if overlap || !seen.insert(f.key()) || findings.len() >= FINDINGS_MAX {
            dropped += 1;
        } else {
            findings.push(f);
        }
    }
    ParseResult {
        findings,
        dropped,
        raw_fallback: false,
    }
}

/// Combine per-chunk results: concatenate in order, drop `(category, table,
/// column)` duplicates (first wins), cap at [`FINDINGS_MAX`]. `raw_fallback`
/// is set only when every chunk failed to parse.
pub fn merge_results(results: Vec<ParseResult>) -> ParseResult {
    let raw_fallback = !results.is_empty() && results.iter().all(|r| r.raw_fallback);
    let mut dropped = results.iter().map(|r| r.dropped).sum();
    let mut seen = HashSet::new();
    let mut findings = Vec::new();
    for f in results.into_iter().flat_map(|r| r.findings) {
        if findings.len() >= FINDINGS_MAX || !seen.insert(f.key()) {
            dropped += 1;
        } else {
            findings.push(f);
        }
    }
    ParseResult {
        findings,
        dropped,
        raw_fallback,
    }
}
