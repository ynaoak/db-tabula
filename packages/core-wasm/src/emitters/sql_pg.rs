use crate::ir::default_convert;
use crate::ir::{
    CanonicalType, CheckConstraint, Column, EnumType, FloatPrecision, ForeignKey, Index, IntSize,
    ReferentialAction, Schema, Table,
};

// ─── Diff-emitter helpers (used by the migration emitter) ───────────────────

/// Quote an identifier for PostgreSQL.
pub(crate) fn ident(s: &str) -> String {
    quote_ident(s)
}
/// Render a canonical type as PostgreSQL SQL.
pub(crate) fn type_sql(ct: &CanonicalType) -> String {
    emit_type(ct)
}
/// Render a full column definition (`"name" TYPE [NOT NULL] [DEFAULT …]`).
pub(crate) fn column_def(col: &Column) -> String {
    emit_column(col)
}
/// Render a referential action keyword (`CASCADE`, …).
pub(crate) fn ref_action(a: &ReferentialAction) -> &'static str {
    emit_ref_action(a)
}

// ─── Public entry point ────────────────────────────────────────────────────

pub fn emit(schema: &Schema) -> String {
    let mut parts: Vec<String> = Vec::new();

    for enum_type in &schema.enums {
        parts.push(emit_enum(enum_type));
    }

    for table in &schema.tables {
        parts.push(emit_table(table));

        // Stand-alone (non-unique) indexes after the CREATE TABLE statement
        for idx in &table.indexes {
            if !idx.unique {
                parts.push(emit_standalone_index(&table.name, idx));
            }
        }

        // COMMENT ON statements preserve table/column notes through SQL round-trips.
        // Emitted as separate statements (inline `-- ...` comments would break SQL syntax).
        let tname = qualified_ident(table.schema.as_deref(), &table.name);
        if let Some(c) = &table.comment {
            parts.push(format!("COMMENT ON TABLE {tname} IS {};", pg_str(c)));
        }
        for col in &table.columns {
            if let Some(c) = &col.comment {
                parts.push(format!(
                    "COMMENT ON COLUMN {tname}.{} IS {};",
                    quote_ident(&col.name),
                    pg_str(c)
                ));
            }
        }
    }

    parts.extend(crate::emitters::trigger::emit_functions(
        schema,
        crate::emitters::trigger::Style::Postgres,
    ));
    parts.extend(crate::emitters::trigger::emit_all(
        schema,
        crate::emitters::trigger::Style::Postgres,
    ));
    // Unenforced references, as the `-- @ref` comments the parsers read back.
    parts.extend(crate::emitters::soft_refs::comments(schema));

    parts.join("\n\n")
}

// ─── Enum ──────────────────────────────────────────────────────────────────

fn emit_enum(e: &EnumType) -> String {
    let name = qualified_ident(e.schema.as_deref(), &e.name);
    let values = e
        .values
        .iter()
        .map(|v| format!("  '{v}'"))
        .collect::<Vec<_>>()
        .join(",\n");
    format!("CREATE TYPE {name} AS ENUM (\n{values}\n);")
}

// ─── Table ─────────────────────────────────────────────────────────────────

fn emit_table(table: &Table) -> String {
    let table_name = qualified_ident(table.schema.as_deref(), &table.name);
    let mut items: Vec<String> = Vec::new();

    for col in &table.columns {
        items.push(format!("  {}", emit_column(col)));
    }

    if let Some(pk) = &table.primary_key {
        let pk_cols = pk
            .columns
            .iter()
            .map(|c| quote_ident(c))
            .collect::<Vec<_>>()
            .join(", ");
        let constraint = if let Some(name) = &pk.name {
            format!(
                "  CONSTRAINT {} PRIMARY KEY ({})",
                quote_ident(name),
                pk_cols
            )
        } else {
            format!("  PRIMARY KEY ({pk_cols})")
        };
        items.push(constraint);
    }

    // Unique indexes as inline table constraints
    for idx in table.indexes.iter().filter(|i| i.unique) {
        items.push(emit_inline_unique(idx));
    }

    for fk in table.foreign_keys.iter().filter(|fk| fk.enforced) {
        items.push(emit_foreign_key(fk));
    }

    for check in &table.checks {
        items.push(emit_check(check));
    }

    let body = items.join(",\n");
    format!("CREATE TABLE {table_name} (\n{body}\n);")
}

