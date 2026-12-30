use super::{Chart, Message, PlotConstants, ViewState};
use crate::modal::pane::settings::study::{self, Study};
use data::chart::heatmap::{Config, HeatmapDataPoint, HeatmapStudy, HistoricalDepth, QtyScale};
use data::chart::indicator::HeatmapIndicator;
use data::chart::{Basis, ViewConfig};
use data::orderflow::iceberg::IcebergEvent;
use data::{aggr::time::TimeSeries, chart::Autoscale};
use exchange::depth::Depth;
use exchange::unit::{Price, PriceStep};
use exchange::{TickerInfo, UnixMs};

use iced::{Element, Vector};

use enum_map::EnumMap;
use std::{collections::VecDeque, sync::Arc, time::Instant};

mod render;
mod state;

use render::DEFAULT_CELL_WIDTH;
use state::MAX_PAUSE_REPLAY_PER_STEP;

const MIN_SCALING: f32 = 0.6;
const MAX_SCALING: f32 = 1.2;

const MAX_CELL_WIDTH: f32 = 12.0;
const MIN_CELL_WIDTH: f32 = 1.0;

const MAX_CELL_HEIGHT: f32 = 10.0;
const MIN_CELL_HEIGHT: f32 = 1.0;

impl Chart for HeatmapChart {
    type IndicatorKind = HeatmapIndicator;

    fn state(&self) -> &ViewState {
        &self.chart
    }

    fn mut_state(&mut self) -> &mut ViewState {
        &mut self.chart
    }

    fn invalidate_crosshair(&mut self) {
        self.chart.cache.clear_crosshair();
    }

    fn invalidate_all(&mut self) {
        self.invalidate(None);
    }

    fn view_indicators(&'_ self, _indicators: &[Self::IndicatorKind]) -> Vec<Element<'_, Message>> {
        vec![]
    }

    fn visible_timerange(&self) -> Option<(u64, u64)> {
        let chart = self.state();
        let region = chart.visible_region(chart.bounds.size());

        if region.width == 0.0 {
            return None;
        }

        Some((
            chart.x_to_interval(region.x),
            chart.x_to_interval(region.x + region.width),
        ))
    }

    fn interval_keys(&self) -> Option<Vec<u64>> {
        None
    }

    fn autoscaled_coords(&self) -> Vector {
        let chart = self.state();
        Vector::new(
            0.5 * (chart.bounds.width / chart.scaling) - (90.0 / chart.scaling),
            chart.translation.y,
        )
    }

    fn supports_fit_autoscaling(&self) -> bool {
        false
    }

    fn is_empty(&self) -> bool {
        self.heatmap.is_empty()
    }
}

impl PlotConstants for HeatmapChart {
    fn min_scaling(&self) -> f32 {
        MIN_SCALING
    }

    fn max_scaling(&self) -> f32 {
        MAX_SCALING
    }

    fn max_cell_width(&self) -> f32 {
        MAX_CELL_WIDTH
    }

    fn min_cell_width(&self) -> f32 {
        MIN_CELL_WIDTH
    }

    fn max_cell_height(&self) -> f32 {
        MAX_CELL_HEIGHT
    }

    fn min_cell_height(&self) -> f32 {
        MIN_CELL_HEIGHT
    }

    fn default_cell_width(&self) -> f32 {
        DEFAULT_CELL_WIDTH
    }
}

#[derive(Default)]
enum IndicatorData {
    #[default]
    Volume,
    IcebergDetection,
}

/// Time-and-price heatmap backed by historical depth runs and trade bubbles.
///
/// While the live edge is offscreen, incoming depth snapshots enter a bounded,
/// timestamp-sorted buffer. The buffer holds at most [`state::MAX_PAUSE_BUFFER_SNAPSHOTS`]
/// `Arc<Depth>` entries at all times. A snapshot with the same rounded timestamp
/// replaces the buffered snapshot for that bucket. When the buffer is full, the
/// earliest retained snapshot is evicted. An out-of-order snapshot strictly older
/// than the retained front is dropped instead of evicting newer data.
///
/// On resume, buffered snapshots replay in bounded batches of at most
/// [`state::MAX_PAUSE_REPLAY_PER_STEP`] entries from `insert_depth` and from `invalidate`.
/// Live snapshots that arrive while replay is draining enter the same ordered
/// buffer, so strict timestamp order is preserved without unbounded memory or a
/// large synchronous replay on the UI thread. If a pause episode overflowed,
/// resume marks a discontinuity in [`HistoricalDepth`] instead of discarding
/// valid pre-pause depth history; the dropped interval therefore has no false
/// continuity. Cleanup runs during and after replay so trades, depth runs, and
/// recorded discontinuities remain bounded and synchronized across pause cycles.
pub struct HeatmapChart {
    chart: ViewState,
    live_trade_cursor: data::store::LiveTradeCursor,
    trades: TimeSeries<HeatmapDataPoint>,
    indicators: EnumMap<HeatmapIndicator, Option<IndicatorData>>,
    pause_buffer: VecDeque<(UnixMs, Arc<Depth>)>,
    pause_overflowed: bool,
    pause_dropped_snapshots: u64,
    heatmap: HistoricalDepth,
    visual_config: Config,
    study_configurator: study::Configurator<HeatmapStudy>,
    last_tick: Instant,
    pub studies: Vec<HeatmapStudy>,
    iceberg_events: std::collections::VecDeque<IcebergEvent>,
}

impl HeatmapChart {
    pub fn new(
        layout: ViewConfig,
        basis: Basis,
        step: PriceStep,
        enabled_indicators: &[HeatmapIndicator],
        ticker_info: TickerInfo,
        config: Option<Config>,
        studies: Vec<HeatmapStudy>,
    ) -> Self {
        let (basis, timeframe) = data::chart::heatmap::normalize_basis(basis, ticker_info);
        let mut indicators = EnumMap::default();
        for &indicator in enabled_indicators {
            indicators[indicator] = Some(match indicator {
                HeatmapIndicator::Volume => IndicatorData::Volume,
                HeatmapIndicator::IcebergDetection => IndicatorData::IcebergDetection,
            });
        }
        let mut visual_config = config.unwrap_or_default();
        visual_config.iceberg_detector.enabled =
            enabled_indicators.contains(&HeatmapIndicator::IcebergDetection);

        let heatmap = HistoricalDepth::new(ticker_info.min_qty, step, timeframe);

        let view_state = ViewState::new(
            basis,
            step,
            ticker_info,
            ViewConfig {
                splits: layout.splits.clone(),
                autoscale: Some(Autoscale::CenterLatest),
            },
            DEFAULT_CELL_WIDTH,
            4.0,
        );

        HeatmapChart {
            chart: view_state,
            live_trade_cursor: data::store::LiveTradeCursor::default(),
            indicators,
            pause_buffer: VecDeque::new(),
            pause_overflowed: false,
            pause_dropped_snapshots: 0,
            heatmap,
            trades: TimeSeries::<HeatmapDataPoint>::new(timeframe, step),
            visual_config,
            study_configurator: study::Configurator::new(),
            studies,
            last_tick: Instant::now(),
            iceberg_events: std::collections::VecDeque::new(),
        }
    }

