//! Schema diff engine.
//!
//! Compares two [`Schema`] IRs (a *current* / `old` schema and a *desired* /
//! `new` schema) and produces an ordered list of [`DiffOp`]s describing how to
//! migrate from one to the other. The ops are ordered so they can be emitted
//! as a valid migration script (create enums/tables first, mutate existing
//! tables, drop tables/enums last).
//!
//! Tables and columns are matched by name (qualified for tables). Column
//! renames are not auto-detected — a rename appears as a drop + add, which the
//! UI can re-interpret with a manual hint (see CLAUDE.md Phase 4 notes).

pub mod emit;

use crate::ir::{CheckConstraint, Column, EnumType, ForeignKey, Index, PrimaryKey, Schema, Table};
use serde::{Deserialize, Serialize};

/// The full set of operations needed to migrate one schema into another.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SchemaDiff {
    pub ops: Vec<DiffOp>,
}

impl SchemaDiff {
    /// `true` when no changes are needed.
    pub fn is_empty(&self) -> bool {
        self.ops.is_empty()
    }

    /// `true` when any op is potentially data-losing.
    pub fn has_destructive(&self) -> bool {
        self.ops.iter().any(DiffOp::is_destructive)
    }
}

/// A single migration operation. Serialised tagged by `op` for the UI.
///
/// `rename_all_fields` is required as well as `rename_all`: the latter only
/// camelCases variant names, leaving `foreign_key` / `primary_key` /
/// `enum_type` snake_case in the JSON the diff view reads as `foreignKey`,
/// `primaryKey` and `enumType`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum DiffOp {
    CreateTable {
        table: Table,
    },
    DropTable {
        table: String,
        schema: Option<String>,
    },
    AddColumn {
        table: String,
        schema: Option<String>,
        column: Column,
    },
    DropColumn {
        table: String,
        schema: Option<String>,
        column: String,
    },
    /// A column whose type, nullability, default or generation changed.
    AlterColumn {
        table: String,
        schema: Option<String>,
        before: Column,
        after: Column,
    },
    AddIndex {
        table: String,
        schema: Option<String>,
        index: Index,
    },
    DropIndex {
        table: String,
        schema: Option<String>,
        index: Index,
    },
    AddForeignKey {
        table: String,
        schema: Option<String>,
        foreign_key: ForeignKey,
    },
    DropForeignKey {
        table: String,
        schema: Option<String>,
        foreign_key: ForeignKey,
    },
    AddPrimaryKey {
        table: String,
        schema: Option<String>,
        primary_key: PrimaryKey,
    },
    DropPrimaryKey {
        table: String,
        schema: Option<String>,
    },
    AddCheck {
        table: String,
        schema: Option<String>,
        check: CheckConstraint,
    },
    DropCheck {
        table: String,
        schema: Option<String>,
        check: CheckConstraint,
    },
    CreateEnum {
        enum_type: EnumType,
    },
    /// An enum present in both schemas whose value list changed.
    ///
    /// Matching enums by name alone meant this went entirely undetected: a
    /// value added to or removed from an existing type produced *zero* ops,
    /// so a migration generated from the diff would silently omit it and then
    /// fail on the first row using the new label.
    AlterEnum {
        name: String,
        schema: Option<String>,
        /// Labels in `new` that `old` did not have, in `new`'s order.
        added: Vec<String>,
        /// Labels `old` had that `new` does not.
        removed: Vec<String>,
    },
    DropEnum {
        name: String,
        schema: Option<String>,
    },
}

impl DiffOp {
    /// Whether applying this op can lose data (Atlas-style destructive change).
    pub fn is_destructive(&self) -> bool {
        match self {
            DiffOp::DropTable { .. }
            | DiffOp::DropColumn { .. }
            | DiffOp::DropEnum { .. }
            | DiffOp::DropPrimaryKey { .. } => true,
            // Adding a label is safe; withdrawing one can orphan rows that
            // already hold it.
            DiffOp::AlterEnum { removed, .. } => !removed.is_empty(),
            // Tightening nullability or changing the storage type can fail or
            // truncate existing rows.
            DiffOp::AlterColumn { before, after, .. } => {
                (before.nullable && !after.nullable) || !same_type(before, after)
            }
            _ => false,
        }
    }
}

