//! Schema diffing — a DB-design utility for comparing two table designs.
//!
//! Given two [`TableSchema`]s (for example one introspected from a live
//! database and one expected/desired), [`TableSchema::diff`] reports the
//! column- and key-level differences. This underpins "design drift" checks and
//! pre-sync validation.

use crate::model::{Column, TableSchema};

/// How a single column changed between two schemas.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColumnChange {
    pub name: String,
    pub before: Column,
    pub after: Column,
}

/// The difference turning a `baseline` schema into a `target` schema.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SchemaDiff {
    /// Columns present in `target` but not in `baseline`.
    pub added: Vec<Column>,
    /// Column names present in `baseline` but not in `target`.
    pub removed: Vec<String>,
    /// Columns present in both but with a differing type/nullability.
    pub changed: Vec<ColumnChange>,
    /// `true` if the primary key (columns or order) differs.
    pub primary_key_changed: bool,
}

impl SchemaDiff {
    /// `true` when the two schemas are structurally identical.
    pub fn is_empty(&self) -> bool {
        self.added.is_empty()
            && self.removed.is_empty()
            && self.changed.is_empty()
            && !self.primary_key_changed
    }

    /// A human-readable, line-per-change summary. Markers: `+` add, `-` only in
    /// baseline, `~` type/nullability change, `!` primary-key change. Empty
    /// string when there is no difference.
    pub fn summary(&self) -> String {
        fn nn(nullable: bool) -> &'static str {
            if nullable {
                "NULL"
            } else {
                "NOT NULL"
            }
        }
        let mut out = String::new();
        for c in &self.added {
            out.push_str(&format!(
                "+ {} {} {}\n",
                c.name,
                c.data_type,
                nn(c.nullable)
            ));
        }
        for name in &self.removed {
            out.push_str(&format!("- {name}\n"));
        }
        for ch in &self.changed {
            out.push_str(&format!(
                "~ {}: {} {} -> {} {}\n",
                ch.name,
                ch.before.data_type,
                nn(ch.before.nullable),
                ch.after.data_type,
                nn(ch.after.nullable),
            ));
        }
        if self.primary_key_changed {
            out.push_str("! primary key differs\n");
        }
        out
    }
}

impl TableSchema {
    /// Compute the diff that turns `baseline` into `self`.
    ///
    /// Column matching is case-insensitive (matching Spanner/BigQuery identifier
    /// rules); primary-key comparison is order-sensitive but case-insensitive.
    pub fn diff(&self, baseline: &TableSchema) -> SchemaDiff {
        let mut diff = SchemaDiff::default();

        for col in &self.columns {
            match baseline.column(&col.name) {
                None => diff.added.push(col.clone()),
                Some(prev) if prev.data_type != col.data_type || prev.nullable != col.nullable => {
                    diff.changed.push(ColumnChange {
                        name: col.name.clone(),
                        before: prev.clone(),
                        after: col.clone(),
                    });
                }
                Some(_) => {}
            }
        }

        for col in &baseline.columns {
            if self.column(&col.name).is_none() {
                diff.removed.push(col.name.clone());
            }
        }

        let pk_eq = self.primary_key.len() == baseline.primary_key.len()
            && self
                .primary_key
                .iter()
                .zip(&baseline.primary_key)
                .all(|(a, b)| a.eq_ignore_ascii_case(b));
        diff.primary_key_changed = !pk_eq;

        diff
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::DataType;

    fn col(name: &str, dt: DataType, nullable: bool) -> Column {
        Column {
            name: name.into(),
            data_type: dt,
            nullable,
        }
    }

    fn schema(cols: Vec<Column>, pk: &[&str]) -> TableSchema {
        TableSchema {
            table: "T".into(),
            columns: cols,
            primary_key: pk.iter().map(|s| s.to_string()).collect(),
        }
    }

    #[test]
    fn identical_schemas_have_empty_diff() {
        let a = schema(vec![col("Id", DataType::Int64, false)], &["Id"]);
        let b = a.clone();
        assert!(a.diff(&b).is_empty());
    }

    #[test]
    fn detects_added_removed_changed_and_pk() {
        let baseline = schema(
            vec![
                col("Id", DataType::Int64, false),
                col("Old", DataType::String, true),
                col("Score", DataType::Int64, true),
            ],
            &["Id"],
        );
        let target = schema(
            vec![
                col("Id", DataType::Int64, false),
                col("Score", DataType::Float64, true), // type changed
                col("New", DataType::String, true),    // added
            ],
            &["Id", "Score"], // pk changed
        );

        let d = target.diff(&baseline);
        assert_eq!(d.added.len(), 1);
        assert_eq!(d.added[0].name, "New");
        assert_eq!(d.removed, vec!["Old".to_string()]);
        assert_eq!(d.changed.len(), 1);
        assert_eq!(d.changed[0].name, "Score");
        assert!(d.primary_key_changed);
        assert!(!d.is_empty());
    }

    #[test]
    fn summary_lists_every_change() {
        let baseline = schema(
            vec![
                col("Id", DataType::Int64, false),
                col("Old", DataType::String, true),
                col("Score", DataType::Int64, true),
            ],
            &["Id"],
        );
        let target = schema(
            vec![
                col("Id", DataType::Int64, false),
                col("Score", DataType::Float64, true),
                col("New", DataType::String, true),
            ],
            &["Id", "Score"],
        );
        let s = target.diff(&baseline).summary();
        assert_eq!(
            s,
            "+ New STRING NULL\n- Old\n~ Score: INT64 NULL -> FLOAT64 NULL\n! primary key differs\n"
        );
        assert!(schema(vec![col("Id", DataType::Int64, false)], &["Id"])
            .diff(&schema(vec![col("Id", DataType::Int64, false)], &["Id"]))
            .summary()
            .is_empty());
    }
}
