//! The Database view's object explorer: a collapsible left panel that lists
//! the tables visible to the current connection (saved connection, or the
//! config's source/sink backend), introspects a table on click, and offers
//! DBeaver-style SQL generation per table (see `sqlgen`).
//!
//! The panel owns its own state and messages; cross-cutting outcomes (put SQL
//! in the query editor, run a preview, post a status-bar message) are handed
//! back to the parent Database view as an [`Effect`].

use iced::widget::{button, column, container, row, scrollable, text, text_input, Space};
use iced::{Alignment, Element, Length, Task};

use db_tabula::client::TableInfo;
use db_tabula::gensql as sqlgen;
use db_tabula::model::{Dialect, TableSchema};

use crate::db_ops::{self, ExplorerError, Target};
use crate::grid_edit::EditContext;
use crate::i18n::{ExplorerStrings, Strings};
use crate::theme;

/// Fixed width of the explorer panel.
const PANEL_WIDTH: f32 = 230.0;

/// Messages produced by the explorer panel.
#[derive(Debug, Clone)]
pub enum Message {
    /// Collapse/expand the panel (loaded state is kept either way).
    Toggle,
    /// Connect to the current target and list its tables.
    Load,
    /// A table listing finished (tagged with the epoch it started under, so
    /// results from a superseded target are ignored).
    Loaded(u64, Result<(Dialect, Vec<TableInfo>), ExplorerError>),
    /// The filter text changed.
    Filter(String),
    /// A table row was clicked: select and introspect it (clicking the
    /// selected row again collapses it).
    Select(TableInfo),
    /// Introspection finished for the given table under the given epoch.
    Introspected(u64, TableInfo, Result<TableSchema, String>),
    /// A per-table SQL action was clicked.
    Gen(Gen),
}

/// The per-table SQL actions offered under a selected table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gen {
    /// Put a dialect-correct `SELECT * … LIMIT/TOP 100` in the editor and run it.
    Preview,
    /// Generate a `SELECT` listing all columns (not run).
    Select,
    /// Generate an `INSERT` template with placeholder values (not run).
    Insert,
    /// Generate an `UPDATE` template keyed on the primary key (not run).
    Update,
    /// Generate a `DELETE` template keyed on the primary key (not run).
    Delete,
    /// Generate a `SELECT COUNT(*)` (not run).
    Count,
}

/// What the parent Database view should do after an explorer update.
pub enum Effect {
    /// Nothing beyond the returned task.
    None,
    /// Put `sql` into the query editor without running it.
    SetQuery(String),
    /// Put `sql` into the query editor, switch the op to Query, and run it.
    /// A Preview whose table has been introspected carries an [`EditContext`]
    /// — the provenance that makes the resulting grid editable (boxed: it
    /// holds a full `TableSchema` snapshot). The trailing `String` is the
    /// table's display name (schema-qualified when applicable), independent
    /// of introspection — the parent retitles the tab it lands in from it.
    RunQuery(String, Option<Box<EditContext>>, String),
    /// Show a status-bar message (`true` renders it in the error style).
    Status(String, bool),
}

/// State of the explorer panel.
#[derive(Default)]
pub struct Explorer {
    open: bool,
    /// Bumped by [`Explorer::invalidate`]; async results carry the epoch they
    /// started under and are dropped when it no longer matches.
    epoch: u64,
    loading: bool,
    introspecting: bool,
    /// The connection's dialect, learned when the listing loads — drives
    /// identifier quoting in generated SQL and the column-type captions.
    dialect: Option<Dialect>,
    tables: Option<Vec<TableInfo>>,
    /// A capability note (e.g. BigQuery's unsupported table listing), shown
    /// dim inside the panel rather than as a status-bar error.
    note: Option<String>,
    filter: String,
    selected: Option<TableInfo>,
    /// The selected table's introspected design, once it arrives.
    columns: Option<TableSchema>,
}

impl Explorer {
    /// Whether the panel is expanded.
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// How many tables are loaded, if a listing is present (for the status
    /// bar's context segment).
    pub fn table_count(&self) -> Option<usize> {
        self.tables.as_ref().map(Vec::len)
    }

