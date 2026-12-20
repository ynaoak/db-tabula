//! The Studio view: a schema editor. Parse SQL/DBML/Tabula DSL into the
//! shared `core_wasm` IR, browse the resulting tables and ER diagram, and
//! emit it losslessly in another dialect.

use std::path::PathBuf;
use std::time::Instant;

use core_wasm::ir::{Schema, Warning};
use iced::widget::{
    button, canvas, column, container, pane_grid, pick_list, row, scrollable, text, text_editor,
    Space,
};
use iced::{Element, Length, Task};

use crate::diagram::{self, Diagram};
use crate::diagram_canvas::DiagramCanvas;
use crate::dialect::Dia;
use crate::i18n::Strings;
use crate::sql_highlight;
use crate::studio_cards;
use crate::studio_files::{self, file_name, OpenedFile, DEMO_SQL};
use crate::theme;

/// The right-pane sub-tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RightTab {
    Tables,
    Diagram,
    Output,
    Warnings,
}

/// Messages produced by the Studio view.
#[derive(Debug, Clone)]
pub enum Message {
    Edited(text_editor::Action),
    OutputAction(text_editor::Action),
    Source(Dia),
    Target(Dia),
    RightTab(RightTab),
    Parse,
    /// A background parse finished (Err carries the parse error).
    Parsed(Result<Box<ParseDone>, String>),
    Convert,
    /// A background convert finished (Err carries the parse error; emit
    /// errors travel inside [`ConvertDone`], which still has a schema).
    Converted(Result<Box<ConvertDone>, String>),
    Format,
    /// A background format finished.
    Formatted(Result<String, String>),
    Copy,
    Open,
    Opened(Option<Result<OpenedFile, String>>),
    /// A file was dragged onto the window. Loads it into the input pane,
    /// which is what the pane is for — the same path `Open` takes.
    FileDropped(std::path::PathBuf),
    /// The divider between the two panes was dragged.
    PaneResized(pane_grid::ResizeEvent),
    Save,
    Saved(Option<Result<PathBuf, String>>),
    /// A pan/zoom/drag/fit event published by the ER diagram canvas.
    Diagram(diagram::Event),
    /// The Fit button: schedule a fit-to-viewport for the diagram.
    FitDiagram,
    /// Lay each subject area out as its own block (or stop doing so).
    ToggleAreas,
}

/// The result of a background parse: the schema plus how long the parse took.
#[derive(Debug, Clone)]
pub struct ParseDone {
    pub schema: Schema,
    pub elapsed_ms: f64,
}

/// The result of a background convert: the parsed schema, the combined
/// parse+emit warnings, and the emitted SQL (or the emit error).
#[derive(Debug, Clone)]
pub struct ConvertDone {
    pub schema: Schema,
    pub warnings: Vec<Warning>,
    pub sql: Result<String, String>,
}

/// State for the Studio view.
/// Which half of the studio a [`pane_grid`] pane is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaneSide {
    Input,
    Result,
}

pub struct Studio {
    /// The two panes and the ratio between them.
    ///
    /// A `pane_grid` rather than a `row!` of two `FillPortion(1)`s: the split
    /// is the thing the user drags, and `pane_grid` already owns that
    /// interaction — the grab area, the resize cursor, and clamping the ratio
    /// so neither side can be dragged out of existence.
    panes: pane_grid::State<PaneSide>,
    input: text_editor::Content,
    output: text_editor::Content,
    source: Dia,
    target: Dia,
    right_tab: RightTab,
    schema: Option<Schema>,
    /// Whether the diagram keeps each subject area together.
    group_by_area: bool,
    diagram: Diagram,
    warnings: Vec<Warning>,
    status: String,
    error: bool,
    /// The input has been edited since the last Parse/Convert/Open, so the
    /// Tables/Warnings panes may be stale.
    dirty: bool,
    /// A parse/convert/format is running in the background; the three
    /// buttons (and their shortcut) are disabled until it reports back.
    busy: bool,
}

