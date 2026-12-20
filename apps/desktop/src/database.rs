//! The Database view's state and update logic: a config-driven client
//! mirroring the CLI's subcommands (query, schema introspection, check, diff,
//! migrate, sync) against the backends declared in a `db-tabula.toml`, or a
//! saved connection. The widget tree lives in `database_view.rs`; the Query
//! op's tabbed consoles (state + tab bar + run routing) live in
//! `query_tabs.rs`.

use std::path::PathBuf;

use db_tabula::conn;

use iced::widget::text_editor;
use iced::{Element, Task};

use crate::database_view;
use crate::db_ops::{self, Backend, Fmt, Op, RunOutput, Target};
use crate::explorer;
use crate::grid_edit::EditContext;
use crate::grid_model::{self, RowLimit};
use crate::history_view;
use crate::i18n::Strings;
use crate::query_tabs::{PendingHistory, QueryTab, TabRunResult};

const DEMO_QUERY: &str = "SELECT 1 AS one;";

/// The pick-list entry meaning "use the config file, not a saved connection".
pub(crate) const CONFIG_LABEL: &str = "(config)";

/// Messages produced by the Database view.
#[derive(Debug, Clone)]
pub enum Message {
    ConfigPathChanged(String),
    /// Cancel the in-flight op: abort its task and unfreeze the controls.
    CancelOp,
    Browse,
    Browsed(Option<PathBuf>),
    Op(Op),
    Backend(Backend),
    Conn(Option<String>),
    QueryEdited(text_editor::Action),
    Format(Fmt),
    /// The row-limit picker (client-side cap applied after fetch).
    Limit(RowLimit),
    /// Query: run the script as one transaction (all or nothing) instead of
    /// statement by statement.
    ToggleAtomic(bool),
    TableChanged(String),
    ToggleDdl(bool),
    ToggleApply(bool),
    ToggleAllowDestructive(bool),
    ToggleWrite(bool),
    TogglePrune(bool),
    /// Relations: check each candidate against the data.
    ToggleRelVerify(bool),
    /// Relations: also search the data for role-named references.
    ToggleRelDiscover(bool),
    /// Relations: append the migration that declares what the data honours.
    ToggleRelMigration(bool),
    Run,
    /// Show the backend's execution plan for the current SQL (Query op only;
    /// never recorded to history — it does not execute the query).
    Explain,
    ConfirmRun,
    CancelRun,
    /// A non-Query op finished (Schema/Check/Diff/Migrate/Sync — these are
    /// not tabbed, so the result always lands in [`Database::other_output`]).
    Finished(Result<RunOutput, String>),
    /// A Query or EXPLAIN run finished, tagged with its originating tab (see
    /// [`TabRunResult`]) so it lands in the right tab even if the user
    /// switched, closed, or reordered tabs while it was in flight.
    TabFinished(TabRunResult),
    Copy,
    /// A sort/select interaction from the results grid (`grid.rs`), applied
    /// to the active tab.
    Grid(grid_model::Event),
    /// The results-toolbar filter box changed (active tab).
    FilterChanged(String),
    /// Copy the selected cell's raw value.
    CopyCell,
    /// Copy the selected cell's whole row, tab-separated.
    CopyRow,
    /// Export the current (filtered + sorted) grid view via a save dialog.
    SaveResults,
    /// The export dialog finished (`None` = cancelled).
    ResultsSaved(Option<Result<(PathBuf, usize), String>>),
    /// A message for the object-explorer panel (`explorer.rs`).
    Explorer(explorer::Message),
    /// A message for the query-history panel (`history_view.rs`).
    History(history_view::Message),
    /// Toggle inline edit mode on the active tab's editable preview grid.
    ToggleEdit,
    /// Discard all pending cell edits on the active tab (nothing was sent,
    /// so no confirm).
    DiscardEdits,
    /// Request applying the active tab's pending cell edits: validates and
    /// builds the UPDATE batch, then opens the destructive confirmation
    /// modal.
    ApplyEdits,
    /// The UPDATE batch finished (`Ok(n)` = statements applied), tagged with
    /// the tab it was launched from.
    EditsApplied(u64, Result<usize, String>),
    /// Open a new query tab and activate it (Ctrl/Cmd+T; capped at
    /// [`crate::query_tabs::MAX_TABS`]).
    NewTab,
    /// Switch the active tab by position.
    SwitchTab(usize),
    /// Request closing tab `id` (its own `×`, or Ctrl/Cmd+W on the active
    /// tab): closes immediately if it has no pending edits, otherwise opens
    /// the confirmation modal.
    CloseTabRequest(u64),
}

impl Message {
    /// Whether this message changes a control that describes the next run —
    /// dropped while a run is in flight so its result can't mislabel itself.
    fn mutates_controls(&self) -> bool {
        matches!(
            self,
            Message::ConfigPathChanged(_)
                | Message::Browse
                | Message::Browsed(_)
                | Message::Op(_)
                | Message::Backend(_)
                | Message::Conn(_)
                | Message::Format(_)
                | Message::Limit(_)
                | Message::ToggleAtomic(_)
                | Message::TableChanged(_)
                | Message::ToggleDdl(_)
                | Message::ToggleApply(_)
                | Message::ToggleAllowDestructive(_)
                | Message::ToggleWrite(_)
                | Message::TogglePrune(_)
                | Message::ToggleRelVerify(_)
                | Message::ToggleRelDiscover(_)
                | Message::ToggleRelMigration(_)
        )
    }
}

