//! The Settings view: the app's preferences in one place — interface
//! language, appearance (dark/light), and an About card carrying the version
//! and engine line.
//!
//! Every option is a segmented pill (the same `theme::segment`/
//! `segment_group` used for Studio's Tables/Diagram/Output/Warnings tabs and
//! the Database toolbar's Explorer/History toggle), so each choice reads as a
//! labelled button with the active one filled in. Appearance previously lived
//! in the sidebar as a single button whose label was the *current* mode and
//! whose effect was to switch to the other — the reader had to know which of
//! those two things the label meant. A segmented pair states both options and
//! marks the active one, so there is nothing to infer.
//!
//! This view has no local state of its own (the active language and mode live
//! on `App`, threaded in as arguments); clicking an inactive option emits the
//! [`Message`] that `main.rs` applies.

use iced::widget::{button, column, container, row, text};
use iced::{Element, Length};

use crate::channel::Channel;
use crate::i18n::{Lang, Strings};
use crate::theme::{self, Mode};
use crate::update;

/// What the Settings view emits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Message {
    /// The interface language changed.
    SetLang(Lang),
    /// The color mode changed. Carries the target mode rather than a toggle:
    /// the segmented control names an absolute choice, so re-selecting the
    /// active option is a no-op instead of flipping to the other one.
    SetMode(Mode),
    /// "Check now" — run an update check immediately.
    CheckUpdates,
    /// The automatic-check preference changed.
    SetAutoUpdate(bool),
    /// Open the release page for the version that was found.
    OpenRelease(String),
}

/// Everything the Updates card renders, gathered by the caller so this view
/// stays stateless.
pub struct Updates<'a> {
    /// How this build was distributed — decides whether the card offers
    /// controls at all.
    pub channel: Channel,
    /// Where the current check is in its lifecycle.
    pub status: &'a update::Status,
    /// The persisted automatic-check preference.
    pub auto: bool,
    /// When the last check ran, as a Unix epoch second.
    pub last_checked: Option<u64>,
}

/// The Settings view body: Language, Appearance, Updates, and About cards.
/// `lang`/`mode` are the active selections (highlighted); `s` is already
/// resolved from `lang` by the caller.
pub fn view<'a>(
    lang: Lang,
    mode: Mode,
    updates: Updates<'a>,
    s: &'a Strings,
) -> Element<'a, Message> {
    let languages = Lang::all()
        .into_iter()
        .fold(row![].spacing(theme::SPACE_XS), |row, option| {
            row.push(segment(
                option.to_string(),
                option == lang,
                Message::SetLang(option),
            ))
        });

    // Dark first, matching the app's default and the order the labels read in
    // both languages.
    let modes = [
        (Mode::Dark, s.shell.theme_dark),
        (Mode::Light, s.shell.theme_light),
    ]
    .into_iter()
    .fold(row![].spacing(theme::SPACE_XS), |row, (option, label)| {
        row.push(segment(
            label.to_string(),
            option == mode,
            Message::SetMode(option),
        ))
    });

    let channel = updates.channel;
    column![
        card(s.settings.section_language, grouped(languages.into())),
        card(s.settings.section_theme, grouped(modes.into())),
        card(s.settings.section_updates, updates_body(updates, s)),
        card(
            s.settings.section_about,
            column![
                // The channel rides along with the version because together
                // they identify the artifact: "0.1.0" alone does not say
                // whether a bug report is about the Store build or a
                // downloaded one, and the two are packaged differently.
                text(about_line(channel, s)).size(theme::SIZE_BODY),
                text((s.shell.footer_dialects)(7))
                    .size(theme::SIZE_CAPTION)
                    .style(theme::faint_text),
            ]
            .spacing(2)
            .into(),
        ),
    ]
    .spacing(theme::VIEW_GAP)
    .into()
}

/// The About card's version line, e.g. `db-tabula 0.1.0 (msstore)`.
///
/// The channel is the untranslated identifier rather than the localized
/// label: this line is what someone pastes into a bug report, and
/// `msstore` means the same thing in every locale.
fn about_line(channel: Channel, s: &Strings) -> String {
    let version = (s.settings.about_version)(env!("CARGO_PKG_VERSION"));
    match channel {
        // A plain `cargo build` has no distribution to name.
        Channel::Source => version,
        other => format!("{version} ({})", other.as_str()),
    }
}

