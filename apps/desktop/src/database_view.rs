//! View code for the Database view: the operation toolbar (with the panel
//! toggles), the Connection card, per-op options card, run/copy row, and the
//! results area. Split out of `database.rs` (which keeps the state and update
//! logic) to keep both files focused and under the project size guideline.

use iced::widget::{
    button, checkbox, column, container, pick_list, row, scrollable, text, text_editor, text_input,
    Space,
};
use iced::{Element, Length};

use crate::database::{Database, Message, CONFIG_LABEL};
use crate::db_ops::{Backend, Fmt, Op, RunOutput};
use crate::explorer;
use crate::grid;
use crate::grid_edit::Overlay;
use crate::grid_model::RowLimit;
use crate::history_view;
use crate::i18n::{DatabaseStrings, Strings};
use crate::query_tabs;
use crate::theme;

/// The full Database view body.
pub fn view<'a>(db: &'a Database, s: &'a Strings) -> Element<'a, Message> {
    // While a run is in flight every control describing it is locked, so a
    // result can't land against controls that no longer match it (the update
    // logic drops those messages too — this is the visual half).
    let locked = db.running;

    // Toolbar: two top-level segments on the left — the query console
    // (always tabbed, the everyday surface) and the schema tools (the
    // administrative ops: schema/check/diff/migrate/sync). Splitting them
    // stops the daily activity and the occasional ones from competing in
    // one six-way picker. The panel toggles stay on the right.
    let in_tools = db.op != Op::Query;
    let mode_switch = container(
        row![
            button(text(s.database.segment_query).size(theme::SIZE_BODY))
                .style(theme::segment(!in_tools, false))
                .on_press_maybe((!locked).then_some(Message::Op(Op::Query))),
            button(text(s.database.segment_tools).size(theme::SIZE_BODY))
                .style(theme::segment(in_tools, false))
                .on_press_maybe((!locked).then_some(Message::Op(db.last_tool_op))),
        ]
        .spacing(2),
    )
    .style(theme::segment_group)
    .padding(2);

    let toggles = container(
        row![
            button(text(s.database.toggle_explorer).size(theme::SIZE_BODY))
                .style(theme::segment(db.explorer.is_open(), false))
                .on_press(Message::Explorer(explorer::Message::Toggle)),
            button(text(s.database.toggle_history).size(theme::SIZE_BODY))
                .style(theme::segment(db.history.is_open(), false))
                .on_press(Message::History(history_view::Message::Toggle)),
        ]
        .spacing(2),
    )
    .style(theme::segment_group)
    .padding(2);

    let mut toolbar = row![mode_switch]
        .spacing(theme::TOOLBAR_GAP)
        .align_y(iced::Alignment::Center);
    if in_tools {
        // The tool picker and its one-line description only exist inside
        // the tools segment; the query console needs neither.
        toolbar = toolbar.push(picker(Op::tools(), db.op, Message::Op, locked));
    }
    // The description doubles as the spacer: `Fill` pushes the toggles to
    // the right edge in both segments (empty text in the query segment).
    let description_text = if in_tools {
        db.op.description(&s.database)
    } else {
        ""
    };
    toolbar = toolbar
        .push(
            container(
                text(description_text)
                    .size(theme::SIZE_BODY)
                    .style(theme::dim_text)
                    .wrapping(text::Wrapping::None),
            )
            .width(Length::Fill)
            .clip(true),
        )
        .push(toggles);

    let mut col = column![toolbar, connection_card(db, s)]
        .spacing(theme::VIEW_GAP)
        .height(Length::Fill);

    if db.op == Op::Query {
        // The tab bar (DataGrip-style query consoles — `query_tabs.rs`) sits
        // above the editor; each tab owns its own SQL text and full result
        // state, so switching tabs restores everything exactly.
        col = col.push(query_tabs::view(db, s));
        // The query editor lives in the main flow, not an options card — it
        // is the operation's subject, and Format/Limit (output preferences)
        // sit inline on the Run row below.
        col = col.push(
            text_editor(&db.active_tab().editor)
                .on_action(Message::QueryEdited)
                .font(theme::mono_font())
                .size(theme::SIZE_CODE)
                .style(theme::editor)
                .height(Length::Fixed(200.0)),
        );
    }

    if db.op.has_options() {
        col = col.push(options_card(db, s));
    }

    let run_style: fn(&iced::Theme, button::Status) -> button::Style = if db.is_destructive() {
        button::danger
    } else {
        theme::primary_button
    };
    // While an op is in flight the Run button becomes Cancel — a
    // long-running query (or a hung server) must never hold the view
    // hostage with no way out.
    let run_button = if db.running {
        button(text(s.database.button_cancel_run).size(theme::SIZE_BODY))
            .style(button::danger)
            .on_press(Message::CancelOp)
    } else {
        button(text(run_label(db, &s.database)).size(theme::SIZE_BODY))
            .style(run_style)
            .on_press_maybe(db.can_run().then_some(Message::Run))
    };
    // EXPLAIN (Query op only): same enablement as Run — it needs the same
    // target — but secondary, since it never executes the query.
    let explain_button = (db.op == Op::Query).then(|| {
        button(text(s.database.button_explain).size(theme::SIZE_BODY))
            .style(button::secondary)
            .on_press_maybe((!db.running && db.can_run()).then_some(Message::Explain))
    });
    let copyable = match db.current_output() {
        Some(RunOutput::Grid(_)) => true,
        Some(RunOutput::Text(t)) => !t.is_empty(),
        None => false,
    };
    let copy_button = button(text(s.common.copy).size(theme::SIZE_BODY))
        .style(button::secondary)
        .on_press_maybe(copyable.then_some(Message::Copy));

    let mut run_row = row![run_button]
        .spacing(theme::SPACE_SM)
        .align_y(iced::Alignment::Center);
    if let Some(explain) = explain_button {
        run_row = run_row.push(explain);
    }
    run_row = run_row.push(Space::new().width(Length::Fill));
    if db.op == Op::Query {
        // Output preferences (not run options): how the result renders and
        // how many rows the client keeps — inline beside Copy, which acts on
        // the same output.
        run_row = run_row
            .push(
                text(s.database.label_format)
                    .size(theme::SIZE_CAPTION)
                    .style(theme::dim_text),
            )
            .push(picker(Fmt::all(), db.format, Message::Format, locked))
            .push(
                text(s.database.label_limit)
                    .size(theme::SIZE_CAPTION)
                    .style(theme::dim_text),
            )
            .push(picker(RowLimit::all(), db.limit, Message::Limit, locked))
            .push(
                checkbox(db.atomic)
                    .label(s.database.checkbox_atomic)
                    .size(theme::SIZE_CAPTION)
                    .on_toggle_maybe((!locked).then_some(Message::ToggleAtomic)),
            );
    }
    run_row = run_row.push(copy_button);

    // Results area: a structured grid for Table-format query results (with
    // its filter/copy/export toolbar), mono text for everything else;
    // otherwise a centered dim hint ("Running…" while an op is in flight on
    // an empty pane).
    let output_body: Element<'_, Message> = match db.current_output() {
        Some(RunOutput::Grid(g)) => {
            // Only reachable for the Query op (see `current_output`'s doc),
            // so the active tab's edit/grid state is the right source here.
            let tab = db.active_tab();
            // The editing layer renders only for grids carrying edit
            // provenance (explorer Previews of a keyed table) — and only
            // while edit mode is on or pending edits exist to display.
            let overlay = tab.edit_ctx.as_ref().and_then(|ctx| {
                (ctx.can_edit() && (tab.edit.on || !tab.edit.pending.is_empty())).then(|| Overlay {
                    state: &tab.edit,
                    editable: ctx.editable_columns(g),
                })
            });
            let mut body = column![results_toolbar(db, s)].spacing(theme::SPACE_SM);
            if let Some(bar) = pending_bar(db, &s.database) {
                body = body.push(bar);
            }
            body.push(grid::view(g, &tab.grid_view, overlay, &s.grid).map(Message::Grid))
                .height(Length::Fill)
                .into()
        }
        Some(RunOutput::Text(t)) => scrollable(
            text(t.clone())
                .font(theme::mono_font())
                .size(theme::SIZE_CODE),
        )
        .height(Length::Fill)
        .into(),
        None => {
            let hint = if db.running {
                s.database.run_label_running.to_string()
            } else {
                (s.database.results_empty_hint)(theme::primary_modifier())
            };
            container(text(hint).size(theme::SIZE_BODY).style(theme::dim_text))
                .center(Length::Fill)
                .into()
        }
    };
    let output = container(output_body)
        .style(theme::card)
        .padding(theme::SPACE_SM)
        .width(Length::Fill)
        .height(Length::Fill);

    let main: Element<'_, Message> = col.push(run_row).push(output).into();

    // The collapsible object-explorer panel sits to the left of the main
    // column and the query-history panel to its right; collapsing either
    // keeps its loaded state.
    let mut layout = row![].spacing(theme::VIEW_GAP).height(Length::Fill);
    if db.explorer.is_open() {
        layout = layout.push(
            db.explorer
                .view(
                    db.running,
                    db.target_valid(),
                    db.target_summary(s),
                    &s.explorer,
                )
                .map(Message::Explorer),
        );
    }
    layout = layout.push(main);
    if db.history.is_open() {
        layout = layout.push(
            db.history
                .view(db.running, &s.history)
                .map(Message::History),
        );
    }
    layout.into()
}

