use crate::ir::default_convert;
use crate::ir::type_convert::to_sqlite;
use crate::ir::{
    CanonicalType, CheckConstraint, Column, ForeignKey, Index, ReferentialAction, Schema, Table,
    Warning,
};

// ─── Diff-emitter helpers (used by the migration emitter) ───────────────────

/// Quote an identifier for SQLite.
pub(crate) fn ident(s: &str) -> String {
    quote_ident(s)
}
/// Render a canonical type as SQLite SQL (lossy-conversion warnings discarded).
pub(crate) fn type_sql(ct: &CanonicalType) -> String {
    let mut w = Vec::new();
    to_sqlite(ct, &mut w, "")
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
        crate::emitters::trigger::Style::Sqlite,
    ));
    parts.extend(crate::emitters::trigger::emit_all(
        schema,
        crate::emitters::trigger::Style::Sqlite,
    ));
    // Unenforced references, as the `-- @ref` comments the parsers read back.
    parts.extend(crate::emitters::soft_refs::comments(schema));
    (parts.join("\n\n"), warnings)
}

// ─── Table ─────────────────────────────────────────────────────────────────

fn emit_table(table: &Table, warnings: &mut Vec<Warning>) -> String {
    let table_name = quote_ident(&table.name);
    let mut items: Vec<String> = Vec::new();

    for col in &table.columns {
        items.push(format!("  {}", emit_column(col, &table.name, warnings)));
    }

    // In SQLite, a single INTEGER PRIMARY KEY column IS the rowid (autoincrement).
    // Emit PK constraint unless it's a single-column INTEGER PK (already on the column line).
    if let Some(pk) = &table.primary_key {
        let is_single_integer_pk = pk.columns.len() == 1 && {
            let col_name = &pk.columns[0];
            table.columns.iter().any(|c| {
                c.name == *col_name
                    && matches!(c.canonical_type, CanonicalType::Int { .. })
                    && c.is_auto_increment
            })
        };

        if !is_single_integer_pk {
            let pk_cols = pk
                .columns
                .iter()
                .map(|c| quote_ident(c))
                .collect::<Vec<_>>()
                .join(", ");
            let constraint = if let Some(name) = &pk.name {
                format!("  CONSTRAINT {} PRIMARY KEY ({pk_cols})", quote_ident(name))
            } else {
                format!("  PRIMARY KEY ({pk_cols})")
            };
            items.push(constraint);
        }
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
    parts.push(quote_ident(&col.name));

    let location = format!("{table_name}.{}", col.name);

    // Special case: INTEGER PRIMARY KEY AUTOINCREMENT for auto-increment int columns
    if col.is_auto_increment && matches!(col.canonical_type, CanonicalType::Int { .. }) {
        parts.push("INTEGER".into());
        parts.push("PRIMARY KEY".into());
        parts.push("AUTOINCREMENT".into());
        if let Some(default) = &col.default {
            if let Some(converted) = default_convert::convert(
                default,
                &col.canonical_type,
                default_convert::Target::Sqlite,
                warnings,
                &location,
            ) {
                parts.push(format!("DEFAULT {converted}"));
            }
        }
        return parts.join(" ");
    }

    let type_str = to_sqlite(&col.canonical_type, warnings, &location);
    parts.push(type_str);

    if !col.nullable {
        parts.push("NOT NULL".into());
    }

    if let Some(default) = &col.default {
        if let Some(converted) = default_convert::convert(
            default,
            &col.canonical_type,
            default_convert::Target::Sqlite,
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

    parts.join(" ")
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
    let ref_table = quote_ident(&fk.ref_table);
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
    format!(
        "CREATE INDEX {name_part}ON {} ({cols}){predicate};",
        quote_ident(table_name)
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

fn quote_ident(s: &str) -> String {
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

fn is_reserved(word: &str) -> bool {
    matches!(
        word.to_uppercase().as_str(),
        "ABORT"
            | "ACTION"
            | "ADD"
            | "AFTER"
            | "ALL"
            | "ALTER"
            | "ALWAYS"
            | "ANALYZE"
            | "AND"
            | "AS"
            | "ASC"
            | "ATTACH"
            | "AUTOINCREMENT"
            | "BEFORE"
            | "BEGIN"
            | "BETWEEN"
            | "BY"
            | "CASCADE"
            | "CASE"
            | "CAST"
            | "CHECK"
            | "COLLATE"
            | "COLUMN"
            | "COMMIT"
            | "CONFLICT"
            | "CONSTRAINT"
            | "CREATE"
            | "CROSS"
            | "CURRENT"
            | "CURRENT_DATE"
            | "CURRENT_TIME"
            | "CURRENT_TIMESTAMP"
            | "DATABASE"
            | "DEFAULT"
            | "DEFERRABLE"
            | "DEFERRED"
            | "DELETE"
            | "DESC"
            | "DETACH"
            | "DISTINCT"
            | "DO"
            | "DROP"
            | "EACH"
            | "ELSE"
            | "END"
            | "ESCAPE"
            | "EXCEPT"
            | "EXCLUDE"
            | "EXISTS"
            | "EXPLAIN"
            | "FAIL"
            | "FILTER"
            | "FIRST"
            | "FOLLOWING"
            | "FOR"
            | "FOREIGN"
            | "FROM"
            | "FULL"
            | "GENERATED"
            | "GLOB"
            | "GROUP"
            | "GROUPS"
            | "HAVING"
            | "IF"
            | "IGNORE"
            | "IMMEDIATE"
            | "IN"
            | "INDEX"
            | "INDEXED"
            | "INITIALLY"
            | "INNER"
            | "INSERT"
            | "INSTEAD"
            | "INTERSECT"
            | "INTO"
            | "IS"
            | "ISNULL"
            | "JOIN"
            | "KEY"
            | "LAST"
            | "LEFT"
            | "LIKE"
            | "LIMIT"
            | "MATCH"
            | "MATERIALIZED"
            | "NATURAL"
            | "NO"
            | "NOT"
            | "NOTHING"
            | "NOTNULL"
            | "NULL"
            | "NULLS"
            | "OF"
            | "OFFSET"
            | "ON"
            | "OR"
            | "ORDER"
            | "OTHERS"
            | "OUTER"
            | "OVER"
            | "PARTITION"
            | "PLAN"
            | "PRAGMA"
            | "PRECEDING"
            | "PRIMARY"
            | "QUERY"
            | "RAISE"
            | "RANGE"
            | "RECURSIVE"
            | "REFERENCES"
            | "REGEXP"
            | "REINDEX"
            | "RELEASE"
            | "RENAME"
            | "REPLACE"
            | "RESTRICT"
            | "RETURNING"
            | "RIGHT"
            | "ROLLBACK"
            | "ROW"
            | "ROWS"
            | "SAVEPOINT"
            | "SELECT"
            | "SET"
            | "TABLE"
            | "TEMP"
            | "TEMPORARY"
            | "THEN"
            | "TIES"
            | "TO"
            | "TRANSACTION"
            | "TRIGGER"
            | "UNBOUNDED"
            | "UNION"
            | "UNIQUE"
            | "UPDATE"
            | "USING"
            | "VACUUM"
            | "VALUES"
            | "VIEW"
            | "VIRTUAL"
            | "WHEN"
            | "WHERE"
            | "WINDOW"
            | "WITH"
            | "WITHOUT"
    )
}

// ─── Tests ─────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parsers::sql_sqlite;

    fn roundtrip(sql: &str) -> Schema {
        let schema = sql_sqlite::parse(sql).expect("parse failed");
        let (emitted, _warnings) = emit(&schema);
        sql_sqlite::parse(&emitted).expect("re-parse failed")
    }

    #[test]
    fn roundtrip_simple_table() {
        let sql = "CREATE TABLE users (id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL, email TEXT);";
        let rt = roundtrip(sql);
        assert_eq!(rt.tables.len(), 1);
        assert_eq!(rt.tables[0].name, "users");
        assert_eq!(rt.tables[0].columns.len(), 3);
    }

    #[test]
    fn roundtrip_numeric_types() {
        let sql = "CREATE TABLE t (a TEXT, b INTEGER, c REAL, d BLOB, e NUMERIC(10,2));";
        let rt = roundtrip(sql);
        assert_eq!(rt.tables[0].columns.len(), 5);
    }
}