    #[cfg(test)]
    pub(crate) fn grouped_trade_count(&self) -> usize {
        self.trades
            .datapoints
            .values()
            .map(|datapoint| datapoint.grouped_trades.len())
            .sum()
    }

    #[cfg(test)]
    pub(crate) fn depth_discontinuities(&self) -> &[(UnixMs, UnixMs)] {
        self.heatmap.discontinuities()
    }

    #[cfg(test)]
    pub(crate) fn depth_runs_at(&self, price: Price) -> Vec<data::chart::heatmap::OrderRun> {
        self.heatmap
            .iter_time_filtered(UnixMs::new(0), UnixMs::new(u64::MAX), price, price)
            .flat_map(|(_, runs)| runs.iter().copied())
            .collect()
    }

    pub fn visual_config(&self) -> Config {
        self.visual_config
    }

    pub fn detector_key(&self) -> crate::connector::iceberg::DetectorKey {
        crate::connector::iceberg::DetectorKey {
            ticker_info: self.chart.ticker_info,
            tick_size: self.chart.tick_size,
        }
    }

    pub fn set_visual_config(&mut self, mut visual_config: Config) {
        visual_config.iceberg_detector.enabled =
            self.indicators[HeatmapIndicator::IcebergDetection].is_some();
        self.visual_config = visual_config;
        self.invalidate(Some(Instant::now()));
    }

    pub fn set_basis(&mut self, basis: Basis) {
        let (basis, timeframe) =
            data::chart::heatmap::normalize_basis(basis, self.chart.ticker_info);
        self.chart.basis = basis;
        self.chart.last_price = None;
        self.chart.max_price = Price::from_f32(0.0);

        self.trades.datapoints.clear();
        self.heatmap = HistoricalDepth::new(
            self.chart.ticker_info.min_qty,
            self.chart.tick_size,
            timeframe,
        );

        let chart = &mut self.chart;
        chart.translation = Vector::new(
            0.5 * (chart.bounds.width / chart.scaling) - (90.0 / chart.scaling),
            0.0,
        );

        self.invalidate(None);
    }

    pub fn study_configurator(&self) -> &study::Configurator<HeatmapStudy> {
        &self.study_configurator
    }

    pub fn update_study_configurator(&mut self, message: study::Message<HeatmapStudy>) {
        let studies = &mut self.studies;

        match self.study_configurator.update(message) {
            Some(study::Action::ToggleStudy(study, is_selected)) => {
                if is_selected {
                    let already_exists = studies.iter().any(|s| s.is_same_type(&study));
                    if !already_exists {
                        studies.push(study);
                    }
                } else {
                    studies.retain(|s| !s.is_same_type(&study));
                }
            }
            Some(study::Action::ConfigureStudy(study)) => {
                if let Some(existing_study) = studies.iter_mut().find(|s| s.is_same_type(&study)) {
                    *existing_study = study;
                }
            }
            None => {}
        }

        self.invalidate(None);
    }

    pub fn basis_interval(&self) -> Option<u64> {
        match self.chart.basis {
            Basis::Time(interval) => Some(interval.to_milliseconds()),
            Basis::Tick(_) => None,
        }
    }

    pub fn chart_layout(&self) -> ViewConfig {
        self.chart.layout()
    }

    pub fn change_tick_size(&mut self, step: PriceStep) {
        let chart_state = self.mut_state();

        let (_, timeframe) =
            data::chart::heatmap::normalize_basis(chart_state.basis, chart_state.ticker_info);

        chart_state.cell_height = 4.0;
        chart_state.tick_size = step;

        self.trades.datapoints.clear();
        self.heatmap = HistoricalDepth::new(self.chart.ticker_info.min_qty, step, timeframe);
    }

    pub fn tick_size(&self) -> PriceStep {
        self.chart.tick_size
    }

    pub fn toggle_indicator(&mut self, indicator: HeatmapIndicator) {
        if self.indicators[indicator].is_some() {
            self.indicators[indicator] = None;
        } else {
            let data = match indicator {
                HeatmapIndicator::Volume => IndicatorData::Volume,
                HeatmapIndicator::IcebergDetection => IndicatorData::IcebergDetection,
            };
            self.indicators[indicator] = Some(data);
        }

        self.visual_config.iceberg_detector.enabled =
            self.indicators[HeatmapIndicator::IcebergDetection].is_some();
        if indicator == HeatmapIndicator::IcebergDetection
            && !self.visual_config.iceberg_detector.enabled
        {
            self.iceberg_events.clear();
            self.invalidate(None);
        }
    }

    pub fn invalidate(&mut self, now: Option<Instant>) -> Option<super::Action> {
        {
            let chart = &mut self.chart;

            if chart.layout.autoscale.is_some() {
                chart.translation = Vector::new(
                    0.5 * (chart.bounds.width / chart.scaling) - (90.0 / chart.scaling),
                    0.0,
                );
            }

            chart.cache.clear_all();
        }

        if let Some(t) = now {
            self.last_tick = t;
        }

        if !self.is_paused() && !self.pause_buffer.is_empty() {
            self.replay_pause_buffer_batch(MAX_PAUSE_REPLAY_PER_STEP);
        }

        None
    }

    pub fn last_update(&self) -> Instant {
        self.last_tick
    }

