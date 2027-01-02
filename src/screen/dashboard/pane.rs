mod content;
mod gex;
mod setup;
mod update;
mod view;

#[cfg(test)]
mod tests;

pub use content::Content;
pub use gex::{GexChartAsset, GexLiquidityReferenceSource};

use crate::{
    chart,
    connector::{
        ResolvedStream,
        fetcher::{self, FetchSpec, InfoKind},
    },
    modal::{self, pane::Modal},
    screen::dashboard::panel,
    widget::toast::Toast,
};
use data::{
    chart::indicator::UiIndicator,
    layout::pane::{ContentKind, MarketSource, Settings, VisualConfig},
    stream::PersistStreamKind,
};
use exchange::TickerInfo;
use iced::widget::pane_grid;
use std::time::Instant;

#[derive(Debug, Clone)]
pub enum Effect {
    RefreshStreams,
    RequestFetch(Vec<FetchSpec>),
    SwitchFocusedPaneTicker(TickerInfo),
    SyncPaneToWorkspaceMarket(pane_grid::Pane),
    FocusWidget(iced::widget::Id),
    ScrollNews(iced::widget::Id),
    ToggleFavoriteDrawingTool(data::chart::kline::drawing::DrawingTool),
    ToggleFavoriteTicker(exchange::Ticker),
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
    SetMarketSource(MarketSource),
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
    pub ui_started_at: Instant,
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

    pub(crate) fn has_decorative_mascot_surface(&self) -> bool {
        if matches!(self.content, Content::Starter) {
            return true;
        }
        if self.content.initialized() {
            return false;
        }
        match &self.streams {
            ResolvedStream::Waiting { streams, .. } => !streams.is_empty(),
            ResolvedStream::Ready(streams) => !streams.is_empty(),
            _ => false,
        }
    }

    pub fn supports_indicator_modal(&self) -> bool {
        !matches!(self.content, Content::Starter)
            && self.content.initialized()
            && matches!(
                &self.content,
                Content::Heatmap { .. } | Content::Kline { .. } | Content::ShaderHeatmap { .. }
            )
    }

    pub fn from_config(
        content: Content,
        streams: Vec<PersistStreamKind>,
        settings: Settings,
    ) -> Self {
        let mut state = Self {
            content,
            settings,
            streams: ResolvedStream::waiting(streams),
            ..Default::default()
        };
        if matches!(state.content, Content::Gex { .. } | Content::News(_)) {
            state.streams = ResolvedStream::Ready(Vec::new());
            state.reconcile_gex_liquidity_stream();
        }
        state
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
            Content::Gex { chart, .. } => {
                if let Some(chart) = chart {
                    chart.clear_cache();
                }
                None
            }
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

    pub fn market_source(&self) -> MarketSource {
        match &self.content {
            Content::News(news) => news.config.market_source,
            _ => self.settings.market_source,
        }
    }

    pub fn set_market_source(&mut self, source: MarketSource) {
        self.settings.market_source = source;
        if let Content::News(news) = &mut self.content {
            news.config.market_source = source;
            news.refresh_feed_requests_cache();
        }
    }

    pub fn sync_favorite_drawing_tools(
        &mut self,
        favorites: &[data::chart::kline::drawing::DrawingTool],
    ) {
        if let Content::Kline {
            chart: Some(chart),
            kind: data::chart::KlineChartKind::Candles,
            ..
        } = &mut self.content
        {
            chart.set_favorite_drawing_tools(favorites);
        }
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
            ui_started_at: Instant::now(),
            gex_liquidity_missing_logged: false,
        }
    }
}
