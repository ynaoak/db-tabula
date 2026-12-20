//! `db-tabula diff` — Report schema drift between the declared `[schema]`
//! design and the live sink table. Exits non-zero if they differ.

use std::path::PathBuf;

use db_tabula::config::Config;
use db_tabula::error::Error;
use db_tabula::ui::Ui;
use db_tabula::{migrate, Result};

use super::util::*;

/// Arguments of `db-tabula diff`.
#[derive(clap::Args)]
pub(crate) struct DiffArgs {
    #[arg(short, long, default_value = "db-tabula.toml")]
    pub(crate) config: PathBuf,
}

pub(crate) async fn run(args: DiffArgs, ui: &Ui) -> Result<()> {
    let DiffArgs { config } = args;
    let cfg = Config::from_path(&config)?;
    let desired = cfg
        .desired_schema()?
        .ok_or_else(|| Error::config("diff requires a `[schema]` section in the config"))?;
    let auth = gcp_auth(cfg.sink.needs_gcp()).await?;
    let sink = cfg.sink.build(auth.as_ref()).await?;

    match migrate::current_schema(&sink, &desired.table).await? {
        None => {
            ui.warn(format!(
                "table `{}` does not exist in the target",
                desired.table
            ));
            Err(Error::config("schema drift: target table is missing"))
        }
        Some(current) => {
            let diff = desired.diff(&current);
            if diff.is_empty() {
                ui.success(format!(
                    "no drift: `{}` matches the declared design",
                    desired.table
                ));
                Ok(())
            } else {
                ui.warn(format!(
                    "schema drift for `{}` (+ add, - only in DB, ~ change, ! key):",
                    desired.table
                ));
                print!("{}", diff.summary());
                Err(Error::config("schema drift detected"))
            }
        }
    }
}