/// The results toolbar, shown only over a Grid result: a compact filter box
/// (case-insensitive substring across all cells), the editing gate (an Edit
/// toggle for keyed table previews, an explanatory note otherwise), the
/// cell/row copy pair (enabled once a cell is selected), and "Save…"
/// (CSV/JSON export of the current filtered + sorted view).
fn results_toolbar<'a>(db: &'a Database, s: &'a Strings) -> Element<'a, Message> {
    let tab = db.active_tab();
    let has_selection = tab.grid_view.selected.is_some();

    let mut bar = row![
        text_input(s.database.filter_rows_placeholder, &tab.grid_view.filter)
            .size(theme::SIZE_BODY)
            .width(Length::Fixed(220.0))
            .on_input(Message::FilterChanged)
    ]
    .spacing(theme::SPACE_SM)
    .align_y(iced::Alignment::Center);

    // The editing safety gate, spelled out: only explorer Previews of a
    // keyed table get the Edit toggle; everything else says why not.
    match tab.edit_ctx.as_deref() {
        Some(ctx) if ctx.can_edit() => {
            bar = bar.push(
                container(
                    button(text(s.database.edit_toggle).size(theme::SIZE_BODY))
                        .style(theme::segment(tab.edit.on, false))
                        .on_press(Message::ToggleEdit),
                )
                .style(theme::segment_group)
                .padding(2),
            );
        }
        Some(_) => {
            bar = bar.push(
                text(s.database.editing_unavailable_no_pk)
                    .size(theme::SIZE_CAPTION)
                    .style(theme::dim_text),
            );
        }
        None => {
            bar = bar.push(
                text(s.database.editing_available_for_previews)
                    .size(theme::SIZE_CAPTION)
                    .style(theme::faint_text),
            );
        }
    }

    bar.push(Space::new().width(Length::Fill))
        .push(
            button(text(s.database.button_copy_cell).size(theme::SIZE_BODY))
                .style(button::secondary)
                .on_press_maybe(has_selection.then_some(Message::CopyCell)),
        )
        .push(
            button(text(s.database.button_copy_row).size(theme::SIZE_BODY))
                .style(button::secondary)
                .on_press_maybe(has_selection.then_some(Message::CopyRow)),
        )
        .push(
            button(text(s.common.save_ellipsis).size(theme::SIZE_BODY))
                .style(button::secondary)
                .on_press(Message::SaveResults),
        )
        .into()
}

