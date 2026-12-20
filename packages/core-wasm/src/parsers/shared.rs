/// Shared parsing utilities used across all dialect parsers.
use sqlparser::ast::{
    CharacterLength, ColumnOption, ColumnOptionDef, ExactNumberInfo, ObjectName, ObjectNamePart,
    ReferentialAction as SqlRefAction, TableConstraint,
};

use crate::ir::{
    CheckConstraint, ForeignKey, Index, PrimaryKey, ReferentialAction, Severity, Warning,
    WarningCategory,
};

// ─── ObjectName helpers ────────────────────────────────────────────────────

pub fn last_ident(name: &ObjectName) -> String {
    name.0
        .last()
        .and_then(ObjectNamePart::as_ident)
        .map(|i| i.value.clone())
        .unwrap_or_default()
}

pub fn schema_part(name: &ObjectName) -> Option<String> {
    if name.0.len() > 1 {
        name.0[name.0.len() - 2].as_ident().map(|i| i.value.clone())
    } else {
        None
    }
}

// ─── Type info helpers ─────────────────────────────────────────────────────

pub fn exact_number_info(info: &ExactNumberInfo) -> (u8, u8) {
    match info {
        ExactNumberInfo::PrecisionAndScale(p, s) => (*p as u8, *s as u8),
        ExactNumberInfo::Precision(p) => (*p as u8, 0),
        ExactNumberInfo::None => (0, 0),
    }
}

pub fn char_len_to_u32(len: Option<&CharacterLength>) -> Option<u32> {
    len.map(|l| match l {
        CharacterLength::IntegerLength { length, .. } => *length as u32,
        CharacterLength::Max => u32::MAX,
    })
}

// ─── Referential action ────────────────────────────────────────────────────

pub fn convert_ref_action(action: &SqlRefAction) -> ReferentialAction {
    match action {
        SqlRefAction::Cascade => ReferentialAction::Cascade,
        SqlRefAction::SetNull => ReferentialAction::SetNull,
        SqlRefAction::SetDefault => ReferentialAction::SetDefault,
        SqlRefAction::Restrict => ReferentialAction::Restrict,
        SqlRefAction::NoAction => ReferentialAction::NoAction,
    }
}

// ─── Table constraints ─────────────────────────────────────────────────────

/// Parse table-level constraints, appending to the provided vecs.
pub fn process_table_constraints(
    constraints: &[TableConstraint],
    primary_key: &mut Option<PrimaryKey>,
    indexes: &mut Vec<Index>,
    foreign_keys: &mut Vec<ForeignKey>,
    checks: &mut Vec<CheckConstraint>,
) {
    for constraint in constraints {
        match constraint {
            TableConstraint::PrimaryKey { name, columns, .. } => {
                *primary_key = Some(PrimaryKey {
                    columns: columns.iter().map(|c| c.value.clone()).collect(),
                    name: name.as_ref().map(|n| n.value.clone()),
                });
            }
            TableConstraint::Unique { name, columns, .. } => {
                indexes.push(Index {
                    name: name.as_ref().map(|n| n.value.clone()),
                    columns: columns.iter().map(|c| c.value.clone()).collect(),
                    unique: true,
                    partial_predicate: None,
                });
            }
            TableConstraint::ForeignKey {
                name,
                columns,
                foreign_table,
                referred_columns,
                on_delete,
                on_update,
                ..
            } => {
                foreign_keys.push(ForeignKey {
                    name: name.as_ref().map(|n| n.value.clone()),
                    columns: columns.iter().map(|c| c.value.clone()).collect(),
                    ref_table: last_ident(foreign_table),
                    ref_schema: schema_part(foreign_table),
                    ref_columns: referred_columns.iter().map(|c| c.value.clone()).collect(),
                    on_delete: on_delete.as_ref().map(convert_ref_action),
                    on_update: on_update.as_ref().map(convert_ref_action),
                    enforced: true,
                });
            }
            TableConstraint::Check { name, expr } => {
                checks.push(CheckConstraint {
                    name: name.as_ref().map(|n| n.value.clone()),
                    expression: expr.to_string(),
                });
            }
            _ => {}
        }
    }
}

