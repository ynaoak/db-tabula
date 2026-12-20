//! Render a [`SchemaDiff`] as a migration SQL script for a target dialect.
//!
//! `CREATE TABLE` / `CREATE TYPE` statements reuse the full per-dialect
//! emitters (via a single-object mini-schema) so their output matches a
//! from-scratch emit exactly. `ALTER`/`DROP` statements are rendered here,
//! per dialect, because they have no from-scratch equivalent.
//!
//! Destructive statements are annotated with a leading `-- [destructive]`
//! comment so the migration is self-documenting; the UI surfaces the same flag
//! via [`DiffOp::is_destructive`].

use crate::diff::{DiffOp, SchemaDiff};
use crate::emitters;
use crate::ir::default_convert;
use crate::ir::{
    CanonicalType, Column, EnumType, ForeignKey, Index, PrimaryKey, ReferentialAction, Schema,
    Table,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Dialect {
    Postgres,
    Mysql,
    Sqlite,
    Mssql,
}

impl Dialect {
    fn from_str(s: &str) -> Result<Dialect, String> {
        match s {
            "postgres" | "postgresql" | "pg" => Ok(Dialect::Postgres),
            "mysql" => Ok(Dialect::Mysql),
            "sqlite" => Ok(Dialect::Sqlite),
            "mssql" | "sqlserver" => Ok(Dialect::Mssql),
            other => Err(format!("Unsupported diff dialect: {other}")),
        }
    }

    fn emitter_name(self) -> &'static str {
        match self {
            Dialect::Postgres => "postgres",
            Dialect::Mysql => "mysql",
            Dialect::Sqlite => "sqlite",
            Dialect::Mssql => "mssql",
        }
    }

    fn ident(self, s: &str) -> String {
        match self {
            Dialect::Postgres => emitters::sql_pg::ident(s),
            Dialect::Mysql => emitters::sql_mysql::ident(s),
            Dialect::Sqlite => emitters::sql_sqlite::ident(s),
            Dialect::Mssql => emitters::sql_mssql::ident(s),
        }
    }

    fn type_sql(self, ct: &CanonicalType) -> String {
        match self {
            Dialect::Postgres => emitters::sql_pg::type_sql(ct),
            Dialect::Mysql => emitters::sql_mysql::type_sql(ct),
            Dialect::Sqlite => emitters::sql_sqlite::type_sql(ct),
            Dialect::Mssql => emitters::sql_mssql::type_sql(ct),
        }
    }

    fn column_def(self, col: &Column) -> String {
        match self {
            Dialect::Postgres => emitters::sql_pg::column_def(col),
            Dialect::Mysql => emitters::sql_mysql::column_def(col),
            Dialect::Sqlite => emitters::sql_sqlite::column_def(col),
            Dialect::Mssql => emitters::sql_mssql::column_def(col),
        }
    }

    fn ref_action(self, a: &ReferentialAction) -> &'static str {
        match self {
            Dialect::Postgres => emitters::sql_pg::ref_action(a),
            Dialect::Mysql => emitters::sql_mysql::ref_action(a),
            Dialect::Sqlite => emitters::sql_sqlite::ref_action(a),
            Dialect::Mssql => emitters::sql_mssql::ref_action(a),
        }
    }

    fn qualified(self, schema: Option<&str>, name: &str) -> String {
        match schema {
            Some(s) => format!("{}.{}", self.ident(s), self.ident(name)),
            None => self.ident(name),
        }
    }
}

/// Render a migration script. Statements are `\n\n`-separated.
pub fn emit(diff: &SchemaDiff, dialect: &str) -> Result<String, String> {
    let d = Dialect::from_str(dialect)?;
    if diff.is_empty() {
        return Ok("-- No changes.".to_string());
    }
    let mut out: Vec<String> = Vec::new();
    for op in &diff.ops {
        out.extend(emit_op(op, d)?);
    }
    Ok(out.join("\n\n"))
}

