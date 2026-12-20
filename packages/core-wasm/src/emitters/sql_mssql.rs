use crate::ir::default_convert;
use crate::ir::type_convert::to_mssql;
use crate::ir::{
    CanonicalType, CheckConstraint, Column, ForeignKey, Index, IntSize, ReferentialAction, Schema,
    Table, Warning,
};

// ─── Diff-emitter helpers (used by the migration emitter) ───────────────────

/// Quote an identifier for SQL Server.
pub(crate) fn ident(s: &str) -> String {
    bracket_ident(s)
}
/// Render a canonical type as SQL Server SQL (lossy-conversion warnings discarded).
pub(crate) fn type_sql(ct: &CanonicalType) -> String {
    let mut w = Vec::new();
    to_mssql(ct, &mut w, "")
}
/// Render a full column definition.
pub(crate) fn column_def(col: &Column) -> String {
    let mut w = Vec::new();
    emit_column(col, "", &mut w)
}
/// Render a referential action keyword (`CASCADE`, …).
pub(crate) fn ref_action(a: &ReferentialAction) -> &'static str {
    emit_ref_action(a)
}

// ─── Public entry point ────────────────────────────────────────────────────

pub fn emit(schema: &Schema) -> (String, Vec<Warning>) {
    let mut parts: Vec<String> = Vec::new();
    let mut warnings: Vec<Warning> = Vec::new();

    for table in &schema.tables {
        parts.push(emit_table(table, &mut warnings));

        for idx in &table.indexes {
            if !idx.unique {
                parts.push(emit_standalone_index(&table.name, idx));
            }
        }
    }

    parts.extend(crate::emitters::trigger::emit_functions(
        schema,
        crate::emitters::trigger::Style::Mssql,
    ));
    parts.extend(crate::emitters::trigger::emit_all(
        schema,
        crate::emitters::trigger::Style::Mssql,
    ));
    // Unenforced references, as the `-- @ref` comments the parsers read back.
    parts.extend(crate::emitters::soft_refs::comments(schema));
    (parts.join("\n\n"), warnings)
}

// ─── Table ─────────────────────────────────────────────────────────────────

fn emit_table(table: &Table, warnings: &mut Vec<Warning>) -> String {
    let table_name = bracket_ident(&table.name);
    let mut items: Vec<String> = Vec::new();

    for col in &table.columns {
        items.push(format!("  {}", emit_column(col, &table.name, warnings)));
    }

    if let Some(pk) = &table.primary_key {
        let pk_cols = pk
            .columns
            .iter()
            .map(|c| bracket_ident(c))
            .collect::<Vec<_>>()
            .join(", ");
        let constraint = if let Some(name) = &pk.name {
            format!(
                "  CONSTRAINT {} PRIMARY KEY ({pk_cols})",
                bracket_ident(name)
            )
        } else {
            format!("  PRIMARY KEY ({pk_cols})")
        };
        items.push(constraint);
    }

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

fn emit_column(col: &Column, table_name: &str, warnings: &mut Vec<Warning>) -> String {
    let mut parts: Vec<String> = Vec::new();
    parts.push(bracket_ident(&col.name));

    let location = format!("{table_name}.{}", col.name);

    // For auto-increment, emit IDENTITY(1,1) inline
    if col.is_auto_increment {
        let type_str = match &col.canonical_type {
            CanonicalType::Int {
                size: IntSize::Small,
                ..
            } => "SMALLINT".to_string(),
            CanonicalType::Int {
                size: IntSize::Big, ..
            } => "BIGINT".to_string(),
            _ => "INT".to_string(),
        };
        parts.push(type_str);
        parts.push("IDENTITY(1,1)".into());
        if !col.nullable {
            parts.push("NOT NULL".into());
        }
        return parts.join(" ");
    }

    let type_str = to_mssql(&col.canonical_type, warnings, &location);
    parts.push(type_str);

    if !col.nullable {
        parts.push("NOT NULL".into());
    }

    if let Some(default) = &col.default {
        if let Some(converted) = default_convert::convert(
            default,
            &col.canonical_type,
            default_convert::Target::MsSql,
            warnings,
            &location,
        ) {
            parts.push(format!("DEFAULT {converted}"));
        }
    }

    if let Some(gen) = &col.generated {
        let persistence = if gen.stored { "PERSISTED" } else { "" };
        parts.push(format!("AS ({}) {persistence}", gen.expression));
    }

    parts.join(" ")
}

// ─── Constraints ───────────────────────────────────────────────────────────

fn emit_inline_unique(idx: &Index) -> String {
    let cols = idx
        .columns
        .iter()
        .map(|c| bracket_ident(c))
        .collect::<Vec<_>>()
        .join(", ");
    if let Some(name) = &idx.name {
        format!("  CONSTRAINT {} UNIQUE ({cols})", bracket_ident(name))
    } else {
        format!("  UNIQUE ({cols})")
    }
}

fn emit_foreign_key(fk: &ForeignKey) -> String {
    let cols = fk
        .columns
        .iter()
        .map(|c| bracket_ident(c))
        .collect::<Vec<_>>()
        .join(", ");
    let ref_table = bracket_ident(&fk.ref_table);
    let ref_cols = fk
        .ref_columns
        .iter()
        .map(|c| bracket_ident(c))
        .collect::<Vec<_>>()
        .join(", ");

    let mut s = if let Some(name) = &fk.name {
        format!(
            "  CONSTRAINT {} FOREIGN KEY ({cols}) REFERENCES {ref_table} ({ref_cols})",
            bracket_ident(name)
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
            bracket_ident(name),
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
        .map(|c| bracket_ident(c))
        .collect::<Vec<_>>()
        .join(", ");
    let name_part = idx
        .name
        .as_ref()
        .map(|n| format!("{} ", bracket_ident(n)))
        .unwrap_or_default();
    format!(
        "CREATE INDEX {name_part}ON {} ({cols});",
        bracket_ident(table_name)
    )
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

fn bracket_ident(s: &str) -> String {
    format!("[{}]", s.replace(']', "]]"))
}

// ─── Tests ─────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parsers::sql_mssql;

    fn roundtrip(sql: &str) -> Schema {
        let schema = sql_mssql::parse(sql).expect("parse failed");
        let (emitted, _warnings) = emit(&schema);
        sql_mssql::parse(&emitted).expect("re-parse failed")
    }

    #[test]
    fn roundtrip_simple_table() {
        let sql = "CREATE TABLE users (id INT IDENTITY(1,1) NOT NULL PRIMARY KEY, name NVARCHAR(100) NOT NULL);";
        let rt = roundtrip(sql);
        assert_eq!(rt.tables.len(), 1);
        assert_eq!(rt.tables[0].name, "users");
        assert_eq!(rt.tables[0].columns.len(), 2);
    }

    #[test]
    fn roundtrip_with_fk() {
        let sql = "
            CREATE TABLE users (id INT IDENTITY(1,1) NOT NULL, CONSTRAINT pk_users PRIMARY KEY (id));
            CREATE TABLE orders (
                id INT IDENTITY(1,1) NOT NULL,
                user_id INT NOT NULL,
                CONSTRAINT pk_orders PRIMARY KEY (id),
                CONSTRAINT fk_user FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE CASCADE
            );
        ";
        let rt = roundtrip(sql);
        assert_eq!(rt.tables.len(), 2);
        let orders = rt.tables.iter().find(|t| t.name == "orders").unwrap();
        assert_eq!(orders.foreign_keys.len(), 1);
    }
}
