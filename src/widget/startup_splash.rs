//! Native startup splash experience: truthful five-stage status, progress
//! damping, motion preference gating, and the lightweight underwater sonar /
//! liquidity wave canvas behind the transparent FlowDepth symbol.

use std::f32::consts::{PI, TAU};

use data::MotionPreference;
use iced::{
    Alignment, Color, Element, Length, Point, Rectangle, Size, Theme,
    widget::{Stack, canvas, column, container, row, space, text},
};

use crate::style::{
    self, UiTokens,
    brand::{self, BrandMarkVariant, StartupMarkAnimation},
};

const PROGRESS_WIDTH: f32 = 474.0;
const PROGRESS_BAR_HEIGHT: f32 = 4.5;
const PROGRESS_SLOT_HEIGHT: f32 = 10.0;
const TOP_SHIFT: f32 = 26.0;
const MARK_HEIGHT: f32 = brand::STARTUP_MARK_HEIGHT;
const MARK_TO_WORDMARK_GAP: f32 = 34.0;
const WORDMARK_SLOT_HEIGHT: f32 = 34.0;
const WORDMARK_FONT_SIZE: f32 = 28.0;
const WORDMARK_TO_TAGLINE_GAP: f32 = 4.0;
const TAGLINE_SLOT_HEIGHT: f32 = 20.0;
const TAGLINE_FONT_SIZE: f32 = 13.5;
const TAGLINE_TO_PROGRESS_GAP: f32 = 37.0;
const PROGRESS_TO_STATUS_GAP: f32 = 5.0;
const STATUS_SLOT_HEIGHT: f32 = 17.0;
const STATUS_FONT_SIZE: f32 = 12.5;
const CONTENT_HEIGHT: f32 = TOP_SHIFT
    + MARK_HEIGHT
    + MARK_TO_WORDMARK_GAP
    + WORDMARK_SLOT_HEIGHT
    + WORDMARK_TO_TAGLINE_GAP
    + TAGLINE_SLOT_HEIGHT
    + TAGLINE_TO_PROGRESS_GAP
    + PROGRESS_SLOT_HEIGHT
    + PROGRESS_TO_STATUS_GAP
    + STATUS_SLOT_HEIGHT;

const PROGRESS_SMOOTHING_RATE: f32 = 9.0;
const TEXT_REVEAL_SECS: f32 = 0.4;
const SHIMMER_PERIOD_SECS: f32 = 3.6;
const RING_CYCLE_SECS: f32 = 3.2;
const RING_COUNT: usize = 3;
const RING_MIN_RADIUS: f32 = 42.0;
const RING_MAX_RADIUS: f32 = 84.0;
const WAVE_SEGMENTS: usize = 56;

/// The five truthful startup phases, mapped from live initialization state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartupStage {
    LoadingMetadata,
    ResolvingSources,
    ConnectingStreams,
    LoadingInitialData,
    OpeningWorkspace,
}

impl StartupStage {
    pub const TOTAL: u8 = 5;

    pub fn step(self) -> u8 {
        match self {
            Self::LoadingMetadata => 1,
            Self::ResolvingSources => 2,
            Self::ConnectingStreams => 3,
            Self::LoadingInitialData => 4,
            Self::OpeningWorkspace => 5,
        }
    }
}

/// Text and progress shown for the current startup snapshot.
#[derive(Debug, Clone, PartialEq)]
pub struct StartupViewState {
    pub stage: StartupStage,
    pub progress: f32,
    pub detail: String,
}

impl StartupViewState {
    pub fn counter(&self) -> String {
        format!("{} / {}", self.stage.step(), StartupStage::TOTAL)
    }
}

/// Truthful snapshot of the startup dependencies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StartupProgressSnapshot {
    pub metadata_loading: bool,
    pub metadata_loaded: usize,
    pub metadata_total: usize,
    pub unresolved_streams: usize,
    pub initializing_panes: usize,
    pub loading_panes: usize,
    pub loading_gex: usize,
    pub pane_count: usize,
    pub connectivity_online: bool,
    pub connected_streams: usize,
    pub expected_streams: usize,
}