    /// Drop everything loaded from the previous target. Called whenever the
    /// connection selection changes (saved connection, backend, or config
    /// path); bumps the epoch so in-flight results from the old target are
    /// ignored when they land.
    pub fn invalidate(&mut self) {
        self.epoch = self.epoch.wrapping_add(1);
        self.loading = false;
        self.introspecting = false;
        self.dialect = None;
        self.tables = None;
        self.note = None;
        self.selected = None;
        self.columns = None;
    }

    /// Handle a panel message. `target` is the parent's current connection
    /// selection, snapshotted at dispatch time.
    pub fn update(
        &mut self,
        message: Message,
        target: Target,
        s: &Strings,
    ) -> (Task<Message>, Effect) {
        match message {
            Message::Toggle => {
                self.open = !self.open;
                (Task::none(), Effect::None)
            }
            Message::Load => {
                self.loading = true;
                self.note = None;
                let epoch = self.epoch;
                #[cfg(debug_assertions)]
                if demo_enabled() {
                    return (
                        Task::done(Message::Loaded(
                            epoch,
                            Ok((Dialect::Postgres, demo_tables())),
                        )),
                        Effect::None,
                    );
                }
                (
                    Task::perform(db_ops::list_tables(target), move |r| {
                        Message::Loaded(epoch, r)
                    }),
                    Effect::None,
                )
            }
            Message::Loaded(epoch, result) => {
                if epoch != self.epoch {
                    // Stale: the target changed while this listing was in
                    // flight — the invalidation already cleared the panel.
                    return (Task::none(), Effect::None);
                }
                self.loading = false;
                match result {
                    Ok((dialect, tables)) => {
                        let n = tables.len();
                        self.dialect = Some(dialect);
                        self.tables = Some(tables);
                        (
                            Task::none(),
                            Effect::Status((s.explorer.status_loaded_tables)(n), false),
                        )
                    }
                    Err(ExplorerError::Unsupported(msg)) => {
                        self.tables = None;
                        self.note = Some(msg);
                        (Task::none(), Effect::None)
                    }
                    Err(ExplorerError::Other(msg)) => (
                        Task::none(),
                        Effect::Status(format!("{} {msg}", s.common.error_prefix), true),
                    ),
                }
            }
            Message::Filter(s) => {
                self.filter = s;
                (Task::none(), Effect::None)
            }
            Message::Select(info) => {
                if self.selected.as_ref() == Some(&info) {
                    // Clicking the selected row again collapses it.
                    self.selected = None;
                    self.columns = None;
                    self.introspecting = false;
                    return (Task::none(), Effect::None);
                }
                self.selected = Some(info.clone());
                self.columns = None;
                self.introspecting = true;
                let epoch = self.epoch;
                #[cfg(debug_assertions)]
                if demo_enabled() {
                    let schema = demo_schema(&info);
                    return (
                        Task::done(Message::Introspected(epoch, info, Ok(schema))),
                        Effect::None,
                    );
                }
                let table = info.name.clone();
                (
                    Task::perform(db_ops::read_table_schema(target, table), move |r| {
                        Message::Introspected(epoch, info, r)
                    }),
                    Effect::None,
                )
            }
            Message::Introspected(epoch, info, result) => {
                if epoch != self.epoch || self.selected.as_ref() != Some(&info) {
                    // Stale: the target or the selection moved on.
                    return (Task::none(), Effect::None);
                }
                self.introspecting = false;
                match result {
                    Ok(schema) => {
                        self.columns = Some(schema);
                        (Task::none(), Effect::None)
                    }
                    Err(msg) => (
                        Task::none(),
                        Effect::Status(format!("{} {msg}", s.common.error_prefix), true),
                    ),
                }
            }
            Message::Gen(kind) => (Task::none(), self.generate(kind)),
        }
    }