impl Default for Studio {
    fn default() -> Self {
        Self {
            panes: pane_grid::State::with_configuration(pane_grid::Configuration::Split {
                axis: pane_grid::Axis::Vertical,
                ratio: 0.5,
                a: Box::new(pane_grid::Configuration::Pane(PaneSide::Input)),
                b: Box::new(pane_grid::Configuration::Pane(PaneSide::Result)),
            }),
            input: text_editor::Content::with_text(DEMO_SQL),
            output: text_editor::Content::new(),
            source: Dia::Postgres,
            target: Dia::Mysql,
            right_tab: RightTab::Tables,
            schema: None,
            group_by_area: false,
            diagram: Diagram::default(),
            warnings: Vec::new(),
            // See `Database::default`'s comment: retranslated on construction
            // if the persisted language isn't English.
            status: crate::i18n::EN.studio.status_ready.into(),
            error: false,
            dirty: false,
            busy: false,
        }
    }
}

impl Studio {
    /// The current status line and whether it should render as an error.
    pub fn status(&self) -> (&str, bool) {
        (&self.status, self.error)
    }

    /// A short context string for the bottom status bar's right side. While
    /// the Diagram tab is active it also reports the current zoom level.
    /// Dialect names (`self.source`/`self.target`) are proper nouns and stay
    /// untranslated; only the surrounding "N table(s)" wording is localized.
    pub fn context(&self, s: &Strings) -> String {
        let mut context = match &self.schema {
            Some(schema) => format!(
                "{} → {} · {}",
                self.source,
                self.target,
                (s.studio.table_count)(schema.tables.len())
            ),
            None => format!("{} → {}", self.source, self.target),
        };
        if self.right_tab == RightTab::Diagram && !self.diagram.is_empty() {
            context.push_str(&format!(" · zoom {:.0}%", self.diagram.scale * 100.0));
        }
        context
    }

    /// Invalidate the diagram's cached geometry after a theme switch, so the
    /// canvas repaints with the new mode's tokens.
    pub fn theme_changed(&mut self) {
        self.diagram.redraw();
    }

    /// Handle Ctrl/Cmd+Enter: run Parse (the Studio's primary action).
    pub fn run_shortcut(&mut self, s: &Strings) -> Task<Message> {
        self.update(Message::Parse, s)
    }

    /// Reset the status line to the current language's idle default, but
    /// only if it still holds *some* language's idle default — an
    /// in-progress or completed run's status is left untouched, matching the
    /// same "only chrome, not derived content" rule the rest of the app
    /// follows. Called when the Settings screen switches languages.
    pub fn retranslate_default_status(&mut self, s: &Strings) {
        use crate::i18n::{EN, JA};
        if self.status == EN.studio.status_ready || self.status == JA.studio.status_ready {
            self.status = s.studio.status_ready.to_string();
        }
    }

    /// Whether a background parse/convert/format is in flight (tints the
    /// status dot amber).
    pub fn working(&self) -> bool {
        self.busy
    }

    /// Whether the last parse/convert produced any warnings (used to tint the
    /// status line amber even when the run itself didn't error).
    pub fn has_warnings(&self) -> bool {
        !self.warnings.is_empty()
    }

    /// The last successfully parsed schema, if any. The Analyze view borrows
    /// this as the schema source for its index-check when no schema has been
    /// opened there directly.
    pub fn schema(&self) -> Option<&Schema> {
        self.schema.as_ref()
    }

    /// Whether the Tables/Warnings panes are stale: the input has been edited
    /// since the last Parse/Convert and there are parse results on screen.
    pub fn is_stale(&self) -> bool {
        self.dirty && self.schema.is_some()
    }