impl StartupProgressSnapshot {
    /// True when the workspace is fully prepared to show.
    ///
    /// Every guard is synchronous with the state transition that clears it:
    /// metadata completion leaves saved panes `Waiting` with placeholder
    /// content until later ticks resolve streams and initialize charts, so the
    /// snapshot cannot flip to ready between metadata completion and chart
    /// initialization.
    pub fn dependencies_ready(&self) -> bool {
        !self.metadata_loading
            && self.unresolved_streams == 0
            && self.initializing_panes == 0
            && self.loading_panes == 0
            && self.loading_gex == 0
            && self.connectivity_online
    }

    /// Maps live state to the five truthful startup stages.
    pub fn view_state(&self) -> StartupViewState {
        if self.metadata_loading {
            let loaded = self.metadata_loaded.min(self.metadata_total);
            let ratio = if self.metadata_total == 0 {
                0.0
            } else {
                loaded as f32 / self.metadata_total as f32
            };
            return StartupViewState {
                stage: StartupStage::LoadingMetadata,
                progress: 0.06 + ratio * 0.14,
                detail: if self.metadata_total == 0 {
                    "Loading market metadata…".to_string()
                } else {
                    format!(
                        "Loading market metadata ({loaded}/{})…",
                        self.metadata_total
                    )
                },
            };
        }
        if self.unresolved_streams > 0 {
            return StartupViewState {
                stage: StartupStage::ResolvingSources,
                progress: 0.28,
                detail: format!(
                    "Resolving data sources for {} chart{}…",
                    self.unresolved_streams,
                    plural(self.unresolved_streams)
                ),
            };
        }
        if self.initializing_panes > 0 {
            return StartupViewState {
                stage: StartupStage::ResolvingSources,
                progress: 0.36,
                detail: format!(
                    "Preparing {} chart{}…",
                    self.initializing_panes,
                    plural(self.initializing_panes)
                ),
            };
        }
        if !self.connectivity_online {
            let ratio = if self.expected_streams == 0 {
                0.0
            } else {
                (self.connected_streams as f32 / self.expected_streams as f32).clamp(0.0, 1.0)
            };
            return StartupViewState {
                stage: StartupStage::ConnectingStreams,
                progress: 0.48 + ratio * 0.14,
                detail: if self.expected_streams == 0 {
                    "Starting market services…".to_string()
                } else {
                    format!(
                        "Connecting market streams ({}/{})…",
                        self.connected_streams.min(self.expected_streams),
                        self.expected_streams
                    )
                },
            };
        }
        if self.loading_panes > 0 {
            return StartupViewState {
                stage: StartupStage::LoadingInitialData,
                progress: 0.76,
                detail: format!(
                    "Loading initial chart data for {} pane{}…",
                    self.loading_panes,
                    plural(self.loading_panes)
                ),
            };
        }
        if self.loading_gex > 0 {
            return StartupViewState {
                stage: StartupStage::LoadingInitialData,
                progress: 0.84,
                detail: "Loading options and GEX data…".to_string(),
            };
        }
        StartupViewState {
            stage: StartupStage::OpeningWorkspace,
            progress: 0.96,
            detail: if self.pane_count == 0 {
                "Preparing workspace…".to_string()
            } else {
                "Opening workspace…".to_string()
            },
        }
    }
}

fn plural(count: usize) -> &'static str {
    if count == 1 { "" } else { "s" }
}

/// Smooths a visual progress value toward a truthful target without ever
/// exceeding it. A regressing target snaps down so the bar never overstates
/// progress.
pub fn smooth_progress(current: f32, target: f32, dt_secs: f32) -> f32 {
    let current = if current.is_finite() {
        current.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let target = if target.is_finite() {
        target.clamp(0.0, 1.0)
    } else {
        0.0
    };
    if target <= current {
        return target;
    }
    if !dt_secs.is_finite() || dt_secs <= 0.0 {
        return current;
    }
    let alpha = 1.0 - (-(dt_secs.min(0.25) * PROGRESS_SMOOTHING_RATE)).exp();
    (current + (target - current) * alpha).clamp(current, target)
}

/// Effective visual style for the splash, derived from startup activity,
/// motion preference, and window visibility.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartupSplashStyle {
    Animated,
    StaticFramed,
    Static,
}

