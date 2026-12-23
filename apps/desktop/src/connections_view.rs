//! View code for the Connections view: the grouped list (with per-row Edit/
//! Test/Remove actions and an SSH badge), and the Add/Edit form (backend
//! picker, backend-specific fields, the SSH tunnel section, and the inline
//! test-connection result). Split out of `connections.rs` (state + update
//! logic) the same way `database.rs`/`database_view.rs` are.

use std::collections::BTreeMap;

use iced::widget::{
    button, checkbox, column, container, pick_list, row, scrollable, text, text_input, Space,
};
use iced::{Alignment, Element, Length};

use db_tabula::conn::SavedConnection;

use crate::connections::{
    AuthKind, BackendKind, ConnForm, Connections, HopForm, Message, Mode, TestOutcome,
};
use crate::i18n::{ConnectionsStrings, Strings};
use crate::theme;

/// The full Connections view body.
pub fn view<'a>(c: &'a Connections, s: &'a Strings) -> Element<'a, Message> {
    match &c.mode {
        Mode::List => list_view(c, s),
        Mode::Form(form) => form_view(form, s),
    }
}

// ─── List view ──────────────────────────────────────────────────────────────

fn list_view<'a>(c: &'a Connections, s: &'a Strings) -> Element<'a, Message> {
    let cs = &s.connections;

    let header = row![
        Space::new().width(Length::Fill),
        button(text(cs.button_add).size(theme::SIZE_BODY))
            .style(theme::primary_button)
            .on_press(Message::AddNew),
    ]
    .align_y(Alignment::Center);

    let mut col = column![header]
        .spacing(theme::VIEW_GAP)
        .height(Length::Fill);

    let (status, error) = c.status();
    if !status.is_empty() {
        col = col.push(
            text(status.to_string())
                .size(theme::SIZE_BODY)
                .style(if error {
                    theme::danger_text
                } else {
                    theme::dim_text
                }),
        );
    }

    if let Some(why) = &c.not_encrypted {
        col = col.push(
            text((cs.not_encrypted)(why))
                .size(theme::SIZE_BODY)
                .style(theme::warning_text),
        );
    }

    let body: Element<'_, Message> = if c.store.is_empty() {
        let message = if c.loading {
            cs.loading
        } else {
            cs.empty_state
        };
        container(text(message).size(theme::SIZE_BODY).style(theme::dim_text))
            .center(Length::Fill)
            .into()
    } else {
        scrollable(grouped_list(c, s)).height(Length::Fill).into()
    };

    col.push(body).into()
}

/// Group connections by their `group` field (`None` under an i18n'd
/// "Ungrouped" bucket, sorted last), each rendered as a card of rows.
fn grouped_list<'a>(c: &'a Connections, s: &'a Strings) -> Element<'a, Message> {
    let cs = &s.connections;
    let mut groups: BTreeMap<Option<String>, Vec<(&'a String, &'a SavedConnection)>> =
        BTreeMap::new();
    for (name, saved) in &c.store {
        groups
            .entry(saved.group.clone())
            .or_default()
            .push((name, saved));
    }
    let mut keys: Vec<Option<String>> = groups.keys().cloned().collect();
    keys.sort_by(|a, b| match (a, b) {
        (None, None) => std::cmp::Ordering::Equal,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (Some(_), None) => std::cmp::Ordering::Less,
        (Some(x), Some(y)) => x.cmp(y),
    });

    let mut col = column![].spacing(theme::VIEW_GAP);
    for key in keys {
        let label = key
            .clone()
            .unwrap_or_else(|| cs.group_ungrouped.to_string());
        let rows = groups.remove(&key).unwrap_or_default();
        let mut group_col = column![text(label).size(theme::SIZE_BODY).font(theme::bold_font())]
            .spacing(theme::SPACE_SM);
        for (name, saved) in rows {
            group_col = group_col.push(conn_row(c, name, saved, s));
        }
        col = col.push(
            container(group_col)
                .style(theme::card)
                .padding(theme::SPACE_MD)
                .width(Length::Fill),
        );
    }
    col.into()
}