/// Compute the diff that turns `old` into `new`.
pub fn diff(old: &Schema, new: &Schema) -> SchemaDiff {
    let mut ops: Vec<DiffOp> = Vec::new();

    // ── Enums: create new ones up front ──────────────────────────────────
    for e in &new.enums {
        match old.enums.iter().find(|o| enum_key(o) == enum_key(e)) {
            None => ops.push(DiffOp::CreateEnum {
                enum_type: e.clone(),
            }),
            Some(old_e) => {
                let added: Vec<String> = e
                    .values
                    .iter()
                    .filter(|v| !old_e.values.contains(v))
                    .cloned()
                    .collect();
                let removed: Vec<String> = old_e
                    .values
                    .iter()
                    .filter(|v| !e.values.contains(v))
                    .cloned()
                    .collect();
                // One op per direction: adding a label is safe and removing
                // one is not, and an op that bundled both could only carry
                // the harsher verdict — which would mark the perfectly safe
                // `ADD VALUE` statement destructive too.
                if !added.is_empty() {
                    ops.push(DiffOp::AlterEnum {
                        name: e.name.clone(),
                        schema: e.schema.clone(),
                        added,
                        removed: Vec::new(),
                    });
                }
                if !removed.is_empty() {
                    ops.push(DiffOp::AlterEnum {
                        name: e.name.clone(),
                        schema: e.schema.clone(),
                        added: Vec::new(),
                        removed,
                    });
                }
            }
        }
    }

    // ── New tables ───────────────────────────────────────────────────────
    for t in &new.tables {
        if !old.tables.iter().any(|o| table_key(o) == table_key(t)) {
            ops.push(DiffOp::CreateTable { table: t.clone() });
        }
    }

    // ── Existing tables: mutate in place ─────────────────────────────────
    for new_t in &new.tables {
        let Some(old_t) = old.tables.iter().find(|o| table_key(o) == table_key(new_t)) else {
            continue;
        };
        diff_table(old_t, new_t, &mut ops);
    }

    // ── Dropped tables ───────────────────────────────────────────────────
    for o in &old.tables {
        if !new.tables.iter().any(|n| table_key(n) == table_key(o)) {
            ops.push(DiffOp::DropTable {
                table: o.name.clone(),
                schema: o.schema.clone(),
            });
        }
    }

    // ── Dropped enums (last) ─────────────────────────────────────────────
    for o in &old.enums {
        if !new.enums.iter().any(|n| enum_key(n) == enum_key(o)) {
            ops.push(DiffOp::DropEnum {
                name: o.name.clone(),
                schema: o.schema.clone(),
            });
        }
    }

    SchemaDiff { ops }
}

