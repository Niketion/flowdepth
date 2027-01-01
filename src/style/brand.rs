//! Canonical FlowDepth brand registry: identity constants, cached vector
//! handles, and reusable brand widgets.

use std::sync::OnceLock;

use crate::style::{self, UiTokens};
use iced::{
    Alignment, Element, Length, Theme,
    widget::{column, row, svg, text},
};

pub const BRAND_NAME: &str = "FlowDepth";
pub const BRAND_WORDMARK_UPPER: &str = "FLOWDEPTH";
pub const BRAND_TAGLINE: &str = "See beyond the surface.";
pub const LOGO_MIN_SIZE_PX: f32 = 16.0;
pub const MARK_ASPECT_RATIO: f32 = 104.0 / 84.0;

const MARK_PRIMARY_SVG: &[u8] = include_bytes!("../../assets/brand/mark-primary.svg");
const MARK_LIGHT_SVG: &[u8] = include_bytes!("../../assets/brand/mark-light.svg");
const MARK_DARK_SVG: &[u8] = include_bytes!("../../assets/brand/mark-dark.svg");
const APP_ICON_SVG: &[u8] = include_bytes!("../../assets/brand/app-icon.svg");

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BrandMarkVariant {
    Primary,
    MonochromeLight,
    MonochromeDark,
}

/// Returns the cached SVG handle for the requested brand mark variant.
pub fn mark_handle(variant: BrandMarkVariant) -> svg::Handle {
    match variant {
        BrandMarkVariant::Primary => {
            static HANDLE: OnceLock<svg::Handle> = OnceLock::new();
            HANDLE
                .get_or_init(|| svg::Handle::from_memory(MARK_PRIMARY_SVG))
                .clone()
        }
        BrandMarkVariant::MonochromeLight => {
            static HANDLE: OnceLock<svg::Handle> = OnceLock::new();
            HANDLE
                .get_or_init(|| svg::Handle::from_memory(MARK_LIGHT_SVG))
                .clone()
        }
        BrandMarkVariant::MonochromeDark => {
            static HANDLE: OnceLock<svg::Handle> = OnceLock::new();
            HANDLE
                .get_or_init(|| svg::Handle::from_memory(MARK_DARK_SVG))
                .clone()
        }
    }
}

/// Returns the cached SVG handle for the square FlowDepth application icon.
pub fn app_icon_handle() -> svg::Handle {
    static HANDLE: OnceLock<svg::Handle> = OnceLock::new();
    HANDLE
        .get_or_init(|| svg::Handle::from_memory(APP_ICON_SVG))
        .clone()
}

/// Picks the brand mark variant that stays readable on the given theme.
pub fn mark_variant_for_theme(theme: &Theme) -> BrandMarkVariant {
    if theme.to_string() == "FlowDepth Obsidian" {
        BrandMarkVariant::Primary
    } else if UiTokens::from_theme(theme).is_dark {
        BrandMarkVariant::MonochromeLight
    } else {
        BrandMarkVariant::MonochromeDark
    }
}

/// Renders the canonical FlowDepth symbol at the requested height with its
/// fixed aspect ratio. Heights below `LOGO_MIN_SIZE_PX` are clamped.
pub fn brand_mark<'a>(variant: BrandMarkVariant, height: f32) -> svg::Svg<'a> {
    let height = height.max(LOGO_MIN_SIZE_PX);
    let width = (height * MARK_ASPECT_RATIO).round();

    svg(mark_handle(variant))
        .width(Length::Fixed(width))
        .height(Length::Fixed(height))
        .style(move |theme: &Theme, _status| svg::Style {
            color: match variant {
                BrandMarkVariant::Primary => None,
                BrandMarkVariant::MonochromeLight | BrandMarkVariant::MonochromeDark => {
                    Some(UiTokens::from_theme(theme).text_primary)
                }
            },
        })
}

/// Renders the square rounded FlowDepth application icon at the requested size.
pub fn app_icon_svg<'a>(size: f32) -> svg::Svg<'a> {
    svg(app_icon_handle())
        .width(Length::Fixed(size))
        .height(Length::Fixed(size))
        .style(|_theme: &Theme, _status| svg::Style { color: None })
}