    fn calc_qty_scales(
        &self,
        earliest: u64,
        latest: u64,
        highest: Price,
        lowest: Price,
    ) -> QtyScale {
        let market_type = self.chart.ticker_info.market_type();

        let (max_trade_qty, max_aggr_volume) = self
            .trades
            .max_trade_qty_and_aggr_volume(UnixMs::new(earliest), UnixMs::new(latest));

        let max_depth_qty = self.heatmap.max_depth_qty_in_range(
            UnixMs::new(earliest),
            UnixMs::new(latest),
            highest,
            lowest,
            market_type,
            self.visual_config.order_size_filter,
        );

        QtyScale {
            max_trade_qty,
            max_aggr_volume,
            max_depth_qty,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::state::{MAX_PAUSE_BUFFER_SNAPSHOTS, MAX_PAUSE_REPLAY_PER_STEP};
    use super::*;
    use data::TickerStore;
    use data::chart::heatmap::OrderRun;
    use exchange::{
        Ticker, Trade,
        adapter::Exchange,
        unit::{Price, Qty},
    };
    use std::collections::BTreeMap;

    const INTERVAL_MS: u64 = 60_000;
    const BASE_MS: u64 = 1_800_000_000_000;

    fn test_ticker() -> TickerInfo {
        TickerInfo::new(
            Ticker::new("BTCUSDT", Exchange::BinanceLinear),
            0.01,
            0.001,
            None,
        )
    }

    fn test_depth(mid: f64) -> Arc<Depth> {
        let mut bids = BTreeMap::new();
        bids.insert(Price::from_f64(mid - 1.0), Qty::from_f64(2.0));
        let mut asks = BTreeMap::new();
        asks.insert(Price::from_f64(mid + 1.0), Qty::from_f64(3.0));
        Arc::new(Depth { bids, asks })
    }

    fn test_depth_with_bids(bids: &[(f64, f64)], ask_price: f64, ask_qty: f64) -> Arc<Depth> {
        let mut bid_levels = BTreeMap::new();
        for &(price, qty) in bids {
            bid_levels.insert(Price::from_f64(price), Qty::from_f64(qty));
        }
        let mut asks = BTreeMap::new();
        asks.insert(Price::from_f64(ask_price), Qty::from_f64(ask_qty));
        Arc::new(Depth {
            bids: bid_levels,
            asks,
        })
    }

    fn test_trade(time: UnixMs, price: f64, qty: f64) -> Trade {
        Trade {
            id: None,
            time,
            is_sell: false,
            price: Price::from_f64(price),
            qty: Qty::from_f64(qty),
        }
    }

    fn test_chart() -> HeatmapChart {
        let ticker = test_ticker();
        HeatmapChart::new(
            ViewConfig::default(),
            Basis::Time(exchange::Timeframe::M1),
            PriceStep { units: 1 },
            &[],
            ticker,
            None,
            Vec::new(),
        )
    }

    fn bid_price(price: f64) -> Price {
        Price::from_f64(price).round_to_side_step(true, PriceStep { units: 1 })
    }

    fn runs_at(heatmap: &HistoricalDepth, price: Price, latest: UnixMs) -> Vec<OrderRun> {
        let mut runs = Vec::new();
        for (level_price, level_runs) in
            heatmap.iter_time_filtered(UnixMs::new(0), latest, price, price)
        {
            if *level_price == price {
                runs.extend(level_runs.iter().copied());
            }
        }
        runs
    }

    fn assert_pause_buffer_sorted(chart: &HeatmapChart) {
        let mut previous: Option<UnixMs> = None;
        for (time, _) in &chart.pause_buffer {
            if let Some(previous) = previous {
                assert!(
                    *time > previous,
                    "pause buffer timestamps must be strictly increasing"
                );
            }
            previous = Some(*time);
        }
    }

    fn drain_pause_buffer(chart: &mut HeatmapChart) {
        assert!(chart.chart.layout.autoscale.is_none());
        assert!(!chart.is_paused(), "chart must be unpaused before draining");
        let mut steps = 0usize;
        while !chart.pause_buffer.is_empty() {
            let before = chart.pause_buffer.len();
            chart.invalidate(None);
            let drained = before.saturating_sub(chart.pause_buffer.len());
            assert!(drained > 0, "each drain step must make progress");
            assert!(
                drained <= MAX_PAUSE_REPLAY_PER_STEP,
                "one call must not replay more than the batch budget"
            );
            assert!(chart.pause_buffer.len() <= MAX_PAUSE_BUFFER_SNAPSHOTS);
            assert_pause_buffer_sorted(chart);
            steps += 1;
            assert!(
                steps <= MAX_PAUSE_BUFFER_SNAPSHOTS / MAX_PAUSE_REPLAY_PER_STEP + 4,
                "drain must finish in bounded steps"
            );
        }
    }

    #[test]
    fn pause_buffer_is_bounded_and_replays_without_cloning_depth() {
        let mut chart = test_chart();
        chart.chart.layout.autoscale = None;
        chart.chart.translation.x = 10_000.0;
        let base = UnixMs::new(BASE_MS);
        let interval_ms = INTERVAL_MS;

        let first = test_depth(100_000.0);
        let first_ptr = Arc::as_ptr(&first);
        chart.insert_depth(first.clone(), base);
        assert_eq!(Arc::strong_count(&first), 2);
        assert!(Arc::ptr_eq(&chart.pause_buffer[0].1, &first));
        assert_eq!(Arc::as_ptr(&chart.pause_buffer[0].1), first_ptr);

        for index in 1..=(MAX_PAUSE_BUFFER_SNAPSHOTS as u64 + 4) {
            let update_t = base.saturating_add(index * interval_ms);
            chart.insert_depth(test_depth(100_000.0 + index as f64), update_t);
        }
        assert_eq!(chart.pause_buffer.len(), MAX_PAUSE_BUFFER_SNAPSHOTS);
        assert_eq!(
            chart.pause_buffer.front().map(|(time, _)| *time),
            Some(base.saturating_add(5 * interval_ms))
        );
        assert_eq!(Arc::strong_count(&first), 1);
        assert!(chart.pause_overflowed);
        assert_eq!(chart.pause_dropped_snapshots, 5);
        assert_pause_buffer_sorted(&chart);

        chart.chart.translation.x = 0.0;
        let final_t = base.saturating_add((MAX_PAUSE_BUFFER_SNAPSHOTS as u64 + 5) * interval_ms);
        chart.insert_depth(test_depth(200_000.0), final_t);

        // Only one bounded batch drains in this call; the live snapshot joins
        // the ordered tail of the buffer so replay stays chronological.
        assert_eq!(
            chart.pause_buffer.len(),
            MAX_PAUSE_BUFFER_SNAPSHOTS - MAX_PAUSE_REPLAY_PER_STEP + 1
        );
        assert_eq!(
            chart.pause_buffer.back().map(|(time, _)| *time),
            Some(final_t)
        );
        assert_eq!(Arc::strong_count(&first), 1);
        assert!(!chart.pause_overflowed);
        assert_eq!(chart.pause_dropped_snapshots, 0);
        assert_pause_buffer_sorted(&chart);

        drain_pause_buffer(&mut chart);
        assert!(chart.pause_buffer.is_empty());
        assert!(!chart.heatmap.is_empty());
        assert_eq!(chart.chart.latest_x, final_t.as_u64());
        assert!(!chart.pause_overflowed);
        assert_eq!(chart.pause_dropped_snapshots, 0);
    }

    #[test]
    fn pause_overflow_preserves_pre_pause_history_and_records_discontinuity() {
        let mut chart = test_chart();
        chart.chart.layout.autoscale = None;
        let base = UnixMs::new(BASE_MS);
        let interval_ms = INTERVAL_MS;
        let far_future = base.saturating_add(100_000 * interval_ms);

        // Pre-pause depth has one level absent from the retained buffer and one
        // level that reappears with the same quantity after the dropped gap.
        chart.insert_depth(
            test_depth_with_bids(&[(98_000.0, 5.0), (99_999.0, 2.0)], 100_001.0, 3.0),
            base,
        );
        let stale_price = bid_price(98_000.0);
        let returned_price = bid_price(99_999.0);
        assert_eq!(runs_at(&chart.heatmap, stale_price, far_future).len(), 1);
        assert_eq!(runs_at(&chart.heatmap, returned_price, far_future).len(), 1);

        chart.chart.translation.x = 10_000.0;
        let pause_start = base.saturating_add(interval_ms);
        for index in 0..(MAX_PAUSE_BUFFER_SNAPSHOTS as u64 + 3) {
            let update_t = pause_start.saturating_add(index * interval_ms);
            chart.insert_depth(test_depth(100_000.0), update_t);
        }
        assert_eq!(chart.pause_buffer.len(), MAX_PAUSE_BUFFER_SNAPSHOTS);
        assert!(chart.pause_overflowed);
        assert_eq!(chart.pause_dropped_snapshots, 3);
        let retained_front = pause_start.saturating_add(3 * interval_ms);
        assert_eq!(
            chart.pause_buffer.front().map(|(time, _)| *time),
            Some(retained_front)
        );

        chart.chart.translation.x = 0.0;
        chart.invalidate(None);
        assert_eq!(
            chart.pause_buffer.len(),
            MAX_PAUSE_BUFFER_SNAPSHOTS - MAX_PAUSE_REPLAY_PER_STEP
        );
        assert!(!chart.pause_overflowed);
        assert_eq!(chart.pause_dropped_snapshots, 0);

        let previous_until = base.saturating_add(interval_ms);
        assert_eq!(
            chart.heatmap.discontinuities(),
            &[(previous_until, retained_front)]
        );
        assert!(!chart.heatmap.has_discontinuity_in_range(base, base));

        let stale_runs = runs_at(&chart.heatmap, stale_price, far_future);
        assert_eq!(
            stale_runs.len(),
            1,
            "pre-pause history must be preserved across overflow"
        );
        assert_eq!(stale_runs[0].start_time, base);
        assert_eq!(stale_runs[0].until_time, previous_until);
        assert!(
            chart
                .heatmap
                .iter_time_filtered(
                    UnixMs::new(0),
                    previous_until,
                    Price::from_f64(98_100.0),
                    Price::from_f64(97_900.0),
                )
                .next()
                .is_some(),
            "valid pre-pause depth history must remain queryable"
        );

        let gap_levels = chart
            .heatmap
            .iter_time_filtered(
                previous_until.saturating_add(1),
                retained_front.saturating_sub(1),
                Price::from_f64(110_000.0),
                Price::from_f64(90_000.0),
            )
            .count();
        assert_eq!(
            gap_levels, 0,
            "dropped interval must have zero false depth continuity"
        );

        let returned_runs = runs_at(&chart.heatmap, returned_price, far_future);
        assert_eq!(returned_runs.len(), 2);
        assert_eq!(returned_runs[0].start_time, base);
        assert_eq!(returned_runs[0].until_time, previous_until);
        assert_eq!(returned_runs[1].start_time, retained_front);
        assert_eq!(returned_runs[1].qty, Qty::from_f64(2.0));

        drain_pause_buffer(&mut chart);
        assert!(chart.pause_buffer.is_empty());
        let returned_runs = runs_at(&chart.heatmap, returned_price, far_future);
        assert_eq!(returned_runs.len(), 2);
        assert_eq!(returned_runs[0].until_time, previous_until);
        assert_eq!(returned_runs[1].start_time, retained_front);
        let last_retained =
            pause_start.saturating_add((MAX_PAUSE_BUFFER_SNAPSHOTS as u64 + 2) * interval_ms);
        assert_eq!(
            returned_runs[1].until_time,
            last_retained.saturating_add(interval_ms)
        );
        assert_eq!(chart.chart.latest_x, last_retained.as_u64());
        assert_eq!(
            chart.heatmap.discontinuities(),
            &[(previous_until, retained_front)]
        );
    }

    #[test]
    fn pause_overflow_tracking_and_continuity_reset_between_pause_episodes() {
        let mut chart = test_chart();
        chart.chart.layout.autoscale = None;
        chart.chart.translation.x = 0.0;
        let base = UnixMs::new(BASE_MS);
        let interval_ms = INTERVAL_MS;
        let far_future = base.saturating_add(100_000 * interval_ms);
        let price = bid_price(99_999.0);

        chart.insert_depth(test_depth(100_000.0), base);

        // Episode 1: non-overflow pause/resume preserves continuity and counters.
        chart.chart.translation.x = 10_000.0;
        for index in 0..10u64 {
            let t = base.saturating_add((index + 1) * interval_ms);
            chart.insert_depth(test_depth(100_000.0), t);
        }
        assert_eq!(chart.pause_buffer.len(), 10);
        assert!(!chart.pause_overflowed);
        assert_eq!(chart.pause_dropped_snapshots, 0);

        chart.chart.translation.x = 0.0;
        chart.invalidate(None);
        assert!(chart.pause_buffer.is_empty());
        assert!(!chart.pause_overflowed);
        assert_eq!(chart.pause_dropped_snapshots, 0);
        assert!(chart.heatmap.discontinuities().is_empty());
        let runs = runs_at(&chart.heatmap, price, far_future);
        assert_eq!(runs.len(), 1, "no-overflow resume must keep one run");
        assert_eq!(runs[0].start_time, base);
        assert_eq!(runs[0].until_time, base.saturating_add(11 * interval_ms));

        // Episode 2: overflow records a discontinuity and resets episode counters.
        let episode2_start = base.saturating_add(11 * interval_ms);
        chart.chart.translation.x = 10_000.0;
        for index in 0..(MAX_PAUSE_BUFFER_SNAPSHOTS as u64 + 2) {
            let t = episode2_start.saturating_add(index * interval_ms);
            chart.insert_depth(test_depth(100_000.0), t);
        }
        assert!(chart.pause_overflowed);
        assert_eq!(chart.pause_dropped_snapshots, 2);
        let retained_front = episode2_start.saturating_add(2 * interval_ms);
        assert_eq!(
            chart.pause_buffer.front().map(|(time, _)| *time),
            Some(retained_front)
        );

        chart.chart.translation.x = 0.0;
        chart.invalidate(None);
        assert_eq!(
            chart.pause_buffer.len(),
            MAX_PAUSE_BUFFER_SNAPSHOTS - MAX_PAUSE_REPLAY_PER_STEP
        );
        assert!(!chart.pause_overflowed);
        assert_eq!(chart.pause_dropped_snapshots, 0);
        let expected_gap = (episode2_start, retained_front);
        assert_eq!(chart.heatmap.discontinuities(), &[expected_gap]);
        let mut runs = runs_at(&chart.heatmap, price, far_future);
        assert_eq!(runs.len(), 2);
        assert_eq!(runs[0].start_time, base);
        assert_eq!(runs[0].until_time, episode2_start);
        assert_eq!(runs[1].start_time, retained_front);

        drain_pause_buffer(&mut chart);
        let last_episode2 =
            episode2_start.saturating_add((MAX_PAUSE_BUFFER_SNAPSHOTS as u64 + 1) * interval_ms);
        runs = runs_at(&chart.heatmap, price, far_future);
        assert_eq!(runs.len(), 2);
        assert_eq!(runs[1].start_time, retained_front);
        assert_eq!(
            runs[1].until_time,
            last_episode2.saturating_add(interval_ms)
        );
        assert_eq!(chart.heatmap.discontinuities(), &[expected_gap]);

        // Episode 3: a later non-overflow pause adds no discontinuity and extends
        // the post-gap run continuously.
        let episode3_start = last_episode2.saturating_add(interval_ms);
        chart.chart.translation.x = 10_000.0;
        for index in 0..5u64 {
            let t = episode3_start.saturating_add(index * interval_ms);
            chart.insert_depth(test_depth(100_000.0), t);
        }
        assert!(!chart.pause_overflowed);
        assert_eq!(chart.pause_dropped_snapshots, 0);
        chart.chart.translation.x = 0.0;
        chart.invalidate(None);
        assert!(chart.pause_buffer.is_empty());
        assert_eq!(chart.heatmap.discontinuities(), &[expected_gap]);
        runs = runs_at(&chart.heatmap, price, far_future);
        assert_eq!(runs.len(), 2);
        assert_eq!(runs[1].start_time, retained_front);
        assert_eq!(
            runs[1].until_time,
            episode3_start.saturating_add(5 * interval_ms)
        );
    }

    #[test]
    fn full_pause_buffer_drains_in_bounded_batches_in_timestamp_order() {
        let mut chart = test_chart();
        chart.chart.layout.autoscale = None;
        chart.chart.translation.x = 10_000.0;
        let base = UnixMs::new(BASE_MS);
        let interval_ms = INTERVAL_MS;

        for index in 0..MAX_PAUSE_BUFFER_SNAPSHOTS as u64 {
            let t = base.saturating_add((index + 1) * interval_ms);
            chart.insert_depth(test_depth(100_000.0), t);
        }
        assert_eq!(chart.pause_buffer.len(), MAX_PAUSE_BUFFER_SNAPSHOTS);
        assert!(!chart.pause_overflowed);
        assert_pause_buffer_sorted(&chart);

        chart.chart.translation.x = 0.0;
        let mut processed = 0u64;
        let mut steps = 0usize;
        let mut previous_processed: Option<UnixMs> = None;
        while !chart.pause_buffer.is_empty() {
            let before_len = chart.pause_buffer.len();
            let front_time = chart
                .pause_buffer
                .front()
                .map(|(time, _)| *time)
                .expect("non-empty buffer has a front");
            chart.invalidate(None);
            let drained = before_len - chart.pause_buffer.len();
            assert!(drained > 0 && drained <= MAX_PAUSE_REPLAY_PER_STEP);
            processed += drained as u64;
            steps += 1;
            let expected_last =
                UnixMs::new(front_time.as_u64() + (drained as u64 - 1) * interval_ms);
            assert_eq!(
                chart.heatmap.last_snapshot_time(),
                Some(expected_last),
                "a batch must process its slice in timestamp order"
            );
            if let Some(previous) = previous_processed {
                assert!(
                    expected_last > previous,
                    "processed timestamps must advance monotonically"
                );
            }
            previous_processed = Some(expected_last);
            assert_eq!(chart.chart.latest_x, expected_last.as_u64());
            assert!(chart.pause_buffer.len() <= MAX_PAUSE_BUFFER_SNAPSHOTS);
            assert_pause_buffer_sorted(&chart);
        }

        assert_eq!(processed, MAX_PAUSE_BUFFER_SNAPSHOTS as u64);
        assert_eq!(
            steps,
            MAX_PAUSE_BUFFER_SNAPSHOTS / MAX_PAUSE_REPLAY_PER_STEP
        );
        assert_eq!(
            chart.heatmap.last_snapshot_time(),
            Some(base.saturating_add(MAX_PAUSE_BUFFER_SNAPSHOTS as u64 * interval_ms))
        );
        assert_eq!(
            chart.chart.latest_x,
            base.as_u64() + MAX_PAUSE_BUFFER_SNAPSHOTS as u64 * interval_ms
        );
    }

    #[test]
    fn live_snapshots_and_repause_mid_replay_stay_ordered_and_bounded() {
        let mut chart = test_chart();
        chart.chart.layout.autoscale = None;
        chart.chart.translation.x = 10_000.0;
        let base = UnixMs::new(BASE_MS);
        let interval_ms = INTERVAL_MS;

        for index in 0..MAX_PAUSE_BUFFER_SNAPSHOTS as u64 {
            let t = base.saturating_add((index + 1) * interval_ms);
            chart.insert_depth(test_depth(100_000.0), t);
        }
        assert_eq!(chart.pause_buffer.len(), MAX_PAUSE_BUFFER_SNAPSHOTS);

        // Unpause via insert_depth: one batch drains, the live snapshot enters
        // the ordered buffer tail, and memory stays at or below the cap.
        chart.chart.translation.x = 0.0;
        let live_t = base.saturating_add((MAX_PAUSE_BUFFER_SNAPSHOTS as u64 + 1) * interval_ms);
        chart.insert_depth(test_depth(100_000.0), live_t);
        assert_eq!(
            chart.heatmap.last_snapshot_time(),
            Some(base.saturating_add(MAX_PAUSE_REPLAY_PER_STEP as u64 * interval_ms))
        );
        assert_eq!(
            chart.pause_buffer.len(),
            MAX_PAUSE_BUFFER_SNAPSHOTS - MAX_PAUSE_REPLAY_PER_STEP + 1
        );
        assert_eq!(
            chart.pause_buffer.back().map(|(time, _)| *time),
            Some(live_t)
        );
        assert!(chart.pause_buffer.len() <= MAX_PAUSE_BUFFER_SNAPSHOTS);
        assert_pause_buffer_sorted(&chart);

        // Re-pause in the middle of replay and feed more snapshots than capacity.
        chart.chart.translation.x = 10_000.0;
        let before_repause = chart.pause_buffer.len();
        chart.invalidate(None);
        assert_eq!(chart.pause_buffer.len(), before_repause);
        for index in 0..(MAX_PAUSE_BUFFER_SNAPSHOTS as u64 + 16) {
            let t = live_t.saturating_add((index + 1) * interval_ms);
            chart.insert_depth(test_depth(100_000.0), t);
        }
        assert_eq!(chart.pause_buffer.len(), MAX_PAUSE_BUFFER_SNAPSHOTS);
        assert!(chart.pause_overflowed);
        assert_eq!(
            chart.pause_dropped_snapshots,
            (before_repause + MAX_PAUSE_BUFFER_SNAPSHOTS + 16 - MAX_PAUSE_BUFFER_SNAPSHOTS) as u64
        );
        let retained_front = live_t.saturating_add(17 * interval_ms);
        assert_eq!(
            chart.pause_buffer.front().map(|(time, _)| *time),
            Some(retained_front)
        );
        assert_pause_buffer_sorted(&chart);

        // Unpausing again marks a discontinuity for the dropped middle window
        // and drains in bounded steps to the newest retained snapshot.
        chart.chart.translation.x = 0.0;
        let mut steps = 0usize;
        while !chart.pause_buffer.is_empty() {
            let before = chart.pause_buffer.len();
            let front = chart
                .pause_buffer
                .front()
                .map(|(time, _)| *time)
                .expect("non-empty buffer has a front");
            chart.invalidate(None);
            let drained = before - chart.pause_buffer.len();
            assert!(drained > 0 && drained <= MAX_PAUSE_REPLAY_PER_STEP);
            assert_eq!(
                chart.heatmap.last_snapshot_time(),
                Some(UnixMs::new(
                    front.as_u64() + (drained as u64 - 1) * interval_ms
                ))
            );
            assert!(chart.pause_buffer.len() <= MAX_PAUSE_BUFFER_SNAPSHOTS);
            assert_pause_buffer_sorted(&chart);
            steps += 1;
            assert!(steps <= 16);
        }
        let previous_until =
            base.saturating_add((MAX_PAUSE_REPLAY_PER_STEP as u64 + 1) * interval_ms);
        assert_eq!(
            chart.heatmap.discontinuities(),
            &[(previous_until, retained_front)]
        );
        let last_t = live_t.saturating_add((MAX_PAUSE_BUFFER_SNAPSHOTS as u64 + 16) * interval_ms);
        assert_eq!(chart.heatmap.last_snapshot_time(), Some(last_t));
        assert_eq!(chart.chart.latest_x, last_t.as_u64());
    }

    #[test]
    fn paused_out_of_order_snapshots_below_capacity_stay_sorted_and_drop_stale_frames() {
        let mut chart = test_chart();
        chart.chart.layout.autoscale = None;
        chart.chart.translation.x = 0.0;
        let base = UnixMs::new(BASE_MS);
        let interval_ms = INTERVAL_MS;

        chart.insert_depth(test_depth(100_000.0), base);
        chart.chart.translation.x = 10_000.0;
        let t1 = base.saturating_add(interval_ms);
        let t2 = base.saturating_add(2 * interval_ms);
        let t5 = base.saturating_add(5 * interval_ms);

        chart.insert_depth(test_depth(100_000.0), t2);
        chart.insert_depth(test_depth(100_000.0), t5);
        chart.insert_depth(test_depth(100_000.0), t1);
        assert_eq!(
            chart
                .pause_buffer
                .iter()
                .map(|(time, _)| *time)
                .collect::<Vec<_>>(),
            vec![t1, t2, t5]
        );
        assert!(!chart.pause_overflowed);
        assert_eq!(chart.pause_dropped_snapshots, 0);
        assert_pause_buffer_sorted(&chart);

        let replacement = test_depth(100_000.5);
        chart.insert_depth(replacement.clone(), t2);
        assert_eq!(chart.pause_buffer.len(), 3);
        assert!(Arc::ptr_eq(&chart.pause_buffer[1].1, &replacement));
        assert_eq!(chart.pause_dropped_snapshots, 0);
        assert!(!chart.pause_overflowed);
        assert_pause_buffer_sorted(&chart);

        // Strictly older than HistoricalDepth.last_snapshot_time: drop before
        // buffering so it takes no slot and does not trigger overflow.
        let stale_t = UnixMs::new(base.as_u64() - interval_ms);
        chart.insert_depth(test_depth(101_000.0), stale_t);
        assert_eq!(chart.pause_buffer.len(), 3);
        assert_eq!(
            chart
                .pause_buffer
                .iter()
                .map(|(time, _)| *time)
                .collect::<Vec<_>>(),
            vec![t1, t2, t5]
        );
        assert_eq!(chart.heatmap.last_snapshot_time(), Some(base));
        assert!(!chart.pause_overflowed);
        assert_eq!(chart.pause_dropped_snapshots, 0);
        assert_pause_buffer_sorted(&chart);
    }

    #[test]
    fn paused_out_of_order_snapshots_at_capacity_never_evict_newer_data_for_older() {
        let mut chart = test_chart();
        chart.chart.layout.autoscale = None;
        chart.chart.translation.x = 10_000.0;
        let base = UnixMs::new(BASE_MS);
        let interval_ms = INTERVAL_MS;

        for index in 0..MAX_PAUSE_BUFFER_SNAPSHOTS as u64 {
            let t = base.saturating_add((2 * index + 1) * interval_ms);
            chart.insert_depth(test_depth(100_000.0), t);
        }
        assert_eq!(chart.pause_buffer.len(), MAX_PAUSE_BUFFER_SNAPSHOTS);
        assert!(!chart.pause_overflowed);
        let old_front = base.saturating_add(interval_ms);
        let old_back =
            base.saturating_add((2 * MAX_PAUSE_BUFFER_SNAPSHOTS as u64 - 1) * interval_ms);
        assert_eq!(
            chart.pause_buffer.front().map(|(time, _)| *time),
            Some(old_front)
        );
        assert_eq!(
            chart.pause_buffer.back().map(|(time, _)| *time),
            Some(old_back)
        );

        // Strictly older than the retained front: drop it instead of evicting newer data.
        chart.insert_depth(test_depth(100_000.0), base);
        assert_eq!(chart.pause_buffer.len(), MAX_PAUSE_BUFFER_SNAPSHOTS);
        assert_eq!(
            chart.pause_buffer.front().map(|(time, _)| *time),
            Some(old_front)
        );
        assert_eq!(
            chart.pause_buffer.back().map(|(time, _)| *time),
            Some(old_back)
        );
        assert!(chart.pause_overflowed);
        assert_eq!(chart.pause_dropped_snapshots, 1);
        assert_pause_buffer_sorted(&chart);

        // A newer out-of-order snapshot evicts the earliest retained entry, not itself.
        let middle = base.saturating_add(2 * interval_ms);
        chart.insert_depth(test_depth(100_000.0), middle);
        assert_eq!(chart.pause_buffer.len(), MAX_PAUSE_BUFFER_SNAPSHOTS);
        assert_eq!(
            chart.pause_buffer.front().map(|(time, _)| *time),
            Some(middle)
        );
        assert_eq!(
            chart.pause_buffer.back().map(|(time, _)| *time),
            Some(old_back)
        );
        assert_eq!(chart.pause_dropped_snapshots, 2);
        assert_pause_buffer_sorted(&chart);

        // Equal rounded timestamps replace the existing slot without using another slot.
        let duplicate = base.saturating_add(3 * interval_ms);
        let replacement = test_depth(100_000.5);
        chart.insert_depth(replacement.clone(), duplicate);
        assert_eq!(chart.pause_buffer.len(), MAX_PAUSE_BUFFER_SNAPSHOTS);
        assert_eq!(chart.pause_dropped_snapshots, 2);
        assert!(Arc::ptr_eq(&chart.pause_buffer[1].1, &replacement));
        assert_eq!(chart.pause_buffer[1].0, duplicate);
        assert_pause_buffer_sorted(&chart);
    }

    #[test]
    fn trade_cursor_and_depth_sync_survive_pause_resume_and_overflow() {
        let mut chart = test_chart();
        chart.chart.layout.autoscale = None;
        chart.chart.translation.x = 0.0;
        let ticker = test_ticker();
        let mut store = TickerStore::default();
        let base = UnixMs::now().floor_to(exchange::Timeframe::M1);
        let interval_ms = INTERVAL_MS;
        let t1 = base.saturating_add(interval_ms);
        let t2 = base.saturating_add(2 * interval_ms);
        let t3 = base.saturating_add(3 * interval_ms);

        store.push_trades(
            ticker,
            vec![test_trade(t1, 100_000.0, 1.0)].into_boxed_slice(),
        );
        let (floor, _) = store.live_trade_snapshot(ticker, UnixMs::ZERO);
        chart.sync_live_trades(&store, ticker, t1, floor);
        assert_eq!(chart.live_trade_cursor, floor);
        assert!(chart.trades.datapoints.is_empty());

        store.push_trades(
            ticker,
            vec![test_trade(t1, 100_000.0, 1.5)].into_boxed_slice(),
        );
        chart.sync_live_trades(&store, ticker, t1, floor);
        let cursor_after_first = chart.live_trade_cursor;
        assert_ne!(cursor_after_first, floor);
        assert_eq!(chart.trades.datapoints.len(), 1);
        assert_eq!(chart.grouped_trade_count(), 1);
        chart.sync_live_trades(&store, ticker, t1, floor);
        assert_eq!(chart.live_trade_cursor, cursor_after_first);
        assert_eq!(chart.grouped_trade_count(), 1);

        chart.insert_depth(test_depth(100_000.0), base);
        chart.chart.translation.x = 10_000.0;
        store.push_trades(
            ticker,
            vec![test_trade(t2, 100_000.0, 2.0)].into_boxed_slice(),
        );
        chart.sync_live_trades(&store, ticker, t2, floor);
        assert_ne!(chart.live_trade_cursor, cursor_after_first);
        assert_eq!(chart.trades.datapoints.len(), 2);
        assert_eq!(chart.grouped_trade_count(), 2);

        for index in 0..(MAX_PAUSE_BUFFER_SNAPSHOTS as u64 + 3) {
            let t = base.saturating_add((index + 1) * interval_ms);
            chart.insert_depth(test_depth(100_000.0), t);
        }
        assert!(chart.pause_overflowed);
        assert_eq!(chart.pause_dropped_snapshots, 3);
        let retained_front = base.saturating_add(4 * interval_ms);
        assert_eq!(
            chart.pause_buffer.front().map(|(time, _)| *time),
            Some(retained_front)
        );
        let cursor_before_resume = chart.live_trade_cursor;

        chart.chart.translation.x = 0.0;
        drain_pause_buffer(&mut chart);
        assert!(chart.pause_buffer.is_empty());
        assert_eq!(
            chart.heatmap.discontinuities(),
            &[(base.saturating_add(interval_ms), retained_front)]
        );
        let last_paused =
            base.saturating_add((MAX_PAUSE_BUFFER_SNAPSHOTS as u64 + 3) * interval_ms);
        assert_eq!(chart.chart.latest_x, last_paused.as_u64());
        assert_eq!(chart.live_trade_cursor, cursor_before_resume);
        let depth_price = bid_price(99_999.0);
        let far_future = base.saturating_add(100_000 * interval_ms);
        let runs = runs_at(&chart.heatmap, depth_price, far_future);
        assert_eq!(runs.len(), 2);
        assert_eq!(runs[0].start_time, base);
        assert_eq!(runs[0].until_time, base.saturating_add(interval_ms));
        assert_eq!(runs[1].start_time, retained_front);
        assert_eq!(runs[1].until_time, last_paused.saturating_add(interval_ms));

        store.push_trades(
            ticker,
            vec![test_trade(t3, 100_000.0, 2.5)].into_boxed_slice(),
        );
        chart.sync_live_trades(&store, ticker, t3, floor);
        assert_ne!(chart.live_trade_cursor, cursor_before_resume);
        assert_eq!(chart.trades.datapoints.len(), 3);
        assert_eq!(chart.grouped_trade_count(), 3);
        assert!(chart.trades.datapoints.contains_key(&t1));
        assert!(chart.trades.datapoints.contains_key(&t2));
        assert!(chart.trades.datapoints.contains_key(&t3));
        chart.sync_live_trades(&store, ticker, t3, floor);
        assert_eq!(chart.trades.datapoints.len(), 3);
        assert_eq!(chart.grouped_trade_count(), 3);
    }

    #[test]
    fn cleanup_old_data_runs_during_resume_and_bounds_trades_depth_and_discontinuities() {
        let mut chart = test_chart();
        chart.chart.layout.autoscale = None;
        chart.chart.translation.x = 0.0;
        let base = UnixMs::new(BASE_MS);
        let interval_ms = INTERVAL_MS;
        let far_future = base.saturating_add(100_000 * interval_ms);

        chart.insert_depth(
            test_depth_with_bids(&[(48_000.0, 5.0), (49_999.0, 2.0)], 50_001.0, 3.0),
            base,
        );
        chart.heatmap.mark_discontinuity();
        chart.insert_depth(test_depth(50_000.0), base.saturating_add(10 * interval_ms));
        assert_eq!(chart.heatmap.discontinuities().len(), 1);

        for index in 0..4_900u64 {
            let t = base.saturating_add(index * interval_ms);
            chart.insert_trades(&[test_trade(t, 100_000.0, 1.0)], t);
        }
        assert_eq!(chart.trades.datapoints.len(), 4_900);

        chart.chart.translation.x = 10_000.0;
        for index in 0..300u64 {
            let t = base.saturating_add((4_900 + index) * interval_ms);
            chart.insert_depth(test_depth(100_000.0), t);
        }
        assert_eq!(chart.pause_buffer.len(), 300);
        assert!(!chart.pause_overflowed);

        chart.chart.translation.x = 0.0;
        chart.invalidate(None);
        assert_eq!(chart.pause_buffer.len(), 300 - MAX_PAUSE_REPLAY_PER_STEP);
        let oldest_trade = base.saturating_add(480 * interval_ms);
        assert_eq!(chart.trades.datapoints.len(), 4_900 - 480);
        assert_eq!(
            chart.trades.datapoints.keys().next().copied(),
            Some(oldest_trade)
        );
        assert!(
            chart.heatmap.discontinuities().is_empty(),
            "old discontinuities must prune with old depth and trades"
        );
        assert!(runs_at(&chart.heatmap, bid_price(49_999.0), far_future).is_empty());
        assert!(runs_at(&chart.heatmap, bid_price(48_000.0), far_future).is_empty());
        let recent_price = bid_price(99_999.0);
        let recent_runs = runs_at(&chart.heatmap, recent_price, far_future);
        assert_eq!(recent_runs.len(), 1);
        assert_eq!(
            recent_runs[0].start_time,
            base.saturating_add(4_900 * interval_ms)
        );
        assert_eq!(
            recent_runs[0].until_time,
            base.saturating_add((4_900 + MAX_PAUSE_REPLAY_PER_STEP as u64) * interval_ms)
        );

        drain_pause_buffer(&mut chart);
        assert!(chart.pause_buffer.is_empty());
        assert_eq!(chart.trades.datapoints.len(), 4_900 - 480);
        assert_eq!(
            chart.trades.datapoints.keys().next().copied(),
            Some(oldest_trade)
        );
        assert_eq!(chart.grouped_trade_count(), 4_900 - 480);
        assert!(chart.heatmap.discontinuities().is_empty());
        let recent_runs = runs_at(&chart.heatmap, recent_price, far_future);
        assert_eq!(recent_runs.len(), 1);
        assert_eq!(
            recent_runs[0].start_time,
            base.saturating_add(4_900 * interval_ms)
        );
        assert_eq!(
            recent_runs[0].until_time,
            base.saturating_add(5_200 * interval_ms)
        );
        assert_eq!(chart.chart.latest_x, base.as_u64() + 5_199 * interval_ms);
    }

    #[test]
    fn resuming_via_insert_depth_drains_in_bounded_batches_with_live_snapshots() {
        let mut chart = test_chart();
        chart.chart.layout.autoscale = None;
        chart.chart.translation.x = 10_000.0;
        let base = UnixMs::new(BASE_MS);
        let interval_ms = INTERVAL_MS;

        for index in 0..MAX_PAUSE_BUFFER_SNAPSHOTS as u64 {
            let t = base.saturating_add((index + 1) * interval_ms);
            chart.insert_depth(test_depth(100_000.0), t);
        }
        assert_eq!(chart.pause_buffer.len(), MAX_PAUSE_BUFFER_SNAPSHOTS);
        assert!(!chart.pause_overflowed);

        chart.chart.translation.x = 0.0;
        let mut live_t = base.saturating_add((MAX_PAUSE_BUFFER_SNAPSHOTS as u64 + 1) * interval_ms);
        let mut steps = 0usize;
        while !chart.pause_buffer.is_empty() {
            let before_len = chart.pause_buffer.len();
            let front_time = chart
                .pause_buffer
                .front()
                .map(|(time, _)| *time)
                .expect("non-empty buffer has a front");
            chart.insert_depth(test_depth(100_000.0), live_t);
            let after_len = chart.pause_buffer.len();
            let processed = before_len + 1 - after_len;
            assert!(processed > 0 && processed <= MAX_PAUSE_REPLAY_PER_STEP);
            assert!(after_len <= MAX_PAUSE_BUFFER_SNAPSHOTS);
            assert_pause_buffer_sorted(&chart);
            let expected_last =
                UnixMs::new(front_time.as_u64() + (processed as u64 - 1) * interval_ms);
            assert_eq!(
                chart.heatmap.last_snapshot_time(),
                Some(expected_last),
                "live snapshot must wait behind older buffered timestamps"
            );
            assert_eq!(chart.chart.latest_x, expected_last.as_u64());
            assert!(!chart.pause_overflowed);
            assert_eq!(chart.pause_dropped_snapshots, 0);
            live_t = live_t.saturating_add(interval_ms);
            steps += 1;
            assert!(steps <= 16);
        }

        let last_inserted = live_t.saturating_sub(interval_ms);
        assert_eq!(chart.heatmap.last_snapshot_time(), Some(last_inserted));
        assert_eq!(chart.chart.latest_x, last_inserted.as_u64());
        assert!(chart.heatmap.discontinuities().is_empty());
    }
}
