//! The Database view's query-history panel: a collapsible right-side panel
//! listing recorded Query runs (see `history.rs` for the on-disk store),
//! newest first, with a substring filter, per-entry expansion, and Use / Run /
//! Copy actions — DataGrip-style.
//!
//! Like the object explorer, the panel owns its state and messages;
//! cross-cutting outcomes (put SQL in the editor, run it, copy it, post a
//! status message) are handed back to the parent Database view as an
//! [`Effect`]. Clearing the history is confirmed through the app's shared
//! modal (driven by [`HistoryPanel::clear_pending`], rendered in `main.rs`).

use iced::widget::{button, column, container, row, scrollable, text, text_input, Space};
use iced::{Alignment, Element, Length};

use db_tabula::history::{self, Entry};

use crate::i18n::{HistoryStrings, Strings};
use crate::textwidth;
use crate::theme;

/// Fixed width of the history panel.
const PANEL_WIDTH: f32 = 300.0;

/// Maximum display columns of the collapsed one-line SQL preview.
const PREVIEW_COLS: usize = 36;

/// Messages produced by the history panel. Indices refer to positions in the
/// panel's newest-first entry list.
#[derive(Debug, Clone)]
pub enum Message {
    /// Collapse/expand the panel (entries are loaded lazily on first open).
    Toggle,
    /// The filter text changed (substring match on the SQL).
    Filter(String),
    /// An entry row was clicked: expand it to the full SQL (or collapse it).
    ToggleExpand(usize),
    /// Put the entry's SQL into the query editor without running it.
    Use(usize),
    /// Put the entry's SQL into the editor and run it (respects the parent's
    /// run gates).
    Run(usize),
    /// Copy the entry's SQL to the clipboard.
    Copy(usize),
    /// The Clear button: ask for confirmation first.
    ClearRequest,
    /// The confirmation modal's Confirm: truncate the history file.
    ClearConfirm,
    /// The confirmation modal's Cancel (also reachable via Escape).
    ClearCancel,
}

/// What the parent Database view should do after a panel update.
pub enum Effect {
    /// Nothing.
    None,
    /// Put `sql` into the query editor without running it.
    SetQuery(String),
    /// Put `sql` into the query editor and run it (through the parent's
    /// usual `can_run`/running gates).
    RunQuery(String),
    /// Copy `sql` to the clipboard.
    Copy(String),
    /// Show a status-bar message (`true` renders it in the error style).
    Status(String, bool),
}

/// State of the query-history panel.
#[derive(Default)]
pub struct HistoryPanel {
    open: bool,
    /// Newest-first entries; `None` until the panel is first opened (the file
    /// is loaded lazily). New runs are appended live via [`Self::push_live`].
    entries: Option<Vec<Entry>>,
    filter: String,
    /// Index (into `entries`) of the expanded entry, if any.
    expanded: Option<usize>,
    confirm_clear: bool,
}

impl HistoryPanel {
    /// Whether the panel is expanded.
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Whether the Clear confirmation modal should be showing.
    pub fn clear_pending(&self) -> bool {
        self.confirm_clear
    }

    /// Record a just-finished run into the in-memory list (the file append is
    /// the caller's job, so history exists even before the panel is opened).
    pub fn push_live(&mut self, entry: Entry) {
        if let Some(list) = &mut self.entries {
            list.insert(0, entry);
            list.truncate(history::MAX_ENTRIES);
            // Keep the same entry expanded now that everything shifted down.
            self.expanded = self.expanded.map(|i| i + 1);
        }
    }

    /// Handle a panel message, returning the cross-cutting [`Effect`] for the
    /// parent Database view (the panel itself needs no async tasks).
    pub fn update(&mut self, message: Message, s: &Strings) -> Effect {
        match message {
            Message::Toggle => {
                self.open = !self.open;
                if self.open && self.entries.is_none() {
                    // Lazy first load: ≤ MAX_ENTRIES short lines, so a
                    // synchronous read is imperceptible.
                    self.entries = Some(history::load());
                }
                Effect::None
            }
            Message::Filter(s) => {
                self.filter = s;
                Effect::None
            }
            Message::ToggleExpand(i) => {
                self.expanded = if self.expanded == Some(i) {
                    None
                } else {
                    Some(i)
                };
                Effect::None
            }
            Message::Use(i) => match self.sql_at(i) {
                Some(sql) => Effect::SetQuery(sql),
                None => Effect::None,
            },
            Message::Run(i) => match self.sql_at(i) {
                Some(sql) => Effect::RunQuery(sql),
                None => Effect::None,
            },
            Message::Copy(i) => match self.sql_at(i) {
                Some(sql) => Effect::Copy(sql),
                None => Effect::None,
            },
            Message::ClearRequest => {
                self.confirm_clear = true;
                Effect::None
            }
            Message::ClearConfirm => {
                self.confirm_clear = false;
                history::clear();
                self.entries = Some(Vec::new());
                self.expanded = None;
                Effect::Status(s.history.status_cleared.into(), false)
            }
            Message::ClearCancel => {
                self.confirm_clear = false;
                Effect::None
            }
        }
    }

    /// The SQL of the entry at `i`, if it exists.
    fn sql_at(&self, i: usize) -> Option<String> {
        self.entries
            .as_ref()
            .and_then(|list| list.get(i))
            .map(|e| e.sql.clone())
    }

