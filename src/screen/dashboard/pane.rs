mod content;
mod gex;
mod view;

pub use content::Content;
pub use gex::{GexChartAsset, GexLiquidityReferenceSource};

use crate::{
    chart::{self, comparison::ComparisonChart, gex::GexChart, kline::KlineChart},
    connector::{
        ResolvedStream,
        fetcher::{self, FetchSpec, InfoKind},
    },
    modal::{
        self,
        pane::{Modal, mini_tickers_list::MiniPanel},
    },
    screen::dashboard::panel::{self, ladder::Ladder, timeandsales::TimeAndSales},
    widget::{chart::heatmap::HeatmapShader, toast::Toast},
};
use data::{
    chart::{
        Basis,
        heatmap::HeatmapStudy,
        indicator::{HeatmapIndicator, UiIndicator},
    },
    layout::pane::{ContentKind, LinkGroup, PaneSetup, Settings, VisualConfig},
    stream::PersistStreamKind,
};
use exchange::{
    Kline, OpenInterest, PushFrequency, StreamPairKind, TickMultiplier, TickerInfo, Timeframe,
    UnixMs,
    adapter::{StreamKind, StreamTicksize},
};
use iced::widget::pane_grid;
use std::time::Instant;

#[derive(Debug, Clone)]
pub enum Effect {
    RefreshStreams,
    RequestFetch(Vec<FetchSpec>),
    SwitchTickersInGroup(TickerInfo),
    FocusWidget(iced::widget::Id),
    ScrollNews(iced::widget::Id),
}

#[derive(Debug, Default, Clone, PartialEq)]
pub enum Status {
    #[default]
    Ready,
    Loading {
        info: InfoKind,
        source: LoadingSource,
    },
    Stale(String),
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum LoadingSource {
    #[default]
    Historical,
    Reconnect,
}

pub enum Action {
    Chart(chart::Action),
    Panel(panel::Action),
    ResolveStreams(Vec<PersistStreamKind>),
    ResolveContent,
}

#[derive(Debug, Clone)]
pub enum Message {
    PaneClicked(pane_grid::Pane),
    PaneResized(pane_grid::ResizeEvent),
    PaneDragged(pane_grid::DragEvent),
    ClosePane(pane_grid::Pane),
    SplitPane(pane_grid::Axis, pane_grid::Pane),
    MaximizePane(pane_grid::Pane),
    Restore,
    Popout,
    Merge(pane_grid::Pane),
    SwitchLinkGroup(pane_grid::Pane, Option<LinkGroup>),
    VisualConfigChanged(pane_grid::Pane, VisualConfig, bool),
    PaneEvent(pane_grid::Pane, Event),
}

#[derive(Debug, Clone)]
pub enum Event {
    ShowModal(Modal),
    HideModal,
    ContentSelected(ContentKind),
    ChartInteraction(super::chart::Message),
    PanelInteraction(super::panel::Message),
    ToggleIndicator(UiIndicator),
    IndicatorMenu(crate::indicators::Action),
    DeleteNotification(usize),
    ClusterKindSelected(data::chart::kline::ClusterKind),
    ClusterScalingSelected(data::chart::kline::ClusterScaling),
    StudyConfigurator(modal::pane::settings::study::StudyMessage),
    StreamModifierChanged(modal::stream::Message),
    ComparisonChartInteraction(super::chart::comparison::Message),
    GexChartInteraction(crate::chart::gex::Message),
    NewsInteraction(crate::chart::news::Message),
    GexAssetSelected(GexChartAsset),
    HeatmapShaderInteraction(crate::widget::chart::heatmap::Message),
    MiniTickersListInteraction(modal::pane::mini_tickers_list::Message),
    RemoveUnavailableTapeTicker(exchange::Ticker),
}

pub struct State {
    id: uuid::Uuid,
    pub modal: Option<Modal>,
    pub indicator_menu: crate::indicators::State,
    pub content: Content,
    pub settings: Settings,
    pub notifications: Vec<Toast>,
    pub streams: ResolvedStream,
    pub status: Status,
    pub link_group: Option<LinkGroup>,
    gex_liquidity_missing_logged: bool,
}

impl State {
    pub fn news_subscription(
        &self,
        proxy: Option<exchange::proxy::Proxy>,
    ) -> iced::Subscription<crate::chart::news::Message> {
        match &self.content {
            Content::News(news) => news.subscription(self.id, proxy),
            _ => iced::Subscription::none(),
        }
    }

    pub fn new() -> Self {
        Self::default()
    }

    pub fn from_config(
        content: Content,
        streams: Vec<PersistStreamKind>,
        settings: Settings,
        link_group: Option<LinkGroup>,
    ) -> Self {
        let mut state = Self {
            content,
            settings,
            streams: ResolvedStream::waiting(streams),
            link_group,
            ..Default::default()
        };
        if matches!(state.content, Content::Gex { .. } | Content::News(_)) {
            state.streams = ResolvedStream::Ready(Vec::new());
            state.reconcile_gex_liquidity_stream();
        }
        state
    }

    pub fn stream_pair(&self) -> Option<TickerInfo> {
        if matches!(self.content, Content::Gex { .. } | Content::News(_)) {
            return None;
        }
        self.streams.find_ready_map(|stream| match stream {
            StreamKind::Kline { ticker_info, .. } => Some(*ticker_info),
            StreamKind::Depth { ticker_info, .. } => Some(*ticker_info),
            StreamKind::Trades { ticker_info, .. } => Some(*ticker_info),
        })
    }

    pub fn stream_pair_kind(&self) -> Option<StreamPairKind> {
        if matches!(self.content, Content::Gex { .. } | Content::News(_)) {
            return None;
        }
        let ready_streams = self.streams.ready_iter()?;
        let mut unique = vec![];

        for stream in ready_streams {
            let ticker = stream.ticker_info();
            if !unique.contains(&ticker) {
                unique.push(ticker);
            }
        }

        match unique.len() {
            0 => None,
            1 => Some(StreamPairKind::SingleSource(unique[0])),
            _ => Some(StreamPairKind::MultiSource(unique)),
        }
    }

    /// Keep the optional candlestick trade stream in sync with studies that
    /// consume trades. This also fixes runtime enable/disable without requiring
    /// an application restart.
    pub fn reconcile_candlestick_trade_stream(&mut self) {
        let Some(ticker_info) = self.stream_pair() else {
            return;
        };
        let needs_trades = match &self.content {
            Content::Kline {
                indicators,
                chart,
                kind: data::chart::KlineChartKind::Candles,
                ..
            } => {
                indicators
                    .iter()
                    .any(|indicator| indicator.requires_trades(ticker_info.exchange()))
                    || chart
                        .as_ref()
                        .is_some_and(|chart| chart.has_fixed_volume_profiles())
            }
            _ => return,
        };
        let ResolvedStream::Ready(streams) = &mut self.streams else {
            return;
        };
        let trade_stream = StreamKind::Trades { ticker_info };
        if needs_trades {
            if !streams.contains(&trade_stream) {
                streams.push(trade_stream);
            }
        } else {
            streams.retain(|stream| !matches!(stream, StreamKind::Trades { .. }));
        }
    }

    /// Warn when a fixed-range volume profile is drawn but historical trade
    /// data cannot be fetched: trade fetch disabled, or the exchange is not
    /// supported for REST trade history.
    fn warn_volume_profile_fetch_support(&mut self) {
        let Some(ticker_info) = self.stream_pair() else {
            return;
        };
        if !fetcher::is_trade_fetch_enabled_for(ticker_info.exchange()) {
            log::warn!(
                "DRAWING VolumeProfile | pane={} action=created reason=trade_fetch_disabled venue={} symbol={}",
                fetcher::short_id(self.id),
                fetcher::format_venue(&ticker_info),
                fetcher::format_symbol(&ticker_info)
            );
            self.notifications.push(Toast::warn(
                "Volume profile drawn, but trade fetch is disabled: enable \"Trade Fetch\" in the Network settings to load historical volume.",
            ));
        } else if !fetcher::supports_exchange_trade_fetch(ticker_info.exchange()) {
            log::warn!(
                "DRAWING VolumeProfile | pane={} action=created reason=unsupported_exchange venue={} symbol={}",
                fetcher::short_id(self.id),
                fetcher::format_venue(&ticker_info),
                fetcher::format_symbol(&ticker_info)
            );
            self.notifications.push(Toast::warn(format!(
                "Volume profile drawn, but historical trade fetch is not supported for {}: the profile will stay empty.",
                ticker_info.exchange()
            )));
        }
    }

    pub fn reconcile_gex_liquidity_stream(&mut self) {
        let Content::Gex {
            chart,
            liquidity_reference,
            ..
        } = &mut self.content
        else {
            return;
        };
        let (enabled, reference) = chart
            .as_ref()
            .map_or((false, *liquidity_reference), |chart| {
                (
                    chart.config().show_gamma_liquidity_panel
                        || matches!(
                            chart.underlying(),
                            exchange::options::OptionsUnderlying::Gld
                                | exchange::options::OptionsUnderlying::Ndx
                        ),
                    chart.liquidity_reference().or(*liquidity_reference),
                )
            });
        *liquidity_reference = reference;
        if let Some(chart) = chart {
            chart.set_liquidity_reference(reference);
        }
        let ResolvedStream::Ready(streams) = &mut self.streams else {
            return;
        };
        streams.retain(|stream| !matches!(stream, StreamKind::Depth { .. }));
        if enabled && let Some(ticker_info) = reference {
            let setup = PaneSetup::new(ContentKind::GexChart, ticker_info, None, None, None);
            streams.push(StreamKind::Depth {
                ticker_info,
                depth_aggr: setup.depth_aggr,
                push_freq: PushFrequency::ServerDefault,
            });
        }
    }

