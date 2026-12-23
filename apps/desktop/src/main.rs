//! db-tabula desktop GUI (iced) — a unified, pure-Rust app that combines:
//!
//! - **Studio**: parse SQL/DBML/Tabula DSL and convert losslessly between
//!   dialects, calling the same Rust schema engine the web app uses through
//!   WASM (here used directly, via `core_wasm`'s internal modules). Browse
//!   the parsed tables, review conversion warnings, and open/save files.
//! - **Database**: point at a `db-tabula.toml` and run the same config-driven
//!   operations the CLI offers — query (source/sink), schema introspect,
//!   check, diff, migrate, and sync — reusing the `db_tabula` toolkit.
//!   Destructive runs (migrate apply, sync write) are gated behind an
//!   explicit modal confirmation.
//!
//! The Studio side is synchronous; the Database side runs on Tokio via
//! `Task::perform` (iced's `tokio` feature wires its executor to Tokio).
//!
//! The window is a left sidebar (navigation + brand) beside a content area
//! (per-view header + body) over a bottom status bar. See `theme.rs` for the
//! shared color tokens and style functions, `studio.rs`/`database.rs` for the
//! two views' state (their widget helpers live in `studio_cards.rs`,
//! `studio_files.rs`, and `database_view.rs`), and `diagram.rs`/
//! `diagram_canvas.rs` for the Studio's ER diagram model and canvas.

#![windows_subsystem = "windows"]

mod analyze;
mod channel;
mod chrome;
mod connections;
mod connections_view;
mod database;
mod database_results;
mod database_view;
mod db_ops;
mod diagram;
mod diagram_canvas;
mod dialect;
mod explorer;
mod grid;
mod grid_edit;
mod grid_model;
mod history_view;
mod i18n;
mod prefs;
mod query_tabs;
mod redact;
mod settings;
mod sql_highlight;
mod studio;
mod studio_cards;
mod studio_files;
mod textwidth;
mod theme;
mod update;

use iced::widget::{button, column, container, row, rule, text, Space};
use iced::{window, Alignment, Element, Length, Subscription, Task};

/// Height of the bottom status bar. The sidebar pads its footer by this much
/// so the version captions clear the bar's band (the bar itself only spans
/// the content column, not the sidebar).
const STATUS_BAR_HEIGHT: f32 = 28.0;

/// Which top-level view is showing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum View {
    Studio,
    Database,
    Analyze,
    Connections,
    Settings,
}

/// A global keyboard shortcut.
#[derive(Debug, Clone, Copy)]
enum Shortcut {
    /// Ctrl/Cmd+Enter — Parse (Studio) or Run (Database).
    Primary,
    /// Escape — close a pending confirmation modal.
    Escape,
    /// Ctrl/Cmd+T — open a new query tab (Database view, Query op only).
    NewTab,
    /// Ctrl/Cmd+W — close the active query tab (Database view, Query op
    /// only).
    CloseTab,
}

/// Top-level application message.
#[derive(Debug, Clone)]
enum Message {
    NavTo(View),
    /// Appearance changed from Settings. Absolute, not a toggle — see
    /// `settings::Message::SetMode`.
    SetMode(theme::Mode),
    /// The Settings screen's language switch.
    SetLang(i18n::Lang),
    Studio(studio::Message),
    /// A file was dragged onto the window.
    FileDropped(std::path::PathBuf),
    Database(database::Message),
    Analyze(analyze::Message),
    Connections(connections::Message),
    Shortcut(Shortcut),
    /// Start an update check (the Settings button, or the once-a-day
    /// automatic one at startup).
    CheckUpdates,
    /// An update check finished.
    UpdateChecked(update::Outcome),
    /// The automatic-check preference changed.
    SetAutoUpdate(bool),
    /// Open a release page in the browser.
    OpenRelease(String),
    /// Custom window chrome: drag, maximize, minimize, close, resize.
    Chrome(chrome::Message),
    /// The OS reported a resize; tracked so the title bar can swap the
    /// maximize/restore glyph and drop its resize grips while maximized.
    WindowResized,
    /// Answer to the maximized query issued after a resize event.
    Maximized(bool),
}

