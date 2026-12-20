//! The ledger table: which migrations this database has already run.
//!
//! One row per applied migration, keyed on the version. It lives in the target
//! database rather than beside the files because it is a fact about *that*
//! database — two environments running the same directory are at different
//! points in it, and only the database itself knows which.
//!
//! Four columns, all portable across the six backends:
//!
//! | column | why |
//! |---|---|
//! | `version` | the identity, and the primary key |
//! | `checksum` | detects a file edited after it was applied |
//! | `applied_at` | when, for humans reading the table directly |
//! | `execution_ms` | how long, to spot the migration that will time out in prod |
//!
//! `applied_at` is an ISO-8601 string written by the CLI, not the database's
//! own `CURRENT_TIMESTAMP`. Every backend spells that function differently and
//! stores the result in a differently-shaped type, and the column is
//! informational — apply order comes from `version`, which sorts
//! deterministically. Portability is worth more here than a server-side clock.

use crate::client::DbClient;
use crate::error::{Error, Result};
use crate::model::{Dialect, Value};
use crate::sqlvalue;

/// Default ledger table name.
pub const DEFAULT_TABLE: &str = "db_tabula_migrations";

/// Reject the backends whose `execute` cannot run a migration.
///
/// This is a capability check, not a policy: `SpannerClient::execute` is
/// `databases.updateDdl`, which takes DDL and rejects the ledger `INSERT`;
/// `BigQueryClient::execute` is not implemented at all. Both would fail
/// somewhere in the middle of `apply` — after DDL had already been committed —
/// so they are refused up front with a message that says which and why.
///
/// Supporting them means giving the ledger write its own path per backend
/// (Spanner mutations, a BigQuery query job). That is worth doing, but not
/// worth *claiming* before it exists and can be tested.
pub fn supported(dialect: Dialect) -> Result<()> {
    match dialect {
        Dialect::Postgres | Dialect::MySql | Dialect::Sqlite | Dialect::SqlServer => Ok(()),
        Dialect::Spanner => Err(Error::config(
            "versioned migrations do not support Spanner yet: its DDL endpoint \
             (databases.updateDdl) cannot also write the ledger row. Use `migrate` \
             for Spanner.",
        )),
        Dialect::BigQuery => Err(Error::config(
            "versioned migrations do not support BigQuery yet: the client has no \
             statement-execution path. Use `migrate` for BigQuery.",
        )),
    }
}

/// A migration this database has already run.
#[derive(Debug, Clone)]
pub struct Applied {
    pub version: String,
    pub checksum: String,
    pub applied_at: String,
}

/// Reject anything that is not a plain (optionally qualified) identifier.
///
/// The table name is interpolated into DDL rather than bound as a parameter —
/// no backend lets you parameterise an identifier — so this is what stands
/// between a `--ledger-table` value and arbitrary SQL. Dots are allowed
/// because BigQuery and SQL Server need `dataset.table` / `schema.table`, and
/// that is also why the name is *not* quoted: quoting it would turn a
/// qualified name into one identifier containing a dot.
fn validate(table: &str) -> Result<()> {
    let ok = !table.is_empty()
        && table
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.');
    if ok {
        Ok(())
    } else {
        Err(Error::config(format!(
            "invalid ledger table name `{table}` — letters, digits, `_` and `.` only"
        )))
    }
}