/// Pairs the canonical vector symbol with native Inter wordmark text and an
/// optional tagline.
pub fn brand_lockup<'a, M: 'a>(
    variant: BrandMarkVariant,
    mark_height: f32,
    text_size: f32,
    uppercase: bool,
    show_tagline: bool,
) -> Element<'a, M> {
    let mark = brand_mark(variant, mark_height);

    let mut labels = column![
        text(if uppercase {
            BRAND_WORDMARK_UPPER
        } else {
            BRAND_NAME
        })
        .font(style::UI_FONT_SEMIBOLD)
        .size(text_size)
        .style(style::title_text)
    ]
    .spacing(style::spacing::XXS)
    .align_x(Alignment::Start);

    if show_tagline {
        labels = labels.push(
            text(BRAND_TAGLINE)
                .font(style::UI_FONT)
                .size(style::text_size::SMALL)
                .style(style::secondary_text),
        );
    }

    row![mark, labels]
        .spacing(style::spacing::SM)
        .align_y(Alignment::Center)
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use data::config::theme::{default_theme, legacy_flowsurface_theme, predefined_themes};

    fn handle_bytes(handle: &svg::Handle) -> &[u8] {
        match handle.data() {
            iced_core::svg::Data::Bytes(bytes) => bytes.as_ref(),
            other => panic!("expected embedded SVG bytes, got {other:?}"),
        }
    }

    fn assert_valid_svg(bytes: &[u8], expected_view_box: &str) {
        assert!(!bytes.is_empty(), "embedded SVG must not be empty");
        let markup = std::str::from_utf8(bytes).expect("embedded SVG must be UTF-8");
        let trimmed = markup.trim();
        assert!(trimmed.starts_with("<svg"), "SVG must start with <svg");
        assert!(trimmed.ends_with("</svg>"), "SVG must end with </svg>");
        assert!(
            trimmed.contains(expected_view_box),
            "SVG must contain viewBox {expected_view_box}"
        );
    }

    #[test]
    fn brand_handles_are_valid_cached_svgs() {
        for variant in [
            BrandMarkVariant::Primary,
            BrandMarkVariant::MonochromeLight,
            BrandMarkVariant::MonochromeDark,
        ] {
            let first = mark_handle(variant);
            let cached = mark_handle(variant);

            assert_eq!(first, cached, "{variant:?} handle must be stable");
            assert!(
                std::ptr::eq(first.data(), cached.data()),
                "{variant:?} handle must be reused without re-allocating"
            );
            assert_valid_svg(handle_bytes(&first), "viewBox=\"0 0 104 84\"");
        }

        let first_icon = app_icon_handle();
        let cached_icon = app_icon_handle();

        assert_eq!(first_icon, cached_icon);
        assert!(
            std::ptr::eq(first_icon.data(), cached_icon.data()),
            "app icon handle must be reused without re-allocating"
        );
        assert_valid_svg(handle_bytes(&first_icon), "viewBox=\"0 0 256 256\"");
    }

    #[test]
    fn mark_variant_for_theme_covers_all_predefined_themes() {
        let themes = predefined_themes();
        assert_eq!(themes.len(), 24);

        let obsidian = Theme::Custom(default_theme().into());
        let classic = Theme::Custom(legacy_flowsurface_theme().into());

        assert_eq!(mark_variant_for_theme(&obsidian), BrandMarkVariant::Primary);
        assert_eq!(
            mark_variant_for_theme(&classic),
            BrandMarkVariant::MonochromeLight
        );
        assert_eq!(
            mark_variant_for_theme(&Theme::TokyoNight),
            BrandMarkVariant::MonochromeLight
        );
        assert_eq!(
            mark_variant_for_theme(&Theme::Light),
            BrandMarkVariant::MonochromeDark
        );

        for theme in &themes {
            let variant = mark_variant_for_theme(theme);
            if *theme == obsidian {
                assert_eq!(variant, BrandMarkVariant::Primary, "{theme}");
            } else if UiTokens::from_theme(theme).is_dark {
                assert_eq!(variant, BrandMarkVariant::MonochromeLight, "{theme}");
            } else {
                assert_eq!(variant, BrandMarkVariant::MonochromeDark, "{theme}");
            }
        }
    }
}
