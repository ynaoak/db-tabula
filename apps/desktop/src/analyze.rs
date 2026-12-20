//! The Analyze view: a `pt-query-digest`-style SQL-log analyzer.
//!
//! Open a MySQL slow log, a PostgreSQL `log_min_duration_statement` log, or a
//! plain SQL script (via the native file dialog — the portable, permission-
//! correct way to read a user-chosen file on every OS, including sandboxed
//! Flatpak/macOS builds where it maps to the XDG/PowerBox grant). The loaded
//! text is digested into query classes ranked by total time, and — when a
//! schema is available — matched against that schema to flag candidate
//! missing indexes and never-touched indexes.
//!
//! All of the heavy work (`parse_log` / `digest` / `check_indexes`, plus the
//! occasional `parsers::dispatch` for an opened `.sql` schema) is CPU-bound
//! and runs off the UI thread through `Task::perform` +
//! `tokio::task::spawn_blocking`, mirroring the Studio's parse path.

use std::path::{Path, PathBuf};

use core_wasm::analyze::{check_indexes, digest, parse_log, DigestGroup, IndexReport};
use core_wasm::ir::Schema;
use db_tabula::model::Dialect as ModelDialect;
use iced::widget::{
    button, column, container, pick_list, row, scrollable, text, text_input, Space,
};
use iced::{Element, Length, Task};

use crate::db_ops::GridData;
use crate::dialect::Dia;
use crate::grid;
use crate::grid_model::{self, Event as GridEvent, GridView};
use crate::i18n::Strings;
use crate::studio_files::{file_name, OpenedFile};
use crate::theme;

/// The Analyze body sub-tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    /// The ranked digest of query classes.
    Digest,
    /// Missing/unused index suggestions (needs a schema).
    IndexCheck,
}

/// Messages produced by the Analyze view.
#[derive(Debug, Clone)]
pub enum Message {
    /// The "Open log…" toolbar button.
    OpenLog,
    /// A background log open finished (`None` = dialog cancelled).
    LogOpened(Option<Result<OpenedFile, String>>),
    /// The "Open schema…" toolbar button.
    OpenSchema,
    /// A background schema open + parse finished (`None` = dialog cancelled).
    SchemaOpened(Option<Result<Box<OpenedSchema>, String>>),
    /// The index-check source dialect changed.
    Source(Dia),
    /// The active body sub-tab changed.
    SubTab(Tab),
    /// Re-run digest + index-check over the loaded log.
    Analyze,
    /// A background analysis finished.
    Analyzed(Result<Box<AnalyzeDone>, String>),
    /// A grid interaction (header sort / cell select) in the Digest tab.
    Grid(GridEvent),
    /// The Digest grid's filter box changed.
    FilterChanged(String),
    /// Copy the selected Digest cell's full value.
    CopyCell,
    /// Export the current (filtered + sorted) Digest view via a save dialog.
    SaveResults,
    /// The Digest export dialog finished.
    ResultsSaved(Option<Result<(PathBuf, usize), String>>),
    /// Copy a generated `CREATE INDEX` statement (carried inline).
    CopyCreateIndex(String),
}

/// A parsed, opened schema file: its display name and the parsed IR.
#[derive(Debug, Clone)]
pub struct OpenedSchema {
    /// The file's display name (for the "from file: …" indicator).
    pub name: String,
    /// The parsed schema.
    pub schema: Schema,
    /// Whether the file's bytes were decoded lossily (non-UTF-8 replaced).
    pub lossy: bool,
}

/// The result of a background analysis run.
#[derive(Debug, Clone)]
pub struct AnalyzeDone {
    /// The ranked query-class digest.
    pub digest: Vec<DigestGroup>,
    /// The index report, present only when a schema was supplied.
    pub report: Option<IndexReport>,
    /// Total parsed log entries (statements).
    pub entries: usize,
    /// Whether any group carried a duration (drives the "no durations" note).
    pub has_durations: bool,
}

