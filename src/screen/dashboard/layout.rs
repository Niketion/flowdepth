use std::{collections::HashMap, sync::Mutex};

use super::{
    Dashboard, Message,
    backfill::BackfillTracker,
    docking::{self, StreamUpdate},
    gex,
    ingestion::{self, TradeFetchTracker},
    pane,
    stream_index::StreamIndex,
    streams::StreamCache,
};
use crate::{
    connector::{ResolvedStream, fetcher},
    window,
    windowing::WindowingMode,
};
use data::layout::{
    WindowSpec,
    pane::{LinkGroup, VisualConfig},
};
use exchange::{
    TickerInfo,
    adapter::{AdapterHandles, StreamKind, UniqueStreams},
};
use iced::{
    Task,
    widget::pane_grid::{self, Configuration},
};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct StartupLoadStatus {
    pub pane_count: usize,
    pub unresolved_streams: usize,
    pub initializing_panes: usize,
    pub loading_panes: usize,
    pub loading_gex: usize,
}

impl StartupLoadStatus {
    pub fn is_ready(self) -> bool {
        self.unresolved_streams == 0
            && self.initializing_panes == 0
            && self.loading_panes == 0
            && self.loading_gex == 0
    }
}

/// Real-time data-health snapshot for the application shell.
///
/// Every field is derived from live pane state, stream resolution state, or
/// the backfill tracker. Unmeasured metrics are never synthesized.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct DashboardHealthSummary {
    pub pane_count: usize,
    pub loading_panes: usize,
    pub reconnecting_panes: usize,
    pub stale_panes: usize,
    pub blocked_panes: usize,
    pub pending_backfills: usize,
    pub active_market: Option<(TickerInfo, Option<LinkGroup>)>,
}

pub(super) struct LoadLayoutOutcome {
    pub task: Task<Message>,
    pub reindex_streams: bool,
}

pub(super) fn from_config(
    panes: Configuration<pane::State>,
    popout_windows: Vec<(Configuration<pane::State>, WindowSpec)>,
    layout_id: uuid::Uuid,
) -> Dashboard {
    let panes = pane_grid::State::with_configuration(panes);

    let mut popout = HashMap::new();

    for (pane, specs) in popout_windows {
        popout.insert(
            window::Id::unique(),
            (pane_grid::State::with_configuration(pane), specs),
        );
    }

    let mut streams = UniqueStreams::default();
    let mut stream_index = StreamIndex::default();
    ingestion::sync_stream_index_from_panes(&panes, &popout, &mut stream_index);
    let _ = ingestion::rebuild_streams_from_index(&stream_index, &mut streams);

    Dashboard {
        panes,
        focus: None,
        streams,
        stream_index,
        stream_cache: Mutex::new(StreamCache::default()),
        popout,
        layout_id,
        backfill: BackfillTracker::default(),
        market: crate::connector::market::MarketData::new(),
        trade_fetches: TradeFetchTracker::default(),
    }
}

pub(super) fn to_config(
    panes: &pane_grid::State<pane::State>,
    popout: &HashMap<window::Id, (pane_grid::State<pane::State>, WindowSpec)>,
) -> data::Dashboard {
    use pane_grid::Node;

    fn from_layout(panes: &pane_grid::State<pane::State>, node: pane_grid::Node) -> data::Pane {
        match node {
            Node::Split {
                axis, ratio, a, b, ..
            } => data::Pane::Split {
                axis: match axis {
                    pane_grid::Axis::Horizontal => data::layout::pane::Axis::Horizontal,
                    pane_grid::Axis::Vertical => data::layout::pane::Axis::Vertical,
                },
                ratio,
                a: Box::new(from_layout(panes, *a)),
                b: Box::new(from_layout(panes, *b)),
            },
            Node::Pane(pane) => panes
                .get(pane)
                .map_or(data::Pane::default(), data::Pane::from),
        }
    }

    let main_window_layout = panes.layout().clone();

    let popouts_layout: Vec<(data::Pane, WindowSpec)> = popout
        .iter()
        .map(|(_, (pane, spec))| (from_layout(pane, pane.layout().clone()), *spec))
        .collect();

    data::Dashboard {
        pane: from_layout(panes, main_window_layout),
        popout: {
            popouts_layout
                .iter()
                .map(|(pane, window_spec)| (pane.clone(), *window_spec))
                .collect()
        },
    }
}

