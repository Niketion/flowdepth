use super::{Dashboard, Message, pane};
use crate::connector::{ResolvedStream, fetcher};
use crate::window;
use data::layout::pane::{ContentKind, MarketSource, VisualConfig};
use data::stream::PersistStreamKind;
use exchange::{
    TickerInfo,
    adapter::{AdapterHandles, StreamKind},
};
use iced::Task;

impl Dashboard {
    fn pane_workspace_market_ticker(state: &pane::State) -> Option<TickerInfo> {
        state.stream_pair().or_else(|| {
            state
                .gex_liquidity_resolution()
                .and_then(|(_, reference, _)| reference)
        })
    }

    pub(super) fn resolve_workspace_market(
        &self,
        main_window: window::Id,
        exclude_pane_id: Option<uuid::Uuid>,
    ) -> Option<TickerInfo> {
        self.workspace_market.or_else(|| {
            self.iter_all_panes(main_window)
                .filter(|(_, _, state)| {
                    Some(state.unique_id()) != exclude_pane_id
                        && state.market_source() == MarketSource::Workspace
                })
                .find_map(|(_, _, state)| Self::pane_workspace_market_ticker(state))
        })
    }

    pub fn switch_workspace_market(
        &mut self,
        handles: &AdapterHandles,
        main_window: window::Id,
        target: TickerInfo,
    ) -> Task<Message> {
        self.workspace_market = Some(target);
        let pane_ids: Vec<uuid::Uuid> = self
            .iter_all_panes(main_window)
            .filter(|(_, _, state)| state.market_source() == MarketSource::Workspace)
            .map(|(_, _, state)| state.unique_id())
            .collect();
        let mut fetch_tasks = Vec::new();
        for pane_id in pane_ids {
            let streams = self.apply_workspace_market_to_pane(main_window, pane_id, target);
            for stream in streams {
                if matches!(stream, StreamKind::Kline { .. }) {
                    fetch_tasks.push(
                        fetcher::kline_fetch_task(
                            handles.clone(),
                            self.layout_id,
                            pane_id,
                            stream,
                            None,
                            None,
                        )
                        .map(Message::from),
                    );
                }
            }
        }
        self.reconcile_gex_liquidity_references(main_window);
        let _ = self.refresh_streams(main_window);
        Task::batch(fetch_tasks)
    }

    pub fn apply_workspace_market_to_pane(
        &mut self,
        main_window: window::Id,
        pane_id: uuid::Uuid,
        target: TickerInfo,
    ) -> Vec<StreamKind> {
        let is_workspace = self
            .get_mut_pane_state_by_uuid(main_window, pane_id)
            .is_some_and(|state| state.market_source() == MarketSource::Workspace);
        if !is_workspace {
            return Vec::new();
        }
        self.trade_fetches.cancel_pane(pane_id);
        let favorites = self.favorite_drawing_tools.clone();
        let Some(state) = self.get_mut_pane_state_by_uuid(main_window, pane_id) else {
            return Vec::new();
        };
        let kind = state.content.kind();
        match kind {
            ContentKind::CandlestickChart
            | ContentKind::FootprintChart
            | ContentKind::HeatmapChart
            | ContentKind::ShaderHeatmap
            | ContentKind::Ladder
            | ContentKind::TimeAndSales => {
                let streams = state.set_content_and_streams(vec![target], kind);
                state.sync_favorite_drawing_tools(&favorites);
                state.status = pane::Status::Ready;
                streams
            }
            ContentKind::GexChart => {
                Self::apply_gex_workspace_market(state, target);
                state.status = pane::Status::Ready;
                Vec::new()
            }
            ContentKind::ComparisonChart => {
                let streams = Self::apply_comparison_workspace_market(state, target);
                state.status = pane::Status::Ready;
                streams
            }
            ContentKind::NewsTracker => {
                if let pane::Content::News(news) = &mut state.content {
                    let (symbol, _) = target.ticker.display_symbol_and_type();
                    news.config.workspace_asset = Some(data::news::normalize_asset(&symbol));
                    news.refresh_feed_requests_cache();
                }
                state.status = pane::Status::Ready;
                Vec::new()
            }
            ContentKind::Starter => Vec::new(),
        }
    }

