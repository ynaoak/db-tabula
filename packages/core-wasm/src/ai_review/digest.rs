//! The schema digest: a compact, line-oriented rendering of a [`Schema`] that
//! a small model can read in roughly a quarter of the tokens of the IR's
//! pretty-printed JSON.

use crate::ir::{CanonicalType, Column, FloatPrecision, IntSize, Schema, Table};
use crate::lint::Finding;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

/// Table comments are cut to this many characters.
pub const COMMENT_MAX: usize = 60;
/// Column defaults are cut to this many characters.
pub const DEFAULT_MAX: usize = 20;
/// Only the first this-many values of an enum are listed.
pub const ENUM_VALUES_MAX: usize = 8;
/// At most this many lint findings are echoed as `L` lines.
pub const KNOWN_ISSUES_MAX: usize = 30;

/// One column of a [`DigestTable`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DigestColumn {
    pub name: String,
    /// Short type label (`int`, `text(255)`, `tstz`, …).
    #[serde(rename = "type")]
    pub ty: String,
    /// `PK`, `AI`, `NN`, `UQ`, `DEF=…`, in that order.
    pub flags: Vec<String>,
    /// `table.column` this column references, if any.
    #[serde(rename = "ref", default, skip_serializing_if = "Option::is_none")]
    pub reference: Option<String>,
    /// `true` when `reference` is a soft (unenforced) reference.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub soft: bool,
}

/// One table of the digest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DigestTable {
    pub name: String,
    pub comment: Option<String>,
    pub columns: Vec<DigestColumn>,
    /// Composite or non-unique keys: `PK(..)`, `UQ(..)`, `IDX(..)`.
    pub keys: Vec<String>,
    /// A reference target shown by name only (chunking context).
    pub context_only: bool,
}

/// An enum, with its values cut to [`ENUM_VALUES_MAX`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DigestEnum {
    pub name: String,
    pub values: Vec<String>,
    /// `true` when values were dropped.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub truncated: bool,
}

/// The structured digest; [`render`] turns it into prompt text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SchemaDigest {
    pub tables: Vec<DigestTable>,
    pub enums: Vec<DigestEnum>,
    /// Lint findings already reported (`rule table.column`), max 30.
    pub known_issues: Vec<String>,
}