impl From<&Dashboard> for data::Dashboard {
    fn from(dashboard: &Dashboard) -> Self {
        to_config(&dashboard.panes, &dashboard.popout)
    }
}

pub(super) fn load_layout(
    panes: &mut pane_grid::State<pane::State>,
    popout: &mut HashMap<window::Id, (pane_grid::State<pane::State>, WindowSpec)>,
    windowing_mode: WindowingMode,
    open_native_popouts: bool,
) -> LoadLayoutOutcome {
    let mut keys_to_remove = Vec::new();

    for (old_window_id, (_, specs)) in popout.iter() {
        keys_to_remove.push((*old_window_id, *specs));
    }

    let (task, reindex_streams) = if windowing_mode.allows_native_popout() {
        if open_native_popouts {
            let outcome = docking::open_popout_windows(popout);
            (
                outcome.task,
                matches!(outcome.stream_update, StreamUpdate::Reindex),
            )
        } else {
            log::info!(
                "WINDOW StartupPopoutsDeferred | count={} reason=startup_loading",
                popout.len()
            );
            (Task::none(), false)
        }
    } else {
        // In embedded mode, merge popout panes back into the main pane grid
        log::info!(
            "WINDOW NativePopoutBlocked | pane=load_layout reason={reason}",
            reason = windowing_mode.reason()
        );
        for (_, (pane_state, _)) in keys_to_remove
            .iter()
            .filter_map(|(id, _)| popout.remove(id).map(|ps| (*id, ps)))
        {
            // Merge each popout pane into the main grid
            for (_, state) in pane_state.panes {
                let _ = panes.split(
                    pane_grid::Axis::Vertical,
                    panes.iter().last().map(|(p, _)| *p).unwrap(),
                    state,
                );
            }
        }
        (Task::none(), false)
    };

    LoadLayoutOutcome {
        task,
        reindex_streams,
    }
}

pub(super) fn iter_all_panes<'a>(
    panes: &'a pane_grid::State<pane::State>,
    popout: &'a HashMap<window::Id, (pane_grid::State<pane::State>, WindowSpec)>,
    main_window: window::Id,
) -> impl Iterator<Item = (window::Id, pane_grid::Pane, &'a pane::State)> {
    panes
        .iter()
        .map(move |(pane, state)| (main_window, *pane, state))
        .chain(popout.iter().flat_map(|(window_id, (panes, _))| {
            let window_id = *window_id;
            panes
                .iter()
                .map(move |(pane, state)| (window_id, *pane, state))
        }))
}

pub(super) fn iter_all_panes_mut<'a>(
    panes: &'a mut pane_grid::State<pane::State>,
    popout: &'a mut HashMap<window::Id, (pane_grid::State<pane::State>, WindowSpec)>,
    main_window: window::Id,
) -> impl Iterator<Item = (window::Id, pane_grid::Pane, &'a mut pane::State)> {
    panes
        .iter_mut()
        .map(move |(pane, state)| (main_window, *pane, state))
        .chain(popout.iter_mut().flat_map(|(window_id, (panes, _))| {
            let window_id = *window_id;
            panes
                .iter_mut()
                .map(move |(pane, state)| (window_id, *pane, state))
        }))
}

pub(super) fn get_pane<'a>(
    panes: &'a pane_grid::State<pane::State>,
    popout: &'a HashMap<window::Id, (pane_grid::State<pane::State>, WindowSpec)>,
    main_window: window::Id,
    window: window::Id,
    pane: pane_grid::Pane,
) -> Option<&'a pane::State> {
    if main_window == window {
        panes.get(pane)
    } else {
        popout.get(&window).and_then(|(panes, _)| panes.get(pane))
    }
}

pub(super) fn get_mut_pane<'a>(
    panes: &'a mut pane_grid::State<pane::State>,
    popout: &'a mut HashMap<window::Id, (pane_grid::State<pane::State>, WindowSpec)>,
    main_window: window::Id,
    window: window::Id,
    pane: pane_grid::Pane,
) -> Option<&'a mut pane::State> {
    if main_window == window {
        panes.get_mut(pane)
    } else {
        popout
            .get_mut(&window)
            .and_then(|(panes, _)| panes.get_mut(pane))
    }
}

