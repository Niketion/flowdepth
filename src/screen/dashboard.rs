pub mod pane;
pub mod panel;
pub mod sidebar;
pub mod tickers_table;

mod backfill;
mod docking;
mod gex;
mod ingestion;
mod layout;
mod stream_index;
mod streams;

use backfill::BackfillTracker;
use docking::{DockingOutcome, PopoutPlacement, StreamUpdate};
use ingestion::{TradeFetchTracker, queue_pane_fetch};
pub use layout::{DashboardHealthSummary, StartupLoadStatus};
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
    layout::{
        WindowSpec,
        pane::{ContentKind, MarketSource, VisualConfig},
    },
    stream::PersistStreamKind,
};
use exchange::{
    Kline, StreamPairKind, TickerInfo, Trade, UnixMs,
    adapter::{AdapterHandles, StreamKind, UniqueStreams},
    depth::Depth,
};

use iced::{
    Element, Length, Subscription, Task,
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
    pub(crate) market: crate::connector::market::MarketData,
    trade_fetches: TradeFetchTracker,
    favorite_drawing_tools: Vec<data::chart::kline::drawing::DrawingTool>,
    workspace_market: Option<TickerInfo>,
}

#[derive(Debug, Clone)]
pub enum Event {
    Notification(Toast),
    ResolveStreams {
        pane_id: uuid::Uuid,
        streams: Vec<PersistStreamKind>,
    },
    RequestPalette,
    ToggleFavoriteDrawingTool(data::chart::kline::drawing::DrawingTool),
    ToggleFavoriteTicker(exchange::Ticker),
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

    pub fn workspace_market(&self) -> Option<TickerInfo> {
        self.workspace_market
    }

    /// Lightweight structural preview of the main pane grid for workspace
    /// switchers, galleries, and layout duplication.
    pub fn layout_preview(&self) -> crate::widget::workspace_preview::PreviewNode {
        crate::widget::workspace_preview::PreviewNode::from_dashboard(self)
    }

