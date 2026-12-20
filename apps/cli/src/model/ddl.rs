//! Migration planning: turn a *desired* table design into the DDL needed to
//! bring a database up to it.
//!
//! This is the actionable counterpart to [`crate::model::SchemaDiff`]: given
//! the desired schema and the current one (if the table exists), produce the
//! statements to apply, plus a record of changes that cannot be applied
//! automatically.

use crate::model::{Column, Dialect, SchemaDiff, TableSchema};

/// A plan describing how to migrate a table to a desired design.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MigrationPlan {
    /// DDL statements to execute, in order.
    pub statements: Vec<String>,
    /// Human-readable warnings for changes that are *not* applied
    /// automatically (e.g. dropped or type-changed columns when destructive
    /// changes are disallowed, or primary-key changes).
    pub warnings: Vec<String>,
    /// Count of statements in [`Self::statements`] that are destructive
    /// (`DROP COLUMN`, or a column type/nullability `ALTER`/`MODIFY`) —
    /// i.e. only ever non-zero when `allow_destructive` was set. Callers use
    /// this to call out the risk before applying, e.g. in a confirmation
    /// prompt.
    pub destructive: usize,
}

impl MigrationPlan {
    /// `true` when there is nothing to apply and nothing to warn about.
    pub fn is_empty(&self) -> bool {
        self.statements.is_empty() && self.warnings.is_empty()
    }

    /// Build a plan to reach `desired` from `current` (the live table, or
    /// `None` if it does not exist yet).
    ///
    /// Additive changes (new tables/columns) are always emitted as DDL.
    /// Destructive changes (dropping columns, altering a column's type or
    /// nullability) are emitted as DDL only when `allow_destructive` is set;
    /// otherwise they are reported as warnings. Primary-key changes are always
    /// reported as warnings — they cannot be altered in place portably.
    pub fn build(
        desired: &TableSchema,
        current: Option<&TableSchema>,
        dialect: Dialect,
        allow_destructive: bool,
    ) -> Self {
        let mut plan = MigrationPlan::default();

        let current = match current {
            None => {
                plan.statements.push(desired.create_ddl(dialect));
                return plan;
            }
            Some(c) => c,
        };

        let diff: SchemaDiff = desired.diff(current);

        // Additive: new columns.
        for col in &diff.added {
            plan.statements.push(desired.add_column_ddl(col, dialect));
            if !col.nullable {
                plan.warnings.push(format!(
                    "added column `{}` is NOT NULL; most databases only allow this on an empty \
                     table or with a default",
                    col.name
                ));
            }
        }

        // Column type/nullability changes.
        for change in &diff.changed {
            if allow_destructive {
                let (stmts, warn) =
                    alter_column_ddl(dialect, &desired.table, &change.before, &change.after);
                plan.destructive += stmts.len();
                plan.statements.extend(stmts);
                if let Some(w) = warn {
                    plan.warnings.push(w);
                }
            } else {
                plan.warnings.push(format!(
                    "column `{}` type/nullability differs ({} {} -> {} {}); rerun with \
                     --allow-destructive to alter it",
                    change.name,
                    dialect.type_ddl(&change.before.data_type),
                    nullability(change.before.nullable),
                    dialect.type_ddl(&change.after.data_type),
                    nullability(change.after.nullable),
                ));
            }
        }

        // Dropped columns.
        for name in &diff.removed {
            if allow_destructive {
                plan.statements
                    .push(drop_column_ddl(dialect, &desired.table, name));
                plan.destructive += 1;
            } else {
                plan.warnings.push(format!(
                    "column `{name}` exists in the database but not in the desired design; rerun \
                     with --allow-destructive to drop it"
                ));
            }
        }

        // Primary-key changes are never applied automatically.
        if diff.primary_key_changed {
            plan.warnings.push(format!(
                "primary key differs (database {:?} -> desired {:?}); a primary key cannot be \
                 altered in place",
                current.primary_key, desired.primary_key
            ));
        }

        plan
    }
}

fn nullability(nullable: bool) -> &'static str {
    if nullable {
        "NULL"
    } else {
        "NOT NULL"
    }
}

