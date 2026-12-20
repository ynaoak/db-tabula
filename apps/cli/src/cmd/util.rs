//! Helpers several commands share.

use std::io::{IsTerminal, Read, Write};
use std::path::PathBuf;

use db_tabula::auth::TokenSource;
use db_tabula::client::{AnyClient, DbClient};
use db_tabula::conn::{self, Connection};
use db_tabula::error::Error;
use db_tabula::model::{Dialect, Row};
use db_tabula::query;
use db_tabula::sqlsplit;
use db_tabula::{introspect, Result};

use super::args::*;

/// Read a whole input from `file`, or from stdin when it is `None`.
pub(crate) fn read_input(file: &Option<PathBuf>) -> Result<String> {
    match file {
        Some(path) => std::fs::read_to_string(path)
            .map_err(|e| Error::config(format!("cannot read {}: {e}", path.display()))),
        None => {
            let mut s = String::new();
            std::io::stdin().read_to_string(&mut s)?;
            Ok(s)
        }
    }
}

/// `conn add`'s Cloudflare-only arguments, kept together so they do not
/// lengthen every other backend's argument list.
pub(crate) struct D1Args {
    pub(crate) account_id: Option<String>,
    pub(crate) api_token: Option<String>,
}

/// Assemble a [`Connection`] from `conn add`'s backend-selection arguments,
/// validating that the fields required by the chosen backend are present.
#[allow(clippy::too_many_arguments)]
pub(crate) fn build_connection(
    kind: ConnType,
    url: Option<String>,
    path: Option<PathBuf>,
    project_id: Option<String>,
    instance: Option<String>,
    database: Option<String>,
    d1: D1Args,
    location: Option<String>,
) -> Result<Connection> {
    let need_url = || {
        url.clone()
            .ok_or_else(|| Error::config("`--url` is required for this backend"))
    };
    let need = |opt: Option<String>, flag: &str| {
        opt.ok_or_else(|| Error::config(format!("`--{flag}` is required for this backend")))
    };
    Ok(match kind {
        ConnType::Postgres => Connection::Postgres { url: need_url()? },
        ConnType::Mysql => Connection::Mysql { url: need_url()? },
        ConnType::Sqlserver => Connection::Sqlserver { url: need_url()? },
        ConnType::Sqlite => Connection::Sqlite {
            path: path
                .ok_or_else(|| Error::config("`--path` is required for the sqlite backend"))?
                .to_string_lossy()
                .into_owned(),
        },
        ConnType::Bigquery => Connection::Bigquery {
            project_id: need(project_id, "project-id")?,
            location,
        },
        ConnType::Spanner => Connection::Spanner {
            project_id: need(project_id, "project-id")?,
            instance: need(instance, "instance")?,
            database: need(database, "database")?,
        },
        ConnType::D1 => Connection::D1 {
            account_id: need(d1.account_id, "account-id")?,
            database_id: need(database, "database")?,
            api_token: d1.api_token,
        },
    })
}

/// Resolve one side of a `schemadiff` into a schema: either a file parsed in
/// the `from` dialect, or a live database introspected in its own.
///
/// A live side brings its own dialect, which is what lets the two sides be
/// different engines — the diff runs on the IR, where "varchar(255) in MySQL"
/// and "character varying(255) in PostgreSQL" are the same thing. Diffing a
/// SQLite development database against a PostgreSQL production one is the
/// case that motivated this, and it is not expressible in a tool that
/// compares DDL text.
/// Read one side of a two-schema diff, from a file or a live connection.
///
/// A live side has its ledger table removed. Without that, diffing a database
/// managed by `migration apply` against one that is not — the usual
/// staging-versus-production case — emits `DROP TABLE db_tabula_migrations`
/// into the migration SQL, which deletes the record of everything applied. A
/// *file* side is left alone: if a design file declares that table, that is
/// the author's business.
pub(crate) async fn schema_side(
    file: Option<&std::path::Path>,
    connection: Option<&str>,
    from: &str,
    side: &str,
) -> Result<core_wasm::ir::Schema> {
    match (file, connection) {
        (Some(_), Some(_)) => Err(Error::config(format!(
            "give the {side} side as a file or as --{side}-conn, not both"
        ))),
        (None, None) => Err(Error::config(format!(
            "the {side} side needs a file or --{side}-conn"
        ))),
        (None, Some(name)) => {
            let conn = conn::get(name)?;
            let auth = gcp_auth(conn.needs_gcp()).await?;
            let built = conn.build(auth.as_ref()).await?;
            let mut schema = introspect::schema(&built.client).await?;
            db_tabula::migration::hide_ledger(&mut schema, db_tabula::migration::DEFAULT_TABLE);
            Ok(schema)
        }
        (Some(path), None) => {
            let input = std::fs::read_to_string(path)
                .map_err(|e| Error::config(format!("cannot read {}: {e}", path.display())))?;
            core_wasm::parsers::dispatch(&input, from)
                .map_err(|e| Error::config(format!("parse {side} schema ({from}): {e}")))
        }
    }
}

