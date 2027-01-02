//! Canonical FlowDepth brand registry: identity constants, cached vector
//! handles, and reusable brand widgets.

use std::sync::OnceLock;

use crate::style::{self, UiTokens};
use iced::widget::canvas;
use iced::{
    Alignment, Color, Element, Length, Point, Rectangle, Size, Theme,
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

fn sanitize_brand_size(size: f32) -> f32 {
    if size.is_finite() { size.max(0.0) } else { 0.0 }
}

/// Renders the startup FlowDepth brand mark with a native vector reveal.
///
/// When `reveal_progress` is `None` (settled, reduced motion, or disabled) the
/// cached static `app_icon_svg` is used. When it is `Some(progress)` the
/// canonical `app-icon.svg` geometry is drawn on a fixed-size canvas with a
/// subtle wave draw-in and shimmer, without layout shift or startup delay.
pub fn startup_brand_mark<'a, M: 'a>(size: f32, reveal_progress: Option<f32>) -> Element<'a, M> {
    let size = sanitize_brand_size(size);
    match reveal_progress {
        None => app_icon_svg(size).into(),
        Some(progress) if !progress.is_finite() => app_icon_svg(size).into(),
        Some(progress) => Element::new(
            canvas(StartupBrandCanvas {
                size,
                progress: progress.clamp(0.0, 1.0),
            })
            .width(Length::Fixed(size))
            .height(Length::Fixed(size)),
        ),
    }
}

struct StartupBrandCanvas {
    size: f32,
    progress: f32,
}

impl<Message> canvas::Program<Message> for StartupBrandCanvas {
    type State = ();

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &iced::Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: iced::mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let size = self.size.min(bounds.width).min(bounds.height);
        if size <= 0.0 {
            return vec![frame.into_geometry()];
        }
        let scale = size / 256.0;

        let background = canvas::Path::rounded_rectangle(
            Point::new(8.0 * scale, 8.0 * scale),
            Size::new(240.0 * scale, 240.0 * scale),
            (56.0 * scale).into(),
        );
        frame.fill(&background, Color::from_rgb8(0x0B, 0x11, 0x18));

        let border = canvas::Path::rounded_rectangle(
            Point::new(9.5 * scale, 9.5 * scale),
            Size::new(237.0 * scale, 237.0 * scale),
            (54.0 * scale).into(),
        );
        frame.stroke(
            &border,
            canvas::Stroke::default()
                .with_color(Color::from_rgb8(0x30, 0x44, 0x53))
                .with_width((3.0 * scale).max(1.0)),
        );

        let eased = 1.0 - (1.0 - self.progress).powi(3);
        let reveal_width = size * (0.12 + 0.88 * eased);
        let shimmer = 0.85 + 0.15 * (self.progress * std::f32::consts::PI).sin();
        let cyan = Color::from_rgb8(0x51, 0xD8, 0xD2).scale_alpha(shimmer);
        let tide = Color::from_rgb8(0x23, 0x8F, 0x95).scale_alpha(0.65 + 0.35 * shimmer);

        if let Some(upper) = startup_brand_wave(scale, true, reveal_width) {
            frame.stroke(
                &upper,
                canvas::Stroke::default()
                    .with_color(cyan)
                    .with_width((9.0 * 1.88 * scale).max(1.0))
                    .with_line_cap(canvas::LineCap::Round)
                    .with_line_join(canvas::LineJoin::Round),
            );
        }
        if let Some(lower) = startup_brand_wave(scale, false, reveal_width) {
            frame.stroke(
                &lower,
                canvas::Stroke::default()
                    .with_color(tide)
                    .with_width((6.0 * 1.88 * scale).max(1.0))
                    .with_line_cap(canvas::LineCap::Round)
                    .with_line_join(canvas::LineJoin::Round),
            );
        }

        vec![frame.into_geometry()]
    }
}

fn startup_brand_wave(scale: f32, upper: bool, visible_width: f32) -> Option<canvas::Path> {
    const SEGMENTS_UPPER: [[(f32, f32); 4]; 3] = [
        [(12.0, 38.0), (24.0, 38.0), (25.0, 15.0), (38.0, 15.0)],
        [(38.0, 15.0), (51.0, 15.0), (52.0, 48.0), (65.0, 48.0)],
        [(65.0, 48.0), (78.0, 48.0), (79.0, 25.0), (92.0, 25.0)],
    ];
    const SEGMENTS_LOWER: [[(f32, f32); 4]; 3] = [
        [(12.0, 61.0), (25.0, 61.0), (28.0, 50.0), (39.0, 50.0)],
        [(39.0, 50.0), (52.0, 50.0), (54.0, 68.0), (66.0, 68.0)],
        [(66.0, 68.0), (78.0, 68.0), (82.0, 48.0), (92.0, 48.0)],
    ];
    let segments = if upper {
        SEGMENTS_UPPER
    } else {
        SEGMENTS_LOWER
    };
    let mut points = Vec::with_capacity(SEGMENTS_UPPER.len() * 25);
    for segment in segments {
        for step in 0..=24 {
            let t = step as f32 / 24.0;
            let u = 1.0 - t;
            let (x, y) = (
                u * u * u * segment[0].0
                    + 3.0 * u * u * t * segment[1].0
                    + 3.0 * u * t * t * segment[2].0
                    + t * t * t * segment[3].0,
                u * u * u * segment[0].1
                    + 3.0 * u * u * t * segment[1].1
                    + 3.0 * u * t * t * segment[2].1
                    + t * t * t * segment[3].1,
            );
            let point = Point::new((30.0 + 1.88 * x) * scale, (45.0 + 1.88 * y) * scale);
            if point.x > visible_width {
                continue;
            }
            let duplicate = points.last().is_some_and(|last: &Point| {
                (last.x - point.x).abs() < 0.01 && (last.y - point.y).abs() < 0.01
            });
            if !duplicate {
                points.push(point);
            }
        }
    }
    if points.len() < 2 {
        return None;
    }
    Some(canvas::Path::new(|builder| {
        builder.move_to(points[0]);
        for point in &points[1..] {
            builder.line_to(*point);
        }
    }))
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
    fn startup_brand_mark_keeps_fixed_size_for_static_and_reveal_modes() {
        let expected = Size::new(Length::Fixed(112.0), Length::Fixed(112.0));
        let static_mark = startup_brand_mark::<()>(112.0, None);
        assert_eq!(static_mark.as_widget().size(), expected);

        for progress in [0.0, 0.25, 0.5, 1.0] {
            let animated = startup_brand_mark::<()>(112.0, Some(progress));
            assert_eq!(animated.as_widget().size(), expected);
        }

        let invalid = startup_brand_mark::<()>(112.0, Some(f32::NAN));
        assert_eq!(invalid.as_widget().size(), expected);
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
