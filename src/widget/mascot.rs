//! Neri mascot system: canonical vector variants, theme-safe cached handles,
//! and reusable empty/status presentation.
//!
//! Architectural rule: **Neri must never overlay active trading surfaces**
//! (Candlestick, Footprint, Heatmap, DOM/Ladder, Time & Sales, GEX data,
//! Comparison). Neri appears only in onboarding, empty states, true
//! connection/recovery states, About, and update surfaces.

use std::ops::Range;
use std::sync::OnceLock;

use crate::style::{self, UiTokens};
use iced::advanced::layout::{self, Layout};
use iced::advanced::renderer;
use iced::advanced::svg as core_svg;
use iced::advanced::widget::{Tree, Widget};
use iced::mouse;
use iced::widget::{canvas, column, container, row, svg, text};
use iced::{
    Alignment, ContentFit, Element, Length, Point, Radians, Rectangle, Size, Theme, Vector,
};

/// Canonical Neri master aspect ratio (`420 × 265`).
pub const ASPECT_RATIO: f32 = 420.0 / 265.0;

/// All canonical Neri illustration variants.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(usize)]
pub enum NeriState {
    Welcome = 0,
    Searching,
    Connecting,
    Sleeping,
    Offline,
    Updating,
    Repairing,
    Celebrate,
}

impl NeriState {
    /// Every canonical Neri state in asset/registry order.
    pub const ALL: [NeriState; 8] = [
        NeriState::Welcome,
        NeriState::Searching,
        NeriState::Connecting,
        NeriState::Sleeping,
        NeriState::Offline,
        NeriState::Updating,
        NeriState::Repairing,
        NeriState::Celebrate,
    ];

    /// Short, non-empty accessible description for the current state.
    #[allow(dead_code)]
    pub fn accessible_label(self) -> &'static str {
        match self {
            NeriState::Welcome => "Neri waving hello",
            NeriState::Searching => "Neri searching markets",
            NeriState::Connecting => "Neri connecting to market data",
            NeriState::Sleeping => "Neri sleeping",
            NeriState::Offline => "Neri offline",
            NeriState::Updating => "Neri downloading an update",
            NeriState::Repairing => "Neri repairing the data connection",
            NeriState::Celebrate => "Neri celebrating",
        }
    }
}

/// Surface tone used to pick the readable Neri vector variant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MascotTone {
    DarkSurface,
    LightSurface,
}

/// Picks the Neri palette that stays readable on the given theme.
pub fn tone_for_theme(theme: &Theme) -> MascotTone {
    if UiTokens::from_theme(theme).is_dark {
        MascotTone::DarkSurface
    } else {
        MascotTone::LightSurface
    }
}

const NERI_SVGS: [&[u8]; 8] = [
    include_bytes!("../../assets/brand/neri/welcome.svg"),
    include_bytes!("../../assets/brand/neri/search.svg"),
    include_bytes!("../../assets/brand/neri/connect.svg"),
    include_bytes!("../../assets/brand/neri/sleep.svg"),
    include_bytes!("../../assets/brand/neri/offline.svg"),
    include_bytes!("../../assets/brand/neri/update.svg"),
    include_bytes!("../../assets/brand/neri/repair.svg"),
    include_bytes!("../../assets/brand/neri/celebrate.svg"),
];

#[derive(Debug, Clone, Copy)]
struct AccessoryRecolor {
    dark: &'static str,
    light: &'static str,
}

/// Recolors for the outer floating accessory group only. Neri's body,
/// silhouette, proportions, eyes, and character palette never change.
///
/// The amber is `#946D14` instead of the design-kit proposal `#9E7316`:
/// `#9E7316` measures 4.27:1 on `#FFFFFF` (`Theme::Light` panel background),
/// below the 4.5:1 readability floor. `#946D14` measures 4.71:1 on white.
const LIGHT_ACCESSORY_RECOLOR: [AccessoryRecolor; 8] = [
    AccessoryRecolor {
        dark: "#51D8D2",
        light: "#147C83",
    },
    AccessoryRecolor {
        dark: "#E4EDF5",
        light: "#1B3B48",
    },
    AccessoryRecolor {
        dark: "#51D8D2",
        light: "#147C83",
    },
    AccessoryRecolor {
        dark: "#A6B6C5",
        light: "#3B5566",
    },
    AccessoryRecolor {
        dark: "#E1BD65",
        light: "#946D14",
    },
    AccessoryRecolor {
        dark: "#51D8D2",
        light: "#147C83",
    },
    AccessoryRecolor {
        dark: "#E1BD65",
        light: "#946D14",
    },
    AccessoryRecolor {
        dark: "#E1BD65",
        light: "#946D14",
    },
];