pub fn startup_splash_style(
    active: bool,
    preference: MotionPreference,
    window_visible: bool,
) -> StartupSplashStyle {
    if !active || !window_visible {
        return StartupSplashStyle::Static;
    }
    match preference {
        MotionPreference::Standard => StartupSplashStyle::Animated,
        MotionPreference::Reduced => StartupSplashStyle::StaticFramed,
        MotionPreference::Disabled => StartupSplashStyle::Static,
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum StartupSplashMotion {
    Animated { elapsed_secs: f32 },
    StaticFramed,
    Static,
}

impl StartupSplashMotion {
    fn elapsed(self) -> Option<f32> {
        match self {
            Self::Animated { elapsed_secs } => Some(if elapsed_secs.is_finite() {
                elapsed_secs.max(0.0)
            } else {
                0.0
            }),
            Self::StaticFramed | Self::Static => None,
        }
    }
}

/// Eased left-to-right mark draw-in progress over `DURATION_STARTUP_MS`.
pub fn eased_reveal(elapsed_secs: f32) -> f32 {
    let elapsed = if elapsed_secs.is_finite() {
        elapsed_secs.max(0.0)
    } else {
        0.0
    };
    let duration_secs = style::motion::DURATION_STARTUP_MS as f32 / 1000.0;
    let t = (elapsed / duration_secs).clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

/// Non-blocking wordmark/tagline fade-in alpha over `TEXT_REVEAL_SECS`.
pub fn text_reveal_alpha(elapsed_secs: f32) -> f32 {
    let elapsed = if elapsed_secs.is_finite() {
        elapsed_secs.max(0.0)
    } else {
        0.0
    };
    let t = (elapsed / TEXT_REVEAL_SECS).clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(2)
}

fn shimmer_phase(elapsed_secs: f32) -> f32 {
    let duration_secs = style::motion::DURATION_STARTUP_MS as f32 / 1000.0;
    let breathing = (elapsed_secs - duration_secs).max(0.0);
    breathing * TAU / SHIMMER_PERIOD_SECS
}

fn edge_envelope(t: f32) -> f32 {
    let t = if t.is_finite() {
        t.clamp(0.0, 1.0)
    } else {
        0.0
    };
    (PI * t).sin().max(0.0).powf(1.5)
}

/// Renders the startup splash: one continuous `tokens.app_bg` surface with the
/// native underwater canvas behind the centered brand composition.
pub fn view<M: 'static>(
    state: StartupViewState,
    visual_progress: f32,
    motion: StartupSplashMotion,
    variant: BrandMarkVariant,
) -> Element<'static, M> {
    let elapsed = motion.elapsed();
    let text_alpha = elapsed.map_or(1.0, text_reveal_alpha).clamp(0.0, 1.0);
    let progress = if visual_progress.is_finite() {
        visual_progress.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let counter = state.counter();
    let detail = state.detail;

    let mark = brand::startup_brand_mark::<M>(
        MARK_HEIGHT,
        variant,
        elapsed.map(|elapsed| StartupMarkAnimation {
            reveal: eased_reveal(elapsed),
            shimmer: shimmer_phase(elapsed),
        }),
    );

    let mark_slot = container(mark)
        .width(Length::Fill)
        .height(Length::Fixed(MARK_HEIGHT))
        .align_x(Alignment::Center)
        .align_y(Alignment::Center);

    let wordmark = container(
        text(brand::BRAND_WORDMARK_UPPER)
            .font(style::UI_FONT_SEMIBOLD)
            .size(WORDMARK_FONT_SIZE)
            .line_height(iced::Pixels(WORDMARK_SLOT_HEIGHT))
            .style(move |theme: &Theme| iced::widget::text::Style {
                color: Some(
                    UiTokens::from_theme(theme)
                        .text_primary
                        .scale_alpha(text_alpha),
                ),
            }),
    )
    .width(Length::Fill)
    .height(Length::Fixed(WORDMARK_SLOT_HEIGHT))
    .align_x(Alignment::Center)
    .align_y(Alignment::Center);

    let tagline = container(
        text(brand::BRAND_TAGLINE)
            .font(style::UI_FONT)
            .size(TAGLINE_FONT_SIZE)
            .line_height(iced::Pixels(TAGLINE_SLOT_HEIGHT))
            .style(move |theme: &Theme| iced::widget::text::Style {
                color: Some(
                    UiTokens::from_theme(theme)
                        .text_secondary
                        .scale_alpha(text_alpha),
                ),
            }),
    )
    .width(Length::Fill)
    .height(Length::Fixed(TAGLINE_SLOT_HEIGHT))
    .align_x(Alignment::Center)
    .align_y(Alignment::Center);

    let progress_bar = canvas(StartupProgressCanvas {
        progress,
        glow: elapsed.is_some(),
    })
    .width(Length::Fixed(PROGRESS_WIDTH))
    .height(Length::Fixed(PROGRESS_SLOT_HEIGHT));

    let status_row = row![
        text(detail)
            .font(style::UI_FONT)
            .size(STATUS_FONT_SIZE)
            .line_height(iced::Pixels(16.0))
            .style(style::secondary_text),
        space::horizontal(),
        text(counter)
            .font(style::AZERET_MONO)
            .size(STATUS_FONT_SIZE)
            .line_height(iced::Pixels(16.0))
            .style(style::secondary_text),
    ]
    .width(Length::Fixed(PROGRESS_WIDTH))
    .height(Length::Fixed(STATUS_SLOT_HEIGHT))
    .align_y(Alignment::Center)
    .spacing(12.0);

    let composition = column![
        space::vertical().height(Length::Fixed(TOP_SHIFT)),
        mark_slot,
        space::vertical().height(Length::Fixed(MARK_TO_WORDMARK_GAP)),
        wordmark,
        space::vertical().height(Length::Fixed(WORDMARK_TO_TAGLINE_GAP)),
        tagline,
        space::vertical().height(Length::Fixed(TAGLINE_TO_PROGRESS_GAP)),
        progress_bar,
        space::vertical().height(Length::Fixed(PROGRESS_TO_STATUS_GAP)),
        status_row,
    ]
    .width(Length::Fixed(PROGRESS_WIDTH))
    .spacing(0.0)
    .align_x(Alignment::Center);

    let foreground = container(composition)
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(Alignment::Center)
        .align_y(Alignment::Center);

    let content: Element<'static, M> = if matches!(motion, StartupSplashMotion::Static) {
        foreground.into()
    } else {
        let backdrop = canvas(SplashBackdropCanvas { elapsed })
            .width(Length::Fill)
            .height(Length::Fill);
        Stack::new().push(backdrop).push(foreground).into()
    };

    container(content)
        .width(Length::Fill)
        .height(Length::Fill)
        .style(style::startup_surface)
        .into()
}

fn mark_center(bounds: Rectangle) -> Point {
    let top = ((bounds.height - CONTENT_HEIGHT) / 2.0).max(0.0);
    Point::new(bounds.width / 2.0, top + TOP_SHIFT + MARK_HEIGHT / 2.0)
}

#[derive(Clone, Copy)]
struct SplashPalette {
    accent: Color,
    tide: Color,
}

struct SplashBackdropCanvas {
    elapsed: Option<f32>,
}

impl<Message> canvas::Program<Message> for SplashBackdropCanvas {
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
        let tokens = UiTokens::from_theme(theme);
        let palette = SplashPalette {
            accent: tokens.accent,
            tide: if theme.to_string() == "FlowDepth Obsidian" {
                Color::from_rgb8(0x23, 0x8F, 0x95)
            } else {
                tokens.text_secondary
            },
        };
        let center = mark_center(bounds);

        draw_bloom(&mut frame, center, &palette, self.elapsed);
        draw_sonar_rings(&mut frame, center, &palette, self.elapsed);
        draw_wave_ribbons(&mut frame, bounds, center, &palette, self.elapsed);
        if let Some(elapsed) = self.elapsed {
            draw_motes(&mut frame, center, &palette, elapsed);
        }

        vec![frame.into_geometry()]
    }
}

