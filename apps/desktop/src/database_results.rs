//! Result-grid handlers for the Database view: sort/select events from the
//! grid, cell/row copy, the view-order Copy of the whole result, and the
//! CSV/JSON export flow. An `impl Database` extension split out of
//! `database.rs` to keep both files under the project size guideline; the
//! pure sort/filter/export logic itself lives in `grid_model.rs`.
//!
//! All of this operates on the *active* query tab (`query_tabs.rs`) when the
//! Query op is selected — `Database::current_output` and the grid/edit
//! accessors below are the single place that distinction is made, so these
//! handlers don't need to know or care whether they're looking at a Query
//! tab or a non-Query op's shared output.

use std::path::PathBuf;

use iced::Task;

use crate::database::{Database, Message};
use crate::db_ops::{GridData, RunOutput};
use crate::grid::EDIT_INPUT_ID;
use crate::grid_edit::NULL_SPELLING;
use crate::grid_model::{self, Event};
use crate::studio_files::file_name;

impl Database {
    /// The current Grid result, if the last run produced one.
    fn grid(&self) -> Option<&GridData> {
        match self.current_output() {
            Some(RunOutput::Grid(g)) => Some(g),
            _ => None,
        }
    }

    /// The selected cell's raw (untruncated) value: `Some(None)` is a
    /// selected NULL, outer `None` means no valid selection.
    fn selected_value(&self) -> Option<Option<String>> {
        let (row, col) = self.active_tab().grid_view.selected?;
        let cell = self.grid()?.rows.get(row)?.get(col)?;
        Some(cell.clone())
    }

    /// Route a grid interaction: header click cycles the sort, cell click
    /// selects (single-cell selection; no ranges). While edit mode is on, a
    /// double-click on an editable cell opens the in-cell editor
    /// (`grid_edit.rs`), and the editor's own events land here too. All
    /// state changes apply to the active tab.
    pub(crate) fn on_grid_event(&mut self, event: Event) -> Task<Message> {
        match event {
            Event::SortColumn(col) => {
                self.active_tab_mut().grid_view.toggle_sort(col);
                Task::none()
            }
            Event::SelectCell { row, col } => {
                // Clicking away from an open cell editor commits it first
                // (spreadsheet behavior — typing is never lost silently).
                let editing = self.active_tab().edit.editing;
                if editing.is_some_and(|cell| cell != (row, col)) {
                    self.commit_cell_edit();
                }
                self.active_tab_mut().grid_view.selected = Some((row, col));
                let edit_on = self.active_tab().edit.on;
                let editable = self.cell_editable(col);
                if edit_on && editable && self.active_tab_mut().edit.register_click((row, col)) {
                    let initial = self
                        .active_tab()
                        .edit
                        .pending
                        .get(&(row, col))
                        .cloned()
                        .unwrap_or_else(|| self.cell_repr(row, col));
                    self.active_tab_mut().edit.begin((row, col), initial);
                    // Focus the freshly-mounted input and pre-select its text
                    // so typing replaces the value outright.
                    return Task::batch([
                        iced::widget::operation::focus(EDIT_INPUT_ID),
                        iced::widget::operation::select_all(EDIT_INPUT_ID),
                    ]);
                }
                Task::none()
            }
            Event::EditDraft(text) => {
                self.active_tab_mut().edit.draft = text;
                Task::none()
            }
            Event::EditSubmit => {
                self.commit_cell_edit();
                Task::none()
            }
        }
    }

    /// Whether grid column `col` is editable under the active tab's edit
    /// context (see [`EditContext::editable_columns`](crate::grid_edit::EditContext)).
    fn cell_editable(&self, col: usize) -> bool {
        match (&self.active_tab().edit_ctx, self.grid()) {
            (Some(ctx), Some(grid)) if ctx.can_edit() => ctx
                .editable_columns(grid)
                .get(col)
                .copied()
                .unwrap_or(false),
            _ => false,
        }
    }

