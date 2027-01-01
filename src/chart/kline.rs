use super::{Action, Basis, Chart, Message, PlotConstants, PlotData, ViewState, indicator};
use crate::chart::indicator::kline::KlineIndicatorImpl;
use crate::connector::fetcher::{self, RequestHandler};
use crate::modal::pane::settings::study;
use data::aggr::ticks::TickAggr;
use data::aggr::time::TimeSeries;
use data::chart::indicator::{Indicator, KlineIndicator};
use data::chart::kline::{
    BubbleVolumeSummary, ClusterKind, ClusterScaling, Config, FootprintStudy, KlineDataPoint,
    KlineTrades, StabilizedBubbleThreshold,
};
use data::chart::{Autoscale, KlineChartKind, ViewConfig};
use exchange::unit::{Price, PriceStep};
use exchange::{Kline, TickerInfo, Trade, UnixMs};

use iced::task::Handle;
use iced::{Element, Vector};

use enum_map::EnumMap;
use rustc_hash::FxHashSet;
use std::{cell::RefCell, collections::VecDeque, sync::Arc, time::Instant};

pub use overlay::bubbles::RenderedVolumeBubble;
use overlay::{bubbles::volume_bubble_effective_range, gex::GexRenderCache};

mod drawing;
mod fetch;
mod overlay;
mod render;
mod state;
mod tpo;

use fetch::historical_trade_target_to;
use render::{FootprintSummaryLayout, draw_cluster_text, price_padding_from_pixels};
use state::deduplicate_incoming_trades;

impl Chart for KlineChart {
    type IndicatorKind = KlineIndicator;

    fn state(&self) -> &ViewState {
        &self.chart
    }

    fn mut_state(&mut self) -> &mut ViewState {
        &mut self.chart
    }

    fn invalidate_crosshair(&mut self) {
        self.chart.cache.clear_crosshair();
        self.indicators
            .values_mut()
            .filter_map(Option::as_mut)
            .for_each(|indi| indi.clear_crosshair_caches());
    }

    fn invalidate_all(&mut self) {
        self.invalidate(None);
    }