    pub fn set_content_and_streams(
        &mut self,
        tickers: Vec<TickerInfo>,
        kind: ContentKind,
    ) -> Vec<StreamKind> {
        if !(self.content.kind() == kind) {
            self.settings.selected_basis = None;
            self.settings.tick_multiply = None;
        }

        if kind == ContentKind::NewsTracker {
            if !matches!(self.content, Content::News(_)) {
                self.content = Content::placeholder(kind);
            }
            self.streams = ResolvedStream::Ready(Vec::new());
            return Vec::new();
        }
        let base_ticker = tickers[0];
        if kind == ContentKind::GexChart {
            let existing_reference = match &self.content {
                Content::Gex {
                    liquidity_reference,
                    chart,
                    ..
                } => chart
                    .as_ref()
                    .and_then(GexChart::liquidity_reference)
                    .or(*liquidity_reference),
                _ => None,
            };
            let resolved = exchange::options::resolve_gex_source(base_ticker.ticker);
            if resolved.is_none() {
                log::warn!(
                    "GEX UnsupportedUnderlying symbol={}",
                    base_ticker.ticker.display_symbol_and_type().0
                );
            }
            let underlying = resolved
                .map(exchange::options::GexSource::source_underlying)
                .unwrap_or(exchange::options::OptionsUnderlying::Btc);
            let config = self
                .settings
                .visual_config
                .as_ref()
                .and_then(VisualConfig::gex);
            let liquidity_reference = if config
                .unwrap_or_default()
                .liquidity_reference_follow_link_group
            {
                Some(base_ticker)
            } else {
                existing_reference
                    .filter(|reference| {
                        exchange::options::resolve_gex_source(reference.ticker)
                            .is_some_and(|source| source.source_underlying() == underlying)
                    })
                    .or(Some(base_ticker))
            };
            self.content = Content::Gex {
                chart: resolved.map(|_| GexChart::new(underlying, config, liquidity_reference)),
                underlying,
                liquidity_reference,
                liquidity_reference_source: liquidity_reference
                    .map(|_| GexLiquidityReferenceSource::Manual),
                unsupported: resolved.is_none(),
            };
            self.streams = ResolvedStream::Ready(Vec::new());
            self.reconcile_gex_liquidity_stream();
            return self
                .streams
                .ready_iter()
                .map(|streams| streams.copied().collect())
                .unwrap_or_default();
        }
        let prev_base_ticker = self.stream_pair();

        let derived_plan = PaneSetup::new(
            kind,
            base_ticker,
            prev_base_ticker,
            self.settings.selected_basis,
            self.settings.tick_multiply,
        );

        self.settings.selected_basis = derived_plan.basis;
        self.settings.tick_multiply = derived_plan.tick_multiplier;

        let (content, streams) = {
            let kline_stream = |ti: TickerInfo, tf: Timeframe| StreamKind::Kline {
                ticker_info: ti,
                timeframe: tf,
            };
            let depth_stream = |derived_plan: &PaneSetup| StreamKind::Depth {
                ticker_info: derived_plan.ticker_info,
                depth_aggr: derived_plan.depth_aggr,
                push_freq: derived_plan.push_freq,
            };
            let trades_stream = |derived_plan: &PaneSetup| StreamKind::Trades {
                ticker_info: derived_plan.ticker_info,
            };
            let trade_overlay_enabled = matches!(
                &self.content,
                Content::Kline { indicators, drawings, chart, .. }
                    if indicators.iter().any(|indicator| indicator.requires_trades(
                        derived_plan.ticker_info.exchange()
                    )) || chart.as_ref().is_some_and(|chart| chart.has_fixed_volume_profiles())
                        || drawings.iter().any(|drawing| matches!(
                            drawing.geometry,
                            data::chart::kline::drawing::DrawingGeometry::FixedRangeVolumeProfile { .. }
                        ))
            );

            match kind {
                ContentKind::HeatmapChart => {
                    let content = Content::new_heatmap(
                        &self.content,
                        derived_plan.ticker_info,
                        &self.settings,
                        derived_plan.price_step,
                    );

                    let streams = vec![depth_stream(&derived_plan), trades_stream(&derived_plan)];

                    (content, streams)
                }
                ContentKind::FootprintChart => {
                    let content = Content::new_kline(
                        kind,
                        &self.content,
                        derived_plan.ticker_info,
                        &self.settings,
                        derived_plan.price_step,
                    );

                    let streams = by_basis_default(
                        derived_plan.basis,
                        Timeframe::M5,
                        |tf| {
                            vec![
                                trades_stream(&derived_plan),
                                kline_stream(derived_plan.ticker_info, tf),
                            ]
                        },
                        || vec![trades_stream(&derived_plan)],
                    );

                    (content, streams)
                }
                ContentKind::CandlestickChart => {
                    let content = {
                        let base_ticker = tickers[0];
                        Content::new_kline(
                            kind,
                            &self.content,
                            derived_plan.ticker_info,
                            &self.settings,
                            base_ticker.min_ticksize.into(),
                        )
                    };

                    let time_basis_stream = |tf| {
                        let mut streams = vec![kline_stream(derived_plan.ticker_info, tf)];
                        if trade_overlay_enabled {
                            streams.push(trades_stream(&derived_plan));
                        }
                        streams
                    };
                    let tick_basis_stream = || {
                        let depth_aggr = derived_plan
                            .ticker_info
                            .exchange()
                            .stream_ticksize(None, TickMultiplier(50));
                        let temp = PaneSetup {
                            depth_aggr,
                            ..derived_plan
                        };
                        vec![trades_stream(&temp)]
                    };

                    let streams = by_basis_default(
                        derived_plan.basis,
                        Timeframe::M15,
                        time_basis_stream,
                        tick_basis_stream,
                    );

                    (content, streams)
                }
                ContentKind::TimeAndSales => {
                    let config = self
                        .settings
                        .visual_config
                        .clone()
                        .and_then(|cfg| cfg.time_and_sales());
                    let content = Content::TimeAndSales(Some(TimeAndSales::new(config, &tickers)));

                    let streams = tickers
                        .iter()
                        .map(|&ticker_info| StreamKind::Trades { ticker_info })
                        .collect();

                    (content, streams)
                }
                ContentKind::Ladder => {
                    let config = self
                        .settings
                        .visual_config
                        .clone()
                        .and_then(|cfg| cfg.ladder());
                    let content = Content::Ladder(Some(Ladder::new(
                        config,
                        derived_plan.ticker_info,
                        derived_plan.price_step,
                    )));

                    let streams = vec![depth_stream(&derived_plan), trades_stream(&derived_plan)];

                    (content, streams)
                }
                ContentKind::ComparisonChart => {
                    let config = self
                        .settings
                        .visual_config
                        .clone()
                        .and_then(|cfg| cfg.comparison());

                    let timeframe = {
                        let supports = |tf| {
                            tickers
                                .iter()
                                .all(|ti| ti.exchange().supports_kline_timeframe(tf))
                        };

                        if let Some(tf) = derived_plan.basis.and_then(|basis| match basis {
                            Basis::Time(tf) => Some(tf),
                            Basis::Tick(_) => None,
                        }) && supports(tf)
                        {
                            tf
                        } else {
                            let fallback = Timeframe::M15;
                            if supports(fallback) {
                                fallback
                            } else {
                                Timeframe::KLINE
                                    .iter()
                                    .copied()
                                    .find(|tf| supports(*tf))
                                    .unwrap_or(fallback)
                            }
                        }
                    };

                    let basis = Basis::Time(timeframe);
                    self.settings.selected_basis = Some(basis);
                    let content =
                        Content::Comparison(Some(ComparisonChart::new(basis, &tickers, config)));

                    let streams = tickers
                        .iter()
                        .copied()
                        .map(|ti| kline_stream(ti, timeframe))
                        .collect();

                    (content, streams)
                }
                ContentKind::ShaderHeatmap => {
                    let basis = derived_plan
                        .basis
                        .unwrap_or(Basis::default_heatmap_time(Some(derived_plan.ticker_info)));

                    let (studies, indicators) = if let Content::ShaderHeatmap {
                        chart,
                        indicators,
                        studies,
                    } = &self.content
                    {
                        (
                            chart
                                .as_ref()
                                .map_or(studies.clone(), |c| c.studies.clone()),
                            indicators.clone(),
                        )
                    } else {
                        (
                            vec![HeatmapStudy::VolumeProfile(
                                data::chart::heatmap::ProfileKind::default(),
                            )],
                            vec![HeatmapIndicator::Volume],
                        )
                    };

                    let config = self
                        .settings
                        .visual_config
                        .clone()
                        .and_then(|cfg| cfg.heatmap());

                    let content = Content::ShaderHeatmap {
                        chart: Some(Box::new(HeatmapShader::new(
                            basis,
                            derived_plan.price_step,
                            base_ticker,
                            studies.clone(),
                            indicators.clone(),
                            config,
                        ))),
                        studies,
                        indicators,
                    };

                    let streams = vec![depth_stream(&derived_plan), trades_stream(&derived_plan)];

                    (content, streams)
                }
                ContentKind::Starter => (Content::Starter, Vec::new()),
                ContentKind::GexChart | ContentKind::NewsTracker => {
                    unreachable!("handled before stream planning")
                }
            }
        };

        self.content = content;
        self.streams = ResolvedStream::Ready(streams.clone());
        let final_trade_overlays = matches!(
            &self.content,
            Content::Kline { indicators, drawings, chart, .. }
                if indicators.iter().any(|indicator| indicator.requires_trades(
                    base_ticker.exchange()
                )) || chart.as_ref().is_some_and(|chart| chart.has_fixed_volume_profiles())
                    || drawings.iter().any(|drawing| matches!(
                        drawing.geometry,
                        data::chart::kline::drawing::DrawingGeometry::FixedRangeVolumeProfile { .. }
                    ))
        );

        log::info!(
            "STREAM PaneContent | pane={} content={kind:?} base_ticker={} basis={:?} tick_multiplier={:?} streams={}",
            fetcher::short_id(self.id),
            fetcher::format_ticker(&base_ticker),
            self.settings.selected_basis,
            self.settings.tick_multiply,
            fetcher::format_streams(&streams)
        );
        if matches!(kind, ContentKind::CandlestickChart) {
            log::debug!(
                "STREAM Candlestick | pane={} trade_overlay_enabled={} trades_stream_included={}",
                fetcher::short_id(self.id),
                final_trade_overlays,
                streams
                    .iter()
                    .any(|stream| matches!(stream, StreamKind::Trades { .. }))
            );
        }
        if matches!(kind, ContentKind::FootprintChart) {
            log::debug!(
                "STREAM Footprint | pane={} requires=Trades+Kline streams={}",
                fetcher::short_id(self.id),
                fetcher::format_streams(&streams)
            );
        }

        streams
    }

    pub fn insert_hist_oi(&mut self, req_id: Option<uuid::Uuid>, oi: &[OpenInterest]) {
        match &mut self.content {
            Content::Kline { chart, .. } => {
                let Some(chart) = chart else {
                    panic!("Kline chart wasn't initialized when inserting open interest");
                };
                chart.insert_open_interest(req_id, oi);
            }
            _ => {
                log::error!("pane content not candlestick");
            }
        }
    }

