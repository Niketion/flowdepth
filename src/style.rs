use iced::font::{Family, Stretch, Weight};
use iced::widget::Text;
use iced::widget::canvas::{LineDash, Stroke};
use iced::widget::container::{self, Style};
use iced::widget::pane_grid::{Highlight, Line};
use iced::widget::scrollable::{AutoScroll, Rail, Scroller};
use iced::{Border, Color, Font, Renderer, Shadow, Theme, widget};

pub const ICONS_BYTES: &[u8] = include_bytes!(".././assets/fonts/icons.ttf");
pub const ICONS_FONT: Font = Font::new("icons");

pub const AZERET_MONO_BYTES: &[u8] = include_bytes!("../assets/fonts/AzeretMono-Regular.ttf");
pub const AZERET_MONO: Font = Font {
    family: Family::Name("Azeret Mono"),
    weight: Weight::Normal,
    stretch: Stretch::Normal,
    style: iced::font::Style::Normal,
};

pub const INTER_REGULAR_BYTES: &[u8] = include_bytes!("../assets/fonts/Inter-Regular.ttf");
pub const INTER_MEDIUM_BYTES: &[u8] = include_bytes!("../assets/fonts/Inter-Medium.ttf");
pub const INTER_SEMIBOLD_BYTES: &[u8] = include_bytes!("../assets/fonts/Inter-SemiBold.ttf");

pub const UI_FONT: Font = Font {
    family: Family::Name("Inter"),
    weight: Weight::Normal,
    stretch: Stretch::Normal,
    style: iced::font::Style::Normal,
};

pub const UI_FONT_MEDIUM: Font = Font {
    family: Family::Name("Inter"),
    weight: Weight::Medium,
    stretch: Stretch::Normal,
    style: iced::font::Style::Normal,
};

pub const UI_FONT_SEMIBOLD: Font = Font {
    family: Family::Name("Inter"),
    weight: Weight::Semibold,
    stretch: Stretch::Normal,
    style: iced::font::Style::Normal,
};

pub const UI_FONT_BOLD: Font = Font {
    family: Family::Name("Inter"),
    weight: Weight::Bold,
    stretch: Stretch::Normal,
    style: iced::font::Style::Normal,
};

pub const TITLE_PADDING_TOP: f32 = if cfg!(target_os = "macos") { 20.0 } else { 0.0 };

pub mod text_size {
    pub const META: f32 = 10.5;
    pub const SMALL: f32 = 11.0;
    pub const TABLE_LABEL: f32 = 11.0;
    pub const BODY: f32 = 12.0;
    pub const CONTROL: f32 = 12.0;
    pub const SECTION: f32 = 14.0;
    pub const TITLE: f32 = 16.0;

    pub const TINY: f32 = SMALL - 1.0;
    pub const EMPHASIS: f32 = BODY + 1.0;
    pub const PANE_TITLE: f32 = 13.5;
    pub const SETTINGS_SECTION: f32 = 15.0;
    pub const BRAND: f32 = 16.5;
    pub const SETTINGS_TITLE: f32 = 22.0;
}

const _: [Font; 4] = [UI_FONT, UI_FONT_MEDIUM, UI_FONT_SEMIBOLD, UI_FONT_BOLD];

const _: () = {
    assert!(text_size::META < text_size::TABLE_LABEL);
    assert!(text_size::TABLE_LABEL <= text_size::CONTROL);
    assert!(text_size::CONTROL <= text_size::PANE_TITLE);
    assert!(text_size::PANE_TITLE < text_size::SECTION);
    assert!(text_size::SECTION < text_size::SETTINGS_SECTION);
    assert!(text_size::SETTINGS_SECTION < text_size::TITLE);
    assert!(text_size::TITLE < text_size::BRAND);
    assert!(text_size::BRAND < text_size::SETTINGS_TITLE);
};

#[allow(dead_code)]
pub mod controls;
#[allow(dead_code)]
pub mod icons;
pub mod tokens;
pub use tokens::{UiTokens, radius, readable_text_on, sizing, spacing};

