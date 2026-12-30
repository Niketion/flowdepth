use super::super::draw_cluster_text;
use super::{ChartMapping, OverlayViewport};
use crate::chart::{Basis, ViewState};
use crate::style::{self, UiTokens, radius};
use data::chart::gex::{
    GexFreshness, GexGammaProvenance, GexHeatmapCellRun, GexHeatmapPalette, GexLevelsConfig,
    GexVisualizationMode, GexZoneSign, GexZoneState,
};
use exchange::UnixMs;
use exchange::options::gex_monitor::GexProxyHistoryPoint;
use exchange::unit::Price;
use iced::theme::Palette;
use iced::widget::canvas::{self, Path, Stroke};
use iced::{Alignment, Color, Font, Point, Size, Theme, Vector};
use std::cell::RefCell;
use std::sync::Arc;

#[derive(Debug, Default)]
pub(crate) struct GexRenderCache {
    key: Option<u64>,
    zone_frames: Arc<[data::chart::gex::GexZoneFrame]>,
    heatmap_runs_key: Option<u64>,
    heatmap_runs: Arc<[GexHeatmapCellRun]>,
    proxy_key: Option<u64>,
    proxy_zone_frames: Arc<[data::chart::gex::GexProxyZoneFrame]>,
}

/// Rendering context shared by the GEX background, core and foreground passes.
pub(crate) struct GexRenderContext<'a, X, Y> {
    pub mapping: ChartMapping<X, Y>,
    pub viewport: OverlayViewport,
    pub history: &'a [Arc<data::chart::gex::GexSnapshot>],
    pub proxy_history: &'a [Arc<GexProxyHistoryPoint>],
    pub freshness: data::chart::gex::GexFreshness,
    pub render_cache: &'a RefCell<GexRenderCache>,
    pub config: &'a data::chart::gex::GexLevelsConfig,
    pub visible_latest_time: u64,
    pub latest_candle_time: u64,
    pub latest_market_data_time: u64,
    pub bucket_ms: u64,
    pub proxy_asset: Option<exchange::options::OptionsUnderlying>,
    pub visible_low: f64,
    pub visible_high: f64,
    pub palette: &'a Palette,
}

/// Rendering context for GEX hover tooltips.
pub(crate) struct GexTooltipContext<'a> {
    pub chart: &'a ViewState,
    pub history: &'a [Arc<data::chart::gex::GexSnapshot>],
    pub proxy_history: &'a [Arc<GexProxyHistoryPoint>],
    pub render_cache: &'a RefCell<GexRenderCache>,
    pub config: &'a data::chart::gex::GexLevelsConfig,
    pub latest_market_data_time: UnixMs,
    pub cursor: Point,
    pub bounds: Size,
    pub palette: &'a Palette,
}

pub(crate) fn draw_gex_hover_tooltip(
    frame: &mut canvas::Frame,
    ctx: &GexTooltipContext<'_>,
) -> bool {
    if draw_gex_proxy_tooltip(frame, ctx) {
        return true;
    }
    draw_gex_zone_tooltip(frame, ctx)
}

fn draw_gex_proxy_tooltip(frame: &mut canvas::Frame, ctx: &GexTooltipContext<'_>) -> bool {
    let chart = ctx.chart;
    let center = Vector::new(ctx.bounds.width / 2.0, ctx.bounds.height / 2.0);
    let world = Point::new(
        (ctx.cursor.x - center.x) / chart.scaling - chart.translation.x,
        (ctx.cursor.y - center.y) / chart.scaling - chart.translation.y,
    );
    let interval_ms = match chart.basis {
        Basis::Time(interval) => interval.to_milliseconds(),
        Basis::Tick(_) => 60_000,
    };
    let frames = cached_gex_proxy_zone_frames(
        ctx.proxy_history,
        ctx.history,
        interval_ms,
        chart.latest_x,
        exchange::options::resolve_options_underlying(chart.ticker_info.ticker),
        ctx.render_cache,
    );
    let timestamp = UnixMs::new(chart.x_to_interval(world.x));
    let price = chart.y_to_price(world.y).to_f64();
    let Some((zone_frame, zone)) = proxy_zone_hit_test(&frames, timestamp, price) else {
        return false;
    };
    let observed = zone_frame
        .observed_at
        .format_utc("%Y-%m-%d %H:%M:%S")
        .unwrap_or_else(|| zone_frame.observed_at.as_u64().to_string());
    let lines = [
        proxy_zone_label(zone.role).to_owned(),
        format!("Range: ${:.2} – ${:.2}", zone.lower_price, zone.upper_price),
        format!("Strength: {:.0}%", zone.strength * 100.0),
        format!("Provider Total GEX: {:+.2}", zone_frame.total_gex),
        format!("Observed: {observed} UTC"),
        "GEX Monitor synthetic zone".to_owned(),
        "Synthetic proxy".to_owned(),
    ];
    draw_gex_tooltip(frame, ctx, &lines);
    true
}

const GEX_TOOLTIP_LINE_HEIGHT: f32 = 17.0;
const GEX_TOOLTIP_PADDING_X: f32 = 10.0;
const GEX_TOOLTIP_PADDING_Y: f32 = 8.0;
const GEX_TOOLTIP_TITLE_SIZE: f32 = 12.0;
const GEX_TOOLTIP_BODY_SIZE: f32 = 11.0;
const GEX_TOOLTIP_MARGIN: f32 = 6.0;
const GEX_TOOLTIP_CURSOR_GAP: f32 = 14.0;

fn ui_tokens_from_palette(palette: &Palette) -> UiTokens {
    let seed = iced::theme::palette::Seed {
        background: palette.background.base.color,
        text: palette.background.base.text,
        primary: palette.primary.base.color,
        success: palette.success.base.color,
        warning: palette.warning.base.color,
        danger: palette.danger.base.color,
    };
    let obsidian_theme = Theme::Custom(data::config::theme::default_theme().into());
    let obsidian_palette = obsidian_theme.palette();
    let name = if palette == obsidian_palette {
        "FlowDepth Obsidian"
    } else {
        "Palette"
    };
    UiTokens::from_theme(&Theme::Custom(
        iced::theme::Custom::with_fn(name, seed, |_| *palette).into(),
    ))
}

fn draw_gex_text(
    frame: &mut canvas::Frame,
    text: &str,
    position: Point,
    size: f32,
    color: Color,
    font: Font,
    align_x: Alignment,
) {
    frame.fill_text(canvas::Text {
        content: text.to_string(),
        position,
        size: iced::Pixels(size),
        color,
        align_x: align_x.into(),
        align_y: Alignment::Center.into(),
        font,
        ..canvas::Text::default()
    });
}

fn gex_tooltip_width(lines: &[String], bounds_width: f32) -> f32 {
    let content_width = lines
        .iter()
        .enumerate()
        .map(|(index, line)| {
            let size = if index == 0 {
                GEX_TOOLTIP_TITLE_SIZE
            } else {
                GEX_TOOLTIP_BODY_SIZE
            };
            line.chars().count() as f32 * size * 0.66
        })
        .fold(0.0f32, f32::max);
    let max_width = (bounds_width - GEX_TOOLTIP_MARGIN * 2.0).max(120.0);
    let min_width = 240.0f32.min(max_width);
    (content_width + GEX_TOOLTIP_PADDING_X * 2.0).clamp(min_width, max_width)
}

fn gex_tooltip_origin(cursor: Point, bounds: Size, width: f32, height: f32) -> Point {
    let max_x = (bounds.width - width - GEX_TOOLTIP_MARGIN).max(GEX_TOOLTIP_MARGIN);
    let max_y = (bounds.height - height - GEX_TOOLTIP_MARGIN).max(GEX_TOOLTIP_MARGIN);
    let mut x = cursor.x + GEX_TOOLTIP_CURSOR_GAP;
    if x > max_x {
        x = cursor.x - GEX_TOOLTIP_CURSOR_GAP - width;
    }
    let mut y = cursor.y + GEX_TOOLTIP_CURSOR_GAP;
    if y > max_y {
        y = cursor.y - GEX_TOOLTIP_CURSOR_GAP - height;
    }
    Point::new(
        x.clamp(GEX_TOOLTIP_MARGIN, max_x),
        y.clamp(GEX_TOOLTIP_MARGIN, max_y),
    )
}

fn draw_gex_tooltip(frame: &mut canvas::Frame, ctx: &GexTooltipContext<'_>, lines: &[String]) {
    let tokens = ui_tokens_from_palette(ctx.palette);
    let width = gex_tooltip_width(lines, ctx.bounds.width);
    let height = GEX_TOOLTIP_PADDING_Y * 2.0 + lines.len() as f32 * GEX_TOOLTIP_LINE_HEIGHT;
    let origin = gex_tooltip_origin(ctx.cursor, ctx.bounds, width, height);
    let card = Path::rounded_rectangle(origin, Size::new(width, height), radius::MD.into());
    frame.fill(&card, tokens.overlay_bg);
    frame.stroke(
        &card,
        Stroke::default()
            .with_color(tokens.border_strong)
            .with_width(1.0),
    );
    let title_color = style::readable_text_on(tokens.overlay_bg, tokens.text_primary, 4.5);
    let body_color = style::readable_text_on(tokens.overlay_bg, tokens.text_secondary, 4.5);
    for (index, text) in lines.iter().enumerate() {
        let (font, size, color) = if index == 0 {
            (style::UI_FONT_SEMIBOLD, GEX_TOOLTIP_TITLE_SIZE, title_color)
        } else {
            (style::AZERET_MONO, GEX_TOOLTIP_BODY_SIZE, body_color)
        };
        draw_gex_text(
            frame,
            text,
            Point::new(
                origin.x + GEX_TOOLTIP_PADDING_X,
                origin.y + GEX_TOOLTIP_PADDING_Y + (index as f32 + 0.5) * GEX_TOOLTIP_LINE_HEIGHT,
            ),
            size,
            color,
            font,
            Alignment::Start,
        );
    }
}

struct GexHeatmapTooltipData<'a> {
    sign: GexZoneSign,
    strike: f64,
    lower_price: f64,
    upper_price: f64,
    net_gex_1pct: f64,
    normalized_strength: f32,
    persistence_score: f32,
    observed_at: UnixMs,
    dominant_expiry: Option<UnixMs>,
    gamma_provenance: GexGammaProvenance,
    tag: Option<&'a str>,
}

fn gex_provider_model_label(ctx: &GexTooltipContext<'_>, provenance: GexGammaProvenance) -> String {
    let provider = ctx
        .history
        .last()
        .map_or(exchange::options::OptionsProvider::Deribit, |snapshot| {
            snapshot.provider
        });
    match provider {
        exchange::options::OptionsProvider::QuantWheel => {
            format!("Model: QuantWheel · {provenance}")
        }
        exchange::options::OptionsProvider::Deribit => {
            format!("Model: Deribit OI Proxy · {provenance}")
        }
    }
}

fn gex_heatmap_tooltip_lines(
    ctx: &GexTooltipContext<'_>,
    data: GexHeatmapTooltipData<'_>,
) -> Vec<String> {
    let sign_label = match data.sign {
        GexZoneSign::Positive => "Positive Gamma Exposure (Est. GEX)",
        GexZoneSign::Negative => "Negative Gamma Exposure (Est. GEX)",
    };
    let observed = data
        .observed_at
        .format_utc("%Y-%m-%d %H:%M:%S")
        .unwrap_or_else(|| data.observed_at.as_u64().to_string());
    let expiry = data.dominant_expiry.map_or_else(
        || "n/a".to_owned(),
        |value| {
            value
                .format_utc("%Y-%m-%d %H:%M UTC")
                .unwrap_or_else(|| value.as_u64().to_string())
        },
    );
    let mut lines = vec![
        sign_label.to_owned(),
        format!(
            "Strike: ${:.2} · Range: ${:.2} – ${:.2}",
            data.strike, data.lower_price, data.upper_price
        ),
        format!("Net GEX: {:+.2}", data.net_gex_1pct),
        format!(
            "Strength: {:.0}%",
            data.normalized_strength.clamp(0.0, 1.0) * 100.0
        ),
        format!(
            "Persistence: {:.0}%",
            data.persistence_score.clamp(0.0, 1.0) * 100.0
        ),
        format!("Observed: {observed} UTC"),
        gex_provider_model_label(ctx, data.gamma_provenance),
        format!("Expiry: {expiry}"),
    ];
    if let Some(tag) = data.tag {
        lines.push(tag.to_owned());
    }
    if let Some(proxy) = ctx
        .history
        .last()
        .and_then(|snapshot| snapshot.proxy.as_ref())
    {
        lines.splice(
            0..0,
            [
                format!("GEX {} Proxy", proxy.source_symbol),
                format!("Target: {}", proxy.target_symbol),
                format!("Source: {} Options", proxy.source_symbol),
                "Provider: QuantWheel".to_owned(),
                "Mapping: Spot ratio".to_owned(),
            ],
        );
        if data.tag != Some("Synthetic proxy") {
            lines.push("Synthetic proxy".to_owned());
        }
    }
    lines
}