fn emit_op(op: &DiffOp, d: Dialect) -> Result<Vec<String>, String> {
    let destructive = op.is_destructive();
    let stmts = match op {
        DiffOp::CreateTable { table } => create_table(table, d)?,
        DiffOp::DropTable { table, schema } => {
            vec![format!(
                "DROP TABLE {};",
                d.qualified(schema.as_deref(), table)
            )]
        }
        DiffOp::CreateEnum { enum_type } => create_enum(enum_type, d)?,
        DiffOp::AlterEnum {
            name,
            schema,
            added,
            removed,
        } => alter_enum(name, schema.as_deref(), added, removed, d),
        DiffOp::DropEnum { name, schema } => match d {
            Dialect::Postgres => vec![format!(
                "DROP TYPE {};",
                d.qualified(schema.as_deref(), name)
            )],
            _ => vec![format!(
                "-- enum `{name}` removed (no native enum type in this dialect)"
            )],
        },
        DiffOp::AddColumn {
            table,
            schema,
            column,
        } => {
            let kw = if d == Dialect::Mssql {
                "ADD"
            } else {
                "ADD COLUMN"
            };
            vec![format!(
                "ALTER TABLE {} {kw} {};",
                d.qualified(schema.as_deref(), table),
                d.column_def(column)
            )]
        }
        DiffOp::DropColumn {
            table,
            schema,
            column,
        } => vec![format!(
            "ALTER TABLE {} DROP COLUMN {};",
            d.qualified(schema.as_deref(), table),
            d.ident(column)
        )],
        DiffOp::AlterColumn {
            table,
            schema,
            before,
            after,
        } => alter_column(&d.qualified(schema.as_deref(), table), before, after, d),
        DiffOp::AddIndex {
            table,
            schema,
            index,
        } => vec![create_index(table, schema.as_deref(), index, d)],
        DiffOp::DropIndex {
            table,
            schema,
            index,
        } => vec![drop_index(table, schema.as_deref(), index, d)],
        DiffOp::AddForeignKey {
            table,
            schema,
            foreign_key,
        } => vec![add_foreign_key(table, schema.as_deref(), foreign_key, d)],
        DiffOp::DropForeignKey {
            table,
            schema,
            foreign_key,
        } => vec![drop_foreign_key(table, schema.as_deref(), foreign_key, d)],
        DiffOp::AddPrimaryKey {
            table,
            schema,
            primary_key,
        } => vec![add_primary_key(table, schema.as_deref(), primary_key, d)],
        DiffOp::DropPrimaryKey { table, schema } => {
            vec![drop_primary_key(table, schema.as_deref(), d)]
        }
        DiffOp::AddCheck {
            table,
            schema,
            check,
        } => {
            let t = d.qualified(schema.as_deref(), table);
            match d {
                Dialect::Sqlite => vec![format!(
                    "-- CHECK ({}) on {t} requires a table rebuild in SQLite",
                    check.expression
                )],
                _ => {
                    let name = check
                        .name
                        .as_ref()
                        .map(|n| format!("CONSTRAINT {} ", d.ident(n)))
                        .unwrap_or_default();
                    vec![format!(
                        "ALTER TABLE {t} ADD {name}CHECK ({});",
                        check.expression
                    )]
                }
            }
        }
        DiffOp::DropCheck {
            table,
            schema,
            check,
        } => {
            let t = d.qualified(schema.as_deref(), table);
            match (&check.name, d) {
                (_, Dialect::Sqlite) => vec![format!(
                    "-- dropping CHECK ({}) on {t} requires a table rebuild in SQLite",
                    check.expression
                )],
                (Some(n), Dialect::Mysql) => {
                    vec![format!("ALTER TABLE {t} DROP CHECK {};", d.ident(n))]
                }
                (Some(n), _) => vec![format!("ALTER TABLE {t} DROP CONSTRAINT {};", d.ident(n))],
                (None, _) => vec![format!(
                    "-- unnamed CHECK ({}) on {t} cannot be dropped by name",
                    check.expression
                )],
            }
        }
    };

    Ok(stmts
        .into_iter()
        .map(|s| {
            if destructive && !s.starts_with("--") {
                format!("-- [destructive]\n{s}")
            } else {
                s
            }
        })
        .collect())
}