/// Icon glyph code points for the `icons` font (`assets/fonts/icons.ttf`).
/// Values represent each glyph's `code` in `assets/fonts/fontello.json`.
/// Enum variant names may differ from Fontello CSS names.
#[repr(u32)]
pub enum Icon {
    Locked = 59392,
    Unlocked = 59393,
    ResizeFull = 59395,
    ResizeSmall = 59396,
    Close = 59397,
    Layout = 59398,
    Cog = 59408,
    Link = 59399,
    BinanceLogo = 59401,
    BybitLogo = 59400,
    HyperliquidLogo = 59411,
    OkexLogo = 59423,
    MexcLogo = 59425,
    Search = 59394,
    Sort = 61660,
    SortDesc = 61661,
    SortAsc = 61662,
    Star = 59402,
    StarFilled = 59403,
    Return = 59404,
    Popout = 59405,
    ChartOutline = 59406,
    TrashBin = 59407,
    Edit = 59409,
    Checkmark = 59410,
    Clone = 61637,
    SpeakerOff = 59412,
    SpeakerLow = 59414,
    SpeakerHigh = 59413,
    DragHandle = 59415,
    Folder = 61716,
    ExternalLink = 61772,
    Refresh = 59416,
}

impl From<Icon> for char {
    fn from(icon: Icon) -> Self {
        char::from_u32(icon as u32).expect("icon codepoints must be valid Unicode scalar values")
    }
}

pub fn icon_text<'a>(icon: Icon, size: u16) -> Text<'a, Theme, Renderer> {
    iced::widget::text(char::from(icon).to_string())
        .font(ICONS_FONT)
        .size(iced::Pixels(size.into()))
}

pub fn mono_text<'a>(
    content: impl iced::widget::text::IntoFragment<'a>,
) -> Text<'a, Theme, Renderer> {
    iced::widget::text(content).font(AZERET_MONO)
}

pub fn venue_icon(venue: exchange::adapter::Venue) -> Icon {
    match venue {
        exchange::adapter::Venue::Bybit => Icon::BybitLogo,
        exchange::adapter::Venue::Binance => Icon::BinanceLogo,
        exchange::adapter::Venue::Hyperliquid => Icon::HyperliquidLogo,
        exchange::adapter::Venue::Okex => Icon::OkexLogo,
        exchange::adapter::Venue::Mexc => Icon::MexcLogo,
    }
}

pub fn secondary_text(theme: &Theme) -> iced::widget::text::Style {
    let tokens = UiTokens::from_theme(theme);

    iced::widget::text::Style {
        color: Some(tokens.text_secondary),
    }
}

pub fn muted_text(theme: &Theme) -> iced::widget::text::Style {
    let tokens = UiTokens::from_theme(theme);

    iced::widget::text::Style {
        color: Some(tokens.text_muted),
    }
}

pub fn stale_text(theme: &Theme) -> iced::widget::text::Style {
    let tokens = UiTokens::from_theme(theme);

    iced::widget::text::Style {
        color: Some(tokens.stale),
    }
}

pub fn title_text(theme: &Theme) -> iced::widget::text::Style {
    let tokens = UiTokens::from_theme(theme);

    iced::widget::text::Style {
        color: Some(tokens.text_primary),
    }
}

pub fn tooltip(theme: &Theme) -> Style {
    let tokens = UiTokens::from_theme(theme);

    Style {
        text_color: Some(tokens.text_primary),
        background: Some(tokens.overlay_bg.into()),
        border: Border {
            width: 1.0,
            color: tokens.border_default,
            radius: radius::SM.into(),
        },
        ..Default::default()
    }
}

pub mod button {
    use super::{UiTokens, radius};
    use iced::{
        Border, Color, Theme,
        widget::button::{Status, Style},
    };

    pub fn confirm(theme: &Theme, status: Status, is_active: bool) -> Style {
        let tokens = UiTokens::from_theme(theme);

        Style {
            text_color: match status {
                Status::Disabled => tokens.text_disabled,
                _ => tokens.positive,
            },
            background: match status {
                Status::Active => None,
                Status::Hovered | Status::Pressed => Some(tokens.positive_subtle.into()),
                Status::Disabled if is_active => {
                    Some(tokens.positive_subtle.scale_alpha(0.5).into())
                }
                Status::Disabled => None,
            },
            border: Border {
                radius: radius::SM.into(),
                width: 1.0,
                color: match status {
                    Status::Disabled => tokens.border_subtle,
                    _ => tokens.positive,
                },
            },
            ..Default::default()
        }
    }

