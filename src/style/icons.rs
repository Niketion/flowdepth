//! Unified outline icon system for Flowdepth UI chrome.
//!
//! Every icon is a 20x20 outline SVG with a consistent stroke. Exchange logos
//! remain glyphs from the bundled icon font (`style::Icon`).

use crate::style::UiTokens;
use iced::{Color, Theme, widget::svg};
use std::sync::OnceLock;

/// Outline icons used by arrows, pane headers, toolbars, and settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(usize)]
pub enum UiIcon {
    Search = 0,
    Plus,
    Grid,
    Layers,
    ChartLine,
    Candles,
    Orderbook,
    Activity,
    Sliders,
    Bell,
    VolumeOn,
    VolumeLow,
    VolumeOff,
    Settings,
    Link,
    MoreHorizontal,
    ChevronDown,
    ChevronRight,
    ArrowLeft,
    Maximize,
    Minimize,
    Popout,
    Close,
    Save,
    Check,
    CheckCircle,
    AlertTriangle,
    Refresh,
    Filter,
    Trash,
    Copy,
    Folder,
    Terminal,
    Palette,
    Globe,
    Database,
    Info,
    ExternalLink,
    Edit,
    Clone,
    Lock,
    Unlock,
    Star,
    StarFilled,
    Download,
    Upload,
}

impl UiIcon {
    /// Every icon variant in discriminant order.
    pub const ALL: [UiIcon; 46] = [
        Self::Search,
        Self::Plus,
        Self::Grid,
        Self::Layers,
        Self::ChartLine,
        Self::Candles,
        Self::Orderbook,
        Self::Activity,
        Self::Sliders,
        Self::Bell,
        Self::VolumeOn,
        Self::VolumeLow,
        Self::VolumeOff,
        Self::Settings,
        Self::Link,
        Self::MoreHorizontal,
        Self::ChevronDown,
        Self::ChevronRight,
        Self::ArrowLeft,
        Self::Maximize,
        Self::Minimize,
        Self::Popout,
        Self::Close,
        Self::Save,
        Self::Check,
        Self::CheckCircle,
        Self::AlertTriangle,
        Self::Refresh,
        Self::Filter,
        Self::Trash,
        Self::Copy,
        Self::Folder,
        Self::Terminal,
        Self::Palette,
        Self::Globe,
        Self::Database,
        Self::Info,
        Self::ExternalLink,
        Self::Edit,
        Self::Clone,
        Self::Lock,
        Self::Unlock,
        Self::Star,
        Self::StarFilled,
        Self::Download,
        Self::Upload,
    ];

