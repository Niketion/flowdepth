use crate::{chart::gex, style};
use data::chart::gex::{
    DeriveMakerGammaFlow, GammaLiquidityRegime, GammaVegaRegime, GexFreshness, GexSignModel,
    GexStrike, IntrinsicStressLevel, ObservedGammaDirection, OiProxyAgreement,
};
use iced::{
    Alignment, Background, Border, Color, Element, Length, Point, Rectangle, Renderer, Size, Theme,
    mouse,
    widget::{
        button, canvas, column, container, mouse_area, responsive, row, rule, space, svg, text,
        tooltip,
    },
};
use std::sync::OnceLock;

static ZOOM_IN_SVG: OnceLock<svg::Handle> = OnceLock::new();
static ZOOM_OUT_SVG: OnceLock<svg::Handle> = OnceLock::new();
static INTRINSIC_PRESSURE_GAUGE_SVG: OnceLock<svg::Handle> = OnceLock::new();
static GAMMA_VEGA_GAUGE_SVG: OnceLock<svg::Handle> = OnceLock::new();
static OI_PROXY_AGREEMENT_GAUGE_SVG: OnceLock<svg::Handle> = OnceLock::new();
static LIQUIDITY_IMPACT_GAUGE_SVG: OnceLock<svg::Handle> = OnceLock::new();

#[derive(Clone, Copy)]
struct SvgAsset {
    cache: &'static OnceLock<svg::Handle>,
    bytes: &'static [u8],
}

impl SvgAsset {
    fn handle(self) -> svg::Handle {
        self.cache
            .get_or_init(|| svg::Handle::from_memory(self.bytes))
            .clone()
    }
}

const ZOOM_IN_ASSET: SvgAsset = SvgAsset {
    cache: &ZOOM_IN_SVG,
    bytes: include_bytes!("../../../assets/ui/zoom-in.svg"),
};
const ZOOM_OUT_ASSET: SvgAsset = SvgAsset {
    cache: &ZOOM_OUT_SVG,
    bytes: include_bytes!("../../../assets/ui/zoom-out.svg"),
};
const INTRINSIC_PRESSURE_GAUGE_ASSET: SvgAsset = SvgAsset {
    cache: &INTRINSIC_PRESSURE_GAUGE_SVG,
    bytes: include_bytes!("../../../assets/gex/intrinsic-pressure-gauge.svg"),
};
const GAMMA_VEGA_GAUGE_ASSET: SvgAsset = SvgAsset {
    cache: &GAMMA_VEGA_GAUGE_SVG,
    bytes: include_bytes!("../../../assets/gex/gamma-vega-gauge.svg"),
};
const OI_PROXY_AGREEMENT_GAUGE_ASSET: SvgAsset = SvgAsset {
    cache: &OI_PROXY_AGREEMENT_GAUGE_SVG,
    bytes: include_bytes!("../../../assets/gex/oi-proxy-agreement-gauge.svg"),
};
const LIQUIDITY_IMPACT_GAUGE_ASSET: SvgAsset = SvgAsset {
    cache: &LIQUIDITY_IMPACT_GAUGE_SVG,
    bytes: include_bytes!("../../../assets/gex/liquidity-impact-gauge.svg"),
};

pub fn view(chart: &gex::GexChart) -> Element<'_, gex::Message> {
    responsive(move |size| view_sized(chart, size)).into()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GexLayoutDensity {
    Full,
    Compact,
    Minimal,
}

impl GexLayoutDensity {
    fn for_width(width: f32) -> Self {
        if width >= 720.0 {
            Self::Full
        } else if width >= 520.0 {
            Self::Compact
        } else {
            Self::Minimal
        }
    }
}

const ANALYTICS_MIN_HEIGHT: f32 = 640.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct GexViewLayout {
    density: GexLayoutDensity,
    show_analytics: bool,
}

impl GexViewLayout {
    fn for_size(size: Size) -> Self {
        Self {
            density: GexLayoutDensity::for_width(size.width),
            show_analytics: size.height >= ANALYTICS_MIN_HEIGHT,
        }
    }
}

fn view_sized(chart: &gex::GexChart, size: Size) -> Element<'_, gex::Message> {
    let layout = GexViewLayout::for_size(size);
    let density = layout.density;
    let Some(snapshot) = chart.snapshot() else {
        let status_message = if matches!(
            chart.underlying(),
            exchange::options::OptionsUnderlying::Gld | exchange::options::OptionsUnderlying::Ndx
        ) && chart.liquidity_reference().is_none()
        {
            match chart.underlying() {
                exchange::options::OptionsUnderlying::Ndx => {
                    "Select an NQ/NAS100 liquidity market above to map the NDX option levels."
                }
                _ => "Select an XAU/XAUT liquidity market above to map the GLD option levels.",
            }
        } else if chart.freshness() == GexFreshness::Error {
            "GEX data unavailable."
        } else {
            "Waiting for GEX data..."
        };
        let status = text(status_message).style(style::secondary_text);
        let mut content = column![status]
            .spacing(style::spacing::MD)
            .align_x(Alignment::Center)
            .width(Length::Fill);
        if chart.quantwheel_quota().is_some() {
            content = content
                .push(container(quantwheel_quota_card(chart, density)).width(Length::Fixed(420.0)));
        }
        return iced::widget::center(content).into();
    };
    let visible = chart.visible_strikes();
    if visible.is_empty() {
        return iced::widget::center(
            text("No strikes in the configured range.").style(style::secondary_text),
        )
        .into();
    }

    let header = header_view(chart, snapshot);
    let table = canvas(GexProfileTable {
        snapshot,
        strikes: visible,
        density,
        config: chart.config(),
        cache: chart.profile_cache(),
    })
    .width(Length::Fill)
    .height(Length::Fill);
    let table = mouse_area(table)
        .on_double_click(gex::Message::AutoFit)
        .on_scroll(gex::Message::Scrolled)
        .on_press(gex::Message::DragStarted)
        .on_move(gex::Message::Dragged)
        .on_release(gex::Message::DragEnded)
        .interaction(if chart.is_dragging() {
            iced::mouse::Interaction::Grabbing
        } else {
            iced::mouse::Interaction::Grab
        });
    let padding = if density == GexLayoutDensity::Full {
        style::spacing::SM
    } else {
        style::spacing::XS
    };
    let mut content = column![header].spacing(style::spacing::XS).padding(padding);
    if layout.show_analytics {
        content = content.push(analytics_view(chart, snapshot, density));
    }
    content = content.push(table);
    content.push(summary_strip(chart, snapshot, visible)).into()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Semantic {
    Primary,
    Secondary,
    Success,
    Danger,
    Warning,
}

impl Semantic {
    fn color(self, tokens: &style::UiTokens) -> Color {
        match self {
            Self::Primary => tokens.accent,
            Self::Secondary => tokens.text_secondary,
            Self::Success => tokens.positive,
            Self::Danger => tokens.negative,
            Self::Warning => tokens.highlight,
        }
    }

    fn subtle(self, tokens: &style::UiTokens) -> Color {
        match self {
            Self::Primary => tokens.accent_subtle,
            Self::Secondary => tokens.elevated_bg,
            Self::Success => tokens.positive_subtle,
            Self::Danger => tokens.negative_subtle,
            Self::Warning => tokens.highlight_subtle,
        }
    }
}

#[derive(Clone, Copy)]
struct GaugeVisual {
    asset: SvgAsset,
    normalized: Option<f32>,
    muted: bool,
}

fn gauge_tint(tokens: &style::UiTokens) -> Color {
    tokens.text_muted
}

fn gauge_needle_color(tokens: &style::UiTokens, semantic: Semantic, muted: bool) -> Color {
    let base = match semantic {
        Semantic::Primary => tokens.accent,
        Semantic::Secondary => tokens.text_muted,
        Semantic::Success => tokens.positive,
        Semantic::Danger => tokens.negative,
        Semantic::Warning => tokens.highlight,
    };
    if muted { base.scale_alpha(0.42) } else { base }
}

fn card_style(theme: &Theme) -> container::Style {
    let tokens = style::UiTokens::from_theme(theme);
    container::Style {
        text_color: Some(tokens.text_primary),
        background: Some(Background::Color(tokens.panel_bg)),
        border: Border {
            color: tokens.border_default,
            width: 1.0,
            radius: style::radius::MD.into(),
        },
        ..Default::default()
    }
}

fn badge_container_style(tokens: &style::UiTokens, semantic: Semantic) -> container::Style {
    let color = semantic.color(tokens);
    let subtle = semantic.subtle(tokens);
    container::Style {
        text_color: Some(style::readable_text_on(subtle, color, 4.5)),
        background: Some(Background::Color(subtle)),
        border: Border {
            color: color.scale_alpha(0.55),
            width: 1.0,
            radius: style::radius::SM.into(),
        },
        ..Default::default()
    }
}

fn observed_flow_style(theme: &Theme) -> container::Style {
    let tokens = style::UiTokens::from_theme(theme);
    container::Style {
        text_color: Some(tokens.text_primary),
        background: Some(Background::Color(tokens.elevated_bg)),
        border: Border {
            color: tokens.highlight.scale_alpha(0.6),
            width: 1.0,
            radius: style::radius::MD.into(),
        },
        ..Default::default()
    }
}

fn info<'a>(methodology: String) -> Element<'a, gex::Message> {
    tooltip(
        text("ⓘ").size(style::text_size::TINY),
        container(text(methodology).size(style::text_size::SMALL).width(360))
            .padding(style::spacing::SM)
            .style(style::tooltip),
        tooltip::Position::Bottom,
    )
    .into()
}

fn gauge_view<'a>(
    gauge: GaugeVisual,
    semantic: Semantic,
    height: f32,
) -> Element<'a, gex::Message> {
    const GAUGE_ASPECT_RATIO: f32 = 180.0 / 108.0;

    responsive(move |available| -> Element<'a, gex::Message> {
        let width = (height * GAUGE_ASPECT_RATIO).min(available.width);
        let fitted_height = (width / GAUGE_ASPECT_RATIO).min(height);
        let base = svg(gauge.asset.handle())
            .width(width)
            .height(fitted_height)
            .opacity(if gauge.muted { 0.32_f32 } else { 0.88_f32 })
            .style(|theme: &Theme, _| svg::Style {
                color: Some(gauge_tint(&style::UiTokens::from_theme(theme))),
            });
        let needle = canvas(GaugeNeedle {
            normalized: gauge.normalized,
            semantic,
            muted: gauge.muted,
        })
        .width(width)
        .height(fitted_height);
        container(iced::widget::stack![base, needle])
            .width(Length::Fill)
            .height(height)
            .align_x(Alignment::Center)
            .align_y(Alignment::Center)
            .into()
    })
    .width(Length::Fill)
    .height(height)
    .into()
}

#[derive(Debug, Clone, Copy)]
struct GaugeNeedle {
    normalized: Option<f32>,
    semantic: Semantic,
    muted: bool,
}

