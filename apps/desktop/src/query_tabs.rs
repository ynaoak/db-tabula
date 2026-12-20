//! Tabbed query consoles for the Database view's Query op (DataGrip-style).
//!
//! Each [`QueryTab`] owns its own SQL text AND its full result state (output,
//! grid sort/filter/selection, inline-edit provenance and pending edits) so
//! switching tabs restores everything exactly as the user left it. Only the
//! Query op is tabbed — every other op keeps rendering through
//! `Database::other_output` exactly as before; the tab bar in this module
//! only renders when `Op::Query` is selected.
//!
//! **Run routing.** Only one query runs at a time (the same `running: bool`
//! every other op uses), but the *result* of that run must land in the tab
//! that launched it — which may no longer be the active tab, or may have
//! been closed, by the time it comes back. [`TabRunResult`] carries the
//! originating tab's id (plus the edit provenance and history bookkeeping
//! snapshotted at launch) end-to-end through the `Task::perform` chain, so
//! `Database::update` can route the result correctly, or drop it gracefully
//! if the tab is gone (see `database.rs`'s `Message::TabFinished` handler).
//!
//! **No persistence.** Tabs are in-memory only, matching DataGrip's
//! unsaved-console behavior — closing one (or quitting the app) discards its
//! SQL and results for good. A future phase could persist them alongside
//! `query_history.jsonl`.
//!
//! **Explorer/History target the active tab.** Explorer's Preview and
//! History's Use/Run put their SQL into (and, for Run/Preview, execute it
//! against) the *active* tab, overwriting its content — never opening a new
//! tab implicitly. This is a deliberate choice for simplicity and
//! predictability (DataGrip does something fancier); a user who wants to
//! keep the active tab's content can press Ctrl/Cmd+T first.

use db_tabula::history;

use iced::widget::{button, container, row, text, text_editor};
use iced::{Alignment, Element, Length, Task};

use crate::database::{Confirm, Database, Message};
use crate::db_ops::{self, Op, RunOutput};
use crate::grid_edit::{self, EditContext, EditState};
use crate::grid_model::GridView;
use crate::i18n::Strings;
use crate::textwidth;
use crate::theme;

/// Hard cap on the number of open query tabs. The `+` button disables (dim,
/// no error dialog — just a faint "N tabs max" caption) once this many are
/// open.
pub const MAX_TABS: usize = 8;

/// Display columns a Preview-derived tab title is truncated to (CJK-aware —
/// see `textwidth.rs`). Compact enough that a handful of tabs fit the bar.
const TITLE_MAX_COLS: usize = 16;

/// One query console: its own SQL text and its own full result state.
pub struct QueryTab {
    /// Monotonic, never reused across the app's lifetime — a stable identity
    /// across reordering/closing, and the routing key for async run results
    /// (see [`TabRunResult`]).
    pub id: u64,
    pub title: String,
    pub editor: iced::widget::text_editor::Content,
    pub output: Option<RunOutput>,
    /// Sort/filter/selection over `output`; reset whenever a new result
    /// lands in this tab.
    pub grid_view: GridView,
    /// Provenance of `output` when it came from an explorer Preview — the
    /// safety gate for inline editing (`grid_edit.rs`). `None` for ad-hoc
    /// query results, which stay view-only.
    pub edit_ctx: Option<Box<EditContext>>,
    /// Inline-editing state over `output` (toggle, pending cells, open cell
    /// editor) — see `grid_edit.rs`.
    pub edit: EditState,
}

impl QueryTab {
    /// A fresh, empty tab: `title`, a blank editor, no result state.
    pub fn fresh(id: u64, title: String) -> Self {
        Self {
            id,
            title,
            editor: iced::widget::text_editor::Content::new(),
            output: None,
            grid_view: GridView::default(),
            edit_ctx: None,
            edit: EditState::default(),
        }
    }

    /// A fresh tab seeded with `sql` (used for `Database::default()`'s demo
    /// query).
    pub fn seeded(id: u64, title: String, sql: &str) -> Self {
        Self {
            editor: iced::widget::text_editor::Content::with_text(sql),
            ..Self::fresh(id, title)
        }
    }
}

