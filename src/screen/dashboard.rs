pub mod pane;
pub mod panel;
pub mod sidebar;
pub mod tickers_table;

mod backfill;
mod gex;
mod ingestion;
mod stream_index;
mod streams;

#[cfg(test)]
mod redocking_tests;

use backfill::BackfillTracker;
use ingestion::{TradeFetchTracker, queue_pane_fetch};
pub use sidebar::Sidebar;
use stream_index::{PaneKey, StreamIndex, ready_streams};
use streams::StreamCache;

use super::DashboardError;
use crate::{
    chart,
    connector::{
        ResolvedStream,
        client::DataSources,
        fetcher::{self, FetchRange, FetchedData},
    },
    screen::dashboard::tickers_table::TickersTable,
    style,
    widget::toast::Toast,
    window::{self, Window},
    windowing::WindowingMode,
};
use data::{
    UserTimezone,
    layout::{WindowSpec, pane::ContentKind, pane::VisualConfig},
    stream::PersistStreamKind,
};
use exchange::{
    Kline, StreamPairKind, TickerInfo, Trade, UnixMs,
    adapter::{AdapterHandles, StreamKind, UniqueStreams},
    depth::Depth,
};

use iced::{
    Element, Length, Subscription, Task, Vector,
    widget::{
        PaneGrid, center, container,
        pane_grid::{self, Configuration},
    },
};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Instant,
    vec,
};

#[derive(Debug, Clone)]
pub enum Message {
    Pane(window::Id, pane::Message),
    News(uuid::Uuid, chart::news::Message),
    ChangePaneStatus(uuid::Uuid, pane::Status),
    FetchCompleted {
        pane_id: uuid::Uuid,
        req_id: Option<uuid::Uuid>,
        fetch: Option<fetcher::FetchRange>,
        trade_outcome: Option<fetcher::TradeFetchOutcome>,
    },
    FetchFailed {
        pane_id: uuid::Uuid,
        error: String,
        req_id: Option<uuid::Uuid>,
        fetch: Option<fetcher::FetchRange>,
    },
    SavePopoutSpecs(HashMap<window::Id, WindowSpec>),
    ErrorOccurred(Option<uuid::Uuid>, DashboardError),
    Notification(Toast),
    DistributeFetchedData {
        layout_id: uuid::Uuid,
        pane_id: uuid::Uuid,
        stream: StreamKind,
        data: FetchedData,
    },
    BackfillChunkStarted {
        pane_id: uuid::Uuid,
        req_id: uuid::Uuid,
        stream: StreamKind,
        fetch: FetchRange,
    },
    BackfillFetchUpdate {
        pane_ids: Vec<uuid::Uuid>,
        stream: StreamKind,
        show_activity: bool,
        update: fetcher::FetchUpdate,
    },
    ResolveStreams(uuid::Uuid, Vec<PersistStreamKind>),
    RequestPalette,
}

enum PopoutPlacement {
    Manual(pane_grid::Pane),
    #[cfg(any(target_os = "windows", test))]
    Edge(pane_grid::Edge),
}

pub struct Dashboard {
    pub panes: pane_grid::State<pane::State>,
    pub focus: Option<(window::Id, pane_grid::Pane)>,
    pub popout: HashMap<window::Id, (pane_grid::State<pane::State>, WindowSpec)>,
    pub streams: UniqueStreams,
    stream_index: StreamIndex,
    stream_cache: Mutex<StreamCache>,
    layout_id: uuid::Uuid,
    /// Reconnect-backfill state and policy.
    backfill: BackfillTracker,
    market: crate::connector::market::MarketData,
    trade_fetches: TradeFetchTracker,
}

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

#[derive(Debug, Clone)]
pub enum Event {
    Notification(Toast),
    ResolveStreams {
        pane_id: uuid::Uuid,
        streams: Vec<PersistStreamKind>,
    },
    RequestPalette,
}

impl Dashboard {
    fn reconcile_gex_liquidity_references(&mut self, main_window: window::Id) -> bool {
        gex::reconcile_gex_liquidity_references(&mut self.panes, &mut self.popout, main_window)
    }

    pub fn gex_consumers(&self) -> Vec<crate::connector::gex::GexConsumer> {
        let mut cache = self.stream_cache.lock().expect("stream cache poisoned");
        cache
            .gex_consumers(|| gex::collect_gex_consumers(&self.panes, &self.popout))
            .to_vec()
    }

    pub fn sync_gex(
        &mut self,
        coordinator: &mut crate::connector::gex::GexDataCoordinator,
        now: UnixMs,
    ) {
        if gex::sync_gex(&mut self.panes, &mut self.popout, coordinator, now) {
            self.invalidate_stream_cache();
            self.rebuild_stream_index();
        }
    }

    fn rebuild_stream_index(&mut self) {
        self.sync_stream_index_from_panes();
        let _ = self.rebuild_streams_from_index();
    }

    pub fn empty(layout_id: uuid::Uuid) -> Self {
        Self::from_config(
            Configuration::Pane(pane::State::new()),
            Vec::new(),
            layout_id,
        )
    }

    #[cfg(test)]
    pub(crate) fn layout_id(&self) -> uuid::Uuid {
        self.layout_id
    }

    #[cfg(test)]
    pub(crate) fn stream_cache_dirty_flags(&self) -> (bool, bool, bool) {
        self.stream_cache
            .lock()
            .expect("stream cache")
            .dirty_flags()
    }

    #[cfg(test)]
    pub(crate) fn subscriber_count_for_bench(&self, stream: &StreamKind) -> usize {
        self.stream_index.subscribers(stream).len()
    }

    #[cfg(test)]
    pub(crate) fn last_live_watermark_count_for_bench(&self) -> usize {
        self.backfill.watermark_count()
    }

    #[cfg(test)]
    pub(crate) fn pending_backfill_count_for_bench(&self) -> usize {
        self.backfill.pending_count()
    }

    #[cfg(test)]
    pub(crate) fn pending_disconnect_present_for_bench(&self) -> bool {
        self.backfill.has_pending_disconnect()
    }

    #[cfg(test)]
    pub(crate) fn reset_backfill_bench_state(&mut self) {
        self.backfill.reset_pending_state();
    }

    #[cfg(test)]
    pub(crate) fn approximate_store_bytes_for_bench(&self) -> usize {
        self.market.store().approx_bytes()
    }

    #[cfg(test)]
    pub(crate) fn retained_depth_discontinuities_for_bench(&self) -> (usize, usize) {
        let mut heatmap = 0usize;
        let mut shader_heatmap = 0usize;
        for state in self.panes.iter().map(|(_, state)| state).chain(
            self.popout
                .values()
                .flat_map(|(panes, _)| panes.iter().map(|(_, state)| state)),
        ) {
            match &state.content {
                pane::Content::Heatmap {
                    chart: Some(chart), ..
                } => heatmap += chart.depth_discontinuities().len(),
                pane::Content::ShaderHeatmap {
                    chart: Some(chart), ..
                } => shader_heatmap += chart.depth_discontinuities().len(),
                _ => {}
            }
        }
        (heatmap, shader_heatmap)
    }

    pub fn from_config(
        panes: Configuration<pane::State>,
        popout_windows: Vec<(Configuration<pane::State>, WindowSpec)>,
        layout_id: uuid::Uuid,
    ) -> Self {
        let panes = pane_grid::State::with_configuration(panes);

        let mut popout = HashMap::new();

        for (pane, specs) in popout_windows {
            popout.insert(
                window::Id::unique(),
                (pane_grid::State::with_configuration(pane), specs),
            );
        }

        let mut dashboard = Self {
            panes,
            focus: None,
            streams: UniqueStreams::default(),
            stream_index: StreamIndex::default(),
            stream_cache: Mutex::new(StreamCache::default()),
            popout,
            layout_id,
            backfill: BackfillTracker::default(),
            market: crate::connector::market::MarketData::new(),
            trade_fetches: TradeFetchTracker::default(),
        };
        dashboard.sync_stream_index_from_panes();
        dashboard.rebuild_streams_from_index();
        dashboard
    }

    pub fn load_layout(
        &mut self,
        main_window: window::Id,
        windowing_mode: WindowingMode,
        open_native_popouts: bool,
    ) -> Task<Message> {
        let mut keys_to_remove = Vec::new();

        for (old_window_id, (_, specs)) in &self.popout {
            keys_to_remove.push((*old_window_id, *specs));
        }

        let open_popouts = if windowing_mode.allows_native_popout() {
            if open_native_popouts {
                self.open_popout_windows()
            } else {
                log::info!(
                    "WINDOW StartupPopoutsDeferred | count={} reason=startup_loading",
                    self.popout.len()
                );
                Task::none()
            }
        } else {
            // In embedded mode, merge popout panes back into the main pane grid
            log::info!(
                "WINDOW NativePopoutBlocked | pane=load_layout reason={reason}",
                reason = windowing_mode.reason()
            );
            for (_, (pane_state, _)) in keys_to_remove
                .iter()
                .filter_map(|(id, _)| self.popout.remove(id).map(|ps| (*id, ps)))
            {
                // Merge each popout pane into the main grid
                for (_, state) in pane_state.panes {
                    let _ = self.panes.split(
                        pane_grid::Axis::Vertical,
                        self.panes.iter().last().map(|(p, _)| *p).unwrap(),
                        state,
                    );
                }
            }
            Task::none()
        };

        self.reconcile_gex_liquidity_references(main_window);
        open_popouts.chain(self.refresh_streams(main_window))
    }

    pub fn open_popout_windows(&mut self) -> Task<Message> {
        let existing = self
            .popout
            .iter()
            .map(|(id, (_, specs))| (*id, *specs))
            .collect::<Vec<_>>();
        let mut open_tasks = Vec::with_capacity(existing.len());
        let mut rekeyed = Vec::with_capacity(existing.len());

        for (old_window_id, window_spec) in existing {
            let (window, task) = window::open(window::Settings {
                position: window::Position::Specific(window_spec.position()),
                size: window_spec.size(),
                exit_on_close_request: false,
                ..window::settings()
            });
            open_tasks.push(task.then(|_| Task::none()));

            if let Some((pane, specs)) = self.popout.remove(&old_window_id) {
                rekeyed.push((window, (pane, specs)));
            }
        }

        for (window, pane) in rekeyed {
            self.popout.insert(window, pane);
        }
        self.invalidate_stream_cache();
        self.sync_stream_index_from_panes();

        Task::batch(open_tasks)
    }