    fn view_indicators(&'_ self, enabled: &[Self::IndicatorKind]) -> Vec<Element<'_, Message>> {
        let chart_state = self.state();
        let visible_region = chart_state.visible_region(chart_state.bounds.size());
        let (earliest, latest) = chart_state.interval_range(&visible_region);
        if earliest > latest {
            return vec![];
        }

        let data_labels_always_visible = self.visual_config.data_labels_always_visible;

        let market = chart_state.ticker_info.market_type();
        let mut elements = vec![];

        for selected_indicator in enabled {
            if !self.kind.allows_indicator(*selected_indicator)
                || !KlineIndicator::for_market(market).contains(selected_indicator)
            {
                continue;
            }
            if selected_indicator.is_overlay() {
                continue;
            }
            if let Some(indi) = self.indicators[*selected_indicator].as_ref() {
                elements.push(indi.element(
                    chart_state,
                    data_labels_always_visible,
                    earliest..=latest,
                ));
            }
        }
        elements
    }

    fn visible_timerange(&self) -> Option<(u64, u64)> {
        let chart = self.state();
        let region = chart.visible_region(chart.bounds.size());

        if region.width == 0.0 {
            return None;
        }

        Some(chart.interval_range(&region))
    }

    fn interval_keys(&self) -> Option<Vec<u64>> {
        match &self.data_source {
            PlotData::TimeBased(_) => None,
            PlotData::TickBased(tick_aggr) => Some(
                tick_aggr
                    .datapoints
                    .iter()
                    .map(|dp| dp.kline.time.as_u64())
                    .collect(),
            ),
        }
    }

    fn autoscaled_coords(&self) -> Vector {
        let chart = self.state();
        let x_translation = match &self.kind {
            KlineChartKind::Footprint { .. } => {
                0.5 * (chart.bounds.width / chart.scaling) - (chart.cell_width / chart.scaling)
            }
            KlineChartKind::Candles => {
                0.5 * (chart.bounds.width / chart.scaling)
                    - (8.0 * chart.cell_width / chart.scaling)
            }
        };
        Vector::new(x_translation, chart.translation.y)
    }

    fn supports_fit_autoscaling(&self) -> bool {
        true
    }

    fn is_empty(&self) -> bool {
        match &self.data_source {
            PlotData::TimeBased(timeseries) => timeseries.datapoints.is_empty(),
            PlotData::TickBased(tick_aggr) => tick_aggr.datapoints.is_empty(),
        }
    }

    fn plot_overlay(&'_ self) -> Option<Element<'_, Message>> {
        matches!(self.kind, KlineChartKind::Candles).then(|| self.drawing_overlay())
    }

    fn left_rail(&'_ self) -> Option<Element<'_, Message>> {
        matches!(self.kind, KlineChartKind::Candles).then(|| self.drawing_toolbar_rail())
    }

    fn drawing_axis_labels(
        &self,
    ) -> (
        Vec<crate::chart::ticks::AxisOverlayLabel>,
        Vec<crate::chart::ticks::AxisOverlayLabel>,
    ) {
        matches!(self.kind, KlineChartKind::Candles)
            .then(|| self.axis_drawing_labels())
            .unwrap_or_default()
    }
}

impl PlotConstants for KlineChart {
    fn min_scaling(&self) -> f32 {
        self.kind.min_scaling()
    }

    fn max_scaling(&self) -> f32 {
        self.kind.max_scaling()
    }

    fn max_cell_width(&self) -> f32 {
        self.kind.max_cell_width()
    }

    fn min_cell_width(&self) -> f32 {
        self.kind.min_cell_width()
    }

    fn max_cell_height(&self) -> f32 {
        self.kind.max_cell_height()
    }

    fn min_cell_height(&self) -> f32 {
        self.kind.min_cell_height()
    }

    fn default_cell_width(&self) -> f32 {
        self.kind.default_cell_width()
    }
}

pub struct KlineChart {
    chart: ViewState,
    data_source: PlotData<KlineDataPoint>,
    raw_trades: VecDeque<Trade>,
    raw_trade_ids: FxHashSet<u64>,
    live_trade_cursor: data::store::LiveTradeCursor,
    store_candles: Option<data::store::Candles>,
    store_candles_key: Option<(TickerInfo, exchange::Timeframe)>,
    /// Latest timestamp backed by market data retained by this chart.
    ///
    /// Live trades advance this with their exchange timestamps. Live kline
    /// updates advance it with the timestamp at which the application received
    /// the update. It is deliberately independent of candle geometry.
    latest_market_data_time: UnixMs,
    /// True once raw retention has discarded executions. Covered fetch ranges
    /// may then extend further back than the raw data still held in memory.
    raw_trades_pruned: bool,
    /// Time buckets populated from the live raw feed. Historical aggTrades use a different ID
    /// namespace and must never be added to these same buckets.
    live_trade_buckets: FxHashSet<UnixMs>,
    covered_trade_ranges: Vec<(UnixMs, UnixMs)>,
    covered_bubble_summary_ranges: Vec<(UnixMs, UnixMs)>,
    indicators: EnumMap<KlineIndicator, Option<Box<dyn KlineIndicatorImpl>>>,
    fetching_trades: (bool, Option<Handle>),
    pub(crate) kind: KlineChartKind,
    request_handler: RequestHandler,
    study_configurator: study::Configurator<FootprintStudy>,
    last_tick: Instant,
    visual_config: Config,
    gex_snapshot: Option<Arc<data::chart::gex::GexSnapshot>>,
    gex_history: Vec<Arc<data::chart::gex::GexSnapshot>>,
    gex_freshness: data::chart::gex::GexFreshness,
    gex_error: Option<Arc<str>>,
    gex_proxy_history: Vec<Arc<exchange::options::gex_monitor::GexProxyHistoryPoint>>,
    gex_proxy_freshness: data::chart::gex::GexFreshness,
    gex_proxy_error: Option<Arc<str>>,
    derive_flow: Option<Arc<data::chart::gex::DeriveMakerGammaFlow>>,
    derive_freshness: data::chart::gex::GexFreshness,
    gex_render_cache: RefCell<GexRenderCache>,
    rendered_volume_bubbles: RefCell<Vec<RenderedVolumeBubble>>,
    stabilized_bubble_threshold: RefCell<StabilizedBubbleThreshold>,
    drawings: drawing::DrawingState,
}

#[derive(Debug, Clone, Copy)]
pub struct VolumeBubbleQtyScale {
    pub min: f64,
    pub max: f64,
    pub step: f64,
}

impl KlineChart {
    pub fn new(
        layout: ViewConfig,
        basis: Basis,
        step: PriceStep,
        klines_raw: &[Kline],
        raw_trades: Vec<Trade>,
        enabled_indicators: &[KlineIndicator],
        ticker_info: TickerInfo,
        kind: &KlineChartKind,
        visual_config: Option<Config>,
    ) -> Self {
        let mut visual_config = visual_config.unwrap_or_default();
        visual_config.migrate_legacy_indicator_configs();
        // The selected indicator list is the canonical enabled state. Keep the
        // legacy config flag aligned so a freshly-created chart starts bubble
        // rendering and historical loading immediately, without a restart.
        visual_config.volume_bubbles.enabled =
            enabled_indicators.contains(&KlineIndicator::VolumeBubbles);
        let kind = kind.clone();
        let mut raw_trades = deduplicate_incoming_trades(
            &FxHashSet::default(),
            &raw_trades,
            "initial",
            Some(ticker_info),
        );
        if raw_trades
            .windows(2)
            .any(|window| window[0].time > window[1].time)
        {
            raw_trades.sort_by_key(|trade| trade.time);
        }
        let raw_trade_ids = raw_trades
            .iter()
            .filter_map(|trade| trade.id)
            .collect::<FxHashSet<_>>();
        let mut raw_trades = VecDeque::from(raw_trades);

        match basis {
            Basis::Time(interval) => {
                let timeseries = TimeSeries::<KlineDataPoint>::new(interval, step, klines_raw)
                    .with_trades(raw_trades.make_contiguous());

                let base_price_y = timeseries.base_price();
                let latest_x = timeseries
                    .latest_timestamp()
                    .map_or(0, |timestamp| timestamp.as_u64());
                let latest_market_data_time = raw_trades
                    .iter()
                    .map(|trade| trade.time)
                    .max()
                    .unwrap_or_default()
                    .max(UnixMs::new(latest_x));
                let (scale_high, scale_low) = timeseries.price_scale({
                    match &kind {
                        KlineChartKind::Footprint { .. } => 12,
                        KlineChartKind::Candles => 60,
                    }
                });

                let low_rounded = scale_low.round_to_side_step(true, step);
                let high_rounded = scale_high.round_to_side_step(false, step);

                let y_ticks = Price::steps_between_inclusive(low_rounded, high_rounded, step)
                    .map(|n| n.saturating_sub(1))
                    .unwrap_or(1)
                    .max(1) as f32;

                let cell_width = match &kind {
                    KlineChartKind::Footprint { .. } => 80.0,
                    KlineChartKind::Candles => 4.0,
                };
                let cell_height = match &kind {
                    KlineChartKind::Footprint { .. } => 800.0 / y_ticks,
                    KlineChartKind::Candles => 200.0 / y_ticks,
                };

                let mut chart = ViewState::new(
                    basis,
                    step,
                    ticker_info,
                    ViewConfig {
                        splits: layout.splits.clone(),
                        autoscale: Some(Autoscale::FitToVisible),
                    },
                    cell_width,
                    cell_height,
                );
                chart.base_price_y = base_price_y;
                chart.max_price = klines_raw
                    .iter()
                    .map(|k| k.high)
                    .max()
                    .unwrap_or(Price::from_f32(0.0));
                chart.latest_x = latest_x;

                let x_translation = match &kind {
                    KlineChartKind::Footprint { .. } => {
                        0.5 * (chart.bounds.width / chart.scaling)
                            - (chart.cell_width / chart.scaling)
                    }
                    KlineChartKind::Candles => {
                        0.5 * (chart.bounds.width / chart.scaling)
                            - (8.0 * chart.cell_width / chart.scaling)
                    }
                };
                chart.translation.x = x_translation;

                let data_source = PlotData::TimeBased(timeseries);

                let mut indicators = EnumMap::default();
                for &i in enabled_indicators {
                    if !kind.allows_indicator(i) {
                        continue;
                    }
                    let mut indi = indicator::kline::make_empty(i);
                    indi.on_config_changed(&visual_config);
                    indi.rebuild_from_source(&data_source);
                    indicators[i] = Some(indi);
                }

                KlineChart {
                    chart,
                    visual_config,
                    data_source,
                    raw_trades,
                    raw_trade_ids,
                    live_trade_cursor: data::store::LiveTradeCursor::default(),
                    store_candles: None,
                    store_candles_key: None,
                    latest_market_data_time,
                    raw_trades_pruned: false,
                    live_trade_buckets: FxHashSet::default(),
                    covered_trade_ranges: Vec::new(),
                    covered_bubble_summary_ranges: Vec::new(),
                    indicators,
                    fetching_trades: (false, None),
                    request_handler: RequestHandler::default(),
                    kind: kind.clone(),
                    study_configurator: study::Configurator::new(),
                    last_tick: Instant::now(),
                    gex_snapshot: None,
                    gex_history: Vec::new(),
                    gex_freshness: data::chart::gex::GexFreshness::Loading,
                    gex_error: None,
                    gex_proxy_history: Vec::new(),
                    gex_proxy_freshness: data::chart::gex::GexFreshness::Loading,
                    gex_proxy_error: None,
                    derive_flow: None,
                    derive_freshness: data::chart::gex::GexFreshness::Loading,
                    gex_render_cache: RefCell::new(GexRenderCache::default()),
                    rendered_volume_bubbles: RefCell::new(Vec::new()),
                    stabilized_bubble_threshold: RefCell::new(StabilizedBubbleThreshold::default()),
                    drawings: drawing::DrawingState::default(),
                }
            }
            Basis::Tick(interval) => {
                let cell_width = match &kind {
                    KlineChartKind::Footprint { .. } => 80.0,
                    KlineChartKind::Candles => 4.0,
                };
                let cell_height = match &kind {
                    KlineChartKind::Footprint { .. } => 90.0,
                    KlineChartKind::Candles => 8.0,
                };

                let mut chart = ViewState::new(
                    basis,
                    step,
                    ticker_info,
                    ViewConfig {
                        splits: layout.splits.clone(),
                        autoscale: Some(Autoscale::FitToVisible),
                    },
                    cell_width,
                    cell_height,
                );

                let x_translation = match &kind {
                    KlineChartKind::Footprint { .. } => {
                        0.5 * (chart.bounds.width / chart.scaling)
                            - (chart.cell_width / chart.scaling)
                    }
                    KlineChartKind::Candles => {
                        0.5 * (chart.bounds.width / chart.scaling)
                            - (8.0 * chart.cell_width / chart.scaling)
                    }
                };
                chart.translation.x = x_translation;

                let data_source = PlotData::TickBased(TickAggr::new(interval, step, &[]));
                let latest_market_data_time = raw_trades
                    .iter()
                    .map(|trade| trade.time)
                    .max()
                    .unwrap_or_default();

                let mut indicators = EnumMap::default();
                for &i in enabled_indicators {
                    if !kind.allows_indicator(i) {
                        continue;
                    }
                    let mut indi = indicator::kline::make_empty(i);
                    indi.on_config_changed(&visual_config);
                    indi.rebuild_from_source(&data_source);
                    indicators[i] = Some(indi);
                }

                KlineChart {
                    chart,
                    visual_config,
                    data_source,
                    raw_trades,
                    raw_trade_ids,
                    live_trade_cursor: data::store::LiveTradeCursor::default(),
                    store_candles: None,
                    store_candles_key: None,
                    latest_market_data_time,
                    raw_trades_pruned: false,
                    live_trade_buckets: FxHashSet::default(),
                    covered_trade_ranges: Vec::new(),
                    covered_bubble_summary_ranges: Vec::new(),
                    indicators,
                    fetching_trades: (false, None),
                    request_handler: RequestHandler::default(),
                    kind: kind.clone(),
                    study_configurator: study::Configurator::new(),
                    last_tick: Instant::now(),
                    gex_snapshot: None,
                    gex_history: Vec::new(),
                    gex_freshness: data::chart::gex::GexFreshness::Loading,
                    gex_error: None,
                    gex_proxy_history: Vec::new(),
                    gex_proxy_freshness: data::chart::gex::GexFreshness::Loading,
                    gex_proxy_error: None,
                    derive_flow: None,
                    derive_freshness: data::chart::gex::GexFreshness::Loading,
                    gex_render_cache: RefCell::new(GexRenderCache::default()),
                    rendered_volume_bubbles: RefCell::new(Vec::new()),
                    stabilized_bubble_threshold: RefCell::new(StabilizedBubbleThreshold::default()),
                    drawings: drawing::DrawingState::default(),
                }
            }
        }
    }

    pub fn ticker_info(&self) -> TickerInfo {
        self.chart.ticker_info
    }

    pub fn kind(&self) -> &KlineChartKind {
        &self.kind
    }

    pub fn raw_trades(&self) -> Vec<Trade> {
        self.raw_trades.iter().copied().collect()
    }

    pub fn set_handle(&mut self, handle: Handle) {
        self.fetching_trades.1 = Some(handle);
    }

    pub fn tick_size(&self) -> PriceStep {
        self.chart.tick_size
    }

    pub fn study_configurator(&self) -> &study::Configurator<FootprintStudy> {
        &self.study_configurator
    }

    pub fn update_study_configurator(&mut self, message: study::Message<FootprintStudy>) {
        let KlineChartKind::Footprint {
            ref mut studies, ..
        } = self.kind
        else {
            return;
        };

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

    pub fn chart_layout(&self) -> ViewConfig {
        self.chart.layout()
    }

    pub fn visual_config(&self) -> Config {
        self.visual_config
    }

    pub fn current_market_price(&self) -> Option<f64> {
        let price = match &self.data_source {
            PlotData::TimeBased(timeseries) => timeseries.latest_kline().map(|kline| kline.close),
            PlotData::TickBased(ticks) => ticks.latest_dp().map(|(point, _)| point.kline.close),
        }?;
        let price = price.to_f64();
        (price.is_finite() && price > 0.0).then_some(price)
    }

    pub fn indicator_enabled(&self, indicator: KlineIndicator) -> bool {
        self.indicators[indicator].is_some()
    }

    pub fn set_gex_snapshot(&mut self, snapshot: Option<Arc<data::chart::gex::GexSnapshot>>) {
        if self.gex_snapshot.as_ref().map(|value| value.observed_at)
            == snapshot.as_ref().map(|value| value.observed_at)
            && self.gex_snapshot.as_ref().map(|value| value.underlying)
                == snapshot.as_ref().map(|value| value.underlying)
        {
            return;
        }
        self.gex_snapshot = snapshot;
        self.chart.cache.clear_all();
        self.drawings.clear_cache();
    }

    pub fn set_gex_overlay_data(
        &mut self,
        snapshot: Option<Arc<data::chart::gex::GexSnapshot>>,
        history: Vec<Arc<data::chart::gex::GexSnapshot>>,
        freshness: data::chart::gex::GexFreshness,
        error: Option<Arc<str>>,
        proxy_history: Vec<Arc<exchange::options::gex_monitor::GexProxyHistoryPoint>>,
        proxy_freshness: data::chart::gex::GexFreshness,
        proxy_error: Option<Arc<str>>,
        derive_flow: Option<Arc<data::chart::gex::DeriveMakerGammaFlow>>,
        derive_freshness: data::chart::gex::GexFreshness,
    ) {
        let unchanged = self.gex_snapshot.as_ref().map(|value| value.observed_at)
            == snapshot.as_ref().map(|value| value.observed_at)
            && self
                .gex_snapshot
                .as_ref()
                .map(|value| value.source_spot.to_bits())
                == snapshot.as_ref().map(|value| value.source_spot.to_bits())
            && self.gex_history.len() == history.len()
            && self.gex_history.last().map(|value| value.observed_at)
                == history.last().map(|value| value.observed_at)
            && self.gex_freshness == freshness
            && self.gex_error == error;
        let unchanged = unchanged
            && self.gex_proxy_history.len() == proxy_history.len()
            && self.gex_proxy_history.last().map(|value| value.observed_at)
                == proxy_history.last().map(|value| value.observed_at)
            && self.gex_proxy_freshness == proxy_freshness
            && self.gex_proxy_error == proxy_error;
        let unchanged = unchanged
            && self.derive_flow.as_ref().map(|flow| flow.observed_at)
                == derive_flow.as_ref().map(|flow| flow.observed_at)
            && self.derive_freshness == derive_freshness;
        if unchanged {
            return;
        }
        self.gex_snapshot = snapshot;
        self.gex_history = history;
        self.gex_freshness = freshness;
        self.gex_error = error;
        self.gex_proxy_history = proxy_history;
        self.gex_proxy_freshness = proxy_freshness;
        self.gex_proxy_error = proxy_error;
        self.derive_flow = derive_flow;
        self.derive_freshness = derive_freshness;
        self.chart.cache.clear_all();
        self.drawings.clear_cache();
    }

    pub fn volume_bubble_qty_scale(&self) -> VolumeBubbleQtyScale {
        let range = match &self.data_source {
            PlotData::TimeBased(timeseries) => timeseries.latest_timestamp().and_then(|latest| {
                volume_bubble_effective_range(
                    latest,
                    timeseries.interval.to_milliseconds(),
                    UnixMs::now(),
                    &self.visual_config.volume_bubbles,
                )
            }),
            PlotData::TickBased(_) => None,
        };

        volume_bubble_qty_scale(max_bubble_qty_in_range(
            &self.data_source,
            range.map_or(1, |(from, _)| from.as_u64()),
            range.map_or(0, |(_, to)| to.as_u64()),
            self.visual_config
                .volume_bubbles
                .use_raw_trades_when_available,
        ))
    }

    pub fn gex_proxy_available(&self) -> bool {
        !self.gex_proxy_history.is_empty()
    }

    pub fn set_visual_config(&mut self, mut visual_config: Config) {
        visual_config.migrate_legacy_indicator_configs();
        let old_bubbles = self.visual_config.volume_bubbles;
        let new_bubbles = visual_config.volume_bubbles;
        let old_svp = self.visual_config.session_volume_profile;
        let new_svp = visual_config.session_volume_profile;
        let old_vwap = self.visual_config.vwap;
        let new_vwap = visual_config.vwap;

        let should_refetch_volume_bubbles = matches!(self.kind, KlineChartKind::Candles)
            && self.indicator_enabled(KlineIndicator::VolumeBubbles)
            && new_bubbles.enabled
            && (old_bubbles.history_window_minutes != new_bubbles.history_window_minutes
                || old_bubbles.session != new_bubbles.session
                || old_bubbles
                    .max_candidates_per_candle
                    .max(old_bubbles.max_bubbles_per_bar)
                    != new_bubbles
                        .max_candidates_per_candle
                        .max(new_bubbles.max_bubbles_per_bar)
                || old_bubbles.use_raw_trades_when_available
                    != new_bubbles.use_raw_trades_when_available);
        let bubble_aggregation_changed = old_bubbles
            .max_candidates_per_candle
            .max(old_bubbles.max_bubbles_per_bar)
            != new_bubbles
                .max_candidates_per_candle
                .max(new_bubbles.max_bubbles_per_bar);
        let should_wake_trade_overlay = matches!(self.kind, KlineChartKind::Candles)
            && ((self.indicator_enabled(KlineIndicator::SessionVolumeProfile)
                && old_svp.interval != new_svp.interval)
                || (self.indicator_enabled(KlineIndicator::Vwap)
                    && old_vwap.anchor != new_vwap.anchor));

        if should_refetch_volume_bubbles {
            log::info!(
                "CHART Settings | bubbles old={:?}→{:?} reason=session_changed",
                old_bubbles.session,
                new_bubbles.session
            );
        }

        let scripted_changed = self.visual_config.scripted != visual_config.scripted
            || self.visual_config.cvd != visual_config.cvd;
        self.visual_config = visual_config;
        let config = self.visual_config;
        self.chart.cache.clear_all();
        self.drawings.clear_cache();
        self.indicators
            .values_mut()
            .filter_map(Option::as_mut)
            .for_each(|indi| {
                indi.on_config_changed(&config);
                if scripted_changed {
                    indi.rebuild_from_source(&self.data_source);
                }
                indi.clear_all_caches();
            });

        if should_refetch_volume_bubbles {
            if bubble_aggregation_changed {
                self.covered_bubble_summary_ranges.clear();
                if let PlotData::TimeBased(timeseries) = &mut self.data_source {
                    for data_point in timeseries.datapoints.values_mut() {
                        data_point.bubble_summary = BubbleVolumeSummary::default();
                    }
                }
            }
            self.last_tick = Instant::now() - std::time::Duration::from_secs(1);
        } else if should_wake_trade_overlay {
            // Existing raw trades are reusable across session/row settings.
            self.last_tick = Instant::now() - std::time::Duration::from_secs(1);
        }
    }

    pub fn set_cluster_kind(&mut self, new_kind: ClusterKind) {
        if let KlineChartKind::Footprint {
            ref mut clusters, ..
        } = self.kind
        {
            *clusters = new_kind;
        }

        self.invalidate(None);
    }

    pub fn set_cluster_scaling(&mut self, new_scaling: ClusterScaling) {
        if let KlineChartKind::Footprint {
            ref mut scaling, ..
        } = self.kind
        {
            *scaling = new_scaling;
        }

        self.invalidate(None);
    }

    pub fn basis(&self) -> Basis {
        self.chart.basis
    }

    pub fn change_tick_size(&mut self, new_step: PriceStep) {
        let chart = self.mut_state();

        chart.cell_height *= (new_step.units as f32) / (chart.tick_size.units as f32);
        chart.tick_size = new_step;

        match self.data_source {
            PlotData::TickBased(ref mut tick_aggr) => {
                tick_aggr.change_tick_size(new_step, self.raw_trades.make_contiguous());
            }
            PlotData::TimeBased(ref mut timeseries) => {
                timeseries.change_tick_size(new_step);
            }
        }

        self.indicators
            .values_mut()
            .filter_map(Option::as_mut)
            .for_each(|indi| indi.on_ticksize_change(&self.data_source));

        self.invalidate(None);
    }

    pub fn set_basis(&mut self, new_basis: Basis) -> Option<Action> {
        let previous_basis = self.chart.basis;

        self.chart.last_price = None;
        self.chart.max_price = Price::from_f32(0.0);
        self.chart.latest_x = 0;
        self.chart.basis = new_basis;
        self.store_candles = None;
        self.store_candles_key = None;

        match new_basis {
            Basis::Time(interval) => {
                if matches!(previous_basis, Basis::Tick(_)) {
                    self.raw_trades.clear();
                    self.raw_trade_ids.clear();
                    self.raw_trades_pruned = false;
                };

                let step = self.chart.tick_size;
                let timeseries = TimeSeries::<KlineDataPoint>::new(interval, step, &[]);
                self.data_source = PlotData::TimeBased(timeseries);
            }
            Basis::Tick(tick_count) => {
                let trades: &[Trade] = if matches!(previous_basis, Basis::Tick(_)) {
                    self.raw_trades.make_contiguous()
                } else {
                    self.raw_trades.clear();
                    self.raw_trade_ids.clear();
                    self.raw_trades_pruned = false;
                    &[]
                };

                let step = self.chart.tick_size;
                let tick_aggr = TickAggr::new(tick_count, step, trades);
                self.data_source = PlotData::TickBased(tick_aggr);
                let max_price = trades.iter().map(|t| t.price).max();
                self.chart.max_price = max_price.unwrap_or(Price::from_f32(0.0));
            }
        }

        self.indicators
            .values_mut()
            .filter_map(Option::as_mut)
            .for_each(|indi| indi.on_basis_change(&self.data_source));

        self.reset_request_handler();
        self.invalidate(Some(Instant::now()))
    }

    pub fn studies(&self) -> Option<Vec<FootprintStudy>> {
        match &self.kind {
            KlineChartKind::Footprint { studies, .. } => Some(studies.clone()),
            _ => None,
        }
    }

    pub fn set_studies(&mut self, new_studies: Vec<FootprintStudy>) {
        if let KlineChartKind::Footprint {
            ref mut studies, ..
        } = self.kind
        {
            *studies = new_studies;
        }

        self.invalidate(None);
    }

    fn calc_qty_scales(
        &self,
        earliest: u64,
        latest: u64,
        highest: Price,
        lowest: Price,
        step: PriceStep,
        cluster_kind: ClusterKind,
    ) -> f64 {
        let rounded_highest = highest.round_to_side_step(false, step).add_steps(1, step);
        let rounded_lowest = lowest.round_to_side_step(true, step).add_steps(-1, step);

        match &self.data_source {
            PlotData::TimeBased(timeseries) => timeseries
                .max_qty_ts_range(
                    cluster_kind,
                    UnixMs::new(earliest),
                    UnixMs::new(latest),
                    rounded_highest,
                    rounded_lowest,
                )
                .to_f64(),
            PlotData::TickBased(tick_aggr) => {
                let earliest = earliest as usize;
                let latest = latest as usize;

                tick_aggr
                    .max_qty_idx_range(
                        cluster_kind,
                        earliest,
                        latest,
                        rounded_highest,
                        rounded_lowest,
                    )
                    .to_f64()
            }
        }
    }

    pub fn last_update(&self) -> Instant {
        self.last_tick
    }

    pub fn invalidate(&mut self, now: Option<Instant>) -> Option<Action> {
        let chart = &mut self.chart;

        if let Some(autoscale) = chart.layout.autoscale {
            match autoscale {
                super::Autoscale::CenterLatest => {
                    let x_translation = match &self.kind {
                        KlineChartKind::Footprint { .. } => {
                            0.5 * (chart.bounds.width / chart.scaling)
                                - (chart.cell_width / chart.scaling)
                        }
                        KlineChartKind::Candles => {
                            0.5 * (chart.bounds.width / chart.scaling)
                                - (8.0 * chart.cell_width / chart.scaling)
                        }
                    };
                    chart.translation.x = x_translation;

                    let calculate_target_y = |kline: exchange::Kline| -> f32 {
                        let y_low = chart.price_to_y(kline.low);
                        let y_high = chart.price_to_y(kline.high);
                        let y_close = chart.price_to_y(kline.close);

                        let mut target_y_translation = -(y_low + y_high) / 2.0;

                        if chart.bounds.height > f32::EPSILON && chart.scaling > f32::EPSILON {
                            let visible_half_height = (chart.bounds.height / chart.scaling) / 2.0;

                            let view_center_y_centered = -target_y_translation;

                            let visible_y_top = view_center_y_centered - visible_half_height;
                            let visible_y_bottom = view_center_y_centered + visible_half_height;

                            let padding = chart.cell_height;

                            if y_close < visible_y_top {
                                target_y_translation = -(y_close - padding + visible_half_height);
                            } else if y_close > visible_y_bottom {
                                target_y_translation = -(y_close + padding - visible_half_height);
                            }
                        }
                        target_y_translation
                    };

                    chart.translation.y = self.data_source.latest_y_midpoint(calculate_target_y);
                }
                super::Autoscale::FitToVisible => {
                    let visible_region = chart.visible_region(chart.bounds.size());
                    let (start_interval, end_interval) = chart.interval_range(&visible_region);

                    // Overlay levels are intentionally absent here. In particular, aggregate
                    // GEX Monitor synthetic zones are clipped to this market-price viewport and never
                    // participate in its calculation.
                    if let Some((lowest, highest)) = self
                        .data_source
                        .visible_price_range(start_interval, end_interval)
                    {
                        let chart_height = chart.bounds.height;
                        let tick_size = chart.tick_size.to_f32_lossy();

                        if chart_height > f32::EPSILON && tick_size > 0.0 {
                            let (fit_lowest, fit_highest) =
                                if let KlineChartKind::Footprint { .. } = self.kind {
                                    if let Some((footprint_low, footprint_high)) = self
                                        .data_source
                                        .visible_footprint_price_range(start_interval, end_interval)
                                    {
                                        let half_tick = tick_size * 0.5;
                                        (
                                            footprint_low.to_f32_lossy() - half_tick,
                                            footprint_high.to_f32_lossy() + half_tick,
                                        )
                                    } else {
                                        (lowest, highest)
                                    }
                                } else {
                                    (lowest, highest)
                                };

                            let visible_span = (fit_highest - fit_lowest).max(tick_size);
                            let base_padding = visible_span * 0.05; // 5% padding on top and bottom

                            let mut top_padding = base_padding;
                            let mut bottom_padding = base_padding;

                            if let KlineChartKind::Footprint { .. } = self.kind {
                                let provisional_span = visible_span + top_padding + bottom_padding;
                                if provisional_span > 0.0 {
                                    let provisional_cell_height =
                                        (chart_height * tick_size) / provisional_span;

                                    let outer_padding = price_padding_from_pixels(
                                        provisional_cell_height,
                                        tick_size,
                                    );

                                    top_padding += outer_padding;
                                    bottom_padding += outer_padding;

                                    if self.visual_config.show_footprint_summary {
                                        bottom_padding =
                                            bottom_padding.max(FootprintSummaryLayout::padding(
                                                provisional_cell_height,
                                                chart.scaling,
                                                tick_size,
                                            ));
                                    }
                                }
                            }

                            let padded_span = visible_span + top_padding + bottom_padding;
                            if padded_span > 0.0 {
                                chart.cell_height = (chart_height * tick_size) / padded_span;
                                chart.base_price_y = Price::from_f32(fit_highest + top_padding);
                                chart.translation.y = -chart_height / 2.0;
                            }
                        }
                    }
                }
            }
        }

        chart.cache.clear_all();
        self.drawings.clear_cache();
        for indi in self.indicators.values_mut().filter_map(Option::as_mut) {
            indi.clear_all_caches();
        }

        if let Some(t) = now {
            self.last_tick = t;
            self.fetch_missing_data(fetcher::is_trade_fetch_enabled_for(
                self.chart.ticker_info.exchange(),
            ))
        } else {
            None
        }
    }

    pub fn toggle_indicator(&mut self, indicator: KlineIndicator) {
        if !self.kind.allows_indicator(indicator) {
            return;
        }

        let prev_indi_count = KlineIndicator::for_market(self.chart.ticker_info.market_type())
            .iter()
            .filter(|indicator| !indicator.is_overlay() && self.indicators[**indicator].is_some())
            .count();

        let enabling = self.indicators[indicator].is_none();
        if !enabling {
            self.indicators[indicator] = None;
        } else {
            let mut box_indi = indicator::kline::make_empty(indicator);
            box_indi.on_config_changed(&self.visual_config);
            box_indi.rebuild_from_source(&self.data_source);
            self.indicators[indicator] = Some(box_indi);
        }

        if indicator == KlineIndicator::VolumeBubbles {
            self.visual_config.volume_bubbles.enabled = enabling;
        }

        if let Some(main_split) = self.chart.layout.splits.first() {
            let current_indi_count =
                KlineIndicator::for_market(self.chart.ticker_info.market_type())
                    .iter()
                    .filter(|indicator| {
                        !indicator.is_overlay() && self.indicators[**indicator].is_some()
                    })
                    .count();
            self.chart.layout.splits = data::util::calc_panel_splits(
                *main_split,
                current_indi_count,
                Some(prev_indi_count),
            );
        }
        self.invalidate(None);
        self.last_tick = Instant::now() - std::time::Duration::from_secs(1);
    }
}

fn max_bubble_qty_in_range(
    data_source: &PlotData<KlineDataPoint>,
    earliest: u64,
    latest: u64,
    prefer_raw_trades: bool,
) -> Option<f64> {
    if latest < earliest {
        return None;
    }

    let max_from_sources = |trades: &KlineTrades, summary: &BubbleVolumeSummary| {
        if !prefer_raw_trades && !summary.is_empty() {
            return summary
                .candidates
                .iter()
                .map(|candidate| candidate.total_qty.to_f64())
                .filter(|qty| *qty > 0.0)
                .max_by(f64::total_cmp);
        }

        let raw_max = trades
            .trades
            .values()
            .map(|group| group.total_qty().to_f64())
            .filter(|qty| *qty > 0.0)
            .max_by(f64::total_cmp);
        if raw_max.is_some() || summary.is_empty() {
            raw_max
        } else {
            summary
                .candidates
                .iter()
                .map(|candidate| candidate.total_qty.to_f64())
                .filter(|qty| *qty > 0.0)
                .max_by(f64::total_cmp)
        }
    };

    match data_source {
        PlotData::TickBased(tick_aggr) => {
            let earliest = earliest as usize;
            let latest = latest as usize;

            tick_aggr
                .datapoints
                .iter()
                .enumerate()
                .filter(|(index, _)| *index >= earliest && *index <= latest)
                .filter_map(|(_, dp)| {
                    max_from_sources(&dp.footprint, &BubbleVolumeSummary::default())
                })
                .max_by(f64::total_cmp)
        }
        PlotData::TimeBased(timeseries) => timeseries
            .datapoints
            .range(UnixMs::new(earliest)..=UnixMs::new(latest))
            .filter_map(|(_, dp)| max_from_sources(&dp.footprint, &dp.bubble_summary))
            .max_by(f64::total_cmp),
    }
}

fn volume_bubble_qty_scale(max_qty: Option<f64>) -> VolumeBubbleQtyScale {
    let max = max_qty
        .filter(|value| value.is_finite() && *value > 0.0)
        .map(|value| nice_ceiling(value * 1.1))
        .unwrap_or(100.0)
        .max(1.0);
    let step = nice_step(max / 100.0);

    VolumeBubbleQtyScale {
        min: 0.0,
        max,
        step,
    }
}

fn nice_ceiling(value: f64) -> f64 {
    if !value.is_finite() || value <= 0.0 {
        return 1.0;
    }

    let magnitude = 10.0f64.powf(value.log10().floor());
    let normalized = value / magnitude;
    let nice = if normalized <= 1.0 {
        1.0
    } else if normalized <= 2.0 {
        2.0
    } else if normalized <= 2.5 {
        2.5
    } else if normalized <= 5.0 {
        5.0
    } else {
        10.0
    };

    nice * magnitude
}

fn nice_step(value: f64) -> f64 {
    if !value.is_finite() || value <= 0.0 {
        return 1.0;
    }

    let magnitude = 10.0f64.powf(value.log10().floor());
    let normalized = value / magnitude;
    let nice = if normalized <= 1.0 {
        1.0
    } else if normalized <= 2.0 {
        2.0
    } else if normalized <= 5.0 {
        5.0
    } else {
        10.0
    };

    nice * magnitude
}

#[cfg(test)]
mod tests {
    use super::fetch::historical_trade_target_to;
    use super::state::{
        MAX_RAW_TRADES, collect_bucket_trades, deduplicate_incoming_trades,
        exclude_historical_overlap_with_live, retain_latest_raw_trades, select_trade_fetch_gap,
        subtract_covered_ranges_latest,
    };
    use super::*;
    use crate::connector::fetcher::FetchRange;
    use exchange::unit::Qty;
    use iced::{Point, Rectangle, Size};
    use rustc_hash::FxHashSet;

    fn test_trade(id: u64, time: u64, qty: f64) -> Trade {
        Trade {
            id: Some(id),
            time: UnixMs::new(time),
            is_sell: false,
            price: Price::from_f64(100.0),
            qty: Qty::from_f64(qty),
        }
    }

    fn assert_raw_trade_ids_match(chart: &KlineChart) {
        let expected = chart
            .raw_trades
            .iter()
            .filter_map(|trade| trade.id)
            .collect::<FxHashSet<_>>();
        assert_eq!(chart.raw_trade_ids, expected);
    }

    fn assert_raw_trades_sorted(chart: &KlineChart) {
        assert!(
            chart
                .raw_trades
                .iter()
                .zip(chart.raw_trades.iter().skip(1))
                .all(|(earlier, later)| earlier.time <= later.time)
        );
    }

    fn empty_candlestick_chart(
        enabled_indicators: &[KlineIndicator],
        visual_config: Option<Config>,
    ) -> KlineChart {
        let ticker_info = TickerInfo::new(
            exchange::Ticker::new("BTCUSDT", exchange::adapter::Exchange::BinanceLinear),
            0.1,
            0.001,
            None,
        );
        KlineChart::new(
            ViewConfig::default(),
            Basis::Time(exchange::Timeframe::M5),
            PriceStep::from(ticker_info.min_ticksize),
            &[],
            vec![],
            enabled_indicators,
            ticker_info,
            &KlineChartKind::Candles,
            visual_config,
        )
    }

    fn candlestick_chart_with_recent_history(enabled_indicators: &[KlineIndicator]) -> KlineChart {
        let mut chart = empty_candlestick_chart(enabled_indicators, None);
        let timeframe_ms = exchange::Timeframe::M5.to_milliseconds();
        let latest_candle = UnixMs::now().as_u64() / timeframe_ms * timeframe_ms - timeframe_ms;
        let klines = (0..576)
            .map(|index| {
                Kline::new(
                    latest_candle - (575 - index) * timeframe_ms,
                    100.0,
                    102.0,
                    99.0,
                    101.0,
                    exchange::Volume::BuySell(Qty::from_f64(5.0), Qty::from_f64(2.0)),
                    chart.chart.ticker_info.min_ticksize,
                )
            })
            .collect::<Vec<_>>();
        chart.insert_hist_klines(uuid::Uuid::new_v4(), &klines);
        chart.chart.latest_x = latest_candle;
        chart.chart.bounds = Rectangle::new(Point::ORIGIN, Size::new(800.0, 500.0));
        chart.chart.cell_width = 10.0;
        chart.chart.translation.x = chart.autoscaled_coords().x;
        chart.invalidate(None);
        chart
    }

    #[test]
    fn cvd_input_changes_rebuild_immediately_without_waiting_for_a_live_trade() {
        let mut chart = empty_candlestick_chart(&[KlineIndicator::CumulativeDelta], None);
        let bar = Kline::new(
            300_000,
            100.0,
            102.0,
            99.0,
            101.0,
            exchange::Volume::BuySell(Qty::from_f64(5.0), Qty::from_f64(2.0)),
            chart.chart.ticker_info.min_ticksize,
        );
        chart.insert_hist_klines(uuid::Uuid::new_v4(), &[bar]);
        for show_change_bars in [true, false] {
            let mut config = chart.visual_config;
            config.cvd.show_change_bars = show_change_bars;
            chart.set_visual_config(config);
            assert_eq!(
                chart.indicators[KlineIndicator::CumulativeDelta]
                    .as_ref()
                    .unwrap()
                    .availability(&chart.chart),
                indicator::kline::IndicatorAvailability::Available
            );
        }
    }

    #[test]
    fn volume_bubble_selection_controls_runtime_enabled_state() {
        let mut chart = empty_candlestick_chart(&[], None);
        assert!(!chart.visual_config.volume_bubbles.enabled);

        chart.toggle_indicator(KlineIndicator::VolumeBubbles);
        assert!(chart.indicator_enabled(KlineIndicator::VolumeBubbles));
        assert!(chart.visual_config.volume_bubbles.enabled);

        chart.toggle_indicator(KlineIndicator::VolumeBubbles);
        assert!(!chart.indicator_enabled(KlineIndicator::VolumeBubbles));
        assert!(!chart.visual_config.volume_bubbles.enabled);
    }

    #[test]
    fn volume_bubble_selection_is_aligned_when_chart_is_created() {
        let chart = empty_candlestick_chart(&[KlineIndicator::VolumeBubbles], None);
        assert!(chart.visual_config.volume_bubbles.enabled);
    }

    #[test]
    fn candle_overlay_trade_backfill_respects_trade_fetch_setting() {
        for indicator in [KlineIndicator::SessionVolumeProfile, KlineIndicator::Vwap] {
            let mut disabled = candlestick_chart_with_recent_history(&[indicator]);
            assert!(disabled.visible_timerange().is_some());
            assert!(disabled.fetch_missing_data(false).is_none());

            let mut enabled = candlestick_chart_with_recent_history(&[indicator]);
            assert!(enabled.visible_timerange().is_some());
            let Some(Action::RequestFetch(specs)) = enabled.fetch_missing_data(true) else {
                panic!("{indicator:?} should request historical trades when fetching is enabled");
            };
            assert!(matches!(
                specs.as_slice(),
                [spec] if matches!(spec.fetch, FetchRange::Trades(..))
            ));
        }
    }

    #[test]
    fn volume_bubble_summary_backfill_respects_trade_fetch_setting() {
        let mut disabled = candlestick_chart_with_recent_history(&[KlineIndicator::VolumeBubbles]);
        assert!(disabled.visible_timerange().is_some());
        assert!(disabled.fetch_missing_data(false).is_none());

        let mut enabled = candlestick_chart_with_recent_history(&[KlineIndicator::VolumeBubbles]);
        assert!(enabled.visible_timerange().is_some());
        let Some(Action::RequestFetch(specs)) = enabled.fetch_missing_data(true) else {
            panic!("volume bubbles should request a summary when fetching is enabled");
        };
        assert!(matches!(
            specs.as_slice(),
            [spec] if matches!(spec.fetch, FetchRange::BubbleSummary { .. })
        ));
    }

    #[test]
    fn retained_trade_ids_prevent_bubble_reaggregation() {
        let trade = test_trade(42, 61_000, 10.0);
        let existing_ids = FxHashSet::from_iter([42]);
        assert!(deduplicate_incoming_trades(&existing_ids, &[trade], "test", None).is_empty());
    }

    #[test]
    fn non_positive_trade_price_cannot_poison_footprint_autoscale() {
        let valid = test_trade(1, 61_000, 1.0);
        let mut zero = test_trade(2, 61_001, 1.0);
        zero.price = Price::from_f64(0.0);

        let filtered =
            deduplicate_incoming_trades(&FxHashSet::default(), &[zero, valid], "test", None);
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].id, valid.id);
        assert_eq!(filtered[0].price, valid.price);
    }

    #[test]
    fn historical_aggtrades_do_not_double_a_live_raw_bucket() {
        let live_bucket = UnixMs::new(60_000);
        let live_buckets = FxHashSet::from_iter([live_bucket]);
        let overlapping = test_trade(10, 61_000, 5.0);
        let historical_only = test_trade(11, 121_000, 7.0);

        let (filtered, discarded) = exclude_historical_overlap_with_live(
            vec![overlapping, historical_only],
            &live_buckets,
            exchange::Timeframe::M1,
        );

        assert_eq!(discarded, 1);
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].id, historical_only.id);
    }

