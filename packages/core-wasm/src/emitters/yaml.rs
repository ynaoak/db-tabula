//! IR → YAML emitter.
//!
//! Produces a compact, human- and AI-readable YAML rendering of the schema.
//! Hand-written (no YAML crate dependency, to keep the wasm small): the IR shape
//! is regular, so emitting valid YAML is a matter of careful indentation and
//! scalar quoting.

use crate::emitters::tabula::type_name;
use crate::ir::{Column, ForeignKey, Index, ReferentialAction, Schema, Table};

/// Render a [`Schema`] as YAML.
pub fn emit(schema: &Schema) -> String {
    let mut out = String::new();

    if !schema.name.is_empty() {
        out.push_str(&format!("schema: {}\n", scalar(&schema.name)));
    }

    if !schema.enums.is_empty() {
        out.push_str("enums:\n");
        for e in &schema.enums {
            let values = e
                .values
                .iter()
                .map(|v| scalar(v))
                .collect::<Vec<_>>()
                .join(", ");
            out.push_str(&format!("  {}: [{}]\n", scalar(&e.name), values));
        }
    }

    out.push_str("tables:\n");
    for t in &schema.tables {
        out.push_str(&emit_table(t));
    }
    out
}

fn emit_table(t: &Table) -> String {
    let mut out = String::new();
    out.push_str(&format!("  {}:\n", scalar(&t.name)));
    if let Some(s) = &t.schema {
        out.push_str(&format!("    schema: {}\n", scalar(s)));
    }
    if let Some(c) = &t.comment {
        out.push_str(&format!("    comment: {}\n", scalar(c)));
    }

    out.push_str("    columns:\n");
    for col in &t.columns {
        out.push_str(&emit_column(col));
    }

    if let Some(pk) = &t.primary_key {
        out.push_str(&format!(
            "    primary_key: [{}]\n",
            join_scalars(&pk.columns)
        ));
    }

    if !t.indexes.is_empty() {
        out.push_str("    indexes:\n");
        for idx in &t.indexes {
            out.push_str(&emit_index(idx));
        }
    }

    if !t.foreign_keys.is_empty() {
        out.push_str("    foreign_keys:\n");
        for fk in &t.foreign_keys {
            out.push_str(&emit_fk(fk));
        }
    }

    if !t.checks.is_empty() {
        out.push_str("    checks:\n");
        for c in &t.checks {
            out.push_str(&format!("      - {}\n", scalar(&c.expression)));
        }
    }
    out
}

fn emit_column(col: &Column) -> String {
    let mut attrs: Vec<String> = vec![format!("type: {}", scalar(&type_name(&col.canonical_type)))];
    if col.nullable {
        attrs.push("nullable: true".into());
    }
    if col.is_auto_increment {
        attrs.push("auto: true".into());
    }
    if let Some(d) = &col.default {
        attrs.push(format!("default: {}", scalar(d)));
    }
    if let Some(g) = &col.generated {
        attrs.push(format!(
            "generated: {{ expr: {}, stored: {} }}",
            scalar(&g.expression),
            g.stored
        ));
    }
    if let Some(c) = &col.comment {
        attrs.push(format!("comment: {}", scalar(c)));
    }
    format!("      {}: {{ {} }}\n", scalar(&col.name), attrs.join(", "))
}

fn emit_index(idx: &Index) -> String {
    let mut attrs = vec![format!("columns: [{}]", join_scalars(&idx.columns))];
    if idx.unique {
        attrs.push("unique: true".into());
    }
    if let Some(p) = &idx.partial_predicate {
        attrs.push(format!("where: {}", scalar(p)));
    }
    format!("      - {{ {} }}\n", attrs.join(", "))
}

fn emit_fk(fk: &ForeignKey) -> String {
    let target = match &fk.ref_schema {
        Some(s) => format!("{s}.{}", fk.ref_table),
        None => fk.ref_table.clone(),
    };
    let mut attrs = vec![
        format!("columns: [{}]", join_scalars(&fk.columns)),
        format!("references: {}", scalar(&target)),
        format!("ref_columns: [{}]", join_scalars(&fk.ref_columns)),
    ];
    if let Some(a) = &fk.on_delete {
        attrs.push(format!("on_delete: {}", action_str(a)));
    }
    if let Some(a) = &fk.on_update {
        attrs.push(format!("on_update: {}", action_str(a)));
    }
    format!("      - {{ {} }}\n", attrs.join(", "))
}

fn action_str(a: &ReferentialAction) -> &'static str {
    match a {
        ReferentialAction::Cascade => "cascade",
        ReferentialAction::SetNull => "set_null",
        ReferentialAction::SetDefault => "set_default",
        ReferentialAction::Restrict => "restrict",
        ReferentialAction::NoAction => "no_action",
    }
}

fn join_scalars(items: &[String]) -> String {
    items
        .iter()
        .map(|s| scalar(s))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Render a YAML scalar, double-quoting when the bare form would be unsafe or
/// ambiguous (special chars, leading/trailing space, or boolean/null/number
/// look-alikes).
fn scalar(s: &str) -> String {
    let needs_quote = s.is_empty()
        || s != s.trim()
        || s.chars().any(|c| {
            matches!(
                c,
                ':' | '#'
                    | '{'
                    | '}'
                    | '['
                    | ']'
                    | ','
                    | '&'
                    | '*'
                    | '!'
                    | '|'
                    | '>'
                    | '\''
                    | '"'
                    | '%'
                    | '@'
                    | '`'
                    | '\n'
            )
        })
        || is_reserved_scalar(s);
    if needs_quote {
        format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
    } else {
        s.to_string()
    }
}

fn is_reserved_scalar(s: &str) -> bool {
    let l = s.to_lowercase();
    matches!(l.as_str(), "true" | "false" | "null" | "yes" | "no" | "~") || s.parse::<f64>().is_ok()
}

// ─── Tests ─────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parsers::sql_pg;

    #[test]
    fn emits_tables_and_columns() {
        let sql =
            "CREATE TABLE users (id BIGSERIAL PRIMARY KEY, email VARCHAR(255) NOT NULL, bio TEXT);";
        let schema = sql_pg::parse(sql).expect("parse");
        let y = emit(&schema);
        assert!(y.contains("tables:\n"));
        assert!(y.contains("  users:\n"));
        assert!(y.contains("type: bigint"));
        assert!(y.contains("auto: true"));
        assert!(y.contains("nullable: true")); // bio
        assert!(y.contains("primary_key: [id]"));
    }

    #[test]
    fn emits_fk_and_enum() {
        let sql = "CREATE TYPE role AS ENUM ('a','b');
            CREATE TABLE users (id INT PRIMARY KEY);
            CREATE TABLE posts (id INT PRIMARY KEY, uid INT NOT NULL,
                CONSTRAINT fk FOREIGN KEY (uid) REFERENCES users(id) ON DELETE CASCADE);";
        let schema = sql_pg::parse(sql).expect("parse");
        let y = emit(&schema);
        assert!(y.contains("enums:\n"));
        assert!(y.contains("foreign_keys:\n"));
        assert!(y.contains("on_delete: cascade"));
        assert!(y.contains("references: users"));
    }
}