    pub fn sync_favorite_drawing_tools(
        &mut self,
        favorites: &[data::chart::kline::drawing::DrawingTool],
    ) {
        self.favorite_drawing_tools =
            data::chart::kline::drawing::sanitize_favorite_drawing_tools(favorites.to_vec());
        let favorites = self.favorite_drawing_tools.clone();
        for (_, state) in self.panes.iter_mut() {
            state.sync_favorite_drawing_tools(&favorites);
        }
        for (panes, _) in self.popout.values_mut() {
            for (_, state) in panes.iter_mut() {
                state.sync_favorite_drawing_tools(&favorites);
            }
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

    pub fn with_workspace_market(mut self, market: Option<TickerInfo>) -> Self {
        self.workspace_market = market;
        self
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
    pub(crate) fn pane_streams(&self) -> Vec<StreamKind> {
        let mut streams = self
            .stream_index
            .iter_streams()
            .copied()
            .collect::<Vec<_>>();
        streams.sort_by_key(|stream| format!("{stream:?}"));
        streams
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
        layout::from_config(panes, popout_windows, layout_id)
    }

    pub fn load_layout(
        &mut self,
        main_window: window::Id,
        windowing_mode: WindowingMode,
        open_native_popouts: bool,
    ) -> Task<Message> {
        let outcome = layout::load_layout(
            &mut self.panes,
            &mut self.popout,
            windowing_mode,
            open_native_popouts,
        );
        if outcome.reindex_streams {
            self.invalidate_stream_cache();
            self.sync_stream_index_from_panes();
        }
        self.reconcile_gex_liquidity_references(main_window);
        outcome.task.chain(self.refresh_streams(main_window))
    }

    pub fn open_popout_windows(&mut self) -> Task<Message> {
        let outcome = docking::open_popout_windows(&mut self.popout);
        if matches!(
            outcome.stream_update,
            StreamUpdate::Reindex | StreamUpdate::Refresh
        ) {
            self.invalidate_stream_cache();
            self.sync_stream_index_from_panes();
        }
        outcome.task
    }

    pub fn update(
        &mut self,
        message: Message,
        main_window: &Window,
        layout_id: &uuid::Uuid,
        data_sources: &DataSources,
        windowing_mode: WindowingMode,
    ) -> (Task<Message>, Option<Event>) {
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
                docking::save_popout_specs(&mut self.popout, specs);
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
            Message::Pane(window, message) => {
                return self.update_pane_message(
                    window,
                    message,
                    main_window,
                    layout_id,
                    data_sources,
                    windowing_mode,
                );
            }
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

    fn update_pane_message(
        &mut self,
        window: window::Id,
        message: pane::Message,
        main_window: &Window,
        layout_id: &uuid::Uuid,
        data_sources: &DataSources,
        windowing_mode: WindowingMode,
    ) -> (Task<Message>, Option<Event>) {
        let handles = &data_sources.exchange;
        match message {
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
                layout::split_pane(&mut self.panes, &mut self.focus, window, axis, pane);
            }
            pane::Message::ClosePane(pane) => {
                if layout::close_pane(&mut self.panes, &mut self.focus, window, pane) {
                    return (self.refresh_streams(main_window.id), None);
                }
            }
            pane::Message::MaximizePane(pane) => {
                for (pane_window, _, state) in self.iter_all_panes_mut(main_window.id) {
                    if pane_window == window
                        && state.modal == Some(crate::modal::pane::Modal::Controls)
                    {
                        state.modal = None;
                    }
                }
                self.panes.maximize(pane);
            }
            pane::Message::Restore => {
                for (pane_window, _, state) in self.iter_all_panes_mut(main_window.id) {
                    if pane_window == window
                        && state.modal == Some(crate::modal::pane::Modal::Controls)
                    {
                        state.modal = None;
                    }
                }
                self.panes.restore();
            }
            pane::Message::VisualConfigChanged(pane, cfg, to_sync) => {
                let refresh_streams = layout::apply_visual_config(
                    &mut self.panes,
                    &mut self.popout,
                    main_window.id,
                    window,
                    pane,
                    cfg,
                    to_sync,
                );
                self.invalidate_gex_consumers_cache();
                if refresh_streams {
                    return (self.refresh_streams(main_window.id), None);
                }
            }
            pane::Message::Popout => {
                for (pane_window, _, state) in self.iter_all_panes_mut(main_window.id) {
                    if pane_window == window
                        && state.modal == Some(crate::modal::pane::Modal::Controls)
                    {
                        state.modal = None;
                    }
                }
                return (self.popout_pane(main_window, windowing_mode), None);
            }
            pane::Message::Merge(pane) => {
                for (pane_window, _, state) in self.iter_all_panes_mut(main_window.id) {
                    if (pane_window == window || pane_window == main_window.id)
                        && state.modal == Some(crate::modal::pane::Modal::Controls)
                    {
                        state.modal = None;
                    }
                }
                return (
                    self.return_popout(main_window.id, window, PopoutPlacement::Manual(pane)),
                    None,
                );
            }
            pane::Message::PaneEvent(pane, local) => {
                let (task, event) = self.handle_pane_event(
                    handles,
                    data_sources,
                    main_window,
                    *layout_id,
                    window,
                    pane,
                    local,
                );
                return (task, event);
            }
        }

        (Task::none(), None)
    }

    fn handle_pane_event(
        &mut self,
        handles: &AdapterHandles,
        data_sources: &DataSources,
        main_window: &Window,
        layout_id: uuid::Uuid,
        window: window::Id,
        pane: pane_grid::Pane,
        local: pane::Event,
    ) -> (Task<Message>, Option<Event>) {
        if matches!(&local, pane::Event::ShowModal(_)) {
            self.focus = Some((window, pane));
            for (other_window, other_pane, state) in self.iter_all_panes_mut(main_window.id) {
                if (other_window != window || other_pane != pane)
                    && state.modal == Some(crate::modal::pane::Modal::Controls)
                {
                    state.modal = None;
                }
            }
        }
        if matches!(
            &local,
            pane::Event::ShowModal(crate::modal::pane::Modal::Indicators)
        ) {
            self.focus = Some((window, pane));
            for (other_window, other_pane, state) in self.iter_all_panes_mut(main_window.id) {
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
        let mut pending_event = None;
        let pane_uuid = self
            .get_pane(main_window.id, window, pane)
            .map(pane::State::unique_id);
        let sync_to_workspace = matches!(
            &local,
            pane::Event::SetMarketSource(MarketSource::Workspace)
                | pane::Event::NewsInteraction(crate::chart::news::Message::MarketSource(
                    MarketSource::Workspace
                ))
        );
        let workspace_market_target = sync_to_workspace
            .then(|| self.resolve_workspace_market(main_window.id, pane_uuid))
            .flatten();
        if let Some(state) = self.get_mut_pane(main_window.id, window, pane) {
            let effect = state.update(local);
            let effect = if sync_to_workspace && effect.is_none() {
                Some(pane::Effect::SyncPaneToWorkspaceMarket(pane))
            } else {
                effect
            };
            let task = match effect {
                None => Task::none(),
                Some(pane::Effect::RefreshStreams) => self.refresh_streams(main_window.id),
                Some(pane::Effect::RequestFetch(reqs)) => queue_pane_fetch(
                    state,
                    reqs,
                    data_sources,
                    layout_id,
                    dispatch_cursor,
                    &mut pending_trade_fetches,
                )
                .chain(self.refresh_streams(main_window.id)),
                Some(pane::Effect::SwitchFocusedPaneTicker(ticker_info)) => {
                    self.switch_active_pane_ticker(handles, main_window.id, ticker_info)
                }
                Some(pane::Effect::SyncPaneToWorkspaceMarket(sync_pane)) => {
                    if let Some(target) = workspace_market_target {
                        let target_uuid = if sync_pane == pane {
                            pane_uuid
                        } else {
                            self.get_pane(main_window.id, window, sync_pane)
                                .map(pane::State::unique_id)
                        };
                        if let Some(target_uuid) = target_uuid {
                            let streams = self.apply_workspace_market_to_pane(
                                main_window.id,
                                target_uuid,
                                target,
                            );
                            self.reconcile_gex_liquidity_references(main_window.id);
                            let _ = self.refresh_streams(main_window.id);
                            let fetch_tasks = streams
                                .into_iter()
                                .filter(|stream| matches!(stream, StreamKind::Kline { .. }))
                                .map(|stream| {
                                    fetcher::kline_fetch_task(
                                        handles.clone(),
                                        self.layout_id,
                                        target_uuid,
                                        stream,
                                        None,
                                        None,
                                    )
                                    .map(Message::from)
                                })
                                .collect::<Vec<_>>();
                            Task::batch(fetch_tasks)
                        } else {
                            Task::none()
                        }
                    } else {
                        Task::none()
                    }
                }
                Some(pane::Effect::ScrollNews(id)) => iced::widget::operation::snap_to(
                    id,
                    iced::widget::scrollable::RelativeOffset { x: 0.0, y: 0.0 },
                ),
                Some(pane::Effect::FocusWidget(id)) => iced::widget::operation::focus(id),
                Some(pane::Effect::ToggleFavoriteDrawingTool(tool)) => {
                    pending_event = Some(Event::ToggleFavoriteDrawingTool(tool));
                    Task::none()
                }
                Some(pane::Effect::ToggleFavoriteTicker(ticker)) => {
                    pending_event = Some(Event::ToggleFavoriteTicker(ticker));
                    Task::none()
                }
            };
            self.trade_fetches.extend(pending_trade_fetches);
            let streams_changed = self.sync_pane_stream_index(main_window.id, window, pane);
            if streams_changed {
                let _ = self.refresh_streams(main_window.id);
            }
            self.invalidate_gex_consumers_cache();
            return (task, pending_event);
        }
        (Task::none(), None)
    }

    fn popout_pane(
        &mut self,
        main_window: &Window,
        windowing_mode: WindowingMode,
    ) -> Task<Message> {
        let outcome = docking::popout_pane(
            &mut self.panes,
            &mut self.popout,
            &mut self.focus,
            main_window,
            windowing_mode,
        );
        self.apply_docking_outcome(main_window.id, outcome)
    }

    fn apply_docking_outcome(
        &mut self,
        main: window::Id,
        outcome: DockingOutcome,
    ) -> Task<Message> {
        match outcome.stream_update {
            StreamUpdate::None => {}
            StreamUpdate::Reindex => {
                self.invalidate_stream_cache();
                self.sync_stream_index_from_panes();
            }
            StreamUpdate::Refresh => {
                let _ = self.refresh_streams(main);
            }
        }
        outcome.task
    }

    #[cfg(target_os = "windows")]
    pub fn dock_popout(
        &mut self,
        main: window::Id,
        source: window::Id,
        zone: crate::docking::Zone,
    ) -> Task<Message> {
        let outcome = docking::dock_popout(
            &mut self.panes,
            &mut self.popout,
            &mut self.focus,
            main,
            source,
            zone,
        );
        self.apply_docking_outcome(main, outcome)
    }

    #[cfg(target_os = "windows")]
    pub fn export_docking_pane(&self, source: window::Id) -> Option<(uuid::Uuid, data::Pane)> {
        docking::export_docking_pane(&self.popout, source)
    }

    #[cfg(target_os = "windows")]
    pub fn docking_pane_id(&self, source: window::Id) -> Option<uuid::Uuid> {
        docking::docking_pane_id(&self.popout, source)
    }

    #[cfg(target_os = "windows")]
    pub fn has_docking_pane(&self, pane: uuid::Uuid) -> bool {
        docking::has_docking_pane(&self.popout, pane)
    }

    #[cfg(target_os = "windows")]
    pub fn close_exported_pane(
        &mut self,
        main: window::Id,
        pane: uuid::Uuid,
        snapshot: &data::Pane,
    ) -> Option<Task<Message>> {
        let outcome =
            docking::close_exported_pane(&mut self.popout, &mut self.focus, pane, snapshot)?;
        let task = match outcome.stream_update {
            StreamUpdate::Refresh => self.refresh_streams(main).chain(outcome.task),
            _ => outcome.task,
        };
        Some(task)
    }

    #[cfg(target_os = "windows")]
    pub fn import_docking_pane(
        &mut self,
        main: window::Id,
        zone: crate::docking::Zone,
        saved: data::Pane,
    ) -> Option<Task<Message>> {
        docking::import_docking_pane(&mut self.panes, &mut self.focus, main, zone, saved)?;
        self.reconcile_gex_liquidity_references(main);
        Some(self.refresh_streams(main))
    }

    #[cfg(target_os = "windows")]
    pub fn docking_minimum(&self) -> Option<crate::docking::Point> {
        docking::docking_minimum(&self.panes)
    }

    fn return_popout(
        &mut self,
        main: window::Id,
        source: window::Id,
        placement: PopoutPlacement,
    ) -> Task<Message> {
        let outcome = docking::return_popout(
            &mut self.panes,
            &mut self.popout,
            &mut self.focus,
            main,
            source,
            placement,
        );
        self.apply_docking_outcome(main, outcome)
    }

    #[cfg(test)]
    fn transfer_popout(
        &mut self,
        main: window::Id,
        source: window::Id,
        placement: PopoutPlacement,
    ) -> Option<pane_grid::Pane> {
        let destination = docking::transfer_popout(
            &mut self.panes,
            &mut self.popout,
            &mut self.focus,
            main,
            source,
            placement,
        )?;
        let _ = self.refresh_streams(main);
        Some(destination)
    }

    pub fn get_pane(
        &self,
        main_window: window::Id,
        window: window::Id,
        pane: pane_grid::Pane,
    ) -> Option<&pane::State> {
        layout::get_pane(&self.panes, &self.popout, main_window, window, pane)
    }

    fn get_mut_pane(
        &mut self,
        main_window: window::Id,
        window: window::Id,
        pane: pane_grid::Pane,
    ) -> Option<&mut pane::State> {
        layout::get_mut_pane(&mut self.panes, &mut self.popout, main_window, window, pane)
    }

    fn get_mut_pane_state_by_uuid(
        &mut self,
        main_window: window::Id,
        uuid: uuid::Uuid,
    ) -> Option<&mut pane::State> {
        layout::get_mut_pane_state_by_uuid(&mut self.panes, &mut self.popout, main_window, uuid)
    }

    fn iter_all_panes(
        &self,
        main_window: window::Id,
    ) -> impl Iterator<Item = (window::Id, pane_grid::Pane, &pane::State)> {
        layout::iter_all_panes(&self.panes, &self.popout, main_window)
    }

    fn iter_all_panes_mut(
        &mut self,
        main_window: window::Id,
    ) -> impl Iterator<Item = (window::Id, pane_grid::Pane, &mut pane::State)> {
        layout::iter_all_panes_mut(&mut self.panes, &mut self.popout, main_window)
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
                self.workspace_market(),
            )
        })
        .min_size(80.0)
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
                        self.workspace_market(),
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
        if let Some((window, pane)) = self.focus
            && let Some(state) = self.get_mut_pane(main_window, window, pane)
        {
            if state.modal.is_some() {
                state.modal = None;
                return true;
            }
            if state.dismiss_drawing_interaction() {
                return true;
            }
        }

        for (_, _, state) in self.iter_all_panes_mut(main_window) {
            if state.modal == Some(crate::modal::pane::Modal::Controls) {
                state.modal = None;
                return true;
            }
        }

        false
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
        let favorite_drawing_tools = self.favorite_drawing_tools.clone();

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
        state.sync_favorite_drawing_tools(&favorite_drawing_tools);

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
        let favorite_drawing_tools = self.favorite_drawing_tools.clone();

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

        state.set_market_source(MarketSource::Independent);
        let streams = state.set_content_and_streams(vec![ticker_info], content_kind);
        state.sync_favorite_drawing_tools(&favorite_drawing_tools);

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
        workspace_market: Option<TickerInfo>,
    ) -> Task<Message> {
        if let Some(market) = workspace_market {
            self.workspace_market = Some(market);
        }
        let inherited_ticker = self.focus.and_then(|(window, pane)| {
            self.get_pane(main_window, window, pane).and_then(|state| {
                state.stream_pair().or_else(|| {
                    state
                        .gex_liquidity_resolution()
                        .and_then(|(_, reference, _)| reference)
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
            let Some(new_target) = layout::new_pane(&mut self.panes, main_window, self.focus)
            else {
                return Task::none();
            };
            new_target
        };

        self.focus = Some((window, target_pane));
        if let Some(state) = self.get_mut_pane(main_window, window, target_pane) {
            state.set_market_source(MarketSource::Workspace);
        }

        if content_kind == ContentKind::NewsTracker {
            let Some(state) = self.get_mut_pane(main_window, window, target_pane) else {
                return Task::none();
            };
            let task = match state.update(pane::Event::ContentSelected(content_kind)) {
                Some(pane::Effect::FocusWidget(id)) => iced::widget::operation::focus(id),
                _ => Task::none(),
            };
            state.set_market_source(MarketSource::Workspace);
            if let Some(market) = workspace_market {
                let (symbol, _) = market.ticker.display_symbol_and_type();
                if let pane::Content::News(news) = &mut state.content {
                    news.config.workspace_asset = Some(data::news::normalize_asset(&symbol));
                    news.config.market_source = MarketSource::Workspace;
                    news.refresh_feed_requests_cache();
                }
            }
            let streams_changed = self.sync_pane_stream_index(main_window, window, target_pane);
            if streams_changed {
                let _ = self.refresh_streams(main_window);
            }
            self.invalidate_gex_consumers_cache();
            return task;
        }

        let compatible_ticker = match workspace_market {
            Some(market) => Some(market),
            None => inherited_ticker.filter(|ticker| {
                content_kind != ContentKind::GexChart
                    || exchange::options::resolve_gex_source(ticker.ticker).is_some()
            }),
        };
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

    pub fn switch_active_pane_ticker(
        &mut self,
        handles: &AdapterHandles,
        main_window: window::Id,
        ticker_info: TickerInfo,
    ) -> Task<Message> {
        if self.focus.is_none() {
            let compatible = self
                .iter_all_panes(main_window)
                .filter_map(|(window, pane, state)| {
                    let kind = state.content.kind();
                    (!matches!(kind, ContentKind::NewsTracker | ContentKind::Starter))
                        .then_some((window, pane, kind))
                })
                .collect::<Vec<_>>();
            let total_panes = self.iter_all_panes(main_window).count();
            if compatible.len() == 1 {
                let (window, pane, kind) = compatible[0];
                self.focus = Some((window, pane));
                return self.init_focused_pane(handles, main_window, ticker_info, kind);
            }
            let message = if total_panes > 1 {
                "Select a pane first to switch its market"
            } else {
                "Select a market-compatible pane to switch its ticker"
            };
            return Task::done(Message::Notification(Toast::warn(message.to_string())));
        }

        let Some((window, pane)) = self.focus else {
            return Task::done(Message::Notification(Toast::warn(
                "Select a pane first to switch its market".to_string(),
            )));
        };
        let Some(content_kind) = self
            .get_pane(main_window, window, pane)
            .map(|state| state.content.kind())
        else {
            return Task::done(Message::Notification(Toast::warn(
                "Couldn't get focused pane's content".to_string(),
            )));
        };
        if matches!(
            content_kind,
            ContentKind::NewsTracker | ContentKind::Starter
        ) {
            return Task::done(Message::Notification(Toast::warn(
                "Select a market-compatible pane to switch its ticker".to_string(),
            )));
        }

        self.init_focused_pane(handles, main_window, ticker_info, content_kind)
    }

    fn pane_workspace_market_ticker(state: &pane::State) -> Option<TickerInfo> {
        state.stream_pair().or_else(|| {
            state
                .gex_liquidity_resolution()
                .and_then(|(_, reference, _)| reference)
        })
    }

    fn resolve_workspace_market(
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
                    chart: Some(chart),
                    indicators,
                    ..
                } => indicators
                    .contains(&data::chart::indicator::HeatmapIndicator::IcebergDetection)
                    .then(|| {
                        (
                            chart.detector_key(),
                            data::orderflow::iceberg::IcebergDetectorConfig {
                                enabled: true,
                                ..chart.visual_config().iceberg_detector
                            },
                        )
                    }),
                pane::Content::ShaderHeatmap {
                    chart: Some(chart),
                    indicators,
                    ..
                } => indicators
                    .contains(&data::chart::indicator::HeatmapIndicator::IcebergDetection)
                    .then(|| {
                        (
                            crate::connector::iceberg::DetectorKey {
                                ticker_info: chart.ticker_info,
                                tick_size: chart.tick_size(),
                            },
                            data::orderflow::iceberg::IcebergDetectorConfig {
                                enabled: true,
                                ..chart.visual_config().iceberg_detector
                            },
                        )
                    }),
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
        let favorite_drawing_tools = self.favorite_drawing_tools.as_slice();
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
                    state.sync_favorite_drawing_tools(favorite_drawing_tools);
                    streams_changed = true;
                }
                Some(StreamPairKind::SingleSource(ticker)) => {
                    state.set_content_and_streams(vec![ticker], state.content.kind());
                    state.sync_favorite_drawing_tools(favorite_drawing_tools);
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
        cache
            .market_policy(|| layout::compute_market_policy(&self.panes, &self.popout, main_window))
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
        layout::startup_load_status(&self.panes, &self.popout, main_window)
    }

    /// Aggregates real pane, stream, and backfill health for the global shell.
    pub fn health_summary(&self, main_window: window::Id) -> DashboardHealthSummary {
        layout::health_summary(
            &self.panes,
            &self.popout,
            main_window,
            self.focus,
            self.backfill.pending_count(),
        )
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
    /// Called when WS reconnects: the gap is now `last_seen → reconnect_time`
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
                    drawings_by_ticker: Default::default(),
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
        let mut state =
            pane::State::from_config(content, Vec::new(), data::layout::pane::Settings::default());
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

#[cfg(test)]
mod workspace_market_tests {
    use super::*;
    use crate::chart::news::Message as NewsMessage;
    use data::chart::{
        Basis,
        indicator::{KlineIndicator, UiIndicator},
        kline::drawing::{Drawing, DrawingGeometry, DrawingX},
    };
    use exchange::{
        Ticker, Timeframe,
        adapter::{Exchange, MarketKind, Venue},
        options::{GexSource, OptionsUnderlying},
        unit::{Price, Qty},
    };

    fn ticker_on(symbol: &str, exchange: Exchange, min_ticksize: f32) -> TickerInfo {
        TickerInfo::new(Ticker::new(symbol, exchange), min_ticksize, 0.001, None)
    }

    fn market_ticker(symbol: &str) -> TickerInfo {
        ticker_on(symbol, Exchange::BinanceLinear, 0.01)
    }

    fn kline_stream(ticker_info: TickerInfo, timeframe: Timeframe) -> StreamKind {
        StreamKind::Kline {
            ticker_info,
            timeframe,
        }
    }

    fn test_data_sources() -> DataSources {
        let client = reqwest::Client::new();
        let exchange = AdapterHandles::spawn_venues(&client, std::iter::empty::<Venue>(), None);
        DataSources {
            exchange,
            server: None,
        }
    }

    fn pane_tree(mut panes: Vec<pane::State>) -> Configuration<pane::State> {
        assert!(!panes.is_empty(), "pane tree needs at least one pane");
        if panes.len() == 1 {
            return Configuration::Pane(panes.pop().expect("single pane"));
        }
        let right = panes.split_off(panes.len() / 2);
        Configuration::Split {
            axis: pane_grid::Axis::Vertical,
            ratio: 0.5,
            a: Box::new(pane_tree(panes)),
            b: Box::new(pane_tree(right)),
        }
    }

    fn state_by_id(dashboard: &Dashboard, id: uuid::Uuid) -> &pane::State {
        dashboard
            .panes
            .iter()
            .find_map(|(_, state)| (state.unique_id() == id).then_some(state))
            .expect("pane state")
    }

    fn state_by_id_mut(dashboard: &mut Dashboard, id: uuid::Uuid) -> &mut pane::State {
        dashboard
            .panes
            .iter_mut()
            .find_map(|(_, state)| {
                if state.unique_id() == id {
                    Some(state)
                } else {
                    None
                }
            })
            .expect("pane state")
    }

    fn pane_handle(dashboard: &Dashboard, id: uuid::Uuid) -> pane_grid::Pane {
        dashboard
            .panes
            .iter()
            .find_map(|(handle, state)| (state.unique_id() == id).then_some(*handle))
            .expect("pane handle")
    }

    fn ready_streams(state: &pane::State) -> Vec<StreamKind> {
        state
            .streams
            .ready_iter()
            .expect("ready streams")
            .copied()
            .collect()
    }

    fn candlestick_state(
        ticker_info: TickerInfo,
        timeframe: Timeframe,
        indicators: &[KlineIndicator],
    ) -> pane::State {
        let mut state = pane::State::default();
        state.set_content_and_streams(vec![ticker_info], ContentKind::CandlestickChart);
        if state.settings.selected_basis != Some(Basis::Time(timeframe)) {
            state.settings.selected_basis = Some(Basis::Time(timeframe));
            state.set_content_and_streams(vec![ticker_info], ContentKind::CandlestickChart);
        }
        for indicator in indicators {
            state
                .content
                .toggle_indicator(UiIndicator::Kline(*indicator));
        }
        if !indicators.is_empty() {
            state.reconcile_candlestick_trade_stream();
        }
        state
    }

    fn gex_state(ticker_info: TickerInfo) -> pane::State {
        let mut state = pane::State::default();
        state.set_content_and_streams(vec![ticker_info], ContentKind::GexChart);
        state
    }

    fn news_state(workspace_asset: &str) -> pane::State {
        let mut state = pane::State::default();
        state.set_content_and_streams(Vec::new(), ContentKind::NewsTracker);
        if let pane::Content::News(news) = &mut state.content {
            news.config.market_source = MarketSource::Workspace;
            news.config.workspace_asset = Some(workspace_asset.to_string());
        }
        state
    }

    fn comparison_state(tickers: &[TickerInfo], timeframe: Timeframe) -> pane::State {
        let mut state = pane::State::default();
        state.set_content_and_streams(tickers.to_vec(), ContentKind::ComparisonChart);
        if state.settings.selected_basis != Some(Basis::Time(timeframe)) {
            state.settings.selected_basis = Some(Basis::Time(timeframe));
            state.set_content_and_streams(tickers.to_vec(), ContentKind::ComparisonChart);
        }
        state
    }

    fn assert_workspace_candlestick_identity(
        dashboard: &Dashboard,
        pane_id: uuid::Uuid,
        expected: TickerInfo,
    ) {
        let state = state_by_id(dashboard, pane_id);
        assert_eq!(state.market_source(), MarketSource::Workspace);
        assert_eq!(state.stream_pair(), Some(expected));
        let expected_streams = vec![kline_stream(expected, Timeframe::M5)];
        assert_eq!(ready_streams(state), expected_streams);
        match &state.content {
            pane::Content::Kline {
                chart: Some(chart), ..
            } => {
                assert_eq!(chart.ticker_info(), expected);
                assert_eq!(chart.ticker_info().exchange(), expected.exchange());
                assert_eq!(chart.ticker_info().market_type(), expected.market_type());
            }
            _ => panic!("expected candlestick chart"),
        }
        assert_eq!(dashboard.pane_streams(), expected_streams);
        assert_eq!(
            dashboard.subscriber_count_for_bench(&expected_streams[0]),
            1
        );
    }

    #[test]
    fn workspace_market_switch_updates_following_panes_and_preserves_independent_pane() {
        let btc = market_ticker("BTCUSDT");
        let eth = market_ticker("ETHUSDT");
        let sol = market_ticker("SOLUSDT");
        let ws_candle_1 = candlestick_state(
            btc,
            Timeframe::M5,
            &[KlineIndicator::Vwap, KlineIndicator::Rsi],
        );
        let ws_candle_1_id = ws_candle_1.unique_id();
        let ws_candle_2 = candlestick_state(btc, Timeframe::M5, &[KlineIndicator::Vwap]);
        let ws_candle_2_id = ws_candle_2.unique_id();
        let mut independent = candlestick_state(btc, Timeframe::M15, &[KlineIndicator::Rsi]);
        independent.set_market_source(MarketSource::Independent);
        let independent_id = independent.unique_id();
        let gex = gex_state(btc);
        let gex_id = gex.unique_id();
        let news = news_state("BTC");
        let news_id = news.unique_id();
        let comparison = comparison_state(&[btc, sol], Timeframe::M30);
        let comparison_id = comparison.unique_id();

        let main = window::Id::unique();
        let mut dashboard = Dashboard::from_config(
            pane_tree(vec![
                ws_candle_1,
                ws_candle_2,
                independent,
                gex,
                news,
                comparison,
            ]),
            Vec::new(),
            uuid::Uuid::new_v4(),
        );
        assert_eq!(dashboard.workspace_market(), Some(btc));
        let data_sources = test_data_sources();
        let _ = dashboard.switch_workspace_market(&data_sources.exchange, main, eth);
        assert_eq!(dashboard.workspace_market(), Some(eth));

        let ws1 = state_by_id(&dashboard, ws_candle_1_id);
        assert_eq!(ws1.market_source(), MarketSource::Workspace);
        assert_eq!(ws1.stream_pair(), Some(eth));
        match &ws1.content {
            pane::Content::Kline {
                chart: Some(chart),
                indicators,
                ..
            } => {
                assert_eq!(chart.ticker_info(), eth);
                assert_eq!(chart.basis(), Basis::Time(Timeframe::M5));
                assert_eq!(
                    indicators,
                    &vec![
                        KlineIndicator::Volume,
                        KlineIndicator::Vwap,
                        KlineIndicator::Rsi
                    ]
                );
            }
            _ => panic!("expected workspace candlestick chart"),
        }
        let ws1_streams = ready_streams(ws1);
        assert!(ws1_streams.contains(&kline_stream(eth, Timeframe::M5)));
        assert!(ws1_streams.contains(&StreamKind::Trades { ticker_info: eth }));
        assert!(ws1_streams.iter().all(|stream| stream.ticker_info() == eth));

        let ws2 = state_by_id(&dashboard, ws_candle_2_id);
        assert_eq!(ws2.market_source(), MarketSource::Workspace);
        assert_eq!(ws2.stream_pair(), Some(eth));
        match &ws2.content {
            pane::Content::Kline {
                chart: Some(chart),
                indicators,
                ..
            } => {
                assert_eq!(chart.ticker_info(), eth);
                assert_eq!(chart.basis(), Basis::Time(Timeframe::M5));
                assert_eq!(
                    indicators,
                    &vec![KlineIndicator::Volume, KlineIndicator::Vwap]
                );
            }
            _ => panic!("expected workspace candlestick chart"),
        }

        let independent = state_by_id(&dashboard, independent_id);
        assert_eq!(independent.market_source(), MarketSource::Independent);
        assert_eq!(independent.stream_pair(), Some(btc));
        match &independent.content {
            pane::Content::Kline {
                chart: Some(chart),
                indicators,
                ..
            } => {
                assert_eq!(chart.ticker_info(), btc);
                assert_eq!(chart.basis(), Basis::Time(Timeframe::M15));
                assert_eq!(
                    indicators,
                    &vec![KlineIndicator::Volume, KlineIndicator::Rsi]
                );
            }
            _ => panic!("expected independent candlestick chart"),
        }
        assert_eq!(
            ready_streams(independent),
            vec![kline_stream(btc, Timeframe::M15)]
        );

        let eth_kline_m5 = kline_stream(eth, Timeframe::M5);
        let eth_trades = StreamKind::Trades { ticker_info: eth };
        let btc_kline_m15 = kline_stream(btc, Timeframe::M15);
        assert_eq!(dashboard.subscriber_count_for_bench(&eth_kline_m5), 2);
        assert_eq!(dashboard.subscriber_count_for_bench(&eth_trades), 2);
        assert_eq!(dashboard.subscriber_count_for_bench(&btc_kline_m15), 1);
        let configured = dashboard.configured_market_streams(|_| None);
        assert_eq!(
            configured
                .iter()
                .filter(|stream| **stream == eth_kline_m5)
                .count(),
            1
        );
        assert_eq!(
            configured
                .iter()
                .filter(|stream| **stream == eth_trades)
                .count(),
            1
        );
        assert_eq!(
            configured
                .iter()
                .filter(|stream| **stream == btc_kline_m15)
                .count(),
            1
        );
        assert!(configured.contains(&btc_kline_m15));
        assert!(!configured.contains(&kline_stream(btc, Timeframe::M5)));

        let comparison = state_by_id(&dashboard, comparison_id);
        assert_eq!(comparison.market_source(), MarketSource::Workspace);
        match &comparison.content {
            pane::Content::Comparison(Some(chart)) => {
                assert_eq!(chart.selected_tickers(), &[eth, sol]);
                assert_eq!(chart.timeframe, Timeframe::M30);
            }
            _ => panic!("expected comparison chart"),
        }
        assert_eq!(
            ready_streams(comparison),
            vec![
                kline_stream(eth, Timeframe::M30),
                kline_stream(sol, Timeframe::M30)
            ]
        );

        let gex = state_by_id(&dashboard, gex_id);
        match &gex.content {
            pane::Content::Gex {
                chart: Some(chart),
                underlying,
                liquidity_reference,
                liquidity_reference_source,
                unsupported,
            } => {
                assert_eq!(*underlying, OptionsUnderlying::Eth);
                assert_eq!(chart.underlying(), OptionsUnderlying::Eth);
                assert_eq!(chart.liquidity_reference(), Some(eth));
                assert_eq!(*liquidity_reference, Some(eth));
                assert_eq!(
                    *liquidity_reference_source,
                    Some(pane::GexLiquidityReferenceSource::Manual)
                );
                assert!(!unsupported);
            }
            _ => panic!("expected GEX chart"),
        }
        assert_eq!(
            gex.gex_liquidity_resolution(),
            Some((
                OptionsUnderlying::Eth,
                Some(eth),
                Some(pane::GexLiquidityReferenceSource::Manual)
            ))
        );

        let news = state_by_id(&dashboard, news_id);
        match &news.content {
            pane::Content::News(tracker) => {
                assert_eq!(tracker.config.market_source, MarketSource::Workspace);
                assert_eq!(tracker.config.workspace_asset.as_deref(), Some("ETH"));
                assert!(tracker.config.assets.is_empty());
                assert_eq!(
                    data::news::effective_assets(&tracker.config),
                    vec!["ETH".to_string()]
                );
            }
            _ => panic!("expected news tracker"),
        }
    }

    #[test]
    fn workspace_market_switch_marks_unsupported_gex_and_recovers_on_supported_asset() {
        let btc = market_ticker("BTCUSDT");
        let doge = market_ticker("DOGEUSDT");
        let sol = market_ticker("SOLUSDT");
        let gex = gex_state(btc);
        let gex_id = gex.unique_id();
        let main = window::Id::unique();
        let mut dashboard =
            Dashboard::from_config(Configuration::Pane(gex), Vec::new(), uuid::Uuid::new_v4());
        assert_eq!(dashboard.workspace_market(), Some(btc));
        let data_sources = test_data_sources();

        let _ = dashboard.switch_workspace_market(&data_sources.exchange, main, doge);
        {
            let state = state_by_id(&dashboard, gex_id);
            match &state.content {
                pane::Content::Gex {
                    chart,
                    liquidity_reference,
                    liquidity_reference_source,
                    unsupported,
                    ..
                } => {
                    assert!(chart.is_none());
                    assert!(*unsupported);
                    assert!(liquidity_reference.is_none());
                    assert!(liquidity_reference_source.is_none());
                }
                _ => panic!("expected unsupported GEX pane"),
            }
            assert!(state.gex_liquidity_resolution().is_none());
            assert!(ready_streams(state).is_empty());
            assert!(dashboard.gex_consumers().is_empty());
            assert!(dashboard.configured_market_streams(|_| None).is_empty());
        }

        let _ = dashboard.switch_workspace_market(&data_sources.exchange, main, sol);
        {
            let state = state_by_id(&dashboard, gex_id);
            match &state.content {
                pane::Content::Gex {
                    chart: Some(chart),
                    underlying,
                    liquidity_reference,
                    liquidity_reference_source,
                    unsupported,
                } => {
                    assert_eq!(*underlying, OptionsUnderlying::Sol);
                    assert_eq!(chart.underlying(), OptionsUnderlying::Sol);
                    assert_eq!(chart.liquidity_reference(), Some(sol));
                    assert_eq!(*liquidity_reference, Some(sol));
                    assert_eq!(
                        *liquidity_reference_source,
                        Some(pane::GexLiquidityReferenceSource::Manual)
                    );
                    assert!(!unsupported);
                }
                _ => panic!("expected supported SOL GEX pane"),
            }
            assert_eq!(
                state.gex_liquidity_resolution(),
                Some((
                    OptionsUnderlying::Sol,
                    Some(sol),
                    Some(pane::GexLiquidityReferenceSource::Manual)
                ))
            );
            let consumers = dashboard.gex_consumers();
            assert_eq!(consumers.len(), 1);
            assert_eq!(
                consumers[0].source,
                GexSource::for_chart_underlying(OptionsUnderlying::Sol)
            );
            assert!(
                dashboard
                    .configured_market_streams(|_| None)
                    .iter()
                    .all(|stream| stream.ticker_info() == sol)
            );
        }
    }

    #[test]
    fn workspace_market_switch_isolates_and_restores_candlestick_drawings_per_ticker() {
        let btc = market_ticker("BTCUSDT");
        let eth = market_ticker("ETHUSDT");
        let state = candlestick_state(btc, Timeframe::M15, &[]);
        let pane_id = state.unique_id();
        let main = window::Id::unique();
        let mut dashboard =
            Dashboard::from_config(Configuration::Pane(state), Vec::new(), uuid::Uuid::new_v4());
        let data_sources = test_data_sources();

        let btc_drawing = Drawing {
            id: 11,
            geometry: DrawingGeometry::HorizontalLine {
                price: Price::from_f64(60_000.0),
            },
            style: Default::default(),
            visible: true,
        };
        if let pane::Content::Kline {
            chart: Some(chart), ..
        } = &mut state_by_id_mut(&mut dashboard, pane_id).content
        {
            chart.set_drawings(vec![btc_drawing.clone()]);
        }

        let _ = dashboard.switch_workspace_market(&data_sources.exchange, main, eth);
        {
            let state = state_by_id(&dashboard, pane_id);
            match &state.content {
                pane::Content::Kline {
                    chart: Some(chart),
                    drawings,
                    drawings_by_ticker,
                    ..
                } => {
                    assert_eq!(chart.ticker_info(), eth);
                    assert!(chart.drawings().is_empty());
                    assert!(drawings.is_empty());
                    assert_eq!(
                        drawings_by_ticker.get(&btc.ticker),
                        Some(&vec![btc_drawing.clone()])
                    );
                }
                _ => panic!("expected ETH candlestick chart"),
            }
        }

        let eth_drawing = Drawing {
            id: 22,
            geometry: DrawingGeometry::VerticalLine {
                x: DrawingX::Time(UnixMs::new(1_800_000_000_000)),
            },
            style: Default::default(),
            visible: true,
        };
        if let pane::Content::Kline {
            chart: Some(chart), ..
        } = &mut state_by_id_mut(&mut dashboard, pane_id).content
        {
            chart.set_drawings(vec![eth_drawing.clone()]);
        }

        let _ = dashboard.switch_workspace_market(&data_sources.exchange, main, btc);
        let state = state_by_id(&dashboard, pane_id);
        match &state.content {
            pane::Content::Kline {
                chart: Some(chart),
                drawings,
                drawings_by_ticker,
                ..
            } => {
                assert_eq!(chart.ticker_info(), btc);
                assert_eq!(chart.drawings(), vec![btc_drawing.clone()]);
                assert_eq!(drawings, &vec![btc_drawing.clone()]);
                assert_eq!(
                    drawings_by_ticker.get(&eth.ticker),
                    Some(&vec![eth_drawing.clone()])
                );
                assert!(drawings_by_ticker.get(&btc.ticker).is_none());
            }
            _ => panic!("expected restored BTC candlestick chart"),
        }
    }

    #[test]
    fn rapid_workspace_market_switch_rejects_stale_fetched_klines() {
        let btc = market_ticker("BTCUSDT");
        let eth = market_ticker("ETHUSDT");
        let sol = market_ticker("SOLUSDT");
        let state = candlestick_state(btc, Timeframe::M15, &[]);
        let pane_id = state.unique_id();
        let main = window::Id::unique();
        let mut dashboard =
            Dashboard::from_config(Configuration::Pane(state), Vec::new(), uuid::Uuid::new_v4());
        let data_sources = test_data_sources();

        let _ = dashboard.switch_workspace_market(&data_sources.exchange, main, eth);
        let _ = dashboard.switch_workspace_market(&data_sources.exchange, main, sol);
        assert_eq!(dashboard.workspace_market(), Some(sol));
        assert_eq!(state_by_id(&dashboard, pane_id).stream_pair(), Some(sol));

        let sol_time = UnixMs::new(1_800_000_000_000);
        let sol_bar = Kline::new(
            sol_time,
            200.0,
            202.0,
            199.0,
            201.0,
            exchange::Volume::TotalOnly(Qty::from_f64(1.0)),
            sol.min_ticksize,
        );
        state_by_id_mut(&mut dashboard, pane_id).insert_hist_klines(
            None,
            Timeframe::M15,
            sol,
            &[sol_bar],
        );
        {
            let state = state_by_id(&dashboard, pane_id);
            match &state.content {
                pane::Content::Kline {
                    chart: Some(chart), ..
                } => {
                    assert_eq!(chart.ticker_info(), sol);
                    assert_eq!(chart.current_market_price(), Some(201.0));
                }
                _ => panic!("expected SOL candlestick chart"),
            }
        }

        let delayed_req = uuid::Uuid::new_v4();
        let stale_btc_bar = Kline::new(
            UnixMs::new(1_800_000_060_000),
            99_999.0,
            99_999.0,
            99_999.0,
            99_999.0,
            exchange::Volume::TotalOnly(Qty::from_f64(1.0)),
            btc.min_ticksize,
        );
        let _ = dashboard.distribute_fetched_data(
            main,
            pane_id,
            FetchedData::Klines {
                data: vec![stale_btc_bar],
                req_id: Some(delayed_req),
            },
            kline_stream(btc, Timeframe::M15),
            false,
        );

        let state = state_by_id(&dashboard, pane_id);
        assert_eq!(state.stream_pair(), Some(sol));
        match &state.content {
            pane::Content::Kline {
                chart: Some(chart), ..
            } => {
                assert_eq!(chart.ticker_info(), sol);
                assert_eq!(chart.basis(), Basis::Time(Timeframe::M15));
                assert_eq!(chart.current_market_price(), Some(201.0));
                assert!(chart.is_fetch_stale(delayed_req));
            }
            _ => panic!("expected SOL candlestick chart"),
        }
    }

    #[test]
    fn returning_independent_pane_to_workspace_immediately_syncs_market() {
        let btc = market_ticker("BTCUSDT");
        let eth = market_ticker("ETHUSDT");
        let anchor = candlestick_state(btc, Timeframe::M15, &[]);
        let target = candlestick_state(btc, Timeframe::M15, &[]);
        let target_id = target.unique_id();
        let news = news_state("BTC");
        let news_id = news.unique_id();
        let main = window::Id::unique();
        let mut dashboard = Dashboard::from_config(
            pane_tree(vec![anchor, target, news]),
            Vec::new(),
            uuid::Uuid::new_v4(),
        );
        let main_window = Window::new(main);
        let layout_id = uuid::Uuid::new_v4();
        let data_sources = test_data_sources();
        let target_handle = pane_handle(&dashboard, target_id);

        let (task, event) = dashboard.update(
            Message::Pane(
                main,
                pane::Message::PaneEvent(
                    target_handle,
                    pane::Event::SetMarketSource(MarketSource::Independent),
                ),
            ),
            &main_window,
            &layout_id,
            &data_sources,
            WindowingMode::platform_default(),
        );
        drop(task);
        assert!(event.is_none());
        {
            let target = state_by_id(&dashboard, target_id);
            assert_eq!(target.market_source(), MarketSource::Independent);
            assert_eq!(target.stream_pair(), Some(btc));
        }

        let (task, event) = dashboard.update(
            Message::News(
                news_id,
                NewsMessage::MarketSource(MarketSource::Independent),
            ),
            &main_window,
            &layout_id,
            &data_sources,
            WindowingMode::platform_default(),
        );
        drop(task);
        assert!(event.is_none());
        {
            let news = state_by_id(&dashboard, news_id);
            assert_eq!(news.market_source(), MarketSource::Independent);
        }

        let _ = dashboard.switch_workspace_market(&data_sources.exchange, main, eth);
        {
            let target = state_by_id(&dashboard, target_id);
            assert_eq!(target.market_source(), MarketSource::Independent);
            assert_eq!(target.stream_pair(), Some(btc));
            let news = state_by_id(&dashboard, news_id);
            match &news.content {
                pane::Content::News(tracker) => {
                    assert_eq!(tracker.config.workspace_asset.as_deref(), Some("BTC"));
                }
                _ => panic!("expected news tracker"),
            }
        }

        let (task, event) = dashboard.update(
            Message::Pane(
                main,
                pane::Message::PaneEvent(
                    target_handle,
                    pane::Event::SetMarketSource(MarketSource::Workspace),
                ),
            ),
            &main_window,
            &layout_id,
            &data_sources,
            WindowingMode::platform_default(),
        );
        drop(task);
        assert!(event.is_none());
        {
            let target = state_by_id(&dashboard, target_id);
            assert_eq!(target.market_source(), MarketSource::Workspace);
            assert_eq!(target.stream_pair(), Some(eth));
            match &target.content {
                pane::Content::Kline {
                    chart: Some(chart), ..
                } => {
                    assert_eq!(chart.ticker_info(), eth);
                    assert_eq!(chart.basis(), Basis::Time(Timeframe::M15));
                }
                _ => panic!("expected synced ETH candlestick chart"),
            }
            assert!(ready_streams(target).contains(&kline_stream(eth, Timeframe::M15)));
        }

        let (task, event) = dashboard.update(
            Message::News(news_id, NewsMessage::MarketSource(MarketSource::Workspace)),
            &main_window,
            &layout_id,
            &data_sources,
            WindowingMode::platform_default(),
        );
        drop(task);
        assert!(event.is_none());
        let news = state_by_id(&dashboard, news_id);
        assert_eq!(news.market_source(), MarketSource::Workspace);
        match &news.content {
            pane::Content::News(tracker) => {
                assert_eq!(tracker.config.market_source, MarketSource::Workspace);
                assert_eq!(tracker.config.workspace_asset.as_deref(), Some("ETH"));
                assert!(tracker.config.assets.is_empty());
                assert_eq!(
                    data::news::effective_assets(&tracker.config),
                    vec!["ETH".to_string()]
                );
            }
            _ => panic!("expected news tracker"),
        }
    }

    #[test]
    fn workspace_market_switch_preserves_spot_perp_and_cross_exchange_identity() {
        let spot = ticker_on("BTCUSDT", Exchange::BinanceSpot, 0.01);
        let linear = ticker_on("BTCUSDT", Exchange::BinanceLinear, 0.1);
        let bybit = ticker_on("BTCUSDT", Exchange::BybitLinear, 0.01);
        assert_ne!(spot.ticker, linear.ticker);
        assert_ne!(linear.ticker, bybit.ticker);
        assert_eq!(spot.ticker.display_symbol_and_type().0, "BTCUSDT");
        assert_eq!(linear.ticker.display_symbol_and_type().0, "BTCUSDT");
        assert_eq!(bybit.ticker.display_symbol_and_type().0, "BTCUSDT");

        let state = candlestick_state(spot, Timeframe::M5, &[]);
        let pane_id = state.unique_id();
        let main = window::Id::unique();
        let mut dashboard =
            Dashboard::from_config(Configuration::Pane(state), Vec::new(), uuid::Uuid::new_v4());
        let data_sources = test_data_sources();

        assert_workspace_candlestick_identity(&dashboard, pane_id, spot);
        assert_eq!(spot.exchange(), Exchange::BinanceSpot);
        assert_eq!(spot.market_type(), MarketKind::Spot);

        let _ = dashboard.switch_workspace_market(&data_sources.exchange, main, linear);
        assert_workspace_candlestick_identity(&dashboard, pane_id, linear);
        assert_eq!(linear.exchange(), Exchange::BinanceLinear);
        assert_eq!(linear.market_type(), MarketKind::LinearPerps);
        assert_eq!(
            dashboard.subscriber_count_for_bench(&kline_stream(spot, Timeframe::M5)),
            0
        );

        let _ = dashboard.switch_workspace_market(&data_sources.exchange, main, bybit);
        assert_workspace_candlestick_identity(&dashboard, pane_id, bybit);
        assert_eq!(bybit.exchange(), Exchange::BybitLinear);
        assert_eq!(bybit.market_type(), MarketKind::LinearPerps);
        assert_eq!(
            dashboard.subscriber_count_for_bench(&kline_stream(linear, Timeframe::M5)),
            0
        );
        assert_eq!(
            dashboard.subscriber_count_for_bench(&kline_stream(spot, Timeframe::M5)),
            0
        );

        let _ = dashboard.switch_workspace_market(&data_sources.exchange, main, spot);
        assert_workspace_candlestick_identity(&dashboard, pane_id, spot);
        assert_eq!(
            dashboard.subscriber_count_for_bench(&kline_stream(linear, Timeframe::M5)),
            0
        );
        assert_eq!(
            dashboard.subscriber_count_for_bench(&kline_stream(bybit, Timeframe::M5)),
            0
        );
    }

    #[test]
    fn workspace_market_switch_swaps_comparison_secondary_without_duplicates_and_preserves_news_manual_filter()
     {
        let btc = market_ticker("BTCUSDT");
        let eth = market_ticker("ETHUSDT");
        let comparison = comparison_state(&[btc, eth], Timeframe::M15);
        let comparison_id = comparison.unique_id();
        let news = news_state("BTC");
        let news_id = news.unique_id();
        let main = window::Id::unique();
        let mut dashboard = Dashboard::from_config(
            pane_tree(vec![comparison, news]),
            Vec::new(),
            uuid::Uuid::new_v4(),
        );
        let main_window = Window::new(main);
        let layout_id = uuid::Uuid::new_v4();
        let data_sources = test_data_sources();
        let news_handle = pane_handle(&dashboard, news_id);
        let dispatch_news = |dashboard: &mut Dashboard, message: NewsMessage| {
            let (task, event) = dashboard.update(
                Message::Pane(
                    main,
                    pane::Message::PaneEvent(news_handle, pane::Event::NewsInteraction(message)),
                ),
                &main_window,
                &layout_id,
                &data_sources,
                WindowingMode::platform_default(),
            );
            drop(task);
            assert!(event.is_none());
        };

        dispatch_news(&mut dashboard, NewsMessage::AssetToggled("DOGE".into()));
        {
            let state = state_by_id(&dashboard, news_id);
            match &state.content {
                pane::Content::News(tracker) => {
                    assert_eq!(tracker.config.market_source, MarketSource::Independent);
                    assert!(tracker.config.assets.contains("DOGE"));
                }
                _ => panic!("expected news tracker"),
            }
        }

        dispatch_news(&mut dashboard, NewsMessage::Assets("DOGE".into()));
        {
            let state = state_by_id(&dashboard, news_id);
            match &state.content {
                pane::Content::News(tracker) => {
                    assert_eq!(tracker.config.market_source, MarketSource::Independent);
                    assert_eq!(tracker.config.assets, "DOGE");
                    assert_eq!(
                        data::news::effective_assets(&tracker.config),
                        vec!["DOGE".to_string()]
                    );
                }
                _ => panic!("expected news tracker"),
            }
        }

        let _ = dashboard.switch_workspace_market(&data_sources.exchange, main, eth);
        {
            let news = state_by_id(&dashboard, news_id);
            assert_eq!(news.market_source(), MarketSource::Independent);
            match &news.content {
                pane::Content::News(tracker) => {
                    assert_eq!(tracker.config.market_source, MarketSource::Independent);
                    assert_eq!(tracker.config.assets, "DOGE");
                    assert_eq!(tracker.config.workspace_asset.as_deref(), Some("BTC"));
                    assert_eq!(
                        data::news::effective_assets(&tracker.config),
                        vec!["DOGE".to_string()]
                    );
                }
                _ => panic!("expected news tracker"),
            }

            let comparison = state_by_id(&dashboard, comparison_id);
            assert_eq!(comparison.market_source(), MarketSource::Workspace);
            match &comparison.content {
                pane::Content::Comparison(Some(chart)) => {
                    assert_eq!(chart.selected_tickers(), &[eth, btc]);
                    assert_eq!(chart.selected_tickers().len(), 2);
                    assert_eq!(chart.timeframe, Timeframe::M15);
                }
                _ => panic!("expected comparison chart"),
            }
            let comparison_streams = ready_streams(comparison);
            assert_eq!(comparison_streams.len(), 2);
            assert_eq!(
                comparison_streams,
                vec![
                    kline_stream(eth, Timeframe::M15),
                    kline_stream(btc, Timeframe::M15)
                ]
            );
            let configured = dashboard.configured_market_streams(|_| None);
            assert_eq!(configured.len(), 2);
            assert_eq!(
                configured
                    .iter()
                    .filter(|stream| **stream == kline_stream(eth, Timeframe::M15))
                    .count(),
                1
            );
            assert_eq!(
                configured
                    .iter()
                    .filter(|stream| **stream == kline_stream(btc, Timeframe::M15))
                    .count(),
                1
            );
            assert_eq!(
                dashboard.subscriber_count_for_bench(&kline_stream(eth, Timeframe::M15)),
                1
            );
            assert_eq!(
                dashboard.subscriber_count_for_bench(&kline_stream(btc, Timeframe::M15)),
                1
            );
        }
    }
}