    #[test]
    fn older_backfill_cannot_evict_the_latest_raw_trades() {
        let mut retained = (0..MAX_RAW_TRADES)
            .map(|index| test_trade(index as u64, 100_000 + index as u64, 1.0))
            .collect::<VecDeque<_>>();
        let mut retained_ids = retained
            .iter()
            .filter_map(|trade| trade.id)
            .collect::<FxHashSet<_>>();
        let previous_len = retained.len();
        let older = test_trade(999_999, 1_000, 1.0);
        retained.push_back(older);
        retained_ids.insert(older.id.unwrap());

        let removed = retain_latest_raw_trades(&mut retained, &mut retained_ids, previous_len);

        assert_eq!(removed, 1);
        assert_eq!(retained.len(), MAX_RAW_TRADES);
        assert_eq!(
            retained.front().map(|trade| trade.time),
            Some(UnixMs::new(100_000))
        );
        assert_eq!(
            retained.back().map(|trade| trade.time),
            Some(UnixMs::new(100_000 + MAX_RAW_TRADES as u64 - 1))
        );
        assert_eq!(
            retained_ids,
            retained
                .iter()
                .filter_map(|trade| trade.id)
                .collect::<FxHashSet<_>>()
        );
    }

    #[test]
    fn live_and_historical_dedup_keep_raw_trade_ids_exact() {
        let mut chart = empty_candlestick_chart(&[], None);

        chart.insert_trades(&[
            test_trade(10, 301_000, 1.0),
            test_trade(10, 301_000, 1.0),
            test_trade(11, 302_000, 1.0),
            test_trade(12, 1_201_000, 1.0),
        ]);
        assert_eq!(
            chart
                .raw_trades
                .iter()
                .filter_map(|trade| trade.id)
                .collect::<Vec<_>>(),
            vec![10, 11, 12]
        );
        assert_eq!(chart.raw_trade_ids, FxHashSet::from_iter([10, 11, 12]));
        assert_raw_trade_ids_match(&chart);

        chart.insert_raw_trades(
            vec![
                test_trade(20, 305_000, 1.0),
                test_trade(11, 302_000, 1.0),
                test_trade(21, 605_000, 1.0),
                test_trade(22, 905_000, 1.0),
                test_trade(22, 905_000, 1.0),
            ],
            true,
        );

        assert_eq!(
            chart.raw_trade_ids,
            FxHashSet::from_iter([10, 11, 12, 21, 22])
        );
        assert!(!chart.raw_trade_ids.contains(&20));
        assert_raw_trade_ids_match(&chart);
        assert_raw_trades_sorted(&chart);

        chart.insert_trades(&[test_trade(20, 1_501_000, 1.0)]);
        assert!(chart.raw_trade_ids.contains(&20));
        assert_raw_trade_ids_match(&chart);
    }