impl canvas::Program<gex::Message> for GaugeNeedle {
    type State = ();

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &Renderer,
        theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let Some(normalized) = self.normalized else {
            return Vec::new();
        };
        let tokens = style::UiTokens::from_theme(theme);
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let scale = (bounds.width / 180.0).min(bounds.height / 108.0);
        let offset = Point::new(
            (bounds.width - 180.0 * scale) * 0.5,
            (bounds.height - 108.0 * scale) * 0.5,
        );
        let center = Point::new(offset.x + 90.0 * scale, offset.y + 84.0 * scale);
        let sweep = 210.0_f32.to_radians();
        let angle = 195.0_f32.to_radians() - sweep * normalized.clamp(0.0, 1.0);
        let tip = Point::new(
            center.x + 49.0 * scale * angle.cos(),
            center.y - 49.0 * scale * angle.sin(),
        );
        let color = gauge_needle_color(&tokens, self.semantic, self.muted);
        frame.stroke(
            &canvas::Path::line(center, tip),
            canvas::Stroke::default()
                .with_color(tokens.border_strong.scale_alpha(0.72))
                .with_width(4.2 * scale),
        );
        frame.stroke(
            &canvas::Path::line(center, tip),
            canvas::Stroke::default()
                .with_color(color)
                .with_width(2.4 * scale),
        );
        frame.fill(&canvas::Path::circle(center, 5.2 * scale), color);
        frame.fill(
            &canvas::Path::circle(center, 2.2 * scale),
            tokens.elevated_bg,
        );
        vec![frame.into_geometry()]
    }
}

fn analytics_section<'a>(
    title: &'static str,
    gauge: GaugeVisual,
    status: String,
    semantic: Semantic,
    primary: String,
    secondary: String,
    methodology: String,
    action: Option<gex::Message>,
    density: GexLayoutDensity,
) -> Element<'a, gex::Message> {
    let status_badge = container(
        text(status)
            .size(9)
            .wrapping(iced::widget::text::Wrapping::None)
            .style(move |theme: &Theme| {
                let tokens = style::UiTokens::from_theme(theme);
                iced::widget::text::Style {
                    color: Some(style::readable_text_on(
                        semantic.subtle(&tokens),
                        semantic.color(&tokens),
                        4.5,
                    )),
                }
            }),
    )
    .padding([style::spacing::XXS, style::spacing::XS])
    .style(move |theme: &Theme| {
        badge_container_style(&style::UiTokens::from_theme(theme), semantic)
    });
    let heading = row![
        text(title)
            .size(style::text_size::TINY)
            .width(Length::Fill)
            .wrapping(iced::widget::text::Wrapping::Word)
            .style(style::secondary_text),
        status_badge,
        info(methodology)
    ]
    .spacing(style::spacing::XS)
    .align_y(Alignment::Center);
    let primary_text = style::mono_text(primary)
        .size(style::text_size::SECTION)
        .width(Length::Fill)
        .wrapping(iced::widget::text::Wrapping::Word)
        .style(style::title_text);
    let primary: Element<_> = if let Some(message) = action {
        button(primary_text)
            .width(Length::Fill)
            .padding(0)
            .style(button::text)
            .on_press(message)
            .into()
    } else {
        primary_text.into()
    };
    let gauge_height = match density {
        GexLayoutDensity::Full => 42.0,
        GexLayoutDensity::Compact => 40.0,
        GexLayoutDensity::Minimal => 38.0,
    };
    let secondary = text(secondary)
        .size(9)
        .width(Length::Fill)
        .wrapping(iced::widget::text::Wrapping::Word)
        .style(style::muted_text);
    let content = column![
        heading,
        gauge_view(gauge, semantic, gauge_height),
        primary,
        secondary,
    ]
    .width(Length::Fill)
    .spacing(style::spacing::XXS);
    container(content)
        .width(Length::FillPortion(1))
        .padding([style::spacing::XS, style::spacing::SM])
        .clip(true)
        .into()
}

fn analytics_view<'a>(
    chart: &'a gex::GexChart,
    snapshot: &data::chart::gex::GexSnapshot,
    density: GexLayoutDensity,
) -> Element<'a, gex::Message> {
    let cfg = chart.config();
    let expiry = cfg.expiry_filter.to_string();
    let mut sections = Vec::new();
    let is_proxy = snapshot.proxy.is_some();
    if cfg.show_intrinsic_stress_panel && !is_proxy {
        let metrics = &snapshot.intrinsic_stress;
        let semantic = match metrics.level {
            IntrinsicStressLevel::Low => Semantic::Success,
            IntrinsicStressLevel::Mild => Semantic::Warning,
            IntrinsicStressLevel::Elevated | IntrinsicStressLevel::High => Semantic::Danger,
        };
        sections.push(analytics_section(
            "Intrinsic pressure",
            GaugeVisual {
                asset: INTRINSIC_PRESSURE_GAUGE_ASSET,
                normalized: Some(normalize_intrinsic_pressure(metrics.intrinsic_ratio)),
                muted: false,
            },
            match metrics.level {
                IntrinsicStressLevel::Low => "Low",
                IntrinsicStressLevel::Mild => "Moderate",
                IntrinsicStressLevel::Elevated => "Elevated",
                IntrinsicStressLevel::High => "High",
            }
            .into(),
            semantic,
            format_unsigned_exposure(metrics.gross_intrinsic_usd),
            format!(
                "{:.1}% OI ({} / {} ITM)",
                metrics.intrinsic_ratio * 100.0,
                metrics.itm_contracts, metrics.total_contracts
            ),
            format!(
                "Calculated from open interest and intrinsic option value.\n\
                 Formula: Σ max(±(spot − strike), 0) × OI underlying; ratio = gross intrinsic USD / Σ(OI underlying × spot).\n\
                 Units: USD and ratio. Expiry filter: {expiry}. Source: Deribit option chain.\n\
                 This is an OI-based exposure proxy, not observed dealer liability. Thresholds are model thresholds, not historical percentiles."
            ),
            None,
            density,
        ));
    }
    if cfg.show_gamma_vega_panel && !is_proxy {
        let metrics = &snapshot.gamma_vega;
        let semantic = match metrics.regime {
            GammaVegaRegime::VegaDominant => Semantic::Primary,
            GammaVegaRegime::Balanced => Semantic::Warning,
            GammaVegaRegime::GammaDominant => Semantic::Success,
            GammaVegaRegime::Unavailable => Semantic::Secondary,
        };
        let regime = match metrics.regime {
            GammaVegaRegime::VegaDominant => "Vega-led",
            GammaVegaRegime::Balanced => "Balanced",
            GammaVegaRegime::GammaDominant => "Gamma-led",
            GammaVegaRegime::Unavailable => "Pending",
        };
        sections.push(analytics_section(
            "Gamma vs Vega",
            GaugeVisual {
                asset: GAMMA_VEGA_GAUGE_ASSET,
                normalized: metrics.gamma_vega_ratio.map(normalize_gamma_vega),
                muted: metrics.gamma_vega_ratio.is_none(),
            },
            regime.into(),
            semantic,
            metrics
                .gamma_vega_ratio
                .map_or_else(|| "--".into(), format_ratio),
            format!(
                "Gamma {} / Vega {}",
                format_unsigned_exposure(metrics.gamma_shock_1pct_usd),
                format_unsigned_exposure(metrics.vega_shock_1vol_usd)
            ),
            format!(
                "Compares estimated USD exposure to a 1% spot move with exposure to a 1 vol-point IV move.\n\
                 Formula: gamma shock = absolute GEX for a 1% spot move; vega shock = Σ BS vega × OI underlying × 0.01; G/V = gamma / vega.\n\
                 Units: USD and ratio. Expiry filter: {expiry}. Source: Deribit option chain.\n\
                 Black-Scholes is a model estimate using mark IV and does not identify dealer positioning."
            ),
            None,
            density,
        ));
    }
    if cfg.show_gamma_liquidity_panel {
        sections.push(liquidity_card(chart, &expiry, density));
    }
    if is_proxy && chart.quantwheel_quota().is_some() {
        sections.push(quantwheel_quota_card(chart, density));
    }
    if !is_proxy {
        sections.push(agreement_card(chart, snapshot, &expiry, density));
    }
    if cfg.show_header_derive_flow && !is_proxy {
        sections.push(derive_flow_card(chart.derive_flow()));
    }
    cards_layout(sections, density)
}

fn quantwheel_quota_card(
    chart: &gex::GexChart,
    density: GexLayoutDensity,
) -> Element<'_, gex::Message> {
    let quota = chart
        .quantwheel_quota()
        .expect("quota card requires QuantWheel quota state");
    let used = quota.used();
    let remaining = quota.remaining;
    let exhausted = remaining == Some(0);
    let status = match remaining {
        Some(0) => "LIMIT REACHED".to_owned(),
        Some(value) => format!("{value} LEFT"),
        None => "USAGE UNKNOWN".to_owned(),
    };
    let countdown = if exhausted {
        let remaining_ms = quota.reset_at.saturating_diff(exchange::UnixMs::now());
        let estimate = if quota.reset_is_estimate {
            "estimated · 00:00 UTC"
        } else {
            "provider reset"
        };
        Some((format_countdown(remaining_ms), estimate))
    } else {
        None
    };

    let badge_label = if quota.authenticated {
        "SIGNED IN".to_owned()
    } else {
        format!("FREE · {}/DAY", quota.limit)
    };
    let info_text = if quota.authenticated {
        "QuantWheel requests use the authenticated session stored in the Windows keychain. Account allowance and remaining usage are shown only when reported by the provider.".to_owned()
    } else {
        "QuantWheel documents 5 anonymous results per feature per day. Usage comes from the provider's x-ratelimit-remaining response header. QuantWheel does not currently return a reset timestamp, so 00:00 UTC is shown as an estimate.".to_owned()
    };
    let badge = container(style::mono_text(badge_label).size(9))
        .padding([style::spacing::XXS, style::spacing::XS])
        .style(|theme: &Theme| {
            let tokens = style::UiTokens::from_theme(theme);
            container::Style {
                text_color: Some(tokens.text_on_accent),
                background: Some(Background::Color(tokens.accent)),
                border: Border {
                    color: tokens.accent,
                    width: 1.0,
                    radius: style::radius::SM.into(),
                },
                ..container::Style::default()
            }
        });
    let status = style::mono_text(status)
        .size(9)
        .style(move |theme: &Theme| {
            let tokens = style::UiTokens::from_theme(theme);
            iced::widget::text::Style {
                color: Some(if exhausted {
                    tokens.negative
                } else {
                    tokens.accent
                }),
            }
        });
    let heading = row![
        text("QuantWheel allowance")
            .size(style::text_size::TINY)
            .width(Length::Fill)
            .style(style::secondary_text),
        badge,
        status,
        info(info_text),
    ]
    .spacing(style::spacing::XS)
    .align_y(Alignment::Center);

    let mut meter = row![].spacing(style::spacing::XS).width(Length::Fill);
    if !quota.limit_is_estimate {
        for index in 0..quota.limit {
            let filled = used.is_some_and(|used| index < used);
            meter = meter.push(
                container(space::horizontal())
                    .height(6)
                    .width(Length::FillPortion(1))
                    .style(move |theme: &Theme| quota_segment_style(theme, filled, exhausted)),
            );
        }
    }

    let usage_value = if quota.authenticated && quota.limit_is_estimate {
        remaining
    } else {
        used
    }
    .map_or_else(|| "--".to_owned(), |value| value.to_string());
    let usage_label = if quota.authenticated && quota.limit_is_estimate {
        "account fetches remaining today"
    } else if quota.authenticated {
        "account fetches used today"
    } else {
        "anonymous fetches used today"
    };
    let mut usage = row![
        style::mono_text(usage_value)
            .size(26)
            .style(style::title_text)
    ]
    .spacing(style::spacing::XS);
    if !quota.limit_is_estimate {
        usage = usage.push(
            style::mono_text(format!("/ {}", quota.limit))
                .size(style::text_size::SECTION)
                .style(style::muted_text),
        );
    }
    let usage = usage
        .push(space::horizontal())
        .push(
            text(usage_label)
                .size(9)
                .style(style::secondary_text)
                .wrapping(iced::widget::text::Wrapping::None),
        )
        .align_y(Alignment::End);

    let mut content = column![heading, usage, meter]
        .spacing(style::spacing::SM)
        .width(Length::Fill);
    if let Some((countdown, estimate)) = countdown {
        content = content.push(
            container(
                row![
                    text("NEXT FETCH").size(9).style(style::muted_text),
                    space::horizontal(),
                    style::mono_text(countdown)
                        .size(style::text_size::SECTION)
                        .style(style::title_text),
                    text(estimate).size(9).style(style::muted_text),
                ]
                .spacing(style::spacing::SM)
                .align_y(Alignment::Center),
            )
            .padding([style::spacing::XS, style::spacing::SM])
            .style(|theme: &Theme| {
                let tokens = style::UiTokens::from_theme(theme);
                container::Style {
                    text_color: Some(tokens.text_primary),
                    background: Some(Background::Color(tokens.negative_subtle)),
                    border: Border {
                        color: tokens.negative.scale_alpha(0.5),
                        width: 1.0,
                        radius: style::radius::SM.into(),
                    },
                    ..container::Style::default()
                }
            }),
        );
    }

    let card_padding = match density {
        GexLayoutDensity::Full => [style::spacing::SM, style::spacing::MD],
        GexLayoutDensity::Compact | GexLayoutDensity::Minimal => {
            [style::spacing::XS, style::spacing::SM]
        }
    };
    container(content)
        .width(Length::FillPortion(1))
        .padding(card_padding)
        .style(move |theme: &Theme| quota_card_style(theme, exhausted))
        .into()
}