    fn body(self) -> &'static str {
        match self {
            Self::Search => r##"<circle cx="9" cy="9" r="5.5"/><path d="M13.2 13.2 17 17"/>"##,
            Self::Plus => r##"<path d="M10 4v12M4 10h12"/>"##,
            Self::Grid => {
                r##"<rect x="3.5" y="3.5" width="5" height="5" rx="1"/><rect x="11.5" y="3.5" width="5" height="5" rx="1"/><rect x="3.5" y="11.5" width="5" height="5" rx="1"/><rect x="11.5" y="11.5" width="5" height="5" rx="1"/>"##
            }
            Self::Layers => {
                r##"<path d="M10 3 17 6.5 10 10 3 6.5 10 3Z"/><path d="M3.5 10.2 10 13.5 16.5 10.2"/><path d="M3.5 13.7 10 17 16.5 13.7"/>"##
            }
            Self::ChartLine => r##"<path d="M3 3v14h14"/><path d="M6 13l3.2-3.6 2.8 2 4-5"/>"##,
            Self::Candles => {
                r##"<path d="M7 3v3M7 14v3M13 5v2M13 15v2"/><rect x="4.5" y="6" width="5" height="8" rx="0.8"/><rect x="10.5" y="7" width="5" height="8" rx="0.8"/>"##
            }
            Self::Orderbook => r##"<path d="M3 5h14M3 8.5h9M3 12h14M3 15.5h6"/>"##,
            Self::Activity => r##"<path d="M2.5 10.5h3.5l1.8-4.5 3.4 9 2.3-5.5 1.2 1h3.3"/>"##,
            Self::Sliders => {
                r##"<path d="M3 6h14M3 10h14M3 14h14"/><path d="M7 4.5v3M13 8.5v3M8.5 12.5v3"/>"##
            }
            Self::Bell => {
                r##"<path d="M10 3a4.5 4.5 0 0 0-4.5 4.5c0 3-1.2 4.4-1.8 5h12.6c-.6-.6-1.8-2-1.8-5A4.5 4.5 0 0 0 10 3Z"/><path d="M8.3 15.2a1.8 1.8 0 0 0 3.4 0"/>"##
            }
            Self::VolumeOn => {
                r##"<path d="M3.5 8h2.6L9.5 5v10L6.1 12H3.5Z"/><path d="M12.3 7.6a3.4 3.4 0 0 1 0 4.8"/><path d="M14.6 5.4a6.5 6.5 0 0 1 0 9.2"/>"##
            }
            Self::VolumeLow => {
                r##"<path d="M3.5 8h2.6L9.5 5v10L6.1 12H3.5Z"/><path d="M12.3 7.6a3.4 3.4 0 0 1 0 4.8"/>"##
            }
            Self::VolumeOff => {
                r##"<path d="M3.5 8h2.6L9.5 5v10L6.1 12H3.5Z"/><path d="M12.8 8l3.7 4M16.5 8l-3.7 4"/>"##
            }
            Self::Settings => {
                r##"<circle cx="10" cy="10" r="2.4"/><circle cx="10" cy="10" r="5.2"/><path d="M10 2.6v2.2M10 15.2v2.2M2.6 10h2.2M15.2 10h2.2M4.8 4.8l1.5 1.5M13.7 13.7l1.5 1.5M15.2 4.8l-1.5 1.5M6.3 13.7l-1.5 1.5"/>"##
            }
            Self::Link => {
                r##"<path d="M8.5 11.5a3.2 3.2 0 0 0 4.6 0l2.6-2.6a3.2 3.2 0 0 0-4.5-4.5L9.9 5.7"/><path d="M11.5 8.5a3.2 3.2 0 0 0-4.6 0l-2.6 2.6a3.2 3.2 0 0 0 4.5 4.5l1.3-1.3"/>"##
            }
            Self::MoreHorizontal => {
                r##"<circle cx="5" cy="10" r="1.3" fill="#ffffff" stroke="none"/><circle cx="10" cy="10" r="1.3" fill="#ffffff" stroke="none"/><circle cx="15" cy="10" r="1.3" fill="#ffffff" stroke="none"/>"##
            }
            Self::ChevronDown => r##"<path d="M5 7.5 10 12.5 15 7.5"/>"##,
            Self::ChevronRight => r##"<path d="M7.5 5 12.5 10 7.5 15"/>"##,
            Self::ArrowLeft => r##"<path d="M16 10H4M9 5l-5 5 5 5"/>"##,
            Self::Maximize => r##"<path d="M7 3H3v4M13 3h4v4M17 13v4h-4M7 17H3v-4"/>"##,
            Self::Minimize => r##"<path d="M3 8h5V3M17 8h-5V3M17 12h-5v5M3 12h5v5"/>"##,
            Self::Popout => {
                r##"<path d="M11 3h6v6M17 3l-7 7"/><path d="M8 5H4.5A1.5 1.5 0 0 0 3 6.5v9A1.5 1.5 0 0 0 4.5 17h9a1.5 1.5 0 0 0 1.5-1.5V12"/>"##
            }
            Self::Close => r##"<path d="M5 5l10 10M15 5 5 15"/>"##,
            Self::Save => {
                r##"<path d="M3.5 4.5a1 1 0 0 1 1-1h8l4 4v8a1 1 0 0 1-1 1h-11a1 1 0 0 1-1-1Z"/><path d="M6.5 3.5v4h7v-4M6.5 16.5v-5h7v5"/>"##
            }
            Self::Check => r##"<path d="M4 10.5 8 14.5 16 6"/>"##,
            Self::CheckCircle => {
                r##"<circle cx="10" cy="10" r="7"/><path d="M7 10.2l2.1 2.1L13.2 8"/>"##
            }
            Self::AlertTriangle => {
                r##"<path d="M10 3.2 17.4 16H2.6L10 3.2Z"/><path d="M10 8v3.6M10 14.1v.1"/>"##
            }
            Self::Refresh => {
                r##"<path d="M16.5 10a6.5 6.5 0 1 1-2-4.6"/><path d="M16.5 2.8v3.4h-3.4"/>"##
            }
            Self::Filter => r##"<path d="M3 4.5h14l-5.2 6.2v4.6l-3.6 1.8v-6.4Z"/>"##,
            Self::Trash => {
                r##"<path d="M4 6h12M8 6V4.2A1.2 1.2 0 0 1 9.2 3h1.6A1.2 1.2 0 0 1 12 4.2V6M5.5 6l.7 9.6a1.4 1.4 0 0 0 1.4 1.4h4.8a1.4 1.4 0 0 0 1.4-1.4L14.5 6M8.5 9v5M11.5 9v5"/>"##
            }
            Self::Copy => {
                r##"<rect x="7.5" y="7.5" width="9" height="9" rx="1.5"/><path d="M12.5 7.5V4.5a1 1 0 0 0-1-1h-7a1 1 0 0 0-1 1v7a1 1 0 0 0 1 1h.5"/>"##
            }
            Self::Folder => {
                r##"<path d="M3 6a1.5 1.5 0 0 1 1.5-1.5h3.3l1.8 2h5.9A1.5 1.5 0 0 1 17 8v6.5a1.5 1.5 0 0 1-1.5 1.5h-11A1.5 1.5 0 0 1 3 14.5Z"/>"##
            }
            Self::Terminal => {
                r##"<rect x="3" y="4" width="14" height="12" rx="1.5"/><path d="M6.5 8l2.5 2.5L6.5 13M10.5 13h3.5"/>"##
            }
            Self::Palette => {
                r##"<path d="M10 3a7 7 0 0 0 0 14c1 0 1.7-.7 1.7-1.6 0-.5-.2-.9-.5-1.2a1.7 1.7 0 0 1 1.3-2.8h2.1a2.4 2.4 0 0 0 2.4-2.4C17 5.3 13.9 3 10 3Z"/><circle cx="7" cy="7.9" r="1" fill="#ffffff" stroke="none"/><circle cx="10.1" cy="6.2" r="1" fill="#ffffff" stroke="none"/><circle cx="13.1" cy="7.9" r="1" fill="#ffffff" stroke="none"/><circle cx="7" cy="11.2" r="1" fill="#ffffff" stroke="none"/>"##
            }
            Self::Globe => {
                r##"<circle cx="10" cy="10" r="7"/><path d="M3 10h14M10 3c2 2 3 4.4 3 7s-1 5-3 7c-2-2-3-4.4-3-7s1-5 3-7Z"/>"##
            }
            Self::Database => {
                r##"<ellipse cx="10" cy="5" rx="6" ry="2.4"/><path d="M4 5v5c0 1.3 2.7 2.4 6 2.4s6-1.1 6-2.4V5M4 10v5c0 1.3 2.7 2.4 6 2.4s6-1.1 6-2.4v-5"/>"##
            }
            Self::Info => r##"<circle cx="10" cy="10" r="7"/><path d="M10 9.2v4.3M10 6.6v.1"/>"##,
            Self::ExternalLink => {
                r##"<path d="M11 3.5h5.5V9M16.5 3.5 9.5 10.5"/><path d="M8 5H4.8A1.3 1.3 0 0 0 3.5 6.3v8.9A1.3 1.3 0 0 0 4.8 16.5h8.9a1.3 1.3 0 0 0 1.3-1.3V12"/>"##
            }
            Self::Edit => {
                r##"<path d="M13.8 3.8a1.8 1.8 0 0 1 2.5 2.5L7 15.6l-3.5.9.9-3.5Z"/><path d="M12.4 5.2l2.5 2.5"/>"##
            }
            Self::Clone => {
                r##"<rect x="3.5" y="6.5" width="10" height="10" rx="1.5"/><path d="M6.5 6.5V5A1.5 1.5 0 0 1 8 3.5h7.5A1.5 1.5 0 0 1 17 5v7.5a1.5 1.5 0 0 1-1.5 1.5h-1.5"/>"##
            }
            Self::Lock => {
                r##"<rect x="4.5" y="9" width="11" height="8" rx="1.6"/><path d="M7 9V6.5a3 3 0 0 1 6 0V9M10 12.5V14"/>"##
            }
            Self::Unlock => {
                r##"<rect x="4.5" y="9" width="11" height="8" rx="1.6"/><path d="M7 9V6.5a3 3 0 0 1 5.7-1.3M10 12.5V14"/>"##
            }
            Self::Star => {
                r##"<path d="M10 2.5l2.3 4.7 5.2.8-3.8 3.7.9 5.2L10 14.4l-4.6 2.5.9-5.2L2.5 8l5.2-.8Z"/>"##
            }
            Self::StarFilled => {
                r##"<path d="M10 2.5l2.3 4.7 5.2.8-3.8 3.7.9 5.2L10 14.4l-4.6 2.5.9-5.2L2.5 8l5.2-.8Z" fill="#ffffff"/>"##
            }
            Self::Download => r##"<path d="M10 3v10M6 9.5l4 4 4-4M4 16.5h12"/>"##,
            Self::Upload => r##"<path d="M10 13V3M6 6.5l4-4 4 4M4 16.5h12"/>"##,
        }
    }
}

