//! Migration: bring a target table's design up to a desired [`TableSchema`].
//!
//! Built on the [`crate::client::DbClient`] trait — it introspects the current
//! design, plans the DDL via [`MigrationPlan`], and (optionally) applies it.

use crate::client::DbClient;
use crate::error::{Error, Result};
use crate::model::{Dialect, MigrationPlan, TableSchema};

/// Read `table`'s current design, returning `None` when it does not exist so
/// callers can treat that as "needs creating".
pub async fn current_schema<T: DbClient>(client: &T, table: &str) -> Result<Option<TableSchema>> {
    match client.read_schema(table).await {
        Ok(schema) => Ok(Some(schema)),
        Err(Error::TableNotFound(_)) => Ok(None),
        Err(e) => Err(e),
    }
}

/// Plan the migration that brings `client`'s table up to `desired`.
///
/// If the table does not exist yet the plan is a single `CREATE TABLE`.
pub async fn plan<T: DbClient>(
    client: &T,
    desired: &TableSchema,
    allow_destructive: bool,
) -> Result<MigrationPlan> {
    let current = current_schema(client, &desired.table).await?;
    Ok(MigrationPlan::build(
        desired,
        current.as_ref(),
        client.dialect(),
        allow_destructive,
    ))
}

/// Apply a plan's statements to `client`, one by one, each committed as it
/// goes. A no-op if there is nothing to run.
pub async fn apply<T: DbClient>(client: &T, plan: &MigrationPlan) -> Result<()> {
    if plan.statements.is_empty() {
        return Ok(());
    }
    client.execute(&plan.statements).await
}

/// Apply a plan's statements as one transaction — all or none (on Cloudflare
/// D1, one `batch` request). Refused where that cannot hold: on backends with
/// no multi-statement transaction, and on MySQL, which commits every DDL
/// statement by itself.
pub async fn apply_atomic<T: DbClient>(client: &T, plan: &MigrationPlan) -> Result<()> {
    if plan.statements.is_empty() {
        return Ok(());
    }
    if client.dialect() == Dialect::MySql {
        return Err(Error::config(
            "MySQL commits each DDL statement on its own, so a migration cannot apply \
             as one transaction there — run it without --atomic",
        ));
    }
    if !client.supports_atomic() {
        return Err(Error::config(format!(
            "{} cannot run statements as one transaction — run it without --atomic",
            client.name()
        )));
    }
    client.execute_atomic(&plan.statements).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::TableInfo;
    use crate::model::{Column, DataType, Dialect, Row, Value};

    /// Stub whose `read_schema` reports the table as missing.
    struct Absent;
    impl DbClient for Absent {
        fn name(&self) -> String {
            "absent".into()
        }
        fn dialect(&self) -> Dialect {
            Dialect::Postgres
        }
        async fn table_details(&self, _table: &str) -> Result<crate::model::TableDetails> {
            Ok(crate::model::TableDetails::default())
        }
        async fn connect(&self) -> Result<()> {
            Ok(())
        }
        async fn read_schema(&self, table: &str) -> Result<TableSchema> {
            Err(Error::table_not_found(table))
        }
        async fn list_tables(&self) -> Result<Vec<TableInfo>> {
            Ok(vec![])
        }
        async fn explain(&self, _sql: &str) -> Result<String> {
            Err(Error::unsupported(self.name(), "explain"))
        }
        async fn query(&self, _sql: &str) -> Result<Vec<Row>> {
            Ok(vec![])
        }
        async fn execute(&self, _s: &[String]) -> Result<()> {
            Ok(())
        }
        async fn upsert(&self, _: &TableSchema, _: &[Vec<Value>], _: usize) -> Result<u64> {
            Ok(0)
        }
        async fn delete(&self, _: &TableSchema, _: &[Vec<Value>], _: usize) -> Result<u64> {
            Ok(0)
        }
    }

    fn desired() -> TableSchema {
        TableSchema {
            table: "users".into(),
            columns: vec![Column {
                name: "id".into(),
                data_type: DataType::Int64,
                nullable: false,
            }],
            primary_key: vec!["id".into()],
        }
    }

    #[tokio::test]
    async fn missing_table_maps_to_none() {
        assert!(current_schema(&Absent, "users").await.unwrap().is_none());
    }

    #[tokio::test]
    async fn plan_for_missing_table_is_create() {
        // Regression: a not-yet-existing table must plan a CREATE, not error.
        let plan = plan(&Absent, &desired(), false).await.unwrap();
        assert_eq!(plan.statements.len(), 1);
        assert!(plan.statements[0].starts_with("CREATE TABLE"));
    }

    /// A sink that records how the plan reached it.
    struct Recorder {
        dialect: Dialect,
        atomic: bool,
        calls: std::sync::Mutex<Vec<&'static str>>,
    }
    impl Recorder {
        fn new(dialect: Dialect, atomic: bool) -> Self {
            Recorder {
                dialect,
                atomic,
                calls: std::sync::Mutex::new(vec![]),
            }
        }
        fn calls(&self) -> Vec<&'static str> {
            self.calls.lock().expect("lock").clone()
        }
    }
    impl DbClient for Recorder {
        fn name(&self) -> String {
            "recorder".into()
        }
        fn dialect(&self) -> Dialect {
            self.dialect
        }
        fn supports_atomic(&self) -> bool {
            self.atomic
        }
        async fn table_details(&self, _table: &str) -> Result<crate::model::TableDetails> {
            Ok(crate::model::TableDetails::default())
        }
        async fn connect(&self) -> Result<()> {
            Ok(())
        }
        async fn read_schema(&self, table: &str) -> Result<TableSchema> {
            Err(Error::table_not_found(table))
        }
        async fn list_tables(&self) -> Result<Vec<TableInfo>> {
            Ok(vec![])
        }
        async fn explain(&self, _sql: &str) -> Result<String> {
            Err(Error::unsupported(self.name(), "explain"))
        }
        async fn query(&self, _sql: &str) -> Result<Vec<Row>> {
            Ok(vec![])
        }
        async fn execute(&self, _s: &[String]) -> Result<()> {
            self.calls.lock().expect("lock").push("execute");
            Ok(())
        }
        async fn execute_atomic(&self, _s: &[String]) -> Result<()> {
            self.calls.lock().expect("lock").push("execute_atomic");
            Ok(())
        }
        async fn upsert(&self, _: &TableSchema, _: &[Vec<Value>], _: usize) -> Result<u64> {
            Ok(0)
        }
        async fn delete(&self, _: &TableSchema, _: &[Vec<Value>], _: usize) -> Result<u64> {
            Ok(0)
        }
    }

    #[tokio::test]
    async fn atomic_apply_uses_one_transaction_only_where_it_can_hold() {
        let plan = plan(&Absent, &desired(), false).await.unwrap();

        let sqlite = Recorder::new(Dialect::Sqlite, true);
        apply_atomic(&sqlite, &plan).await.expect("atomic");
        assert_eq!(sqlite.calls(), ["execute_atomic"]);

        let one_by_one = Recorder::new(Dialect::Sqlite, true);
        apply(&one_by_one, &plan).await.expect("apply");
        assert_eq!(one_by_one.calls(), ["execute"]);

        // MySQL commits DDL statement by statement; a backend with no
        // transaction cannot hold it either. Both refuse, running nothing.
        for client in [
            Recorder::new(Dialect::MySql, true),
            Recorder::new(Dialect::Spanner, false),
        ] {
            let err = apply_atomic(&client, &plan).await.expect_err("refused");
            assert!(err.to_string().contains("one transaction"), "{err}");
            assert!(client.calls().is_empty());
        }
    }
}
