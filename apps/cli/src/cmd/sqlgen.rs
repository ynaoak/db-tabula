//! `db-tabula sqlgen` — Generate a SQL template (SELECT / INSERT / UPDATE /
//! DELETE / COUNT) from a live table's introspected design.

use std::path::PathBuf;

use db_tabula::client::DbClient;
use db_tabula::config::Config;
use db_tabula::conn::{self, BuiltConnection};
use db_tabula::{gensql, Result};

use super::args::*;
use super::util::*;

/// Arguments of `db-tabula sqlgen`.
#[derive(clap::Args)]
pub(crate) struct SqlgenArgs {
    /// Template kind.
    #[arg(value_enum)]
    pub(crate) kind: GenKind,
    /// Table to introspect (optionally schema-qualified: `schema.table`).
    #[arg(short, long)]
    pub(crate) table: String,
    #[arg(short, long, default_value = "db-tabula.toml")]
    pub(crate) config: PathBuf,
    /// Introspect on a saved connection instead of the config's backend.
    #[arg(short = 'C', long, conflicts_with_all = ["config", "on"])]
    pub(crate) connection: Option<String>,
    /// Which configured backend to introspect.
    #[arg(long, value_enum, default_value = "sink")]
    pub(crate) on: OnArg,
}

pub(crate) async fn run(args: SqlgenArgs) -> Result<()> {
    let SqlgenArgs {
        kind,
        table,
        config,
        connection,
        on,
    } = args;
    // A saved connection, or the config's source/sink per `--on` —
    // the same target resolution as `schema`.
    let (client, dialect) = match connection {
        Some(name) => {
            let conn = conn::get(&name)?;
            let auth = gcp_auth(conn.needs_gcp()).await?;
            let dialect = conn.dialect();
            (conn.build(auth.as_ref()).await?, dialect)
        }
        None => {
            let cfg = Config::from_path(&config)?;
            match on {
                OnArg::Source => {
                    let auth = gcp_auth(cfg.source.needs_gcp()).await?;
                    let dialect = cfg.source.dialect();
                    (
                        BuiltConnection::direct(cfg.source.build(auth.as_ref()).await?),
                        dialect,
                    )
                }
                OnArg::Sink => {
                    let auth = gcp_auth(cfg.sink.needs_gcp()).await?;
                    let dialect = cfg.sink.dialect();
                    (
                        BuiltConnection::direct(cfg.sink.build(auth.as_ref()).await?),
                        dialect,
                    )
                }
            }
        }
    };
    let def = client.client.read_schema(&table).await?;

    // A `schema.table` argument quotes each part separately.
    let (schema_part, bare_table) = match table.split_once('.') {
        Some((s, t)) => (Some(s), t),
        None => (None, table.as_str()),
    };
    let sql = match kind {
        GenKind::Select => gensql::select(dialect, schema_part, bare_table, &def),
        GenKind::Insert => gensql::insert(dialect, schema_part, bare_table, &def),
        GenKind::Update => gensql::update(dialect, schema_part, bare_table, &def),
        GenKind::Delete => gensql::delete(dialect, schema_part, bare_table, &def),
        GenKind::Count => gensql::count(dialect, schema_part, bare_table),
    };
    // The template is data → stdout, plain.
    println!("{sql}");
    Ok(())
}
