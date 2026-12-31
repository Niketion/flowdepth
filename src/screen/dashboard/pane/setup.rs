use crate::{
    chart::{comparison::ComparisonChart, gex::GexChart, kline::KlineChart},
    connector::{ResolvedStream, fetcher},
    screen::dashboard::panel::{ladder::Ladder, timeandsales::TimeAndSales},
    widget::{chart::heatmap::HeatmapShader, toast::Toast},
};
use data::{
    chart::{Basis, heatmap::HeatmapStudy, indicator::HeatmapIndicator},
    layout::pane::{ContentKind, PaneSetup, VisualConfig},
};
use exchange::{
    Kline, OpenInterest, PushFrequency, StreamPairKind, TickMultiplier, TickerInfo, Timeframe,
    UnixMs, adapter::StreamKind,
};

use super::{Content, GexLiquidityReferenceSource, State, Status};

impl State {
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
    pub(super) fn warn_volume_profile_fetch_support(&mut self) {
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
            self.setup_news_content(kind);
            return Vec::new();
        }

        let base_ticker = tickers[0];
        if kind == ContentKind::GexChart {
            return self.setup_gex_chart(base_ticker);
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

        let (content, streams) = match kind {
            ContentKind::HeatmapChart => self.plan_heatmap(&derived_plan),
            ContentKind::FootprintChart => self.plan_footprint(kind, &derived_plan),
            ContentKind::CandlestickChart => {
                self.plan_candlestick(kind, base_ticker, &derived_plan)
            }
            ContentKind::TimeAndSales => self.plan_time_and_sales(&tickers),
            ContentKind::Ladder => self.plan_ladder(&derived_plan),
            ContentKind::ComparisonChart => self.plan_comparison(&tickers, &derived_plan),
            ContentKind::ShaderHeatmap => self.plan_shader_heatmap(base_ticker, &derived_plan),
            ContentKind::Starter => (Content::Starter, Vec::new()),
            ContentKind::GexChart | ContentKind::NewsTracker => {
                unreachable!("handled before stream planning")
            }
        };

        self.content = content;
        self.streams = ResolvedStream::Ready(streams.clone());
        self.log_stream_plan(kind, &base_ticker, &streams);

        streams
    }

    fn setup_news_content(&mut self, kind: ContentKind) {
        if !matches!(self.content, Content::News(_)) {
            self.content = Content::placeholder(kind);
        }
        self.streams = ResolvedStream::Ready(Vec::new());
    }

    fn setup_gex_chart(&mut self, base_ticker: TickerInfo) -> Vec<StreamKind> {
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
        let liquidity_reference = resolved.and_then(|_| {
            existing_reference
                .filter(|reference| {
                    exchange::options::resolve_gex_source(reference.ticker)
                        .is_some_and(|source| source.source_underlying() == underlying)
                })
                .or(Some(base_ticker))
        });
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
        self.streams
            .ready_iter()
            .map(|streams| streams.copied().collect())
            .unwrap_or_default()
    }

    fn plan_heatmap(&self, derived_plan: &PaneSetup) -> (Content, Vec<StreamKind>) {
        let content = Content::new_heatmap(
            &self.content,
            derived_plan.ticker_info,
            &self.settings,
            derived_plan.price_step,
        );

        let streams = vec![depth_stream(derived_plan), trades_stream(derived_plan)];

        (content, streams)
    }

