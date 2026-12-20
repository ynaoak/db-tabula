//! IR → DBML emitter.
//!
//! Emits [DBML](https://dbml.dbdiagram.io/docs) from the Schema IR: a `Project`
//! block (when the schema is named), `Enum` blocks, `Table` blocks (columns,
//! inline settings, composite PK + indexes), and top-level `Ref:` lines for
//! foreign keys. Lossless within DBML's expressive range; features DBML cannot
//! represent (e.g. partial-index predicates) are preserved as `Note`s.

use crate::ir::{
    CanonicalType, Column, EnumType, FloatPrecision, ForeignKey, Index, IntSize, PrimaryKey,
    Reference, ReferentialAction, Schema, Table,
};

// ─── Public entry point ────────────────────────────────────────────────────

/// Render a [`Schema`] as DBML text.
pub fn emit(schema: &Schema) -> String {
    let mut blocks: Vec<String> = Vec::new();

    if !schema.name.is_empty() {
        blocks.push(format!(
            "Project {} {{\n  database_type: 'PostgreSQL'\n}}",
            quote_ident(&schema.name)
        ));
    }

    for e in &schema.enums {
        blocks.push(emit_enum(e));
    }

    for t in &schema.tables {
        blocks.push(emit_table(t));
    }

    // Foreign keys become top-level Ref lines. SQL parsers populate both
    // `table.foreign_keys` and the cross-table `schema.references` for the same
    // constraint, so track emitted signatures and skip references already
    // covered by a foreign key (avoids duplicate Refs round-tripping).
    let mut refs: Vec<String> = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    for t in &schema.tables {
        for fk in &t.foreign_keys {
            seen.push(ref_signature(
                &t.name,
                &fk.columns,
                &fk.ref_table,
                &fk.ref_columns,
            ));
            refs.push(emit_ref(t.schema.as_deref(), &t.name, fk));
        }
    }
    for r in &schema.references {
        let sig = ref_signature(&r.from_table, &r.from_columns, &r.to_table, &r.to_columns);
        if !seen.contains(&sig) {
            seen.push(sig);
            refs.push(emit_reference(r));
        }
    }
    if !refs.is_empty() {
        blocks.push(refs.join("\n"));
    }

    // Subject areas → `TableGroup` blocks.
    for area in &schema.subject_areas {
        let tables = area
            .tables
            .iter()
            .map(|t| format!("  {}", quote_ident(t)))
            .collect::<Vec<_>>()
            .join("\n");
        blocks.push(format!(
            "TableGroup {} {{\n{tables}\n}}",
            quote_ident(&area.name)
        ));
    }

    let mut out = blocks.join("\n\n");
    out.push('\n');
    out
}

// ─── Enum ──────────────────────────────────────────────────────────────────

fn emit_enum(e: &EnumType) -> String {
    let name = qualified(e.schema.as_deref(), &e.name);
    let values = e
        .values
        .iter()
        .map(|v| format!("  {}", quote_ident(v)))
        .collect::<Vec<_>>()
        .join("\n");
    format!("Enum {name} {{\n{values}\n}}")
}

// ─── Table ─────────────────────────────────────────────────────────────────

fn emit_table(t: &Table) -> String {
    let mut lines: Vec<String> = Vec::new();
    lines.push(format!(
        "Table {} {{",
        qualified(t.schema.as_deref(), &t.name)
    ));

    // A single-column PK is rendered inline on the column with `[pk]`.
    let inline_pk: Option<&str> = match &t.primary_key {
        Some(PrimaryKey { columns, .. }) if columns.len() == 1 => Some(columns[0].as_str()),
        _ => None,
    };

    for col in &t.columns {
        lines.push(format!("  {}", emit_column(col, inline_pk)));
    }

    // Composite PK and indexes go into an `indexes { ... }` block.
    let mut idx_lines: Vec<String> = Vec::new();
    if let Some(pk) = &t.primary_key {
        if pk.columns.len() > 1 {
            let cols = pk
                .columns
                .iter()
                .map(|c| quote_ident(c))
                .collect::<Vec<_>>()
                .join(", ");
            idx_lines.push(format!("    ({cols}) [pk]"));
        }
    }
    for idx in &t.indexes {
        idx_lines.push(format!("    {}", emit_index(idx)));
    }
    if !idx_lines.is_empty() {
        lines.push(String::new());
        lines.push("  indexes {".to_string());
        lines.extend(idx_lines);
        lines.push("  }".to_string());
    }

    if let Some(note) = &t.comment {
        lines.push(format!("  Note: '{}'", escape_single(note)));
    }

    lines.push("}".to_string());
    lines.join("\n")
}

fn emit_column(col: &Column, inline_pk: Option<&str>) -> String {
    let is_pk = inline_pk == Some(col.name.as_str());
    let mut settings: Vec<String> = Vec::new();

    if is_pk {
        settings.push("pk".to_string());
    }
    if col.is_auto_increment {
        settings.push("increment".to_string());
    }
    // PK and auto-increment columns are implicitly NOT NULL in DBML.
    if !col.nullable && !col.is_auto_increment && !is_pk {
        settings.push("not null".to_string());
    }
    if let Some(default) = &col.default {
        settings.push(format!("default: {}", emit_default(default)));
    }
    if let Some(comment) = &col.comment {
        settings.push(format!("note: '{}'", escape_single(comment)));
    }

    let set = if settings.is_empty() {
        String::new()
    } else {
        format!(" [{}]", settings.join(", "))
    };
    format!(
        "{} {}{}",
        quote_ident(&col.name),
        to_dbml(&col.canonical_type),
        set
    )
}