fn draw_bloom(
    frame: &mut canvas::Frame,
    center: Point,
    palette: &SplashPalette,
    elapsed: Option<f32>,
) {
    const BLOOM_RADIUS: f32 = 112.0;
    const BLOOM_LAYERS: usize = 24;
    const BLOOM_MAX_ALPHA: f32 = 0.05;

    let breath = elapsed.map_or(0.0, |elapsed| (elapsed * TAU / 4.0).sin());
    let radius = BLOOM_RADIUS * (1.0 + 0.03 * breath);
    let alpha_scale = 1.0 + 0.08 * breath;

    // Draw from the outside in, adding the differences of a smooth radial
    // falloff `(1 - u^2)^2` so the stacked fills read as one soft gradient
    // without visible concentric bands.
    let mut previous = 0.0;
    for layer in 1..=BLOOM_LAYERS {
        let u = 1.0 - layer as f32 / BLOOM_LAYERS as f32;
        let current = (1.0 - u * u).clamp(0.0, 1.0).powi(2);
        let alpha = (current - previous).max(0.0) * BLOOM_MAX_ALPHA * alpha_scale;
        previous = current;
        let layer_radius = radius * u;
        if alpha <= 0.0001 || layer_radius <= 0.5 {
            continue;
        }
        let path = canvas::Path::circle(center, layer_radius);
        frame.fill(&path, palette.accent.scale_alpha(alpha.clamp(0.0, 1.0)));
    }
}