/// The pending-changes bar over an editable grid: count, the NULL hint, and
/// the Discard / Apply pair. Only rendered while pending edits exist. Apply
/// is danger-styled (it writes) and routes through the confirmation modal.
fn pending_bar<'a>(db: &'a Database, s: &'a DatabaseStrings) -> Option<Element<'a, Message>> {
    let n = db.active_tab().edit.pending.len();
    if n == 0 {
        return None;
    }
    let can_apply = !db.running && db.can_run();
    let bar = row![
        text((s.pending_changes)(n)).size(theme::SIZE_BODY),
        text(s.pending_hint)
            .size(theme::SIZE_CAPTION)
            .style(theme::dim_text),
        Space::new().width(Length::Fill),
        button(text(s.button_discard).size(theme::SIZE_BODY))
            .style(button::secondary)
            .on_press_maybe((!db.running).then_some(Message::DiscardEdits)),
        button(text(s.button_apply_ellipsis).size(theme::SIZE_BODY))
            .style(button::danger)
            .on_press_maybe(can_apply.then_some(Message::ApplyEdits)),
    ]
    .spacing(theme::SPACE_SM)
    .align_y(iced::Alignment::Center);
    Some(
        container(bar)
            .style(theme::grid_dirty)
            .padding([theme::SPACE_XS as u16, theme::SPACE_SM as u16])
            .width(Length::Fill)
            .into(),
    )
}

