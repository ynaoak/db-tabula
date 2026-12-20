//! `db-tabula migration` — Versioned migrations: an ordered directory of SQL
//! files plus a ledger table recording which of them this database has run.

use std::path::PathBuf;

use clap::Subcommand;

use db_tabula::conn::{self, BuiltConnection};
use db_tabula::error::Error;
use db_tabula::ui::Ui;
use db_tabula::{introspect, schemadiff, Result};

use super::util::*;

/// Versioned-migration actions (`migration new|status|apply|verify`).
#[derive(Subcommand)]
pub(crate) enum MigrationAction {
    /// Write a new migration file.
    ///
    /// With `--connection`, the file is filled with the DDL that brings that
    /// database up to the design file — the same diff `drift` prints, captured
    /// for review instead. With `--empty`, you get a blank file to write
    /// yourself.
    New {
        /// Free-text name; becomes the filename's slug half.
        name: String,
        /// Saved connection to diff against. Omit with `--empty`.
        #[arg(short = 'C', long)]
        connection: Option<String>,
        /// Design file the database should reach. Defaults to the
        /// connection's configured `schema_file`.
        #[arg(long)]
        design: Option<PathBuf>,
        /// Dialect the design file is written in.
        #[arg(long, default_value = "postgres")]
        from: String,
        /// Write a blank migration instead of diffing.
        #[arg(long)]
        empty: bool,
        /// Migration directory.
        #[arg(long, default_value = db_tabula::migration::DEFAULT_DIR)]
        dir: PathBuf,
        /// Ledger table name — excluded from the diff, since it is this
        /// tool's bookkeeping rather than part of the design.
        #[arg(long, default_value = db_tabula::migration::DEFAULT_TABLE)]
        ledger_table: String,
    },
    /// Show which migrations are applied, pending, or inconsistent.
    Status {
        /// The saved connection to inspect.
        #[arg(short = 'C', long)]
        connection: String,
        /// Migration directory.
        #[arg(long, default_value = db_tabula::migration::DEFAULT_DIR)]
        dir: PathBuf,
        /// Ledger table name (qualify it for BigQuery, e.g. `ds.table`).
        #[arg(long, default_value = db_tabula::migration::DEFAULT_TABLE)]
        ledger_table: String,
    },
    /// Apply every pending migration, in order.
    Apply {
        /// The saved connection to migrate.
        #[arg(short = 'C', long)]
        connection: String,
        /// Migration directory.
        #[arg(long, default_value = db_tabula::migration::DEFAULT_DIR)]
        dir: PathBuf,
        /// Ledger table name.
        #[arg(long, default_value = db_tabula::migration::DEFAULT_TABLE)]
        ledger_table: String,
        /// Print what would run without applying it.
        #[arg(long)]
        dry_run: bool,
        /// Apply even though the directory and ledger disagree.
        #[arg(long)]
        force: bool,
        /// Apply without an interactive confirmation prompt. Required when
        /// running non-interactively (e.g. CI).
        #[arg(long)]
        yes: bool,
    },
    /// Verify the ledger against the directory and exit non-zero on any
    /// disagreement — a CI gate. Applies nothing.
    Verify {
        /// The saved connection to verify.
        #[arg(short = 'C', long)]
        connection: String,
        /// Migration directory.
        #[arg(long, default_value = db_tabula::migration::DEFAULT_DIR)]
        dir: PathBuf,
        /// Ledger table name.
        #[arg(long, default_value = db_tabula::migration::DEFAULT_TABLE)]
        ledger_table: String,
        /// Also fail when migrations are merely pending, not just when the
        /// history is inconsistent.
        #[arg(long)]
        require_applied: bool,
    },
}

/// Open a saved connection for a migration subcommand.
pub(crate) async fn migration_client(name: &str) -> Result<BuiltConnection> {
    let conn = conn::get(name)?;
    let auth = gcp_auth(conn.needs_gcp()).await?;
    conn.build(auth.as_ref()).await
}

/// Print a [`Status`](db_tabula::migration::Status) as the `status` command's
/// report. Returns the number of problems found.
pub(crate) fn report_status(ui: &Ui, status: &db_tabula::migration::Status) -> usize {
    for f in &status.applied {
        ui.item(true, &f.label(), "applied");
    }
    for f in &status.pending {
        ui.item(false, &f.label(), "pending");
    }
    for f in &status.modified {
        ui.warn(format!("{} was edited after it was applied", f.label()));
    }
    for a in &status.missing {
        ui.warn(format!(
            "{} is recorded as applied but is not in the directory",
            a.version
        ));
    }
    for f in &status.out_of_order {
        ui.warn(format!(
            "{} is older than migrations already applied",
            f.label()
        ));
    }
    status.modified.len() + status.missing.len() + status.out_of_order.len()
}