    pub fn cancel(theme: &Theme, status: Status, is_active: bool) -> Style {
        let tokens = UiTokens::from_theme(theme);

        Style {
            text_color: match status {
                Status::Active => tokens.negative,
                Status::Hovered => tokens.warning,
                Status::Pressed => tokens.danger,
                Status::Disabled => tokens.text_disabled,
            },
            background: match status {
                Status::Active => None,
                Status::Hovered | Status::Pressed => Some(tokens.negative_subtle.into()),
                Status::Disabled if is_active => {
                    Some(tokens.negative_subtle.scale_alpha(0.5).into())
                }
                Status::Disabled => None,
            },
            border: Border {
                radius: radius::SM.into(),
                width: 1.0,
                color: match status {
                    Status::Disabled => tokens.border_subtle,
                    Status::Hovered => tokens.warning,
                    _ => tokens.negative,
                },
            },
            ..Default::default()
        }
    }

    pub fn layout_name(theme: &Theme, status: Status) -> Style {
        let tokens = UiTokens::from_theme(theme);

        Style {
            background: match status {
                Status::Pressed => Some(tokens.selection_bg.into()),
                Status::Hovered => Some(tokens.accent_subtle.into()),
                Status::Disabled | Status::Active => None,
            },
            text_color: if status == Status::Disabled {
                tokens.text_disabled
            } else {
                tokens.text_primary
            },
            border: Border {
                radius: radius::MD.into(),
                width: 1.0,
                color: match status {
                    Status::Hovered | Status::Pressed => tokens.accent_hover,
                    _ => Color::TRANSPARENT,
                },
            },
            ..Default::default()
        }
    }

    pub fn transparent(theme: &Theme, status: Status, is_clicked: bool) -> Style {
        let tokens = UiTokens::from_theme(theme);

        Style {
            text_color: match status {
                Status::Disabled => tokens.text_disabled,
                Status::Pressed => tokens.text_on_accent,
                _ => tokens.text_primary,
            },
            border: Border {
                radius: radius::SM.into(),
                width: 1.0,
                color: Color::TRANSPARENT,
            },
            background: match status {
                Status::Active if is_clicked => Some(tokens.accent_subtle.into()),
                Status::Pressed => Some(tokens.accent_pressed.into()),
                Status::Hovered => Some(tokens.accent_subtle.scale_alpha(0.7).into()),
                Status::Active | Status::Disabled => None,
            },
            ..Default::default()
        }
    }

    pub fn add_view_card(theme: &Theme, status: Status) -> Style {
        let tokens = UiTokens::from_theme(theme);

        Style {
            text_color: if status == Status::Disabled {
                tokens.text_disabled
            } else {
                tokens.text_primary
            },
            background: Some(match status {
                Status::Pressed => tokens.selection_bg.into(),
                Status::Hovered => tokens.accent_subtle.into(),
                Status::Active | Status::Disabled => tokens.panel_bg.into(),
            }),
            border: Border {
                radius: radius::MD.into(),
                width: 1.0,
                color: match status {
                    Status::Pressed => tokens.accent_pressed,
                    Status::Hovered => tokens.accent,
                    Status::Active => tokens.border_default,
                    Status::Disabled => tokens.border_subtle,
                },
            },
            ..Default::default()
        }
    }