/// Diff a single table that exists in both schemas. Emits ops in
/// constraint-safe order: drop FKs/indexes, mutate columns, then re-add.
fn diff_table(old_t: &Table, new_t: &Table, ops: &mut Vec<DiffOp>) {
    let table = new_t.name.clone();
    let schema = new_t.schema.clone();

    // Foreign keys removed (drop before columns they reference might vanish).
    for ofk in old_t.foreign_keys.iter().filter(|f| f.enforced) {
        if !new_t
            .foreign_keys
            .iter()
            .any(|nfk| nfk.enforced && fk_key(nfk) == fk_key(ofk))
        {
            ops.push(DiffOp::DropForeignKey {
                table: table.clone(),
                schema: schema.clone(),
                foreign_key: ofk.clone(),
            });
        }
    }

    // Indexes removed.
    for oi in &old_t.indexes {
        if !new_t
            .indexes
            .iter()
            .any(|ni| index_key(ni) == index_key(oi))
        {
            ops.push(DiffOp::DropIndex {
                table: table.clone(),
                schema: schema.clone(),
                index: oi.clone(),
            });
        }
    }

    // Columns dropped.
    for oc in &old_t.columns {
        if !new_t.columns.iter().any(|nc| nc.name == oc.name) {
            ops.push(DiffOp::DropColumn {
                table: table.clone(),
                schema: schema.clone(),
                column: oc.name.clone(),
            });
        }
    }

    // Columns added.
    for nc in &new_t.columns {
        if !old_t.columns.iter().any(|oc| oc.name == nc.name) {
            ops.push(DiffOp::AddColumn {
                table: table.clone(),
                schema: schema.clone(),
                column: nc.clone(),
            });
        }
    }

    // Columns altered.
    for nc in &new_t.columns {
        if let Some(oc) = old_t.columns.iter().find(|oc| oc.name == nc.name) {
            if !columns_equal(oc, nc) {
                ops.push(DiffOp::AlterColumn {
                    table: table.clone(),
                    schema: schema.clone(),
                    before: oc.clone(),
                    after: nc.clone(),
                });
            }
        }
    }

    // Primary key change.
    if !pk_equal(&old_t.primary_key, &new_t.primary_key) {
        if old_t.primary_key.is_some() {
            ops.push(DiffOp::DropPrimaryKey {
                table: table.clone(),
                schema: schema.clone(),
            });
        }
        if let Some(pk) = &new_t.primary_key {
            ops.push(DiffOp::AddPrimaryKey {
                table: table.clone(),
                schema: schema.clone(),
                primary_key: pk.clone(),
            });
        }
    }

    // Checks dropped / added.
    for oc in &old_t.checks {
        if !new_t.checks.iter().any(|nc| nc.expression == oc.expression) {
            ops.push(DiffOp::DropCheck {
                table: table.clone(),
                schema: schema.clone(),
                check: oc.clone(),
            });
        }
    }
    for nc in &new_t.checks {
        if !old_t.checks.iter().any(|oc| oc.expression == nc.expression) {
            ops.push(DiffOp::AddCheck {
                table: table.clone(),
                schema: schema.clone(),
                check: nc.clone(),
            });
        }
    }

    // Indexes added.
    for ni in &new_t.indexes {
        if !old_t
            .indexes
            .iter()
            .any(|oi| index_key(oi) == index_key(ni))
        {
            ops.push(DiffOp::AddIndex {
                table: table.clone(),
                schema: schema.clone(),
                index: ni.clone(),
            });
        }
    }

    // Foreign keys added.
    for nfk in new_t.foreign_keys.iter().filter(|f| f.enforced) {
        if !old_t
            .foreign_keys
            .iter()
            .any(|ofk| ofk.enforced && fk_key(ofk) == fk_key(nfk))
        {
            ops.push(DiffOp::AddForeignKey {
                table: table.clone(),
                schema: schema.clone(),
                foreign_key: nfk.clone(),
            });
        }
    }
}

// ─── Matching keys & equality ────────────────────────────────────────────

fn table_key(t: &Table) -> (Option<String>, String) {
    (t.schema.clone(), t.name.clone())
}

fn enum_key(e: &EnumType) -> (Option<String>, String) {
    (e.schema.clone(), e.name.clone())
}

/// Foreign keys match on their column set + target (name may be auto-generated).
fn fk_key(fk: &ForeignKey) -> (Vec<String>, Option<String>, String, Vec<String>) {
    (
        fk.columns.clone(),
        fk.ref_schema.clone(),
        fk.ref_table.clone(),
        fk.ref_columns.clone(),
    )
}

/// Indexes match on (uniqueness, column set, partial predicate); the
/// auto-generated name is ignored so a rename alone is not a change.
fn index_key(i: &Index) -> (bool, Vec<String>, Option<String>) {
    (i.unique, i.columns.clone(), i.partial_predicate.clone())
}

fn pk_equal(a: &Option<PrimaryKey>, b: &Option<PrimaryKey>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(x), Some(y)) => x.columns == y.columns,
        _ => false,
    }
}