// ─── Column ────────────────────────────────────────────────────────────────

fn emit_column(col: &Column) -> String {
    let mut parts: Vec<String> = Vec::new();
    parts.push(quote_ident(&col.name));

    // Use SERIAL variants for auto-increment columns to preserve round-trip
    let type_str = if col.is_auto_increment {
        match &col.canonical_type {
            CanonicalType::Int {
                size: IntSize::Small,
                ..
            } => "SMALLSERIAL".into(),
            CanonicalType::Int {
                size: IntSize::Regular,
                ..
            } => "SERIAL".into(),
            CanonicalType::Int {
                size: IntSize::Big, ..
            } => "BIGSERIAL".into(),
            _ => emit_type(&col.canonical_type),
        }
    } else {
        emit_type(&col.canonical_type)
    };
    parts.push(type_str);

    if !col.nullable && !col.is_auto_increment {
        parts.push("NOT NULL".into());
    }

    if let Some(default) = &col.default {
        let converted = default_convert::to_postgres(default, &col.canonical_type);
        parts.push(format!("DEFAULT {converted}"));
    }

    if let Some(gen) = &col.generated {
        let persistence = if gen.stored { "STORED" } else { "VIRTUAL" };
        parts.push(format!(
            "GENERATED ALWAYS AS ({}) {persistence}",
            gen.expression
        ));
    }

    // Column comments are not emitted inline: an `-- ...` comment would run to
    // end-of-line and swallow the trailing comma / following clauses, producing
    // invalid SQL. The comment is preserved in the IR.

    parts.join(" ")
}

// ─── Type emission ─────────────────────────────────────────────────────────

fn emit_type(ct: &CanonicalType) -> String {
    match ct {
        CanonicalType::Int { size, .. } => match size {
            IntSize::Small => "SMALLINT".into(),
            IntSize::Regular => "INTEGER".into(),
            IntSize::Big => "BIGINT".into(),
        },
        CanonicalType::Float { precision } => match precision {
            FloatPrecision::Single => "REAL".into(),
            FloatPrecision::Double => "DOUBLE PRECISION".into(),
        },
        CanonicalType::Decimal { precision, scale } => {
            if *precision > 0 {
                format!("NUMERIC({precision}, {scale})")
            } else {
                "NUMERIC".into()
            }
        }
        CanonicalType::Text { max: None } => "TEXT".into(),
        CanonicalType::Text { max: Some(m) } => {
            if *m == u32::MAX {
                "VARCHAR".into()
            } else {
                format!("VARCHAR({m})")
            }
        }
        CanonicalType::Bool => "BOOLEAN".into(),
        CanonicalType::DateTime {
            with_tz: true,
            precision: 6,
        } => "TIMESTAMPTZ".into(),
        CanonicalType::DateTime {
            with_tz: true,
            precision: p,
        } => {
            format!("TIMESTAMPTZ({p})")
        }
        CanonicalType::DateTime {
            with_tz: false,
            precision: 6,
        } => "TIMESTAMP".into(),
        CanonicalType::DateTime {
            with_tz: false,
            precision: p,
        } => {
            format!("TIMESTAMP({p})")
        }
        CanonicalType::Date => "DATE".into(),
        CanonicalType::Time {
            with_tz: true,
            precision: 6,
        } => "TIMETZ".into(),
        CanonicalType::Time {
            with_tz: true,
            precision: p,
        } => format!("TIMETZ({p})"),
        CanonicalType::Time {
            with_tz: false,
            precision: 6,
        } => "TIME".into(),
        CanonicalType::Time {
            with_tz: false,
            precision: p,
        } => format!("TIME({p})"),
        CanonicalType::Json => "JSONB".into(),
        CanonicalType::Uuid => "UUID".into(),
        CanonicalType::Binary { max: None } => "BYTEA".into(),
        CanonicalType::Binary { max: Some(m) } => format!("BYTEA({m})"),
        CanonicalType::Enum { name } => quote_ident(name),
        CanonicalType::Array { element } => format!("{}[]", emit_type(element)),
        CanonicalType::Custom { raw } => raw.clone(),
    }
}

