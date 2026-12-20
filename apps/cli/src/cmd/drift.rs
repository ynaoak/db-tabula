//! `db-tabula drift` — Report whether a live database still matches its schema
//! design, and exit non-zero when it does not.

use std::path::PathBuf;

use db_tabula::conn;
use db_tabula::error::Error;
use db_tabula::ui::Ui;
use db_tabula::{introspect, schemadiff, Result};

use super::util::*;

/// Arguments of `db-tabula drift`.
#[derive(clap::Args)]
pub(crate) struct DriftArgs {
    /// The saved connection to check.
    #[arg(short = 'C', long)]
    pub(crate) connection: String,
    /// Design file to compare against, overriding the connection's
    /// configured `schema_file`.
    #[arg(long)]
    pub(crate) design: Option<PathBuf>,
    /// Dialect the design file is written in.
    #[arg(long, default_value = "postgres")]
    pub(crate) from: String,
    /// Exit non-zero only when closing the drift would be destructive,
    /// rather than on any drift at all.
    #[arg(long)]
    pub(crate) destructive_only: bool,
    /// Ledger table name to ignore, for a database managed by
    /// `migration apply`.
    #[arg(long, default_value = db_tabula::migration::DEFAULT_TABLE)]
    pub(crate) ledger_table: String,
}

pub(crate) async fn run(args: DriftArgs, ui: &Ui) -> Result<()> {
    let DriftArgs {
        connection,
        design,
        from,
        destructive_only,
        ledger_table,
    } = args;
    let conn = conn::get(&connection)?;
    let design = design.or_else(|| conn.schema_file.clone()).ok_or_else(|| {
        Error::config(format!(
            "connection `{connection}` has no schema_file — pass --design, or set \
                 one with `conn add --schema-file`"
        ))
    })?;
    let input = std::fs::read_to_string(&design)
        .map_err(|e| Error::config(format!("cannot read {}: {e}", design.display())))?;
    let mut designed = core_wasm::parsers::dispatch(&input, &from)
        .map_err(|e| Error::config(format!("parse design ({from}): {e}")))?;
    db_tabula::migration::hide_ledger(&mut designed, &ledger_table);

    let auth = gcp_auth(conn.needs_gcp()).await?;
    let built = conn.build(auth.as_ref()).await?;
    let mut live = introspect::schema(&built.client).await?;
    // A database managed by `migration apply` carries the ledger
    // table, which no design file declares. Without this, adopting
    // migrations makes `drift` permanently report a table to drop.
    db_tabula::migration::hide_ledger(&mut live, &ledger_table);

    // designed → live is the direction that answers "what has the
    // database grown that the design does not have"; the migration
    // printed is the one that brings the *database* back to the
    // design, so the diff runs live → designed.
    let diff = core_wasm::diff::diff(&live, &designed);
    if diff.is_empty() {
        ui.note(format!("`{connection}` matches {}", design.display()));
        return Ok(());
    }

    let emit_dialect = introspect::parser_dialect(conn.dialect()).unwrap_or("postgres");
    println!("{}", schemadiff::emit(&diff, emit_dialect)?);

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
        "{} drifted from {} — {} change(s), {destructive} destructive",
        connection,
        design.display(),
        diff.ops.len()
    ));
    if destructive_only && destructive == 0 {
        return Ok(());
    }
    Err(Error::config("schema drift detected"))
}
