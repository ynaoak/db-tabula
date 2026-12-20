//! Brand theme and reusable style helpers.
//!
//! Every color the app paints comes from a [`Tokens`] struct with two
//! constant sets — [`DARK`] (the original brand palette) and [`LIGHT`].
//! Style functions keep iced's plain `Fn(&Theme) -> Style` shape and resolve
//! the active token set from the theme itself via [`tokens`], so a single
//! [`Mode`] switch restyles the whole app, built-in widgets included (their
//! styles derive from the per-mode `Theme::custom` palette).

use std::sync::LazyLock;

use iced::widget::{button, container, rule, text, text_editor};
use iced::{Background, Border, Color, Element, Font, Length, Theme};

// ─── Color tokens ──────────────────────────────────────────────────────────

/// The complete set of color tokens the app paints with.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tokens {
    /// Window background.
    pub bg: Color,
    /// Base content surface (kept distinct from the alt surface below so the
    /// two modes can separate them; identical in dark mode).
    pub surface: Color,
    /// Subtle alternate surface: table/enum cards inside the right pane.
    pub surface_alt: Color,
    /// Card background (bordered content surfaces).
    pub card: Color,
    /// Hairline border color for cards, panels, and dividers.
    pub border: Color,
    /// Primary text.
    pub text: Color,
    /// Dim (secondary) text — captions, secondary labels.
    pub dim: Color,
    /// Faint (tertiary) text — footers, subtle metadata.
    pub faint: Color,
    /// SQL comments in the Studio editor. A *hue*, not a lighter grey:
    /// dimming alone reads as "slightly less important", and at code size the
    /// eye cannot separate two greys reliably. Green is the convention every
    /// editor uses for comments, so it is recognized before it is read.
    pub comment: Color,
    /// Brand primary (buttons, active nav, status dot).
    pub brand: Color,
    /// Brand hover step.
    pub brand_hover: Color,
    /// Brand pressed/deep step.
    pub brand_deep: Color,
    /// Text drawn on brand-colored surfaces.
    pub on_brand: Color,
    /// Danger / destructive.
    pub danger: Color,
    /// Warning.
    pub warning: Color,
    /// Success.
    pub success: Color,
    /// Informational accent (FK glyph, info-severity warnings).
    pub info: Color,
    /// Gold accent (primary-key glyph).
    pub gold: Color,
    /// Top navigation-bar background.
    pub nav_bar_bg: Color,
    /// Bottom status-bar background.
    pub statusbar_bg: Color,
    /// Code editor background.
    pub editor_bg: Color,
    /// Small badge (e.g. "NN") background.
    pub badge_bg: Color,
    /// Small badge text.
    pub badge_text: Color,
    /// Subtle overlay tint for hovered transparent buttons.
    pub hover_tint: Color,
    /// Zebra stripe painted on odd rows of the query-results grid.
    pub grid_zebra: Color,
    /// Modal scrim — dark translucent in both modes (a light scrim reads as
    /// a rendering glitch).
    pub scrim: Color,
}

/// The dark token set — the original brand palette, unchanged.
pub const DARK: Tokens = Tokens {
    bg: Color::from_rgb8(0x0B, 0x0F, 0x19),
    surface: Color::from_rgb8(0x11, 0x18, 0x27),
    surface_alt: Color::from_rgb8(0x11, 0x18, 0x27),
    card: Color::from_rgb8(0x15, 0x1C, 0x2C),
    border: Color::from_rgb8(0x1F, 0x29, 0x37),
    text: Color::from_rgb8(0xE5, 0xE7, 0xEB),
    dim: Color::from_rgb8(0x9C, 0xA3, 0xAF),
    faint: Color::from_rgb8(0x6B, 0x72, 0x80),
    comment: Color::from_rgb8(0x6A, 0x99, 0x55),
    brand: Color::from_rgb8(0x0E, 0xA5, 0xE9),
    brand_hover: Color::from_rgb8(0x02, 0x84, 0xC7),
    brand_deep: Color::from_rgb8(0x03, 0x69, 0xA1),
    on_brand: Color::WHITE,
    danger: Color::from_rgb8(0xF8, 0x71, 0x71),
    warning: Color::from_rgb8(0xFB, 0xBF, 0x24),
    success: Color::from_rgb8(0x34, 0xD3, 0x99),
    info: Color::from_rgb8(0x8B, 0xB4, 0xF7),
    gold: Color::from_rgb8(0xE0, 0xB4, 0x4A),
    nav_bar_bg: Color::from_rgb8(0x11, 0x18, 0x27),
    statusbar_bg: Color::from_rgb8(0x11, 0x18, 0x27),
    editor_bg: Color::from_rgb8(0x0B, 0x0F, 0x19),
    badge_bg: Color::from_rgb8(0x1F, 0x29, 0x37),
    badge_text: Color::from_rgb8(0x6B, 0x72, 0x80),
    hover_tint: Color::from_rgba8(0xFF, 0xFF, 0xFF, 0.06),
    grid_zebra: Color::from_rgba8(0xFF, 0xFF, 0xFF, 0.035),
    scrim: Color::from_rgba8(0x00, 0x00, 0x00, 0.72),
};

