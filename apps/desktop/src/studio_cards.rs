//! Rendering helpers for the Studio's right pane: the segmented sub-tab
//! buttons, table/enum browser cards, and warning rows. Split out of
//! `studio.rs` to keep that module focused on state and layout.

use core_wasm::ir::{EnumType, Severity, Table, Warning};
use iced::widget::{button, column, container, row, text, Space};
use iced::{Element, Length};

use crate::i18n::Strings;
use crate::studio::{Message, RightTab};
use crate::theme;

/// A segmented sub-tab button.
pub fn segment_button<'a>(
    label: &str,
    tab: RightTab,
    current: RightTab,
    warn: bool,
) -> Element<'a, Message> {
    let active = tab == current;
    button(text(label.to_string()).size(theme::SIZE_BODY))
        .style(theme::segment(active, warn))
        .on_press(Message::RightTab(tab))
        .into()
}

/// Centered dim text for empty states.
pub fn empty_state<'a>(msg: impl Into<String>) -> Element<'a, Message> {
    container(
        text(msg.into())
            .size(theme::SIZE_BODY)
            .style(theme::dim_text),
    )
    .center(Length::Fill)
    .into()
}

/// One table card: a header row plus one row per column.
pub fn table_card(table: &Table, s: &Strings) -> Element<'static, Message> {
    let pk_cols: Vec<String> = table
        .primary_key
        .as_ref()
        .map(|pk| pk.columns.clone())
        .unwrap_or_default();
    let fk_cols: std::collections::HashSet<String> = table
        .foreign_keys
        .iter()
        .flat_map(|fk| fk.columns.iter().cloned())
        .collect();

    let header = row![
        text(table.name.clone())
            .size(theme::SIZE_BODY)
            .font(theme::bold_font()),
        Space::new().width(Length::Fill),
        text((s.studio.col_count)(table.columns.len()))
            .size(theme::SIZE_CAPTION)
            .style(theme::dim_text),
    ]
    .align_y(iced::Alignment::Center);

    let mut rows = column![header].spacing(theme::SPACE_XS);
    for col in &table.columns {
        let glyph = if pk_cols.contains(&col.name) {
            text("⚿").style(|theme: &iced::Theme| iced::widget::text::Style {
                color: Some(theme::tokens(theme).gold),
            })
        } else if fk_cols.contains(&col.name) {
            text("↗").style(|theme: &iced::Theme| iced::widget::text::Style {
                color: Some(theme::tokens(theme).info),
            })
        } else {
            text(" ")
        };

        let mut r = row![
            glyph.size(theme::SIZE_BODY).width(Length::Fixed(16.0)),
            text(col.name.clone())
                .size(theme::SIZE_CODE)
                .font(theme::mono_font())
                .width(Length::FillPortion(2)),
        ]
        .spacing(theme::SPACE_SM)
        .align_y(iced::Alignment::Center);

        r = r.push(Space::new().width(Length::Fill));
        r = r.push(
            text(col.native_type.clone())
                .size(theme::SIZE_CODE)
                .font(theme::mono_font())
                .style(theme::dim_text),
        );
        if !col.nullable {
            r = r.push(
                container(text("NN").size(10).style(theme::badge_label))
                    .style(theme::badge)
                    .padding([1u16, 5u16]),
            );
        }
        rows = rows.push(r);
    }

    container(rows)
        .style(theme::panel)
        .padding(theme::SPACE_SM)
        .width(Length::Fill)
        .into()
}

/// A card summarizing one enum type.
pub fn enum_card(e: &EnumType) -> Element<'static, Message> {
    container(
        row![
            text(e.name.clone())
                .size(theme::SIZE_BODY)
                .font(theme::bold_font()),
            text(format!(" — {}", e.values.join(", ")))
                .size(theme::SIZE_BODY)
                .style(theme::dim_text),
        ]
        .align_y(iced::Alignment::Center),
    )
    .style(theme::panel)
    .padding(theme::SPACE_SM)
    .width(Length::Fill)
    .into()
}

/// One conversion warning row, prefixed with a severity glyph and colored by
/// severity.
pub fn warning_row(w: &Warning) -> Element<'static, Message> {
    let severity = w.severity.clone();
    let icon = match severity {
        Severity::Error => "✗",
        Severity::Warning => "⚠",
        Severity::Info => "ℹ",
    };
    let loc = w
        .location
        .as_deref()
        .map(|l| format!("  ({l})"))
        .unwrap_or_default();
    text(format!("{icon} {}{loc}", w.message))
        .size(theme::SIZE_BODY)
        .style(move |theme: &iced::Theme| {
            let t = theme::tokens(theme);
            let color = match severity {
                Severity::Error => t.danger,
                Severity::Warning => t.warning,
                Severity::Info => t.info,
            };
            iced::widget::text::Style { color: Some(color) }
        })
        .into()
}