    pub fn insert_hist_klines(
        &mut self,
        req_id: Option<uuid::Uuid>,
        timeframe: Timeframe,
        ticker_info: TickerInfo,
        klines: &[Kline],
    ) {
        match &mut self.content {
            Content::Kline {
                chart, indicators, ..
            } => {
                let Some(chart) = chart else {
                    panic!("chart wasn't initialized when inserting klines");
                };

                if let Some(id) = req_id {
                    if chart.basis() != Basis::Time(timeframe) {
                        log::warn!(
                            "KLINE StaleFetch | pane={} req={} fetched_timeframe={:?} current_basis={:?} count={} reason=timeframe_mismatch",
                            fetcher::short_id(self.id),
                            fetcher::short_id(id),
                            timeframe,
                            chart.basis(),
                            klines.len()
                        );
                        return;
                    }
                    chart.insert_hist_klines(id, klines);
                } else {
                    let (raw_trades, tick_size) = (chart.raw_trades(), chart.tick_size());
                    let layout = chart.chart_layout();
                    let visual_config = chart.visual_config();
                    let drawings = chart.drawings();

                    **chart = KlineChart::new(
                        layout,
                        Basis::Time(timeframe),
                        tick_size,
                        klines,
                        raw_trades,
                        indicators,
                        ticker_info,
                        chart.kind(),
                        Some(visual_config),
                    );
                    chart.set_drawings(drawings);
                }
            }
            Content::Comparison(chart) => {
                let Some(chart) = chart else {
                    panic!("Comparison chart wasn't initialized when inserting klines");
                };

                if let Some(id) = req_id {
                    if chart.timeframe != timeframe {
                        log::warn!(
                            "KLINE StaleFetch | pane={} req={} fetched_timeframe={:?} current_timeframe={:?} count={} reason=comparison_timeframe_mismatch",
                            fetcher::short_id(self.id),
                            fetcher::short_id(id),
                            timeframe,
                            chart.timeframe,
                            klines.len()
                        );
                        return;
                    }
                    chart.insert_history(id, ticker_info, klines);
                } else {
                    *chart = ComparisonChart::new(
                        Basis::Time(timeframe),
                        &[ticker_info],
                        Some(chart.serializable_config()),
                    );
                }
            }
            _ => {
                log::error!("pane content not candlestick or footprint");
            }
        }
    }

    pub fn register_backfill_request(
        &mut self,
        req_id: uuid::Uuid,
        fetch: crate::connector::fetcher::FetchRange,
    ) -> bool {
        let registered = match &mut self.content {
            Content::Kline {
                chart: Some(chart), ..
            } => chart.register_backfill_request(req_id, fetch),
            _ => false,
        };
        log::debug!(
            "BACKFILL RegisterPane | pane={} content={} req={} fetch={} registered={registered}",
            fetcher::short_id(self.id),
            self.content,
            fetcher::short_id(req_id),
            fetcher::format_fetch_range(&fetch)
        );
        registered
    }

    pub fn missing_trade_range(&self, from: UnixMs, to: UnixMs) -> Option<(UnixMs, UnixMs)> {
        let missing = match &self.content {
            Content::Kline {
                chart: Some(chart), ..
            } => chart.missing_trade_range(from, to),
            _ => Some((from, to)),
        };
        log::trace!(
            "BACKFILL MissingTradeRange | pane={} requested_range={} returned_range={}",
            fetcher::short_id(self.id),
            fetcher::format_time_range(from, to),
            missing.map_or("-".to_string(), |(from, to)| fetcher::format_time_range(
                from, to
            ))
        );
        missing
    }

    pub fn mark_fetch_failed(&mut self, req_id: uuid::Uuid, error: String) {
        if let Content::Kline {
            chart: Some(chart), ..
        } = &mut self.content
        {
            chart.mark_request_failed(req_id, error);
        }
    }

    /// Mark a backfill as completed without going through per-pane RequestHandler.
    /// Backfill requests are tracked globally (pending_backfills), not per-pane.
    pub fn mark_backfill_completed(
        &mut self,
        fetch: Option<crate::connector::fetcher::FetchRange>,
        trade_outcome: crate::connector::fetcher::TradeFetchOutcome,
    ) {
        if let Content::Kline {
            chart: Some(chart), ..
        } = &mut self.content
        {
            chart.complete_backfill(fetch, trade_outcome);
        }
        self.status = Status::Ready;
    }

    fn has_stream(&self) -> bool {
        match &self.streams {
            ResolvedStream::Ready(streams) => !streams.is_empty(),
            ResolvedStream::PartiallyReady { .. } => true,
            ResolvedStream::Waiting { streams, .. } => !streams.is_empty(),
            ResolvedStream::Blocked { streams, .. } => !streams.is_empty(),
        }
    }

