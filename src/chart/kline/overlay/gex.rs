use super::super::draw_cluster_text;
use super::{ChartMapping, OverlayViewport};
use crate::chart::{Basis, ViewState};
use exchange::UnixMs;
use exchange::options::gex_monitor::GexProxyHistoryPoint;
use exchange::unit::Price;
use iced::theme::Palette;
use iced::widget::canvas::{self, Path, Stroke};
use iced::{Alignment, Color, Point, Size, Vector};
use std::cell::RefCell;
use std::sync::Arc;

#[derive(Debug, Default)]
pub(crate) struct GexRenderCache {
    key: Option<u64>,
    zone_frames: Arc<[data::chart::gex::GexZoneFrame]>,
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
    ];
    let width = 330.0;
    let height = 12.0 + lines.len() as f32 * 16.0;
    let x = (ctx.cursor.x + 14.0).min((ctx.bounds.width - width - 4.0).max(4.0));
    let y = (ctx.cursor.y + 14.0).min((ctx.bounds.height - height - 4.0).max(4.0));
    frame.fill(
        &Path::rectangle(Point::new(x, y), Size::new(width, height)),
        ctx.palette.background.base.color.scale_alpha(0.94),
    );
    for (line, text) in lines.iter().enumerate() {
        draw_cluster_text(
            frame,
            text,
            Point::new(x + 8.0, y + 10.0 + line as f32 * 16.0),
            11.0,
            ctx.palette.background.base.text,
            Alignment::Start,
            Alignment::Start,
        );
    }
    true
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
    let Some(zone_frame) = gex_zone_frame_at(&frames, cursor_time, time_model) else {
        return false;
    };
    let hovered_price = chart.y_to_price(world.y).to_f64();
    let profile_hover = ctx.cursor.x
        >= ctx.bounds.width
            * (1.0 - gex_profile_width_percent(ctx.config.current_profile_width_percent) / 100.0);
    let mut lines = Vec::new();
    if profile_hover && ctx.config.show_current_profile {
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
    } else {
        let Some((zone, band)) = gex_zone_band_hit_test(zone_frame, hovered_price) else {
            return false;
        };
        let label = match zone.sign {
            data::chart::gex::GexZoneSign::Positive => "Positive Gamma Zone",
            data::chart::gex::GexZoneSign::Negative => "Negative Gamma Zone",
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
    }
    let width = 300.0;
    let height = 12.0 + lines.len() as f32 * 16.0;
    let x = (ctx.cursor.x + 14.0).min((ctx.bounds.width - width - 4.0).max(4.0));
    let y = (ctx.cursor.y + 14.0).min((ctx.bounds.height - height - 4.0).max(4.0));
    frame.fill(
        &Path::rectangle(Point::new(x, y), Size::new(width, height)),
        ctx.palette.background.base.color.scale_alpha(0.94),
    );
    for (line, text) in lines.iter().enumerate() {
        draw_cluster_text(
            frame,
            text,
            Point::new(x + 8.0, y + 10.0 + line as f32 * 16.0),
            11.0,
            ctx.palette.background.base.text,
            Alignment::Start,
            Alignment::Start,
        );
    }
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
        frame.stroke(
            &Path::line(Point::new(x0, y), Point::new(x1, y)),
            Stroke::default()
                .with_color(proxy_zone_color(run.role).scale_alpha(0.18 + 0.28 * run.strength))
                .with_width(ctx.viewport.screen_width_to_world(1.5 + 1.5 * run.strength)),
        );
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

pub(crate) fn draw_gex_overlay_foreground<X, Y>(
    frame: &mut canvas::Frame,
    ctx: &GexRenderContext<'_, X, Y>,
    snapshot: &data::chart::gex::GexSnapshot,
) where
    X: Fn(u64) -> f32 + Copy,
    Y: Fn(Price) -> f32 + Copy,
{
    draw_gex_zone_cores(frame, ctx);
    if ctx.config.show_current_profile {
        draw_gex_zone_profile(frame, ctx, snapshot);
    }
    draw_gex_zone_markers(frame, ctx, snapshot);
    if let Some(proxy) = &snapshot.proxy {
        let region = ctx.viewport.region;
        draw_gex_level_label(
            frame,
            &format!("GEX {} Proxy", proxy.source_symbol),
            Point::new(
                region.x + ctx.viewport.screen_width_to_world(8.0),
                region.y + ctx.viewport.screen_width_to_world(12.0),
            ),
            ctx.palette.primary.strong.color,
            ctx.viewport,
            ctx.palette,
        );
    }
}

fn cached_gex_zone_frames(
    history: &[Arc<data::chart::gex::GexSnapshot>],
    bucket_ms: u64,
    config: &data::chart::gex::GexLevelsConfig,
    render_cache: &RefCell<GexRenderCache>,
) -> Arc<[data::chart::gex::GexZoneFrame]> {
    let quantwheel = history.first().is_some_and(|snapshot| {
        snapshot.provider == exchange::options::OptionsProvider::QuantWheel
    });
    let key = history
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
        ^ config.minimum_absolute_gex.to_bits().rotate_left(47);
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
    let end = (start + visible_width * 0.20).min(plot_right);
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

fn draw_gex_zone_background<X, Y>(frame: &mut canvas::Frame, ctx: &GexRenderContext<'_, X, Y>)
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
}
