//! Versioned migrations: an ordered directory of SQL files, and a ledger in
//! the database recording which of them it has run.
//!
//! This is the counterpart to [`crate::migrate`], which is *declarative* —
//! it reads a desired design and computes the DDL to reach it, every time.
//! That is the right model for one table owned by one config file. It is the
//! wrong model for a schema several people change: the plan is recomputed
//! from whatever the database happens to look like, so nobody can review the
//! statement that will actually run, and two developers' changes never meet
//! until they collide in production.
//!
//! Versioned migrations invert that. The DDL is written once, committed, and
//! reviewed as code; the database only records what it has run. Reviewing a
//! diff of migration files is reviewing exactly what will execute.
//!
//! ```text
//!   migrations/                          database
//!   ├── 20260815120000_init.sql   ──┐
//!   ├── 20260815130000_authors.sql  ├──▶  db_tabula_migrations
//!   └── 20260816090000_index.sql  ──┘     (version, checksum, applied_at, ms)
//! ```
//!
//! ## What this guarantees, and what it does not
//!
//! Each file's statements and its ledger row go to the database in **one
//! batch**, so on a backend with transactional DDL (PostgreSQL, SQL Server,
//! SQLite) a migration either applies and is recorded, or neither happens.
//!
//! MySQL, BigQuery and Spanner commit DDL as they go and cannot offer that.
//! There, a migration that fails halfway leaves the earlier statements applied
//! and **no ledger row**, so a re-run would replay them. [`apply`] reports the
//! file and statement that failed precisely because on those backends the fix
//! has to be human: finish the migration by hand, or make it re-runnable.
//! This is the same trade every migration tool makes; naming it is the part
//! that is often skipped.

pub mod files;
pub mod ledger;

use std::collections::{HashMap, HashSet};
use std::path::Path;

use crate::client::DbClient;
use crate::error::{Error, Result};
use crate::sqlsplit;

pub use files::MigrationFile;
pub use ledger::{Applied, DEFAULT_TABLE};

/// Where the migration directory lives by default, relative to the CWD.
pub const DEFAULT_DIR: &str = "migrations";

/// How the directory and the database compare.
#[derive(Debug, Default)]
pub struct Status {
    /// On disk and recorded as applied.
    pub applied: Vec<MigrationFile>,
    /// On disk, not yet applied — what [`apply`] would run.
    pub pending: Vec<MigrationFile>,
    /// Applied, still on disk, but the file no longer hashes to what was run.
    pub modified: Vec<MigrationFile>,
    /// Recorded as applied with no file on disk to check against.
    pub missing: Vec<Applied>,
    /// Pending, but sorting *before* something already applied.
    pub out_of_order: Vec<MigrationFile>,
}

impl Status {
    /// Nothing to run and nothing wrong.
    pub fn is_clean(&self) -> bool {
        self.pending.is_empty() && self.is_consistent()
    }

    /// Nothing wrong — there may still be pending migrations to run.
    pub fn is_consistent(&self) -> bool {
        self.modified.is_empty() && self.missing.is_empty() && self.out_of_order.is_empty()
    }
}

/// Compare the migration directory against the database's ledger.
pub async fn status<C: DbClient>(client: &C, dir: &Path, table: &str) -> Result<Status> {
    let files = files::scan(dir)?;
    // Deliberately no `ledger::ensure` here: `status` and `verify` are
    // read-only commands — `verify` is documented as a CI gate that applies
    // nothing — and creating a table is a write. A database with no ledger
    // reads as "nothing applied", which is the truth.
    let applied = ledger::applied(client, table).await?;
    Ok(compare(files, applied))
}

/// The pure half of [`status`]: directory plus ledger in, [`Status`] out.
///
/// Split from the I/O so the rules below — which are the whole value of the
/// command — are testable without a database.
pub fn compare(files: Vec<MigrationFile>, applied: Vec<Applied>) -> Status {
    let recorded: HashMap<&str, &Applied> =
        applied.iter().map(|a| (a.version.as_str(), a)).collect();
    let on_disk: HashSet<&str> = files.iter().map(|f| f.version.as_str()).collect();

    // The high-water mark of what this database has run. A migration authored
    // before it, but only merged after, would silently jump the queue.
    let high_water = applied.iter().map(|a| a.version.as_str()).max();

    let mut status = Status {
        missing: applied
            .iter()
            .filter(|a| !on_disk.contains(a.version.as_str()))
            .cloned()
            .collect(),
        ..Status::default()
    };

    for file in files {
        match recorded.get(file.version.as_str()) {
            Some(record) => {
                // An applied file whose contents changed means the database
                // and the repository disagree about what ran. Nothing can fix
                // that automatically — hence report, never repair.
                if record.checksum != file.checksum {
                    status.modified.push(file);
                } else {
                    status.applied.push(file);
                }
            }
            None => {
                if high_water.is_some_and(|hw| file.version.as_str() < hw) {
                    status.out_of_order.push(file.clone());
                }
                status.pending.push(file);
            }
        }
    }
    status
}