/// The bookkeeping a Query/EXPLAIN run needs to finish correctly once its
/// `Task::perform` resolves: which tab launched it (the routing key — the
/// run can outlive tab switches, closes, and future reordering), the edit
/// provenance to adopt on a landed Grid result (Preview runs only), and the
/// history entry to record (Query only; EXPLAIN never records, so `history`
/// is `None` for it).
#[derive(Debug, Clone)]
pub struct TabRunResult {
    pub tab_id: u64,
    pub result: Result<RunOutput, String>,
    pub edit_ctx: Option<Box<EditContext>>,
    pub history: Option<PendingHistory>,
}

/// What the history entry for a finished Query run will say, snapshotted at
/// launch time (SQL, target, start instant) so the entry says exactly what
/// was launched, regardless of what the tab looks like — or whether it still
/// exists — once the result lands.
#[derive(Debug, Clone)]
pub struct PendingHistory {
    pub sql: String,
    pub target: String,
    pub started: std::time::Instant,
}

impl Database {
    /// The active tab. Invariant: `tabs` is never empty and `active_tab` is
    /// always a valid index into it — every mutation that could violate that
    /// (close, switch) restores it in the same step.
    pub(crate) fn active_tab(&self) -> &QueryTab {
        &self.tabs[self.active_tab]
    }

    pub(crate) fn active_tab_mut(&mut self) -> &mut QueryTab {
        &mut self.tabs[self.active_tab]
    }

    pub(crate) fn active_tab_id(&self) -> u64 {
        self.active_tab().id
    }

    /// Look up a tab by id — `None` means it was closed.
    pub(crate) fn tab(&self, id: u64) -> Option<&QueryTab> {
        self.tabs.iter().find(|t| t.id == id)
    }

    pub(crate) fn tab_mut(&mut self, id: u64) -> Option<&mut QueryTab> {
        self.tabs.iter_mut().find(|t| t.id == id)
    }

    /// Whether another tab can be opened (drives the `+` button's enablement).
    pub(crate) fn can_add_tab(&self) -> bool {
        self.tabs.len() < MAX_TABS
    }

    /// Open a new, empty tab and activate it. A no-op at the cap — the `+`
    /// button disables then, but the message handler doesn't rely solely on
    /// that (Ctrl/Cmd+T reaches the same path).
    pub(crate) fn new_tab(&mut self, s: &Strings) {
        if !self.can_add_tab() {
            return;
        }
        let id = self.next_tab_id;
        self.next_tab_id += 1;
        self.tabs
            .push(QueryTab::fresh(id, (s.database.tab_title_default)(id)));
        self.active_tab = self.tabs.len() - 1;
    }

    /// Switch the active tab by its position in `tabs`. Out-of-range indices
    /// (shouldn't happen — the bar only emits indices it just rendered) are
    /// ignored rather than panicking.
    pub(crate) fn switch_tab(&mut self, index: usize) {
        if index < self.tabs.len() {
            self.active_tab = index;
        }
    }

    /// Close tab `id` unconditionally (the caller has already handled the
    /// pending-edits confirmation, if any). On the last remaining tab, reset
    /// its content in place instead of removing it — a fresh empty tab, same
    /// id — so at least one tab always exists; otherwise remove it and keep
    /// the active selection pointing at a sensible neighbor (the tab that
    /// shifted into the closed one's slot, or the new last tab if the
    /// rightmost one was closed).
    pub(crate) fn force_close_tab(&mut self, id: u64, s: &Strings) {
        let Some(pos) = self.tabs.iter().position(|t| t.id == id) else {
            return;
        };
        if self.tabs.len() == 1 {
            self.tabs[0] = QueryTab::fresh(id, (s.database.tab_title_default)(id));
            self.active_tab = 0;
            return;
        }
        self.tabs.remove(pos);
        if pos < self.active_tab {
            self.active_tab -= 1;
        } else if pos == self.active_tab {
            self.active_tab = pos.min(self.tabs.len() - 1);
        }
    }

    /// Retitle the active tab from an explorer Preview: `raw` (the table's
    /// display name, schema-qualified when applicable) CJK-aware truncated to
    /// a compact tab width.
    pub(crate) fn retitle_active_tab(&mut self, raw: &str) {
        self.active_tab_mut().title = textwidth::truncate_cols(raw, TITLE_MAX_COLS);
    }