    /// Build the SQL for a per-table action. Preview runs; everything else
    /// only lands in the editor (DBeaver "Generate SQL" style).
    fn generate(&self, kind: Gen) -> Effect {
        let (Some(dialect), Some(info)) = (self.dialect, self.selected.as_ref()) else {
            return Effect::None;
        };
        let schema = info.schema.as_deref();
        let templ = |f: fn(Dialect, Option<&str>, &str, &TableSchema) -> String| {
            self.columns
                .as_ref()
                .map(|def| f(dialect, schema, &info.name, def))
        };
        let sql = match kind {
            Gen::Preview => Some(sqlgen::preview(dialect, schema, &info.name)),
            Gen::Count => Some(sqlgen::count(dialect, schema, &info.name)),
            Gen::Select => templ(sqlgen::select),
            Gen::Insert => templ(sqlgen::insert),
            Gen::Update => templ(sqlgen::update),
            Gen::Delete => templ(sqlgen::delete),
        };
        match sql {
            // Introspection hasn't landed (the buttons are disabled then, but
            // guard anyway).
            None => Effect::None,
            Some(sql) if kind == Gen::Preview => {
                // The editing safety gate: only a Preview whose table design
                // has been introspected (PK + column types known with
                // certainty) carries the provenance that makes its grid
                // editable. Preview without introspection stays view-only.
                let ctx = self.columns.as_ref().map(|def| {
                    Box::new(EditContext {
                        schema_name: info.schema.clone(),
                        table: info.name.clone(),
                        schema: def.clone(),
                        dialect,
                        preview_sql: sql.clone(),
                    })
                });
                Effect::RunQuery(sql, ctx, display_name(info))
            }
            Some(sql) => Effect::SetQuery(sql),
        }
    }