static DARK_HANDLES: OnceLock<[svg::Handle; 8]> = OnceLock::new();
static LIGHT_HANDLES: OnceLock<[svg::Handle; 8]> = OnceLock::new();

/// Returns the cached SVG handle for a Neri state and surface tone.
pub fn handle(state: NeriState, tone: MascotTone) -> svg::Handle {
    let handles = match tone {
        MascotTone::DarkSurface => DARK_HANDLES.get_or_init(|| {
            std::array::from_fn(|index| svg::Handle::from_memory(NERI_SVGS[index]))
        }),
        MascotTone::LightSurface => LIGHT_HANDLES.get_or_init(|| {
            std::array::from_fn(|index| {
                svg::Handle::from_memory(light_surface_svg(NeriState::ALL[index]))
            })
        }),
    };

    handles[state as usize].clone()
}

fn last_group_range(markup: &str) -> Option<Range<usize>> {
    let start = markup.rfind("<g ")?;
    let close = markup[start..].find("</g>")?;
    Some(start..start + close + "</g>".len())
}

fn light_surface_svg(state: NeriState) -> Vec<u8> {
    let markup = std::str::from_utf8(NERI_SVGS[state as usize])
        .expect("canonical Neri SVG must be valid UTF-8");
    let recolor = LIGHT_ACCESSORY_RECOLOR[state as usize];
    let accessory = last_group_range(markup)
        .expect("canonical Neri SVG must contain the outer accessory group");

    let mut adapted = String::with_capacity(markup.len());
    adapted.push_str(&markup[..accessory.start]);
    adapted.push_str(&markup[accessory.start..accessory.end].replace(recolor.dark, recolor.light));
    adapted.push_str(&markup[accessory.end..]);
    adapted.into_bytes()
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct NeriWidget {
    state: NeriState,
    width: f32,
    height: f32,
}

fn sanitize_extent(value: f32) -> f32 {
    if value.is_finite() {
        value.max(0.0)
    } else {
        0.0
    }
}

impl NeriWidget {
    fn new(state: NeriState, width: f32) -> Self {
        let width = sanitize_extent(width);
        Self {
            state,
            width,
            height: width / ASPECT_RATIO,
        }
    }
}

impl<Message, Renderer> Widget<Message, Theme, Renderer> for NeriWidget
where
    Renderer: core_svg::Renderer,
{
    fn size(&self) -> Size<Length> {
        Size {
            width: Length::Fixed(self.width),
            height: Length::Fixed(self.height),
        }
    }

    fn layout(
        &mut self,
        _tree: &mut Tree,
        _renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let size = limits.resolve(
            Length::Fixed(self.width),
            Length::Fixed(self.height),
            Size::new(self.width, self.height),
        );
        layout::Node::new(size)
    }

    fn draw(
        &self,
        _tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        _style: &renderer::Style,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
        _viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        if bounds.width <= 0.0 || bounds.height <= 0.0 {
            return;
        }

        let handle = handle(self.state, tone_for_theme(theme));
        let measured = renderer.measure_svg(&handle);
        if measured.width == 0 || measured.height == 0 {
            return;
        }

        let source = Size::new(measured.width as f32, measured.height as f32);
        let fitted = ContentFit::Contain.fit(source, bounds.size());
        if fitted.width <= 0.0 || fitted.height <= 0.0 {
            return;
        }

        let drawing_bounds = Rectangle::new(
            iced::Point::new(
                bounds.center_x() - fitted.width / 2.0,
                bounds.center_y() - fitted.height / 2.0,
            ),
            fitted,
        );

        core_svg::Renderer::draw_svg(
            renderer,
            core_svg::Svg {
                handle,
                color: None,
                rotation: Radians(0.0),
                opacity: 1.0,
            },
            drawing_bounds,
            bounds,
        );
    }
}

impl<'a, Message: 'a> From<NeriWidget> for Element<'a, Message> {
    fn from(widget: NeriWidget) -> Self {
        Element::new(widget)
    }
}

