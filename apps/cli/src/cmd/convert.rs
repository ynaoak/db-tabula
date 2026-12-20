//! `db-tabula convert` — Convert a schema between dialects: parse
//! SQL/DBML/Tabula DSL and re-emit it as another SQL dialect, DBML, Atlas HCL,
//! docs, or source code.

use std::path::PathBuf;

use db_tabula::error::Error;
use db_tabula::ui::Ui;
use db_tabula::Result;

use super::util::*;

/// Arguments of `db-tabula convert`.
#[derive(clap::Args)]
pub(crate) struct ConvertArgs {
    /// Source dialect to parse: postgres (aliases: postgresql, pg), mysql,
    /// sqlite, mssql (alias: sqlserver), dbml, tabula (alias: tbl).
    #[arg(long)]
    pub(crate) from: String,
    /// Target dialect to emit (e.g. mysql, dbml, atlas, markdown,
    /// typescript). Accepts the same short aliases as `--from` (pg,
    /// sqlserver, tbl, …) plus per-target aliases (e.g. md, yml, ts, py, rs).
    #[arg(long)]
    pub(crate) to: String,
    /// Input file. Reads stdin when omitted.
    #[arg(short, long)]
    pub(crate) file: Option<PathBuf>,
    /// Write output here instead of stdout.
    #[arg(short, long)]
    pub(crate) output: Option<PathBuf>,
}

pub(crate) async fn run(args: ConvertArgs, ui: &Ui) -> Result<()> {
    let ConvertArgs {
        from,
        to,
        file,
        output,
    } = args;
    let input = read_input(&file)?;
    let (out, warnings) = convert_schema(&input, &from, &to)?;
    // Warnings are diagnostics → stderr; the converted schema is data.
    for w in &warnings {
        let line = match &w.location {
            Some(loc) if !loc.is_empty() => format!("{loc}: {}", w.message),
            _ => w.message.clone(),
        };
        match w.severity {
            core_wasm::ir::Severity::Info => ui.hint(line),
            _ => ui.warn(line),
        }
    }
    match &output {
        Some(path) => {
            write_file(path, out.as_bytes(), !out.is_empty())?;
            ui.success(format!("wrote {from} → {to} to {}", path.display()));
        }
        None => println!("{out}"),
    }
    Ok(())
}

/// Parse `input` in the `from` dialect and emit it in the `to` dialect,
/// returning the rendered output and any conversion warnings (parse- and
/// emit-time, in that order).
///
/// Dialect codes are those the schema engine understands. Input: `postgres`,
/// `mysql`, `sqlite`, `mssql`, `dbml`, `tabula`. Output: those plus `atlas`,
/// `json-schema`, `markdown`, `yaml`, and many language targets (`typescript`,
/// `go`, `python`, `rust`, `java`, `prisma`, …).
pub(crate) fn convert_schema(
    input: &str,
    from: &str,
    to: &str,
) -> Result<(String, Vec<core_wasm::ir::Warning>)> {
    let schema = core_wasm::parsers::dispatch(input, from)
        .map_err(|e| Error::config(format!("parse ({from}): {e}")))?;
    let (out, emit_warnings) = core_wasm::emitters::dispatch_with_warnings(&schema, to)
        .map_err(|e| Error::config(format!("emit ({to}): {e}")))?;
    let mut warnings = schema.warnings;
    warnings.extend(emit_warnings);
    Ok((out, warnings))
}

#[cfg(test)]
mod tests {
    use super::*;

    const PG: &str = "CREATE TABLE t (id BIGINT PRIMARY KEY, name VARCHAR(50) NOT NULL);";

    #[test]
    fn converts_postgres_to_mysql() {
        let (out, _w) = convert_schema(PG, "postgres", "mysql").unwrap();
        let lower = out.to_lowercase();
        assert!(lower.contains("create table"));
        assert!(lower.contains("name"));
    }

    #[test]
    fn converts_postgres_to_dbml() {
        let (out, _w) = convert_schema(PG, "postgres", "dbml").unwrap();
        assert!(out.to_lowercase().contains("table"));
    }

    #[test]
    fn rejects_unknown_source_dialect() {
        assert!(convert_schema(PG, "nope", "mysql").is_err());
    }

    #[test]
    fn rejects_unknown_target_dialect() {
        assert!(convert_schema(PG, "postgres", "nope").is_err());
    }
}
