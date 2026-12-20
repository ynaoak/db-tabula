//! IR → Atlas HCL emitter.
//!
//! Emits [Atlas](https://atlasgo.io) HCL `schema`, `enum`, and `table` blocks
//! (columns, `primary_key`, `index`, `foreign_key`, `check`). Atlas HCL is a
//! hand-written serializer — `serde`/generic HCL crates don't model Atlas's
//! attribute references (`schema.public`, `column.id`, `table.t.column.c`),
//! which are unquoted expressions rather than strings.

use crate::ir::{
    CanonicalType, Column, EnumType, FloatPrecision, ForeignKey, Index, IntSize, ReferentialAction,
    Schema, Table,
};

const DEFAULT_SCHEMA: &str = "public";

/// Render a [`Schema`] as Atlas HCL.
pub fn emit(schema: &Schema) -> String {
    let mut blocks: Vec<String> = Vec::new();

    // One `schema "name" {}` block per distinct schema referenced.
    for name in distinct_schemas(schema) {
        blocks.push(format!("schema {} {{\n}}", quote_str(&name)));
    }

    for e in &schema.enums {
        blocks.push(emit_enum(e));
    }

    // Declared enum names, used to resolve column enum references to the exact
    // casing of the `enum "..."` block (some parsers normalise type-name case).
    let enum_names: Vec<&str> = schema.enums.iter().map(|e| e.name.as_str()).collect();

    for t in &schema.tables {
        blocks.push(emit_table(t, &enum_names));
    }

    let mut out = blocks.join("\n\n");
    out.push('\n');
    out
}

fn distinct_schemas(schema: &Schema) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    let mut push = |n: Option<&str>| {
        let name = n.unwrap_or(DEFAULT_SCHEMA).to_string();
        if !names.contains(&name) {
            names.push(name);
        }
    };
    for t in &schema.tables {
        push(t.schema.as_deref());
    }
    for e in &schema.enums {
        push(e.schema.as_deref());
    }
    if names.is_empty() {
        names.push(DEFAULT_SCHEMA.to_string());
    }
    names
}

fn schema_ref(name: Option<&str>) -> String {
    format!("schema.{}", ident_ref(name.unwrap_or(DEFAULT_SCHEMA)))
}

// ─── Enum ──────────────────────────────────────────────────────────────────

fn emit_enum(e: &EnumType) -> String {
    let values = e
        .values
        .iter()
        .map(|v| quote_str(v))
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "enum {} {{\n  schema = {}\n  values = [{}]\n}}",
        quote_str(&e.name),
        schema_ref(e.schema.as_deref()),
        values
    )
}

// ─── Table ─────────────────────────────────────────────────────────────────

fn emit_table(t: &Table, enum_names: &[&str]) -> String {
    let mut lines: Vec<String> = Vec::new();
    lines.push(format!("table {} {{", quote_str(&t.name)));
    lines.push(format!("  schema = {}", schema_ref(t.schema.as_deref())));

    let pk_cols: &[String] = t
        .primary_key
        .as_ref()
        .map(|pk| pk.columns.as_slice())
        .unwrap_or(&[]);
    for col in &t.columns {
        // A primary-key column is implicitly NOT NULL.
        let in_pk = pk_cols.iter().any(|c| c == &col.name);
        lines.push(emit_column(col, in_pk, enum_names));
    }

    if let Some(pk) = &t.primary_key {
        let cols = pk
            .columns
            .iter()
            .map(|c| format!("column.{}", ident_ref(c)))
            .collect::<Vec<_>>()
            .join(", ");
        lines.push("  primary_key {".to_string());
        lines.push(format!("    columns = [{cols}]"));
        lines.push("  }".to_string());
    }

    for (i, idx) in t.indexes.iter().enumerate() {
        lines.push(emit_index(&t.name, i, idx));
    }

    for (i, fk) in t.foreign_keys.iter().enumerate() {
        lines.push(emit_foreign_key(&t.name, i, fk));
    }

    for (i, ck) in t.checks.iter().enumerate() {
        let name = ck
            .name
            .clone()
            .unwrap_or_else(|| format!("{}_check_{}", t.name, i));
        lines.push(format!("  check {} {{", quote_str(&name)));
        lines.push(format!("    expr = {}", quote_str(&ck.expression)));
        lines.push("  }".to_string());
    }

    if let Some(comment) = &t.comment {
        lines.push(format!("  comment = {}", quote_str(comment)));
    }

    lines.push("}".to_string());
    lines.join("\n")
}