fn quota_segment_style(theme: &Theme, filled: bool, exhausted: bool) -> container::Style {
    let tokens = style::UiTokens::from_theme(theme);
    let color = if filled && exhausted {
        tokens.negative
    } else if filled {
        tokens.accent
    } else {
        tokens.border_subtle
    };
    container::Style {
        background: Some(Background::Color(color)),
        border: Border {
            radius: style::radius::XS.into(),
            ..Border::default()
        },
        ..container::Style::default()
    }
}

fn quota_card_style(theme: &Theme, exhausted: bool) -> container::Style {
    let tokens = style::UiTokens::from_theme(theme);
    container::Style {
        text_color: Some(tokens.text_primary),
        background: Some(Background::Color(tokens.elevated_bg)),
        border: Border {
            color: if exhausted {
                tokens.negative
            } else {
                tokens.border_default
            },
            width: 1.0,
            radius: style::radius::MD.into(),
        },
        ..container::Style::default()
    }
}

fn format_countdown(milliseconds: u64) -> String {
    let total_minutes = milliseconds.saturating_add(59_999) / 60_000;
    let hours = total_minutes / 60;
    let minutes = total_minutes % 60;
    if hours > 0 {
        format!("{hours}h {minutes:02}m")
    } else {
        format!("{minutes}m")
    }
}

fn agreement_card<'a>(
    chart: &gex::GexChart,
    snapshot: &data::chart::gex::GexSnapshot,
    expiry: &str,
    density: GexLayoutDensity,
) -> Element<'a, gex::Message> {
    let flow = chart.derive_flow();
    let agreement = data::chart::gex::oi_proxy_agreement(snapshot, flow);
    let window = flow.map(|flow| &flow.oi_proxy_comparison_30m);
    let deribit_bias = snapshot
        .net_gex_1pct
        .filter(|_| snapshot.absolute_gex_1pct > 0.0)
        .map(|net| (net / snapshot.absolute_gex_1pct).clamp(-1.0, 1.0));
    let alignment = match (agreement, deribit_bias, window) {
        (OiProxyAgreement::Agree | OiProxyAgreement::Diverge, Some(deribit), Some(derive)) => {
            Some((deribit * derive.imbalance).clamp(-1.0, 1.0))
        }
        _ => None,
    };
    let semantic = match agreement {
        OiProxyAgreement::Agree => Semantic::Success,
        OiProxyAgreement::Diverge => Semantic::Danger,
        OiProxyAgreement::Insufficient => Semantic::Secondary,
    };
    let primary = match (deribit_bias, window) {
        (Some(deribit), Some(derive)) => format!(
            "OI {:+.0}% / Flow {:+.0}%",
            deribit * 100.0,
            derive.imbalance * 100.0
        ),
        _ => "Waiting for aligned flow".into(),
    };
    let secondary = window.map_or_else(
        || format!("{expiry}: no Derive comparison data"),
        |window| {
            format!(
                "{} trades, {:.0}% matched, {}, {expiry}",
                window.trade_count,
                window.matched_deribit_gex_share * 100.0,
                window.quality
            )
        },
    );
    analytics_section(
        "OI proxy agreement (30m)",
        GaugeVisual {
            asset: OI_PROXY_AGREEMENT_GAUGE_ASSET,
            normalized: alignment.map(|score| ((score + 1.0) * 0.5) as f32),
            muted: alignment.is_none(),
        },
        agreement.to_string(),
        semantic,
        primary,
        secondary,
        format!(
            "Compares Deribit OI Proxy direction with observed settled Derive maker flow over 30 minutes.\n\
             Both sides use the same expiry and contract filters: {expiry}. The main Derive Maker Flow remains independent and includes all non-expired exact matches.\n\
             Gauge score = Deribit Net/Absolute GEX × Derive signed/gross flow; negative means divergence, positive means agreement.\n\
             Agree/Diverge requires Medium or High Derive quality and a non-balanced Deribit proxy. This is directional confirmation, not validation of true dealer GEX."
        ),
        None,
        density,
    )
}

fn liquidity_card<'a>(
    chart: &gex::GexChart,
    expiry: &str,
    density: GexLayoutDensity,
) -> Element<'a, gex::Message> {
    let methodology = format!(
        "Compares GEX exposure with visible order-book depth from the selected reference market.\n\
         Formula: effective liquidity = 2 × bid USD × ask USD / (bid USD + ask USD); impact = gamma exposure / effective liquidity.\n\
         Gamma uses |Net GEX| in OI Proxy mode and Absolute GEX otherwise. Units: USD and ratio. Expiry filter: {expiry}.\n\
         Sources: Deribit option chain plus live reference-market depth. It does not represent global BTC liquidity."
    );
    let state = chart.liquidity_depth_state();
    let reference = chart
        .liquidity_reference()
        .map(|ticker| reference_label(ticker, cfg_bps(chart)));
    if state != gex::LiquidityDepthState::Ready {
        let (status, primary, secondary, action) = match state {
            gex::LiquidityDepthState::NoReference => (
                "Setup",
                "Select market",
                "Reference market required".into(),
                Some(gex::Message::SelectLiquidityReference),
            ),
            gex::LiquidityDepthState::WaitingForDepth => (
                "Connecting",
                "Waiting for market depth",
                reference.clone().unwrap_or_default(),
                None,
            ),
            gex::LiquidityDepthState::InvalidDepth => (
                "No depth",
                "Order book not ready",
                reference.clone().unwrap_or_default(),
                None,
            ),
            gex::LiquidityDepthState::Stale => (
                "Stale",
                "Last depth is outdated",
                reference.clone().unwrap_or_default(),
                None,
            ),
            gex::LiquidityDepthState::Ready => unreachable!(),
        };
        return analytics_section(
            "Liquidity impact",
            GaugeVisual {
                asset: LIQUIDITY_IMPACT_GAUGE_ASSET,
                normalized: chart
                    .liquidity_metrics()
                    .map(|metrics| normalize_liquidity_impact(metrics.impact_ratio)),
                muted: true,
            },
            status.into(),
            Semantic::Secondary,
            primary.into(),
            secondary,
            methodology,
            action,
            density,
        );
    }
    let Some(metrics) = chart.liquidity_metrics() else {
        unreachable!("ready liquidity state requires metrics")
    };
    let semantic = match metrics.regime {
        GammaLiquidityRegime::LowImpact => Semantic::Success,
        GammaLiquidityRegime::Moderate => Semantic::Warning,
        GammaLiquidityRegime::Elevated | GammaLiquidityRegime::HighImpact => Semantic::Danger,
        GammaLiquidityRegime::Unavailable => Semantic::Secondary,
    };
    analytics_section(
        "Liquidity impact",
        GaugeVisual {
            asset: LIQUIDITY_IMPACT_GAUGE_ASSET,
            normalized: Some(normalize_liquidity_impact(metrics.impact_ratio)),
            muted: false,
        },
        metrics.regime.to_string(),
        semantic,
        format_ratio(metrics.impact_ratio),
        format!(
            "Gamma {} / Liquidity {}",
            format_unsigned_exposure(metrics.gamma_exposure_usd),
            format_unsigned_exposure(metrics.effective_liquidity_usd)
        ),
        methodology,
        None,
        density,
    )
}

fn cards_layout<'a>(
    cards: Vec<Element<'a, gex::Message>>,
    density: GexLayoutDensity,
) -> Element<'a, gex::Message> {
    let row_sizes = analytics_layout_rows(density, cards.len());
    if row_sizes.is_empty() {
        return space::vertical().height(0).into();
    }

    let mut cards = cards.into_iter();
    let mut overview = column![].width(Length::Fill).spacing(0);
    for (row_index, row_size) in row_sizes.iter().copied().enumerate() {
        let mut overview_row = row![]
            .height(Length::Shrink)
            .align_y(Alignment::Center)
            .spacing(0);
        for card_index in 0..row_size {
            if card_index > 0 {
                overview_row = overview_row.push(
                    container(rule::vertical(1.0).style(style::split_ruler))
                        .width(1)
                        .height(64)
                        .align_y(Alignment::Center),
                );
            }
            if let Some(card) = cards.next() {
                overview_row = overview_row.push(card);
            }
        }
        if row_index > 0 {
            overview = overview.push(rule::horizontal(1.0).style(style::split_ruler));
        }
        overview = overview.push(overview_row);
    }
    container(overview)
        .width(Length::Fill)
        .height(Length::Shrink)
        .padding(0)
        .style(card_style)
        .clip(true)
        .into()
}