    /// The editor representation of a cell's original value: the raw string,
    /// or the literal `NULL` spelling for SQL NULL.
    fn cell_repr(&self, row: usize, col: usize) -> String {
        self.grid()
            .and_then(|g| g.rows.get(row))
            .and_then(|r| r.get(col))
            .and_then(|c| c.clone())
            .unwrap_or_else(|| NULL_SPELLING.to_string())
    }

    /// Commit the open cell editor: a draft equal to the original value (in
    /// its editor representation) clears the pending entry, anything else
    /// records it.
    fn commit_cell_edit(&mut self) {
        let Some(cell) = self.active_tab_mut().edit.editing.take() else {
            return;
        };
        let draft = std::mem::take(&mut self.active_tab_mut().edit.draft);
        if draft == self.cell_repr(cell.0, cell.1) {
            self.active_tab_mut().edit.pending.remove(&cell);
        } else {
            self.active_tab_mut().edit.pending.insert(cell, draft);
        }
    }

    /// Copy the selected cell's raw, full value (empty string for NULL).
    pub(crate) fn copy_cell(&mut self) -> Task<Message> {
        let Some(value) = self.selected_value() else {
            return Task::none();
        };
        self.set_status("Copied cell to clipboard.", false);
        iced::clipboard::write(value.unwrap_or_default())
    }

    /// Copy the selected cell's whole row as tab-separated raw values
    /// (NULL becomes an empty field, matching the cell copy).
    pub(crate) fn copy_row(&mut self) -> Task<Message> {
        let line = match (self.grid(), self.active_tab().grid_view.selected) {
            (Some(g), Some((row, _))) => g.rows.get(row).map(|r| {
                r.iter()
                    .map(|c| c.as_deref().unwrap_or_default())
                    .collect::<Vec<_>>()
                    .join("\t")
            }),
            _ => None,
        };
        let Some(line) = line else {
            return Task::none();
        };
        self.set_status("Copied row to clipboard.", false);
        iced::clipboard::write(line)
    }

    /// Copy the whole result. Grid results copy as the aligned text table in
    /// the **current view order** (filtered + sorted) — copy-what-you-see,
    /// matching the export behavior; the original order is still recoverable
    /// by clearing the sort/filter first. Text results copy verbatim.
    pub(crate) fn copy_output(&mut self) -> Task<Message> {
        let contents = match self.current_output() {
            Some(RunOutput::Grid(g)) => g.to_text(&self.active_tab().grid_view.indices(g)),
            Some(RunOutput::Text(t)) => t.clone(),
            None => return Task::none(),
        };
        if contents.is_empty() {
            return Task::none();
        }
        self.set_status("Copied output to clipboard.", false);
        iced::clipboard::write(contents)
    }

    /// Open the export dialog with a snapshot of the current view — the
    /// filtered + sorted display order ("export what you see"), taken now so
    /// a result landing while the dialog is open can't change what is saved.
    pub(crate) fn save_results(&mut self) -> Task<Message> {
        let Some(g) = self.grid() else {
            return Task::none();
        };
        let rows: Vec<Vec<Option<String>>> = self
            .active_tab()
            .grid_view
            .indices(g)
            .into_iter()
            .filter_map(|i| g.rows.get(i).cloned())
            .collect();
        Task::perform(
            grid_model::export_dialog(g.columns.clone(), rows),
            Message::ResultsSaved,
        )
    }

    /// Report the export outcome in the status bar (`None` = the dialog was
    /// cancelled, which stays silent).
    pub(crate) fn results_saved(&mut self, result: Option<Result<(PathBuf, usize), String>>) {
        match result {
            None => {}
            Some(Ok((path, n))) => {
                self.set_status(
                    format!("Exported {n} row(s) to {}.", file_name(&path)),
                    false,
                );
            }
            Some(Err(e)) => self.set_status(e, true),
        }
    }
}