/// State for the Database view. Fields are crate-visible so the widget tree
/// in `database_view.rs` can read them directly.
pub struct Database {
    pub(crate) config_path: String,
    pub(crate) op: Op,
    /// The op the schema-tools segment last showed, so flipping to Query
    /// and back restores the tool instead of resetting to Schema. Never
    /// `Op::Query`.
    pub(crate) last_tool_op: Op,
    pub(crate) backend: Backend,
    pub(crate) saved_conns: Vec<String>,
    pub(crate) conn: Option<String>,
    pub(crate) format: Fmt,
    /// Client-side row cap for query runs (applied right after fetch).
    pub(crate) limit: RowLimit,
    pub(crate) atomic: bool, // query: one transaction instead of one by one
    pub(crate) table: String,
    pub(crate) ddl: bool,
    pub(crate) apply: bool, // migrate: execute the DDL (vs dry-run)
    pub(crate) allow_destructive: bool, // migrate: include DROP/ALTER
    pub(crate) write: bool, // sync: write to the target (vs dry-run)
    pub(crate) prune: bool, // sync: delete rows absent from source
    pub(crate) rel_verify: bool, // relations: check candidates against the data
    pub(crate) rel_discover: bool, // relations: search the data for role names
    pub(crate) rel_migration: bool, // relations: write the declaring migration
    /// The action awaiting modal confirmation, if any (destructive run, the
    /// grid editor's UPDATE batch, or closing a tab with pending edits).
    pub(crate) confirm: Option<Confirm>,
    /// The Query op's consoles — see `query_tabs.rs`. Never empty; `active_tab`
    /// is always a valid index into it.
    pub(crate) tabs: Vec<QueryTab>,
    pub(crate) active_tab: usize,
    /// Monotonic counter for the next tab's id — never reused, even across
    /// closes, so an in-flight run's routing id can never collide with a
    /// tab created after it.
    pub(crate) next_tab_id: u64,
    /// The result of the last non-Query op (Schema/Check/Diff/Migrate/Sync —
    /// these are not tabbed). `None` while a Query result is showing (the
    /// results area reads [`Database::current_output`], which switches on
    /// `op`).
    pub(crate) other_output: Option<RunOutput>,
    status: String,
    error: bool,
    pub(crate) running: bool,
    /// Abort handle for the in-flight op's task. A long-running query (or a
    /// hung server) must never hold the view hostage: Cancel aborts the task
    /// — the result future is dropped, so nothing lands later — and unfreezes
    /// the controls immediately. `None` whenever `running` is false.
    pub(crate) abort: Option<iced::task::Handle>,
    /// The object-explorer panel (table listing, introspection, SQL
    /// generation). Its loaded state is tied to the connection selection and
    /// invalidated when that changes.
    pub(crate) explorer: explorer::Explorer,
    /// The query-history panel (persisted store in `history.rs`).
    pub(crate) history: history_view::HistoryPanel,
}

/// An action gated behind the confirmation modal.
pub(crate) enum Confirm {
    /// A destructive Run (migrate apply / sync write).
    Run,
    /// The grid editor's Apply: the tab it applies to, and the pre-built,
    /// validated UPDATE statements.
    ApplyEdits(u64, Vec<String>),
    /// Closing tab `id`, which has pending cell edits that would be lost.
    CloseTab(u64),
}

impl Default for Database {
    fn default() -> Self {
        Self {
            config_path: String::new(),
            op: Op::Query,
            last_tool_op: Op::Schema,
            backend: Backend::Source,
            saved_conns: conn::load()
                .map(|s| s.into_keys().collect())
                .unwrap_or_default(),
            conn: None,
            format: Fmt::Table,
            limit: RowLimit::default(),
            atomic: false,
            table: String::new(),
            ddl: false,
            apply: false,
            allow_destructive: false,
            write: false,
            prune: false,
            // Checking is one query per candidate, so it is on by default;
            // discovery reads whole columns, so it is a deliberate choice.
            rel_verify: true,
            rel_discover: false,
            rel_migration: false,
            confirm: None,
            // `App::default()` retranslates the seed tab's title immediately
            // after construction if the persisted language isn't English
            // (see `retranslate_default_status`), same as the status line.
            tabs: vec![QueryTab::seeded(
                1,
                (crate::i18n::EN.database.tab_title_default)(1),
                DEMO_QUERY,
            )],
            active_tab: 0,
            next_tab_id: 2,
            other_output: None,
            status: crate::i18n::EN.database.status_default.into(),
            error: false,
            running: false,
            abort: None,
            explorer: explorer::Explorer::default(),
            history: history_view::HistoryPanel::default(),
        }
    }
}

impl Database {
    /// The current status line and whether it should render as an error.
    pub fn status(&self) -> (&str, bool) {
        (&self.status, self.error)
    }

    /// Set the status line (used by the result-grid handlers split out into
    /// `database_results.rs`, which can't touch the private fields directly).
    pub(crate) fn set_status(&mut self, message: impl Into<String>, error: bool) {
        self.status = message.into();
        self.error = error;
    }

    /// Whether a running op should tint the status dot amber.
    pub fn running(&self) -> bool {
        self.running
    }

    /// Make `task` cancellable and remember its abort handle — every
    /// dispatch that sets `running = true` returns through here, so Cancel
    /// always has a handle to abort.
    pub(crate) fn track_run(&mut self, task: Task<Message>) -> Task<Message> {
        let (task, handle) = task.abortable();
        self.abort = Some(handle);
        task
    }

    /// The output to render in the results area: the active tab's for the
    /// Query op, the shared non-tabbed field for every other op. `RunOutput`
    /// is only ever `Grid` when this returns the Query-op branch — every
    /// other op wraps its text in `Text` (see `db_ops`'s `as_text` wrapper),
    /// so grid rendering (`database_view.rs`) can safely assume Query-tab
    /// state (`edit_ctx`/`edit`/`grid_view`) applies whenever it sees a Grid.
    pub(crate) fn current_output(&self) -> Option<&RunOutput> {
        if self.op == Op::Query {
            self.active_tab().output.as_ref()
        } else {
            self.other_output.as_ref()
        }
    }