    /// The panel's widget tree. `parent_running` disables the per-entry Run
    /// action (it starts a query run) while another operation is in flight.
    pub fn view<'a>(&'a self, parent_running: bool, s: &'a HistoryStrings) -> Element<'a, Message> {
        let has_entries = self.entries.as_ref().is_some_and(|l| !l.is_empty());
        let header = row![
            text(s.header_title)
                .size(theme::SIZE_CAPTION)
                .style(theme::dim_text),
            Space::new().width(Length::Fill),
            button(text(s.button_clear).size(theme::SIZE_CAPTION))
                .style(button::secondary)
                .padding([2, 8])
                .on_press_maybe(has_entries.then_some(Message::ClearRequest)),
        ]
        .spacing(theme::SPACE_SM)
        .align_y(Alignment::Center);

        let filter = text_input(s.filter_placeholder, &self.filter)
            .size(theme::SIZE_BODY)
            .on_input(Message::Filter);

        let body: Element<'_, Message> = match &self.entries {
            Some(list) if !list.is_empty() => self.entry_list(list, parent_running, s),
            _ => hint(s.empty_no_history),
        };

        container(
            column![header, filter, body]
                .spacing(theme::SPACE_SM)
                .height(Length::Fill),
        )
        .style(theme::card)
        .padding(theme::SPACE_SM)
        .width(Length::Fixed(PANEL_WIDTH))
        .height(Length::Fill)
        .into()
    }

    /// The filtered, scrollable entry list, with the expanded entry showing
    /// its full SQL, target, and action buttons.
    fn entry_list<'a>(
        &'a self,
        list: &'a [Entry],
        parent_running: bool,
        s: &'a HistoryStrings,
    ) -> Element<'a, Message> {
        let needle = self.filter.trim().to_lowercase();
        let mut col = column![].spacing(2);
        let mut shown = 0usize;
        for (i, e) in list.iter().enumerate() {
            if !needle.is_empty() && !e.sql.to_lowercase().contains(&needle) {
                continue;
            }
            shown += 1;
            let expanded = self.expanded == Some(i);
            col = col.push(entry_header(i, e, expanded, s));
            if expanded {
                col = col.push(entry_expanded(i, e, parent_running, s));
            }
        }
        if shown == 0 {
            col = col.push(
                text(s.no_matching_entries)
                    .size(theme::SIZE_BODY)
                    .style(theme::faint_text),
            );
        }
        scrollable(col).height(Length::Fill).into()
    }
}

/// An entry's collapsed row: one truncated SQL line over a caption with the
/// ✓/✗ outcome, row count, duration, and time of day.
fn entry_header<'a>(
    i: usize,
    e: &'a Entry,
    expanded: bool,
    s: &'a HistoryStrings,
) -> Element<'a, Message> {
    let preview = textwidth::truncate_cols(e.sql.lines().next().unwrap_or(""), PREVIEW_COLS);
    let mark = if e.ok {
        text("✓")
            .size(theme::SIZE_CAPTION)
            .style(theme::success_text)
    } else {
        text("✗")
            .size(theme::SIZE_CAPTION)
            .style(theme::danger_text)
    };
    let caption = format!(
        "{} · {} ms · {}",
        (s.row_count)(e.rows),
        e.duration_ms,
        time_of_day(&e.at)
    );
    button(
        column![
            text(preview)
                .font(theme::mono_font())
                .size(theme::SIZE_CODE),
            row![
                mark,
                text(caption)
                    .size(theme::SIZE_CAPTION)
                    .style(theme::dim_text)
            ]
            .spacing(theme::SPACE_XS)
            .align_y(Alignment::Center),
        ]
        .spacing(2),
    )
    .style(theme::nav_button(expanded))
    .width(Length::Fill)
    .padding([3, 6])
    .on_press(Message::ToggleExpand(i))
    .into()
}

/// An entry's expanded section: the full SQL, the target it ran against, and
/// the Use / Run / Copy actions.
fn entry_expanded<'a>(
    i: usize,
    e: &'a Entry,
    parent_running: bool,
    s: &'a HistoryStrings,
) -> Element<'a, Message> {
    let sql = container(
        text(e.sql.as_str())
            .font(theme::mono_font())
            .size(theme::SIZE_CODE),
    )
    .style(theme::panel)
    .padding(theme::SPACE_SM)
    .width(Length::Fill);

    let actions = row![
        action(s.action_use, Message::Use(i), true),
        action(s.action_run, Message::Run(i), !parent_running),
        action(s.action_copy, Message::Copy(i), true),
    ]
    .spacing(theme::SPACE_XS);

    row![
        Space::new().width(theme::SPACE_MD),
        column![
            sql,
            text(e.target.as_str())
                .size(theme::SIZE_CAPTION)
                .style(theme::faint_text),
            actions,
        ]
        .spacing(theme::SPACE_XS),
    ]
    .padding([theme::SPACE_XS as u16, 0])
    .into()
}

/// A small per-entry action button.
fn action(label: &str, message: Message, enabled: bool) -> Element<'_, Message> {
    button(text(label).size(10.0))
        .style(button::secondary)
        .padding([2, 6])
        .on_press_maybe(enabled.then_some(message))
        .into()
}

/// The `HH:MM:SS` portion of an RFC 3339 timestamp (falls back to the whole
/// string if it is too short — timestamps are ASCII, so byte slicing is safe).
fn time_of_day(at: &str) -> &str {
    at.get(11..19).unwrap_or(at)
}

/// A dim hint filling the panel body (the empty state).
fn hint(msg: &str) -> Element<'_, Message> {
    container(text(msg).size(theme::SIZE_BODY).style(theme::dim_text))
        .padding(theme::SPACE_SM)
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}
