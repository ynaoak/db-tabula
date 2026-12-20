//! `db-tabula export` — Export a query/table from the source to CSV, TSV, or
//! JSON Lines (streamed — a huge table is never buffered in memory).

use std::io::Write;
use std::path::PathBuf;

use db_tabula::config::Config;
use db_tabula::conn::{self, BuiltConnection};
use db_tabula::error::Error;
use db_tabula::export;
use db_tabula::ui::Ui;
use db_tabula::Result;

use super::args::*;
use super::util::*;

/// Arguments of `db-tabula export`.
#[derive(clap::Args)]
pub(crate) struct ExportArgs {
    #[arg(short, long, default_value = "db-tabula.toml")]
    pub(crate) config: PathBuf,
    /// Export from a saved connection instead of the config's source.
    /// Requires `--query` or `--table`.
    #[arg(short = 'C', long, conflicts_with = "config")]
    pub(crate) connection: Option<String>,
    /// SQL to run. Overrides `--table` and the configured source query.
    /// (Long-only: `-q` is the global `--quiet` flag.)
    #[arg(long)]
    pub(crate) query: Option<String>,
    /// Export a whole table (`SELECT * FROM <table>`). Ignored if `--query`
    /// is given.
    #[arg(short, long)]
    pub(crate) table: Option<String>,
    /// Write here instead of stdout.
    #[arg(short, long)]
    pub(crate) output: Option<PathBuf>,
    /// Output format. `jsonl` (one JSON object per row) keeps what CSV
    /// cannot: NULL vs empty string, and numbers as numbers.
    #[arg(short = 'F', long, value_enum, default_value = "csv")]
    pub(crate) format: ExportFormatArg,
    /// Omit the header row (CSV/TSV).
    #[arg(long)]
    pub(crate) no_header: bool,
    /// Prepend a UTF-8 BOM (CSV/TSV) so Excel decodes UTF-8 correctly —
    /// without it, Japanese text opens as mojibake in Excel.
    #[arg(long)]
    pub(crate) bom: bool,
    /// Neutralize CSV formula injection for spreadsheet consumers: text
    /// cells starting with `=`, `+`, `-`, `@`, tab, or CR are prefixed
    /// with `'` so Excel/LibreOffice shows them as text instead of
    /// executing them. Numeric cells are never prefixed.
    #[arg(long)]
    pub(crate) escape_formulas: bool,
    /// Field delimiter, a single ASCII character (CSV only; e.g. `;`
    /// for European-locale Excel).
    #[arg(long, value_parser = parse_delimiter)]
    pub(crate) delimiter: Option<u8>,
}

pub(crate) async fn run(args: ExportArgs, ui: &Ui) -> Result<()> {
    let ExportArgs {
        config,
        connection,
        query,
        table,
        output,
        format,
        no_header,
        bom,
        escape_formulas,
        delimiter,
    } = args;
    // JSONL rows are self-describing objects — the CSV-shaping flags
    // have nothing to act on, and silently ignoring them would hide
    // a typo'd command. (`--bom` with JSONL is rejected in export().)
    if format == ExportFormatArg::Jsonl && (no_header || escape_formulas) {
        return Err(Error::config(
            "--no-header/--escape-formulas apply to CSV/TSV, not JSON Lines",
        ));
    }
    if delimiter.is_some() && format != ExportFormatArg::Csv {
        return Err(Error::config(
            "--delimiter applies to CSV only (TSV is tab by definition)",
        ));
    }
    // A saved connection (needs --query or --table) or the config's source.
    let (source, sql, batch_size) = match connection {
        Some(name) => {
            let conn = conn::get(&name)?;
            let dialect = conn.dialect();
            let sql = match (&query, &table) {
                (Some(q), _) => q.clone(),
                (None, Some(t)) => format!("SELECT * FROM {}", dialect.quote_ident(t)),
                (None, None) => {
                    return Err(Error::config(
                        "`--query` or `--table` is required with `--connection`",
                    ))
                }
            };
            let auth = gcp_auth(conn.needs_gcp()).await?;
            // No [sync] config on an ad-hoc connection; use the default.
            (conn.build(auth.as_ref()).await?, sql, 500)
        }
        None => {
            let cfg = Config::from_path(&config)?;
            let sql = match (&query, &table) {
                (Some(q), _) => q.clone(),
                (None, Some(t)) => {
                    format!("SELECT * FROM {}", cfg.source.dialect().quote_ident(t))
                }
                (None, None) => cfg.source.query().to_string(),
            };
            let auth = gcp_auth(cfg.source.needs_gcp()).await?;
            (
                BuiltConnection::direct(cfg.source.build(auth.as_ref()).await?),
                sql,
                cfg.sync.batch_size,
            )
        }
    };

    let writer: Box<dyn Write> = match &output {
        Some(path) => Box::new(
            std::fs::File::create(path)
                .map_err(|e| Error::config(format!("cannot write {}: {e}", path.display())))?,
        ),
        None => Box::new(std::io::stdout().lock()),
    };
    let opts = export::ExportOptions {
        format: format.into(),
        header: !no_header,
        bom,
        escape_formulas,
        delimiter: delimiter.unwrap_or(b','),
    };
    let rows = export::export(&source.client, &sql, batch_size, &opts, writer).await?;

    match &output {
        // Data went to a file → status on stdout; to stdout → status on stderr.
        Some(path) => ui.success(format!("exported {rows} rows to {}", path.display())),
        None => ui.note(format!("exported {rows} rows")),
    }
    Ok(())
}