/// Resolve the `query` command's SQL from its positional argument or
/// `--file` (`-` = stdin). Exactly one source must be given. A UTF-8 BOM —
/// which editors on Windows commonly prepend, and which several drivers
/// reject as a syntax error at position 1 — is stripped, and blank input is
/// rejected here with a clear message instead of as a backend parse error.
pub(crate) fn read_sql_input(sql: Option<String>, file: Option<PathBuf>) -> Result<String> {
    let text = match (sql, file) {
        (Some(s), None) => s,
        (None, Some(path)) => {
            if path.as_os_str() == "-" {
                let mut buf = String::new();
                std::io::stdin()
                    .read_to_string(&mut buf)
                    .map_err(|e| Error::config(format!("reading SQL from stdin: {e}")))?;
                buf
            } else {
                std::fs::read_to_string(&path)
                    .map_err(|e| Error::config(format!("reading {}: {e}", path.display())))?
            }
        }
        (None, None) => {
            return Err(Error::config(
                "no SQL given — pass it as an argument, or `--file <path>` (`-` = stdin)",
            ))
        }
        // clap's conflicts_with makes this unreachable from the CLI.
        (Some(_), Some(_)) => {
            return Err(Error::config(
                "pass SQL as an argument or via --file, not both",
            ))
        }
    };
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text).to_string();
    if text.trim().is_empty() {
        return Err(Error::config("the SQL input is empty"));
    }
    Ok(text)
}

/// What a `query` run produced: executed statements, a preview that reported a
/// row count and wrote nothing, or a script applied as one transaction.
pub(crate) enum PreviewOrRun {
    /// `(rows that would be affected, statements previewed)`.
    Preview(u64, usize),
    Run(Vec<StmtResult>),
    /// `--atomic`: this many statements applied together.
    Atomic(usize),
}

/// One statement's outcome within a `query` run.
pub(crate) struct StmtResult {
    pub(crate) rows: Vec<Row>,
    /// True when `--limit` cut this statement's fetch short.
    pub(crate) limited: bool,
    pub(crate) elapsed: std::time::Duration,
}