/// The Updates card's body.
///
/// The card has two shapes, and which one you get is not a preference. On a
/// store build it is *informational only* — no check button, no toggle —
/// because both stores forbid an app from updating itself, so offering the
/// control would be offering something the app must not do. Everywhere else
/// it is a manual check plus an automatic-check switch.
fn updates_body<'a>(updates: Updates<'a>, s: &'a Strings) -> Element<'a, Message> {
    let channel_label = match updates.channel {
        Channel::Source => s.settings.channel_source,
        Channel::Direct => s.settings.channel_direct,
        Channel::MicrosoftStore => s.settings.channel_msstore,
        Channel::MacAppStore => s.settings.channel_appstore,
    };
    let mut body = column![text(channel_label).size(theme::SIZE_BODY)].spacing(theme::SPACE_SM);

    if updates.channel.store_managed() {
        return body
            .push(
                text(s.settings.updates_store_managed)
                    .size(theme::SIZE_CAPTION)
                    .style(theme::faint_text),
            )
            .into();
    }

    // The check button, disabled while a check is in flight so repeated
    // presses cannot stack requests.
    let checking = matches!(updates.status, update::Status::Checking);
    let check = {
        let btn = button(text(s.settings.updates_check_now).size(theme::SIZE_BODY))
            .style(iced::widget::button::secondary);
        if checking {
            btn
        } else {
            btn.on_press(Message::CheckUpdates)
        }
    };

    // The automatic-check switch is only offered where an automatic check is
    // meaningful. A source build can still check on demand — it just is not
    // told it is "behind" a release it is probably ahead of.
    let mut controls = row![check].spacing(theme::SPACE_SM);
    if updates.channel.auto_check_available() {
        let options = [
            (true, s.settings.updates_auto_on),
            (false, s.settings.updates_auto_off),
        ]
        .into_iter()
        .fold(row![].spacing(theme::SPACE_XS), |row, (on, label)| {
            row.push(segment(
                label.to_string(),
                on == updates.auto,
                Message::SetAutoUpdate(on),
            ))
        });
        controls = controls.push(
            row![
                text(s.settings.updates_auto).size(theme::SIZE_BODY),
                grouped(options.into()),
            ]
            .spacing(theme::SPACE_SM)
            .align_y(iced::Alignment::Center),
        );
    }
    body = body.push(controls.align_y(iced::Alignment::Center));

    // The outcome line, plus the one action an outcome can carry.
    match updates.status {
        update::Status::Idle => {}
        update::Status::Checking => {
            body = body.push(text(s.settings.updates_checking).size(theme::SIZE_CAPTION));
        }
        update::Status::Done(update::Outcome::UpToDate) => {
            body = body.push(text(s.settings.updates_up_to_date).size(theme::SIZE_CAPTION));
        }
        update::Status::Done(update::Outcome::Failed(message)) => {
            body = body.push(
                text(message.clone())
                    .size(theme::SIZE_CAPTION)
                    .style(theme::warning_text),
            );
        }
        update::Status::Done(update::Outcome::Available(release)) => {
            body = body.push(
                row![
                    text((s.settings.updates_available)(&release.version)).size(theme::SIZE_BODY),
                    button(text(s.settings.updates_open_release).size(theme::SIZE_BODY))
                        .style(theme::primary_button)
                        .on_press(Message::OpenRelease(release.url.clone())),
                ]
                .spacing(theme::SPACE_SM)
                .align_y(iced::Alignment::Center),
            );
        }
    }

    if let Some(at) = updates.last_checked {
        let stamp = update::format_checked_at(at);
        if !stamp.is_empty() {
            body = body.push(
                text((s.settings.updates_last_checked)(&stamp))
                    .size(theme::SIZE_CAPTION)
                    .style(theme::faint_text),
            );
        }
    }

    body.push(
        text(s.settings.updates_privacy)
            .size(theme::SIZE_CAPTION)
            .style(theme::faint_text),
    )
    .into()
}

/// One titled settings card wrapping `body`.
fn card<'a>(title: &'a str, body: Element<'a, Message>) -> Element<'a, Message> {
    container(
        column![
            text(title).size(theme::SIZE_BODY).font(theme::bold_font()),
            body,
        ]
        .spacing(theme::SPACE_SM),
    )
    .style(theme::card)
    .padding(theme::SPACE_MD)
    .width(Length::Fill)
    .into()
}

/// One segmented option. The active one is filled and inert — pressing it
/// would emit the state it is already in.
fn segment<'a>(label: String, active: bool, on_press: Message) -> Element<'a, Message> {
    let btn = button(text(label).size(theme::SIZE_BODY)).style(theme::segment(active, false));
    if active { btn } else { btn.on_press(on_press) }.into()
}

/// Wrap a row of segments in the group pill that frames them.
fn grouped<'a>(options: Element<'a, Message>) -> Element<'a, Message> {
    container(options)
        .style(theme::segment_group)
        .padding(2)
        .into()
}