/// `ALTER TABLE … DROP COLUMN …` (uniform across the supported dialects).
fn drop_column_ddl(dialect: Dialect, table: &str, column: &str) -> String {
    format!(
        "ALTER TABLE {} DROP COLUMN {}",
        dialect.quote_ident(table),
        dialect.quote_ident(column)
    )
}

/// DDL to change a column from `before` to `after`. Returns the statements to
/// run plus an optional warning when the dialect cannot express the change.
fn alter_column_ddl(
    dialect: Dialect,
    table: &str,
    before: &Column,
    after: &Column,
) -> (Vec<String>, Option<String>) {
    let t = dialect.quote_ident(table);
    let c = dialect.quote_ident(&after.name);
    let ty = dialect.type_ddl(&after.data_type);
    let type_changed = before.data_type != after.data_type;
    let null_changed = before.nullable != after.nullable;

    match dialect {
        // PostgreSQL alters type and nullability with separate clauses.
        Dialect::Postgres => {
            let mut stmts = Vec::new();
            if type_changed {
                stmts.push(format!("ALTER TABLE {t} ALTER COLUMN {c} TYPE {ty}"));
            }
            if null_changed {
                let action = if after.nullable {
                    "DROP NOT NULL"
                } else {
                    "SET NOT NULL"
                };
                stmts.push(format!("ALTER TABLE {t} ALTER COLUMN {c} {action}"));
            }
            (stmts, None)
        }
        // MySQL restates the whole column definition.
        Dialect::MySql => {
            let nn = if after.nullable { "" } else { " NOT NULL" };
            (
                vec![format!("ALTER TABLE {t} MODIFY COLUMN {c} {ty}{nn}")],
                None,
            )
        }
        // SQL Server restates type + nullability in one ALTER COLUMN.
        Dialect::SqlServer => {
            let nn = if after.nullable { "NULL" } else { "NOT NULL" };
            (
                vec![format!("ALTER TABLE {t} ALTER COLUMN {c} {ty} {nn}")],
                None,
            )
        }
        // Spanner restates type, with NOT NULL appended when required.
        Dialect::Spanner => {
            let nn = if after.nullable { "" } else { " NOT NULL" };
            (
                vec![format!("ALTER TABLE {t} ALTER COLUMN {c} {ty}{nn}")],
                None,
            )
        }
        // SQLite's ALTER TABLE cannot change a column's type or nullability
        // at all — the supported change is the 12-step table rebuild
        // (create-new / copy / drop / rename), which silently rewrites the
        // whole table and is not safe to generate unattended.
        Dialect::Sqlite => (
            Vec::new(),
            Some(format!(
                "column `{}` change not auto-applied for SQLite \
                 (ALTER TABLE cannot change a column's type or nullability; \
                 recreate the table and copy the data)",
                after.name
            )),
        ),
        // BigQuery's ALTER COLUMN is limited; don't risk it.
        Dialect::BigQuery => (
            Vec::new(),
            Some(format!(
                "column `{}` change not auto-applied for BigQuery",
                after.name
            )),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Column, DataType};

    fn col(name: &str, dt: DataType, nullable: bool) -> Column {
        Column {
            name: name.into(),
            data_type: dt,
            nullable,
        }
    }

    fn schema(cols: Vec<Column>, pk: &[&str]) -> TableSchema {
        TableSchema {
            table: "Users".into(),
            columns: cols,
            primary_key: pk.iter().map(|s| s.to_string()).collect(),
        }
    }

    #[test]
    fn missing_table_yields_create() {
        let desired = schema(
            vec![
                col("Id", DataType::Int64, false),
                col("Name", DataType::String, true),
            ],
            &["Id"],
        );
        let plan = MigrationPlan::build(&desired, None, Dialect::Spanner, false);
        assert_eq!(plan.statements.len(), 1);
        let ddl = &plan.statements[0];
        assert!(ddl.contains("CREATE TABLE `Users`"));
        assert!(ddl.contains("`Id` INT64 NOT NULL"));
        assert!(ddl.contains("`Name` STRING(MAX)"));
        assert!(ddl.contains("PRIMARY KEY (`Id`)"));
        assert!(plan.warnings.is_empty());
    }

    #[test]
    fn added_column_yields_alter() {
        let current = schema(vec![col("Id", DataType::Int64, false)], &["Id"]);
        let desired = schema(
            vec![
                col("Id", DataType::Int64, false),
                col("Email", DataType::String, true),
            ],
            &["Id"],
        );
        let plan = MigrationPlan::build(&desired, Some(&current), Dialect::Spanner, false);
        assert_eq!(
            plan.statements,
            vec!["ALTER TABLE `Users` ADD COLUMN `Email` STRING(MAX)".to_string()]
        );
        assert!(plan.warnings.is_empty());
    }

    fn current_and_desired() -> (TableSchema, TableSchema) {
        let current = schema(
            vec![
                col("Id", DataType::Int64, false),
                col("Score", DataType::Int64, true),
                col("Legacy", DataType::String, true),
            ],
            &["Id"],
        );
        let desired = schema(
            vec![
                col("Id", DataType::Int64, false),
                col("Score", DataType::Float64, true),
            ],
            &["Id"],
        );
        (current, desired)
    }

    #[test]
    fn type_change_and_drop_are_warnings_only_without_destructive() {
        let (current, desired) = current_and_desired();
        let plan = MigrationPlan::build(&desired, Some(&current), Dialect::Spanner, false);
        assert!(plan.statements.is_empty());
        assert_eq!(plan.warnings.len(), 2); // type change + dropped column
    }

    #[test]
    fn destructive_emits_alter_and_drop() {
        let (current, desired) = current_and_desired();
        let plan = MigrationPlan::build(&desired, Some(&current), Dialect::Spanner, true);
        assert_eq!(
            plan.statements,
            vec![
                "ALTER TABLE `Users` ALTER COLUMN `Score` FLOAT64".to_string(),
                "ALTER TABLE `Users` DROP COLUMN `Legacy`".to_string(),
            ]
        );
        assert!(plan.warnings.is_empty());
        // Both statements (the type change and the drop) count as destructive.
        assert_eq!(plan.destructive, 2);
    }

    #[test]
    fn destructive_postgres_splits_type_and_nullability() {
        let current = schema(
            vec![
                col("Id", DataType::Int64, false),
                col("N", DataType::Int64, true),
            ],
            &["Id"],
        );
        // N changes type (INT64->FLOAT64) and becomes NOT NULL.
        let desired = schema(
            vec![
                col("Id", DataType::Int64, false),
                col("N", DataType::Float64, false),
            ],
            &["Id"],
        );
        let plan = MigrationPlan::build(&desired, Some(&current), Dialect::Postgres, true);
        assert_eq!(
            plan.statements,
            vec![
                "ALTER TABLE \"Users\" ALTER COLUMN \"N\" TYPE DOUBLE PRECISION".to_string(),
                "ALTER TABLE \"Users\" ALTER COLUMN \"N\" SET NOT NULL".to_string(),
            ]
        );
    }

    #[test]
    fn destructive_mysql_modifies_column() {
        let current = schema(
            vec![
                col("Id", DataType::Int64, false),
                col("N", DataType::Int64, true),
            ],
            &["Id"],
        );
        let desired = schema(
            vec![
                col("Id", DataType::Int64, false),
                col("N", DataType::String, true),
            ],
            &["Id"],
        );
        let plan = MigrationPlan::build(&desired, Some(&current), Dialect::MySql, true);
        assert_eq!(
            plan.statements,
            vec!["ALTER TABLE `Users` MODIFY COLUMN `N` LONGTEXT".to_string()]
        );
    }

    #[test]
    fn primary_key_change_always_warns() {
        let current = schema(vec![col("Id", DataType::Int64, false)], &["Id"]);
        let desired = schema(
            vec![
                col("Id", DataType::Int64, false),
                col("K", DataType::Int64, false),
            ],
            &["Id", "K"],
        );
        let plan = MigrationPlan::build(&desired, Some(&current), Dialect::Spanner, true);
        assert!(plan
            .warnings
            .iter()
            .any(|w| w.contains("primary key differs")));
    }

    #[test]
    fn identical_schema_is_empty_plan() {
        let s = schema(vec![col("Id", DataType::Int64, false)], &["Id"]);
        let plan = MigrationPlan::build(&s, Some(&s), Dialect::Spanner, false);
        assert!(plan.is_empty());
    }
}