    fn plan_footprint(
        &self,
        kind: ContentKind,
        derived_plan: &PaneSetup,
    ) -> (Content, Vec<StreamKind>) {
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
                    trades_stream(derived_plan),
                    kline_stream(derived_plan.ticker_info, tf),
                ]
            },
            || vec![trades_stream(derived_plan)],
        );

        (content, streams)
    }

    fn plan_candlestick(
        &self,
        kind: ContentKind,
        base_ticker: TickerInfo,
        derived_plan: &PaneSetup,
    ) -> (Content, Vec<StreamKind>) {
        let content = Content::new_kline(
            kind,
            &self.content,
            derived_plan.ticker_info,
            &self.settings,
            base_ticker.min_ticksize.into(),
        );

        let trade_overlay_enabled =
            kline_trade_overlay_enabled(&self.content, derived_plan.ticker_info.exchange());

        let time_basis_stream = |tf| {
            let mut streams = vec![kline_stream(derived_plan.ticker_info, tf)];
            if trade_overlay_enabled {
                streams.push(trades_stream(derived_plan));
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
                ..*derived_plan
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

    fn plan_time_and_sales(&self, tickers: &[TickerInfo]) -> (Content, Vec<StreamKind>) {
        let config = self
            .settings
            .visual_config
            .clone()
            .and_then(|cfg| cfg.time_and_sales());
        let content = Content::TimeAndSales(Some(TimeAndSales::new(config, tickers)));

        let streams = tickers
            .iter()
            .map(|&ticker_info| StreamKind::Trades { ticker_info })
            .collect();

        (content, streams)
    }

    fn plan_ladder(&self, derived_plan: &PaneSetup) -> (Content, Vec<StreamKind>) {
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

        let streams = vec![depth_stream(derived_plan), trades_stream(derived_plan)];

        (content, streams)
    }

    fn plan_comparison(
        &mut self,
        tickers: &[TickerInfo],
        derived_plan: &PaneSetup,
    ) -> (Content, Vec<StreamKind>) {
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
        let content = Content::Comparison(Some(ComparisonChart::new(basis, tickers, config)));

        let streams = tickers
            .iter()
            .copied()
            .map(|ti| kline_stream(ti, timeframe))
            .collect();

        (content, streams)
    }

    fn plan_shader_heatmap(
        &self,
        base_ticker: TickerInfo,
        derived_plan: &PaneSetup,
    ) -> (Content, Vec<StreamKind>) {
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

        let streams = vec![depth_stream(derived_plan), trades_stream(derived_plan)];

        (content, streams)
    }

    fn log_stream_plan(&self, kind: ContentKind, base_ticker: &TickerInfo, streams: &[StreamKind]) {
        let final_trade_overlays =
            kline_trade_overlay_enabled(&self.content, base_ticker.exchange());

        log::info!(
            "STREAM PaneContent | pane={} content={kind:?} base_ticker={} basis={:?} tick_multiplier={:?} streams={}",
            fetcher::short_id(self.id),
            fetcher::format_ticker(base_ticker),
            self.settings.selected_basis,
            self.settings.tick_multiply,
            fetcher::format_streams(streams)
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
                fetcher::format_streams(streams)
            );
        }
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
                    let favorite_drawing_tools = chart.favorite_drawing_tools().to_vec();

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
                    chart.set_favorite_drawing_tools(&favorite_drawing_tools);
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

    pub(super) fn has_stream(&self) -> bool {
        match &self.streams {
            ResolvedStream::Ready(streams) => !streams.is_empty(),
            ResolvedStream::PartiallyReady { .. } => true,
            ResolvedStream::Waiting { streams, .. } => !streams.is_empty(),
            ResolvedStream::Blocked { streams, .. } => !streams.is_empty(),
        }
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
}

fn kline_stream(ticker_info: TickerInfo, timeframe: Timeframe) -> StreamKind {
    StreamKind::Kline {
        ticker_info,
        timeframe,
    }
}

fn depth_stream(derived_plan: &PaneSetup) -> StreamKind {
    StreamKind::Depth {
        ticker_info: derived_plan.ticker_info,
        depth_aggr: derived_plan.depth_aggr,
        push_freq: derived_plan.push_freq,
    }
}

fn trades_stream(derived_plan: &PaneSetup) -> StreamKind {
    StreamKind::Trades {
        ticker_info: derived_plan.ticker_info,
    }
}

fn kline_trade_overlay_enabled(content: &Content, exchange: exchange::adapter::Exchange) -> bool {
    matches!(
        content,
        Content::Kline { indicators, drawings, chart, .. }
            if indicators.iter().any(|indicator| indicator.requires_trades(exchange))
                || chart.as_ref().is_some_and(|chart| chart.has_fixed_volume_profiles())
                || drawings.iter().any(|drawing| matches!(
                    drawing.geometry,
                    data::chart::kline::drawing::DrawingGeometry::FixedRangeVolumeProfile { .. }
                ))
    )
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