fn analytics_layout_rows(density: GexLayoutDensity, card_count: usize) -> Vec<usize> {
    let cards_per_row = match density {
        GexLayoutDensity::Full => card_count.max(1),
        GexLayoutDensity::Compact => 2,
        GexLayoutDensity::Minimal => 1,
    };
    let mut remaining = card_count;
    let mut rows = Vec::new();
    while remaining > 0 {
        let row_size = remaining.min(cards_per_row);
        rows.push(row_size);
        remaining -= row_size;
    }
    rows
}

fn format_ratio(ratio: f64) -> String {
    if ratio >= 10.0 {
        format!("{ratio:.0}×")
    } else {
        format!("{ratio:.2}×")
    }
}

fn normalize_intrinsic_pressure(value: f64) -> f32 {
    normalize_piecewise(
        value,
        &[
            (0.0, 0.0),
            (0.02, 0.25),
            (0.05, 0.5),
            (0.10, 0.82),
            (0.20, 1.0),
        ],
    )
}

fn normalize_gamma_vega(value: f64) -> f32 {
    if !value.is_finite() || value <= 0.0 {
        0.0
    } else {
        (0.5 + value.log10() / 6.0).clamp(0.0, 1.0) as f32
    }
}

fn normalize_liquidity_impact(value: f64) -> f32 {
    normalize_piecewise(
        value,
        &[
            (0.0, 0.0),
            (0.25, 0.33),
            (0.75, 0.66),
            (1.5, 0.88),
            (3.0, 1.0),
        ],
    )
}

fn normalize_piecewise(value: f64, points: &[(f64, f32)]) -> f32 {
    if !value.is_finite() || value <= points[0].0 {
        return points[0].1;
    }
    for window in points.windows(2) {
        let [(x0, y0), (x1, y1)] = window else {
            continue;
        };
        if value <= *x1 {
            let progress = ((value - x0) / (x1 - x0)) as f32;
            return y0 + (y1 - y0) * progress;
        }
    }
    points.last().map_or(1.0, |(_, normalized)| *normalized)
}

fn cfg_bps(chart: &gex::GexChart) -> f64 {
    f64::from(chart.config().liquidity_depth_bps)
}

fn reference_label(ticker: exchange::TickerInfo, depth_bps: f64) -> String {
    let (symbol, _) = ticker.ticker.display_symbol_and_type();
    format!("{} {symbol} ±{depth_bps:.0} bps", ticker.exchange())
}

fn format_unsigned_exposure(value: f64) -> String {
    if !value.is_finite() || value < 0.0 {
        return "--".into();
    }
    format_exposure(value).trim_start_matches('+').to_string()
}

fn tool_button_style(theme: &Theme, status: button::Status) -> button::Style {
    let tokens = style::UiTokens::from_theme(theme);
    let (background, border) = match status {
        button::Status::Hovered | button::Status::Pressed => (tokens.accent_subtle, tokens.accent),
        button::Status::Active | button::Status::Disabled => {
            (tokens.elevated_bg, tokens.border_default)
        }
    };
    button::Style {
        text_color: if status == button::Status::Disabled {
            tokens.text_disabled
        } else {
            tokens.text_secondary
        },
        background: Some(Background::Color(background)),
        border: Border {
            color: border,
            width: 1.0,
            radius: style::radius::SM.into(),
        },
        ..Default::default()
    }
}

fn zoom_button<'a>(
    asset: SvgAsset,
    label: &'static str,
    enabled: bool,
    message: gex::Message,
) -> Element<'a, gex::Message> {
    let icon = svg(asset.handle())
        .width(13)
        .height(13)
        .opacity(if enabled { 1.0_f32 } else { 0.38_f32 })
        .style(move |theme: &Theme, _| {
            let tokens = style::UiTokens::from_theme(theme);
            svg::Style {
                color: Some(if enabled {
                    tokens.text_secondary
                } else {
                    tokens.text_disabled
                }),
            }
        });
    let mut control = button(icon)
        .width(20)
        .height(20)
        .padding(3)
        .style(tool_button_style);
    if enabled {
        control = control.on_press(message);
    }
    tooltip(
        control,
        container(text(label).size(style::text_size::SMALL))
            .padding(style::spacing::XS)
            .style(style::tooltip),
        tooltip::Position::Bottom,
    )
    .into()
}

fn freshness_label(freshness: GexFreshness) -> (&'static str, &'static str) {
    match freshness {
        GexFreshness::Loading => ("…", "Loading"),
        GexFreshness::Fresh => ("●", "Fresh"),
        GexFreshness::Stale => ("◐", "Stale"),
        GexFreshness::Expired => ("○", "Expired"),
        GexFreshness::Error => ("×", "Error"),
    }
}

fn freshness_semantic(freshness: GexFreshness) -> Semantic {
    match freshness {
        GexFreshness::Fresh => Semantic::Success,
        GexFreshness::Loading => Semantic::Secondary,
        GexFreshness::Stale => Semantic::Warning,
        GexFreshness::Expired | GexFreshness::Error => Semantic::Danger,
    }
}

fn format_net_gex(value: Option<f64>) -> String {
    match value {
        Some(value) if value.is_finite() => format_exposure(value),
        _ => "Unavailable".into(),
    }
}

fn derive_flow_summary(flow: Option<&DeriveMakerGammaFlow>) -> (String, String) {
    let Some(flow) = flow else {
        return (
            "Unavailable".to_owned(),
            "No observed Derive window".to_owned(),
        );
    };
    let window = &flow.thirty_minutes;
    let quality = format!(
        "{} trades · {:.0}% matched · {}",
        window.trade_count,
        window.matched_deribit_gex_share * 100.0,
        window.quality
    );
    if window.direction == ObservedGammaDirection::Unavailable || window.trade_count == 0 {
        return ("Unavailable".to_owned(), quality);
    }
    (
        format!("{} / {:+.0}%", window.direction, window.imbalance * 100.0),
        quality,
    )
}

fn kpi_strip_style(theme: &Theme) -> container::Style {
    let tokens = style::UiTokens::from_theme(theme);
    container::Style {
        text_color: Some(tokens.text_primary),
        background: Some(Background::Color(tokens.elevated_bg)),
        border: Border {
            color: tokens.border_subtle,
            width: 1.0,
            radius: style::radius::SM.into(),
        },
        ..Default::default()
    }
}

fn kpi_cell<'a>(
    label: &'static str,
    value: String,
    value_semantic: Option<Semantic>,
) -> Element<'a, gex::Message> {
    let value_text = style::mono_text(value)
        .size(style::text_size::BODY)
        .wrapping(iced::widget::text::Wrapping::None)
        .style(move |theme: &Theme| {
            let tokens = style::UiTokens::from_theme(theme);
            let color = match value_semantic {
                Some(semantic) => semantic.color(&tokens),
                None => tokens.text_primary,
            };
            iced::widget::text::Style {
                color: Some(style::readable_text_on(tokens.elevated_bg, color, 4.5)),
            }
        });
    container(
        column![
            text(label)
                .size(9)
                .style(style::muted_text)
                .wrapping(iced::widget::text::Wrapping::None),
            value_text,
        ]
        .spacing(style::spacing::XXS),
    )
    .width(Length::FillPortion(1))
    .padding([style::spacing::XS, style::spacing::SM])
    .into()
}

fn kpi_divider<'a>() -> Element<'a, gex::Message> {
    container(rule::vertical(1.0).style(style::split_ruler))
        .width(Length::Fixed(1.0))
        .height(Length::Fixed(26.0))
        .into()
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct GexSummaryTotals {
    calls: f64,
    puts: f64,
    net: f64,
}

fn summary_totals(
    snapshot: &data::chart::gex::GexSnapshot,
    visible: &[GexStrike],
) -> GexSummaryTotals {
    let sum = |value: fn(&GexStrike) -> f64| {
        visible
            .iter()
            .map(value)
            .filter(|value| value.is_finite())
            .sum::<f64>()
    };
    let calls = sum(|strike| strike.call_gex_1pct);
    let puts = sum(|strike| strike.put_gex_1pct);
    let net = snapshot
        .net_gex_1pct
        .filter(|value| value.is_finite())
        .unwrap_or_else(|| sum(|strike| strike.net_gex_1pct));
    GexSummaryTotals { calls, puts, net }
}

fn summary_strip_style(theme: &Theme) -> container::Style {
    let tokens = style::UiTokens::from_theme(theme);
    container::Style {
        text_color: Some(tokens.text_primary),
        background: Some(Background::Color(tokens.elevated_bg)),
        border: Border {
            color: tokens.border_subtle,
            width: 1.0,
            radius: style::radius::SM.into(),
        },
        ..Default::default()
    }
}

fn summary_cell<'a>(
    label: &'static str,
    value: String,
    semantic: Option<Semantic>,
) -> Element<'a, gex::Message> {
    let value_text = style::mono_text(value)
        .size(style::text_size::BODY)
        .wrapping(iced::widget::text::Wrapping::None)
        .style(move |theme: &Theme| {
            let tokens = style::UiTokens::from_theme(theme);
            let color = match semantic {
                Some(semantic) => semantic.color(&tokens),
                None => tokens.text_primary,
            };
            iced::widget::text::Style {
                color: Some(style::readable_text_on(tokens.elevated_bg, color, 4.5)),
            }
        });
    container(
        column![
            text(label)
                .size(9)
                .style(style::muted_text)
                .wrapping(iced::widget::text::Wrapping::None),
            value_text,
        ]
        .spacing(style::spacing::XXS),
    )
    .width(Length::FillPortion(1))
    .into()
}

fn summary_strip<'a>(
    chart: &gex::GexChart,
    snapshot: &data::chart::gex::GexSnapshot,
    visible: &[GexStrike],
) -> Element<'a, gex::Message> {
    if !chart.config().show_summary {
        return space::vertical().height(0).into();
    }
    let totals = summary_totals(snapshot, visible);
    let net_semantic = if totals.net > 0.0 {
        Some(Semantic::Success)
    } else if totals.net < 0.0 {
        Some(Semantic::Danger)
    } else {
        None
    };
    let spot = snapshot.source_spot;
    let spot_value = if spot.is_finite() && spot > 0.0 {
        format!("${spot:.2}")
    } else {
        "--".into()
    };
    container(
        row![
            summary_cell(
                "Calls Γ",
                format_exposure(totals.calls),
                Some(Semantic::Success),
            ),
            summary_cell(
                "Puts Γ",
                format_exposure(totals.puts),
                Some(Semantic::Danger),
            ),
            summary_cell("Net Γ", format_exposure(totals.net), net_semantic),
            summary_cell(
                if snapshot.proxy.is_some() {
                    "Options Spot"
                } else {
                    "Deribit Spot"
                },
                spot_value,
                None,
            ),
        ]
        .spacing(style::spacing::SM)
        .width(Length::Fill)
        .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .padding([style::spacing::XS, style::spacing::SM])
    .style(summary_strip_style)
    .into()
}

fn legend_swatch<'a>(label: &'static str, semantic: Semantic) -> Element<'a, gex::Message> {
    row![
        container(space::horizontal())
            .width(8)
            .height(8)
            .style(move |theme: &Theme| {
                let tokens = style::UiTokens::from_theme(theme);
                container::Style {
                    background: Some(Background::Color(semantic.color(&tokens))),
                    border: Border {
                        radius: style::radius::XS.into(),
                        ..Border::default()
                    },
                    ..container::Style::default()
                }
            }),
        text(label)
            .size(9)
            .wrapping(iced::widget::text::Wrapping::None)
            .style(style::muted_text),
    ]
    .spacing(style::spacing::XXS)
    .align_y(Alignment::Center)
    .into()
}

