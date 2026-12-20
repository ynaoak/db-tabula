//! IR → Tabula DSL (`.tbl`) emitter.
//!
//! Tabula DSL is a concise, line-oriented authoring format: one column per
//! line, NOT NULL by default (nullable types carry a trailing `?`), and
//! `@`-prefixed flags. It maps 1:1 to the IR, so anything imported from SQL /
//! DBML can be written back out as a compact `.tbl` document.

use crate::ir::{
    CanonicalType, Column, EnumType, FloatPrecision, ForeignKey, Function, Index, IntSize,
    PrimaryKey, ReferentialAction, Schema, Table, Trigger, TriggerEvent, TriggerForEach,
    TriggerTiming,
};

/// Render a [`Schema`] as Tabula DSL.
pub fn emit(schema: &Schema) -> String {
    let mut blocks: Vec<String> = Vec::new();

    if !schema.name.is_empty() {
        blocks.push(format!("schema {}", ident(&schema.name)));
    }

    for e in &schema.enums {
        blocks.push(emit_enum(e));
    }

    for t in &schema.tables {
        blocks.push(emit_table(t));
    }

    // `functions { … }` and `triggers { … }` are top-level objects listing
    // entries by name.
    if !schema.functions.is_empty() {
        let mut b = String::from("functions {\n");
        for f in &schema.functions {
            b.push_str(&format!("  {}\n", emit_function_entry(f)));
        }
        b.push('}');
        blocks.push(b);
    }
    if !schema.triggers.is_empty() {
        let mut b = String::from("triggers {\n");
        for tr in &schema.triggers {
            b.push_str(&format!("  {}\n", emit_trigger_entry(tr)));
        }
        b.push('}');
        blocks.push(b);
    }

    let mut out = blocks.join("\n\n");
    out.push('\n');
    out
}

fn emit_function_entry(f: &Function) -> String {
    let mut s = ident(&f.name);
    if let Some(p) = &f.params {
        s.push_str(&format!(" @params {}", string_lit(p)));
    }
    if let Some(r) = &f.returns {
        s.push_str(&format!(" @returns {r}"));
    }
    if let Some(l) = &f.language {
        s.push_str(&format!(" @lang {l}"));
    }
    s.push_str(&format!(" @do {}", string_lit(&f.body)));
    s
}

/// Canonical type → Tabula type token. Shared with the YAML / Markdown emitters
/// so all of db-tabula's neutral outputs use one type vocabulary.
pub(crate) fn type_name(ct: &CanonicalType) -> String {
    match ct {
        CanonicalType::Int { size, .. } => match size {
            IntSize::Small => "smallint",
            IntSize::Regular => "int",
            IntSize::Big => "bigint",
        }
        .into(),
        CanonicalType::Float { precision } => match precision {
            FloatPrecision::Single => "float",
            FloatPrecision::Double => "double",
        }
        .into(),
        CanonicalType::Decimal { precision, scale } => {
            if *precision > 0 {
                format!("decimal({precision},{scale})")
            } else {
                "decimal".into()
            }
        }
        CanonicalType::Text { max: None } => "text".into(),
        CanonicalType::Text { max: Some(m) } => {
            if *m == u32::MAX {
                "varchar".into()
            } else {
                format!("varchar({m})")
            }
        }
        CanonicalType::Bool => "bool".into(),
        CanonicalType::DateTime { with_tz: true, .. } => "timestamptz".into(),
        CanonicalType::DateTime { with_tz: false, .. } => "timestamp".into(),
        CanonicalType::Date => "date".into(),
        CanonicalType::Time { with_tz: true, .. } => "timetz".into(),
        CanonicalType::Time { with_tz: false, .. } => "time".into(),
        CanonicalType::Json => "json".into(),
        CanonicalType::Uuid => "uuid".into(),
        CanonicalType::Binary { .. } => "bytes".into(),
        CanonicalType::Enum { name } => name.clone(),
        CanonicalType::Array { element } => format!("{}[]", type_name(element)),
        CanonicalType::Custom { raw } => raw.clone(),
    }
}

// ─── Enum ──────────────────────────────────────────────────────────────────

fn emit_enum(e: &EnumType) -> String {
    let values = e
        .values
        .iter()
        .map(|v| ident(v))
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "enum {} {{ {} }}",
        qualified(e.schema.as_deref(), &e.name),
        values
    )
}

// ─── Table ─────────────────────────────────────────────────────────────────

