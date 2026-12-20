//! `db-tabula explain` — Show the database's execution plan for a SQL statement
//! (a single statement only — see the command's error if you pass more than
//! one).

use std::path::PathBuf;

use db_tabula::client::DbClient;
use db_tabula::config::Config;
use db_tabula::conn;
use db_tabula::Result;

use super::args::*;
use super::util::*;

/// Arguments of `db-tabula explain`.
#[derive(clap::Args)]
pub(crate) struct ExplainArgs {
    /// The SQL to explain.
    pub(crate) sql: String,
    #[arg(short, long, default_value = "db-tabula.toml")]
    pub(crate) config: PathBuf,
    /// Explain against a saved connection instead of the config's
    /// source/sink.
    #[arg(short = 'C', long, conflicts_with_all = ["config", "on"])]
    pub(crate) connection: Option<String>,
    /// Which backend to explain against.
    #[arg(long, value_enum, default_value = "source")]
    pub(crate) on: OnArg,
}

pub(crate) async fn run(args: ExplainArgs) -> Result<()> {
    let ExplainArgs {
        sql,
        config,
        connection,
        on,
    } = args;
    // A saved connection, or the config's source/sink per `--on`.
    let plan = match connection {
        Some(name) => {
            let conn = conn::get(&name)?;
            let auth = gcp_auth(conn.needs_gcp()).await?;
            conn.build(auth.as_ref())
                .await?
                .client
                .explain(&sql)
                .await?
        }
        None => {
            let cfg = Config::from_path(&config)?;
            match on {
                OnArg::Source => {
                    let auth = gcp_auth(cfg.source.needs_gcp()).await?;
                    cfg.source.build(auth.as_ref()).await?.explain(&sql).await?
                }
                OnArg::Sink => {
                    let auth = gcp_auth(cfg.sink.needs_gcp()).await?;
                    cfg.sink.build(auth.as_ref()).await?.explain(&sql).await?
                }
            }
        }
    };
    // The plan is data → stdout, plain.
    println!("{plan}");
    Ok(())
}
