//! Custom window chrome: the nav bar doubles as the window title bar.
//!
//! The goal is one bar that is both the app's navigation and the OS window
//! header — the "native app" look where content starts at the very top of
//! the window. How that is achieved differs per platform, and the difference
//! is deliberate:
//!
//! - **Windows / Linux** — the OS title bar is removed outright
//!   (`decorations: false`) and this module supplies everything it used to
//!   provide: a drag surface, double-click-to-maximize, the system menu on
//!   right-click, minimize / maximize / close buttons, and — because winit
//!   handles the border hit-test (`WM_NCHITTEST`) only for decorated
//!   windows — resize grips along every edge. Skipping the grips would
//!   produce a window that can never be resized again, the classic
//!   frameless-window bug.
//!
//! - **macOS** — the native title bar is kept but made invisible
//!   (`titlebar_transparent` + `fullsize_content_view`), so the
//!   traffic-light buttons stay exactly where every Mac user expects them,
//!   rendered by the OS with their hover animations intact. Reimplementing
//!   those in-window is a HIG violation and never fools anyone. The nav bar
//!   reserves a left inset so its first item doesn't sit under the lights;
//!   dragging, double-click zoom, and resizing all remain native.
//!
//! The widgets here are generic over the app's message type: the bar's
//! *content* (the nav items) speaks the app's `Message`, while the chrome
//! affordances built around it speak [`Message`], lifted into the app's type
//! through the `chrome` constructor the caller passes in.

use iced::widget::{button, column, container, mouse_area, row, stack, text, Space};
use iced::window;
use iced::{Alignment, Element, Length, Task};

use crate::theme;

/// Height of the title bar. Slightly taller than the old nav bar's padding
/// implied, matching common native title-bar heights.
pub const BAR_HEIGHT: f32 = 38.0;

/// Width of the invisible resize grips along the window edges
/// (Windows/Linux only). 4 logical px: slim enough not to steal clicks from
/// content, wide enough to hit with a mouse.
const GRIP: f32 = 4.0;

/// Side of the larger corner grips, which sit on top of the edge grips and
/// allow diagonal resizing.
const CORNER: f32 = 12.0;

/// Left inset reserved for the macOS traffic lights when the bar is drawn
/// into the (transparent) native title bar area.
#[cfg(target_os = "macos")]
const TRAFFIC_LIGHT_INSET: f32 = 76.0;

/// Chrome events emitted by the bar and grips.
#[derive(Debug, Clone)]
pub enum Message {
    /// Pointer pressed on the bar's background: start an OS window drag.
    Drag,
    /// Double-click on the bar (or the maximize button): toggle maximize.
    ToggleMaximize,
    /// Right-click on the bar: the OS window menu (restore/move/size/…).
    ShowSystemMenu,
    Minimize,
    Close,
    /// Pointer pressed on a resize grip.
    Resize(window::Direction),
}

/// Whether this build draws its own window controls.
///
/// One expression, so `view` and the `Settings` construction can never
/// disagree about who owns the title bar.
pub const fn custom_controls() -> bool {
    cfg!(not(target_os = "macos"))
}

/// The window settings for the custom-chrome window.
pub fn window_settings(icon: Option<window::Icon>) -> window::Settings {
    window::Settings {
        size: iced::Size::new(1280.0, 800.0),
        min_size: Some(iced::Size::new(960.0, 640.0)),
        icon,
        // Windows/Linux: no OS decorations, we draw the bar.
        // macOS: decorations stay ON — the transparent-titlebar route needs
        // the real title bar present (that is where the traffic lights live).
        decorations: !custom_controls(),
        #[cfg(target_os = "macos")]
        platform_specific: window::settings::PlatformSpecific {
            title_hidden: true,
            titlebar_transparent: true,
            fullsize_content_view: true,
        },
        ..window::Settings::default()
    }
}

/// Run a chrome action against the (single) application window.
///
/// Every action is resolved through `window::latest()` because a
/// single-window iced app never holds its `window::Id`. If the platform
/// ignores an action (e.g. `drag_resize` is unimplemented on macOS), it is
/// a no-op rather than an error.
pub fn update(message: Message) -> Task<Message> {
    match message {
        Message::Drag => window::latest().and_then(window::drag),
        Message::ToggleMaximize => window::latest().and_then(window::toggle_maximize),
        Message::ShowSystemMenu => window::latest().and_then(window::show_system_menu),
        Message::Minimize => window::latest().and_then(|id| window::minimize(id, true)),
        Message::Close => window::latest().and_then(window::close),
        Message::Resize(direction) => {
            window::latest().and_then(move |id| window::drag_resize(id, direction))
        }
    }
}