/// DDL that creates the ledger if it is not already there.
pub fn create_ddl(dialect: Dialect, table: &str) -> Result<String> {
    validate(table)?;
    supported(dialect)?;
    Ok(match dialect {
        Dialect::Postgres => format!(
            "CREATE TABLE IF NOT EXISTS {table} (\n  \
             version TEXT NOT NULL PRIMARY KEY,\n  \
             checksum TEXT NOT NULL,\n  \
             applied_at TEXT NOT NULL,\n  \
             execution_ms BIGINT NOT NULL\n)"
        ),
        // TEXT cannot be a MySQL primary key without a prefix length, so the
        // key column is a bounded VARCHAR. 255 is far beyond a timestamp.
        Dialect::MySql => format!(
            "CREATE TABLE IF NOT EXISTS {table} (\n  \
             version VARCHAR(255) NOT NULL PRIMARY KEY,\n  \
             checksum VARCHAR(64) NOT NULL,\n  \
             applied_at VARCHAR(64) NOT NULL,\n  \
             execution_ms BIGINT NOT NULL\n)"
        ),
        Dialect::Sqlite => format!(
            "CREATE TABLE IF NOT EXISTS {table} (\n  \
             version TEXT NOT NULL PRIMARY KEY,\n  \
             checksum TEXT NOT NULL,\n  \
             applied_at TEXT NOT NULL,\n  \
             execution_ms INTEGER NOT NULL\n)"
        ),
        // T-SQL has no CREATE TABLE IF NOT EXISTS; OBJECT_ID is the
        // conventional guard and keeps this a single statement.
        Dialect::SqlServer => format!(
            "IF OBJECT_ID(N'{table}', N'U') IS NULL \
             CREATE TABLE {table} (\n  \
             version NVARCHAR(255) NOT NULL PRIMARY KEY,\n  \
             checksum NVARCHAR(64) NOT NULL,\n  \
             applied_at NVARCHAR(64) NOT NULL,\n  \
             execution_ms BIGINT NOT NULL\n)"
        ),
        // Unreachable: `supported` above rejects these.
        Dialect::Spanner | Dialect::BigQuery => unreachable!("rejected by supported()"),
    })
}

/// Create the ledger if this database does not have one yet.
pub async fn ensure<C: DbClient>(client: &C, table: &str) -> Result<()> {
    supported(client.dialect())?;
    client
        .execute(&[create_ddl(client.dialect(), table)?])
        .await
}

/// Every migration this database has run, oldest first.
///
/// A database with no ledger yet reads as empty rather than failing: that is
/// the honest answer ("nothing has been applied"), and it is what lets
/// `status` and `verify` run against a fresh database — and against read-only
/// credentials — without creating anything.
///
/// The cost is that a permissions or connectivity failure on this query also
/// reads as empty. It is logged, and the commands that matter say what they
/// found ("0 applied"), so the wrong answer is visible rather than silent.
pub async fn applied<C: DbClient>(client: &C, table: &str) -> Result<Vec<Applied>> {
    validate(table)?;
    supported(client.dialect())?;
    let sql = format!("SELECT version, checksum, applied_at FROM {table} ORDER BY version");
    let rows = match client.query(&sql).await {
        Ok(rows) => rows,
        Err(e) => {
            tracing::debug!("no readable ledger at {table}: {e}");
            return Ok(Vec::new());
        }
    };

    let text = |row: &crate::model::Row, col: &str| -> String {
        match row.get(col) {
            Some(Value::String(s)) => s.clone(),
            // A backend may hand back a timestamp column as its own type even
            // though we wrote a string into it; render whatever arrived rather
            // than dropping the row.
            Some(Value::Timestamp(s)) | Some(Value::Date(s)) | Some(Value::Numeric(s)) => s.clone(),
            Some(Value::Int64(n)) => n.to_string(),
            _ => String::new(),
        }
    };

    Ok(rows
        .iter()
        .map(|row| Applied {
            version: text(row, "version"),
            checksum: text(row, "checksum"),
            applied_at: text(row, "applied_at"),
        })
        .collect())
}

