//! `db-tabula repl` — Interactive SQL shell (psql-style): multi-line statements
//! ending in `;`, backslash commands (`\d`, `\dt`, `\x`, `\limit`, `\q` — see
//! `\?`), line editing and persistent history on a TTY. Runs on a single
//! connection, so `BEGIN`/`COMMIT` across inputs form a real transaction.

use std::io::IsTerminal;
use std::path::PathBuf;

use db_tabula::client::{AnyClient, DbClient};
use db_tabula::config::Config;
use db_tabula::conn::{self, redact_secrets, BuiltConnection};
use db_tabula::error::Error;
use db_tabula::model::Dialect;
use db_tabula::query;
use db_tabula::repl::{self, Meta};
use db_tabula::ui::Ui;
use db_tabula::{history, Result};

use super::args::*;
use super::util::*;

/// Arguments of `db-tabula repl`.
#[derive(clap::Args)]
pub(crate) struct ReplArgs {
    #[arg(short, long, default_value = "db-tabula.toml")]
    pub(crate) config: PathBuf,
    /// Open a saved connection instead of the config's source/sink.
    #[arg(short = 'C', long, conflicts_with_all = ["config", "on"])]
    pub(crate) connection: Option<String>,
    /// Which backend to open.
    #[arg(long, value_enum, default_value = "source")]
    pub(crate) on: OnArg,
    /// Max display columns per table column before truncating.
    #[arg(long, default_value_t = 40)]
    pub(crate) max_width: usize,
}

pub(crate) async fn run(args: ReplArgs, ui: &Ui) -> Result<()> {
    let ReplArgs {
        config,
        connection,
        on,
        max_width,
    } = args;
    // One pooled connection: statements share a session, so
    // transactions typed across inputs are real (see
    // `Connection::build_with_connections`).
    let (built, dialect, target) = match connection {
        Some(name) => {
            let conn = conn::get(&name)?;
            let dialect = conn.dialect();
            let auth = gcp_auth(conn.needs_gcp()).await?;
            let built = conn.build_with_connections(auth.as_ref(), 1).await?;
            (built, dialect, format!("conn:{name}"))
        }
        None => {
            let mut cfg = Config::from_path(&config)?;
            let target = format!("config:{}:{}", config.display(), on.label());
            match on {
                OnArg::Source => {
                    cfg.source.set_single_connection();
                    let auth = gcp_auth(cfg.source.needs_gcp()).await?;
                    (
                        BuiltConnection::direct(cfg.source.build(auth.as_ref()).await?),
                        cfg.source.dialect(),
                        target,
                    )
                }
                OnArg::Sink => {
                    cfg.sink.set_single_connection();
                    let auth = gcp_auth(cfg.sink.needs_gcp()).await?;
                    (
                        BuiltConnection::direct(cfg.sink.build(auth.as_ref()).await?),
                        cfg.sink.dialect(),
                        target,
                    )
                }
            }
        }
    };
    if let Some(w) = &built.warning {
        ui.warn(w.clone());
    }
    run_repl(&built.client, dialect, &target, max_width, ui).await
}