fn emit_table(t: &Table) -> String {
    let inline_pk: Option<&str> = match &t.primary_key {
        Some(PrimaryKey { columns, .. }) if columns.len() == 1 => Some(columns[0].as_str()),
        _ => None,
    };
    // Single-column FKs render inline on the column.
    let inline_fks: Vec<&ForeignKey> = t
        .foreign_keys
        .iter()
        .filter(|fk| fk.columns.len() == 1)
        .collect();

    // Column width for alignment of the type column.
    let name_w = t
        .columns
        .iter()
        .map(|c| ident(&c.name).len())
        .max()
        .unwrap_or(0);
    let type_w = t
        .columns
        .iter()
        .map(|c| type_token(c).len())
        .max()
        .unwrap_or(0);

    let mut lines: Vec<String> = Vec::new();
    lines.push(format!(
        "table {} {{",
        qualified(t.schema.as_deref(), &t.name)
    ));

    for col in &t.columns {
        let flags = column_flags(col, inline_pk, &inline_fks);
        let name = ident(&col.name);
        let ty = type_token(col);
        let mut line = format!("  {name:<name_w$}  {ty:<type_w$}");
        if !flags.is_empty() {
            line.push_str("  ");
            line.push_str(&flags);
        }
        lines.push(line.trim_end().to_string());
    }

    // Composite PK.
    if let Some(pk) = &t.primary_key {
        if pk.columns.len() > 1 {
            lines.push(format!("  pk ({})", join_idents(&pk.columns)));
        }
    }
    // Unique / non-unique / partial indexes.
    for idx in &t.indexes {
        lines.push(format!("  {}", emit_index(idx)));
    }
    // Composite (multi-column) FKs.
    for fk in t.foreign_keys.iter().filter(|fk| fk.columns.len() != 1) {
        lines.push(format!("  {}", emit_fk(fk)));
    }
    for check in &t.checks {
        lines.push(format!("  check {}", string_lit(&check.expression)));
    }
    if let Some(note) = &t.comment {
        lines.push(format!("  @note {}", string_lit(note)));
    }

    lines.push("}".to_string());
    lines.join("\n")
}

fn type_token(col: &Column) -> String {
    let base = type_name(&col.canonical_type);
    if col.nullable {
        format!("{base}?")
    } else {
        base
    }
}

fn column_flags(col: &Column, inline_pk: Option<&str>, inline_fks: &[&ForeignKey]) -> String {
    let mut parts: Vec<String> = Vec::new();
    if inline_pk == Some(col.name.as_str()) {
        parts.push("@pk".to_string());
    }
    if col.is_auto_increment {
        parts.push("@auto".to_string());
    }
    if let Some(default) = &col.default {
        parts.push(format!("= {}", default_value(default)));
    }
    if let Some(fk) = inline_fks.iter().find(|fk| fk.columns[0] == col.name) {
        parts.push(emit_inline_fk(fk));
    }
    if let Some(gen) = &col.generated {
        let v = if gen.stored { "" } else { " virtual" };
        parts.push(format!("@gen({}){v}", string_lit(&gen.expression)));
    }
    if let Some(note) = &col.comment {
        parts.push(format!("@note {}", string_lit(note)));
    }
    parts.join(" ")
}

/// A trigger entry inside the `triggers { … }` block, e.g.
/// `touch @on users @before update @func touch_updated` (NAME first).
fn emit_trigger_entry(t: &Trigger) -> String {
    let timing = match t.timing {
        TriggerTiming::Before => "before",
        TriggerTiming::After => "after",
        TriggerTiming::InsteadOf => "insteadof",
    };
    let events = t
        .events
        .iter()
        .map(|e| match e {
            TriggerEvent::Insert => "insert".to_string(),
            TriggerEvent::Delete => "delete".to_string(),
            TriggerEvent::Truncate => "truncate".to_string(),
            TriggerEvent::Update { columns } if columns.is_empty() => "update".to_string(),
            TriggerEvent::Update { columns } => format!("update({})", join_idents(columns)),
        })
        .collect::<Vec<_>>()
        .join(", ");
    let mut s = format!(
        "{} @on {} @{timing} {events}",
        ident(&t.name),
        ident(&t.table)
    );
    if matches!(t.for_each, TriggerForEach::Statement) {
        s.push_str(" @statement");
    }
    if let Some(w) = &t.when {
        s.push_str(&format!(" @when {}", string_lit(w)));
    }
    // `EXECUTE FUNCTION name()` round-trips to the `@func name` shorthand.
    match func_shorthand(&t.action) {
        Some(f) => s.push_str(&format!(" @func {f}")),
        None => s.push_str(&format!(" @do {}", string_lit(&t.action))),
    }
    s
}

/// Recognise an `EXECUTE FUNCTION <ident>()` action so it can round-trip as the
/// `@func <ident>` shorthand.
fn func_shorthand(action: &str) -> Option<String> {
    let a = action.trim();
    let rest = a.strip_prefix("EXECUTE FUNCTION ")?.strip_suffix("()")?;
    let name = rest.trim();
    let ok = !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    if ok {
        Some(name.to_string())
    } else {
        None
    }
}

