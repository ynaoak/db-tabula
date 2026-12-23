# db-tabula desktop GUI

A native desktop app that unifies **schema design** and the **database client**
in one window — pure Rust, built with [iced](https://iced.rs).

It reuses the project's existing Rust crates directly (no WASM, no browser):
the schema engine (`core-wasm`) the web app drives through WebAssembly, and
the `db_tabula` client toolkit that powers the CLI (`../cli`).

The navigation bar **is** the window title bar (workflow order: Studio →
Connections → Database → Analyze, Settings at the right). On Windows and
Linux the window is frameless and the bar carries its own drag surface,
minimize/maximize/close buttons, edge resize grips, and the system menu on
right-click (`src/chrome.rs`); on macOS the native title bar is kept but
transparent (`fullsize_content_view`), so the traffic lights stay native and
the bar reserves a left inset for them.

## Features

- **Studio** — parse SQL / DBML / Tabula DSL and convert losslessly between
  dialects; browse the parsed tables, an ER diagram canvas, and conversion
  warnings; format SQL; open/save schema files. **Drag a file onto the window**
  to load it into the input pane — the same path the Open button takes, so the
  source dialect is still picked up from the extension. The divider between the
  two panes is **draggable**, so either side can be widened for the task at
  hand. Subject areas (DBML `TableGroup`s) are drawn as tinted boxes behind
  their tables, in the same colours as the browser, and the diagram's
  **Areas** button lays each area out as its own block.
- **Database** — two segments against a `db-tabula.toml` or a saved
  connection: the **query console** (DataGrip-style tabs, each owning its
  SQL and results — Ctrl/Cmd+T / Ctrl/Cmd+W to open/close; tick **one
  transaction** to run a script all-or-nothing, the CLI's `query --atomic`,
  instead of statement by statement) and the **schema
  tools** (schema / check / diff / migrate / sync / relations), with
  destructive runs gated behind a confirmation modal. **Relations** finds
  references the live schema implies but never declares as foreign keys
  (`orders.customer_id` with no constraint), checks each against the data,
  and — optionally — searches the data for role-named ones like
  `manager_id → employees.id`; the references the data supports come out as
  `-- @ref` lines to append to the schema, and the **write the migration**
  option appends the DDL that declares them as real constraints. It is the
  CLI's `relations --verify --discover --emit-migration`, run on the selected
  connection.
- **Object explorer** — list the tables on the current connection, introspect
  columns on click, and generate SQL per table (Preview / SELECT / INSERT /
  UPDATE / DELETE / COUNT), DBeaver-style.
- **Results grid** — sortable columns, substring row filter, client-side row
  limit, cell/row/output copy, and CSV/JSON export of the current view.
- **Inline editing** — table previews from the explorer (where the table's
  primary key and column types are known with certainty) can be edited in
  place: double-click a cell in Edit mode, batch pending changes, and apply
  them as typed `UPDATE` statements behind the same confirmation modal.
  Ad-hoc query results stay view-only.
- **Query history** — Query runs (success or failure) are recorded to
  `query_history.jsonl` in the shared config dir (newest 200 kept); the
  History panel lists them with a filter, expandable full SQL, and per-entry
  Use / Run / Copy, plus a confirmed Clear.
- **EXPLAIN** — show the backend's execution plan for the current SQL without
  executing it (backends without a plan facility say so, with a hint).
- **Analyze** — open a MySQL slow log, PostgreSQL log, or plain SQL script
  (native file dialog) and digest it into query classes ranked by total time;
  with a schema (parsed in Studio or opened here), matches queries against it
  to suggest missing indexes — with ready-to-copy `CREATE INDEX` statements —
  and flag unused ones. Reuses the results grid (sort / filter / CSV export).
- Light/dark theme (persisted), keyboard shortcuts (Ctrl/Cmd+Enter runs the
  current view's primary action; Escape dismisses a confirmation).

## Distribution channels & updates

The app ships three ways, and they are separate builds rather than one binary
with a setting:

| Channel | `DB_TABULA_CHANNEL` | Updates come from |
|---|---|---|
| Downloaded (GitHub Releases, DMG, `.exe`) | `direct` | the app tells you a release exists; you install it |
| Microsoft Store (MSIX) | `msstore` | the Store |
| Mac App Store | `appstore` | the App Store |
| Built from source | *(unset)* | nobody — on-demand check only |

The split is a compliance requirement, not a preference: Microsoft Store
policy 10.8.4 and App Review guideline 2.4.5(iv) both forbid an app from
updating itself. [`src/channel.rs`](src/channel.rs) resolves the channel at
compile time and then *tightens* it with runtime store detection — it can
promote a build into a store channel but never out of one — and there is no
runtime override. On the channels that may check, the app is a **notifier,
not an installer**: it links to the release page and never downloads or
executes anything.

See [`PACKAGING.md`](PACKAGING.md) for building each one, including
`scripts/macos-bundle.sh` and `scripts/windows-msix.ps1`.

## Storage access & packaging

File reads/writes (Studio open/save, the Database config path, Analyze log &
schema files, and grid/analysis CSV exports) all go through the OS-native file
dialog (`rfd`), so the app needs no broad filesystem permission on any platform.
For a **sandboxed** macOS build, the **entitlements** live in
[`entitlements/db-tabula.entitlements`](entitlements/db-tabula.entitlements) —
user-selected file access plus `network.client`, without which the sandbox
denies every database connection. See [`PACKAGING.md`](PACKAGING.md) for how
they are applied at codesign time and why non-sandboxed builds, Windows,
Linux, and Flatpak (via portals) need nothing extra. A Flatpak does need the
Secret Service, to save passwords.

Preferences, saved connections, and query history share one directory:
`%APPDATA%\db-tabula\` on Windows, `~/.config/db-tabula/` elsewhere, with
`$DB_TABULA_CONFIG_DIR` and `$XDG_CONFIG_HOME` honored everywhere. The passwords
of saved connections are encrypted; see the [CLI's README](../cli/README.md#saved-connections).
Store builds do not share that directory with downloaded builds — the platforms
redirect it into the package container — so `$DB_TABULA_CONFIG_DIR` is the way
to point both at one config.

## Run

```bash
cargo run -p db-tabula-gui          # from this directory: `cargo run`
```

> The crate is a member of the root Cargo workspace. Run cargo from the
> `apps/desktop/` directory, pass `--manifest-path apps/desktop/Cargo.toml`,
> or use `cargo build -p db-tabula-gui` from the repo root.

### Studio view

Paste (or **Open…**) DDL/DBML/Tabula DSL on the left, **Parse** to browse the
result in the right pane's **Tables** / **Diagram** / **Output** /
**Warnings** tabs, and **Convert** to emit it in the target dialect. **Copy**
and **Save…** act on the converted output; warnings carry a severity glyph
(✗ error / ⚠ warning / ℹ info) colored to match.

### Database view

Point **Config** at a `db-tabula.toml` (see `../cli/db-tabula.example.toml`),
pick an **Operation**, and run it. Each operation maps to the same `db_tabula`
library call the CLI uses, so the GUI reaches parity with the CLI's
config-driven subcommands:

| Operation | CLI equivalent | What it does |
|---|---|---|
| **Query** | `query` | Run SQL against the **source**/**sink**, or a **saved connection** (dropdown, when any exist), rendered as Table / CSV / JSON. |
| **Schema** | `schema` | Introspect a table on the sink (defaults to the configured sink table); optionally **as DDL**. |
| **Check** | `check` | Preflight source + sink connectivity and sink-table readiness. |
| **Diff** | `diff` | Schema drift between the `[schema]` design and the live sink table. |
| **Migrate** | `migrate [--dry-run] [--allow-destructive]` | Plan the DDL to reach the `[schema]` design. **apply** executes it; **allow destructive** includes DROP/ALTER. |
| **Sync** | `sync [--dry-run] [--prune]` | Stream + UPSERT source rows into the sink. **write** applies; **prune** deletes rows absent from the source. |

The result is rendered below; **Copy** puts it on the clipboard. Work runs on
Tokio (iced's `tokio` executor feature), so the UI stays responsive.

#### Destructive runs are confirmed

**Migrate** (without _apply_) and **Sync** (without _write_) are dry-runs and
execute immediately. When _apply_ / _write_ is enabled, the run button turns
red and pressing it does **not** execute — it raises a **Confirm / Cancel**
prompt first. Only **Confirm** runs the destructive operation. Changing the
operation or toggling _apply_ / _write_ clears a pending confirmation.

Errors in either tab are shown in the status line in the theme's danger color.

## Notes

- Linux needs the usual windowing/GPU runtime libraries available at run time
  (X11/Wayland + a Vulkan/GL driver); no extra build-time system headers are
  required.
- This crate is **not** wired into CI (which builds the CLI `apps/cli` only).
  Build it locally with `cargo build`.