fn draw_sonar_rings(
    frame: &mut canvas::Frame,
    center: Point,
    palette: &SplashPalette,
    elapsed: Option<f32>,
) {
    match elapsed {
        Some(elapsed) => {
            for index in 0..RING_COUNT {
                let local = (elapsed / RING_CYCLE_SECS + index as f32 / RING_COUNT as f32).fract();
                let radius = RING_MIN_RADIUS + (RING_MAX_RADIUS - RING_MIN_RADIUS) * local;
                let fade_in = (local / 0.18).clamp(0.0, 1.0);
                let fade_out = (1.0 - local).clamp(0.0, 1.0).powf(1.6);
                let alpha = 0.12 * fade_in * fade_out;
                if alpha <= 0.002 {
                    continue;
                }
                let path = canvas::Path::circle(center, radius);
                frame.stroke(
                    &path,
                    canvas::Stroke::default()
                        .with_color(palette.accent.scale_alpha(alpha))
                        .with_width(1.0),
                );
            }
        }
        None => {
            for (radius, alpha) in [(50.0, 0.09), (66.0, 0.055), (82.0, 0.03)] {
                let path = canvas::Path::circle(center, radius);
                frame.stroke(
                    &path,
                    canvas::Stroke::default()
                        .with_color(palette.accent.scale_alpha(alpha))
                        .with_width(1.0),
                );
            }
        }
    }
}

#[derive(Clone, Copy)]
enum WaveColor {
    Primary,
    Secondary,
}

struct WaveSpec {
    y_offset: f32,
    amplitude: f32,
    secondary_amplitude: f32,
    cycles: f32,
    phase_offset: f32,
    drift_speed: f32,
    color: WaveColor,
    glow: bool,
    core_width: f32,
    core_alpha: f32,
}

const WAVE_RIBBONS: [WaveSpec; 3] = [
    WaveSpec {
        y_offset: -2.0,
        amplitude: 25.0,
        secondary_amplitude: 6.0,
        cycles: 1.0,
        phase_offset: 0.4,
        drift_speed: 0.45,
        color: WaveColor::Primary,
        glow: true,
        core_width: 1.3,
        core_alpha: 0.68,
    },
    WaveSpec {
        y_offset: 12.0,
        amplitude: 20.0,
        secondary_amplitude: 5.0,
        cycles: 0.85,
        phase_offset: 2.4,
        drift_speed: 0.35,
        color: WaveColor::Secondary,
        glow: true,
        core_width: 1.1,
        core_alpha: 0.42,
    },
    WaveSpec {
        y_offset: 24.0,
        amplitude: 13.0,
        secondary_amplitude: 3.5,
        cycles: 0.78,
        phase_offset: 4.1,
        drift_speed: 0.28,
        color: WaveColor::Primary,
        glow: false,
        core_width: 0.85,
        core_alpha: 0.22,
    },
];

fn draw_wave_ribbons(
    frame: &mut canvas::Frame,
    bounds: Rectangle,
    center: Point,
    palette: &SplashPalette,
    elapsed: Option<f32>,
) {
    let elapsed = elapsed.unwrap_or(0.0);
    for spec in &WAVE_RIBBONS {
        let points = wave_points(bounds, center.y + spec.y_offset, spec, elapsed);
        let color = match spec.color {
            WaveColor::Primary => palette.accent,
            WaveColor::Secondary => palette.tide,
        };
        if spec.glow {
            stroke_wave_segments(
                frame,
                &points,
                center,
                color,
                spec.core_width + 5.0,
                spec.core_alpha * 0.08,
            );
            stroke_wave_segments(
                frame,
                &points,
                center,
                color,
                spec.core_width + 2.5,
                spec.core_alpha * 0.18,
            );
        }
        stroke_wave_segments(
            frame,
            &points,
            center,
            color,
            spec.core_width,
            spec.core_alpha,
        );
    }
}