    /// Handle a finished Query/EXPLAIN run (`Message::TabFinished`): record
    /// history (if any — EXPLAIN never sets it), then route the result to
    /// its originating tab, or drop it gracefully if that tab was closed
    /// while the run was in flight.
    pub(crate) fn handle_tab_finished(&mut self, r: TabRunResult, s: &Strings) -> Task<Message> {
        self.running = false;
        self.abort = None;
        // Record a finished Query run — success or failure — to the
        // persisted history. Recorded regardless of whether the originating
        // tab still exists: the run happened either way, and history isn't
        // tab-scoped. Storage failures are silent by design.
        if let Some(pending) = r.history {
            let rows = match &r.result {
                Ok(RunOutput::Grid(g)) => Some(g.row_count as u64),
                _ => None,
            };
            let entry = history::Entry {
                sql: pending.sql,
                target: pending.target,
                ok: r.result.is_ok(),
                rows,
                duration_ms: pending.started.elapsed().as_millis() as u64,
                at: history::now_stamp(),
            };
            history::append(&entry);
            self.history.push_live(entry);
        }
        if self.tab(r.tab_id).is_none() {
            // The originating tab was closed before the result arrived:
            // drop it gracefully rather than silently swallowing it or
            // misfiling it into whichever tab happens to be active now.
            self.set_status(s.database.status_result_discarded_tab_closed, false);
            return Task::none();
        }
        match r.result {
            Ok(out) => {
                let status = match &out {
                    RunOutput::Grid(g) if g.limited => {
                        (s.database.status_done_limited)(g.row_count)
                    }
                    _ => s.database.status_done.to_string(),
                };
                if let Some(tab) = self.tab_mut(r.tab_id) {
                    // A fresh result invalidates the previous grid's
                    // sort/filter/selection and any pending cell edits (the
                    // rows they addressed are gone).
                    tab.grid_view.reset();
                    tab.edit.reset_for_new_result();
                    tab.edit_ctx = match &out {
                        RunOutput::Grid(_) => r.edit_ctx,
                        RunOutput::Text(_) => None,
                    };
                    tab.output = Some(out);
                }
                self.set_status(status, false);
            }
            Err(e) => {
                self.set_status(
                    format!(
                        "{} {}",
                        s.common.error_prefix,
                        crate::redact::redact_secrets(&e)
                    ),
                    true,
                );
            }
        }
        Task::none()
    }

    /// Handle `Message::ApplyEdits`: validate and build the UPDATE batch for
    /// the active tab's pending cell edits now, so the confirmation modal can
    /// state exactly what will run; refusals (NULL PK, uncoercible value, …)
    /// surface as an error status instead of a modal.
    pub(crate) fn handle_apply_edits_request(&mut self, s: &Strings) -> Task<Message> {
        if self.running || self.confirm.is_some() || self.active_tab().edit.pending.is_empty() {
            return Task::none();
        }
        if !self.can_run() {
            self.set_status(s.database.status_set_config_or_conn, true);
            return Task::none();
        }
        let tab_id = self.active_tab_id();
        let tab = self.active_tab();
        let (Some(ctx), Some(RunOutput::Grid(grid))) = (&tab.edit_ctx, &tab.output) else {
            return Task::none();
        };
        match grid_edit::build_updates(ctx, grid, &tab.edit.pending) {
            Ok(statements) => {
                self.confirm = Some(Confirm::ApplyEdits(tab_id, statements));
                Task::none()
            }
            Err(e) => {
                self.set_status(e, true);
                Task::none()
            }
        }
    }