/// The Run button's dynamic label.
fn run_label(db: &Database, s: &DatabaseStrings) -> &'static str {
    if db.running {
        return s.run_label_running;
    }
    match db.op {
        Op::Query => s.run_label_query,
        Op::Schema => s.run_label_schema,
        Op::Check => s.run_label_check,
        Op::Diff => s.run_label_diff,
        Op::Relations => s.run_label_relations,
        Op::Migrate => {
            if db.apply {
                s.run_label_migrate_apply
            } else {
                s.run_label_migrate_plan
            }
        }
        Op::Sync => {
            if db.write {
                s.run_label_sync_write
            } else {
                s.run_label_sync_dry
            }
        }
    }
}

/// The "Connection" card: the single place the run target is chosen — config
/// path + Browse…, the saved-connection picker (whenever any exist), and the
/// source/sink backend picker — headed by a live target-summary caption, the
/// same string the status bar context reuses.
fn connection_card<'a>(db: &'a Database, s: &'a Strings) -> Element<'a, Message> {
    let locked = db.running;

    let summary: Element<'_, Message> = match db.target_summary(s) {
        Some(target) => text(target)
            .size(theme::SIZE_CAPTION)
            .style(theme::dim_text)
            .into(),
        None => text(s.database.no_target)
            .size(theme::SIZE_CAPTION)
            .style(theme::faint_text)
            .into(),
    };
    let header = row![
        text(s.database.label_connection)
            .size(theme::SIZE_CAPTION)
            .style(theme::dim_text),
        Space::new().width(Length::Fill),
        summary,
    ]
    .spacing(theme::SPACE_SM)
    .align_y(iced::Alignment::Center);

    let mut inputs = row![
        text_input("path/to/db-tabula.toml", &db.config_path)
            .size(theme::SIZE_BODY)
            .on_input_maybe((!locked).then_some(Message::ConfigPathChanged)),
        button(text(s.common.browse_ellipsis).size(theme::SIZE_BODY))
            .style(button::secondary)
            .on_press_maybe((!locked).then_some(Message::Browse)),
    ]
    .spacing(theme::SPACE_SM)
    .align_y(iced::Alignment::Center);

    if !db.saved_conns.is_empty() {
        let selected = db.conn.clone().unwrap_or_else(|| CONFIG_LABEL.into());
        inputs = inputs.push(
            text(s.database.label_conn)
                .size(theme::SIZE_CAPTION)
                .style(theme::dim_text),
        );
        if locked {
            inputs = inputs.push(locked_field(selected));
        } else {
            let mut opts = vec![CONFIG_LABEL.to_string()];
            opts.extend(db.saved_conns.iter().cloned());
            inputs = inputs.push(
                pick_list(opts, Some(selected), |sel: String| {
                    Message::Conn((sel != CONFIG_LABEL).then_some(sel))
                })
                .text_size(theme::SIZE_BODY),
            );
        }
    }

    // The source/sink picker selects the target (for config-backed queries
    // and the explorer), so it lives here rather than in Options.
    inputs = inputs
        .push(
            text(s.database.label_on)
                .size(theme::SIZE_CAPTION)
                .style(theme::dim_text),
        )
        .push(picker(Backend::all(), db.backend, Message::Backend, locked));

    container(column![header, inputs].spacing(theme::SPACE_SM))
        .style(theme::card)
        .padding(theme::SPACE_MD)
        .width(Length::Fill)
        .into()
}