/// The interactive shell loop. On a TTY, rustyline supplies line editing
/// and persistent history (`~/.config/db-tabula/repl_history`); on a pipe
/// (scripts, tests) lines are read plainly from stdin so the shell is fully
/// scriptable. Statement errors print and the loop continues — only `\q`,
/// end-of-input, or a broken connection end the session.
pub(crate) async fn run_repl(
    client: &AnyClient,
    dialect: Dialect,
    target: &str,
    max_width: usize,
    ui: &Ui,
) -> Result<()> {
    let interactive = std::io::stdin().is_terminal();
    ui.note(format!(
        "connected to {} — type \\? for help, \\q to quit",
        client.name()
    ));

    let mut editor = if interactive {
        let ed = rustyline::DefaultEditor::new()
            .map_err(|e| Error::config(format!("terminal setup: {e}")))?;
        Some(ed)
    } else {
        None
    };
    let history_path = repl_history_path();
    if let (Some(ed), Some(path)) = (editor.as_mut(), history_path.as_ref()) {
        let _ = ed.load_history(path); // absent on first run — fine
    }

    let mut buffer = repl::SessionBuffer::default();
    let mut vertical = false;
    let mut limit: Option<usize> = None;
    let mut stdin_lines = String::new();

    loop {
        let prompt = if buffer.is_open() {
            "   ...> ".to_string()
        } else {
            format!("{}> ", dialect_prompt(dialect))
        };
        let line = match editor.as_mut() {
            Some(ed) => match ed.readline(&prompt) {
                Ok(line) => line,
                Err(rustyline::error::ReadlineError::Interrupted) => {
                    // Ctrl-C: drop the open statement, keep the session.
                    buffer.clear();
                    continue;
                }
                Err(rustyline::error::ReadlineError::Eof) => break,
                Err(e) => return Err(Error::config(format!("read error: {e}"))),
            },
            None => {
                stdin_lines.clear();
                match std::io::stdin().read_line(&mut stdin_lines) {
                    Ok(0) => break, // EOF
                    Ok(_) => stdin_lines.trim_end_matches(['\r', '\n']).to_string(),
                    Err(e) => return Err(Error::config(format!("stdin: {e}"))),
                }
            }
        };

        match buffer.feed(&line, dialect) {
            repl::Input::Pending => {}
            repl::Input::BadMeta(msg) => ui.warn(msg),
            repl::Input::Meta(meta) => {
                if let Some(ed) = editor.as_mut() {
                    let _ = ed.add_history_entry(&line);
                }
                match meta {
                    Meta::Quit => break,
                    Meta::Help => println!("{}", repl::HELP),
                    Meta::ToggleVertical => {
                        vertical = !vertical;
                        ui.note(if vertical {
                            "vertical output on"
                        } else {
                            "vertical output off"
                        });
                    }
                    Meta::Limit(n) => {
                        limit = n;
                        match n {
                            Some(n) => ui.note(format!("fetch limit {n}")),
                            None => ui.note("fetch limit off"),
                        }
                    }
                    Meta::Tables { counts } => match run_repl_tables(client, counts, ui).await {
                        Ok(()) => {}
                        Err(e) => ui.error(redact_secrets(&e.to_string())),
                    },
                    Meta::Describe(table) => match run_repl_describe(client, &table).await {
                        Ok(text) => print!("{text}"),
                        Err(e) => ui.error(redact_secrets(&e.to_string())),
                    },
                }
            }
            repl::Input::Execute(sql) => {
                if let Some(ed) = editor.as_mut() {
                    let _ = ed.add_history_entry(sql.trim());
                }
                let format = if vertical {
                    FormatArg::Vertical
                } else {
                    FormatArg::Table
                };
                let started = std::time::Instant::now();
                let result = run_statements(client, &sql, dialect, limit, format, true).await;
                let elapsed = started.elapsed();
                history::append(&history::Entry {
                    sql: sql.clone(),
                    target: target.to_string(),
                    ok: result.is_ok(),
                    rows: result
                        .as_ref()
                        .ok()
                        .map(|rs| rs.iter().map(|r| r.rows.len() as u64).sum()),
                    duration_ms: elapsed.as_millis() as u64,
                    at: history::now_stamp(),
                });
                match result {
                    Ok(results) => {
                        for (i, r) in results.iter().enumerate() {
                            if i > 0 {
                                println!();
                            }
                            match query::render(
                                &r.rows,
                                format.into(),
                                ui.color_enabled(),
                                max_width,
                            ) {
                                Ok(out) => print!("{out}"),
                                Err(e) => ui.error(redact_secrets(&e.to_string())),
                            }
                            let timing = format_elapsed(r.elapsed);
                            let n = r.rows.len();
                            if r.limited {
                                ui.note(format!(
                                    "showing first {n} row(s) (\\limit reached) in {timing}"
                                ));
                            } else if n == 0 {
                                ui.note(format!("ok in {timing}"));
                            } else {
                                ui.note(format!("{n} row(s) in {timing}"));
                            }
                        }
                    }
                    // Errors keep the session alive — that is the point of a
                    // shell.
                    Err(e) => ui.error(redact_secrets(&e.to_string())),
                }
            }
        }
    }

    if let (Some(ed), Some(path)) = (editor.as_mut(), history_path.as_ref()) {
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = ed.save_history(path);
    }
    Ok(())
}

/// Short prompt label per dialect (`sqlite> `, `pg> `, …).
pub(crate) fn dialect_prompt(dialect: Dialect) -> &'static str {
    match dialect {
        Dialect::Postgres => "pg",
        Dialect::MySql => "mysql",
        Dialect::Sqlite => "sqlite",
        Dialect::SqlServer => "mssql",
        Dialect::BigQuery => "bq",
        Dialect::Spanner => "spanner",
    }
}

/// Where the REPL's readline history lives (`None` when no config dir can
/// be resolved — history is then session-only).
pub(crate) fn repl_history_path() -> Option<PathBuf> {
    db_tabula::paths::config_file("repl_history")
}

/// `\dt` / `\dt+` inside the shell.
pub(crate) async fn run_repl_tables(client: &AnyClient, counts: bool, ui: &Ui) -> Result<()> {
    let tables = client.list_tables().await?;
    if counts {
        let rows = count_tables(client, &tables).await;
        let out = db_tabula::table::render(
            &["table".to_string(), "rows".to_string()],
            &rows,
            &db_tabula::table::TableOptions {
                color: ui.color_enabled(),
                max_col_width: 80,
            },
        );
        print!("{out}");
    } else {
        for t in &tables {
            match &t.schema {
                Some(schema) => println!("{schema}.{}", t.name),
                None => println!("{}", t.name),
            }
        }
    }
    ui.note(format!("{} table(s)", tables.len()));
    Ok(())
}

/// `\d NAME` inside the shell: columns + indexes + foreign keys.
pub(crate) async fn run_repl_describe(client: &AnyClient, table: &str) -> Result<String> {
    let schema = client.read_schema(table).await?;
    let mut out = format!("{schema}\n");
    match client.table_details(table).await {
        Ok(details) => {
            if !details.is_empty() {
                out.push_str(&details.to_string());
            }
        }
        Err(Error::Unsupported { .. }) => {}
        Err(e) => return Err(e),
    }
    Ok(out)
}
