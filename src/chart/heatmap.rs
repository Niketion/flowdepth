use super::{Chart, Interaction, Message, PlotConstants, ViewState, ticks::y::PriceInfoLabel};
use crate::{
    modal::pane::settings::study::{self, Study},
    style,
};
use data::chart::{
    Basis, ViewConfig,
    heatmap::{
        CLEANUP_THRESHOLD, Config, GroupedTrade, HeatmapDataPoint, HeatmapStudy, HistoricalDepth,
        ProfileKind, QtyScale, TradeBubbleMode,
    },
    indicator::HeatmapIndicator,
};
use data::orderflow::iceberg::{IcebergEvent, IcebergSide};
use data::util::abbr_large_numbers;
use data::{
    aggr::time::{DataPoint, TimeSeries},
    chart::Autoscale,
};
use exchange::{
    SizeUnit, TickerInfo, Trade, UnixMs,
    depth::Depth,
    unit::qty::volume_size_unit,
    unit::{Price, PriceStep},
};

use iced::widget::canvas::{self, Event, Geometry, Path};
use iced::{
    Alignment, Color, Element, Point, Rectangle, Renderer, Size, Theme, Vector, mouse,
    theme::Palette,
};

use enum_map::EnumMap;
use rustc_hash::FxHashMap;
use std::{collections::VecDeque, sync::Arc, time::Instant};

const MIN_SCALING: f32 = 0.6;
const MAX_SCALING: f32 = 1.2;

const MAX_CELL_WIDTH: f32 = 12.0;
const MIN_CELL_WIDTH: f32 = 1.0;

const MAX_CELL_HEIGHT: f32 = 10.0;
const MIN_CELL_HEIGHT: f32 = 1.0;

/// Upper bound for paused depth snapshots kept while the live edge is offscreen.
const MAX_PAUSE_BUFFER_SNAPSHOTS: usize = 2_048;

/// Maximum paused snapshots replayed in one UI call (from `insert_depth` or
/// `invalidate`) so replay stays within a bounded frame budget.
const MAX_PAUSE_REPLAY_PER_STEP: usize = 256;

fn draw_trade_bubble(
    frame: &mut canvas::Frame,
    center: Point,
    radius: f32,
    color: Color,
    three_dimensional: bool,
    scaling: f32,
) {
    if !three_dimensional {
        frame.fill(&Path::circle(center, radius), color);
        return;
    }

    let shadow_offset = 2.5 / scaling.max(f32::EPSILON);
    frame.fill(
        &Path::circle(
            Point::new(center.x + shadow_offset, center.y + shadow_offset * 1.2),
            radius,
        ),
        Color::BLACK.scale_alpha(0.28),
    );
    frame.fill(&Path::circle(center, radius), color.scale_alpha(0.92));
    for (radius_factor, offset_factor, alpha) in
        [(0.70, 0.10, 0.14), (0.44, 0.24, 0.20), (0.18, 0.42, 0.34)]
    {
        frame.fill(
            &Path::circle(
                Point::new(
                    center.x - radius * offset_factor,
                    center.y - radius * offset_factor,
                ),
                radius * radius_factor,
            ),
            Color::WHITE.scale_alpha(alpha),
        );
    }
}

fn draw_trade_tooltip(
    frame: &mut canvas::Frame,
    bounds: Rectangle,
    cursor: Point,
    time: UnixMs,
    trade: &GroupedTrade,
    min_ticksize: exchange::unit::MinTicksize,
    palette: &Palette,
    three_dimensional: bool,
) {
    let width = 270.0_f32.min((bounds.width - 16.0).max(160.0));
    let height = 116.0;
    let x = if cursor.x + width + 12.0 <= bounds.width {
        cursor.x + 12.0
    } else {
        cursor.x - width - 12.0
    }
    .clamp(8.0, (bounds.width - width - 8.0).max(8.0));
    let y = (cursor.y - height * 0.5).clamp(8.0, (bounds.height - height - 8.0).max(8.0));
    frame.fill(
        &Path::rectangle(Point::new(x, y), Size::new(width, height)),
        palette.background.weakest.color.scale_alpha(0.97),
    );
    let side = if trade.is_sell {
        "Aggressive sell"
    } else {
        "Aggressive buy"
    };
    let timestamp = time
        .format_utc("%Y-%m-%d %H:%M:%S%.3f UTC")
        .unwrap_or_else(|| time.as_u64().to_string());
    let lines = [
        side.to_string(),
        format!("Time       {timestamp}"),
        format!("Price      {}", trade.price.to_string(min_ticksize)),
        format!("Quantity   {}", abbr_large_numbers(trade.qty.to_f64())),
        format!("Rendering  {}", if three_dimensional { "3D" } else { "2D" }),
    ];
    for (index, line) in lines.into_iter().enumerate() {
        frame.fill_text(canvas::Text {
            content: line,
            position: Point::new(x + 10.0, y + 10.0 + index as f32 * 20.0),
            size: iced::Pixels(if index == 0 { 13.0 } else { 11.0 }),
            color: if index == 0 {
                if trade.is_sell {
                    palette.danger.strong.color
                } else {
                    palette.success.strong.color
                }
            } else {
                palette.background.base.text
            },
            font: style::AZERET_MONO,
            ..canvas::Text::default()
        });
    }
}

const DEFAULT_CELL_WIDTH: f32 = 3.0;