    fn apply_gex_workspace_market(state: &mut pane::State, target: TickerInfo) {
        let config = match &state.content {
            pane::Content::Gex { chart, .. } => chart.as_ref().map(|chart| *chart.config()),
            _ => None,
        }
        .or_else(|| {
            state
                .settings
                .visual_config
                .as_ref()
                .and_then(VisualConfig::gex)
        });
        if let Some(config) = config {
            state.settings.visual_config = Some(VisualConfig::Gex(config));
        }
        if let Some(source) = exchange::options::resolve_gex_source(target.ticker) {
            let underlying = source.source_underlying();
            state.content = pane::Content::Gex {
                chart: Some(crate::chart::gex::GexChart::new(
                    underlying,
                    config,
                    Some(target),
                )),
                underlying,
                liquidity_reference: Some(target),
                liquidity_reference_source: Some(pane::GexLiquidityReferenceSource::Manual),
                unsupported: false,
            };
        } else {
            log::warn!(
                "GEX UnsupportedUnderlying symbol={}",
                target.ticker.display_symbol_and_type().0
            );
            state.content = pane::Content::Gex {
                chart: None,
                underlying: exchange::options::OptionsUnderlying::Btc,
                liquidity_reference: None,
                liquidity_reference_source: None,
                unsupported: true,
            };
        }
        state.streams = ResolvedStream::Ready(Vec::new());
        state.reconcile_gex_liquidity_stream();
    }

    fn apply_comparison_workspace_market(
        state: &mut pane::State,
        target: TickerInfo,
    ) -> Vec<StreamKind> {
        let previous = match &state.content {
            pane::Content::Comparison(Some(chart)) => {
                state.settings.visual_config =
                    Some(VisualConfig::Comparison(chart.serializable_config()));
                chart.selected_tickers().to_vec()
            }
            pane::Content::Comparison(None) => {
                Self::retarget_uninitialized_comparison(state, target);
                return Vec::new();
            }
            _ => Vec::new(),
        };
        let tickers = if let Some(old_primary) = previous.first().copied() {
            let target_was_secondary = previous
                .iter()
                .skip(1)
                .any(|ticker| ticker.ticker == target.ticker);
            if target_was_secondary && old_primary.ticker != target.ticker {
                let swap_index = previous
                    .iter()
                    .skip(1)
                    .position(|ticker| ticker.ticker == target.ticker)
                    .map(|index| index + 1);
                if let Some(swap_index) = swap_index {
                    Self::swap_comparison_visual_identity(state, old_primary.ticker, target.ticker);
                    let mut tickers = previous;
                    tickers[0] = target;
                    tickers[swap_index] = old_primary;
                    dedup_tickers(tickers)
                } else {
                    vec![target]
                }
            } else {
                let mut tickers = previous;
                tickers[0] = target;
                dedup_tickers(tickers)
            }
        } else {
            vec![target]
        };
        state.set_content_and_streams(tickers, ContentKind::ComparisonChart)
    }