    /// Handle `Message::EditsApplied`: on success, clear the tab's pending
    /// edits and re-run its Preview so the grid shows fresh data (even if
    /// that tab isn't the active one anymore); on failure, keep the pending
    /// edits so they can be fixed and retried. Drops gracefully if the tab
    /// was closed while the UPDATE batch was in flight — the write already
    /// happened against the database, only the UI-side bookkeeping has
    /// nowhere to land.
    pub(crate) fn handle_edits_applied(
        &mut self,
        tab_id: u64,
        result: Result<usize, String>,
        s: &Strings,
    ) -> Task<Message> {
        self.running = false;
        self.abort = None;
        match result {
            Ok(n) => {
                let Some(tab) = self.tab_mut(tab_id) else {
                    self.set_status(s.database.status_result_discarded_tab_closed, false);
                    return Task::none();
                };
                tab.edit.pending.clear();
                tab.edit.cancel_editing();
                if let Some(ctx) = tab.edit_ctx.clone() {
                    tab.editor = text_editor::Content::with_text(&ctx.preview_sql);
                    self.op = Op::Query;
                    if self.can_run() {
                        let task = self.start_run(tab_id, Some(ctx), s);
                        // Overwrite start_run's "Running…" so the outcome
                        // stays visible during the refresh.
                        self.set_status((s.database.status_applied_refreshing)(n), false);
                        return task;
                    }
                }
                self.set_status((s.database.status_applied)(n), false);
                Task::none()
            }
            Err(e) => {
                // Pending edits are KEPT on failure so they can be fixed and
                // retried. Redacted at the source, scrubbed again here like
                // every other error path.
                self.set_status(
                    format!(
                        "{} {}",
                        s.common.error_prefix,
                        crate::redact::redact_secrets(&e)
                    ),
                    true,
                );
                Task::none()
            }
        }
    }

    /// Execute the confirmed UPDATE batch from the grid editor against the
    /// current target. Reports back via `EditsApplied` tagged with `tab_id`;
    /// on success [`Self::handle_edits_applied`] re-runs the Preview
    /// automatically so that tab's grid shows fresh data.
    pub(crate) fn start_apply(
        &mut self,
        tab_id: u64,
        statements: Vec<String>,
        s: &Strings,
    ) -> Task<Message> {
        self.running = true;
        self.set_status((s.database.status_applying)(statements.len()), false);
        let task = Task::perform(
            db_ops::run_execute(self.current_target(), statements),
            move |r| Message::EditsApplied(tab_id, r),
        );
        self.track_run(task)
    }
}

/// The tab bar above the SQL editor (Query op only): segment-styled tabs
/// `[Query 1] [Query 2] … [+]`, matching Studio's sub-tab visual language
/// (`theme::segment`/`segment_group`). The active tab carries a `×` close
/// affordance as a sibling button sharing its active styling (not nested
/// inside the select button — iced buttons don't compose that way); inactive
/// tabs have none, so a stray click on a tab you're not looking at activates
/// it instead of closing it — a second click on its now-active `×` closes it.
pub fn view<'a>(db: &'a Database, s: &'a Strings) -> Element<'a, Message> {
    let mut bar = row![].spacing(2).align_y(Alignment::Center);
    for (i, tab) in db.tabs.iter().enumerate() {
        bar = bar.push(tab_pill(tab, i, i == db.active_tab));
    }

    let add_enabled = db.can_add_tab();
    bar = bar.push(
        button(text("+").size(theme::SIZE_BODY))
            .style(theme::segment(false, false))
            .padding([4, 10])
            .on_press_maybe(add_enabled.then_some(Message::NewTab)),
    );
    if !add_enabled {
        bar = bar.push(
            text(s.database.tab_cap_reached)
                .size(theme::SIZE_CAPTION)
                .style(theme::faint_text),
        );
    }

    container(bar)
        .style(theme::segment_group)
        .padding(2)
        .width(Length::Shrink)
        .into()
}