const TOOLTIP_WIDTH: f32 = 204.0;
const TOOLTIP_HEIGHT: f32 = 66.0;
const TOOLTIP_PADDING: f32 = 12.0;
const TOOLTIP_COL_GAP_PX: f32 = 2.0;

const MAX_CIRCLE_RADIUS: f32 = 16.0;
const CURRENT_DEPTH_AREA_WIDTH_PX: f32 = 160.0;
const CURRENT_DEPTH_AREA_RIGHT_PAD_PX: f32 = 8.0;
const CURRENT_DEPTH_LABEL_TOP_PAD_PX: f32 = 6.0;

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
}

/// Time-and-price heatmap backed by historical depth runs and trade bubbles.
///
/// While the live edge is offscreen, incoming depth snapshots enter a bounded,
/// timestamp-sorted buffer. The buffer holds at most [`MAX_PAUSE_BUFFER_SNAPSHOTS`]
/// `Arc<Depth>` entries at all times. A snapshot with the same rounded timestamp
/// replaces the buffered snapshot for that bucket. When the buffer is full, the
/// earliest retained snapshot is evicted. An out-of-order snapshot strictly older
/// than the retained front is dropped instead of evicting newer data.
///
/// On resume, buffered snapshots replay in bounded batches of at most
/// [`MAX_PAUSE_REPLAY_PER_STEP`] entries from `insert_depth` and from `invalidate`.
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
            });
        }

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
            visual_config: config.unwrap_or_default(),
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

    pub fn sync_live_trades(
        &mut self,
        store: &data::TickerStore,
        ticker_info: TickerInfo,
        update_t: UnixMs,
        floor: data::store::LiveTradeCursor,
    ) {
        if self.live_trade_cursor == data::store::LiveTradeCursor::default() {
            self.live_trade_cursor = floor;
        }
        let batches: Vec<&[Trade]> = store
            .live_trades(ticker_info, &mut self.live_trade_cursor)
            .map(|(_, rows)| rows)
            .collect();
        for rows in batches {
            self.insert_trades(rows, update_t);
        }
    }

    pub fn insert_trades(&mut self, buffer: &[Trade], update_t: UnixMs) {
        let rounded_update_t = self.round_to_basis_time(update_t);

        let entry = self.trades.datapoints.entry(rounded_update_t).or_default();

        let tick_size = self.chart.tick_size;
        for trade in buffer {
            entry.add_trade(trade, tick_size);
        }
    }

    /// Mark historical depth as discontinuous across a depth stream disconnect.
    ///
    /// The next accepted depth snapshot starts fresh order runs instead of
    /// bridging pre-disconnect and post-reconnect history.
    pub fn mark_depth_discontinuity(&mut self) {
        self.heatmap.mark_discontinuity();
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

    pub fn insert_depth(&mut self, depth: Arc<Depth>, update_t: UnixMs) {
        let rounded_depth_update = self.round_to_basis_time(update_t);
        if self
            .heatmap
            .last_snapshot_time()
            .is_some_and(|last| rounded_depth_update < last)
        {
            return;
        }

        let mid_price = depth.mid_price().unwrap_or(self.chart.base_price_y);
        self.chart.last_price = Some(PriceInfoLabel::Neutral(mid_price));

        if self.is_paused() {
            self.push_pause_snapshot_ordered(rounded_depth_update, depth);
            return;
        }

        if self.pause_buffer.is_empty() {
            self.pause_overflowed = false;
            self.pause_dropped_snapshots = 0;
            self.process_depth_at(rounded_depth_update, &depth);
            self.cleanup_old_data();
            return;
        }

        // Drain buffered snapshots in bounded batches. Live depth enters the
        // same ordered buffer so replay stays chronological. When the buffer is
        // full, make room first so appending live depth never evicts older data.
        let mut processed = 0usize;
        if self.pause_buffer.len() >= MAX_PAUSE_BUFFER_SNAPSHOTS {
            processed = self.replay_pause_buffer_batch(MAX_PAUSE_REPLAY_PER_STEP);
        }
        self.push_pause_snapshot_ordered(rounded_depth_update, depth);

        let remaining_budget = MAX_PAUSE_REPLAY_PER_STEP.saturating_sub(processed);
        if remaining_budget > 0 {
            self.replay_pause_buffer_batch(remaining_budget);
        }
    }

    fn is_paused(&self) -> bool {
        let chart = &self.chart;
        chart.translation.x * chart.scaling > chart.bounds.width / 2.0
    }

    fn push_pause_snapshot_ordered(&mut self, time: UnixMs, depth: Arc<Depth>) {
        // Stale frames would be ignored by HistoricalDepth. Drop them before
        // buffering so they never take slots, trigger overflow, or delay replay.
        if self
            .heatmap
            .last_snapshot_time()
            .is_some_and(|last| time < last)
        {
            return;
        }
        match self.pause_buffer.binary_search_by_key(&time, |(t, _)| *t) {
            Ok(index) => {
                self.pause_buffer[index] = (time, depth);
            }
            Err(index) => {
                if self.pause_buffer.len() >= MAX_PAUSE_BUFFER_SNAPSHOTS {
                    if index == 0 {
                        // Older than every retained snapshot: drop it as overflow
                        // rather than evicting newer data.
                        self.record_pause_overflow();
                        return;
                    }
                    // Evict the earliest retained snapshot without ever exceeding
                    // the buffer cap.
                    self.pause_buffer.pop_front();
                    self.record_pause_overflow();
                    self.pause_buffer.insert(index - 1, (time, depth));
                } else {
                    self.pause_buffer.insert(index, (time, depth));
                }
            }
        }
    }

    fn record_pause_overflow(&mut self) {
        self.pause_dropped_snapshots = self.pause_dropped_snapshots.saturating_add(1);
        if !self.pause_overflowed {
            self.pause_overflowed = true;
            log::warn!(
                "HEATMAP PauseBufferOverflow | capacity={} dropped={} action=preserve_history_mark_discontinuity",
                MAX_PAUSE_BUFFER_SNAPSHOTS,
                self.pause_dropped_snapshots
            );
        }
    }

    fn replay_pause_buffer_batch(&mut self, max_snapshots: usize) -> usize {
        if max_snapshots == 0 || self.is_paused() || self.pause_buffer.is_empty() {
            return 0;
        }

        if self.pause_overflowed {
            self.heatmap.mark_discontinuity();
        }
        self.pause_overflowed = false;
        self.pause_dropped_snapshots = 0;

        let count = self.pause_buffer.len().min(max_snapshots);
        for _ in 0..count {
            let Some((time, depth)) = self.pause_buffer.pop_front() else {
                break;
            };
            self.process_depth_at(time, &depth);
        }

        self.cleanup_old_data();
        count
    }

    fn process_depth_at(&mut self, rounded_update: UnixMs, depth: &Depth) {
        let accepted = self
            .heatmap
            .last_snapshot_time()
            .is_none_or(|last| rounded_update >= last);
        self.heatmap.insert_latest_depth(depth, rounded_update);

        let chart = &mut self.chart;
        if accepted {
            let mid_price = depth.mid_price().unwrap_or(chart.base_price_y);
            chart.base_price_y = mid_price.round_to_step(chart.tick_size);
            chart.max_price = chart.max_price.max(chart.base_price_y);
        }
        chart.latest_x = chart.latest_x.max(rounded_update.as_u64());
    }

    fn cleanup_old_data(&mut self) {
        if self.trades.datapoints.len() > CLEANUP_THRESHOLD {
            let keys_to_remove = self
                .trades
                .datapoints
                .keys()
                .take(CLEANUP_THRESHOLD / 10)
                .copied()
                .collect::<Vec<UnixMs>>();

            for key in keys_to_remove {
                self.trades.datapoints.remove(&key);
            }

            if let Some(oldest_time) = self.trades.datapoints.keys().next().copied() {
                self.heatmap.cleanup_old_price_levels(oldest_time);
            }
        }
    }

    fn round_to_basis_time(&self, update_t: UnixMs) -> UnixMs {
        match self.chart.basis {
            Basis::Time(interval) => update_t.floor_to(interval),
            Basis::Tick(_) => update_t,
        }
    }

    pub fn visual_config(&self) -> Config {
        self.visual_config
    }

    pub fn insert_iceberg_event(&mut self, event: IcebergEvent) {
        if !self.visual_config.iceberg_detector.enabled
            || event.ticker_info != self.chart.ticker_info
        {
            return;
        }
        if let Some(existing) = self
            .iceberg_events
            .iter_mut()
            .find(|existing| existing.id == event.id)
        {
            *existing = event;
        } else {
            self.iceberg_events.push_back(event);
        }
        let cutoff = self
            .iceberg_events
            .back()
            .map(|event| {
                event.last_updated_at.saturating_sub(
                    u64::from(self.visual_config.iceberg_detector.retention_seconds) * 1_000,
                )
            })
            .unwrap_or_default();
        while self
            .iceberg_events
            .front()
            .is_some_and(|event| event.last_updated_at < cutoff)
        {
            self.iceberg_events.pop_front();
        }
        self.invalidate(None);
    }

    pub fn detector_key(&self) -> crate::connector::iceberg::DetectorKey {
        crate::connector::iceberg::DetectorKey {
            ticker_info: self.chart.ticker_info,
            tick_size: self.chart.tick_size,
        }
    }

    pub fn set_visual_config(&mut self, visual_config: Config) {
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
            };
            self.indicators[indicator] = Some(data);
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

impl canvas::Program<Message> for HeatmapChart {
    type State = Interaction;

    fn update(
        &self,
        interaction: &mut Interaction,
        event: &Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Message>> {
        super::canvas_interaction(self, interaction, event, bounds, cursor)
    }

    fn draw(
        &self,
        interaction: &Interaction,
        renderer: &Renderer,
        theme: &Theme,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let chart = self.state();

        if chart.bounds.width == 0.0 {
            return vec![];
        }

        let market_type = chart.ticker_info.market_type();

        let bounds_size = bounds.size();
        let palette = theme.palette();

        let heatmap = chart.cache.main.draw(renderer, bounds_size, |frame| {
            let center = Vector::new(bounds.width / 2.0, bounds.height / 2.0);

            frame.translate(center);
            frame.scale(chart.scaling);
            frame.translate(chart.translation);

            let region = chart.visible_region(frame.size());

            let (earliest, latest) = chart.interval_range(&region);
            let (highest, lowest) = chart.price_range(&region);

            if latest < earliest {
                return;
            }

            let cell_height = chart.cell_height;
            let qty_scales = self.calc_qty_scales(earliest, latest, highest, lowest);

            let max_depth_qty = qty_scales.max_depth_qty.to_f64();
            let max_aggr_volume = qty_scales.max_aggr_volume.to_f64();
            let max_trade_qty = qty_scales.max_trade_qty.to_f64();

            let size_in_quote_ccy = volume_size_unit() == SizeUnit::Quote;

            let volume_indicator = self.indicators[HeatmapIndicator::Volume].is_some();

            if let Some(merge_strat) = self.visual_config().coalescing {
                let coalesced_visual_runs = self.heatmap.coalesced_runs(
                    UnixMs::new(earliest),
                    UnixMs::new(latest),
                    highest,
                    lowest,
                    market_type,
                    self.visual_config.order_size_filter,
                    merge_strat,
                );

                for (price_of_run, visual_run) in coalesced_visual_runs {
                    let y_position = chart.price_to_y(price_of_run);

                    let run_start_time_clipped = visual_run.start_time.max(UnixMs::new(earliest));
                    let run_until_time_clipped = visual_run.until_time.min(UnixMs::new(latest));

                    if run_start_time_clipped >= run_until_time_clipped {
                        continue;
                    }

                    let start_x = chart.interval_to_x(run_start_time_clipped.as_u64());
                    let end_x = chart
                        .interval_to_x(run_until_time_clipped.as_u64())
                        .min(0.0);

                    let width = end_x - start_x;

                    if width > 0.001 {
                        let color_alpha = (visual_run.qty.to_f64() / max_depth_qty).min(1.0) as f32;

                        frame.fill_rectangle(
                            Point::new(start_x, y_position - (cell_height / 2.0)),
                            Size::new(width, cell_height),
                            depth_color(palette, visual_run.is_bid, color_alpha),
                        );
                    }
                }
            } else {
                self.heatmap
                    .iter_time_filtered(UnixMs::new(earliest), UnixMs::new(latest), highest, lowest)
                    .for_each(|(price, runs)| {
                        let y_position = chart.price_to_y(*price);

                        runs.iter()
                            .filter(|run| {
                                let order_size = market_type.qty_in_quote_value(
                                    run.qty,
                                    *price,
                                    size_in_quote_ccy,
                                );
                                order_size > f64::from(self.visual_config.order_size_filter)
                            })
                            .for_each(|run| {
                                let start_x = chart.interval_to_x(
                                    run.start_time.max(UnixMs::new(earliest)).as_u64(),
                                );
                                let end_x = chart
                                    .interval_to_x(run.until_time.min(UnixMs::new(latest)).as_u64())
                                    .min(0.0);

                                let width = end_x - start_x;

                                let color_alpha =
                                    (run.qty.to_f64() / max_depth_qty).min(1.0) as f32;

                                frame.fill_rectangle(
                                    Point::new(start_x, y_position - (cell_height / 2.0)),
                                    Size::new(width, cell_height),
                                    depth_color(palette, run.is_bid, color_alpha),
                                );
                            });
                    });
            }

            if let Some(latest_timestamp) = self.trades.latest_timestamp() {
                let visible_space_right_of_zero = (region.x + region.width).max(0.0);
                let desired_depth_area_width = CURRENT_DEPTH_AREA_WIDTH_PX / chart.scaling;
                let current_depth_area_width =
                    if desired_depth_area_width > visible_space_right_of_zero {
                        let right_pad = CURRENT_DEPTH_AREA_RIGHT_PAD_PX / chart.scaling;
                        (visible_space_right_of_zero - right_pad).max(0.0)
                    } else {
                        desired_depth_area_width
                    };

                let max_qty = self
                    .heatmap
                    .latest_order_runs(highest, lowest, latest_timestamp)
                    .map(|(_, run)| run.qty.to_f32_lossy())
                    .fold(f32::MIN, f32::max)
                    .ceil()
                    * 5.0
                    / 5.0;

                if max_qty.is_finite() && max_qty > 0.0 && current_depth_area_width > 0.0 {
                    self.heatmap
                        .latest_order_runs(highest, lowest, latest_timestamp)
                        .for_each(|(price, run)| {
                            let y_position = chart.price_to_y(*price);
                            let bar_width =
                                (run.qty.to_f32_lossy() / max_qty) * current_depth_area_width;

                            frame.fill_rectangle(
                                Point::new(0.0, y_position - (cell_height / 2.0)),
                                Size::new(bar_width, cell_height),
                                depth_color(palette, run.is_bid, 0.5),
                            );
                        });

                    let text_size = crate::style::text_size::TINY / chart.scaling;
                    let text_content = abbr_large_numbers(max_qty as f64);

                    let text_position = Point::new(
                        current_depth_area_width,
                        region.y + (CURRENT_DEPTH_LABEL_TOP_PAD_PX / chart.scaling),
                    );

                    frame.fill_text(canvas::Text {
                        content: text_content,
                        position: text_position,
                        size: iced::Pixels(text_size),
                        color: palette.background.base.text,
                        font: style::AZERET_MONO,
                        align_x: Alignment::End.into(),
                        align_y: Alignment::Start.into(),
                        ..canvas::Text::default()
                    });
                }
            };

            self.trades
                .datapoints
                .range(UnixMs::new(earliest)..=UnixMs::new(latest))
                .for_each(|(time, dp)| {
                    let x_position = chart.interval_to_x(time.as_u64());

                    dp.grouped_trades.iter().for_each(|trade| {
                        let y_position = chart.price_to_y(trade.price);
                        let trade_qty = trade.qty.to_f64();

                        let trade_size = market_type.qty_in_quote_value(
                            trade.qty,
                            trade.price,
                            size_in_quote_ccy,
                        );

                        if trade_size > f64::from(self.visual_config.trade_size_filter) {
                            let color = if trade.is_sell {
                                palette.danger.base.color
                            } else {
                                palette.success.base.color
                            };

                            let radius = match self.visual_config.trade_bubbles.mode {
                                TradeBubbleMode::Fixed => {
                                    f32::from(self.visual_config.trade_bubbles.diameter_px)
                                        / 2.0
                                        / chart.scaling.max(f32::EPSILON)
                                }
                                TradeBubbleMode::ByVolume => {
                                    let scale_factor =
                                        f64::from(self.visual_config.trade_bubbles.scale_pct)
                                            / 100.0;
                                    (1.0_f64
                                        + (trade_qty / max_trade_qty)
                                            * f64::from(MAX_CIRCLE_RADIUS - 1.0)
                                            * scale_factor)
                                        as f32
                                }
                            };

                            draw_trade_bubble(
                                frame,
                                Point::new(x_position, y_position),
                                radius,
                                color,
                                self.visual_config.trade_bubbles_3d,
                                chart.scaling,
                            );
                        }
                    });

                    if volume_indicator {
                        let bar_width = (chart.cell_width / 2.0) * 0.9;
                        let area_height = (bounds.height / chart.scaling) * 0.1;

                        let (buy_volume, sell_volume) = dp.buy_sell;

                        super::draw_volume_bar(
                            frame,
                            x_position,
                            (region.y + region.height) - area_height,
                            buy_volume.to_f64(),
                            sell_volume.to_f64(),
                            max_aggr_volume,
                            area_height,
                            bar_width,
                            palette.success.base.color,
                            palette.danger.base.color,
                            1.0,
                            false,
                        );
                    }
                });

            if self.visual_config.iceberg_detector.enabled {
                for event in self.iceberg_events.iter().filter(|event| {
                    let time = event.confirmed_at.as_u64();
                    time >= earliest
                        && time <= latest
                        && event.price >= lowest
                        && event.price <= highest
                }) {
                    let x = chart.interval_to_x(event.confirmed_at.as_u64());
                    let y = chart.price_to_y(event.price);
                    let size = (4.0 + f32::from(event.score) / 20.0).min(9.0);
                    let mut color = match event.side {
                        IcebergSide::PossibleBuy => palette.success.strong.color,
                        IcebergSide::PossibleSell => palette.danger.strong.color,
                    };
                    color.a *= match event.data_quality {
                        exchange::orderflow::OrderFlowDataQuality::Healthy => 0.95,
                        exchange::orderflow::OrderFlowDataQuality::Degraded => 0.55,
                        exchange::orderflow::OrderFlowDataQuality::Synchronizing
                        | exchange::orderflow::OrderFlowDataQuality::Gap => 0.25,
                    };
                    let mut builder = canvas::path::Builder::new();
                    match event.side {
                        IcebergSide::PossibleBuy => {
                            builder.move_to(Point::new(x, y - size));
                            builder.line_to(Point::new(x - size, y + size));
                            builder.line_to(Point::new(x + size, y + size));
                        }
                        IcebergSide::PossibleSell => {
                            builder.move_to(Point::new(x, y + size));
                            builder.line_to(Point::new(x - size, y - size));
                            builder.line_to(Point::new(x + size, y - size));
                        }
                    }
                    builder.close();
                    frame.fill(&builder.build(), color);
                }
            }

            if volume_indicator && max_aggr_volume > 0.0 {
                let text_size = crate::style::text_size::TINY / chart.scaling;
                let text_content = abbr_large_numbers(max_aggr_volume);

                let text_position = Point::new(
                    region.x + region.width - 4.0,
                    (region.y + region.height) - (bounds.height / chart.scaling) * 0.1 - text_size,
                );

                frame.fill_text(canvas::Text {
                    content: text_content,
                    position: text_position,
                    size: text_size.into(),
                    color: palette.background.base.text,
                    font: style::AZERET_MONO,
                    align_x: Alignment::End.into(),
                    ..canvas::Text::default()
                });
            }

            let volume_profile: Option<&ProfileKind> = self
                .studies
                .iter()
                .map(|study| match study {
                    HeatmapStudy::VolumeProfile(profile) => profile,
                })
                .next();

            if let Some(profile_kind) = volume_profile {
                let area_width = (bounds.width / chart.scaling) * 0.1;

                let min_segment_width = 2.0;
                let segments = ((area_width / min_segment_width).floor() as usize).clamp(10, 40);

                for i in 0..segments {
                    let segment_width = area_width / segments as f32;
                    let segment_x = region.x + (i as f32 * segment_width);

                    let alpha = 0.95 - (0.85 * (i as f32 / (segments - 1) as f32).powf(2.0));

                    frame.fill_rectangle(
                        Point::new(segment_x, region.y),
                        Size::new(segment_width, region.height),
                        palette.background.weakest.color.scale_alpha(alpha),
                    );
                }

                draw_volume_profile(
                    frame,
                    &region,
                    profile_kind,
                    palette,
                    chart,
                    &self.trades,
                    area_width,
                );
            }

            let is_paused = chart.translation.x * chart.scaling > chart.bounds.width / 2.0;
            if is_paused {
                let bar_width = 8.0 / chart.scaling;
                let bar_height = 32.0 / chart.scaling;
                let padding = 24.0 / chart.scaling;

                let total_icon_width = bar_width * 3.0;

                let pause_bar = Rectangle {
                    x: (region.x + region.width) - total_icon_width - padding,
                    y: region.y + padding,
                    width: bar_width,
                    height: bar_height,
                };

                frame.fill_rectangle(
                    pause_bar.position(),
                    pause_bar.size(),
                    palette.background.base.text.scale_alpha(0.4),
                );

                frame.fill_rectangle(
                    pause_bar.position() + Vector::new(pause_bar.width * 2.0, 0.0),
                    pause_bar.size(),
                    palette.background.base.text.scale_alpha(0.4),
                );
            }
        });

        if !self.is_empty() {
            let crosshair = chart.cache.crosshair.draw(renderer, bounds_size, |frame| {
                if let Some(cursor_position) = cursor.position_in(bounds) {
                    let (cursor_at_price, cursor_at_time) = chart.draw_crosshair(
                        frame,
                        theme,
                        bounds_size,
                        cursor_position,
                        interaction,
                    );

                    if matches!(interaction, Interaction::Panning { .. })
                        || matches!(interaction, Interaction::Ruler { start } if start.is_some())
                    {
                        return;
                    }

                    if self.visual_config.iceberg_detector.enabled
                        && let Some(event) = self.iceberg_events.iter().min_by(|a, b| {
                            let screen = |event: &IcebergEvent| {
                                Point::new(
                                    bounds.width / 2.0
                                        + (chart.interval_to_x(event.confirmed_at.as_u64())
                                            + chart.translation.x)
                                            * chart.scaling,
                                    bounds.height / 2.0
                                        + (chart.price_to_y(event.price) + chart.translation.y)
                                            * chart.scaling,
                                )
                            };
                            screen(a)
                                .distance(cursor_position)
                                .total_cmp(&screen(b).distance(cursor_position))
                        })
                    {
                        let marker = Point::new(
                            bounds.width / 2.0
                                + (chart.interval_to_x(event.confirmed_at.as_u64())
                                    + chart.translation.x)
                                    * chart.scaling,
                            bounds.height / 2.0
                                + (chart.price_to_y(event.price) + chart.translation.y)
                                    * chart.scaling,
                        );
                        if marker.distance(cursor_position) <= 14.0 {
                            let width = 350.0;
                            let height = 218.0;
                            let x = if cursor_position.x + width + 12.0 > bounds.width {
                                cursor_position.x - width - 12.0
                            } else {
                                cursor_position.x + 12.0
                            };
                            let y = (cursor_position.y - height / 2.0)
                                .clamp(4.0, (bounds.height - height - 4.0).max(4.0));
                            frame.fill(
                                &Path::rectangle(Point::new(x, y), Size::new(width, height)),
                                palette.background.weakest.color.scale_alpha(0.96),
                            );
                            let title = match event.side {
                                IcebergSide::PossibleBuy => "Possible Buy Iceberg Binance",
                                IcebergSide::PossibleSell => "Possible Sell Iceberg Binance",
                            };
                            let aggressive = match event.side {
                                IcebergSide::PossibleBuy => "Aggressive sells",
                                IcebergSide::PossibleSell => "Aggressive buys",
                            };
                            let lines = [
                                title.to_string(),
                                format!("Price                     {:.8}", event.price.to_f64()),
                                format!("Score                     {} / 100", event.score),
                                format!(
                                    "{aggressive:<25}{:.8}",
                                    event.aggressive_executed_qty.to_f64()
                                ),
                                format!(
                                    "Peak displayed            {:.8}",
                                    event.peak_displayed_qty.to_f64()
                                ),
                                format!(
                                    "Executed / displayed      {:.2}×",
                                    event.executed_to_displayed
                                ),
                                format!(
                                    "Replenished               {:.8}",
                                    event.replenished_qty.to_f64()
                                ),
                                format!("Refill cycles              {}", event.refill_count),
                                format!(
                                    "Median refill latency     {}",
                                    event
                                        .median_refill_latency_ms
                                        .map_or("-".to_string(), |value| format!("{value} ms"))
                                ),
                                format!(
                                    "Adverse movement           {} ticks",
                                    event.maximum_adverse_ticks
                                ),
                                format!(
                                    "Hidden lower bound        {:.8}",
                                    event.hidden_lower_bound_qty.to_f64()
                                ),
                                format!("Data quality              {:?}", event.data_quality),
                            ];
                            for (index, line) in lines.into_iter().enumerate() {
                                frame.fill_text(canvas::Text {
                                    content: line,
                                    position: Point::new(x + 10.0, y + 10.0 + index as f32 * 16.5),
                                    size: iced::Pixels(if index == 0 { 12.0 } else { 10.5 }),
                                    color: palette.background.base.text,
                                    font: style::AZERET_MONO,
                                    ..canvas::Text::default()
                                });
                            }
                            return;
                        }
                    }

                    let visible_region = chart.visible_region(bounds_size);
                    let (earliest, latest) = chart.interval_range(&visible_region);
                    let (highest, lowest) = chart.price_range(&visible_region);
                    let max_trade_qty = self
                        .calc_qty_scales(earliest, latest, highest, lowest)
                        .max_trade_qty
                        .to_f64();
                    let size_in_quote_ccy = volume_size_unit() == SizeUnit::Quote;
                    let mut hovered_trade: Option<(f32, UnixMs, &GroupedTrade)> = None;
                    for (time, dp) in self
                        .trades
                        .datapoints
                        .range(UnixMs::new(earliest)..=UnixMs::new(latest))
                    {
                        for trade in dp.grouped_trades.iter() {
                            if trade.price < lowest || trade.price > highest {
                                continue;
                            }
                            let trade_size = market_type.qty_in_quote_value(
                                trade.qty,
                                trade.price,
                                size_in_quote_ccy,
                            );
                            if trade_size <= f64::from(self.visual_config.trade_size_filter) {
                                continue;
                            }
                            let radius = match self.visual_config.trade_bubbles.mode {
                                TradeBubbleMode::Fixed => {
                                    f32::from(self.visual_config.trade_bubbles.diameter_px) / 2.0
                                }
                                TradeBubbleMode::ByVolume => {
                                    1.0 + (trade.qty.to_f64() / max_trade_qty.max(f64::EPSILON))
                                        as f32
                                        * (MAX_CIRCLE_RADIUS - 1.0)
                                        * (self.visual_config.trade_bubbles.scale_pct as f32
                                            / 100.0)
                                }
                            };
                            let center = Point::new(
                                bounds.width / 2.0
                                    + (chart.interval_to_x(time.as_u64()) + chart.translation.x)
                                        * chart.scaling,
                                bounds.height / 2.0
                                    + (chart.price_to_y(trade.price) + chart.translation.y)
                                        * chart.scaling,
                            );
                            let distance = center.distance(cursor_position);
                            if distance <= radius.max(4.0) + 3.0
                                && hovered_trade
                                    .as_ref()
                                    .is_none_or(|(best, _, _)| distance < *best)
                            {
                                hovered_trade = Some((distance, *time, trade));
                            }
                        }
                    }
                    if let Some((_, time, trade)) = hovered_trade {
                        draw_trade_tooltip(
                            frame,
                            bounds,
                            cursor_position,
                            time,
                            trade,
                            chart.ticker_info.min_ticksize,
                            palette,
                            self.visual_config.trade_bubbles_3d,
                        );
                        return;
                    }

                    let interval = match chart.basis {
                        Basis::Time(interval) => interval,
                        Basis::Tick(_) => return,
                    };
                    let step = chart.tick_size;

                    let base_data_price = cursor_at_price.round_to_step(step);
                    let base_data_time = UnixMs::new(cursor_at_time).floor_to(interval);

                    let price_tick_offsets = [1i64, 0, -1];
                    let time_interval_offsets = [-1i64, 0, 1, 2];

                    let prices_for_display_lookup: [Price; 3] = std::array::from_fn(|i| {
                        let offset = price_tick_offsets[i];
                        base_data_price.add_steps(offset, step)
                    });
                    let times_for_display_lookup: [UnixMs; 4] = std::array::from_fn(|i| {
                        let offset = time_interval_offsets[i];
                        base_data_time.offset_by_timeframe(interval, offset)
                    });

                    let display_grid_qtys: FxHashMap<(UnixMs, Price), (exchange::unit::Qty, bool)> =
                        self.heatmap.query_grid_qtys(
                            base_data_time,
                            base_data_price,
                            &time_interval_offsets,
                            &price_tick_offsets,
                            market_type,
                            self.visual_config.order_size_filter,
                            self.visual_config.coalescing,
                        );

                    if display_grid_qtys.is_empty() {
                        return;
                    }

                    let should_draw_below = cursor_position.y < TOOLTIP_HEIGHT + TOOLTIP_PADDING;
                    let should_draw_left =
                        cursor_position.x > bounds.width - (TOOLTIP_WIDTH + TOOLTIP_PADDING);

                    let overlay_top_left_x = if should_draw_left {
                        cursor_position.x - TOOLTIP_WIDTH - TOOLTIP_PADDING
                    } else {
                        cursor_position.x + TOOLTIP_PADDING
                    };

                    let overlay_top_left_y = if should_draw_below {
                        cursor_position.y + TOOLTIP_PADDING
                    } else {
                        cursor_position.y - TOOLTIP_HEIGHT - TOOLTIP_PADDING
                    };

                    let overlay_background = Path::rectangle(
                        Point::new(overlay_top_left_x, overlay_top_left_y),
                        Size::new(TOOLTIP_WIDTH, TOOLTIP_HEIGHT),
                    );
                    frame.fill(
                        &overlay_background,
                        palette.background.weakest.color.scale_alpha(0.9),
                    );

                    let col_count = time_interval_offsets.len() as f32;
                    let cell_width_overlay =
                        (TOOLTIP_WIDTH - ((col_count - 1.0) * TOOLTIP_COL_GAP_PX)) / col_count;
                    let cell_height_overlay = TOOLTIP_HEIGHT / 3.0;

                    let palette = theme.palette();
                    for (display_row_idx, &data_price_key) in
                        prices_for_display_lookup.iter().enumerate()
                    {
                        for (display_col_idx, &data_time_val) in
                            times_for_display_lookup.iter().enumerate()
                        {
                            if let Some((qty, is_bid)) =
                                display_grid_qtys.get(&(data_time_val, data_price_key))
                            {
                                let text_content = abbr_large_numbers(qty.to_f64());
                                let color = if *is_bid {
                                    palette.success.strong.color
                                } else {
                                    palette.danger.strong.color
                                };

                                let text_pos_x = overlay_top_left_x
                                    + (display_col_idx as f32
                                        * (cell_width_overlay + TOOLTIP_COL_GAP_PX))
                                    + cell_width_overlay / 2.0;
                                let text_pos_y = overlay_top_left_y
                                    + (display_row_idx as f32 * cell_height_overlay)
                                    + cell_height_overlay / 2.0;

                                frame.fill_text(canvas::Text {
                                    content: text_content,
                                    position: Point::new(text_pos_x, text_pos_y),
                                    size: iced::Pixels(crate::style::text_size::TINY),
                                    color,
                                    font: style::AZERET_MONO,
                                    align_y: Alignment::Center.into(),
                                    align_x: Alignment::Center.into(),
                                    ..canvas::Text::default()
                                });
                            }
                        }
                    }
                }
            });

            vec![heatmap, crosshair]
        } else {
            vec![heatmap]
        }
    }

    fn mouse_interaction(
        &self,
        interaction: &Interaction,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> mouse::Interaction {
        match interaction {
            Interaction::Panning { .. } => mouse::Interaction::Grabbing,
            Interaction::Zoomin { .. } => mouse::Interaction::ZoomIn,
            Interaction::None | Interaction::Ruler { .. } => {
                if cursor.is_over(bounds) {
                    return mouse::Interaction::Crosshair;
                }
                mouse::Interaction::default()
            }
        }
    }
}

fn depth_color(palette: &Palette, is_bid: bool, alpha: f32) -> Color {
    if is_bid {
        palette.success.strong.color.scale_alpha(alpha)
    } else {
        palette.danger.strong.color.scale_alpha(alpha)
    }
}

fn draw_volume_profile(
    frame: &mut canvas::Frame,
    region: &Rectangle,
    kind: &ProfileKind,
    palette: &Palette,
    chart: &ViewState,
    timeseries: &TimeSeries<HeatmapDataPoint>,
    area_width: f32,
) {
    let (highest, lowest) = chart.price_range(region);

    let (time_start, time_end) = match kind {
        ProfileKind::VisibleRange => {
            let earliest = chart.x_to_interval(region.x);
            let latest = chart.x_to_interval(region.x + region.width);
            (earliest, latest)
        }
        ProfileKind::FixedWindow(datapoints) => {
            let basis_interval = match chart.basis {
                Basis::Time(interval) => interval.to_milliseconds(),
                Basis::Tick(_) => return,
            };

            let latest = chart
                .latest_x
                .min(chart.x_to_interval(region.x + region.width));
            let earliest = latest.saturating_sub((*datapoints as u64) * basis_interval);

            (earliest, latest)
        }
    };

    let step = chart.tick_size;

    let first_tick = lowest.round_to_side_step(false, step);
    let last_tick = highest.round_to_side_step(true, step);

    let num_ticks = match Price::steps_between_inclusive(first_tick, last_tick, step) {
        Some(n) => n,
        None => return,
    };

    if num_ticks > 4096 {
        return;
    }

    let mut profile = vec![(0.0f64, 0.0f64); num_ticks];
    let mut max_aggr_volume = 0.0f64;

    timeseries
        .datapoints
        .range(UnixMs::new(time_start)..=UnixMs::new(time_end))
        .for_each(|(_, dp)| {
            dp.grouped_trades
                .iter()
                .filter(|trade| trade.price >= lowest && trade.price <= highest)
                .for_each(|trade| {
                    let grouped_price = trade.price.round_to_side_step(trade.is_sell, step);

                    if grouped_price.units < first_tick.units
                        || grouped_price.units > last_tick.units
                    {
                        return;
                    }

                    let index = ((grouped_price.units - first_tick.units) / step.units) as usize;

                    if let Some(entry) = profile.get_mut(index) {
                        let trade_qty = trade.qty.to_f64();
                        if trade.is_sell {
                            entry.1 += trade_qty;
                        } else {
                            entry.0 += trade_qty;
                        }
                        max_aggr_volume = max_aggr_volume.max(entry.0 + entry.1);
                    }
                });
        });

    profile
        .iter()
        .enumerate()
        .for_each(|(index, (buy_v, sell_v))| {
            if *buy_v > 0.0 || *sell_v > 0.0 {
                let price = first_tick.add_steps(index as i64, step);
                let y_position = chart.price_to_y(price);

                let next_price = price.add_steps(1, step);
                let next_y_position = chart.price_to_y(next_price);
                let bar_height = (next_y_position - y_position).abs();

                super::draw_volume_bar(
                    frame,
                    region.x,
                    y_position,
                    *buy_v,
                    *sell_v,
                    max_aggr_volume,
                    area_width,
                    bar_height,
                    palette.success.weak.color,
                    palette.danger.weak.color,
                    1.0,
                    true,
                );
            }
        });

    if max_aggr_volume > 0.0 {
        let text_size = crate::style::text_size::TINY / chart.scaling;
        let text_content = abbr_large_numbers(max_aggr_volume);

        let text_position = Point::new(region.x + area_width, region.y);

        frame.fill_text(canvas::Text {
            content: text_content,
            position: text_position,
            size: iced::Pixels(text_size),
            color: palette.background.base.text,
            font: style::AZERET_MONO,
            ..canvas::Text::default()
        });
    }
}

#[cfg(test)]
mod tests {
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