    #[test]
    fn pruning_past_max_raw_trades_keeps_raw_trade_ids_exact() {
        let mut chart = empty_candlestick_chart(&[], None);
        let total = MAX_RAW_TRADES + 3;
        let trades = (0..total)
            .map(|index| test_trade(index as u64, 100_000 + index as u64, 1.0))
            .collect::<Vec<_>>();

        chart.insert_raw_trades(trades, true);

        assert_eq!(chart.raw_trades.len(), MAX_RAW_TRADES);
        assert_eq!(chart.raw_trade_ids.len(), MAX_RAW_TRADES);
        assert_raw_trade_ids_match(&chart);
        assert!(!chart.raw_trade_ids.contains(&0));
        assert!(!chart.raw_trade_ids.contains(&2));
        assert!(chart.raw_trade_ids.contains(&3));
        assert!(chart.raw_trade_ids.contains(&((total - 1) as u64)));
    }

    #[test]
    fn invalidate_market_data_cache_clears_raw_trade_ids() {
        let mut chart = empty_candlestick_chart(&[], None);
        chart.insert_trades(&[test_trade(1, 61_000, 1.0), test_trade(2, 62_000, 1.0)]);
        assert_eq!(chart.raw_trade_ids, FxHashSet::from_iter([1, 2]));

        chart.invalidate_market_data_cache();

        assert!(chart.raw_trades.is_empty());
        assert!(chart.raw_trade_ids.is_empty());

        chart.insert_trades(&[test_trade(1, 1_201_000, 1.0)]);
        assert_eq!(chart.raw_trades.len(), 1);
        assert_eq!(chart.raw_trade_ids, FxHashSet::from_iter([1]));
        assert_raw_trade_ids_match(&chart);

        chart.insert_raw_trades(vec![test_trade(2, 1_501_000, 1.0)], true);
        assert_eq!(chart.raw_trades.len(), 2);
        assert_eq!(chart.raw_trade_ids, FxHashSet::from_iter([1, 2]));
        assert_raw_trade_ids_match(&chart);
    }

