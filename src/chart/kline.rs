use super::{
    Action, Basis, Chart, Interaction, Message, PlotConstants, PlotData, TEXT_SIZE, ViewState,
    indicator,
};
use crate::chart::indicator::kline::KlineIndicatorImpl;
use crate::connector::fetcher::{self, RequestHandler};
use crate::{modal::pane::settings::study, style};
use data::aggr::ticks::TickAggr;
use data::aggr::time::TimeSeries;
use data::chart::indicator::{Indicator, KlineIndicator};
use data::chart::kline::{
    BubbleVolumeSummary, ClusterKind, ClusterScaling, Config, FootprintStudy, FootprintSummary,
    KlineDataPoint, KlineTrades, NPoc, PointOfControl, StabilizedBubbleThreshold,
};
use data::chart::{Autoscale, KlineChartKind, ViewConfig};

use data::config::theme::{composite_color, contrast_ratio, mix_color};
use data::util::abbr_large_numbers;
use exchange::unit::{Price, PriceStep, Qty};
use exchange::{Kline, TickerInfo, Trade, UnixMs};

use iced::task::Handle;
use iced::theme::Palette;
use iced::widget::canvas::{self, Event, Geometry, Path, Stroke};
use iced::{Alignment, Color, Element, Point, Rectangle, Renderer, Size, Theme, Vector, mouse};

use enum_map::EnumMap;
use rustc_hash::FxHashSet;
use std::{cell::RefCell, sync::Arc, time::Instant};

pub use overlay::bubbles::RenderedVolumeBubble;
use overlay::{
    ChartMapping, OverlayViewport, bubbles::volume_bubble_effective_range, gex::GexRenderCache,
};

mod drawing;
mod fetch;
mod overlay;
mod state;
mod tpo;