/// The bordered "Options" card, contents specific to the selected op. Only
/// ops with true options render one (Schema, Migrate, Sync) — see
/// [`Op::has_options`].
fn options_card<'a>(db: &'a Database, s: &'a Strings) -> Element<'a, Message> {
    // Saved connections have no configured default table, so Schema runs
    // against one require the table to be filled in.
    let caption_label = if db.op == Op::Schema && db.conn_selected() {
        s.database.options_table_required_note
    } else {
        s.database.label_options
    };
    let caption = text(caption_label)
        .size(theme::SIZE_CAPTION)
        .style(theme::dim_text);

    let locked = db.running;
    let body: Element<'_, Message> = match db.op {
        Op::Schema => {
            let placeholder = if db.conn_selected() {
                s.database.placeholder_table_required
            } else {
                s.database.placeholder_table_default
            };
            row![
                text(s.database.label_table).size(theme::SIZE_BODY),
                text_input(placeholder, &db.table)
                    .size(theme::SIZE_BODY)
                    .on_input_maybe((!locked).then_some(Message::TableChanged)),
                checkbox(db.ddl)
                    .label(s.database.checkbox_as_ddl)
                    .on_toggle_maybe((!locked).then_some(Message::ToggleDdl)),
            ]
            .spacing(theme::SPACE_SM)
            .align_y(iced::Alignment::Center)
            .into()
        }
        Op::Migrate => row![
            checkbox(db.apply)
                .label(s.database.checkbox_apply_execute_ddl)
                .on_toggle_maybe((!locked).then_some(Message::ToggleApply)),
            checkbox(db.allow_destructive)
                .label(s.database.checkbox_allow_destructive)
                .on_toggle_maybe((!locked).then_some(Message::ToggleAllowDestructive)),
        ]
        .spacing(theme::SPACE_SM)
        .align_y(iced::Alignment::Center)
        .into(),
        Op::Sync => row![
            checkbox(db.write)
                .label(s.database.checkbox_write_apply)
                .on_toggle_maybe((!locked).then_some(Message::ToggleWrite)),
            checkbox(db.prune)
                .label(s.database.checkbox_prune)
                .on_toggle_maybe((!locked).then_some(Message::TogglePrune)),
        ]
        .spacing(theme::SPACE_SM)
        .align_y(iced::Alignment::Center)
        .into(),
        Op::Relations => row![
            checkbox(db.rel_verify)
                .label(s.database.checkbox_rel_verify)
                .on_toggle_maybe((!locked).then_some(Message::ToggleRelVerify)),
            checkbox(db.rel_discover)
                .label(s.database.checkbox_rel_discover)
                .on_toggle_maybe((!locked).then_some(Message::ToggleRelDiscover)),
            checkbox(db.rel_migration)
                .label(s.database.checkbox_rel_migration)
                .on_toggle_maybe((!locked).then_some(Message::ToggleRelMigration)),
        ]
        .spacing(theme::SPACE_SM)
        .align_y(iced::Alignment::Center)
        .into(),
        // Query, Check, and Diff have no options card (`Op::has_options`).
        Op::Query | Op::Check | Op::Diff => Space::new().into(),
    };

    container(column![caption, body].spacing(theme::SPACE_SM))
        .style(theme::card)
        .padding(theme::SPACE_MD)
        .width(Length::Fill)
        .into()
}

/// A pick_list that locks while a run is in flight. iced 0.14's `pick_list`
/// has no disabled state, so the locked form swaps in a same-shaped, dimmed
/// read-only field showing the current selection. Sized to the 13px body
/// scale so the toolbar, Connection card, and Run row stay compact at the
/// window's minimum width.
fn picker<'a, T>(
    options: Vec<T>,
    selected: T,
    on_select: impl Fn(T) -> Message + 'a,
    locked: bool,
) -> Element<'a, Message>
where
    T: std::fmt::Display + Clone + PartialEq + 'a,
{
    if locked {
        locked_field(selected.to_string())
    } else {
        pick_list(options, Some(selected), on_select)
            .text_size(theme::SIZE_BODY)
            .into()
    }
}

/// The non-interactive stand-in for a locked picker: current value, dimmed,
/// with the pick_list's footprint.
fn locked_field<'a>(label: String) -> Element<'a, Message> {
    container(text(label).style(theme::dim_text))
        .style(theme::card)
        .padding([5, 10])
        .into()
}