fn emit_index(idx: &Index) -> String {
    let kind = if idx.unique { "unique" } else { "index" };
    let mut s = format!("{kind} ({})", join_idents(&idx.columns));
    if let Some(pred) = &idx.partial_predicate {
        s.push_str(&format!(" where {}", string_lit(pred)));
    }
    s
}

fn emit_inline_fk(fk: &ForeignKey) -> String {
    let target = endpoint(fk.ref_schema.as_deref(), &fk.ref_table, &fk.ref_columns);
    // `~>` marks a soft (non-constraint) reference; `->` an enforced FK.
    let arrow = if fk.enforced { "->" } else { "~>" };
    format!(
        "{arrow} {target}{}",
        ref_actions(fk.on_delete.as_ref(), fk.on_update.as_ref())
    )
}

fn emit_fk(fk: &ForeignKey) -> String {
    let target = endpoint(fk.ref_schema.as_deref(), &fk.ref_table, &fk.ref_columns);
    let arrow = if fk.enforced { "->" } else { "~>" };
    format!(
        "fk ({}) {arrow} {target}{}",
        join_idents(&fk.columns),
        ref_actions(fk.on_delete.as_ref(), fk.on_update.as_ref())
    )
}

fn ref_actions(
    on_delete: Option<&ReferentialAction>,
    on_update: Option<&ReferentialAction>,
) -> String {
    let mut s = String::new();
    if let Some(a) = on_delete {
        if matches!(a, ReferentialAction::Cascade) {
            s.push_str(" @cascade");
        } else {
            s.push_str(&format!(" @on_delete({})", action_word(a)));
        }
    }
    if let Some(a) = on_update {
        s.push_str(&format!(" @on_update({})", action_word(a)));
    }
    s
}

fn action_word(a: &ReferentialAction) -> &'static str {
    match a {
        ReferentialAction::Cascade => "cascade",
        ReferentialAction::SetNull => "set_null",
        ReferentialAction::SetDefault => "set_default",
        ReferentialAction::Restrict => "restrict",
        ReferentialAction::NoAction => "no_action",
    }
}

fn endpoint(schema: Option<&str>, table: &str, columns: &[String]) -> String {
    let base = qualified(schema, table);
    if columns.len() == 1 {
        format!("{base}.{}", ident(&columns[0]))
    } else {
        format!("{base}.({})", join_idents(columns))
    }
}

fn default_value(raw: &str) -> String {
    let t = raw.trim();
    if t.starts_with('\'') && t.ends_with('\'') && t.len() >= 2 {
        return t.to_string();
    }
    let lower = t.to_lowercase();
    if lower == "true" || lower == "false" || lower == "null" {
        return lower;
    }
    if t.parse::<f64>().is_ok() {
        return t.to_string();
    }
    format!("`{t}`")
}

// ─── Helpers ──────────────────────────────────────────────────────────────────

fn join_idents(cols: &[String]) -> String {
    cols.iter().map(|c| ident(c)).collect::<Vec<_>>().join(", ")
}

fn qualified(schema: Option<&str>, name: &str) -> String {
    match schema {
        Some(s) => format!("{}.{}", ident(s), ident(name)),
        None => ident(name),
    }
}

fn ident(s: &str) -> String {
    let simple = !s.is_empty()
        && s.chars()
            .next()
            .map(|c| c.is_ascii_alphabetic() || c == '_')
            .unwrap_or(false)
        && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    if simple {
        s.to_string()
    } else {
        format!("`{}`", s.replace('`', "\\`"))
    }
}

fn string_lit(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

// ─── Tests ─────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parsers::sql_pg;

    #[test]
    fn emits_compact_table() {
        let sql = "CREATE TABLE users (id BIGSERIAL PRIMARY KEY, email VARCHAR(255) NOT NULL UNIQUE, bio TEXT);";
        let schema = sql_pg::parse(sql).expect("parse");
        let tbl = emit(&schema);
        assert!(tbl.contains("table users {"));
        assert!(tbl.contains("@pk"));
        assert!(tbl.contains("@auto"));
        // bio is nullable → trailing `?` on the type
        assert!(tbl.contains("text?"));
        assert!(tbl.lines().any(|l| l.trim_start().starts_with("bio ")));
    }

    #[test]
    fn emits_inline_fk() {
        let sql = "
            CREATE TABLE users (id INT PRIMARY KEY);
            CREATE TABLE posts (id INT PRIMARY KEY, author_id INT NOT NULL,
                CONSTRAINT fk FOREIGN KEY (author_id) REFERENCES users(id) ON DELETE CASCADE);
        ";
        let schema = sql_pg::parse(sql).expect("parse");
        let tbl = emit(&schema);
        assert!(tbl.contains("-> users.id @cascade"));
    }
}