/// State for the Analyze view.
pub struct Analyze {
    /// The loaded log text (empty until a file is opened / demo-seeded).
    log_text: String,
    /// The loaded log's display name.
    log_name: Option<String>,
    /// The index-check parser dialect + `CREATE INDEX` quoting dialect.
    source: Dia,
    /// The active body sub-tab.
    tab: Tab,
    /// A schema opened here directly; takes precedence over the Studio's.
    file_schema: Option<Schema>,
    /// The opened-schema file's display name.
    file_schema_name: Option<String>,
    /// The last digest, rendered as grid data for the results grid.
    grid: Option<GridData>,
    /// Sort/filter/selection over the Digest grid.
    grid_view: GridView,
    /// The last index report, if a schema was available.
    report: Option<IndexReport>,
    /// The current status line, and whether it is an error.
    status: String,
    error: bool,
    /// An analysis (or schema parse) is running in the background.
    busy: bool,
    /// The remembered "Open log…" directory, seeded from `gui.toml`.
    last_log_dir: Option<String>,
    /// Whether the debug demo content has already been seeded (once only).
    #[cfg(debug_assertions)]
    demo_loaded: bool,
}

impl Default for Analyze {
    fn default() -> Self {
        Self {
            log_text: String::new(),
            log_name: None,
            source: Dia::Postgres,
            tab: Tab::Digest,
            file_schema: None,
            file_schema_name: None,
            grid: None,
            grid_view: GridView::default(),
            report: None,
            // See `Database::default`'s comment: retranslated on
            // construction if the persisted language isn't English.
            status: crate::i18n::EN.analyze.status_default.into(),
            error: false,
            busy: false,
            last_log_dir: crate::prefs::load_last_log_dir(),
            #[cfg(debug_assertions)]
            demo_loaded: false,
        }
    }
}

impl Analyze {
    /// The current status line and whether it should render as an error.
    pub fn status(&self) -> (&str, bool) {
        (&self.status, self.error)
    }

    /// A short context string for the bottom status bar's right side.
    /// `self.source` (a dialect) is a proper noun and stays untranslated.
    pub fn context(&self, s: &Strings) -> String {
        match &self.grid {
            None => self.source.to_string(),
            Some(grid) => {
                let suggestions = self.report.as_ref().map(|r| r.missing.len()).unwrap_or(0);
                format!(
                    "{} · {}",
                    (s.analyze.context_groups_suggestions)(grid.row_count, suggestions),
                    self.source
                )
            }
        }
    }

    /// Whether a background analysis is in flight (tints the status dot amber).
    pub fn working(&self) -> bool {
        self.busy
    }

    /// Handle Ctrl/Cmd+Enter: re-run the analysis (the primary action).
    pub fn run_shortcut(&mut self, studio_schema: Option<&Schema>, s: &Strings) -> Task<Message> {
        self.update(Message::Analyze, studio_schema, s)
    }

    /// Called when the Analyze view becomes active. In debug builds with
    /// `DB_TABULA_GUI_DEMO_LOG=1` set, seed a fabricated slow log (and a demo
    /// schema) once so the whole flow is screenshottable without a real log
    /// file. A no-op in release builds.
    pub fn activate(&mut self, studio_schema: Option<&Schema>, s: &Strings) -> Task<Message> {
        #[cfg(debug_assertions)]
        {
            if !self.demo_loaded && std::env::var("DB_TABULA_GUI_DEMO_LOG").is_ok_and(|v| v == "1")
            {
                self.demo_loaded = true;
                self.log_text = DEMO_LOG.to_string();
                self.log_name = Some("demo-slow.log".into());
                if let Ok(schema) = core_wasm::parsers::dispatch(DEMO_SCHEMA, Dia::Postgres.code())
                {
                    self.file_schema = Some(schema);
                    self.file_schema_name = Some("demo-schema.sql".into());
                }
                return self.update(Message::Analyze, studio_schema, s);
            }
        }
        let _ = (studio_schema, s);
        Task::none()
    }

    /// The effective schema for index matching: a schema opened here directly
    /// takes precedence over the Studio's parsed schema.
    fn effective_schema<'a>(&'a self, studio_schema: Option<&'a Schema>) -> Option<&'a Schema> {
        self.file_schema.as_ref().or(studio_schema)
    }