const SVG_OPEN: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="20" viewBox="0 0 20 20" fill="none" stroke="#ffffff" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round">"##;

fn svg_markup(icon: UiIcon) -> String {
    format!("{SVG_OPEN}{}</svg>", icon.body())
}

static HANDLES: OnceLock<Vec<svg::Handle>> = OnceLock::new();

fn handle(icon: UiIcon) -> svg::Handle {
    let handles = HANDLES.get_or_init(|| {
        UiIcon::ALL
            .iter()
            .map(|icon| svg::Handle::from_memory(svg_markup(*icon).into_bytes()))
            .collect()
    });

    handles[icon as usize].clone()
}

/// Default chrome icon rendered in the secondary text color.
pub fn ui_icon(icon: UiIcon, size: u16) -> svg::Svg<'static> {
    ui_icon_styled(icon, size, |theme| {
        UiTokens::from_theme(theme).text_secondary
    })
}

/// Chrome icon with a theme-aware color callback.
pub fn ui_icon_styled(
    icon: UiIcon,
    size: u16,
    color: impl Fn(&Theme) -> Color + 'static,
) -> svg::Svg<'static> {
    ui_icon_styled_with_status(icon, size, move |theme, _| color(theme))
}

/// Chrome icon with a theme- and interaction-aware color callback.
pub fn ui_icon_styled_with_status(
    icon: UiIcon,
    size: u16,
    color: impl Fn(&Theme, svg::Status) -> Color + 'static,
) -> svg::Svg<'static> {
    svg(handle(icon))
        .width(f32::from(size))
        .height(f32::from(size))
        .style(move |theme: &Theme, status| svg::Style {
            color: Some(color(theme, status)),
        })
}