    /// The panel's widget tree. `parent_running` disables the Preview action
    /// (it starts a query run) while another operation is in flight;
    /// `target_valid` gates "Load tables" the same way the parent gates Run,
    /// and `target_summary` is the parent's live target description, woven
    /// into the pre-load hint. The filter box only appears once a listing is
    /// loaded — before that the panel is just the header and a hint.
    pub fn view<'a>(
        &'a self,
        parent_running: bool,
        target_valid: bool,
        target_summary: Option<String>,
        s: &'a ExplorerStrings,
    ) -> Element<'a, Message> {
        let load_label = if self.tables.is_some() {
            s.reload
        } else {
            s.load_tables
        };
        let header = row![
            text(s.header_title)
                .size(theme::SIZE_CAPTION)
                .style(theme::dim_text),
            Space::new().width(Length::Fill),
            button(text(load_label).size(theme::SIZE_CAPTION))
                .style(button::secondary)
                .padding([2, 8])
                .on_press_maybe((!self.loading && target_valid).then_some(Message::Load)),
        ]
        .spacing(theme::SPACE_SM)
        .align_y(Alignment::Center);

        let mut col = column![header]
            .spacing(theme::SPACE_SM)
            .height(Length::Fill);

        if self.loading {
            col = col.push(hint(s.loading_tables.into()));
        } else if let Some(note) = &self.note {
            col = col.push(hint(note.clone()));
        } else if let Some(tables) = &self.tables {
            col = col.push(
                text_input(s.filter_placeholder, &self.filter)
                    .size(theme::SIZE_BODY)
                    .on_input(Message::Filter),
            );
            col = col.push(self.table_list(tables, parent_running, s));
        } else if target_valid {
            let target = target_summary.unwrap_or_else(|| s.fallback_this_connection.into());
            col = col.push(hint((s.hint_load_to_browse)(&target)));
        } else {
            col = col.push(hint(s.hint_configure_connection.into()));
        }

        container(col)
            .style(theme::card)
            .padding(theme::SPACE_SM)
            .width(Length::Fixed(PANEL_WIDTH))
            .height(Length::Fill)
            .into()
    }

    /// The filtered, scrollable table list, with the selected table expanded
    /// into its columns and action buttons.
    fn table_list<'a>(
        &'a self,
        tables: &'a [TableInfo],
        parent_running: bool,
        s: &'a ExplorerStrings,
    ) -> Element<'a, Message> {
        let needle = self.filter.trim().to_lowercase();
        let mut list = column![].spacing(2);
        let mut shown = 0usize;
        for info in tables {
            if !needle.is_empty() && !display_name(info).to_lowercase().contains(&needle) {
                continue;
            }
            shown += 1;
            let selected = self.selected.as_ref() == Some(info);

            let mut label = row![].align_y(Alignment::Center);
            if let Some(schema_name) = &info.schema {
                label = label.push(
                    text(format!("{schema_name}."))
                        .font(theme::mono_font())
                        .size(theme::SIZE_CODE)
                        .style(theme::dim_text),
                );
            }
            label = label.push(
                text(info.name.as_str())
                    .font(theme::mono_font())
                    .size(theme::SIZE_CODE),
            );

            list = list.push(
                button(label)
                    .style(theme::nav_button(selected))
                    .width(Length::Fill)
                    .padding([3, 6])
                    .on_press(Message::Select(info.clone())),
            );
            if selected {
                list = list.push(self.expanded(parent_running, s));
            }
        }
        if shown == 0 {
            list = list.push(
                text(s.no_matching_tables)
                    .size(theme::SIZE_BODY)
                    .style(theme::faint_text),
            );
        }
        scrollable(list).height(Length::Fill).into()
    }

    /// The expanded section under the selected table: its introspected
    /// columns (or an "Introspecting…" placeholder) and the SQL action rows.
    fn expanded(&self, parent_running: bool, s: &ExplorerStrings) -> Element<'_, Message> {
        let mut col = column![].spacing(2);

        if self.introspecting {
            col = col.push(
                text(s.introspecting)
                    .size(theme::SIZE_CAPTION)
                    .style(theme::dim_text),
            );
        } else if let Some(def) = &self.columns {
            for c in &def.columns {
                let type_text = match self.dialect {
                    Some(d) => d.type_ddl(&c.data_type),
                    None => format!("{:?}", c.data_type),
                };
                let mut line = row![text(c.name.as_str()).font(theme::mono_font()).size(12.0)]
                    .spacing(theme::SPACE_XS)
                    .align_y(Alignment::Center);
                if def.primary_key.contains(&c.name) {
                    line = line.push(text("PK").size(9.0).style(theme::gold_text));
                }
                line = line.push(Space::new().width(Length::Fill));
                line = line.push(
                    text(type_text)
                        .size(theme::SIZE_CAPTION)
                        .style(theme::dim_text),
                );
                col = col.push(line);
            }
        }

        // Six actions won't fit the panel width on one line; two rows of
        // three keep them readable. Preview's own label is translated;
        // SELECT/INSERT/UPDATE/DELETE/COUNT stay as literal SQL keywords —
        // they double as the generated statement type, not prose.
        let has_def = self.columns.is_some();
        let can_preview = !parent_running && self.dialect.is_some();
        let actions = column![
            row![
                action(s.action_preview, Gen::Preview, can_preview, true),
                action("SELECT", Gen::Select, has_def, false),
                action("COUNT", Gen::Count, self.dialect.is_some(), false),
            ]
            .spacing(theme::SPACE_XS),
            row![
                action("INSERT", Gen::Insert, has_def, false),
                action("UPDATE", Gen::Update, has_def, false),
                action("DELETE", Gen::Delete, has_def, false),
            ]
            .spacing(theme::SPACE_XS),
        ]
        .spacing(theme::SPACE_XS);

        // Indent the whole section under its row.
        row![
            Space::new().width(theme::SPACE_MD),
            column![col, actions].spacing(theme::SPACE_SM)
        ]
        .padding([theme::SPACE_XS as u16, 0])
        .into()
    }
}

/// A small SQL action button. `primary` marks Preview (the only action that
/// runs something).
fn action(label: &str, gen: Gen, enabled: bool, primary: bool) -> Element<'_, Message> {
    let style: fn(&iced::Theme, button::Status) -> button::Style = if primary {
        theme::primary_button
    } else {
        button::secondary
    };
    button(text(label).size(10.0))
        .style(style)
        .padding([2, 5])
        .on_press_maybe(enabled.then_some(Message::Gen(gen)))
        .into()
}