// ─── Constraints ───────────────────────────────────────────────────────────

fn emit_inline_unique(idx: &Index) -> String {
    let cols = idx
        .columns
        .iter()
        .map(|c| quote_ident(c))
        .collect::<Vec<_>>()
        .join(", ");
    if let Some(name) = &idx.name {
        format!("  CONSTRAINT {} UNIQUE ({cols})", quote_ident(name))
    } else {
        format!("  UNIQUE ({cols})")
    }
}

fn emit_foreign_key(fk: &ForeignKey) -> String {
    let cols = fk
        .columns
        .iter()
        .map(|c| quote_ident(c))
        .collect::<Vec<_>>()
        .join(", ");
    let ref_table = qualified_ident(fk.ref_schema.as_deref(), &fk.ref_table);
    let ref_cols = fk
        .ref_columns
        .iter()
        .map(|c| quote_ident(c))
        .collect::<Vec<_>>()
        .join(", ");

    let mut s = if let Some(name) = &fk.name {
        format!(
            "  CONSTRAINT {} FOREIGN KEY ({cols}) REFERENCES {ref_table} ({ref_cols})",
            quote_ident(name)
        )
    } else {
        format!("  FOREIGN KEY ({cols}) REFERENCES {ref_table} ({ref_cols})")
    };

    if let Some(action) = &fk.on_delete {
        s.push_str(&format!(" ON DELETE {}", emit_ref_action(action)));
    }
    if let Some(action) = &fk.on_update {
        s.push_str(&format!(" ON UPDATE {}", emit_ref_action(action)));
    }
    s
}

fn emit_check(check: &CheckConstraint) -> String {
    if let Some(name) = &check.name {
        format!(
            "  CONSTRAINT {} CHECK ({})",
            quote_ident(name),
            check.expression
        )
    } else {
        format!("  CHECK ({})", check.expression)
    }
}

fn emit_standalone_index(table_name: &str, idx: &Index) -> String {
    let cols = idx
        .columns
        .iter()
        .map(|c| quote_ident(c))
        .collect::<Vec<_>>()
        .join(", ");
    let name_part = idx
        .name
        .as_ref()
        .map(|n| format!("{} ", quote_ident(n)))
        .unwrap_or_default();
    let predicate = idx
        .partial_predicate
        .as_ref()
        .map(|p| format!(" WHERE {p}"))
        .unwrap_or_default();
    format!("CREATE INDEX {name_part}ON {table_name} ({cols}){predicate};")
}

fn emit_ref_action(action: &ReferentialAction) -> &'static str {
    match action {
        ReferentialAction::Cascade => "CASCADE",
        ReferentialAction::SetNull => "SET NULL",
        ReferentialAction::SetDefault => "SET DEFAULT",
        ReferentialAction::Restrict => "RESTRICT",
        ReferentialAction::NoAction => "NO ACTION",
    }
}

// ─── Identifier quoting ────────────────────────────────────────────────────