/// Renders Neri at the given width with the canonical `420:265` aspect ratio.
///
/// The vector variant is chosen from the active theme inside `draw`, so
/// callers never need to plumb a `&Theme`.
pub fn neri<'a, M: 'a>(state: NeriState, width: f32) -> Element<'a, M> {
    Element::new(NeriWidget::new(state, width))
}

/// Renders Neri with native vector ambient motion for a looping or one-shot
/// phase in `0.0..=1.0`.
///
/// `None` delegates directly to the static [`neri`] widget with zero animation
/// cost. Animation uses the cached theme-safe SVG handle plus lightweight
/// vector accents on a transparent canvas, so there is no background box and
/// the fixed `420:265` bounding box never shifts layout.
pub fn neri_animated<'a, M: 'a>(
    state: NeriState,
    width: f32,
    phase: Option<f32>,
) -> Element<'a, M> {
    let width = sanitize_extent(width);
    let height = width / ASPECT_RATIO;
    match phase {
        Some(phase) if phase.is_finite() => Element::new(
            canvas(AnimatedNeriCanvas {
                state,
                width,
                height,
                phase: phase.clamp(0.0, 1.0),
            })
            .width(Length::Fixed(width))
            .height(Length::Fixed(height)),
        ),
        _ => neri(state, width),
    }
}

struct AnimatedNeriCanvas {
    state: NeriState,
    width: f32,
    height: f32,
    phase: f32,
}

fn neri_accent_color(theme: &Theme) -> iced::Color {
    if UiTokens::from_theme(theme).is_dark {
        iced::Color::from_rgb8(0x51, 0xD8, 0xD2)
    } else {
        iced::Color::from_rgb8(0x14, 0x7C, 0x83)
    }
}

impl<Message> canvas::Program<Message> for AnimatedNeriCanvas {
    type State = ();

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &iced::Renderer,
        theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let width = self.width.min(bounds.width).max(0.0);
        let height = self.height.min(bounds.height).max(0.0);
        if width <= 0.0 || height <= 0.0 {
            return vec![frame.into_geometry()];
        }

        let phase = self.phase;
        let amplitude = (height * 0.025).clamp(1.0, 3.0);
        let offset_y = match self.state {
            NeriState::Welcome | NeriState::Connecting => {
                (phase * std::f32::consts::TAU).sin() * amplitude
            }
            NeriState::Updating | NeriState::Celebrate => {
                -(phase * std::f32::consts::PI).sin() * amplitude
            }
            _ => 0.0,
        };

        let inner_size = Size::new(width, (height - 2.0 * amplitude).max(1.0));
        let fitted = ContentFit::Contain.fit(Size::new(420.0, 265.0), inner_size);
        let svg_rect = Rectangle::new(
            Point::new(
                (width - fitted.width) / 2.0,
                amplitude + offset_y + (inner_size.height - fitted.height) / 2.0,
            ),
            fitted,
        );

        let handle = handle(self.state, tone_for_theme(theme));
        frame.draw_svg(
            svg_rect,
            core_svg::Svg {
                handle,
                color: None,
                rotation: Radians(0.0),
                opacity: 1.0,
            },
        );

        let accent = neri_accent_color(theme);
        let origin = svg_rect.position();
        let scale_x = svg_rect.width / 420.0;
        let scale_y = svg_rect.height / 265.0;