fn emit_column(col: &Column, in_pk: bool, enum_names: &[&str]) -> String {
    let mut lines: Vec<String> = Vec::new();
    lines.push(format!("  column {} {{", quote_str(&col.name)));
    let nullable = col.nullable && !in_pk;
    lines.push(format!("    null = {nullable}"));
    lines.push(format!(
        "    type = {}",
        atlas_type(&col.canonical_type, enum_names)
    ));
    if col.is_auto_increment {
        lines.push("    auto_increment = true".to_string());
    }
    if let Some(default) = &col.default {
        lines.push(format!("    default = {}", atlas_default(default)));
    }
    if let Some(comment) = &col.comment {
        lines.push(format!("    comment = {}", quote_str(comment)));
    }
    lines.push("  }".to_string());
    lines.join("\n")
}

fn emit_index(table: &str, i: usize, idx: &Index) -> String {
    let name = idx
        .name
        .clone()
        .unwrap_or_else(|| format!("{}_idx_{}", table, i));
    let cols = idx
        .columns
        .iter()
        .map(|c| format!("column.{}", ident_ref(c)))
        .collect::<Vec<_>>()
        .join(", ");
    let mut lines = vec![format!("  index {} {{", quote_str(&name))];
    if idx.unique {
        lines.push("    unique  = true".to_string());
    }
    lines.push(format!("    columns = [{cols}]"));
    if let Some(pred) = &idx.partial_predicate {
        lines.push(format!("    where = {}", quote_str(pred)));
    }
    lines.push("  }".to_string());
    lines.join("\n")
}

fn emit_foreign_key(table: &str, i: usize, fk: &ForeignKey) -> String {
    let name = fk
        .name
        .clone()
        .unwrap_or_else(|| format!("{}_fk_{}", table, i));
    let cols = fk
        .columns
        .iter()
        .map(|c| format!("column.{}", ident_ref(c)))
        .collect::<Vec<_>>()
        .join(", ");
    let ref_cols = fk
        .ref_columns
        .iter()
        .map(|c| format!("table.{}.column.{}", ident_ref(&fk.ref_table), ident_ref(c)))
        .collect::<Vec<_>>()
        .join(", ");
    let mut lines = vec![format!("  foreign_key {} {{", quote_str(&name))];
    lines.push(format!("    columns     = [{cols}]"));
    lines.push(format!("    ref_columns = [{ref_cols}]"));
    if let Some(a) = &fk.on_update {
        lines.push(format!("    on_update   = {}", action_token(a)));
    }
    if let Some(a) = &fk.on_delete {
        lines.push(format!("    on_delete   = {}", action_token(a)));
    }
    lines.push("  }".to_string());
    lines.join("\n")
}

fn action_token(a: &ReferentialAction) -> &'static str {
    match a {
        ReferentialAction::Cascade => "CASCADE",
        ReferentialAction::SetNull => "SET_NULL",
        ReferentialAction::SetDefault => "SET_DEFAULT",
        ReferentialAction::Restrict => "RESTRICT",
        ReferentialAction::NoAction => "NO_ACTION",
    }
}

// ─── Types ──────────────────────────────────────────────────────────────────

/// Atlas type expressions (unquoted), e.g. `int`, `varchar(255)`, `enum.role`.
fn atlas_type(ct: &CanonicalType, enum_names: &[&str]) -> String {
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
        CanonicalType::Binary { .. } => "binary".into(),
        CanonicalType::Enum { name } => {
            // Resolve to a declared enum's exact casing so the reference matches
            // the emitted `enum "..."` block; fall back to the name as-is.
            let resolved = enum_names
                .iter()
                .find(|e| e.eq_ignore_ascii_case(name))
                .copied()
                .unwrap_or(name.as_str());
            format!("enum.{}", ident_ref(resolved))
        }
        CanonicalType::Array { element } => {
            format!("sql(\"{}[]\")", atlas_type(element, enum_names))
        }
        CanonicalType::Custom { raw } => format!("sql({})", quote_str(raw)),
    }
}