/// One tab's pill: the select button (title, switches to it), plus — only
/// when active — an adjacent close button sharing the same active styling so
/// the pair reads as one pill.
fn tab_pill(tab: &QueryTab, index: usize, active: bool) -> Element<'_, Message> {
    let select = button(text(tab.title.as_str()).size(theme::SIZE_BODY))
        .style(theme::segment(active, false))
        .padding([4, 8])
        .on_press(Message::SwitchTab(index));
    if !active {
        return select.into();
    }
    let close = button(text("×").size(theme::SIZE_BODY))
        .style(theme::segment(active, false))
        .padding([4, 6])
        .on_press(Message::CloseTabRequest(tab.id));
    row![select, close]
        .spacing(0)
        .align_y(Alignment::Center)
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::database::Database;
    use crate::i18n::EN;

    fn titles(db: &Database) -> Vec<String> {
        db.tabs.iter().map(|t| t.title.clone()).collect()
    }

    #[test]
    fn title_truncation_ascii_and_cjk() {
        assert_eq!(textwidth::truncate_cols("short", TITLE_MAX_COLS), "short");
        // 16 columns exactly fits "order_items_tabl" (17 chars is too many);
        // just assert it truncates with an ellipsis and stays within budget.
        let long = "a_very_long_table_name_indeed";
        let t = textwidth::truncate_cols(long, TITLE_MAX_COLS);
        assert!(t.ends_with('…'));
        assert!(textwidth::display_cols(&t) <= TITLE_MAX_COLS);

        // CJK: each glyph is 2 display columns, so 16 columns is 8 glyphs —
        // truncation must count display width, not `chars().count()`.
        let cjk = "注文履歴テーブルの詳細情報一覧";
        let t = textwidth::truncate_cols(cjk, TITLE_MAX_COLS);
        assert!(textwidth::display_cols(&t) <= TITLE_MAX_COLS);
        assert!(t.ends_with('…'));
    }

    #[test]
    fn retitle_active_tab_truncates() {
        let mut db = Database::default();
        db.retitle_active_tab("public.注文履歴_very_long_table_name");
        assert!(textwidth::display_cols(&db.active_tab().title) <= TITLE_MAX_COLS);
    }

    #[test]
    fn new_tab_enforces_cap() {
        let mut db = Database::default();
        for _ in 0..20 {
            db.new_tab(&EN);
        }
        assert_eq!(db.tabs.len(), MAX_TABS);
        assert!(!db.can_add_tab());
    }

    #[test]
    fn new_tab_activates_it() {
        let mut db = Database::default();
        db.new_tab(&EN);
        assert_eq!(db.active_tab, 1);
        assert_eq!(db.tabs.len(), 2);
    }

    #[test]
    fn closing_last_tab_resets_it_in_place() {
        let mut db = Database::default();
        let id = db.active_tab_id();
        db.active_tab_mut().editor = iced::widget::text_editor::Content::with_text("SELECT 2;");
        db.active_tab_mut().title = "Query 1".into();
        db.force_close_tab(id, &EN);
        assert_eq!(db.tabs.len(), 1);
        assert_eq!(db.active_tab, 0);
        // Same id survives; content is back to fresh/empty.
        assert_eq!(db.tabs[0].id, id);
        assert_eq!(db.active_tab().editor.text(), "");
    }

    #[test]
    fn closing_active_tab_activates_neighbor() {
        let mut db = Database::default();
        db.new_tab(&EN); // tab 1 (id 2), active
        db.new_tab(&EN); // tab 2 (id 3), active
        assert_eq!(db.active_tab, 2);
        let closing_id = db.tabs[2].id;
        db.force_close_tab(closing_id, &EN);
        // Closed the rightmost active tab: active clamps to the new last tab.
        assert_eq!(db.tabs.len(), 2);
        assert_eq!(db.active_tab, 1);
    }

    #[test]
    fn closing_inactive_tab_keeps_active_tab_selected() {
        let mut db = Database::default(); // tab 0 (id 1)
        db.new_tab(&EN); // tab 1 (id 2)
        db.new_tab(&EN); // tab 2 (id 3), active
        assert_eq!(db.active_tab, 2);
        let first_id = db.tabs[0].id;
        db.force_close_tab(first_id, &EN);
        // The active tab (id 3) shifted from index 2 to 1; selection follows it.
        assert_eq!(db.tabs.len(), 2);
        assert_eq!(db.active_tab, 1);
        assert_eq!(db.tabs[db.active_tab].id, 3);
    }

    #[test]
    fn tab_ids_are_never_reused() {
        let mut db = Database::default();
        let id0 = db.active_tab_id();
        db.new_tab(&EN);
        let id1 = db.active_tab_id();
        db.force_close_tab(id1, &EN);
        db.new_tab(&EN);
        let id2 = db.active_tab_id();
        assert_ne!(id0, id1);
        assert_ne!(id1, id2);
    }

    #[test]
    fn default_titles_are_distinct() {
        let mut db = Database::default();
        db.new_tab(&EN);
        db.new_tab(&EN);
        let t = titles(&db);
        assert_eq!(t.len(), 3);
        assert_eq!(t.iter().collect::<std::collections::HashSet<_>>().len(), 3);
    }
}
