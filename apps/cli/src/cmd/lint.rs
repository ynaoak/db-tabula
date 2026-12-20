//! `db-tabula lint` — Review a schema against design rules (naming, keys,
//! indexing, …) and report findings.

use std::path::PathBuf;

use db_tabula::conn;
use db_tabula::error::Error;
use db_tabula::ui::Ui;
use db_tabula::{introspect, lint, Result};

use super::args::*;
use super::util::*;

/// Arguments of `db-tabula lint`.
#[derive(clap::Args)]
pub(crate) struct LintArgs {
    /// Input file. Reads stdin when omitted.
    #[arg(short, long)]
    pub(crate) file: Option<PathBuf>,
    /// Lint a saved connection's live schema instead of a file. The
    /// dialect comes from the connection, so `--from` is ignored.
    #[arg(short = 'C', long)]
    pub(crate) connection: Option<String>,
    /// Source dialect to parse: postgres (aliases: postgresql, pg), mysql,
    /// sqlite, mssql (alias: sqlserver), dbml, tabula (alias: tbl).
    #[arg(long, default_value = "postgres")]
    pub(crate) from: String,
    /// Findings output format (`json` for CI consumption).
    #[arg(long, value_enum, default_value = "human")]
    pub(crate) format: ReportFormat,
    /// Treat Warning-severity findings as failures too.
    #[arg(long)]
    pub(crate) strict: bool,
    /// Print the built-in rule catalog and exit.
    #[arg(long)]
    pub(crate) list_rules: bool,
}

pub(crate) async fn run(args: LintArgs, ui: &Ui) -> Result<()> {
    let LintArgs {
        file,
        connection,
        from,
        format,
        strict,
        list_rules,
    } = args;
    if list_rules {
        // The catalog is data → stdout, plain.
        for rule in lint::catalog() {
            let severity = format!("{:?}", rule.default_severity).to_lowercase();
            let state = if rule.default_enabled { "on" } else { "off" };
            println!("{}  [{severity}, {state}]  {}", rule.id, rule.title);
            println!("    {}", rule.description);
        }
        return Ok(());
    }
    let findings = match &connection {
        Some(name) => {
            let conn = conn::get(name)?;
            let auth = gcp_auth(conn.needs_gcp()).await?;
            let built = conn.build(auth.as_ref()).await?;
            let schema = introspect::schema(&built.client).await?;
            lint::lint_schema(&schema)
        }
        None => {
            let input = read_input(&file)?;
            lint::run(&input, &from)?
        }
    };
    // Findings are data → stdout; the summary count goes to stderr.
    match format {
        ReportFormat::Human => {
            for finding in &findings {
                println!("{}", lint::render(finding));
            }
        }
        ReportFormat::Json => println!("{}", serde_json::to_string_pretty(&findings)?),
    }
    let counts = lint::Counts::tally(&findings);
    if counts.failed(strict) {
        return Err(Error::config(format!("lint failed — {}", counts.summary())));
    }
    ui.note(counts.summary());
    Ok(())
}
