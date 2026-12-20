//! `db-tabula schema` — Introspect the sink table's design (columns, types,
//! key).

use std::path::PathBuf;

use db_tabula::client::DbClient;
use db_tabula::config::Config;
use db_tabula::conn::{self, BuiltConnection};
use db_tabula::error::Error;
use db_tabula::Result;

use super::util::*;

/// Arguments of `db-tabula schema`.
#[derive(clap::Args)]
pub(crate) struct SchemaArgs {
    #[arg(short, long, default_value = "db-tabula.toml")]
    pub(crate) config: PathBuf,
    /// Introspect on a saved connection instead of the config's sink.
    /// Requires `--table`.
    #[arg(short = 'C', long, conflicts_with = "config")]
    pub(crate) connection: Option<String>,
    /// Table to introspect. Defaults to the configured sink table.
    #[arg(short, long)]
    pub(crate) table: Option<String>,
    /// Print the introspected design as `CREATE TABLE` DDL.
    #[arg(long)]
    pub(crate) ddl: bool,
}

pub(crate) async fn run(args: SchemaArgs) -> Result<()> {
    let SchemaArgs {
        config,
        connection,
        table,
        ddl,
    } = args;
    // Either a saved connection (needs an explicit table) or the
    // config's sink (table defaults to the configured sink table).
    let (client, dialect, table) = match connection {
        Some(name) => {
            let conn = conn::get(&name)?;
            let table =
                table.ok_or_else(|| Error::config("`--table` is required with `--connection`"))?;
            let auth = gcp_auth(conn.needs_gcp()).await?;
            let dialect = conn.dialect();
            (conn.build(auth.as_ref()).await?, dialect, table)
        }
        None => {
            let cfg = Config::from_path(&config)?;
            let auth = gcp_auth(cfg.sink.needs_gcp()).await?;
            let table = table.unwrap_or_else(|| cfg.sink.table().to_string());
            let dialect = cfg.sink.dialect();
            (
                BuiltConnection::direct(cfg.sink.build(auth.as_ref()).await?),
                dialect,
                table,
            )
        }
    };
    let schema = client.client.read_schema(&table).await?;
    // Schema/DDL is data → print plain.
    if ddl {
        println!("{}", schema.create_ddl(dialect));
    } else {
        println!("{schema}");
        // Indexes and foreign keys are decoration on the design:
        // backends without the capability (BigQuery/Spanner) just
        // show nothing extra, but a real introspection failure on a
        // capable backend must surface, not vanish.
        match client.client.table_details(&table).await {
            Ok(details) => {
                if !details.is_empty() {
                    print!("{details}");
                }
            }
            Err(Error::Unsupported { .. }) => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}