pub(crate) async fn run_migration(action: MigrationAction, ui: &Ui) -> Result<()> {
    use db_tabula::migration;

    match action {
        MigrationAction::New {
            name,
            connection,
            design,
            from,
            empty,
            dir,
            ledger_table,
        } => {
            let version = migration::files::next_version(&dir)?;
            let slug = migration::files::slug(&name);

            let sql = if empty {
                format!("-- {name}\n-- Write the migration here.\n")
            } else {
                let connection = connection.ok_or_else(|| {
                    Error::config(
                        "pass --connection to generate the migration from a live database, \
                         or --empty to write it yourself",
                    )
                })?;
                let conn = conn::get(&connection)?;
                let design = design.or_else(|| conn.schema_file.clone()).ok_or_else(|| {
                    Error::config(format!(
                        "connection `{connection}` has no schema_file — pass --design, or set \
                         one with `conn add --schema-file`"
                    ))
                })?;
                let input = std::fs::read_to_string(&design)
                    .map_err(|e| Error::config(format!("cannot read {}: {e}", design.display())))?;
                let designed = core_wasm::parsers::dispatch(&input, &from)
                    .map_err(|e| Error::config(format!("parse design ({from}): {e}")))?;

                let built = migration_client(&connection).await?;
                let mut live = introspect::schema(&built.client).await?;
                // The ledger is this tool's bookkeeping, never part of a
                // design — leaving it in makes the next migration start by
                // dropping the record of every migration already applied.
                migration::hide_ledger(&mut live, &ledger_table);
                // ...and on the design side too. A design file that happens to
                // declare the ledger would otherwise produce a permanent
                // phantom diff in one direction or the other.
                let mut designed = designed;
                migration::hide_ledger(&mut designed, &ledger_table);

                // live → designed: the DDL that moves the database to the
                // design, which is what a migration is.
                let diff = core_wasm::diff::diff(&live, &designed);
                if diff.is_empty() {
                    ui.note(format!(
                        "`{connection}` already matches {}",
                        design.display()
                    ));
                    return Ok(());
                }
                let dialect = introspect::parser_dialect(conn.dialect()).unwrap_or("postgres");
                let body = schemadiff::emit(&diff, dialect)?;
                for op in &diff.ops {
                    let line = schemadiff::describe(op);
                    if op.is_destructive() {
                        ui.warn(format!("destructive: {line}"));
                    } else {
                        eprintln!("  {line}");
                    }
                }
                format!(
                    "-- {name}\n-- Generated from {} against `{connection}`.\n\n{body}\n",
                    design.display()
                )
            };

            let path = migration::files::write(&dir, &version, &slug, &sql)?;
            ui.success(format!("wrote {}", path.display()));
            Ok(())
        }

        MigrationAction::Status {
            connection,
            dir,
            ledger_table,
        } => {
            let built = migration_client(&connection).await?;
            let status = migration::status(&built.client, &dir, &ledger_table).await?;
            let problems = report_status(ui, &status);
            ui.note(format!(
                "{} applied, {} pending, {problems} problem(s)",
                status.applied.len(),
                status.pending.len()
            ));
            Ok(())
        }

        MigrationAction::Apply {
            connection,
            dir,
            ledger_table,
            dry_run,
            force,
            yes,
        } => {
            let built = migration_client(&connection).await?;
            let status = migration::status(&built.client, &dir, &ledger_table).await?;

            if !status.is_consistent() {
                report_status(ui, &status);
                if !force {
                    return Err(Error::config(migration::inconsistency_message(&status)));
                }
                ui.warn("--force: applying on top of an inconsistent history");
            }
            if status.pending.is_empty() {
                ui.note(format!("`{connection}` is up to date"));
                return Ok(());
            }
            for f in &status.pending {
                ui.item(false, &f.label(), "pending");
            }
            if dry_run {
                ui.note(format!("{} migration(s) would run", status.pending.len()));
                return Ok(());
            }
            confirm(
                yes,
                &format!(
                    "Apply {} migration(s) to `{connection}`? [y/N] ",
                    status.pending.len()
                ),
            )?;

            // Report every migration that ran *before* propagating a failure:
            // a run that applied three and failed on the fourth has changed
            // the database three times, and the operator needs to know which.
            let (ran, outcome) = migration::apply(&built.client, &dir, &ledger_table, force).await;
            for r in &ran {
                ui.success(format!(
                    "{} ({} statement(s), {} ms)",
                    r.label, r.statements, r.execution_ms
                ));
            }
            if outcome.is_ok() {
                ui.note(format!("applied {} migration(s)", ran.len()));
            } else if !ran.is_empty() {
                ui.warn(format!(
                    "{} migration(s) applied before the failure below",
                    ran.len()
                ));
            }
            outcome
        }

        MigrationAction::Verify {
            connection,
            dir,
            ledger_table,
            require_applied,
        } => {
            let built = migration_client(&connection).await?;
            let status = migration::status(&built.client, &dir, &ledger_table).await?;
            let problems = report_status(ui, &status);

            if problems > 0 {
                return Err(Error::config(migration::inconsistency_message(&status)));
            }
            if require_applied && !status.pending.is_empty() {
                return Err(Error::config(format!(
                    "{} migration(s) pending on `{connection}` (--require-applied)",
                    status.pending.len()
                )));
            }
            ui.success(format!(
                "`{connection}` matches {} — {} applied, {} pending",
                dir.display(),
                status.applied.len(),
                status.pending.len()
            ));
            Ok(())
        }
    }
}
