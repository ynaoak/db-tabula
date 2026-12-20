//! Secondary table structure — indexes and foreign keys — as introspected
//! from a live database by [`crate::client::DbClient::table_details`].
//!
//! [`TableSchema`](super::TableSchema) stays the *primary* design (columns +
//! primary key): it is what `sync`/`migrate` operate on. This module is the
//! read-only rest of a `\d`-style description, kept separate so the write
//! paths never depend on it.

use std::fmt;

/// One index on a table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexInfo {
    pub name: String,
    /// Column names in index order. An expression (functional) index term
    /// has no column name; it appears as the literal `"(expression)"`.
    pub columns: Vec<String>,
    pub unique: bool,
    /// A short annotation when the index is more than a plain secondary
    /// index — `"primary key"`, `"unique constraint"`, `"partial"` — or a
    /// definition fragment when the column list alone cannot describe it.
    pub note: Option<String>,
}

/// One foreign key on a table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForeignKeyInfo {
    /// Constraint name. SQLite foreign keys have none.
    pub name: Option<String>,
    /// Referencing columns, in key order.
    pub columns: Vec<String>,
    pub ref_table: String,
    /// Referenced columns. Empty when the FK implicitly references the
    /// target's primary key (SQLite allows omitting them).
    pub ref_columns: Vec<String>,
}

/// A table's indexes and foreign keys.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TableDetails {
    pub indexes: Vec<IndexInfo>,
    pub foreign_keys: Vec<ForeignKeyInfo>,
}

impl TableDetails {
    /// True when there is nothing to show.
    pub fn is_empty(&self) -> bool {
        self.indexes.is_empty() && self.foreign_keys.is_empty()
    }
}

/// psql-inspired rendering, printed after the column list:
///
/// ```text
/// indexes:
///     idx_users_email UNIQUE (email)
///     idx_users_name (last_name, first_name) [partial]
/// foreign keys:
///     fk_team (team_id) REFERENCES teams (id)
/// ```
///
/// Sections with nothing in them are omitted entirely.
impl fmt::Display for TableDetails {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if !self.indexes.is_empty() {
            writeln!(f, "indexes:")?;
            for ix in &self.indexes {
                write!(f, "    {}", ix.name)?;
                if ix.unique {
                    write!(f, " UNIQUE")?;
                }
                write!(f, " ({})", ix.columns.join(", "))?;
                if let Some(note) = &ix.note {
                    write!(f, " [{note}]")?;
                }
                writeln!(f)?;
            }
        }
        if !self.foreign_keys.is_empty() {
            writeln!(f, "foreign keys:")?;
            for fk in &self.foreign_keys {
                write!(f, "    ")?;
                if let Some(name) = &fk.name {
                    write!(f, "{name} ")?;
                }
                write!(f, "({}) REFERENCES {}", fk.columns.join(", "), fk.ref_table)?;
                if !fk.ref_columns.is_empty() {
                    write!(f, " ({})", fk.ref_columns.join(", "))?;
                }
                writeln!(f)?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_both_sections_psql_style() {
        let d = TableDetails {
            indexes: vec![
                IndexInfo {
                    name: "idx_email".into(),
                    columns: vec!["email".into()],
                    unique: true,
                    note: None,
                },
                IndexInfo {
                    name: "idx_name".into(),
                    columns: vec!["last".into(), "first".into()],
                    unique: false,
                    note: Some("partial".into()),
                },
            ],
            foreign_keys: vec![ForeignKeyInfo {
                name: Some("fk_team".into()),
                columns: vec!["team_id".into()],
                ref_table: "teams".into(),
                ref_columns: vec!["id".into()],
            }],
        };
        assert_eq!(
            d.to_string(),
            "indexes:\n    idx_email UNIQUE (email)\n    idx_name (last, first) [partial]\n\
             foreign keys:\n    fk_team (team_id) REFERENCES teams (id)\n"
        );
    }

    #[test]
    fn unnamed_fk_and_implicit_ref_columns_render_cleanly() {
        let d = TableDetails {
            indexes: vec![],
            foreign_keys: vec![ForeignKeyInfo {
                name: None,
                columns: vec!["team_id".into()],
                ref_table: "teams".into(),
                ref_columns: vec![],
            }],
        };
        assert_eq!(
            d.to_string(),
            "foreign keys:\n    (team_id) REFERENCES teams\n"
        );
    }

    #[test]
    fn empty_details_render_nothing() {
        assert!(TableDetails::default().is_empty());
        assert_eq!(TableDetails::default().to_string(), "");
    }
}