    /// A short context string for the bottom status bar's right side — the
    /// op plus the same target summary the Connection card header shows.
    /// `Op`'s `Display` (Query/Schema/…) is left untranslated — it names the
    /// CLI-parity subcommand, a technical identifier, not prose.
    pub fn context(&self, s: &Strings) -> String {
        let base = match self.target_summary(s) {
            Some(target) => format!("{} · {target}", self.op),
            None => self.op.to_string(),
        };
        match self.explorer.table_count() {
            Some(n) => format!("{base} · {}", (s.database.context_table_count)(n)),
            None => base,
        }
    }

    /// Whether the target portion of [`can_run`](Self::can_run) is satisfied:
    /// a saved connection covers the op, or a config path is set. Gates the
    /// explorer's "Load tables" button the same way Run is gated.
    pub(crate) fn target_valid(&self) -> bool {
        self.conn_selected() || !self.config_path.trim().is_empty()
    }

    /// The live one-line summary of the resolved target — the single source
    /// of truth shown in the Connection card header, the explorer's pre-load
    /// hint, and the status bar context. `None` means no target is set
    /// (rendered as a dim "no target").
    pub(crate) fn target_summary(&self, s: &Strings) -> Option<String> {
        if self.conn_selected() {
            Some((s.database.target_summary_conn)(
                self.conn.as_deref().unwrap_or_default(),
            ))
        } else {
            let path = self.config_path.trim();
            (!path.is_empty()).then(|| {
                // The file name keeps the caption short; fall back to the raw
                // input while a partial path is being typed.
                let file = std::path::Path::new(path)
                    .file_name()
                    .map(|f| f.to_string_lossy().into_owned())
                    .unwrap_or_else(|| path.to_string());
                (s.database.target_summary_config)(&file, &self.backend.to_string())
            })
        }
    }

    /// Whether a confirmation modal should be showing (destructive run, the
    /// grid editor's Apply, or closing a tab with pending edits).
    pub fn confirm_pending(&self) -> bool {
        self.confirm.is_some()
    }