    #[test]
    fn basis_switch_clears_raw_trade_ids() {
        let mut chart = empty_candlestick_chart(&[], None);
        chart.insert_trades(&[test_trade(1, 61_000, 1.0)]);
        assert_eq!(chart.raw_trade_ids, FxHashSet::from_iter([1]));

        chart.set_basis(Basis::Tick(data::aggr::TickCount(100)));

        assert!(chart.raw_trades.is_empty());
        assert!(chart.raw_trade_ids.is_empty());
    }

    #[test]
    fn new_bucket_collection_matches_linear_scan_after_out_of_order_inserts() {
        let mut chart = empty_candlestick_chart(&[], None);
        chart.insert_trades(&[
            test_trade(3, 610_000, 1.0),
            test_trade(1, 501_000, 1.0),
            test_trade(2, 605_000, 1.0),
        ]);
        assert_raw_trades_sorted(&chart);

        chart.insert_trades(&[
            test_trade(6, 900_000, 1.0),
            test_trade(4, 300_000, 1.0),
            test_trade(5, 599_999, 1.0),
        ]);
        assert_raw_trades_sorted(&chart);

        let interval = exchange::Timeframe::M5;
        for bucket_start in [300_000u64, 600_000, 900_000] {
            let bucket_start = UnixMs::new(bucket_start);
            let linear = chart
                .raw_trades
                .iter()
                .filter(|trade| trade.time.floor_to(interval) == bucket_start)
                .copied()
                .collect::<Vec<_>>();
            let binary = collect_bucket_trades(&chart.raw_trades, bucket_start, interval);
            let binary_key = binary
                .iter()
                .map(|trade| (trade.id, trade.time, trade.is_sell, trade.price, trade.qty))
                .collect::<Vec<_>>();
            let linear_key = linear
                .iter()
                .map(|trade| (trade.id, trade.time, trade.is_sell, trade.price, trade.qty))
                .collect::<Vec<_>>();
            assert_eq!(binary_key, linear_key);
        }

        let kline = Kline::new(
            600_000,
            100.0,
            102.0,
            99.0,
            101.0,
            exchange::Volume::TotalOnly(Qty::from_f64(1.0)),
            chart.chart.ticker_info.min_ticksize,
        );
        chart.update_latest_kline(&kline, UnixMs::new(610_000));

        let expected_ids = chart
            .raw_trades
            .iter()
            .filter(|trade| trade.time.floor_to(interval) == UnixMs::new(600_000))
            .filter_map(|trade| trade.id)
            .collect::<Vec<_>>();
        let PlotData::TimeBased(timeseries) = &chart.data_source else {
            panic!("expected time-based data source");
        };
        let datapoint = timeseries
            .datapoints
            .get(&UnixMs::new(600_000))
            .expect("new bucket datapoint");
        let actual_ids = datapoint
            .trade_sequence
            .iter()
            .filter_map(|trade| trade.id)
            .collect::<Vec<_>>();
        assert_eq!(actual_ids, expected_ids);
        assert_eq!(expected_ids, vec![2, 3]);
    }