/// One saved connection's row: name + SSH badge + actions on top, the
/// redacted backend summary below, and (once run) the last test outcome.
fn conn_row<'a>(
    c: &'a Connections,
    name: &'a str,
    saved: &'a SavedConnection,
    s: &'a Strings,
) -> Element<'a, Message> {
    let cs = &s.connections;

    let mut top = row![text(name).size(theme::SIZE_BODY).font(theme::bold_font())]
        .spacing(theme::SPACE_SM)
        .align_y(Alignment::Center);
    if saved.ssh.is_some() {
        top = top.push(
            container(text(cs.ssh_badge).size(10.0))
                .style(theme::badge)
                .padding([1, 6]),
        );
    }
    top = top.push(Space::new().width(Length::Fill));

    let testing = c.list_test_in_flight.as_deref() == Some(name);
    top = top
        .push(row_action(
            cs.action_test,
            button::secondary,
            (!testing).then(|| Message::Test(name.to_string())),
        ))
        .push(row_action(
            cs.action_edit,
            button::secondary,
            Some(Message::EditRequest(name.to_string())),
        ))
        .push(row_action(
            cs.action_remove,
            button::danger,
            Some(Message::RemoveRequest(name.to_string())),
        ));

    let summary = text(saved.profile.summary())
        .size(theme::SIZE_CAPTION)
        .style(theme::dim_text);

    let mut col = column![top, summary].spacing(2);
    if testing {
        col = col.push(
            text(cs.testing_ellipsis)
                .size(theme::SIZE_CAPTION)
                .style(theme::dim_text),
        );
    } else if let Some(outcome) = c.list_test_result.get(name) {
        col = col.push(test_outcome_line(outcome, cs, theme::SIZE_CAPTION));
    }

    container(col)
        .padding([theme::SPACE_XS as u16, 0])
        .width(Length::Fill)
        .into()
}

fn row_action(
    label: &str,
    style: fn(&iced::Theme, button::Status) -> button::Style,
    on_press: Option<Message>,
) -> Element<'_, Message> {
    button(text(label).size(theme::SIZE_CAPTION))
        .style(style)
        .padding([2, 8])
        .on_press_maybe(on_press)
        .into()
}

/// A test outcome as an inline text line, at the given size.
fn test_outcome_line<'a>(
    outcome: &'a TestOutcome,
    cs: &'a ConnectionsStrings,
    size: f32,
) -> Element<'a, Message> {
    let (msg, style): (String, fn(&iced::Theme) -> iced::widget::text::Style) = match outcome {
        TestOutcome::Ok(None) => (cs.test_ok.to_string(), theme::success_text),
        TestOutcome::Ok(Some(w)) => ((cs.test_ok_with_warning)(w), theme::warning_text),
        TestOutcome::Err(e) => ((cs.test_failed)(e), theme::danger_text),
    };
    text(msg).size(size).style(style).into()
}

// ─── Add/Edit form ──────────────────────────────────────────────────────────