/// Drop the ledger table from an introspected schema.
///
/// The ledger is this tool's bookkeeping, not part of anybody's design, but a
/// live database that has run a migration contains it — so a design file is
/// always "missing" it. Diffing without this filter generates
/// `DROP TABLE db_tabula_migrations` as the first statement of the next
/// migration, which deletes the record of everything already applied.
///
/// `table` may be qualified (`dataset.table`); only the final segment is
/// compared, because that is all an introspected table name carries.
pub fn hide_ledger(schema: &mut core_wasm::ir::Schema, table: &str) {
    let bare = table.rsplit('.').next().unwrap_or(table);
    schema.tables.retain(|t| !t.name.eq_ignore_ascii_case(bare));
}

/// One migration that [`apply`] ran.
#[derive(Debug)]
pub struct Ran {
    pub label: String,
    pub statements: usize,
    pub execution_ms: i64,
}

/// Run every pending migration, in order, recording each in the ledger.
///
/// Refuses to start when the directory and ledger disagree ([`Status`] is not
/// consistent) unless `force` is set: applying on top of a history that has
/// already diverged is how a "worked in staging" migration corrupts
/// production.
/// Returns everything that ran *and* the outcome, rather than a `Result` that
/// discards the former. A run that applies three migrations and fails on the
/// fourth has changed the database three times; an error alone would leave the
/// operator guessing which.
pub async fn apply<C: DbClient>(
    client: &C,
    dir: &Path,
    table: &str,
    force: bool,
) -> (Vec<Ran>, Result<()>) {
    let mut ran = Vec::new();
    let status = match status(client, dir, table).await {
        Ok(s) => s,
        Err(e) => return (ran, Err(e)),
    };
    if !status.is_consistent() && !force {
        return (ran, Err(Error::config(inconsistency_message(&status))));
    }

    let dialect = client.dialect();
    if let Err(e) = ledger::ensure(client, table).await {
        return (ran, Err(e));
    }

    for file in &status.pending {
        let statements = match statements_of(file, dialect) {
            Ok(s) => s,
            Err(e) => return (ran, Err(e)),
        };
        let started = std::time::Instant::now();

        // The ledger row rides in the same batch as the migration, so where
        // the backend has transactional DDL the two commit together.
        // The duration is not known until the batch has run, so the row goes
        // in with 0 and is corrected below. Holding the row out of the batch
        // to get the number right would trade atomicity for a statistic.
        let mut batch = statements.clone();
        match ledger::record_sql(dialect, table, &file.version, &file.checksum, 0) {
            Ok(sql) => batch.push(sql),
            Err(e) => return (ran, Err(e)),
        }

        if let Err(e) = client.execute_atomic(&batch).await {
            return (
                ran,
                Err(Error::config(format!(
                    "migration {} failed: {e}\n  \
                     the ledger was not updated; on MySQL, whose DDL commits as it goes, \
                     earlier statements in this file may already be applied",
                    file.label()
                ))),
            );
        }

        let execution_ms = started.elapsed().as_millis() as i64;
        // Non-fatal: the migration is applied and recorded either way, and
        // failing the run over a statistic would be worse than losing it.
        if let Err(e) = client
            .execute(&[format!(
                "UPDATE {table} SET execution_ms = {execution_ms} WHERE version = {}",
                crate::sqlvalue::literal(
                    dialect,
                    &crate::model::Value::String(file.version.clone())
                )
            )])
            .await
        {
            tracing::debug!("could not record duration for {}: {e}", file.label());
        }

        ran.push(Ran {
            label: file.label(),
            statements: statements.len(),
            execution_ms,
        });
    }
    (ran, Ok(()))
}