/// The `INSERT` that records one migration as applied.
///
/// Returned as SQL rather than executed, so the caller can append it to the
/// same batch as the migration's own statements — on a backend with
/// transactional DDL that makes "ran the migration" and "recorded the
/// migration" one atomic step.
pub fn record_sql(
    dialect: Dialect,
    table: &str,
    version: &str,
    checksum: &str,
    execution_ms: i64,
) -> Result<String> {
    validate(table)?;
    supported(dialect)?;
    let lit = |s: &str| sqlvalue::literal(dialect, &Value::String(s.to_string()));
    let now = chrono::Utc::now().to_rfc3339();
    Ok(format!(
        "INSERT INTO {table} (version, checksum, applied_at, execution_ms) VALUES ({}, {}, {}, {execution_ms})",
        lit(version),
        lit(checksum),
        lit(&now),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_dialect_creates_the_ledger_idempotently() {
        for dialect in [
            Dialect::Postgres,
            Dialect::MySql,
            Dialect::Sqlite,
            Dialect::SqlServer,
        ] {
            let ddl = create_ddl(dialect, DEFAULT_TABLE).unwrap();
            assert!(ddl.contains(DEFAULT_TABLE), "{dialect:?}: {ddl}");
            // Re-running `apply` must not fail on an existing ledger, so every
            // dialect needs some form of guard.
            let guarded = ddl.contains("IF NOT EXISTS") || ddl.contains("OBJECT_ID");
            assert!(guarded, "{dialect:?} has no create-if-absent guard: {ddl}");
            assert!(ddl.contains("version"), "{dialect:?}");
            assert!(ddl.contains("checksum"), "{dialect:?}");
        }
    }

    /// MySQL rejects `TEXT` as a primary key without a prefix length.
    #[test]
    fn mysql_keys_on_a_bounded_varchar() {
        let ddl = create_ddl(Dialect::MySql, DEFAULT_TABLE).unwrap();
        assert!(
            ddl.contains("version VARCHAR(255) NOT NULL PRIMARY KEY"),
            "{ddl}"
        );
    }

    /// Refusing up front beats failing after DDL has already committed.
    #[test]
    fn backends_that_cannot_run_a_migration_are_refused() {
        for dialect in [Dialect::Spanner, Dialect::BigQuery] {
            let err = supported(dialect).unwrap_err().to_string();
            assert!(err.contains("do not support"), "{dialect:?}: {err}");
            assert!(
                err.contains("`migrate`"),
                "{dialect:?} should name the alternative"
            );
            assert!(create_ddl(dialect, DEFAULT_TABLE).is_err(), "{dialect:?}");
            assert!(
                record_sql(dialect, DEFAULT_TABLE, "v", "c", 0).is_err(),
                "{dialect:?}"
            );
        }
    }

    #[test]
    fn records_a_row_with_the_version_and_checksum() {
        let sql = record_sql(
            Dialect::Postgres,
            DEFAULT_TABLE,
            "20250101000000",
            "abc",
            42,
        )
        .unwrap();
        assert!(sql.starts_with("INSERT INTO db_tabula_migrations"), "{sql}");
        assert!(sql.contains("'20250101000000'"), "{sql}");
        assert!(sql.contains("'abc'"), "{sql}");
        assert!(sql.contains("42"), "{sql}");
    }

    /// The table name reaches the SQL as an identifier, so it is the one place
    /// a caller could otherwise inject.
    #[test]
    fn rejects_a_table_name_that_is_not_an_identifier() {
        for bad in [
            "db_tabula_migrations; DROP TABLE users",
            "ledger'",
            "ledger table",
            "",
            "ledger--",
        ] {
            assert!(create_ddl(Dialect::Postgres, bad).is_err(), "{bad}");
            assert!(
                record_sql(Dialect::Postgres, bad, "v", "c", 0).is_err(),
                "{bad}"
            );
        }
    }

    /// PostgreSQL and SQL Server need a qualified name to reach another schema.
    #[test]
    fn allows_a_qualified_table_name() {
        let ddl = create_ddl(Dialect::Postgres, "ops.db_tabula_migrations").unwrap();
        assert!(ddl.contains("ops.db_tabula_migrations"), "{ddl}");
        // ...and does not quote it, which would make the dot part of the name.
        assert!(!ddl.contains("\"ops.db_tabula_migrations\""), "{ddl}");
    }
}