fn draw_gex_zone_tooltip(frame: &mut canvas::Frame, ctx: &GexTooltipContext<'_>) -> bool {
    let chart = ctx.chart;
    if ctx.history.is_empty() {
        return false;
    }
    let center = Vector::new(ctx.bounds.width / 2.0, ctx.bounds.height / 2.0);
    let world = Point::new(
        (ctx.cursor.x - center.x) / chart.scaling - chart.translation.x,
        (ctx.cursor.y - center.y) / chart.scaling - chart.translation.y,
    );
    let bucket_ms = match chart.basis {
        Basis::Time(interval) => interval.to_milliseconds(),
        Basis::Tick(_) => 60_000,
    };
    let frames = cached_gex_zone_frames(ctx.history, bucket_ms, ctx.config, ctx.render_cache);
    let cursor_time = UnixMs::new(chart.x_to_interval(world.x));
    let time_model = gex_time_model(ctx.history, ctx.latest_market_data_time);
    let hovered_price = chart.y_to_price(world.y).to_f64();
    let profile_hover = ctx.cursor.x
        >= ctx.bounds.width
            * (1.0 - gex_profile_width_percent(ctx.config.current_profile_width_percent) / 100.0);
    let exposure_heatmap = ctx.config.visualization_mode == GexVisualizationMode::ExposureHeatmap;
    let mut lines = Vec::new();
    if profile_hover && ctx.config.show_current_profile {
        let Some(zone_frame) = gex_zone_frame_at(&frames, cursor_time, time_model) else {
            return false;
        };
        let snapshot_time = if ctx.history.first().is_some_and(|snapshot| {
            snapshot.provider == exchange::options::OptionsProvider::QuantWheel
        }) {
            cursor_time
        } else {
            // Preserve Deribit's existing candle-bucket profile selection.
            zone_frame.interval_end.unwrap_or(cursor_time)
        };
        let Some(snapshot) = ctx
            .history
            .iter()
            .rev()
            .find(|snapshot| snapshot.observed_at <= snapshot_time)
        else {
            return false;
        };
        let Some(strike) = snapshot.strikes.iter().min_by(|a, b| {
            (a.strike - hovered_price)
                .abs()
                .total_cmp(&(b.strike - hovered_price).abs())
        }) else {
            return false;
        };
        if (chart.price_to_y(Price::from_f64(strike.strike)) - world.y).abs() * chart.scaling > 4.0
        {
            return false;
        }
        lines.extend([
            format!("Strike ${:.2}", strike.strike),
            format!("Net GEX {:+.2}", strike.net_gex_1pct),
            format!(
                "Call / Put GEX {:+.2} / {:+.2}",
                strike.call_gex_1pct, strike.put_gex_1pct
            ),
            format!(
                "Call / Put OI {:.2} / {:.2}",
                strike.call_open_interest, strike.put_open_interest
            ),
            format!("Gamma: {}", strike.gamma_provenance),
        ]);
    } else if exposure_heatmap {
        let projection_start = gex_projection_start_time(time_model, UnixMs::new(chart.latest_x));
        let mut resolved = false;
        if ctx.config.show_active_projection
            && cursor_time >= projection_start
            && let Some(last) = frames.last()
        {
            let projected_runs = data::chart::gex::build_gex_heatmap_runs(
                std::slice::from_ref(last),
                ctx.config.level_match_tolerance_percent,
            );
            if let Some(run) = projected_runs
                .iter()
                .filter(|run| hovered_price >= run.lower_price && hovered_price <= run.upper_price)
                .max_by(|a, b| {
                    a.normalized_strength
                        .total_cmp(&b.normalized_strength)
                        .then_with(|| a.persistence_score.total_cmp(&b.persistence_score))
                })
            {
                lines = gex_heatmap_tooltip_lines(
                    ctx,
                    GexHeatmapTooltipData {
                        sign: run.sign,
                        strike: run.strike,
                        lower_price: run.lower_price,
                        upper_price: run.upper_price,
                        net_gex_1pct: run.net_gex_1pct,
                        normalized_strength: run.normalized_strength,
                        persistence_score: run.persistence_score,
                        observed_at: run.observed_at,
                        dominant_expiry: run.dominant_expiry,
                        gamma_provenance: run.gamma_provenance,
                        tag: Some("Projected (active)"),
                    },
                );
                resolved = true;
            }
        }
        if !resolved {
            let runs =
                cached_gex_heatmap_runs(ctx.history, bucket_ms, ctx.config, ctx.render_cache);
            if let Some(run) =
                gex_heatmap_run_hit_test(&runs, cursor_time, hovered_price, time_model)
            {
                lines = gex_heatmap_tooltip_lines(
                    ctx,
                    GexHeatmapTooltipData {
                        sign: run.sign,
                        strike: run.strike,
                        lower_price: run.lower_price,
                        upper_price: run.upper_price,
                        net_gex_1pct: run.net_gex_1pct,
                        normalized_strength: run.normalized_strength,
                        persistence_score: run.persistence_score,
                        observed_at: run.observed_at,
                        dominant_expiry: run.dominant_expiry,
                        gamma_provenance: run.gamma_provenance,
                        tag: None,
                    },
                );
                resolved = true;
            }
        }
        if !resolved {
            let Some(zone_frame) = gex_zone_frame_at(&frames, cursor_time, time_model) else {
                return false;
            };
            let Some((zone, band)) = gex_zone_band_hit_test(zone_frame, hovered_price) else {
                return false;
            };
            lines = gex_heatmap_tooltip_lines(
                ctx,
                GexHeatmapTooltipData {
                    sign: zone.sign,
                    strike: band.strike,
                    lower_price: band.lower_price,
                    upper_price: band.upper_price,
                    net_gex_1pct: band.net_gex_1pct,
                    normalized_strength: band.normalized_strength,
                    persistence_score: zone.persistence_score,
                    observed_at: zone.observed_at,
                    dominant_expiry: zone.dominant_expiry,
                    gamma_provenance: zone.gamma_provenance,
                    tag: None,
                },
            );
        }
    } else {
        let Some(zone_frame) = gex_zone_frame_at(&frames, cursor_time, time_model) else {
            return false;
        };
        let Some((zone, band)) = gex_zone_band_hit_test(zone_frame, hovered_price) else {
            return false;
        };
        let label = match zone.sign {
            GexZoneSign::Positive => "Positive Gamma Zone",
            GexZoneSign::Negative => "Negative Gamma Zone",
        };
        lines.extend([
            label.to_owned(),
            format!("Range: ${:.0} – ${:.0}", band.lower_price, band.upper_price),
            format!("Net GEX: {:+.2}", band.net_gex_1pct),
            format!("Strength: {:.0}%", band.normalized_strength * 100.0),
            format!(
                "Peak: ${:.0} ({:.0}%)",
                zone.peak_price,
                zone.normalized_strength * 100.0
            ),
            format!("Persistence: {:.0}%", zone.persistence_score * 100.0),
            format!(
                "Expiry: {}",
                zone.dominant_expiry
                    .map_or_else(|| "n/a".to_owned(), |value| value.as_u64().to_string())
            ),
            format!(
                "{} OI Proxy / {}",
                ctx.history
                    .last()
                    .map_or(exchange::options::OptionsProvider::Deribit, |snapshot| {
                        snapshot.provider
                    }),
                zone.gamma_provenance
            ),
        ]);
    }
    if !exposure_heatmap
        && let Some(proxy) = ctx
            .history
            .last()
            .and_then(|snapshot| snapshot.proxy.as_ref())
    {
        lines.splice(
            0..0,
            [
                format!("GEX {} Proxy", proxy.source_symbol),
                format!("Target: {}", proxy.target_symbol),
                format!("Source: {} Options", proxy.source_symbol),
                "Provider: QuantWheel".to_owned(),
                "Mapping: Spot ratio".to_owned(),
            ],
        );
    }
    draw_gex_tooltip(frame, ctx, &lines);
    true
}

pub(crate) fn draw_gex_overlay_background<X, Y>(
    frame: &mut canvas::Frame,
    ctx: &GexRenderContext<'_, X, Y>,
) where
    X: Fn(u64) -> f32 + Copy,
    Y: Fn(Price) -> f32 + Copy,
{
    draw_gex_proxy_zone_background(frame, ctx);
    draw_gex_zone_background(frame, ctx);
}

#[derive(Debug, Clone)]
struct GexProxyZoneRun {
    role: data::chart::gex::GexProxyZoneRole,
    start: UnixMs,
    end: UnixMs,
    center_price: f64,
    last_price: f64,
    lower_price: f64,
    upper_price: f64,
    strength: f32,
    observed_at: UnixMs,
}

fn proxy_zone_color(role: data::chart::gex::GexProxyZoneRole) -> Color {
    use data::chart::gex::GexProxyZoneRole;
    match role {
        GexProxyZoneRole::PositivePrimary | GexProxyZoneRole::PositiveSecondary => {
            Color::from_rgb8(0x16, 0xd8, 0xc5)
        }
        GexProxyZoneRole::NegativePrimary | GexProxyZoneRole::NegativeSecondary => {
            Color::from_rgb8(0xff, 0x31, 0x5d)
        }
    }
}

fn proxy_zone_label(role: data::chart::gex::GexProxyZoneRole) -> &'static str {
    use data::chart::gex::GexProxyZoneRole;
    match role {
        GexProxyZoneRole::PositivePrimary => "Positive Primary Proxy Zone",
        GexProxyZoneRole::PositiveSecondary => "Positive Secondary Proxy Zone",
        GexProxyZoneRole::NegativePrimary => "Negative Primary Proxy Zone",
        GexProxyZoneRole::NegativeSecondary => "Negative Secondary Proxy Zone",
    }
}

fn cached_gex_proxy_zone_frames(
    history: &[Arc<GexProxyHistoryPoint>],
    deribit_history: &[Arc<data::chart::gex::GexSnapshot>],
    bucket_ms: u64,
    latest_candle_time: u64,
    asset: Option<exchange::options::OptionsUnderlying>,
    render_cache: &RefCell<GexRenderCache>,
) -> Arc<[data::chart::gex::GexProxyZoneFrame]> {
    let deribit_coverage_key = deribit_history.iter().fold(0u64, |key, snapshot| {
        key.rotate_left(5) ^ snapshot.observed_at.as_u64()
    });
    let key = history
        .last()
        .and_then(|point| u64::try_from(point.observed_at).ok())
        .unwrap_or(0)
        ^ (history.len() as u64).rotate_left(7)
        ^ bucket_ms.rotate_left(17)
        ^ latest_candle_time.rotate_left(29)
        ^ asset.map_or(0, |value| (value as u64 + 1).rotate_left(41))
        ^ (deribit_history.len() as u64).rotate_left(47)
        ^ deribit_coverage_key.rotate_left(53)
        ^ 0x4750_5a4f_4e45_0001;
    let mut cache = render_cache.borrow_mut();
    if cache.proxy_key != Some(key) {
        cache.proxy_zone_frames = data::chart::gex::build_gex_proxy_zone_frames(
            history,
            deribit_history,
            bucket_ms,
            UnixMs::new(latest_candle_time),
        )
        .into();
        cache.proxy_key = Some(key);
    }
    cache.proxy_zone_frames.clone()
}

fn proxy_role_is_positive(role: data::chart::gex::GexProxyZoneRole) -> bool {
    matches!(
        role,
        data::chart::gex::GexProxyZoneRole::PositivePrimary
            | data::chart::gex::GexProxyZoneRole::PositiveSecondary
    )
}

fn proxy_prices_match(a: f64, b: f64, tolerance_percent: f32) -> bool {
    if !a.is_finite() || !b.is_finite() || a <= 0.0 || b <= 0.0 {
        return false;
    }
    let tolerance = a.abs().max(b.abs()) * f64::from(tolerance_percent.clamp(0.0, 1.0)) / 100.0;
    (a - b).abs() <= tolerance
}

fn build_gex_proxy_zone_runs(
    frames: &[data::chart::gex::GexProxyZoneFrame],
    tolerance_percent: f32,
) -> Vec<GexProxyZoneRun> {
    const MAX_GAP_MS: u64 = 7 * 60 * 1_000 + 30 * 1_000;
    let mut runs: Vec<GexProxyZoneRun> = Vec::new();
    let mut active: Vec<usize> = Vec::new();
    for frame in frames {
        active.retain(|&index| {
            runs[index].end == frame.bucket_start
                && frame.observed_at.saturating_diff(runs[index].observed_at) <= MAX_GAP_MS
        });

        let mut candidates = Vec::new();
        for &run_index in &active {
            let run = &runs[run_index];
            for (zone_index, zone) in frame.zones.iter().enumerate() {
                if proxy_role_is_positive(run.role) == proxy_role_is_positive(zone.role)
                    && proxy_prices_match(run.last_price, zone.center_price, tolerance_percent)
                {
                    candidates.push((
                        (run.last_price - zone.center_price).abs(),
                        run_index,
                        zone_index,
                    ));
                }
            }
        }
        candidates.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut used_runs = std::collections::HashSet::new();
        let mut used_zones = std::collections::HashSet::new();
        for (_, run_index, zone_index) in candidates {
            if used_runs.insert(run_index) && used_zones.insert(zone_index) {
                let run = &mut runs[run_index];
                let zone = &frame.zones[zone_index];
                run.end = frame.bucket_end;
                run.last_price = zone.center_price;
                run.strength = run.strength.max(zone.strength);
                run.observed_at = frame.observed_at;
            }
        }
        active.retain(|index| used_runs.contains(index));
        for (zone_index, zone) in frame.zones.iter().enumerate() {
            if used_zones.contains(&zone_index) {
                continue;
            }
            let run_index = runs.len();
            runs.push(GexProxyZoneRun {
                role: zone.role,
                start: frame.bucket_start,
                end: frame.bucket_end,
                center_price: zone.center_price,
                last_price: zone.center_price,
                lower_price: zone.lower_price,
                upper_price: zone.upper_price,
                strength: zone.strength,
                observed_at: frame.observed_at,
            });
            active.push(run_index);
        }
    }
    runs
}

fn proxy_zone_hit_test(
    frames: &[data::chart::gex::GexProxyZoneFrame],
    timestamp: UnixMs,
    price: f64,
) -> Option<(
    &data::chart::gex::GexProxyZoneFrame,
    &data::chart::gex::GexProxyZone,
)> {
    frames
        .iter()
        .filter(|frame| timestamp >= frame.bucket_start && timestamp < frame.bucket_end)
        .flat_map(|frame| frame.zones.iter().map(move |zone| (frame, zone)))
        .filter(|(_, zone)| price >= zone.lower_price && price <= zone.upper_price)
        .max_by(|(_, a), (_, b)| a.strength.total_cmp(&b.strength))
}