fn wave_points(bounds: Rectangle, base_y: f32, spec: &WaveSpec, elapsed: f32) -> Vec<Point> {
    let width = bounds.width.max(1.0);
    let phase = spec.phase_offset + elapsed * spec.drift_speed;
    let mut points = Vec::with_capacity(WAVE_SEGMENTS + 1);
    for index in 0..=WAVE_SEGMENTS {
        let t = index as f32 / WAVE_SEGMENTS as f32;
        let x = t * width;
        let y = base_y
            + spec.amplitude * (TAU * spec.cycles * t + phase).sin()
            + spec.secondary_amplitude
                * (TAU * (spec.cycles * 2.0 + 0.25) * t - phase * 1.35).sin();
        points.push(Point::new(x, y));
    }
    points
}

fn stroke_wave_segments(
    frame: &mut canvas::Frame,
    points: &[Point],
    center: Point,
    color: Color,
    width: f32,
    alpha: f32,
) {
    if alpha <= 0.001 || points.len() < 2 {
        return;
    }
    for (index, pair) in points.windows(2).enumerate() {
        let t_mid = (index as f32 + 0.5) / (points.len() - 1) as f32;
        let mid = Point::new((pair[0].x + pair[1].x) * 0.5, (pair[0].y + pair[1].y) * 0.5);
        let dist = (mid.x - center.x).hypot(mid.y - center.y);
        let u = ((dist - 44.0) / (112.0 - 44.0)).clamp(0.0, 1.0);
        let center_mask = 0.06 + 0.94 * (u * u * (3.0 - 2.0 * u));
        let segment_alpha = (alpha * edge_envelope(t_mid) * center_mask).clamp(0.0, 1.0);
        if segment_alpha <= 0.001 {
            continue;
        }
        let start = pair[0];
        let end = pair[1];
        let path = canvas::Path::new(|builder| {
            builder.move_to(start);
            builder.line_to(end);
        });
        frame.stroke(
            &path,
            canvas::Stroke::default()
                .with_color(color.scale_alpha(segment_alpha))
                .with_width(width.max(0.5)),
        );
    }
}

struct Mote {
    x: f32,
    y: f32,
    radius: f32,
    phase: f32,
}

const MOTES: [Mote; 6] = [
    Mote {
        x: -212.0,
        y: -32.0,
        radius: 1.7,
        phase: 0.3,
    },
    Mote {
        x: -118.0,
        y: 39.0,
        radius: 1.9,
        phase: 1.7,
    },
    Mote {
        x: 152.0,
        y: -44.0,
        radius: 1.6,
        phase: 2.9,
    },
    Mote {
        x: 226.0,
        y: 23.0,
        radius: 1.5,
        phase: 4.1,
    },
    Mote {
        x: 74.0,
        y: 55.0,
        radius: 1.8,
        phase: 5.3,
    },
    Mote {
        x: -61.0,
        y: -57.0,
        radius: 1.5,
        phase: 0.9,
    },
];

fn draw_motes(frame: &mut canvas::Frame, center: Point, palette: &SplashPalette, elapsed: f32) {
    for mote in MOTES {
        let drift_x = (elapsed * (0.16 + mote.phase * 0.01) + mote.phase).sin() * 8.0;
        let drift_y = (elapsed * 0.13 + mote.phase * 1.3).cos() * 5.0;
        let pulse = 0.5 + 0.5 * (elapsed * 0.65 + mote.phase).sin();
        let alpha = (0.20 + 0.10 * pulse).clamp(0.0, 0.35);
        let path = canvas::Path::circle(
            Point::new(center.x + mote.x + drift_x, center.y + mote.y + drift_y),
            mote.radius,
        );
        frame.fill(&path, palette.accent.scale_alpha(alpha));
    }
}

struct StartupProgressCanvas {
    progress: f32,
    glow: bool,
}

impl<Message> canvas::Program<Message> for StartupProgressCanvas {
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
        let tokens = UiTokens::from_theme(theme);
        let track_width = bounds.width.max(1.0);
        let bar_height = PROGRESS_BAR_HEIGHT;
        let bar_y = (bounds.height - bar_height) / 2.0;

        let track = canvas::Path::rounded_rectangle(
            Point::new(0.0, bar_y),
            Size::new(track_width, bar_height),
            (bar_height / 2.0).into(),
        );
        frame.fill(&track, tokens.elevated_bg);