fn status_badge<'a>(label: String, semantic: Semantic) -> Element<'a, gex::Message> {
    container(
        text(label)
            .size(style::text_size::TINY)
            .wrapping(iced::widget::text::Wrapping::Word)
            .style(move |theme: &Theme| {
                let tokens = style::UiTokens::from_theme(theme);
                iced::widget::text::Style {
                    color: Some(style::readable_text_on(
                        semantic.subtle(&tokens),
                        semantic.color(&tokens),
                        4.5,
                    )),
                }
            }),
    )
    .padding([style::spacing::XXS, style::spacing::XS])
    .style(move |theme: &Theme| {
        badge_container_style(&style::UiTokens::from_theme(theme), semantic)
    })
    .into()
}

fn derive_flow_card<'a>(flow: Option<&DeriveMakerGammaFlow>) -> Element<'a, gex::Message> {
    let (value, quality) = derive_flow_summary(flow);
    let unavailable = value == "Unavailable";
    let value_text = style::mono_text(value)
        .size(style::text_size::SMALL)
        .wrapping(iced::widget::text::Wrapping::None)
        .style(move |theme: &Theme| {
            let tokens = style::UiTokens::from_theme(theme);
            iced::widget::text::Style {
                color: Some(if unavailable {
                    tokens.text_secondary
                } else {
                    style::readable_text_on(tokens.elevated_bg, tokens.highlight, 4.5)
                }),
            }
        });
    let title = text("Observed · Derive")
        .size(9)
        .wrapping(iced::widget::text::Wrapping::None)
        .style(|theme: &Theme| {
            let tokens = style::UiTokens::from_theme(theme);
            iced::widget::text::Style {
                color: Some(style::readable_text_on(
                    tokens.elevated_bg,
                    tokens.highlight,
                    4.5,
                )),
            }
        });
    container(
        column![
            row![title, text("30m").size(9).style(style::muted_text)]
                .spacing(style::spacing::XS)
                .align_y(Alignment::Center),
            value_text,
            text(quality)
                .size(9)
                .style(style::muted_text)
                .wrapping(iced::widget::text::Wrapping::Word),
        ]
        .spacing(style::spacing::XXS),
    )
    .width(Length::FillPortion(1))
    .padding([style::spacing::XS, style::spacing::SM])
    .style(observed_flow_style)
    .into()
}

fn header_view<'a>(
    chart: &gex::GexChart,
    snapshot: &data::chart::gex::GexSnapshot,
) -> Element<'a, gex::Message> {
    let cfg = chart.config();
    let zoom_controls = || {
        row![
            zoom_button(
                ZOOM_IN_ASSET,
                "Zoom in (double-click to auto fit)",
                chart.can_zoom_in(),
                gex::Message::ZoomIn,
            ),
            zoom_button(
                ZOOM_OUT_ASSET,
                "Zoom out (double-click to auto fit)",
                chart.can_zoom_out(),
                gex::Message::ZoomOut,
            )
        ]
        .spacing(style::spacing::XS)
    };
    if !cfg.show_summary {
        return row![space::horizontal(), zoom_controls()]
            .align_y(Alignment::Center)
            .into();
    }
    let net_semantic = snapshot
        .net_gex_1pct
        .filter(|value| value.is_finite())
        .and_then(|value| {
            if value > 0.0 {
                Some(Semantic::Success)
            } else if value < 0.0 {
                Some(Semantic::Danger)
            } else {
                None
            }
        });
    let kpi_strip = container(
        row![
            kpi_cell(
                "Net GEX",
                format_net_gex(snapshot.net_gex_1pct),
                net_semantic,
            ),
            kpi_divider(),
            kpi_cell(
                "Gamma Flip",
                format_level(snapshot.gamma_flip),
                Some(Semantic::Warning),
            ),
            kpi_divider(),
            kpi_cell(
                "Call Wall",
                format_level(snapshot.call_wall),
                Some(Semantic::Success),
            ),
            kpi_divider(),
            kpi_cell(
                "Put Wall",
                format_level(snapshot.put_wall),
                Some(Semantic::Danger),
            ),
        ]
        .width(Length::Fill)
        .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .style(kpi_strip_style);

    let (freshness_symbol, freshness_text) = freshness_label(chart.freshness());
    let freshness_tone = freshness_semantic(chart.freshness());
    let model_label = if snapshot.model == GexSignModel::CallPutOiProxy {
        "OI Proxy"
    } else {
        "Abs Gamma"
    };
    let caption = row![
        text("Gamma by Strike (Γ, $)")
            .size(style::text_size::SMALL)
            .wrapping(iced::widget::text::Wrapping::None)
            .style(style::secondary_text),
        space::horizontal(),
        status_badge(
            format!("{freshness_symbol} {freshness_text} · {model_label}"),
            freshness_tone,
        ),
        row![
            legend_swatch("Calls", Semantic::Success),
            legend_swatch("Puts", Semantic::Danger),
        ]
        .spacing(style::spacing::SM)
        .align_y(Alignment::Center),
        zoom_controls(),
    ]
    .spacing(style::spacing::SM)
    .align_y(Alignment::Center)
    .width(Length::Fill);

    column![kpi_strip, caption]
        .spacing(style::spacing::XS)
        .width(Length::Fill)
        .into()
}

const STRIKE_AXIS_WIDTH: f32 = 68.0;
const TABLE_AXIS_HEIGHT: f32 = 18.0;
const STRIKE_LABEL_SIZE: f32 = 10.5;

#[derive(Debug, Clone, Copy, PartialEq)]
struct GexTableColumns {
    strike_bounds: Rectangle,
    plot_bounds: Rectangle,
    put_bounds: Rectangle,
    zero_x: f32,
    call_bounds: Rectangle,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct GexTableMetrics {
    header_height: f32,
    row_height: f32,
    bar_height: f32,
    text_size: f32,
    table_bottom: f32,
}

fn table_metrics(height: f32, visible_count: usize) -> GexTableMetrics {
    let height = height.max(1.0);
    let axis_height = if height > TABLE_AXIS_HEIGHT * 2.0 {
        TABLE_AXIS_HEIGHT
    } else {
        0.0
    };
    let table_bottom = (height - axis_height).max(0.0);
    let row_height = if visible_count == 0 {
        0.0
    } else {
        (table_bottom / visible_count as f32).max(1.0)
    };
    GexTableMetrics {
        header_height: 0.0,
        row_height,
        bar_height: (row_height * 0.42).clamp(2.0, 14.0),
        text_size: STRIKE_LABEL_SIZE,
        table_bottom,
    }
}

fn strike_label_stride(metrics: &GexTableMetrics) -> Option<usize> {
    (metrics.row_height < metrics.text_size + 2.0).then(|| {
        ((metrics.text_size + 3.0) / metrics.row_height.max(1.0))
            .ceil()
            .max(1.0) as usize
    })
}

fn strike_row_draws_text(
    index: usize,
    is_key_row: bool,
    is_near_key_row: bool,
    stride: Option<usize>,
    row_height: f32,
) -> bool {
    if is_key_row {
        return true;
    }
    let Some(stride) = stride else {
        return true;
    };
    if !index.is_multiple_of(stride) {
        return false;
    }
    !(row_height < 12.0 && is_near_key_row)
}

fn table_columns(width: f32, _density: GexLayoutDensity) -> GexTableColumns {
    let width = width.max(STRIKE_AXIS_WIDTH + 64.0);
    let plot_x = STRIKE_AXIS_WIDTH;
    let plot_width = (width - plot_x - 4.0).max(48.0);
    let half = plot_width * 0.5;
    let zero_x = plot_x + half;
    GexTableColumns {
        strike_bounds: Rectangle::new(Point::ORIGIN, Size::new(STRIKE_AXIS_WIDTH, 0.0)),
        plot_bounds: Rectangle::new(Point::new(plot_x, 0.0), Size::new(plot_width, 0.0)),
        put_bounds: Rectangle::new(Point::new(plot_x, 0.0), Size::new(half, 0.0)),
        zero_x,
        call_bounds: Rectangle::new(Point::new(zero_x, 0.0), Size::new(half, 0.0)),
    }
}

struct GexProfileTable<'a> {
    snapshot: &'a data::chart::gex::GexSnapshot,
    strikes: &'a [GexStrike],
    density: GexLayoutDensity,
    config: &'a data::chart::gex::Config,
    cache: &'a canvas::Cache,
}

