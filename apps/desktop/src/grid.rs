//! The query-results grid: renders a [`GridData`] through a [`GridView`]
//! (sort/filter/selection state from `grid_model.rs`) as a real table —
//! clickable sortable headers with ▲/▼ indicators, zebra-striped monospace
//! rows, click-to-select cells with a brand outline, per-column widths sized
//! to content (clamped, with `…` truncation), and both-direction scrolling so
//! wide result sets pan instead of squashing.

use iced::widget::{column, container, mouse_area, row, scrollable, text, text_input};
use iced::{Element, Length};

use crate::db_ops::GridData;
use crate::grid_edit::Overlay;
use crate::grid_model::{Event, GridView, SortDir};
use crate::i18n::GridStrings;
use crate::textwidth::{display_cols, truncate_cols};
use crate::theme;

/// Widget id of the in-cell editor, so opening it can focus it.
pub const EDIT_INPUT_ID: &str = "grid-edit-cell";

/// Header text size.
const HEADER_SIZE: f32 = 12.5;
/// Cell text size (monospace).
const CELL_SIZE: f32 = 13.0;
/// Approximate advance width of one monospace character at [`CELL_SIZE`].
const CHAR_WIDTH: f32 = 7.8;
/// Horizontal padding inside a cell, per side.
const CELL_PAD_X: f32 = 6.0;
/// Compact row height.
const ROW_HEIGHT: f32 = 26.0;
/// Column width clamp, in characters.
const MIN_CHARS: usize = 6;
/// Column width clamp, in characters; longer cells truncate with `…`.
const MAX_CHARS: usize = 48;
/// Extra display columns reserved in every header for the sort arrow, so
/// column widths don't jump when a sort is applied or cycled off.
const ARROW_COLS: usize = 2;

/// How `NULL` is displayed (faint, to stand apart from real values).
const NULL_DISPLAY: &str = "NULL";

/// Render `grid` through `state` as a scrollable table. Headers click to
/// cycle the sort, cells click to select, and the dim footer reports
/// "N of M row(s)" while filtering plus a "(limited)" note when the query
/// path truncated the fetch. The grid never squashes columns to fit — wide
/// result sets scroll both ways.
///
/// `edit` (present only for editable table previews — see `grid_edit.rs`)
/// layers the editing affordances on top: dirty cells render their pending
/// value with an amber tint, and the cell being edited swaps in a focused
/// `text_input` sized to the cell.
pub fn view<'a>(
    grid: &GridData,
    state: &GridView,
    edit: Option<Overlay<'a>>,
    s: &'a GridStrings,
) -> Element<'a, Event> {
    let widths = column_widths(grid);
    let indices = state.indices(grid);
    // Split the overlay into the long-lived edit state (borrowed for 'a, so
    // the editor's draft can be rendered without cloning per keystroke) and
    // the per-column editability flags (consumed by value while building).
    let edit_state = edit.as_ref().map(|o| o.state);
    let editing_cell = edit_state.and_then(|s| s.editing);

    let header = container(row(grid.columns.iter().zip(&widths).enumerate().map(
        |(i, (name, w))| {
            let arrow = match state.sort {
                Some((c, SortDir::Asc)) if c == i => " ▲",
                Some((c, SortDir::Desc)) if c == i => " ▼",
                _ => "",
            };
            let label = text(format!("{name}{arrow}"))
                .size(HEADER_SIZE)
                .font(theme::bold_font())
                .wrapping(text::Wrapping::None);
            mouse_area(cell_box(label, *w, CellStyle::Plain))
                .interaction(iced::mouse::Interaction::Pointer)
                .on_press(Event::SortColumn(i))
                .into()
        },
    )))
    .style(theme::grid_header);

    let mut body = column![
        header,
        iced::widget::rule::horizontal(1).style(theme::hairline)
    ];

    if grid.rows.is_empty() {
        body = body.push(empty_note(s.no_rows));
    } else if indices.is_empty() {
        body = body.push(empty_note(s.no_rows_match_filter));
    }

    for (display_i, &ri) in indices.iter().enumerate() {
        let Some(data_row) = grid.rows.get(ri) else {
            continue;
        };
        let cells = row(data_row
            .iter()
            .zip(&widths)
            .enumerate()
            .map(|(ci, (value, w))| {
                // The cell being edited swaps in a focused text input.
                if editing_cell == Some((ri, ci)) {
                    if let Some(s) = edit_state {
                        return edit_input(&s.draft, *w);
                    }
                }
                // A pending (dirty) edit displays its new value, amber-tinted.
                let pending_value = edit_state
                    .and_then(|s| s.pending.get(&(ri, ci)))
                    .map(String::as_str);
                let mut cell = match (pending_value, value) {
                    (Some(p), _) => text(truncate(p)).size(CELL_SIZE).font(theme::mono_font()),
                    (None, Some(v)) => text(truncate(v)).size(CELL_SIZE).font(theme::mono_font()),
                    (None, None) => text(NULL_DISPLAY)
                        .size(CELL_SIZE)
                        .font(theme::mono_font())
                        .style(theme::faint_text),
                };
                // While edit mode is on, read-only columns (bytes, computed
                // columns, …) render dim as a "can't edit this" hint.
                let col_editable = edit
                    .as_ref()
                    .is_none_or(|o| o.editable.get(ci).copied().unwrap_or(false));
                if !col_editable && edit_state.is_some_and(|s| s.on) {
                    cell = cell.style(theme::faint_text);
                }
                let style = if pending_value.is_some() {
                    CellStyle::Dirty
                } else if state.selected == Some((ri, ci)) {
                    CellStyle::Selected
                } else {
                    CellStyle::Plain
                };
                mouse_area(cell_box(cell.wrapping(text::Wrapping::None), *w, style))
                    .on_press(Event::SelectCell { row: ri, col: ci })
                    .into()
            }));
        let striped = if display_i % 2 == 1 {
            container(cells).style(theme::grid_zebra)
        } else {
            container(cells)
        };
        body = body.push(striped);
    }

    let table = scrollable(body)
        .direction(scrollable::Direction::Both {
            vertical: scrollable::Scrollbar::new(),
            horizontal: scrollable::Scrollbar::new(),
        })
        .width(Length::Fill)
        .height(Length::Fill);

    let footer = text(footer_line(grid, state, indices.len(), s))
        .size(theme::SIZE_CAPTION)
        .style(theme::dim_text);

    column![table, footer]
        .spacing(theme::SPACE_XS)
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