    pub fn update(&mut self, msg: Event) -> Option<Effect> {
        match msg {
            Event::ShowModal(requested_modal) => {
                return self.show_modal_with_focus(requested_modal);
            }
            Event::HideModal => {
                self.modal = None;
            }
            Event::NewsInteraction(message) => {
                if let Content::News(news) = &mut self.content {
                    let reveal = matches!(message, crate::chart::news::Message::RevealNew);
                    news.update(message);
                    if reveal {
                        return Some(Effect::ScrollNews(news.scroll_id.clone()));
                    }
                }
            }
            Event::ContentSelected(kind) => {
                if kind == ContentKind::NewsTracker {
                    self.content = Content::placeholder(kind);
                    self.settings = Settings::default();
                    self.status = Status::Ready;
                    self.link_group = None;
                    self.streams = ResolvedStream::Ready(Vec::new());
                    self.modal = None;
                    return Some(Effect::RefreshStreams);
                }
                if kind == ContentKind::GexChart {
                    let underlying = exchange::options::OptionsUnderlying::Btc;
                    self.content = Content::Gex {
                        chart: Some(GexChart::new(underlying, None, None)),
                        underlying,
                        liquidity_reference: None,
                        liquidity_reference_source: None,
                        unsupported: false,
                    };
                    self.settings.visual_config = None;
                    self.streams = ResolvedStream::Ready(Vec::new());
                    return None;
                }
                self.content = Content::placeholder(kind);
                self.settings.visual_config = None;

                if !matches!(kind, ContentKind::Starter) {
                    self.streams = ResolvedStream::waiting(vec![]);
                    let mini_panel = MiniPanel::new();
                    let modal = Modal::MiniTickersList(mini_panel);

                    if let Some(effect) = self.show_modal_with_focus(modal) {
                        return Some(effect);
                    }
                }
            }
            Event::ChartInteraction(msg) => match &mut self.content {
                Content::Heatmap { chart: Some(c), .. } => {
                    super::chart::update(c.as_mut(), &msg);
                }
                Content::Kline { chart: Some(c), .. } => {
                    if let super::chart::Message::Drawing(drawing) = &msg {
                        let had_fixed_volume_profiles = c.has_fixed_volume_profiles();
                        let had_vp_count = c.fixed_volume_profile_count();
                        c.handle_drawing(drawing);
                        let has_fixed_volume_profiles = c.has_fixed_volume_profiles();
                        let has_vp_count = c.fixed_volume_profile_count();
                        let created_vp = has_vp_count > had_vp_count;
                        if had_fixed_volume_profiles != has_fixed_volume_profiles {
                            self.reconcile_candlestick_trade_stream();
                            if created_vp {
                                self.warn_volume_profile_fetch_support();
                            }
                            return Some(Effect::RefreshStreams);
                        }
                        let focus_id = if matches!(
                            drawing,
                            super::chart::DrawingMessage::PointerPressed(_, _)
                        ) {
                            c.drawing_text_input_id()
                        } else {
                            None
                        };
                        if created_vp {
                            self.warn_volume_profile_fetch_support();
                        }
                        if let Some(id) = focus_id {
                            return Some(Effect::FocusWidget(id));
                        }
                    } else {
                        super::chart::update(c.as_mut(), &msg);
                    }
                }
                _ => {}
            },
            Event::GexChartInteraction(message) => {
                if matches!(
                    message,
                    crate::chart::gex::Message::SelectLiquidityReference
                ) && let Content::Gex { underlying, .. } = &self.content
                {
                    return self.show_modal_with_focus(Modal::GexLiquidityReference(
                        MiniPanel::for_options_underlying(*underlying),
                    ));
                }
                if let Content::Gex {
                    chart: Some(chart), ..
                } = &mut self.content
                {
                    chart.update(message);
                }
            }
            Event::GexAssetSelected(asset) => {
                let next = asset.underlying();
                if let Content::Gex {
                    chart,
                    underlying,
                    liquidity_reference,
                    liquidity_reference_source,
                    unsupported,
                } = &mut self.content
                {
                    if *underlying == next {
                        return None;
                    }
                    let compatible_reference = liquidity_reference.filter(|reference| {
                        exchange::options::resolve_gex_source(reference.ticker)
                            .is_some_and(|source| source.source_underlying() == next)
                    });
                    *underlying = next;
                    *unsupported = false;
                    *liquidity_reference = compatible_reference;
                    if compatible_reference.is_none() {
                        *liquidity_reference_source = None;
                    }
                    if let Some(chart) = chart {
                        chart.set_underlying(next);
                        chart.set_liquidity_reference(compatible_reference);
                    }
                    self.reconcile_gex_liquidity_stream();
                    return Some(Effect::RefreshStreams);
                }
            }
            Event::PanelInteraction(msg) => match &mut self.content {
                Content::Ladder(Some(p)) => super::panel::update(p, msg),
                Content::TimeAndSales(Some(p)) => super::panel::update(p, msg),
                _ => {}
            },
            Event::IndicatorMenu(action) => {
                use crate::indicators::Action;
                match action {
                    Action::Enable { indicator, enabled } => {
                        if !crate::indicators::supports(self, indicator) {
                            return None;
                        }
                        let selected = self.content.indicator_enabled(indicator);
                        self.indicator_menu
                            .update(&Action::Enable { indicator, enabled });
                        if selected != enabled {
                            return self.update(Event::ToggleIndicator(indicator));
                        }
                    }
                    Action::ReorderPanels(event) => {
                        if self.indicator_menu.can_reorder() {
                            self.content.reorder_indicators(&event);
                        }
                    }
                    Action::Select(indicator) => {
                        if crate::indicators::supports(self, indicator) {
                            self.indicator_menu.update(&Action::Select(indicator));
                        }
                    }
                    other => self.indicator_menu.update(&other),
                }
            }
            Event::ToggleIndicator(ind) => {
                let exchange = self.stream_pair().map(|ticker| ticker.exchange());
                let refresh_streams = matches!(
                    (ind, exchange),
                    (UiIndicator::Kline(indicator), Some(exchange))
                        if indicator.requires_trades(exchange)
                );
                self.content.toggle_indicator(ind);
                if refresh_streams {
                    self.reconcile_candlestick_trade_stream();
                    return Some(Effect::RefreshStreams);
                }
            }
            Event::DeleteNotification(idx) => {
                if idx < self.notifications.len() {
                    self.notifications.remove(idx);
                }
            }
            Event::ClusterKindSelected(kind) => {
                if let Content::Kline {
                    chart, kind: cur, ..
                } = &mut self.content
                    && let Some(c) = chart
                {
                    c.set_cluster_kind(kind);
                    *cur = c.kind.clone();
                }
            }
            Event::ClusterScalingSelected(scaling) => {
                if let Content::Kline { chart, kind, .. } = &mut self.content
                    && let Some(c) = chart
                {
                    c.set_cluster_scaling(scaling);
                    *kind = c.kind.clone();
                }
            }
            Event::StudyConfigurator(study_msg) => match study_msg {
                modal::pane::settings::study::StudyMessage::Footprint(m) => {
                    if let Content::Kline { chart, kind, .. } = &mut self.content
                        && let Some(c) = chart
                    {
                        c.update_study_configurator(m);
                        *kind = c.kind.clone();
                    }
                }
                modal::pane::settings::study::StudyMessage::Heatmap(m) => {
                    if let Content::Heatmap { chart, studies, .. } = &mut self.content
                        && let Some(c) = chart
                    {
                        c.update_study_configurator(m);
                        *studies = c.studies.clone();
                    } else if let Content::ShaderHeatmap { chart, studies, .. } = &mut self.content
                        && let Some(c) = chart
                    {
                        c.update_study_configurator(m);
                        *studies = c.studies.clone();
                    }
                }
            },
            Event::StreamModifierChanged(message) => {
                if let Some(Modal::StreamModifier(mut modifier)) = self.modal.take() {
                    let mut effect: Option<Effect> = None;

                    if let Some(action) = modifier.update(message) {
                        match action {
                            modal::stream::Action::TabSelected(tab) => {
                                modifier.tab = tab;
                            }
                            modal::stream::Action::TicksizeSelected(tm) => {
                                modifier.update_kind_with_multiplier(tm);
                                self.settings.tick_multiply = Some(tm);

                                if let Some(ticker) = self.stream_pair() {
                                    match &mut self.content {
                                        Content::Kline { chart: Some(c), .. } => {
                                            c.change_tick_size(
                                                tm.multiply_with_min_tick_step(ticker),
                                            );
                                            c.reset_request_handler();
                                        }
                                        Content::Heatmap { chart: Some(c), .. } => {
                                            c.change_tick_size(
                                                tm.multiply_with_min_tick_step(ticker),
                                            );
                                        }
                                        Content::Ladder(Some(p)) => {
                                            p.set_tick_size(tm.multiply_with_min_tick_step(ticker));
                                        }
                                        Content::ShaderHeatmap {
                                            chart: Some(c),
                                            indicators,
                                            studies,
                                            ..
                                        } => {
                                            let saved_config = c.config;
                                            **c = HeatmapShader::new(
                                                c.basis,
                                                tm.multiply_with_min_tick_step(ticker),
                                                c.ticker_info,
                                                studies.clone(),
                                                indicators.clone(),
                                                Some(saved_config),
                                            );
                                        }
                                        _ => {}
                                    }
                                }

                                let is_client = self
                                    .stream_pair()
                                    .map(|ti| ti.exchange().is_depth_client_aggr())
                                    .unwrap_or(false);

                                if let Some(mut it) = self.streams.ready_iter_mut() {
                                    for s in &mut it {
                                        if let StreamKind::Depth { depth_aggr, .. } = s {
                                            *depth_aggr = if is_client {
                                                StreamTicksize::Client
                                            } else {
                                                StreamTicksize::ServerSide(tm)
                                            };
                                        }
                                    }
                                }
                                if !is_client {
                                    effect = Some(Effect::RefreshStreams);
                                }
                            }
                            modal::stream::Action::BasisSelected(new_basis) => {
                                modifier.update_kind_with_basis(new_basis);
                                self.settings.selected_basis = Some(new_basis);

                                let base_ticker = self.stream_pair();

                                match &mut self.content {
                                    Content::Heatmap { chart: Some(c), .. } => {
                                        c.set_basis(new_basis);

                                        if let Some(stream_type) =
                                            self.streams.ready_iter_mut().and_then(|mut it| {
                                                it.find(|s| matches!(s, StreamKind::Depth { .. }))
                                            })
                                            && let StreamKind::Depth {
                                                push_freq,
                                                ticker_info,
                                                ..
                                            } = stream_type
                                            && ticker_info.exchange().is_custom_push_freq()
                                        {
                                            match new_basis {
                                                Basis::Time(tf) => {
                                                    *push_freq = exchange::PushFrequency::Custom(tf)
                                                }
                                                Basis::Tick(_) => {
                                                    *push_freq =
                                                        exchange::PushFrequency::ServerDefault
                                                }
                                            }
                                        }

                                        effect = Some(Effect::RefreshStreams);
                                    }
                                    Content::ShaderHeatmap {
                                        chart: Some(c),
                                        indicators,
                                        ..
                                    } => {
                                        let saved_config = c.config;
                                        let saved_studies = c.studies.clone();
                                        **c = HeatmapShader::new(
                                            new_basis,
                                            c.tick_size(),
                                            c.ticker_info,
                                            saved_studies,
                                            indicators.clone(),
                                            Some(saved_config),
                                        );

                                        if let Some(stream_type) =
                                            self.streams.ready_iter_mut().and_then(|mut it| {
                                                it.find(|s| matches!(s, StreamKind::Depth { .. }))
                                            })
                                            && let StreamKind::Depth {
                                                push_freq,
                                                ticker_info,
                                                ..
                                            } = stream_type
                                            && ticker_info.exchange().is_custom_push_freq()
                                        {
                                            match new_basis {
                                                Basis::Time(tf) => {
                                                    *push_freq = exchange::PushFrequency::Custom(tf)
                                                }
                                                Basis::Tick(_) => {
                                                    *push_freq =
                                                        exchange::PushFrequency::ServerDefault
                                                }
                                            }
                                        }

                                        effect = Some(Effect::RefreshStreams);
                                    }
                                    Content::Kline {
                                        chart: Some(c),
                                        indicators,
                                        ..
                                    } => {
                                        if let Some(base_ticker) = base_ticker {
                                            match new_basis {
                                                Basis::Time(tf) => {
                                                    let kline_stream = StreamKind::Kline {
                                                        ticker_info: base_ticker,
                                                        timeframe: tf,
                                                    };
                                                    let mut streams = vec![kline_stream];

                                                    let needs_trades = matches!(
                                                        c.kind,
                                                        data::chart::KlineChartKind::Footprint { .. }
                                                    ) || (matches!(
                                                        c.kind,
                                                        data::chart::KlineChartKind::Candles
                                                    ) && (indicators
                                                        .iter()
                                                        .any(|indicator| {
                                                            indicator.requires_trades(
                                                                base_ticker.exchange(),
                                                            )
                                                        })
                                                        || c.visual_config()
                                                            .volume_bubbles
                                                            .enabled))
                                                        || c.has_fixed_volume_profiles();

                                                    if needs_trades {
                                                        streams.push(StreamKind::Trades {
                                                            ticker_info: base_ticker,
                                                        });
                                                    }

                                                    self.streams = ResolvedStream::Ready(streams);
                                                    let action = c.set_basis(new_basis);

                                                    if let Some(chart::Action::RequestFetch(
                                                        fetch,
                                                    )) = action
                                                    {
                                                        effect = Some(Effect::RequestFetch(fetch));
                                                    }
                                                }
                                                Basis::Tick(_) => {
                                                    self.streams = ResolvedStream::Ready(vec![
                                                        StreamKind::Trades {
                                                            ticker_info: base_ticker,
                                                        },
                                                    ]);
                                                    c.set_basis(new_basis);

                                                    self.status = Status::Ready;
                                                    effect = Some(Effect::RefreshStreams);
                                                }
                                            }
                                        }
                                    }
                                    Content::Comparison(Some(c)) => {
                                        if let Basis::Time(tf) = new_basis {
                                            let streams: Vec<StreamKind> = c
                                                .selected_tickers()
                                                .iter()
                                                .copied()
                                                .map(|ti| StreamKind::Kline {
                                                    ticker_info: ti,
                                                    timeframe: tf,
                                                })
                                                .collect();

                                            self.streams = ResolvedStream::Ready(streams);
                                            let action = c.set_basis(new_basis);

                                            if let Some(chart::Action::RequestFetch(fetch)) = action
                                            {
                                                effect = Some(Effect::RequestFetch(fetch));
                                            }
                                        }
                                    }
                                    _ => {}
                                }
                            }
                        }
                    }

                    self.modal = Some(Modal::StreamModifier(modifier));

                    if let Some(e) = effect {
                        return Some(e);
                    }
                }
            }
            Event::ComparisonChartInteraction(message) => {
                if let Content::Comparison(chart_opt) = &mut self.content
                    && let Some(chart) = chart_opt
                    && let Some(action) = chart.update(message)
                {
                    match action {
                        super::chart::comparison::Action::SeriesColorChanged(t, color) => {
                            chart.set_series_color(t, color);
                        }
                        super::chart::comparison::Action::SeriesNameChanged(t, name) => {
                            chart.set_series_name(t, name);
                        }
                        super::chart::comparison::Action::OpenSeriesEditor => {
                            self.modal = Some(Modal::Settings);
                        }
                        super::chart::comparison::Action::RemoveSeries(ti) => {
                            let rebuilt = chart.remove_ticker(&ti);
                            self.streams = ResolvedStream::Ready(rebuilt);

                            return Some(Effect::RefreshStreams);
                        }
                    }
                }
            }
            Event::HeatmapShaderInteraction(message) => {
                if let Content::ShaderHeatmap { chart: Some(c), .. } = &mut self.content {
                    c.update(message);
                }
            }
            Event::RemoveUnavailableTapeTicker(ticker) => {
                return self.remove_tape_ticker(ticker);
            }
            Event::MiniTickersListInteraction(message) => {
                if let Some(Modal::GexLiquidityReference(ref mut mini_panel)) = self.modal
                    && let Some(action) = mini_panel.update(message.clone())
                {
                    let crate::modal::pane::mini_tickers_list::Action::RowSelected(sel) = action;
                    if let crate::modal::pane::mini_tickers_list::RowSelection::Switch(ticker) = sel
                    {
                        let compatible =
                            self.gex_liquidity_resolution()
                                .is_some_and(|(underlying, ..)| {
                                    exchange::options::resolve_gex_source(ticker.ticker)
                                        .is_some_and(|source| {
                                            source.source_underlying() == underlying
                                        })
                                });
                        if compatible {
                            self.modal = None;
                            self.set_gex_liquidity_reference(
                                Some(ticker),
                                Some(GexLiquidityReferenceSource::Manual),
                            );
                            let (symbol, _) = ticker.ticker.display_symbol_and_type();
                            log::info!(
                                "GEX LiquidityReferenceResolved ticker={} exchange={} source=manual",
                                symbol,
                                ticker.exchange()
                            );
                            return Some(Effect::RefreshStreams);
                        }
                    }
                    return None;
                }
                if let Some(Modal::MiniTickersList(ref mut mini_panel)) = self.modal
                    && let Some(action) = mini_panel.update(message)
                {
                    self.modal = Some(Modal::MiniTickersList(mini_panel.clone()));

                    let crate::modal::pane::mini_tickers_list::Action::RowSelected(sel) = action;
                    match sel {
                        crate::modal::pane::mini_tickers_list::RowSelection::Add(ti) => {
                            if matches!(self.content, Content::TimeAndSales(Some(_))) {
                                return self.change_timesales_ticker(sel);
                            }
                            if let Content::Comparison(chart) = &mut self.content
                                && let Some(c) = chart
                            {
                                let rebuilt = c.add_ticker(&ti);
                                self.streams = ResolvedStream::Ready(rebuilt);
                                return Some(Effect::RefreshStreams);
                            }
                        }
                        crate::modal::pane::mini_tickers_list::RowSelection::Remove(ti) => {
                            if matches!(self.content, Content::TimeAndSales(Some(_))) {
                                return self.change_timesales_ticker(sel);
                            }
                            if let Content::Comparison(chart) = &mut self.content
                                && let Some(c) = chart
                            {
                                let rebuilt = c.remove_ticker(&ti);
                                self.streams = ResolvedStream::Ready(rebuilt);
                                return Some(Effect::RefreshStreams);
                            }
                        }
                        crate::modal::pane::mini_tickers_list::RowSelection::Switch(ti) => {
                            return Some(Effect::SwitchTickersInGroup(ti));
                        }
                    }
                }
            }
        }
        None
    }

