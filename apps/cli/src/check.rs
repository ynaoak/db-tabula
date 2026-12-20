//! Preflight checks: verify connectivity and that the target table is ready
//! for a sync.
//!
//! This is the one place that exercises [`DbClient::connect`]. It is used by the
//! `check` CLI command to fail fast (and with a clear report) before a real
//! `sync`/`migrate` run.

use crate::client::DbClient;

/// The outcome of one named check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckItem {
    pub name: String,
    pub ok: bool,
    pub detail: String,
}

impl CheckItem {
    fn ok(name: impl Into<String>, detail: impl Into<String>) -> Self {
        CheckItem {
            name: name.into(),
            ok: true,
            detail: detail.into(),
        }
    }
    fn fail(name: impl Into<String>, detail: impl Into<String>) -> Self {
        CheckItem {
            name: name.into(),
            ok: false,
            detail: detail.into(),
        }
    }
}

/// A collection of check results.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CheckReport {
    pub items: Vec<CheckItem>,
}

impl CheckReport {
    /// `true` when every check passed.
    pub fn all_ok(&self) -> bool {
        self.items.iter().all(|i| i.ok)
    }
}

/// Run connectivity checks on `source` and `sink`, plus a readiness check that
/// the sink's `table` introspects to a valid, UPSERT-able design.
pub async fn run_checks<S: DbClient, T: DbClient>(
    source: &S,
    sink: &T,
    table: &str,
) -> CheckReport {
    let mut items = Vec::new();

    match source.connect().await {
        Ok(()) => items.push(CheckItem::ok("source connect", source.name())),
        Err(e) => items.push(CheckItem::fail("source connect", e.to_string())),
    }

    match sink.connect().await {
        Ok(()) => items.push(CheckItem::ok("sink connect", sink.name())),
        Err(e) => items.push(CheckItem::fail("sink connect", e.to_string())),
    }

    // read_schema already validates the design is UPSERT-able (columns + PK).
    match sink.read_schema(table).await {
        Ok(s) => items.push(CheckItem::ok(
            "sink schema",
            format!(
                "table `{}`: {} column(s), primary key {:?}",
                s.table,
                s.columns.len(),
                s.primary_key
            ),
        )),
        Err(e) => items.push(CheckItem::fail("sink schema", e.to_string())),
    }

    CheckReport { items }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::TableInfo;
    use crate::error::{Error, Result};
    use crate::model::{Column, DataType, Dialect, Row, TableSchema, Value};

    /// Configurable stub: `connect`/`read_schema` succeed or fail per flags.
    struct Stub {
        connect_ok: bool,
        schema_ok: bool,
    }
    impl DbClient for Stub {
        fn name(&self) -> String {
            "stub".into()
        }
        fn dialect(&self) -> Dialect {
            Dialect::Postgres
        }
        async fn table_details(&self, _table: &str) -> Result<crate::model::TableDetails> {
            Ok(crate::model::TableDetails::default())
        }
        async fn connect(&self) -> Result<()> {
            if self.connect_ok {
                Ok(())
            } else {
                Err(Error::config("no route to host"))
            }
        }
        async fn read_schema(&self, table: &str) -> Result<TableSchema> {
            if self.schema_ok {
                Ok(TableSchema {
                    table: table.into(),
                    columns: vec![Column {
                        name: "id".into(),
                        data_type: DataType::Int64,
                        nullable: false,
                    }],
                    primary_key: vec!["id".into()],
                })
            } else {
                Err(Error::schema("table `t` has no columns"))
            }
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

    #[tokio::test]
    async fn all_ok_when_everything_passes() {
        let src = Stub {
            connect_ok: true,
            schema_ok: true,
        };
        let dst = Stub {
            connect_ok: true,
            schema_ok: true,
        };
        let report = run_checks(&src, &dst, "t").await;
        assert_eq!(report.items.len(), 3);
        assert!(report.all_ok());
    }

    #[tokio::test]
    async fn reports_each_failure_without_short_circuit() {
        let src = Stub {
            connect_ok: false,
            schema_ok: true,
        };
        // sink connects but its table isn't ready.
        let dst = Stub {
            connect_ok: true,
            schema_ok: false,
        };
        let report = run_checks(&src, &dst, "t").await;
        assert_eq!(report.items.len(), 3);
        assert!(!report.all_ok());
        assert!(!report.items[0].ok); // source connect
        assert!(report.items[1].ok); // sink connect
        assert!(!report.items[2].ok); // sink schema
    }
}