    pub fn modifier(theme: &Theme, status: Status, is_active: bool) -> Style {
        let tokens = UiTokens::from_theme(theme);

        let (text_color, border_color, background) = match (is_active, status) {
            (true, Status::Disabled) => (
                tokens.text_muted,
                tokens.accent.scale_alpha(0.5),
                Some(tokens.accent_subtle.scale_alpha(0.5).into()),
            ),
            (false, Status::Disabled) => (
                tokens.text_disabled,
                tokens.border_subtle,
                Some(tokens.input_bg.into()),
            ),
            (true, Status::Active) => (
                tokens.accent,
                tokens.accent,
                Some(tokens.accent_subtle.into()),
            ),
            (true, Status::Hovered) => (
                tokens.accent_hover,
                tokens.accent_hover,
                Some(tokens.selection_bg.into()),
            ),
            (true, Status::Pressed) => (
                tokens.accent_pressed,
                tokens.accent_pressed,
                Some(tokens.accent_subtle.into()),
            ),
            (false, Status::Active) => (
                tokens.text_secondary,
                tokens.border_default,
                Some(tokens.input_bg.into()),
            ),
            (false, Status::Hovered) => (
                tokens.text_primary,
                tokens.border_strong,
                Some(tokens.elevated_bg.into()),
            ),
            (false, Status::Pressed) => (
                tokens.text_primary,
                tokens.accent.scale_alpha(0.65),
                Some(tokens.accent_subtle.into()),
            ),
        };

        Style {
            text_color,
            border: Border {
                radius: radius::SM.into(),
                width: 1.0,
                color: border_color,
            },
            background,
            ..Default::default()
        }
    }

    pub fn pane_control(theme: &Theme, status: Status, is_active: bool) -> Style {
        let tokens = UiTokens::from_theme(theme);

        Style {
            text_color: match status {
                Status::Disabled => tokens.text_disabled,
                _ if is_active => tokens.accent,
                Status::Active => tokens.text_muted,
                Status::Hovered | Status::Pressed => tokens.text_primary,
            },
            background: match status {
                Status::Disabled => None,
                Status::Active if is_active => Some(tokens.accent_subtle.into()),
                Status::Active => None,
                Status::Hovered => Some(tokens.elevated_bg.into()),
                Status::Pressed => Some(tokens.accent_subtle.into()),
            },
            border: Border {
                radius: radius::SM.into(),
                width: 1.0,
                color: match status {
                    Status::Disabled => Color::TRANSPARENT,
                    _ if is_active => tokens.accent.scale_alpha(0.65),
                    _ => Color::TRANSPARENT,
                },
            },
            ..Default::default()
        }
    }

    pub fn bordered_toggle(theme: &Theme, status: Status, is_active: bool) -> Style {
        let tokens = UiTokens::from_theme(theme);
        let disabled = status == Status::Disabled;

        iced::widget::button::Style {
            text_color: if disabled {
                tokens.text_disabled
            } else if is_active {
                tokens.highlight
            } else {
                tokens.text_primary
            },
            border: iced::Border {
                radius: radius::SM.into(),
                width: 1.0,
                color: if disabled {
                    tokens.border_subtle
                } else if is_active {
                    tokens.highlight
                } else {
                    match status {
                        Status::Hovered => tokens.accent_hover,
                        _ => tokens.border_default,
                    }
                },
            },
            background: Some(match status {
                Status::Active if is_active => tokens.highlight_subtle.into(),
                Status::Active => tokens.panel_bg.into(),
                Status::Pressed => tokens.highlight_subtle.scale_alpha(0.75).into(),
                Status::Hovered if is_active => tokens.highlight_subtle.into(),
                Status::Hovered => tokens.accent_subtle.into(),
                Status::Disabled if is_active => tokens.highlight_subtle.scale_alpha(0.5).into(),
                Status::Disabled => tokens.input_bg.into(),
            }),
            ..Default::default()
        }
    }

    pub fn info(theme: &Theme, _status: Status) -> Style {
        let tokens = UiTokens::from_theme(theme);

        Style {
            text_color: tokens.highlight,
            border: Border {
                radius: radius::SM.into(),
                width: 1.0,
                color: tokens.border_default,
            },
            background: Some(tokens.highlight_subtle.into()),
            ..Default::default()
        }
    }

    pub fn text_link(theme: &Theme, status: Status) -> Style {
        let tokens = UiTokens::from_theme(theme);

        let text_color = match status {
            Status::Active => tokens.accent,
            Status::Pressed => tokens.accent_pressed,
            Status::Hovered => tokens.accent_hover,
            Status::Disabled => tokens.text_disabled,
        };

        Style {
            text_color,
            background: None,
            border: Border {
                radius: 0.0.into(),
                width: 0.0,
                color: Color::TRANSPARENT,
            },
            ..Default::default()
        }
    }

