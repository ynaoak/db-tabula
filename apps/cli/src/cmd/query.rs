//! `db-tabula query` — Run a SQL query and print the result set as a table (or
//! vertical records, CSV, JSON).

use std::path::PathBuf;

use db_tabula::client::DbClient;
use db_tabula::config::Config;
use db_tabula::conn::{self, BuiltConnection};
use db_tabula::query;
use db_tabula::sqlsplit;
use db_tabula::ui::Ui;
use db_tabula::{history, Result};

use super::args::*;
use super::util::*;

/// Arguments of `db-tabula query`.
#[derive(clap::Args)]
pub(crate) struct QueryArgs {
    /// The SQL to run. Omit it and pass `--file` to read from a file or
    /// stdin instead.
    pub(crate) sql: Option<String>,
    /// Read the SQL from this file instead of the positional argument
    /// (`-` reads stdin, so `echo "SELECT 1" | db-tabula query -f -`
    /// works in a pipeline).
    #[arg(short = 'f', long, conflicts_with = "sql")]
    pub(crate) file: Option<PathBuf>,
    #[arg(short, long, default_value = "db-tabula.toml")]
    pub(crate) config: PathBuf,
    /// Run against a saved connection instead of the config's source/sink.
    #[arg(short = 'C', long, conflicts_with_all = ["config", "on"])]
    pub(crate) connection: Option<String>,
    /// Which backend to query.
    #[arg(long, value_enum, default_value = "source")]
    pub(crate) on: OnArg,
    /// Output format.
    #[arg(short = 'F', long, value_enum, default_value = "table")]
    pub(crate) format: FormatArg,
    /// Max display columns per table column before truncating (table
    /// format).
    #[arg(long, default_value_t = 40)]
    pub(crate) max_width: usize,
    /// Stop fetching after N rows (per statement, in a multi-statement
    /// script). Streamed backends stop reading the wire once N rows have
    /// arrived, so a `--limit 50` against a huge table does not download
    /// the whole table first.
    #[arg(short, long)]
    pub(crate) limit: Option<usize>,
    /// Report how many rows the statements *would* affect and roll back,
    /// writing nothing. For sizing up an UPDATE or DELETE before running
    /// it — the count comes from the database evaluating the statement,
    /// not from a rewritten COUNT(*).
    #[arg(long)]
    pub(crate) preview: bool,
    /// Run a multi-statement script as one transaction: all of it applies or
    /// none does (on Cloudflare D1, one `batch` request). Without it the
    /// statements run one by one, each committed as it goes. Executes rather
    /// than queries, so a SELECT in the script prints no rows.
    #[arg(long, conflicts_with = "preview")]
    pub(crate) atomic: bool,
}

pub(crate) async fn run(args: QueryArgs, ui: &Ui) -> Result<()> {
    let QueryArgs {
        sql,
        file,
        config,
        connection,
        on,
        format,
        max_width,
        limit,
        preview,
        atomic,
    } = args;
    let sql = read_sql_input(sql, file)?;

    // The history target string, in the same format the desktop app
    // records: `conn:<name>` or `config:<path>:<source|sink>`.
    let target = match &connection {
        Some(name) => format!("conn:{name}"),
        None => format!("config:{}:{}", config.display(), on.label()),
    };

    // A saved connection, or the config's source/sink per `--on`.
    // The whole run (build + query) is timed and recorded to the
    // shared query history — success or failure, after completion.
    // The BuiltConnection stays bound for the whole fetch so an SSH
    // tunnel (saved connections) lives as long as the query does.
    let started = std::time::Instant::now();
    let result = async {
        let (built, dialect) = match connection {
            Some(name) => {
                let conn = conn::get(&name)?;
                let dialect = conn.dialect();
                let auth = gcp_auth(conn.needs_gcp()).await?;
                (conn.build(auth.as_ref()).await?, dialect)
            }
            None => {
                let cfg = Config::from_path(&config)?;
                match on {
                    OnArg::Source => {
                        let auth = gcp_auth(cfg.source.needs_gcp()).await?;
                        (
                            BuiltConnection::direct(cfg.source.build(auth.as_ref()).await?),
                            cfg.source.dialect(),
                        )
                    }
                    OnArg::Sink => {
                        let auth = gcp_auth(cfg.sink.needs_gcp()).await?;
                        (
                            BuiltConnection::direct(cfg.sink.build(auth.as_ref()).await?),
                            cfg.sink.dialect(),
                        )
                    }
                }
            }
        };
        if preview {
            let statements = sqlsplit::split_statements(&sql, dialect);
            let affected = built.client.preview_write(&statements).await?;
            return Ok(PreviewOrRun::Preview(affected, statements.len()));
        }
        if atomic {
            let n = query::run_atomic(&built.client, &sql, dialect).await?;
            return Ok(PreviewOrRun::Atomic(n));
        }
        run_statements(&built.client, &sql, dialect, limit, format, false)
            .await
            .map(PreviewOrRun::Run)
    }
    .await;
    let elapsed = started.elapsed();
    // Recording failures are silent by design — history must never
    // break a query.
    history::append(&history::Entry {
        sql: sql.clone(),
        target,
        ok: result.is_ok(),
        rows: result.as_ref().ok().map(|outcome| match outcome {
            // A preview writes nothing and returns no rows; the row
            // count it reports is a projection, not a result set.
            PreviewOrRun::Preview(..) | PreviewOrRun::Atomic(_) => 0,
            PreviewOrRun::Run(results) => results.iter().map(|r| r.rows.len() as u64).sum(),
        }),
        duration_ms: elapsed.as_millis() as u64,
        at: history::now_stamp(),
    });

    let results = match result? {
        PreviewOrRun::Preview(affected, statements) => {
            ui.note(format!(
                "preview: {affected} row(s) would be affected by {statements} \
                 statement(s) — rolled back, nothing was written"
            ));
            return Ok(());
        }
        PreviewOrRun::Atomic(n) => {
            ui.success(format!(
                "{n} statement(s) applied as one transaction in {}",
                format_elapsed(elapsed)
            ));
            return Ok(());
        }
        PreviewOrRun::Run(results) => results,
    };
    let batch = results.len() > 1;
    for (i, r) in results.iter().enumerate() {
        if i > 0 {
            println!();
        }
        let out = query::render(&r.rows, format.into(), ui.color_enabled(), max_width)?;
        print!("{out}");
        let timing = format_elapsed(r.elapsed);
        let n = r.rows.len();
        let label = if batch {
            format!("statement {}: ", i + 1)
        } else {
            String::new()
        };
        if r.limited {
            ui.note(format!(
                "{label}showing first {n} row(s) (--limit reached; more may exist) in {timing}"
            ));
        } else if n == 0 && batch {
            // In a batch most zero-row statements are DML/DDL; "0
            // row(s)" would read as "did nothing".
            ui.note(format!("{label}ok in {timing}"));
        } else {
            ui.note(format!("{label}{n} row(s) in {timing}"));
        }
    }
    if batch {
        ui.note(format!(
            "{} statement(s) in {}",
            results.len(),
            format_elapsed(elapsed)
        ));
    }
    Ok(())
}
