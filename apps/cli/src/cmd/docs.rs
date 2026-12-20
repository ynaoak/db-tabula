//! `db-tabula docs` — Generate a browsable static documentation site for a
//! schema.

use std::path::PathBuf;

use db_tabula::conn;
use db_tabula::error::Error;
use db_tabula::ui::Ui;
use db_tabula::{introspect, Result};

use super::util::*;

/// Arguments of `db-tabula docs`.
#[derive(clap::Args)]
pub(crate) struct DocsArgs {
    /// Schema file to document. Omit to read from `--connection`.
    pub(crate) file: Option<PathBuf>,
    /// Read the schema from this saved connection's live database.
    #[arg(short = 'C', long)]
    pub(crate) connection: Option<String>,
    /// Dialect the schema file is written in.
    #[arg(long, default_value = "postgres")]
    pub(crate) from: String,
    /// Directory to write the site into. Created if missing.
    #[arg(long, default_value = "docs-site")]
    pub(crate) out: PathBuf,
    /// Title shown in the header and page titles.
    #[arg(long)]
    pub(crate) title: Option<String>,
    /// Leave the ER diagram off the index page.
    #[arg(long)]
    pub(crate) no_diagram: bool,
}

pub(crate) async fn run(args: DocsArgs, ui: &Ui) -> Result<()> {
    let DocsArgs {
        file,
        connection,
        from,
        out,
        title,
        no_diagram,
    } = args;
    if file.is_none() && connection.is_none() {
        return Err(Error::config("pass a schema file or --connection"));
    }
    let (schema, default_title) = match (&file, &connection) {
        (Some(path), _) => {
            let input = std::fs::read_to_string(path)
                .map_err(|e| Error::config(format!("cannot read {}: {e}", path.display())))?;
            let schema = core_wasm::parsers::dispatch(&input, &from)
                .map_err(|e| Error::config(format!("parse schema ({from}): {e}")))?;
            let name = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("Schema")
                .to_string();
            (schema, name)
        }
        (None, Some(name)) => {
            let conn = conn::get(name)?;
            let auth = gcp_auth(conn.needs_gcp()).await?;
            let built = conn.build(auth.as_ref()).await?;
            let mut schema = introspect::schema(&built.client).await?;
            // The migration ledger is this tool's bookkeeping; nobody
            // reading the docs wants a page about it.
            db_tabula::migration::hide_ledger(&mut schema, db_tabula::migration::DEFAULT_TABLE);
            (schema, name.clone())
        }
        (None, None) => unreachable!("checked above"),
    };

    let options = core_wasm::docs::DocsOptions {
        project: title.unwrap_or(default_title),
        diagram: !no_diagram,
    };
    let files = core_wasm::docs::generate(&schema, &options);

    for f in &files {
        let path = out.join(&f.path);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| Error::config(format!("cannot create {}: {e}", parent.display())))?;
        }
        std::fs::write(&path, &f.content)
            .map_err(|e| Error::config(format!("cannot write {}: {e}", path.display())))?;
    }
    ui.success(format!(
        "wrote {} file(s) to {}",
        files.len(),
        out.display()
    ));
    ui.hint(format!("open {}", out.join("index.html").display()));
    Ok(())
}