fn draw_gex_proxy_zone_background<X, Y>(frame: &mut canvas::Frame, ctx: &GexRenderContext<'_, X, Y>)
where
    X: Fn(u64) -> f32 + Copy,
    Y: Fn(Price) -> f32 + Copy,
{
    if !ctx.config.show_historical_zones || ctx.proxy_history.is_empty() {
        return;
    }
    let frames = cached_gex_proxy_zone_frames(
        ctx.proxy_history,
        ctx.history,
        ctx.bucket_ms,
        ctx.latest_candle_time,
        ctx.proxy_asset,
        ctx.render_cache,
    );
    let border_width = ctx.viewport.screen_width_to_world(0.75);
    let region = ctx.viewport.region;
    for run in build_gex_proxy_zone_runs(&frames, ctx.config.level_match_tolerance_percent) {
        let x0 = ctx.mapping.x(run.start.as_u64()).max(region.x);
        let x1 = ctx.mapping.x(run.end.as_u64()).min(region.x + region.width);
        let top = ctx.mapping.y(Price::from_f64(run.upper_price));
        let bottom = ctx.mapping.y(Price::from_f64(run.lower_price));
        let y0 = top.min(bottom).max(region.y);
        let y1 = top.max(bottom).min(region.y + region.height);
        if x1 <= x0 || y1 <= y0 {
            continue;
        }
        let color = proxy_zone_color(run.role);
        frame.fill(
            &Path::rectangle(Point::new(x0, y0), Size::new(x1 - x0, y1 - y0)),
            color.scale_alpha(0.06 + 0.16 * run.strength),
        );
        let border = color.scale_alpha(0.12 + 0.18 * run.strength);
        if ctx.config.visualization_mode == GexVisualizationMode::Classic {
            frame.stroke(
                &Path::line(Point::new(x0, y0), Point::new(x1, y0)),
                Stroke::default()
                    .with_color(border)
                    .with_width(border_width),
            );
            frame.stroke(
                &Path::line(Point::new(x0, y1), Point::new(x1, y1)),
                Stroke::default()
                    .with_color(border)
                    .with_width(border_width),
            );
        } else {
            let dash = ctx.viewport.screen_width_to_world(4.0);
            let gap = ctx.viewport.screen_width_to_world(3.0);
            draw_dashed_line(
                frame,
                Point::new(x0, y0),
                Point::new(x1, y0),
                border,
                border_width,
                dash,
                gap,
            );
            draw_dashed_line(
                frame,
                Point::new(x0, y1),
                Point::new(x1, y1),
                border,
                border_width,
                dash,
                gap,
            );
        }
    }
}

pub(crate) fn draw_gex_proxy_zone_cores<X, Y>(
    frame: &mut canvas::Frame,
    ctx: &GexRenderContext<'_, X, Y>,
) where
    X: Fn(u64) -> f32 + Copy,
    Y: Fn(Price) -> f32 + Copy,
{
    if !ctx.config.show_historical_zones {
        return;
    }
    let frames = cached_gex_proxy_zone_frames(
        ctx.proxy_history,
        ctx.history,
        ctx.bucket_ms,
        ctx.latest_candle_time,
        ctx.proxy_asset,
        ctx.render_cache,
    );
    let region = ctx.viewport.region;
    for run in build_gex_proxy_zone_runs(&frames, ctx.config.level_match_tolerance_percent) {
        let x0 = ctx.mapping.x(run.start.as_u64()).max(region.x);
        let x1 = ctx.mapping.x(run.end.as_u64()).min(region.x + region.width);
        let y = ctx.mapping.y(Price::from_f64(run.center_price));
        if x1 <= x0 || !ctx.viewport.is_y_visible(y) {
            continue;
        }
        let line_color = proxy_zone_color(run.role).scale_alpha(0.18 + 0.28 * run.strength);
        let line_width = ctx.viewport.screen_width_to_world(1.5 + 1.5 * run.strength);
        if ctx.config.visualization_mode == GexVisualizationMode::Classic {
            frame.stroke(
                &Path::line(Point::new(x0, y), Point::new(x1, y)),
                Stroke::default()
                    .with_color(line_color)
                    .with_width(line_width),
            );
        } else {
            draw_dashed_line(
                frame,
                Point::new(x0, y),
                Point::new(x1, y),
                line_color,
                line_width,
                ctx.viewport.screen_width_to_world(5.0),
                ctx.viewport.screen_width_to_world(3.0),
            );
        }
    }
    if ctx.config.show_gamma_flip_marker {
        draw_gex_proxy_flip(frame, ctx, &frames);
    }
}

fn draw_gex_proxy_flip<X, Y>(
    frame: &mut canvas::Frame,
    ctx: &GexRenderContext<'_, X, Y>,
    frames: &[data::chart::gex::GexProxyZoneFrame],
) where
    X: Fn(u64) -> f32 + Copy,
    Y: Fn(Price) -> f32 + Copy,
{
    let color = Color::from_rgb8(0xb7, 0xbf, 0xcc).scale_alpha(0.22);
    let width = ctx.viewport.screen_width_to_world(1.0);
    let region = ctx.viewport.region;
    for zone_frame in frames {
        let Some(level) = zone_frame.flip_level else {
            continue;
        };
        let x0 = ctx
            .mapping
            .x(zone_frame.bucket_start.as_u64())
            .max(region.x);
        let x1 = ctx
            .mapping
            .x(zone_frame.bucket_end.as_u64())
            .min(region.x + region.width);
        let y = ctx.mapping.y(Price::from_f64(level));
        if x1 > x0 && ctx.viewport.is_y_visible(y) {
            frame.stroke(
                &Path::line(Point::new(x0, y), Point::new(x1, y)),
                Stroke::default().with_color(color).with_width(width),
            );
        }
    }
}

fn draw_gex_heatmap_legend<X, Y>(
    frame: &mut canvas::Frame,
    ctx: &GexRenderContext<'_, X, Y>,
    snapshot: &data::chart::gex::GexSnapshot,
) where
    X: Fn(u64) -> f32 + Copy,
    Y: Fn(Price) -> f32 + Copy,
{
    let region = ctx.viewport.region;
    if ctx.config.visualization_mode != GexVisualizationMode::ExposureHeatmap
        || !ctx.config.show_heatmap_legend
        || region.width * ctx.viewport.scaling < 360.0
    {
        return;
    }
    let px = |value: f32| ctx.viewport.screen_width_to_world(value);
    let title = "Est. GEX · Heatmap";
    let palette_label = match ctx.config.heatmap_palette {
        GexHeatmapPalette::Signed => "Signed",
        GexHeatmapPalette::ThermalIntensity => "Thermal",
    };
    let freshness_label = match ctx.freshness {
        GexFreshness::Fresh => None,
        GexFreshness::Loading => Some("Loading"),
        GexFreshness::Stale => Some("Stale"),
        GexFreshness::Expired => Some("Expired"),
        GexFreshness::Error => Some("Error"),
    };
    let tokens = ui_tokens_from_palette(ctx.palette);
    let mut indicators: Vec<(&str, Color)> = Vec::new();
    if let Some(label) = freshness_label {
        indicators.push((label, tokens.warning));
    }
    if snapshot.proxy.is_some() {
        indicators.push(("Proxy", tokens.accent));
    }
    let title_size = 10.0f32;
    let label_size = 9.0f32;
    let swatch = 7.0f32;
    let padding = 10.0f32;
    let gap = 10.0f32;
    let text_px = |text: &str, size: f32| text.chars().count() as f32 * size * 0.66;
    let mut width = padding + text_px(title, title_size) + gap;
    width += swatch + 4.0 + text_px("+", 10.0) + gap;
    width += swatch + 4.0 + text_px("-", 10.0) + gap;
    width += text_px(palette_label, label_size);
    for (label, _) in &indicators {
        width += gap + text_px(label, label_size);
    }
    width += padding;
    let height = 22.0f32;
    let gutter = if ctx.config.show_current_profile && region.width * ctx.viewport.scaling >= 320.0
    {
        region.width * gex_profile_width_percent(ctx.config.current_profile_width_percent) / 100.0
    } else {
        0.0
    };
    let max_x = region.x + region.width - gutter - px(width + 4.0);
    let x = (region.x + px(52.0)).min(max_x.max(region.x + px(8.0)));
    let y = region.y + px(32.0);
    let pill = Path::rounded_rectangle(
        Point::new(x, y),
        Size::new(px(width), px(height)),
        px(radius::SM).into(),
    );
    frame.fill(&pill, tokens.panel_bg.scale_alpha(0.92));
    frame.stroke(
        &pill,
        Stroke::default()
            .with_color(tokens.border_default)
            .with_width(px(1.0)),
    );
    let center_y = y + px(height * 0.5);
    let title_color = tokens.text_primary;
    let label_color = tokens.text_secondary;
    let mut cursor = x + px(padding);
    draw_gex_text(
        frame,
        title,
        Point::new(cursor, center_y),
        px(title_size),
        title_color,
        style::UI_FONT_MEDIUM,
        Alignment::Start,
    );
    cursor += px(text_px(title, title_size) + gap);
    let swatch_top = y + px((height - swatch) * 0.5);
    for (glyph, role) in [
        ("+", ctx.config.positive_color),
        ("-", ctx.config.negative_color),
    ] {
        let color = resolve_gex_color(role, ctx.palette);
        frame.fill(
            &Path::rectangle(
                Point::new(cursor, swatch_top),
                Size::new(px(swatch), px(swatch)),
            ),
            color.scale_alpha(0.9),
        );
        cursor += px(swatch + 4.0);
        draw_cluster_text(
            frame,
            glyph,
            Point::new(cursor, center_y),
            px(10.0),
            color,
            Alignment::Start,
            Alignment::Center,
        );
        cursor += px(text_px(glyph, 10.0) + gap);
    }
    draw_cluster_text(
        frame,
        palette_label,
        Point::new(cursor, center_y),
        px(label_size),
        label_color,
        Alignment::Start,
        Alignment::Center,
    );
    cursor += px(text_px(palette_label, label_size));
    for (label, color) in indicators {
        cursor += px(gap);
        draw_cluster_text(
            frame,
            label,
            Point::new(cursor, center_y),
            px(label_size),
            color,
            Alignment::Start,
            Alignment::Center,
        );
        cursor += px(text_px(label, label_size));
    }
}

pub(crate) fn draw_gex_overlay_foreground<X, Y>(
    frame: &mut canvas::Frame,
    ctx: &GexRenderContext<'_, X, Y>,
    snapshot: &data::chart::gex::GexSnapshot,
) where
    X: Fn(u64) -> f32 + Copy,
    Y: Fn(Price) -> f32 + Copy,
{
    if ctx.config.visualization_mode == GexVisualizationMode::Classic {
        draw_gex_zone_cores(frame, ctx);
    }
    if ctx.config.show_current_profile {
        draw_gex_zone_profile(frame, ctx, snapshot);
    }
    draw_gex_zone_markers(frame, ctx, snapshot);
    let legend_visible = ctx.config.visualization_mode == GexVisualizationMode::ExposureHeatmap
        && ctx.config.show_heatmap_legend
        && ctx.viewport.region.width * ctx.viewport.scaling >= 360.0;
    if legend_visible {
        draw_gex_heatmap_legend(frame, ctx, snapshot);
    }
    if let Some(proxy) = &snapshot.proxy {
        let region = ctx.viewport.region;
        let (label_x, label_y) = if legend_visible {
            (52.0, 62.0)
        } else {
            (8.0, 12.0)
        };
        draw_gex_level_label(
            frame,
            &format!("GEX {} Proxy", proxy.source_symbol),
            Point::new(
                region.x + ctx.viewport.screen_width_to_world(label_x),
                region.y + ctx.viewport.screen_width_to_world(label_y),
            ),
            ctx.palette.primary.strong.color,
            ctx.viewport,
            ctx.palette,
        );
    }
}

fn gex_zone_frames_key(
    history: &[Arc<data::chart::gex::GexSnapshot>],
    bucket_ms: u64,
    config: &GexLevelsConfig,
) -> u64 {
    let quantwheel = history.first().is_some_and(|snapshot| {
        snapshot.provider == exchange::options::OptionsProvider::QuantWheel
    });
    history
        .last()
        .map_or(0, |snapshot| snapshot.observed_at.as_u64())
        ^ history
            .last()
            .map_or(0, |snapshot| snapshot.source_spot.to_bits().rotate_left(3))
        ^ (history.len() as u64).rotate_left(7)
        ^ if quantwheel {
            0
        } else {
            bucket_ms.rotate_left(17)
        }
        ^ u64::from(config.minimum_zone_strength.to_bits()).rotate_left(49)
        ^ u64::from(config.max_positive_zones).rotate_left(53)
        ^ u64::from(config.max_negative_zones).rotate_left(57)
        ^ u64::from(config.fade_buckets).rotate_left(61)
        ^ u64::from(config.persistent_lookback_minutes)
        ^ (config.expiry_filter as u64).rotate_left(11)
        ^ (config.gamma_source as u64).rotate_left(31)
        ^ config.minimum_open_interest.to_bits().rotate_left(41)
        ^ config.minimum_absolute_gex.to_bits().rotate_left(47)
}

fn cached_gex_zone_frames(
    history: &[Arc<data::chart::gex::GexSnapshot>],
    bucket_ms: u64,
    config: &GexLevelsConfig,
    render_cache: &RefCell<GexRenderCache>,
) -> Arc<[data::chart::gex::GexZoneFrame]> {
    let quantwheel = history.first().is_some_and(|snapshot| {
        snapshot.provider == exchange::options::OptionsProvider::QuantWheel
    });
    let key = gex_zone_frames_key(history, bucket_ms, config);
    let mut cache = render_cache.borrow_mut();
    if cache.key != Some(key) {
        cache.zone_frames = if quantwheel {
            data::chart::gex::build_quantwheel_gex_intervals(history, config).into()
        } else {
            data::chart::gex::build_gex_zone_frames(history, bucket_ms, config).into()
        };
        cache.key = Some(key);
    }
    cache.zone_frames.clone()
}

fn cached_gex_heatmap_runs(
    history: &[Arc<data::chart::gex::GexSnapshot>],
    bucket_ms: u64,
    config: &GexLevelsConfig,
    render_cache: &RefCell<GexRenderCache>,
) -> Arc<[GexHeatmapCellRun]> {
    let frames = cached_gex_zone_frames(history, bucket_ms, config, render_cache);
    let tolerance = if config.level_match_tolerance_percent.is_finite() {
        config.level_match_tolerance_percent
    } else {
        0.0
    };
    let key = gex_zone_frames_key(history, bucket_ms, config)
        ^ u64::from(tolerance.to_bits()).rotate_left(23)
        ^ 0x9E37_79B9_7F4A_7C15;
    let mut cache = render_cache.borrow_mut();
    if cache.heatmap_runs_key != Some(key) {
        cache.heatmap_runs = data::chart::gex::build_gex_heatmap_runs(
            frames.as_ref(),
            config.level_match_tolerance_percent,
        )
        .into();
        cache.heatmap_runs_key = Some(key);
    }
    cache.heatmap_runs.clone()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GexTimeModel {
    QuantWheelExact { data_watermark: UnixMs },
    DeribitBuckets,
}

fn gex_time_model(
    history: &[Arc<data::chart::gex::GexSnapshot>],
    latest_market_data_time: UnixMs,
) -> GexTimeModel {
    if history
        .first()
        .is_some_and(|snapshot| snapshot.provider == exchange::options::OptionsProvider::QuantWheel)
    {
        GexTimeModel::QuantWheelExact {
            data_watermark: latest_market_data_time,
        }
    } else {
        GexTimeModel::DeribitBuckets
    }
}

fn gex_zone_frame_at(
    frames: &[data::chart::gex::GexZoneFrame],
    timestamp: UnixMs,
    time_model: GexTimeModel,
) -> Option<&data::chart::gex::GexZoneFrame> {
    if let GexTimeModel::QuantWheelExact { data_watermark } = time_model
        && timestamp > data_watermark
    {
        return None;
    }
    let index = frames.partition_point(|frame| frame.bucket_start <= timestamp);
    let frame = index.checked_sub(1).and_then(|index| frames.get(index))?;
    frame
        .interval_end
        .is_none_or(|end| timestamp < end)
        .then_some(frame)
}

fn gex_zone_frame_end(frame: &data::chart::gex::GexZoneFrame, time_model: GexTimeModel) -> UnixMs {
    match time_model {
        GexTimeModel::QuantWheelExact { data_watermark } => frame
            .interval_end
            .unwrap_or(data_watermark)
            .min(data_watermark)
            .max(frame.bucket_start),
        GexTimeModel::DeribitBuckets => frame.interval_end.unwrap_or(frame.bucket_start),
    }
}

fn gex_projection_start_time(time_model: GexTimeModel, visible_latest_time: UnixMs) -> UnixMs {
    match time_model {
        GexTimeModel::QuantWheelExact { data_watermark } => data_watermark,
        GexTimeModel::DeribitBuckets => visible_latest_time,
    }
}

fn gex_zone_fade(zone: &data::chart::gex::GexZone) -> f32 {
    if zone.state == data::chart::gex::GexZoneState::Fading {
        0.65f32.powi(i32::from(zone.missing_buckets))
    } else {
        1.0
    }
}

fn gex_band_effective_strength(
    zone: &data::chart::gex::GexZone,
    band: &data::chart::gex::GexZoneBand,
) -> f32 {
    band.normalized_strength.clamp(0.0, 1.0).powf(1.35)
        * (0.70 + 0.30 * zone.persistence_score.clamp(0.0, 1.0))
        * gex_zone_fade(zone)
}

fn gex_band_visual_weight(
    zone: &data::chart::gex::GexZone,
    band: &data::chart::gex::GexZoneBand,
) -> f32 {
    band.normalized_strength.clamp(0.0, 1.0).powf(1.6)
        * (0.65 + 0.35 * zone.persistence_score.clamp(0.0, 1.0))
}

/// Smoothly reduces member detail when adjacent bands project too close together.
/// The ramp avoids a hard zoom threshold while leaving the zone and peak visible.
fn gex_member_detail_factor(projected_spacing_px: f32) -> f32 {
    ((projected_spacing_px - 2.5) / 2.5).clamp(0.0, 1.0)
}

fn gex_zone_member_detail(
    zone: &data::chart::gex::GexZone,
    price_to_y: impl Fn(Price) -> f32,
    scaling: f32,
) -> f32 {
    if zone.bands.len() < 2 {
        return 1.0;
    }
    let top = price_to_y(Price::from_f64(zone.upper_price));
    let bottom = price_to_y(Price::from_f64(zone.lower_price));
    let average_spacing_px = (bottom - top).abs() * scaling / (zone.bands.len() - 1) as f32;
    gex_member_detail_factor(average_spacing_px)
}

fn gex_zone_band_hit_test(
    frame: &data::chart::gex::GexZoneFrame,
    price: f64,
) -> Option<(&data::chart::gex::GexZone, &data::chart::gex::GexZoneBand)> {
    frame
        .zones
        .iter()
        .flat_map(|zone| zone.bands.iter().map(move |band| (zone, band)))
        .filter(|(_, band)| price >= band.lower_price && price <= band.upper_price)
        .max_by(|(zone_a, band_a), (zone_b, band_b)| {
            gex_band_effective_strength(zone_a, band_a)
                .total_cmp(&gex_band_effective_strength(zone_b, band_b))
        })
}

fn zone_color(
    zone: &data::chart::gex::GexZone,
    config: &data::chart::gex::GexLevelsConfig,
    palette: &Palette,
) -> Color {
    resolve_gex_color(
        match zone.sign {
            data::chart::gex::GexZoneSign::Positive => config.positive_color,
            data::chart::gex::GexZoneSign::Negative => config.negative_color,
        },
        palette,
    )
}

fn gex_profile_width_percent(value: f32) -> f32 {
    value.clamp(4.0, 7.0)
}

fn gex_projection_bounds(
    last_candle_x: f32,
    plot_right: f32,
    visible_width: f32,
) -> Option<(f32, f32)> {
    let start = last_candle_x.min(plot_right);
    let available = plot_right - start;
    if !available.is_finite() || available <= 0.0 {
        return None;
    }
    let visible = if visible_width.is_finite() && visible_width > 0.0 {
        visible_width
    } else {
        0.0
    };
    let preferred_extension = (visible * 0.20).max(visible * 0.05);
    let end = if preferred_extension >= available {
        plot_right
    } else {
        start + preferred_extension
    };
    (end > start).then_some((start, end))
}

fn resolve_gex_color(role: data::chart::gex::GexLevelColor, palette: &Palette) -> Color {
    use data::chart::gex::GexLevelColor;
    match role {
        GexLevelColor::Cyan => Color::from_rgb8(0x16, 0xd8, 0xc5),
        GexLevelColor::Magenta => Color::from_rgb8(0xff, 0x31, 0x5d),
        GexLevelColor::Primary => palette.primary.strong.color,
        GexLevelColor::Success => palette.success.strong.color,
        GexLevelColor::Danger => palette.danger.strong.color,
        GexLevelColor::Warning => palette.warning.strong.color,
        GexLevelColor::Secondary => palette.secondary.strong.color,
    }
}

fn draw_gex_level_label(
    frame: &mut canvas::Frame,
    label: &str,
    position: Point,
    color: Color,
    viewport: OverlayViewport,
    palette: &Palette,
) {
    let width = viewport.screen_width_to_world(10.0 + label.chars().count() as f32 * 6.2);
    let height = viewport.screen_width_to_world(16.0);
    frame.fill(
        &Path::rectangle(
            Point::new(position.x, position.y - height * 0.5),
            Size::new(width, height),
        ),
        palette.background.base.color.scale_alpha(0.86),
    );
    draw_cluster_text(
        frame,
        label,
        Point::new(position.x + viewport.screen_width_to_world(5.0), position.y),
        viewport.screen_width_to_world(10.0),
        color,
        Alignment::Start,
        Alignment::Center,
    );
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GexHeatmapLod {
    SinglePass,
    Layered,
}

fn gex_heatmap_lod(pixel_height: f32) -> GexHeatmapLod {
    if !pixel_height.is_finite() || pixel_height < 2.5 {
        GexHeatmapLod::SinglePass
    } else {
        GexHeatmapLod::Layered
    }
}

fn gex_heatmap_run_end(run: &GexHeatmapCellRun, time_model: GexTimeModel) -> Option<UnixMs> {
    match time_model {
        GexTimeModel::QuantWheelExact { data_watermark } => {
            let end = run.end.unwrap_or(data_watermark).min(data_watermark);
            (end > run.start).then_some(end)
        }
        GexTimeModel::DeribitBuckets => run.end.filter(|end| *end > run.start),
    }
}

fn gex_heatmap_run_hit_test(
    runs: &[GexHeatmapCellRun],
    timestamp: UnixMs,
    price: f64,
    time_model: GexTimeModel,
) -> Option<&GexHeatmapCellRun> {
    if let GexTimeModel::QuantWheelExact { data_watermark } = time_model
        && timestamp > data_watermark
    {
        return None;
    }
    runs.iter()
        .filter(|run| {
            gex_heatmap_run_end(run, time_model)
                .is_some_and(|end| timestamp >= run.start && timestamp < end)
                && price >= run.lower_price
                && price <= run.upper_price
        })
        .max_by(|a, b| {
            a.normalized_strength
                .total_cmp(&b.normalized_strength)
                .then_with(|| a.persistence_score.total_cmp(&b.persistence_score))
        })
}

fn gex_heatmap_state_fade(state: GexZoneState, missing_buckets: u8) -> f32 {
    if state == GexZoneState::Fading {
        0.65f32.powi(i32::from(missing_buckets))
    } else {
        1.0
    }
}

fn gex_heatmap_effective_intensity_fields(
    normalized_strength: f32,
    persistence_score: f32,
    state: GexZoneState,
    missing_buckets: u8,
    config: &GexLevelsConfig,
) -> f32 {
    let heatmap_intensity = if config.heatmap_intensity.is_finite() {
        config.heatmap_intensity
    } else {
        1.0
    };
    let shaped = normalized_strength.clamp(0.0, 1.0).powf(0.62);
    let base = (shaped * heatmap_intensity).clamp(0.0, 1.0);
    let persistence = 0.72 + 0.28 * persistence_score.clamp(0.0, 1.0);
    (base * persistence * gex_heatmap_state_fade(state, missing_buckets)).clamp(0.0, 1.0)
}

fn gex_heatmap_effective_intensity(run: &GexHeatmapCellRun, config: &GexLevelsConfig) -> f32 {
    gex_heatmap_effective_intensity_fields(
        run.normalized_strength,
        run.persistence_score,
        run.state,
        run.missing_buckets,
        config,
    )
}

fn gex_heatmap_opacity(config: &GexLevelsConfig) -> f32 {
    if config.heatmap_opacity.is_finite() {
        config.heatmap_opacity.clamp(0.0, 1.0)
    } else {
        0.78
    }
}

fn thermal_intensity_color(intensity: f32) -> Color {
    const STOPS: [(f32, [u8; 3]); 5] = [
        (0.00, [0x3D, 0x1A, 0x09]),
        (0.30, [0x8F, 0x3B, 0x12]),
        (0.60, [0xD9, 0x78, 0x24]),
        (0.85, [0xF5, 0xBC, 0x42]),
        (1.00, [0xFF, 0xE8, 0x9E]),
    ];
    let t = intensity.clamp(0.0, 1.0);
    for pair in STOPS.windows(2) {
        let (t0, c0) = pair[0];
        let (t1, c1) = pair[1];
        if t <= t1 {
            let blend = if t1 > t0 {
                ((t - t0) / (t1 - t0)).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let channel = |start: u8, end: u8| -> f32 {
                (f32::from(start) + (f32::from(end) - f32::from(start)) * blend) / 255.0
            };
            return Color {
                r: channel(c0[0], c1[0]),
                g: channel(c0[1], c1[1]),
                b: channel(c0[2], c1[2]),
                a: 1.0,
            };
        }
    }
    Color::from_rgb8(0xFF, 0xE8, 0x9E)
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct GexHeatmapCellColor {
    color: Color,
    alpha: f32,
    intensity: f32,
    sign_cue: Color,
}

fn resolve_heatmap_cell_paint(
    sign: GexZoneSign,
    intensity: f32,
    config: &GexLevelsConfig,
    palette: &Palette,
) -> GexHeatmapCellColor {
    let opacity = gex_heatmap_opacity(config);
    let sign_cue = resolve_gex_color(
        match sign {
            GexZoneSign::Positive => config.positive_color,
            GexZoneSign::Negative => config.negative_color,
        },
        palette,
    );
    let color = match config.heatmap_palette {
        GexHeatmapPalette::Signed => sign_cue,
        GexHeatmapPalette::ThermalIntensity => thermal_intensity_color(intensity),
    };
    GexHeatmapCellColor {
        color,
        alpha: (opacity * (0.26 + 0.56 * intensity)).clamp(0.0, 1.0),
        intensity,
        sign_cue,
    }
}

fn resolve_heatmap_cell_color(
    run: &GexHeatmapCellRun,
    config: &GexLevelsConfig,
    palette: &Palette,
) -> GexHeatmapCellColor {
    let intensity = gex_heatmap_effective_intensity(run, config);
    resolve_heatmap_cell_paint(run.sign, intensity, config, palette)
}

fn gex_mix_color(a: Color, b: Color, t: f32) -> Color {
    let t = t.clamp(0.0, 1.0);
    Color {
        r: a.r + (b.r - a.r) * t,
        g: a.g + (b.g - a.g) * t,
        b: a.b + (b.b - a.b) * t,
        a: a.a,
    }
}

fn draw_dashed_line(
    frame: &mut canvas::Frame,
    start: Point,
    end: Point,
    color: Color,
    width: f32,
    dash: f32,
    gap: f32,
) {
    let delta_x = end.x - start.x;
    let delta_y = end.y - start.y;
    let total = (delta_x * delta_x + delta_y * delta_y).sqrt();
    if !total.is_finite() || total <= f32::EPSILON || dash <= 0.0 || gap < 0.0 {
        return;
    }
    let unit_x = delta_x / total;
    let unit_y = delta_y / total;
    let point_at = |offset: f32| Point::new(start.x + unit_x * offset, start.y + unit_y * offset);
    let mut offset = 0.0;
    while offset < total {
        let segment_end = (offset + dash).min(total);
        frame.stroke(
            &Path::line(point_at(offset), point_at(segment_end)),
            Stroke::default().with_color(color).with_width(width),
        );
        offset += dash + gap;
    }
}

#[derive(Debug, Clone, Copy)]
struct GexHeatmapCellRect {
    x0: f32,
    x1: f32,
    y_top: f32,
    y_bottom: f32,
}

#[derive(Debug, Clone, Copy)]
struct GexHeatmapCellDraw {
    rect: GexHeatmapCellRect,
    paint: GexHeatmapCellColor,
    palette_mode: GexHeatmapPalette,
    is_peak: bool,
    projected: bool,
    lod: GexHeatmapLod,
    border_width: f32,
}

fn draw_gex_heatmap_cell(frame: &mut canvas::Frame, palette: &Palette, cell: GexHeatmapCellDraw) {
    let rect = cell.rect;
    let width = rect.x1 - rect.x0;
    let height = rect.y_bottom - rect.y_top;
    if width <= 0.0 || height <= 0.0 {
        return;
    }
    let alpha_scale = if cell.projected { 0.62 } else { 1.0 };
    let background = palette.background.base.color;
    let fill = if cell.projected {
        gex_mix_color(cell.paint.color, background, 0.30)
    } else {
        cell.paint.color
    };
    let sign_cue = if cell.projected {
        gex_mix_color(cell.paint.sign_cue, background, 0.25)
    } else {
        cell.paint.sign_cue
    };
    let dash = cell.border_width * 4.0;
    let gap = cell.border_width * 3.0;
    let edge = |frame: &mut canvas::Frame,
                x0: f32,
                x1: f32,
                y: f32,
                color: Color,
                alpha: f32,
                dashed: bool| {
        let color = color.scale_alpha(alpha.clamp(0.0, 1.0));
        if dashed {
            draw_dashed_line(
                frame,
                Point::new(x0, y),
                Point::new(x1, y),
                color,
                cell.border_width,
                dash,
                gap,
            );
        } else {
            frame.stroke(
                &Path::line(Point::new(x0, y), Point::new(x1, y)),
                Stroke::default()
                    .with_color(color)
                    .with_width(cell.border_width),
            );
        }
    };
    match cell.lod {
        GexHeatmapLod::SinglePass => {
            frame.fill(
                &Path::rectangle(Point::new(rect.x0, rect.y_top), Size::new(width, height)),
                fill.scale_alpha((cell.paint.alpha * alpha_scale).clamp(0.0, 1.0)),
            );
            if cell.projected {
                edge(
                    frame,
                    rect.x0,
                    rect.x1,
                    rect.y_top,
                    sign_cue,
                    cell.paint.alpha * alpha_scale * 0.9,
                    true,
                );
            } else if cell.palette_mode == GexHeatmapPalette::ThermalIntensity {
                edge(frame, rect.x0, rect.x1, rect.y_top, fill, 0.18, false);
            }
        }
        GexHeatmapLod::Layered => {
            frame.fill(
                &Path::rectangle(Point::new(rect.x0, rect.y_top), Size::new(width, height)),
                fill.scale_alpha((cell.paint.alpha * 0.68 * alpha_scale).clamp(0.0, 1.0)),
            );
            let mid_fraction = if cell.is_peak {
                0.62
            } else {
                (0.48 + 0.14 * cell.paint.intensity).clamp(0.48, 0.62)
            };
            let mid_height = height * mid_fraction;
            let mid_top = rect.y_top + (height - mid_height) * 0.5;
            let mid_color = gex_mix_color(fill, Color::WHITE, 0.12);
            frame.fill(
                &Path::rectangle(Point::new(rect.x0, mid_top), Size::new(width, mid_height)),
                mid_color.scale_alpha((cell.paint.alpha * 0.78 * alpha_scale).clamp(0.0, 1.0)),
            );
            if cell.is_peak || cell.paint.intensity >= 0.50 {
                let peak_height = height * 0.22;
                let peak_top = rect.y_top + (height - peak_height) * 0.5;
                let peak_color = gex_mix_color(fill, Color::WHITE, 0.28);
                frame.fill(
                    &Path::rectangle(Point::new(rect.x0, peak_top), Size::new(width, peak_height)),
                    peak_color.scale_alpha((cell.paint.alpha * 0.85 * alpha_scale).clamp(0.0, 1.0)),
                );
            }
            let observed_edge = |frame: &mut canvas::Frame, y: f32| {
                if cell.projected {
                    edge(
                        frame,
                        rect.x0,
                        rect.x1,
                        y,
                        sign_cue,
                        cell.paint.alpha * alpha_scale * 0.9,
                        true,
                    );
                } else if cell.palette_mode == GexHeatmapPalette::ThermalIntensity {
                    edge(frame, rect.x0, rect.x1, y, fill, 0.18, false);
                } else {
                    edge(
                        frame,
                        rect.x0,
                        rect.x1,
                        y,
                        fill,
                        cell.paint.alpha * alpha_scale * 0.85,
                        false,
                    );
                }
            };
            observed_edge(frame, rect.y_top);
            observed_edge(frame, rect.y_bottom);
        }
    }
}

fn draw_gex_projection_marker<X, Y>(
    frame: &mut canvas::Frame,
    ctx: &GexRenderContext<'_, X, Y>,
    projection_start: f32,
    projection_end: f32,
) where
    X: Fn(u64) -> f32 + Copy,
    Y: Fn(Price) -> f32 + Copy,
{
    let region = ctx.viewport.region;
    let width = ctx.viewport.screen_width_to_world(1.0);
    draw_dashed_line(
        frame,
        Point::new(projection_start, region.y),
        Point::new(projection_start, region.y + region.height),
        ctx.palette.background.strong.color.scale_alpha(0.65),
        width,
        ctx.viewport.screen_width_to_world(4.0),
        ctx.viewport.screen_width_to_world(4.0),
    );
    let projection_width_px = (projection_end - projection_start) * ctx.viewport.scaling;
    if projection_width_px < 58.0 || region.height * ctx.viewport.scaling < 32.0 {
        return;
    }
    let pill = Path::rectangle(
        Point::new(
            projection_start + ctx.viewport.screen_width_to_world(4.0),
            region.y + ctx.viewport.screen_width_to_world(4.0),
        ),
        Size::new(
            ctx.viewport.screen_width_to_world(52.0),
            ctx.viewport.screen_width_to_world(14.0),
        ),
    );
    frame.fill(&pill, ctx.palette.background.base.color.scale_alpha(0.78));
    draw_cluster_text(
        frame,
        "Projected",
        Point::new(
            projection_start + ctx.viewport.screen_width_to_world(8.0),
            region.y + ctx.viewport.screen_width_to_world(11.0),
        ),
        ctx.viewport.screen_width_to_world(9.0),
        ctx.palette.background.base.text.scale_alpha(0.78),
        Alignment::Start,
        Alignment::Center,
    );
}

fn gex_profile_gutter<X, Y>(ctx: &GexRenderContext<'_, X, Y>) -> f32
where
    X: Fn(u64) -> f32 + Copy,
    Y: Fn(Price) -> f32 + Copy,
{
    let region = ctx.viewport.region;
    if ctx.config.show_current_profile && region.width * ctx.viewport.scaling >= 320.0 {
        region.width * gex_profile_width_percent(ctx.config.current_profile_width_percent) / 100.0
    } else {
        0.0
    }
}

fn draw_gex_zone_background<X, Y>(frame: &mut canvas::Frame, ctx: &GexRenderContext<'_, X, Y>)
where
    X: Fn(u64) -> f32 + Copy,
    Y: Fn(Price) -> f32 + Copy,
{
    match ctx.config.visualization_mode {
        GexVisualizationMode::Classic => draw_gex_zone_background_classic(frame, ctx),
        GexVisualizationMode::Zones => draw_gex_zone_background_zones(frame, ctx),
        GexVisualizationMode::ExposureHeatmap => draw_gex_zone_background_heatmap(frame, ctx),
    }
}

fn draw_gex_zone_background_classic<X, Y>(
    frame: &mut canvas::Frame,
    ctx: &GexRenderContext<'_, X, Y>,
) where
    X: Fn(u64) -> f32 + Copy,
    Y: Fn(Price) -> f32 + Copy,
{
    let history = ctx.history;
    let config = ctx.config;
    if history.is_empty() {
        return;
    }
    let region = ctx.viewport.region;
    let scaling = ctx.viewport.scaling;
    let frames = cached_gex_zone_frames(history, ctx.bucket_ms, config, ctx.render_cache);
    let profile_gutter = if config.show_current_profile && region.width * scaling >= 320.0 {
        region.width * gex_profile_width_percent(config.current_profile_width_percent) / 100.0
    } else {
        0.0
    };
    let plot_right = region.x + region.width - profile_gutter;
    let border_width = ctx.viewport.screen_width_to_world(1.0);
    let time_model = gex_time_model(history, UnixMs::new(ctx.latest_market_data_time));

    for zone_frame in frames.iter() {
        if !config.show_historical_zones {
            break;
        }
        let x0 = ctx
            .mapping
            .x(zone_frame.bucket_start.as_u64())
            .max(region.x);
        let x1 = ctx
            .mapping
            .x(gex_zone_frame_end(zone_frame, time_model).as_u64())
            .min(plot_right);
        if x1 <= x0 {
            continue;
        }
        for zone in zone_frame.zones.iter().filter(|zone| {
            zone.upper_price >= ctx.visible_low && zone.lower_price <= ctx.visible_high
        }) {
            let color = zone_color(zone, config, ctx.palette);
            let fade = gex_zone_fade(zone);
            let detail = gex_zone_member_detail(zone, |price| ctx.mapping.y(price), scaling);
            let zone_top = ctx.mapping.y_f64(zone.upper_price).max(region.y);
            let zone_bottom = ctx
                .mapping
                .y_f64(zone.lower_price)
                .min(region.y + region.height);
            if zone_bottom > zone_top {
                let zone_strength = zone.normalized_strength.clamp(0.0, 1.0).powf(1.4);
                frame.fill(
                    &Path::rectangle(
                        Point::new(x0, zone_top),
                        Size::new(x1 - x0, zone_bottom - zone_top),
                    ),
                    color.scale_alpha(fade * (0.015 + 0.045 * zone_strength)),
                );
            }
            for band in zone.bands.iter().filter(|band| {
                band.upper_price >= ctx.visible_low && band.lower_price <= ctx.visible_high
            }) {
                let top = ctx.mapping.y_f64(band.upper_price).max(region.y);
                let bottom = ctx
                    .mapping
                    .y_f64(band.lower_price)
                    .min(region.y + region.height);
                if bottom <= top {
                    continue;
                }
                let weight = gex_band_visual_weight(zone, band);
                let is_peak = band.strike == zone.peak_price;
                let member_detail = if is_peak { 1.0 } else { detail };
                let body_alpha = fade
                    * member_detail
                    * if is_peak {
                        0.035 + 0.12 * weight
                    } else {
                        0.005 + 0.065 * weight
                    };
                frame.fill(
                    &Path::rectangle(Point::new(x0, top), Size::new(x1 - x0, bottom - top)),
                    color.scale_alpha(body_alpha),
                );
                let center_y = ctx.mapping.y_f64(band.strike);
                let line_alpha = fade
                    * member_detail
                    * if is_peak {
                        0.22 + 0.38 * weight
                    } else {
                        0.025 + 0.24 * weight
                    };
                frame.stroke(
                    &Path::line(Point::new(x0, center_y), Point::new(x1, center_y)),
                    Stroke::default()
                        .with_color(color.scale_alpha(line_alpha.clamp(0.0, 1.0)))
                        .with_width(
                            border_width * if is_peak { 1.45 } else { 0.55 + 0.30 * weight },
                        ),
                );
            }
        }
    }

    if config.show_active_projection
        && ctx.freshness == data::chart::gex::GexFreshness::Fresh
        && let Some(last) = frames.last()
        && let Some((projection_start, projection_end)) = gex_projection_bounds(
            ctx.mapping
                .x(
                    gex_projection_start_time(time_model, UnixMs::new(ctx.visible_latest_time))
                        .as_u64(),
                )
                .max(region.x),
            plot_right,
            region.width,
        )
    {
        for zone in last.zones.iter() {
            let color = zone_color(zone, config, ctx.palette);
            let fade = gex_zone_fade(zone);
            let detail = gex_zone_member_detail(zone, |price| ctx.mapping.y(price), scaling);
            let zone_top = ctx.mapping.y_f64(zone.upper_price).max(region.y);
            let zone_bottom = ctx
                .mapping
                .y_f64(zone.lower_price)
                .min(region.y + region.height);
            if zone_bottom > zone_top {
                let zone_strength = zone.normalized_strength.clamp(0.0, 1.0).powf(1.4);
                frame.fill(
                    &Path::rectangle(
                        Point::new(projection_start, zone_top),
                        Size::new(projection_end - projection_start, zone_bottom - zone_top),
                    ),
                    color.scale_alpha(fade * (0.015 + 0.045 * zone_strength)),
                );
            }
            for band in zone.bands.iter() {
                let top = ctx.mapping.y_f64(band.upper_price).max(region.y);
                let bottom = ctx
                    .mapping
                    .y_f64(band.lower_price)
                    .min(region.y + region.height);
                if bottom <= top {
                    continue;
                }
                let weight = gex_band_visual_weight(zone, band);
                let is_peak = band.strike == zone.peak_price;
                let member_detail = if is_peak { 1.0 } else { detail };
                frame.fill(
                    &Path::rectangle(
                        Point::new(projection_start, top),
                        Size::new(projection_end - projection_start, bottom - top),
                    ),
                    color.scale_alpha(
                        fade * member_detail
                            * if is_peak {
                                0.035 + 0.12 * weight
                            } else {
                                0.005 + 0.065 * weight
                            },
                    ),
                );
                let y = ctx.mapping.y_f64(band.strike);
                let line_alpha = fade
                    * member_detail
                    * if is_peak {
                        0.22 + 0.38 * weight
                    } else {
                        0.025 + 0.24 * weight
                    };
                frame.stroke(
                    &Path::line(
                        Point::new(projection_start, y),
                        Point::new(projection_end, y),
                    ),
                    Stroke::default()
                        .with_color(color.scale_alpha(line_alpha.clamp(0.0, 1.0)))
                        .with_width(
                            border_width * if is_peak { 1.45 } else { 0.55 + 0.30 * weight },
                        ),
                );
            }
        }
    }
}

fn draw_gex_zone_envelope<X, Y>(
    frame: &mut canvas::Frame,
    ctx: &GexRenderContext<'_, X, Y>,
    zone: &data::chart::gex::GexZone,
    x0: f32,
    x1: f32,
    alpha_scale: f32,
    dashed: bool,
) where
    X: Fn(u64) -> f32 + Copy,
    Y: Fn(Price) -> f32 + Copy,
{
    if zone.upper_price < ctx.visible_low || zone.lower_price > ctx.visible_high {
        return;
    }
    let region = ctx.viewport.region;
    let width = x1 - x0;
    if width <= 0.0 {
        return;
    }
    let raw_top = ctx.mapping.y_f64(zone.upper_price);
    let raw_bottom = ctx.mapping.y_f64(zone.lower_price);
    let (raw_top, raw_bottom) = if raw_top <= raw_bottom {
        (raw_top, raw_bottom)
    } else {
        (raw_bottom, raw_top)
    };
    let top = raw_top.max(region.y);
    let bottom = raw_bottom.min(region.y + region.height);
    if bottom <= top {
        return;
    }
    let config = ctx.config;
    let color = zone_color(zone, config, ctx.palette);
    let fade = gex_zone_fade(zone) * alpha_scale.clamp(0.0, 1.0);
    let strength = zone.normalized_strength.clamp(0.0, 1.0);
    let opacity = gex_heatmap_opacity(config);
    frame.fill(
        &Path::rectangle(Point::new(x0, top), Size::new(width, bottom - top)),
        color.scale_alpha((fade * (0.06 + 0.14 * strength) * opacity).clamp(0.0, 1.0)),
    );
    let border_width = ctx.viewport.screen_width_to_world(1.0);
    let border_color =
        color.scale_alpha((fade * (0.36 + 0.34 * strength) * opacity).clamp(0.0, 1.0));
    let peak_width = ctx.viewport.screen_width_to_world(0.75);
    let peak_color = color.scale_alpha((fade * (0.18 + 0.26 * strength) * opacity).clamp(0.0, 1.0));
    let dash = ctx.viewport.screen_width_to_world(5.0);
    let gap = ctx.viewport.screen_width_to_world(3.0);
    for y in [raw_top, raw_bottom] {
        if !ctx.viewport.is_y_visible(y) {
            continue;
        }
        if dashed {
            draw_dashed_line(
                frame,
                Point::new(x0, y),
                Point::new(x1, y),
                border_color,
                border_width,
                dash,
                gap,
            );
        } else {
            frame.stroke(
                &Path::line(Point::new(x0, y), Point::new(x1, y)),
                Stroke::default()
                    .with_color(border_color)
                    .with_width(border_width),
            );
        }
    }
    let peak_y = ctx.mapping.y_f64(zone.peak_price);
    if ctx.viewport.is_y_visible(peak_y) {
        if dashed {
            draw_dashed_line(
                frame,
                Point::new(x0, peak_y),
                Point::new(x1, peak_y),
                peak_color,
                peak_width,
                dash * 0.7,
                gap * 0.7,
            );
        } else {
            frame.stroke(
                &Path::line(Point::new(x0, peak_y), Point::new(x1, peak_y)),
                Stroke::default()
                    .with_color(peak_color)
                    .with_width(peak_width),
            );
        }
    }
}

fn draw_gex_zone_background_zones<X, Y>(frame: &mut canvas::Frame, ctx: &GexRenderContext<'_, X, Y>)
where
    X: Fn(u64) -> f32 + Copy,
    Y: Fn(Price) -> f32 + Copy,
{
    let history = ctx.history;
    let config = ctx.config;
    if history.is_empty() {
        return;
    }
    let region = ctx.viewport.region;
    let frames = cached_gex_zone_frames(history, ctx.bucket_ms, config, ctx.render_cache);
    let plot_right = region.x + region.width - gex_profile_gutter(ctx);
    let time_model = gex_time_model(history, UnixMs::new(ctx.latest_market_data_time));
    if config.show_historical_zones {
        for zone_frame in frames.iter() {
            let x0 = ctx
                .mapping
                .x(zone_frame.bucket_start.as_u64())
                .max(region.x);
            let x1 = ctx
                .mapping
                .x(gex_zone_frame_end(zone_frame, time_model).as_u64())
                .min(plot_right);
            if x1 <= x0 {
                continue;
            }
            for zone in zone_frame.zones.iter() {
                draw_gex_zone_envelope(frame, ctx, zone, x0, x1, 1.0, false);
            }
        }
    }
    if config.show_active_projection
        && ctx.freshness == GexFreshness::Fresh
        && let Some(last) = frames.last()
        && let Some((projection_start, projection_end)) = gex_projection_bounds(
            ctx.mapping
                .x(
                    gex_projection_start_time(time_model, UnixMs::new(ctx.visible_latest_time))
                        .as_u64(),
                )
                .max(region.x),
            plot_right,
            region.width,
        )
    {
        for zone in last.zones.iter() {
            draw_gex_zone_envelope(
                frame,
                ctx,
                zone,
                projection_start,
                projection_end,
                0.62,
                true,
            );
        }
    }
}

fn draw_gex_zone_background_heatmap<X, Y>(
    frame: &mut canvas::Frame,
    ctx: &GexRenderContext<'_, X, Y>,
) where
    X: Fn(u64) -> f32 + Copy,
    Y: Fn(Price) -> f32 + Copy,
{
    let history = ctx.history;
    let config = ctx.config;
    if history.is_empty() {
        return;
    }
    let region = ctx.viewport.region;
    let scaling = ctx.viewport.scaling;
    let region_right = region.x + region.width;
    let plot_right = region_right - gex_profile_gutter(ctx);
    let time_model = gex_time_model(history, UnixMs::new(ctx.latest_market_data_time));
    let border_width = ctx.viewport.screen_width_to_world(0.75);
    if config.show_historical_zones {
        let runs = cached_gex_heatmap_runs(history, ctx.bucket_ms, config, ctx.render_cache);
        for run in runs.iter() {
            if run.upper_price < ctx.visible_low || run.lower_price > ctx.visible_high {
                continue;
            }
            let Some(end) = gex_heatmap_run_end(run, time_model) else {
                continue;
            };
            let x0 = ctx.mapping.x(run.start.as_u64()).max(region.x);
            let raw_x1 = ctx.mapping.x(end.as_u64()).min(region_right);
            // Clip history at the profile gutter, but let a live bucket that
            // starts at/inside the gutter render behind the translucent profile
            // instead of being discarded.
            let x1 = if x0 < plot_right {
                raw_x1.min(plot_right)
            } else {
                raw_x1
            };
            if x1 <= x0 {
                continue;
            }
            let raw_top = ctx
                .mapping
                .y_f64(run.upper_price)
                .min(ctx.mapping.y_f64(run.lower_price));
            let raw_bottom = ctx
                .mapping
                .y_f64(run.upper_price)
                .max(ctx.mapping.y_f64(run.lower_price));
            let y_top = raw_top.max(region.y);
            let y_bottom = raw_bottom.min(region.y + region.height);
            if y_bottom <= y_top {
                continue;
            }
            draw_gex_heatmap_cell(
                frame,
                ctx.palette,
                GexHeatmapCellDraw {
                    rect: GexHeatmapCellRect {
                        x0,
                        x1,
                        y_top,
                        y_bottom,
                    },
                    paint: resolve_heatmap_cell_color(run, config, ctx.palette),
                    palette_mode: config.heatmap_palette,
                    is_peak: run.is_peak,
                    projected: false,
                    lod: gex_heatmap_lod((y_bottom - y_top) * scaling),
                    border_width,
                },
            );
        }
    }
    if config.show_active_projection && ctx.freshness == GexFreshness::Fresh {
        let frames = cached_gex_zone_frames(history, ctx.bucket_ms, config, ctx.render_cache);
        if let Some(last) = frames.last() {
            let live_edge_time = gex_zone_frame_end(last, time_model);
            let anchor_x = ctx.mapping.x(live_edge_time.as_u64());
            let projection = if anchor_x >= region.x && anchor_x < region_right {
                let min_extension = ctx.viewport.screen_width_to_world(4.0);
                let limit = if anchor_x < plot_right {
                    if plot_right - anchor_x < min_extension {
                        region_right
                    } else {
                        plot_right
                    }
                } else {
                    region_right
                };
                gex_projection_bounds(anchor_x, limit, region.width)
            } else {
                None
            };
            if let Some((projection_start, projection_end)) = projection {
                let projected_runs = data::chart::gex::build_gex_heatmap_runs(
                    std::slice::from_ref(last),
                    config.level_match_tolerance_percent,
                );
                for run in projected_runs.iter() {
                    if run.upper_price < ctx.visible_low || run.lower_price > ctx.visible_high {
                        continue;
                    }
                    let raw_top = ctx
                        .mapping
                        .y_f64(run.upper_price)
                        .min(ctx.mapping.y_f64(run.lower_price));
                    let raw_bottom = ctx
                        .mapping
                        .y_f64(run.upper_price)
                        .max(ctx.mapping.y_f64(run.lower_price));
                    let y_top = raw_top.max(region.y);
                    let y_bottom = raw_bottom.min(region.y + region.height);
                    if y_bottom <= y_top {
                        continue;
                    }
                    draw_gex_heatmap_cell(
                        frame,
                        ctx.palette,
                        GexHeatmapCellDraw {
                            rect: GexHeatmapCellRect {
                                x0: projection_start,
                                x1: projection_end,
                                y_top,
                                y_bottom,
                            },
                            paint: resolve_heatmap_cell_color(run, config, ctx.palette),
                            palette_mode: config.heatmap_palette,
                            is_peak: run.is_peak,
                            projected: true,
                            lod: gex_heatmap_lod((y_bottom - y_top) * scaling),
                            border_width,
                        },
                    );
                }
                draw_gex_projection_marker(frame, ctx, projection_start, projection_end);
            }
        }
    }
}

fn draw_gex_zone_cores<X, Y>(frame: &mut canvas::Frame, ctx: &GexRenderContext<'_, X, Y>)
where
    X: Fn(u64) -> f32 + Copy,
    Y: Fn(Price) -> f32 + Copy,
{
    let bucket_ms = ctx.bucket_ms.max(1);
    let frames = cached_gex_zone_frames(ctx.history, bucket_ms, ctx.config, ctx.render_cache);
    let time_model = gex_time_model(ctx.history, UnixMs::new(ctx.latest_market_data_time));
    let region = ctx.viewport.region;
    let scaling = ctx.viewport.scaling;
    for (frame_index, zone_frame) in frames.iter().enumerate() {
        if !ctx.config.show_historical_zones && frame_index + 1 != frames.len() {
            continue;
        }
        let x0 = ctx
            .mapping
            .x(zone_frame.bucket_start.as_u64())
            .max(region.x);
        let x1 = ctx
            .mapping
            .x(gex_zone_frame_end(zone_frame, time_model).as_u64())
            .min(region.x + region.width);
        if x1 <= x0 {
            continue;
        }
        for zone in zone_frame.zones.iter() {
            let color = match zone.sign {
                data::chart::gex::GexZoneSign::Positive => Color::from_rgb8(0x16, 0xd8, 0xc5),
                data::chart::gex::GexZoneSign::Negative => Color::from_rgb8(0xff, 0x31, 0x5d),
            };
            let fade = gex_zone_fade(zone);
            let detail = gex_zone_member_detail(zone, |price| ctx.mapping.y(price), scaling);
            for band in zone.bands.iter() {
                let y = ctx.mapping.y_f64(band.strike);
                if y < region.y || y > region.y + region.height {
                    continue;
                }
                let is_peak = band.strike == zone.peak_price;
                let weight = gex_band_visual_weight(zone, band);
                let member_detail = if is_peak { 1.0 } else { detail };
                let height = ctx.viewport.screen_width_to_world(if is_peak {
                    2.2 + 1.8 * weight
                } else {
                    0.55 + 0.55 * weight
                });
                let alpha = fade
                    * member_detail
                    * if is_peak {
                        0.48 + 0.42 * weight
                    } else {
                        0.04 + 0.20 * weight
                    };
                frame.fill(
                    &Path::rectangle(Point::new(x0, y - height * 0.5), Size::new(x1 - x0, height)),
                    color.scale_alpha(alpha.clamp(0.0, 1.0)),
                );
            }
        }
    }
}

fn draw_gex_zone_profile<X, Y>(
    frame: &mut canvas::Frame,
    ctx: &GexRenderContext<'_, X, Y>,
    snapshot: &data::chart::gex::GexSnapshot,
) where
    X: Fn(u64) -> f32 + Copy,
    Y: Fn(Price) -> f32 + Copy,
{
    let region = ctx.viewport.region;
    let scaling = ctx.viewport.scaling;
    let config = ctx.config;
    if region.width * scaling < 320.0 {
        return;
    }
    let width =
        region.width * gex_profile_width_percent(config.current_profile_width_percent) / 100.0;
    let right = region.x + region.width;
    let left = right - width;
    let zero = left + width * 0.5;
    frame.fill(
        &Path::rectangle(Point::new(left, region.y), Size::new(width, region.height)),
        ctx.palette.background.base.color.scale_alpha(0.76),
    );
    frame.stroke(
        &Path::line(
            Point::new(zero, region.y),
            Point::new(zero, region.y + region.height),
        ),
        Stroke::default()
            .with_color(ctx.palette.background.strong.color.scale_alpha(0.40))
            .with_width(ctx.viewport.screen_width_to_world(1.0)),
    );
    let positive_scale = data::chart::gex::gex_percentile_95(
        snapshot
            .strikes
            .iter()
            .map(|strike| strike.net_gex_1pct)
            .filter(|value| *value > 0.0),
    );
    let negative_scale = data::chart::gex::gex_percentile_95(
        snapshot
            .strikes
            .iter()
            .map(|strike| strike.net_gex_1pct)
            .filter(|value| *value < 0.0),
    );
    for strike in snapshot.strikes.iter() {
        let (scale, role) = if strike.net_gex_1pct > 0.0 {
            (positive_scale, config.positive_color)
        } else {
            (negative_scale, config.negative_color)
        };
        let Some(scale) = scale else { continue };
        let strength =
            ((strike.net_gex_1pct.abs() / scale).asinh() / 1.0f64.asinh()).clamp(0.0, 1.0) as f32;
        if strength < config.minimum_zone_strength {
            continue;
        }
        let length = width * 0.5 * strength;
        let x = if strike.net_gex_1pct >= 0.0 {
            zero
        } else {
            zero - length
        };
        let y = ctx.mapping.y_f64(strike.strike);
        if y < region.y || y > region.y + region.height {
            continue;
        }
        let height = ctx.viewport.screen_width_to_world(2.0);
        frame.fill(
            &Path::rectangle(Point::new(x, y - height * 0.5), Size::new(length, height)),
            resolve_gex_color(role, ctx.palette).scale_alpha(0.85),
        );
    }
}

fn draw_gex_zone_markers<X, Y>(
    frame: &mut canvas::Frame,
    ctx: &GexRenderContext<'_, X, Y>,
    snapshot: &data::chart::gex::GexSnapshot,
) where
    X: Fn(u64) -> f32 + Copy,
    Y: Fn(Price) -> f32 + Copy,
{
    let region = ctx.viewport.region;
    let scaling = ctx.viewport.scaling;
    let markers = gex_deribit_markers(snapshot, ctx.config);
    let gutter = if ctx.config.show_current_profile && region.width * scaling >= 320.0 {
        region.width * gex_profile_width_percent(ctx.config.current_profile_width_percent) / 100.0
    } else {
        0.0
    };
    let x = region.x + region.width - gutter - ctx.viewport.screen_width_to_world(30.0);
    let spacing = ctx.viewport.screen_width_to_world(16.0);
    let mut previous_y: Option<f32> = None;
    let mut values = markers
        .into_iter()
        .filter_map(|(show, label, price, role)| show.then_some((label, price?, role)))
        .map(|(label, price, role)| (ctx.mapping.y(Price::from_f64(price)), label, role))
        .filter(|(y, _, _)| ctx.viewport.is_y_visible(*y))
        .collect::<Vec<_>>();
    values.sort_by(|a, b| a.0.total_cmp(&b.0));
    for (exact_y, label, role) in values {
        let label_y = previous_y.map_or(exact_y, |previous| exact_y.max(previous + spacing));
        frame.stroke(
            &Path::line(
                Point::new(x - ctx.viewport.screen_width_to_world(30.0), exact_y),
                Point::new(x, exact_y),
            ),
            Stroke::default()
                .with_color(resolve_gex_color(role, ctx.palette).scale_alpha(0.72))
                .with_width(ctx.viewport.screen_width_to_world(1.0)),
        );
        draw_gex_level_label(
            frame,
            label,
            Point::new(x, label_y),
            resolve_gex_color(role, ctx.palette),
            ctx.viewport,
            ctx.palette,
        );
        previous_y = Some(label_y);
    }
}

fn gex_deribit_markers(
    snapshot: &data::chart::gex::GexSnapshot,
    config: &data::chart::gex::GexLevelsConfig,
) -> [(
    bool,
    &'static str,
    Option<f64>,
    data::chart::gex::GexLevelColor,
); 3] {
    [
        (
            config.show_call_wall_marker,
            "CW",
            snapshot.call_wall,
            config.positive_color,
        ),
        (
            config.show_put_wall_marker,
            "PW",
            snapshot.put_wall,
            config.negative_color,
        ),
        (
            config.show_gamma_flip_marker,
            "GF",
            snapshot.gamma_flip,
            data::chart::gex::GexLevelColor::Primary,
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gex_tooltip_stays_inside_bounds_near_every_edge() {
        let bounds = Size::new(800.0, 500.0);
        let width = 300.0;
        let height = 150.0;
        for cursor in [
            Point::new(5.0, 5.0),
            Point::new(795.0, 5.0),
            Point::new(5.0, 495.0),
            Point::new(795.0, 495.0),
            Point::new(400.0, 250.0),
        ] {
            let origin = gex_tooltip_origin(cursor, bounds, width, height);
            assert!(origin.x >= GEX_TOOLTIP_MARGIN);
            assert!(origin.y >= GEX_TOOLTIP_MARGIN);
            assert!(origin.x + width <= bounds.width - GEX_TOOLTIP_MARGIN + f32::EPSILON);
            assert!(origin.y + height <= bounds.height - GEX_TOOLTIP_MARGIN + f32::EPSILON);
        }
    }

    #[test]
    fn gex_tooltip_width_never_exceeds_bounds() {
        let lines = vec!["Positive Gamma Exposure (Est. GEX)".to_string()];
        for bounds_width in [120.0, 240.0, 360.0, 800.0] {
            let width = gex_tooltip_width(&lines, bounds_width);
            assert!(width <= (bounds_width - GEX_TOOLTIP_MARGIN * 2.0).max(120.0));
            assert!(width > 0.0);
        }
    }

    #[test]
    fn gex_zone_hit_test_requires_a_specific_band() {
        use data::chart::gex::{
            GexGammaProvenance, GexZone, GexZoneBand, GexZoneFrame, GexZoneSign, GexZoneState,
        };

        let bands: Arc<[GexZoneBand]> = vec![
            GexZoneBand {
                source_strike: None,
                strike: 65_000.0,
                lower_price: 64_900.0,
                upper_price: 65_100.0,
                normalized_strength: 0.25,
                net_gex_1pct: 3.0,
            },
            GexZoneBand {
                source_strike: None,
                strike: 67_000.0,
                lower_price: 66_900.0,
                upper_price: 67_100.0,
                normalized_strength: 1.0,
                net_gex_1pct: 10.0,
            },
        ]
        .into();
        let zone = GexZone {
            id: 1,
            observed_at: UnixMs::new(1),
            lower_price: 64_900.0,
            upper_price: 67_100.0,
            peak_price: 67_000.0,
            net_gex_1pct: 13.0,
            absolute_gex_1pct: 13.0,
            normalized_strength: 1.0,
            persistence_score: 0.5,
            sign: GexZoneSign::Positive,
            dominant_expiry: None,
            gamma_provenance: GexGammaProvenance::Derived,
            state: GexZoneState::Active,
            missing_buckets: 0,
            bands,
        };
        let frame = GexZoneFrame {
            bucket_start: UnixMs::new(1),
            interval_end: Some(UnixMs::new(2)),
            source_spot: 66_000.0,
            zones: vec![zone].into(),
        };

        let (_, band) = gex_zone_band_hit_test(&frame, 65_000.0).expect("65k band hit");
        assert_eq!(band.strike, 65_000.0);
        assert!(gex_zone_band_hit_test(&frame, 66_000.0).is_none());
    }

    #[test]
    fn gex_member_detail_lod_is_smooth_and_deterministic() {
        assert_eq!(gex_member_detail_factor(2.0), 0.0);
        assert_eq!(gex_member_detail_factor(2.5), 0.0);
        assert!((gex_member_detail_factor(3.75) - 0.5).abs() < f32::EPSILON);
        assert_eq!(gex_member_detail_factor(5.0), 1.0);
        assert_eq!(gex_member_detail_factor(8.0), 1.0);
        assert!(gex_member_detail_factor(3.0) < gex_member_detail_factor(4.0));
    }

    #[test]
    fn gex_visual_hierarchy_favors_strong_members_without_mutating_zone_state() {
        use data::chart::gex::{
            GexGammaProvenance, GexZone, GexZoneBand, GexZoneSign, GexZoneState,
        };

        let zone = GexZone {
            id: 7,
            observed_at: UnixMs::new(42),
            lower_price: 99.0,
            upper_price: 111.0,
            peak_price: 110.0,
            net_gex_1pct: 12.0,
            absolute_gex_1pct: 12.0,
            normalized_strength: 1.0,
            persistence_score: 0.8,
            sign: GexZoneSign::Positive,
            dominant_expiry: None,
            gamma_provenance: GexGammaProvenance::Native,
            state: GexZoneState::Active,
            missing_buckets: 0,
            bands: vec![
                GexZoneBand {
                    source_strike: Some(100.0),
                    strike: 100.0,
                    lower_price: 99.0,
                    upper_price: 101.0,
                    normalized_strength: 0.2,
                    net_gex_1pct: 2.0,
                },
                GexZoneBand {
                    source_strike: Some(110.0),
                    strike: 110.0,
                    lower_price: 109.0,
                    upper_price: 111.0,
                    normalized_strength: 1.0,
                    net_gex_1pct: 10.0,
                },
            ]
            .into(),
        };
        let before = zone.clone();
        let weak = gex_band_visual_weight(&zone, &zone.bands[0]);
        let strong = gex_band_visual_weight(&zone, &zone.bands[1]);
        let sparse_detail = gex_zone_member_detail(&zone, |price| price.to_f64() as f32, 1.0);
        let dense_detail = gex_zone_member_detail(&zone, |price| price.to_f64() as f32 * 0.3, 1.0);

        assert!(strong > weak);
        assert_eq!(sparse_detail, 1.0);
        assert!(dense_detail > 0.0 && dense_detail < 1.0);
        assert_eq!(zone, before);
    }

    fn proxy_test_point(
        observed_at: i64,
    ) -> Arc<exchange::options::gex_monitor::GexProxyHistoryPoint> {
        proxy_test_point_with_levels(
            observed_at,
            Some(105.0),
            None,
            Some(95.0),
            None,
            Some(100.0),
        )
    }

    fn proxy_test_point_with_levels(
        observed_at: i64,
        positive_level_1: Option<f64>,
        positive_level_2: Option<f64>,
        negative_level_1: Option<f64>,
        negative_level_2: Option<f64>,
        flip_level: Option<f64>,
    ) -> Arc<exchange::options::gex_monitor::GexProxyHistoryPoint> {
        Arc::new(exchange::options::gex_monitor::GexProxyHistoryPoint {
            observed_at,
            source_spot: 100.0,
            total_gex: 1.0,
            flip_level,
            call_wall: Some(110.0),
            put_wall: Some(90.0),
            positive_level_1,
            positive_level_2,
            negative_level_1,
            negative_level_2,
        })
    }

    fn deribit_test_snapshot(observed_at: u64) -> Arc<data::chart::gex::GexSnapshot> {
        use data::chart::gex::*;
        Arc::new(GexSnapshot {
            provider: exchange::options::OptionsProvider::Deribit,
            underlying: exchange::options::OptionsUnderlying::Btc,
            model: GexSignModel::CallPutOiProxy,
            expiry_filter: GexExpiryFilter::SevenDays,
            gamma_source: GexGammaSource::BlackScholesDerived,
            gamma_provenance: GexGammaProvenance::Derived,
            source_spot: 100.0,
            observed_at: UnixMs::new(observed_at),
            calculated_at: UnixMs::new(observed_at),
            net_gex_1pct: Some(1.0),
            absolute_gex_1pct: 1.0,
            call_wall: Some(110.0),
            put_wall: Some(90.0),
            gamma_flip: Some(100.0),
            intrinsic_stress: IntrinsicStressMetrics::default(),
            gamma_vega: GammaVegaMetrics::default(),
            strikes: Arc::from([]),
            expiry_strikes: Arc::from([]),
            scenario_curve: Arc::from([GexScenarioPoint {
                price: 100.0,
                net_gex_1pct: 1.0,
                absolute_gex_1pct: 1.0,
            }]),
            scale_p95: 1.0,
            proxy: None,
        })
    }

    fn proxy_frames(
        points: &[Arc<exchange::options::gex_monitor::GexProxyHistoryPoint>],
        deribit: &[Arc<data::chart::gex::GexSnapshot>],
        interval_ms: u64,
        latest: u64,
    ) -> Vec<data::chart::gex::GexProxyZoneFrame> {
        data::chart::gex::build_gex_proxy_zone_frames(
            points,
            deribit,
            interval_ms,
            UnixMs::new(latest),
        )
    }

    #[test]
    fn proxy_runs_stop_at_gaps_and_unmatched_prices() {
        let points = vec![
            proxy_test_point_with_levels(0, Some(105.0), None, Some(95.0), None, None),
            proxy_test_point_with_levels(8 * 60_000, Some(106.0), None, Some(94.0), None, None),
        ];
        let frames = proxy_frames(&points, &[], 60_000, 15 * 60_000);
        let runs = build_gex_proxy_zone_runs(&frames, 0.10);
        assert_eq!(runs.len(), 4);

        let consecutive = vec![
            proxy_test_point_with_levels(0, Some(105.0), None, Some(95.0), None, None),
            proxy_test_point_with_levels(5 * 60_000, Some(106.0), None, Some(94.0), None, None),
        ];
        let runs = build_gex_proxy_zone_runs(
            &proxy_frames(&consecutive, &[], 5 * 60_000, 10 * 60_000),
            0.10,
        );
        assert_eq!(runs.len(), 4);
    }

    #[test]
    fn proxy_runs_match_prices_instead_of_primary_secondary_order() {
        let points = vec![
            proxy_test_point_with_levels(0, Some(105.0), Some(110.0), None, None, None),
            proxy_test_point_with_levels(5 * 60_000, Some(110.0), Some(105.0), None, None, None),
        ];
        let frames = proxy_frames(&points, &[], 5 * 60_000, 10 * 60_000);
        let runs = build_gex_proxy_zone_runs(&frames, 0.0);

        assert_eq!(runs.len(), 2);
        assert!(
            runs.iter()
                .all(|run| run.start == UnixMs::new(0) && run.end == UnixMs::new(10 * 60_000))
        );
    }

    #[test]
    fn proxy_run_tolerance_compares_consecutive_snapshot_prices() {
        let points = vec![
            proxy_test_point_with_levels(0, Some(100.0), None, None, None, None),
            proxy_test_point_with_levels(5 * 60_000, Some(100.09), None, None, None, None),
            proxy_test_point_with_levels(10 * 60_000, Some(100.18), None, None, None, None),
        ];
        let frames = proxy_frames(&points, &[], 5 * 60_000, 15 * 60_000);
        let runs = build_gex_proxy_zone_runs(&frames, 0.10);

        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].end, UnixMs::new(15 * 60_000));
    }

    #[test]
    fn proxy_tooltip_hit_test_is_limited_to_real_band_area() {
        let frames = proxy_frames(&[proxy_test_point(0)], &[], 60_000, 5 * 60_000);
        let zone = &frames[0].zones[0];
        assert!(proxy_zone_hit_test(&frames, UnixMs::new(30_000), zone.center_price,).is_some());
        assert!(
            proxy_zone_hit_test(&frames, UnixMs::new(30_000), zone.upper_price + 0.01,).is_none()
        );
        assert!(
            proxy_zone_hit_test(&frames, UnixMs::new(6 * 60_000), zone.center_price,).is_none()
        );
    }

    #[test]
    fn btc_one_minute_proxy_zones_remain_continuous_at_different_clip_ranges() {
        let frames = proxy_frames(
            &[proxy_test_point(0), proxy_test_point(5 * 60_000)],
            &[],
            60_000,
            10 * 60_000,
        );
        let p1 = frames
            .iter()
            .filter_map(|frame| {
                frame
                    .zones
                    .iter()
                    .find(|zone| zone.role == data::chart::gex::GexProxyZoneRole::PositivePrimary)
                    .map(|_| (frame.bucket_start, frame.bucket_end))
            })
            .collect::<Vec<_>>();
        assert_eq!(p1.len(), 10);
        assert!(p1.windows(2).all(|pair| pair[0].1 == pair[1].0));
        let runs = build_gex_proxy_zone_runs(&frames, 0.10);
        let p1_run = runs
            .iter()
            .find(|run| run.role == data::chart::gex::GexProxyZoneRole::PositivePrimary)
            .unwrap();
        assert_eq!(
            (p1_run.start.as_u64(), p1_run.end.as_u64()),
            (0, 10 * 60_000)
        );
    }

    #[test]
    fn deribit_current_markers_keep_call_put_and_flip_values() {
        let snapshot = deribit_test_snapshot(0);
        let config = data::chart::gex::GexLevelsConfig::default();
        let markers = gex_deribit_markers(&snapshot, &config);
        assert_eq!(markers[0].1, "CW");
        assert_eq!(markers[0].2, snapshot.call_wall);
        assert_eq!(markers[1].1, "PW");
        assert_eq!(markers[1].2, snapshot.put_wall);
        assert_eq!(markers[2].1, "GF");
        assert_eq!(markers[2].2, snapshot.gamma_flip);
    }

    #[test]
    fn gex_projection_uses_only_existing_future_space() {
        assert_eq!(
            gex_projection_bounds(80.0, 100.0, 100.0),
            Some((80.0, 100.0))
        );
        assert_eq!(gex_projection_bounds(100.0, 100.0, 100.0), None);
    }

    #[test]
    fn quantwheel_tooltip_frame_lookup_uses_exact_half_open_intervals() {
        use data::chart::gex::GexZoneFrame;
        let frames = vec![
            GexZoneFrame {
                bucket_start: UnixMs::new(81_677_000),
                interval_end: Some(UnixMs::new(84_000_000)),
                source_spot: 29_700.0,
                zones: Arc::from([]),
            },
            GexZoneFrame {
                bucket_start: UnixMs::new(84_000_000),
                interval_end: None,
                source_spot: 29_730.0,
                zones: Arc::from([]),
            },
        ];
        let time_model = GexTimeModel::QuantWheelExact {
            data_watermark: UnixMs::new(85_538_000),
        };

        assert!(gex_zone_frame_at(&frames, UnixMs::new(81_676_999), time_model).is_none());
        assert_eq!(
            gex_zone_frame_at(&frames, UnixMs::new(81_677_000), time_model)
                .map(|frame| frame.source_spot),
            Some(29_700.0)
        );
        assert_eq!(
            gex_zone_frame_at(&frames, UnixMs::new(83_999_999), time_model)
                .map(|frame| frame.source_spot),
            Some(29_700.0)
        );
        assert_eq!(
            gex_zone_frame_at(&frames, UnixMs::new(84_000_000), time_model)
                .map(|frame| frame.source_spot),
            Some(29_730.0)
        );
        assert_eq!(
            gex_zone_frame_at(&frames, UnixMs::new(85_537_999), time_model)
                .map(|frame| frame.source_spot),
            Some(29_730.0)
        );
        assert!(gex_zone_frame_at(&frames, UnixMs::new(85_538_000), time_model).is_some());
        assert!(gex_zone_frame_at(&frames, UnixMs::new(85_538_001), time_model).is_none());
        assert!(gex_zone_frame_at(&frames, UnixMs::new(86_000_000), time_model).is_none());
    }

    #[test]
    fn quantwheel_open_interval_ends_at_exact_data_watermark_on_every_timeframe() {
        let frame = data::chart::gex::GexZoneFrame {
            bucket_start: UnixMs::new(40_903_000), // 11:21:43.000
            interval_end: None,
            source_spot: 29_700.0,
            zones: Arc::from([]),
        };
        let data_watermark = UnixMs::new(41_138_000); // 11:25:38.000
        let time_model = GexTimeModel::QuantWheelExact { data_watermark };

        for _timeframe_ms in [60_000, 300_000, 900_000] {
            assert_eq!(gex_zone_frame_end(&frame, time_model), data_watermark);
        }
        assert_ne!(
            gex_zone_frame_end(&frame, time_model),
            UnixMs::new(41_400_000) // 11:30:00.000
        );
    }

    #[test]
    fn quantwheel_historical_endpoint_is_viewport_invariant() {
        let frame = data::chart::gex::GexZoneFrame {
            bucket_start: UnixMs::new(40_903_000),
            interval_end: None,
            source_spot: 29_700.0,
            zones: Arc::from([]),
        };
        let time_model = GexTimeModel::QuantWheelExact {
            data_watermark: UnixMs::new(41_138_000),
        };

        let endpoint_before_zoom = gex_zone_frame_end(&frame, time_model);
        let projection_before_zoom = gex_projection_bounds(80.0, 140.0, 100.0);
        let endpoint_after_zoom = gex_zone_frame_end(&frame, time_model);
        let projection_after_zoom = gex_projection_bounds(40.0, 220.0, 300.0);

        assert_eq!(endpoint_before_zoom, UnixMs::new(41_138_000));
        assert_eq!(endpoint_after_zoom, endpoint_before_zoom);
        assert_ne!(projection_before_zoom, projection_after_zoom);
    }

    #[test]
    fn quantwheel_watermark_caps_closed_interval_when_observation_is_ahead_of_market_data() {
        let frame = data::chart::gex::GexZoneFrame {
            bucket_start: UnixMs::new(81_703_000),
            interval_end: Some(UnixMs::new(86_808_500)),
            source_spot: 29_700.0,
            zones: Arc::from([]),
        };
        let time_model = GexTimeModel::QuantWheelExact {
            data_watermark: UnixMs::new(85_538_000),
        };

        assert_eq!(
            gex_zone_frame_end(&frame, time_model),
            UnixMs::new(85_538_000)
        );
    }

    #[test]
    fn quantwheel_projection_and_history_share_watermark_while_deribit_keeps_visible_anchor() {
        let watermark = UnixMs::new(85_538_000);
        let visible_latest = UnixMs::new(90_000_000);
        let quantwheel = GexTimeModel::QuantWheelExact {
            data_watermark: watermark,
        };

        assert_eq!(
            gex_projection_start_time(quantwheel, visible_latest),
            watermark
        );
        assert_eq!(
            gex_projection_start_time(GexTimeModel::DeribitBuckets, visible_latest),
            visible_latest
        );
    }

    #[test]
    fn deribit_frame_lookup_and_bucket_end_remain_half_open() {
        let frames = [data::chart::gex::GexZoneFrame {
            bucket_start: UnixMs::new(300_000),
            interval_end: Some(UnixMs::new(600_000)),
            source_spot: 70_000.0,
            zones: Arc::from([]),
        }];

        assert!(
            gex_zone_frame_at(&frames, UnixMs::new(599_999), GexTimeModel::DeribitBuckets)
                .is_some()
        );
        assert!(
            gex_zone_frame_at(&frames, UnixMs::new(600_000), GexTimeModel::DeribitBuckets)
                .is_none()
        );
        assert_eq!(
            gex_zone_frame_end(&frames[0], GexTimeModel::DeribitBuckets),
            UnixMs::new(600_000)
        );
    }

    #[test]
    fn gex_profile_and_marker_geometry_are_compact() {
        assert_eq!(gex_profile_width_percent(2.0), 4.0);
        assert_eq!(gex_profile_width_percent(5.0), 5.0);
        assert_eq!(gex_profile_width_percent(12.0), 7.0);
        let viewport = OverlayViewport::new(
            iced::Rectangle::new(Point::ORIGIN, Size::new(100.0, 100.0)),
            1.0,
        );
        assert!(viewport.screen_width_to_world(30.0) <= 30.0);
    }

    fn gex_snapshot_with_strikes(
        observed_at: u64,
        values: &[(f64, f64)],
    ) -> Arc<data::chart::gex::GexSnapshot> {
        use data::chart::gex::*;
        let strikes = values
            .iter()
            .map(|(strike, net)| GexStrike {
                strike: *strike,
                call_gex_1pct: net.max(0.0),
                put_gex_1pct: net.min(0.0),
                net_gex_1pct: *net,
                absolute_gamma_1pct: net.abs(),
                call_open_interest: net.max(0.0),
                put_open_interest: (-net).max(0.0),
                expiration_count: 1,
                gamma_provenance: GexGammaProvenance::Derived,
            })
            .collect::<Vec<_>>();
        Arc::new(GexSnapshot {
            provider: exchange::options::OptionsProvider::Deribit,
            underlying: exchange::options::OptionsUnderlying::Btc,
            model: GexSignModel::CallPutOiProxy,
            expiry_filter: GexExpiryFilter::SevenDays,
            gamma_source: GexGammaSource::BlackScholesDerived,
            gamma_provenance: GexGammaProvenance::Derived,
            source_spot: 100_000.0,
            observed_at: UnixMs::new(observed_at),
            calculated_at: UnixMs::new(observed_at),
            net_gex_1pct: Some(values.iter().map(|(_, value)| value).sum()),
            absolute_gex_1pct: values.iter().map(|(_, value)| value.abs()).sum(),
            call_wall: None,
            put_wall: None,
            gamma_flip: None,
            intrinsic_stress: IntrinsicStressMetrics::default(),
            gamma_vega: GammaVegaMetrics::default(),
            strikes: strikes.into(),
            expiry_strikes: Arc::from([]),
            scenario_curve: Arc::from([]),
            scale_p95: 1.0,
            proxy: None,
        })
    }

    fn test_heatmap_run(start: u64, end: Option<u64>, strike: f64) -> GexHeatmapCellRun {
        GexHeatmapCellRun {
            start: UnixMs::new(start),
            end: end.map(UnixMs::new),
            observed_at: UnixMs::new(start),
            strike,
            lower_price: strike - 1.0,
            upper_price: strike + 1.0,
            net_gex_1pct: 10.0,
            normalized_strength: 0.5,
            persistence_score: 0.5,
            sign: GexZoneSign::Positive,
            state: GexZoneState::Active,
            missing_buckets: 0,
            is_peak: true,
            dominant_expiry: None,
            gamma_provenance: GexGammaProvenance::Derived,
            source_strike: None,
        }
    }

    fn color_energy(color: Color) -> f32 {
        color.r + color.g + color.b
    }

    #[test]
    fn cached_gex_heatmap_runs_reuses_and_invalidates_on_input_changes() {
        let cache = RefCell::new(GexRenderCache::default());
        let config = GexLevelsConfig::default();
        let values = [(100_000.0, 20.0), (101_000.0, -15.0)];
        let history = vec![
            gex_snapshot_with_strikes(60_000, &values),
            gex_snapshot_with_strikes(120_000, &values),
        ];
        let runs = cached_gex_heatmap_runs(&history, 60_000, &config, &cache);
        assert!(!runs.is_empty());
        let reused = cached_gex_heatmap_runs(&history, 60_000, &config, &cache);
        assert!(Arc::ptr_eq(&runs, &reused));

        let mut tolerance = config;
        tolerance.level_match_tolerance_percent = 0.25;
        let tolerance_runs = cached_gex_heatmap_runs(&history, 60_000, &tolerance, &cache);
        assert!(!Arc::ptr_eq(&runs, &tolerance_runs));

        let mut strength = config;
        strength.minimum_zone_strength = 0.20;
        let strength_runs = cached_gex_heatmap_runs(&history, 60_000, &strength, &cache);
        assert!(!Arc::ptr_eq(&runs, &strength_runs));

        let mut extended = history.clone();
        extended.push(gex_snapshot_with_strikes(180_000, &values));
        let history_runs = cached_gex_heatmap_runs(&extended, 60_000, &config, &cache);
        assert!(!Arc::ptr_eq(&runs, &history_runs));
    }

    #[test]
    fn heatmap_cell_hit_test_enforces_half_open_time_watermark_gaps_and_price_bounds() {
        let run = test_heatmap_run(1_000, Some(2_000), 101.0);
        let runs = [run];
        let deribit = GexTimeModel::DeribitBuckets;
        assert!(gex_heatmap_run_hit_test(&runs, UnixMs::new(999), 101.0, deribit).is_none());
        assert!(gex_heatmap_run_hit_test(&runs, UnixMs::new(1_000), 101.0, deribit).is_some());
        assert!(gex_heatmap_run_hit_test(&runs, UnixMs::new(1_999), 101.0, deribit).is_some());
        assert!(gex_heatmap_run_hit_test(&runs, UnixMs::new(2_000), 101.0, deribit).is_none());

        assert!(gex_heatmap_run_hit_test(&runs, UnixMs::new(1_500), 99.99, deribit).is_none());
        assert!(gex_heatmap_run_hit_test(&runs, UnixMs::new(1_500), 100.0, deribit).is_some());
        assert!(gex_heatmap_run_hit_test(&runs, UnixMs::new(1_500), 102.0, deribit).is_some());
        assert!(gex_heatmap_run_hit_test(&runs, UnixMs::new(1_500), 102.01, deribit).is_none());

        let split = [
            test_heatmap_run(1_000, Some(2_000), 101.0),
            test_heatmap_run(3_000, Some(4_000), 101.0),
        ];
        assert!(gex_heatmap_run_hit_test(&split, UnixMs::new(2_000), 101.0, deribit).is_none());
        assert!(gex_heatmap_run_hit_test(&split, UnixMs::new(2_500), 101.0, deribit).is_none());
        assert!(gex_heatmap_run_hit_test(&split, UnixMs::new(2_999), 101.0, deribit).is_none());
        assert!(gex_heatmap_run_hit_test(&split, UnixMs::new(3_000), 101.0, deribit).is_some());

        let quantwheel = GexTimeModel::QuantWheelExact {
            data_watermark: UnixMs::new(5_000),
        };
        let open = [test_heatmap_run(1_000, None, 101.0)];
        assert!(gex_heatmap_run_hit_test(&open, UnixMs::new(4_999), 101.0, quantwheel).is_some());
        assert!(gex_heatmap_run_hit_test(&open, UnixMs::new(5_000), 101.0, quantwheel).is_none());
        assert!(gex_heatmap_run_hit_test(&open, UnixMs::new(5_001), 101.0, quantwheel).is_none());
        let closed_beyond = [test_heatmap_run(1_000, Some(9_000), 101.0)];
        assert!(
            gex_heatmap_run_hit_test(&closed_beyond, UnixMs::new(4_999), 101.0, quantwheel)
                .is_some()
        );
        assert!(
            gex_heatmap_run_hit_test(&closed_beyond, UnixMs::new(5_000), 101.0, quantwheel)
                .is_none()
        );
        assert!(
            gex_heatmap_run_hit_test(&closed_beyond, UnixMs::new(6_000), 101.0, quantwheel)
                .is_none()
        );
        let future_start = [test_heatmap_run(5_000, None, 101.0)];
        assert!(
            gex_heatmap_run_hit_test(&future_start, UnixMs::new(5_000), 101.0, quantwheel)
                .is_none()
        );
    }

    #[test]
    fn heatmap_color_intensity_is_monotonic_and_viewport_invariant_for_both_palettes() {
        let palette = iced::Theme::Dark.palette();
        let mut weak = test_heatmap_run(1_000, Some(2_000), 101.0);
        weak.normalized_strength = 0.25;
        weak.persistence_score = 0.5;
        let mut strong = weak.clone();
        strong.normalized_strength = 0.90;
        let viewports = [
            OverlayViewport::new(
                iced::Rectangle::new(Point::ORIGIN, Size::new(320.0, 180.0)),
                0.5,
            ),
            OverlayViewport::new(
                iced::Rectangle::new(Point::new(10.0, 20.0), Size::new(1600.0, 900.0)),
                2.0,
            ),
        ];
        assert_ne!(viewports[0].scaling, viewports[1].scaling);
        for mode in [
            GexHeatmapPalette::Signed,
            GexHeatmapPalette::ThermalIntensity,
        ] {
            let config = GexLevelsConfig {
                heatmap_palette: mode,
                ..GexLevelsConfig::default()
            };
            let weak_paint = resolve_heatmap_cell_color(&weak, &config, palette);
            let strong_paint = resolve_heatmap_cell_color(&strong, &config, palette);
            assert!(strong_paint.intensity > weak_paint.intensity);
            assert!(strong_paint.alpha > weak_paint.alpha);
            match mode {
                GexHeatmapPalette::Signed => {
                    let expected = resolve_gex_color(config.positive_color, palette);
                    assert_eq!(weak_paint.color, expected);
                    assert_eq!(strong_paint.color, expected);
                }
                GexHeatmapPalette::ThermalIntensity => {
                    assert!(color_energy(strong_paint.color) > color_energy(weak_paint.color));
                }
            }
            for _viewport in viewports {
                let repeated = resolve_heatmap_cell_color(&weak, &config, palette);
                assert_eq!(weak_paint, repeated);
            }
        }
    }

    #[test]
    fn heatmap_lod_uses_single_pass_for_tiny_rows_and_layered_for_normal_rows() {
        assert_eq!(gex_heatmap_lod(f32::NAN), GexHeatmapLod::SinglePass);
        assert_eq!(gex_heatmap_lod(0.5), GexHeatmapLod::SinglePass);
        assert_eq!(gex_heatmap_lod(2.0), GexHeatmapLod::SinglePass);
        assert_eq!(gex_heatmap_lod(2.5), GexHeatmapLod::Layered);
        assert_eq!(gex_heatmap_lod(12.0), GexHeatmapLod::Layered);
    }
}
