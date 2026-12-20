//! `db-tabula history` — Show the recorded query history (newest first), shared
//! with the desktop app's History panel
//! (`~/.config/db-tabula/query_history.jsonl`).

use db_tabula::ui::Ui;
use db_tabula::{history, Result};

use super::args::*;
use super::util::*;

/// Arguments of `db-tabula history`.
#[derive(clap::Args)]
pub(crate) struct HistoryArgs {
    /// Maximum number of entries to show.
    #[arg(long, default_value_t = 20)]
    pub(crate) limit: usize,
    /// Only show entries whose SQL contains this substring.
    #[arg(long)]
    pub(crate) grep: Option<String>,
    /// Output format (`json` emits the raw JSONL entries).
    #[arg(long, value_enum, default_value = "human")]
    pub(crate) format: ReportFormat,
    /// Delete all recorded history instead of listing it.
    #[arg(long)]
    pub(crate) clear: bool,
    /// Skip the confirmation prompt for `--clear`.
    #[arg(long, requires = "clear")]
    pub(crate) yes: bool,
}

pub(crate) async fn run(args: HistoryArgs, ui: &Ui) -> Result<()> {
    let HistoryArgs {
        limit,
        grep,
        format,
        clear,
        yes,
    } = args;
    if clear {
        confirm(
            yes,
            "Delete ALL recorded query history? This cannot be undone. [y/N] ",
        )?;
        history::clear();
        ui.note("query history cleared");
        return Ok(());
    }
    let entries: Vec<history::Entry> = history::load()
        .into_iter()
        .filter(|e| grep.as_deref().is_none_or(|g| e.sql.contains(g)))
        .take(limit)
        .collect();
    if entries.is_empty() {
        ui.note("no recorded queries match");
        return Ok(());
    }
    // Entries are data → stdout; the count note goes to stderr.
    match format {
        ReportFormat::Json => {
            for entry in &entries {
                println!("{}", serde_json::to_string(entry)?);
            }
        }
        ReportFormat::Human => {
            for entry in &entries {
                let glyph = if entry.ok { "✓" } else { "✗" };
                let rows = match entry.rows {
                    Some(n) => format!("{n} row(s)"),
                    None => "no result".to_string(),
                };
                println!("{}", entry.sql.lines().next().unwrap_or("").trim());
                println!(
                    "    {glyph} {rows} · {} ms · {} · {}",
                    entry.duration_ms, entry.at, entry.target
                );
            }
        }
    }
    ui.note(format!("{} entry(ies) shown, newest first", entries.len()));
    Ok(())
}