    /// A label for where the index-check schema comes from.
    fn schema_source_label(&self, studio_schema: Option<&Schema>, s: &Strings) -> String {
        if let Some(name) = &self.file_schema_name {
            (s.analyze.schema_from_file)(name)
        } else if studio_schema.is_some() {
            s.analyze.schema_from_studio.into()
        } else {
            s.analyze.schema_none.into()
        }
    }

    /// Reset the status line to the current language's idle default, but
    /// only if it still holds *some* language's idle default (see
    /// [`crate::studio::Studio::retranslate_default_status`] for the same
    /// pattern and rationale).
    pub fn retranslate_default_status(&mut self, s: &Strings) {
        use crate::i18n::{EN, JA};
        if self.status == EN.analyze.status_default || self.status == JA.analyze.status_default {
            self.status = s.analyze.status_default.to_string();
        }
    }

    pub fn update(
        &mut self,
        message: Message,
        studio_schema: Option<&Schema>,
        s: &Strings,
    ) -> Task<Message> {
        match message {
            Message::OpenLog => {
                let dir = self.last_log_dir.clone().map(PathBuf::from);
                Task::perform(open_log(dir, s.common.could_not_read), Message::LogOpened)
            }
            Message::LogOpened(None) => Task::none(),
            Message::LogOpened(Some(Err(e))) => {
                self.status = e;
                self.error = true;
                Task::none()
            }
            Message::LogOpened(Some(Ok(file))) => {
                self.log_text = file.contents;
                self.log_name = Some(file_name(&file.path));
                if let Some(parent) = file.path.parent() {
                    let dir = parent.display().to_string();
                    self.last_log_dir = Some(dir.clone());
                    crate::prefs::save_last_log_dir(dir);
                }
                if file.lossy {
                    self.status = (s.analyze.status_opened_lossy)(&file_name(&file.path));
                } else {
                    self.status = (s.analyze.status_opened)(&file_name(&file.path));
                }
                self.error = false;
                // Analyze straight away so opening a log is a one-click flow.
                self.update(Message::Analyze, studio_schema, s)
            }
            Message::OpenSchema => {
                let dir = self.last_log_dir.clone().map(PathBuf::from);
                Task::perform(
                    open_schema(
                        dir,
                        self.source.code(),
                        s.common.could_not_read,
                        s.common.could_not_parse,
                    ),
                    Message::SchemaOpened,
                )
            }
            Message::SchemaOpened(None) => Task::none(),
            Message::SchemaOpened(Some(Err(e))) => {
                self.status = e;
                self.error = true;
                Task::none()
            }
            Message::SchemaOpened(Some(Ok(opened))) => {
                let OpenedSchema {
                    name,
                    schema,
                    lossy,
                } = *opened;
                let tables = schema.tables.len();
                self.file_schema = Some(schema);
                self.file_schema_name = Some(name.clone());
                self.status = if lossy {
                    (s.analyze.status_loaded_schema_lossy)(&name, tables)
                } else {
                    (s.analyze.status_loaded_schema)(&name, tables)
                };
                self.error = false;
                if self.log_text.trim().is_empty() {
                    Task::none()
                } else {
                    self.update(Message::Analyze, studio_schema, s)
                }
            }
            Message::Source(d) => {
                self.source = d;
                Task::none()
            }
            Message::SubTab(tab) => {
                self.tab = tab;
                Task::none()
            }
            Message::Analyze => {
                if self.busy {
                    return Task::none();
                }
                if self.log_text.trim().is_empty() {
                    self.status = s.analyze.status_need_log_first.into();
                    self.error = true;
                    return Task::none();
                }
                self.busy = true;
                self.status = s.analyze.status_analyzing.into();
                self.error = false;
                let log = self.log_text.clone();
                let dialect = self.source.code();
                let schema = self.effective_schema(studio_schema).cloned();
                Task::perform(analyze_task(log, dialect, schema), Message::Analyzed)
            }
            Message::Analyzed(Err(e)) => {
                self.busy = false;
                self.status = e;
                self.error = true;
                Task::none()
            }
            Message::Analyzed(Ok(done)) => {
                self.busy = false;
                let AnalyzeDone {
                    digest,
                    report,
                    entries,
                    has_durations,
                } = *done;
                let groups = digest.len();
                let suggestions = report.as_ref().map(|r| r.missing.len()).unwrap_or(0);
                self.grid = Some(digest_grid(&digest, &s.analyze));
                self.grid_view.reset();
                self.report = report;
                let dur_note = if has_durations {
                    ""
                } else {
                    s.analyze.status_no_durations_suffix
                };
                self.status = format!(
                    "{}{dur_note}",
                    (s.analyze.status_summary)(entries, groups, suggestions)
                );
                self.error = false;
                Task::none()
            }
            Message::Grid(event) => {
                match event {
                    GridEvent::SortColumn(col) => self.grid_view.toggle_sort(col),
                    GridEvent::SelectCell { row, col } => {
                        self.grid_view.selected = Some((row, col))
                    }
                    // The Analyze digest grid is never editable, so it never
                    // renders an edit overlay and these can't occur.
                    GridEvent::EditDraft(_) | GridEvent::EditSubmit => {}
                }
                Task::none()
            }
            Message::FilterChanged(filter) => {
                self.grid_view.filter = filter;
                self.grid_view.selected = None;
                Task::none()
            }
            Message::CopyCell => {
                let value = self
                    .grid_view
                    .selected
                    .and_then(|(r, c)| self.grid.as_ref()?.rows.get(r)?.get(c).cloned());
                let Some(value) = value else {
                    return Task::none();
                };
                self.status = s.analyze.status_copied_cell.into();
                self.error = false;
                iced::clipboard::write(value.unwrap_or_default())
            }
            Message::SaveResults => {
                let Some(grid) = &self.grid else {
                    return Task::none();
                };
                let rows: Vec<Vec<Option<String>>> = self
                    .grid_view
                    .indices(grid)
                    .into_iter()
                    .filter_map(|i| grid.rows.get(i).cloned())
                    .collect();
                Task::perform(
                    grid_model::export_dialog(grid.columns.clone(), rows),
                    Message::ResultsSaved,
                )
            }
            Message::ResultsSaved(None) => Task::none(),
            Message::ResultsSaved(Some(Ok((path, n)))) => {
                self.status = (s.analyze.status_exported)(n, &file_name(&path));
                self.error = false;
                Task::none()
            }
            Message::ResultsSaved(Some(Err(e))) => {
                self.status = e;
                self.error = true;
                Task::none()
            }
            Message::CopyCreateIndex(sql) => {
                self.status = s.analyze.status_copied_create_index.into();
                self.error = false;
                iced::clipboard::write(sql)
            }
        }
    }

