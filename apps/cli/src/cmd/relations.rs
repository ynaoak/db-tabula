//! `db-tabula relations` — Find relationships a schema implies but never
//! declares.

use std::path::PathBuf;

use db_tabula::client::DbClient;
use db_tabula::conn;
use db_tabula::error::Error;
use db_tabula::ui::Ui;
use db_tabula::{introspect, relations, Result};

use super::args::*;
use super::util::*;

/// Arguments of `db-tabula relations`.
#[derive(clap::Args)]
pub(crate) struct RelationsArgs {
    /// Input file. Reads stdin when omitted.
    #[arg(short, long)]
    pub(crate) file: Option<PathBuf>,
    /// Read a saved connection's live schema instead of a file. Required
    /// for `--verify`.
    #[arg(short = 'C', long)]
    pub(crate) connection: Option<String>,
    /// Source dialect to parse: postgres, mysql, sqlite, mssql, dbml,
    /// tabula.
    #[arg(long, default_value = "postgres")]
    pub(crate) from: String,
    /// Check each candidate against the connection's data.
    #[arg(long, requires = "connection")]
    pub(crate) verify: bool,
    /// Only report candidates at or above this confidence.
    #[arg(long, value_enum, default_value = "low")]
    pub(crate) min_confidence: ConfidenceArg,
    /// Print `-- @ref` lines for the candidates instead of a report. With
    /// `--verify`, only those the data does not contradict.
    #[arg(long, conflicts_with = "format")]
    pub(crate) hints: bool,
    /// Also search the data for references no name reveals (role names
    /// like `manager_id`). Reads whole columns: on a large database, run it
    /// against a replica.
    #[arg(long, requires = "connection")]
    pub(crate) discover: bool,
    /// With `--discover`, test every key-typed column, not only ones named
    /// like a reference (`_id`, `_by`, `_to`, …). Noisier: small integer
    /// columns fit inside most serial keys.
    #[arg(long, requires = "discover")]
    pub(crate) any_column: bool,
    /// With `--discover`, the most containment queries to run.
    #[arg(long, default_value_t = 300, requires = "discover")]
    pub(crate) max_checks: usize,
    /// Print a migration that declares, as real foreign keys, the
    /// references the data already honours — instead of a report. Checks
    /// the data first (implies `--verify`). Only unambiguous references of
    /// at least medium confidence are declared; the rest are listed with
    /// the reason, and contradicted ones with the query that finds the
    /// offending rows.
    #[arg(long, requires = "connection", conflicts_with_all = ["hints", "format"])]
    pub(crate) emit_migration: bool,
    /// PostgreSQL: add each constraint `NOT VALID` and validate it in a
    /// second statement, so the scan does not block writes.
    #[arg(long, requires = "emit_migration")]
    pub(crate) not_valid: bool,
    /// Report format (`json` for tooling).
    #[arg(long, value_enum, default_value = "human")]
    pub(crate) format: ReportFormat,
}

pub(crate) async fn run(args: RelationsArgs, ui: &Ui) -> Result<()> {
    let RelationsArgs {
        file,
        connection,
        from,
        verify,
        min_confidence,
        hints,
        discover,
        any_column,
        max_checks,
        emit_migration,
        not_valid,
        format,
    } = args;
    // A migration must never declare what the data has not confirmed.
    let verify = verify || emit_migration;
    let built = match &connection {
        Some(name) => {
            let conn = conn::get(name)?;
            let auth = gcp_auth(conn.needs_gcp()).await?;
            Some(conn.build(auth.as_ref()).await?)
        }
        None => None,
    };
    let schema = match &built {
        Some(b) => introspect::schema(&b.client).await?,
        None => {
            let input = read_input(&file)?;
            core_wasm::parsers::dispatch(&input, &from)
                .map_err(|e| Error::config(format!("parse ({from}): {e}")))?
        }
    };
    let mut findings = relations::infer(&schema, min_confidence.into());
    if verify {
        if let Some(b) = &built {
            relations::verify(&b.client, &schema, &mut findings).await;
        }
    }
    let mut discovery = None;
    if discover {
        if let Some(b) = &built {
            // Everything name inference already proposed — reported or
            // filtered out by --min-confidence — is not searched again.
            let known = core_wasm::analyze::infer_relations(&schema)
                .into_iter()
                .map(|c| (c.from_table.to_lowercase(), c.from_column.to_lowercase()))
                .collect();
            let (found, report) = db_tabula::discover::discover(
                &b.client,
                &schema,
                &known,
                db_tabula::discover::Options {
                    any_column,
                    max_checks,
                },
            )
            .await;
            let min: core_wasm::analyze::Confidence = min_confidence.into();
            findings.extend(found.into_iter().filter(|f| f.candidate.confidence >= min));
            discovery = Some(report);
        }
    }

    // Findings are data → stdout; the summary goes to stderr.
    if emit_migration {
        let dialect = built
            .as_ref()
            .map(|b| b.client.dialect())
            .ok_or_else(|| Error::config("--emit-migration needs -C"))?;
        let sql = db_tabula::declare::migration(
            dialect,
            &schema,
            &findings,
            db_tabula::declare::Options { not_valid },
        )
        .ok_or_else(|| {
            Error::config(format!(
                "--emit-migration does not support {dialect:?}: there is no DDL emitter for it"
            ))
        })?;
        print!("{sql}");
    } else if hints {
        for f in findings.iter().filter(|f| f.supported()) {
            println!("{}", relations::hint_line(&f.candidate));
        }
    } else {
        match format {
            ReportFormat::Human => {
                for f in &findings {
                    println!("{}", relations::render(f));
                }
            }
            ReportFormat::Json => println!("{}", serde_json::to_string_pretty(&findings)?),
        }
    }
    let supported = findings.iter().filter(|f| f.supported()).count();
    if let Some(r) = discovery {
        ui.note(format!(
            "discovery: {} column(s) searched, {} containment check(s){}{}",
            r.columns,
            r.checks,
            if r.skipped > 0 {
                format!(", {} skipped by --max-checks", r.skipped)
            } else {
                String::new()
            },
            if r.failed > 0 {
                format!(", {} query(ies) failed", r.failed)
            } else {
                String::new()
            }
        ));
    }
    ui.note(if verify {
        format!(
            "{} candidate(s), {supported} consistent with the data",
            findings.len()
        )
    } else {
        format!("{} candidate(s)", findings.len())
    });
    Ok(())
}