    #[test]
    fn evicted_trade_ids_must_still_prevent_bubble_reaggregation() {
        let previously_aggregated = test_trade(42, 61_000, 10.0);
        let retained_newer_trade = test_trade(99, 120_000, 1.0);
        let price_step = PriceStep {
            units: Price::from_f64(0.1).units,
        };
        let mut candle = KlineDataPoint {
            kline: Kline {
                time: UnixMs::new(60_000),
                open: previously_aggregated.price,
                high: previously_aggregated.price,
                low: previously_aggregated.price,
                close: previously_aggregated.price,
                volume: exchange::Volume::empty_buy_sell(),
            },
            footprint: KlineTrades::new(),
            bubble_summary: BubbleVolumeSummary::default(),
            trade_coverage: data::chart::kline::TradeCoverage::Unknown,
            trade_sequence: Vec::new(),
            trade_ids: Default::default(),
        };
        candle.add_trade(&previously_aggregated, price_step);

        // The candle bucket still contains trade 42, but raw_trades no longer
        // does after retention pruning. Re-fetching an overlapping range must
        // not let trade 42 be aggregated into the bucket a second time.
        let existing_ids = FxHashSet::from_iter([retained_newer_trade.id.unwrap()]);
        let redelivered =
            deduplicate_incoming_trades(&existing_ids, &[previously_aggregated], "test", None);
        for trade in redelivered {
            candle.add_trade(&trade, price_step);
        }

        let total_qty = candle
            .footprint
            .trades
            .values()
            .map(|group| group.total_qty())
            .fold(Qty::ZERO, |total, qty| total + qty);
        assert_eq!(total_qty.to_f64(), 10.0);
    }