pub(super) fn get_mut_pane_state_by_uuid<'a>(
    panes: &'a mut pane_grid::State<pane::State>,
    popout: &'a mut HashMap<window::Id, (pane_grid::State<pane::State>, WindowSpec)>,
    main_window: window::Id,
    uuid: uuid::Uuid,
) -> Option<&'a mut pane::State> {
    iter_all_panes_mut(panes, popout, main_window)
        .find(|(_, _, state)| state.unique_id() == uuid)
        .map(|(_, _, state)| state)
}

pub(super) fn split_pane(
    panes: &mut pane_grid::State<pane::State>,
    focus: &mut Option<(window::Id, pane_grid::Pane)>,
    window: window::Id,
    axis: pane_grid::Axis,
    pane: pane_grid::Pane,
) {
    if let Some((new_pane, _)) = panes.split(axis, pane, pane::State::new()) {
        *focus = Some((window, new_pane));
    }
}

pub(super) fn close_pane(
    panes: &mut pane_grid::State<pane::State>,
    focus: &mut Option<(window::Id, pane_grid::Pane)>,
    window: window::Id,
    pane: pane_grid::Pane,
) -> bool {
    if let Some((_, sibling)) = panes.close(pane) {
        *focus = Some((window, sibling));
        true
    } else {
        false
    }
}

pub(super) fn new_pane(
    panes: &mut pane_grid::State<pane::State>,
    main_window: window::Id,
    focus: Option<(window::Id, pane_grid::Pane)>,
) -> Option<(window::Id, pane_grid::Pane)> {
    let target = focus
        .filter(|(window, _)| *window == main_window)
        .map(|(_, pane)| pane)
        .or_else(|| panes.iter().last().map(|(pane, _)| *pane))?;
    let axis = if panes.len() == 1 {
        pane_grid::Axis::Vertical
    } else {
        pane_grid::Axis::Horizontal
    };
    panes
        .split(axis, target, pane::State::new())
        .map(|(new_pane, _)| (main_window, new_pane))
}

pub(super) fn switch_link_group(
    panes: &mut pane_grid::State<pane::State>,
    popout: &mut HashMap<window::Id, (pane_grid::State<pane::State>, WindowSpec)>,
    unique_streams: &mut UniqueStreams,
    handles: &AdapterHandles,
    main_window: window::Id,
    layout_id: uuid::Uuid,
    window: window::Id,
    pane: pane_grid::Pane,
    group: Option<LinkGroup>,
) -> Task<Message> {
    if group.is_none() {
        if let Some(state) = get_mut_pane(panes, popout, main_window, window, pane) {
            state.link_group = None;
        }
        return Task::none();
    }

    let maybe_ticker_info = iter_all_panes(panes, popout, main_window)
        .filter(|(w, p, _)| !(*w == window && *p == pane))
        .find_map(|(_, _, other_state)| {
            if other_state.link_group == group {
                other_state.stream_pair()
            } else {
                None
            }
        });

    let mut link_task = Task::none();
    if let Some(state) = get_mut_pane(panes, popout, main_window, window, pane) {
        state.link_group = group;
        state.modal = None;

        if let Some(ticker_info) = maybe_ticker_info
            && state.stream_pair() != Some(ticker_info)
        {
            let pane_id = state.unique_id();
            let content_kind = state.content.kind();

            let streams = state.set_content_and_streams(vec![ticker_info], content_kind);
            unique_streams.extend(streams.iter());

            for stream in &streams {
                if let StreamKind::Kline { .. } = stream {
                    link_task = fetcher::kline_fetch_task(
                        handles.clone(),
                        layout_id,
                        pane_id,
                        *stream,
                        None,
                        None,
                    )
                    .map(Message::from);
                    break;
                }
            }
        }
    }
    link_task
}