    /// Title for the confirmation modal, specific to the pending action.
    pub fn confirm_title(&self, s: &Strings) -> &'static str {
        match self.confirm {
            Some(Confirm::ApplyEdits(..)) => s.database.confirm_apply_title,
            Some(Confirm::CloseTab(_)) => s.database.confirm_close_tab_title,
            _ => s.database.confirm_destructive_title,
        }
    }

    /// Body copy for the confirmation modal, specific to the pending action.
    pub fn confirm_body(&self, s: &Strings) -> String {
        match &self.confirm {
            Some(Confirm::ApplyEdits(tab_id, stmts)) => {
                let table = self
                    .tab(*tab_id)
                    .and_then(|t| t.edit_ctx.as_ref())
                    .map(|c| c.display_table())
                    .unwrap_or_else(|| s.database.fallback_the_table.into());
                let target = self
                    .target_summary(s)
                    .unwrap_or_else(|| s.database.fallback_current_target.into());
                return (s.database.confirm_apply_body)(stmts.len(), &table, &target);
            }
            Some(Confirm::CloseTab(tab_id)) => {
                let n = self.tab(*tab_id).map(|t| t.edit.pending.len()).unwrap_or(0);
                return (s.database.confirm_close_tab_body)(n);
            }
            _ => {}
        }
        match self.op {
            Op::Migrate => s.database.confirm_migrate_body,
            Op::Sync => s.database.confirm_sync_body,
            _ => s.database.confirm_generic_body,
        }
        .to_string()
    }

    /// Handle Ctrl/Cmd+Enter: run the primary action (gated by confirmation
    /// the same way the Run button is).
    pub fn run_shortcut(&mut self, s: &Strings) -> Task<Message> {
        self.update(Message::Run, s)
    }

    /// Handle Ctrl/Cmd+T: open a new tab — but not while a modal or the
    /// in-cell editor has focus (mirrors [`Self::escape`]'s precedence chain,
    /// so the shortcut can't fire underneath something that should consume
    /// keyboard input first).
    pub fn new_tab_shortcut(&mut self, s: &Strings) -> Task<Message> {
        if self.modal_or_editor_open() {
            return Task::none();
        }
        self.update(Message::NewTab, s)
    }

    /// Handle Ctrl/Cmd+W: request closing the active tab — same guard as
    /// [`Self::new_tab_shortcut`].
    pub fn close_tab_shortcut(&mut self, s: &Strings) -> Task<Message> {
        if self.modal_or_editor_open() {
            return Task::none();
        }
        let id = self.active_tab_id();
        self.update(Message::CloseTabRequest(id), s)
    }

    /// Whether a confirmation modal, the history-clear confirmation, or the
    /// active tab's in-cell editor is open — the shared precedence gate for
    /// Escape and the new tab shortcuts.
    fn modal_or_editor_open(&self) -> bool {
        self.confirm.is_some()
            || self.history.clear_pending()
            || self.active_tab().edit.editing.is_some()
    }

    /// Handle Escape: cancel a pending confirmation modal (destructive run /
    /// apply edits / close tab), a pending clear-history confirmation, or an
    /// open in-cell editor — in that order.
    pub fn escape(&mut self, s: &Strings) -> Task<Message> {
        if self.confirm.is_some() {
            self.update(Message::CancelRun, s)
        } else if self.history.clear_pending() {
            self.update(Message::History(history_view::Message::ClearCancel), s)
        } else if self.active_tab().edit.editing.is_some() {
            self.active_tab_mut().edit.cancel_editing();
            Task::none()
        } else {
            Task::none()
        }
    }

    /// Whether the clear-history confirmation modal should be showing
    /// (rendered by the app shell, like the destructive-run modal).
    pub fn history_clear_pending(&self) -> bool {
        self.history.clear_pending()
    }

    /// Whether the current operation + flags would write to the sink.
    pub(crate) fn is_destructive(&self) -> bool {
        match self.op {
            Op::Migrate => self.apply,
            Op::Sync => self.write,
            _ => false,
        }
    }

    /// Whether a saved connection is applicable to (and selected for) the
    /// current operation. Query, Schema and Relations can target saved connections.
    pub(crate) fn conn_selected(&self) -> bool {
        matches!(self.op, Op::Query | Op::Schema | Op::Relations) && self.conn.is_some()
    }

    /// Whether the current inputs could possibly succeed — used to disable
    /// the Run button predictively instead of failing after a click:
    /// every op needs a config path unless a saved connection covers it, and
    /// a Schema run against a saved connection needs an explicit table.
    pub(crate) fn can_run(&self) -> bool {
        if self.conn_selected() {
            match self.op {
                Op::Schema => !self.table.trim().is_empty(),
                _ => true,
            }
        } else {
            !self.config_path.trim().is_empty()
        }
    }

    pub fn update(&mut self, message: Message, s: &Strings) -> Task<Message> {
        // While a run is in flight, every control that describes the run
        // (op, backend, connection, config, format, table, flags) is frozen:
        // the widgets are disabled in `database_view`, and — because a result
        // landing after a control change would mislabel itself — the messages
        // are dropped here too (a picker can't be disabled in iced 0.14, and
        // dialogs opened before the run can report back after it started).
        if self.running && message.mutates_controls() {
            return Task::none();
        }
        match message {
            Message::ConfigPathChanged(path) => {
                self.config_path = path;
                self.explorer.invalidate();
                Task::none()
            }
            Message::Browse => Task::perform(db_ops::browse_config(), Message::Browsed),
            Message::Browsed(Some(path)) => {
                self.config_path = path.display().to_string();
                self.explorer.invalidate();
                Task::none()
            }
            Message::Browsed(None) => Task::none(),
            Message::Op(op) => {
                self.op = op;
                if op != Op::Query {
                    self.last_tool_op = op;
                }
                self.confirm = None;
                Task::none()
            }
            Message::Backend(b) => {
                self.backend = b;
                self.explorer.invalidate();
                Task::none()
            }
            Message::Conn(name) => {
                self.conn = name;
                self.explorer.invalidate();
                Task::none()
            }
            Message::QueryEdited(action) => {
                self.active_tab_mut().editor.perform(action);
                Task::none()
            }
            Message::Format(fmt) => {
                self.format = fmt;
                Task::none()
            }
            Message::Limit(limit) => {
                self.limit = limit;
                Task::none()
            }
            Message::ToggleAtomic(on) => {
                self.atomic = on;
                Task::none()
            }
            Message::TableChanged(t) => {
                self.table = t;
                Task::none()
            }
            Message::ToggleDdl(on) => {
                self.ddl = on;
                Task::none()
            }
            Message::ToggleApply(on) => {
                self.apply = on;
                self.confirm = None;
                Task::none()
            }
            Message::ToggleAllowDestructive(on) => {
                self.allow_destructive = on;
                Task::none()
            }
            Message::ToggleWrite(on) => {
                self.write = on;
                self.confirm = None;
                Task::none()
            }
            Message::TogglePrune(on) => {
                self.prune = on;
                Task::none()
            }
            Message::ToggleRelVerify(on) => {
                self.rel_verify = on;
                Task::none()
            }
            Message::ToggleRelDiscover(on) => {
                self.rel_discover = on;
                Task::none()
            }
            Message::ToggleRelMigration(on) => {
                self.rel_migration = on;
                Task::none()
            }
            Message::CancelOp => {
                // Abort the in-flight task: its future is dropped, so no
                // stale TabFinished/EditsApplied can arrive afterwards.
                if let Some(handle) = self.abort.take() {
                    handle.abort();
                }
                if self.running {
                    self.running = false;
                    self.error = false;
                    self.status = s.database.status_cancelled.into();
                }
                Task::none()
            }
            Message::Run => {
                // Regression guard (review D-9): while any confirmation
                // modal is pending, `Run` must be a strict no-op. It
                // previously fell through `is_destructive() && !confirm_pending`
                // on the second press — so a double Ctrl+Enter (or Enter key
                // repeat) started a destructive run without the user ever
                // confirming. Only `ConfirmRun` (the modal's button) may start
                // it; `CancelRun`/Escape clears the pending state.
                if self.confirm.is_some() {
                    return Task::none();
                }
                // `can_run` mirrors the Run button's disabled state so the
                // keyboard shortcut can't start an impossible run either.
                if self.running || !self.can_run() {
                    return Task::none();
                }
                if self.is_destructive() {
                    self.confirm = Some(Confirm::Run);
                    return Task::none();
                }
                self.start_run(self.active_tab_id(), None, s)
            }
            Message::Explain => {
                // Same gates as Run (minus the destructive confirmation:
                // EXPLAIN never writes), plus the op check — the button only
                // exists for Query, but the shared shortcut path must not be
                // able to start one from another op.
                if self.running || self.confirm.is_some() || self.op != Op::Query || !self.can_run()
                {
                    return Task::none();
                }
                self.running = true;
                self.error = false;
                self.status = s.database.status_explaining.into();
                let tab_id = self.active_tab_id();
                let sql = self.active_tab().editor.text();
                // Not a query execution: `history` stays `None` so the
                // result is not recorded to the query history.
                let task = Task::perform(
                    db_ops::run_explain(self.current_target(), sql),
                    move |result| {
                        Message::TabFinished(TabRunResult {
                            tab_id,
                            result,
                            edit_ctx: None,
                            history: None,
                        })
                    },
                );
                self.track_run(task)
            }
            Message::ConfirmRun => match self.confirm.take() {
                Some(Confirm::Run) => {
                    if self.running {
                        return Task::none();
                    }
                    self.start_run(self.active_tab_id(), None, s)
                }
                Some(Confirm::ApplyEdits(tab_id, statements)) => {
                    if self.running {
                        return Task::none();
                    }
                    self.start_apply(tab_id, statements, s)
                }
                // Closing a tab is synchronous and doesn't start anything, so
                // — unlike Run/ApplyEdits — it isn't blocked by a run in
                // flight (possibly for a *different* tab; possibly even this
                // one, in which case its eventual result finds no such tab
                // and is dropped gracefully — see `Message::TabFinished`).
                Some(Confirm::CloseTab(id)) => {
                    self.force_close_tab(id, s);
                    Task::none()
                }
                None => Task::none(),
            },
            Message::CancelRun => {
                self.confirm = None;
                self.status = s.database.status_cancelled.into();
                self.error = false;
                Task::none()
            }
            Message::Finished(result) => {
                self.running = false;
                self.abort = None;
                match result {
                    Ok(out) => {
                        self.other_output = Some(out);
                        self.status = s.database.status_done.into();
                        self.error = false;
                    }
                    Err(e) => {
                        // Errors are redacted at the source (`db_ops`), but
                        // scrub once more here so no future call site can
                        // leak a connection secret into the status bar.
                        self.status = format!(
                            "{} {}",
                            s.common.error_prefix,
                            crate::redact::redact_secrets(&e)
                        );
                        self.error = true;
                    }
                }
                Task::none()
            }
            // Body lives in `query_tabs.rs` (routing/dropped-result handling
            // is tab bookkeeping — see that module's doc for the rationale).
            Message::TabFinished(r) => self.handle_tab_finished(r, s),
            // Result-grid interactions: handlers live in `database_results.rs`.
            Message::Copy => self.copy_output(),
            Message::Grid(event) => self.on_grid_event(event),
            Message::FilterChanged(filter) => {
                self.active_tab_mut().grid_view.filter = filter;
                Task::none()
            }
            Message::CopyCell => self.copy_cell(),
            Message::CopyRow => self.copy_row(),
            Message::SaveResults => self.save_results(),
            Message::ResultsSaved(result) => {
                self.results_saved(result);
                Task::none()
            }
            Message::Explorer(m) => {
                let target = self.current_target();
                let (task, effect) = self.explorer.update(m, target, s);
                let task = task.map(Message::Explorer);
                match effect {
                    explorer::Effect::None => task,
                    explorer::Effect::Status(msg, err) => {
                        self.status = msg;
                        self.error = err;
                        task
                    }
                    explorer::Effect::SetQuery(sql) => {
                        self.active_tab_mut().editor = text_editor::Content::with_text(&sql);
                        self.status = s.database.status_sql_template_generated.into();
                        self.error = false;
                        task
                    }
                    explorer::Effect::RunQuery(sql, edit_ctx, title) => {
                        // Preview switches the op and starts a run, so it
                        // must respect the same locks a manual run does (the
                        // Preview button is also disabled while running).
                        // It targets the ACTIVE tab (see `query_tabs.rs`'s
                        // module doc for the rationale), overwriting its
                        // content and retitling it to the previewed table.
                        if self.running {
                            return task;
                        }
                        self.active_tab_mut().editor = text_editor::Content::with_text(&sql);
                        self.retitle_active_tab(&title);
                        self.op = Op::Query;
                        self.confirm = None;
                        if !self.can_run() {
                            self.status = s.database.status_set_config_or_conn.into();
                            self.error = true;
                            return task;
                        }
                        Task::batch([task, self.start_run(self.active_tab_id(), edit_ctx, s)])
                    }
                }
            }
            Message::History(m) => match self.history.update(m, s) {
                history_view::Effect::None => Task::none(),
                history_view::Effect::Status(msg, err) => {
                    self.status = msg;
                    self.error = err;
                    Task::none()
                }
                history_view::Effect::SetQuery(sql) => {
                    self.active_tab_mut().editor = text_editor::Content::with_text(&sql);
                    // Surface the editor by switching to the Query op — but
                    // not while a run is in flight, when the op is frozen so
                    // its result can't mislabel itself.
                    if !self.running {
                        self.op = Op::Query;
                        self.confirm = None;
                    }
                    self.status = s.database.status_history_loaded.into();
                    self.error = false;
                    Task::none()
                }
                history_view::Effect::RunQuery(sql) => {
                    // Same gates as the explorer's Preview: never stacked on
                    // a run in flight, and only when the inputs can succeed.
                    // Targets the ACTIVE tab, same as Explorer's Preview.
                    if self.running {
                        return Task::none();
                    }
                    self.active_tab_mut().editor = text_editor::Content::with_text(&sql);
                    self.op = Op::Query;
                    self.confirm = None;
                    if !self.can_run() {
                        self.status = s.database.status_set_config_or_conn.into();
                        self.error = true;
                        return Task::none();
                    }
                    self.start_run(self.active_tab_id(), None, s)
                }
                history_view::Effect::Copy(sql) => {
                    self.status = s.database.status_copied_sql.into();
                    self.error = false;
                    iced::clipboard::write(sql)
                }
            },
            Message::ToggleEdit => {
                let tab = self.active_tab_mut();
                tab.edit.on = !tab.edit.on;
                if !tab.edit.on {
                    // Leaving edit mode closes the cell editor; pending edits
                    // are kept (and stay visible) — nothing is discarded
                    // silently. Discard/Apply remain available in the bar.
                    tab.edit.cancel_editing();
                }
                Task::none()
            }
            Message::DiscardEdits => {
                let tab = self.active_tab_mut();
                let n = tab.edit.pending.len();
                tab.edit.pending.clear();
                tab.edit.cancel_editing();
                self.set_status((s.database.status_discarded)(n), false);
                Task::none()
            }
            // Bodies live in `query_tabs.rs`, alongside the per-tab edit
            // state they operate on.
            Message::ApplyEdits => self.handle_apply_edits_request(s),
            Message::EditsApplied(tab_id, result) => self.handle_edits_applied(tab_id, result, s),
            Message::NewTab => {
                self.new_tab(s);
                Task::none()
            }
            Message::SwitchTab(index) => {
                self.switch_tab(index);
                Task::none()
            }
            Message::CloseTabRequest(id) => {
                let pending = self.tab(id).map(|t| t.edit.pending.len()).unwrap_or(0);
                if pending > 0 {
                    self.confirm = Some(Confirm::CloseTab(id));
                } else {
                    self.force_close_tab(id, s);
                }
                Task::none()
            }
        }
    }

    /// The connection target for the object explorer and EXPLAIN runs: the
    /// saved connection whenever one is selected (the picker keeps its
    /// selection even while an op that can't use it is showing), otherwise
    /// the config path plus the source/sink backend picker — the same
    /// resolution the run functions use.
    pub(crate) fn current_target(&self) -> Target {
        Target {
            conn: self.conn.clone(),
            path: self.config_path.clone(),
            backend: self.backend,
        }
    }

    /// The history-entry target descriptor for the run being launched:
    /// `conn:<name>` for a saved connection, `config:<path>:<source|sink>`
    /// for a config-file backend.
    fn history_target(&self) -> String {
        if self.conn_selected() {
            format!("conn:{}", self.conn.as_deref().unwrap_or_default())
        } else {
            format!("config:{}:{}", self.config_path, self.backend)
        }
    }

    /// Start the selected database operation, routing it to the same
    /// `db_tabula` library call the CLI uses. Queries report structured
    /// [`RunOutput`]; every other op's text is wrapped in
    /// [`RunOutput::Text`].
    ///
    /// Non-Query ops report back via `Finished` into
    /// [`Database::other_output`]; Query reports back via `TabFinished`,
    /// tagged with `tab_id` — the SQL is read from that tab (not necessarily
    /// the active one: `EditsApplied`'s post-write refresh targets whichever
    /// tab the edit happened in). `edit_ctx` is the editing provenance of an
    /// explorer Preview (see `grid_edit.rs`); every other caller passes
    /// `None`, which is what keeps ad-hoc results view-only.
    pub(crate) fn start_run(
        &mut self,
        tab_id: u64,
        edit_ctx: Option<Box<EditContext>>,
        s: &Strings,
    ) -> Task<Message> {
        let Some(sql) = self.tab(tab_id).map(|t| t.editor.text()) else {
            return Task::none();
        };
        self.running = true;
        self.error = false;
        self.status = s.database.run_label_running.into();

        // Only Query runs are recorded to the history — snapshotted now (SQL,
        // target, start time) so the entry says exactly what was launched.
        // This deliberately covers the demo-grid hook below too, so the
        // history flow can be exercised without a live database.
        let history = (self.op == Op::Query).then(|| PendingHistory {
            sql: sql.trim_end().to_string(),
            target: self.history_target(),
            started: std::time::Instant::now(),
        });

        // Dev/demo hook: with `DB_TABULA_GUI_DEMO_GRID=1`, a Table-format
        // query run short-circuits to fabricated grid data so the grid can
        // be exercised (and screenshotted) without a live database. A Preview
        // carrying edit provenance fabricates rows shaped like the previewed
        // table, so the inline-editing flow is reachable headlessly too.
        // Debug builds only — a release build must never be able to
        // substitute fabricated results for real ones via an env variable.
        #[cfg(debug_assertions)]
        if self.op == Op::Query
            && self.format == Fmt::Table
            && std::env::var("DB_TABULA_GUI_DEMO_GRID").is_ok_and(|v| v == "1")
        {
            let grid = match &edit_ctx {
                Some(ctx) => db_ops::demo_grid_for(&ctx.schema),
                None => db_ops::demo_grid(),
            };
            return Task::done(Message::TabFinished(TabRunResult {
                tab_id,
                result: Ok(RunOutput::Grid(grid)),
                edit_ctx,
                history,
            }));
        }

        /// Wrap a plain-text op future for `Task::perform`.
        async fn as_text(
            fut: impl std::future::Future<Output = Result<String, String>>,
        ) -> Result<RunOutput, String> {
            fut.await.map(RunOutput::Text)
        }

        let path = self.config_path.clone();
        let limit = self.limit.to_count();
        let task = match self.op {
            // One transaction: executed, not queried, so the result is a
            // confirmation line rather than rows.
            Op::Query if self.atomic => {
                let target = match self.conn.clone() {
                    Some(name) => db_ops::Target::saved(name),
                    None => db_ops::Target {
                        conn: None,
                        path,
                        backend: self.backend,
                    },
                };
                Task::perform(db_ops::run_query_atomic(target, sql), move |result| {
                    Message::TabFinished(TabRunResult {
                        tab_id,
                        result,
                        edit_ctx,
                        history,
                    })
                })
            }
            Op::Query => match self.conn.clone() {
                Some(name) => Task::perform(
                    db_ops::run_query_conn(name, sql, self.format.to_query(), limit),
                    move |result| {
                        Message::TabFinished(TabRunResult {
                            tab_id,
                            result,
                            edit_ctx,
                            history,
                        })
                    },
                ),
                None => Task::perform(
                    db_ops::run_query(path, sql, self.backend, self.format.to_query(), limit),
                    move |result| {
                        Message::TabFinished(TabRunResult {
                            tab_id,
                            result,
                            edit_ctx,
                            history,
                        })
                    },
                ),
            },
            Op::Schema => {
                let t = self.table.trim().to_string();
                match self.conn.clone() {
                    // A saved connection has no configured default table, so
                    // the explicit table is required (enforced by `can_run`).
                    Some(name) => Task::perform(
                        as_text(db_ops::run_schema_conn(name, t, self.ddl)),
                        Message::Finished,
                    ),
                    None => {
                        let table = (!t.is_empty()).then_some(t);
                        Task::perform(
                            as_text(db_ops::run_schema(path, table, self.ddl)),
                            Message::Finished,
                        )
                    }
                }
            }
            Op::Check => Task::perform(as_text(db_ops::run_check(path)), Message::Finished),
            Op::Diff => Task::perform(as_text(db_ops::run_diff(path)), Message::Finished),
            Op::Migrate => Task::perform(
                as_text(db_ops::run_migrate(
                    path,
                    self.apply,
                    self.allow_destructive,
                )),
                Message::Finished,
            ),
            Op::Sync => Task::perform(
                as_text(db_ops::run_sync(path, self.write, self.prune)),
                Message::Finished,
            ),
            Op::Relations => {
                let target = match self.conn.clone() {
                    Some(name) => db_ops::Target::saved(name),
                    None => db_ops::Target {
                        conn: None,
                        path,
                        backend: self.backend,
                    },
                };
                Task::perform(
                    as_text(db_ops::run_relations(
                        target,
                        db_ops::RelationsOptions {
                            verify: self.rel_verify,
                            discover: self.rel_discover,
                            migration: self.rel_migration,
                        },
                    )),
                    Message::Finished,
                )
            }
        };
        self.track_run(task)
    }

    /// The Database view body (widget tree in `database_view.rs`).
    pub fn view<'a>(&'a self, s: &'a Strings) -> Element<'a, Message> {
        database_view::view(self, s)
    }

    /// Reset the status line to the current language's idle default, but
    /// only if it still holds *some* language's idle default (see
    /// [`crate::studio::Studio::retranslate_default_status`] for the same
    /// pattern and rationale). Also retranslates the seed tab's
    /// still-default title the same way — it's the only tab that can exist
    /// before a language switch, since `App::default()` runs before the user
    /// can open more.
    pub fn retranslate_default_status(&mut self, s: &Strings) {
        use crate::i18n::{EN, JA};
        if self.status == EN.database.status_default || self.status == JA.database.status_default {
            self.status = s.database.status_default.to_string();
        }
        for tab in &mut self.tabs {
            let en_default = (EN.database.tab_title_default)(tab.id);
            let ja_default = (JA.database.tab_title_default)(tab.id);
            if tab.title == en_default || tab.title == ja_default {
                tab.title = (s.database.tab_title_default)(tab.id);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db_ops::GridData;

    /// Cancel must unfreeze the view immediately: `running` clears, the
    /// status says cancelled (not an error), and the frozen-controls gate
    /// releases. This is the state-machine half of the guarantee; the task
    /// half (the aborted future never delivers) is iced's `Handle::abort`.
    #[test]
    fn cancel_op_unfreezes_a_running_view() {
        use crate::i18n::EN;
        let mut db = Database {
            running: true,
            ..Default::default()
        };

        // While running, control mutations are dropped (frozen)...
        let _ = db.update(Message::TableChanged("t".into()), &EN);
        assert_eq!(db.table, "", "controls must stay frozen while running");

        let _ = db.update(Message::CancelOp, &EN);
        assert!(!db.running, "cancel must clear the running flag");
        assert!(db.abort.is_none());
        let (status, error) = db.status();
        assert_eq!(status, EN.database.status_cancelled);
        assert!(!error, "a cancel is not an error state");

        // ...and after cancel they work again.
        let _ = db.update(Message::TableChanged("t".into()), &EN);
        assert_eq!(db.table, "t", "controls must unfreeze after cancel");
    }

    /// Cancel while idle is a harmless no-op — it must not overwrite the
    /// status line of a finished run.
    #[test]
    fn cancel_op_while_idle_changes_nothing() {
        use crate::i18n::EN;
        let mut db = Database::default();
        let before = db.status().0.to_string();
        let _ = db.update(Message::CancelOp, &EN);
        assert!(!db.running);
        assert_eq!(db.status().0, before);
    }
    use crate::i18n::EN;
    use crate::query_tabs::TabRunResult;

    fn grid(text: &str) -> RunOutput {
        RunOutput::Grid(GridData {
            columns: vec!["c".into()],
            rows: vec![vec![Some(text.into())]],
            row_count: 1,
            limited: false,
        })
    }

    /// The originating-tab routing contract: a run tagged with tab A's id
    /// must update tab A even after the user switched the active tab to B —
    /// and must never touch B.
    #[test]
    fn tab_finished_routes_to_originating_tab_not_active_tab() {
        let mut db = Database::default();
        let tab_a = db.active_tab_id();
        db.new_tab(&EN);
        let tab_b = db.active_tab_id();
        assert_ne!(tab_a, tab_b);
        assert_eq!(db.active_tab, 1, "tab B is active");

        db.running = true;
        let r = TabRunResult {
            tab_id: tab_a,
            result: Ok(grid("hello")),
            edit_ctx: None,
            history: None,
        };
        let _ = db.update(Message::TabFinished(r), &EN);

        assert!(!db.running);
        assert!(
            db.tab(tab_a).unwrap().output.is_some(),
            "tab A (the run's origin) must carry the result"
        );
        assert!(
            db.tab(tab_b).unwrap().output.is_none(),
            "tab B (merely active) must be untouched"
        );
        assert_eq!(db.active_tab_id(), tab_b, "active selection is unaffected");
    }

    /// A result for a tab that was closed before it landed is dropped
    /// gracefully: no panic, a transient status note, nothing misfiled into
    /// the tab that happens to be active.
    #[test]
    fn tab_finished_result_dropped_gracefully_when_tab_closed() {
        let mut db = Database::default();
        db.new_tab(&EN);
        let closing_id = db.active_tab_id();
        db.switch_tab(0);
        db.force_close_tab(closing_id, &EN);
        assert!(db.tab(closing_id).is_none());

        db.running = true;
        let r = TabRunResult {
            tab_id: closing_id,
            result: Ok(grid("orphaned")),
            edit_ctx: None,
            history: None,
        };
        let _ = db.update(Message::TabFinished(r), &EN);

        assert!(!db.running);
        let (msg, err) = db.status();
        assert_eq!(msg, EN.database.status_result_discarded_tab_closed);
        assert!(!err);
        // The surviving tab must not have received the orphaned result.
        assert!(db.active_tab().output.is_none());
    }

    /// Closing a tab with pending cell edits opens the confirmation modal
    /// instead of closing outright.
    #[test]
    fn close_tab_with_pending_edits_requires_confirm() {
        let mut db = Database::default();
        let id = db.active_tab_id();
        db.active_tab_mut().edit.pending.insert((0, 0), "x".into());
        let _ = db.update(Message::CloseTabRequest(id), &EN);

        assert!(db.confirm_pending());
        assert_eq!(db.tabs.len(), 1, "not closed yet — awaiting confirmation");
        assert_eq!(db.active_tab().edit.pending.len(), 1);
    }

    /// Closing a tab with only unrun SQL text (no pending edits) needs no
    /// confirmation — it closes immediately, matching DataGrip.
    #[test]
    fn close_tab_without_pending_edits_closes_immediately() {
        let mut db = Database::default();
        db.new_tab(&EN);
        let id = db.active_tab_id();
        db.active_tab_mut().editor = text_editor::Content::with_text("SELECT 2;");
        let _ = db.update(Message::CloseTabRequest(id), &EN);

        assert!(!db.confirm_pending());
        assert_eq!(db.tabs.len(), 1, "closed without confirmation");
    }

    /// Confirming a close-with-pending-edits actually removes the tab.
    #[test]
    fn confirming_close_tab_removes_it() {
        let mut db = Database::default();
        db.new_tab(&EN);
        let id = db.active_tab_id();
        db.active_tab_mut().edit.pending.insert((0, 0), "x".into());
        let _ = db.update(Message::CloseTabRequest(id), &EN);
        assert!(db.confirm_pending());

        let _ = db.update(Message::ConfirmRun, &EN);
        assert!(!db.confirm_pending());
        assert_eq!(db.tabs.len(), 1);
        assert!(db.tab(id).is_none());
    }

    /// Cancelling (Escape / CancelRun) a close-with-pending-edits keeps the
    /// tab and its edits intact.
    #[test]
    fn cancelling_close_tab_keeps_it() {
        let mut db = Database::default();
        db.new_tab(&EN);
        let id = db.active_tab_id();
        db.active_tab_mut().edit.pending.insert((0, 0), "x".into());
        let _ = db.update(Message::CloseTabRequest(id), &EN);
        let _ = db.escape(&EN);

        assert!(!db.confirm_pending());
        assert_eq!(db.tabs.len(), 2);
        assert_eq!(db.tab(id).unwrap().edit.pending.len(), 1);
    }

    /// `Message::NewTab` (the `+` button / Ctrl+T's target) enforces the
    /// same cap as the underlying model method.
    #[test]
    fn new_tab_message_respects_cap() {
        let mut db = Database::default();
        for _ in 0..12 {
            let _ = db.update(Message::NewTab, &EN);
        }
        assert_eq!(db.tabs.len(), crate::query_tabs::MAX_TABS);
    }

    /// The Ctrl/Cmd+W guard: it must not fire while a confirmation modal is
    /// already pending (mirrors Escape's precedence chain) — otherwise a
    /// second Ctrl+W while the close-confirm modal is up could close the
    /// *active* tab (a different one) out from under the user.
    #[test]
    fn close_tab_shortcut_blocked_while_modal_open() {
        let mut db = Database::default();
        db.new_tab(&EN); // tab 2, active; tab 1 has pending edits below
        let tab1 = db.tabs[0].id;
        db.tabs[0].edit.pending.insert((0, 0), "x".into());
        let _ = db.update(Message::CloseTabRequest(tab1), &EN);
        assert!(
            db.confirm_pending(),
            "closing tab 1 opened the confirm modal"
        );

        let tabs_before = db.tabs.len();
        let _ = db.close_tab_shortcut(&EN); // Ctrl+W, targeting the active tab (2)
        assert_eq!(db.tabs.len(), tabs_before, "guarded — modal still open");
        assert!(db.confirm_pending(), "the original modal is untouched");
    }
}