fn atlas_default(raw: &str) -> String {
    let t = raw.trim();
    let lower = t.to_lowercase();
    if lower == "true" || lower == "false" {
        return lower;
    }
    if t.parse::<f64>().is_ok() {
        return t.to_string();
    }
    if t.starts_with('\'') && t.ends_with('\'') && t.len() >= 2 {
        // SQL string literal → Atlas string literal.
        return quote_str(&t[1..t.len() - 1].replace("''", "'"));
    }
    // Expression default.
    format!("sql({})", quote_str(t))
}

// ─── Helpers ──────────────────────────────────────────────────────────────────

fn quote_str(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

/// Identifier used inside an unquoted reference path. Atlas accepts bare words
/// for simple identifiers; anything else falls back to a bracketed string ref.
fn ident_ref(s: &str) -> String {
    let simple = !s.is_empty()
        && s.chars()
            .next()
            .map(|c| c.is_ascii_alphabetic() || c == '_')
            .unwrap_or(false)
        && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    if simple {
        s.to_string()
    } else {
        format!("[{}]", quote_str(s))
    }
}

// ─── Tests ─────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parsers::sql_pg;

    #[test]
    fn emits_schema_and_table() {
        let sql =
            "CREATE TABLE users (id SERIAL PRIMARY KEY, name TEXT NOT NULL, email VARCHAR(255));";
        let schema = sql_pg::parse(sql).expect("parse");
        let hcl = emit(&schema);
        assert!(hcl.contains("schema \"public\" {"));
        assert!(hcl.contains("table \"users\" {"));
        assert!(hcl.contains("column \"id\" {"));
        assert!(hcl.contains("auto_increment = true"));
        assert!(hcl.contains("type = varchar(255)"));
        assert!(hcl.contains("primary_key {"));
        assert!(hcl.contains("columns = [column.id]"));
    }

    #[test]
    fn emits_foreign_key_and_check() {
        let sql = "
            CREATE TABLE users (id SERIAL PRIMARY KEY);
            CREATE TABLE orders (
                id BIGSERIAL PRIMARY KEY,
                user_id INTEGER NOT NULL,
                amount NUMERIC(10,2),
                CONSTRAINT fk_orders_user FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE CASCADE,
                CONSTRAINT positive CHECK (amount > 0)
            );
        ";
        let schema = sql_pg::parse(sql).expect("parse");
        let hcl = emit(&schema);
        assert!(hcl.contains("foreign_key \"fk_orders_user\" {"));
        assert!(hcl.contains("ref_columns = [table.users.column.id]"));
        assert!(hcl.contains("on_delete   = CASCADE"));
        assert!(hcl.contains("check \"positive\" {"));
        assert!(hcl.contains("type = decimal(10,2)"));
    }

    #[test]
    fn emits_table_comment() {
        let mut schema = sql_pg::parse("CREATE TABLE t (id INT PRIMARY KEY);").expect("parse");
        schema.tables[0].comment = Some("audit log".to_string());
        let hcl = emit(&schema);
        assert!(hcl.contains("comment = \"audit log\""));
    }

    #[test]
    fn emits_enum_block() {
        let sql = "CREATE TYPE role AS ENUM ('admin', 'member');\nCREATE TABLE u (id INT PRIMARY KEY, r role);";
        let schema = sql_pg::parse(sql).expect("parse");
        let hcl = emit(&schema);
        assert!(hcl.contains("enum \"role\" {"));
        assert!(hcl.contains("values = [\"admin\", \"member\"]"));
        // The column reference is resolved to the declared enum's exact casing
        // (the PG parser upper-cases the custom-type token), so the reference
        // matches the `enum "role"` block and the HCL is valid.
        assert!(hcl.contains("type = enum.role"));
    }
}