/// Escape a string as a SQL string literal (single-quote–delimited).
fn pg_str(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

fn quote_ident(s: &str) -> String {
    // Quote if the identifier is a reserved word or contains special characters
    let needs_quoting = s.chars().any(|c| !c.is_alphanumeric() && c != '_')
        || s.chars()
            .next()
            .map(|c| c.is_ascii_digit())
            .unwrap_or(false)
        || is_reserved(s);
    if needs_quoting {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_lowercase()
    }
}

fn qualified_ident(schema: Option<&str>, name: &str) -> String {
    if let Some(s) = schema {
        format!("{}.{}", quote_ident(s), quote_ident(name))
    } else {
        quote_ident(name)
    }
}

fn is_reserved(word: &str) -> bool {
    // Minimal set of PostgreSQL reserved words that would cause issues unquoted
    matches!(
        word.to_uppercase().as_str(),
        "ALL"
            | "ANALYSE"
            | "ANALYZE"
            | "AND"
            | "ANY"
            | "ARRAY"
            | "AS"
            | "ASC"
            | "ASYMMETRIC"
            | "BOTH"
            | "CASE"
            | "CAST"
            | "CHECK"
            | "COLLATE"
            | "COLUMN"
            | "CONSTRAINT"
            | "CREATE"
            | "CURRENT_CATALOG"
            | "CURRENT_DATE"
            | "CURRENT_ROLE"
            | "CURRENT_SCHEMA"
            | "CURRENT_TIME"
            | "CURRENT_TIMESTAMP"
            | "CURRENT_USER"
            | "DEFAULT"
            | "DEFERRABLE"
            | "DESC"
            | "DISTINCT"
            | "DO"
            | "ELSE"
            | "END"
            | "EXCEPT"
            | "FALSE"
            | "FETCH"
            | "FOR"
            | "FOREIGN"
            | "FROM"
            | "GRANT"
            | "GROUP"
            | "HAVING"
            | "IN"
            | "INITIALLY"
            | "INTERSECT"
            | "INTO"
            | "LATERAL"
            | "LEADING"
            | "LIMIT"
            | "LOCALTIME"
            | "LOCALTIMESTAMP"
            | "NOT"
            | "NULL"
            | "OFFSET"
            | "ON"
            | "ONLY"
            | "OR"
            | "ORDER"
            | "PLACING"
            | "PRIMARY"
            | "REFERENCES"
            | "RETURNING"
            | "SELECT"
            | "SESSION_USER"
            | "SOME"
            | "SYMMETRIC"
            | "TABLE"
            | "THEN"
            | "TO"
            | "TRAILING"
            | "TRUE"
            | "UNION"
            | "UNIQUE"
            | "USER"
            | "USING"
            | "VARIADIC"
            | "WHEN"
            | "WHERE"
            | "WINDOW"
            | "WITH"
    )
}

// ─── Tests ─────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parsers::sql_pg;

    fn roundtrip(sql: &str) -> Schema {
        let schema = sql_pg::parse(sql).expect("parse failed");
        let emitted = emit(&schema);
        sql_pg::parse(&emitted).expect("re-parse failed")
    }

    #[test]
    fn roundtrip_simple_table() {
        let sql =
            "CREATE TABLE users (id SERIAL PRIMARY KEY, name TEXT NOT NULL, email VARCHAR(255));";
        let rt = roundtrip(sql);
        assert_eq!(rt.tables.len(), 1);
        let t = &rt.tables[0];
        assert_eq!(t.name, "users");
        assert_eq!(t.columns.len(), 3);
        assert!(t.primary_key.is_some());
    }

    #[test]
    fn roundtrip_with_fk() {
        let sql = "
            CREATE TABLE users (id SERIAL PRIMARY KEY, name TEXT NOT NULL);
            CREATE TABLE orders (
                id BIGSERIAL PRIMARY KEY,
                user_id INTEGER NOT NULL,
                CONSTRAINT fk_orders_user FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE CASCADE
            );
        ";
        let rt = roundtrip(sql);
        assert_eq!(rt.tables.len(), 2);
        let orders = rt.tables.iter().find(|t| t.name == "orders").unwrap();
        assert_eq!(orders.foreign_keys.len(), 1);
    }
}