/// The application's root state: the active view, the color mode, the UI
/// language, and each view's own state.
struct App {
    view: View,
    mode: theme::Mode,
    lang: i18n::Lang,
    studio: studio::Studio,
    database: database::Database,
    analyze: analyze::Analyze,
    connections: connections::Connections,
    /// Where the update check is in its lifecycle this session.
    update_status: update::Status,
    /// The persisted "check automatically" preference. Held here rather than
    /// re-read per frame, since `view` runs on every redraw.
    update_auto: bool,
    /// When the last check ran (Unix epoch second), for the once-a-day gate
    /// and the "Last checked" line.
    update_last_checked: Option<u64>,
    /// Whether the window is currently maximized — drives the
    /// maximize/restore glyph and disables the resize grips. Updated by
    /// asking the window after every resize event, not by inference.
    maximized: bool,
}

impl Default for App {
    fn default() -> Self {
        // One read of the whole preferences file, rather than one per key:
        // `load_lang()`/`load_mode()` each re-parse it, and the update fields
        // would have added two more passes over the same file at startup.
        let stored = prefs::load();
        let lang = stored.lang;
        let mut studio = studio::Studio::default();
        let mut database = database::Database::default();
        let mut analyze = analyze::Analyze::default();
        // Each view's `Default` seeds its idle status text in English (it
        // can't know the persisted language); re-resolve it once here so a
        // non-English startup doesn't briefly show an English default.
        let s = i18n::strings(lang);
        studio.retranslate_default_status(s);
        database.retranslate_default_status(s);
        analyze.retranslate_default_status(s);
        Self {
            view: View::Studio,
            mode: stored.mode,
            lang,
            studio,
            database,
            analyze,
            connections: connections::Connections::default(),
            update_status: update::Status::default(),
            update_auto: stored.update_check,
            update_last_checked: stored.last_update_check,
            maximized: false,
        }
    }
}

fn main() -> iced::Result {
    iced::application(boot, App::update, App::view)
        .title(App::title)
        .theme(|state: &App| theme::app_theme(state.mode))
        .subscription(App::subscription)
        .window(chrome::window_settings(app_icon()))
        // Noto Sans JP is the *default* family, not a fallback: it covers
        // Latin as fully as Noto Sans does AND carries the CJK glyphs, so
        // Japanese renders identically whether it comes from `i18n/ja.rs`'s
        // UI strings or from row data in an English UI. Relying on
        // cosmic-text's per-glyph fallback instead (the previous approach —
        // register JP first, default to the Latin-only "Noto Sans") did not
        // hold: fallback resolution depends on the host's font database, so
        // Japanese rendered as tofu on machines where the search came up
        // empty. Defaulting to a family that already has the glyphs removes
        // that dependency entirely. Noto Sans stays registered so anything
        // asking for it by name still resolves.
        .font(include_bytes!("../assets/fonts/NotoSansJP-Regular.ttf").as_slice())
        .font(include_bytes!("../assets/fonts/NotoSansJP-Bold.ttf").as_slice())
        .font(include_bytes!("../assets/fonts/NotoSans-Regular.ttf").as_slice())
        .font(include_bytes!("../assets/fonts/NotoSans-Bold.ttf").as_slice())
        .font(include_bytes!("../assets/fonts/MaterialIcons-Regular.ttf").as_slice())
        // The fixed-width family behind `theme::mono_font`, for the same
        // reason: the generic `Family::Monospace` resolves against the host's
        // fonts, so SQL rendered differently per machine — including one where
        // the `--` opening a comment had no glyph and disappeared.
        .font(include_bytes!("../assets/fonts/NotoSansMono-Regular.ttf").as_slice())
        .default_font(iced::Font::with_name("Noto Sans JP"))
        .run()
}

/// Build the initial state and startup task.
///
/// In debug builds with `DB_TABULA_GUI_DEMO_LOG=1` the app opens straight on
/// the Analyze view (which seeds its fabricated demo log), so the analysis
/// flow is reachable headlessly for screenshots — and skips the update check,
/// so a screenshot run never touches the network.
///
/// Otherwise the only startup work is the once-a-day update check, and only
/// when every one of these holds: the channel allows checking at all (never a
/// store build), the user has not switched it off, and a check is actually
/// due. Nothing is awaited — the window is already up while the request runs.
///
/// The saved connections are read at once, which also encrypts the passwords
/// of a file from an earlier version.
fn boot() -> (App, Task<Message>) {
    let mut app = App::default();
    let load = app.connections.refresh().map(Message::Connections);
    #[cfg(debug_assertions)]
    if std::env::var("DB_TABULA_GUI_DEMO_LOG").is_ok_and(|v| v == "1") {
        let analyze = Task::done(Message::NavTo(View::Analyze));
        return (app, Task::batch([load, analyze]));
    }
    let due = channel::Channel::current().auto_check_available()
        && app.update_auto
        && update::is_due(app.update_last_checked, update::now_epoch());
    let task = if due {
        Task::done(Message::CheckUpdates)
    } else {
        Task::none()
    };
    (app, Task::batch([load, task]))
}