/// The light token set: white surfaces on a slate-tinted window, with a
/// one-step-darker brand for contrast on white.
pub const LIGHT: Tokens = Tokens {
    bg: Color::from_rgb8(0xF8, 0xFA, 0xFC),
    surface: Color::from_rgb8(0xFF, 0xFF, 0xFF),
    surface_alt: Color::from_rgb8(0xF1, 0xF5, 0xF9),
    card: Color::from_rgb8(0xFF, 0xFF, 0xFF),
    border: Color::from_rgb8(0xE2, 0xE8, 0xF0),
    text: Color::from_rgb8(0x0F, 0x17, 0x2A),
    dim: Color::from_rgb8(0x47, 0x55, 0x69),
    faint: Color::from_rgb8(0x94, 0xA3, 0xB8),
    comment: Color::from_rgb8(0x2E, 0x7D, 0x32),
    brand: Color::from_rgb8(0x02, 0x84, 0xC7),
    brand_hover: Color::from_rgb8(0x03, 0x69, 0xA1),
    brand_deep: Color::from_rgb8(0x07, 0x59, 0x85),
    on_brand: Color::WHITE,
    danger: Color::from_rgb8(0xDC, 0x26, 0x26),
    warning: Color::from_rgb8(0xB4, 0x53, 0x09),
    success: Color::from_rgb8(0x05, 0x96, 0x69),
    info: Color::from_rgb8(0x25, 0x63, 0xEB),
    gold: Color::from_rgb8(0xA1, 0x62, 0x07),
    nav_bar_bg: Color::from_rgb8(0xF1, 0xF5, 0xF9),
    statusbar_bg: Color::from_rgb8(0xF1, 0xF5, 0xF9),
    editor_bg: Color::from_rgb8(0xFF, 0xFF, 0xFF),
    badge_bg: Color::from_rgb8(0xE2, 0xE8, 0xF0),
    badge_text: Color::from_rgb8(0x47, 0x55, 0x69),
    hover_tint: Color::from_rgba8(0x00, 0x00, 0x00, 0.05),
    grid_zebra: Color::from_rgba8(0x0F, 0x17, 0x2A, 0.04),
    scrim: Color::from_rgba8(0x00, 0x00, 0x00, 0.5),
};

// ─── Mode ───────────────────────────────────────────────────────────────────

/// The color mode the app is running in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode {
    #[default]
    Dark,
    Light,
}

impl Mode {
    /// The value stored in `gui.toml`.
    pub fn as_str(self) -> &'static str {
        match self {
            Mode::Dark => "dark",
            Mode::Light => "light",
        }
    }

    /// Parse a stored `gui.toml` value (anything unrecognized is Dark).
    pub fn parse(s: &str) -> Mode {
        match s {
            "light" => Mode::Light,
            _ => Mode::Dark,
        }
    }
}

/// Resolve the active token set from the [`Theme`] iced hands to style
/// functions — the two custom palettes differ in `is_dark`, so style fns
/// stay plain `Fn(&Theme) -> Style` with no extra plumbing.
pub fn tokens(theme: &Theme) -> &'static Tokens {
    if theme.extended_palette().is_dark {
        &DARK
    } else {
        &LIGHT
    }
}

fn make_theme(name: &'static str, t: &Tokens) -> Theme {
    Theme::custom(
        name,
        iced::theme::Palette {
            background: t.bg,
            text: t.text,
            primary: t.brand,
            success: t.success,
            warning: t.warning,
            danger: t.danger,
        },
    )
}