    pub fn view<'a>(
        &'a self,
        studio_schema: Option<&Schema>,
        s: &'a Strings,
    ) -> Element<'a, Message> {
        let has_schema = self.effective_schema(studio_schema).is_some();
        let toolbar = self.toolbar(studio_schema, s);

        // "Index check (n)" carries a live count — missing + unused
        // suggestions — once a report exists, tinted amber when n > 0
        // (mirroring the Studio's "Warnings (n)" tab). Digest stays unbadged.
        let (index_label, index_warn) = match &self.report {
            Some(r) => {
                let n = r.missing.len() + r.unused.len();
                ((s.analyze.tab_index_check_count)(n), n > 0)
            }
            None => (s.analyze.tab_index_check_plain.to_string(), false),
        };
        let tabs = row![
            segment(
                s.analyze.tab_digest.to_string(),
                Tab::Digest,
                self.tab,
                false
            ),
            segment(index_label, Tab::IndexCheck, self.tab, index_warn),
        ]
        .spacing(theme::SPACE_XS)
        .align_y(iced::Alignment::Center);

        let body: Element<'_, Message> = match self.tab {
            Tab::Digest => self.digest_view(s),
            Tab::IndexCheck => self.index_view(has_schema, s),
        };

        let card = container(
            column![tabs, body]
                .spacing(theme::SPACE_SM)
                .height(Length::Fill),
        )
        .style(theme::card)
        .padding(theme::SPACE_SM)
        .width(Length::Fill)
        .height(Length::Fill);

        // A dim "loaded from <file>" note hangs tight under the toolbar (XS
        // gap) once a log is open; the toolbar block and the card then share
        // the same stacked-region gap the other two views use.
        let mut top = column![toolbar].spacing(theme::SPACE_XS);
        if let Some(name) = &self.log_name {
            top = top.push(
                text((s.analyze.loaded_from)(name))
                    .size(theme::SIZE_CAPTION)
                    .style(theme::dim_text),
            );
        }

        column![top, card]
            .spacing(theme::VIEW_GAP)
            .height(Length::Fill)
            .into()
    }

    /// The toolbar row: open log / dialect / analyze / open schema / schema
    /// indicator.
    ///
    /// Primary-action hierarchy: while no log is loaded, "Open log…" is the
    /// brand-primary button (it is the only useful next step); once content
    /// is loaded, "Analyze" takes the primary style and "Open log…" drops to
    /// secondary — the same rule Studio follows with Parse/Convert.
    fn toolbar<'a>(
        &'a self,
        studio_schema: Option<&Schema>,
        s: &'a Strings,
    ) -> Element<'a, Message> {
        let loaded = !self.log_text.trim().is_empty();
        let analyze = (!self.busy && loaded).then_some(Message::Analyze);
        type ButtonStyle = fn(&iced::Theme, button::Status) -> button::Style;
        let (open_style, analyze_style): (ButtonStyle, ButtonStyle) = if loaded {
            (button::secondary, theme::primary_button)
        } else {
            (theme::primary_button, button::secondary)
        };
        row![
            button(text(s.analyze.button_open_log).size(theme::SIZE_BODY))
                .style(open_style)
                .on_press(Message::OpenLog),
            text(s.analyze.label_dialect).size(theme::SIZE_BODY),
            pick_list(Dia::sources(), Some(self.source), Message::Source),
            button(text(s.analyze.button_analyze).size(theme::SIZE_BODY))
                .style(analyze_style)
                .on_press_maybe(analyze),
            button(text(s.analyze.button_open_schema).size(theme::SIZE_BODY))
                .style(button::secondary)
                .on_press(Message::OpenSchema),
            Space::new().width(Length::Fill),
            text(s.analyze.schema_prefix)
                .size(theme::SIZE_CAPTION)
                .style(theme::dim_text),
            text(self.schema_source_label(studio_schema, s))
                .size(theme::SIZE_CAPTION)
                .style(theme::brand_text),
        ]
        .spacing(theme::TOOLBAR_GAP)
        .align_y(iced::Alignment::Center)
        .into()
    }

    /// The Digest sub-tab: the ranked query-class grid (reusing the query
    /// results grid) plus its filter/copy/export toolbar.
    fn digest_view<'a>(&'a self, s: &'a Strings) -> Element<'a, Message> {
        let Some(grid) = &self.grid else {
            // Open log… comes first: without a log the shortcut does nothing.
            return empty((s.analyze.digest_empty)(theme::primary_modifier()));
        };
        if grid.row_count == 0 {
            return empty(s.analyze.digest_no_statements);
        }
        let has_selection = self.grid_view.selected.is_some();
        let toolbar = row![
            text_input(s.analyze.filter_groups_placeholder, &self.grid_view.filter)
                .size(theme::SIZE_BODY)
                .width(Length::Fixed(220.0))
                .on_input(Message::FilterChanged),
            Space::new().width(Length::Fill),
            button(text(s.database.button_copy_cell).size(theme::SIZE_BODY))
                .style(button::secondary)
                .on_press_maybe(has_selection.then_some(Message::CopyCell)),
            button(text(s.common.save_ellipsis).size(theme::SIZE_BODY))
                .style(button::secondary)
                .on_press(Message::SaveResults),
        ]
        .spacing(theme::SPACE_SM)
        .align_y(iced::Alignment::Center);

        column![
            toolbar,
            grid::view(grid, &self.grid_view, None, &s.grid).map(Message::Grid)
        ]
        .spacing(theme::SPACE_SM)
        .height(Length::Fill)
        .into()
    }

    /// The Index-check sub-tab: missing/unused index suggestions, or a hint to
    /// supply a schema.
    fn index_view<'a>(&'a self, has_schema: bool, s: &'a Strings) -> Element<'a, Message> {
        if !has_schema {
            return empty(s.analyze.index_check_need_schema);
        }
        let Some(report) = &self.report else {
            return empty(s.analyze.index_check_need_analyze);
        };
        if report.missing.is_empty() && report.unused.is_empty() {
            return empty(s.analyze.index_check_no_suggestions);
        }

        let mut list = column![].spacing(theme::SPACE_SM);

        // Header caption with counts.
        list = list.push(
            text((s.analyze.missing_unused_summary)(
                report.missing.len(),
                report.unused.len(),
            ))
            .size(theme::SIZE_CAPTION)
            .style(theme::dim_text),
        );

        if !report.missing.is_empty() {
            list = list.push(section_caption(s.analyze.section_missing_indexes));
            for mi in &report.missing {
                list = list.push(self.missing_card(mi, s));
            }
        }
        if !report.unused.is_empty() {
            list = list.push(section_caption(s.analyze.section_unused_indexes));
            for ui in &report.unused {
                let name = ui
                    .index_name
                    .clone()
                    .unwrap_or_else(|| s.analyze.unnamed_index.into());
                let cols = ui.columns.join(", ");
                list = list.push(
                    container(
                        text(format!("{} · {name} ({cols})", ui.table))
                            .size(theme::SIZE_BODY)
                            .style(theme::dim_text),
                    )
                    .style(theme::panel)
                    .padding(theme::SPACE_SM)
                    .width(Length::Fill),
                );
            }
        }
        if report.skipped > 0 {
            list = list.push(
                text((s.analyze.skipped_statements)(report.skipped))
                    .size(theme::SIZE_CAPTION)
                    .style(theme::faint_text),
            );
        }

        scrollable(list.padding([0, theme::SPACE_XS as u16]))
            .height(Length::Fill)
            .into()
    }

    /// One missing-index card: table, suggested columns, calls, up to three
    /// sample fingerprints, and a "Copy CREATE INDEX" button.
    fn missing_card<'a>(
        &self,
        mi: &'a core_wasm::analyze::MissingIndex,
        s: &'a Strings,
    ) -> Element<'a, Message> {
        let cols = format!("({})", mi.columns.join(", "));
        let header = row![
            text(mi.table.clone())
                .size(theme::SIZE_BODY)
                .font(theme::bold_font()),
            text(cols).size(theme::SIZE_CODE).font(theme::mono_font()),
            Space::new().width(Length::Fill),
            text((s.analyze.calls_suffix)(mi.calls))
                .size(theme::SIZE_CAPTION)
                .style(theme::dim_text),
        ]
        .spacing(theme::SPACE_SM)
        .align_y(iced::Alignment::Center);

        let mut card = column![header].spacing(theme::SPACE_XS);
        for fp in mi.fingerprints.iter().take(3) {
            card = card.push(
                text(fp.clone())
                    .size(theme::SIZE_CODE)
                    .font(theme::mono_font())
                    .style(theme::faint_text),
            );
        }
        card = card.push(
            button(text(s.analyze.button_copy_create_index).size(theme::SIZE_CAPTION))
                .style(button::secondary)
                .padding([2, theme::SPACE_SM as u16])
                .on_press(Message::CopyCreateIndex(create_index_sql(self.source, mi))),
        );

        container(card)
            .style(theme::panel)
            .padding(theme::SPACE_SM)
            .width(Length::Fill)
            .into()
    }
}