fn form_view<'a>(form: &'a ConnForm, s: &'a Strings) -> Element<'a, Message> {
    let cs = &s.connections;
    let title = if form.editing.is_some() {
        cs.form_title_edit
    } else {
        cs.form_title_add
    };

    let name_row = labeled_row(
        cs.label_name,
        text_input(cs.placeholder_name, &form.name)
            .size(theme::SIZE_BODY)
            .on_input(Message::FormNameChanged)
            .into(),
    );

    let kind_row = labeled_row(
        cs.label_backend,
        pick_list(
            BackendKind::all(),
            Some(form.kind),
            Message::FormKindChanged,
        )
        .text_size(theme::SIZE_BODY)
        .into(),
    );

    let mut fields = column![name_row, kind_row].spacing(theme::SPACE_SM);
    if form.unreadable {
        fields = fields.push(
            text(cs.password_unreadable)
                .size(theme::SIZE_BODY)
                .style(theme::warning_text),
        );
    }
    fields = fields.push(backend_fields(form, cs));
    fields = fields.push(labeled_row(
        cs.label_group,
        text_input(cs.placeholder_group_optional, &form.group)
            .size(theme::SIZE_BODY)
            .on_input(Message::FormGroupChanged)
            .into(),
    ));

    let mut body = column![fields].spacing(theme::VIEW_GAP);

    if form.kind.supports_ssh() {
        body = body.push(
            checkbox(form.ssh_enabled)
                .label(cs.toggle_ssh)
                .on_toggle(Message::FormSshToggled),
        );
        if form.ssh_enabled {
            body = body.push(hops_view(form, cs));
        }
    }

    if let Some(outcome) = &form.test_result {
        body = body.push(
            container(test_outcome_line(outcome, cs, theme::SIZE_BODY))
                .style(theme::panel)
                .padding(theme::SPACE_SM)
                .width(Length::Fill),
        );
    } else if form.testing {
        body = body.push(
            text(cs.testing_ellipsis)
                .size(theme::SIZE_BODY)
                .style(theme::dim_text),
        );
    }

    let actions = row![
        if form.testing {
            // An unreachable host behind a long TCP/SSH timeout must not pin
            // the form: while testing, the button cancels the test instead.
            button(text(cs.button_cancel_test).size(theme::SIZE_BODY))
                .style(button::danger)
                .on_press(Message::FormTestCancel)
        } else {
            button(text(cs.button_test_connection).size(theme::SIZE_BODY))
                .style(button::secondary)
                .on_press(Message::FormTest)
        },
        Space::new().width(Length::Fill),
        button(text(cs.button_cancel).size(theme::SIZE_BODY))
            .style(button::secondary)
            .on_press(Message::FormCancel),
        button(text(cs.button_save).size(theme::SIZE_BODY))
            .style(theme::primary_button)
            .on_press(Message::FormSave),
    ]
    .spacing(theme::SPACE_SM)
    .align_y(Alignment::Center);
    body = body.push(actions);

    let header = text(title).size(theme::SIZE_TITLE).font(theme::bold_font());

    scrollable(
        container(column![header, body].spacing(theme::VIEW_GAP))
            .style(theme::card)
            .padding(theme::SPACE_LG)
            .width(Length::Fill),
    )
    .height(Length::Fill)
    .into()
}