    pub fn update(
        &mut self,
        message: Message,
        main_window: &Window,
        layout_id: &uuid::Uuid,
        data_sources: &DataSources,
        windowing_mode: WindowingMode,
    ) -> (Task<Message>, Option<Event>) {
        let handles = &data_sources.exchange;
        match message {
            Message::News(id, event) => {
                // Subscriptions follow the pane UUID when its grid and window change.
                let location = self
                    .iter_all_panes(main_window.id)
                    .find(|(_, _, state)| state.unique_id() == id)
                    .map(|(window, pane, _)| (window, pane));
                if let Some((window, pane)) = location {
                    return self.update(
                        Message::Pane(
                            window,
                            pane::Message::PaneEvent(pane, pane::Event::NewsInteraction(event)),
                        ),
                        main_window,
                        layout_id,
                        data_sources,
                        windowing_mode,
                    );
                }
            }
            Message::SavePopoutSpecs(specs) => {
                for (window_id, new_spec) in specs {
                    if let Some((_, spec)) = self.popout.get_mut(&window_id) {
                        *spec = new_spec;
                    }
                }
            }
            Message::ErrorOccurred(pane_id, err) => match pane_id {
                Some(id) => {
                    if let Some(state) = self.get_mut_pane_state_by_uuid(main_window.id, id) {
                        state.status = pane::Status::Ready;
                        state.notifications.push(Toast::error(err.to_string()));
                    }
                }
                _ => {
                    return (
                        Task::none(),
                        Some(Event::Notification(Toast::error(err.to_string()))),
                    );
                }
            },
            Message::Pane(window, message) => match message {
                pane::Message::PaneClicked(pane) => {
                    self.focus = Some((window, pane));
                }
                pane::Message::PaneResized(pane_grid::ResizeEvent { split, ratio }) => {
                    self.panes.resize(split, ratio);
                }
                pane::Message::PaneDragged(event) => {
                    if let pane_grid::DragEvent::Dropped { pane, target } = event {
                        self.panes.drop(pane, target);
                        return (self.refresh_streams(main_window.id), None);
                    }
                }
                pane::Message::SplitPane(axis, pane) => {
                    let focus_pane = if let Some((new_pane, _)) =
                        self.panes.split(axis, pane, pane::State::new())
                    {
                        Some(new_pane)
                    } else {
                        None
                    };

                    if let Some(focus_pane) = focus_pane {
                        self.focus = Some((window, focus_pane));
                    }
                }
                pane::Message::ClosePane(pane) => {
                    if let Some((_, sibling)) = self.panes.close(pane) {
                        self.focus = Some((window, sibling));
                        return (self.refresh_streams(main_window.id), None);
                    }
                }
                pane::Message::MaximizePane(pane) => {
                    self.panes.maximize(pane);
                }
                pane::Message::Restore => {
                    self.panes.restore();
                }
                pane::Message::VisualConfigChanged(pane, cfg, to_sync) => {
                    let mut refresh_streams = false;

                    if to_sync {
                        if let Some(state) = self.get_pane(main_window.id, window, pane) {
                            let studies_cfg = state.content.studies();
                            let clusters_cfg = state.content.clusters();

                            self.iter_all_panes_mut(main_window.id)
                                .for_each(|(_, _, state)| {
                                    let should_apply = match state.settings.visual_config {
                                        Some(ref current_cfg) => {
                                            std::mem::discriminant(current_cfg)
                                                == std::mem::discriminant(&cfg)
                                        }
                                        None => matches!(
                                            (&cfg, &state.content),
                                            (
                                                data::layout::pane::VisualConfig::Kline(_),
                                                pane::Content::Kline { .. }
                                            ) | (
                                                data::layout::pane::VisualConfig::Heatmap(_),
                                                pane::Content::Heatmap { .. }
                                                    | pane::Content::ShaderHeatmap { .. }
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
                                        refresh_streams |=
                                            state.content.change_visual_config(cfg.clone());
                                        state.reconcile_candlestick_trade_stream();
                                        state.reconcile_gex_liquidity_stream();

                                        state.apply_synced_settings(&studies_cfg, &clusters_cfg);
                                    }
                                });
                        }
                    } else if let Some(state) = self.get_mut_pane(main_window.id, window, pane) {
                        state.settings.visual_config = Some(cfg.clone());
                        refresh_streams = state.content.change_visual_config(cfg);
                        state.reconcile_candlestick_trade_stream();
                        state.reconcile_gex_liquidity_stream();
                    }

                    refresh_streams |= self.reconcile_gex_liquidity_references(main_window.id);
                    self.invalidate_gex_consumers_cache();
                    if refresh_streams {
                        return (self.refresh_streams(main_window.id), None);
                    }
                }
                pane::Message::SwitchLinkGroup(pane, group) => {
                    if group.is_none() {
                        if let Some(state) = self.get_mut_pane(main_window.id, window, pane) {
                            state.link_group = None;
                        }
                        self.reconcile_gex_liquidity_references(main_window.id);
                        return (self.refresh_streams(main_window.id), None);
                    }

                    let maybe_ticker_info = self
                        .iter_all_panes(main_window.id)
                        .filter(|(w, p, _)| !(*w == window && *p == pane))
                        .find_map(|(_, _, other_state)| {
                            if other_state.link_group == group {
                                other_state.stream_pair()
                            } else {
                                None
                            }
                        });

                    let mut link_task = Task::none();
                    if let Some(state) = self.get_mut_pane(main_window.id, window, pane) {
                        state.link_group = group;
                        state.modal = None;

                        if let Some(ticker_info) = maybe_ticker_info
                            && state.stream_pair() != Some(ticker_info)
                        {
                            let pane_id = state.unique_id();
                            let content_kind = state.content.kind();

                            let streams =
                                state.set_content_and_streams(vec![ticker_info], content_kind);
                            self.streams.extend(streams.iter());

                            for stream in &streams {
                                if let StreamKind::Kline { .. } = stream {
                                    link_task = fetcher::kline_fetch_task(
                                        handles.clone(),
                                        *layout_id,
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
                    self.reconcile_gex_liquidity_references(main_window.id);
                    return (link_task.chain(self.refresh_streams(main_window.id)), None);
                }
                pane::Message::Popout => {
                    return (self.popout_pane(main_window, windowing_mode), None);
                }
                pane::Message::Merge(pane) => {
                    return (
                        self.return_popout(main_window.id, window, PopoutPlacement::Manual(pane)),
                        None,
                    );
                }
                pane::Message::PaneEvent(pane, local) => {
                    if matches!(
                        &local,
                        pane::Event::ShowModal(crate::modal::pane::Modal::Indicators)
                    ) {
                        self.focus = Some((window, pane));
                        for (other_window, other_pane, state) in
                            self.iter_all_panes_mut(main_window.id)
                        {
                            if other_window == window
                                && other_pane != pane
                                && state.modal == Some(crate::modal::pane::Modal::Indicators)
                            {
                                state.modal = None;
                            }
                        }
                    }
                    let dispatch_cursor = self.market.store().live_trade_cursor();
                    let mut pending_trade_fetches = Vec::new();
                    if let Some(state) = self.get_mut_pane(main_window.id, window, pane) {
                        let effect = state.update(local);
                        let task = match effect {
                            None => Task::none(),
                            Some(pane::Effect::RefreshStreams) => {
                                self.refresh_streams(main_window.id)
                            }
                            Some(pane::Effect::RequestFetch(reqs)) => queue_pane_fetch(
                                state,
                                reqs,
                                data_sources,
                                *layout_id,
                                dispatch_cursor,
                                &mut pending_trade_fetches,
                            )
                            .chain(self.refresh_streams(main_window.id)),
                            Some(pane::Effect::SwitchTickersInGroup(ticker_info)) => {
                                self.switch_tickers_in_group(handles, main_window.id, ticker_info)
                            }
                            Some(pane::Effect::ScrollNews(id)) => iced::widget::operation::snap_to(
                                id,
                                iced::widget::scrollable::RelativeOffset { x: 0.0, y: 0.0 },
                            ),
                            Some(pane::Effect::FocusWidget(id)) => {
                                iced::widget::operation::focus(id)
                            }
                        };
                        self.trade_fetches.extend(pending_trade_fetches);
                        let streams_changed =
                            self.sync_pane_stream_index(main_window.id, window, pane);
                        if streams_changed {
                            let _ = self.refresh_streams(main_window.id);
                        }
                        self.invalidate_gex_consumers_cache();
                        return (task, None);
                    }
                }
            },
            Message::RequestPalette => {
                return (Task::none(), Some(Event::RequestPalette));
            }
            Message::ChangePaneStatus(pane_id, status) => {
                if let Some(pane_state) = self.get_mut_pane_state_by_uuid(main_window.id, pane_id) {
                    pane_state.status = status;
                }
            }
            Message::FetchCompleted {
                pane_id,
                req_id,
                fetch,
                trade_outcome,
            } => {
                ingestion::complete_fetch(
                    &mut self.panes,
                    &mut self.popout,
                    pane_id,
                    req_id,
                    fetch,
                    trade_outcome,
                );
                ingestion::finish_trade_fetch(
                    &self.panes,
                    &self.popout,
                    &mut self.market,
                    &mut self.trade_fetches,
                    pane_id,
                    req_id,
                    fetch,
                    trade_outcome,
                );
            }
            Message::FetchFailed {
                pane_id,
                error,
                req_id,
                fetch,
            } => {
                self.trade_fetches.cancel(pane_id, req_id);
                if let Some(id) = req_id
                    && let Some(pane_state) =
                        self.get_mut_pane_state_by_uuid(main_window.id, pane_id)
                {
                    pane_state.mark_fetch_failed(id, error.clone());
                }

                log::warn!(
                    "FETCH FailedUpdate | pane={} req={} fetch={} error={}",
                    fetcher::short_id(pane_id),
                    fetcher::format_req_id(req_id),
                    fetcher::format_fetch_range_compact(fetch),
                    error
                );
                if let Some(pane_state) = self.get_mut_pane_state_by_uuid(main_window.id, pane_id) {
                    pane_state.status = pane::Status::Ready;
                    pane_state.notifications.push(Toast::error(
                        DashboardError::Fetch(error, req_id).to_string(),
                    ));
                }
            }
            Message::DistributeFetchedData {
                layout_id: source_layout,
                pane_id,
                data,
                stream,
            } => {
                if source_layout == *layout_id {
                    return (
                        self.distribute_fetched_data(main_window.id, pane_id, data, stream, false),
                        None,
                    );
                }
            }
            Message::BackfillChunkStarted {
                pane_id,
                req_id,
                stream,
                fetch,
            } => {
                let dispatched = self.market.store().live_trade_cursor();
                self.trade_fetches.start(
                    pane_id,
                    req_id,
                    fetch,
                    Some(stream),
                    &[],
                    dispatched,
                    None,
                );
            }
            Message::BackfillFetchUpdate {
                pane_ids,
                stream,
                show_activity,
                update,
            } => {
                ingestion::apply_backfill_update(
                    &mut self.panes,
                    &mut self.popout,
                    &mut self.backfill,
                    &mut self.market,
                    &mut self.trade_fetches,
                    pane_ids,
                    stream,
                    show_activity,
                    update,
                );
            }
            Message::ResolveStreams(pane_id, streams) => {
                return (
                    Task::none(),
                    Some(Event::ResolveStreams { pane_id, streams }),
                );
            }
            Message::Notification(toast) => {
                return (Task::none(), Some(Event::Notification(toast)));
            }
        }

        (Task::none(), None)
    }

    fn popout_pane(
        &mut self,
        main_window: &Window,
        windowing_mode: WindowingMode,
    ) -> Task<Message> {
        if !windowing_mode.allows_native_popout() {
            log::info!(
                "WINDOW NativePopoutBlocked | reason={reason}",
                reason = windowing_mode.reason()
            );
            // In embedded mode, maximize the pane instead of popping out
            if let Some((_, pane_id)) = self.focus {
                self.panes.maximize(pane_id);
            }
            return Task::none();
        }

        if let Some((_, id)) = self.focus.take()
            && let Some((pane, _)) = self.panes.close(id)
        {
            let (window, task) = window::open(window::Settings {
                position: main_window
                    .position
                    .map(|point| window::Position::Specific(point + Vector::new(20.0, 20.0)))
                    .unwrap_or_default(),
                exit_on_close_request: false,
                min_size: Some(iced::Size::new(400.0, 300.0)),
                ..window::settings()
            });

            let (state, id) = pane_grid::State::new(pane);
            self.popout.insert(window, (state, WindowSpec::default()));
            let _ = self.refresh_streams(main_window.id);

            return task.then(move |window| {
                Task::done(Message::Pane(window, pane::Message::PaneClicked(id)))
            });
        }

        Task::none()
    }

    #[cfg(target_os = "windows")]
    pub fn dock_popout(
        &mut self,
        main: window::Id,
        source: window::Id,
        zone: crate::docking::Zone,
    ) -> Task<Message> {
        self.return_popout(main, source, PopoutPlacement::Edge(Self::dock_edge(zone)))
    }

    #[cfg(target_os = "windows")]
    fn dock_edge(zone: crate::docking::Zone) -> pane_grid::Edge {
        match zone {
            crate::docking::Zone::Left => pane_grid::Edge::Left,
            crate::docking::Zone::Right => pane_grid::Edge::Right,
            crate::docking::Zone::Top => pane_grid::Edge::Top,
            crate::docking::Zone::Bottom => pane_grid::Edge::Bottom,
        }
    }

    #[cfg(target_os = "windows")]
    pub fn export_docking_pane(&self, source: window::Id) -> Option<(uuid::Uuid, data::Pane)> {
        let state = self.docking_pane(source)?;
        Some((state.unique_id(), data::Pane::from(state)))
    }

    #[cfg(target_os = "windows")]
    fn docking_pane(&self, source: window::Id) -> Option<&pane::State> {
        let (popup, _) = self.popout.get(&source)?;
        popup
            .iter()
            .next()
            .filter(|_| popup.len() == 1)
            .map(|(_, state)| state)
    }

    #[cfg(target_os = "windows")]
    pub fn docking_pane_id(&self, source: window::Id) -> Option<uuid::Uuid> {
        self.docking_pane(source).map(pane::State::unique_id)
    }

    #[cfg(target_os = "windows")]
    fn find_docking_pane(&self, pane: uuid::Uuid) -> Option<(window::Id, &pane::State)> {
        self.popout.keys().find_map(|&source| {
            let state = self.docking_pane(source)?;
            (state.unique_id() == pane).then_some((source, state))
        })
    }

    #[cfg(target_os = "windows")]
    pub fn has_docking_pane(&self, pane: uuid::Uuid) -> bool {
        self.find_docking_pane(pane).is_some()
    }

    #[cfg(target_os = "windows")]
    pub fn close_exported_pane(
        &mut self,
        main: window::Id,
        pane: uuid::Uuid,
        snapshot: &data::Pane,
    ) -> Option<Task<Message>> {
        let Some((source, state)) = self.find_docking_pane(pane) else {
            return Some(Task::none());
        };
        let snapshot = serde_json::to_value(snapshot).ok()?;
        if serde_json::to_value(data::Pane::from(state)).ok()? != snapshot {
            return None;
        }
        self.popout.remove(&source);
        if self.focus.is_some_and(|(window, _)| window == source) {
            self.focus = None;
        }
        Some(self.refresh_streams(main).chain(window::close(source)))
    }

    #[cfg(target_os = "windows")]
    pub fn import_docking_pane(
        &mut self,
        main: window::Id,
        zone: crate::docking::Zone,
        saved: data::Pane,
    ) -> Option<Task<Message>> {
        if self.panes.maximized().is_some() || matches!(saved, data::Pane::Split { .. }) {
            return None;
        }
        let Configuration::Pane(state) = crate::layout::configuration(saved) else {
            return None;
        };
        let destination = Self::reserve_docking_slot(&mut self.panes, Some(Self::dock_edge(zone)))?;
        *self.panes.get_mut(destination)? = state;
        self.focus = Some((main, destination));
        self.reconcile_gex_liquidity_references(main);
        Some(self.refresh_streams(main))
    }

    #[cfg(target_os = "windows")]
    pub fn docking_minimum(&self) -> Option<crate::docking::Point> {
        use crate::docking::{GRID_GAP, PANE_MIN, Point};

        // Match PaneGrid's split-axis minimum calculation for the existing tree.
        fn minimum(node: &pane_grid::Node) -> Point {
            match node {
                pane_grid::Node::Pane(_) => Point(PANE_MIN, PANE_MIN),
                pane_grid::Node::Split { axis, a, b, .. } => {
                    let Point(ax, ay) = minimum(a);
                    let Point(bx, by) = minimum(b);
                    match axis {
                        pane_grid::Axis::Horizontal => Point(ax.max(bx), ay + by + GRID_GAP),
                        pane_grid::Axis::Vertical => Point(ax + bx + GRID_GAP, ay.max(by)),
                    }
                }
            }
        }

        self.panes
            .maximized()
            .is_none()
            .then(|| minimum(self.panes.layout()))
    }

    fn return_popout(
        &mut self,
        main: window::Id,
        source: window::Id,
        placement: PopoutPlacement,
    ) -> Task<Message> {
        if self.transfer_popout(main, source, placement).is_none() {
            return Task::none();
        }
        if !self.popout.contains_key(&source) {
            return window::close(source);
        }
        #[cfg(target_os = "windows")]
        if self.popout[&source].0.len() == 1 {
            return window::docking::enable_popup(source);
        }
        Task::none()
    }

    fn transfer_popout(
        &mut self,
        main: window::Id,
        source: window::Id,
        placement: PopoutPlacement,
    ) -> Option<pane_grid::Pane> {
        if source == main {
            return None;
        }
        let (popup, _) = self.popout.get_mut(&source)?;
        let (source_pane, edge) = match placement {
            PopoutPlacement::Manual(pane) => (pane, None),
            #[cfg(any(target_os = "windows", test))]
            PopoutPlacement::Edge(edge) => {
                if popup.len() != 1 || self.panes.maximized().is_some() {
                    return None;
                }
                (*popup.iter().next()?.0, Some(edge))
            }
        };
        popup.get(source_pane)?;

        // Reserve the destination before removing the original state. Moving a pane
        // to a grid edge uses iced's own root split operation.
        let destination = Self::reserve_docking_slot(&mut self.panes, edge)?;
        let destination_state = self.panes.get_mut(destination)?;
        if popup.len() == 1 {
            *destination_state = popup
                .panes
                .remove(&source_pane)
                .expect("validated popup pane");
            self.popout.remove(&source);
        } else if let Some((pane, _)) = popup.close(source_pane) {
            *destination_state = pane;
        } else {
            self.panes.close(destination);
            return None;
        }
        self.focus = Some((main, destination));
        let _ = self.refresh_streams(main);
        Some(destination)
    }

    fn reserve_docking_slot(
        grid: &mut pane_grid::State<pane::State>,
        edge: Option<pane_grid::Edge>,
    ) -> Option<pane_grid::Pane> {
        let target = grid.iter().last().map(|(&pane, _)| pane)?;
        let axis = match edge {
            Some(pane_grid::Edge::Left | pane_grid::Edge::Right) => pane_grid::Axis::Vertical,
            _ => pane_grid::Axis::Horizontal,
        };
        let (destination, _) = grid.split(axis, target, pane::State::new())?;
        if let Some(edge) = edge {
            grid.move_to_edge(destination, edge);
        }
        Some(destination)
    }

    pub fn get_pane(
        &self,
        main_window: window::Id,
        window: window::Id,
        pane: pane_grid::Pane,
    ) -> Option<&pane::State> {
        if main_window == window {
            self.panes.get(pane)
        } else {
            self.popout
                .get(&window)
                .and_then(|(panes, _)| panes.get(pane))
        }
    }

    fn get_mut_pane(
        &mut self,
        main_window: window::Id,
        window: window::Id,
        pane: pane_grid::Pane,
    ) -> Option<&mut pane::State> {
        if main_window == window {
            self.panes.get_mut(pane)
        } else {
            self.popout
                .get_mut(&window)
                .and_then(|(panes, _)| panes.get_mut(pane))
        }
    }

    fn get_mut_pane_state_by_uuid(
        &mut self,
        main_window: window::Id,
        uuid: uuid::Uuid,
    ) -> Option<&mut pane::State> {
        self.iter_all_panes_mut(main_window)
            .find(|(_, _, state)| state.unique_id() == uuid)
            .map(|(_, _, state)| state)
    }

    fn iter_all_panes(
        &self,
        main_window: window::Id,
    ) -> impl Iterator<Item = (window::Id, pane_grid::Pane, &pane::State)> {
        self.panes
            .iter()
            .map(move |(pane, state)| (main_window, *pane, state))
            .chain(self.popout.iter().flat_map(|(window_id, (panes, _))| {
                panes.iter().map(|(pane, state)| (*window_id, *pane, state))
            }))
    }

    fn iter_all_panes_mut(
        &mut self,
        main_window: window::Id,
    ) -> impl Iterator<Item = (window::Id, pane_grid::Pane, &mut pane::State)> {
        self.panes
            .iter_mut()
            .map(move |(pane, state)| (main_window, *pane, state))
            .chain(self.popout.iter_mut().flat_map(|(window_id, (panes, _))| {
                panes
                    .iter_mut()
                    .map(|(pane, state)| (*window_id, *pane, state))
            }))
    }

    fn rebuild_streams_from_index(&mut self) -> Vec<StreamKind> {
        ingestion::rebuild_streams_from_index(&self.stream_index, &mut self.streams)
    }

    pub(crate) fn refresh_market_streams_after_metadata_update(&mut self, main_window: window::Id) {
        self.reconcile_gex_liquidity_references(main_window);
        let _ = self.refresh_streams(main_window);
    }

    fn sync_stream_index_from_panes(&mut self) {
        ingestion::sync_stream_index_from_panes(&self.panes, &self.popout, &mut self.stream_index);
    }

    fn sync_pane_stream_index(
        &mut self,
        main_window: window::Id,
        window: window::Id,
        pane: pane_grid::Pane,
    ) -> bool {
        let key = PaneKey::from_window(main_window, window, pane);
        let Some(state) = self.get_pane(main_window, window, pane) else {
            return self.stream_index.remove_pane(key);
        };
        let streams = ready_streams(&state.streams);
        self.stream_index.set_pane_streams(key, streams)
    }

    fn invalidate_stream_cache(&mut self) {
        self.stream_cache
            .get_mut()
            .expect("stream cache poisoned")
            .invalidate_all();
    }

    fn invalidate_gex_consumers_cache(&mut self) {
        let cache = self.stream_cache.get_mut().expect("stream cache poisoned");
        cache.invalidate_gex_consumers();
        cache.invalidate_policy();
    }

    pub fn view<'a>(
        &'a self,
        main_window: &'a Window,
        tickers_table: &'a TickersTable,
        timezone: UserTimezone,
        allow_native_popout: bool,
    ) -> Element<'a, Message> {
        let pane_grid: Element<_> = PaneGrid::new(&self.panes, |id, pane, maximized| {
            let is_focused = self.focus == Some((main_window.id, id));
            pane.view(
                id,
                self.panes.len(),
                is_focused,
                maximized,
                main_window.id,
                main_window,
                timezone,
                tickers_table,
                allow_native_popout,
            )
        })
        .min_size(240)
        .on_click(pane::Message::PaneClicked)
        .on_drag(pane::Message::PaneDragged)
        .on_resize(8, pane::Message::PaneResized)
        .spacing(6)
        .style(style::pane_grid)
        .into();

        crate::indicators::overlay(pane_grid, &self.panes)
            .map(move |message| Message::Pane(main_window.id, message))
    }

    pub fn view_window<'a>(
        &'a self,
        window: window::Id,
        main_window: &'a Window,
        tickers_table: &'a TickersTable,
        timezone: UserTimezone,
        allow_native_popout: bool,
    ) -> Element<'a, Message> {
        if let Some((state, _)) = self.popout.get(&window) {
            let content = container(
                PaneGrid::new(state, |id, pane, _maximized| {
                    let is_focused = self.focus == Some((window, id));
                    pane.view(
                        id,
                        state.len(),
                        is_focused,
                        false,
                        window,
                        main_window,
                        timezone,
                        tickers_table,
                        allow_native_popout,
                    )
                })
                .on_click(pane::Message::PaneClicked),
            )
            .width(Length::Fill)
            .height(Length::Fill)
            .padding(8);

            crate::indicators::overlay(Element::new(content), state)
                .map(move |message| Message::Pane(window, message))
        } else {
            Element::new(center("No pane found for window"))
                .map(move |message| Message::Pane(window, message))
        }
    }

    pub fn go_back(&mut self, main_window: window::Id) -> bool {
        let Some((window, pane)) = self.focus else {
            return false;
        };

        let Some(state) = self.get_mut_pane(main_window, window, pane) else {
            return false;
        };

        if state.modal.is_some() {
            state.modal = None;
            return true;
        }
        state.dismiss_drawing_interaction()
    }

    /// Borrow visual config, studies, and clusters from an existing pane of the same
    /// content kind, so newly created panes inherit the full set of settings
    /// that the manual "Sync all" button would apply.
    ///
    /// `exclude` is the pane that is being initialized, it is skipped so that
    /// a freshly-set placeholder (from `ContentSelected`) doesn't shadow an
    /// already-configured pane of the same kind.
    fn borrow_synced_settings(
        &self,
        main_window: window::Id,
        content_kind: ContentKind,
        exclude: Option<(window::Id, pane_grid::Pane)>,
    ) -> Option<(
        Option<VisualConfig>,
        Option<data::chart::Study>,
        Option<data::chart::kline::ClusterKind>,
    )> {
        self.iter_all_panes(main_window)
            .find_map(|(win, pane, state)| {
                if state.content.kind() == content_kind && (exclude != Some((win, pane))) {
                    let visual_config = state.settings.visual_config.clone();
                    let studies = state.content.studies();
                    let clusters = state.content.clusters();
                    Some((visual_config, studies, clusters))
                } else {
                    None
                }
            })
    }

    fn init_pane(
        &mut self,
        handles: &AdapterHandles,
        main_window: window::Id,
        window: window::Id,
        selected_pane: pane_grid::Pane,
        ticker_info: TickerInfo,
        content_kind: ContentKind,
    ) -> Task<Message> {
        if content_kind == ContentKind::Starter {
            return Task::none();
        }

        let synced =
            self.borrow_synced_settings(main_window, content_kind, Some((window, selected_pane)));

        let Some(state) = self.get_mut_pane(main_window, window, selected_pane) else {
            return Task::none();
        };

        if let Some((Some(cfg), _, _)) = &synced
            && (state.settings.visual_config.is_none() || state.content.kind() != content_kind)
        {
            state.settings.visual_config = Some(cfg.clone());
        } else if state.content.kind() != content_kind {
            state.settings.visual_config = None;
        }

        let pane_id = state.unique_id();
        let streams = state.set_content_and_streams(vec![ticker_info], content_kind);

        // Apply synced configs now that content is initialized
        if let Some((_, studies, clusters)) = &synced {
            state.apply_synced_settings(studies, clusters);
        }

        self.streams.extend(streams.iter());

        let task = streams
            .iter()
            .find(|stream| matches!(stream, StreamKind::Kline { .. }))
            .map_or_else(Task::none, |stream| {
                fetcher::kline_fetch_task(
                    handles.clone(),
                    self.layout_id,
                    pane_id,
                    *stream,
                    None,
                    None,
                )
                .map(Message::from)
            });
        self.reconcile_gex_liquidity_references(main_window);
        task.chain(self.refresh_streams(main_window))
    }

    pub fn init_focused_pane(
        &mut self,
        handles: &AdapterHandles,
        main_window: window::Id,
        ticker_info: TickerInfo,
        content_kind: ContentKind,
    ) -> Task<Message> {
        if content_kind == ContentKind::Starter {
            return Task::none();
        }

        if self.focus.is_none()
            && self.panes.len() == 1
            && let Some((pane_id, _)) = self.panes.iter().next()
        {
            self.focus = Some((main_window, *pane_id));
        }

        let Some((window, selected_pane)) = self.focus else {
            return Task::done(Message::Notification(Toast::warn(
                "No focused pane found".to_string(),
            )));
        };

        // Inherit settings from an existing pane of the same type
        // (mirrors what the manual "Sync all" button does)
        let synced =
            self.borrow_synced_settings(main_window, content_kind, Some((window, selected_pane)));

        let Some(state) = self.get_mut_pane(main_window, window, selected_pane) else {
            return Task::done(Message::Notification(Toast::warn(
                "No focused pane found".to_string(),
            )));
        };

        if let Some((Some(cfg), _, _)) = &synced
            && (state.settings.visual_config.is_none() || state.content.kind() != content_kind)
        {
            state.settings.visual_config = Some(cfg.clone());
        } else if state.content.kind() != content_kind {
            state.settings.visual_config = None;
        }

        let previous_ticker = state.stream_pair();
        if previous_ticker.is_some() && previous_ticker != Some(ticker_info) {
            state.link_group = None;
        }

        let streams = state.set_content_and_streams(vec![ticker_info], content_kind);

        if let Some((_, studies, clusters)) = &synced {
            state.apply_synced_settings(studies, clusters);
        }

        let pane_id = state.unique_id();

        let task = streams
            .iter()
            .find(|stream| matches!(stream, StreamKind::Kline { .. }))
            .map_or_else(Task::none, |stream| {
                fetcher::kline_fetch_task(
                    handles.clone(),
                    self.layout_id,
                    pane_id,
                    *stream,
                    None,
                    None,
                )
                .map(Message::from)
            });
        self.reconcile_gex_liquidity_references(main_window);
        task.chain(self.refresh_streams(main_window))
    }

    pub fn add_view(
        &mut self,
        handles: &AdapterHandles,
        main_window: window::Id,
        content_kind: ContentKind,
    ) -> Task<Message> {
        let inherited_ticker = self.focus.and_then(|(window, pane)| {
            self.get_pane(main_window, window, pane).and_then(|state| {
                state.stream_pair().or_else(|| {
                    state
                        .gex_liquidity_resolution()
                        .and_then(|(_, _, reference, _)| reference)
                })
            })
        });

        let reusable = self.focus.filter(|(window, pane)| {
            self.get_pane(main_window, *window, *pane)
                .is_some_and(|state| {
                    matches!(state.content, pane::Content::Starter) || !state.content.initialized()
                })
        });

        let target = reusable.or_else(|| {
            self.iter_all_panes(main_window)
                .find(|(_, _, state)| matches!(state.content, pane::Content::Starter))
                .map(|(window, pane, _)| (window, pane))
        });

        let (window, target_pane) = if let Some(target) = target {
            target
        } else {
            let target = self
                .focus
                .filter(|(window, _)| *window == main_window)
                .map(|(_, pane)| pane)
                .or_else(|| self.panes.iter().last().map(|(pane, _)| *pane));
            let Some(target) = target else {
                return Task::none();
            };
            let axis = if self.panes.len() == 1 {
                pane_grid::Axis::Vertical
            } else {
                pane_grid::Axis::Horizontal
            };
            let Some((new_pane, _)) = self.panes.split(axis, target, pane::State::new()) else {
                return Task::none();
            };
            (main_window, new_pane)
        };

        self.focus = Some((window, target_pane));

        let compatible_ticker = inherited_ticker.filter(|ticker| {
            if content_kind == ContentKind::NewsTracker {
                return false;
            }
            content_kind != ContentKind::GexChart
                || exchange::options::resolve_gex_source(ticker.ticker).is_some()
        });
        if let Some(ticker) = compatible_ticker {
            return self.init_pane(
                handles,
                main_window,
                window,
                target_pane,
                ticker,
                content_kind,
            );
        }

        let Some(state) = self.get_mut_pane(main_window, window, target_pane) else {
            return Task::none();
        };
        let task = match state.update(pane::Event::ContentSelected(content_kind)) {
            Some(pane::Effect::FocusWidget(id)) => iced::widget::operation::focus(id),
            _ => Task::none(),
        };
        let streams_changed = self.sync_pane_stream_index(main_window, window, target_pane);
        if streams_changed {
            let _ = self.refresh_streams(main_window);
        }
        self.invalidate_gex_consumers_cache();
        task
    }

    pub fn switch_tickers_in_group(
        &mut self,
        handles: &AdapterHandles,
        main_window: window::Id,
        ticker_info: TickerInfo,
    ) -> Task<Message> {
        if self.focus.is_none()
            && self.panes.len() == 1
            && let Some((pane_id, _)) = self.panes.iter().next()
        {
            self.focus = Some((main_window, *pane_id));
        }

        let link_group = self.focus.and_then(|(window, pane)| {
            self.get_pane(main_window, window, pane)
                .and_then(|state| state.link_group)
        });

        if let Some(group) = link_group {
            let pane_infos: Vec<(window::Id, pane_grid::Pane, ContentKind)> = self
                .iter_all_panes_mut(main_window)
                .filter_map(|(window, pane, state)| {
                    if state.link_group == Some(group) {
                        Some((window, pane, state.content.kind()))
                    } else {
                        None
                    }
                })
                .collect();

            let tasks: Vec<Task<Message>> = pane_infos
                .iter()
                .map(|(window, pane, content_kind)| {
                    self.init_pane(
                        handles,
                        main_window,
                        *window,
                        *pane,
                        ticker_info,
                        *content_kind,
                    )
                })
                .collect();
            self.reconcile_gex_liquidity_references(main_window);
            Task::batch(tasks).chain(self.refresh_streams(main_window))
        } else if let Some((window, pane)) = self.focus {
            if let Some(state) = self.get_mut_pane(main_window, window, pane) {
                let content_kind = state.content.kind();
                self.init_focused_pane(handles, main_window, ticker_info, content_kind)
            } else {
                Task::done(Message::Notification(Toast::warn(
                    "Couldn't get focused pane's content".to_string(),
                )))
            }
        } else {
            Task::done(Message::Notification(Toast::warn(
                "No link group or focused pane found".to_string(),
            )))
        }
    }

    pub fn toggle_trade_fetch(&mut self, is_enabled: bool, main_window: &Window) {
        fetcher::toggle_trade_fetch(is_enabled);

        self.iter_all_panes_mut(main_window.id)
            .for_each(|(_, _, state)| {
                if let pane::Content::Kline { chart, kind, .. } = &mut state.content
                    && matches!(kind, data::chart::KlineChartKind::Footprint { .. })
                    && let Some(c) = chart
                {
                    c.reset_request_handler();

                    if !is_enabled {
                        state.status = pane::Status::Ready;
                    }
                }
            });
    }

    pub fn invalidate_market_data_cache(&mut self, main_window: &Window) {
        // Dropping the handles aborts old backfill workers so they cannot
        // repopulate the cache immediately after it has been cleared.
        self.backfill.clear_pending_and_handles();

        self.iter_all_panes_mut(main_window.id)
            .for_each(|(_, _, state)| {
                if let pane::Content::Kline {
                    chart: Some(chart), ..
                } = &mut state.content
                {
                    chart.invalidate_market_data_cache();
                    state.status = pane::Status::Ready;
                }
            });
    }

    pub fn distribute_fetched_data(
        &mut self,
        _main_window: window::Id,
        pane_id: uuid::Uuid,
        data: FetchedData,
        stream_type: StreamKind,
        skip_stale_check: bool,
    ) -> Task<Message> {
        ingestion::distribute_fetched_data(
            &mut self.panes,
            &mut self.popout,
            &mut self.trade_fetches,
            pane_id,
            data,
            stream_type,
            skip_stale_check,
        )
    }

    pub fn update_latest_klines(
        &mut self,
        stream: &StreamKind,
        kline: &Kline,
        received_at: UnixMs,
        _main_window: window::Id,
    ) -> Task<Message> {
        ingestion::update_latest_klines(
            &mut self.panes,
            &mut self.popout,
            &mut self.stream_index,
            &mut self.backfill,
            &mut self.market,
            &mut self.streams,
            self.stream_cache.get_mut().expect("stream cache poisoned"),
            stream,
            kline,
            received_at,
        )
    }

    pub fn ingest_depth(
        &mut self,
        stream: &StreamKind,
        update_t: UnixMs,
        depth: &Arc<Depth>,
        _main_window: window::Id,
    ) -> Task<Message> {
        ingestion::ingest_depth(
            &mut self.panes,
            &mut self.popout,
            &mut self.stream_index,
            &mut self.market,
            &mut self.streams,
            self.stream_cache.get_mut().expect("stream cache poisoned"),
            stream,
            update_t,
            depth,
        )
    }

    pub fn ingest_depth_discontinuous(
        &mut self,
        stream: &StreamKind,
        update_t: UnixMs,
        depth: &Arc<Depth>,
        reason: exchange::DepthDiscontinuityReason,
        _main_window: window::Id,
    ) -> Task<Message> {
        ingestion::ingest_depth_discontinuous(
            &mut self.panes,
            &mut self.popout,
            &mut self.stream_index,
            &mut self.market,
            &mut self.streams,
            self.stream_cache.get_mut().expect("stream cache poisoned"),
            stream,
            update_t,
            depth,
            reason,
        )
    }

    pub fn iceberg_requirements(
        &self,
        main_window: window::Id,
    ) -> Vec<(
        crate::connector::iceberg::DetectorKey,
        data::orderflow::iceberg::IcebergDetectorConfig,
    )> {
        self.iter_all_panes(main_window)
            .filter_map(|(_, _, pane_state)| match &pane_state.content {
                pane::Content::Heatmap {
                    chart: Some(chart), ..
                } => {
                    let config = chart.visual_config().iceberg_detector;
                    config.enabled.then(|| (chart.detector_key(), config))
                }
                pane::Content::ShaderHeatmap {
                    chart: Some(chart), ..
                } => {
                    let config = chart.visual_config().iceberg_detector;
                    config.enabled.then(|| {
                        (
                            crate::connector::iceberg::DetectorKey {
                                ticker_info: chart.ticker_info,
                                tick_size: chart.tick_size(),
                            },
                            config,
                        )
                    })
                }
                _ => None,
            })
            .collect()
    }

    pub fn ingest_iceberg_events(
        &mut self,
        events: &[data::orderflow::iceberg::IcebergEvent],
        _main_window: window::Id,
    ) {
        ingestion::ingest_iceberg_events(&mut self.panes, &mut self.popout, events);
    }

    pub fn ingest_trades(
        &mut self,
        stream: &StreamKind,
        buffer: Box<[Trade]>,
        update_t: UnixMs,
        _main_window: window::Id,
    ) -> Task<Message> {
        ingestion::ingest_trades(
            &mut self.panes,
            &mut self.popout,
            &mut self.stream_index,
            &mut self.backfill,
            &mut self.market,
            &mut self.streams,
            self.stream_cache.get_mut().expect("stream cache poisoned"),
            stream,
            buffer,
            update_t,
        )
    }

    pub fn invalidate_all_panes(&mut self, main_window: window::Id) {
        self.iter_all_panes_mut(main_window)
            .for_each(|(_, _, state)| {
                let _ = state.invalidate(Instant::now());
            });
    }

    pub fn park_for_inactive_layout(&mut self, main_window: window::Id) {
        self.iter_all_panes_mut(main_window)
            .for_each(|(_, _, state)| state.park_for_inactive_layout());
    }

    pub fn tick(
        &mut self,
        now: Instant,
        data_sources: &DataSources,
        main_window: window::Id,
    ) -> Task<Message> {
        if self.market.policy_due(now) {
            let policy = self.market_policy(main_window);
            self.market.apply_policy(policy, now);
        }
        self.trade_fetches.purge_stale(now);

        // Clean up backfill handles when no backfills are pending.
        if let Some(cleared) = self.backfill.clear_handles_if_idle() {
            log::debug!("BACKFILL HandleCleanup | cleared={cleared} handles");
        }

        let mut tasks = vec![];
        let dispatch_cursor = self.market.store().live_trade_cursor();
        let mut pending_trade_fetches = Vec::new();

        let mut streams_changed = false;
        let mut tick_state = |state: &mut pane::State| match state.tick(now) {
            Some(pane::Action::Chart(action)) => match action {
                chart::Action::ErrorOccurred(err) => {
                    state.status = pane::Status::Ready;
                    state.notifications.push(Toast::error(err.to_string()));
                }
                chart::Action::RequestFetch(reqs) => {
                    tasks.push(queue_pane_fetch(
                        state,
                        reqs,
                        data_sources,
                        self.layout_id,
                        dispatch_cursor,
                        &mut pending_trade_fetches,
                    ));
                }
                chart::Action::RequestPalette => {
                    tasks.push(Task::done(Message::RequestPalette));
                }
            },
            Some(pane::Action::Panel(_action)) => {}
            Some(pane::Action::ResolveStreams(streams)) => {
                tasks.push(Task::done(Message::ResolveStreams(
                    state.unique_id(),
                    streams,
                )));
            }
            Some(pane::Action::ResolveContent) => match state.stream_pair_kind() {
                Some(StreamPairKind::MultiSource(tickers)) => {
                    state.set_content_and_streams(tickers, state.content.kind());
                    streams_changed = true;
                }
                Some(StreamPairKind::SingleSource(ticker)) => {
                    state.set_content_and_streams(vec![ticker], state.content.kind());
                    streams_changed = true;
                }
                None => {}
            },
            None => {}
        };

        // tick only the maximized pane if there is any, otherwise tick all panes
        let maximized_pane = self.panes.maximized();
        for (pane_id, state) in self.panes.iter_mut() {
            if maximized_pane.is_some_and(|maximized| *pane_id != maximized) {
                continue;
            }

            tick_state(state);
        }

        for (popout_state, _) in self.popout.values_mut() {
            for (_, state) in popout_state.iter_mut() {
                tick_state(state);
            }
        }
        self.trade_fetches.extend(pending_trade_fetches);

        let task = Task::batch(tasks);
        if streams_changed {
            task.chain(self.refresh_streams(main_window))
        } else {
            task
        }
    }

    pub fn resolve_tape_streams(
        &mut self,
        main_window: window::Id,
        pane_id: uuid::Uuid,
        configured: &[PersistStreamKind],
        metadata: impl FnMut(&exchange::Ticker) -> Option<TickerInfo>,
    ) -> Option<Result<Task<Message>, String>> {
        let state = self.get_mut_pane_state_by_uuid(main_window, pane_id)?;
        if !matches!(state.content, pane::Content::TimeAndSales(_)) {
            return None;
        }
        Some(
            state
                .restore_tape_sources(configured.to_vec(), metadata)
                .map(|changed| {
                    if changed {
                        self.refresh_streams(main_window)
                    } else {
                        Task::none()
                    }
                }),
        )
    }

    pub fn resolve_streams(
        &mut self,
        main_window: window::Id,
        pane_id: uuid::Uuid,
        streams: Vec<StreamKind>,
    ) -> Task<Message> {
        log::debug!(
            "STREAM ResolveReady | pane={} streams={}",
            fetcher::short_id(pane_id),
            fetcher::format_streams(&streams)
        );
        if let Some(state) = self.get_mut_pane_state_by_uuid(main_window, pane_id) {
            state.streams = ResolvedStream::Ready(streams.clone());
        }
        self.refresh_streams(main_window)
    }

    pub fn block_streams(&mut self, main_window: window::Id, pane_id: uuid::Uuid, reason: String) {
        if let Some(state) = self.get_mut_pane_state_by_uuid(main_window, pane_id) {
            match &mut state.streams {
                ResolvedStream::Waiting { streams, .. } => {
                    state.streams = ResolvedStream::Blocked {
                        streams: streams.clone(),
                        reason,
                        last_attempt: None,
                    };
                }
                ResolvedStream::Blocked {
                    reason: old_reason, ..
                } => {
                    *old_reason = reason;
                }
                _ => {}
            }
        }
    }

    pub fn news_subscriptions(
        &self,
        main_window: window::Id,
        proxy: Option<&exchange::proxy::Proxy>,
    ) -> Subscription<Message> {
        Subscription::batch(self.iter_all_panes(main_window).map(|(_, _, state)| {
            state
                .news_subscription(proxy.cloned())
                .with(state.unique_id())
                .map(|(id, event)| Message::News(id, event))
        }))
    }

    pub fn market_subscriptions(
        &self,
        handles: &AdapterHandles,
        metadata: impl Fn(&exchange::Ticker) -> Option<TickerInfo>,
    ) -> Subscription<exchange::Event> {
        let pane_count = self.panes.iter().count()
            + self
                .popout
                .values()
                .map(|(state, _)| state.iter().count())
                .sum::<usize>();
        streams::market_subscriptions(&self.streams, pane_count, handles, metadata)
    }

    pub fn theme_updated(&mut self, main_window: window::Id, theme: &iced_core::Theme) {
        self.iter_all_panes_mut(main_window)
            .for_each(|(_, _, state)| {
                state.content.update_theme(theme);
            });
    }

    fn refresh_streams(&mut self, _main_window: window::Id) -> Task<Message> {
        ingestion::refresh_streams(
            &self.panes,
            &self.popout,
            &mut self.stream_index,
            &mut self.streams,
            self.stream_cache.get_mut().expect("stream cache poisoned"),
        );
        Task::none()
    }

    /// Complete set of market streams currently required by the dashboard.
    /// Used by the application-level connectivity tracker to avoid treating a
    /// partial reconnect as a fully restored connection.
    pub fn market_streams_connected(&mut self, streams: &[StreamKind], now: UnixMs) {
        ingestion::market_streams_connected(&mut self.market, streams, now);
    }

    pub fn market_streams_disconnected(&mut self, streams: &[StreamKind]) {
        ingestion::market_streams_disconnected(
            &mut self.panes,
            &mut self.popout,
            &self.stream_index,
            &mut self.market,
            streams,
        );
    }

    pub fn market_policy(&self, main_window: window::Id) -> crate::connector::market::MarketPolicy {
        let mut cache = self.stream_cache.lock().expect("stream cache poisoned");
        cache.market_policy(|| self.compute_market_policy(main_window))
    }

    fn compute_market_policy(
        &self,
        main_window: window::Id,
    ) -> crate::connector::market::MarketPolicy {
        let mut policy = crate::connector::market::MarketPolicy {
            pinned_tickers: self.policy_active_tickers(main_window),
            historical_trade_tickers: self.policy_historical_trade_tickers(main_window),
            ..Default::default()
        };

        for (_, _, pane) in self.iter_all_panes(main_window) {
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
                for ticker in self.policy_active_tickers_for_pane(pane).into_iter() {
                    policy.heatmap_trades.insert(ticker);
                }
            }
        }

        policy
    }

    fn policy_active_tickers(&self, main_window: window::Id) -> Vec<TickerInfo> {
        let mut tickers = Vec::new();
        for (_, _, pane_state) in self.iter_all_panes(main_window) {
            for ticker in self.policy_active_tickers_for_pane(pane_state) {
                if !tickers.contains(&ticker) {
                    tickers.push(ticker);
                }
            }
        }
        tickers
    }

    fn policy_active_tickers_for_pane(&self, pane_state: &pane::State) -> Vec<TickerInfo> {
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
        &self,
        main_window: window::Id,
    ) -> rustc_hash::FxHashSet<TickerInfo> {
        let mut tickers = rustc_hash::FxHashSet::default();
        for (_, _, pane_state) in self.iter_all_panes(main_window) {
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

    pub fn configured_market_streams(
        &self,
        metadata: impl Fn(&exchange::Ticker) -> Option<TickerInfo>,
    ) -> Vec<StreamKind> {
        let mut cache = self.stream_cache.lock().expect("stream cache poisoned");
        cache
            .market_streams(|| streams::all_unique_streams(&self.streams, metadata))
            .to_vec()
    }

    pub fn startup_load_status(&self, main_window: window::Id) -> StartupLoadStatus {
        let mut status = StartupLoadStatus::default();

        for (_, _, pane_state) in self.iter_all_panes(main_window) {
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

    /// Historical gap backfill after WS disconnect.
    ///
    /// For each disconnected trade/kline stream, finds all panes that use it and
    /// requests a historical fetch from `last_seen + 1ms` to `now`. Skips depth
    /// streams (stateful snapshot, no gap fill needed).
    ///
    /// Long trade and candle gaps are split into sequential chunks. This
    /// recovers the complete offline interval without launching a burst of
    /// concurrent REST calls or silently dropping older data.
    pub fn backfill_disconnected_streams(
        &mut self,
        data_sources: &DataSources,
        _main_window: window::Id,
        streams: &[StreamKind],
        disconnect_last_seen: &HashMap<StreamKind, UnixMs>,
        now: UnixMs,
        reason: &str,
    ) -> Task<Message> {
        ingestion::backfill_disconnected_streams(
            &self.panes,
            &self.popout,
            &mut self.backfill,
            data_sources,
            self.layout_id,
            streams,
            disconnect_last_seen,
            now,
            reason,
        )
    }

    /// Records that a WS disconnect happened, deferring backfill until reconnect.
    /// At disconnect time the gap is tiny (last_seen → disconnect ≈ 87ms),
    /// so we wait for reconnect to compute the real offline duration.
    pub fn record_pending_disconnect_gaps(
        &mut self,
        streams: &[StreamKind],
        disconnected_at: UnixMs,
    ) {
        ingestion::record_pending_disconnect_gaps(&mut self.backfill, streams, disconnected_at);
    }

    /// Computes real offline gap from stored disconnect state and enqueues backfill.
    /// Called when WS reconnects — the gap is now `last_seen → reconnect_time`
    /// which accurately reflects the offline duration.
    pub fn execute_reconnect_backfill(
        &mut self,
        data_sources: &DataSources,
        _main_window: window::Id,
        reconnect_time: UnixMs,
    ) -> Task<Message> {
        ingestion::execute_reconnect_backfill(
            &self.panes,
            &self.popout,
            &mut self.backfill,
            data_sources,
            self.layout_id,
            reconnect_time,
        )
    }
}

impl From<fetcher::FetchUpdate> for Message {
    fn from(update: fetcher::FetchUpdate) -> Self {
        match update {
            fetcher::FetchUpdate::Status { pane_id, status } => match status {
                fetcher::FetchTaskStatus::Loading(info) => Message::ChangePaneStatus(
                    pane_id,
                    pane::Status::Loading {
                        info,
                        source: pane::LoadingSource::Historical,
                    },
                ),
                fetcher::FetchTaskStatus::Completed {
                    req_id,
                    fetch,
                    trade_outcome,
                } => Message::FetchCompleted {
                    pane_id,
                    req_id,
                    fetch,
                    trade_outcome,
                },
            },
            fetcher::FetchUpdate::Data {
                layout_id,
                pane_id,
                stream,
                data,
            } => Message::DistributeFetchedData {
                layout_id,
                pane_id,
                stream,
                data,
            },
            fetcher::FetchUpdate::Error {
                pane_id,
                error,
                req_id,
                fetch,
            } => Message::FetchFailed {
                pane_id,
                error,
                req_id,
                fetch,
            },
        }
    }
}

#[cfg(test)]
mod startup_load_status_tests {
    use super::*;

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

#[cfg(test)]
mod stream_invalidation_tests {
    use super::stream_index::{PaneKey, StreamRouteKey};
    use super::*;
    use crate::connector::client::DataSources;
    use crate::modal::pane::stream::{Message as StreamMessage, Modifier, ModifierKind};
    use crate::windowing::WindowingMode;
    use data::chart::Basis;
    use exchange::{
        Ticker, Timeframe,
        adapter::{AdapterHandles, Exchange, StreamTicksize, Venue},
    };
    use iced::widget::pane_grid;

    fn ticker(symbol: &str, tick_size: f32) -> TickerInfo {
        TickerInfo::new(
            Ticker::new(symbol, Exchange::BinanceLinear),
            tick_size,
            0.001,
            None,
        )
    }

    fn dirty_flags(dashboard: &Dashboard) -> (bool, bool, bool) {
        dashboard
            .stream_cache
            .lock()
            .expect("stream cache")
            .dirty_flags()
    }

    fn test_data_sources() -> DataSources {
        let client = reqwest::Client::new();
        let exchange = AdapterHandles::spawn_venues(&client, std::iter::empty::<Venue>(), None);
        DataSources {
            exchange,
            server: None,
        }
    }

    #[test]
    fn metadata_refresh_invalidates_all_caches_and_recomputes_market_streams() {
        let main = window::Id::unique();
        let layout_id = uuid::Uuid::new_v4();
        let original = ticker("BTCUSDT", 0.01);
        let updated = ticker("BTCUSDT", 0.1);
        let mut pane = pane::State::default();
        pane.streams = ResolvedStream::Ready(vec![StreamKind::Trades {
            ticker_info: original,
        }]);
        let mut dashboard =
            Dashboard::from_config(Configuration::Pane(pane), Vec::new(), layout_id);

        let metadata_calls = std::cell::Cell::new(0usize);
        let initial = dashboard.configured_market_streams(|_| {
            metadata_calls.set(metadata_calls.get() + 1);
            Some(original)
        });
        assert_eq!(
            initial,
            vec![StreamKind::Trades {
                ticker_info: original
            }]
        );
        assert_eq!(metadata_calls.get(), 1);

        let cached = dashboard.configured_market_streams(|_| {
            metadata_calls.set(metadata_calls.get() + 1);
            Some(updated)
        });
        assert_eq!(cached, initial);
        assert_eq!(metadata_calls.get(), 1, "cached streams must not recompute");

        let _ = dashboard.gex_consumers();
        let _ = dashboard.market_policy(main);
        assert_eq!(dirty_flags(&dashboard), (false, false, false));

        dashboard.refresh_market_streams_after_metadata_update(main);
        assert_eq!(dirty_flags(&dashboard), (true, true, true));

        let refreshed = dashboard.configured_market_streams(|_| {
            metadata_calls.set(metadata_calls.get() + 1);
            Some(updated)
        });
        assert_eq!(
            refreshed,
            vec![StreamKind::Trades {
                ticker_info: updated
            }]
        );
        assert_eq!(metadata_calls.get(), 2);
    }

    #[test]
    fn redocking_popout_rekeys_stream_index_and_invalidates_caches() {
        let main = window::Id::unique();
        let info = ticker("ETHUSDT", 0.01);
        let stream = StreamKind::Depth {
            ticker_info: info,
            depth_aggr: StreamTicksize::Client,
            push_freq: exchange::PushFrequency::ServerDefault,
        };
        let mut popout_pane = pane::State::default();
        popout_pane.streams = ResolvedStream::Ready(vec![stream]);
        let mut dashboard = Dashboard::from_config(
            Configuration::Pane(pane::State::new()),
            vec![(Configuration::Pane(popout_pane), WindowSpec::default())],
            uuid::Uuid::new_v4(),
        );
        let source = *dashboard.popout.keys().next().expect("popout window");
        let source_pane = *dashboard
            .popout
            .get(&source)
            .expect("popout state")
            .0
            .iter()
            .next()
            .expect("popout pane")
            .0;
        assert_eq!(
            dashboard.stream_index.subscribers(&stream),
            &[PaneKey::popout(source, source_pane)]
        );
        assert_eq!(dashboard.configured_market_streams(|_| None), vec![stream]);
        let _ = dashboard.gex_consumers();
        let _ = dashboard.market_policy(main);
        assert_eq!(dirty_flags(&dashboard), (false, false, false));

        let destination = dashboard
            .transfer_popout(main, source, PopoutPlacement::Edge(pane_grid::Edge::Right))
            .expect("redock pane into main grid");

        assert_eq!(
            dashboard.stream_index.subscribers(&stream),
            &[PaneKey::main(destination)]
        );
        assert!(dashboard.popout.is_empty());
        assert_eq!(dirty_flags(&dashboard), (true, true, true));
        assert_eq!(dashboard.configured_market_streams(|_| None), vec![stream]);
    }

    #[test]
    fn basis_change_updates_stream_index_and_invalidates_caches() {
        let main = window::Id::unique();
        let layout_id = uuid::Uuid::new_v4();
        let info = ticker("BTCUSDT", 0.01);
        let mut pane = pane::State::default();
        let initial_streams =
            pane.set_content_and_streams(vec![info], ContentKind::CandlestickChart);
        let initial_kline = initial_streams
            .iter()
            .find(|stream| matches!(stream, StreamKind::Kline { .. }))
            .copied()
            .expect("initial kline stream");
        pane.modal = Some(crate::modal::pane::Modal::StreamModifier(Modifier::new(
            ModifierKind::Candlestick(Basis::Time(Timeframe::M15)),
        )));
        let mut dashboard =
            Dashboard::from_config(Configuration::Pane(pane), Vec::new(), layout_id);
        let pane_id = *dashboard.panes.iter().next().expect("main pane").0;

        let _ = dashboard.configured_market_streams(|_| None);
        let _ = dashboard.gex_consumers();
        let _ = dashboard.market_policy(main);
        assert_eq!(dirty_flags(&dashboard), (false, false, false));

        let data_sources = test_data_sources();
        let main_window = Window::new(main);
        let target = StreamKind::Kline {
            ticker_info: info,
            timeframe: Timeframe::M1,
        };
        let (task, event) = dashboard.update(
            Message::Pane(
                main,
                pane::Message::PaneEvent(
                    pane_id,
                    pane::Event::StreamModifierChanged(StreamMessage::BasisSelected(Basis::Time(
                        Timeframe::M1,
                    ))),
                ),
            ),
            &main_window,
            &layout_id,
            &data_sources,
            WindowingMode::platform_default(),
        );
        drop(task);
        assert!(event.is_none());

        assert_eq!(dirty_flags(&dashboard), (true, true, true));
        assert_eq!(
            dashboard.stream_index.subscribers(&target),
            &[PaneKey::main(pane_id)]
        );
        assert!(
            dashboard
                .stream_index
                .subscribers(&initial_kline)
                .is_empty()
        );
        let market_streams = dashboard.configured_market_streams(|_| None);
        assert!(market_streams.contains(&target));
        assert!(!market_streams.contains(&initial_kline));
    }

    #[derive(Debug, Clone, Copy)]
    enum TradePaneKind {
        Tape,
        Ladder,
        Kline,
        Heatmap,
    }

    fn test_trade(time: UnixMs, price: f64, qty: f64) -> Trade {
        Trade {
            id: None,
            time,
            is_sell: false,
            price: exchange::unit::Price::from_f64(price),
            qty: exchange::unit::Qty::from_f64(qty),
        }
    }

    fn trade_pane(kind: TradePaneKind, info: TickerInfo) -> pane::State {
        let content = match kind {
            TradePaneKind::Tape => pane::Content::TimeAndSales(Some(
                crate::screen::dashboard::panel::timeandsales::TimeAndSales::new(None, &[info]),
            )),
            TradePaneKind::Ladder => {
                pane::Content::Ladder(Some(crate::screen::dashboard::panel::ladder::Ladder::new(
                    None,
                    info,
                    exchange::unit::PriceStep::from(info.min_ticksize),
                )))
            }
            TradePaneKind::Kline => {
                let chart = crate::chart::kline::KlineChart::new(
                    data::chart::ViewConfig::default(),
                    Basis::Time(Timeframe::M5),
                    exchange::unit::PriceStep::from(info.min_ticksize),
                    &[],
                    Vec::new(),
                    &[],
                    info,
                    &data::chart::KlineChartKind::Candles,
                    None,
                );
                pane::Content::Kline {
                    chart: Some(Box::new(chart)),
                    indicators: Vec::new(),
                    layout: data::chart::ViewConfig::default(),
                    kind: data::chart::KlineChartKind::Candles,
                    drawings: Vec::new(),
                }
            }
            TradePaneKind::Heatmap => {
                let indicator = data::chart::indicator::HeatmapIndicator::Volume;
                let chart = crate::chart::heatmap::HeatmapChart::new(
                    data::chart::ViewConfig::default(),
                    Basis::Time(Timeframe::M1),
                    exchange::unit::PriceStep::from(info.min_ticksize),
                    &[indicator],
                    info,
                    None,
                    Vec::new(),
                );
                pane::Content::Heatmap {
                    chart: Some(Box::new(chart)),
                    indicators: vec![indicator],
                    layout: data::chart::ViewConfig::default(),
                    studies: Vec::new(),
                }
            }
        };
        let mut state = pane::State::from_config(
            content,
            Vec::new(),
            data::layout::pane::Settings::default(),
            None,
        );
        state.streams = ResolvedStream::Ready(vec![StreamKind::Trades { ticker_info: info }]);
        state
    }

    fn assert_pane_received_trade(state: &pane::State, kind: TradePaneKind) {
        match (&state.content, kind) {
            (pane::Content::TimeAndSales(Some(panel)), TradePaneKind::Tape) => {
                assert!(
                    !crate::screen::dashboard::panel::Panel::is_empty(panel),
                    "tape panel must receive the routed trade"
                );
            }
            (pane::Content::Ladder(Some(panel)), TradePaneKind::Ladder) => {
                assert!(
                    !crate::screen::dashboard::panel::Panel::is_empty(panel),
                    "ladder panel must receive the routed trade"
                );
            }
            (
                pane::Content::Kline {
                    chart: Some(chart), ..
                },
                TradePaneKind::Kline,
            ) => {
                assert_eq!(
                    chart.raw_trade_count(),
                    1,
                    "kline chart must receive the routed trade"
                );
            }
            (
                pane::Content::Heatmap {
                    chart: Some(chart), ..
                },
                TradePaneKind::Heatmap,
            ) => {
                assert_eq!(
                    chart.grouped_trade_count(),
                    1,
                    "heatmap chart must receive the routed trade"
                );
            }
            _ => panic!("unexpected pane content for {kind:?}"),
        }
    }

    fn prime_stream_caches(dashboard: &Dashboard, main: window::Id) {
        let _ = dashboard.configured_market_streams(|_| None);
        let _ = dashboard.gex_consumers();
        let _ = dashboard.market_policy(main);
        assert_eq!(dirty_flags(dashboard), (false, false, false));
    }

    fn store_trade_count(dashboard: &Dashboard, ticker_info: TickerInfo) -> usize {
        let mut cursor = data::store::LiveTradeCursor::default();
        dashboard
            .market
            .store()
            .live_trades(ticker_info, &mut cursor)
            .map(|(_, rows)| rows.len())
            .sum()
    }

    #[test]
    fn ingest_trades_routes_across_metadata_updates_in_main_window() {
        let main = window::Id::unique();
        let old = ticker("BTCUSDT", 0.01);
        let updated = ticker("BTCUSDT", 0.1);
        let updated_stream = StreamKind::Trades {
            ticker_info: updated,
        };
        for kind in [
            TradePaneKind::Tape,
            TradePaneKind::Ladder,
            TradePaneKind::Kline,
            TradePaneKind::Heatmap,
        ] {
            let mut dashboard = Dashboard::from_config(
                Configuration::Pane(trade_pane(kind, old)),
                Vec::new(),
                uuid::Uuid::new_v4(),
            );
            prime_stream_caches(&dashboard, main);

            let buffer =
                vec![test_trade(UnixMs::now().saturating_sub(500), 100.0, 2.0)].into_boxed_slice();
            let _ = dashboard.ingest_trades(&updated_stream, buffer, UnixMs::now(), main);

            assert_eq!(
                dirty_flags(&dashboard),
                (false, false, false),
                "routing must not fall back to refresh_streams for {kind:?}"
            );
            let state = dashboard.panes.iter().next().expect("main pane").1;
            assert_pane_received_trade(state, kind);
            assert_eq!(store_trade_count(&dashboard, old), 1);
            assert_eq!(store_trade_count(&dashboard, updated), 1);
        }
    }

    #[test]
    fn ingest_trades_routes_across_metadata_updates_in_popout_window() {
        let main = window::Id::unique();
        let old = ticker("BTCUSDT", 0.01);
        let updated = ticker("BTCUSDT", 0.1);
        let updated_stream = StreamKind::Trades {
            ticker_info: updated,
        };
        for kind in [
            TradePaneKind::Tape,
            TradePaneKind::Ladder,
            TradePaneKind::Kline,
            TradePaneKind::Heatmap,
        ] {
            let mut dashboard = Dashboard::from_config(
                Configuration::Pane(pane::State::new()),
                vec![(
                    Configuration::Pane(trade_pane(kind, old)),
                    WindowSpec::default(),
                )],
                uuid::Uuid::new_v4(),
            );
            prime_stream_caches(&dashboard, main);

            let buffer =
                vec![test_trade(UnixMs::now().saturating_sub(500), 100.0, 2.0)].into_boxed_slice();
            let _ = dashboard.ingest_trades(&updated_stream, buffer, UnixMs::now(), main);

            assert_eq!(
                dirty_flags(&dashboard),
                (false, false, false),
                "popout routing must not fall back to refresh_streams for {kind:?}"
            );
            let state = dashboard
                .popout
                .values()
                .next()
                .expect("popout")
                .0
                .iter()
                .next()
                .expect("popout pane")
                .1;
            assert_pane_received_trade(state, kind);
            assert_eq!(store_trade_count(&dashboard, old), 1);
        }
    }

    #[test]
    fn ingest_trades_routes_across_metadata_updates_after_redock() {
        let main = window::Id::unique();
        let old = ticker("BTCUSDT", 0.01);
        let updated = ticker("BTCUSDT", 0.1);
        let updated_stream = StreamKind::Trades {
            ticker_info: updated,
        };
        for kind in [
            TradePaneKind::Tape,
            TradePaneKind::Ladder,
            TradePaneKind::Kline,
            TradePaneKind::Heatmap,
        ] {
            let mut dashboard = Dashboard::from_config(
                Configuration::Pane(pane::State::new()),
                vec![(
                    Configuration::Pane(trade_pane(kind, old)),
                    WindowSpec::default(),
                )],
                uuid::Uuid::new_v4(),
            );
            let source = *dashboard.popout.keys().next().expect("popout window");
            let destination = dashboard
                .transfer_popout(main, source, PopoutPlacement::Edge(pane_grid::Edge::Right))
                .expect("redock pane into main grid");
            assert!(dashboard.popout.is_empty());
            prime_stream_caches(&dashboard, main);

            let buffer =
                vec![test_trade(UnixMs::now().saturating_sub(500), 100.0, 2.0)].into_boxed_slice();
            let _ = dashboard.ingest_trades(&updated_stream, buffer, UnixMs::now(), main);

            assert_eq!(
                dirty_flags(&dashboard),
                (false, false, false),
                "redocked routing must not fall back to refresh_streams for {kind:?}"
            );
            let state = dashboard.panes.get(destination).expect("redocked pane");
            assert_pane_received_trade(state, kind);
            assert_eq!(store_trade_count(&dashboard, old), 1);
        }
    }

    #[test]
    fn trade_watermarks_survive_metadata_updates_across_disconnect() {
        let main = window::Id::unique();
        let old = ticker("BTCUSDT", 0.01);
        let updated = ticker("BTCUSDT", 0.1);
        let old_stream = StreamKind::Trades { ticker_info: old };
        let updated_stream = StreamKind::Trades {
            ticker_info: updated,
        };
        let mut dashboard = Dashboard::from_config(
            Configuration::Pane(trade_pane(TradePaneKind::Tape, old)),
            Vec::new(),
            uuid::Uuid::new_v4(),
        );
        let now = UnixMs::now();
        let first_t = now.saturating_sub(3_000);
        let second_t = now.saturating_sub(2_000);

        let _ = dashboard.ingest_trades(
            &old_stream,
            vec![test_trade(first_t, 100.0, 1.0)].into_boxed_slice(),
            first_t,
            main,
        );
        let _ = dashboard.ingest_trades(
            &updated_stream,
            vec![test_trade(second_t, 101.0, 1.0)].into_boxed_slice(),
            second_t,
            main,
        );

        let route = StreamRouteKey::from_stream(&old_stream);
        assert_eq!(dashboard.backfill.watermark_count(), 1);
        assert_eq!(dashboard.backfill.watermark(route), Some(second_t));

        let disconnect_at = now.saturating_add(1_000);
        dashboard.record_pending_disconnect_gaps(&[old_stream], disconnect_at);
        dashboard
            .record_pending_disconnect_gaps(&[updated_stream], disconnect_at.saturating_add(50));

        let pending = dashboard
            .backfill
            .pending_disconnect()
            .expect("pending disconnect");
        assert_eq!(pending.stream_last_seen.len(), 1);
        let (_, last_seen) = pending
            .stream_last_seen
            .get(&route)
            .expect("canonical pending watermark");
        assert_eq!(*last_seen, second_t);

        let _ = dashboard.execute_reconnect_backfill(
            &test_data_sources(),
            main,
            disconnect_at.saturating_add(2_000),
        );
        assert!(dashboard.backfill.pending_disconnect().is_none());
    }

    #[test]
    fn market_policy_merges_depth_retention_across_metadata_updates() {
        let old = ticker("BTCUSDT", 0.01);
        let updated = ticker("BTCUSDT", 0.1);
        let old_sub = data::store::DepthSubscription {
            ticker_info: old,
            depth_aggr: StreamTicksize::Client,
            push_freq: exchange::PushFrequency::ServerDefault,
        };
        let updated_sub = data::store::DepthSubscription {
            ticker_info: updated,
            ..old_sub
        };
        let mut policy = crate::connector::market::MarketPolicy::default();
        policy.set_depth_retention(old_sub, data::store::DepthRetention::Live);
        policy.retain_heatmap(updated, Some(updated_sub));

        assert_eq!(policy.depths.len(), 1);
        assert_eq!(
            policy.depths.values().next(),
            Some(&data::store::DepthRetention::Heatmap)
        );
    }

    fn depth_pane_with_stream(shader: bool, info: TickerInfo, stream: StreamKind) -> pane::State {
        let mut state = if shader {
            let chart = crate::widget::chart::heatmap::HeatmapShader::new(
                Basis::Time(Timeframe::M1),
                exchange::unit::PriceStep::from(info.min_ticksize),
                info,
                Vec::new(),
                Vec::new(),
                None,
            );
            pane::State::from_config(
                pane::Content::ShaderHeatmap {
                    chart: Some(Box::new(chart)),
                    indicators: Vec::new(),
                    studies: Vec::new(),
                },
                Vec::new(),
                data::layout::pane::Settings::default(),
                None,
            )
        } else {
            trade_pane(TradePaneKind::Heatmap, info)
        };
        state.streams = ResolvedStream::Ready(vec![stream]);
        state
    }

    fn assert_depth_pane_discontinuity(
        dashboard: &Dashboard,
        shader: bool,
        price: exchange::unit::Price,
        base: UnixMs,
        previous_until: UnixMs,
        reconnect: UnixMs,
    ) {
        match &dashboard.panes.iter().next().expect("main pane").1.content {
            pane::Content::Heatmap {
                chart: Some(chart), ..
            } if !shader => {
                assert_eq!(
                    chart.depth_discontinuities(),
                    &[(previous_until, reconnect)]
                );
                let runs = chart.depth_runs_at(price);
                assert_eq!(runs.len(), 2, "heatmap must not bridge pre-gap runs");
                assert_eq!(runs[0].start_time, base);
                assert_eq!(runs[0].until_time, previous_until);
                assert_eq!(runs[1].start_time, reconnect);
            }
            pane::Content::ShaderHeatmap {
                chart: Some(chart), ..
            } if shader => {
                assert_eq!(
                    chart.depth_discontinuities(),
                    &[(previous_until, reconnect)],
                    "shader heatmap must mark the discontinuity without bridging"
                );
            }
            _ => panic!("unexpected depth pane content for shader={shader}"),
        }
    }

    #[test]
    fn ingest_depth_discontinuous_marks_store_and_both_heatmap_charts() {
        use exchange::depth::Depth;
        use exchange::unit::{Price, PriceStep, Qty};
        use std::collections::BTreeMap;

        let main = window::Id::unique();
        let info = ticker("BTCUSDT", 0.01);
        let stream = StreamKind::Depth {
            ticker_info: info,
            depth_aggr: StreamTicksize::Client,
            push_freq: exchange::PushFrequency::ServerDefault,
        };
        let subscription =
            data::store::DepthSubscription::from_stream(&stream).expect("depth subscription");
        let base = UnixMs::new(1_800_000_000_000);
        let reconnect = base.saturating_add(10 * 60_000);
        let previous_until = UnixMs::new(base.as_u64() + 60_000);
        let price =
            Price::from_f64(100.0).round_to_side_step(true, PriceStep::from(info.min_ticksize));
        let depth_at = |qty: f64| {
            let mut bids = BTreeMap::new();
            bids.insert(Price::from_f64(100.0), Qty::from_f64(qty));
            std::sync::Arc::new(Depth {
                bids,
                asks: BTreeMap::new(),
            })
        };

        for shader in [false, true] {
            let mut dashboard = Dashboard::from_config(
                Configuration::Pane(depth_pane_with_stream(shader, info, stream)),
                Vec::new(),
                uuid::Uuid::new_v4(),
            );
            let _ = dashboard.ingest_depth(&stream, base, &depth_at(2.0), main);
            {
                let view = dashboard
                    .market
                    .store()
                    .depth_history(subscription)
                    .expect("store depth history");
                assert!(!view.latest().1.discontinuity);
            }

            let _ = dashboard.ingest_depth_discontinuous(
                &stream,
                reconnect,
                &depth_at(2.0),
                exchange::DepthDiscontinuityReason::Resynced,
                main,
            );

            let view = dashboard
                .market
                .store()
                .depth_history(subscription)
                .expect("store depth history");
            assert!(
                view.latest().1.discontinuity,
                "TickerStore must mark the first post-gap update discontinuous"
            );
            assert_depth_pane_discontinuity(
                &dashboard,
                shader,
                price,
                base,
                previous_until,
                reconnect,
            );
        }
    }

    #[test]
    fn market_streams_disconnected_marks_both_heatmap_charts() {
        use exchange::depth::Depth;
        use exchange::unit::{Price, PriceStep, Qty};
        use std::collections::BTreeMap;

        let main = window::Id::unique();
        let info = ticker("BTCUSDT", 0.01);
        let stream = StreamKind::Depth {
            ticker_info: info,
            depth_aggr: StreamTicksize::Client,
            push_freq: exchange::PushFrequency::ServerDefault,
        };
        let base = UnixMs::new(1_800_000_000_000);
        let reconnect = base.saturating_add(10 * 60_000);
        let previous_until = UnixMs::new(base.as_u64() + 60_000);
        let price =
            Price::from_f64(100.0).round_to_side_step(true, PriceStep::from(info.min_ticksize));
        let depth_at = |qty: f64| {
            let mut bids = BTreeMap::new();
            bids.insert(Price::from_f64(100.0), Qty::from_f64(qty));
            std::sync::Arc::new(Depth {
                bids,
                asks: BTreeMap::new(),
            })
        };

        for shader in [false, true] {
            let mut dashboard = Dashboard::from_config(
                Configuration::Pane(depth_pane_with_stream(shader, info, stream)),
                Vec::new(),
                uuid::Uuid::new_v4(),
            );
            let _ = dashboard.ingest_depth(&stream, base, &depth_at(2.0), main);
            dashboard.market_streams_disconnected(&[stream]);
            let _ = dashboard.ingest_depth(&stream, reconnect, &depth_at(2.0), main);
            assert_depth_pane_discontinuity(
                &dashboard,
                shader,
                price,
                base,
                previous_until,
                reconnect,
            );
        }
    }

    #[test]
    fn depth_disconnect_marks_heatmap_discontinuity_without_bridging_reconnect() {
        use exchange::depth::Depth;
        use exchange::unit::{Price, PriceStep, Qty};
        use std::collections::BTreeMap;

        let main = window::Id::unique();
        let info = ticker("BTCUSDT", 0.01);
        let stream = StreamKind::Depth {
            ticker_info: info,
            depth_aggr: StreamTicksize::Client,
            push_freq: exchange::PushFrequency::ServerDefault,
        };
        let mut pane = trade_pane(TradePaneKind::Heatmap, info);
        pane.streams = ResolvedStream::Ready(vec![stream]);
        let mut dashboard =
            Dashboard::from_config(Configuration::Pane(pane), Vec::new(), uuid::Uuid::new_v4());

        let base = UnixMs::new(1_800_000_000_000);
        let reconnect = base.saturating_add(10 * 60_000);
        let price =
            Price::from_f64(100.0).round_to_side_step(true, PriceStep::from(info.min_ticksize));
        let depth_at = |qty: f64| {
            let mut bids = BTreeMap::new();
            bids.insert(Price::from_f64(100.0), Qty::from_f64(qty));
            std::sync::Arc::new(Depth {
                bids,
                asks: BTreeMap::new(),
            })
        };

        let _ = dashboard.ingest_depth(&stream, base, &depth_at(2.0), main);
        let chart = match &dashboard.panes.iter().next().expect("main pane").1.content {
            pane::Content::Heatmap {
                chart: Some(chart), ..
            } => chart,
            _ => panic!("expected heatmap chart pane"),
        };
        assert!(chart.depth_discontinuities().is_empty());
        let pre_runs = chart.depth_runs_at(price);
        assert_eq!(pre_runs.len(), 1);
        assert_eq!(pre_runs[0].start_time, base);

        dashboard.market_streams_disconnected(&[stream]);

        let _ = dashboard.ingest_depth(&stream, reconnect, &depth_at(2.0), main);
        let chart = match &dashboard.panes.iter().next().expect("main pane").1.content {
            pane::Content::Heatmap {
                chart: Some(chart), ..
            } => chart,
            _ => panic!("expected heatmap chart pane"),
        };
        let previous_until = UnixMs::new(base.as_u64() + 60_000);
        assert_eq!(
            chart.depth_discontinuities(),
            &[(previous_until, reconnect)]
        );
        let runs = chart.depth_runs_at(price);
        assert_eq!(runs.len(), 2, "reconnect must start a fresh run");
        assert_eq!(runs[0].start_time, base);
        assert_eq!(runs[0].until_time, previous_until);
        assert_eq!(runs[1].start_time, reconnect);
        assert_eq!(runs[1].until_time, UnixMs::new(reconnect.as_u64() + 60_000));
    }
}