/// The dim footer: "N of M row(s)" while filtering, else "M row(s)", plus a
/// "showing first M row(s) (limited)" note when the fetch was truncated by
/// the row limit.
fn footer_line(grid: &GridData, state: &GridView, shown: usize, s: &GridStrings) -> String {
    let total = grid.row_count;
    let mut line = if state.is_filtering() {
        (s.footer_of_total)(shown, total)
    } else {
        (s.footer_total)(total)
    };
    if grid.limited {
        line.push_str(&(s.footer_limited_suffix)(total));
    }
    line
}

/// A dim placeholder row for an empty (or fully filtered-out) result.
fn empty_note<'a>(note: &'a str) -> Element<'a, Event> {
    container(text(note).size(CELL_SIZE).style(theme::dim_text))
        .padding([theme::SPACE_SM as u16, CELL_PAD_X as u16])
        .into()
}

/// How a data cell is decorated: plain, brand-outlined (selected), or
/// amber-tinted (a pending edit).
#[derive(Clone, Copy, PartialEq, Eq)]
enum CellStyle {
    Plain,
    Selected,
    Dirty,
}

/// One fixed-width, fixed-height cell container. Clipped, so a cell whose
/// glyph advances exceed the estimated column width (e.g. CJK fallback
/// fonts) can never paint over its neighbor.
fn cell_box<'a>(
    content: iced::widget::Text<'a>,
    width: f32,
    style: CellStyle,
) -> Element<'a, Event> {
    let boxed = container(content)
        .width(Length::Fixed(width))
        .height(Length::Fixed(ROW_HEIGHT))
        .padding([0u16, CELL_PAD_X as u16])
        .align_y(iced::Alignment::Center)
        .clip(true);
    match style {
        CellStyle::Plain => boxed.into(),
        CellStyle::Selected => boxed.style(theme::grid_selected).into(),
        CellStyle::Dirty => boxed.style(theme::grid_dirty).into(),
    }
}

/// The in-cell editor: a monospace `text_input` sized to the cell, focused
/// on open (see `database_results.rs`). Enter commits, Escape cancels (via
/// the app-level Escape shortcut).
fn edit_input<'a>(draft: &'a str, width: f32) -> Element<'a, Event> {
    let input = text_input("", draft)
        .id(EDIT_INPUT_ID)
        .size(CELL_SIZE)
        .font(theme::mono_font())
        .padding([2, 4])
        .on_input(Event::EditDraft)
        .on_submit(Event::EditSubmit);
    container(input)
        .width(Length::Fixed(width))
        .height(Length::Fixed(ROW_HEIGHT))
        .align_y(iced::Alignment::Center)
        .clip(true)
        .into()
}

/// Per-column pixel widths: max(header cols + arrow reserve, widest cell
/// cols) clamped to [`MIN_CHARS`]..=[`MAX_CHARS`], converted at the monospace
/// advance width plus cell padding. Widths derive from **all** rows, not the
/// filtered view, so columns don't shift while typing a filter.
fn column_widths(grid: &GridData) -> Vec<f32> {
    grid.columns
        .iter()
        .enumerate()
        .map(|(i, name)| {
            let mut cols = display_cols(name) + ARROW_COLS;
            for row in &grid.rows {
                let cell_cols = match row.get(i).and_then(|c| c.as_ref()) {
                    Some(v) => display_cols(v),
                    None => NULL_DISPLAY.len(),
                };
                cols = cols.max(cell_cols);
            }
            let cols = cols.clamp(MIN_CHARS, MAX_CHARS);
            (cols as f32) * CHAR_WIDTH + CELL_PAD_X * 2.0
        })
        .collect()
}

/// Truncate a display value to [`MAX_CHARS`] display columns with a trailing
/// `…`. The full value stays intact in [`GridData`] for the copy paths.
fn truncate(s: &str) -> String {
    truncate_cols(s, MAX_CHARS)
}