/// Split `sql` into statements for `dialect` and run them in order,
/// returning one [`StmtResult`] per statement — psql-style batch execution,
/// so `query -f schema.sql` behaves identically on every backend instead of
/// depending on how each driver happens to treat a multi-statement string.
///
/// Guards, in order of what they protect:
/// - **Transaction control is refused in batches.** Statements run through a
///   connection pool, so `BEGIN` and its `COMMIT` may land on different
///   connections — the script would run *without* the transaction it asked
///   for. Failing loudly beats silently dropping atomicity.
/// - **Machine formats need a single statement.** Concatenated JSON
///   documents or CSV tables are not valid output for a pipe.
/// - **An error stops the batch** at the failing statement, and the message
///   says how many statements had already run (there is no transaction to
///   roll them back).
pub(crate) async fn run_statements(
    client: &AnyClient,
    sql: &str,
    dialect: Dialect,
    limit: Option<usize>,
    format: FormatArg,
    allow_txn: bool,
) -> Result<Vec<StmtResult>> {
    let statements = sqlsplit::split_statements(sql, dialect);
    if statements.is_empty() {
        return Err(Error::config(
            "the SQL input contains no statements (comments only?)",
        ));
    }
    if statements.len() > 1 {
        if matches!(format, FormatArg::Csv | FormatArg::Json) {
            return Err(Error::config(format!(
                "the input has {} statements, but CSV/JSON output needs exactly one \
                 (concatenated documents would not parse) — run them separately or \
                 use the table/vertical format",
                statements.len()
            )));
        }
        // The REPL runs on a single connection, where a multi-statement
        // transaction is genuinely one session — the pool-split hazard this
        // guard protects against does not exist there.
        if let Some(txn) = (!allow_txn)
            .then(|| {
                statements
                    .iter()
                    .find(|s| sqlsplit::is_transaction_control(s))
            })
            .flatten()
        {
            return Err(Error::config(format!(
                "the script contains transaction control (`{}`) — batch statements run \
                 on pooled connections, where BEGIN and COMMIT may land on different \
                 connections and the transaction would silently not exist. Remove the \
                 transaction statements (each statement auto-commits), or run the \
                 script with the database's own client",
                txn.split_whitespace().next().unwrap_or("BEGIN")
            )));
        }
    }
    let total = statements.len();
    let mut results = Vec::with_capacity(total);
    for (i, stmt) in statements.iter().enumerate() {
        let started = std::time::Instant::now();
        match query::fetch_rows(client, stmt, limit).await {
            Ok((rows, limited)) => results.push(StmtResult {
                rows,
                limited,
                elapsed: started.elapsed(),
            }),
            Err(e) => {
                if total == 1 {
                    return Err(e);
                }
                let ran = match i {
                    0 => "no earlier statement had run".to_string(),
                    1 => "statement 1 had already run and was not rolled back \
                          (no transaction was open)"
                        .to_string(),
                    n => format!(
                        "statements 1-{n} had already run and were not rolled back \
                         (no transaction was open)"
                    ),
                };
                return Err(Error::config(format!(
                    "statement {} of {total} failed: {e} — {ran}",
                    i + 1
                )));
            }
        }
    }
    Ok(results)
}

/// Count each table's rows for `tables --counts`, returning `[name, count]`
/// display rows. A table that cannot be counted (dropped mid-listing, no
/// SELECT permission) shows `?` and the run continues — one bad table must
/// not take down the whole listing.
pub(crate) async fn count_tables(
    client: &AnyClient,
    tables: &[db_tabula::client::TableInfo],
) -> Vec<Vec<String>> {
    let dialect = client.dialect();
    let mut out = Vec::with_capacity(tables.len());
    for t in tables {
        let qualified = match &t.schema {
            Some(schema) => format!(
                "{}.{}",
                dialect.quote_ident(schema),
                dialect.quote_ident(&t.name)
            ),
            None => dialect.quote_ident(&t.name),
        };
        let display = match &t.schema {
            Some(schema) => format!("{schema}.{}", t.name),
            None => t.name.clone(),
        };
        let count = match client
            .query(&format!("SELECT COUNT(*) AS c FROM {qualified}"))
            .await
        {
            Ok(rows) => rows
                .first()
                .and_then(|r| r.get("c").or_else(|| r.get("C")))
                .map(|v| match v {
                    db_tabula::model::Value::Int64(n) => n.to_string(),
                    other => format!("{other:?}"),
                })
                .unwrap_or_else(|| "?".to_string()),
            Err(_) => "?".to_string(),
        };
        out.push(vec![display, count]);
    }
    out
}

/// Render an elapsed duration the way a human scans it: millisecond
/// precision under a second, two decimals of seconds above.
pub(crate) fn format_elapsed(d: std::time::Duration) -> String {
    let ms = d.as_millis();
    if ms < 1000 {
        format!("{ms} ms")
    } else {
        format!("{:.2} s", d.as_secs_f64())
    }
}