pub(super) fn apply_visual_config(
    panes: &mut pane_grid::State<pane::State>,
    popout: &mut HashMap<window::Id, (pane_grid::State<pane::State>, WindowSpec)>,
    main_window: window::Id,
    window: window::Id,
    pane: pane_grid::Pane,
    cfg: VisualConfig,
    to_sync: bool,
) -> bool {
    let mut refresh_streams = false;

    if to_sync {
        if let Some(state) = get_pane(panes, popout, main_window, window, pane) {
            let studies_cfg = state.content.studies();
            let clusters_cfg = state.content.clusters();

            iter_all_panes_mut(panes, popout, main_window).for_each(|(_, _, state)| {
                let should_apply = match state.settings.visual_config {
                    Some(ref current_cfg) => {
                        std::mem::discriminant(current_cfg) == std::mem::discriminant(&cfg)
                    }
                    None => matches!(
                        (&cfg, &state.content),
                        (
                            data::layout::pane::VisualConfig::Kline(_),
                            pane::Content::Kline { .. }
                        ) | (
                            data::layout::pane::VisualConfig::Heatmap(_),
                            pane::Content::Heatmap { .. } | pane::Content::ShaderHeatmap { .. }
                        ) | (
                            data::layout::pane::VisualConfig::TimeAndSales(_),
                            pane::Content::TimeAndSales(_)
                        ) | (
                            data::layout::pane::VisualConfig::Comparison(_),
                            pane::Content::Comparison(_)
                        ) | (
                            data::layout::pane::VisualConfig::Gex(_),
                            pane::Content::Gex { .. }
                        )
                    ),
                };

                if should_apply {
                    state.settings.visual_config = Some(cfg.clone());
                    refresh_streams |= state.content.change_visual_config(cfg.clone());
                    state.reconcile_candlestick_trade_stream();
                    state.reconcile_gex_liquidity_stream();

                    state.apply_synced_settings(&studies_cfg, &clusters_cfg);
                }
            });
        }
    } else if let Some(state) = get_mut_pane(panes, popout, main_window, window, pane) {
        state.settings.visual_config = Some(cfg.clone());
        refresh_streams = state.content.change_visual_config(cfg);
        state.reconcile_candlestick_trade_stream();
        state.reconcile_gex_liquidity_stream();
    }

    refresh_streams |= gex::reconcile_gex_liquidity_references(panes, popout, main_window);
    refresh_streams
}

pub(super) fn startup_load_status(
    panes: &pane_grid::State<pane::State>,
    popout: &HashMap<window::Id, (pane_grid::State<pane::State>, WindowSpec)>,
    main_window: window::Id,
) -> StartupLoadStatus {
    let mut status = StartupLoadStatus::default();

    for (_, _, pane_state) in iter_all_panes(panes, popout, main_window) {
        if matches!(pane_state.content, pane::Content::Starter) {
            continue;
        }

        let streams_blocked = matches!(pane_state.streams, ResolvedStream::Blocked { .. });

        status.pane_count += 1;
        if matches!(
            &pane_state.streams,
            ResolvedStream::Waiting { streams, .. } if !streams.is_empty()
        ) {
            status.unresolved_streams += 1;
        }
        if !streams_blocked && !pane_state.content.initialized() {
            status.initializing_panes += 1;
        }
        if !streams_blocked && matches!(pane_state.status, pane::Status::Loading { .. }) {
            status.loading_panes += 1;
        }
        if matches!(
            &pane_state.content,
            pane::Content::Gex { chart: Some(chart), unsupported: false, .. }
                if chart.freshness() == data::chart::gex::GexFreshness::Loading
        ) {
            status.loading_gex += 1;
        }
    }

    status
}

pub(super) fn health_summary(
    panes: &pane_grid::State<pane::State>,
    popout: &HashMap<window::Id, (pane_grid::State<pane::State>, WindowSpec)>,
    main_window: window::Id,
    focus: Option<(window::Id, pane_grid::Pane)>,
    pending_backfills: usize,
) -> DashboardHealthSummary {
    let mut summary = DashboardHealthSummary {
        pending_backfills,
        ..Default::default()
    };

    for (_, _, pane_state) in iter_all_panes(panes, popout, main_window) {
        summary.pane_count += 1;

        match &pane_state.status {
            pane::Status::Loading {
                source: pane::LoadingSource::Historical,
                ..
            } => summary.loading_panes += 1,
            pane::Status::Loading {
                source: pane::LoadingSource::Reconnect,
                ..
            } => summary.reconnecting_panes += 1,
            pane::Status::Stale(_) => summary.stale_panes += 1,
            pane::Status::Ready => {}
        }

        if matches!(pane_state.streams, ResolvedStream::Blocked { .. }) {
            summary.blocked_panes += 1;
        }
    }

    let focused = focus.and_then(|(window, pane)| {
        get_pane(panes, popout, main_window, window, pane).and_then(|state| {
            state
                .stream_pair()
                .map(|ticker_info| (ticker_info, state.link_group))
        })
    });

    let first_linked = iter_all_panes(panes, popout, main_window).find_map(|(_, _, state)| {
        if state.link_group.is_some() {
            state
                .stream_pair()
                .map(|ticker_info| (ticker_info, state.link_group))
        } else {
            None
        }
    });

    let first_market = iter_all_panes(panes, popout, main_window).find_map(|(_, _, state)| {
        state
            .stream_pair()
            .map(|ticker_info| (ticker_info, state.link_group))
    });

    summary.active_market = focused.or(first_linked).or(first_market);
    summary
}