    pub fn update(&mut self, message: Message, s: &Strings) -> Task<Message> {
        match message {
            Message::Edited(action) => {
                // Only real edits (not cursor moves/selections) make the
                // parse results stale.
                if action.is_edit() {
                    self.dirty = true;
                }
                self.input.perform(action);
                Task::none()
            }
            Message::OutputAction(action) => {
                if !action.is_edit() {
                    self.output.perform(action);
                }
                Task::none()
            }
            Message::Source(d) => {
                self.source = d;
                Task::none()
            }
            Message::Target(d) => {
                self.target = d;
                Task::none()
            }
            Message::RightTab(tab) => {
                self.right_tab = tab;
                Task::none()
            }
            Message::Parse => {
                if self.busy {
                    return Task::none();
                }
                self.busy = true;
                self.dirty = false;
                self.status = s.studio.status_parsing.into();
                self.error = false;
                let input = self.input.text();
                Task::perform(parse_task(input, self.source.code()), Message::Parsed)
            }
            Message::Parsed(result) => {
                self.busy = false;
                match result {
                    Ok(done) => {
                        let ParseDone { schema, elapsed_ms } = *done;
                        self.status = (s.studio.status_parse_stats)(
                            schema.tables.len(),
                            schema.enums.len(),
                            schema.warnings.len(),
                            elapsed_ms,
                        );
                        self.error = false;
                        self.warnings = schema.warnings.clone();
                        self.diagram = Diagram::from_schema_with(&schema, self.group_by_area);
                        self.schema = Some(schema);
                    }
                    Err(e) => {
                        self.status = format!("{} {e}", s.studio.status_parse_error_prefix);
                        self.error = true;
                        self.schema = None;
                        self.diagram = Diagram::default();
                        self.warnings.clear();
                    }
                }
                Task::none()
            }
            Message::Convert => {
                if self.busy {
                    return Task::none();
                }
                self.busy = true;
                self.dirty = false;
                self.status = s.studio.status_converting.into();
                self.error = false;
                let input = self.input.text();
                Task::perform(
                    convert_task(input, self.source.code(), self.target.code()),
                    Message::Converted,
                )
            }
            Message::Converted(result) => {
                self.busy = false;
                match result {
                    Ok(done) => {
                        let ConvertDone {
                            schema,
                            warnings,
                            sql,
                        } = *done;
                        self.diagram = Diagram::from_schema_with(&schema, self.group_by_area);
                        match sql {
                            Ok(sql) => {
                                self.output = text_editor::Content::with_text(&sql);
                                self.right_tab = RightTab::Output;
                                self.status = (s.studio.status_convert_stats)(
                                    schema.tables.len(),
                                    schema.enums.len(),
                                    warnings.len(),
                                );
                                self.error = false;
                            }
                            Err(e) => {
                                self.output = text_editor::Content::new();
                                self.status = format!("{} {e}", s.studio.status_emit_error_prefix);
                                self.error = true;
                            }
                        }
                        self.warnings = warnings;
                        self.schema = Some(schema);
                    }
                    Err(e) => {
                        self.output = text_editor::Content::new();
                        self.status = format!("{} {e}", s.studio.status_parse_error_prefix);
                        self.error = true;
                        self.schema = None;
                        self.diagram = Diagram::default();
                        self.warnings.clear();
                    }
                }
                Task::none()
            }
            Message::Format => {
                // Guarded by the button being disabled for non-SQL sources,
                // but double-check here so a stray shortcut can't mangle DBML.
                if self.busy || !self.source.is_sql() {
                    return Task::none();
                }
                self.busy = true;
                self.status = s.studio.status_formatting.into();
                self.error = false;
                Task::perform(format_task(self.input.text()), Message::Formatted)
            }
            Message::Formatted(result) => {
                self.busy = false;
                match result {
                    Ok(formatted) => {
                        self.input = text_editor::Content::with_text(&formatted);
                        self.dirty = true;
                        self.status = s.studio.status_formatted.into();
                        self.error = false;
                    }
                    Err(e) => {
                        self.status = e;
                        self.error = true;
                    }
                }
                Task::none()
            }
            Message::Copy => {
                let text = self.output.text();
                if text.trim().is_empty() {
                    return Task::none();
                }
                self.status = s.studio.status_copied_output.into();
                self.error = false;
                iced::clipboard::write(text)
            }
            Message::Diagram(event) => {
                self.diagram.apply(event);
                Task::none()
            }
            Message::FitDiagram => {
                self.diagram.request_fit();
                Task::none()
            }
            Message::ToggleAreas => {
                self.group_by_area = !self.group_by_area;
                // A different arrangement of the same schema: rebuild and
                // re-fit. Hand-dragged positions go with it, as they do on a
                // re-parse.
                if let Some(schema) = &self.schema {
                    self.diagram = Diagram::from_schema_with(schema, self.group_by_area);
                }
                Task::none()
            }
            Message::Open => Task::perform(
                studio_files::open_file(s.common.could_not_read),
                Message::Opened,
            ),
            Message::Opened(Some(Ok(file))) => {
                self.input = text_editor::Content::with_text(&file.contents);
                if let Some(ext) = file.path.extension().and_then(|e| e.to_str()) {
                    if let Some(dia) = Dia::from_extension(ext) {
                        self.source = dia;
                    }
                }
                self.dirty = false;
                self.status = if file.lossy {
                    (s.studio.status_opened_lossy)(&file_name(&file.path))
                } else {
                    (s.studio.status_opened)(&file_name(&file.path))
                };
                self.error = false;
                Task::none()
            }
            Message::Opened(Some(Err(e))) => {
                self.status = e;
                self.error = true;
                Task::none()
            }
            Message::Opened(None) => Task::none(),
            Message::FileDropped(path) => {
                let could_not_read = s.common.could_not_read;
                // Read off the UI thread: a dropped file can be on a slow or
                // disconnected network share, and blocking here would freeze
                // the window mid-drop.
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            studio_files::read_file(path, could_not_read)
                        })
                        .await
                        .ok()
                    },
                    Message::Opened,
                )
            }
            Message::PaneResized(event) => {
                self.panes.resize(event.split, event.ratio);
                Task::none()
            }
            Message::Save => {
                let contents = self.output.text();
                if contents.trim().is_empty() {
                    self.status = s.studio.status_nothing_to_save.into();
                    self.error = true;
                    return Task::none();
                }
                let name = format!("schema.{}", self.target.extension());
                Task::perform(
                    studio_files::save_file(name, contents, s.common.could_not_save),
                    Message::Saved,
                )
            }
            Message::Saved(Some(Ok(path))) => {
                self.status = (s.studio.status_saved)(&file_name(&path));
                self.error = false;
                Task::none()
            }
            Message::Saved(Some(Err(e))) => {
                self.status = e;
                self.error = true;
                Task::none()
            }
            Message::Saved(None) => Task::none(),
        }
    }

    pub fn view(&self, s: &Strings) -> Element<'_, Message> {
        let copy = (!self.output.text().trim().is_empty()).then_some(Message::Copy);
        // Parse/Convert/Format pause while a background run is in flight.
        // Formatting additionally runs a SQL formatter, so it's only offered
        // for the four SQL source dialects — it would mangle DBML/Tabula.
        let parse = (!self.busy).then_some(Message::Parse);
        let convert = (!self.busy).then_some(Message::Convert);
        let format = (!self.busy && self.source.is_sql()).then_some(Message::Format);

        // The toolbar reads as two grouped clusters — [Source] ←→ [Export] —
        // each wrapped in the shared segment-group pill so its controls hang
        // together visually. Button order matches the ungrouped original.
        let source_group = container(
            row![
                text(s.studio.label_from).size(theme::SIZE_BODY),
                pick_list(Dia::sources(), Some(self.source), Message::Source),
                button(text(s.studio.button_parse).size(theme::SIZE_BODY))
                    .style(theme::primary_button)
                    .on_press_maybe(parse),
                button(text(s.common.open_ellipsis).size(theme::SIZE_BODY))
                    .style(button::secondary)
                    .on_press(Message::Open),
                button(text(s.studio.button_format).size(theme::SIZE_BODY))
                    .style(button::secondary)
                    .on_press_maybe(format),
            ]
            .spacing(theme::TOOLBAR_GAP)
            .align_y(iced::Alignment::Center),
        )
        .style(theme::segment_group)
        .padding([theme::SPACE_XS as u16, theme::SPACE_SM as u16]);

        let export_group = container(
            row![
                text(s.studio.label_to).size(theme::SIZE_BODY),
                pick_list(Dia::targets(), Some(self.target), Message::Target),
                button(text(s.studio.button_convert).size(theme::SIZE_BODY))
                    .style(theme::primary_button)
                    .on_press_maybe(convert),
                button(text(s.common.copy).size(theme::SIZE_BODY))
                    .style(button::secondary)
                    .on_press_maybe(copy),
                button(text(s.common.save_ellipsis).size(theme::SIZE_BODY))
                    .style(button::secondary)
                    .on_press(Message::Save),
            ]
            .spacing(theme::TOOLBAR_GAP)
            .align_y(iced::Alignment::Center),
        )
        .style(theme::segment_group)
        .padding([theme::SPACE_XS as u16, theme::SPACE_SM as u16]);

        let toolbar = row![source_group, Space::new().width(Length::Fill), export_group,]
            .spacing(theme::TOOLBAR_GAP)
            .align_y(iced::Alignment::Center);

        // Each pane's contents are built inside the closure: `PaneGrid` takes
        // an `Fn`, so anything constructed outside it could only be moved in
        // once, and neither the editor nor the result view is `Clone`.
        let panes = pane_grid::PaneGrid::new(&self.panes, |_id, side, _maximized| {
            let body: Element<'_, Message> = match side {
                PaneSide::Input => self.input_editor(),
                PaneSide::Result => self.right_pane(s),
            };
            pane_grid::Content::new(
                container(body)
                    .style(theme::card)
                    .padding(theme::SPACE_SM)
                    .height(Length::Fill),
            )
        })
        .spacing(theme::VIEW_GAP)
        // The grab area extends this far either side of the divider, so the
        // drag does not demand pixel-accurate aim at a 1px gap.
        .on_resize(8, Message::PaneResized)
        .width(Length::Fill)
        .height(Length::Fill);

        column![toolbar, panes]
            .spacing(theme::VIEW_GAP)
            .height(Length::Fill)
            .into()
    }

    /// The input pane: a SQL editor over `self.input`.
    ///
    /// `highlight_with` dims SQL comments so a pasted script's `--` lines read
    /// as annotations rather than as executable statements (see
    /// `sql_highlight`).
    fn input_editor(&self) -> Element<'_, Message> {
        text_editor(&self.input)
            .on_action(Message::Edited)
            .font(theme::mono_font())
            .size(theme::SIZE_CODE)
            .style(theme::editor)
            .highlight_with::<sql_highlight::SqlHighlighter>(
                sql_highlight::Settings,
                sql_highlight::format,
            )
            .height(Length::Fill)
            .into()
    }

    /// The right pane: segmented sub-tabs over Tables / Diagram / Output /
    /// Warnings, plus a right-aligned Fit button while the diagram shows.
    fn right_pane(&self, s: &Strings) -> Element<'_, Message> {
        let n_warn = self.warnings.len();
        let mut tabs = row![
            studio_cards::segment_button(
                s.studio.tab_tables,
                RightTab::Tables,
                self.right_tab,
                false
            ),
            studio_cards::segment_button(
                s.studio.tab_diagram,
                RightTab::Diagram,
                self.right_tab,
                false
            ),
            studio_cards::segment_button(
                s.studio.tab_output,
                RightTab::Output,
                self.right_tab,
                false
            ),
            studio_cards::segment_button(
                &(s.studio.tab_warnings)(n_warn),
                RightTab::Warnings,
                self.right_tab,
                n_warn > 0
            ),
        ]
        .spacing(theme::SPACE_XS)
        .align_y(iced::Alignment::Center);

        if self.right_tab == RightTab::Diagram {
            tabs = tabs.push(Space::new().width(Length::Fill));
            // Only offered when there is something to group.
            if !self.diagram.areas.is_empty() {
                tabs = tabs.push(
                    button(text(s.studio.button_areas).size(theme::SIZE_BODY))
                        .style(if self.group_by_area {
                            button::primary
                        } else {
                            button::secondary
                        })
                        .padding([2, theme::SPACE_SM as u16])
                        .on_press(Message::ToggleAreas),
                );
            }
            tabs = tabs.push(
                button(text(s.studio.button_fit).size(theme::SIZE_BODY))
                    .style(button::secondary)
                    .padding([2, theme::SPACE_SM as u16])
                    .on_press_maybe((!self.diagram.is_empty()).then_some(Message::FitDiagram)),
            );
        }

        let body: Element<'_, Message> = match self.right_tab {
            RightTab::Tables => self.tables_view(s),
            RightTab::Diagram => self.diagram_view(s),
            RightTab::Output => self.output_view(s),
            RightTab::Warnings => self.warnings_view(s),
        };

        column![tabs, body]
            .spacing(theme::SPACE_SM)
            .height(Length::Fill)
            .into()
    }

    /// The ER diagram canvas (or its empty state before the first parse).
    fn diagram_view(&self, s: &Strings) -> Element<'_, Message> {
        if self.diagram.is_empty() {
            return studio_cards::empty_state(s.studio.empty_diagram);
        }
        Element::from(
            canvas(DiagramCanvas {
                diagram: &self.diagram,
            })
            .width(Length::Fill)
            .height(Length::Fill),
        )
        .map(Message::Diagram)
    }

    fn tables_view(&self, s: &Strings) -> Element<'_, Message> {
        let Some(schema) = &self.schema else {
            return studio_cards::empty_state((s.studio.empty_tables)(theme::primary_modifier()));
        };
        if schema.tables.is_empty() && schema.enums.is_empty() {
            return studio_cards::empty_state(s.studio.empty_no_tables);
        }

        let mut list = column![].spacing(theme::SPACE_SM);
        for table in &schema.tables {
            list = list.push(studio_cards::table_card(table, s));
        }
        for e in &schema.enums {
            list = list.push(studio_cards::enum_card(e));
        }

        scrollable(list.padding([0, theme::SPACE_XS as u16]))
            .height(Length::Fill)
            .into()
    }

    fn output_view(&self, s: &Strings) -> Element<'_, Message> {
        if self.output.text().trim().is_empty() {
            return studio_cards::empty_state(s.studio.empty_output);
        }
        text_editor(&self.output)
            .on_action(Message::OutputAction)
            .font(theme::mono_font())
            .size(theme::SIZE_CODE)
            .style(theme::editor)
            .height(Length::Fill)
            .into()
    }

    fn warnings_view(&self, s: &Strings) -> Element<'_, Message> {
        if self.warnings.is_empty() {
            return studio_cards::empty_state(s.studio.empty_warnings);
        }
        let list = self
            .warnings
            .iter()
            .fold(column![].spacing(theme::SPACE_SM), |c, w| {
                c.push(studio_cards::warning_row(w))
            });
        scrollable(list).height(Length::Fill).into()
    }
}