    fn retarget_uninitialized_comparison(state: &mut pane::State, target: TickerInfo) {
        let configured: Vec<PersistStreamKind> = match &state.streams {
            ResolvedStream::Waiting { streams, .. } | ResolvedStream::Blocked { streams, .. } => {
                streams.clone()
            }
            ResolvedStream::PartiallyReady { configured, .. } => configured.clone(),
            ResolvedStream::Ready(streams) => streams
                .iter()
                .cloned()
                .map(PersistStreamKind::from)
                .collect(),
        };
        let mut configured_tickers: Vec<exchange::Ticker> = Vec::new();
        for stream in &configured {
            let ticker = stream.ticker();
            if !configured_tickers.contains(&ticker) {
                configured_tickers.push(ticker);
            }
        }
        let Some(&old_primary) = configured_tickers.first() else {
            return;
        };
        if old_primary == target.ticker {
            return;
        }
        let target_was_secondary = configured_tickers
            .iter()
            .skip(1)
            .any(|ticker| *ticker == target.ticker);
        if target_was_secondary {
            Self::swap_comparison_visual_identity(state, old_primary, target.ticker);
        }
        let setup = data::layout::pane::PaneSetup::new(
            ContentKind::ComparisonChart,
            target,
            None,
            state.settings.selected_basis,
            state.settings.tick_multiply,
        );
        if old_primary.exchange != target.exchange() {
            state.settings.selected_basis = setup.basis;
            state.settings.tick_multiply = setup.tick_multiplier;
        }
        let mut retargeted: Vec<PersistStreamKind> = Vec::with_capacity(configured.len());
        for mut stream in configured {
            match &mut stream {
                PersistStreamKind::Kline { ticker, timeframe } => {
                    if *ticker == old_primary {
                        *ticker = target.ticker;
                    } else if target_was_secondary && *ticker == target.ticker {
                        *ticker = old_primary;
                    }
                    if *ticker == target.ticker
                        && !target.exchange().supports_kline_timeframe(*timeframe)
                    {
                        let basis = setup.basis.unwrap_or_else(|| {
                            data::chart::Basis::default_kline_time(Some(target), *timeframe)
                        });
                        if let data::chart::Basis::Time(supported) = basis {
                            *timeframe = supported;
                        }
                    }
                }
                PersistStreamKind::Trades { ticker } => {
                    if *ticker == old_primary {
                        *ticker = target.ticker;
                    } else if target_was_secondary && *ticker == target.ticker {
                        *ticker = old_primary;
                    }
                }
                PersistStreamKind::Depth(depth) | PersistStreamKind::DepthAndTrades(depth) => {
                    if depth.ticker == old_primary {
                        depth.ticker = target.ticker;
                    } else if target_was_secondary && depth.ticker == target.ticker {
                        depth.ticker = old_primary;
                    }
                    if depth.ticker == target.ticker && old_primary.exchange != target.exchange() {
                        depth.depth_aggr = setup.depth_aggr;
                        depth.push_freq = setup.push_freq;
                    }
                }
            }
            if !retargeted.contains(&stream) {
                retargeted.push(stream);
            }
        }
        state.streams = ResolvedStream::waiting(retargeted);
    }

    fn swap_comparison_visual_identity(
        state: &mut pane::State,
        previous_primary: exchange::Ticker,
        target: exchange::Ticker,
    ) {
        let Some(VisualConfig::Comparison(config)) = &mut state.settings.visual_config else {
            return;
        };
        let previous = exchange::SerTicker::from_parts(previous_primary);
        let next = exchange::SerTicker::from_parts(target);
        for (key, _) in &mut config.colors {
            if *key == previous {
                *key = next.clone();
            } else if *key == next {
                *key = previous.clone();
            }
        }
        config
            .names
            .retain(|(key, _)| *key != previous && *key != next);
        let mut seen_colors = Vec::new();
        config.colors.retain(|(key, _)| {
            if seen_colors.contains(key) {
                false
            } else {
                seen_colors.push(key.clone());
                true
            }
        });
        let mut seen_names = Vec::new();
        config.names.retain(|(key, _)| {
            if seen_names.contains(key) {
                false
            } else {
                seen_names.push(key.clone());
                true
            }
        });
    }
}

fn dedup_tickers(tickers: Vec<TickerInfo>) -> Vec<TickerInfo> {
    let mut seen = Vec::new();
    tickers
        .into_iter()
        .filter(|ticker| {
            if seen.contains(&ticker.ticker) {
                false
            } else {
                seen.push(ticker.ticker);
                true
            }
        })
        .collect()
}