pub(super) fn compute_market_policy(
    panes: &pane_grid::State<pane::State>,
    popout: &HashMap<window::Id, (pane_grid::State<pane::State>, WindowSpec)>,
    main_window: window::Id,
) -> crate::connector::market::MarketPolicy {
    let mut policy = crate::connector::market::MarketPolicy {
        pinned_tickers: policy_active_tickers(panes, popout, main_window),
        historical_trade_tickers: policy_historical_trade_tickers(panes, popout, main_window),
        ..Default::default()
    };

    for (_, _, pane) in iter_all_panes(panes, popout, main_window) {
        let streams = pane.streams.ready_iter().into_iter().flatten();
        for stream in streams {
            if let Some(subscription) = data::store::DepthSubscription::from_stream(stream) {
                policy.set_depth_retention(subscription, data::store::DepthRetention::Live);
            }
        }
        // Heatmaps and the live tape need extended live-trade retention.
        if matches!(
            pane.content,
            pane::Content::Heatmap { .. }
                | pane::Content::ShaderHeatmap { .. }
                | pane::Content::TimeAndSales(_)
        ) {
            for ticker in policy_active_tickers_for_pane(pane).into_iter() {
                policy.heatmap_trades.insert(ticker);
            }
        }
    }

    policy
}

fn policy_active_tickers(
    panes: &pane_grid::State<pane::State>,
    popout: &HashMap<window::Id, (pane_grid::State<pane::State>, WindowSpec)>,
    main_window: window::Id,
) -> Vec<TickerInfo> {
    let mut tickers = Vec::new();
    for (_, _, pane_state) in iter_all_panes(panes, popout, main_window) {
        for ticker in policy_active_tickers_for_pane(pane_state) {
            if !tickers.contains(&ticker) {
                tickers.push(ticker);
            }
        }
    }
    tickers
}

fn policy_active_tickers_for_pane(pane_state: &pane::State) -> Vec<TickerInfo> {
    let mut tickers = Vec::new();
    for stream in pane_state.streams.ready_iter().into_iter().flatten() {
        let ticker = stream.ticker_info();
        if !tickers.contains(&ticker) {
            tickers.push(ticker);
        }
    }
    tickers
}

fn policy_historical_trade_tickers(
    panes: &pane_grid::State<pane::State>,
    popout: &HashMap<window::Id, (pane_grid::State<pane::State>, WindowSpec)>,
    main_window: window::Id,
) -> rustc_hash::FxHashSet<TickerInfo> {
    let mut tickers = rustc_hash::FxHashSet::default();
    for (_, _, pane_state) in iter_all_panes(panes, popout, main_window) {
        if !matches!(pane_state.content, pane::Content::Kline { .. }) {
            continue;
        }
        for stream in pane_state.streams.ready_iter().into_iter().flatten() {
            if let StreamKind::Trades { ticker_info } = *stream {
                tickers.insert(ticker_info);
            }
        }
    }
    tickers
}

#[cfg(test)]
mod startup_load_status_tests {
    use super::*;
    use crate::screen::dashboard::Dashboard;

    #[test]
    fn blocked_streams_do_not_prevent_startup() {
        let mut pane = pane::State::from_config(
            pane::Content::TimeAndSales(None),
            Vec::new(),
            data::layout::pane::Settings::default(),
            None,
        );
        pane.streams = ResolvedStream::Blocked {
            streams: Vec::new(),
            reason: "metadata unavailable".to_string(),
            last_attempt: None,
        };

        let dashboard =
            Dashboard::from_config(Configuration::Pane(pane), Vec::new(), uuid::Uuid::new_v4());
        let status = dashboard.startup_load_status(window::Id::unique());

        assert_eq!(status.pane_count, 1);
        assert_eq!(status.initializing_panes, 0);
        assert_eq!(status.loading_panes, 0);
        assert!(status.is_ready());
    }
}