impl canvas::Program<gex::Message> for GexProfileTable<'_> {
    type State = ();

    fn update(
        &self,
        _state: &mut Self::State,
        _event: &canvas::Event,
        _bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Option<canvas::Action<gex::Message>> {
        None
    }

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &Renderer,
        theme: &Theme,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let tokens = style::UiTokens::from_theme(theme);
        let columns = table_columns(bounds.width, self.density);
        let metrics = table_metrics(bounds.height, self.strikes.len());
        let max_gex = self
            .strikes
            .iter()
            .map(|s| {
                if self.snapshot.model == GexSignModel::AbsoluteGamma {
                    s.absolute_gamma_1pct
                } else {
                    s.call_gex_1pct.abs().max(s.put_gex_1pct.abs())
                }
            })
            .fold(f64::EPSILON, f64::max);
        let row_centers = (0..self.strikes.len())
            .map(|index| {
                metrics.header_height + (self.strikes.len() - index) as f32 * metrics.row_height
                    - metrics.row_height * 0.5
            })
            .collect::<Vec<_>>();
        let hovered = cursor.position_in(bounds).and_then(|point| {
            (point.y >= metrics.header_height && point.y < metrics.table_bottom)
                .then(|| ((point.y - metrics.header_height) / metrics.row_height) as usize)
                .filter(|index| *index < self.strikes.len())
                .map(|visual| self.strikes.len() - 1 - visual)
        });
        let spot_row = self
            .config
            .show_current_price
            .then(|| nearest_strike_row(self.snapshot.source_spot, self.strikes))
            .flatten();
        let key_rows = self
            .strikes
            .iter()
            .enumerate()
            .map(|(index, strike)| {
                (self.config.show_call_wall && self.snapshot.call_wall == Some(strike.strike))
                    || (self.config.show_put_wall && self.snapshot.put_wall == Some(strike.strike))
                    || spot_row == Some(index)
            })
            .collect::<Vec<_>>();
        let label_stride = strike_label_stride(&metrics);
        let table = self.cache.draw(renderer, bounds.size(), |frame| {
            frame.fill_rectangle(Point::ORIGIN, bounds.size(), tokens.panel_bg);
            let table_width = bounds.width;
            let hairline_color =
                tokens
                    .border_subtle
                    .scale_alpha(if tokens.is_dark { 0.7 } else { 0.85 });

            for (index, strike) in self.strikes.iter().enumerate() {
                let y = row_centers[index];
                let top = y - metrics.row_height * 0.5;
                let is_call =
                    self.config.show_call_wall && self.snapshot.call_wall == Some(strike.strike);
                let is_put =
                    self.config.show_put_wall && self.snapshot.put_wall == Some(strike.strike);
                let is_spot = spot_row == Some(index);
                let fill = if is_spot {
                    Some(tokens.accent_subtle.scale_alpha(0.7))
                } else if is_call {
                    Some(tokens.positive_subtle.scale_alpha(0.55))
                } else if is_put {
                    Some(tokens.negative_subtle.scale_alpha(0.55))
                } else {
                    None
                };
                if let Some(color) = fill {
                    frame.fill_rectangle(
                        Point::new(0.0, top),
                        Size::new(table_width, metrics.row_height),
                        color,
                    );
                }
                if is_spot {
                    frame.fill_rectangle(
                        Point::new(0.0, top),
                        Size::new(2.0, metrics.row_height),
                        tokens.accent,
                    );
                }
                let hairline_y = top + metrics.row_height;
                if index > 0 && hairline_y < bounds.height && metrics.row_height >= 4.0 {
                    frame.fill_rectangle(
                        Point::new(0.0, hairline_y.floor()),
                        Size::new(table_width, 1.0),
                        hairline_color,
                    );
                }
            }

            for (index, strike) in self.strikes.iter().enumerate() {
                let y = row_centers[index];
                let is_near_key_row = (index > 0 && key_rows[index - 1])
                    || (index + 1 < key_rows.len() && key_rows[index + 1]);
                let draw_text = strike_row_draws_text(
                    index,
                    key_rows[index],
                    is_near_key_row,
                    label_stride,
                    metrics.row_height,
                );
                draw_strike_row(
                    frame,
                    &columns,
                    strike,
                    y,
                    &metrics,
                    max_gex,
                    key_rows[index],
                    draw_text,
                    self.snapshot.model == GexSignModel::AbsoluteGamma,
                    &tokens,
                );
            }
            let (zero_start, zero_end) = zero_line_points(&columns, &metrics);
            frame.stroke(
                &canvas::Path::line(zero_start, zero_end),
                canvas::Stroke::default()
                    .with_color(tokens.border_default)
                    .with_width(1.0),
            );
            draw_references(
                frame,
                &columns,
                self.strikes,
                &row_centers,
                self.config
                    .show_call_wall
                    .then_some(self.snapshot.call_wall)
                    .flatten(),
                self.config
                    .show_put_wall
                    .then_some(self.snapshot.put_wall)
                    .flatten(),
                self.config
                    .show_current_price
                    .then_some(self.snapshot.source_spot),
                self.config
                    .show_gamma_flip
                    .then_some(self.snapshot.gamma_flip)
                    .flatten(),
                metrics.table_bottom,
                &tokens,
            );
            let axis_height = (bounds.height - metrics.table_bottom).max(0.0);
            if axis_height >= 8.0 {
                frame.fill_rectangle(
                    Point::new(0.0, metrics.table_bottom),
                    Size::new(bounds.width, 1.0),
                    tokens.border_subtle,
                );
            }
            draw_axis_scale(
                frame,
                &columns,
                metrics.table_bottom,
                bounds.height,
                max_gex,
                &tokens,
            );
        });
        if let (Some(index), Some(point)) = (hovered, cursor.position_in(bounds)) {
            // Keep the hover row highlight and tooltip card in their own
            // geometry so they composite after every cached table label.
            let mut overlay = canvas::Frame::new(renderer, bounds.size());
            let y = row_centers[index];
            let top = y - metrics.row_height * 0.5;
            overlay.fill_rectangle(
                Point::new(0.0, top),
                Size::new(bounds.width, metrics.row_height),
                tokens.overlay_bg.scale_alpha(0.35),
            );
            overlay.fill_rectangle(
                Point::new(0.0, top),
                Size::new(bounds.width, 1.0),
                tokens.border_strong,
            );
            overlay.fill_rectangle(
                Point::new(0.0, top + metrics.row_height - 1.0),
                Size::new(bounds.width, 1.0),
                tokens.border_strong,
            );
            draw_hover(
                &mut overlay,
                bounds.size(),
                point,
                &self.strikes[index],
                self.snapshot.source_spot,
                &tokens,
            );
            vec![table, overlay.into_geometry()]
        } else {
            vec![table]
        }
    }
}

fn zero_line_points(columns: &GexTableColumns, metrics: &GexTableMetrics) -> (Point, Point) {
    (
        Point::new(columns.zero_x, metrics.header_height),
        Point::new(columns.zero_x, metrics.table_bottom),
    )
}

fn draw_axis_scale(
    frame: &mut canvas::Frame,
    columns: &GexTableColumns,
    table_bottom: f32,
    height: f32,
    max_gex: f64,
    tokens: &style::UiTokens,
) {
    let axis_height = (height - table_bottom).max(0.0);
    if axis_height < 8.0 {
        return;
    }
    let y = table_bottom + axis_height * 0.5;
    let center_color = style::readable_text_on(tokens.panel_bg, tokens.text_secondary, 4.5);
    let muted_color = style::readable_text_on(tokens.panel_bg, tokens.text_muted, 4.5);
    let (negative_x, zero_x, positive_x) = scale_label_positions(columns);
    draw_text_at(
        frame,
        &format!("-{}", compact_abs(max_gex)),
        negative_x,
        y,
        9.0,
        muted_color,
        iced::alignment::Horizontal::Left,
    );
    draw_text_at(
        frame,
        "0",
        zero_x,
        y,
        9.0,
        center_color,
        iced::alignment::Horizontal::Center,
    );
    draw_text_at(
        frame,
        &format!("+{}", compact_abs(max_gex)),
        positive_x,
        y,
        9.0,
        muted_color,
        iced::alignment::Horizontal::Right,
    );
}

fn scale_label_positions(columns: &GexTableColumns) -> (f32, f32, f32) {
    (
        columns.put_bounds.x + 3.0,
        columns.zero_x,
        columns.call_bounds.x + columns.call_bounds.width - 3.0,
    )
}

fn nearest_strike_row(price: f64, strikes: &[GexStrike]) -> Option<usize> {
    if !price.is_finite() || strikes.is_empty() {
        return None;
    }
    strikes
        .iter()
        .enumerate()
        .min_by(|(_, left), (_, right)| {
            (left.strike - price)
                .abs()
                .total_cmp(&(right.strike - price).abs())
        })
        .map(|(index, _)| index)
}

fn draw_strike_row(
    frame: &mut canvas::Frame,
    columns: &GexTableColumns,
    strike: &GexStrike,
    y: f32,
    metrics: &GexTableMetrics,
    max_gex: f64,
    is_key_row: bool,
    draw_text: bool,
    absolute_mode: bool,
    tokens: &style::UiTokens,
) {
    let put_width = if absolute_mode {
        0.0
    } else {
        (strike.put_gex_1pct.abs() / max_gex) as f32 * columns.put_bounds.width
    };
    let call_width = (if absolute_mode {
        strike.absolute_gamma_1pct
    } else {
        strike.call_gex_1pct.abs()
    } / max_gex) as f32
        * columns.call_bounds.width;
    let put_width = if put_width.is_finite() {
        put_width.clamp(0.0, columns.put_bounds.width)
    } else {
        0.0
    };
    let call_width = if call_width.is_finite() {
        call_width.clamp(0.0, columns.call_bounds.width)
    } else {
        0.0
    };
    let bar_h = metrics.bar_height;
    let core_h = (bar_h * 0.42).clamp(1.5, bar_h);
    if put_width > 0.0 {
        frame.fill(
            &canvas::Path::rectangle(
                Point::new(columns.zero_x - put_width, y - bar_h * 0.5),
                Size::new(put_width, bar_h),
            ),
            tokens.negative_subtle,
        );
        frame.fill(
            &canvas::Path::rectangle(
                Point::new(columns.zero_x - put_width, y - core_h * 0.5),
                Size::new(put_width, core_h),
            ),
            tokens.negative,
        );
    }
    if call_width > 0.0 {
        frame.fill(
            &canvas::Path::rectangle(
                Point::new(columns.zero_x, y - bar_h * 0.5),
                Size::new(call_width, bar_h),
            ),
            tokens.positive_subtle,
        );
        frame.fill(
            &canvas::Path::rectangle(
                Point::new(columns.zero_x, y - core_h * 0.5),
                Size::new(call_width, core_h),
            ),
            tokens.positive,
        );
    }
    if !draw_text {
        return;
    }
    let text_color = style::readable_text_on(tokens.panel_bg, tokens.text_primary, 4.5);
    let muted_color = style::readable_text_on(tokens.panel_bg, tokens.text_secondary, 4.5);
    draw_text_at(
        frame,
        &format!("{:.2}", strike.strike),
        columns.strike_bounds.x + columns.strike_bounds.width - 6.0,
        y,
        metrics.text_size,
        if is_key_row { text_color } else { muted_color },
        iced::alignment::Horizontal::Right,
    );
}

fn reference_y_for_price(
    price: f64,
    visible_strikes: &[GexStrike],
    row_centers: &[f32],
) -> Option<f32> {
    if visible_strikes.len() != row_centers.len() || visible_strikes.is_empty() {
        return None;
    }
    if price < visible_strikes.first()?.strike || price > visible_strikes.last()?.strike {
        return None;
    }
    match visible_strikes.binary_search_by(|strike| strike.strike.total_cmp(&price)) {
        Ok(index) => Some(row_centers[index]),
        Err(upper) if upper > 0 && upper < visible_strikes.len() => {
            let lower = upper - 1;
            let low = visible_strikes[lower].strike;
            let high = visible_strikes[upper].strike;
            let fraction = ((price - low) / (high - low)) as f32;
            Some(row_centers[lower] + (row_centers[upper] - row_centers[lower]) * fraction)
        }
        _ => None,
    }
}

#[derive(Debug, Clone)]
struct ReferenceLabel {
    anchor_y: f32,
    y: f32,
    label: String,
    color: Color,
    background: Color,
}

const REFERENCE_LABEL_TEXT_SIZE: f32 = 9.0;
const REFERENCE_LABEL_PILL_HEIGHT: f32 = REFERENCE_LABEL_TEXT_SIZE + 5.0;
const REFERENCE_LABEL_GAP: f32 = 18.0;

fn resolve_reference_labels(labels: &mut [ReferenceLabel], top: f32, bottom: f32) {
    let count = labels.len();
    if count == 0 {
        return;
    }
    labels.sort_by(|left, right| left.anchor_y.total_cmp(&right.anchor_y));
    let min_y = top + 9.0;
    let max_y = (bottom - 9.0).max(min_y);
    let gap = if count > 1 {
        ((max_y - min_y) / (count - 1) as f32).min(REFERENCE_LABEL_GAP)
    } else {
        0.0
    };
    for label in labels.iter_mut() {
        label.y = label.anchor_y;
    }
    for index in 1..count {
        labels[index].y = labels[index].y.max(labels[index - 1].y + gap);
    }
    if labels[count - 1].y > max_y {
        labels[count - 1].y = max_y;
        for index in (0..count - 1).rev() {
            labels[index].y = labels[index].y.min(labels[index + 1].y - gap);
        }
    }
    if labels[0].y < min_y {
        labels[0].y = min_y;
        for index in 1..count {
            labels[index].y = labels[index].y.max(labels[index - 1].y + gap);
        }
    }
}