// ─── CREATE via the full emitters (mini-schema) ─────────────────────────────

fn create_table(table: &Table, d: Dialect) -> Result<Vec<String>, String> {
    let mini = Schema {
        tables: vec![table.clone()],
        ..Default::default()
    };
    let sql = emitters::dispatch(&mini, d.emitter_name())?;
    Ok(vec![sql])
}

fn create_enum(e: &EnumType, d: Dialect) -> Result<Vec<String>, String> {
    let mini = Schema {
        enums: vec![e.clone()],
        ..Default::default()
    };
    let sql = emitters::dispatch(&mini, d.emitter_name())?;
    let sql = sql.trim();
    if sql.is_empty() {
        Ok(vec![format!(
            "-- enum `{}` has no native type in this dialect (expanded inline / as CHECK)",
            e.name
        )])
    } else {
        Ok(vec![sql.to_string()])
    }
}

/// Enum value changes, per dialect.
///
/// PostgreSQL is the only dialect here with a native enum type, and even it
/// can only *add* labels: withdrawing one requires recreating the type and
/// rewriting every column that uses it, which is not something a generated
/// migration should attempt unattended. So removals are reported as a comment
/// explaining what has to happen, in the same spirit as the SQLite
/// "requires a table rebuild" notes — an honest instruction beats DDL that
/// will not run.
///
/// The other dialects have no enum object at all (the emitters expand a named
/// enum to a sized string), so a changed value list has nothing to alter and
/// is surfaced as a note pointing at the columns that carry it.
fn alter_enum(
    name: &str,
    schema: Option<&str>,
    added: &[String],
    removed: &[String],
    d: Dialect,
) -> Vec<String> {
    let qualified = d.qualified(schema, name);
    let mut out = Vec::new();
    match d {
        Dialect::Postgres => {
            for value in added {
                out.push(format!(
                    "ALTER TYPE {qualified} ADD VALUE '{}';",
                    value.replace('\'', "''")
                ));
            }
            if !removed.is_empty() {
                out.push(format!(
                    "-- [destructive] enum {qualified}: cannot remove {} — \
                     PostgreSQL has no DROP VALUE; recreate the type and \
                     migrate the columns using it",
                    quoted_list(removed)
                ));
            }
        }
        _ => {
            if !added.is_empty() {
                out.push(format!(
                    "-- enum `{name}`: {} added — widen the CHECK/column \
                     definition on the columns using it (no enum type in this \
                     dialect)",
                    quoted_list(added)
                ));
            }
            if !removed.is_empty() {
                out.push(format!(
                    "-- [destructive] enum `{name}`: {} removed — narrow the \
                     CHECK/column definition on the columns using it",
                    quoted_list(removed)
                ));
            }
        }
    }
    out
}

fn quoted_list(values: &[String]) -> String {
    values
        .iter()
        .map(|v| format!("'{v}'"))
        .collect::<Vec<_>>()
        .join(", ")
}

// ─── ALTER COLUMN (per dialect) ─────────────────────────────────────────────

fn alter_column(table_q: &str, before: &Column, after: &Column, d: Dialect) -> Vec<String> {
    match d {
        Dialect::Mysql => {
            // MySQL redefines the whole column in one statement.
            vec![format!(
                "ALTER TABLE {table_q} MODIFY COLUMN {};",
                d.column_def(after)
            )]
        }
        Dialect::Sqlite => vec![format!(
            "-- column `{}` on {table_q} changed; SQLite needs a table rebuild to alter columns",
            after.name
        )],
        Dialect::Postgres => {
            let col = d.ident(&after.name);
            let mut out = Vec::new();
            if type_changed(before, after) {
                out.push(format!(
                    "ALTER TABLE {table_q} ALTER COLUMN {col} TYPE {};",
                    d.type_sql(&after.canonical_type)
                ));
            }
            if before.nullable != after.nullable {
                let clause = if after.nullable {
                    "DROP NOT NULL"
                } else {
                    "SET NOT NULL"
                };
                out.push(format!(
                    "ALTER TABLE {table_q} ALTER COLUMN {col} {clause};"
                ));
            }
            if before.default != after.default {
                match &after.default {
                    Some(def) => {
                        let def = default_convert::to_postgres(def, &after.canonical_type);
                        out.push(format!(
                            "ALTER TABLE {table_q} ALTER COLUMN {col} SET DEFAULT {def};"
                        ))
                    }
                    None => out.push(format!(
                        "ALTER TABLE {table_q} ALTER COLUMN {col} DROP DEFAULT;"
                    )),
                }
            }
            out
        }
        Dialect::Mssql => {
            let col = d.ident(&after.name);
            let null = if after.nullable { "NULL" } else { "NOT NULL" };
            vec![format!(
                "ALTER TABLE {table_q} ALTER COLUMN {col} {} {null};",
                d.type_sql(&after.canonical_type)
            )]
        }
    }
}

