//! `db-tabula analyze` — Digest a SQL query log (MySQL slow log / PostgreSQL
//! log / plain SQL) into query classes ranked by total time, like `pt-query-
//! digest`.

use std::path::PathBuf;

use db_tabula::error::Error;
use db_tabula::ui::Ui;
use db_tabula::{analyze, Result};

use super::args::*;
use super::util::*;

/// Arguments of `db-tabula analyze`.
#[derive(clap::Args)]
pub(crate) struct AnalyzeArgs {
    /// Log file to read. Reads stdin when omitted.
    #[arg(short, long)]
    pub(crate) file: Option<PathBuf>,
    /// Schema DDL file to match queries against for index suggestions.
    #[arg(long)]
    pub(crate) schema: Option<PathBuf>,
    /// Dialect the `--schema` file is parsed as (postgres, mysql, sqlite,
    /// mssql, dbml, tabula).
    #[arg(long, default_value = "postgres")]
    pub(crate) from: String,
    /// Output format (`json` emits the raw digest + index report).
    #[arg(long, value_enum, default_value = "text")]
    pub(crate) format: AnalyzeFormat,
    /// Show only the top N query classes (text format).
    #[arg(long, default_value_t = 20)]
    pub(crate) top: usize,
}

pub(crate) async fn run(args: AnalyzeArgs, ui: &Ui) -> Result<()> {
    let AnalyzeArgs {
        file,
        schema,
        from,
        format,
        top,
    } = args;
    let log = read_input(&file)?;
    let entries = core_wasm::analyze::parse_log(&log);
    let groups = core_wasm::analyze::digest(&entries);

    // Parse the optional schema and run the index check.
    let report = match &schema {
        Some(path) => {
            let ddl = std::fs::read_to_string(path)
                .map_err(|e| Error::config(format!("cannot read {}: {e}", path.display())))?;
            let parsed = core_wasm::parsers::dispatch(&ddl, &from)
                .map_err(|e| Error::config(format!("parse schema ({from}): {e}")))?;
            Some(core_wasm::analyze::check_indexes(&parsed, &entries, &from))
        }
        None => None,
    };

    match format {
        AnalyzeFormat::Json => {
            // A single JSON object → stdout, for CI/tooling.
            let out = serde_json::json!({
                "digest": groups,
                "indexCheck": report,
            });
            println!("{}", serde_json::to_string_pretty(&out)?);
        }
        AnalyzeFormat::Text => {
            // Digest table + suggestions are the analysis output → stdout.
            print!("{}", analyze::render_digest(&groups, top));
            if let Some(report) = &report {
                println!("\n--- Index check ---");
                print!("{}", analyze::render_index_report(report, &from));
            }
        }
    }
    // Counts are diagnostics → stderr, so `> out` stays pure analysis.
    ui.note(format!(
        "{} statement(s), {} query class(es)",
        entries.len(),
        groups.len()
    ));
    Ok(())
}