/// Confirm a destructive/irreversible action before proceeding.
///
/// - `assume_yes` (a `--yes` flag) skips the prompt and proceeds immediately.
/// - Otherwise, if stderr is a TTY, `prompt` is written to stderr and one line
///   is read from stdin; only `y`/`Y` proceeds.
/// - Otherwise (non-interactive and no `--yes`), this returns an error rather
///   than guessing — the caller must pass `--yes` (or `--dry-run`, where
///   applicable) to run unattended.
pub(crate) fn confirm(assume_yes: bool, prompt: &str) -> Result<()> {
    if assume_yes {
        return Ok(());
    }
    if !std::io::stderr().is_terminal() {
        return Err(Error::config(
            "refusing to proceed without confirmation in a non-interactive session; pass \
             `--yes` to proceed or `--dry-run` to preview",
        ));
    }
    eprint!("{prompt}");
    std::io::stderr().flush().ok();
    let mut line = String::new();
    std::io::stdin().read_line(&mut line)?;
    match line.trim() {
        "y" | "Y" => Ok(()),
        _ => Err(Error::config("aborted: confirmation declined")),
    }
}

/// Write `bytes` to `path`, appending a trailing newline when `newline`.
pub(crate) fn write_file(path: &std::path::Path, bytes: &[u8], newline: bool) -> Result<()> {
    let mut f = std::fs::File::create(path)
        .map_err(|e| Error::config(format!("cannot write {}: {e}", path.display())))?;
    f.write_all(bytes)?;
    if newline {
        f.write_all(b"\n")?;
    }
    Ok(())
}

/// Discover Google Cloud credentials only when a GCP backend is configured.
pub(crate) async fn gcp_auth(needed: bool) -> Result<Option<TokenSource>> {
    if needed {
        Ok(Some(TokenSource::discover().await?))
    } else {
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_sql_input_requires_exactly_one_source() {
        assert!(read_sql_input(None, None).is_err());
        assert!(read_sql_input(Some("SELECT 1".into()), Some("x.sql".into())).is_err());
        assert_eq!(
            read_sql_input(Some("SELECT 1".into()), None).unwrap(),
            "SELECT 1"
        );
    }

    #[test]
    fn read_sql_input_strips_bom_and_rejects_blank() {
        // A BOM'd file (Windows editors) must not reach the driver as a
        // syntax error at position 1.
        assert_eq!(
            read_sql_input(Some("\u{feff}SELECT 1".into()), None).unwrap(),
            "SELECT 1"
        );
        assert!(read_sql_input(Some("   \n\t ".into()), None).is_err());
        // A BOM alone is blank too.
        assert!(read_sql_input(Some("\u{feff}".into()), None).is_err());
    }

    #[test]
    fn read_sql_input_reads_a_file() {
        let path =
            std::env::temp_dir().join(format!("db-tabula-sql-input-{}.sql", std::process::id()));
        std::fs::write(&path, "\u{feff}SELECT 42\n").unwrap();
        let sql = read_sql_input(None, Some(path.clone())).unwrap();
        assert_eq!(sql, "SELECT 42\n");
        let _ = std::fs::remove_file(&path);
        // Missing file -> clear config error, not a panic.
        assert!(read_sql_input(None, Some("/nonexistent/x.sql".into())).is_err());
    }

    #[test]
    fn format_elapsed_switches_units_at_one_second() {
        use std::time::Duration;
        assert_eq!(format_elapsed(Duration::from_millis(7)), "7 ms");
        assert_eq!(format_elapsed(Duration::from_millis(999)), "999 ms");
        assert_eq!(format_elapsed(Duration::from_millis(1499)), "1.50 s");
    }

    #[test]
    fn confirm_skips_prompt_when_assume_yes() {
        // No stdin/TTY needed at all in this branch.
        assert!(confirm(true, "Proceed? [y/N] ").is_ok());
    }

    #[test]
    fn confirm_errors_when_noninteractive_and_not_assumed() {
        // Test processes run with stderr piped (not a TTY), so this
        // deterministically exercises the non-interactive-refusal branch.
        let err = confirm(false, "Proceed? [y/N] ").unwrap_err();
        assert!(err.to_string().contains("--yes"));
    }
}
