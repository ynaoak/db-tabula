//! The subcommands: one module per command, holding its arguments and what
//! it does. `Command` lists them for clap; [`run`] dispatches.

use clap::Subcommand;
use db_tabula::ui::Ui;
use db_tabula::Result;

pub(crate) mod args;
pub(crate) mod util;

pub(crate) mod analyze;
pub(crate) mod check;
pub(crate) mod conn;
pub(crate) mod convert;
pub(crate) mod csv;
pub(crate) mod diff;
pub(crate) mod docs;
pub(crate) mod drift;
pub(crate) mod explain;
pub(crate) mod export;
pub(crate) mod format;
pub(crate) mod history;
pub(crate) mod lint;
pub(crate) mod mcp;
pub(crate) mod migrate;
pub(crate) mod migration;
pub(crate) mod query;
pub(crate) mod relations;
pub(crate) mod repl;
pub(crate) mod schema;
pub(crate) mod schemadiff;
pub(crate) mod seed;
pub(crate) mod sqlgen;
pub(crate) mod sync;
pub(crate) mod tables;

#[derive(Subcommand)]
pub(crate) enum Command {
    /// Introspect the sink table's design (columns, types, key).
    Schema(schema::SchemaArgs),

    /// Plan (and optionally apply) DDL to bring the sink table up to the
    /// `[schema]` design declared in config.
    Migrate(migrate::MigrateArgs),

    /// Run a sync defined by a config file.
    Sync(sync::SyncArgs),

    /// Preflight: verify source/sink connectivity and that the sink table is
    /// ready for a sync. Exits non-zero if any check fails.
    Check(check::CheckArgs),

    /// Report schema drift between the declared `[schema]` design and the live
    /// sink table. Exits non-zero if they differ.
    Diff(diff::DiffArgs),

    /// Run a SQL query and print the result set as a table (or vertical
    /// records, CSV, JSON).
    Query(query::QueryArgs),

    /// Interactive SQL shell (psql-style): multi-line statements ending in
    /// `;`, backslash commands (`\d`, `\dt`, `\x`, `\limit`, `\q` — see
    /// `\?`), line editing and persistent history on a TTY. Runs on a
    /// single connection, so `BEGIN`/`COMMIT` across inputs form a real
    /// transaction.
    Repl(repl::ReplArgs),

    /// List the tables visible to a backend, one per line (`schema.name` when
    /// the backend has a schema/dataset namespace).
    Tables(tables::TablesArgs),

    /// Show the database's execution plan for a SQL statement (a single
    /// statement only — see the command's error if you pass more than one).
    Explain(explain::ExplainArgs),

    /// Generate INSERT/UPSERT SQL from a CSV file, typed by the table design.
    ///
    /// The design comes from the `[schema]` section (offline) or, if absent, by
    /// introspecting the sink table. The dialect defaults to the sink's.
    Csv(csv::CsvArgs),

    /// Export a query/table from the source to CSV, TSV, or JSON Lines
    /// (streamed — a huge table is never buffered in memory).
    Export(export::ExportArgs),

    /// Generate a browsable static documentation site for a schema.
    ///
    /// One page per table, an index that lists them, and the ER diagram as an
    /// SVG whose boxes link to the pages. No JavaScript and no build step: the
    /// output can be committed, opened from a `file://` URL, or dropped on any
    /// static host.
    Docs(docs::DocsArgs),

    /// Generate referentially-valid seed data from a schema.
    ///
    /// Walks the foreign keys, inserts parents before children, and draws every
    /// child's key from the values its parent actually received — so the output
    /// applies to an empty database with the constraints on. Deterministic: the
    /// same schema and `--seed` produce the same rows.
    Seed(seed::SeedArgs),

    /// Versioned migrations: an ordered directory of SQL files plus a ledger
    /// table recording which of them this database has run.
    ///
    /// The reviewable counterpart to `migrate`. Where `migrate` recomputes a
    /// plan from the live database every time, these files are written once,
    /// committed, and reviewed as code — a diff of the directory is exactly
    /// what will execute.
    Migration {
        #[command(subcommand)]
        action: migration::MigrationAction,
    },

    /// Manage saved connection profiles (named backends you can target with
    /// `-C/--connection`, stored in ~/.config/db-tabula/connections.toml).
    Conn {
        // Boxed: `conn add` carries far more flags than any other command
        // (see `ConnAction`), which would otherwise size every `Command`.
        #[command(subcommand)]
        action: Box<conn::ConnAction>,
    },

    /// Convert a schema between dialects: parse SQL/DBML/Tabula DSL and re-emit
    /// it as another SQL dialect, DBML, Atlas HCL, docs, or source code.
    ///
    /// Offline — no database or config needed. Input dialects: postgres, mysql,
    /// sqlite, mssql, dbml, tabula. Output dialects: those plus atlas,
    /// json-schema, markdown, yaml, and language targets (typescript, go,
    /// python, rust, java, prisma, …).
    Convert(convert::ConvertArgs),

    /// Pretty-print SQL read from a file (or stdin) to stdout (or a file).
    Format(format::FormatArgs),

    /// Review a schema against design rules (naming, keys, indexing, …) and
    /// report findings.
    ///
    /// Reads a file or stdin, or introspects a live database with
    /// `-C <connection>` — the same rules either way, so a design and the
    /// server it was meant to produce can be held to one standard.
    ///
    /// Exits non-zero when any Error-severity finding is present (add
    /// `--strict` to fail on warnings too), so it slots into CI.
    Lint(lint::LintArgs),