/// Side length of the embedded window icon, in pixels. 64 covers HiDPI title
/// bars and Linux docks, which ask for more than the 32px a 1× title bar uses.
const ICON_SIZE: u32 = 64;

/// The window icon, as straight RGBA — the exact layout
/// `window::icon::from_rgba` wants, so the GUI needs no image-decoding
/// dependency to show one 64px asset.
///
/// Generated from the brand master by `scripts/gen-icons.py`; see
/// `apps/desktop/assets/README.md`.
const ICON_RGBA: &[u8] = include_bytes!("../assets/icon-64.rgba");

/// The application icon shown in the title bar, dock, and task switcher.
fn app_icon() -> Option<window::Icon> {
    debug_assert_eq!(
        ICON_RGBA.len(),
        (ICON_SIZE * ICON_SIZE * 4) as usize,
        "icon-64.rgba is not {ICON_SIZE}x{ICON_SIZE} RGBA — re-run scripts/gen-icons.py"
    );
    window::icon::from_rgba(ICON_RGBA.to_vec(), ICON_SIZE, ICON_SIZE).ok()
}

impl App {
    /// The dynamic window title: "db-tabula — <active view>".
    fn title(state: &App) -> String {
        let s = i18n::strings(state.lang);
        let view = match state.view {
            View::Studio => s.shell.nav_studio,
            View::Database => s.shell.nav_database,
            View::Analyze => s.shell.nav_analyze,
            View::Connections => s.shell.nav_connections,
            View::Settings => s.shell.nav_settings,
        };
        (s.shell.window_title)(view)
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::NavTo(view) => {
                self.view = view;
                // Entering Analyze may seed demo content (debug builds only).
                if view == View::Analyze {
                    let s = i18n::strings(self.lang);
                    let schema = self.studio.schema();
                    return self.analyze.activate(schema, s).map(Message::Analyze);
                }
                // Entering Connections reloads the store from disk (e.g. a
                // change made via the CLI in the meantime) — a no-op while
                // the form is open, so an in-progress edit is never clobbered.
                if view == View::Connections {
                    return self.connections.refresh().map(Message::Connections);
                }
                Task::none()
            }
            Message::SetMode(mode) => {
                if self.mode == mode {
                    return Task::none();
                }
                self.mode = mode;
                prefs::save_mode(self.mode);
                // Canvas geometry is cached; repaint it with the new tokens.
                self.studio.theme_changed();
                Task::none()
            }
            // A store build must never reach the network for this, so the
            // guard is here — at the one place a check can start — rather
            // than only in the view that hides the button. A message can also
            // arrive from `boot`, and a UI-only guard would be one refactor
            // away from being bypassed.
            Message::CheckUpdates if channel::Channel::current().store_managed() => Task::none(),
            Message::CheckUpdates => {
                if self.update_status == update::Status::Checking {
                    return Task::none();
                }
                self.update_status = update::Status::Checking;
                Task::perform(update::check(), Message::UpdateChecked)
            }
            Message::UpdateChecked(outcome) => {
                self.update_status = update::Status::Done(outcome);
                // Stamp the time whatever the outcome: a failed check that
                // did not count would retry on every launch of an offline
                // machine, which is the case that most needs the gate.
                let now = update::now_epoch();
                self.update_last_checked = Some(now);
                prefs::save_last_update_check(now);
                Task::none()
            }
            Message::SetAutoUpdate(on) => {
                self.update_auto = on;
                prefs::save_update_check(on);
                Task::none()
            }
            Message::OpenRelease(url) => {
                // A refusal here means the URL failed `update`'s allow-list,
                // which is a bug rather than a user error — surface it in the
                // card instead of failing silently.
                if let Err(message) = update::open_release_page(&url) {
                    self.update_status = update::Status::Done(update::Outcome::Failed(message));
                }
                Task::none()
            }
            Message::Chrome(chrome) => chrome::update(chrome).map(Message::Chrome),
            Message::WindowResized => {
                // Ask rather than infer: a resize can be a maximize, a
                // restore, or neither, and `toggle_maximize` can also be
                // triggered externally (taskbar, Win+Up, title-bar
                // double-click), so local state alone would drift.
                window::latest()
                    .and_then(window::is_maximized)
                    .map(Message::Maximized)
            }
            Message::Maximized(maximized) => {
                self.maximized = maximized;
                Task::none()
            }
            Message::SetLang(lang) => {
                self.lang = lang;
                prefs::save_lang(lang);
                // Every view resolves its strings from `self.lang` at render
                // time (via `i18n::strings`, passed down from `App::view()`),
                // so no per-view cache invalidation is needed for chrome —
                // the very next frame renders in the new language. The one
                // exception is the idle status line, which is plain `String`
                // state set at update-time rather than computed at view-time;
                // retranslate it here too so a fresh view looks right
                // immediately (see `retranslate_default_status`).
                let s = i18n::strings(lang);
                self.studio.retranslate_default_status(s);
                self.database.retranslate_default_status(s);
                self.analyze.retranslate_default_status(s);
                Task::none()
            }
            // Only the studio reads a dropped file, and only while it is the
            // view on screen: dropping a schema onto the connections list and
            // having the editor silently swallow it behind another tab would
            // be worse than ignoring it.
            Message::FileDropped(path) => {
                if self.view == View::Studio {
                    let s = i18n::strings(self.lang);
                    self.studio
                        .update(studio::Message::FileDropped(path), s)
                        .map(Message::Studio)
                } else {
                    Task::none()
                }
            }
            Message::Studio(m) => {
                let s = i18n::strings(self.lang);
                self.studio.update(m, s).map(Message::Studio)
            }
            Message::Database(m) => {
                let s = i18n::strings(self.lang);
                self.database.update(m, s).map(Message::Database)
            }
            Message::Analyze(m) => {
                let s = i18n::strings(self.lang);
                let schema = self.studio.schema();
                self.analyze.update(m, schema, s).map(Message::Analyze)
            }
            Message::Connections(m) => {
                let s = i18n::strings(self.lang);
                let (task, effect) = self.connections.update(m, s);
                // The store changed (add/edit/remove) — reload the Database
                // view's connection-picker cache so it doesn't go stale.
                if effect == connections::Effect::StoreChanged {
                    self.database.saved_conns = self.connections.store.keys().cloned().collect();
                    // Connections are cached and reused across operations, so
                    // an edited or deleted profile must not keep being served
                    // from the credentials, host or tunnel it had before.
                    return Task::batch([
                        Task::future(db_ops::reset_connections()).discard(),
                        task.map(Message::Connections),
                    ]);
                }
                task.map(Message::Connections)
            }
            Message::Shortcut(Shortcut::Primary) => {
                let s = i18n::strings(self.lang);
                match self.view {
                    View::Studio => self.studio.run_shortcut(s).map(Message::Studio),
                    View::Database => self.database.run_shortcut(s).map(Message::Database),
                    View::Analyze => {
                        let schema = self.studio.schema();
                        self.analyze.run_shortcut(schema, s).map(Message::Analyze)
                    }
                    View::Connections | View::Settings => Task::none(),
                }
            }
            Message::Shortcut(Shortcut::Escape) => {
                let s = i18n::strings(self.lang);
                // The Connections view's remove-confirmation modal takes
                // precedence over the Database view's own modals — the same
                // "whichever is open, cancel that one" precedence used
                // elsewhere (see `Database::escape`'s doc).
                if self.connections.remove_pending() {
                    let (task, _effect) = self
                        .connections
                        .update(connections::Message::RemoveCancel, s);
                    return task.map(Message::Connections);
                }
                self.database.escape(s).map(Message::Database)
            }
            Message::Shortcut(Shortcut::NewTab) => {
                // Only in the Database view's Query op — elsewhere there is
                // no tab bar to act on.
                if self.view != View::Database || self.database.op != db_ops::Op::Query {
                    return Task::none();
                }
                let s = i18n::strings(self.lang);
                self.database.new_tab_shortcut(s).map(Message::Database)
            }
            Message::Shortcut(Shortcut::CloseTab) => {
                if self.view != View::Database || self.database.op != db_ops::Op::Query {
                    return Task::none();
                }
                let s = i18n::strings(self.lang);
                self.database.close_tab_shortcut(s).map(Message::Database)
            }
        }
    }

    /// Ctrl/Cmd+Enter runs the current view's primary action; Escape closes a
    /// pending destructive-run confirmation; Ctrl/Cmd+T/W open/close a query
    /// tab (their view/op gating happens in `update`, not here — the raw
    /// event listener has no access to app state).
    fn subscription(_state: &App) -> Subscription<Message> {
        let keyboard = iced::event::listen_with(|event, _status, _window| {
            let iced::Event::Keyboard(iced::keyboard::Event::KeyPressed { key, modifiers, .. }) =
                event
            else {
                return None;
            };
            use iced::keyboard::key::Named;
            match key {
                iced::keyboard::Key::Named(Named::Enter) if modifiers.command() => {
                    Some(Message::Shortcut(Shortcut::Primary))
                }
                iced::keyboard::Key::Named(Named::Escape) => {
                    Some(Message::Shortcut(Shortcut::Escape))
                }
                iced::keyboard::Key::Character(ref c)
                    if modifiers.command() && c.eq_ignore_ascii_case("t") =>
                {
                    Some(Message::Shortcut(Shortcut::NewTab))
                }
                iced::keyboard::Key::Character(ref c)
                    if modifiers.command() && c.eq_ignore_ascii_case("w") =>
                {
                    Some(Message::Shortcut(Shortcut::CloseTab))
                }
                _ => None,
            }
        });
        // Resize events feed the maximized flag (glyph swap + grip removal).
        let resizes = window::resize_events().map(|_| Message::WindowResized);
        // Files dragged onto the window. Which view should take one is decided
        // in `update`, which can see the active view; this listener cannot.
        let files = iced::event::listen_with(|event, _status, _window| match event {
            iced::Event::Window(window::Event::FileDropped(path)) => {
                Some(Message::FileDropped(path))
            }
            _ => None,
        });
        Subscription::batch([keyboard, resizes, files])
    }

    fn view(&self) -> Element<'_, Message> {
        let s = i18n::strings(self.lang);
        // The nav bar IS the window title bar: chrome wraps it in a drag
        // surface and (on Windows/Linux) appends minimize/maximize/close.
        let title_bar = chrome::title_bar(self.nav_bar(s), self.maximized, Message::Chrome);
        let shell: Element<'_, Message> = column![
            title_bar,
            rule::horizontal(1).style(theme::hairline),
            self.content(s),
            rule::horizontal(1).style(theme::hairline),
            self.status_bar(s),
        ]
        .width(Length::Fill)
        .height(Length::Fill)
        .into();
        // Grips wrap the *whole* window content, not just the bar — every
        // edge of a frameless window needs one.
        let shell = chrome::with_resize_grips(shell, self.maximized, Message::Chrome);

        if self.database.confirm_pending() {
            theme::confirm_modal(
                shell,
                self.database.confirm_title(s).to_string(),
                self.database.confirm_body(s),
                s.common.cancel.to_string(),
                s.common.confirm.to_string(),
                Message::Database(database::Message::CancelRun),
                Message::Database(database::Message::ConfirmRun),
            )
        } else if self.database.history_clear_pending() {
            theme::confirm_modal(
                shell,
                s.history.clear_confirm_title.to_string(),
                s.history.clear_confirm_body.to_string(),
                s.common.cancel.to_string(),
                s.common.confirm.to_string(),
                Message::Database(database::Message::History(
                    history_view::Message::ClearCancel,
                )),
                Message::Database(database::Message::History(
                    history_view::Message::ClearConfirm,
                )),
            )
        } else if self.connections.remove_pending() {
            theme::confirm_modal(
                shell,
                self.connections.remove_confirm_title(s).to_string(),
                self.connections.remove_confirm_body(s),
                s.common.cancel.to_string(),
                s.common.confirm.to_string(),
                Message::Connections(connections::Message::RemoveCancel),
                Message::Connections(connections::Message::RemoveConfirm),
            )
        } else {
            shell
        }
    }

    /// The top navigation bar: the four workspaces on the left, Settings
    /// pushed to the right.
    ///
    /// Horizontal rather than a left sidebar because every view here is a
    /// two-pane workspace (editor + results, explorer + grid), and those
    /// panes want width far more than the nav does — a fixed 190px column
    /// charged that width to every screen to show five labels. Settings sits
    /// apart at the trailing edge for the same reason it was separated in the
    /// sidebar: it configures the app rather than being one of the places you
    /// work in.
    ///
    /// This returns the bar's *content* only; `chrome::title_bar` wraps it
    /// into the window's title bar. The four workspaces are in workflow
    /// order: design (Studio) → connect (Connections) → operate (Database)
    /// → analyze (Analyze).
    fn nav_bar<'a>(&'a self, s: &'a i18n::Strings) -> Element<'a, Message> {
        let bar = row![
            nav_item(
                theme::icon::STUDIO,
                s.shell.nav_studio,
                View::Studio,
                self.view
            ),
            nav_item(
                theme::icon::CONNECTIONS,
                s.shell.nav_connections,
                View::Connections,
                self.view
            ),
            nav_item(
                theme::icon::DATABASE,
                s.shell.nav_database,
                View::Database,
                self.view
            ),
            nav_item(
                theme::icon::ANALYZE,
                s.shell.nav_analyze,
                View::Analyze,
                self.view
            ),
            Space::new().width(Length::Fill),
            nav_item(
                theme::icon::SETTINGS,
                s.shell.nav_settings,
                View::Settings,
                self.view
            ),
        ]
        .spacing(theme::SPACE_XS)
        .align_y(Alignment::Center);

        // Horizontal padding only — chrome::title_bar owns the bar's height
        // and vertical centering, and appends the window-control cluster
        // (which must reach the bar's very edge, hence no right padding when
        // custom controls are drawn).
        let padding = if chrome::custom_controls() {
            iced::Padding::ZERO.left(theme::SPACE_MD)
        } else {
            iced::Padding::ZERO
                .left(theme::SPACE_MD)
                .right(theme::SPACE_MD)
        };
        container(bar).padding(padding).width(Length::Fill).into()
    }

    /// The per-view header (title + subtitle) and body, padded 16px.
    fn content<'a>(&'a self, s: &'a i18n::Strings) -> Element<'a, Message> {
        let (title, subtitle) = match self.view {
            View::Studio => (s.shell.studio_title, s.shell.studio_subtitle),
            View::Database => (s.shell.database_title, s.shell.database_subtitle),
            View::Analyze => (s.shell.analyze_title, s.shell.analyze_subtitle),
            View::Connections => (s.connections.title, s.connections.subtitle),
            View::Settings => (s.settings.title, s.settings.subtitle),
        };

        let header = column![
            text(title).size(theme::SIZE_TITLE).font(theme::bold_font()),
            text(subtitle)
                .size(theme::SIZE_CAPTION)
                .style(theme::dim_text),
        ]
        .spacing(2);

        let body: Element<'_, Message> = match self.view {
            View::Studio => self.studio.view(s).map(Message::Studio),
            View::Database => self.database.view(s).map(Message::Database),
            View::Analyze => self
                .analyze
                .view(self.studio.schema(), s)
                .map(Message::Analyze),
            View::Connections => self.connections.view(s).map(Message::Connections),
            View::Settings => settings::view(
                self.lang,
                self.mode,
                settings::Updates {
                    channel: channel::Channel::current(),
                    status: &self.update_status,
                    auto: self.update_auto,
                    last_checked: self.update_last_checked,
                },
                s,
            )
            .map(|m| match m {
                settings::Message::SetLang(lang) => Message::SetLang(lang),
                settings::Message::SetMode(mode) => Message::SetMode(mode),
                settings::Message::CheckUpdates => Message::CheckUpdates,
                settings::Message::SetAutoUpdate(on) => Message::SetAutoUpdate(on),
                settings::Message::OpenRelease(url) => Message::OpenRelease(url),
            }),
        };

        container(
            column![header, body]
                .spacing(theme::SPACE_MD)
                .height(Length::Fill),
        )
        .padding(theme::SPACE_LG)
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
    }

    /// The bottom status bar: a status dot + message on the left, per-view
    /// context (parse stats, or op + backend) on the right. Settings has no
    /// running action, so it renders a quiet, static line.
    fn status_bar<'a>(&'a self, s: &'a i18n::Strings) -> Element<'a, Message> {
        let (message, is_error, running) = match self.view {
            View::Studio => {
                let (msg, err) = self.studio.status();
                (msg.to_string(), err, self.studio.working())
            }
            View::Database => {
                let (msg, err) = self.database.status();
                (msg.to_string(), err, self.database.running())
            }
            View::Analyze => {
                let (msg, err) = self.analyze.status();
                (msg.to_string(), err, self.analyze.working())
            }
            View::Connections => {
                let (msg, err) = self.connections.status();
                (msg.to_string(), err, self.connections.working())
            }
            View::Settings => (s.settings.section_language.to_string(), false, false),
        };
        let has_warnings = self.view == View::Studio && self.studio.has_warnings();
        let context = match self.view {
            View::Studio => self.studio.context(s),
            View::Database => self.database.context(s),
            View::Analyze => self.analyze.context(s),
            View::Connections => self.connections.context(s),
            View::Settings => String::new(),
        };

        let message_text = text(message).size(theme::SIZE_BODY);
        let message_text = if is_error {
            message_text.style(theme::danger_text)
        } else if has_warnings {
            message_text.style(theme::warning_text)
        } else {
            message_text
        };

        let left = row![
            text("●").size(10).style(move |theme: &iced::Theme| {
                let t = theme::tokens(theme);
                let color = if is_error {
                    t.danger
                } else if running {
                    t.warning
                } else {
                    t.brand
                };
                iced::widget::text::Style { color: Some(color) }
            }),
            message_text,
        ]
        .spacing(theme::SPACE_SM)
        .align_y(Alignment::Center);

        let mut right = row![].spacing(theme::SPACE_XS).align_y(Alignment::Center);
        // Shortcut discoverability: while the view is idle, a faint hint
        // advertises the primary Ctrl/Cmd+Enter action before the context.
        // The Database view's Query op gets its own fully-templated hint
        // (also advertising Ctrl/Cmd+T for a new tab) rather than the
        // generic "{mod}+Enter {verb}" every other view uses.
        let hint_text = match self.view {
            View::Studio => Some(format!(
                "{}+Enter {}",
                theme::primary_modifier(),
                s.shell.hint_parse
            )),
            View::Database if self.database.op == db_ops::Op::Query => {
                Some((s.shell.hint_run_query)(theme::primary_modifier()))
            }
            View::Database => Some(format!(
                "{}+Enter {}",
                theme::primary_modifier(),
                s.shell.hint_run
            )),
            View::Analyze => Some(format!(
                "{}+Enter {}",
                theme::primary_modifier(),
                s.shell.hint_analyze
            )),
            View::Connections | View::Settings => None,
        };
        if !running {
            if let Some(hint) = hint_text {
                right = right.push(
                    text(hint)
                        .size(theme::SIZE_CAPTION)
                        .style(theme::faint_text),
                );
                right = right.push(text("·").size(theme::SIZE_CAPTION).style(theme::faint_text));
            }
        }
        right = right.push(
            text(context)
                .size(theme::SIZE_CAPTION)
                .style(theme::dim_text),
        );
        // Flag stale parse results: the input was edited after the last
        // Parse/Convert, so the Tables/Warnings panes no longer match it.
        if self.view == View::Studio && self.studio.is_stale() {
            right = right.push(
                text(s.shell.edited_suffix)
                    .size(theme::SIZE_CAPTION)
                    .style(theme::faint_text),
            );
        }

        let bar = row![left, Space::new().width(Length::Fill), right]
            .spacing(theme::SPACE_SM)
            .align_y(Alignment::Center)
            .padding([0, theme::SPACE_MD as u16]);

        container(bar)
            .style(theme::status_bar)
            .width(Length::Fill)
            .height(Length::Fixed(STATUS_BAR_HEIGHT))
            .into()
    }
}

/// A nav-bar item — a Material Icons glyph plus its label — highlighted when
/// it targets the active view. Width hugs the label: in a row, filling would
/// stretch every item to an equal share of the window.
fn nav_item<'a>(
    glyph: &'static str,
    label: &'static str,
    target: View,
    current: View,
) -> Element<'a, Message> {
    let active = target == current;
    button(
        row![
            text(glyph).size(16).font(theme::icon_font()),
            text(label).size(theme::SIZE_BODY),
        ]
        .spacing(theme::SPACE_XS)
        .align_y(Alignment::Center),
    )
    .style(theme::nav_button(active))
    .padding([theme::SPACE_XS as u16, theme::SPACE_SM as u16])
    .on_press(Message::NavTo(target))
    .into()
}