/// The backend-specific fields: discrete host/port/user/password/database
/// fields for PostgreSQL/MySQL, a raw ADO connection string for SQL Server
/// (its `key=value;...` shape doesn't decompose the same way), project_id +
/// location for BigQuery, project_id + instance + database for Spanner.
fn backend_fields<'a>(form: &'a ConnForm, cs: &'a ConnectionsStrings) -> Element<'a, Message> {
    match form.kind {
        BackendKind::Postgres | BackendKind::Mysql => {
            let default_port = match form.kind {
                BackendKind::Postgres => "5432",
                _ => "3306",
            };
            column![
                labeled_row(
                    cs.label_host,
                    text_input("", &form.host)
                        .size(theme::SIZE_BODY)
                        .on_input(Message::FormHostChanged)
                        .into(),
                ),
                labeled_row(
                    cs.label_port,
                    text_input(default_port, &form.port)
                        .size(theme::SIZE_BODY)
                        .on_input(Message::FormPortChanged)
                        .into(),
                ),
                labeled_row(
                    cs.label_user,
                    text_input(cs.placeholder_optional, &form.user)
                        .size(theme::SIZE_BODY)
                        .on_input(Message::FormUserChanged)
                        .into(),
                ),
                labeled_row(
                    cs.label_password,
                    text_input(cs.placeholder_optional, &form.password)
                        .secure(true)
                        .size(theme::SIZE_BODY)
                        .on_input(Message::FormPasswordChanged)
                        .into(),
                ),
                labeled_row(
                    cs.label_database,
                    text_input(cs.placeholder_optional, &form.database)
                        .size(theme::SIZE_BODY)
                        .on_input(Message::FormDatabaseChanged)
                        .into(),
                ),
            ]
            .spacing(theme::SPACE_SM)
            .into()
        }
        BackendKind::Sqlserver => labeled_row(
            cs.label_url,
            text_input(cs.placeholder_url, &form.url)
                .size(theme::SIZE_BODY)
                .on_input(Message::FormUrlChanged)
                .into(),
        ),
        // SQLite is a local file: one path, and none of the host/port/
        // credential fields the server backends need.
        BackendKind::Sqlite => labeled_row(
            cs.label_path,
            text_input(cs.placeholder_path, &form.path)
                .size(theme::SIZE_BODY)
                .on_input(Message::FormPathChanged)
                .into(),
        ),
        BackendKind::Bigquery => column![
            labeled_row(
                cs.label_project_id,
                text_input("", &form.project_id)
                    .size(theme::SIZE_BODY)
                    .on_input(Message::FormProjectIdChanged)
                    .into(),
            ),
            labeled_row(
                cs.label_location,
                text_input(cs.placeholder_location_optional, &form.location)
                    .size(theme::SIZE_BODY)
                    .on_input(Message::FormLocationChanged)
                    .into(),
            ),
        ]
        .spacing(theme::SPACE_SM)
        .into(),
        BackendKind::Spanner => column![
            labeled_row(
                cs.label_project_id,
                text_input("", &form.project_id)
                    .size(theme::SIZE_BODY)
                    .on_input(Message::FormProjectIdChanged)
                    .into(),
            ),
            labeled_row(
                cs.label_instance,
                text_input("", &form.instance)
                    .size(theme::SIZE_BODY)
                    .on_input(Message::FormInstanceChanged)
                    .into(),
            ),
            labeled_row(
                cs.label_database,
                text_input("", &form.database)
                    .size(theme::SIZE_BODY)
                    .on_input(Message::FormDatabaseChanged)
                    .into(),
            ),
        ]
        .spacing(theme::SPACE_SM)
        .into(),
        // Cloudflare D1: an HTTPS API addressed by account + database ID.
        // The token is optional — left empty, `$CLOUDFLARE_API_TOKEN` is read
        // at connect time and nothing secret is written to disk.
        BackendKind::D1 => column![
            labeled_row(
                cs.label_account_id,
                text_input("", &form.account_id)
                    .size(theme::SIZE_BODY)
                    .on_input(Message::FormAccountIdChanged)
                    .into(),
            ),
            labeled_row(
                cs.label_database_id,
                text_input(cs.placeholder_database_id, &form.database)
                    .size(theme::SIZE_BODY)
                    .on_input(Message::FormDatabaseChanged)
                    .into(),
            ),
            labeled_row(
                cs.label_api_token,
                text_input(cs.placeholder_api_token, &form.api_token)
                    .secure(true)
                    .size(theme::SIZE_BODY)
                    .on_input(Message::FormApiTokenChanged)
                    .into(),
            ),
        ]
        .spacing(theme::SPACE_SM)
        .into(),
    }
}

/// The SSH tunnel section: each hop as its own card (host/port/user, an
/// auth-method segmented toggle, and the fields for whichever method is
/// active), plus "+ Add hop" (hidden past 3, the protocol's cap).
fn hops_view<'a>(form: &'a ConnForm, cs: &'a ConnectionsStrings) -> Element<'a, Message> {
    let mut col = column![].spacing(theme::SPACE_MD);
    for (i, hop) in form.hops.iter().enumerate() {
        col = col.push(hop_card(i, hop, form.hops.len(), cs));
    }
    if form.hops.len() < 3 {
        col = col.push(
            button(text(cs.button_add_hop).size(theme::SIZE_BODY))
                .style(button::secondary)
                .on_press(Message::FormAddHop),
        );
    }
    col.into()
}