/// Chrome icon rendered in the muted text color.
pub fn ui_icon_muted(icon: UiIcon, size: u16) -> svg::Svg<'static> {
    ui_icon_styled(icon, size, |theme| UiTokens::from_theme(theme).text_muted)
}

/// Chrome icon rendered in the primary text color.
pub fn ui_icon_primary(icon: UiIcon, size: u16) -> svg::Svg<'static> {
    ui_icon_styled(icon, size, |theme| UiTokens::from_theme(theme).text_primary)
}

/// Chrome icon rendered in the accent color.
pub fn ui_icon_accent(icon: UiIcon, size: u16) -> svg::Svg<'static> {
    ui_icon_styled(icon, size, |theme| UiTokens::from_theme(theme).accent)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_variant_yields_valid_outline_svg_bytes() {
        assert_eq!(UiIcon::ALL.len(), 46);

        for (index, icon) in UiIcon::ALL.iter().enumerate() {
            assert_eq!(
                *icon as usize, index,
                "{icon:?} must keep its position in UiIcon::ALL"
            );

            let markup = svg_markup(*icon);
            let bytes = markup.as_bytes();
            assert!(!bytes.is_empty(), "{icon:?} must produce bytes");
            assert!(
                markup.starts_with("<svg "),
                "{icon:?} must start with an <svg> element"
            );
            assert!(
                markup.ends_with("</svg>"),
                "{icon:?} must close the <svg> element"
            );
            assert!(
                markup.contains("viewBox=\"0 0 20 20\""),
                "{icon:?} must use the uniform viewBox"
            );
            assert!(
                markup.contains("stroke=\"#ffffff\""),
                "{icon:?} must use the uniform stroke color"
            );
            assert!(
                markup.contains("stroke-width=\"1.6\""),
                "{icon:?} must use the uniform stroke width"
            );
            assert!(
                markup.contains("stroke-linecap=\"round\""),
                "{icon:?} must use round line caps"
            );
            assert!(
                markup.contains("stroke-linejoin=\"round\""),
                "{icon:?} must use round line joins"
            );
            assert!(
                markup.contains("fill=\"none\""),
                "{icon:?} must default to an outline fill"
            );
            assert!(
                !icon.body().trim().is_empty(),
                "{icon:?} must draw at least one shape"
            );
        }
    }

    #[test]
    fn star_filled_fills_while_outline_star_stays_unfilled() {
        let filled = svg_markup(UiIcon::StarFilled);
        let outline = svg_markup(UiIcon::Star);

        assert!(
            filled.contains("fill=\"#ffffff\""),
            "StarFilled must paint a solid fill"
        );
        assert!(
            !outline.contains("fill=\"#ffffff\""),
            "Star must stay an outline icon"
        );
    }

    #[test]
    fn handles_are_cached_for_every_variant() {
        for icon in UiIcon::ALL {
            let _ = handle(icon).clone();
        }

        let cached = HANDLES.get().expect("icon handles must be initialised");
        assert_eq!(cached.len(), UiIcon::ALL.len());
    }
}
