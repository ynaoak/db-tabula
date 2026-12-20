//! Turn references into real foreign-key constraints.
//!
//! The analysis in [`super::relate`] ends in candidates, and accepting one
//! records it as an *unenforced* reference (`-- @ref`, a Tabula `ref` line).
//! This is the step after that: the schema as it is, against the same schema
//! with those references enforced, run through the diff engine — so the DDL
//! is exactly what [`crate::diff`] writes for an added constraint, dialect
//! quirks included. The CLI (`relations --emit-migration`), the desktop app
//! and the web app all build their migration here.

use serde::{Deserialize, Serialize};

use crate::ir::{ForeignKey, Index, Schema, Table};

/// A single-column reference to declare.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Reference {
    pub from_table: String,
    pub from_column: String,
    pub to_table: String,
    pub to_column: String,
}

/// The constraint name a declared reference gets, unless it already had one.
pub fn fk_name(table: &str, column: &str) -> String {
    format!("fk_{table}_{column}")
}

/// Every unenforced single-column reference in `schema`, in table order.
/// (A composite one cannot be written back as `-- @ref` either, so it is not
/// something this flow ever produced.)
pub fn soft_references(schema: &Schema) -> Vec<Reference> {
    schema
        .tables
        .iter()
        .flat_map(|t| {
            t.foreign_keys
                .iter()
                .filter(|fk| !fk.enforced && fk.columns.len() == 1 && fk.ref_columns.len() == 1)
                .map(|fk| Reference {
                    from_table: t.name.clone(),
                    from_column: fk.columns[0].clone(),
                    to_table: fk.ref_table.clone(),
                    to_column: fk.ref_columns[0].clone(),
                })
        })
        .collect()
}

/// `schema` with each of `refs` declared as an enforced foreign key. An
/// unenforced reference already in the schema is switched on in place (its
/// name kept); otherwise a new constraint is added. With `index`, a column
/// that does not lead any index or the primary key gets one — PostgreSQL and
/// SQL Server do not index a foreign key themselves, and an unindexed
/// reference makes every delete of a parent row scan the child table.
pub fn declare(schema: &Schema, refs: &[Reference], index: bool) -> Schema {
    let mut out = schema.clone();
    for r in refs {
        let Some(table) = out.tables.iter_mut().find(|t| t.name == r.from_table) else {
            continue;
        };
        enforce(table, r);
        if index && !leads_an_index(table, &r.from_column) {
            table.indexes.push(Index {
                name: Some(format!("ix_{}_{}", r.from_table, r.from_column)),
                columns: vec![r.from_column.clone()],
                unique: false,
                partial_predicate: None,
            });
        }
    }
    out
}

fn enforce(table: &mut Table, r: &Reference) {
    let existing = table.foreign_keys.iter_mut().find(|fk| {
        fk.columns == [r.from_column.as_str()]
            && fk.ref_table == r.to_table
            && fk.ref_columns == [r.to_column.as_str()]
    });
    match existing {
        Some(fk) => {
            if !fk.enforced {
                fk.enforced = true;
                fk.name
                    .get_or_insert_with(|| fk_name(&r.from_table, &r.from_column));
            }
        }
        None => table.foreign_keys.push(ForeignKey {
            name: Some(fk_name(&r.from_table, &r.from_column)),
            columns: vec![r.from_column.clone()],
            ref_table: r.to_table.clone(),
            ref_schema: None,
            ref_columns: vec![r.to_column.clone()],
            on_delete: None,
            on_update: None,
            enforced: true,
        }),
    }
}

fn leads_an_index(table: &Table, column: &str) -> bool {
    let leads = |cols: &[String]| cols.first().is_some_and(|c| c.eq_ignore_ascii_case(column));
    table.indexes.iter().any(|i| leads(&i.columns))
        || table
            .primary_key
            .as_ref()
            .is_some_and(|pk| leads(&pk.columns))
}