    pub fn text_link_secondary(theme: &Theme, status: Status) -> Style {
        let tokens = UiTokens::from_theme(theme);

        let text_color = match status {
            Status::Active | Status::Pressed => tokens.text_secondary,
            Status::Hovered => tokens.text_primary,
            Status::Disabled => tokens.text_disabled,
        };

        Style {
            text_color,
            background: None,
            border: Border {
                radius: 0.0.into(),
                width: 0.0,
                color: Color::TRANSPARENT,
            },
            ..Default::default()
        }
    }

    pub fn menu_body(theme: &Theme, status: Status, is_selected: bool) -> Style {
        let tokens = UiTokens::from_theme(theme);

        Style {
            text_color: if status == Status::Disabled {
                tokens.text_disabled
            } else {
                tokens.text_primary
            },
            border: Border {
                radius: radius::SM.into(),
                width: 1.0,
                color: if is_selected {
                    tokens.highlight
                } else if status == Status::Hovered {
                    tokens.border_strong
                } else {
                    tokens.border_default
                },
            },
            background: match status {
                Status::Active if is_selected => Some(tokens.selection_bg.into()),
                Status::Active => Some(tokens.panel_bg.into()),
                Status::Pressed => Some(tokens.selection_bg.into()),
                Status::Hovered => Some(tokens.accent_subtle.into()),
                Status::Disabled if is_selected => None,
                Status::Disabled => Some(tokens.input_bg.into()),
            },
            ..Default::default()
        }
    }

    pub fn ticker_card(theme: &Theme, status: Status) -> Style {
        let tokens = UiTokens::from_theme(theme);

        match status {
            Status::Hovered => Style {
                text_color: tokens.text_primary,
                background: Some(tokens.accent_subtle.into()),
                border: Border {
                    width: 1.0,
                    radius: radius::XS.into(),
                    color: tokens.accent_hover,
                },
                ..Default::default()
            },
            Status::Disabled => Style {
                text_color: tokens.text_disabled,
                background: Some(tokens.panel_bg.into()),
                border: Border {
                    width: 1.0,
                    radius: radius::XS.into(),
                    color: tokens.border_subtle,
                },
                ..Default::default()
            },
            _ => Style {
                background: Some(tokens.panel_bg.into()),
                text_color: tokens.text_primary,
                border: Border {
                    width: 1.0,
                    radius: radius::XS.into(),
                    color: tokens.border_default,
                },
                ..Default::default()
            },
        }
    }
}

// Panes
pub fn pane_grid(theme: &Theme) -> widget::pane_grid::Style {
    let tokens = UiTokens::from_theme(theme);

    widget::pane_grid::Style {
        hovered_region: Highlight {
            background: tokens.accent_subtle.into(),
            border: Border {
                width: 1.0,
                color: tokens.border_focus,
                radius: radius::MD.into(),
            },
        },
        picked_split: Line {
            color: tokens.accent,
            width: 4.0,
        },
        hovered_split: Line {
            color: tokens.accent_hover,
            width: 4.0,
        },
    }
}

pub fn pane_title_bar(theme: &Theme) -> Style {
    let tokens = UiTokens::from_theme(theme);

    Style {
        text_color: Some(tokens.text_secondary),
        background: Some(tokens.header_bg.into()),
        border: Border {
            width: 0.0,
            color: Color::TRANSPARENT,
            radius: radius::LG.into(),
        },
        ..Default::default()
    }
}

pub fn pane_background(theme: &Theme, is_focused: bool) -> Style {
    let tokens = UiTokens::from_theme(theme);

    Style {
        text_color: Some(tokens.text_primary),
        background: Some(tokens.panel_bg.into()),
        border: Border {
            width: 1.0,
            color: if is_focused {
                tokens.accent.scale_alpha(0.75)
            } else {
                tokens.border_default
            },
            radius: radius::LG.into(),
        },
        ..Default::default()
    }
}

// Modals
pub fn chart_modal(theme: &Theme) -> Style {
    let tokens = UiTokens::from_theme(theme);

    Style {
        text_color: Some(tokens.text_primary),
        background: Some(
            Color {
                a: 0.99,
                ..tokens.overlay_bg
            }
            .into(),
        ),
        border: Border {
            width: 1.0,
            color: tokens.border_default,
            radius: radius::MD.into(),
        },
        shadow: Shadow {
            offset: iced::Vector { x: 0.0, y: 0.0 },
            blur_radius: 12.0,
            color: Color::BLACK.scale_alpha(if tokens.is_dark { 0.4 } else { 0.2 }),
        },
        snap: true,
    }
}

