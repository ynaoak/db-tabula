//! `db-tabula format` — Pretty-print SQL read from a file (or stdin) to stdout
//! (or a file).

use std::path::PathBuf;

use core_wasm::sqlfmt;
use db_tabula::ui::Ui;
use db_tabula::Result;

use super::util::*;

/// Arguments of `db-tabula format`.
#[derive(clap::Args)]
pub(crate) struct FormatArgs {
    /// SQL file to read. Reads stdin when omitted.
    #[arg(short, long)]
    pub(crate) file: Option<PathBuf>,
    /// Write here instead of stdout.
    #[arg(short, long)]
    pub(crate) output: Option<PathBuf>,
    /// Upper-case SQL keywords.
    #[arg(long)]
    pub(crate) uppercase: bool,
    /// Indent width, in spaces.
    #[arg(long, default_value_t = 2)]
    pub(crate) indent: u8,
}

pub(crate) async fn run(args: FormatArgs, ui: &Ui) -> Result<()> {
    let FormatArgs {
        file,
        output,
        uppercase,
        indent,
    } = args;
    let input = read_input(&file)?;
    let formatted = sqlfmt::pretty(&input, indent, uppercase);
    match &output {
        Some(path) => {
            write_file(path, formatted.as_bytes(), true)?;
            ui.success(format!("wrote formatted SQL to {}", path.display()));
        }
        None => println!("{formatted}"),
    }
    Ok(())
}