        let progress = if self.progress.is_finite() {
            self.progress.clamp(0.0, 1.0)
        } else {
            0.0
        };
        if progress <= 0.0 {
            return vec![frame.into_geometry()];
        }

        let fill_width = (track_width * progress).max(0.5);
        if self.glow {
            let glow_height = bar_height + 3.0;
            let glow_y = (bounds.height - glow_height) / 2.0;
            let glow = canvas::Path::rounded_rectangle(
                Point::new(0.0, glow_y),
                Size::new(fill_width, glow_height),
                (glow_height / 2.0).into(),
            );
            frame.fill(&glow, tokens.accent.scale_alpha(0.16));
        }

        let radius = fill_width.min(bar_height) / 2.0;
        let fill = canvas::Path::rounded_rectangle(
            Point::new(0.0, bar_y),
            Size::new(fill_width, bar_height),
            radius.into(),
        );
        frame.fill(&fill, tokens.accent);

        vec![frame.into_geometry()]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot() -> StartupProgressSnapshot {
        StartupProgressSnapshot {
            metadata_loading: false,
            metadata_loaded: 0,
            metadata_total: 0,
            unresolved_streams: 0,
            initializing_panes: 0,
            loading_panes: 0,
            loading_gex: 0,
            pane_count: 1,
            connectivity_online: true,
            connected_streams: 0,
            expected_streams: 0,
        }
    }

    #[test]
    fn progress_snapshot_maps_truthful_five_stages() {
        let mut state = snapshot();
        state.metadata_loading = true;
        state.metadata_loaded = 1;
        state.metadata_total = 4;
        let view = state.view_state();
        assert_eq!(view.stage, StartupStage::LoadingMetadata);
        assert_eq!(view.stage.step(), 1);
        assert_eq!(view.counter(), "1 / 5");
        assert_eq!(view.detail, "Loading market metadata (1/4)…");
        assert!((0.06..=0.20).contains(&view.progress));
        let metadata_progress = view.progress;

        state = snapshot();
        state.unresolved_streams = 2;
        let view = state.view_state();
        assert_eq!(view.stage, StartupStage::ResolvingSources);
        assert_eq!(view.counter(), "2 / 5");
        assert_eq!(view.detail, "Resolving data sources for 2 charts…");
        let unresolved_progress = view.progress;

        state = snapshot();
        state.initializing_panes = 1;
        let view = state.view_state();
        assert_eq!(view.stage, StartupStage::ResolvingSources);
        assert_eq!(view.detail, "Preparing 1 chart…");
        let preparing_progress = view.progress;

        state = snapshot();
        state.connectivity_online = false;
        let view = state.view_state();
        assert_eq!(view.stage, StartupStage::ConnectingStreams);
        assert_eq!(view.counter(), "3 / 5");
        assert_eq!(view.detail, "Starting market services…");
        let starting_progress = view.progress;

        state.expected_streams = 12;
        state.connected_streams = 8;
        let view = state.view_state();
        assert_eq!(view.detail, "Connecting market streams (8/12)…");
        let connecting_progress = view.progress;

        state = snapshot();
        state.loading_panes = 1;
        let view = state.view_state();
        assert_eq!(view.stage, StartupStage::LoadingInitialData);
        assert_eq!(view.counter(), "4 / 5");
        assert_eq!(view.detail, "Loading initial chart data for 1 pane…");
        let loading_progress = view.progress;

        state = snapshot();
        state.loading_gex = 1;
        let view = state.view_state();
        assert_eq!(view.stage, StartupStage::LoadingInitialData);
        assert_eq!(view.detail, "Loading options and GEX data…");
        let gex_progress = view.progress;

        state = snapshot();
        state.pane_count = 0;
        let view = state.view_state();
        assert_eq!(view.stage, StartupStage::OpeningWorkspace);
        assert_eq!(view.counter(), "5 / 5");
        assert_eq!(view.detail, "Preparing workspace…");
        let preparing_workspace = view.progress;

        state.pane_count = 2;
        let view = state.view_state();
        assert_eq!(view.detail, "Opening workspace…");
        assert!(view.progress < 1.0);

        let ordered = [
            metadata_progress,
            unresolved_progress,
            preparing_progress,
            starting_progress,
            connecting_progress,
            loading_progress,
            gex_progress,
            preparing_workspace,
        ];
        for pair in ordered.windows(2) {
            assert!(pair[0] < pair[1], "{pair:?} must increase truthfully");
        }
    }