fn hop_card<'a>(
    i: usize,
    hop: &'a HopForm,
    hop_count: usize,
    cs: &'a ConnectionsStrings,
) -> Element<'a, Message> {
    let mut header = row![text((cs.hop_label)(i + 1))
        .size(theme::SIZE_BODY)
        .font(theme::bold_font())]
    .push(Space::new().width(Length::Fill))
    .align_y(Alignment::Center);
    if hop_count > 1 {
        header = header.push(
            button(text(cs.button_remove_hop).size(theme::SIZE_CAPTION))
                .style(button::danger)
                .padding([2, 8])
                .on_press(Message::FormRemoveHop(i)),
        );
    }

    let fields_row = row![
        text(cs.label_host).size(theme::SIZE_CAPTION),
        text_input("", &hop.host)
            .size(theme::SIZE_BODY)
            .width(Length::FillPortion(3))
            .on_input(move |v| Message::FormHopHostChanged(i, v)),
        text(cs.label_port).size(theme::SIZE_CAPTION),
        text_input("22", &hop.port)
            .size(theme::SIZE_BODY)
            .width(Length::FillPortion(1))
            .on_input(move |v| Message::FormHopPortChanged(i, v)),
        text(cs.label_user).size(theme::SIZE_CAPTION),
        text_input("", &hop.user)
            .size(theme::SIZE_BODY)
            .width(Length::FillPortion(2))
            .on_input(move |v| Message::FormHopUserChanged(i, v)),
    ]
    .spacing(theme::SPACE_SM)
    .align_y(Alignment::Center);

    let auth_toggle = container(
        row![
            button(text(cs.auth_keyfile).size(theme::SIZE_BODY))
                .style(theme::segment(hop.auth_kind == AuthKind::KeyFile, false))
                .on_press(Message::FormHopAuthKindChanged(i, AuthKind::KeyFile)),
            button(text(cs.auth_password).size(theme::SIZE_BODY))
                .style(theme::segment(hop.auth_kind == AuthKind::Password, false))
                .on_press(Message::FormHopAuthKindChanged(i, AuthKind::Password)),
        ]
        .spacing(2),
    )
    .style(theme::segment_group)
    .padding(2);

    let auth_fields: Element<'_, Message> = match hop.auth_kind {
        AuthKind::KeyFile => row![
            text(cs.label_key_path).size(theme::SIZE_CAPTION),
            text_input(cs.placeholder_key_path, &hop.key_path)
                .size(theme::SIZE_BODY)
                .on_input(move |v| Message::FormHopKeyPathChanged(i, v)),
            text(cs.label_passphrase_optional).size(theme::SIZE_CAPTION),
            text_input("", &hop.passphrase)
                .secure(true)
                .size(theme::SIZE_BODY)
                .on_input(move |v| Message::FormHopPassphraseChanged(i, v)),
        ]
        .spacing(theme::SPACE_SM)
        .align_y(Alignment::Center)
        .into(),
        AuthKind::Password => row![
            text(cs.label_password).size(theme::SIZE_CAPTION),
            text_input("", &hop.password)
                .secure(true)
                .size(theme::SIZE_BODY)
                .on_input(move |v| Message::FormHopPasswordChanged(i, v)),
        ]
        .spacing(theme::SPACE_SM)
        .align_y(Alignment::Center)
        .into(),
    };

    container(column![header, fields_row, auth_toggle, auth_fields].spacing(theme::SPACE_SM))
        .style(theme::panel)
        .padding(theme::SPACE_SM)
        .width(Length::Fill)
        .into()
}

/// A `label: field` row, the form's standard field layout.
fn labeled_row<'a>(label: &'a str, field: Element<'a, Message>) -> Element<'a, Message> {
    row![
        text(label)
            .size(theme::SIZE_BODY)
            .width(Length::Fixed(90.0)),
        field
    ]
    .spacing(theme::SPACE_SM)
    .align_y(Alignment::Center)
    .into()
}
