//! Compact, model-friendly views of IR values: the `parse_schema` summary and
//! one-line descriptions of diff operations.
//!
//! The full IR carries both canonical and native types, empty vectors and
//! `null`s for every optional field; a model answering "what does this schema
//! look like" needs a fraction of that. Empty and absent fields are omitted.

use serde::{Deserialize, Serialize};

use crate::diff::DiffOp;
use crate::emitters::sql_pg::ref_action;
use crate::ir::{Column, ForeignKey, Schema, Table, Warning};

/// The `parse_schema` summary of a whole schema.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SchemaSummary {
    /// Number of tables.
    pub table_count: usize,
    /// One entry per table, in declaration order.
    pub tables: Vec<TableSummary>,
    /// Enum types as `name: [values]`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub enums: Vec<EnumSummary>,
    /// Parser warnings (lossy or unsupported constructs).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<Warning>,
}

/// One enum type.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EnumSummary {
    /// Enum name (schema-qualified when the source qualified it).
    pub name: String,
    /// Its labels, in order.
    pub values: Vec<String>,
}

/// One table.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TableSummary {
    /// Table name (schema-qualified when the source qualified it).
    pub name: String,
    /// Table comment.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comment: Option<String>,
    /// Columns in order.
    pub columns: Vec<ColumnSummary>,
    /// Primary key columns.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub primary_key: Vec<String>,
    /// Foreign keys as `(cols) -> table(cols) [ON DELETE …]`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub foreign_keys: Vec<String>,
    /// Indexes as `[UNIQUE ]name(cols)[ WHERE …]`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub indexes: Vec<String>,
    /// CHECK expressions.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub checks: Vec<String>,
}

/// One column.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ColumnSummary {
    /// Column name.
    pub name: String,
    /// The type as written in the source dialect.
    #[serde(rename = "type")]
    pub ty: String,
    /// Whether NULL is allowed.
    pub nullable: bool,
    /// Default expression.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default: Option<String>,
    /// Auto-increment / identity / serial.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub auto_increment: bool,
    /// Generated-column expression.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub generated: Option<String>,
    /// Column comment.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comment: Option<String>,
}

/// Summarise `schema` for `parse_schema`.
pub fn summarize(schema: &Schema) -> SchemaSummary {
    SchemaSummary {
        table_count: schema.tables.len(),
        tables: schema.tables.iter().map(table_summary).collect(),
        enums: schema
            .enums
            .iter()
            .map(|e| EnumSummary {
                name: qualified(e.schema.as_deref(), &e.name),
                values: e.values.clone(),
            })
            .collect(),
        warnings: schema.warnings.clone(),
    }
}

fn table_summary(t: &Table) -> TableSummary {
    TableSummary {
        name: qualified(t.schema.as_deref(), &t.name),
        comment: t.comment.clone(),
        columns: t.columns.iter().map(column_summary).collect(),
        primary_key: t
            .primary_key
            .as_ref()
            .map(|pk| pk.columns.clone())
            .unwrap_or_default(),
        foreign_keys: t.foreign_keys.iter().map(fk_label).collect(),
        indexes: t
            .indexes
            .iter()
            .map(|i| {
                let mut s = format!(
                    "{}{}({})",
                    if i.unique { "UNIQUE " } else { "" },
                    i.name.as_deref().unwrap_or(""),
                    i.columns.join(", ")
                );
                if let Some(p) = &i.partial_predicate {
                    s.push_str(&format!(" WHERE {p}"));
                }
                s
            })
            .collect(),
        checks: t.checks.iter().map(|c| c.expression.clone()).collect(),
    }
}

fn column_summary(c: &Column) -> ColumnSummary {
    ColumnSummary {
        name: c.name.clone(),
        ty: c.native_type.clone(),
        nullable: c.nullable,
        default: c.default.clone(),
        auto_increment: c.is_auto_increment,
        generated: c.generated.as_ref().map(|g| g.expression.clone()),
        comment: c.comment.clone(),
    }
}