    fn change_timesales_ticker(
        &mut self,
        selection: crate::modal::pane::mini_tickers_list::RowSelection,
    ) -> Option<Effect> {
        match selection {
            crate::modal::pane::mini_tickers_list::RowSelection::Add(ticker_info) => {
                let mut configured = self.streams.clone().into_waiting();
                if configured
                    .iter()
                    .any(|stream| stream.ticker() == ticker_info.ticker)
                {
                    return None;
                }
                let mut tickers = self
                    .streams
                    .ready_iter()?
                    .map(StreamKind::ticker_info)
                    .collect::<Vec<_>>();
                configured.push(PersistStreamKind::Trades {
                    ticker: ticker_info.ticker,
                });
                tickers.push(ticker_info);
                self.set_tape_sources(configured, tickers);
                Some(Effect::RefreshStreams)
            }
            crate::modal::pane::mini_tickers_list::RowSelection::Remove(ticker_info) => {
                self.remove_tape_ticker(ticker_info.ticker)
            }
            crate::modal::pane::mini_tickers_list::RowSelection::Switch(_) => None,
        }
    }

    fn remove_tape_ticker(&mut self, ticker: exchange::Ticker) -> Option<Effect> {
        if !matches!(self.content, Content::TimeAndSales(Some(_)))
            || self.stream_pair()?.ticker == ticker
        {
            return None;
        }
        let mut configured = self.streams.clone().into_waiting();
        let previous_len = configured.len();
        configured.retain(|stream| stream.ticker() != ticker);
        if configured.len() == previous_len {
            return None;
        }
        let tickers = self
            .streams
            .ready_iter()?
            .map(StreamKind::ticker_info)
            .filter(|info| info.ticker != ticker)
            .collect();
        self.set_tape_sources(configured, tickers);
        Some(Effect::RefreshStreams)
    }

    pub(super) fn restore_tape_sources(
        &mut self,
        configured: Vec<PersistStreamKind>,
        mut metadata: impl FnMut(&exchange::Ticker) -> Option<TickerInfo>,
    ) -> Result<bool, String> {
        // A queued retry can arrive after the user has edited the source list.
        if configured != self.streams.clone().into_waiting() {
            return Ok(false);
        }
        let mut seen = std::collections::HashSet::new();
        let configured: Vec<_> = configured
            .into_iter()
            .map(|stream| stream.ticker())
            .filter(|ticker| seen.insert(*ticker))
            .map(|ticker| PersistStreamKind::Trades { ticker })
            .collect();
        let Some(primary) = configured.first().map(PersistStreamKind::ticker) else {
            return Ok(false);
        };
        let current = self
            .streams
            .ready_iter()
            .into_iter()
            .flatten()
            .map(StreamKind::ticker_info)
            .collect::<Vec<_>>();
        let mut lookup = |ticker| {
            metadata(&ticker).or_else(|| current.iter().copied().find(|info| info.ticker == ticker))
        };
        let primary =
            lookup(primary).ok_or_else(|| format!("Ticker metadata not found for {primary}"))?;
        let tickers = std::iter::once(primary)
            .chain(
                configured
                    .iter()
                    .skip(1)
                    .filter_map(|stream| lookup(stream.ticker())),
            )
            .collect::<Vec<_>>();
        if current == tickers && matches!(self.content, Content::TimeAndSales(Some(_))) {
            return Ok(false);
        }
        self.set_tape_sources(configured, tickers);
        Ok(true)
    }

    fn set_tape_sources(&mut self, configured: Vec<PersistStreamKind>, tickers: Vec<TickerInfo>) {
        if let Content::TimeAndSales(Some(panel)) = &mut self.content {
            panel.set_sources(&tickers);
        } else {
            self.set_content_and_streams(tickers.clone(), ContentKind::TimeAndSales);
        }
        let ready = tickers
            .into_iter()
            .map(|ticker_info| StreamKind::Trades { ticker_info })
            .collect::<Vec<_>>();
        self.streams = if ready.len() == configured.len() {
            ResolvedStream::Ready(ready)
        } else {
            ResolvedStream::PartiallyReady {
                ready,
                configured,
                last_attempt: Some(Instant::now()),
            }
        };
    }

    pub fn dismiss_drawing_interaction(&mut self) -> bool {
        if let Content::Kline {
            chart: Some(chart), ..
        } = &mut self.content
            && matches!(chart.kind(), data::chart::KlineChartKind::Candles)
        {
            return chart.handle_drawing(&super::chart::DrawingMessage::CancelOrCommit);
        }
        false
    }

    pub fn matches_stream(&self, stream: &StreamKind) -> bool {
        self.streams.matches_stream(stream)
    }

    /// Check if this pane can consume a specific type of fetched data.
    ///
    /// Live WS events (trades, depth) can be consumed by Heatmap, Ladder,
    /// TimeAndSales etc. But historical fetched data (REST backfill) has
    /// stricter requirements:
    /// - `FetchedData::Trades` → only Kline chart panes
    /// - `FetchedData::BubbleSummary` → only Kline chart panes
    /// - `FetchedData::Klines` → only Kline chart panes
    /// - `FetchedData::OI` → only Kline chart panes
    pub fn supports_fetched_data(&self, data: &crate::connector::fetcher::FetchedData) -> bool {
        use crate::connector::fetcher::FetchedData;
        match data {
            FetchedData::Trades { .. }
            | FetchedData::BubbleSummary { .. }
            | FetchedData::Klines { .. }
            | FetchedData::OI { .. } => {
                matches!(self.content, Content::Kline { chart: Some(_), .. })
            }
        }
    }

    /// Check if this pane supports a specific fetch range for backfill.
    pub fn supports_fetch_range(&self, fetch: &crate::connector::fetcher::FetchRange) -> bool {
        use crate::connector::fetcher::FetchRange;
        match fetch {
            FetchRange::Trades(_, _)
            | FetchRange::BubbleSummary { .. }
            | FetchRange::Kline(_, _)
            | FetchRange::OpenInterest { .. } => {
                matches!(self.content, Content::Kline { chart: Some(_), .. })
            }
        }
    }

    fn show_modal_with_focus(&mut self, requested_modal: Modal) -> Option<Effect> {
        let should_toggle_close = match (&self.modal, &requested_modal) {
            (Some(Modal::StreamModifier(open)), Modal::StreamModifier(req)) => {
                open.view_mode == req.view_mode
            }
            (Some(open), req) => core::mem::discriminant(open) == core::mem::discriminant(req),
            _ => false,
        };

        if should_toggle_close {
            self.modal = None;
            return None;
        }

        let focus_widget_id = match &requested_modal {
            Modal::Indicators => {
                self.indicator_menu.open();
                Some(self.indicator_menu.search_id.clone())
            }
            Modal::MiniTickersList(m) | Modal::GexLiquidityReference(m) => {
                Some(m.search_box_id.clone())
            }
            _ => None,
        };

        self.modal = Some(requested_modal);
        focus_widget_id.map(Effect::FocusWidget)
    }

    pub fn invalidate(&mut self, now: Instant) -> Option<Action> {
        match &mut self.content {
            Content::Heatmap { chart, .. } => chart
                .as_mut()
                .and_then(|c| c.invalidate(Some(now)).map(Action::Chart)),
            Content::Kline { chart, .. } => chart
                .as_mut()
                .and_then(|c| c.invalidate(Some(now)).map(Action::Chart)),
            Content::TimeAndSales(panel) => panel
                .as_mut()
                .and_then(|p| p.invalidate(Some(now)).map(Action::Panel)),
            Content::Ladder(panel) => panel
                .as_mut()
                .and_then(|p| p.invalidate(Some(now)).map(Action::Panel)),
            Content::Starter | Content::News(_) => None,
            Content::Comparison(chart) => chart
                .as_mut()
                .and_then(|c| c.invalidate(Some(now)).map(Action::Chart)),
            Content::ShaderHeatmap { chart, .. } => chart
                .as_mut()
                .and_then(|c| c.invalidate(Some(now)).map(Action::Chart)),
            Content::Gex { .. } => None,
        }
    }