static DARK_THEME: LazyLock<Theme> = LazyLock::new(|| make_theme("db-tabula dark", &DARK));
static LIGHT_THEME: LazyLock<Theme> = LazyLock::new(|| make_theme("db-tabula light", &LIGHT));

/// The app's [`Theme`] for `mode`: a cached [`Theme::custom`] built from the
/// mode's tokens, so built-in widgets (pick_list, text_input, checkbox,
/// scrollbars, …) follow the palette too.
pub fn app_theme(mode: Mode) -> Theme {
    match mode {
        Mode::Dark => DARK_THEME.clone(),
        Mode::Light => LIGHT_THEME.clone(),
    }
}

// ─── Spacing scale ─────────────────────────────────────────────────────────

/// 4px step of the spacing scale.
pub const SPACE_XS: f32 = 4.0;
/// 8px step of the spacing scale.
pub const SPACE_SM: f32 = 8.0;
/// 12px step of the spacing scale.
pub const SPACE_MD: f32 = 12.0;
/// 16px step of the spacing scale.
pub const SPACE_LG: f32 = 16.0;

// ─── Shared layout constants ────────────────────────────────────────────────
//
// The three views (Studio, Database, Analyze) share these so their toolbar
// rows and stacked regions line up on the same rhythm.

/// Gap between the items of a view's toolbar row.
pub const TOOLBAR_GAP: f32 = SPACE_SM;
/// Gap between a view's stacked regions (toolbar, cards, output area).
pub const VIEW_GAP: f32 = SPACE_MD;

/// The platform's primary shortcut modifier, for display: "⌘" on macOS,
/// "Ctrl" elsewhere. Used by the status-bar shortcut hint and the empty
/// states that advertise Ctrl/Cmd+Enter.
pub fn primary_modifier() -> &'static str {
    if cfg!(target_os = "macos") {
        "⌘"
    } else {
        "Ctrl"
    }
}

// ─── Type scale ────────────────────────────────────────────────────────────

/// View title size.
pub const SIZE_TITLE: f32 = 16.0;
/// Section caption size (dim, small print).
pub const SIZE_CAPTION: f32 = 11.0;
/// Body text size.
pub const SIZE_BODY: f32 = 13.0;
/// Code / monospace text size.
pub const SIZE_CODE: f32 = 13.0;

/// Material Icons glyphs, addressed by codepoint.
///
/// The font maps each icon to a Private Use Area codepoint; the familiar
/// names (`settings`, `storage`, …) are *ligatures* in the font's GSUB table,
/// which only resolve under advanced text shaping. iced shapes basic by
/// default, so the codepoints are used directly — that renders the same glyph
/// without depending on shaping mode, and cannot silently fall back to
/// printing the literal word if shaping is ever configured differently.
///
/// Values are from the Material Icons codepoints table and are stable across
/// releases of the font.
pub mod icon {
    /// `table_chart` — the Studio's schema/table workspace.
    pub const STUDIO: &str = "\u{e265}";
    /// `storage` — the stacked-disks glyph, for the Database client.
    pub const DATABASE: &str = "\u{e1db}";
    /// `insights` — a trend line, for query-log analysis.
    pub const ANALYZE: &str = "\u{f092}";
    /// `cable` — a patch cable, for saved connections.
    pub const CONNECTIONS: &str = "\u{efe6}";
    /// `settings` — the gear.
    pub const SETTINGS: &str = "\u{e8b8}";
    /// `remove` — a single horizontal bar, for the minimize window button.
    pub const MINIMIZE: &str = "\u{e15b}";
    /// `crop_square` — an outlined square, for the maximize window button.
    pub const MAXIMIZE: &str = "\u{e3c6}";
    /// `filter_none` — two stacked squares, the conventional restore glyph.
    pub const RESTORE: &str = "\u{e3e0}";
    /// `close` — the ×, for the close window button.
    pub const CLOSE: &str = "\u{e5cd}";
}

/// The Material Icons family, for rendering an [`icon`] codepoint.
///
/// Named explicitly for the same reason as [`bold_font`]: the glyphs live
/// only in the embedded `MaterialIcons-Regular.ttf`, so the generic families
/// would never resolve to them.
pub fn icon_font() -> Font {
    Font::with_name("Material Icons")
}

