//! `db-tabula schemadiff` — Diff two schemas (old → new) and print the
//! migration SQL to stdout.

use std::path::PathBuf;

use db_tabula::error::Error;
use db_tabula::ui::Ui;
use db_tabula::{schemadiff, Result};

use super::util::*;

/// Arguments of `db-tabula schemadiff`.
#[derive(clap::Args)]
pub(crate) struct SchemadiffArgs {
    /// The current ("old") schema file. Omit when using `--old-conn`.
    pub(crate) old: Option<PathBuf>,
    /// The desired ("new") schema file. Omit when using `--new-conn`.
    pub(crate) new: Option<PathBuf>,
    /// Read the "old" side from this saved connection's live schema.
    #[arg(long)]
    pub(crate) old_conn: Option<String>,
    /// Read the "new" side from this saved connection's live schema.
    #[arg(long)]
    pub(crate) new_conn: Option<String>,
    /// Input dialect both files are parsed as (postgres, mysql, sqlite,
    /// mssql, dbml, tabula).
    #[arg(long, default_value = "postgres")]
    pub(crate) from: String,
    /// Dialect the migration SQL is emitted in (postgres, mysql, sqlite,
    /// mssql).
    #[arg(long, default_value = "postgres")]
    pub(crate) emit: String,
    /// Exit non-zero when the migration contains destructive operations
    /// (DROP TABLE/COLUMN, narrowing ALTER, …) — a CI gate.
    #[arg(long)]
    pub(crate) fail_on_destructive: bool,
}

pub(crate) async fn run(args: SchemadiffArgs, ui: &Ui) -> Result<()> {
    let SchemadiffArgs {
        old,
        new,
        old_conn,
        new_conn,
        from,
        emit,
        fail_on_destructive,
    } = args;
    let old_schema = schema_side(old.as_deref(), old_conn.as_deref(), &from, "old").await?;
    let new_schema = schema_side(new.as_deref(), new_conn.as_deref(), &from, "new").await?;
    let diff = core_wasm::diff::diff(&old_schema, &new_schema);

    if diff.is_empty() {
        // Note on stderr, empty stdout — `> migrate.sql` stays empty.
        ui.note("schemas are identical — nothing to migrate");
        return Ok(());
    }

    // Migration SQL is data → stdout; the op summary and destructive
    // warnings are diagnostics → stderr.
    println!("{}", schemadiff::emit(&diff, &emit)?);

    let destructive = diff.ops.iter().filter(|op| op.is_destructive()).count();
    for op in &diff.ops {
        let line = schemadiff::describe(op);
        if op.is_destructive() {
            ui.warn(format!("destructive: {line}"));
        } else {
            eprintln!("  {line}");
        }
    }
    ui.note(format!(
        "{} operation(s), {destructive} destructive",
        diff.ops.len()
    ));
    if fail_on_destructive && destructive > 0 {
        return Err(Error::config(format!(
            "{destructive} destructive operation(s) in the migration \
             (--fail-on-destructive)"
        )));
    }
    Ok(())
}
