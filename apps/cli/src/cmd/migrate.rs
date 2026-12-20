//! `db-tabula migrate` — Plan (and optionally apply) DDL to bring the sink
//! table up to the `[schema]` design declared in config.

use std::path::PathBuf;

use db_tabula::config::Config;
use db_tabula::error::Error;
use db_tabula::ui::Ui;
use db_tabula::{migrate, Result};

use super::util::*;

/// Arguments of `db-tabula migrate`.
#[derive(clap::Args)]
pub(crate) struct MigrateArgs {
    #[arg(short, long, default_value = "db-tabula.toml")]
    pub(crate) config: PathBuf,
    /// Show the plan without executing any DDL.
    #[arg(long)]
    pub(crate) dry_run: bool,
    /// Also emit/apply destructive DDL (DROP COLUMN, ALTER COLUMN type or
    /// nullability). Without this, such changes are only reported.
    #[arg(long)]
    pub(crate) allow_destructive: bool,
    /// Apply without an interactive confirmation prompt. Required when
    /// running non-interactively (e.g. CI) unless `--dry-run` is also set.
    #[arg(long)]
    pub(crate) yes: bool,
    /// Apply the plan as one transaction: all of it or none (on Cloudflare
    /// D1, one `batch` request). Without it the statements run one by one,
    /// each committed as it goes. Not available on MySQL, which commits DDL
    /// statement by statement.
    #[arg(long)]
    pub(crate) atomic: bool,
}

pub(crate) async fn run(args: MigrateArgs, ui: &Ui) -> Result<()> {
    let MigrateArgs {
        config,
        dry_run,
        allow_destructive,
        yes,
        atomic,
    } = args;
    let cfg = Config::from_path(&config)?;
    let desired = cfg
        .desired_schema()?
        .ok_or_else(|| Error::config("migrate requires a `[schema]` section in the config"))?;
    let auth = gcp_auth(cfg.sink.needs_gcp()).await?;
    let sink = cfg.sink.build(auth.as_ref()).await?;

    let plan = migrate::plan(&sink, &desired, allow_destructive).await?;

    if plan.is_empty() {
        ui.success(format!("`{}` is already up to date", desired.table));
        return Ok(());
    }
    // DDL is data → print plain (copy-pasteable).
    for stmt in &plan.statements {
        println!("{stmt};");
    }
    for warn in &plan.warnings {
        ui.warn(warn);
    }

    let n = plan.statements.len();
    if dry_run {
        // Status line, not data → stderr, so `--dry-run > out.sql` stays
        // pure SQL.
        ui.note(format!("dry run: {n} statement(s) planned (not applied)"));
    } else {
        if n > 0 {
            let extra = if plan.destructive > 0 {
                format!(" (including {} destructive)", plan.destructive)
            } else {
                String::new()
            };
            confirm(
                yes,
                &format!("Apply {n} statement(s) to the sink?{extra} [y/N] "),
            )?;
        }
        if atomic {
            migrate::apply_atomic(&sink, &plan).await?;
            ui.note(format!("applied {n} statement(s) as one transaction"));
        } else {
            migrate::apply(&sink, &plan).await?;
            // Status line, not data → stderr (see `ui::Ui::success` doc).
            ui.note(format!("applied {n} statement(s)"));
        }
    }
    Ok(())
}