/// The fixed-width family used for SQL, DDL, and result-grid cells.
///
/// Named explicitly rather than using `Font::MONOSPACE` (the generic
/// `Family::Monospace`), which cosmic-text resolves against the *host* font
/// database: the app then renders whatever monospace font happens to be
/// installed, and on a machine whose match had no hyphen glyph the `--` that
/// opens a SQL comment simply vanished — the comment was tinted but its
/// leading dashes were invisible. Embedding the family and asking for it by
/// name removes the host from the equation, exactly as the app already does
/// for its sans-serif text.
pub fn mono_font() -> Font {
    Font::with_name("Noto Sans Mono")
}

/// A bold weight of the default UI font, for titles and card headers.
pub fn bold_font() -> Font {
    Font {
        weight: iced::font::Weight::Bold,
        // Named explicitly rather than `..Font::DEFAULT` (generic
        // `Family::SansSerif`) so this reliably resolves to the embedded
        // NotoSansJP-Bold.ttf instead of whatever bold sans-serif cosmic-text
        // happens to pick for the generic family. Matches the default family
        // set in `main.rs` — bold Japanese headings need the CJK glyphs just
        // as much as body text does.
        ..Font::with_name("Noto Sans JP")
    }
}

// ─── Text styles ────────────────────────────────────────────────────────────

/// Dim caption text style (11px captions, secondary labels).
pub fn dim_text(theme: &Theme) -> text::Style {
    text::Style {
        color: Some(tokens(theme).dim),
    }
}

/// Faint text style (footers, empty states).
pub fn faint_text(theme: &Theme) -> text::Style {
    text::Style {
        color: Some(tokens(theme).faint),
    }
}

/// Danger-colored text (errors, destructive warnings).
pub fn danger_text(theme: &Theme) -> text::Style {
    text::Style {
        color: Some(tokens(theme).danger),
    }
}

/// Success-colored text (the history panel's ✓ marker).
pub fn success_text(theme: &Theme) -> text::Style {
    text::Style {
        color: Some(tokens(theme).success),
    }
}

/// Brand-colored text (active nav items, links, accents).
pub fn brand_text(theme: &Theme) -> text::Style {
    text::Style {
        color: Some(tokens(theme).brand),
    }
}

/// Gold accent text (the explorer's "PK" marker; pairs with the diagram's
/// gold primary-key dot).
pub fn gold_text(theme: &Theme) -> text::Style {
    text::Style {
        color: Some(tokens(theme).gold),
    }
}

/// Warning-colored text.
pub fn warning_text(theme: &Theme) -> text::Style {
    text::Style {
        color: Some(tokens(theme).warning),
    }
}

/// Small badge text (pairs with [`badge`] for contrast in both modes).
pub fn badge_label(theme: &Theme) -> text::Style {
    text::Style {
        color: Some(tokens(theme).badge_text),
    }
}

// ─── Container styles ──────────────────────────────────────────────────────

/// A card surface: token card background, 1px hairline border, 8px radius.
pub fn card(theme: &Theme) -> container::Style {
    let t = tokens(theme);
    container::Style {
        background: Some(Background::Color(t.card)),
        border: Border {
            color: t.border,
            width: 1.0,
            radius: 8.0.into(),
        },
        text_color: Some(t.text),
        ..container::Style::default()
    }
}

/// A flat panel surface (no border), for grouping without the "card" weight.
pub fn panel(theme: &Theme) -> container::Style {
    let t = tokens(theme);
    container::Style {
        background: Some(Background::Color(t.surface_alt)),
        border: Border {
            radius: 6.0.into(),
            ..Border::default()
        },
        text_color: Some(t.text),
        ..container::Style::default()
    }
}

/// The top navigation-bar surface.
pub fn nav_bar(theme: &Theme) -> container::Style {
    let t = tokens(theme);
    container::Style {
        background: Some(Background::Color(t.nav_bar_bg)),
        text_color: Some(t.text),
        ..container::Style::default()
    }
}

/// The bottom status bar surface.
pub fn status_bar(theme: &Theme) -> container::Style {
    let t = tokens(theme);
    container::Style {
        background: Some(Background::Color(t.statusbar_bg)),
        text_color: Some(t.dim),
        ..container::Style::default()
    }
}

/// A small rounded badge (e.g. the "NN" not-null marker).
pub fn badge(theme: &Theme) -> container::Style {
    let t = tokens(theme);
    container::Style {
        background: Some(Background::Color(t.badge_bg)),
        border: Border {
            radius: 4.0.into(),
            ..Border::default()
        },
        text_color: Some(t.badge_text),
        ..container::Style::default()
    }
}