        match self.state {
            NeriState::Welcome => {
                let ripple_center =
                    Point::new(origin.x + 224.0 * scale_x, origin.y + 242.0 * scale_y);
                for index in 0..2 {
                    let ripple = (phase + index as f32 * 0.5).fract();
                    let radii = Vector::new(
                        420.0 * scale_x * (0.065 + 0.055 * ripple),
                        265.0 * scale_y * (0.018 + 0.016 * ripple),
                    );
                    let path = canvas::Path::new(|builder| {
                        builder.ellipse(canvas::path::arc::Elliptical {
                            center: ripple_center,
                            radii,
                            rotation: Radians(0.0),
                            start_angle: Radians(0.0),
                            end_angle: Radians(std::f32::consts::TAU),
                        });
                        builder.close();
                    });
                    frame.stroke(
                        &path,
                        canvas::Stroke::default()
                            .with_color(accent.scale_alpha((1.0 - ripple) * 0.32))
                            .with_width((2.0 * scale_x).max(1.0)),
                    );
                }

                let bubbles = [(61.0, 202.0, 7.0), (349.0, 51.0, 5.0), (366.0, 206.0, 12.0)];
                for (index, (x, y, radius)) in bubbles.into_iter().enumerate() {
                    let pulse = 0.5
                        + 0.5
                            * (phase * std::f32::consts::TAU
                                + index as f32 * std::f32::consts::TAU / 3.0)
                                .sin();
                    let path = canvas::Path::circle(
                        Point::new(origin.x + x * scale_x, origin.y + y * scale_y),
                        radius * scale_x,
                    );
                    frame.stroke(
                        &path,
                        canvas::Stroke::default()
                            .with_color(accent.scale_alpha(0.90 * pulse))
                            .with_width((2.0 * scale_x).max(1.0)),
                    );
                }
            }
            NeriState::Connecting => {
                let center = Point::new(origin.x + 340.0 * scale_x, origin.y + 46.0 * scale_y);
                for index in 0..2 {
                    let pulse = (phase + index as f32 * 0.5).fract();
                    let radius = svg_rect.width * (0.028 + 0.085 * pulse);
                    let path = canvas::Path::new(|builder| {
                        builder.arc(canvas::path::Arc {
                            center,
                            radius,
                            start_angle: Radians(-2.45),
                            end_angle: Radians(-0.55),
                        });
                    });
                    frame.stroke(
                        &path,
                        canvas::Stroke::default()
                            .with_color(accent.scale_alpha((1.0 - pulse) * 0.45))
                            .with_width((2.4 * scale_x).max(1.0))
                            .with_line_cap(canvas::LineCap::Round),
                    );
                }
            }
            NeriState::Updating | NeriState::Celebrate => {
                let center = Point::new(
                    origin.x + 0.5 * svg_rect.width,
                    origin.y + 0.46 * svg_rect.height,
                );
                let radius = svg_rect.width * (0.17 + 0.09 * phase);
                let path = canvas::Path::circle(center, radius);
                frame.stroke(
                    &path,
                    canvas::Stroke::default()
                        .with_color(accent.scale_alpha((1.0 - phase) * 0.32))
                        .with_width((2.2 * scale_x).max(1.0)),
                );
            }
            NeriState::Searching
            | NeriState::Sleeping
            | NeriState::Offline
            | NeriState::Repairing => {}
        }

        vec![frame.into_geometry()]
    }
}

/// Renders Neri inside an explicit `width × height` box. The illustration
/// keeps its `420:265` aspect ratio and is contained within the box.
#[allow(dead_code)]
pub fn neri_sized<'a, M: 'a>(state: NeriState, width: f32, height: f32) -> Element<'a, M> {
    Element::new(NeriWidget {
        state,
        width: sanitize_extent(width),
        height: sanitize_extent(height),
    })
}