pub fn dashboard_modal(theme: &Theme) -> Style {
    let tokens = UiTokens::from_theme(theme);

    Style {
        text_color: Some(tokens.text_primary),
        background: Some(
            Color {
                a: 0.99,
                ..tokens.overlay_bg
            }
            .into(),
        ),
        border: Border {
            width: 1.0,
            color: tokens.border_default,
            radius: radius::MD.into(),
        },
        shadow: Shadow {
            offset: iced::Vector { x: 0.0, y: 0.0 },
            blur_radius: 20.0,
            color: Color::BLACK.scale_alpha(if tokens.is_dark { 0.7 } else { 0.3 }),
        },
        ..Default::default()
    }
}

pub fn startup_backdrop(_theme: &Theme) -> Style {
    Style {
        background: Some(Color::TRANSPARENT.into()),
        ..Default::default()
    }
}

pub fn startup_modal(theme: &Theme) -> Style {
    let tokens = UiTokens::from_theme(theme);

    Style {
        text_color: Some(tokens.text_primary),
        background: Some(tokens.overlay_bg.into()),
        border: Border {
            width: 1.0,
            color: tokens.border_default,
            radius: radius::LG.into(),
        },
        shadow: Shadow {
            offset: iced::Vector { x: 0.0, y: 10.0 },
            blur_radius: 32.0,
            color: Color::BLACK.scale_alpha(if tokens.is_dark { 0.55 } else { 0.25 }),
        },
        ..Default::default()
    }
}

pub fn modal_container(theme: &Theme) -> Style {
    let tokens = UiTokens::from_theme(theme);

    Style {
        text_color: Some(tokens.text_primary),
        background: Some(tokens.overlay_bg.into()),
        border: Border {
            width: 1.0,
            color: tokens.border_default,
            radius: radius::MD.into(),
        },
        shadow: Shadow {
            offset: iced::Vector { x: 0.0, y: 0.0 },
            blur_radius: 2.0,
            color: Color::BLACK.scale_alpha(if tokens.is_dark { 0.8 } else { 0.2 }),
        },
        snap: true,
    }
}

pub fn colored_circle_container(theme: &Theme, color: iced::Color) -> Style {
    let tokens = UiTokens::from_theme(theme);

    Style {
        background: Some(color.into()),
        border: Border {
            width: 1.0,
            color: tokens.border_default,
            radius: radius::LG.into(),
        },
        snap: true,
        ..Default::default()
    }
}

pub fn dragger_row_container(theme: &Theme) -> Style {
    let tokens = UiTokens::from_theme(theme);

    Style {
        text_color: Some(tokens.text_primary),
        background: Some(tokens.elevated_bg.into()),
        border: Border {
            width: 1.0,
            color: tokens.border_strong,
            radius: radius::MD.into(),
        },
        shadow: Shadow {
            offset: iced::Vector { x: 0.0, y: 0.0 },
            blur_radius: 4.0,
            color: Color::BLACK.scale_alpha(if tokens.is_dark { 0.8 } else { 0.2 }),
        },
        snap: true,
    }
}

// Tickers Table
pub fn validated_text_input(
    theme: &Theme,
    status: widget::text_input::Status,
    is_valid: bool,
) -> widget::text_input::Style {
    let tokens = UiTokens::from_theme(theme);

    let (background, border_color, placeholder) = match status {
        widget::text_input::Status::Active => {
            (tokens.input_bg, tokens.border_default, tokens.text_muted)
        }
        widget::text_input::Status::Hovered => {
            (tokens.panel_bg, tokens.border_strong, tokens.text_secondary)
        }
        widget::text_input::Status::Focused { .. } => {
            (tokens.input_bg, tokens.border_focus, tokens.text_muted)
        }
        widget::text_input::Status::Disabled => {
            (tokens.panel_bg, tokens.border_subtle, tokens.text_disabled)
        }
    };

    widget::text_input::Style {
        background: background.into(),
        border: Border {
            radius: radius::SM.into(),
            width: 1.0,
            color: if is_valid {
                border_color
            } else {
                tokens.danger
            },
        },
        placeholder,
        value: tokens.text_primary,
        selection: tokens.selection_bg,
    }
}