/// Extract inline FK, UNIQUE/PK and CHECK options from a column's option list.
pub fn process_inline_column_options(
    col_name: &str,
    options: &[ColumnOptionDef],
    primary_key: &mut Option<PrimaryKey>,
    foreign_keys: &mut Vec<ForeignKey>,
    indexes: &mut Vec<Index>,
    checks: &mut Vec<CheckConstraint>,
) {
    for opt in options {
        match &opt.option {
            ColumnOption::Unique {
                is_primary: true, ..
            } => {
                if primary_key.is_none() {
                    *primary_key = Some(PrimaryKey {
                        columns: vec![col_name.to_string()],
                        name: opt.name.as_ref().map(|n| n.value.clone()),
                    });
                }
            }
            // A column-level `UNIQUE`. Only the `is_primary: true` half was
            // handled before, so `col INT UNIQUE` — ordinary DDL — parsed to a
            // table with no unique index at all, and every consumer of that
            // fact (the diff, the redundant-index lint, the emitters, and now
            // the crow's-foot derivation, which reads it to tell one-to-one
            // from one-to-many) silently lost it.
            ColumnOption::Unique {
                is_primary: false, ..
            } => {
                indexes.push(Index {
                    name: opt.name.as_ref().map(|n| n.value.clone()),
                    columns: vec![col_name.to_string()],
                    unique: true,
                    partial_predicate: None,
                });
            }
            ColumnOption::ForeignKey {
                foreign_table,
                referred_columns,
                on_delete,
                on_update,
                ..
            } => {
                foreign_keys.push(ForeignKey {
                    name: opt.name.as_ref().map(|n| n.value.clone()),
                    columns: vec![col_name.to_string()],
                    ref_table: last_ident(foreign_table),
                    ref_schema: schema_part(foreign_table),
                    ref_columns: referred_columns.iter().map(|i| i.value.clone()).collect(),
                    on_delete: on_delete.as_ref().map(convert_ref_action),
                    on_update: on_update.as_ref().map(convert_ref_action),
                    enforced: true,
                });
            }
            // A column-level `CHECK`, the same omission the `UNIQUE` arm above
            // used to have: `n INT CHECK (n > 0)` is ordinary DDL, and it
            // parsed to a table with no checks at all. Every consumer lost it
            // — `convert` dropped the constraint from its output, `diff` could
            // not see one being added or removed, and the seed generator could
            // not warn that it was generating rows the constraint may reject.
            ColumnOption::Check(expr) => {
                checks.push(CheckConstraint {
                    name: opt.name.as_ref().map(|n| n.value.clone()),
                    expression: expr.to_string(),
                });
            }
            _ => {}
        }
    }
}

/// Check if a `ColumnOption::DialectSpecific` token list signals AUTO_INCREMENT.
pub fn is_auto_increment_option(tokens: &[sqlparser::tokenizer::Token]) -> bool {
    tokens.iter().any(|t| {
        t.to_string().to_uppercase() == "AUTO_INCREMENT"
            || t.to_string().to_uppercase() == "AUTOINCREMENT"
            || t.to_string().to_uppercase() == "IDENTITY"
    })
}

/// Construct a Warning at the given location.
pub fn warn_lossy(message: impl Into<String>, location: impl Into<String>) -> Warning {
    Warning {
        severity: Severity::Warning,
        category: WarningCategory::LossyConversion,
        message: message.into(),
        location: Some(location.into()),
    }
}

pub fn warn_unsupported(message: impl Into<String>, location: impl Into<String>) -> Warning {
    Warning {
        severity: Severity::Warning,
        category: WarningCategory::UnsupportedFeature,
        message: message.into(),
        location: Some(location.into()),
    }
}