/// Wrap the nav-bar content into a title bar: a drag surface with (on
/// Windows/Linux) the window-control cluster appended.
///
/// The drag `mouse_area` wraps the *whole* bar, but nested widgets win:
/// iced's `mouse_area` only reacts when no child captured the press, so nav
/// buttons keep working and only true background presses start a drag.
pub fn title_bar<'a, M: Clone + 'a>(
    content: Element<'a, M>,
    maximized: bool,
    chrome: impl Fn(Message) -> M + 'a,
) -> Element<'a, M> {
    let mut bar = row![].align_y(Alignment::Center).width(Length::Fill);

    // macOS: leave room for the native traffic lights at the bar's left.
    #[cfg(target_os = "macos")]
    {
        bar = bar.push(Space::new().width(TRAFFIC_LIGHT_INSET));
    }

    bar = bar.push(content);

    if custom_controls() {
        bar = bar.push(window_buttons(maximized, &chrome));
    }

    let bar = container(bar)
        .style(theme::nav_bar)
        .height(BAR_HEIGHT)
        .width(Length::Fill)
        .align_y(Alignment::Center);

    let area = mouse_area(bar)
        .on_press(chrome(Message::Drag))
        .on_double_click(chrome(Message::ToggleMaximize));

    if custom_controls() {
        area.on_right_press(chrome(Message::ShowSystemMenu)).into()
    } else {
        area.into()
    }
}

/// The ⊖ ⊡ ✕ cluster (Windows/Linux). Flat fixed-width buttons at full bar
/// height, platform-conventional order, close last (and red on hover).
fn window_buttons<'a, M: Clone + 'a>(
    maximized: bool,
    chrome: &impl Fn(Message) -> M,
) -> Element<'a, M> {
    let glyph = |cp: &'static str| {
        container(text(cp).size(16).font(theme::icon_font()))
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(Alignment::Center)
            .align_y(Alignment::Center)
    };
    let control = |cp: &'static str, danger: bool, msg: Message| {
        button(glyph(cp))
            .style(theme::window_button(danger))
            .width(46)
            .height(BAR_HEIGHT)
            .padding(0)
            .on_press(chrome(msg))
    };

    let restore_or_max = if maximized {
        theme::icon::RESTORE
    } else {
        theme::icon::MAXIMIZE
    };

    row![
        control(theme::icon::MINIMIZE, false, Message::Minimize),
        control(restore_or_max, false, Message::ToggleMaximize),
        control(theme::icon::CLOSE, true, Message::Close),
    ]
    .into()
}

/// Overlay `content` with invisible resize grips along all four edges and
/// corners.
///
/// Windows/Linux, non-maximized only: a maximized window has no edges to
/// drag, and grips over a maximized window would shadow real clicks at the
/// screen edges — exactly where Fitts's law puts the most valuable pixels.
pub fn with_resize_grips<'a, M: Clone + 'a>(
    content: Element<'a, M>,
    maximized: bool,
    chrome: impl Fn(Message) -> M + 'a,
) -> Element<'a, M> {
    use iced::mouse::Interaction;
    use window::Direction;

    if !custom_controls() || maximized {
        return content;
    }

    let grip = |dir: Direction, cursor: Interaction, w: Length, h: Length| -> Element<'a, M> {
        mouse_area(Space::new().width(w).height(h))
            .on_press(chrome(Message::Resize(dir)))
            .interaction(cursor)
            .into()
    };

    let fill = Length::Fill;
    let edge = Length::Fixed(GRIP);
    let corner = Length::Fixed(CORNER);

    // Edge strips composed via alignment containers; corners last so they
    // sit on top of the edges where they overlap (stack hit-tests
    // top-most-first).
    let north = grip(
        Direction::North,
        Interaction::ResizingVertically,
        fill,
        edge,
    );
    let south = container(grip(
        Direction::South,
        Interaction::ResizingVertically,
        fill,
        edge,
    ))
    .align_y(Alignment::End)
    .height(fill);
    let west = grip(
        Direction::West,
        Interaction::ResizingHorizontally,
        edge,
        fill,
    );
    let east = container(grip(
        Direction::East,
        Interaction::ResizingHorizontally,
        edge,
        fill,
    ))
    .align_x(Alignment::End)
    .width(fill);

    let corner_at = |dir: Direction, cursor: Interaction, x: Alignment, y: Alignment| {
        container(grip(dir, cursor, corner, corner))
            .align_x(x)
            .align_y(y)
            .width(fill)
            .height(fill)
    };

    stack![
        content,
        north,
        column![south].height(fill),
        west,
        east,
        corner_at(
            Direction::NorthWest,
            Interaction::ResizingDiagonallyDown,
            Alignment::Start,
            Alignment::Start,
        ),
        corner_at(
            Direction::NorthEast,
            Interaction::ResizingDiagonallyUp,
            Alignment::End,
            Alignment::Start,
        ),
        corner_at(
            Direction::SouthWest,
            Interaction::ResizingDiagonallyUp,
            Alignment::Start,
            Alignment::End,
        ),
        corner_at(
            Direction::SouthEast,
            Interaction::ResizingDiagonallyDown,
            Alignment::End,
            Alignment::End,
        ),
    ]
    .into()
}