fn emit_index(idx: &Index) -> String {
    let mut settings: Vec<String> = Vec::new();
    if idx.unique {
        settings.push("unique".to_string());
    }
    if let Some(name) = &idx.name {
        settings.push(format!("name: '{}'", escape_single(name)));
    }
    if let Some(pred) = &idx.partial_predicate {
        // DBML has no partial-index syntax; preserve as a note for round-tripping.
        settings.push(format!("note: 'WHERE {}'", escape_single(pred)));
    }
    let set = if settings.is_empty() {
        String::new()
    } else {
        format!(" [{}]", settings.join(", "))
    };

    if idx.columns.len() == 1 {
        format!("{}{}", quote_ident(&idx.columns[0]), set)
    } else {
        let cols = idx
            .columns
            .iter()
            .map(|c| quote_ident(c))
            .collect::<Vec<_>>()
            .join(", ");
        format!("({cols}){set}")
    }
}

// ─── References ─────────────────────────────────────────────────────────────

fn emit_ref(from_schema: Option<&str>, from_table: &str, fk: &ForeignKey) -> String {
    let left = endpoint(from_schema, from_table, &fk.columns);
    let right = endpoint(fk.ref_schema.as_deref(), &fk.ref_table, &fk.ref_columns);
    let settings = ref_settings(fk.on_delete.as_ref(), fk.on_update.as_ref());
    format!("Ref: {left} > {right}{settings}")
}

fn ref_signature(from: &str, from_cols: &[String], to: &str, to_cols: &[String]) -> String {
    format!(
        "{from}({})->{to}({})",
        from_cols.join(","),
        to_cols.join(",")
    )
}

fn emit_reference(r: &Reference) -> String {
    let left = endpoint(r.from_schema.as_deref(), &r.from_table, &r.from_columns);
    let right = endpoint(r.to_schema.as_deref(), &r.to_table, &r.to_columns);
    let settings = ref_settings(r.on_delete.as_ref(), r.on_update.as_ref());
    format!("Ref: {left} > {right}{settings}")
}

fn endpoint(schema: Option<&str>, table: &str, columns: &[String]) -> String {
    let base = qualified(schema, table);
    if columns.len() == 1 {
        format!("{base}.{}", quote_ident(&columns[0]))
    } else {
        let cols = columns
            .iter()
            .map(|c| quote_ident(c))
            .collect::<Vec<_>>()
            .join(", ");
        format!("{base}.({cols})")
    }
}

fn ref_settings(
    on_delete: Option<&ReferentialAction>,
    on_update: Option<&ReferentialAction>,
) -> String {
    let mut parts: Vec<String> = Vec::new();
    if let Some(a) = on_delete {
        parts.push(format!("delete: {}", action_str(a)));
    }
    if let Some(a) = on_update {
        parts.push(format!("update: {}", action_str(a)));
    }
    if parts.is_empty() {
        String::new()
    } else {
        format!(" [{}]", parts.join(", "))
    }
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

// ─── Types ──────────────────────────────────────────────────────────────────

/// Map a canonical type to a conventional DBML type token.
fn to_dbml(ct: &CanonicalType) -> String {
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
        CanonicalType::Bool => "boolean".into(),
        CanonicalType::DateTime { with_tz: true, .. } => "timestamptz".into(),
        CanonicalType::DateTime { with_tz: false, .. } => "timestamp".into(),
        CanonicalType::Date => "date".into(),
        CanonicalType::Time { with_tz: true, .. } => "timetz".into(),
        CanonicalType::Time { with_tz: false, .. } => "time".into(),
        CanonicalType::Json => "json".into(),
        CanonicalType::Uuid => "uuid".into(),
        CanonicalType::Binary { .. } => "blob".into(),
        CanonicalType::Enum { name } => quote_ident(name),
        CanonicalType::Array { element } => format!("{}[]", to_dbml(element)),
        CanonicalType::Custom { raw } => raw.clone(),
    }
}

fn emit_default(raw: &str) -> String {
    let trimmed = raw.trim();
    // Already a quoted SQL string literal → reuse as a DBML string.
    if trimmed.starts_with('\'') && trimmed.ends_with('\'') && trimmed.len() >= 2 {
        return trimmed.to_string();
    }
    let lower = trimmed.to_lowercase();
    if lower == "true" || lower == "false" || lower == "null" {
        return lower;
    }
    // Numeric literal → bare.
    if trimmed.parse::<f64>().is_ok() {
        return trimmed.to_string();
    }
    // Anything else is an expression → backtick-quote.
    format!("`{trimmed}`")
}

// ─── Identifiers ────────────────────────────────────────────────────────────

fn qualified(schema: Option<&str>, name: &str) -> String {
    match schema {
        Some(s) => format!("{}.{}", quote_ident(s), quote_ident(name)),
        None => quote_ident(name),
    }
}

/// DBML bare identifiers are `[A-Za-z_][A-Za-z0-9_]*`; anything else is
/// double-quoted. Case is preserved (DBML is case-sensitive).
fn quote_ident(s: &str) -> String {
    let simple = !s.is_empty()
        && s.chars()
            .next()
            .map(|c| c.is_ascii_alphabetic() || c == '_')
            .unwrap_or(false)
        && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    if simple {
        s.to_string()
    } else {
        format!("\"{}\"", s.replace('"', "\\\""))
    }
}

fn escape_single(s: &str) -> String {
    s.replace('\\', "\\\\").replace('\'', "\\'")
}