fn draw_references(
    frame: &mut canvas::Frame,
    columns: &GexTableColumns,
    strikes: &[GexStrike],
    centers: &[f32],
    call_wall: Option<f64>,
    put_wall: Option<f64>,
    spot: Option<f64>,
    flip: Option<f64>,
    table_bottom: f32,
    tokens: &style::UiTokens,
) {
    let plot_left = columns.plot_bounds.x;
    let plot_right = columns.plot_bounds.x + columns.plot_bounds.width;
    let spot_y = spot.and_then(|price| reference_y_for_price(price, strikes, centers));
    let flip_y = flip.and_then(|price| reference_y_for_price(price, strikes, centers));
    let call_y = call_wall.and_then(|price| reference_y_for_price(price, strikes, centers));
    let put_y = put_wall.and_then(|price| reference_y_for_price(price, strikes, centers));

    if let Some(y) = spot_y {
        frame.stroke(
            &canvas::Path::line(Point::new(plot_left, y), Point::new(plot_right, y)),
            canvas::Stroke {
                line_dash: canvas::LineDash {
                    segments: &[3.0, 3.0],
                    offset: 0,
                },
                ..canvas::Stroke::default()
                    .with_color(tokens.accent.scale_alpha(0.8))
                    .with_width(1.0)
            },
        );
    }
    if let Some(y) = flip_y {
        frame.stroke(
            &canvas::Path::line(Point::new(plot_left, y), Point::new(plot_right, y)),
            canvas::Stroke {
                line_dash: canvas::LineDash {
                    segments: &[6.0, 4.0],
                    offset: 0,
                },
                ..canvas::Stroke::default()
                    .with_color(tokens.highlight)
                    .with_width(1.2)
            },
        );
    }

    let mut labels = Vec::new();
    if let Some(y) = call_y {
        labels.push(ReferenceLabel {
            anchor_y: y,
            y,
            label: "CW".to_owned(),
            color: tokens.positive,
            background: opaque_color(tokens.positive_subtle),
        });
    }
    if let Some(y) = put_y {
        labels.push(ReferenceLabel {
            anchor_y: y,
            y,
            label: "PW".to_owned(),
            color: tokens.negative,
            background: opaque_color(tokens.negative_subtle),
        });
    }
    if let Some(y) = spot_y {
        labels.push(ReferenceLabel {
            anchor_y: y,
            y,
            label: "Spot".to_owned(),
            color: tokens.accent,
            background: opaque_color(tokens.accent_subtle),
        });
    }
    if let (Some(y), Some(price)) = (flip_y, flip) {
        labels.push(ReferenceLabel {
            anchor_y: y,
            y,
            label: format_flip_label(price),
            color: tokens.highlight,
            background: opaque_color(tokens.highlight_subtle),
        });
    }
    resolve_reference_labels(&mut labels, 0.0, table_bottom);
    draw_reference_labels(frame, columns, &labels);
}

fn format_flip_label(price: f64) -> String {
    if price.abs() >= 1000.0 {
        format!("Flip {price:.0}")
    } else {
        format!("Flip {price:.2}")
    }
}

fn draw_reference_labels(
    frame: &mut canvas::Frame,
    columns: &GexTableColumns,
    labels: &[ReferenceLabel],
) {
    const CHAR_ADVANCE: f32 = 0.62;
    const PILL_PADDING: f32 = 6.0;
    let plot_left = columns.plot_bounds.x;
    let plot_right = columns.plot_bounds.x + columns.plot_bounds.width;
    let right_x = plot_right - 4.0;
    for label in labels {
        let text_width =
            label.label.chars().count() as f32 * REFERENCE_LABEL_TEXT_SIZE * CHAR_ADVANCE;
        let pill_width =
            (text_width + PILL_PADDING * 2.0).min((right_x - plot_left - 2.0).max(1.0));
        let pill_height = REFERENCE_LABEL_PILL_HEIGHT;
        let x = (right_x - pill_width).max(plot_left + 2.0);
        let position = Point::new(x, label.y - pill_height * 0.5);
        let size = Size::new(pill_width, pill_height);
        let background = opaque_color(label.background);
        frame.fill(
            &canvas::Path::rounded_rectangle(position, size, (pill_height * 0.5).into()),
            background,
        );
        frame.stroke(
            &canvas::Path::rounded_rectangle(position, size, (pill_height * 0.5).into()),
            canvas::Stroke::default()
                .with_color(label.color.scale_alpha(0.65))
                .with_width(1.0),
        );
        let text_color = style::readable_text_on(background, label.color, 4.5);
        draw_text_at(
            frame,
            &label.label,
            (x + pill_width - PILL_PADDING).max(x + 2.0),
            label.y,
            REFERENCE_LABEL_TEXT_SIZE,
            text_color,
            iced::alignment::Horizontal::Right,
        );
        if (label.y - label.anchor_y).abs() > 1.0 {
            frame.stroke(
                &canvas::Path::line(
                    Point::new(plot_right - 2.0, label.anchor_y),
                    Point::new(plot_right - 2.0, label.y),
                ),
                canvas::Stroke::default()
                    .with_color(label.color.scale_alpha(0.55))
                    .with_width(1.0),
            );
        }
    }
}

fn hover_bounds(cursor: Point, tooltip: Size, chart: Size) -> Rectangle {
    let gap = 12.0;
    let mut x = cursor.x + gap;
    if x + tooltip.width > chart.width {
        x = cursor.x - gap - tooltip.width;
    }
    let mut y = cursor.y + gap;
    if y + tooltip.height > chart.height {
        y = cursor.y - gap - tooltip.height;
    }
    Rectangle::new(
        Point::new(
            x.clamp(0.0, (chart.width - tooltip.width).max(0.0)),
            y.clamp(0.0, (chart.height - tooltip.height).max(0.0)),
        ),
        tooltip,
    )
}

fn draw_hover(
    frame: &mut canvas::Frame,
    chart_size: Size,
    cursor: Point,
    strike: &GexStrike,
    spot: f64,
    tokens: &style::UiTokens,
) {
    let bounds = hover_bounds(cursor, Size::new(236.0, 110.0), chart_size);
    frame.fill(
        &canvas::Path::rectangle(Point::new(bounds.x + 2.0, bounds.y + 2.0), bounds.size()),
        Color::BLACK.scale_alpha(0.28),
    );
    let background = opaque_color(tokens.overlay_bg);
    frame.fill(
        &canvas::Path::rectangle(bounds.position(), bounds.size()),
        background,
    );
    fill_rect_outline(frame, bounds, tokens.border_default, 1.0);
    let heading_color = style::readable_text_on(background, tokens.text_primary, 4.5);
    let label_color = style::readable_text_on(background, tokens.text_secondary, 4.5);
    let call_gex_color = if strike.call_gex_1pct >= 0.0 {
        style::readable_text_on(background, tokens.positive, 4.5)
    } else {
        style::readable_text_on(background, tokens.negative, 4.5)
    };
    let put_gex_color = if strike.put_gex_1pct >= 0.0 {
        style::readable_text_on(background, tokens.positive, 4.5)
    } else {
        style::readable_text_on(background, tokens.negative, 4.5)
    };
    let distance = strike.strike - spot;
    let rows: [(&str, String, Color); 6] = [
        ("Strike", format!("{:.2}", strike.strike), heading_color),
        ("Distance", format_distance(distance, spot), heading_color),
        (
            "Call GEX",
            format_exposure(strike.call_gex_1pct),
            call_gex_color,
        ),
        (
            "Put GEX",
            format_exposure(strike.put_gex_1pct),
            put_gex_color,
        ),
        (
            "Call OI",
            format_open_interest(strike.call_open_interest),
            heading_color,
        ),
        (
            "Put OI",
            format_open_interest(strike.put_open_interest),
            heading_color,
        ),
    ];
    for (index, (label, value, value_color)) in rows.into_iter().enumerate() {
        let y = bounds.y + 14.0 + index as f32 * 15.0;
        draw_text_at(
            frame,
            label,
            bounds.x + 8.0,
            y,
            9.0,
            label_color,
            iced::alignment::Horizontal::Left,
        );
        draw_text_at(
            frame,
            &value,
            bounds.x + bounds.width - 8.0,
            y,
            9.0,
            value_color,
            iced::alignment::Horizontal::Right,
        );
    }
}

fn format_distance(distance: f64, spot: f64) -> String {
    if !distance.is_finite() || !spot.is_finite() || spot <= 0.0 {
        return "--".into();
    }
    format!("{distance:+.2} ({:+.2}%)", distance / spot * 100.0)
}

fn format_open_interest(value: f64) -> String {
    if value.is_finite() {
        format!("{value:.2}")
    } else {
        "--".into()
    }
}

fn fill_rect_outline(frame: &mut canvas::Frame, rect: Rectangle, color: Color, width: f32) {
    if rect.width <= 0.0 || rect.height <= 0.0 {
        return;
    }
    let x = rect.x.round();
    let y = rect.y.round();
    let right = (rect.x + rect.width).round();
    let bottom = (rect.y + rect.height).round();
    let w = (right - x).max(0.0);
    let h = (bottom - y).max(0.0);
    let thickness = width.max(1.0);
    frame.fill_rectangle(Point::new(x, y), Size::new(w, thickness), color);
    frame.fill_rectangle(
        Point::new(x, bottom - thickness),
        Size::new(w, thickness),
        color,
    );
    frame.fill_rectangle(Point::new(x, y), Size::new(thickness, h), color);
    frame.fill_rectangle(
        Point::new(right - thickness, y),
        Size::new(thickness, h),
        color,
    );
}

fn opaque_color(color: Color) -> Color {
    Color { a: 1.0, ..color }
}

fn draw_text_at(
    frame: &mut canvas::Frame,
    value: &str,
    x: f32,
    y: f32,
    size: f32,
    color: Color,
    align: iced::alignment::Horizontal,
) {
    frame.fill_text(canvas::Text {
        content: value.to_string(),
        position: Point::new(x, y),
        size: iced::Pixels(size),
        color,
        align_x: align.into(),
        align_y: iced::alignment::Vertical::Center,
        font: style::AZERET_MONO,
        ..canvas::Text::default()
    });
}

fn format_level(value: Option<f64>) -> String {
    value
        .filter(|value| value.is_finite())
        .map_or_else(|| "--".into(), |value| format!("{value:.2}"))
}

fn compact_abs(value: f64) -> String {
    if !value.is_finite() {
        return "--".into();
    }
    format_exposure(value.abs())
        .trim_start_matches('+')
        .to_string()
}