pub fn ticker_card(theme: &Theme) -> Style {
    let tokens = UiTokens::from_theme(theme);

    Style {
        text_color: Some(tokens.text_primary),
        background: Some(tokens.panel_bg.into()),
        border: Border {
            radius: radius::MD.into(),
            width: 1.0,
            color: tokens.border_default,
        },
        ..Default::default()
    }
}

// the bar that lights up depending on the price change
pub fn ticker_card_bar(theme: &Theme, color_alpha: f32) -> Style {
    let tokens = UiTokens::from_theme(theme);

    let (base, alpha) = if color_alpha > 0.0 {
        (tokens.positive, color_alpha)
    } else if color_alpha < 0.0 {
        (tokens.negative, -color_alpha)
    } else {
        (tokens.neutral, 0.0)
    };
    let color = base.scale_alpha(alpha.clamp(0.0, 1.0));

    Style {
        background: Some(color.into()),
        border: Border {
            radius: radius::MD.into(),
            width: 1.0,
            color,
        },
        ..Default::default()
    }
}

// Scrollable
pub fn scroll_bar(theme: &Theme, status: widget::scrollable::Status) -> widget::scrollable::Style {
    let tokens = UiTokens::from_theme(theme);

    let (rail_bg, scroller_bg) = match status {
        widget::scrollable::Status::Hovered { .. } | widget::scrollable::Status::Dragged { .. } => {
            (tokens.input_bg, tokens.neutral.scale_alpha(0.7))
        }
        _ => (tokens.panel_bg, tokens.neutral.scale_alpha(0.45)),
    };

    let rail = Rail {
        background: Some(iced::Background::Color(rail_bg)),
        border: Border {
            radius: radius::XS.into(),
            width: 1.0,
            color: tokens.border_subtle,
        },
        scroller: Scroller {
            background: iced::Background::Color(scroller_bg),
            border: Border {
                radius: radius::XS.into(),
                width: 0.0,
                color: Color::TRANSPARENT,
            },
        },
    };

    let auto_scroll = AutoScroll {
        background: iced::Background::Color(tokens.overlay_bg),
        border: Border {
            radius: radius::XS.into(),
            width: 1.0,
            color: tokens.border_default,
        },
        shadow: Shadow {
            color: Color::TRANSPARENT,
            ..Default::default()
        },
        icon: tokens.accent,
    };

    widget::scrollable::Style {
        container: container::Style {
            ..Default::default()
        },
        vertical_rail: rail,
        horizontal_rail: rail,
        auto_scroll,
        gap: None,
    }
}

// custom widgets
pub fn split_ruler(theme: &Theme) -> iced::widget::rule::Style {
    let tokens = UiTokens::from_theme(theme);

    iced::widget::rule::Style {
        color: tokens.border_subtle,
        radius: iced::border::Radius::default(),
        fill_mode: iced::widget::rule::FillMode::Full,
        snap: true,
    }
}

// subtle hairline separators between chart plot and axes
pub fn chart_axis_separator(theme: &Theme) -> iced::widget::rule::Style {
    let tokens = UiTokens::from_theme(theme);

    iced::widget::rule::Style {
        color: tokens
            .border_subtle
            .scale_alpha(if tokens.is_dark { 0.7 } else { 0.85 }),
        radius: iced::border::Radius::default(),
        fill_mode: iced::widget::rule::FillMode::Full,
        snap: true,
    }
}

// crosshair dashed line for charts
pub fn dashed_line(theme: &'_ Theme) -> Stroke<'_> {
    let tokens = UiTokens::from_theme(theme);

    Stroke::with_color(
        Stroke {
            width: 1.0,
            line_dash: LineDash {
                segments: &[4.0, 4.0],
                offset: 8,
            },
            ..Default::default()
        },
        tokens
            .text_secondary
            .scale_alpha(if tokens.is_dark { 0.8 } else { 1.0 }),
    )
}