/// Build the `CREATE INDEX idx_<table>_<cols> ON <table> (<cols>);` statement
/// for a missing-index suggestion, quoting every identifier for `dia`.
fn create_index_sql(dia: Dia, mi: &core_wasm::analyze::MissingIndex) -> String {
    let dialect = model_dialect(dia);
    let idx_name = format!("idx_{}_{}", mi.table, mi.columns.join("_"));
    let cols = mi
        .columns
        .iter()
        .map(|c| dialect.quote_ident(c))
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "CREATE INDEX {} ON {} ({cols});",
        dialect.quote_ident(&idx_name),
        dialect.quote_ident(&mi.table),
    )
}

/// Map a Studio dialect to a `db_tabula` model dialect for identifier
/// quoting. Dialects without a distinct model variant (DBML, Tabula) fall
/// back to PostgreSQL's standard double-quoting — which is also what SQLite
/// uses, though it now has a variant of its own.
fn model_dialect(dia: Dia) -> ModelDialect {
    match dia {
        Dia::Mysql => ModelDialect::MySql,
        Dia::Mssql => ModelDialect::SqlServer,
        Dia::Sqlite => ModelDialect::Sqlite,
        _ => ModelDialect::Postgres,
    }
}

/// Render `groups` as grid data with fixed digest columns.
fn digest_grid(groups: &[DigestGroup], s: &crate::i18n::AnalyzeStrings) -> GridData {
    let columns = vec![
        s.col_calls.to_string(),
        s.col_total_ms.to_string(),
        s.col_mean_ms.to_string(),
        s.col_max_ms.to_string(),
        s.col_pct_time.to_string(),
        s.col_query.to_string(),
    ];
    let fmt = |v: Option<f64>| v.map(|n| format!("{n:.2}"));
    let rows: Vec<Vec<Option<String>>> = groups
        .iter()
        .map(|g| {
            vec![
                Some(g.calls.to_string()),
                fmt(g.total_ms),
                fmt(g.mean_ms),
                fmt(g.max_ms),
                g.pct_time.map(|p| format!("{p:.1}")),
                Some(g.fingerprint.clone()),
            ]
        })
        .collect();
    GridData {
        columns,
        row_count: rows.len(),
        rows,
        limited: false,
    }
}