    #[test]
    fn drawing_cache_is_invalidated_on_drawing_and_view_changes() {
        let mut chart = empty_candlestick_chart(&[], None);
        let baseline = chart.drawings.cache_clear_count();
        chart.handle_drawing(&crate::chart::DrawingMessage::ToggleDrawingsVisibility);
        assert!(chart.drawings.cache_clear_count() > baseline);
        let after_drawing = chart.drawings.cache_clear_count();
        chart.invalidate(None);
        assert!(chart.drawings.cache_clear_count() > after_drawing);
        let after_invalidate = chart.drawings.cache_clear_count();
        chart.set_visual_config(Config::default());
        assert!(chart.drawings.cache_clear_count() > after_invalidate);
        let after_config = chart.drawings.cache_clear_count();
        chart.set_drawings(Vec::new());
        assert!(chart.drawings.cache_clear_count() > after_config);
    }

    #[test]
    fn latest_uncovered_range_starts_from_the_newest_gap() {
        let covered = [
            (UnixMs::new(120), UnixMs::new(140)),
            (UnixMs::new(160), UnixMs::new(180)),
        ];

        assert_eq!(
            subtract_covered_ranges_latest(&covered, UnixMs::new(100), UnixMs::new(200), "TEST",),
            Some((UnixMs::new(180), UnixMs::new(200)))
        );
    }