/// Truncate to at most `max` characters, ending in `…` when anything was cut.
pub(crate) fn truncate_chars(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

/// Collapse whitespace runs (including newlines) to single spaces.
fn squash(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Short type label for the digest. `native` is only used for `Custom`.
pub fn type_label(ty: &CanonicalType, native: &str) -> String {
    match ty {
        CanonicalType::Int { size, signed } => {
            let base = match size {
                IntSize::Small => "smallint",
                IntSize::Regular => "int",
                IntSize::Big => "bigint",
            };
            if *signed {
                base.to_string()
            } else {
                format!("u{base}")
            }
        }
        CanonicalType::Float { precision } => match precision {
            FloatPrecision::Single => "float".into(),
            FloatPrecision::Double => "double".into(),
        },
        CanonicalType::Decimal { precision, scale } => format!("dec({precision},{scale})"),
        CanonicalType::Text { max: None } => "text".into(),
        CanonicalType::Text { max: Some(n) } => format!("text({n})"),
        CanonicalType::Bool => "bool".into(),
        CanonicalType::DateTime { with_tz, .. } => if *with_tz { "tstz" } else { "ts" }.into(),
        CanonicalType::Date => "date".into(),
        CanonicalType::Time { with_tz, .. } => if *with_tz { "timetz" } else { "time" }.into(),
        CanonicalType::Json => "json".into(),
        CanonicalType::Uuid => "uuid".into(),
        CanonicalType::Binary { max: None } => "bin".into(),
        CanonicalType::Binary { max: Some(n) } => format!("bin({n})"),
        CanonicalType::Enum { name } => format!("enum:{name}"),
        CanonicalType::Array { element } => format!("array<{}>", type_label(element, "")),
        CanonicalType::Custom { raw } => {
            let src = if native.trim().is_empty() {
                raw
            } else {
                native
            };
            format!(
                "custom:{}",
                src.split_whitespace().collect::<Vec<_>>().join("_")
            )
        }
    }
}

/// `(table, column)` → `(target table, target column, soft)`; first reference
/// to a column wins.
type RefIndex = HashMap<(String, String), (String, String, bool)>;

fn index_refs(schema: &Schema) -> RefIndex {
    let mut out = RefIndex::new();
    for t in &schema.tables {
        for fk in &t.foreign_keys {
            for (i, c) in fk.columns.iter().enumerate() {
                let Some(target) = fk.ref_columns.get(i).or(fk.ref_columns.first()) else {
                    continue;
                };
                out.entry((t.name.clone(), c.clone())).or_insert((
                    fk.ref_table.clone(),
                    target.clone(),
                    !fk.enforced,
                ));
            }
        }
    }
    for r in &schema.references {
        for (i, c) in r.from_columns.iter().enumerate() {
            let Some(target) = r.to_columns.get(i).or(r.to_columns.first()) else {
                continue;
            };
            out.entry((r.from_table.clone(), c.clone())).or_insert((
                r.to_table.clone(),
                target.clone(),
                true,
            ));
        }
    }
    out
}

fn column_flags(t: &Table, c: &Column) -> Vec<String> {
    let pk: &[String] = t.primary_key.as_ref().map_or(&[], |p| &p.columns);
    let mut flags = Vec::new();
    if pk.len() == 1 && pk[0] == c.name {
        flags.push("PK".to_string());
    }
    if c.is_auto_increment {
        flags.push("AI".into());
    }
    if !c.nullable && !pk.contains(&c.name) {
        flags.push("NN".into());
    }
    let unique = t.indexes.iter().any(|i| {
        i.unique && i.partial_predicate.is_none() && i.columns.len() == 1 && i.columns[0] == c.name
    });
    if unique {
        flags.push("UQ".into());
    }
    if let Some(d) = &c.default {
        flags.push(format!("DEF={}", truncate_chars(&squash(d), DEFAULT_MAX)));
    }
    flags
}

fn table_keys(t: &Table) -> Vec<String> {
    let mut keys = Vec::new();
    if let Some(pk) = t.primary_key.as_ref().filter(|p| p.columns.len() > 1) {
        keys.push(format!("PK({})", pk.columns.join(",")));
    }
    for i in &t.indexes {
        let single_unique = i.unique && i.partial_predicate.is_none() && i.columns.len() == 1;
        if single_unique {
            continue; // shown as the column's UQ flag
        }
        let kind = if i.unique { "UQ" } else { "IDX" };
        keys.push(format!("{kind}({})", i.columns.join(",")));
    }
    keys
}

fn digest_table(t: &Table, refs: &RefIndex) -> DigestTable {
    let columns = t
        .columns
        .iter()
        .map(|c| {
            let r = refs.get(&(t.name.clone(), c.name.clone()));
            DigestColumn {
                name: c.name.clone(),
                ty: type_label(&c.canonical_type, &c.native_type),
                flags: column_flags(t, c),
                reference: r.map(|(tt, tc, _)| format!("{tt}.{tc}")),
                soft: r.is_some_and(|(_, _, soft)| *soft),
            }
        })
        .collect();
    DigestTable {
        name: t.name.clone(),
        comment: t
            .comment
            .as_ref()
            .map(|c| truncate_chars(&squash(c), COMMENT_MAX))
            .filter(|c| !c.is_empty()),
        columns,
        keys: table_keys(t),
        context_only: false,
    }
}

fn enum_names(ty: &CanonicalType, out: &mut HashSet<String>) {
    match ty {
        CanonicalType::Enum { name } => {
            out.insert(name.clone());
        }
        CanonicalType::Array { element } => enum_names(element, out),
        _ => {}
    }
}

fn known_issue(f: &Finding) -> String {
    match (&f.table, &f.column) {
        (Some(t), Some(c)) => format!("{} {t}.{c}", f.rule),
        (Some(t), None) => format!("{} {t}", f.rule),
        _ => f.rule.clone(),
    }
}

/// Build the digest of `schema`.
///
/// `scope` selects tables by index (declaration order is kept); `None` means
/// the whole schema. A scoped digest also lists, as context-only tables, every
/// table outside the scope that a selected column references; carries only the
/// enums the selected tables use; and echoes only lint findings on selected
/// tables. An unscoped digest carries every enum and finding.
pub fn build_digest(
    schema: &Schema,
    findings: &[Finding],
    scope: Option<&[usize]>,
) -> SchemaDigest {
    let refs = index_refs(schema);
    let mut picked: Vec<usize> = match scope {
        Some(s) => s
            .iter()
            .copied()
            .filter(|i| *i < schema.tables.len())
            .collect(),
        None => (0..schema.tables.len()).collect(),
    };
    picked.sort_unstable();
    picked.dedup();
    let chosen: Vec<&Table> = picked.iter().map(|&i| &schema.tables[i]).collect();
    let mut tables: Vec<DigestTable> = chosen.iter().map(|t| digest_table(t, &refs)).collect();
    let names: HashSet<&str> = chosen.iter().map(|t| t.name.as_str()).collect();

    let enums = digest_enums(schema, &chosen, scope.is_some());
    let known_issues = findings
        .iter()
        .filter(|f| scope.is_none() || f.table.as_deref().is_some_and(|t| names.contains(t)))
        .take(KNOWN_ISSUES_MAX)
        .map(known_issue)
        .collect();
    if scope.is_some() {
        let context = context_tables(schema, &tables, &names);
        tables.extend(context);
    }
    SchemaDigest {
        tables,
        enums,
        known_issues,
    }
}

/// Enums for the digest: all of them, or (when `only_used`) just those the
/// chosen tables' columns use.
fn digest_enums(schema: &Schema, chosen: &[&Table], only_used: bool) -> Vec<DigestEnum> {
    let mut used = HashSet::new();
    for t in chosen {
        for c in &t.columns {
            enum_names(&c.canonical_type, &mut used);
        }
    }
    schema
        .enums
        .iter()
        .filter(|e| !only_used || used.contains(&e.name))
        .map(|e| DigestEnum {
            name: e.name.clone(),
            values: e.values.iter().take(ENUM_VALUES_MAX).cloned().collect(),
            truncated: e.values.len() > ENUM_VALUES_MAX,
        })
        .collect()
}

/// Name-only entries for tables referenced from the shown tables.
fn context_tables(
    schema: &Schema,
    shown: &[DigestTable],
    names: &HashSet<&str>,
) -> Vec<DigestTable> {
    let mut wanted: HashSet<&str> = HashSet::new();
    for t in shown {
        for c in &t.columns {
            if let Some((target, _)) = c.reference.as_deref().and_then(|r| r.split_once('.')) {
                wanted.insert(target);
            }
        }
    }
    schema
        .tables
        .iter()
        .filter(|t| wanted.contains(t.name.as_str()) && !names.contains(t.name.as_str()))
        .map(|t| DigestTable {
            name: t.name.clone(),
            comment: None,
            columns: Vec::new(),
            keys: Vec::new(),
            context_only: true,
        })
        .collect()
}

/// Render the digest as the prompt's line-oriented text (no trailing newline).
pub fn render(d: &SchemaDigest) -> String {
    let mut lines: Vec<String> = Vec::new();
    for t in &d.tables {
        if t.context_only {
            lines.push(format!("~T {}", t.name));
            continue;
        }
        match &t.comment {
            Some(c) => lines.push(format!("T {} \"{}\"", t.name, c.replace('"', "'"))),
            None => lines.push(format!("T {}", t.name)),
        }
        for c in &t.columns {
            lines.push(render_column(c));
        }
        lines.extend(t.keys.iter().map(|k| format!("  {k}")));
    }
    for e in &d.enums {
        let tail = if e.truncated { "|…" } else { "" };
        lines.push(format!("E {}: {}{tail}", e.name, e.values.join("|")));
    }
    lines.extend(d.known_issues.iter().map(|k| format!("L {k}")));
    lines.join("\n")
}

fn render_column(c: &DigestColumn) -> String {
    let mut parts = vec![c.name.clone(), c.ty.clone()];
    parts.extend(c.flags.iter().cloned());
    if let Some(r) = &c.reference {
        parts.push(format!("{}>{r}", if c.soft { "~" } else { "" }));
    }
    format!("  {}", parts.join(" "))
}

/// Conservative token estimate: ASCII ≈ 3.5 chars per token, every non-ASCII
/// character counts as a whole token.
pub fn estimate_tokens(text: &str) -> u32 {
    let ascii = text.chars().filter(char::is_ascii).count() as u32;
    let other = text.chars().count() as u32 - ascii;
    (ascii * 2).div_ceil(7) + other
}