    pub fn park_for_inactive_layout(&mut self) {
        if let Content::ShaderHeatmap { chart, .. } = &mut self.content {
            *chart = None;
            self.status = Status::Ready;
        }
    }

    pub fn update_interval(&self) -> Option<u64> {
        match &self.content {
            Content::Kline { .. } | Content::Comparison(_) | Content::Gex { .. } => Some(1000),
            Content::Heatmap { chart, .. } => {
                if let Some(chart) = chart {
                    chart.basis_interval()
                } else {
                    None
                }
            }
            Content::Ladder(_) | Content::TimeAndSales(_) => Some(100),
            Content::ShaderHeatmap { .. } => None,
            Content::Starter | Content::News(_) => None,
        }
    }

    pub fn last_tick(&self) -> Option<Instant> {
        self.content.last_tick()
    }

    pub fn tick(&mut self, now: Instant) -> Option<Action> {
        let invalidate_interval: Option<u64> = self.update_interval();
        let last_tick: Option<Instant> = self.last_tick();

        if let Some(streams) = self.streams.due_streams_to_resolve(now) {
            log::debug!(
                "STREAM PaneResolveDue | pane={} waiting_streams={}",
                fetcher::short_id(self.id),
                streams.len()
            );
            return Some(Action::ResolveStreams(streams));
        }

        if !self.content.initialized() {
            log::debug!(
                "CHART ResolveContent | pane={} content={} reason=uninitialized",
                fetcher::short_id(self.id),
                self.content
            );
            return Some(Action::ResolveContent);
        }

        match (invalidate_interval, last_tick) {
            (Some(interval_ms), Some(previous_tick_time)) => {
                if interval_ms > 0 {
                    let interval_duration = std::time::Duration::from_millis(interval_ms);
                    if now.duration_since(previous_tick_time) >= interval_duration {
                        log::trace!(
                            "CHART Invalidate | pane={} interval_ms={interval_ms} reason=elapsed",
                            fetcher::short_id(self.id)
                        );
                        return self.invalidate(now);
                    }
                }
            }
            (Some(interval_ms), None) => {
                if interval_ms > 0 {
                    log::debug!(
                        "CHART Invalidate | pane={} interval_ms={interval_ms} reason=no_last_tick",
                        fetcher::short_id(self.id)
                    );
                    return self.invalidate(now);
                }
            }
            (None, _) => {
                log::trace!(
                    "CHART Invalidate | pane={} reason=no_interval",
                    fetcher::short_id(self.id)
                );
                return self.invalidate(now);
            }
        }

        None
    }

    pub fn unique_id(&self) -> uuid::Uuid {
        self.id
    }

    pub fn apply_synced_settings(
        &mut self,
        studies: &Option<data::chart::Study>,
        clusters: &Option<data::chart::kline::ClusterKind>,
    ) {
        if let Some(studies) = studies {
            self.content.update_studies(studies.clone());
        }
        if let Some(cluster_kind) = clusters
            && let Content::Kline { chart, kind, .. } = &mut self.content
            && let Some(c) = chart
        {
            c.set_cluster_kind(*cluster_kind);
            *kind = c.kind.clone();
        }
    }
}

impl Default for State {
    fn default() -> Self {
        Self {
            id: uuid::Uuid::new_v4(),
            modal: None,
            indicator_menu: crate::indicators::State::default(),
            content: Content::Starter,
            settings: Settings::default(),
            streams: ResolvedStream::waiting(vec![]),
            notifications: vec![],
            status: Status::Ready,
            link_group: None,
            gex_liquidity_missing_logged: false,
        }
    }
}

fn by_basis_default<T>(
    basis: Option<Basis>,
    default_tf: Timeframe,
    on_time: impl FnOnce(Timeframe) -> T,
    on_tick: impl FnOnce() -> T,
) -> T {
    match basis.unwrap_or(Basis::Time(default_tf)) {
        Basis::Time(tf) => on_time(tf),
        Basis::Tick(_) => on_tick(),
    }
}

#[cfg(test)]
mod tests {
    use super::view::should_show_popout_button;
    use super::*;
    use crate::{
        screen::dashboard::tickers_table::TickersTable,
        window::{self, Window},
    };
    use data::{UserTimezone, chart::indicator::KlineIndicator};
    use exchange::{Ticker, adapter::Exchange};
    use iced::{Element, Theme};

    fn ticker() -> TickerInfo {
        TickerInfo::new(
            Ticker::new("BTCUSDT", Exchange::BinanceLinear),
            0.01,
            0.001,
            None,
        )
    }

    #[test]
    fn tape_picker_and_restore_keep_source_order_and_protect_the_primary() {
        use crate::modal::pane::mini_tickers_list::{Message as PickerMessage, RowSelection};
        let primary = ticker();
        let other = TickerInfo::new(
            Ticker::new("ETHUSDT", Exchange::BinanceSpot),
            0.1,
            0.01,
            None,
        );
        let mut state = State::default();
        state.set_content_and_streams(vec![primary], ContentKind::TimeAndSales);
        state.modal = Some(Modal::MiniTickersList(Default::default()));
        let select = |state: &mut State, selection| {
            state.update(Event::MiniTickersListInteraction(
                PickerMessage::RowSelected(selection),
            ))
        };
        assert!(matches!(
            select(&mut state, RowSelection::Add(other)),
            Some(Effect::RefreshStreams)
        ));
        assert!(select(&mut state, RowSelection::Add(other)).is_none());
        assert!(select(&mut state, RowSelection::Remove(primary)).is_none());
        let restored =
            state.set_content_and_streams(vec![primary, other], ContentKind::TimeAndSales);
        assert_eq!(
            restored,
            [
                StreamKind::Trades {
                    ticker_info: primary
                },
                StreamKind::Trades { ticker_info: other }
            ]
        );
        assert!(matches!(
            select(&mut state, RowSelection::Remove(other)),
            Some(Effect::RefreshStreams)
        ));
        assert!(
            matches!(state.stream_pair_kind(), Some(StreamPairKind::SingleSource(t)) if t == primary)
        );
    }

    #[test]
    fn restored_tape_keeps_its_primary_and_retries_unavailable_secondaries() {
        let primary = ticker();
        let secondary = TickerInfo::new(
            exchange::Ticker::new("ETHUSDT", primary.exchange()),
            0.1,
            0.001,
            None,
        );
        let configured = [primary, secondary]
            .map(|info| PersistStreamKind::Trades {
                ticker: info.ticker,
            })
            .to_vec();
        let mut state = State::from_config(
            Content::TimeAndSales(None),
            configured.clone(),
            Settings::default(),
            None,
        );

        assert!(
            state
                .restore_tape_sources(configured.clone(), |ticker| (*ticker == secondary.ticker)
                    .then_some(secondary))
                .is_err()
        );
        assert!(state.stream_pair().is_none());
        assert_eq!(
            state.restore_tape_sources(configured.clone(), |ticker| (*ticker == primary.ticker)
                .then_some(primary)),
            Ok(true)
        );
        assert!(matches!(state.content, Content::TimeAndSales(Some(_))));
        assert_eq!(state.stream_pair(), Some(primary));
        assert_eq!(state.streams.clone().into_waiting(), configured);
        assert_eq!(
            state.restore_tape_sources(configured.clone(), |ticker| (*ticker == secondary.ticker)
                .then_some(secondary)),
            Ok(true)
        );
        assert!(
            matches!(state.stream_pair_kind(), Some(StreamPairKind::MultiSource(tickers)) if tickers == [primary, secondary])
        );
    }

    #[test]
    fn removed_unavailable_ticker_is_not_readded_by_a_queued_retry() {
        let primary = ticker();
        let secondary = exchange::Ticker::new("ETHUSDT", primary.exchange());
        let configured = vec![
            PersistStreamKind::Trades {
                ticker: primary.ticker,
            },
            PersistStreamKind::Trades { ticker: secondary },
        ];
        let mut state = State::from_config(
            Content::TimeAndSales(None),
            configured.clone(),
            Settings::default(),
            None,
        );
        assert_eq!(
            state.restore_tape_sources(configured.clone(), |ticker| (*ticker == primary.ticker)
                .then_some(primary)),
            Ok(true)
        );
        assert!(matches!(
            state.update(Event::RemoveUnavailableTapeTicker(secondary)),
            Some(Effect::RefreshStreams)
        ));
        assert_eq!(
            state.restore_tape_sources(configured, |_| unreachable!()),
            Ok(false)
        );
        assert_eq!(
            state.streams.clone().into_waiting(),
            [PersistStreamKind::Trades {
                ticker: primary.ticker
            }]
        );
    }

    fn gex_state(config: data::chart::gex::Config) -> State {
        let reference = ticker();
        State::from_config(
            Content::Gex {
                chart: Some(GexChart::new(
                    exchange::options::OptionsUnderlying::Btc,
                    Some(config),
                    Some(reference),
                )),
                underlying: exchange::options::OptionsUnderlying::Btc,
                liquidity_reference: Some(reference),
                liquidity_reference_source: Some(GexLiquidityReferenceSource::Persisted),
                unsupported: false,
            },
            Vec::new(),
            Settings::default(),
            None,
        )
    }

