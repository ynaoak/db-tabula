//! `db-tabula sync` — Run a sync defined by a config file.

use std::path::PathBuf;

use db_tabula::config::Config;
use db_tabula::sync::SyncEngine;
use db_tabula::ui::Ui;
use db_tabula::Result;

use super::util::*;

/// Arguments of `db-tabula sync`.
#[derive(clap::Args)]
pub(crate) struct SyncArgs {
    #[arg(short, long, default_value = "db-tabula.toml")]
    pub(crate) config: PathBuf,
    /// Fetch + convert + validate against the target design, but do not
    /// write anything.
    #[arg(long)]
    pub(crate) dry_run: bool,
    /// Delete rows in the target that are absent from the source result set
    /// (overrides `sync.prune` in config).
    #[arg(long)]
    pub(crate) prune: bool,
    /// Allow pruning even when the source query returns 0 rows — i.e.
    /// intentionally empty the target. Without this, a prune whose source
    /// came back empty is refused, because that is almost always a broken
    /// source query about to delete the whole target table.
    #[arg(long, requires = "prune")]
    pub(crate) prune_empty: bool,
    /// Skip the confirmation prompt when this run will prune (delete) rows.
    /// Required when running non-interactively (e.g. CI) with pruning on,
    /// unless `--dry-run` is also set.
    #[arg(long)]
    pub(crate) yes: bool,
}

pub(crate) async fn run(args: SyncArgs, ui: &Ui) -> Result<()> {
    let SyncArgs {
        config,
        dry_run,
        prune,
        prune_empty,
        yes,
    } = args;
    let cfg = Config::from_path(&config)?;
    let auth = gcp_auth(cfg.source.needs_gcp() || cfg.sink.needs_gcp()).await?;
    let table = cfg.sink.table().to_string();
    let query = cfg.source.query().to_string();
    let prune = prune || cfg.sync.prune;

    if !dry_run && prune {
        confirm(
            yes,
            "This sync may DELETE target rows absent from the source. Continue? [y/N] ",
        )?;
    }

    let source = cfg.source.build(auth.as_ref()).await?;
    let target = cfg.sink.build(auth.as_ref()).await?;
    let engine = SyncEngine::new(source, target, query, table, cfg.sync.batch_size, prune)
        .allow_empty_source_prune(prune_empty);

    let report = engine.run(dry_run).await?;
    if report.dry_run {
        ui.info(format!(
            "dry run: fetched {} rows, validated against target design (no writes)",
            report.fetched
        ));
    } else {
        ui.success(format!(
            "synced: {} fetched, {} upserted, {} deleted",
            report.fetched, report.upserted, report.deleted
        ));
    }
    Ok(())
}