/// The statements in one migration file, in order. A routine definition
/// (`CREATE TRIGGER … BEGIN … END`, a SQL Server procedure up to its `GO`) is
/// one statement, body included — see [`sqlsplit`].
///
/// Transaction control is rejected rather than passed through: this runner
/// wraps each file itself, and a `COMMIT` in the middle of that would end the
/// wrapper early and leave the rest — including the ledger row — outside it.
/// The failure that causes is silent and only visible much later, so it is
/// worth refusing up front.
fn statements_of(file: &MigrationFile, dialect: crate::model::Dialect) -> Result<Vec<String>> {
    let statements = sqlsplit::split_statements(&file.sql, dialect);
    if statements.is_empty() {
        return Err(Error::config(format!(
            "migration {} contains no statements",
            file.label()
        )));
    }
    if let Some(bad) = statements
        .iter()
        .find(|s| sqlsplit::is_transaction_control(s))
    {
        return Err(Error::config(format!(
            "migration {} contains transaction control (`{}`) — the runner wraps each \
             migration itself, so remove it",
            file.label(),
            bad.trim()
        )));
    }
    Ok(statements)
}

/// A human explanation of every way the directory and ledger disagree.
pub fn inconsistency_message(status: &Status) -> String {
    let mut lines = Vec::new();
    for f in &status.modified {
        lines.push(format!("  {} was edited after it was applied", f.label()));
    }
    for a in &status.missing {
        lines.push(format!(
            "  {} is recorded as applied but is not in the directory",
            a.version
        ));
    }
    for f in &status.out_of_order {
        lines.push(format!(
            "  {} is older than migrations already applied",
            f.label()
        ));
    }
    format!(
        "migration history is inconsistent:\n{}\n\
         resolve it, or pass --force to apply anyway",
        lines.join("\n")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(version: &str, name: &str, sql: &str) -> MigrationFile {
        MigrationFile {
            version: version.into(),
            name: name.into(),
            path: format!("migrations/{version}_{name}.sql").into(),
            checksum: files::checksum(sql),
            sql: sql.into(),
        }
    }

    fn applied_row(f: &MigrationFile) -> Applied {
        Applied {
            version: f.version.clone(),
            checksum: f.checksum.clone(),
            applied_at: "2026-01-01T00:00:00Z".into(),
        }
    }

    #[test]
    fn a_fresh_database_has_everything_pending() {
        let a = file("20250101000000", "a", "SELECT 1;");
        let b = file("20250102000000", "b", "SELECT 2;");
        let s = compare(vec![a, b], vec![]);
        assert_eq!(s.pending.len(), 2);
        assert!(s.applied.is_empty());
        assert!(s.is_consistent());
        assert!(!s.is_clean(), "pending work is not clean");
    }

    #[test]
    fn a_fully_applied_directory_is_clean() {
        let a = file("20250101000000", "a", "SELECT 1;");
        let s = compare(vec![a.clone()], vec![applied_row(&a)]);
        assert!(s.pending.is_empty());
        assert_eq!(s.applied.len(), 1);
        assert!(s.is_clean());
    }

    /// The check the ledger's checksum column exists for.
    #[test]
    fn editing_an_applied_migration_is_detected() {
        let original = file("20250101000000", "a", "SELECT 1;");
        let edited = file("20250101000000", "a", "SELECT 1; DROP TABLE users;");
        let s = compare(vec![edited], vec![applied_row(&original)]);
        assert_eq!(s.modified.len(), 1);
        assert!(!s.is_consistent());
    }

    #[test]
    fn deleting_an_applied_migration_is_detected() {
        let gone = file("20250101000000", "a", "SELECT 1;");
        let s = compare(vec![], vec![applied_row(&gone)]);
        assert_eq!(s.missing.len(), 1);
        assert!(!s.is_consistent());
    }

    /// The merge-order hazard: a migration authored before the last applied
    /// one, merged after it, would otherwise apply silently out of sequence.
    #[test]
    fn a_migration_older_than_the_high_water_mark_is_flagged() {
        let old = file("20250101000000", "old", "SELECT 1;");
        let newer = file("20250601000000", "newer", "SELECT 2;");
        let s = compare(vec![old.clone(), newer.clone()], vec![applied_row(&newer)]);
        assert_eq!(s.out_of_order.len(), 1);
        assert_eq!(s.out_of_order[0].version, old.version);
        // ...and it is still pending, so --force will run it.
        assert_eq!(s.pending.len(), 1);
        assert!(!s.is_consistent());
    }

    /// A new migration after everything applied is the normal case, and must
    /// not be mistaken for the hazard above.
    #[test]
    fn a_newer_pending_migration_is_not_out_of_order() {
        let a = file("20250101000000", "a", "SELECT 1;");
        let b = file("20250601000000", "b", "SELECT 2;");
        let s = compare(vec![a.clone(), b], vec![applied_row(&a)]);
        assert!(s.out_of_order.is_empty());
        assert_eq!(s.pending.len(), 1);
        assert!(s.is_consistent());
    }

    /// Without this the next generated migration starts by dropping the
    /// record of every migration already applied.
    #[test]
    fn the_ledger_is_hidden_from_a_diffed_schema() {
        let mut schema = core_wasm::parsers::dispatch(
            "CREATE TABLE users (id INT); CREATE TABLE db_tabula_migrations (version TEXT);",
            "postgres",
        )
        .unwrap();
        assert_eq!(schema.tables.len(), 2);
        hide_ledger(&mut schema, DEFAULT_TABLE);
        assert_eq!(schema.tables.len(), 1);
        assert_eq!(schema.tables[0].name, "users");
    }

    /// A qualified ledger name still matches the bare introspected table.
    #[test]
    fn hiding_the_ledger_ignores_a_dataset_qualifier() {
        let mut schema = core_wasm::parsers::dispatch(
            "CREATE TABLE db_tabula_migrations (version TEXT);",
            "postgres",
        )
        .unwrap();
        hide_ledger(&mut schema, "analytics.db_tabula_migrations");
        assert!(schema.tables.is_empty());
    }

    #[test]
    fn splits_a_file_into_its_statements() {
        let f = file(
            "20250101000000",
            "a",
            "CREATE TABLE t (id INT);\nALTER TABLE t ADD COLUMN b INT;",
        );
        let stmts = statements_of(&f, crate::model::Dialect::Postgres).unwrap();
        assert_eq!(stmts.len(), 2);
    }

    #[test]
    fn rejects_an_empty_migration() {
        let f = file("20250101000000", "a", "-- nothing here\n");
        let err = statements_of(&f, crate::model::Dialect::Postgres)
            .unwrap_err()
            .to_string();
        assert!(err.contains("no statements"), "{err}");
    }

    /// A COMMIT inside a file would close the runner's own transaction early.
    #[test]
    fn rejects_transaction_control_inside_a_migration() {
        let f = file(
            "20250101000000",
            "a",
            "BEGIN;\nCREATE TABLE t (id INT);\nCOMMIT;",
        );
        let err = statements_of(&f, crate::model::Dialect::Postgres)
            .unwrap_err()
            .to_string();
        assert!(err.contains("transaction control"), "{err}");
    }

    /// A trigger body's `BEGIN … END` is neither transaction control nor a
    /// place to split: the whole definition is applied as one statement.
    #[test]
    fn a_trigger_body_is_applied_whole() {
        let f = file(
            "20250101000000",
            "trg",
            "CREATE TABLE audit (n INT);\n\
             CREATE TRIGGER t AFTER INSERT ON users BEGIN UPDATE audit SET n = n + 1; END;",
        );
        let stmts = statements_of(&f, crate::model::Dialect::Sqlite).unwrap();
        assert_eq!(stmts.len(), 2, "{stmts:?}");
        assert!(stmts[1].starts_with("CREATE TRIGGER") && stmts[1].ends_with("END"));
    }

    #[test]
    fn the_inconsistency_message_names_every_problem() {
        let edited = file("20250101000000", "edited", "SELECT 9;");
        let old = file("20240101000000", "old", "SELECT 1;");
        let s = Status {
            modified: vec![edited],
            missing: vec![Applied {
                version: "20230101000000".into(),
                checksum: "x".into(),
                applied_at: "".into(),
            }],
            out_of_order: vec![old],
            ..Status::default()
        };
        let msg = inconsistency_message(&s);
        assert!(msg.contains("was edited after it was applied"), "{msg}");
        assert!(msg.contains("is recorded as applied but is not"), "{msg}");
        assert!(
            msg.contains("is older than migrations already applied"),
            "{msg}"
        );
        assert!(msg.contains("--force"), "{msg}");
    }
}