/// The DDL that declares `refs` on `dialect` (`postgres`, `mysql`, `mssql`).
///
/// `Ok(None)` for SQLite: it has no `ALTER TABLE … ADD CONSTRAINT`, so a
/// foreign key can only be added by rebuilding the table — not something to
/// write blind. An unknown dialect is an error.
pub fn ddl(schema: &Schema, refs: &[Reference], dialect: &str) -> Result<Option<String>, String> {
    let index = match dialect {
        "sqlite" => return Ok(None),
        // MySQL indexes a foreign-key column itself.
        "mysql" => false,
        "postgres" | "mssql" => true,
        other => return Err(format!("cannot declare constraints for dialect `{other}`")),
    };
    let declared = declare(schema, refs, index);
    let diff = crate::diff::diff(schema, &declared);
    crate::diff::emit::emit(&diff, dialect).map(Some)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parsers::sql_pg;

    fn schema() -> Schema {
        sql_pg::parse(
            "CREATE TABLE customers (id INT PRIMARY KEY);
             CREATE TABLE orders (id INT PRIMARY KEY, customer_id INT);
             CREATE TABLE payments (id INT PRIMARY KEY, order_id INT);
             CREATE INDEX ix_pay ON payments (order_id);
             -- @ref orders.customer_id -> customers.id",
        )
        .expect("fixture parses")
    }

    fn r(from: (&str, &str), to: (&str, &str)) -> Reference {
        Reference {
            from_table: from.0.into(),
            from_column: from.1.into(),
            to_table: to.0.into(),
            to_column: to.1.into(),
        }
    }

    #[test]
    fn finds_the_soft_references() {
        assert_eq!(
            soft_references(&schema()),
            vec![r(("orders", "customer_id"), ("customers", "id"))]
        );
    }

    #[test]
    fn a_soft_reference_is_switched_on_in_place() {
        let s = schema();
        let out = declare(&s, &soft_references(&s), false);
        let orders = out.tables.iter().find(|t| t.name == "orders").unwrap();
        assert_eq!(orders.foreign_keys.len(), 1, "not duplicated");
        assert!(orders.foreign_keys[0].enforced);
        assert_eq!(
            orders.foreign_keys[0].name.as_deref(),
            Some("fk_orders_customer_id")
        );
    }

    #[test]
    fn postgres_adds_the_constraint_and_an_index_only_where_missing() {
        let s = schema();
        let refs = [
            r(("orders", "customer_id"), ("customers", "id")),
            r(("payments", "order_id"), ("orders", "id")),
        ];
        let sql = ddl(&s, &refs, "postgres").unwrap().unwrap();
        assert!(
            sql.contains("ADD CONSTRAINT fk_orders_customer_id FOREIGN KEY"),
            "{sql}"
        );
        assert!(
            sql.contains("ADD CONSTRAINT fk_payments_order_id FOREIGN KEY"),
            "{sql}"
        );
        assert!(sql.contains("ix_orders_customer_id"), "{sql}");
        assert!(
            !sql.contains("ix_payments_order_id"),
            "already indexed: {sql}"
        );
    }

    #[test]
    fn mysql_never_adds_an_index_and_sqlite_gets_no_ddl() {
        let s = schema();
        let refs = soft_references(&s);
        let my = ddl(&s, &refs, "mysql").unwrap().unwrap();
        assert!(my.contains("FOREIGN KEY"), "{my}");
        assert!(!my.contains("CREATE INDEX"), "{my}");
        assert_eq!(ddl(&s, &refs, "sqlite").unwrap(), None);
        assert!(ddl(&s, &refs, "oracle").is_err());
    }

    #[test]
    fn nothing_to_declare_is_an_empty_migration() {
        let s = sql_pg::parse("CREATE TABLE a (id INT PRIMARY KEY);").unwrap();
        let sql = ddl(&s, &[], "postgres").unwrap().unwrap();
        assert!(!sql.contains("ALTER TABLE"), "{sql}");
    }
}