fn type_changed(a: &Column, b: &Column) -> bool {
    serde_json::to_string(&a.canonical_type).ok() != serde_json::to_string(&b.canonical_type).ok()
}

// ─── Indexes ────────────────────────────────────────────────────────────────

fn index_name(table: &str, idx: &Index, d: Dialect) -> String {
    let raw = idx
        .name
        .clone()
        .unwrap_or_else(|| format!("idx_{table}_{}", idx.columns.join("_")));
    d.ident(&raw)
}

fn create_index(table: &str, schema: Option<&str>, idx: &Index, d: Dialect) -> String {
    let unique = if idx.unique { "UNIQUE " } else { "" };
    let cols = idx
        .columns
        .iter()
        .map(|c| d.ident(c))
        .collect::<Vec<_>>()
        .join(", ");
    let predicate = idx
        .partial_predicate
        .as_ref()
        .filter(|_| d == Dialect::Postgres || d == Dialect::Sqlite)
        .map(|p| format!(" WHERE {p}"))
        .unwrap_or_default();
    format!(
        "CREATE {unique}INDEX {} ON {} ({cols}){predicate};",
        index_name(table, idx, d),
        d.qualified(schema, table)
    )
}

fn drop_index(table: &str, schema: Option<&str>, idx: &Index, d: Dialect) -> String {
    let name = index_name(table, idx, d);
    match d {
        // PostgreSQL indexes live in the schema namespace, not under the table.
        Dialect::Postgres => format!("DROP INDEX {name};"),
        Dialect::Sqlite => format!("DROP INDEX {name};"),
        Dialect::Mysql | Dialect::Mssql => {
            format!("DROP INDEX {name} ON {};", d.qualified(schema, table))
        }
    }
}

// ─── Foreign keys ───────────────────────────────────────────────────────────

fn fk_name(table: &str, fk: &ForeignKey) -> String {
    fk.name
        .clone()
        .unwrap_or_else(|| format!("fk_{table}_{}", fk.columns.join("_")))
}

/// `(cols) REFERENCES table (cols)` — the part every dialect spells alike.
fn fk_clause(fk: &ForeignKey, d: Dialect) -> String {
    let cols = fk
        .columns
        .iter()
        .map(|c| d.ident(c))
        .collect::<Vec<_>>()
        .join(", ");
    let ref_cols = fk
        .ref_columns
        .iter()
        .map(|c| d.ident(c))
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "({cols}) REFERENCES {} ({ref_cols})",
        d.qualified(fk.ref_schema.as_deref(), &fk.ref_table)
    )
}

fn add_foreign_key(table: &str, schema: Option<&str>, fk: &ForeignKey, d: Dialect) -> String {
    // SQLite has no ALTER TABLE … ADD CONSTRAINT: a foreign key on an
    // existing table means rebuilding it. Say so rather than emit SQL that
    // SQLite rejects (a new table carries its keys in its CREATE TABLE).
    if d == Dialect::Sqlite {
        return format!(
            "-- FOREIGN KEY {} on {} requires a table rebuild in SQLite",
            fk_clause(fk, d),
            d.qualified(schema, table)
        );
    }
    let mut s = format!(
        "ALTER TABLE {} ADD CONSTRAINT {} FOREIGN KEY {}",
        d.qualified(schema, table),
        d.ident(&fk_name(table, fk)),
        fk_clause(fk, d)
    );
    if let Some(a) = &fk.on_delete {
        s.push_str(&format!(" ON DELETE {}", d.ref_action(a)));
    }
    if let Some(a) = &fk.on_update {
        s.push_str(&format!(" ON UPDATE {}", d.ref_action(a)));
    }
    s.push(';');
    s
}