    #[test]
    fn indicator_browser_selection_is_separate_from_idempotent_activation() {
        use crate::indicators::Action;
        let mut state = State::default();
        let streams = state.set_content_and_streams(vec![ticker()], ContentKind::CandlestickChart);
        state.streams = ResolvedStream::Ready(streams);
        let before = match &state.content {
            Content::Kline { indicators, .. } => indicators.clone(),
            _ => vec![],
        };
        state.update(Event::IndicatorMenu(Action::Select(
            KlineIndicator::Rsi.into(),
        )));
        assert_eq!(
            match &state.content {
                Content::Kline { indicators, .. } => indicators.clone(),
                _ => vec![],
            },
            before
        );
        for _ in 0..2 {
            state.update(Event::IndicatorMenu(Action::Enable {
                indicator: KlineIndicator::Rsi.into(),
                enabled: true,
            }));
        }
        assert!(state.content.indicator_enabled(KlineIndicator::Rsi.into()));
        let Content::Kline {
            chart: Some(chart),
            indicators,
            ..
        } = &state.content
        else {
            panic!("chart missing")
        };
        assert!(chart.indicator_enabled(KlineIndicator::Rsi));
        assert_eq!(
            indicators
                .iter()
                .filter(|id| **id == KlineIndicator::Rsi)
                .count(),
            1
        );
        state.update(Event::IndicatorMenu(Action::Enable {
            indicator: KlineIndicator::BarAnalysis.into(),
            enabled: true,
        }));
        assert!(
            !state
                .content
                .indicator_enabled(KlineIndicator::BarAnalysis.into())
        );
        state.update(Event::IndicatorMenu(Action::Enable {
            indicator: UiIndicator::Heatmap(HeatmapIndicator::Volume),
            enabled: true,
        }));
        for _ in 0..2 {
            state.update(Event::IndicatorMenu(Action::Enable {
                indicator: KlineIndicator::Rsi.into(),
                enabled: false,
            }));
        }
        assert!(!state.content.indicator_enabled(KlineIndicator::Rsi.into()));
        assert!(matches!(
            state.update(Event::ShowModal(Modal::Indicators)),
            Some(Effect::FocusWidget(_))
        ));
        assert_eq!(state.modal, Some(Modal::Indicators));
        state.update(Event::ShowModal(Modal::Indicators));
        assert!(state.modal.is_none());
    }

