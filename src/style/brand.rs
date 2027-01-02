//! Canonical FlowDepth brand registry: identity constants, cached vector
//! handles, and reusable brand widgets.

use std::sync::OnceLock;

use crate::style::{self, UiTokens};
use iced::widget::canvas;
use iced::{
    Alignment, Color, Element, Length, Point, Rectangle, Theme,
    widget::{column, row, svg, text},
};

pub const BRAND_NAME: &str = "FlowDepth";
pub const BRAND_WORDMARK_UPPER: &str = "FLOWDEPTH";
pub const BRAND_TAGLINE: &str = "See beyond the surface.";
pub const LOGO_MIN_SIZE_PX: f32 = 16.0;
pub const MARK_ASPECT_RATIO: f32 = 104.0 / 84.0;
pub const STARTUP_MARK_HEIGHT: f32 = 70.0;
pub const MARK_UPPER_STROKE_WIDTH: f32 = 9.0;
pub const MARK_LOWER_STROKE_WIDTH: f32 = 6.0;

const MARK_VIEWBOX_WIDTH: f32 = 104.0;
const MARK_VIEWBOX_HEIGHT: f32 = 84.0;
const MARK_START_X: f32 = 12.0;
const MARK_END_X: f32 = 92.0;
const MARK_SAMPLE_STEPS: usize = 16;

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

/// Canonical two-tone colors of the FlowDepth symbol.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MarkColors {
    pub upper: Color,
    pub lower: Color,
}

/// Returns the mark colors for the active theme.
///
/// FlowDepth Obsidian keeps the two-tone brand palette; every other theme
/// uses `tokens.text_primary` so the symbol stays readable on dark and light
/// backgrounds without a backing tile.
pub fn mark_colors_for_theme(theme: &Theme) -> MarkColors {
    if mark_variant_for_theme(theme) == BrandMarkVariant::Primary {
        MarkColors {
            upper: Color::from_rgb8(0x51, 0xD8, 0xD2),
            lower: Color::from_rgb8(0x23, 0x8F, 0x95),
        }
    } else {
        let text_primary = UiTokens::from_theme(theme).text_primary;
        MarkColors {
            upper: text_primary,
            lower: text_primary,
        }
    }
}

/// Optional animation parameters for the startup brand mark.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StartupMarkAnimation {
    /// Eased left-to-right draw-in progress in `0.0..=1.0`.
    pub reveal: f32,
    /// Phase in radians for the subtle underwater breathing shimmer.
    pub shimmer: f32,
}

/// Renders the standalone transparent FlowDepth symbol for the startup splash.
///
/// When `animation` is `None` (reduced motion, disabled, or settled) the cached
/// static SVG mark is used. When it is `Some(animation)` the canonical `104:84`
/// dual-wave geometry is drawn on a transparent canvas with a left-to-right
/// reveal, a subtle breathing shimmer, and a soft halo under-stroke. The widget
/// keeps the canonical aspect ratio and never draws a tile, rounded square, or
/// border behind the symbol.
pub fn startup_brand_mark<'a, M: 'a>(
    height: f32,
    variant: BrandMarkVariant,
    animation: Option<StartupMarkAnimation>,
) -> Element<'a, M> {
    let height = sanitize_brand_size(height);
    let width = (height * MARK_ASPECT_RATIO).round();
    match animation {
        Some(animation) if animation.reveal.is_finite() && animation.shimmer.is_finite() => {
            Element::new(
                canvas(StartupBrandCanvas {
                    reveal: animation.reveal.clamp(0.0, 1.0),
                    shimmer: animation.shimmer,
                })
                .width(Length::Fixed(width))
                .height(Length::Fixed(height)),
            )
        }
        _ => brand_mark(variant, height).into(),
    }
}

struct StartupBrandCanvas {
    reveal: f32,
    shimmer: f32,
}

impl<Message> canvas::Program<Message> for StartupBrandCanvas {
    type State = ();

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &iced::Renderer,
        theme: &Theme,
        bounds: Rectangle,
        _cursor: iced::mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let scale = (bounds.width / MARK_VIEWBOX_WIDTH).min(bounds.height / MARK_VIEWBOX_HEIGHT);
        if !scale.is_finite() || scale <= 0.0 {
            return vec![frame.into_geometry()];
        }
        let origin = Point::new(
            (bounds.width - MARK_VIEWBOX_WIDTH * scale) / 2.0,
            (bounds.height - MARK_VIEWBOX_HEIGHT * scale) / 2.0,
        );

        let colors = mark_colors_for_theme(theme);
        let variant = mark_variant_for_theme(theme);
        let tokens = UiTokens::from_theme(theme);
        let halo_color = if variant == BrandMarkVariant::Primary {
            colors.upper
        } else {
            tokens.accent
        };
        let shimmer_wave = self.shimmer.sin();
        let halo_alpha = 0.11 + 0.03 * shimmer_wave;
        let core_alpha = 0.94 + 0.04 * shimmer_wave;

        let upper_path = startup_brand_wave_path(origin, scale, self.reveal, true);
        let lower_path = startup_brand_wave_path(origin, scale, self.reveal, false);

