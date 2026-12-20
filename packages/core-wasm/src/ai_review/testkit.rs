//! Tiny schema builders shared by the unit tests.

use crate::ir::Severity;
use crate::ir::{
    CanonicalType, Column, ForeignKey, Index, IntSize, PrimaryKey, Schema, SubjectArea, Table,
};
use crate::lint::Finding;

pub fn int() -> CanonicalType {
    CanonicalType::Int {
        size: IntSize::Regular,
        signed: true,
    }
}

pub fn text(max: Option<u32>) -> CanonicalType {
    CanonicalType::Text { max }
}

pub fn col(name: &str, ty: CanonicalType) -> Column {
    Column {
        name: name.into(),
        canonical_type: ty,
        native_type: String::new(),
        nullable: true,
        default: None,
        is_auto_increment: false,
        generated: None,
        comment: None,
    }
}

/// A NOT NULL column.
pub fn nn(name: &str, ty: CanonicalType) -> Column {
    Column {
        nullable: false,
        ..col(name, ty)
    }
}

pub fn table(name: &str, columns: Vec<Column>) -> Table {
    Table {
        name: name.into(),
        schema: None,
        columns,
        primary_key: None,
        indexes: Vec::new(),
        foreign_keys: Vec::new(),
        checks: Vec::new(),
        comment: None,
    }
}

/// A table `id int PK AI` plus `columns`.
pub fn with_id(name: &str, mut columns: Vec<Column>) -> Table {
    let mut id = nn("id", int());
    id.is_auto_increment = true;
    columns.insert(0, id);
    let mut t = table(name, columns);
    t.primary_key = Some(PrimaryKey {
        columns: vec!["id".into()],
        name: None,
    });
    t
}

pub fn index(columns: &[&str], unique: bool) -> Index {
    Index {
        name: None,
        columns: columns.iter().map(|c| c.to_string()).collect(),
        unique,
        partial_predicate: None,
    }
}

pub fn fk(column: &str, ref_table: &str, ref_column: &str, enforced: bool) -> ForeignKey {
    ForeignKey {
        name: None,
        columns: vec![column.into()],
        ref_table: ref_table.into(),
        ref_schema: None,
        ref_columns: vec![ref_column.into()],
        on_delete: None,
        on_update: None,
        enforced,
    }
}

pub fn schema(tables: Vec<Table>) -> Schema {
    Schema {
        tables,
        ..Schema::default()
    }
}

pub fn area(name: &str, tables: &[&str]) -> SubjectArea {
    SubjectArea {
        name: name.into(),
        color: None,
        tables: tables.iter().map(|t| t.to_string()).collect(),
    }
}

pub fn finding(rule: &str, table: Option<&str>, column: Option<&str>) -> Finding {
    Finding {
        rule: rule.into(),
        severity: Severity::Warning,
        message: String::new(),
        table: table.map(Into::into),
        column: column.map(Into::into),
        hint: None,
    }
}