/// A segmented sub-tab button (Analyze's own, matching the Studio's). `warn`
/// tints an inactive tab amber, for "Index check (n)" with n > 0.
fn segment<'a>(label: String, tab: Tab, current: Tab, warn: bool) -> Element<'a, Message> {
    button(text(label).size(theme::SIZE_BODY))
        .style(theme::segment(tab == current, warn))
        .on_press(Message::SubTab(tab))
        .into()
}

/// An 11px section caption.
fn section_caption<'a>(label: &'a str) -> Element<'a, Message> {
    text(label)
        .size(theme::SIZE_CAPTION)
        .style(theme::dim_text)
        .into()
}

/// Centered dim text for empty states.
fn empty<'a>(msg: impl Into<String>) -> Element<'a, Message> {
    container(
        text(msg.into())
            .size(theme::SIZE_BODY)
            .style(theme::dim_text),
    )
    .center(Length::Fill)
    .into()
}

// ─── Background tasks ───────────────────────────────────────────────────────

/// Parse + digest + (optionally) index-check a log on a blocking thread.
/// Every input type is plain owned data (`String`, `Schema`), so it crosses
/// the thread boundary directly.
async fn analyze_task(
    log: String,
    dialect: &'static str,
    schema: Option<Schema>,
) -> Result<Box<AnalyzeDone>, String> {
    tokio::task::spawn_blocking(move || {
        let entries = parse_log(&log);
        let groups = digest(&entries);
        let has_durations = groups.iter().any(|g| g.total_ms.is_some());
        let report = schema.as_ref().map(|s| check_indexes(s, &entries, dialect));
        Box::new(AnalyzeDone {
            digest: groups,
            report,
            entries: entries.len(),
            has_durations,
        })
    })
    .await
    .map_err(|e| format!("analyze task failed: {e}"))
}