        if let Some(path) = &upper_path {
            let width = MARK_UPPER_STROKE_WIDTH * scale;
            frame.stroke(
                path,
                halo_stroke(halo_color, halo_alpha * 0.40, width + 5.0 * scale),
            );
            frame.stroke(
                path,
                halo_stroke(halo_color, halo_alpha * 0.85, width + 2.4 * scale),
            );
        }
        if let Some(path) = &lower_path {
            let width = MARK_LOWER_STROKE_WIDTH * scale;
            frame.stroke(
                path,
                halo_stroke(halo_color, halo_alpha * 0.40, width + 5.0 * scale),
            );
            frame.stroke(
                path,
                halo_stroke(halo_color, halo_alpha * 0.85, width + 2.4 * scale),
            );
        }
        if let Some(path) = &upper_path {
            frame.stroke(
                path,
                core_stroke(
                    colors.upper.scale_alpha(core_alpha),
                    MARK_UPPER_STROKE_WIDTH * scale,
                ),
            );
        }
        if let Some(path) = &lower_path {
            frame.stroke(
                path,
                core_stroke(
                    colors.lower.scale_alpha(core_alpha),
                    MARK_LOWER_STROKE_WIDTH * scale,
                ),
            );
        }

        vec![frame.into_geometry()]
    }
}

fn halo_stroke(color: Color, alpha: f32, width: f32) -> canvas::Stroke<'static> {
    canvas::Stroke::default()
        .with_color(color.scale_alpha(alpha.clamp(0.0, 1.0)))
        .with_width(width.max(1.0))
        .with_line_cap(canvas::LineCap::Round)
        .with_line_join(canvas::LineJoin::Round)
}

fn core_stroke(color: Color, width: f32) -> canvas::Stroke<'static> {
    canvas::Stroke::default()
        .with_color(color)
        .with_width(width.max(1.0))
        .with_line_cap(canvas::LineCap::Round)
        .with_line_join(canvas::LineJoin::Round)
}

fn startup_brand_wave_path(
    origin: Point,
    scale: f32,
    reveal: f32,
    upper: bool,
) -> Option<canvas::Path> {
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
    let reveal = if reveal.is_finite() {
        reveal.clamp(0.0, 1.0)
    } else {
        1.0
    };
    if reveal <= 0.0 {
        return None;
    }
    let max_x = MARK_START_X + (MARK_END_X - MARK_START_X) * reveal;
    let segments = if upper {
        SEGMENTS_UPPER
    } else {
        SEGMENTS_LOWER
    };

    let mut sampled: Vec<(f32, f32)> = Vec::with_capacity(segments.len() * (MARK_SAMPLE_STEPS + 1));
    for (segment_index, segment) in segments.iter().enumerate() {
        for step in 0..=MARK_SAMPLE_STEPS {
            if segment_index > 0 && step == 0 {
                continue;
            }
            let t = step as f32 / MARK_SAMPLE_STEPS as f32;
            let u = 1.0 - t;
            let x = u * u * u * segment[0].0
                + 3.0 * u * u * t * segment[1].0
                + 3.0 * u * t * t * segment[2].0
                + t * t * t * segment[3].0;
            let y = u * u * u * segment[0].1
                + 3.0 * u * u * t * segment[1].1
                + 3.0 * u * t * t * segment[2].1
                + t * t * t * segment[3].1;
            sampled.push((x, y));
        }
    }

    let mut points = Vec::with_capacity(sampled.len());
    for (index, &(x, y)) in sampled.iter().enumerate() {
        if x <= max_x {
            points.push(Point::new(origin.x + x * scale, origin.y + y * scale));
            continue;
        }
        if index > 0 {
            let (prev_x, prev_y) = sampled[index - 1];
            if x > prev_x && max_x > prev_x {
                let ratio = (max_x - prev_x) / (x - prev_x);
                let cut_y = prev_y + (y - prev_y) * ratio;
                points.push(Point::new(
                    origin.x + max_x * scale,
                    origin.y + cut_y * scale,
                ));
            }
        }
        break;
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
    use iced::Size;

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
    fn startup_brand_mark_keeps_canonical_aspect_ratio_for_static_and_animated_modes() {
        let expected = Size::new(Length::Fixed(87.0), Length::Fixed(70.0));
        let static_mark =
            startup_brand_mark::<()>(STARTUP_MARK_HEIGHT, BrandMarkVariant::Primary, None);
        assert_eq!(static_mark.as_widget().size(), expected);

        for reveal in [0.0, 0.25, 0.5, 1.0] {
            let animated = startup_brand_mark::<()>(
                STARTUP_MARK_HEIGHT,
                BrandMarkVariant::Primary,
                Some(StartupMarkAnimation {
                    reveal,
                    shimmer: 1.2,
                }),
            );
            assert_eq!(animated.as_widget().size(), expected);
        }

        let invalid = startup_brand_mark::<()>(
            STARTUP_MARK_HEIGHT,
            BrandMarkVariant::Primary,
            Some(StartupMarkAnimation {
                reveal: f32::NAN,
                shimmer: 0.0,
            }),
        );
        assert_eq!(invalid.as_widget().size(), expected);
        assert_eq!(MARK_ASPECT_RATIO, 104.0 / 84.0);
        assert_eq!(MARK_UPPER_STROKE_WIDTH, 9.0);
        assert_eq!(MARK_LOWER_STROKE_WIDTH, 6.0);
    }

    #[test]
    fn mark_colors_match_canonical_primary_and_theme_tokens() {
        let obsidian = Theme::Custom(default_theme().into());
        let primary = mark_colors_for_theme(&obsidian);
        assert_eq!(primary.upper, Color::from_rgb8(0x51, 0xD8, 0xD2));
        assert_eq!(primary.lower, Color::from_rgb8(0x23, 0x8F, 0x95));

        for theme in [
            Theme::Light,
            Theme::TokyoNight,
            Theme::Custom(legacy_flowsurface_theme().into()),
        ] {
            let colors = mark_colors_for_theme(&theme);
            let tokens = UiTokens::from_theme(&theme);
            assert_eq!(colors.upper, tokens.text_primary, "{theme}");
            assert_eq!(colors.lower, tokens.text_primary, "{theme}");
        }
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
