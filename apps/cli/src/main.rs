//! `db-tabula` CLI.

use std::process::ExitCode;

use clap::{ArgAction, CommandFactory, FromArgMatches, Parser};

use db_tabula::conn::redact_secrets;
use db_tabula::ui::Ui;

mod cmd;

use cmd::Command;

const AFTER_HELP: &str = "Examples:
  db-tabula check                          verify connectivity + sink readiness
  db-tabula diff                           show schema drift vs the [schema] design
  db-tabula migrate --dry-run              preview the migration plan
  db-tabula sync --prune                   sync, deleting rows absent from source
  db-tabula tables                         list tables on the sink
  db-tabula explain \"SELECT * FROM Users\"  show the source's execution plan
  db-tabula query --limit 50 \"SELECT *\"    run SQL, keep the first 50 rows
  db-tabula repl -C warehouse              interactive SQL shell (\\? for help)
  db-tabula history --grep users           recorded query runs, newest first
  db-tabula sqlgen insert --table Users    INSERT template from the live design
  db-tabula csv -f data.csv --pretty       CSV → formatted UPSERT SQL
  db-tabula export -t Users -o users.csv   dump a table to CSV
  db-tabula format -f dump.sql             pretty-print SQL
  db-tabula convert --from pg --to dbml -f schema.sql   convert a schema's dialect
  db-tabula lint -f schema.sql --strict    review a schema against design rules
  db-tabula schemadiff old.sql new.sql     migration SQL between two schema files
  db-tabula analyze -f slow.log --schema schema.sql   digest a query log, suggest indexes
  db-tabula relations -C prod --verify     undeclared references, checked against the data
  db-tabula mcp                            MCP server on stdio for AI assistants (docs/mcp.md)
  db-tabula conn add warehouse --type postgres --url postgres://u:p@10.0.0.5/db \\
    --group Production --ssh-hop ada@bastion.example.com --ssh-key ~/.ssh/id_ed25519 --test
                                            add a connection tunneled through a bastion, testing first
  db-tabula conn add scratch --type sqlite --path ./data/scratch.db
                                            add a local SQLite file (no url, no credentials)
  db-tabula conn add edge --type d1 --account-id <ACCOUNT_ID> --database <DATABASE_ID> --test
                                            add a Cloudflare D1 database ($CLOUDFLARE_API_TOKEN)
  db-tabula conn test warehouse            verify a saved connection (through its tunnel, if any)

Docs: https://github.com/ynaoak/db-tabula";

/// db-tabula — a database design + client toolkit.
///
/// Introspect schemas, plan/apply migrations, run differential syncs, and move
/// data between BigQuery, Spanner, PostgreSQL, MySQL, and SQL Server. Most
/// commands read a TOML config (default `db-tabula.toml`); `csv` and `format`
/// also work fully offline.
#[derive(Parser)]
#[command(
    name = "db-tabula",
    version,
    about,
    long_about = None,
    after_help = AFTER_HELP,
    propagate_version = true
)]
struct Cli {
    #[command(subcommand)]
    command: Command,

    /// Increase log verbosity (-v info, -vv debug, -vvv trace).
    #[arg(short, long, action = ArgAction::Count, global = true)]
    verbose: u8,

    /// Silence logs except errors.
    #[arg(short, long, global = true, conflicts_with = "verbose")]
    quiet: bool,

    /// Disable colored output.
    #[arg(long, global = true)]
    no_color: bool,
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    // Parsed via raw `ArgMatches` (rather than the simpler `Cli::parse()`)
    // so `conn add` can recover the exact command-line order of its
    // interleaved `--ssh-hop`/`--ssh-key`/`--ssh-password` flags — see
    // `resolve_ssh_hops`, which needs `ArgMatches::indices_of`.
    let matches = Cli::command().get_matches();
    let cli = match Cli::from_arg_matches(&matches) {
        Ok(cli) => cli,
        Err(e) => e.exit(),
    };
    init_tracing(cli.verbose, cli.quiet);
    let ui = Ui::new(cli.no_color);

    match cmd::run(cli.command, &matches, &ui).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            // Safety net: scrub any credential that a backend error might embed
            // (e.g. a driver error echoing back the connection string) before it
            // ever reaches the terminal.
            ui.error(redact_secrets(&e.to_string()));
            ExitCode::FAILURE
        }
    }
}

/// Configure logging from `-v`/`-q` (or `RUST_LOG`). Logs go to stderr without
/// timestamps/targets so stdout stays clean for data.
fn init_tracing(verbose: u8, quiet: bool) {
    use tracing_subscriber::EnvFilter;
    let level = if quiet {
        "error"
    } else {
        match verbose {
            0 => "warn",
            1 => "info",
            2 => "debug",
            _ => "trace",
        }
    };
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new(format!("warn,db_tabula={level}")));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .with_target(false)
        .without_time()
        .init();
}

#[cfg(test)]
mod tests {
    /// Validates the whole clap definition — unique short options across global
    /// and subcommand args, valid arg relationships, etc. Catches mistakes like
    /// a subcommand reusing the global `-q` short flag.
    #[test]
    fn cli_definition_is_valid() {
        use clap::CommandFactory;
        super::Cli::command().debug_assert();
    }
}