/// A hairline divider (the sidebar's right border, the status bar's top
/// border).
pub fn hairline(theme: &Theme) -> rule::Style {
    rule::Style {
        color: tokens(theme).border,
        radius: 0.0.into(),
        fill_mode: rule::FillMode::Full,
        snap: false,
    }
}

/// The query-results grid header strip: `surface_alt` background.
pub fn grid_header(theme: &Theme) -> container::Style {
    let t = tokens(theme);
    container::Style {
        background: Some(Background::Color(t.surface_alt)),
        text_color: Some(t.text),
        ..container::Style::default()
    }
}

/// A zebra-striped odd data row in the query-results grid.
pub fn grid_zebra(theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(tokens(theme).grid_zebra)),
        ..container::Style::default()
    }
}

/// The selected query-results grid cell: a subtle brand outline over a faint
/// brand tint (single-cell selection for the Copy cell / Copy row actions).
pub fn grid_selected(theme: &Theme) -> container::Style {
    let t = tokens(theme);
    container::Style {
        background: Some(Background::Color(Color { a: 0.10, ..t.brand })),
        border: Border {
            color: t.brand,
            width: 1.0,
            radius: 3.0.into(),
        },
        ..container::Style::default()
    }
}

/// A dirty (pending-edit) query-results grid cell: an amber tint + outline,
/// visually distinct from the brand-colored selection, marking a value that
/// has been edited but not yet applied (see `grid_edit.rs`).
pub fn grid_dirty(theme: &Theme) -> container::Style {
    let t = tokens(theme);
    container::Style {
        background: Some(Background::Color(Color {
            a: 0.14,
            ..t.warning
        })),
        border: Border {
            color: t.warning,
            width: 1.0,
            radius: 3.0.into(),
        },
        ..container::Style::default()
    }
}

/// A dimming scrim behind a modal overlay — dark translucent in both modes.
pub fn scrim(theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(tokens(theme).scrim)),
        ..container::Style::default()
    }
}

// ─── Editor style ───────────────────────────────────────────────────────────

/// Code editor style: mirrors iced's default `text_editor` styling but pins
/// the background to the `editor_bg` token (identical to the default in dark
/// mode; pure white in light mode).
pub fn editor(theme: &Theme, status: text_editor::Status) -> text_editor::Style {
    let t = tokens(theme);
    let palette = theme.extended_palette();

    let active = text_editor::Style {
        background: Background::Color(t.editor_bg),
        border: Border {
            radius: 2.0.into(),
            width: 1.0,
            color: palette.background.strong.color,
        },
        placeholder: palette.secondary.base.color,
        value: palette.background.base.text,
        selection: palette.primary.weak.color,
    };

    match status {
        text_editor::Status::Active => active,
        text_editor::Status::Hovered => text_editor::Style {
            border: Border {
                color: palette.background.base.text,
                ..active.border
            },
            ..active
        },
        text_editor::Status::Focused { .. } => text_editor::Style {
            border: Border {
                color: palette.primary.strong.color,
                ..active.border
            },
            ..active
        },
        text_editor::Status::Disabled => text_editor::Style {
            background: Background::Color(palette.background.weak.color),
            value: active.placeholder,
            ..active
        },
    }
}

// ─── Button styles ──────────────────────────────────────────────────────────

/// A primary action button (Parse, Convert, a non-destructive Run), styled
/// directly from the brand color steps so it matches the web app's button
/// exactly, rather than iced's auto-derived palette shades.
pub fn primary_button(theme: &Theme, status: button::Status) -> button::Style {
    let t = tokens(theme);
    let background = match status {
        button::Status::Active => t.brand,
        button::Status::Hovered => t.brand_hover,
        button::Status::Pressed => t.brand_deep,
        button::Status::Disabled => Color { a: 0.4, ..t.brand },
    };
    button::Style {
        background: Some(Background::Color(background)),
        text_color: t.on_brand,
        border: Border {
            radius: 6.0.into(),
            ..Border::default()
        },
        ..button::Style::default()
    }
}