    #[test]
    #[ignore = "requires GPU rendering"]
    fn render_gex_responsive_header() {
        use iced::advanced::{
            Layout, layout,
            renderer::{Headless, Renderer as _},
            widget::Tree,
        };
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let mut renderer = runtime
            .block_on(<iced::Renderer as Headless>::new(
                iced::advanced::renderer::Settings {
                    default_text_size: iced::Pixels(12.0),
                    ..Default::default()
                },
                Some("wgpu"),
            ))
            .expect("headless renderer");
        iced_wgpu::graphics::text::font_system()
            .write()
            .unwrap()
            .load_font(std::borrow::Cow::Borrowed(crate::style::AZERET_MONO_BYTES));
        let mut state = gex_state(data::chart::gex::Config {
            price_range_percent: 100.0,
            ..Default::default()
        });
        use data::chart::gex::{GexFreshness, GexSignModel, GexSnapshot, GexStrike};
        use exchange::options::{OptionsProvider, OptionsUnderlying};
        use std::sync::Arc;
        if let Content::Gex {
            chart: Some(chart), ..
        } = &mut state.content
        {
            let strikes = (50..=150)
                .step_by(5)
                .map(|strike| GexStrike {
                    strike: f64::from(strike),
                    call_gex_1pct: 1.0,
                    put_gex_1pct: -1.0,
                    net_gex_1pct: 0.0,
                    absolute_gamma_1pct: 2.0,
                    call_open_interest: 1.0,
                    put_open_interest: 1.0,
                    expiration_count: 1,
                    gamma_provenance: data::chart::gex::GexGammaProvenance::Derived,
                })
                .collect::<Vec<_>>();
            chart.set_snapshot(
                Some(Arc::new(GexSnapshot {
                    provider: OptionsProvider::Deribit,
                    underlying: OptionsUnderlying::Btc,
                    model: GexSignModel::CallPutOiProxy,
                    expiry_filter: data::chart::gex::GexExpiryFilter::SevenDays,
                    gamma_source: data::chart::gex::GexGammaSource::BlackScholesDerived,
                    gamma_provenance: data::chart::gex::GexGammaProvenance::Derived,
                    source_spot: 100.0,
                    observed_at: UnixMs::new(1),
                    calculated_at: UnixMs::new(1),
                    net_gex_1pct: Some(0.0),
                    absolute_gex_1pct: 1.0,
                    call_wall: Some(120.0),
                    put_wall: Some(80.0),
                    gamma_flip: Some(95.0),
                    intrinsic_stress: Default::default(),
                    gamma_vega: Default::default(),
                    strikes: strikes.into(),
                    expiry_strikes: Arc::default(),
                    scenario_curve: Arc::default(),
                    scale_p95: 2.0,
                    proxy: None,
                })),
                GexFreshness::Fresh,
                None,
            );
        }
        let (grid, id) = pane_grid::State::new(());
        let main_window = Window::new(window::Id::unique());
        let handles =
            exchange::adapter::AdapterHandles::spawn_venues(&reqwest::Client::new(), [], None);
        let (tickers, _) = TickersTable::new(handles, data::MarketMetadata::default());
        let theme: Theme = data::Theme::default().into();
        std::fs::create_dir_all("target/gex-layout").unwrap();
        for width in [180, 220, 320, 480, 760, 960] {
            let bounds = iced::Rectangle::with_size(iced::Size::new(width as f32, 32.0));
            renderer.reset(bounds);
            let mut element = state.view_gex_title(id, 2, false, false, true);
            let mut tree = Tree::new(element.as_widget());
            tree.diff(element.as_widget_mut());
            let node = element.as_widget_mut().layout(
                &mut tree,
                &renderer,
                &layout::Limits::new(iced::Size::ZERO, bounds.size()),
            );
            fn verify(layout: Layout<'_>, width: f32) {
                let bounds = layout.bounds();
                assert!(
                    bounds.x >= -0.5 && bounds.x + bounds.width <= width + 0.5,
                    "Header child outside {width}px pane: {bounds:?}"
                );
                for child in layout.children() {
                    verify(child, width);
                }
            }
            verify(Layout::new(&node), width as f32);
            let window = iced_core::window::Headless;
            let mut bus = iced_core::shell::Bus::new();
            let mut shell =
                iced_core::Shell::new(&window, iced_core::shell::Waker::noop(), &mut bus);
            element.as_widget_mut().update(
                &mut tree,
                &iced::Event::Window(iced::window::Event::RedrawRequested(
                    std::time::Instant::now(),
                )),
                Layout::new(&node),
                iced::mouse::Cursor::Unavailable,
                &renderer,
                &mut shell,
                &bounds,
            );
            element.as_widget().draw(
                &tree,
                &mut renderer,
                &theme,
                &iced::advanced::renderer::Style {
                    text_color: theme.palette().background.base.text,
                },
                Layout::new(&node),
                iced::mouse::Cursor::Unavailable,
                &bounds,
            );
            let bytes = Headless::screenshot(
                &mut renderer,
                iced::Size::new(width, 32),
                1.0,
                theme.palette().background.base.color,
            );
            std::fs::write(format!("target/gex-layout/header-{width}x32.rgba"), bytes).unwrap();
            for height in [420, 700] {
                let bounds =
                    iced::Rectangle::with_size(iced::Size::new(width as f32, height as f32));
                renderer.reset(bounds);
                let mut full: Element<'_, Message> = pane_grid::PaneGrid::new(&grid, |id, _, _| {
                    state.view(
                        id,
                        2,
                        false,
                        false,
                        main_window.id,
                        &main_window,
                        UserTimezone::Local,
                        &tickers,
                        true,
                    )
                })
                .into();
                let mut tree = Tree::new(full.as_widget());
                tree.diff(full.as_widget_mut());
                let node = full.as_widget_mut().layout(
                    &mut tree,
                    &renderer,
                    &layout::Limits::new(iced::Size::ZERO, bounds.size()),
                );
                let pane_node = &node.children()[0];
                assert!(
                    pane_node.children()[0].size().height <= 32.0,
                    "GEX title consumed the chart height"
                );
                assert!(
                    pane_node.children()[1].size().height >= height as f32 - 40.0,
                    "GEX chart has no usable body height"
                );
                let mut bus = iced_core::shell::Bus::new();
                let mut shell =
                    iced_core::Shell::new(&window, iced_core::shell::Waker::noop(), &mut bus);
                full.as_widget_mut().update(
                    &mut tree,
                    &iced::Event::Window(iced::window::Event::RedrawRequested(
                        std::time::Instant::now(),
                    )),
                    Layout::new(&node),
                    iced::mouse::Cursor::Unavailable,
                    &renderer,
                    &mut shell,
                    &bounds,
                );
                full.as_widget().draw(
                    &tree,
                    &mut renderer,
                    &theme,
                    &iced::advanced::renderer::Style {
                        text_color: theme.palette().background.base.text,
                    },
                    Layout::new(&node),
                    iced::mouse::Cursor::Unavailable,
                    &bounds,
                );
                let bytes = Headless::screenshot(
                    &mut renderer,
                    iced::Size::new(width, height),
                    1.0,
                    theme.palette().background.base.color,
                );
                std::fs::write(
                    format!("target/gex-layout/full-pane-{width}x{height}.rgba"),
                    bytes,
                )
                .unwrap();
            }
        }
    }

    #[test]
    fn popout_button_hidden_in_embedded_mode() {
        // Explicit embedded mode: no popout button even with multiple panes
        assert!(!should_show_popout_button(2, false, false));
        assert!(!should_show_popout_button(3, false, false));
    }

    #[test]
    fn popout_button_shown_in_native_multi_window() {
        // NativeMultiWindow: popout button shown with multiple panes on every desktop platform
        assert!(should_show_popout_button(2, false, true));
        assert!(should_show_popout_button(3, false, true));
    }

    #[test]
    fn popout_button_hidden_for_single_pane() {
        // Single pane: no popout button regardless of mode
        assert!(!should_show_popout_button(1, false, true));
        assert!(!should_show_popout_button(1, false, false));
    }

    #[test]
    fn merge_button_only_for_native_popout() {
        // Merge button shown only when is_popout AND native popout is allowed
        assert!(should_show_popout_button(1, true, true));
        // In embedded mode, no merge button (no native popout windows should exist)
        assert!(!should_show_popout_button(1, true, false));
    }

    #[test]
    fn gex_liquidity_stream_toggles_without_duplicates_or_primary_pair() {
        let mut state = gex_state(data::chart::gex::Config::default());
        assert_eq!(
            state
                .streams
                .ready_iter()
                .expect("ready")
                .filter(|stream| matches!(stream, StreamKind::Depth { .. }))
                .count(),
            1
        );
        assert_eq!(state.stream_pair(), None);
        state.reconcile_gex_liquidity_stream();
        assert_eq!(state.streams.ready_iter().expect("ready").count(), 1);

        let disabled = data::chart::gex::Config {
            show_gamma_liquidity_panel: false,
            ..data::chart::gex::Config::default()
        };
        assert!(
            state
                .content
                .change_visual_config(VisualConfig::Gex(disabled))
        );
        state.reconcile_gex_liquidity_stream();
        assert_eq!(state.streams.ready_iter().expect("ready").count(), 0);

        assert!(
            state
                .content
                .change_visual_config(VisualConfig::Gex(data::chart::gex::Config::default()))
        );
        state.reconcile_gex_liquidity_stream();
        assert_eq!(state.streams.ready_iter().expect("ready").count(), 1);
        assert_eq!(state.stream_pair(), None);
    }

    #[test]
    fn changing_gex_reference_replaces_the_depth_stream() {
        let mut state = gex_state(data::chart::gex::Config::default());
        let old = ticker();
        let next = TickerInfo::new(
            Ticker::new("BTCUSDT", Exchange::BybitLinear),
            0.01,
            0.001,
            None,
        );
        assert!(
            state
                .set_gex_liquidity_reference(Some(next), Some(GexLiquidityReferenceSource::Manual))
        );
        let depth_streams = state
            .streams
            .ready_iter()
            .expect("ready")
            .filter_map(|stream| match stream {
                StreamKind::Depth { ticker_info, .. } => Some(*ticker_info),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(depth_streams, vec![next]);
        assert!(!depth_streams.contains(&old));
        state.reconcile_gex_liquidity_stream();
        assert_eq!(state.streams.ready_iter().expect("ready").count(), 1);
    }

    #[test]
    fn native_gex_asset_can_select_and_attach_a_liquidity_provider() {
        let mut state = gex_state(data::chart::gex::Config::default());
        state.set_gex_liquidity_reference(None, None);
        assert!(
            state
                .update(Event::GexAssetSelected(GexChartAsset::Eth))
                .is_some()
        );
        assert!(
            state
                .update(Event::GexChartInteraction(
                    crate::chart::gex::Message::SelectLiquidityReference,
                ))
                .is_some()
        );
        assert!(matches!(state.modal, Some(Modal::GexLiquidityReference(_))));

        let reference = TickerInfo::new(
            Ticker::new("ETHUSDT", Exchange::BybitLinear),
            0.01,
            0.001,
            None,
        );
        assert!(matches!(
            state.update(Event::MiniTickersListInteraction(
                crate::modal::pane::mini_tickers_list::Message::RowSelected(
                    crate::modal::pane::mini_tickers_list::RowSelection::Switch(reference),
                ),
            )),
            Some(Effect::RefreshStreams)
        ));
        let Content::Gex {
            chart,
            liquidity_reference,
            liquidity_reference_source,
            ..
        } = &state.content
        else {
            panic!("GEX content");
        };
        assert_eq!(*liquidity_reference, Some(reference));
        assert_eq!(
            *liquidity_reference_source,
            Some(GexLiquidityReferenceSource::Manual)
        );
        assert_eq!(
            chart.as_ref().and_then(GexChart::liquidity_reference),
            Some(reference)
        );
        assert!(state.streams.ready_iter().expect("ready").any(|stream| {
            matches!(stream, StreamKind::Depth { ticker_info, .. } if *ticker_info == reference)
        }));
    }

    #[test]
    fn xaut_proxy_keeps_target_spot_depth_stream_when_liquidity_panel_is_hidden() {
        let reference = TickerInfo::new(
            Ticker::new("XAUTUSDT", Exchange::BybitLinear),
            0.01,
            0.001,
            None,
        );
        let config = data::chart::gex::Config {
            show_gamma_liquidity_panel: false,
            ..data::chart::gex::Config::default()
        };
        let mut state = State::from_config(
            Content::Gex {
                chart: Some(GexChart::new(
                    exchange::options::OptionsUnderlying::Gld,
                    Some(config),
                    Some(reference),
                )),
                underlying: exchange::options::OptionsUnderlying::Gld,
                liquidity_reference: Some(reference),
                liquidity_reference_source: Some(GexLiquidityReferenceSource::Persisted),
                unsupported: false,
            },
            Vec::new(),
            Settings::default(),
            None,
        );
        state.reconcile_gex_liquidity_stream();
        let depth_references = state
            .streams
            .ready_iter()
            .expect("ready")
            .filter_map(|stream| match stream {
                StreamKind::Depth { ticker_info, .. } => Some(*ticker_info),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(depth_references, [reference]);
    }

    #[test]
    fn dedicated_gex_chart_can_switch_from_btc_to_xaut_proxy() {
        let mut state = gex_state(data::chart::gex::Config::default());
        let xaut = TickerInfo::new(
            Ticker::new("XAUTUSDT", Exchange::BybitLinear),
            0.01,
            0.001,
            None,
        );
        state.set_content_and_streams(vec![xaut], ContentKind::GexChart);
        let Content::Gex {
            chart,
            underlying,
            liquidity_reference,
            unsupported,
            ..
        } = &state.content
        else {
            panic!("GEX content");
        };
        assert_eq!(*underlying, exchange::options::OptionsUnderlying::Gld);
        assert_eq!(*liquidity_reference, Some(xaut));
        assert_eq!(
            chart.as_ref().and_then(GexChart::liquidity_reference),
            Some(xaut)
        );
        assert!(!unsupported);
    }

    #[test]
    fn gex_asset_selector_contains_supported_native_and_proxy_assets() {
        assert_eq!(
            GexChartAsset::ALL.map(|asset| asset.to_string()),
            ["BTC", "ETH", "SOL", "XAU", "NQ"]
        );

        let mut state = gex_state(data::chart::gex::Config::default());
        assert!(matches!(
            state.update(Event::GexAssetSelected(GexChartAsset::Xau)),
            Some(Effect::RefreshStreams)
        ));
        let Content::Gex {
            chart,
            underlying,
            liquidity_reference,
            ..
        } = &state.content
        else {
            panic!("GEX content");
        };
        assert_eq!(*underlying, exchange::options::OptionsUnderlying::Gld);
        assert_eq!(*liquidity_reference, None);
        assert_eq!(
            chart.as_ref().map(GexChart::underlying),
            Some(exchange::options::OptionsUnderlying::Gld)
        );

        assert!(matches!(
            state.update(Event::GexAssetSelected(GexChartAsset::Sol)),
            Some(Effect::RefreshStreams)
        ));
        let Content::Gex {
            chart,
            underlying,
            unsupported,
            ..
        } = &state.content
        else {
            panic!("GEX content")
        };
        assert_eq!(*underlying, exchange::options::OptionsUnderlying::Sol);
        assert_eq!(
            chart.as_ref().map(GexChart::underlying),
            Some(exchange::options::OptionsUnderlying::Sol)
        );
        assert!(!unsupported);
    }

    fn ticker_on(exchange: Exchange) -> TickerInfo {
        TickerInfo::new(Ticker::new("BTCUSDT", exchange), 0.01, 0.001, None)
    }

    fn has_trade_stream(state: &State) -> bool {
        state
            .streams
            .ready_iter()
            .is_some_and(|mut streams| streams.any(|s| matches!(s, StreamKind::Trades { .. })))
    }

    fn has_kline_stream(state: &State, timeframe: Timeframe) -> bool {
        state.streams.ready_iter().is_some_and(|mut streams| {
            streams.any(|s| {
                matches!(
                    s,
                    StreamKind::Kline {
                        timeframe: tf,
                        ..
                    } if *tf == timeframe
                )
            })
        })
    }

    fn select_basis(
        state: &mut State,
        kind: crate::modal::pane::stream::ModifierKind,
        basis: Basis,
    ) {
        use crate::modal::pane::stream::{Message as StreamMessage, Modifier};
        state.modal = Some(Modal::StreamModifier(Modifier::new(kind)));
        let _ = state.update(Event::StreamModifierChanged(StreamMessage::BasisSelected(
            basis,
        )));
    }

    #[test]
    fn candlestick_basis_change_keeps_trade_stream_for_trade_indicators() {
        use crate::modal::pane::stream::ModifierKind;

        for (exchange, indicators) in [
            (
                Exchange::BinanceLinear,
                &[
                    KlineIndicator::VolumeBubbles,
                    KlineIndicator::SessionVolumeProfile,
                    KlineIndicator::Vwap,
                ][..],
            ),
            (
                Exchange::BybitLinear,
                &[KlineIndicator::CumulativeDelta][..],
            ),
        ] {
            for &indicator in indicators {
                assert!(indicator.requires_trades(exchange));
                let mut state = State::default();
                state.set_content_and_streams(
                    vec![ticker_on(exchange)],
                    ContentKind::CandlestickChart,
                );
                assert!(
                    state
                        .update(Event::ToggleIndicator(indicator.into()))
                        .is_some()
                );
                assert!(has_trade_stream(&state));

                select_basis(
                    &mut state,
                    ModifierKind::Candlestick(Basis::Time(Timeframe::M15)),
                    Basis::Time(Timeframe::M1),
                );

                assert!(has_kline_stream(&state, Timeframe::M1));
                assert!(has_trade_stream(&state), "{indicator:?} on {exchange:?}");
            }
        }
    }

    #[test]
    fn candlestick_basis_change_drops_trade_stream_without_trade_indicators() {
        use crate::modal::pane::stream::ModifierKind;

        let mut state = State::default();
        state.set_content_and_streams(vec![ticker()], ContentKind::CandlestickChart);
        assert!(!has_trade_stream(&state));

        select_basis(
            &mut state,
            ModifierKind::Candlestick(Basis::Time(Timeframe::M15)),
            Basis::Time(Timeframe::M1),
        );

        assert!(has_kline_stream(&state, Timeframe::M1));
        assert!(!has_trade_stream(&state));
    }

    #[test]
    fn toggling_trade_indicator_reconciles_trade_stream() {
        let mut state = State::default();
        state.set_content_and_streams(vec![ticker()], ContentKind::CandlestickChart);
        let indicator: UiIndicator = KlineIndicator::SessionVolumeProfile.into();

        assert!(state.update(Event::ToggleIndicator(indicator)).is_some());
        assert!(has_trade_stream(&state));
        assert!(state.update(Event::ToggleIndicator(indicator)).is_some());
        assert!(!has_trade_stream(&state));
    }

    #[test]
    fn footprint_basis_change_keeps_trade_stream() {
        use crate::modal::pane::stream::ModifierKind;

        let mut state = State::default();
        state.set_content_and_streams(vec![ticker()], ContentKind::FootprintChart);
        assert!(has_trade_stream(&state));

        select_basis(
            &mut state,
            ModifierKind::Footprint(Basis::Time(Timeframe::M5), exchange::TickMultiplier(1)),
            Basis::Time(Timeframe::M1),
        );

        assert!(has_kline_stream(&state, Timeframe::M1));
        assert!(has_trade_stream(&state));
    }
}
