//! `db-tabula tables` — List the tables visible to a backend, one per line
//! (`schema.name` when the backend has a schema/dataset namespace).

use std::path::PathBuf;

use db_tabula::client::DbClient;
use db_tabula::config::Config;
use db_tabula::conn::{self, BuiltConnection};
use db_tabula::ui::Ui;
use db_tabula::Result;

use super::args::*;
use super::util::*;

/// Arguments of `db-tabula tables`.
#[derive(clap::Args)]
pub(crate) struct TablesArgs {
    #[arg(short, long, default_value = "db-tabula.toml")]
    pub(crate) config: PathBuf,
    /// List tables on a saved connection instead of the config's
    /// source/sink.
    #[arg(short = 'C', long, conflicts_with_all = ["config", "on"])]
    pub(crate) connection: Option<String>,
    /// Which backend to list tables on.
    #[arg(long, value_enum, default_value = "sink")]
    pub(crate) on: OnArg,
    /// Also count each table's rows (`SELECT COUNT(*)` per table — exact
    /// but as expensive as the tables are big).
    #[arg(long)]
    pub(crate) counts: bool,
}

pub(crate) async fn run(args: TablesArgs, ui: &Ui) -> Result<()> {
    let TablesArgs {
        config,
        connection,
        on,
        counts,
    } = args;
    // A saved connection, or the config's source/sink per `--on`.
    // The client is kept (not just the listing) so `--counts` can
    // query through it.
    let built = match connection {
        Some(name) => {
            let conn = conn::get(&name)?;
            let auth = gcp_auth(conn.needs_gcp()).await?;
            conn.build(auth.as_ref()).await?
        }
        None => {
            let cfg = Config::from_path(&config)?;
            match on {
                OnArg::Source => {
                    let auth = gcp_auth(cfg.source.needs_gcp()).await?;
                    BuiltConnection::direct(cfg.source.build(auth.as_ref()).await?)
                }
                OnArg::Sink => {
                    let auth = gcp_auth(cfg.sink.needs_gcp()).await?;
                    BuiltConnection::direct(cfg.sink.build(auth.as_ref()).await?)
                }
            }
        }
    };
    let tables = built.client.list_tables().await?;
    let qualified = |t: &db_tabula::client::TableInfo| match &t.schema {
        Some(schema) => format!("{schema}.{}", t.name),
        None => t.name.clone(),
    };
    if counts {
        let rows = count_tables(&built.client, &tables).await;
        let out = db_tabula::table::render(
            &["table".to_string(), "rows".to_string()],
            &rows,
            &db_tabula::table::TableOptions {
                color: ui.color_enabled(),
                max_col_width: 80,
            },
        );
        print!("{out}");
    } else {
        // Table names are data → stdout, plain.
        for t in &tables {
            println!("{}", qualified(t));
        }
    }
    ui.note(format!("{} table(s)", tables.len()));
    Ok(())
}