/// A sidebar navigation item. `active` tints the background and text brand
/// color; inactive items are dim text that lightens on hover.
pub fn nav_button(active: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |theme, status| {
        let t = tokens(theme);
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        if active {
            button::Style {
                background: Some(Background::Color(Color { a: 0.16, ..t.brand })),
                text_color: t.brand,
                border: Border {
                    radius: 6.0.into(),
                    ..Border::default()
                },
                ..button::Style::default()
            }
        } else {
            button::Style {
                background: hovered.then_some(Background::Color(t.hover_tint)),
                text_color: if hovered { t.text } else { t.dim },
                border: Border {
                    radius: 6.0.into(),
                    ..Border::default()
                },
                ..button::Style::default()
            }
        }
    }
}

/// A window-control button in the custom title bar (minimize / maximize /
/// close). Flat and square — no radius, no border — so the cluster reads as
/// part of the window frame, not as app buttons. `danger` marks the close
/// button, which hovers red per both Windows and Linux convention.
pub fn window_button(danger: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |theme, status| {
        let t = tokens(theme);
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let (background, text_color) = if hovered && danger {
            // Windows' #E81123 close-hover red, white glyph.
            (
                Some(Background::Color(Color::from_rgb8(0xE8, 0x11, 0x23))),
                Color::WHITE,
            )
        } else if hovered {
            (Some(Background::Color(t.hover_tint)), t.text)
        } else {
            (None, t.dim)
        };
        button::Style {
            background,
            text_color,
            border: Border::default(),
            ..button::Style::default()
        }
    }
}

/// A segmented sub-tab (Studio right pane: Tables / Output / Warnings).
/// `active` draws a brand-tinted background and text; `warn` additionally
/// tints inactive tabs amber (used for "Warnings (n)" when n > 0).
pub fn segment(active: bool, warn: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |theme, status| {
        let t = tokens(theme);
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let text_color = if active {
            t.brand
        } else if warn {
            t.warning
        } else if hovered {
            t.text
        } else {
            t.dim
        };
        button::Style {
            background: active.then_some(Background::Color(Color { a: 0.14, ..t.brand })),
            text_color,
            border: Border {
                radius: 6.0.into(),
                ..Border::default()
            },
            ..button::Style::default()
        }
    }
}

/// The shared frame around a cluster of related toolbar controls: one
/// hairline border and a subtle surface so its children read as a single
/// group rather than independent actions. Used by the Database toolbar's
/// Explorer/History [`segment`] toggle pair and the Studio toolbar's source
/// (From/Parse/Open…/Format) and export (To/Convert/Copy/Save…) clusters.
pub fn segment_group(theme: &Theme) -> container::Style {
    let t = tokens(theme);
    container::Style {
        background: Some(Background::Color(t.surface_alt)),
        border: Border {
            color: t.border,
            width: 1.0,
            radius: 8.0.into(),
        },
        ..container::Style::default()
    }
}

// ─── Modal overlay ──────────────────────────────────────────────────────────

/// A destructive-run confirmation modal: dims `base` behind a centered card
/// bearing `title` (in danger color), explanatory `body` text, and
/// Cancel/Confirm actions. Clicking outside the card cancels.
///
/// Built on iced's `stack` + `opaque` + `mouse_area` pattern: the scrim layer
/// is wrapped in `opaque` so clicks don't fall through to `base`, and the
/// card itself is wrapped in `opaque` again so its own clicks don't bubble to
/// the scrim's cancel handler.
pub fn confirm_modal<'a, Message: Clone + 'a>(
    base: Element<'a, Message>,
    title: String,
    body: String,
    cancel_label: String,
    confirm_label: String,
    on_cancel: Message,
    on_confirm: Message,
) -> Element<'a, Message> {
    use iced::widget::{center, column, mouse_area, opaque, row, stack};

    let dialog = container(
        column![
            text(title).size(SIZE_TITLE).style(danger_text),
            text(body).size(SIZE_BODY).style(dim_text),
            row![
                iced::widget::Space::new().width(Length::Fill),
                button(text(cancel_label).size(SIZE_BODY))
                    .style(button::secondary)
                    .on_press(on_cancel.clone()),
                button(text(confirm_label).size(SIZE_BODY))
                    .style(button::danger)
                    .on_press(on_confirm),
            ]
            .spacing(SPACE_SM),
        ]
        .spacing(SPACE_MD),
    )
    .style(card)
    .padding(SPACE_LG)
    .max_width(420.0);

    stack![
        base,
        opaque(mouse_area(center(opaque(dialog)).style(scrim)).on_press(on_cancel))
    ]
    .into()
}
