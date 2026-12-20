//! IR → Markdown data-dictionary emitter.
//!
//! Produces a human- and AI-readable document: one section per table with a
//! columns table (type, nullability, key, default, notes) plus foreign keys,
//! indexes, and checks. Great for prompting an LLM or pasting into docs.

use crate::emitters::tabula::type_name;
use crate::ir::{
    Column, ForeignKey, Index, ReferentialAction, Schema, Table, TriggerEvent, TriggerForEach,
    TriggerTiming,
};

/// Render a [`Schema`] as a Markdown data dictionary.
pub fn emit(schema: &Schema) -> String {
    let mut out = String::new();
    let title = if schema.name.is_empty() {
        "Schema"
    } else {
        &schema.name
    };
    out.push_str(&format!("# {title}\n"));

    if !schema.enums.is_empty() {
        out.push_str("\n## Enums\n\n");
        for e in &schema.enums {
            let name = qualified(e.schema.as_deref(), &e.name);
            out.push_str(&format!("- **{name}**: {}\n", e.values.join(", ")));
        }
    }

    for t in &schema.tables {
        out.push_str(&emit_table(t));
    }

    if !schema.functions.is_empty() {
        out.push_str("\n## Functions\n\n");
        for f in &schema.functions {
            let sig = format!("{}({})", f.name, f.params.as_deref().unwrap_or(""));
            let ret = f
                .returns
                .as_deref()
                .map(|r| format!(" → {r}"))
                .unwrap_or_default();
            let lang = f
                .language
                .as_deref()
                .map(|l| format!(" [{l}]"))
                .unwrap_or_default();
            out.push_str(&format!("- **{sig}**{ret}{lang}\n"));
        }
    }

    if !schema.triggers.is_empty() {
        out.push_str("\n## Triggers\n\n");
        for tr in &schema.triggers {
            let timing = match tr.timing {
                TriggerTiming::Before => "BEFORE",
                TriggerTiming::After => "AFTER",
                TriggerTiming::InsteadOf => "INSTEAD OF",
            };
            let events = tr
                .events
                .iter()
                .map(|e| match e {
                    TriggerEvent::Insert => "INSERT".to_string(),
                    TriggerEvent::Delete => "DELETE".to_string(),
                    TriggerEvent::Truncate => "TRUNCATE".to_string(),
                    TriggerEvent::Update { columns } if columns.is_empty() => "UPDATE".to_string(),
                    TriggerEvent::Update { columns } => format!("UPDATE OF {}", columns.join(", ")),
                })
                .collect::<Vec<_>>()
                .join(" OR ");
            let each = match tr.for_each {
                TriggerForEach::Row => "row",
                TriggerForEach::Statement => "statement",
            };
            out.push_str(&format!(
                "- **{}** on `{}` — {timing} {events}, per {each}",
                tr.name, tr.table
            ));
            if let Some(w) = &tr.when {
                out.push_str(&format!(" when `{w}`"));
            }
            out.push_str(&format!(" → `{}`\n", tr.action));
        }
    }
    out
}

fn emit_table(t: &Table) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "\n## {}\n",
        qualified(t.schema.as_deref(), &t.name)
    ));
    if let Some(comment) = &t.comment {
        out.push_str(&format!("\n{comment}\n"));
    }

    let pk_cols: Vec<&str> = t
        .primary_key
        .as_ref()
        .map(|pk| pk.columns.iter().map(String::as_str).collect())
        .unwrap_or_default();
    let unique_cols: Vec<&str> = t
        .indexes
        .iter()
        .filter(|i| i.unique && i.columns.len() == 1)
        .map(|i| i.columns[0].as_str())
        .collect();

    out.push_str("\n| Column | Type | Null | Key | Default | Notes |\n");
    out.push_str("|---|---|---|---|---|---|\n");
    for col in &t.columns {
        out.push_str(&emit_row(col, &pk_cols, &unique_cols));
    }

    // Foreign keys
    let fks: Vec<String> = t.foreign_keys.iter().map(fk_line).collect();
    if !fks.is_empty() {
        out.push_str("\n**Foreign keys**\n");
        for line in fks {
            out.push_str(&format!("- {line}\n"));
        }
    }

    // Indexes (multi-column or named; single-column unique already shown as Key)
    let idxs: Vec<String> = t
        .indexes
        .iter()
        .filter(|i| !(i.unique && i.columns.len() == 1))
        .map(index_line)
        .collect();
    if !idxs.is_empty() {
        out.push_str("\n**Indexes**\n");
        for line in idxs {
            out.push_str(&format!("- {line}\n"));
        }
    }

    // Checks
    if !t.checks.is_empty() {
        out.push_str("\n**Checks**\n");
        for c in &t.checks {
            out.push_str(&format!("- `{}`\n", c.expression));
        }
    }
    out
}