/// Reusable centered empty/status card content built from existing style
/// tokens. The title and detail wrap on word boundaries.
pub fn empty_state_card<'a, M: 'a>(
    state: NeriState,
    mascot_width: f32,
    title: impl Into<String>,
    detail: Option<String>,
    actions: Vec<Element<'a, M>>,
) -> Element<'a, M> {
    let title = title.into();
    let mut content = column![
        neri::<M>(state, mascot_width),
        text(title)
            .font(style::UI_FONT_SEMIBOLD)
            .size(style::text_size::SECTION)
            .style(style::title_text)
            .width(Length::Fill)
            .align_x(Alignment::Center)
            .wrapping(iced::widget::text::Wrapping::Word),
    ]
    .spacing(style::spacing::SM)
    .align_x(Alignment::Center)
    .width(Length::Fill);

    if let Some(detail) = detail {
        content = content.push(
            text(detail)
                .font(style::UI_FONT)
                .size(style::text_size::BODY)
                .style(style::secondary_text)
                .width(Length::Fill)
                .align_x(Alignment::Center)
                .wrapping(iced::widget::text::Wrapping::Word),
        );
    }

    if !actions.is_empty() {
        let mut actions_row = row![]
            .spacing(style::spacing::SM)
            .align_y(Alignment::Center);
        for action in actions {
            actions_row = actions_row.push(action);
        }
        content = content.push(actions_row);
    }

    container(content)
        .width(Length::Fill)
        .align_x(Alignment::Center)
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use data::config::theme::{contrast_ratio, hex_to_color, predefined_themes};
    use iced::Color;

    const CORE_BODY_PALETTE: [&str; 5] = ["#238F95", "#0B303B", "#E4EDF5", "#176370", "#51D8D2"];

    fn handle_bytes(handle: &svg::Handle) -> &[u8] {
        match handle.data() {
            iced_core::svg::Data::Bytes(bytes) => bytes.as_ref(),
            other => panic!("expected embedded SVG bytes, got {other:?}"),
        }
    }

    fn assert_valid_svg(bytes: &[u8]) {
        assert!(!bytes.is_empty(), "embedded SVG must not be empty");
        let markup = std::str::from_utf8(bytes).expect("embedded SVG must be UTF-8");
        let trimmed = markup.trim();
        assert!(trimmed.starts_with("<svg "), "SVG must start with <svg");
        assert!(trimmed.ends_with("</svg>"), "SVG must end with </svg>");
        assert!(
            trimmed.contains("xmlns=\"http://www.w3.org/2000/svg\""),
            "SVG must declare the SVG namespace"
        );
        assert!(
            trimmed.contains("viewBox=\"0 0 420 265\""),
            "SVG must contain the canonical viewBox"
        );
        assert!(
            trimmed.contains("width=\"420\"") && trimmed.contains("height=\"265\""),
            "SVG must keep the canonical 420x265 master size"
        );

        let mut reader = quick_xml::Reader::from_str(markup);
        let mut buffer = Vec::new();
        loop {
            match reader.read_event_into(&mut buffer) {
                Ok(quick_xml::events::Event::Eof) => break,
                Ok(_) => {}
                Err(error) => panic!("SVG must decode as well-formed XML: {error}"),
            }
            buffer.clear();
        }
    }

    #[test]
    fn all_states_have_labels_and_cached_valid_handles() {
        assert_eq!(NeriState::ALL.len(), 8);

        for (index, state) in NeriState::ALL.into_iter().enumerate() {
            assert_eq!(state as usize, index);
            assert!(
                !state.accessible_label().trim().is_empty(),
                "{state:?} must have a non-empty accessible label"
            );

            for tone in [MascotTone::DarkSurface, MascotTone::LightSurface] {
                let first = handle(state, tone);
                let cached = handle(state, tone);
                assert_eq!(first, cached, "{state:?}/{tone:?} handle must be stable");
                assert!(
                    std::ptr::eq(first.data(), cached.data()),
                    "{state:?}/{tone:?} handle must reuse the cached allocation"
                );
                assert_valid_svg(handle_bytes(&first));
            }

            assert_eq!(
                handle_bytes(&handle(state, MascotTone::DarkSurface)),
                NERI_SVGS[index],
                "{state:?} dark-surface handle must use the unmodified canonical asset"
            );
        }
    }

    #[test]
    fn light_surface_only_recolors_the_outer_accessory_group() {
        for (index, state) in NeriState::ALL.into_iter().enumerate() {
            let recolor = LIGHT_ACCESSORY_RECOLOR[index];
            let dark_handle = handle(state, MascotTone::DarkSurface);
            let light_handle = handle(state, MascotTone::LightSurface);
            let dark =
                std::str::from_utf8(handle_bytes(&dark_handle)).expect("canonical SVG is UTF-8");
            let light =
                std::str::from_utf8(handle_bytes(&light_handle)).expect("light SVG is UTF-8");

            let dark_group = last_group_range(dark).expect("dark accessory group");
            let light_group = last_group_range(light).expect("light accessory group");

            assert_eq!(
                &dark[..dark_group.start],
                &light[..light_group.start],
                "{state:?}: Neri's body must stay byte-identical"
            );
            assert_eq!(
                &dark[dark_group.end..],
                &light[light_group.end..],
                "{state:?}: SVG suffix must stay byte-identical"
            );

            let body = &light[..light_group.start];
            for token in CORE_BODY_PALETTE {
                assert!(
                    body.contains(token),
                    "{state:?}: core Neri palette {token} must be preserved"
                );
            }

            let dark_accessory = &dark[dark_group.start..dark_group.end];
            let light_accessory = &light[light_group.start..light_group.end];
            assert!(
                dark_accessory.contains(recolor.dark),
                "{state:?}: canonical accessory must contain {}",
                recolor.dark
            );
            assert!(
                !dark_accessory.contains(recolor.light),
                "{state:?}: canonical accessory must not already use {}",
                recolor.light
            );
            assert!(
                light_accessory.contains(recolor.light),
                "{state:?}: light accessory must use {}",
                recolor.light
            );
            assert!(
                !light_accessory.contains(recolor.dark),
                "{state:?}: light accessory must replace all {}",
                recolor.dark
            );
            assert_eq!(
                light_accessory.matches(recolor.light).count(),
                dark_accessory.matches(recolor.dark).count(),
                "{state:?}: every accessory occurrence must be recolored"
            );
        }
    }

    #[test]
    fn neri_animated_keeps_fixed_dimensions_for_static_and_moving_phases() {
        let width = 280.0;
        let expected = Size::new(Length::Fixed(width), Length::Fixed(width / ASPECT_RATIO));
        for state in NeriState::ALL {
            let static_neri = neri_animated::<()>(state, width, None);
            assert_eq!(static_neri.as_widget().size(), expected, "{state:?} static");
            for phase in [0.0, 0.35, 1.0] {
                let animated = neri_animated::<()>(state, width, Some(phase));
                assert_eq!(animated.as_widget().size(), expected, "{state:?} {phase}");
            }
            let invalid = neri_animated::<()>(state, width, Some(f32::NAN));
            assert_eq!(invalid.as_widget().size(), expected, "{state:?} invalid");
        }
    }

    #[test]
    fn tone_for_theme_matches_tokens_for_all_predefined_themes() {
        let themes = predefined_themes();
        assert_eq!(themes.len(), 24);

        for theme in &themes {
            let tokens = UiTokens::from_theme(theme);
            let expected = if tokens.is_dark {
                MascotTone::DarkSurface
            } else {
                MascotTone::LightSurface
            };
            assert_eq!(tone_for_theme(theme), expected, "{theme}");
        }

        assert_eq!(
            tone_for_theme(&Theme::Light),
            MascotTone::LightSurface,
            "Theme::Light must use the light-surface palette"
        );
        assert_eq!(
            tone_for_theme(&Theme::Dark),
            MascotTone::DarkSurface,
            "Theme::Dark must use the dark-surface palette"
        );
    }

    #[test]
    fn light_surface_accessories_meet_contrast_floor_on_light_theme() {
        let tokens = UiTokens::from_theme(&Theme::Light);
        assert!(!tokens.is_dark, "Theme::Light must be a light surface");

        for recolor in LIGHT_ACCESSORY_RECOLOR {
            let light_color = hex_to_color(recolor.light).expect("valid light accessory hex");
            let dark_color = hex_to_color(recolor.dark).expect("valid dark accessory hex");

            assert!(
                contrast_ratio(dark_color, Color::WHITE) < 4.5,
                "{} is the canonical dark-surface accessory and must need adaptation",
                recolor.dark
            );

            for (surface_name, surface) in
                [("#FFFFFF", Color::WHITE), ("panel_bg", tokens.panel_bg)]
            {
                let ratio = contrast_ratio(light_color, surface);
                assert!(
                    ratio >= 4.5,
                    "{} on {surface_name} has contrast {ratio:.2}, expected >= 4.5",
                    recolor.light
                );
            }
        }
    }
}