/// Open a log file with the native dialog and read it crash-safely (see
/// [`crate::studio_files::open_file`] for why `std::fs::read` is used instead
/// of rfd's `FileHandle::read`). Seeds the dialog at `dir` when known.
async fn open_log(
    dir: Option<PathBuf>,
    could_not_read: &'static str,
) -> Option<Result<OpenedFile, String>> {
    let mut dialog = rfd::AsyncFileDialog::new()
        .add_filter("Log files", &["log", "txt", "sql"])
        .add_filter("All files", &["*"]);
    if let Some(dir) = dir.filter(|d| d.is_dir()) {
        dialog = dialog.set_directory(dir);
    }
    let handle = dialog.pick_file().await?;
    Some(read_text(handle.path(), could_not_read))
}

/// Open a schema DDL file, read it crash-safely, and parse it with `dialect`.
/// `could_not_read`/`could_not_parse` are the translated prefixes for the two
/// failure modes; the file name and the underlying error stay untranslated.
async fn open_schema(
    dir: Option<PathBuf>,
    dialect: &'static str,
    could_not_read: &'static str,
    could_not_parse: &'static str,
) -> Option<Result<Box<OpenedSchema>, String>> {
    let mut dialog = rfd::AsyncFileDialog::new()
        .add_filter("Schema files", &["sql", "dbml", "ddl", "tabula", "txt"])
        .add_filter("All files", &["*"]);
    if let Some(dir) = dir.filter(|d| d.is_dir()) {
        dialog = dialog.set_directory(dir);
    }
    let handle = dialog.pick_file().await?;
    let path = handle.path().to_path_buf();
    Some(match read_text(&path, could_not_read) {
        Err(e) => Err(e),
        Ok(file) => core_wasm::parsers::dispatch(&file.contents, dialect)
            .map(|schema| {
                Box::new(OpenedSchema {
                    name: file_name(&path),
                    schema,
                    lossy: file.lossy,
                })
            })
            .map_err(|e| format!("{could_not_parse} {}: {e}", file_name(&path))),
    })
}

