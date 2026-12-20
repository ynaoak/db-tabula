//! `db-tabula check` — Preflight: verify source/sink connectivity and that the
//! sink table is ready for a sync. Exits non-zero if any check fails.

use std::path::PathBuf;

use db_tabula::check;
use db_tabula::config::Config;
use db_tabula::error::Error;
use db_tabula::ui::Ui;
use db_tabula::Result;

use super::util::*;

/// Arguments of `db-tabula check`.
#[derive(clap::Args)]
pub(crate) struct CheckArgs {
    #[arg(short, long, default_value = "db-tabula.toml")]
    pub(crate) config: PathBuf,
}

pub(crate) async fn run(args: CheckArgs, ui: &Ui) -> Result<()> {
    let CheckArgs { config } = args;
    let cfg = Config::from_path(&config)?;
    let auth = gcp_auth(cfg.source.needs_gcp() || cfg.sink.needs_gcp()).await?;
    let table = cfg.sink.table().to_string();

    let source = cfg.source.build(auth.as_ref()).await?;
    let sink = cfg.sink.build(auth.as_ref()).await?;

    let report = check::run_checks(&source, &sink, &table).await;
    for item in &report.items {
        ui.item(item.ok, &item.name, &item.detail);
    }
    if report.all_ok() {
        ui.success("all checks passed");
        Ok(())
    } else {
        Err(Error::config("one or more checks failed"))
    }
}
