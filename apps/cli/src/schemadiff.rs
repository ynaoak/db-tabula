//! CLI-side helpers for the `schemadiff` subcommand — offline two-schema
//! diff rendered as migration SQL.
//!
//! The diff engine and per-dialect DDL emitters live in the schema core
//! ([`core_wasm::diff`] and [`core_wasm::diff::emit`]); this module parses
//! the two inputs, runs the diff, and describes each operation for the
//! stderr summary (destructive ops flagged for the `--fail-on-destructive`
//! CI gate).

use core_wasm::diff::{DiffOp, SchemaDiff};

use crate::error::{Error, Result};

/// Parse `old` and `new` in the `from` dialect and diff them (old → new).
pub fn run(old: &str, new: &str, from: &str) -> Result<SchemaDiff> {
    let old_schema = core_wasm::parsers::dispatch(old, from)
        .map_err(|e| Error::config(format!("parse old schema ({from}): {e}")))?;
    let new_schema = core_wasm::parsers::dispatch(new, from)
        .map_err(|e| Error::config(format!("parse new schema ({from}): {e}")))?;
    Ok(core_wasm::diff::diff(&old_schema, &new_schema))
}

/// Render `diff` as migration SQL DDL for `dialect` (`postgres` / `mysql` /
/// `sqlite` / `mssql`). Destructive statements carry a leading
/// `-- [destructive]` comment (the emitter's convention).
pub fn emit(diff: &SchemaDiff, dialect: &str) -> Result<String> {
    core_wasm::diff::emit::emit(diff, dialect).map_err(Error::config)
}

/// A qualified `schema.table` name for summaries.
fn qual(schema: &Option<String>, name: &str) -> String {
    match schema {
        Some(s) => format!("{s}.{name}"),
        None => name.to_string(),
    }
}

/// A one-line human description of a diff operation, for the stderr summary
/// (`+` add, `-` drop, `~` change).
pub fn describe(op: &DiffOp) -> String {
    match op {
        DiffOp::CreateTable { table } => {
            format!("+ create table {}", qual(&table.schema, &table.name))
        }
        DiffOp::DropTable { table, schema } => format!("- drop table {}", qual(schema, table)),
        DiffOp::AddColumn {
            table,
            schema,
            column,
        } => format!("+ add column {}.{}", qual(schema, table), column.name),
        DiffOp::DropColumn {
            table,
            schema,
            column,
        } => format!("- drop column {}.{column}", qual(schema, table)),
        DiffOp::AlterColumn {
            table,
            schema,
            before,
            ..
        } => format!("~ alter column {}.{}", qual(schema, table), before.name),
        DiffOp::AddIndex {
            table,
            schema,
            index,
        } => format!(
            "+ add index on {} ({})",
            qual(schema, table),
            index.columns.join(", ")
        ),
        DiffOp::DropIndex {
            table,
            schema,
            index,
        } => format!(
            "- drop index on {} ({})",
            qual(schema, table),
            index.columns.join(", ")
        ),
        DiffOp::AddForeignKey { table, schema, .. } => {
            format!("+ add foreign key on {}", qual(schema, table))
        }
        DiffOp::DropForeignKey { table, schema, .. } => {
            format!("- drop foreign key on {}", qual(schema, table))
        }
        DiffOp::AddPrimaryKey { table, schema, .. } => {
            format!("+ add primary key on {}", qual(schema, table))
        }
        DiffOp::DropPrimaryKey { table, schema } => {
            format!("- drop primary key on {}", qual(schema, table))
        }
        DiffOp::AddCheck { table, schema, .. } => {
            format!("+ add check on {}", qual(schema, table))
        }
        DiffOp::DropCheck { table, schema, .. } => {
            format!("- drop check on {}", qual(schema, table))
        }
        DiffOp::CreateEnum { enum_type } => {
            format!("+ create enum {}", qual(&enum_type.schema, &enum_type.name))
        }
        DiffOp::AlterEnum {
            name,
            schema,
            added,
            removed,
        } => {
            let mut parts = Vec::new();
            if !added.is_empty() {
                parts.push(format!("+{}", added.join(", +")));
            }
            if !removed.is_empty() {
                parts.push(format!("-{}", removed.join(", -")));
            }
            format!("~ alter enum {} ({})", qual(schema, name), parts.join(" "))
        }
        DiffOp::DropEnum { name, schema } => format!("- drop enum {}", qual(schema, name)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OLD: &str = "CREATE TABLE users (id BIGINT PRIMARY KEY, email VARCHAR(100), \
                       legacy TEXT);";
    const NEW: &str = "CREATE TABLE users (id BIGINT PRIMARY KEY, email VARCHAR(100), \
                       created_at TIMESTAMP);";

    #[test]
    fn identical_schemas_produce_an_empty_diff() {
        let diff = run(OLD, OLD, "postgres").expect("diff");
        assert!(diff.is_empty());
        assert!(!diff.has_destructive());
    }

    #[test]
    fn dropped_column_is_detected_and_destructive() {
        let diff = run(OLD, NEW, "postgres").expect("diff");
        assert!(!diff.is_empty());
        assert!(diff.has_destructive(), "a DROP COLUMN is destructive");

        let summary: Vec<String> = diff.ops.iter().map(describe).collect();
        assert!(summary.iter().any(|s| s == "- drop column users.legacy"));
        assert!(summary.iter().any(|s| s == "+ add column users.created_at"));
    }

    #[test]
    fn emits_migration_sql_for_a_known_dialect() {
        let diff = run(OLD, NEW, "postgres").expect("diff");
        let sql = emit(&diff, "postgres").expect("emit");
        let upper = sql.to_uppercase();
        assert!(upper.contains("ALTER TABLE"));
        assert!(upper.contains("DROP COLUMN"));
        assert!(sql.contains("-- [destructive]"));
    }

    #[test]
    fn rejects_unknown_dialects() {
        assert!(run(OLD, NEW, "nope").is_err());
        let diff = run(OLD, NEW, "postgres").expect("diff");
        assert!(emit(&diff, "nope").is_err());
    }
}