    #[test]
    fn readiness_does_not_flap_between_metadata_streams_and_chart_init() {
        let mut state = snapshot();
        state.metadata_loading = false;
        state.unresolved_streams = 2;
        state.initializing_panes = 2;
        state.connectivity_online = false;
        assert!(!state.dependencies_ready());

        // Streams resolved, but saved panes still have placeholder content.
        state.unresolved_streams = 0;
        assert!(!state.dependencies_ready());
        assert_eq!(state.view_state().stage, StartupStage::ResolvingSources);

        // Chart initialized, initial data still loading.
        state.initializing_panes = 0;
        state.loading_panes = 1;
        state.connectivity_online = true;
        assert!(!state.dependencies_ready());
        assert_eq!(state.view_state().stage, StartupStage::LoadingInitialData);

        state.loading_panes = 0;
        state.loading_gex = 1;
        assert!(!state.dependencies_ready());
        assert_eq!(state.view_state().stage, StartupStage::LoadingInitialData);

        state.loading_gex = 0;
        assert!(state.dependencies_ready());
        state.connectivity_online = false;
        assert!(!state.dependencies_ready());
    }

    #[test]
    fn progress_smoothing_is_monotonic_and_never_exceeds_target() {
        let first = smooth_progress(0.0, 0.5, 0.016);
        assert!(first > 0.0 && first < 0.5);
        let second = smooth_progress(first, 0.5, 0.016);
        assert!(second > first && second < 0.5);
        let mut current = second;
        for _ in 0..200 {
            current = smooth_progress(current, 0.5, 0.016);
        }
        assert!(current <= 0.5 && (0.5 - current) < 0.001);

        assert_eq!(smooth_progress(current, 0.2, 0.016), 0.2);
        assert_eq!(smooth_progress(0.1, 0.5, 0.0), 0.1);
        assert_eq!(smooth_progress(0.1, 0.5, f32::NAN), 0.1);
        assert_eq!(smooth_progress(0.1, f32::NAN, 0.016), 0.0);
        let from_nan = smooth_progress(f32::NAN, 0.5, 0.016);
        assert!(from_nan > 0.0 && from_nan < 0.5);
    }

    #[test]
    fn splash_style_gates_motion_preference_and_window_visibility() {
        for preference in [
            MotionPreference::Standard,
            MotionPreference::Reduced,
            MotionPreference::Disabled,
        ] {
            assert_eq!(
                startup_splash_style(true, preference, false),
                StartupSplashStyle::Static
            );
            assert_eq!(
                startup_splash_style(false, preference, true),
                StartupSplashStyle::Static
            );
        }
        assert_eq!(
            startup_splash_style(true, MotionPreference::Standard, true),
            StartupSplashStyle::Animated
        );
        assert_eq!(
            startup_splash_style(true, MotionPreference::Reduced, true),
            StartupSplashStyle::StaticFramed
        );
        assert_eq!(
            startup_splash_style(true, MotionPreference::Disabled, true),
            StartupSplashStyle::Static
        );
    }

    #[test]
    fn reveal_text_alpha_and_wave_envelope_follow_timeline() {
        assert_eq!(eased_reveal(0.0), 0.0);
        assert!((eased_reveal(0.75) - 1.0).abs() < 0.0001);
        assert_eq!(eased_reveal(2.0), 1.0);
        let mid = eased_reveal(0.25);
        assert!(mid > 0.6 && mid < 0.8);

        assert_eq!(text_reveal_alpha(0.0), 0.0);
        assert!(text_reveal_alpha(0.25) > 0.0 && text_reveal_alpha(0.25) < 1.0);
        assert_eq!(text_reveal_alpha(0.4), 1.0);
        assert_eq!(text_reveal_alpha(1.5), 1.0);

        assert_eq!(edge_envelope(0.0), 0.0);
        assert!((edge_envelope(0.5) - 1.0).abs() < 0.0001);
        assert_eq!(edge_envelope(1.0), 0.0);

        assert_eq!(
            StartupSplashMotion::Animated {
                elapsed_secs: f32::NAN
            }
            .elapsed(),
            Some(0.0)
        );
        assert_eq!(StartupSplashMotion::StaticFramed.elapsed(), None);
        assert_eq!(StartupSplashMotion::Static.elapsed(), None);
    }
}