    /// Find relationships a schema implies but never declares.
    ///
    /// `orders.customer_id` with no foreign key is the usual shape: the
    /// constraint was dropped for a bulk load, or the ORM keeps it in code.
    /// Candidates come from column names (read against the schema's own
    /// naming convention), types, and keys, each with a confidence and the
    /// evidence for it.
    ///
    /// With `-C <connection> --verify`, each candidate is also checked against
    /// the data: whether every non-null value has a match in the target. That
    /// separates references that could be declared today from ones the data
    /// already contradicts.
    ///
    /// `--hints` prints accepted candidates as `-- @ref` lines; appended to a
    /// SQL schema file they record the references as unenforced foreign keys,
    /// which the diagram, docs and code generation then use.
    ///
    /// `--discover` goes further than names can: it searches the data for
    /// columns whose every value exists in some table's key — which is how a
    /// role name like `manager_id → employees.id` shows up. Each table's
    /// columns are summarised in one query, impossible pairs are pruned on
    /// types, counts and ranges, and the rest are checked one query each, up
    /// to `--max-checks`.
    Relations(relations::RelationsArgs),

    /// Report whether a live database still matches its schema design, and
    /// exit non-zero when it does not.
    ///
    /// The design comes from the connection's `schema_file`
    /// (`conn add --schema-file …`) unless `--design` overrides it, so the
    /// everyday form is one word: `db-tabula drift -C prod`. That makes it a
    /// CI gate — the check that a deployed database has not diverged from the
    /// schema in the repository.
    ///
    /// The migration SQL that would close the gap goes to stdout, so a drift
    /// report doubles as the fix.
    Drift(drift::DriftArgs),

    /// Diff two schemas (old → new) and print the migration SQL to stdout.
    ///
    /// Either side can be a file or a **live database**
    /// (`--old-conn`/`--new-conn`), so this covers "what has my design not
    /// applied yet" and "how does staging differ from production" with the
    /// same command. Because both sides become the same IR, the two databases
    /// need not even be the same engine — a SQLite development database and a
    /// PostgreSQL production one diff against each other.
    ///
    /// An operation summary and destructive-change warnings go to stderr, so
    /// `schemadiff old.sql new.sql > migrate.sql` stays pure SQL.
    Schemadiff(schemadiff::SchemadiffArgs),

    /// Generate a SQL template (SELECT / INSERT / UPDATE / DELETE / COUNT)
    /// from a live table's introspected design.
    ///
    /// UPDATE/DELETE templates key their WHERE clause on the primary key; a
    /// table without one gets `WHERE /* add a condition! */`, never an
    /// unguarded statement.
    Sqlgen(sqlgen::SqlgenArgs),

    /// Show the recorded query history (newest first), shared with the
    /// desktop app's History panel (`~/.config/db-tabula/query_history.jsonl`).
    History(history::HistoryArgs),

    /// Digest a SQL query log (MySQL slow log / PostgreSQL log / plain SQL)
    /// into query classes ranked by total time, like `pt-query-digest`.
    ///
    /// Offline — no database or config needed. With `--schema`, the digest is
    /// also matched against that schema to suggest missing indexes and flag
    /// unused ones. `--format json` emits `{ digest, indexCheck }` for tooling.
    Analyze(analyze::AnalyzeArgs),

    /// Serve db-tabula's schema tools to an AI assistant over the Model
    /// Context Protocol (stdio transport).
    ///
    /// For MCP clients such as Claude Code or Claude Desktop, which launch the
    /// server themselves — e.g. `claude mcp add db-tabula -- db-tabula mcp`.
    /// JSON-RPC messages are read line by line from stdin and answered on
    /// stdout; logs go to stderr. Offline and stateless: the tools parse,
    /// convert, lint and diff the schema text they are given, and never touch
    /// a database. See docs/mcp.md.
    Mcp(mcp::McpArgs),
}

pub(crate) async fn run(command: Command, matches: &clap::ArgMatches, ui: &Ui) -> Result<()> {
    match command {
        Command::Schema(args) => schema::run(args).await,
        Command::Migrate(args) => migrate::run(args, ui).await,
        Command::Sync(args) => sync::run(args, ui).await,
        Command::Check(args) => check::run(args, ui).await,
        Command::Diff(args) => diff::run(args, ui).await,
        Command::Query(args) => query::run(args, ui).await,
        Command::Repl(args) => repl::run(args, ui).await,
        Command::Tables(args) => tables::run(args, ui).await,
        Command::Explain(args) => explain::run(args).await,
        Command::Csv(args) => csv::run(args, ui).await,
        Command::Export(args) => export::run(args, ui).await,
        Command::Docs(args) => docs::run(args, ui).await,
        Command::Seed(args) => seed::run(args, ui).await,
        Command::Migration { action } => migration::run_migration(action, ui).await,
        Command::Conn { action } => conn::run_conn(*action, matches, ui).await,
        Command::Convert(args) => convert::run(args, ui).await,
        Command::Format(args) => format::run(args, ui).await,
        Command::Lint(args) => lint::run(args, ui).await,
        Command::Relations(args) => relations::run(args, ui).await,
        Command::Drift(args) => drift::run(args, ui).await,
        Command::Schemadiff(args) => schemadiff::run(args, ui).await,
        Command::Sqlgen(args) => sqlgen::run(args).await,
        Command::History(args) => history::run(args, ui).await,
        Command::Analyze(args) => analyze::run(args, ui).await,
        Command::Mcp(args) => mcp::run(args).await,
    }
}
