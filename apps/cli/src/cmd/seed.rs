//! `db-tabula seed` — Generate referentially-valid seed data from a schema.

use std::path::PathBuf;

use db_tabula::client::DbClient;
use db_tabula::conn;
use db_tabula::error::Error;
use db_tabula::ui::Ui;
use db_tabula::{introspect, Result};

use super::util::*;

/// Arguments of `db-tabula seed`.
#[derive(clap::Args)]
pub(crate) struct SeedArgs {
    /// Schema file to read. Omit to read the schema from `--connection`.
    pub(crate) file: Option<PathBuf>,
    /// Where to write with `--apply`, and — unless a file is given — where
    /// the schema is read from.
    #[arg(short = 'C', long)]
    pub(crate) connection: Option<String>,
    /// Dialect the schema file is written in.
    #[arg(long, default_value = "postgres")]
    pub(crate) from: String,
    /// Dialect to emit INSERTs in. Defaults to the connection's dialect,
    /// or `--from` for a file.
    #[arg(long)]
    pub(crate) emit: Option<String>,
    /// Rows per table.
    #[arg(long, default_value_t = 10)]
    pub(crate) rows: usize,
    /// PRNG seed — the same value reproduces the same data exactly.
    #[arg(long, default_value_t = 0)]
    pub(crate) seed: u64,
    /// Restrict to these tables. Their foreign-key ancestors are added
    /// automatically, since a child cannot be valid without them.
    #[arg(long = "table")]
    pub(crate) tables: Vec<String>,
    /// Percentage of nullable columns left NULL.
    #[arg(long, default_value_t = 10)]
    pub(crate) null_rate: u8,
    /// Execute the INSERTs against `--connection` instead of printing them.
    #[arg(long, requires = "connection")]
    pub(crate) apply: bool,
    /// Apply without an interactive confirmation prompt.
    #[arg(long)]
    pub(crate) yes: bool,
}

pub(crate) async fn run(args: SeedArgs, ui: &Ui) -> Result<()> {
    let SeedArgs {
        file,
        connection,
        from,
        emit,
        rows,
        seed,
        tables,
        null_rate,
        apply,
        yes,
    } = args;
    if null_rate > 100 {
        return Err(Error::config("--null-rate is a percentage (0-100)"));
    }
    // The two arguments play different roles rather than competing:
    // a file is where the *schema* is read from, a connection is where
    // the rows are *written*. Giving both — design file in, dev
    // database out — is a normal thing to want, so it is allowed, and
    // the file wins as the schema source.
    if file.is_none() && connection.is_none() {
        return Err(Error::config("pass a schema file or --connection"));
    }

    let target = match &connection {
        Some(name) => {
            let conn = conn::get(name)?;
            let dialect = introspect::parser_dialect(conn.dialect()).unwrap_or("postgres");
            let auth = gcp_auth(conn.needs_gcp()).await?;
            Some((conn.build(auth.as_ref()).await?, dialect.to_string()))
        }
        None => None,
    };

    let schema = match &file {
        Some(path) => {
            let input = std::fs::read_to_string(path)
                .map_err(|e| Error::config(format!("cannot read {}: {e}", path.display())))?;
            core_wasm::parsers::dispatch(&input, &from)
                .map_err(|e| Error::config(format!("parse schema ({from}): {e}")))?
        }
        None => {
            let (built, _) = target.as_ref().expect("checked above");
            let mut schema = introspect::schema(&built.client).await?;
            // The migration ledger is not part of anyone's data model,
            // and seeding it would corrupt the applied-migration record.
            db_tabula::migration::hide_ledger(&mut schema, db_tabula::migration::DEFAULT_TABLE);
            schema
        }
    };

    // Emit for wherever the rows are going; a file's own dialect only
    // decides how it was parsed.
    let dialect = match &target {
        Some((_, d)) => d.clone(),
        None => from.clone(),
    };

    let options = core_wasm::seed::SeedOptions {
        rows,
        seed,
        tables: if tables.is_empty() {
            None
        } else {
            Some(tables.clone())
        },
        null_rate,
    };
    let plan = core_wasm::seed::generate(&schema, &options);
    for warning in &plan.warnings {
        ui.warn(warning);
    }
    let emit_dialect = emit.unwrap_or(dialect);
    let sql = core_wasm::seed::emit::to_sql(&plan, &emit_dialect);

    if !apply {
        // Data to stdout, diagnostics to stderr, so `> seed.sql` works.
        print!("{sql}");
        ui.note(format!(
            "{} row(s) across {} table(s)",
            plan.tables.iter().map(|t| t.rows.len()).sum::<usize>(),
            plan.tables.len()
        ));
        return Ok(());
    }

    let (built, _) = target.ok_or_else(|| Error::config("--apply needs --connection"))?;
    let statements = db_tabula::sqlsplit::split_statements(&sql, built.client.dialect());
    if statements.is_empty() {
        ui.note("nothing to insert");
        return Ok(());
    }
    confirm(
        yes,
        &format!(
            "Insert {} row(s) into {} table(s) on `{}`? [y/N] ",
            plan.tables.iter().map(|t| t.rows.len()).sum::<usize>(),
            plan.tables.len(),
            connection.as_deref().unwrap_or("?")
        ),
    )?;
    built.client.execute_atomic(&statements).await?;
    ui.success(format!(
        "inserted {} row(s) across {} table(s)",
        plan.tables.iter().map(|t| t.rows.len()).sum::<usize>(),
        plan.tables.len()
    ));
    Ok(())
}
