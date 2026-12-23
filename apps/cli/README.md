# db-tabula

A database **design** + **client** toolkit, with differential sync and
migrations built on top. Sync runs across **BigQuery**, **Spanner**,
**PostgreSQL**, **MySQL**, **SQL Server**, **SQLite**, and **Cloudflare D1** in any source → sink
combination.

📖 **Website** (GitHub Pages-ready, in [`docs/`](docs/)): landing
([`docs/index.html`](docs/index.html)), features
([`docs/features.html`](docs/features.html)), and documentation
([`docs/docs.html`](docs/docs.html)).

Two pillars:

- **DB design** (`model`) — backend-neutral table schemas and types, plus:
  - `TableSchema::diff` — compare two designs (`SchemaDiff`) for drift checks
  - `TableSchema::create_ddl` / `add_column_ddl` — render DDL per `Dialect`
    (Spanner, BigQuery, PostgreSQL, MySQL)
  - `MigrationPlan` — the DDL needed to reach a desired design
- **DB client** (`client`) — one unified `DbClient` trait covering
  `connect` / `read_schema` / `list_tables` / `query` / `explain` / `execute` /
  `upsert` / `delete`. Backends implement every method, returning
  `Error::Unsupported` (`list_tables`) or a config error with a hint
  (`explain`) for capabilities they lack:
  - `BigQueryClient` — `connect` + `query` (read side only) + `explain` (a
    dry-run's estimated bytes processed, the closest analog available)
  - `SpannerClient` — full client (introspect, query, DDL, UPSERT, DELETE);
    `explain` is not supported (no plan API on this REST client)
  - `PostgresClient` / `MySqlClient` — full SQL clients (via `sqlx`), including
    `explain` (`EXPLAIN`, rendered as text/table respectively)
  - `SqlServerClient` — full client (via `tiberius`; UPSERT uses `MERGE`);
    `explain` is not supported (`SHOWPLAN` needs a stateful multi-batch toggle)
  - `AnyClient` — an enum over all backends that itself implements `DbClient`,
    so the CLI selects a backend at runtime from config (no `dyn`/boxing)

Features on top:

- **Query** (`query`) — run arbitrary SQL against the source (or `--on sink`)
  and print the result set as an aligned table (default), CSV, or JSON. Column
  order follows the result set; long cells truncate to `--max-width`.
- **Write preview** (`query --preview`) — report how many rows an `UPDATE` or
  `DELETE` *would* affect, then roll back. The count comes from the database
  evaluating the statement, not from a rewritten `COUNT(*)`, so it agrees with
  what the statement would actually do. Nothing is written.
- **Differential sync** (`sync`) — query rows from a source client, convert
  each value to the target table's design, and UPSERT them into the target
  keyed on the primary key. With **pruning** on, rows present in the target but
  absent from the source are deleted, so the target ends up matching the source
  result set exactly.
- **Migrate** (`migrate`) — introspect the target design, plan the DDL needed
  to reach a desired design (declared in config), and apply it.
- **CSV → SQL** (`csv`) — turn a CSV file into typed `INSERT`/`UPSERT` SQL text
  (offline), coercing each cell to the schema's column type and rendering
  dialect-correct literals.
- **Export** (`export`) — stream a query/table to CSV, TSV, or JSON Lines
  (`-F jsonl`, which keeps what CSV cannot: `NULL` vs `""`, numbers as
  numbers). The CSV encoding round-trips with `csv` (empty = `NULL`, base64
  for `BYTES`). Excel-focused options: `--bom` (UTF-8 BOM so Japanese text
  does not open as mojibake), `--escape-formulas` (neutralizes OWASP CSV
  formula injection — hostile `=HYPERLINK(...)` cells become text, numeric
  cells untouched), `--delimiter ';'` (European-locale Excel).
- **Format** (`format`) — pretty-print SQL from a file or stdin (also available
  on `csv` via `--pretty`).
  The formatter itself lives in the shared Rust core
  (`core_wasm::sqlfmt`), so the CLI, the desktop studio and the browser's SQL
  pane all use the same one.
- **Check** (`check`) — preflight: verify source/sink connectivity (the only
  user of `connect`) and that the sink table introspects to a valid,
  UPSERT-able design. Exits non-zero on any failure (CI-friendly).
- **Diff** (`diff`) — report schema drift between the declared `[schema]` design
  and the live sink table (added/removed/changed columns, key changes). Exits
  non-zero on drift (CI-friendly).
- **Tables** (`tables`) — list the tables visible to a backend (sink by
  default, or `--on source`), one per line (`schema.name` when the backend has
  a schema/dataset namespace).
- **Explain** (`explain`) — show a backend's execution plan for a SQL
  statement (source by default, or `--on sink`); rejects multi-statement input
  so the plan can never smuggle in a second, unrelated statement.
- **Lint** (`lint`) — review a schema against the core design rules (naming,
  keys, indexing, …). Reads a file or stdin, or **a live database** with
  `-C <connection>` — the same rules either way. Exits non-zero on
  Error-severity findings (`--strict` fails warnings too); `--format json` for
  CI, `--list-rules` prints the rule catalog.
- **Undeclared relationships** (`relations`) — find references a schema
  implies but never declares (`orders.customer_id` with no foreign key), each
  with a confidence and its evidence. With `-C <connection> --verify`, checks
  every candidate against the data; `--hints` prints the supported ones as
  `-- @ref` lines to append to the schema. See
  [Undeclared relationships](#undeclared-relationships-relations).
- **Drift** (`drift`) — does this database still match its design? Compares a
  saved connection's live schema against the design file bound to it
  (`conn add --schema-file …`, or `--design` to override) and exits non-zero
  when they differ, so it works as a CI gate. The migration SQL that would
  close the gap goes to stdout, so the report doubles as the fix.
- **Schema diff** (`schemadiff`) — diff two schemas (old → new) and print the
  migration SQL to stdout (op summary + destructive warnings on stderr;
  `--fail-on-destructive` as a CI gate). Either side can be a file or **a live
  database** (`--old-conn` / `--new-conn`), and because both become the same
  IR the two sides need not be the same engine: a SQLite development database
  diffs against a PostgreSQL production one.
- **SQL templates** (`sqlgen`) — generate SELECT / INSERT / UPDATE / DELETE /
  COUNT templates from a live table's introspected design. UPDATE/DELETE key
  their WHERE on the primary key; a keyless table gets
  `WHERE /* add a condition! */`, never an unguarded statement.
- **Query history** (`history`) — every `query` run is recorded (SQL, target,
  ok, rows, duration) to `query_history.jsonl` in the config dir — the same
  file the desktop app's History panel uses (owner-only permissions, capped at
  200 entries). List with `--limit`/`--grep`/`--format json`, wipe with
  `--clear --yes`.
- **Query-log analysis** (`analyze`) — digest a MySQL slow log, PostgreSQL log,
  or plain SQL script (file or stdin) into query classes ranked by total time,
  like `pt-query-digest`, offline. With `--schema DDL` (parsed as `--from`), it
  also matches the digest against the schema to suggest missing indexes (with
  ready-to-paste `CREATE INDEX` statements) and flag unused ones. `--top N`
  caps the text table; `--format json` emits `{ digest, indexCheck }`.
- **MCP server** (`mcp`) — serve the schema tools (parse, convert, lint, diff,
  review digest, relation inference, format) to an AI assistant over the Model
  Context Protocol's stdio transport: `claude mcp add db-tabula -- db-tabula mcp`.
  Offline and stateless; the same tools are also served remotely at
  `https://db-tabula.ynaoak.dev/mcp`. See [docs/mcp.md](../../docs/mcp.md).

```text
  source.query(sql) ─▶  neutral rows  ──convert to target design──▶  target.upsert(...)
  (any backend)                ▲                          (insert-or-update by PK)
                               │                          target.delete(...) when pruning
                    target.read_schema(table)
```

## Output & global flags

Data (generated SQL, exported CSV, introspected schemas) is written to
**stdout** so it pipes cleanly; status lines, warnings, and logs go to
**stderr**. Status uses `✓`/`⚠`/`✗` and is colorized on a TTY (respecting
`NO_COLOR`). Global flags, valid on any command:

- `-v`/`-vv`/`-vvv` — increase log verbosity (info/debug/trace); `RUST_LOG` still
  overrides
- `-q`/`--quiet` — errors only
- `--no-color` — disable color
- failures print `error: …` to stderr and exit non-zero

## Commands

```bash
cargo build --release
cp db-tabula.example.toml db-tabula.toml   # then edit

# Run SQL and print the result set (source by default; --on sink for the sink)
cargo run -- query "SELECT id, name FROM Users LIMIT 20"       # aligned table
cargo run -- query --on sink "SELECT count(*) AS n FROM Users"
cargo run -- query -F json "SELECT * FROM Users" > users.json  # or -F csv
cargo run -- query -F vertical "SELECT * FROM Users WHERE id=1"  # psql-style \x records
cargo run -- query -f report.sql                       # SQL from a file …
echo "SELECT 1" | cargo run -- query -f -              # … or stdin

# Scripts with several statements run like psql: each statement executes in
# order and prints its own result — identically on every backend, with a
# dialect-aware splitter (semicolons inside strings, comments, $$…$$, and
# quoted identifiers do not split). Transaction control (BEGIN/COMMIT) is
# refused in batches: statements run on pooled connections, where the
# transaction would silently not exist.
cargo run -- query -f seed-and-check.sql
# …or as one transaction: all of the script applies, or none of it does
# (on Cloudflare D1, a single `batch` request). Executed rather than queried,
# so a SELECT in the script prints no rows. Refused on BigQuery/Spanner, which
# cannot keep the promise, and for a script with its own BEGIN/COMMIT.
cargo run -- query -f transfer.sql --atomic
cargo run -- query --limit 50 "SELECT * FROM Users"    # stop fetching after 50 rows
cargo run -- query -C prod --preview "DELETE FROM members"   # how many rows? (no write)

# Interactive shell (psql-style): multi-line statements ending in `;`,
# \d/\dt/\dt+/\x/\limit meta commands, line editing + persistent history
# on a TTY, plain line reads on a pipe (so `repl < script.sql` scripts too).
# Runs on a single connection: BEGIN/COMMIT across inputs is a real
# transaction — proven by an end-to-end test that ROLLBACKs an insert.
cargo run -- repl -C warehouse

# Describe a table like psql's \d: columns + primary key, then indexes
# (unique/partial/expression annotated) and foreign keys. `--ddl` for DDL.
cargo run -- schema --table Users
cargo run -- tables --counts                           # \dt+-style row counts

# The aligned table measures display columns (East Asian Width), so CJK and
# emoji data line up, and control characters in the data are shown as visible
# glyphs (`␊`, `␛`, …) — a value can neither break the layout nor inject ANSI
# escapes into the terminal. CSV/JSON output stays raw and machine-faithful.

# Recorded query history (shared with the desktop app's History panel)
cargo run -- history                                   # last 20 runs, newest first
cargo run -- history --grep users --limit 5
cargo run -- history --format json                     # raw JSONL entries
cargo run -- history --clear --yes                     # wipe it

# Analyze a query log — digest + missing-index suggestions (offline)
cargo run -- analyze -f slow.log                       # top query classes by total time
cargo run -- analyze -f slow.log --schema schema.sql   # + CREATE INDEX suggestions
cargo run -- analyze -f slow.log --schema schema.sql --format json  # for tooling

# DB design / client: introspect the sink table's design
cargo run -- schema --table Users
cargo run -- schema --table Users --ddl    # print it as CREATE TABLE DDL

# List tables (sink by default; --on source for the source)
cargo run -- tables
cargo run -- tables --on source

# Show the execution plan for a statement (source by default; --on sink for
# the sink). A single statement only.
cargo run -- explain "SELECT * FROM Users WHERE id = 1"
cargo run -- explain --on sink "SELECT count(*) FROM Users"

# Migrate the sink to the [schema] design in config. Applying (no --dry-run)
# prompts for confirmation on a TTY; pass --yes to skip the prompt (required
# when running non-interactively, e.g. CI).
cargo run -- migrate --dry-run             # show the plan only
cargo run -- migrate --yes                 # apply additive changes
cargo run -- migrate --allow-destructive --yes   # also DROP/ALTER columns
cargo run -- migrate --yes --atomic        # all statements or none (not on MySQL, whose DDL auto-commits)

# Preflight: verify connectivity + that the sink table is sync-ready
cargo run -- check

# Schema drift: declared [schema] vs the live sink table (non-zero on drift)
cargo run -- diff

# Differential sync. --prune (without --dry-run) prompts for confirmation on a
# TTY, since it deletes target rows; pass --yes to skip the prompt.
cargo run -- sync --dry-run                # fetch + convert + validate, no writes
cargo run -- sync                          # real run
cargo run -- sync --prune --yes            # also delete rows absent from source

# Safety: a prune whose source query returned 0 rows is refused (it would
# delete the entire target — almost always a broken query, not intent).
# An intentional full wipe requires the explicit `--prune-empty` flag.

# CSV → SQL (offline: uses [schema], or introspects the sink if absent)
cargo run -- csv --file data.csv                       # UPSERT in the sink's dialect → stdout
cargo run -- csv --file data.csv --mode insert         # plain INSERTs
cargo run -- csv --file data.csv --dialect mysql -o out.sql

# Export the source to CSV (streamed)
cargo run -- export --table Users -o users.csv         # SELECT * FROM Users → CSV
cargo run -- export --query "SELECT id, name FROM Users WHERE active"
cargo run -- export                                    # uses the configured source query
cargo run -- export -t Users -F jsonl -o users.jsonl   # JSON Lines (type-faithful)
cargo run -- export -t Users --bom --escape-formulas -o for-excel.csv

# Pretty-print SQL (file or stdin; offline)
cargo run -- format --file dump.sql --uppercase
cat dump.sql | cargo run -- format
cargo run -- csv --file data.csv --pretty              # format the generated SQL

# Convert a schema between dialects (offline; no DB or config needed)
cargo run -- convert --from postgres --to dbml -f schema.sql
echo "CREATE TABLE t (id BIGINT PRIMARY KEY);" | cargo run -- convert --from pg --to mysql

# Review a schema against design rules (non-zero exit on errors)
cargo run -- lint -f schema.sql                        # findings + summary
cargo run -- lint -C prod                              # lint the LIVE database
cargo run -- lint -f schema.sql --strict --format json # CI: warnings fail too
cargo run -- lint --list-rules                         # the rule catalog

# Relationships the schema implies but never declares
cargo run -- relations -f schema.sql                   # candidates + evidence
cargo run -- relations -C prod --verify                # …checked against the data
cargo run -- relations -C prod --verify --hints >> schema.sql  # accept what holds

# Diff two schemas → migration SQL (summary on stderr)
cargo run -- schemadiff old.sql new.sql > migrate.sql
cargo run -- schemadiff old.sql new.sql --emit mysql --fail-on-destructive
cargo run -- drift -C prod                                    # design vs live, one word
cargo run -- schemadiff --old-conn staging --new-conn prod   # live vs live
cargo run -- schemadiff design.sql --new-conn prod            # design vs live

# Generate SQL templates from a live table's design
cargo run -- sqlgen select --table Users               # sink by default
cargo run -- sqlgen insert --table Users --on source
cargo run -- sqlgen update --table orders -C warehouse # saved connection

# Saved connections — named backends you can target without a full config
cargo run -- conn add warehouse --type postgres --url "postgres://app:pw@db:5432/wh"
cargo run -- conn add analytics --type bigquery --project-id my-project
cargo run -- conn list                                 # secrets redacted
cargo run -- query -C warehouse "SELECT count(*) FROM orders"   # -C / --connection
cargo run -- schema -C warehouse --table orders --ddl
cargo run -- export -C warehouse --table orders -o orders.csv
cargo run -- conn remove warehouse
```

## Google backend emulators

### Cloud Spanner

Point the client at the [emulator](https://cloud.google.com/spanner/docs/emulator)
instead of a real project by exporting the variable every Google client library
reads:

```bash
docker run -d -p 9010:9010 -p 9020:9020 gcr.io/cloud-spanner-emulator/emulator
export SPANNER_EMULATOR_HOST=localhost:9010
db-tabula conn add sp --type spanner \
  --project-id test-project --instance test-instance --database e2edb
db-tabula conn test sp          # no GCP credentials needed
```

**No credentials are required or used** while it is set — demanding them would
make the emulator unusable on exactly the machines it exists for. Those
libraries speak gRPC (port 9010) while this client speaks REST (9020), so the
well-known gRPC port is rewritten rather than failing in a way that looks
nothing like a port mismatch; any other host:port is used as given.

`scripts/e2e-spanner.sh` drives the full flow against it, and CI runs it.

### BigQuery

`BIGQUERY_EMULATOR_HOST` does the same for
[goccy/bigquery-emulator](https://github.com/goccy/bigquery-emulator), and
likewise suppresses credentials:

```bash
go install github.com/goccy/bigquery-emulator/cmd/bigquery-emulator@latest
bigquery-emulator --project=test-project \
  --data-from-yaml=tests/fixtures/bigquery/e2e-seed.yaml --port=9050 &
export BIGQUERY_EMULATOR_HOST=http://localhost:9050
db-tabula query -C bq "SELECT * FROM e2e.dbt_e2e_src"
```

It takes a full URL (a bare `host:port` is accepted too). BigQuery is the
**read** side of a sync here — no introspection, no table listing, no DDL, no
writes — so `scripts/e2e-bigquery.sh` asserts the read surface *and* that the
unsupported operations refuse cleanly rather than quietly doing nothing.

## Saved connections

`conn add` stores named backends in `$DB_TABULA_CONNECTIONS` (default
`~/.config/db-tabula/connections.toml`, `%APPDATA%\db-tabula\` on Windows;
`$DB_TABULA_CONFIG_DIR` and `$XDG_CONFIG_HOME` are honored on every platform). A
connection holds only how to connect (`type` + `url`, or GCP `project_id` /
Spanner `instance`/`database`) — the query or table is given per command.

`query`, `schema`, `export`, `tables`, and `explain` accept `-C/--connection
<name>` as an alternative to a `--config` file, so ad-hoc work against any
backend needs no `db-tabula.toml`. `conn list` / `conn show` redact passwords.

Passwords, SSH passphrases and API tokens are encrypted in that file; host, user
and database stay readable. What holds the key depends on where it runs:

- **Windows**: they are encrypted for the signed-in Windows user (DPAPI).
- **macOS / Linux**: the key is in the Keychain / the Secret Service (GNOME
  Keyring, KWallet), under the name `db-tabula`.
- **Servers and containers**, which have neither: set `DB_TABULA_SECRET_KEY` to
  the output of `openssl rand -base64 32`, and keep it. Every later run needs the
  same key.

If none of these is available, `conn add` refuses to save a password. A file
from an earlier version, or one you write by hand, may hold plaintext passwords:
the next command encrypts them in place, or, where it cannot, leaves the file as
it is and warns on stderr. If you copy the file to another computer, enter the
passwords there again (with `DB_TABULA_SECRET_KEY`, the same key is enough).

None of this concerns a hand-written `db-tabula.toml`: it is never changed, and
`${VAR}` keeps secrets out of it.

## How sync works

1. **Read the target design** via `read_schema` (`INFORMATION_SCHEMA` /
   `pg_catalog`). This validates the target and tells the converter what to
   coerce to.
2. **Stream the source** — the configured query is streamed in chunks of
   `batch_size` rows (BigQuery pages, PostgreSQL/MySQL/SQL Server server-side
   cursors), so the full result set is never materialized.
3. **Convert each chunk to the design** — each source value is matched to a
   target column by name (case-insensitive), projected into target column order,
   and coerced to the target type. Missing nullable columns become `NULL`;
   `NULL` into a `NOT NULL` column is an error.
4. **UPSERT** each converted chunk, keyed on the primary key — Spanner
   `insertOrUpdate` mutations, PostgreSQL `INSERT … ON CONFLICT … DO UPDATE`,
   MySQL `INSERT … ON DUPLICATE KEY UPDATE`, SQL Server `MERGE`.
5. **Prune** (optional) — while streaming the source, the primary key of every
   row is recorded; afterwards the target's keys are streamed and any not seen
   in the source are DELETEd in batches.

## How `csv` works

`csv` is offline (no database connection unless it has to introspect):

1. **Resolve the design** — use the `[schema]` section if present, otherwise
   introspect the sink table. The dialect defaults to the sink's (override with
   `--dialect`).
2. **Parse the CSV** — the header row names the columns; each cell is matched to
   a schema column (case-insensitive). An empty cell becomes `NULL`.
3. **Coerce + render** — each cell string is coerced to the column's type (the
   same conversion `sync` uses) and rendered as a dialect-correct SQL literal
   (quote/escape rules, `BIT` vs `TRUE`, typed `DATE`/`TIMESTAMP`, `bytea`/`0x`
   bytes, …).
4. **Emit statements** — `--mode insert` produces `INSERT … VALUES …`;
   `--mode upsert` (default) produces the dialect's UPSERT: PostgreSQL
   `ON CONFLICT`, MySQL `ON DUPLICATE KEY UPDATE`, Spanner `INSERT OR UPDATE`,
   SQL Server `MERGE`. (BigQuery supports `insert` only.) Rows are grouped into
   multi-row statements of `sync.batch_size`.

```bash
$ db-tabula csv --file users.csv --dialect postgres
INSERT INTO "users" ("id", "name") VALUES (1, 'Ada'), (2, 'O''Brien')
ON CONFLICT ("id") DO UPDATE SET "name" = EXCLUDED."name";
```

## How `export` works

`export` streams rows from the **source** backend to CSV (bounded memory, reusing
the same `stream_query` chunking as `sync`):

1. **Pick the query** — `--query` if given, else `--table` (`SELECT * FROM …`,
   quoted in the source dialect), else the configured `source` query.
2. **Stream + encode** — each chunk's rows are written as CSV. Columns are
   emitted in `Row` order (sorted by name), taken from the first row; a header
   row is written unless `--no-header`.

Cell encoding is the inverse of the `csv` importer, so a table can be exported
and the result fed straight back into `csv`/`sync`:

| Value      | CSV cell                |
| ---------- | ----------------------- |
| `NULL`     | empty field             |
| `BOOL`     | `true` / `false`        |
| `BYTES`    | base64                  |
| `JSON`/array | compact JSON          |
| others     | their text form         |

## Schema drift (`diff`)

`diff` introspects the live sink table and compares it to the declared
`[schema]`, printing one line per difference and exiting non-zero if any:

```text
schema drift for `Users` (+ add, - only in DB, ~ change, ! key):
+ email STRING NULL
- legacy_col
~ score: INT64 NULL -> FLOAT64 NULL
! primary key differs
```

A missing target table is itself reported as drift. This is the read-only
counterpart to `migrate` (which turns the same diff into DDL).

## How migrate works

`migrate` reads the live design (if the table exists), diffs it against the
desired `[schema]`, and builds a `MigrationPlan`:

- table absent → `CREATE TABLE`
- new columns → `ALTER TABLE … ADD COLUMN` (always applied)
- dropped columns and type/nullability changes → applied only with
  `--allow-destructive` (`DROP COLUMN`, and per-dialect `ALTER`/`MODIFY COLUMN`);
  otherwise reported as **warnings**
- primary-key changes → always reported as warnings (cannot be altered in place
  portably)

DDL is rendered into the sink's dialect and applied via that client's
`execute`. (Spanner DDL is applied via `updateDatabaseDdl` and the long-running
operation is polled to completion.)

## Documentation site (`docs`)

```bash
db-tabula docs schema.sql --out site/ --title "Billing"
db-tabula docs -C prod --out site/
```

One page per table, an index that lists them, and the ER diagram as an SVG
whose boxes link to the pages. No JavaScript and no build step: the output can
be committed to the repository, opened from a `file://` URL, or dropped on any
static host.

What a reader gets that a `CREATE TABLE` dump does not is **both directions of
every foreign key**. "What references this table?" is the question a schema
dump cannot answer without a full-text search, and it is the one most often
asked before changing a table — so each page has a *Referenced by* section as
well as a *References* one.

Each table page also carries the columns with their types, defaults and
comments, PK / unique / foreign-key badges, indexes, and check constraints.

The diagram uses the same layout engine as the interactive canvas, so the
picture in the docs is the picture in the editor; `--no-diagram` leaves it out.
Table names in it are real text, not an image, so they are searchable and stay
sharp at any zoom.

Everything from the schema is HTML-escaped — a check constraint is a perfectly
ordinary place to find a `<`. The migration ledger is excluded, since nobody
reading the docs wants a page about this tool's bookkeeping.

## Seed data (`seed`)

Most seeders generate a table at a time and leave the foreign keys to you: a
thousand `posts` whose `author_id` points at nothing, so either the insert
fails or the data is useless. The interesting part of the problem is not
inventing a name — it is inventing a *graph*.

`seed` walks the schema's foreign keys, inserts parents before children, and
draws every child's key from the values its parent actually received. The
output applies to an empty database with the constraints on.

```bash
db-tabula seed schema.sql --rows 100 > seed.sql   # from a design file
db-tabula seed -C dev --rows 100                  # from a live schema
db-tabula seed schema.sql -C dev --apply --yes    # design in, dev database out
```

A file and a connection play different roles rather than competing: the file is
where the *schema* is read from, the connection is where rows are *written*.

### What it gets right

- **Insert order** is a topological sort of the foreign-key graph. A cycle has
  no valid order, so it is reported rather than guessed at — apply that with
  constraints deferred.
- **Self-references** point at an earlier row of the same table, which is what
  makes a `NOT NULL parent_id REFERENCES self(id)` satisfiable at all.
- **Composite keys** copy a whole tuple from one parent row, not a mix of two.
- **Unique columns and primary keys** derive from the row index, so they cannot
  collide — no retry loop, no collision set. A key that *is* a foreign key
  (`profiles.user_id PRIMARY KEY REFERENCES users(id)`) walks a shuffled
  permutation of the parent's rows so no parent is used twice, and a join
  table's composite key advances through the cartesian product so the *pair*
  stays distinct.
- **Declared bounds** are respected: a `VARCHAR(4)` gets at most four
  characters, a `NUMERIC(6,2)` at most four integer digits.
- **Generated columns** are left out of the insert entirely, since writing to
  them is an error.
- **Column names shape the value.** `email` gets an address, `slug` a slug,
  `price` a price. Type alone gives you `text_1`, `text_2` — data that fills a
  table without helping anyone read a UI built on it.

### Determinism

`--seed` drives a small PRNG written into the crate, so the same schema and
seed produce the same bytes — a fixture can be committed and diffed. The
generator is in the shared Rust core, so the web app and desktop GUI can use it
without a second implementation.

When a requirement cannot be met — a unique `BOOLEAN` past two rows, more rows
than the parent has to reference — it is reported rather than silently
duplicated.

### Limits

`CHECK` constraints are **not** solved for; a table that has them is reported,
because rows may be rejected. Array columns are left NULL, since no array
literal is portable. Explicit values are written for auto-increment primary
keys — needed so foreign keys can reference them. On SQL Server the emitter
wraps those inserts in `SET IDENTITY_INSERT`; on PostgreSQL the sequence is not
advanced, so reset it before the application inserts its own rows.

## Undeclared relationships (`relations`)

A schema can be full of references nobody declared: the constraint was
dropped for a bulk load and never restored, the ORM enforces it in code, or it
was simply never written. The diagram then shows two unrelated tables, and
everything built on the schema — diff, docs, seed data, generated code —
inherits the gap.

`relations` finds them. Candidates come from the shared core
(`core_wasm::analyze::relate`, the same code the web app's Review panel runs):

- **names** — `customer_id`, `customerId`, `customer_uuid` → `customers`; a
  role prefix (`billing_address_id` → `addresses`); `parent_id` → its own
  table; a column named like another table's primary key;
- **the schema's own convention** — a match styled like the foreign keys it
  already declares counts for more;
- **types** — an exact match strengthens a candidate, an incompatible one
  rules it out;
- **the target** — it must be a primary key or unique; and an **index** on the
  column helps.

Each candidate carries a confidence (`high` / `medium` / `low`) and the
evidence behind it. On the repository's own fixtures, with every declared
foreign key stripped, it recovers 38 of 42; the four it misses are role names
like `manager_id → employees` that no name can reveal — which is what
`--discover` is for.

Names can only suggest. `--verify` asks the data, with one query per
candidate:

```sql
SELECT COUNT(c.fk) AS refs, COUNT(c.fk) - COUNT(p.key) AS orphans
FROM child c LEFT JOIN parent p ON p.key = c.fk
```

| Verdict | Meaning |
|---|---|
| all values match | the reference could be declared as it stands |
| N of M have no match | the data contradicts it — a constraint would be rejected until those rows are fixed |
| no data | the column holds only NULLs; nothing to check |
| could not check | the engine refused the comparison (usually mismatched types) |

**Accepting a candidate** writes it into the schema as a comment the SQL
parsers read:

```sql
-- @ref orders.customer_id -> customers.id
```

It becomes an *unenforced* foreign key — drawn in the diagram (dashed), used by
docs, seed data and code generation, never emitted as a `FOREIGN KEY`
constraint — which is exactly the status of a reference nobody declared.
`--hints` prints these lines; with `--verify` it prints only the ones the data
does not contradict, so

```bash
db-tabula relations -C prod --verify --hints >> schema.sql
```

records every reference the production data already honours.

### Declaring them: `--emit-migration`

The last step of the analysis is a migration:

```bash
db-tabula relations -C prod --emit-migration > declare.sql
db-tabula relations -C prod --discover --emit-migration --not-valid > declare.sql
```

It checks the data first (it implies `--verify`) and declares, as real
foreign keys, only references that are safe to: the data **holds**, the
candidate is **unambiguous**, and its confidence is **at least medium**. The DDL
comes from the same diff engine as `schemadiff`, so it is that dialect's SQL.
An unindexed reference column also gets an index on PostgreSQL and SQL Server
(MySQL creates one itself) — otherwise every delete of a parent row scans the
child table.

```sql
CREATE INDEX ix_orders_customer_id ON orders (customer_id);
ALTER TABLE orders ADD CONSTRAINT fk_orders_customer_id FOREIGN KEY (customer_id)
  REFERENCES customers (id) NOT VALID;

-- Validate separately: scans each table without blocking writes.
ALTER TABLE orders VALIDATE CONSTRAINT fk_orders_customer_id;

-- Left out:
--   payments.order_id → orders.id: 1 of 2 non-null value(s) have no match — fix or remove those rows first
--     find them: SELECT c.* FROM "payments" c LEFT JOIN "orders" p ON p."id" = c."order_id" WHERE …;
```

Everything left out is listed with the reason — and a reference the data
contradicts comes with the query that finds its orphans, which is the to-do
list for declaring it too. `--not-valid` (PostgreSQL) adds each constraint
without scanning, then validates it in a second statement that does not block
writes. SQLite cannot add a constraint to an existing table, so there it
explains instead of emitting SQL that would be rejected.

The desktop app's **Relations** tool writes the same migration (its "write the
migration" option), and the web app's Review panel offers one for the
references accepted there (**Declare as foreign keys**) — all three build it in
the core (`analyze::declare`). The web app has no data to check, so it declares
every unenforced reference in the schema: verify first.

### Role names: `--discover`

`employees.manager_id → employees.id` names a *role*, not a table, so no
naming rule finds it. The data can: if every distinct value in `manager_id`
exists in `employees.id`, that is the footprint a foreign key leaves whether
or not anyone declared it. `--discover` searches for exactly that.

```bash
db-tabula relations -C prod --discover                 # names + data
db-tabula relations -C prod --discover --any-column    # every key-typed column
```

It is staged so it stays affordable:

1. **Which columns.** Ones name inference left unresolved and no reference
   declares — and, unless `--any-column`, only those *named like a reference*
   (`_id`, `_by`, `_to`, `_ref`, …). Role names keep that shape, and it keeps
   `status INT` from "matching" every serial key whose range covers 1 to 5.
2. **One summary query per table**: non-null count, distinct count, and for
   integers the minimum and maximum.
3. **Pruning without reading the data again**: incompatible types, a column
   with more distinct values than the key has, or an integer range outside
   the key's — `manager_id` reaching 11 cannot point at a `departments.id`
   that stops at 3.
4. **One containment query per surviving pair**, up to `--max-checks`
   (default 300): how many distinct values have no match.

Containment is then *scored*, because for small integers it proves little —
three values in 1..3 fit inside every serial key:

| | |
|---|---|
| ten or more distinct values, contained in one key only | strong |
| fewer than ten distinct values | weaker; fewer than three, much weaker |
| contained in several keys | ambiguous — each is listed, none confidently |
| a text or UUID key | strong even with few values: accidental matches are implausible |

`--hints` and `--min-confidence` apply to discoveries too, so
`--discover --min-confidence high --hints` prints only references the data
pins down unambiguously.

`--discover` reads whole columns (`COUNT(DISTINCT …)` and a join per pair).
On a large production database, point it at a replica.

## Versioned migrations (`migration`)

`migrate` is declarative: it recomputes a plan from the live database every
time. That suits one table owned by one config file. It does not suit a schema
several people change — the plan is derived from whatever the database happens
to look like, so nobody reviews the statement that will actually run, and two
developers' changes never meet until they collide.

`migration` is the reviewable counterpart. DDL is written once, committed, and
reviewed as code; the database only records what it has run.

```bash
# Capture the DDL that brings the database up to its design file
db-tabula migration new add_authors -C prod

# ...or start from a blank file and write it yourself
db-tabula migration new add_authors --empty

db-tabula migration status -C prod     # applied / pending / inconsistent
db-tabula migration apply  -C prod --yes
db-tabula migration verify -C prod     # CI gate; applies nothing
```

Files live in `migrations/` as `<YYYYMMDDHHMMSS>_<slug>.sql`. The timestamp is
the identity and the sort key, so apply order is just a filename sort — there
is no index file that can fall out of step with the directory.

### The ledger

`db_tabula_migrations` in the target database, one row per applied migration:
`version`, `checksum`, `applied_at`, `execution_ms`. It lives in the database
because it is a fact about *that* database — two environments running the same
directory are at different points in it.

`--ledger-table` renames it (a qualified `schema.table` is allowed). It is
excluded from `migration new`, `drift`, and the live side of `schemadiff`,
since it is this tool's bookkeeping rather than part of anyone's design —
without that, the next generated migration would begin by dropping the record
of everything already applied.

### What is checked

| Problem | How it is caught |
|---|---|
| A migration was edited after being applied | its `checksum` no longer matches |
| An applied migration was deleted | recorded version with no file |
| A migration is older than one already applied | version sorts below the high-water mark |

Any of these stops `apply` (`--force` overrides). `verify` reports them and
exits non-zero without touching anything — add `--require-applied` to also fail
when migrations are merely pending.

### Supported backends

**PostgreSQL, MySQL, SQLite, SQL Server.** Spanner and BigQuery are refused up
front with a message saying so: Spanner's `execute` is `databases.updateDdl`,
which takes DDL and rejects the ledger `INSERT`, and the BigQuery client has no
statement-execution path at all. Both would fail *after* DDL had already
committed. Use `migrate` for those two.

### Atomicity

Each file's statements and its ledger row go to the database in **one batch**,
so on PostgreSQL, SQL Server and SQLite a migration either applies and is
recorded, or neither happens.

MySQL commits DDL as it goes and cannot offer that: a migration that fails
halfway leaves the earlier statements applied and no ledger row. `apply` names
the file that failed for exactly this reason, and reports every migration that
did apply before it — a run that applies three and fails on the fourth has
changed the database three times.

### Limitations

Transaction control (`BEGIN`/`COMMIT`) inside a migration file is rejected —
the runner wraps each file itself, and a `COMMIT` in the middle would close
that wrapper early and leave the ledger row outside it.

### Triggers, functions and procedures

A routine definition is applied as one statement, body included — the
semicolons inside it do not split the file:

- **MySQL, SQLite** (and PostgreSQL's `BEGIN ATOMIC`): the body is the
  `BEGIN … END` block, nested blocks and `CASE … END` included. No
  `DELIMITER` line is needed (or understood — it is a `mysql` client command).
- **PostgreSQL**: a `$$ … $$` body was always kept whole.
- **SQL Server**: as in `sqlcmd`, the body runs to the next line holding only
  `GO`, or to the end of the file. Put `GO` after each procedure, function or
  trigger that is followed by more statements.

The same rules apply to `query -f` and the REPL, which keeps reading until an
open body is closed (or, on SQL Server, until `GO`).

## Authentication

- **BigQuery / Spanner** — Application Default Credentials:
  `GOOGLE_APPLICATION_CREDENTIALS`, `gcloud auth application-default login`, or
  the GCE/Cloud Run metadata server. Credentials are only required when a Google
  Cloud backend is configured.
- **PostgreSQL / MySQL** — credentials in the connection URL
  (`postgres://user:pw@host/db`, `mysql://user:pw@host/db`). TLS is negotiated
  via the URL (e.g. `?sslmode=require`).
- **SQL Server** — credentials in the ADO connection string
  (`Server=tcp:host,1433;Database=db;User Id=…;Password=…`). For a self-signed
  dev server *only* (never in production), add `;TrustServerCertificate=true`
  to skip certificate validation.
- **SQLite** — no credentials: a database is a local file, addressed by `path`
  rather than a URL. The file must already exist; db-tabula opens it but will
  never create one, so a mistyped path fails loudly instead of silently
  connecting to a new empty database.
- **Cloudflare D1** — an API token with the *D1 Read* permission (*D1 Edit* to
  write), from `api_token` or `$CLOUDFLARE_API_TOKEN`, plus the `account_id`
  and `database_id` (the UUID `wrangler d1 list` prints). D1 is SQLite, so
  DDL, UPSERT and introspection use the SQLite dialect; the transport is
  Cloudflare's HTTPS API, so no SSH tunnel applies.

  ```bash
  export CLOUDFLARE_API_TOKEN=…
  db-tabula conn add edge --type d1 --account-id <ACCOUNT_ID> --database <DATABASE_ID> --test
  db-tabula tables -C edge
  db-tabula query -C edge "SELECT * FROM users LIMIT 10"
  ```

Set `RUST_LOG=debug` for verbose logging.

## Configuration

See [`db-tabula.example.toml`](db-tabula.example.toml). `[source]` and `[sink]`
are tagged by `type`:

| `type`     | As source | As sink | Key fields                                   |
| ---------- | :-------: | :-----: | -------------------------------------------- |
| `bigquery`  |     ✓     |    —    | `project_id`, `query`, `location?`, `page_size?` |
| `spanner`   |     ✓     |    ✓    | `project_id`, `instance`, `database`, `query`/`table` |
| `postgres`  |     ✓     |    ✓    | `url`, `query`/`table`, `max_connections?`   |
| `mysql`     |     ✓     |    ✓    | `url`, `query`/`table`, `max_connections?`   |
| `sqlserver` |     ✓     |    ✓    | `url` (ADO string), `query`/`table`          |
| `sqlite`    |     ✓     |    ✓    | `path` (file, or `:memory:`), `query`/`table`, `max_connections?` |
| `d1`        |     ✓     |    ✓    | `account_id`, `database_id`, `api_token?` (else `$CLOUDFLARE_API_TOKEN`), `query`/`table` |

| `[sync]` key       | Meaning                                                |
| ------------------ | ------------------------------------------------------ |
| `batch_size`       | Rows per commit/batch (default 500)                    |
| `prune`            | Delete target rows absent from the source (default off)|

`[schema]` (optional) declares the desired design for `migrate`: `table`
(defaults to the sink table), `primary_key`, and `[[schema.column]]` entries
(`name`, `type` in Spanner syntax, `nullable`).

### Environment variables

Environment variables are expanded across the whole config file (including
comments), so secrets stay out of the file:

```toml
[sink]
type = "postgres"
url = "postgres://app:${DB_PASSWORD}@db.internal:5432/warehouse"
table = "users"
```

- `${VAR}` / `$VAR` — expands to the variable (unset → error)
- `${VAR:-default}` — uses `default` when `VAR` is unset
- `$$` is a literal `$`; `$1`, `$2`, … are left untouched (so SQL placeholders
  in queries survive)

## Design / extending

Everything is written against the single `DbClient` trait over the neutral
`model` (DB design) layer, with all source-value coercion in one place
(`convert.rs`) and all SQL-statement rendering in pure, unit-tested helpers
(`client/sql.rs`, `model/schema.rs`). Adding a backend means implementing
`DbClient` for it and adding a variant to `AnyClient` + the config factory;
`sync` and `migrate` are reused unchanged.

### Current limitations / roadmap

- Migrations apply additive changes by default and destructive column changes
  (drop/alter) with `--allow-destructive`; primary-key changes are still only
  reported, not executed.
- The source and target-key reads are streamed in chunks, so row data is not
  fully materialized. Pruning still holds the set of source primary keys (only
  the keys, not full rows) in memory to diff against the target.
- SQL clients map the neutral model to a canonical type per dialect (e.g.
  `Int64`→`BIGINT`, `Timestamp`→`TIMESTAMPTZ`/`DATETIME`); binding against
  pre-existing columns of a narrower type (e.g. `INT4`) may require a matching
  design. Array columns are carried as JSON on PostgreSQL/MySQL/SQL Server.
- SQL Server writes bind `NUMERIC` as `f64` (the `tiberius` `bigdecimal` feature
  is not enabled), which can lose precision for very large decimals; reads keep
  full precision. SQL Server has no native JSON/array type — both map to
  `NVARCHAR(MAX)`.
- SQLite is dynamically typed: a declared type only sets a column's *affinity*,
  so introspection applies SQLite's own affinity rules and reads decode by the
  storage class actually present. Dates, timestamps, JSON, and arrays have no
  SQLite type and are stored as TEXT. `NUMERIC` columns carry the tightest
  decimal ceiling of any backend — SQLite converts decimal literals to `REAL` on
  insert, so precision beyond an `f64` is lost; declare such columns `TEXT` to
  keep them exact. SQLite also cannot `ALTER` a column's type or nullability, so
  `migrate` reports those changes rather than applying them.
- Cloudflare D1 inherits SQLite's typing (above). Its HTTP API has no
  session, so `BEGIN`/`ROLLBACK` cannot span statements: `query --preview` is
  not supported. What D1 does have is the `batch` request, which it runs as a
  single transaction — used for a grid edit's batch, and for `query --atomic`
  / `migrate --atomic` (without `--atomic`, a script goes one statement per
  request, each committed as it goes). Writes inline values as SQLite
  literals rather than binding them (the API caps a statement at 100 untyped
  parameters), chunked to stay under D1's 100 KB statement limit. Result
  cells carry no declared type, so a `BOOLEAN` column reads back as `0`/`1`.
- The neutral model does not carry STRING/BYTES lengths (DDL emits `(MAX)` /
  `TEXT` / `LONGTEXT`).

## End-to-end tests

Beyond `cargo test`, real-database E2E scripts drive the compiled binary against
live servers (see `../scripts/`):

```bash
DB_TABULA_PG_URL=postgres://user:pass@localhost:5432/db  scripts/e2e-postgres.sh
DB_TABULA_MY_URL=mysql://user:pass@localhost:3306/db     scripts/e2e-mysql.sh
# cross-backend differential sync (needs both):
DB_TABULA_PG_URL=…  DB_TABULA_MY_URL=…  scripts/e2e-cross.sh
# migrations, seed data and the docs site — no server and no Docker:
scripts/e2e-migration.sh
scripts/e2e-seed.sh
scripts/e2e-docs.sh
scripts/e2e-relations.sh
```

They cover query, migrate (dry-run/apply/additive ALTER/destructive drop), diff,
check, sync (incl. prune), schema, csv, export, convert, and saved connections —
plus a PostgreSQL→MySQL differential sync. CI runs those three against
`postgres:16` and `mariadb:11` service containers (`.github/workflows/e2e.yml`).

`e2e-migration.sh`, `e2e-seed.sh`, `e2e-docs.sh` and `e2e-relations.sh` need no server, so CI runs
them on every push (`.github/workflows/ci.yml`). It covers the full lifecycle plus every way the
directory and ledger can disagree — including that a failing migration rolls
back whole and leaves no ledger row.

## License

PolyForm Noncommercial License 1.0.0 — see [`LICENSE.md`](../../LICENSE.md)
at the repository root. Free for noncommercial use; commercial use needs a
separate license.
