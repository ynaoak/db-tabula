//! `db-tabula csv` — Generate INSERT/UPSERT SQL from a CSV file, typed by the
//! table design.

use std::path::PathBuf;

use core_wasm::sqlfmt;
use db_tabula::client::DbClient;
use db_tabula::config::Config;
use db_tabula::csvgen::{self, Options};
use db_tabula::error::Error;
use db_tabula::ui::Ui;
use db_tabula::Result;

use super::args::*;
use super::util::*;

/// Arguments of `db-tabula csv`.
#[derive(clap::Args)]
pub(crate) struct CsvArgs {
    #[arg(short, long, default_value = "db-tabula.toml")]
    pub(crate) config: PathBuf,
    /// CSV file to read (must have a header row).
    #[arg(short, long)]
    pub(crate) file: PathBuf,
    /// Emit plain inserts or insert-or-update statements.
    #[arg(long, value_enum, default_value = "upsert")]
    pub(crate) mode: ModeArg,
    /// Override the SQL dialect (defaults to the sink's dialect).
    #[arg(long, value_enum)]
    pub(crate) dialect: Option<DialectArg>,
    /// Override the target table name (defaults to the schema/sink table).
    #[arg(short, long)]
    pub(crate) table: Option<String>,
    /// Write SQL here instead of stdout.
    #[arg(short, long)]
    pub(crate) output: Option<PathBuf>,
    /// Pretty-print the generated SQL.
    #[arg(long)]
    pub(crate) pretty: bool,
}

pub(crate) async fn run(args: CsvArgs, ui: &Ui) -> Result<()> {
    let CsvArgs {
        config,
        file,
        mode,
        dialect,
        table,
        output,
        pretty,
    } = args;
    let cfg = Config::from_path(&config)?;
    let dialect = dialect
        .map(Into::into)
        .unwrap_or_else(|| cfg.sink.dialect());

    // Prefer the declared design (offline); else introspect the sink.
    let mut schema = match cfg.desired_schema()? {
        Some(s) => s,
        None => {
            let auth = gcp_auth(cfg.sink.needs_gcp()).await?;
            let sink = cfg.sink.build(auth.as_ref()).await?;
            let t = table
                .clone()
                .unwrap_or_else(|| cfg.sink.table().to_string());
            sink.read_schema(&t).await?
        }
    };
    if let Some(t) = &table {
        schema.table = t.clone();
    }

    let opts = Options {
        dialect,
        mode: mode.into(),
        rows_per_statement: cfg.sync.batch_size,
    };
    let reader = std::fs::File::open(&file)
        .map_err(|e| Error::config(format!("cannot open {}: {e}", file.display())))?;
    let mut sql = csvgen::csv_to_sql(reader, &schema, &opts)?;
    if pretty && !sql.is_empty() {
        sql = sqlfmt::pretty(&sql, 2, false);
    }

    match output {
        Some(path) => {
            write_file(&path, sql.as_bytes(), !sql.is_empty())?;
            ui.success(format!("wrote SQL to {}", path.display()));
        }
        None => println!("{sql}"),
    }
    Ok(())
}
