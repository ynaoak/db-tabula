use crate::ir::default_convert;
use crate::ir::type_convert::to_mysql;
use crate::ir::{
    CanonicalType, CheckConstraint, Column, ForeignKey, Index, ReferentialAction, Schema, Table,
    Warning,
};

// ─── Diff-emitter helpers (used by the migration emitter) ───────────────────

/// Quote an identifier for MySQL.
pub(crate) fn ident(s: &str) -> String {
    backtick_ident(s)
}
/// Render a canonical type as MySQL SQL (lossy-conversion warnings discarded).
pub(crate) fn type_sql(ct: &CanonicalType) -> String {
    let mut w = Vec::new();
    to_mysql(ct, &mut w, "")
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

    // MySQL has no CREATE TYPE; inline ENUMs are emitted per-column.
    // Named enums are silently dropped (they become inline ENUM on the column, handled in to_mysql).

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
        crate::emitters::trigger::Style::Mysql,
    ));
    parts.extend(crate::emitters::trigger::emit_all(
        schema,
        crate::emitters::trigger::Style::Mysql,
    ));
    // Unenforced references, as the `-- @ref` comments the parsers read back.
    parts.extend(crate::emitters::soft_refs::comments(schema));
    (parts.join("\n\n"), warnings)
}

// ─── Table ─────────────────────────────────────────────────────────────────

fn emit_table(table: &Table, warnings: &mut Vec<Warning>) -> String {
    let table_name = backtick_ident(&table.name);
    let mut items: Vec<String> = Vec::new();

    for col in &table.columns {
        items.push(format!("  {}", emit_column(col, &table.name, warnings)));
    }

    if let Some(pk) = &table.primary_key {
        let pk_cols = pk
            .columns
            .iter()
            .map(|c| backtick_ident(c))
            .collect::<Vec<_>>()
            .join(", ");
        let constraint = if let Some(name) = &pk.name {
            format!(
                "  CONSTRAINT {} PRIMARY KEY ({pk_cols})",
                backtick_ident(name)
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
    let comment_clause = table
        .comment
        .as_ref()
        .map(|c| format!(" COMMENT='{}'", c.replace('\'', "\\'")))
        .unwrap_or_default();
    format!("CREATE TABLE {table_name} (\n{body}\n) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4{comment_clause};")
}

// ─── Column ────────────────────────────────────────────────────────────────

fn emit_column(col: &Column, table_name: &str, warnings: &mut Vec<Warning>) -> String {
    let mut parts: Vec<String> = Vec::new();
    parts.push(backtick_ident(&col.name));

    let location = format!("{table_name}.{}", col.name);
    let type_str = to_mysql(&col.canonical_type, warnings, &location);
    parts.push(type_str);

    if !col.nullable {
        parts.push("NOT NULL".into());
    }

    if col.is_auto_increment {
        parts.push("AUTO_INCREMENT".into());
    }

    if let Some(default) = &col.default {
        if let Some(converted) = default_convert::convert(
            default,
            &col.canonical_type,
            default_convert::Target::MySql,
            warnings,
            &location,
        ) {
            parts.push(format!("DEFAULT {converted}"));
        }
    }

    if let Some(gen) = &col.generated {
        let persistence = if gen.stored { "STORED" } else { "VIRTUAL" };
        parts.push(format!(
            "GENERATED ALWAYS AS ({}) {persistence}",
            gen.expression
        ));
    }

    if let Some(comment) = &col.comment {
        parts.push(format!("COMMENT '{}'", comment.replace('\'', "\\'")));
    }

    parts.join(" ")
}

// ─── Constraints ───────────────────────────────────────────────────────────

fn emit_inline_unique(idx: &Index) -> String {
    let cols = idx
        .columns
        .iter()
        .map(|c| backtick_ident(c))
        .collect::<Vec<_>>()
        .join(", ");
    if let Some(name) = &idx.name {
        format!("  CONSTRAINT {} UNIQUE ({cols})", backtick_ident(name))
    } else {
        format!("  UNIQUE ({cols})")
    }
}

fn emit_foreign_key(fk: &ForeignKey) -> String {
    let cols = fk
        .columns
        .iter()
        .map(|c| backtick_ident(c))
        .collect::<Vec<_>>()
        .join(", ");
    let ref_table = backtick_ident(&fk.ref_table);
    let ref_cols = fk
        .ref_columns
        .iter()
        .map(|c| backtick_ident(c))
        .collect::<Vec<_>>()
        .join(", ");

    let mut s = if let Some(name) = &fk.name {
        format!(
            "  CONSTRAINT {} FOREIGN KEY ({cols}) REFERENCES {ref_table} ({ref_cols})",
            backtick_ident(name)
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
            backtick_ident(name),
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
        .map(|c| backtick_ident(c))
        .collect::<Vec<_>>()
        .join(", ");
    let name_part = idx
        .name
        .as_ref()
        .map(|n| format!("{} ", backtick_ident(n)))
        .unwrap_or_default();
    format!(
        "CREATE INDEX {name_part}ON {} ({cols});",
        backtick_ident(table_name)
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

fn backtick_ident(s: &str) -> String {
    format!("`{}`", s.replace('`', "``"))
}

// ─── Tests ─────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parsers::sql_mysql;

    fn roundtrip(sql: &str) -> Schema {
        let schema = sql_mysql::parse(sql).expect("parse failed");
        let (emitted, _warnings) = emit(&schema);
        sql_mysql::parse(&emitted).expect("re-parse failed")
    }

    #[test]
    fn roundtrip_simple_table() {
        let sql = "CREATE TABLE users (id INT NOT NULL AUTO_INCREMENT PRIMARY KEY, name VARCHAR(100) NOT NULL);";
        let rt = roundtrip(sql);
        assert_eq!(rt.tables.len(), 1);
        let t = &rt.tables[0];
        assert_eq!(t.name, "users");
        assert_eq!(t.columns.len(), 2);
        assert!(t.primary_key.is_some());
    }

    #[test]
    fn roundtrip_with_fk() {
        let sql = "
            CREATE TABLE users (id INT AUTO_INCREMENT PRIMARY KEY, name VARCHAR(100) NOT NULL);
            CREATE TABLE orders (
                id INT AUTO_INCREMENT PRIMARY KEY,
                user_id INT NOT NULL,
                CONSTRAINT fk_user FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE CASCADE
            );
        ";
        let rt = roundtrip(sql);
        assert_eq!(rt.tables.len(), 2);
        let orders = rt.tables.iter().find(|t| t.name == "orders").unwrap();
        assert_eq!(orders.foreign_keys.len(), 1);
    }
}