/// Read `path` as UTF-8 text, lossily, surfacing an I/O error as a
/// display-ready string rather than panicking.
fn read_text(path: &Path, could_not_read: &'static str) -> Result<OpenedFile, String> {
    match std::fs::read(path) {
        Ok(bytes) => {
            let lossy = std::str::from_utf8(&bytes).is_err();
            Ok(OpenedFile {
                path: path.to_path_buf(),
                contents: String::from_utf8_lossy(&bytes).into_owned(),
                lossy,
            })
        }
        Err(e) => Err(format!("{could_not_read} {}: {e}", file_name(path))),
    }
}

// ─── Debug-only demo content ────────────────────────────────────────────────

/// A fabricated MySQL slow log used by the `DB_TABULA_GUI_DEMO_LOG=1` hook so
/// the digest grid and an index suggestion are screenshottable headless.
#[cfg(debug_assertions)]
const DEMO_LOG: &str = "# Time: 2026-07-10T09:00:00.000000Z
# User@Host: app[app] @ localhost []
# Query_time: 3.204000  Lock_time: 0.000100 Rows_sent: 12  Rows_examined: 84210
SELECT * FROM posts WHERE author_id = 42;
# Time: 2026-07-10T09:00:01.000000Z
# Query_time: 2.870000  Lock_time: 0.000090 Rows_sent: 5  Rows_examined: 51200
SELECT * FROM posts WHERE author_id = 7;
# Time: 2026-07-10T09:00:02.000000Z
# Query_time: 0.450000  Lock_time: 0.000050 Rows_sent: 1  Rows_examined: 1
SELECT id, email FROM users WHERE id = 1001;
# Time: 2026-07-10T09:00:03.000000Z
# Query_time: 1.120000  Lock_time: 0.000070 Rows_sent: 30  Rows_examined: 40000
SELECT * FROM comments WHERE post_id = 88;
# Time: 2026-07-10T09:00:04.000000Z
# Query_time: 0.980000  Lock_time: 0.000060 Rows_sent: 22  Rows_examined: 39000
SELECT * FROM comments WHERE post_id = 91;
";

/// The demo schema parsed for the demo hook's index check — `posts` and
/// `comments` carry FKs but no index on them, so the slow scans above surface
/// missing-index suggestions.
#[cfg(debug_assertions)]
const DEMO_SCHEMA: &str = "CREATE TABLE users (
  id BIGINT PRIMARY KEY,
  email VARCHAR(255) NOT NULL
);
CREATE TABLE posts (
  id BIGINT PRIMARY KEY,
  author_id BIGINT NOT NULL,
  title TEXT NOT NULL
);
CREATE TABLE comments (
  id BIGINT PRIMARY KEY,
  post_id BIGINT NOT NULL,
  body TEXT NOT NULL
);
";