fn drop_foreign_key(table: &str, schema: Option<&str>, fk: &ForeignKey, d: Dialect) -> String {
    let t = d.qualified(schema, table);
    let name = d.ident(&fk_name(table, fk));
    match d {
        Dialect::Mysql => format!("ALTER TABLE {t} DROP FOREIGN KEY {name};"),
        Dialect::Sqlite => format!(
            "-- dropping FOREIGN KEY {} on {t} requires a table rebuild in SQLite",
            fk_clause(fk, d)
        ),
        _ => format!("ALTER TABLE {t} DROP CONSTRAINT {name};"),
    }
}

// ─── Primary keys ───────────────────────────────────────────────────────────

fn add_primary_key(table: &str, schema: Option<&str>, pk: &PrimaryKey, d: Dialect) -> String {
    let cols = pk
        .columns
        .iter()
        .map(|c| d.ident(c))
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "ALTER TABLE {} ADD PRIMARY KEY ({cols});",
        d.qualified(schema, table)
    )
}

fn drop_primary_key(table: &str, schema: Option<&str>, d: Dialect) -> String {
    let t = d.qualified(schema, table);
    match d {
        Dialect::Mysql => format!("ALTER TABLE {t} DROP PRIMARY KEY;"),
        // PostgreSQL's implicit PK constraint is `<table>_pkey`.
        Dialect::Postgres => format!(
            "ALTER TABLE {t} DROP CONSTRAINT {};",
            d.ident(&format!("{table}_pkey"))
        ),
        Dialect::Mssql => format!(
            "-- drop the PRIMARY KEY constraint on {t} by name (constraint name not tracked in IR)"
        ),
        Dialect::Sqlite => {
            format!("-- altering the PRIMARY KEY on {t} requires a table rebuild in SQLite")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diff::diff;
    use crate::parsers::sql_pg;

    fn migrate(old: &str, new: &str, dialect: &str) -> String {
        let d = diff(&sql_pg::parse(old).unwrap(), &sql_pg::parse(new).unwrap());
        emit(&d, dialect).unwrap()
    }

    #[test]
    fn add_column_pg() {
        let sql = migrate(
            "CREATE TABLE t (id INT PRIMARY KEY);",
            "CREATE TABLE t (id INT PRIMARY KEY, name TEXT NOT NULL);",
            "postgres",
        );
        assert!(sql.contains("ALTER TABLE t ADD COLUMN"));
        assert!(sql.contains("NOT NULL"));
    }

    #[test]
    fn drop_column_is_flagged_destructive() {
        let sql = migrate(
            "CREATE TABLE t (id INT, gone TEXT);",
            "CREATE TABLE t (id INT);",
            "postgres",
        );
        assert!(sql.contains("-- [destructive]"));
        assert!(sql.contains("DROP COLUMN"));
    }

    #[test]
    fn type_change_pg_alter_type() {
        let sql = migrate(
            "CREATE TABLE t (id INT, n INTEGER);",
            "CREATE TABLE t (id INT, n BIGINT);",
            "postgres",
        );
        assert!(sql.contains("ALTER COLUMN n TYPE BIGINT"));
        assert!(sql.contains("-- [destructive]"));
    }

    #[test]
    fn type_change_mysql_modify() {
        let sql = migrate(
            "CREATE TABLE t (id INT, n INTEGER);",
            "CREATE TABLE t (id INT, n BIGINT);",
            "mysql",
        );
        assert!(sql.contains("MODIFY COLUMN"));
    }

    #[test]
    fn nullability_change_pg() {
        let sql = migrate(
            "CREATE TABLE t (id INT, name TEXT NOT NULL);",
            "CREATE TABLE t (id INT, name TEXT);",
            "postgres",
        );
        assert!(sql.contains("DROP NOT NULL"));
        assert!(!sql.contains("-- [destructive]")); // widening is safe
    }

    #[test]
    fn add_fk_and_index() {
        let sql = migrate(
            "CREATE TABLE users (id INT PRIMARY KEY);
             CREATE TABLE posts (id INT PRIMARY KEY, uid INT);",
            "CREATE TABLE users (id INT PRIMARY KEY);
             CREATE TABLE posts (id INT PRIMARY KEY, uid INT,
                CONSTRAINT fk FOREIGN KEY (uid) REFERENCES users(id) ON DELETE CASCADE);
             CREATE INDEX idx_uid ON posts (uid);",
            "postgres",
        );
        assert!(sql.contains("ADD CONSTRAINT fk FOREIGN KEY"));
        assert!(sql.contains("ON DELETE CASCADE"));
        assert!(sql.contains("CREATE INDEX idx_uid ON posts"));
    }

    /// SQLite has no `ALTER TABLE … ADD/DROP CONSTRAINT`: a key on an existing
    /// table is explained, never emitted as SQL SQLite would reject — while a
    /// new table still gets its key inline in the CREATE TABLE.
    #[test]
    fn sqlite_never_alters_a_foreign_key_in_place() {
        let without = "CREATE TABLE users (id INT PRIMARY KEY);
             CREATE TABLE posts (id INT PRIMARY KEY, uid INT);";
        let with = "CREATE TABLE users (id INT PRIMARY KEY);
             CREATE TABLE posts (id INT PRIMARY KEY, uid INT,
                CONSTRAINT fk FOREIGN KEY (uid) REFERENCES users(id));";

        let add = migrate(without, with, "sqlite");
        assert!(!add.contains("ADD CONSTRAINT"), "{add}");
        assert!(
            add.contains("-- FOREIGN KEY (uid) REFERENCES users (id) on posts requires a table rebuild in SQLite"),
            "{add}"
        );
        let drop = migrate(with, without, "sqlite");
        assert!(!drop.contains("DROP CONSTRAINT"), "{drop}");
        assert!(
            drop.contains("-- dropping FOREIGN KEY (uid) REFERENCES users (id) on posts"),
            "{drop}"
        );
        // Every non-comment line is a statement SQLite accepts — here, none.
        for sql in [&add, &drop] {
            assert!(
                sql.lines()
                    .all(|l| l.trim().is_empty() || l.trim_start().starts_with("--")),
                "{sql}"
            );
        }

        let created = migrate("CREATE TABLE users (id INT PRIMARY KEY);", with, "sqlite");
        assert!(created.contains("CREATE TABLE posts"), "{created}");
        assert!(
            created.contains("REFERENCES"),
            "the new table keeps its key: {created}"
        );

        // Other dialects are unchanged.
        assert!(
            migrate(with, without, "postgres").contains("ALTER TABLE posts DROP CONSTRAINT fk;")
        );
        assert!(migrate(with, without, "mysql").contains("DROP FOREIGN KEY"));
    }

    #[test]
    fn create_table_reuses_emitter() {
        let sql = migrate(
            "CREATE TABLE a (id INT PRIMARY KEY);",
            "CREATE TABLE a (id INT PRIMARY KEY); CREATE TABLE b (id INT PRIMARY KEY);",
            "postgres",
        );
        assert!(sql.contains("CREATE TABLE b"));
    }

    #[test]
    fn drop_table_destructive() {
        let sql = migrate(
            "CREATE TABLE a (id INT); CREATE TABLE b (id INT);",
            "CREATE TABLE a (id INT);",
            "mysql",
        );
        assert!(sql.contains("-- [destructive]"));
        assert!(sql.contains("DROP TABLE"));
    }

    #[test]
    fn no_changes() {
        let sql = migrate(
            "CREATE TABLE t (id INT);",
            "CREATE TABLE t (id INT);",
            "postgres",
        );
        assert_eq!(sql, "-- No changes.");
    }
}