    #[test]
    fn latest_uncovered_range_moves_back_after_the_tail_is_covered() {
        let covered = [
            (UnixMs::new(120), UnixMs::new(140)),
            (UnixMs::new(160), UnixMs::new(200)),
        ];

        assert_eq!(
            subtract_covered_ranges_latest(&covered, UnixMs::new(100), UnixMs::new(200), "TEST",),
            Some((UnixMs::new(140), UnixMs::new(160)))
        );
    }

    #[test]
    fn latest_uncovered_range_returns_none_when_fully_covered() {
        assert_eq!(
            subtract_covered_ranges_latest(
                &[(UnixMs::new(90), UnixMs::new(210))],
                UnixMs::new(100),
                UnixMs::new(200),
                "TEST",
            ),
            None
        );
    }

    #[test]
    fn short_live_trade_tail_does_not_starve_historical_gap() {
        let covered = [(UnixMs::new(100), UnixMs::new(900))];
        assert_eq!(
            select_trade_fetch_gap(&covered, UnixMs::new(0), UnixMs::new(1_000)),
            Some((UnixMs::new(0), UnixMs::new(100)))
        );
    }

    #[test]
    fn grown_live_trade_tail_is_refreshed_before_history() {
        let covered = [(UnixMs::new(100), UnixMs::new(61_000))];
        assert_eq!(
            select_trade_fetch_gap(&covered, UnixMs::new(0), UnixMs::new(122_000)),
            Some((UnixMs::new(61_000), UnixMs::new(122_000)))
        );
    }

    #[test]
    fn historical_trade_fetch_does_not_chase_open_candle() {
        let candle_open = UnixMs::new(600_000);
        assert_eq!(
            historical_trade_target_to(candle_open, 60_000, UnixMs::new(630_000)),
            candle_open
        );
        assert_eq!(
            historical_trade_target_to(candle_open, 60_000, UnixMs::new(660_000)),
            UnixMs::new(660_000)
        );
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

    #[test]
    fn proxy_zones_do_not_modify_kline_fit_to_visible_autoscale() {
        use exchange::adapter::Exchange;

        let ticker_info = TickerInfo::new(
            exchange::Ticker::new("BTCUSDT", Exchange::BinanceLinear),
            1.0,
            0.001,
            None,
        );
        let klines = [
            Kline::new(
                0,
                100.0,
                102.0,
                99.0,
                101.0,
                exchange::Volume::TotalOnly(Qty::from_f64(1.0)),
                ticker_info.min_ticksize,
            ),
            Kline::new(
                60_000,
                101.0,
                104.0,
                100.0,
                103.0,
                exchange::Volume::TotalOnly(Qty::from_f64(1.0)),
                ticker_info.min_ticksize,
            ),
        ];
        let mut chart = KlineChart::new(
            ViewConfig {
                splits: vec![],
                autoscale: Some(Autoscale::FitToVisible),
            },
            Basis::Time(exchange::Timeframe::M1),
            PriceStep::from(ticker_info.min_ticksize),
            &klines,
            vec![],
            &[],
            ticker_info,
            &KlineChartKind::Candles,
            None,
        );
        chart.chart.bounds = Rectangle::new(Point::ORIGIN, Size::new(800.0, 500.0));
        chart.invalidate(None);
        let before = (
            chart.chart.cell_height,
            chart.chart.base_price_y,
            chart.chart.translation.y,
        );

        chart.gex_proxy_history = vec![proxy_test_point_with_levels(
            0,
            Some(1_000_000.0),
            None,
            Some(0.01),
            None,
            Some(500_000.0),
        )];
        chart.invalidate(None);
        let after = (
            chart.chart.cell_height,
            chart.chart.base_price_y,
            chart.chart.translation.y,
        );
        assert_eq!(before, after);
    }

    #[test]
    fn quantwheel_market_data_progression_does_not_change_gex_history_at_new_candle() {
        let mut chart = empty_candlestick_chart(&[], None);
        let min_tick = chart.chart.ticker_info.min_ticksize;
        let history_before = chart.gex_history.clone();
        let snapshot_before = chart.gex_snapshot.clone();

        for (candle_open, received_at) in [
            (40_800_000, 41_099_000),
            (41_100_000, 41_100_000),
            (41_100_000, 41_101_000),
            (41_100_000, 41_138_000),
        ] {
            let kline = Kline::new(
                candle_open,
                100.0,
                101.0,
                99.0,
                100.5,
                exchange::Volume::TotalOnly(Qty::from_f64(1.0)),
                min_tick,
            );
            chart.update_latest_kline(&kline, UnixMs::new(received_at));
            assert_eq!(chart.latest_market_data_time, UnixMs::new(received_at));
            assert_eq!(chart.gex_history, history_before);
            assert_eq!(chart.gex_snapshot, snapshot_before);
        }
    }
}