pub fn format_exposure(value: f64) -> String {
    if !value.is_finite() {
        return "--".into();
    }
    let sign = if value >= 0.0 { "+" } else { "-" };
    let absolute = value.abs();
    if absolute >= 1_000_000_000.0 {
        format!("{sign}${:.2}B", absolute / 1_000_000_000.0)
    } else if absolute >= 1_000_000.0 {
        format!("{sign}${:.2}M", absolute / 1_000_000.0)
    } else if absolute >= 1_000.0 {
        format!("{sign}${:.2}K", absolute / 1_000.0)
    } else {
        format!("{sign}${absolute:.2}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strike(price: f64) -> GexStrike {
        GexStrike {
            strike: price,
            call_gex_1pct: 1.0,
            put_gex_1pct: -1.0,
            net_gex_1pct: 0.0,
            absolute_gamma_1pct: 2.0,
            call_open_interest: 1.0,
            put_open_interest: 1.0,
            expiration_count: 1,
            gamma_provenance: data::chart::gex::GexGammaProvenance::Derived,
        }
    }

    #[test]
    fn shared_columns_define_axis_and_zero() {
        for density in [
            GexLayoutDensity::Full,
            GexLayoutDensity::Compact,
            GexLayoutDensity::Minimal,
        ] {
            let columns = table_columns(800.0, density);
            assert_eq!(columns.strike_bounds.width, STRIKE_AXIS_WIDTH);
            assert_eq!(columns.plot_bounds.x, STRIKE_AXIS_WIDTH);
            assert_eq!(
                columns.put_bounds.x + columns.put_bounds.width,
                columns.zero_x
            );
            assert_eq!(columns.zero_x, columns.call_bounds.x);
            assert_eq!(
                columns.zero_x,
                columns.plot_bounds.x + columns.plot_bounds.width * 0.5
            );
            let (negative_x, label_zero, positive_x) = scale_label_positions(&columns);
            assert!(negative_x >= columns.plot_bounds.x);
            assert_eq!(label_zero, columns.zero_x);
            assert!(positive_x <= columns.plot_bounds.x + columns.plot_bounds.width);
            let metrics = table_metrics(500.0, 20);
            let (start, end) = zero_line_points(&columns, &metrics);
            assert_eq!(start.x, columns.zero_x);
            assert_eq!(end.x, columns.zero_x);
            assert_eq!(start.y, metrics.header_height);
            assert_eq!(end.y, metrics.table_bottom);
            assert_eq!(end.y, 500.0 - TABLE_AXIS_HEIGHT);
        }
    }

    #[test]
    fn responsive_columns_keep_strike_axis_and_plot() {
        let full = table_columns(800.0, GexLayoutDensity::Full);
        assert_eq!(full.strike_bounds.width, STRIKE_AXIS_WIDTH);
        assert!(full.plot_bounds.width >= 48.0);
        let compact = table_columns(600.0, GexLayoutDensity::Compact);
        assert_eq!(compact.put_bounds.width, compact.call_bounds.width);
        let minimal = table_columns(40.0, GexLayoutDensity::Minimal);
        assert_eq!(minimal.strike_bounds.x, 0.0);
        assert_eq!(minimal.plot_bounds.x, STRIKE_AXIS_WIDTH);
        assert!(minimal.plot_bounds.width >= 48.0);
    }

    #[test]
    fn hover_stays_inside_and_flips_left() {
        let chart = Size::new(500.0, 300.0);
        let right = hover_bounds(Point::new(490.0, 100.0), Size::new(250.0, 148.0), chart);
        assert!(right.x < 490.0);
        assert!(right.x >= 0.0 && right.x + right.width <= chart.width);
        let bottom = hover_bounds(Point::new(200.0, 295.0), Size::new(250.0, 148.0), chart);
        assert!(bottom.y < 295.0);
        assert!(bottom.y >= 0.0 && bottom.y + bottom.height <= chart.height);
    }

    #[test]
    fn references_interpolate_between_row_centers() {
        let strikes = vec![strike(100.0), strike(120.0), strike(160.0)];
        let centers = vec![90.0, 60.0, 30.0];
        assert_eq!(reference_y_for_price(110.0, &strikes, &centers), Some(75.0));
        assert_eq!(reference_y_for_price(140.0, &strikes, &centers), Some(45.0));
        assert_eq!(reference_y_for_price(99.0, &strikes, &centers), None);
        assert_eq!(reference_y_for_price(161.0, &strikes, &centers), None);
    }

    #[test]
    fn compact_numeric_format_has_no_line_breaks() {
        for value in [-7_190_000.0, 0.0, 31_000.0] {
            assert!(!format_exposure(value).contains('\n'));
        }
    }

    #[test]
    fn metrics_fill_height_and_resize_rows() {
        let normal = table_metrics(500.0, 20);
        let fullscreen = table_metrics(1_000.0, 20);
        assert_eq!(normal.header_height, 0.0);
        assert_eq!(normal.table_bottom, 500.0 - TABLE_AXIS_HEIGHT);
        assert_eq!(fullscreen.table_bottom, 1_000.0 - TABLE_AXIS_HEIGHT);
        assert!(fullscreen.row_height > normal.row_height);
        assert!(
            (normal.header_height + normal.row_height * 20.0 - normal.table_bottom).abs()
                < f32::EPSILON
        );
        let tiny = table_metrics(24.0, 4);
        assert_eq!(tiny.table_bottom, 24.0);
        assert_eq!(tiny.row_height, 6.0);
    }

    #[test]
    fn zoomed_strike_count_changes_visual_row_height() {
        let zoomed_out = table_metrics(600.0, 20);
        let zoomed_in = table_metrics(600.0, 10);
        assert!(zoomed_in.row_height > zoomed_out.row_height);
        assert!(zoomed_in.bar_height >= zoomed_out.bar_height);
        assert!(zoomed_in.text_size >= zoomed_out.text_size);
    }

    #[test]
    fn hover_background_is_fully_opaque() {
        assert_eq!(opaque_color(Color::from_rgba(0.1, 0.2, 0.3, 0.2)).a, 1.0);
    }

    #[test]
    fn analytics_overview_wraps_at_compact_breakpoints() {
        assert_eq!(analytics_layout_rows(GexLayoutDensity::Full, 3), vec![3]);
        assert_eq!(
            analytics_layout_rows(GexLayoutDensity::Compact, 3),
            vec![2, 1]
        );
        assert_eq!(
            analytics_layout_rows(GexLayoutDensity::Minimal, 3),
            vec![1, 1, 1]
        );
        assert!(analytics_layout_rows(GexLayoutDensity::Full, 0).is_empty());
    }

    #[test]
    fn height_aware_layout_collapses_analytics() {
        let compact = GexViewLayout::for_size(Size::new(800.0, 300.0));
        assert_eq!(compact.density, GexLayoutDensity::Full);
        assert!(!compact.show_analytics);

        let regular = GexViewLayout::for_size(Size::new(800.0, ANALYTICS_MIN_HEIGHT));
        assert_eq!(regular.density, GexLayoutDensity::Full);
        assert!(regular.show_analytics);

        let ultra = GexViewLayout::for_size(Size::new(300.0, 220.0));
        assert_eq!(ultra.density, GexLayoutDensity::Minimal);
        assert!(!ultra.show_analytics);

        let compact_width = GexViewLayout::for_size(Size::new(600.0, ANALYTICS_MIN_HEIGHT));
        assert_eq!(compact_width.density, GexLayoutDensity::Compact);
        assert!(compact_width.show_analytics);

        assert!(
            !GexViewLayout::for_size(Size::new(800.0, ANALYTICS_MIN_HEIGHT - 0.1)).show_analytics
        );
        assert!(GexViewLayout::for_size(Size::new(800.0, ANALYTICS_MIN_HEIGHT)).show_analytics);
        assert_eq!(
            GexViewLayout::for_size(Size::new(720.0, 300.0)).density,
            GexLayoutDensity::Full
        );
        assert_eq!(
            GexViewLayout::for_size(Size::new(719.9, 300.0)).density,
            GexLayoutDensity::Compact
        );
        assert_eq!(
            GexViewLayout::for_size(Size::new(520.0, 300.0)).density,
            GexLayoutDensity::Compact
        );
        assert_eq!(
            GexViewLayout::for_size(Size::new(519.9, 300.0)).density,
            GexLayoutDensity::Minimal
        );
    }

    #[test]
    fn compact_strike_table_uses_non_overlapping_label_stride() {
        let metrics = table_metrics(120.0, 40);
        assert!(metrics.row_height < metrics.text_size + 2.0);
        let stride = strike_label_stride(&metrics).expect("compact rows need a stride");
        assert!(stride >= 2);
        assert!(stride as f32 * metrics.row_height >= metrics.text_size + 2.0);
        assert!(strike_row_draws_text(
            1,
            true,
            false,
            Some(stride),
            metrics.row_height
        ));
        assert!(strike_row_draws_text(
            stride,
            false,
            false,
            Some(stride),
            metrics.row_height
        ));
        assert!(!strike_row_draws_text(
            stride + 1,
            false,
            false,
            Some(stride),
            metrics.row_height
        ));
        assert!(!strike_row_draws_text(
            stride,
            false,
            true,
            Some(stride),
            metrics.row_height
        ));

        let roomy = table_metrics(900.0, 20);
        assert!(strike_label_stride(&roomy).is_none());
        assert!(strike_row_draws_text(
            3,
            false,
            true,
            None,
            roomy.row_height
        ));
    }

    fn reference_label(anchor_y: f32, label: &str) -> ReferenceLabel {
        ReferenceLabel {
            anchor_y,
            y: anchor_y,
            label: label.to_owned(),
            color: Color::WHITE,
            background: Color::BLACK,
        }
    }

    #[test]
    fn reference_labels_do_not_overlap() {
        let mut labels = vec![
            reference_label(20.0, "CW"),
            reference_label(20.0, "PW"),
            reference_label(22.0, "Spot"),
            reference_label(60.0, "Flip 100.00"),
        ];
        resolve_reference_labels(&mut labels, 0.0, 120.0);
        let mut ys = labels.iter().map(|label| label.y).collect::<Vec<_>>();
        ys.sort_by(f32::total_cmp);
        for pair in ys.windows(2) {
            assert!(pair[1] - pair[0] >= REFERENCE_LABEL_GAP - 0.01);
        }
        assert!(ys.first().is_some_and(|y| *y >= 0.0));
        assert!(ys.last().is_some_and(|y| *y <= 120.0));
    }

    #[test]
    fn four_coincident_reference_markers_separate_without_overlap() {
        let mut labels = vec![
            reference_label(48.0, "CW"),
            reference_label(48.0, "PW"),
            reference_label(48.0, "Spot"),
            reference_label(48.0, &format_flip_label(21_500.0)),
        ];
        assert_eq!(labels[3].label, "Flip 21500");

        resolve_reference_labels(&mut labels, 0.0, 160.0);

        let mut ys = labels.iter().map(|label| label.y).collect::<Vec<_>>();
        ys.sort_by(f32::total_cmp);
        let minimum_separation = REFERENCE_LABEL_PILL_HEIGHT + 2.0;
        for pair in ys.windows(2) {
            assert!(pair[1] - pair[0] >= minimum_separation - 0.01);
        }
        assert!(ys.first().is_some_and(|y| *y >= 9.0 - 0.01));
        assert!(ys.last().is_some_and(|y| *y <= 160.0 - 9.0 + 0.01));
    }
}
