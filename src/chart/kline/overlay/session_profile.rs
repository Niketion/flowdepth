use super::super::draw_cluster_text;
use super::{ChartMapping, align_session_start};
use crate::chart::PlotData;
use data::chart::kline::drawing::FixedRangeVolumeProfileConfig;
use data::chart::kline::{
    KlineDataPoint, SessionProfileMode, SessionProfilePlacement, SessionVolumeProfileConfig,
};
use exchange::UnixMs;
use exchange::unit::{Price, PriceStep};
use iced::theme::Palette;
use iced::widget::canvas::{self, Path, Stroke};
use iced::{Alignment, Color, Point, Size};
use rustc_hash::FxHashMap;

/// Rendering context shared by the session and fixed-range volume profiles.
pub(crate) struct SessionProfileRenderContext<'a, X, Y> {
    mapping: ChartMapping<X, Y>,
    cell_height: f32,
    palette: &'a Palette,
}

impl<'a, X, Y> SessionProfileRenderContext<'a, X, Y> {
    pub(crate) fn new(mapping: ChartMapping<X, Y>, cell_height: f32, palette: &'a Palette) -> Self {
        Self {
            mapping,
            cell_height,
            palette,
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct ProfileBin {
    buy: f64,
    sell: f64,
}

impl ProfileBin {
    fn volume(self) -> f64 {
        self.buy + self.sell
    }
    fn delta(self) -> f64 {
        self.buy - self.sell
    }
}

#[derive(Debug)]
struct SessionProfile {
    start: u64,
    end: u64,
    rows: Vec<(Price, ProfileBin)>,
    poc: Price,
    vah: Price,
    val: Price,
    vwap: Price,
    high: Price,
    low: Price,
}

fn build_session_profiles(
    data_source: &PlotData<KlineDataPoint>,
    earliest: u64,
    latest: u64,
    tick_size: PriceStep,
    config: &SessionVolumeProfileConfig,
) -> Vec<SessionProfile> {
    let PlotData::TimeBased(timeseries) = data_source else {
        return Vec::new();
    };
    let session_ms = config.interval.milliseconds();
    let row_units = tick_size
        .units
        .saturating_mul(i64::from(config.row_size_ticks.max(1)))
        .max(1);
    let from = align_session_start(earliest, session_ms);
    let mut grouped: FxHashMap<u64, (FxHashMap<i64, ProfileBin>, Price, Price)> =
        FxHashMap::default();

    for (_, dp) in timeseries
        .datapoints
        .range(UnixMs::new(from)..=UnixMs::new(latest))
    {
        if dp.footprint.trades.is_empty() {
            continue;
        }
        let session_start = align_session_start(dp.kline.time.as_u64(), session_ms);
        let entry = grouped
            .entry(session_start)
            .or_insert_with(|| (FxHashMap::default(), dp.kline.high, dp.kline.low));
        entry.1 = entry.1.max(dp.kline.high);
        entry.2 = entry.2.min(dp.kline.low);
        for (price, trades) in &dp.footprint.trades {
            let bin_units = price.units.div_euclid(row_units).saturating_mul(row_units);
            let bin = entry.0.entry(bin_units).or_default();
            bin.buy += trades.buy_qty.to_f64();
            bin.sell += trades.sell_qty.to_f64();
        }
    }

    let mut result = grouped
        .into_iter()
        .filter_map(|(start, (bins, high, low))| {
            let mut rows: Vec<_> = bins
                .into_iter()
                .map(|(units, bin)| (Price::from_units(units.saturating_add(row_units / 2)), bin))
                .filter(|(_, bin)| bin.volume() > 0.0)
                .collect();
            rows.sort_by_key(|(price, _)| *price);
            if rows.is_empty() {
                return None;
            }

            let poc_index = rows
                .iter()
                .enumerate()
                .max_by(|(_, a), (_, b)| a.1.volume().total_cmp(&b.1.volume()))
                .map(|(index, _)| index)?;
            let total: f64 = rows.iter().map(|(_, bin)| bin.volume()).sum();
            let target = total * (f64::from(config.value_area_percent.clamp(1.0, 100.0)) / 100.0);
            let mut included = rows[poc_index].1.volume();
            let mut low_index = poc_index;
            let mut high_index = poc_index;
            while included < target && (low_index > 0 || high_index + 1 < rows.len()) {
                let below = if low_index > 0 {
                    rows[low_index - 1].1.volume()
                } else {
                    -1.0
                };
                let above = if high_index + 1 < rows.len() {
                    rows[high_index + 1].1.volume()
                } else {
                    -1.0
                };
                if above >= below {
                    high_index += 1;
                    included += rows[high_index].1.volume();
                } else {
                    low_index -= 1;
                    included += rows[low_index].1.volume();
                }
            }
            let weighted: f64 = rows
                .iter()
                .map(|(price, bin)| price.to_f64() * bin.volume())
                .sum();
            Some(SessionProfile {
                start,
                end: start.saturating_add(session_ms),
                poc: rows[poc_index].0,
                vah: rows[high_index].0,
                val: rows[low_index].0,
                vwap: Price::from_f64(weighted / total.max(f64::EPSILON)),
                high,
                low,
                rows,
            })
        })
        .collect::<Vec<_>>();
    result.sort_by_key(|profile| profile.start);
    result
}

#[derive(Clone, Copy)]
struct VolumeProfileVisualSettings {
    placement: SessionProfilePlacement,
    mode: SessionProfileMode,
    value_area_percent: f32,
    width_percent: f32,
    row_size_ticks: u16,
    show_poc: bool,
    show_value_area: bool,
    show_vwap: bool,
    show_high_low: bool,
}

impl From<&SessionVolumeProfileConfig> for VolumeProfileVisualSettings {
    fn from(config: &SessionVolumeProfileConfig) -> Self {
        Self {
            placement: config.placement,
            mode: config.mode,
            value_area_percent: config.value_area_percent,
            width_percent: config.width_percent,
            row_size_ticks: config.row_size_ticks,
            show_poc: config.show_poc,
            show_value_area: config.show_value_area,
            show_vwap: config.show_vwap,
            show_high_low: config.show_session_high_low,
        }
    }
}

impl From<&FixedRangeVolumeProfileConfig> for VolumeProfileVisualSettings {
    fn from(config: &FixedRangeVolumeProfileConfig) -> Self {
        Self {
            placement: config.placement,
            mode: config.mode,
            value_area_percent: config.value_area_percent,
            width_percent: config.width_percent,
            row_size_ticks: config.row_size_ticks,
            show_poc: config.show_poc,
            show_value_area: config.show_value_area,
            show_vwap: config.show_vwap,
            show_high_low: config.show_range_high_low,
        }
    }
}

fn build_fixed_range_volume_profile(
    data_source: &PlotData<KlineDataPoint>,
    from: UnixMs,
    to: UnixMs,
    tick_size: PriceStep,
    config: &FixedRangeVolumeProfileConfig,
) -> Option<SessionProfile> {
    build_volume_profile(data_source, from, to, tick_size, config, |_| true)
}

/// Incremental variant used while a fixed-range volume profile is still
/// loading: builds the profile from the buckets that already carry raw trade
/// data (live or fetched), so the drawing fills up chunk by chunk instead of
/// staying hidden until the whole range is covered.
fn build_partial_fixed_range_volume_profile(
    data_source: &PlotData<KlineDataPoint>,
    from: UnixMs,
    to: UnixMs,
    tick_size: PriceStep,
    config: &FixedRangeVolumeProfileConfig,
) -> Option<SessionProfile> {
    build_volume_profile(data_source, from, to, tick_size, config, |dp| {
        dp.trade_coverage != data::chart::kline::TradeCoverage::Unknown
    })
}

fn build_volume_profile(
    data_source: &PlotData<KlineDataPoint>,
    from: UnixMs,
    to: UnixMs,
    tick_size: PriceStep,
    config: &FixedRangeVolumeProfileConfig,
    include: impl Fn(&KlineDataPoint) -> bool,
) -> Option<SessionProfile> {
    let PlotData::TimeBased(timeseries) = data_source else {
        return None;
    };
    if to <= from {
        return None;
    }
    let style = VolumeProfileVisualSettings::from(config);
    let row_units = tick_size
        .units
        .saturating_mul(i64::from(style.row_size_ticks.clamp(1, 50)))
        .max(1);
    let mut bins: FxHashMap<i64, ProfileBin> = FxHashMap::default();
    let mut high: Option<Price> = None;
    let mut low: Option<Price> = None;

    for (_, dp) in timeseries.datapoints.range(from..to) {
        if !include(dp) {
            continue;
        }
        high = Some(high.map_or(dp.kline.high, |value| value.max(dp.kline.high)));
        low = Some(low.map_or(dp.kline.low, |value| value.min(dp.kline.low)));
        for (price, trades) in &dp.footprint.trades {
            let bin_units = price.units.div_euclid(row_units).saturating_mul(row_units);
            let bin = bins.entry(bin_units).or_default();
            bin.buy += trades.buy_qty.to_f64();
            bin.sell += trades.sell_qty.to_f64();
        }
    }

    let high = high?;
    let low = low?;
    let mut rows: Vec<_> = bins
        .into_iter()
        .map(|(units, bin)| (Price::from_units(units.saturating_add(row_units / 2)), bin))
        .filter(|(_, bin)| bin.volume() > 0.0)
        .collect();
    rows.sort_by_key(|(price, _)| *price);
    if rows.is_empty() {
        return None;
    }
    let poc_index = rows
        .iter()
        .enumerate()
        .max_by(|(_, a), (_, b)| a.1.volume().total_cmp(&b.1.volume()))
        .map(|(index, _)| index)?;
    let total: f64 = rows.iter().map(|(_, bin)| bin.volume()).sum();
    let target = total * (f64::from(style.value_area_percent.clamp(50.0, 95.0)) / 100.0);
    let mut included = rows[poc_index].1.volume();
    let mut low_index = poc_index;
    let mut high_index = poc_index;
    while included < target && (low_index > 0 || high_index + 1 < rows.len()) {
        let below = if low_index > 0 {
            rows[low_index - 1].1.volume()
        } else {
            -1.0
        };
        let above = if high_index + 1 < rows.len() {
            rows[high_index + 1].1.volume()
        } else {
            -1.0
        };
        if above >= below {
            high_index += 1;
            included += rows[high_index].1.volume();
        } else {
            low_index -= 1;
            included += rows[low_index].1.volume();
        }
    }
    let weighted: f64 = rows
        .iter()
        .map(|(price, bin)| price.to_f64() * bin.volume())
        .sum();
    Some(SessionProfile {
        start: from.as_u64(),
        end: to.as_u64(),
        poc: rows[poc_index].0,
        vah: rows[high_index].0,
        val: rows[low_index].0,
        vwap: Price::from_f64(weighted / total.max(f64::EPSILON)),
        high,
        low,
        rows,
    })
}

pub(crate) fn draw_session_volume_profiles<X, Y>(
    data_source: &PlotData<KlineDataPoint>,
    frame: &mut canvas::Frame,
    earliest: u64,
    latest: u64,
    ctx: &SessionProfileRenderContext<'_, X, Y>,
    tick_size: PriceStep,
    config: &SessionVolumeProfileConfig,
) where
    X: Fn(u64) -> f32 + Copy,
    Y: Fn(Price) -> f32 + Copy,
{
    let profiles = build_session_profiles(data_source, earliest, latest, tick_size, config);
    let style = VolumeProfileVisualSettings::from(config);
    for profile in profiles {
        draw_volume_profile(frame, profile, ctx, style);
    }
}

pub(crate) fn draw_fixed_range_volume_profile<X, Y>(
    data_source: &PlotData<KlineDataPoint>,
    frame: &mut canvas::Frame,
    from: UnixMs,
    to: UnixMs,
    ctx: &SessionProfileRenderContext<'_, X, Y>,
    tick_size: PriceStep,
    config: &FixedRangeVolumeProfileConfig,
) where
    X: Fn(u64) -> f32 + Copy,
    Y: Fn(Price) -> f32 + Copy,
{
    if let Some(profile) =
        build_fixed_range_volume_profile(data_source, from, to, tick_size, config)
    {
        draw_volume_profile(frame, profile, ctx, config.into());
    }
}

pub(crate) fn draw_partial_fixed_range_volume_profile<X, Y>(
    data_source: &PlotData<KlineDataPoint>,
    frame: &mut canvas::Frame,
    from: UnixMs,
    to: UnixMs,
    ctx: &SessionProfileRenderContext<'_, X, Y>,
    tick_size: PriceStep,
    config: &FixedRangeVolumeProfileConfig,
) where
    X: Fn(u64) -> f32 + Copy,
    Y: Fn(Price) -> f32 + Copy,
{
    if let Some(profile) =
        build_partial_fixed_range_volume_profile(data_source, from, to, tick_size, config)
    {
        draw_volume_profile(frame, profile, ctx, config.into());
    }
}

fn draw_volume_profile<X, Y>(
    frame: &mut canvas::Frame,
    profile: SessionProfile,
    ctx: &SessionProfileRenderContext<'_, X, Y>,
    style: VolumeProfileVisualSettings,
) where
    X: Fn(u64) -> f32 + Copy,
    Y: Fn(Price) -> f32 + Copy,
{
    let row_height = ctx.cell_height * f32::from(style.row_size_ticks.max(1)) * 0.86;
    let session_left = ctx.mapping.x(profile.start);
    let session_right = ctx.mapping.x(profile.end);
    let full_width = (session_right - session_left).abs();
    let max_width = full_width * (style.width_percent.clamp(1.0, 100.0) / 100.0);
    let max_value = profile
        .rows
        .iter()
        .map(|(_, bin)| match style.mode {
            SessionProfileMode::Volume => bin.volume(),
            SessionProfileMode::Delta => bin.delta().abs(),
        })
        .fold(0.0f64, f64::max);
    if max_value <= 0.0 {
        return;
    }
    for (price, bin) in &profile.rows {
        let value = match style.mode {
            SessionProfileMode::Volume => bin.volume(),
            SessionProfileMode::Delta => bin.delta().abs(),
        };
        let width = max_width * (value / max_value) as f32;
        let x = match style.placement {
            SessionProfilePlacement::Left => session_left,
            SessionProfilePlacement::Right => session_right - width,
        };
        let in_value_area = *price >= profile.val && *price <= profile.vah;
        let base = match style.mode {
            SessionProfileMode::Volume => ctx.palette.primary.strong.color,
            SessionProfileMode::Delta if bin.delta() >= 0.0 => ctx.palette.success.strong.color,
            SessionProfileMode::Delta => ctx.palette.danger.strong.color,
        };
        frame.fill_rectangle(
            Point::new(x, ctx.mapping.y(*price) - row_height / 2.0),
            Size::new(width.max(0.1), row_height.max(0.1)),
            base.scale_alpha(if in_value_area { 0.38 } else { 0.18 }),
        );
    }
    let draw_level = |frame: &mut canvas::Frame, price: Price, color: Color, width: f32| {
        frame.stroke(
            &Path::line(
                Point::new(session_left, ctx.mapping.y(price)),
                Point::new(session_right, ctx.mapping.y(price)),
            ),
            Stroke::default().with_color(color).with_width(width),
        );
    };
    let draw_label = |frame: &mut canvas::Frame, text: &str, price: Price, color: Color| {
        let (x, alignment) = match style.placement {
            SessionProfilePlacement::Left => (session_left + 2.0, Alignment::Start),
            SessionProfilePlacement::Right => (session_right - 2.0, Alignment::End),
        };
        draw_cluster_text(
            frame,
            text,
            Point::new(x, ctx.mapping.y(price) - 1.0),
            7.0,
            color,
            alignment,
            Alignment::End,
        );
    };
    if style.show_poc {
        let color = ctx.palette.warning.strong.color.scale_alpha(0.95);
        draw_level(frame, profile.poc, color, 1.6);
        draw_label(frame, "POC", profile.poc, color);
    }
    if style.show_value_area {
        let color = ctx.palette.primary.strong.color.scale_alpha(0.82);
        draw_level(frame, profile.vah, color, 1.0);
        draw_level(frame, profile.val, color, 1.0);
        draw_label(frame, "VAH", profile.vah, color);
        draw_label(frame, "VAL", profile.val, color);
    }
    if style.show_vwap {
        let color = ctx.palette.success.base.color.scale_alpha(0.85);
        draw_level(frame, profile.vwap, color, 1.0);
        draw_label(frame, "VWAP", profile.vwap, color);
    }
    if style.show_high_low {
        let color = ctx.palette.background.strong.text.scale_alpha(0.42);
        draw_level(frame, profile.high, color, 0.7);
        draw_level(frame, profile.low, color, 0.7);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use data::aggr::time::TimeSeries;
    use exchange::unit::Qty;
    use exchange::{Kline, Timeframe, Trade, Volume};

    fn test_trade(id: u64, time: u64, price: f64, qty: f64, is_sell: bool) -> Trade {
        Trade {
            id: Some(id),
            time: UnixMs::new(time),
            is_sell,
            price: Price::from_f64(price),
            qty: Qty::from_f64(qty),
        }
    }

    #[test]
    fn session_profile_bins_trades_and_computes_value_area_and_vwap() {
        let ticker_info = exchange::TickerInfo::new(
            exchange::Ticker::new("BTCUSDT", exchange::adapter::Exchange::BinanceLinear),
            1.0,
            0.001,
            None,
        );
        let step = PriceStep::from(ticker_info.min_ticksize);
        let kline = Kline::new(
            0,
            100.0,
            102.0,
            99.0,
            101.0,
            Volume::TotalOnly(Qty::from_f64(1.0)),
            ticker_info.min_ticksize,
        );
        let trades = [
            test_trade(1, 1_000, 100.0, 3.0, false),
            test_trade(2, 2_000, 100.0, 1.0, true),
            test_trade(3, 3_000, 101.0, 1.0, false),
            test_trade(4, 4_000, 102.0, 5.0, false),
        ];
        let series =
            TimeSeries::<KlineDataPoint>::new(Timeframe::M1, step, &[kline]).with_trades(&trades);
        let config = SessionVolumeProfileConfig {
            interval: data::chart::kline::SessionProfileInterval::Hourly,
            row_size_ticks: 1,
            ..SessionVolumeProfileConfig::default()
        };
        let profiles =
            build_session_profiles(&PlotData::TimeBased(series), 0, 60_000, step, &config);
        assert_eq!(profiles.len(), 1);
        let profile = &profiles[0];
        assert_eq!(profile.start, 0);
        assert_eq!(profile.end, 3_600_000);
        assert_eq!(profile.rows.len(), 3);
        let (_, bin) = profile
            .rows
            .iter()
            .find(|(price, _)| (price.to_f64() - 100.5).abs() < 1e-9)
            .expect("100.5 bin");
        assert_eq!(bin.volume(), 4.0);
        assert_eq!(bin.delta(), 2.0);
        assert_eq!(profile.poc.to_f64(), 102.5);
        assert!((profile.vwap.to_f64() - 101.6).abs() < 1e-9);
        assert_eq!(profile.high.to_f64(), 102.0);
        assert_eq!(profile.low.to_f64(), 99.0);
        assert!(profile.val <= profile.poc && profile.poc <= profile.vah);
    }
}