use fetch::historical_trade_target_to;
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
    raw_trades: Vec<Trade>,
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
        let raw_trades =
            deduplicate_incoming_trades(&[], &raw_trades, "initial", Some(ticker_info));

        match basis {
            Basis::Time(interval) => {
                let timeseries = TimeSeries::<KlineDataPoint>::new(interval, step, klines_raw)
                    .with_trades(&raw_trades);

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

    pub fn kind(&self) -> &KlineChartKind {
        &self.kind
    }

    pub fn raw_trades(&self) -> Vec<Trade> {
        self.raw_trades.clone()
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
                tick_aggr.change_tick_size(new_step, &self.raw_trades);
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
                    self.raw_trades_pruned = false;
                };

                let step = self.chart.tick_size;
                let timeseries = TimeSeries::<KlineDataPoint>::new(interval, step, &[]);
                self.data_source = PlotData::TimeBased(timeseries);
            }
            Basis::Tick(tick_count) => {
                let trades = if matches!(previous_basis, Basis::Tick(_)) {
                    &self.raw_trades
                } else {
                    self.raw_trades.clear();
                    self.raw_trades_pruned = false;
                    &vec![]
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

impl canvas::Program<Message> for KlineChart {
    type State = drawing::CanvasState;

    fn update(
        &self,
        interaction: &mut drawing::CanvasState,
        event: &Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Message>> {
        self.drawing_canvas_update(interaction, event, bounds, cursor)
    }

    fn draw(
        &self,
        interaction: &drawing::CanvasState,
        renderer: &Renderer,
        theme: &Theme,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let chart = self.state();

        if chart.bounds.width == 0.0 {
            return vec![];
        }

        let bounds_size = bounds.size();
        let palette = theme.palette();

        let klines = chart.cache.main.draw(renderer, bounds_size, |frame| {
            let center = Vector::new(bounds.width / 2.0, bounds.height / 2.0);

            frame.translate(center);
            frame.scale(chart.scaling);
            frame.translate(chart.translation);

            let region = chart.visible_region(frame.size());
            let (earliest, latest) = chart.interval_range(&region);

            let price_to_y = |price| chart.price_to_y(price);
            let interval_to_x = |interval| chart.interval_to_x(interval);

            match &self.kind {
                KlineChartKind::Footprint {
                    clusters,
                    scaling,
                    studies,
                } => {
                    let (highest, lowest) = chart.price_range(&region);

                    let max_cluster_qty = self.calc_qty_scales(
                        earliest,
                        latest,
                        highest,
                        lowest,
                        chart.tick_size,
                        *clusters,
                    );

                    let candle_width = 0.1 * chart.cell_width;
                    let content_spacing = ContentGaps::from_view(candle_width, chart.scaling);

                    let imbalance = studies.iter().find_map(|study| {
                        if let FootprintStudy::Imbalance {
                            threshold,
                            color_scale,
                            ignore_zeros,
                        } = study
                        {
                            Some((*threshold, *color_scale, *ignore_zeros))
                        } else {
                            None
                        }
                    });

                    let cell_layout = FootprintCellLayout {
                        cell_w: chart.cell_width,
                        cell_h: chart.cell_height,
                        candle_w: candle_width,
                        pal: palette,
                        cluster: *clusters,
                        gaps: content_spacing,
                    };

                    let text_size = cell_layout.text_size(chart.scaling);
                    let show_text = cell_layout.should_show_text(chart.scaling);

                    draw_all_npocs(
                        &self.data_source,
                        frame,
                        price_to_y,
                        interval_to_x,
                        &cell_layout,
                        studies,
                        earliest,
                        latest,
                        imbalance.is_some(),
                    );

                    render_data_source(
                        &self.data_source,
                        frame,
                        earliest,
                        latest,
                        interval_to_x,
                        |frame, x_position, kline, trades, _summary| {
                            let individual_max = trades.max_cluster_qty_all(cell_layout.cluster);
                            let cluster_scaling =
                                scaling.effective_qty(max_cluster_qty, individual_max);

                            draw_clusters(
                                frame,
                                price_to_y,
                                x_position,
                                &cell_layout,
                                chart.scaling,
                                cluster_scaling,
                                text_size,
                                self.tick_size(),
                                show_text,
                                self.visual_config.show_footprint_summary,
                                imbalance,
                                kline,
                                trades,
                            );
                        },
                    );
                }
                KlineChartKind::Candles => {
                    let candle_width = chart.cell_width * 0.8;
                    let svp = self.visual_config.session_volume_profile;
                    let chart_interval_ms = match chart.basis {
                        Basis::Time(interval) => interval.to_milliseconds(),
                        Basis::Tick(_) => 60_000,
                    };
                    let proxy_asset =
                        exchange::options::resolve_options_underlying(chart.ticker_info.ticker);
                    let (visible_high, visible_low) = chart.price_range(&region);
                    let mapping = ChartMapping::new(interval_to_x, price_to_y);
                    let gex_levels = self.visual_config.gex_levels();
                    let gex_render = overlay::gex::GexRenderContext {
                        mapping,
                        viewport: OverlayViewport::new(region, chart.scaling),
                        history: &self.gex_history,
                        proxy_history: &self.gex_proxy_history,
                        freshness: self.gex_freshness,
                        render_cache: &self.gex_render_cache,
                        config: &gex_levels,
                        visible_latest_time: latest,
                        latest_candle_time: chart.latest_x,
                        latest_market_data_time: self.latest_market_data_time.as_u64(),
                        bucket_ms: chart_interval_ms,
                        proxy_asset,
                        visible_low: visible_low.to_f64(),
                        visible_high: visible_high.to_f64(),
                        palette,
                    };
                    let profile_ctx = overlay::session_profile::SessionProfileRenderContext::new(
                        mapping,
                        chart.cell_height,
                        palette,
                    );
                    if self.indicator_enabled(KlineIndicator::GexLevels)
                        && (self.gex_snapshot.is_some() || !self.gex_proxy_history.is_empty())
                    {
                        overlay::gex::draw_gex_overlay_background(frame, &gex_render);
                    }
                    if self.indicator_enabled(KlineIndicator::Tpo) {
                        self::tpo::draw(
                            &self.data_source,
                            frame,
                            earliest,
                            latest,
                            interval_to_x,
                            price_to_y,
                            chart.tick_size,
                            chart.scaling,
                            &self.visual_config.tpo,
                            palette,
                        );
                    }
                    if self.indicator_enabled(KlineIndicator::SessionVolumeProfile) {
                        overlay::session_profile::draw_session_volume_profiles(
                            &self.data_source,
                            frame,
                            earliest,
                            latest,
                            &profile_ctx,
                            chart.tick_size,
                            &svp,
                        );
                    }
                    for (from, to, config) in self.fixed_volume_profiles() {
                        if self.fixed_volume_profile_ready(from, to) {
                            overlay::session_profile::draw_fixed_range_volume_profile(
                                &self.data_source,
                                frame,
                                from,
                                to,
                                &profile_ctx,
                                chart.tick_size,
                                &config,
                            );
                        } else {
                            overlay::session_profile::draw_partial_fixed_range_volume_profile(
                                &self.data_source,
                                frame,
                                from,
                                to,
                                &profile_ctx,
                                chart.tick_size,
                                &config,
                            );
                        }
                    }
                    if self.indicator_enabled(KlineIndicator::Vwap) {
                        overlay::vwap::draw_vwap_overlay(
                            &self.data_source,
                            frame,
                            earliest,
                            latest,
                            &mapping,
                            &self.visual_config.vwap,
                            palette,
                        );
                    }
                    let volume_bubbles = self.visual_config.volume_bubbles;
                    let bubbles_enabled = volume_bubbles.enabled
                        && self.indicator_enabled(KlineIndicator::VolumeBubbles);
                    if !bubbles_enabled {
                        self.rendered_volume_bubbles.borrow_mut().clear();
                    }
                    let volume_bubble_range = bubbles_enabled
                        .then(|| match &self.data_source {
                            PlotData::TimeBased(timeseries) => {
                                timeseries.latest_timestamp().and_then(|latest| {
                                    volume_bubble_effective_range(
                                        latest,
                                        timeseries.interval.to_milliseconds(),
                                        UnixMs::now(),
                                        &volume_bubbles,
                                    )
                                })
                            }
                            PlotData::TickBased(_) => None,
                        })
                        .flatten();
                    render_data_source(
                        &self.data_source,
                        frame,
                        earliest,
                        latest,
                        interval_to_x,
                        |frame, x_position, kline, _trades, _summary| {
                            draw_candle_dp(
                                frame,
                                price_to_y,
                                candle_width,
                                palette,
                                x_position,
                                kline,
                            );
                        },
                    );
                    if self.indicator_enabled(KlineIndicator::GexLevels)
                        && !self.gex_proxy_history.is_empty()
                    {
                        overlay::gex::draw_gex_proxy_zone_cores(frame, &gex_render);
                    }
                    if bubbles_enabled && let Some((bubble_from, bubble_to)) = volume_bubble_range {
                        let bubble_ctx = overlay::bubbles::VolumeBubbleRenderContext {
                            mapping,
                            viewport: OverlayViewport::new(region, chart.scaling),
                            palette,
                            config: &volume_bubbles,
                            price_step: chart.tick_size,
                            candle_width: chart.cell_width,
                            stabilized_threshold: &self.stabilized_bubble_threshold,
                            now: UnixMs::now(),
                        };
                        let bubbles = overlay::bubbles::build_rendered_volume_bubbles(
                            &self.data_source,
                            earliest.max(bubble_from.as_u64()),
                            latest.min(bubble_to.as_u64()),
                            &bubble_ctx,
                        );
                        overlay::bubbles::draw_rendered_volume_bubbles(
                            frame,
                            &bubbles,
                            &bubble_ctx,
                        );
                        *self.rendered_volume_bubbles.borrow_mut() = bubbles;
                    }
                    if self.indicator_enabled(KlineIndicator::GexLevels)
                        && let Some(snapshot) = &self.gex_snapshot
                    {
                        overlay::gex::draw_gex_overlay_foreground(frame, &gex_render, snapshot);
                    }
                }
            }

            chart.draw_last_price_line(frame, palette, region);
        });

        let crosshair = chart.cache.crosshair.draw(renderer, bounds_size, |frame| {
            let visible_region = chart.visible_region(bounds_size);
            let visible_range = chart.interval_range(&visible_region);

            if let Some(cursor_position) = cursor.position_in(bounds) {
                let (_, rounded_aggregation) = chart.draw_crosshair(
                    frame,
                    theme,
                    bounds_size,
                    cursor_position,
                    &interaction.navigation,
                );
                let gex_config = self.visual_config.gex_levels();
                let gex_tooltip = overlay::gex::GexTooltipContext {
                    chart,
                    history: &self.gex_history,
                    proxy_history: &self.gex_proxy_history,
                    render_cache: &self.gex_render_cache,
                    config: &gex_config,
                    latest_market_data_time: self.latest_market_data_time,
                    cursor: cursor_position,
                    bounds: bounds_size,
                    palette,
                };
                let bubble_hover = overlay::bubbles::VolumeBubbleHoverContext {
                    viewport: OverlayViewport::new(
                        Rectangle::new(Point::ORIGIN, bounds_size),
                        chart.scaling,
                    ),
                    translation: chart.translation,
                    palette,
                    ticker_info: &chart.ticker_info,
                    config: &self.visual_config.volume_bubbles,
                    cursor: cursor_position,
                    bounds: bounds_size,
                };
                let bubbles = self.rendered_volume_bubbles.borrow();
                if let Some(bubble) =
                    overlay::bubbles::hit_test_volume_bubbles(&bubbles, &bubble_hover)
                {
                    overlay::bubbles::draw_hovered_volume_bubble(frame, bubble, &bubble_hover);
                    overlay::bubbles::draw_volume_bubble_tooltip(frame, bubble, &bubble_hover);
                } else if gex_config.show_hover_tooltip
                    && self.indicator_enabled(KlineIndicator::GexLevels)
                    && overlay::gex::draw_gex_hover_tooltip(frame, &gex_tooltip)
                {
                } else {
                    draw_crosshair_tooltip(
                        &self.data_source,
                        &chart.ticker_info,
                        frame,
                        palette,
                        chart.basis,
                        Some(rounded_aggregation),
                        visible_range,
                    );
                }
            } else if self.visual_config.data_labels_always_visible {
                draw_crosshair_tooltip(
                    &self.data_source,
                    &chart.ticker_info,
                    frame,
                    palette,
                    chart.basis,
                    None,
                    visible_range,
                );
            }
        });

        let drawings = self.draw_drawings(renderer, theme, bounds);
        vec![klines, crosshair, drawings]
    }

    fn mouse_interaction(
        &self,
        interaction: &drawing::CanvasState,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> mouse::Interaction {
        match &interaction.navigation {
            Interaction::Panning { .. } => mouse::Interaction::Grabbing,
            Interaction::Zoomin { .. } => mouse::Interaction::ZoomIn,
            Interaction::None | Interaction::Ruler { .. } => {
                if cursor.is_over(bounds) {
                    if self.drawings.active_tool != data::chart::kline::drawing::DrawingTool::Select
                    {
                        mouse::Interaction::Pointer
                    } else if self.drawings.selected.is_some() {
                        mouse::Interaction::default()
                    } else {
                        mouse::Interaction::Crosshair
                    }
                } else {
                    mouse::Interaction::default()
                }
            }
        }
    }
}

fn draw_footprint_kline(
    frame: &mut canvas::Frame,
    price_to_y: impl Fn(Price) -> f32,
    x_position: f32,
    candle_width: f32,
    kline: &Kline,
    palette: &Palette,
) {
    let y_open = price_to_y(kline.open);
    let y_high = price_to_y(kline.high);
    let y_low = price_to_y(kline.low);
    let y_close = price_to_y(kline.close);

    let body_color = if kline.close >= kline.open {
        palette.success.weak.color
    } else {
        palette.danger.weak.color
    };
    frame.fill_rectangle(
        Point::new(x_position - (candle_width / 8.0), y_open.min(y_close)),
        Size::new(candle_width / 4.0, (y_open - y_close).abs()),
        body_color,
    );

    let wick_color = if kline.close >= kline.open {
        palette.success.weak.color
    } else {
        palette.danger.weak.color
    };
    let marker_line = Stroke::with_color(
        Stroke {
            width: 1.0,
            ..Default::default()
        },
        wick_color.scale_alpha(0.6),
    );
    frame.stroke(
        &Path::line(
            Point::new(x_position, y_high),
            Point::new(x_position, y_low),
        ),
        marker_line,
    );
}

fn draw_candle_dp(
    frame: &mut canvas::Frame,
    price_to_y: impl Fn(Price) -> f32,
    candle_width: f32,
    palette: &Palette,
    x_position: f32,
    kline: &Kline,
) {
    let y_open = price_to_y(kline.open);
    let y_high = price_to_y(kline.high);
    let y_low = price_to_y(kline.low);
    let y_close = price_to_y(kline.close);

    let body_color = if kline.close >= kline.open {
        palette.success.base.color
    } else {
        palette.danger.base.color
    };
    frame.fill_rectangle(
        Point::new(x_position - (candle_width / 2.0), y_open.min(y_close)),
        Size::new(candle_width, (y_open - y_close).abs()),
        body_color,
    );

    let wick_color = if kline.close >= kline.open {
        palette.success.base.color
    } else {
        palette.danger.base.color
    };
    frame.fill_rectangle(
        Point::new(x_position - (candle_width / 8.0), y_high),
        Size::new(candle_width / 4.0, (y_high - y_low).abs()),
        wick_color,
    );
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

fn render_data_source<F>(
    data_source: &PlotData<KlineDataPoint>,
    frame: &mut canvas::Frame,
    earliest: u64,
    latest: u64,
    interval_to_x: impl Fn(u64) -> f32,
    draw_fn: F,
) where
    F: Fn(&mut canvas::Frame, f32, &Kline, &KlineTrades, &BubbleVolumeSummary),
{
    match data_source {
        PlotData::TickBased(tick_aggr) => {
            let earliest = earliest as usize;
            let latest = latest as usize;

            tick_aggr
                .datapoints
                .iter()
                .rev()
                .enumerate()
                .filter(|(index, _)| *index <= latest && *index >= earliest)
                .for_each(|(index, tick_aggr)| {
                    let x_position = interval_to_x(index as u64);

                    draw_fn(
                        frame,
                        x_position,
                        &tick_aggr.kline,
                        &tick_aggr.footprint,
                        &BubbleVolumeSummary::default(),
                    );
                });
        }
        PlotData::TimeBased(timeseries) => {
            if latest < earliest {
                return;
            }

            timeseries
                .datapoints
                .range(UnixMs::new(earliest)..=UnixMs::new(latest))
                .for_each(|(timestamp, dp)| {
                    let x_position = interval_to_x(timestamp.as_u64());

                    draw_fn(
                        frame,
                        x_position,
                        &dp.kline,
                        &dp.footprint,
                        &dp.bubble_summary,
                    );
                });
        }
    }
}

fn draw_all_npocs(
    data_source: &PlotData<KlineDataPoint>,
    frame: &mut canvas::Frame,
    price_to_y: impl Fn(Price) -> f32,
    interval_to_x: impl Fn(u64) -> f32,
    layout: &FootprintCellLayout<'_>,
    studies: &[FootprintStudy],
    visible_earliest: u64,
    visible_latest: u64,
    imb_study_on: bool,
) {
    let Some(lookback) = studies.iter().find_map(|study| {
        if let FootprintStudy::NPoC { lookback } = study {
            Some(*lookback)
        } else {
            None
        }
    }) else {
        return;
    };

    let (filled_color, naked_color) = (
        layout.pal.background.strong.color,
        if layout.pal.is_dark {
            layout.pal.warning.weak.color.scale_alpha(0.5)
        } else {
            layout.pal.warning.strong.color
        },
    );

    let line_height = layout.cell_h.min(1.0);

    let bar_width_factor: f32 = 0.9;
    let inset = (layout.cell_w * (1.0 - bar_width_factor)) / 2.0;

    let candle_lane_factor: f32 = match layout.cluster {
        ClusterKind::VolumeProfile | ClusterKind::DeltaProfile => 0.25,
        ClusterKind::BidAsk | ClusterKind::Table => 1.0,
    };

    let start_x_for = |cell_center_x: f32| -> f32 {
        match layout.cluster {
            ClusterKind::Table => cell_center_x + (layout.cell_w / 2.0) - inset,
            ClusterKind::BidAsk => {
                cell_center_x + (layout.candle_w / 2.0) + layout.gaps.candle_to_cluster
            }
            ClusterKind::VolumeProfile | ClusterKind::DeltaProfile => {
                let content_left = (cell_center_x - (layout.cell_w / 2.0)) + inset;
                let candle_lane_left = content_left
                    + if imb_study_on {
                        layout.candle_w + layout.gaps.marker_to_candle
                    } else {
                        0.0
                    };
                candle_lane_left
                    + layout.candle_w * candle_lane_factor
                    + layout.gaps.candle_to_cluster
            }
        }
    };

    let wick_x_for = |cell_center_x: f32| -> f32 {
        match layout.cluster {
            ClusterKind::BidAsk | ClusterKind::Table => cell_center_x,
            ClusterKind::VolumeProfile | ClusterKind::DeltaProfile => {
                let content_left = (cell_center_x - (layout.cell_w / 2.0)) + inset;
                let candle_lane_left = content_left
                    + if imb_study_on {
                        layout.candle_w + layout.gaps.marker_to_candle
                    } else {
                        0.0
                    };
                candle_lane_left + (layout.candle_w * candle_lane_factor) / 2.0
                    - (layout.gaps.candle_to_cluster * 0.5)
            }
        }
    };

    let end_x_for = |cell_center_x: f32| -> f32 {
        match layout.cluster {
            ClusterKind::Table => {
                let content_left = cell_center_x - (layout.cell_w / 2.0) + inset;
                let content_right = cell_center_x + (layout.cell_w / 2.0) - inset;
                let table_layout = TableLayout::new(
                    content_left,
                    content_right,
                    layout.candle_w,
                    layout.gaps,
                    imb_study_on,
                );
                table_layout.table_left
            }
            ClusterKind::BidAsk => {
                cell_center_x - (layout.candle_w / 2.0) - layout.gaps.candle_to_cluster
            }
            ClusterKind::VolumeProfile | ClusterKind::DeltaProfile => wick_x_for(cell_center_x),
        }
    };

    let rightmost_cell_center_x = {
        let earliest_x = interval_to_x(visible_earliest);
        let latest_x = interval_to_x(visible_latest);
        if earliest_x > latest_x {
            earliest_x
        } else {
            latest_x
        }
    };

    let mut draw_the_line = |interval: u64, poc: &PointOfControl| {
        let start_x = start_x_for(interval_to_x(interval));

        let (line_width, color) = match poc.status {
            NPoc::Naked => {
                let end_x = end_x_for(rightmost_cell_center_x);
                let line_width = end_x - start_x;
                if line_width.abs() <= layout.cell_w {
                    return;
                }
                (line_width, naked_color)
            }
            NPoc::Filled { at } => {
                let end_x = end_x_for(interval_to_x(at));
                let line_width = end_x - start_x;
                if line_width.abs() <= layout.cell_w {
                    return;
                }
                (line_width, filled_color)
            }
            _ => return,
        };

        frame.fill_rectangle(
            Point::new(start_x, price_to_y(poc.price) - line_height / 2.0),
            Size::new(line_width, line_height),
            color,
        );
    };

    match data_source {
        PlotData::TickBased(tick_aggr) => {
            tick_aggr
                .datapoints
                .iter()
                .rev()
                .enumerate()
                .take(lookback)
                .filter_map(|(index, dp)| dp.footprint.poc.as_ref().map(|poc| (index as u64, poc)))
                .for_each(|(interval, poc)| draw_the_line(interval, poc));
        }
        PlotData::TimeBased(timeseries) => {
            timeseries
                .datapoints
                .iter()
                .rev()
                .take(lookback)
                .filter_map(|(timestamp, dp)| {
                    dp.footprint
                        .poc
                        .as_ref()
                        .map(|poc| (timestamp.as_u64(), poc))
                })
                .for_each(|(interval, poc)| draw_the_line(interval, poc));
        }
    }
}

fn draw_clusters(
    frame: &mut canvas::Frame,
    price_to_y: impl Fn(Price) -> f32,
    x_position: f32,
    layout: &FootprintCellLayout<'_>,
    scaling: f32,
    max_cluster_qty: f64,
    text_size: f32,
    step: PriceStep,
    show_text: bool,
    show_summary: bool,
    imbalance: Option<(usize, Option<usize>, bool)>,
    kline: &Kline,
    footprint: &KlineTrades,
) {
    let text_color = layout.pal.background.weakest.text;

    let bar_width_factor: f32 = 0.9;
    let inset = (layout.cell_w * (1.0 - bar_width_factor)) / 2.0;

    let cell_left = x_position - (layout.cell_w / 2.0);
    let content_left = cell_left + inset;
    let content_right = x_position + (layout.cell_w / 2.0) - inset;

    let mut table_layout: Option<TableLayout> = None;

    match layout.cluster {
        ClusterKind::VolumeProfile | ClusterKind::DeltaProfile => {
            let area = ProfileArea::new(
                content_left,
                content_right,
                layout.candle_w,
                layout.gaps,
                imbalance.is_some(),
            );
            let bar_alpha = if show_text { 0.25 } else { 1.0 };

            for (price, group) in &footprint.trades {
                let buy_qty = group.buy_qty.to_f64();
                let sell_qty = group.sell_qty.to_f64();
                let y = price_to_y(*price);

                match layout.cluster {
                    ClusterKind::VolumeProfile => {
                        super::draw_volume_bar(
                            frame,
                            area.bars_left,
                            y,
                            buy_qty,
                            sell_qty,
                            max_cluster_qty,
                            area.bars_width,
                            layout.cell_h,
                            layout.pal.success.base.color,
                            layout.pal.danger.base.color,
                            bar_alpha,
                            true,
                        );

                        if show_text {
                            draw_cluster_text(
                                frame,
                                &abbr_large_numbers(f64::from(group.total_qty())),
                                Point::new(area.bars_left, y),
                                text_size,
                                text_color,
                                Alignment::Start,
                                Alignment::Center,
                            );
                        }
                    }
                    ClusterKind::DeltaProfile => {
                        let delta = group.delta_qty().to_f64();
                        if show_text {
                            draw_cluster_text(
                                frame,
                                &abbr_large_numbers(delta),
                                Point::new(area.bars_left, y),
                                text_size,
                                text_color,
                                Alignment::Start,
                                Alignment::Center,
                            );
                        }

                        let bar_width = (delta.abs() / max_cluster_qty) as f32 * area.bars_width;
                        if bar_width > 0.0 {
                            let color = if delta >= 0.0 {
                                layout.pal.success.base.color.scale_alpha(bar_alpha)
                            } else {
                                layout.pal.danger.base.color.scale_alpha(bar_alpha)
                            };
                            frame.fill_rectangle(
                                Point::new(area.bars_left, y - (layout.cell_h / 2.0)),
                                Size::new(bar_width, layout.cell_h),
                                color,
                            );
                        }
                    }
                    _ => {}
                }

                if let Some((threshold, color_scale, ignore_zeros)) = imbalance {
                    let higher_price = price.add_steps(1, step);

                    let rect_w = ((area.imb_marker_width - 1.0) / 2.0).max(1.0);
                    let buyside_x = area.imb_marker_left + area.imb_marker_width - rect_w;
                    let sellside_x =
                        area.imb_marker_left + area.imb_marker_width - (2.0 * rect_w) - 1.0;

                    draw_imbalance_markers(
                        frame,
                        &price_to_y,
                        footprint,
                        *price,
                        sell_qty,
                        higher_price,
                        threshold,
                        color_scale,
                        ignore_zeros,
                        layout.cell_h,
                        layout.pal,
                        buyside_x,
                        sellside_x,
                        rect_w,
                    );
                }
            }

            draw_footprint_kline(
                frame,
                &price_to_y,
                area.candle_center_x,
                layout.candle_w,
                kline,
                layout.pal,
            );
        }
        ClusterKind::Table => {
            let tl = TableLayout::new(
                content_left,
                content_right,
                layout.candle_w,
                layout.gaps,
                imbalance.is_some(),
            );
            let area = TableArea::new(frame, &price_to_y, &tl, layout.candle_w, kline, layout.pal);
            table_layout = Some(tl);
            let table_width = area.width();
            let half_width = table_width / 2.0;
            let cell_border = 1.0;
            let grid_color = layout.pal.background.weakest.text.scale_alpha(0.32);
            for (price, group) in &footprint.trades {
                let buy_qty = group.buy_qty.to_f64();
                let sell_qty = group.sell_qty.to_f64();
                let y = price_to_y(*price);
                let row_top = y - (layout.cell_h / 2.0);

                frame.fill_rectangle(
                    Point::new(area.table_left, row_top),
                    Size::new(half_width, layout.cell_h),
                    ImbalanceSide::Sell.volume_bg_color(sell_qty, max_cluster_qty, layout.pal),
                );
                frame.fill_rectangle(
                    Point::new(area.table_left + half_width, row_top),
                    Size::new(half_width, layout.cell_h),
                    ImbalanceSide::Buy.volume_bg_color(buy_qty, max_cluster_qty, layout.pal),
                );
                let sell_text_color = ImbalanceSide::Sell.volume_text_color(
                    sell_qty,
                    max_cluster_qty,
                    text_color,
                    layout.pal,
                );
                let buy_text_color = ImbalanceSide::Buy.volume_text_color(
                    buy_qty,
                    max_cluster_qty,
                    text_color,
                    layout.pal,
                );

                if let Some((threshold, color_scale, ignore_zeros)) = imbalance {
                    if let Some(alpha) = ImbalanceSide::Sell.color_alpha(
                        footprint,
                        *price,
                        sell_qty,
                        step,
                        threshold,
                        color_scale,
                        ignore_zeros,
                    ) {
                        ImbalanceSide::Sell.draw_table_marker(
                            frame,
                            layout.pal,
                            alpha,
                            sell_qty,
                            max_cluster_qty,
                            Rectangle::new(
                                Point::new(area.table_left, row_top),
                                Size::new(half_width, layout.cell_h),
                            ),
                        );
                    }

                    if let Some(alpha) = ImbalanceSide::Buy.color_alpha(
                        footprint,
                        *price,
                        buy_qty,
                        step,
                        threshold,
                        color_scale,
                        ignore_zeros,
                    ) {
                        ImbalanceSide::Buy.draw_table_marker(
                            frame,
                            layout.pal,
                            alpha,
                            buy_qty,
                            max_cluster_qty,
                            Rectangle::new(
                                Point::new(area.table_left + half_width, row_top),
                                Size::new(half_width, layout.cell_h),
                            ),
                        );
                    }
                }

                frame.fill_rectangle(
                    Point::new(area.table_left, row_top),
                    Size::new(table_width, cell_border),
                    grid_color,
                );
                frame.fill_rectangle(
                    Point::new(area.table_left, row_top + layout.cell_h - cell_border),
                    Size::new(table_width, cell_border),
                    grid_color,
                );
                frame.fill_rectangle(
                    Point::new(area.table_left, row_top),
                    Size::new(cell_border, layout.cell_h),
                    grid_color,
                );
                frame.fill_rectangle(
                    Point::new(area.table_left + half_width, row_top),
                    Size::new(cell_border, layout.cell_h),
                    grid_color,
                );
                frame.fill_rectangle(
                    Point::new(area.table_right - cell_border, row_top),
                    Size::new(cell_border, layout.cell_h),
                    grid_color,
                );

                if show_text {
                    draw_cluster_text(
                        frame,
                        &abbr_large_numbers(sell_qty),
                        Point::new(area.table_left + half_width - 3.0, y),
                        text_size,
                        sell_text_color,
                        Alignment::End,
                        Alignment::Center,
                    );
                    draw_cluster_text(
                        frame,
                        &abbr_large_numbers(buy_qty),
                        Point::new(area.table_left + half_width + 3.0, y),
                        text_size,
                        buy_text_color,
                        Alignment::Start,
                        Alignment::Center,
                    );
                }
            }
        }
        ClusterKind::BidAsk => {
            let area = BidAskArea::new(
                x_position,
                content_left,
                content_right,
                layout.candle_w,
                layout.gaps,
            );

            let bar_alpha = if show_text { 0.25 } else { 1.0 };

            let imb_marker_reserve = if imbalance.is_some() {
                ((area.imb_marker_width - 1.0) / 2.0).max(1.0)
            } else {
                0.0
            };

            let right_max_x =
                area.bid_area_right - imb_marker_reserve - (2.0 * layout.gaps.marker_to_bars);
            let right_area_width = (right_max_x - area.bid_area_left).max(0.0);

            let left_min_x =
                area.ask_area_left + imb_marker_reserve + (2.0 * layout.gaps.marker_to_bars);
            let left_area_width = (area.ask_area_right - left_min_x).max(0.0);

            for (price, group) in &footprint.trades {
                let buy_qty = group.buy_qty.to_f64();
                let sell_qty = group.sell_qty.to_f64();
                let y = price_to_y(*price);

                if buy_qty > 0.0 && right_area_width > 0.0 {
                    if show_text {
                        draw_cluster_text(
                            frame,
                            &abbr_large_numbers(buy_qty),
                            Point::new(area.bid_area_left, y),
                            text_size,
                            text_color,
                            Alignment::Start,
                            Alignment::Center,
                        );
                    }

                    let bar_width = (buy_qty / max_cluster_qty) as f32 * right_area_width;
                    if bar_width > 0.0 {
                        frame.fill_rectangle(
                            Point::new(area.bid_area_left, y - (layout.cell_h / 2.0)),
                            Size::new(bar_width, layout.cell_h),
                            layout.pal.success.base.color.scale_alpha(bar_alpha),
                        );
                    }
                }
                if sell_qty > 0.0 && left_area_width > 0.0 {
                    if show_text {
                        draw_cluster_text(
                            frame,
                            &abbr_large_numbers(sell_qty),
                            Point::new(area.ask_area_right, y),
                            text_size,
                            text_color,
                            Alignment::End,
                            Alignment::Center,
                        );
                    }

                    let bar_width = (sell_qty / max_cluster_qty) as f32 * left_area_width;
                    if bar_width > 0.0 {
                        frame.fill_rectangle(
                            Point::new(area.ask_area_right, y - (layout.cell_h / 2.0)),
                            Size::new(-bar_width, layout.cell_h),
                            layout.pal.danger.base.color.scale_alpha(bar_alpha),
                        );
                    }
                }

                if let Some((threshold, color_scale, ignore_zeros)) = imbalance
                    && area.imb_marker_width > 0.0
                {
                    let higher_price = price.add_steps(1, step);

                    let rect_width = ((area.imb_marker_width - 1.0) / 2.0).max(1.0);

                    let buyside_x = area.bid_area_right - rect_width - layout.gaps.marker_to_bars;
                    let sellside_x = area.ask_area_left + layout.gaps.marker_to_bars;

                    draw_imbalance_markers(
                        frame,
                        &price_to_y,
                        footprint,
                        *price,
                        sell_qty,
                        higher_price,
                        threshold,
                        color_scale,
                        ignore_zeros,
                        layout.cell_h,
                        layout.pal,
                        buyside_x,
                        sellside_x,
                        rect_width,
                    );
                }
            }

            draw_footprint_kline(
                frame,
                &price_to_y,
                area.candle_center_x,
                layout.candle_w,
                kline,
                layout.pal,
            );
        }
    }

    if show_summary {
        let Some(summary) = FootprintSummary::from_trades(footprint) else {
            return;
        };

        let summary_layout = FootprintSummaryLayout::new(layout.cell_h, scaling);

        let summary_x = match layout.cluster {
            ClusterKind::Table => {
                let tl = table_layout
                    .as_ref()
                    .expect("TableLayout must be set for Table cluster");
                (tl.table_left + tl.table_right) / 2.0
            }
            _ => x_position,
        };

        let lowest_trade_price = footprint.trades.keys().min();

        let summary_y = match lowest_trade_price {
            Some(p) => price_to_y(*p) + layout.cell_h / 2.0 + summary_layout.gap,
            None => price_to_y(kline.low) + layout.cell_h / 2.0 + summary_layout.gap,
        };

        draw_cluster_text(
            frame,
            &format!("V: {}", abbr_large_numbers(summary.total.to_f64())),
            Point::new(summary_x, summary_y),
            summary_layout.text_size,
            layout.pal.background.weakest.text,
            Alignment::Center,
            Alignment::Start,
        );

        let delta_color = if summary.delta >= Qty::ZERO {
            layout.pal.success.base.color
        } else {
            layout.pal.danger.base.color
        };

        draw_cluster_text(
            frame,
            &format!("Δ: {}", abbr_large_numbers(summary.delta.to_f64())),
            Point::new(
                summary_x,
                summary_y + summary_layout.text_size + summary_layout.line_gap,
            ),
            summary_layout.text_size,
            delta_color,
            Alignment::Center,
            Alignment::Start,
        );
    }
}

fn draw_imbalance_markers(
    frame: &mut canvas::Frame,
    price_to_y: &impl Fn(Price) -> f32,
    footprint: &KlineTrades,
    price: Price,
    sell_qty: f64,
    higher_price: Price,
    threshold: usize,
    color_scale: Option<usize>,
    ignore_zeros: bool,
    cell_height: f32,
    palette: &Palette,
    buyside_x: f32,
    sellside_x: f32,
    rect_width: f32,
) {
    if ignore_zeros && sell_qty <= 0.0 {
        return;
    }

    if let Some(group) = footprint.trades.get(&higher_price) {
        let diagonal_buy_qty = group.buy_qty.to_f64();

        if ignore_zeros && diagonal_buy_qty <= 0.0 {
            return;
        }

        let rect_height = cell_height / 2.0;

        let alpha_from_ratio = |ratio: f64| -> f32 {
            if let Some(scale) = color_scale {
                let divisor = (scale as f64 / 10.0) - 1.0;
                (0.2 + 0.8 * ((ratio - 1.0) / divisor).min(1.0)).min(1.0) as f32
            } else {
                1.0
            }
        };

        if diagonal_buy_qty >= sell_qty {
            let required_qty = sell_qty * (100 + threshold) as f64 / 100.0;
            if diagonal_buy_qty > required_qty {
                let ratio = diagonal_buy_qty / required_qty;
                let alpha = alpha_from_ratio(ratio);

                let y = price_to_y(higher_price);
                frame.fill_rectangle(
                    Point::new(buyside_x, y - (rect_height / 2.0)),
                    Size::new(rect_width, rect_height),
                    ImbalanceSide::Buy.marker_bg_color(palette, alpha),
                );
            }
        } else {
            let required_qty = diagonal_buy_qty * (100 + threshold) as f64 / 100.0;
            if sell_qty > required_qty {
                let ratio = sell_qty / required_qty;
                let alpha = alpha_from_ratio(ratio);

                let y = price_to_y(price);
                frame.fill_rectangle(
                    Point::new(sellside_x, y - (rect_height / 2.0)),
                    Size::new(rect_width, rect_height),
                    ImbalanceSide::Sell.marker_bg_color(palette, alpha),
                );
            }
        }
    }
}

fn draw_cluster_text(
    frame: &mut canvas::Frame,
    text: &str,
    position: Point,
    text_size: f32,
    color: iced::Color,
    align_x: Alignment,
    align_y: Alignment,
) {
    frame.fill_text(canvas::Text {
        content: text.to_string(),
        position,
        size: iced::Pixels(text_size),
        color,
        align_x: align_x.into(),
        align_y: align_y.into(),
        font: style::AZERET_MONO,
        ..canvas::Text::default()
    });
}

fn draw_crosshair_tooltip(
    data: &PlotData<KlineDataPoint>,
    ticker_info: &TickerInfo,
    frame: &mut canvas::Frame,
    palette: &Palette,
    basis: Basis,
    at_interval: Option<u64>,
    visible_range: (u64, u64),
) {
    let (visible_earliest, visible_latest) = visible_range;

    let kline_opt = match (data, at_interval) {
        (PlotData::TimeBased(timeseries), Some(at_interval)) => {
            let in_visible = at_interval >= visible_earliest && at_interval <= visible_latest;

            timeseries
                .datapoints
                .get(&UnixMs::new(at_interval))
                .map(|dp| &dp.kline)
                .or_else(|| {
                    if in_visible {
                        let search_end = at_interval.min(visible_latest);
                        timeseries
                            .datapoints
                            .range(UnixMs::new(visible_earliest)..=UnixMs::new(search_end))
                            .next_back()
                            .map(|(_, dp)| &dp.kline)
                    } else {
                        None
                    }
                })
                .or_else(|| {
                    let right_of_latest = match basis {
                        Basis::Time(_) => at_interval > visible_latest,
                        Basis::Tick(_) => at_interval < visible_earliest,
                    };

                    if right_of_latest {
                        timeseries
                            .datapoints
                            .range(UnixMs::new(visible_earliest)..=UnixMs::new(visible_latest))
                            .next_back()
                            .map(|(_, dp)| &dp.kline)
                    } else {
                        None
                    }
                })
                .or_else(|| {
                    let (last_time, dp) = timeseries.datapoints.last_key_value()?;
                    (at_interval > last_time.as_u64()).then_some(&dp.kline)
                })
        }
        (PlotData::TickBased(tick_aggr), Some(at_interval)) => {
            let kline_at = |interval: u64| {
                let index = (interval / u64::from(tick_aggr.interval.0)) as usize;
                (index < tick_aggr.datapoints.len())
                    .then(|| &tick_aggr.datapoints[tick_aggr.datapoints.len() - 1 - index].kline)
            };

            let in_visible = at_interval >= visible_earliest && at_interval <= visible_latest;

            kline_at(at_interval).or_else(|| {
                let right_of_latest = match basis {
                    Basis::Time(_) => at_interval > visible_latest,
                    Basis::Tick(_) => at_interval < visible_earliest,
                };

                if in_visible || right_of_latest {
                    kline_at(visible_earliest)
                } else {
                    None
                }
            })
        }
        (PlotData::TimeBased(timeseries), None) => timeseries
            .datapoints
            .last_key_value()
            .map(|(_, dp)| &dp.kline),
        (PlotData::TickBased(tick_aggr), None) => tick_aggr.datapoints.last().map(|dp| &dp.kline),
    };

    if let Some(kline) = kline_opt {
        let change_pct = ((kline.close - kline.open) / kline.open * 100.0) as f32;
        let change_color = if change_pct >= 0.0 {
            palette.success.base.color
        } else {
            palette.danger.base.color
        };

        let base_color = palette.background.base.text;
        let precision = ticker_info.min_ticksize;

        let segments = [
            ("O", base_color, false),
            (&kline.open.to_string(precision), change_color, true),
            ("H", base_color, false),
            (&kline.high.to_string(precision), change_color, true),
            ("L", base_color, false),
            (&kline.low.to_string(precision), change_color, true),
            ("C", base_color, false),
            (&kline.close.to_string(precision), change_color, true),
            (&format!("{change_pct:+.2}%"), change_color, true),
        ];

        let total_width: f32 = segments
            .iter()
            .map(|(s, _, _)| s.len() as f32 * (TEXT_SIZE * 0.8))
            .sum();

        let position = Point::new(8.0, 8.0);

        let tooltip_rect = Rectangle {
            x: position.x,
            y: position.y,
            width: total_width,
            height: 16.0,
        };

        frame.fill_rectangle(
            tooltip_rect.position(),
            tooltip_rect.size(),
            palette.background.weakest.color.scale_alpha(0.9),
        );

        let mut x = position.x;
        for (text, seg_color, is_value) in segments {
            frame.fill_text(canvas::Text {
                content: text.to_string(),
                position: Point::new(x, position.y),
                size: iced::Pixels(crate::style::text_size::BODY),
                color: seg_color,
                font: style::AZERET_MONO,
                ..canvas::Text::default()
            });
            x += text.len() as f32 * 8.0;
            x += if is_value { 6.0 } else { 2.0 };
        }
    }
}

#[derive(Clone, Copy)]
enum ImbalanceSide {
    Buy,
    Sell,
}

impl ImbalanceSide {
    fn volume_bg_color(self, qty: f64, max_qty: f64, palette: &Palette) -> Color {
        const MIN_ALPHA: f32 = 0.04;

        let intensity = if max_qty > 0.0 {
            (qty / max_qty).clamp(0.0, 1.0) as f32
        } else {
            0.0
        };
        let alpha = MIN_ALPHA + intensity * (1.0 - MIN_ALPHA);

        match self {
            ImbalanceSide::Buy => palette.success.base.color.scale_alpha(alpha),
            ImbalanceSide::Sell => palette.danger.base.color.scale_alpha(alpha),
        }
    }

    fn volume_text_color(
        self,
        qty: f64,
        max_qty: f64,
        default_color: Color,
        palette: &Palette,
    ) -> Color {
        let cell_color = self.volume_bg_color(qty, max_qty, palette);
        let cell_background = composite_color(cell_color, palette.background.base.color);
        let inverted_color = palette.background.base.color;

        if contrast_ratio(cell_background, inverted_color)
            > contrast_ratio(cell_background, default_color)
        {
            inverted_color
        } else {
            default_color
        }
    }

    fn marker_bg_color(self, palette: &Palette, alpha: f32) -> Color {
        let accent = match self {
            ImbalanceSide::Buy => palette.success.strong.color,
            ImbalanceSide::Sell => palette.danger.strong.color,
        };
        let alpha = alpha.clamp(0.0, 1.0);

        if palette.is_dark {
            let tint = 0.28 + (alpha * 0.32);
            mix_color(accent, palette.background.strongest.color, tint)
        } else {
            let tint = 0.18 + (alpha * 0.24);
            mix_color(accent, palette.background.weak.color, tint)
        }
    }

    fn color_alpha(
        self,
        footprint: &KlineTrades,
        price: Price,
        qty: f64,
        step: PriceStep,
        threshold: usize,
        color_scale: Option<usize>,
        ignore_zeros: bool,
    ) -> Option<f32> {
        let diagonal_price = match self {
            ImbalanceSide::Buy => price.add_steps(-1, step),
            ImbalanceSide::Sell => price.add_steps(1, step),
        };
        let diagonal_qty = footprint
            .trades
            .get(&diagonal_price)
            .map(|group| match self {
                ImbalanceSide::Buy => group.sell_qty.to_f64(),
                ImbalanceSide::Sell => group.buy_qty.to_f64(),
            })
            .unwrap_or_default();

        if ignore_zeros && (qty <= 0.0 || diagonal_qty <= 0.0) {
            return None;
        }

        let required_qty = diagonal_qty * (100 + threshold) as f64 / 100.0;

        if required_qty <= 0.0 {
            return (qty > 0.0).then_some(1.0);
        }

        if qty <= required_qty {
            return None;
        }

        let ratio = qty / required_qty;
        Some(if let Some(scale) = color_scale {
            let divisor = (scale as f64 / 10.0) - 1.0;
            (0.2 + 0.8 * ((ratio - 1.0) / divisor).min(1.0)).min(1.0) as f32
        } else {
            1.0
        })
    }

    fn draw_table_marker(
        self,
        frame: &mut canvas::Frame,
        palette: &Palette,
        alpha: f32,
        qty: f64,
        max_qty: f64,
        cell: Rectangle,
    ) {
        if cell.height <= 0.0 {
            return;
        }

        let bar_width = 2.5;
        let gap = 1.5;

        let volume_intensity = if max_qty > 0.0 {
            (qty / max_qty).clamp(0.0, 1.0) as f32
        } else {
            0.0
        };
        let imbalance_strength = alpha.clamp(0.0, 1.0);
        let marker_alpha = 0.38 + (volume_intensity * 0.24) + (imbalance_strength * 0.38);
        let marker_alpha = marker_alpha.clamp(0.38, 1.0);

        let color = palette.warning.strong.color.scale_alpha(marker_alpha);

        let (x, bar_w) = match self {
            ImbalanceSide::Sell => (cell.x - bar_width - gap, bar_width),
            ImbalanceSide::Buy => (cell.x + cell.width + gap, bar_width),
        };

        frame.fill_rectangle(Point::new(x, cell.y), Size::new(bar_w, cell.height), color);
    }
}

#[derive(Clone, Copy, Debug)]
struct ContentGaps {
    /// Space between imb. markers candle body
    marker_to_candle: f32,
    /// Space between candle body and clusters
    candle_to_cluster: f32,
    /// Inner space reserved between imb. markers and clusters (used for BidAsk)
    marker_to_bars: f32,
}

impl ContentGaps {
    fn from_view(candle_width: f32, scaling: f32) -> Self {
        let px = |p: f32| p / scaling;
        let base = (candle_width * 0.2).max(px(2.0));
        Self {
            marker_to_candle: base,
            candle_to_cluster: base,
            marker_to_bars: px(2.0),
        }
    }
}

/// Layout and style parameters shared across footprint cell draw functions.
struct FootprintCellLayout<'a> {
    cell_w: f32,
    cell_h: f32,
    candle_w: f32,
    pal: &'a Palette,
    cluster: ClusterKind,
    gaps: ContentGaps,
}

impl FootprintCellLayout<'_> {
    /// Compute the text size for cluster labels based on on-screen cell dimensions.
    fn text_size(&self, scaling: f32) -> f32 {
        let cell_height_unscaled = self.cell_h * scaling;
        let cell_width_unscaled = self.cell_w * scaling;
        let from_height = cell_height_unscaled.round().min(16.0) - 3.0;
        let from_width = (cell_width_unscaled * 0.1).round().min(16.0) - 3.0;
        from_height.min(from_width)
    }

    /// Whether cluster text labels should be drawn given current zoom level.
    fn should_show_text(&self, scaling: f32) -> bool {
        const THRESHOLD: f32 = 8.0;
        self.cell_h * scaling > THRESHOLD
            && self.cell_w * scaling > self.cluster.min_footprint_width()
    }
}

struct ProfileArea {
    imb_marker_left: f32,
    imb_marker_width: f32,
    bars_left: f32,
    bars_width: f32,
    candle_center_x: f32,
}

impl ProfileArea {
    fn new(
        content_left: f32,
        content_right: f32,
        candle_width: f32,
        gaps: ContentGaps,
        has_imbalance: bool,
    ) -> Self {
        let candle_lane_left = if has_imbalance {
            content_left + candle_width + gaps.marker_to_candle
        } else {
            content_left
        };
        let candle_lane_width = candle_width * 0.25;

        let bars_left = candle_lane_left + candle_lane_width + gaps.candle_to_cluster;
        let bars_width = (content_right - bars_left).max(0.0);

        let candle_center_x = candle_lane_left + (candle_lane_width / 2.0);

        Self {
            imb_marker_left: content_left,
            imb_marker_width: if has_imbalance { candle_width } else { 0.0 },
            bars_left,
            bars_width,
            candle_center_x,
        }
    }
}

struct BidAskArea {
    bid_area_left: f32,
    bid_area_right: f32,
    ask_area_left: f32,
    ask_area_right: f32,
    candle_center_x: f32,
    imb_marker_width: f32,
}

impl BidAskArea {
    fn new(
        x_position: f32,
        content_left: f32,
        content_right: f32,
        candle_width: f32,
        spacing: ContentGaps,
    ) -> Self {
        let candle_body_width = candle_width * 0.25;

        let candle_left = x_position - (candle_body_width / 2.0);
        let candle_right = x_position + (candle_body_width / 2.0);

        let ask_area_right = candle_left - spacing.candle_to_cluster;
        let bid_area_left = candle_right + spacing.candle_to_cluster;

        Self {
            bid_area_left,
            bid_area_right: content_right,
            ask_area_left: content_left,
            ask_area_right,
            candle_center_x: x_position,
            imb_marker_width: candle_width,
        }
    }
}

struct TableLayout {
    table_left: f32,
    table_right: f32,
    candle_center_x: f32,
}

impl TableLayout {
    fn new(
        content_left: f32,
        content_right: f32,
        candle_width: f32,
        spacing: ContentGaps,
        has_imbalance: bool,
    ) -> Self {
        let (candle_center_x, table_left) = if has_imbalance {
            let ccx = content_left + candle_width / 2.0;
            let tl = (content_left + candle_width + spacing.candle_to_cluster).min(content_right);
            (ccx, tl)
        } else {
            let thin_candle = candle_width * 0.25;
            let ccx = content_left + thin_candle / 2.0;
            let tl = (content_left + thin_candle + spacing.candle_to_cluster).min(content_right);
            (ccx, tl)
        };

        Self {
            table_left,
            table_right: content_right,
            candle_center_x,
        }
    }
}

struct TableArea {
    table_left: f32,
    table_right: f32,
}

impl TableArea {
    fn new(
        frame: &mut canvas::Frame,
        price_to_y: &impl Fn(Price) -> f32,
        table_layout: &TableLayout,
        candle_width: f32,
        kline: &Kline,
        palette: &Palette,
    ) -> Self {
        draw_footprint_kline(
            frame,
            price_to_y,
            table_layout.candle_center_x,
            candle_width,
            kline,
            palette,
        );

        Self {
            table_left: table_layout.table_left,
            table_right: table_layout.table_right,
        }
    }

    fn width(&self) -> f32 {
        (self.table_right - self.table_left).max(0.0)
    }
}

struct FootprintSummaryLayout {
    text_size: f32,
    gap: f32,
    line_gap: f32,
}

impl FootprintSummaryLayout {
    /// Computes the text size, gap, and line gap for footprint summary text.
    /// Scales the font down when the on-screen cell height is too small.
    fn new(cell_height: f32, scaling: f32) -> FootprintSummaryLayout {
        const MIN_SCREEN_CELL_H_PX: f32 = 6.0;
        const MIN_TEXT_SIZE_PX: f32 = 3.0;
        const SUMMARY_GAP_PX: f32 = 8.0;
        const SUMMARY_LINE_GAP_PX: f32 = 2.0;

        let max_text_size = style::text_size::TINY;
        let screen_cell_h = cell_height * scaling;
        let text_size = if screen_cell_h < MIN_SCREEN_CELL_H_PX {
            (max_text_size * (screen_cell_h / MIN_SCREEN_CELL_H_PX)).max(MIN_TEXT_SIZE_PX)
        } else {
            max_text_size
        };

        let gap = SUMMARY_GAP_PX / scaling;
        let line_gap = SUMMARY_LINE_GAP_PX / scaling;

        FootprintSummaryLayout {
            text_size,
            gap,
            line_gap,
        }
    }

    fn padding(cell_height: f32, scaling: f32, tick_size: f32) -> f32 {
        if cell_height <= f32::EPSILON {
            return 0.0;
        }

        let layout = Self::new(cell_height, scaling);

        let first_line_bottom = layout.gap + layout.text_size;
        let second_line_bottom = first_line_bottom + layout.line_gap + layout.text_size;

        let summary_ticks = second_line_bottom / cell_height;
        summary_ticks * tick_size
    }
}

#[inline]
fn price_padding_from_pixels(cell_height: f32, tick_size: f32) -> f32 {
    const OUTER_BOUND_PADDING_PX: f32 = 4.0;

    if cell_height <= f32::EPSILON {
        return 0.0;
    }

    (OUTER_BOUND_PADDING_PX / cell_height) * tick_size
}

#[cfg(test)]
mod tests {
    use super::fetch::historical_trade_target_to;
    use super::state::{
        MAX_RAW_TRADES, deduplicate_incoming_trades, exclude_historical_overlap_with_live,
        retain_latest_raw_trades, select_trade_fetch_gap, subtract_covered_ranges_latest,
    };
    use super::*;
    use crate::connector::fetcher::FetchRange;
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
        assert!(deduplicate_incoming_trades(&[trade], &[trade], "test", None).is_empty());
    }

    #[test]
    fn non_positive_trade_price_cannot_poison_footprint_autoscale() {
        let valid = test_trade(1, 61_000, 1.0);
        let mut zero = test_trade(2, 61_001, 1.0);
        zero.price = Price::from_f64(0.0);

        let filtered = deduplicate_incoming_trades(&[], &[zero, valid], "test", None);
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
            .collect::<Vec<_>>();
        let previous_len = retained.len();
        retained.push(test_trade(999_999, 1_000, 1.0));

        let removed = retain_latest_raw_trades(&mut retained, previous_len);

        assert_eq!(removed, 1);
        assert_eq!(retained.len(), MAX_RAW_TRADES);
        assert_eq!(
            retained.first().map(|trade| trade.time),
            Some(UnixMs::new(100_000))
        );
        assert_eq!(
            retained.last().map(|trade| trade.time),
            Some(UnixMs::new(100_000 + MAX_RAW_TRADES as u64 - 1))
        );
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
        let redelivered = deduplicate_incoming_trades(
            &[retained_newer_trade],
            &[previously_aggregated],
            "test",
            None,
        );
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