fn emit_row(col: &Column, pk_cols: &[&str], unique_cols: &[&str]) -> String {
    let ty = type_name(&col.canonical_type);
    let null = if col.nullable { "YES" } else { "NO" };
    let mut keys: Vec<&str> = Vec::new();
    if pk_cols.contains(&col.name.as_str()) {
        keys.push("PK");
    }
    if col.is_auto_increment {
        keys.push("auto");
    }
    if unique_cols.contains(&col.name.as_str()) {
        keys.push("unique");
    }
    let key = keys.join(", ");
    let default = col.default.as_deref().unwrap_or("");
    let notes = col.comment.as_deref().unwrap_or("");
    format!(
        "| {} | `{}` | {} | {} | {} | {} |\n",
        md_escape(&col.name),
        ty,
        null,
        key,
        md_escape(default),
        md_escape(notes)
    )
}

fn fk_line(fk: &ForeignKey) -> String {
    let cols = fk.columns.join(", ");
    let ref_cols = fk.ref_columns.join(", ");
    let target = qualified(fk.ref_schema.as_deref(), &fk.ref_table);
    let mut s = format!("({cols}) → {target}({ref_cols})");
    if let Some(a) = &fk.on_delete {
        s.push_str(&format!(" on delete {}", action_str(a)));
    }
    if let Some(a) = &fk.on_update {
        s.push_str(&format!(" on update {}", action_str(a)));
    }
    s
}

fn index_line(idx: &Index) -> String {
    let kind = if idx.unique { "unique " } else { "" };
    let mut s = format!("{kind}({})", idx.columns.join(", "));
    if let Some(p) = &idx.partial_predicate {
        s.push_str(&format!(" where {p}"));
    }
    s
}

fn action_str(a: &ReferentialAction) -> &'static str {
    match a {
        ReferentialAction::Cascade => "cascade",
        ReferentialAction::SetNull => "set null",
        ReferentialAction::SetDefault => "set default",
        ReferentialAction::Restrict => "restrict",
        ReferentialAction::NoAction => "no action",
    }
}

fn qualified(schema: Option<&str>, name: &str) -> String {
    match schema {
        Some(s) => format!("{s}.{name}"),
        None => name.to_string(),
    }
}

/// Escape Markdown table-breaking characters in cell text.
fn md_escape(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('|', "\\|")
        .replace('\n', " ")
}

// ─── Tests ─────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parsers::sql_pg;

    #[test]
    fn emits_table_section() {
        let sql = "CREATE TABLE users (id BIGSERIAL PRIMARY KEY, email VARCHAR(255) NOT NULL UNIQUE, bio TEXT);";
        let schema = sql_pg::parse(sql).expect("parse");
        let md = emit(&schema);
        assert!(md.contains("## users"));
        assert!(md.contains("| Column | Type | Null | Key | Default | Notes |"));
        assert!(md.contains("| id | `bigint` | NO | PK, auto |"));
        assert!(md.contains("| bio | `text` | YES |"));
    }

    #[test]
    fn emits_fk_and_enum() {
        let sql = "CREATE TYPE role AS ENUM ('a','b');
            CREATE TABLE users (id INT PRIMARY KEY);
            CREATE TABLE posts (id INT PRIMARY KEY, uid INT NOT NULL,
                CONSTRAINT fk FOREIGN KEY (uid) REFERENCES users(id) ON DELETE CASCADE);";
        let schema = sql_pg::parse(sql).expect("parse");
        let md = emit(&schema);
        assert!(md.contains("## Enums"));
        assert!(md.contains("**Foreign keys**"));
        assert!(md.contains("on delete cascade"));
    }
}