/// `(a, b) -> other(x, y) ON DELETE CASCADE`, marked `[unenforced]` for soft
/// references.
fn fk_label(fk: &ForeignKey) -> String {
    let mut s = format!(
        "({}) -> {}({})",
        fk.columns.join(", "),
        qualified(fk.ref_schema.as_deref(), &fk.ref_table),
        fk.ref_columns.join(", ")
    );
    if let Some(a) = &fk.on_delete {
        s.push_str(&format!(" ON DELETE {}", ref_action(a)));
    }
    if let Some(a) = &fk.on_update {
        s.push_str(&format!(" ON UPDATE {}", ref_action(a)));
    }
    if !fk.enforced {
        s.push_str(" [unenforced]");
    }
    s
}

fn qualified(schema: Option<&str>, name: &str) -> String {
    match schema {
        Some(s) => format!("{s}.{name}"),
        None => name.to_string(),
    }
}

/// A one-line, human-readable description of a diff operation.
pub fn describe_op(op: &DiffOp) -> String {
    let q = |schema: &Option<String>, table: &str| qualified(schema.as_deref(), table);
    match op {
        DiffOp::CreateTable { table } => format!("create table {}", q(&table.schema, &table.name)),
        DiffOp::DropTable { table, schema } => format!("drop table {}", q(schema, table)),
        DiffOp::AddColumn {
            table,
            schema,
            column,
        } => {
            let (name, ty) = (&column.name, &column.native_type);
            format!("add column {}.{name} {ty}", q(schema, table))
        }
        DiffOp::DropColumn {
            table,
            schema,
            column,
        } => {
            format!("drop column {}.{column}", q(schema, table))
        }
        DiffOp::AlterColumn {
            table,
            schema,
            before,
            after,
        } => {
            let (from, to) = (column_shape(before), column_shape(after));
            format!(
                "alter column {}.{}: {from} → {to}",
                q(schema, table),
                after.name
            )
        }
        DiffOp::CreateEnum { enum_type } => format!("create enum {}", enum_type.name),
        DiffOp::AlterEnum {
            name,
            added,
            removed,
            ..
        } => {
            let (added, removed) = (added.join(", "), removed.join(", "));
            format!("alter enum {name}: +[{added}] -[{removed}]")
        }
        DiffOp::DropEnum { name, schema } => format!("drop enum {}", q(schema, name)),
        constraint => describe_constraint_op(constraint),
    }
}

/// [`describe_op`] for index and foreign-key operations.
fn describe_constraint_op(op: &DiffOp) -> String {
    let q = |schema: &Option<String>, table: &str| qualified(schema.as_deref(), table);
    match op {
        DiffOp::AddIndex {
            table,
            schema,
            index,
        } => {
            format!(
                "add index on {}({})",
                q(schema, table),
                index.columns.join(", ")
            )
        }
        DiffOp::DropIndex {
            table,
            schema,
            index,
        } => {
            format!(
                "drop index on {}({})",
                q(schema, table),
                index.columns.join(", ")
            )
        }
        DiffOp::AddForeignKey {
            table,
            schema,
            foreign_key: fk,
        } => {
            format!("add foreign key {} {}", q(schema, table), fk_label(fk))
        }
        DiffOp::DropForeignKey {
            table,
            schema,
            foreign_key: fk,
        } => {
            format!("drop foreign key {} {}", q(schema, table), fk_label(fk))
        }
        other => describe_key_op(other),
    }
}

/// [`describe_op`] for primary-key and check operations.
fn describe_key_op(op: &DiffOp) -> String {
    let q = |schema: &Option<String>, table: &str| qualified(schema.as_deref(), table);
    match op {
        DiffOp::AddPrimaryKey {
            table,
            schema,
            primary_key: pk,
        } => {
            format!(
                "add primary key {}({})",
                q(schema, table),
                pk.columns.join(", ")
            )
        }
        DiffOp::DropPrimaryKey { table, schema } => {
            format!("drop primary key {}", q(schema, table))
        }
        DiffOp::AddCheck {
            table,
            schema,
            check,
        } => {
            format!("add check {}: {}", q(schema, table), check.expression)
        }
        DiffOp::DropCheck {
            table,
            schema,
            check,
        } => {
            format!("drop check {}: {}", q(schema, table), check.expression)
        }
        other => format!("{other:?}"),
    }
}

fn column_shape(c: &Column) -> String {
    let mut s = format!(
        "{} {}",
        c.native_type,
        if c.nullable { "NULL" } else { "NOT NULL" }
    );
    if let Some(d) = &c.default {
        s.push_str(&format!(" DEFAULT {d}"));
    }
    s
}