/// Whether two same-named columns are semantically identical.
fn columns_equal(a: &Column, b: &Column) -> bool {
    same_type(a, b)
        && a.nullable == b.nullable
        && a.default == b.default
        && a.is_auto_increment == b.is_auto_increment
        && generated_equal(a, b)
}

fn generated_equal(a: &Column, b: &Column) -> bool {
    match (&a.generated, &b.generated) {
        (None, None) => true,
        (Some(x), Some(y)) => x.expression == y.expression && x.stored == y.stored,
        _ => false,
    }
}

/// Compare canonical types structurally (ignoring native-type strings).
fn same_type(a: &Column, b: &Column) -> bool {
    // CanonicalType isn't PartialEq; serialise to compare structurally. Cheap at
    // diff scale and avoids a hand-written deep comparison.
    serde_json::to_string(&a.canonical_type).ok() == serde_json::to_string(&b.canonical_type).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parsers::sql_pg;

    fn parse(sql: &str) -> Schema {
        sql_pg::parse(sql).expect("parse")
    }

    /// Before `AlterEnum` existed, enums were matched on name alone and a
    /// changed value list produced no ops at all — a migration built from the
    /// diff would omit the change and fail on the first row using the new
    /// label.
    #[test]
    fn detects_a_value_added_to_an_existing_enum() {
        let old = parse("CREATE TYPE mood AS ENUM ('ok', 'bad');");
        let new = parse("CREATE TYPE mood AS ENUM ('ok', 'bad', 'great');");
        let d = diff(&old, &new);
        match d.ops.as_slice() {
            [DiffOp::AlterEnum {
                name,
                added,
                removed,
                ..
            }] => {
                assert_eq!(name, "mood");
                assert_eq!(added, &["great".to_string()]);
                assert!(removed.is_empty());
            }
            other => panic!("expected one AlterEnum, got {other:?}"),
        }
        assert!(!d.has_destructive(), "adding a label loses nothing");
    }

    #[test]
    fn a_removed_enum_value_is_destructive() {
        let old = parse("CREATE TYPE mood AS ENUM ('ok', 'bad', 'great');");
        let new = parse("CREATE TYPE mood AS ENUM ('ok', 'great');");
        let d = diff(&old, &new);
        match d.ops.as_slice() {
            [DiffOp::AlterEnum { added, removed, .. }] => {
                assert!(added.is_empty());
                assert_eq!(removed, &["bad".to_string()]);
            }
            other => panic!("expected one AlterEnum, got {other:?}"),
        }
        assert!(
            d.has_destructive(),
            "rows may still hold the withdrawn label"
        );
    }

    #[test]
    fn an_unchanged_enum_produces_no_ops() {
        let old = parse("CREATE TYPE mood AS ENUM ('ok', 'bad');");
        let new = parse("CREATE TYPE mood AS ENUM ('ok', 'bad');");
        assert!(diff(&old, &new).ops.is_empty());
    }

    #[test]
    fn postgres_emits_add_value_and_refuses_to_invent_a_removal() {
        let old = parse("CREATE TYPE mood AS ENUM ('ok', 'bad');");
        let new = parse("CREATE TYPE mood AS ENUM ('ok', 'great');");
        let sql = crate::diff::emit::emit(&diff(&old, &new), "postgres").expect("emit");
        assert!(sql.contains("ADD VALUE 'great'"), "{sql}");
        // The safe half is not tarred with the destructive marker.
        assert!(
            !sql.contains("-- [destructive]\nALTER TYPE"),
            "ADD VALUE is not destructive: {sql}"
        );
        // No DDL is invented for the removal — PostgreSQL has none.
        assert!(sql.contains("cannot remove 'bad'"), "{sql}");
        assert!(
            !sql.lines()
                .any(|l| !l.trim_start().starts_with("--") && l.contains("DROP VALUE")),
            "no statement may claim to drop a value: {sql}"
        );
    }

    #[test]
    fn dialects_without_an_enum_type_get_a_note_not_broken_ddl() {
        let old = parse("CREATE TYPE mood AS ENUM ('ok');");
        let new = parse("CREATE TYPE mood AS ENUM ('ok', 'great');");
        let d = diff(&old, &new);
        for dialect in ["mysql", "sqlite", "mssql"] {
            let sql = crate::diff::emit::emit(&d, dialect).expect("emit");
            assert!(
                sql.trim_start().starts_with("--"),
                "{dialect} should emit a note, got: {sql}"
            );
            assert!(!sql.contains("ALTER TYPE"), "{dialect}: {sql}");
        }
    }

    #[test]
    fn detects_new_table() {
        let old = parse("CREATE TABLE users (id INT PRIMARY KEY);");
        let new = parse(
            "CREATE TABLE users (id INT PRIMARY KEY);
             CREATE TABLE posts (id INT PRIMARY KEY);",
        );
        let d = diff(&old, &new);
        assert!(matches!(d.ops.as_slice(), [DiffOp::CreateTable { .. }]));
        assert!(!d.has_destructive());
    }

    #[test]
    fn detects_dropped_table_destructive() {
        let old = parse("CREATE TABLE a (id INT); CREATE TABLE b (id INT);");
        let new = parse("CREATE TABLE a (id INT);");
        let d = diff(&old, &new);
        assert!(matches!(d.ops.as_slice(), [DiffOp::DropTable { .. }]));
        assert!(d.has_destructive());
    }

    #[test]
    fn detects_add_and_drop_column() {
        let old = parse("CREATE TABLE t (id INT, old_col TEXT);");
        let new = parse("CREATE TABLE t (id INT, new_col TEXT);");
        let d = diff(&old, &new);
        assert_eq!(d.ops.len(), 2);
        assert!(d
            .ops
            .iter()
            .any(|o| matches!(o, DiffOp::DropColumn { column, .. } if column == "old_col")));
        assert!(d
            .ops
            .iter()
            .any(|o| matches!(o, DiffOp::AddColumn { column, .. } if column.name == "new_col")));
        assert!(d.has_destructive()); // the drop
    }

    #[test]
    fn detects_type_change() {
        let old = parse("CREATE TABLE t (id INT, qty INTEGER);");
        let new = parse("CREATE TABLE t (id INT, qty BIGINT);");
        let d = diff(&old, &new);
        assert!(matches!(d.ops.as_slice(), [DiffOp::AlterColumn { .. }]));
        assert!(d.has_destructive());
    }

    #[test]
    fn nullable_widening_is_not_destructive() {
        let old = parse("CREATE TABLE t (id INT, name TEXT NOT NULL);");
        let new = parse("CREATE TABLE t (id INT, name TEXT);");
        let d = diff(&old, &new);
        assert!(matches!(d.ops.as_slice(), [DiffOp::AlterColumn { .. }]));
        assert!(!d.has_destructive());
    }

    #[test]
    fn detects_fk_and_index_changes() {
        let old = parse(
            "CREATE TABLE users (id INT PRIMARY KEY);
             CREATE TABLE posts (id INT PRIMARY KEY, uid INT);",
        );
        let new = parse(
            "CREATE TABLE users (id INT PRIMARY KEY);
             CREATE TABLE posts (id INT PRIMARY KEY, uid INT,
                CONSTRAINT fk FOREIGN KEY (uid) REFERENCES users(id));
             CREATE INDEX idx_uid ON posts (uid);",
        );
        let d = diff(&old, &new);
        assert!(d
            .ops
            .iter()
            .any(|o| matches!(o, DiffOp::AddForeignKey { .. })));
        assert!(d.ops.iter().any(|o| matches!(o, DiffOp::AddIndex { .. })));
    }

    #[test]
    fn identical_schemas_have_no_ops() {
        let sql = "CREATE TABLE t (id INT PRIMARY KEY, name TEXT NOT NULL);";
        let d = diff(&parse(sql), &parse(sql));
        assert!(d.is_empty());
    }
}