// ─── Background tasks ───────────────────────────────────────────────────────
//
// Parse/convert/format are CPU-bound `core_wasm` calls. They run through
// `Task::perform` (off the UI thread) and, inside it, on
// `tokio::task::spawn_blocking` so a very large paste can't stall the async
// executor threads the Database ops share. `Schema` is plain owned data
// (derive Serialize/Clone, no interior pointers), so it is `Send` and crosses
// the thread boundary directly.

/// Parse `input` as `source` on a blocking thread, timing the parse itself.
async fn parse_task(input: String, source: &'static str) -> Result<Box<ParseDone>, String> {
    tokio::task::spawn_blocking(move || {
        let started = Instant::now();
        core_wasm::parsers::dispatch(&input, source)
            .map(|schema| {
                Box::new(ParseDone {
                    schema,
                    elapsed_ms: started.elapsed().as_secs_f64() * 1000.0,
                })
            })
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| format!("parser task failed: {e}"))?
}

/// Parse `input` as `source` and emit it as `target` on a blocking thread.
/// The outer `Err` is a parse error; an emit error rides inside
/// [`ConvertDone`] so the table browser still gets the parsed schema.
async fn convert_task(
    input: String,
    source: &'static str,
    target: &'static str,
) -> Result<Box<ConvertDone>, String> {
    tokio::task::spawn_blocking(move || {
        let schema = core_wasm::parsers::dispatch(&input, source).map_err(|e| e.to_string())?;
        let done = match core_wasm::emitters::dispatch_with_warnings(&schema, target) {
            Ok((sql, emit_warnings)) => {
                let mut warnings = schema.warnings.clone();
                warnings.extend(emit_warnings);
                ConvertDone {
                    schema,
                    warnings,
                    sql: Ok(sql),
                }
            }
            Err(e) => ConvertDone {
                warnings: schema.warnings.clone(),
                schema,
                sql: Err(e.to_string()),
            },
        };
        Ok(Box::new(done))
    })
    .await
    .map_err(|e| format!("convert task failed: {e}"))?
}

/// Pretty-print SQL on a blocking thread. Keeps keyword case as written
/// (uppercase=false) — matching the CLI's `format` default and avoiding
/// sqlformat's habit of uppercasing identifiers that look like keywords
/// (e.g. status).
async fn format_task(input: String) -> Result<String, String> {
    tokio::task::spawn_blocking(move || core_wasm::sqlfmt::pretty(&input, 2, false))
        .await
        .map_err(|e| format!("format task failed: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings() -> &'static crate::i18n::Strings {
        crate::i18n::strings(crate::i18n::Lang::En)
    }

    /// The two panes exist and start even, which is what the drag adjusts.
    #[test]
    fn the_studio_opens_with_two_panes() {
        let studio = Studio::default();
        assert_eq!(studio.panes.len(), 2);
        let sides: Vec<PaneSide> = studio.panes.iter().map(|(_, side)| *side).collect();
        assert!(sides.contains(&PaneSide::Input));
        assert!(sides.contains(&PaneSide::Result));
        assert_eq!(studio.panes.layout().splits().count(), 1);
    }

    /// Dragging the divider moves the split rather than being ignored — the
    /// whole point of `pane_grid` over a fixed `FillPortion(1)` row.
    #[test]
    fn dragging_the_divider_moves_the_split() {
        let mut studio = Studio::default();
        let split = *studio.panes.layout().splits().next().expect("one split");
        let _ = studio.update(
            Message::PaneResized(pane_grid::ResizeEvent { split, ratio: 0.75 }),
            strings(),
        );
        // The ratio lives inside the layout; `split_regions` reports it back
        // alongside the geometry the grid would use.
        let regions = studio
            .panes
            .layout()
            .split_regions(0.0, 0.0, iced::Size::new(1000.0, 500.0));
        let (_, _, ratio) = regions.get(&split).copied().expect("the split");
        assert!((ratio - 0.75).abs() < 1e-6, "ratio stayed at {ratio}");
    }

    /// The path a dropped file takes once it has been read. Loading it also
    /// picks the source dialect up from the extension, so a dropped `.dbml`
    /// does not get parsed as PostgreSQL.
    #[test]
    fn a_loaded_file_replaces_the_input_and_sets_the_dialect() {
        let mut studio = Studio::default();
        let _ = studio.update(
            Message::Opened(Some(Ok(OpenedFile {
                path: std::path::PathBuf::from("/tmp/schema.dbml"),
                contents: "Table users {\n  id int\n}\n".into(),
                lossy: false,
            }))),
            strings(),
        );
        assert!(studio.input.text().contains("Table users"));
        assert_eq!(studio.source, Dia::Dbml);
        assert!(!studio.dirty);
        assert!(!studio.error);
    }

    /// A lossy decode is surfaced rather than passed off as a clean read.
    #[test]
    fn a_lossy_file_says_so_in_the_status() {
        let mut studio = Studio::default();
        let _ = studio.update(
            Message::Opened(Some(Ok(OpenedFile {
                path: std::path::PathBuf::from("/tmp/schema.sql"),
                contents: "-- caf\u{fffd}".into(),
                lossy: true,
            }))),
            strings(),
        );
        let clean = {
            let mut s = Studio::default();
            let _ = s.update(
                Message::Opened(Some(Ok(OpenedFile {
                    path: std::path::PathBuf::from("/tmp/schema.sql"),
                    contents: "-- ok".into(),
                    lossy: false,
                }))),
                strings(),
            );
            s.status
        };
        assert_ne!(studio.status, clean);
    }

    #[test]
    fn a_failed_read_is_reported_as_an_error() {
        let mut studio = Studio::default();
        let _ = studio.update(
            Message::Opened(Some(Err("Could not read x.sql: nope".into()))),
            strings(),
        );
        assert!(studio.error);
        assert!(studio.status.contains("x.sql"));
    }
}