/// A dim hint filling the panel body (loading, capability notes, empty state).
fn hint<'a>(msg: String) -> Element<'a, Message> {
    container(text(msg).size(theme::SIZE_BODY).style(theme::dim_text))
        .padding(theme::SPACE_SM)
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

/// The display (and filter) form of a table: `schema.name` when a schema is
/// present, the bare name otherwise.
fn display_name(info: &TableInfo) -> String {
    match &info.schema {
        Some(s) => format!("{s}.{}", info.name),
        None => info.name.clone(),
    }
}

// ─── Demo hook ──────────────────────────────────────────────────────────────

/// Dev/demo hook: with `DB_TABULA_GUI_DEMO_TABLES=1`, "Load tables" and row
/// introspection return a fabricated catalog instead of connecting, so the
/// whole explorer flow can be exercised (and screenshotted) without a live
/// database. Debug builds only — a release build must never be able to
/// substitute fabricated results via an environment variable (consistent
/// with `DB_TABULA_GUI_DEMO_GRID`).
#[cfg(debug_assertions)]
fn demo_enabled() -> bool {
    std::env::var("DB_TABULA_GUI_DEMO_TABLES").is_ok_and(|v| v == "1")
}

/// The fabricated table listing for the demo hook: eight tables across two
/// schemas, including a composite-PK table and a CJK-named table.
#[cfg(debug_assertions)]
fn demo_tables() -> Vec<TableInfo> {
    let t = |schema: &str, name: &str| TableInfo {
        schema: Some(schema.to_string()),
        name: name.to_string(),
    };
    vec![
        t("analytics", "events"),
        t("analytics", "raw_logs"),
        t("analytics", "sessions"),
        t("public", "order_items"),
        t("public", "orders"),
        t("public", "products"),
        t("public", "users"),
        t("public", "注文履歴"),
    ]
}

/// The fabricated introspection result for the demo hook. `raw_logs` has no
/// primary key (exercising the guarded UPDATE/DELETE templates) and
/// `order_items` has a composite key.
#[cfg(debug_assertions)]
fn demo_schema(info: &TableInfo) -> TableSchema {
    use db_tabula::model::{Column, DataType};
    let col = |name: &str, dt: DataType, nullable: bool| Column {
        name: name.to_string(),
        data_type: dt,
        nullable,
    };
    let (columns, primary_key): (Vec<Column>, Vec<&str>) = match info.name.as_str() {
        "order_items" => (
            vec![
                col("order_id", DataType::Int64, false),
                col("line_no", DataType::Int64, false),
                col("product_id", DataType::Int64, false),
                col("quantity", DataType::Int64, false),
                col("unit_price", DataType::Numeric, false),
            ],
            vec!["order_id", "line_no"],
        ),
        "raw_logs" => (
            vec![
                col("ts", DataType::Timestamp, false),
                col("level", DataType::String, false),
                col("message", DataType::String, true),
            ],
            vec![],
        ),
        "users" => (
            vec![
                col("id", DataType::Int64, false),
                col("email", DataType::String, false),
                col("display_name", DataType::String, true),
                col("is_active", DataType::Bool, false),
                col("created_at", DataType::Timestamp, false),
            ],
            vec!["id"],
        ),
        "注文履歴" => (
            vec![
                col("id", DataType::Int64, false),
                col("顧客名", DataType::String, false),
                col("金額", DataType::Numeric, false),
                col("注文日", DataType::Date, false),
            ],
            vec!["id"],
        ),
        _ => (
            vec![
                col("id", DataType::Int64, false),
                col("name", DataType::String, true),
                col("created_at", DataType::Timestamp, false),
            ],
            vec!["id"],
        ),
    };
    TableSchema {
        table: info.name.clone(),
        columns,
        primary_key: primary_key.into_iter().map(String::from).collect(),
    }
}
