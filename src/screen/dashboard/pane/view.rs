use crate::{
    chart::{
        self, comparison::ComparisonChart, gex::GexChart, heatmap::HeatmapChart, kline::KlineChart,
    },
    connector::{ResolvedStream, fetcher::InfoKind},
    modal::{
        self, ModifierKind,
        pane::{
            Modal,
            mini_tickers_list::MiniPanel,
            settings::{
                comparison_cfg_view, gex_cfg_view, heatmap_cfg_view, heatmap_shader_cfg_view,
                kline_cfg_view,
            },
            stack_modal,
        },
    },
    screen::dashboard::{
        panel::{self, ladder::Ladder, timeandsales::TimeAndSales},
        tickers_table::TickersTable,
    },
    style::{self, icons::UiIcon, motion::MotionContext},
    widget::{
        self,
        chart::heatmap::HeatmapShader,
        mascot::{self, NeriState},
    },
    window::{self, Window},
};
use data::{
    UserTimezone,
    chart::{
        Basis, KlineChartKind,
        indicator::{HeatmapIndicator, KlineIndicator},
    },
    layout::pane::{ContentKind, MarketSource},
    stream::PersistStreamKind,
};
use exchange::{
    StreamPairKind, TickMultiplier, TickerInfo,
    adapter::{MarketKind, StreamKind},
    unit::PriceStep,
};
use iced::{
    Alignment, Element, Length, Renderer, Theme, padding,
    widget::{
        Row, button, center, column, container, pane_grid, responsive, row, rule, text, tooltip,
    },
};

use super::{Content, Event, LoadingSource, Message, State, Status};

/// Selection outline is shown only for the active pane in multi-pane normal mode.
pub(crate) fn should_paint_pane_selection_outline(
    is_focused: bool,
    maximized: bool,
    panes: usize,
) -> bool {
    is_focused && !maximized && panes > 1
}

/// Single unified header wrapper inset by the outer 1px frame.
pub(super) fn pane_header_shell<'a>(header: Element<'a, Message>) -> Element<'a, Message> {
    container(
        container(header)
            .width(Length::Fill)
            .height(Length::Fixed(style::sizing::PANE_HEADER_HEIGHT))
            .style(style::pane_header_surface),
    )
    .width(Length::Fill)
    .padding(padding::top(1.0).left(1.0).right(1.0).bottom(0.0))
    .into()
}

impl State {
    #[allow(clippy::too_many_arguments)]
    pub fn view<'a>(
        &'a self,
        id: pane_grid::Pane,
        panes: usize,
        is_focused: bool,
        maximized: bool,
        window: window::Id,
        main_window: &'a Window,
        timezone: UserTimezone,
        tickers_table: &'a TickersTable,
        allow_native_popout: bool,
        workspace_market: Option<TickerInfo>,
        motion: MotionContext,
    ) -> pane_grid::Content<'a, Message, Theme, Renderer> {
        let is_popout = window != main_window.id;

        let compact_controls =
            self.view_compact_controls(id, panes, maximized, is_popout, allow_native_popout);

        let body = self.view_body(
            id,
            timezone,
            tickers_table,
            compact_controls,
            workspace_market,
            motion,
        );

        let body: Element<'a, Message> = container(body)
            .width(Length::Fill)
            .height(Length::Fill)
            .padding(padding::left(1.0).right(1.0).bottom(1.0))
            .clip(true)
            .into();

        let paint_selected = should_paint_pane_selection_outline(is_focused, maximized, panes);

        let content = pane_grid::Content::new(body)
            .style(move |theme| style::pane_background(theme, paint_selected));

        self.view_title_bar(
            content,
            id,
            panes,
            maximized,
            is_popout,
            allow_native_popout,
            motion,
        )
    }

    pub(crate) fn pane_component_title(&self) -> Option<&'static str> {
        match self.content.kind() {
            ContentKind::ShaderHeatmap | ContentKind::HeatmapChart => Some("Liquidity Heatmap"),
            ContentKind::CandlestickChart => Some("Candlestick"),
            ContentKind::FootprintChart => Some("Footprint"),
            ContentKind::Ladder => Some("DOM / Ladder"),
            ContentKind::TimeAndSales => Some("Time & Sales"),
            ContentKind::ComparisonChart => Some("Market Comparison"),
            ContentKind::GexChart => Some("GEX Options"),
            ContentKind::NewsTracker => Some("News Tracker"),
            ContentKind::Starter => None,
        }
    }

    pub(super) fn pane_ticker_label(&self) -> Option<String> {
        if self.pane_component_title().is_none() || matches!(self.content, Content::News(_)) {
            return None;
        }

        if let Some(kind) = self.stream_pair_kind() {
            let (base_ti, extra) = match kind {
                StreamPairKind::MultiSource(list) => (list[0], list.len().saturating_sub(1)),
                StreamPairKind::SingleSource(ti) => (ti, 0),
            };

            let mut label = {
                let symbol = base_ti.ticker.display_symbol_and_type().0;
                match base_ti.ticker.market_type() {
                    MarketKind::Spot => symbol,
                    MarketKind::LinearPerps | MarketKind::InversePerps => symbol + " PERP",
                }
            };
            if extra > 0 {
                label = format!("{label} +{extra}");
            }
            Some(label)
        } else if !self.has_stream() {
            Some("Choose a ticker".to_string())
        } else {
            None
        }
    }

    fn view_title_left<'a>(&'a self, id: pane_grid::Pane) -> Row<'a, Message> {
        let Some(component_title) = self.pane_component_title() else {
            return row![].clip(true);
        };

        let mut top_left_buttons = row![
            text(component_title)
                .size(style::text_size::PANE_TITLE)
                .font(style::UI_FONT_SEMIBOLD)
                .style(style::title_text)
                .align_y(Alignment::Center)
                .line_height(1.4)
                .wrapping(iced::widget::text::Wrapping::None)
        ];

        if let Some(label) = self.pane_ticker_label() {
            let content = text(label)
                .size(style::text_size::TABLE_LABEL)
                .font(style::UI_FONT_MEDIUM)
                .align_y(Alignment::Center)
                .line_height(1.4)
                .wrapping(iced::widget::text::Wrapping::None);

            let tickers_list_btn = button(content)
                .on_press(Message::PaneEvent(
                    id,
                    Event::ShowModal(Modal::MiniTickersList(MiniPanel::new())),
                ))
                .style(|theme, status| {
                    style::button::modifier(
                        theme,
                        status,
                        matches!(self.modal, Some(Modal::MiniTickersList(_))),
                    )
                })
                .padding([2.0, 6.0])
                .height(widget::PANE_CONTROL_BTN_HEIGHT);

            top_left_buttons = top_left_buttons.push(tickers_list_btn);
        }

        top_left_buttons.clip(true)
    }

    fn view_active_stream_modifier(&self) -> Option<modal::stream::Modifier> {
        self.modal.clone().and_then(|m| {
            if let Modal::StreamModifier(modifier) = m {
                Some(modifier)
            } else {
                None
            }
        })
    }

    fn view_compact_controls<'a>(
        &'a self,
        id: pane_grid::Pane,
        panes: usize,
        maximized: bool,
        is_popout: bool,
        allow_native_popout: bool,
    ) -> Option<Element<'a, Message>> {
        if self.modal != Some(Modal::Controls) {
            return None;
        }
        if self.pane_action_count(panes, is_popout, allow_native_popout) <= 1 {
            return None;
        }
        Some(
            container(self.view_controls(id, panes, maximized, is_popout, allow_native_popout))
                .style(style::chart_modal)
                .padding(style::spacing::XXS)
                .into(),
        )
    }

    fn view_uninitialized<'a>(
        &'a self,
        kind: ContentKind,
        motion: MotionContext,
    ) -> Element<'a, Message> {
        let connecting_phase =
            motion.mascot_phase(NeriState::Connecting, true, true, self.ui_started_at);
        match &self.streams {
            ResolvedStream::Waiting { streams, .. } if !streams.is_empty() => center(
                column![
                    mascot::neri_animated::<Message>(
                        NeriState::Connecting,
                        100.0,
                        connecting_phase,
                    ),
                    text("Waiting for market metadata…")
                        .size(style::text_size::SECTION)
                        .style(style::title_text),
                ]
                .spacing(style::spacing::SM)
                .align_x(Alignment::Center),
            )
            .into(),
            ResolvedStream::Ready(streams) if !streams.is_empty() => center(
                column![
                    mascot::neri_animated::<Message>(
                        NeriState::Connecting,
                        100.0,
                        connecting_phase,
                    ),
                    text("Initializing view…")
                        .size(style::text_size::SECTION)
                        .style(style::title_text),
                ]
                .spacing(style::spacing::SM)
                .align_x(Alignment::Center),
            )
            .into(),
            ResolvedStream::Blocked {
                streams, reason, ..
            } => {
                let blocked_exchanges = streams
                    .iter()
                    .map(|s| s.exchange())
                    .collect::<std::collections::BTreeSet<_>>();
                let title = format!(
                    "Couldn't resolve streams for {}",
                    blocked_exchanges
                        .iter()
                        .map(|v| v.to_string())
                        .collect::<Vec<_>>()
                        .join(", ")
                );
                let detail = (!reason.is_empty()).then(|| reason.clone());

                center(
                    container(mascot::empty_state_card(
                        NeriState::Repairing,
                        104.0,
                        title,
                        detail,
                        Vec::new(),
                    ))
                    .width(Length::Fill.max(380.0))
                    .padding([style::spacing::LG, style::spacing::MD]),
                )
                .into()
            }
            _ => {
                let content = column![
                    text(kind.to_string()).size(crate::style::text_size::TITLE),
                    text("No ticker selected").size(crate::style::text_size::SECTION)
                ]
                .spacing(8)
                .align_x(Alignment::Center);

                center(content).into()
            }
        }
    }

    fn view_body<'a>(
        &'a self,
        id: pane_grid::Pane,
        timezone: UserTimezone,
        tickers_table: &'a TickersTable,
        compact_controls: Option<Element<'a, Message>>,
        workspace_market: Option<TickerInfo>,
        motion: MotionContext,
    ) -> Element<'a, Message> {
        match &self.content {
            Content::News(news) => {
                let base = news
                    .view()
                    .map(move |message| Message::PaneEvent(id, Event::NewsInteraction(message)));
                self.compose_stack_view(
                    base,
                    id,
                    compact_controls,
                    || column![].into(),
                    None,
                    tickers_table,
                    motion,
                )
            }
            Content::Starter => self.view_body_starter(id, compact_controls, tickers_table, motion),
            Content::Comparison(chart) => self.view_body_comparison(
                id,
                timezone,
                tickers_table,
                compact_controls,
                chart,
                workspace_market,
                motion,
            ),
            Content::Gex {
                chart, unsupported, ..
            } => self.view_body_gex(
                id,
                tickers_table,
                compact_controls,
                chart,
                *unsupported,
                workspace_market,
                motion,
            ),
            Content::TimeAndSales(panel) => self.view_body_time_and_sales(
                id,
                timezone,
                tickers_table,
                compact_controls,
                panel,
                workspace_market,
                motion,
            ),
            Content::Ladder(panel) => self.view_body_ladder(
                id,
                timezone,
                tickers_table,
                compact_controls,
                panel,
                workspace_market,
                motion,
            ),
            Content::Heatmap {
                chart, indicators, ..
            } => self.view_body_heatmap(
                id,
                timezone,
                tickers_table,
                compact_controls,
                chart,
                indicators,
                workspace_market,
                motion,
            ),
            Content::Kline {
                chart,
                indicators,
                kind: chart_kind,
                ..
            } => self.view_body_kline(
                id,
                timezone,
                tickers_table,
                compact_controls,
                chart,
                indicators,
                chart_kind,
                workspace_market,
                motion,
            ),
            Content::ShaderHeatmap { chart, .. } => self.view_body_shader_heatmap(
                id,
                timezone,
                tickers_table,
                compact_controls,
                chart,
                workspace_market,
                motion,
            ),
        }
    }

    fn view_body_starter<'a>(
        &'a self,
        id: pane_grid::Pane,
        compact_controls: Option<Element<'a, Message>>,
        tickers_table: &'a TickersTable,
        motion: MotionContext,
    ) -> Element<'a, Message> {
        let welcome_phase = motion.mascot_phase(NeriState::Welcome, true, true, self.ui_started_at);
        let base: Element<_> = widget::toast::Manager::new(
            responsive(move |size| -> Element<'a, Message> {
                let mut content = column![]
                    .align_x(Alignment::Center)
                    .spacing(style::spacing::SM);
                if size.height >= 360.0 {
                    content = content.push(mascot::neri_animated::<Message>(
                        NeriState::Welcome,
                        112.0,
                        welcome_phase,
                    ));
                }
                content = content
                    .push(text("Choose a view to get started").size(crate::style::text_size::TITLE))
                    .push(
                        text("Create a workspace view to explore market depth and order flow.")
                            .size(style::text_size::BODY)
                            .style(style::secondary_text)
                            .width(Length::Fill)
                            .align_x(Alignment::Center)
                            .wrapping(iced::widget::text::Wrapping::Word),
                    )
                    .push(
                        container(widget::add_view::selector(
                            if size.width < 420.0 { 1 } else { 2 },
                            move |kind| Message::PaneEvent(id, Event::ContentSelected(kind)),
                        ))
                        .width(Length::Fixed(size.width.min(620.0))),
                    );
                center(content).into()
            }),
            &self.notifications,
            Alignment::End,
            move |msg| Message::PaneEvent(id, Event::DeleteNotification(msg)),
        )
        .motion(motion)
        .into();

        self.compose_stack_view(
            base,
            id,
            compact_controls,
            || column![].into(),
            None,
            tickers_table,
            motion,
        )
    }

    fn view_body_comparison<'a>(
        &'a self,
        id: pane_grid::Pane,
        timezone: UserTimezone,
        tickers_table: &'a TickersTable,
        compact_controls: Option<Element<'a, Message>>,
        chart: &'a Option<ComparisonChart>,
        workspace_market: Option<TickerInfo>,
        motion: MotionContext,
    ) -> Element<'a, Message> {
        if let Some(c) = chart {
            let base = c.view(timezone).map(move |message| {
                Message::PaneEvent(id, Event::ComparisonChartInteraction(message))
            });

            let settings_modal =
                || comparison_cfg_view(id, c, self.market_source(), workspace_market);

            self.compose_stack_view(
                base,
                id,
                compact_controls,
                settings_modal,
                Some(c.selected_tickers()),
                tickers_table,
                motion,
            )
        } else {
            let base = self.view_uninitialized(ContentKind::ComparisonChart, motion);
            self.compose_stack_view(
                base,
                id,
                compact_controls,
                || column![].into(),
                None,
                tickers_table,
                motion,
            )
        }
    }

    fn view_body_gex<'a>(
        &'a self,
        id: pane_grid::Pane,
        tickers_table: &'a TickersTable,
        compact_controls: Option<Element<'a, Message>>,
        chart: &'a Option<GexChart>,
        unsupported: bool,
        workspace_market: Option<TickerInfo>,
        motion: MotionContext,
    ) -> Element<'a, Message> {
        if unsupported {
            let base = center(
                container(mascot::empty_state_card(
                    NeriState::Repairing,
                    120.0,
                    "GEX unavailable for this asset",
                    Some(
                        "GEX data is currently available for BTC, ETH, SOL, XAUT via GLD, and NQ/NAS100 via NDX."
                            .to_string(),
                    ),
                    Vec::new(),
                ))
                .width(Length::Fill.max(380.0))
                .padding([style::spacing::LG, style::spacing::MD]),
            )
            .into();
            self.compose_stack_view(
                base,
                id,
                compact_controls,
                || column![].into(),
                None,
                tickers_table,
                motion,
            )
        } else if let Some(chart) = chart {
            let base = chart
                .view()
                .map(move |message| Message::PaneEvent(id, Event::GexChartInteraction(message)));
            let settings_modal =
                || gex_cfg_view(*chart.config(), id, self.market_source(), workspace_market);
            self.compose_stack_view(
                base,
                id,
                compact_controls,
                settings_modal,
                None,
                tickers_table,
                motion,
            )
        } else {
            let base = self.view_uninitialized(ContentKind::GexChart, motion);
            self.compose_stack_view(
                base,
                id,
                compact_controls,
                || column![].into(),
                None,
                tickers_table,
                motion,
            )
        }
    }

    fn view_body_time_and_sales<'a>(
        &'a self,
        id: pane_grid::Pane,
        timezone: UserTimezone,
        tickers_table: &'a TickersTable,
        compact_controls: Option<Element<'a, Message>>,
        panel: &'a Option<TimeAndSales>,
        workspace_market: Option<TickerInfo>,
        motion: MotionContext,
    ) -> Element<'a, Message> {
        if let Some(panel) = panel {
            let base = panel::view(panel, timezone)
                .map(move |message| Message::PaneEvent(id, Event::PanelInteraction(message)));

            let settings_modal = || {
                modal::pane::settings::timesales_cfg_view(
                    panel.config,
                    id,
                    self.market_source(),
                    workspace_market,
                )
            };

            self.compose_stack_view(
                base,
                id,
                compact_controls,
                settings_modal,
                None,
                tickers_table,
                motion,
            )
        } else {
            let base = self.view_uninitialized(ContentKind::TimeAndSales, motion);
            self.compose_stack_view(
                base,
                id,
                compact_controls,
                || column![].into(),
                None,
                tickers_table,
                motion,
            )
        }
    }

    fn view_body_ladder<'a>(
        &'a self,
        id: pane_grid::Pane,
        timezone: UserTimezone,
        tickers_table: &'a TickersTable,
        compact_controls: Option<Element<'a, Message>>,
        panel: &'a Option<Ladder>,
        workspace_market: Option<TickerInfo>,
        motion: MotionContext,
    ) -> Element<'a, Message> {
        if let Some(panel) = panel {
            let base = panel::view(panel, timezone)
                .map(move |message| Message::PaneEvent(id, Event::PanelInteraction(message)));

            let settings_modal = || {
                modal::pane::settings::ladder_cfg_view(
                    panel.config,
                    id,
                    self.market_source(),
                    workspace_market,
                )
            };

            self.compose_stack_view(
                base,
                id,
                compact_controls,
                settings_modal,
                None,
                tickers_table,
                motion,
            )
        } else {
            let base = self.view_uninitialized(ContentKind::Ladder, motion);
            self.compose_stack_view(
                base,
                id,
                compact_controls,
                || column![].into(),
                None,
                tickers_table,
                motion,
            )
        }
    }

    fn view_body_heatmap<'a>(
        &'a self,
        id: pane_grid::Pane,
        timezone: UserTimezone,
        tickers_table: &'a TickersTable,
        compact_controls: Option<Element<'a, Message>>,
        chart: &'a Option<Box<HeatmapChart>>,
        indicators: &'a [HeatmapIndicator],
        workspace_market: Option<TickerInfo>,
        motion: MotionContext,
    ) -> Element<'a, Message> {
        if let Some(chart) = chart {
            let ticker_info = self.stream_pair();
            let basis = self
                .settings
                .selected_basis
                .unwrap_or(Basis::default_heatmap_time(ticker_info));

            let base = chart::view(chart.as_ref(), indicators, timezone)
                .map(move |message| Message::PaneEvent(id, Event::ChartInteraction(message)));
            let settings_modal = || {
                heatmap_cfg_view(
                    chart.visual_config(),
                    id,
                    chart.study_configurator(),
                    &chart.studies,
                    basis,
                    self.market_source(),
                    workspace_market,
                )
            };

            self.compose_stack_view(
                base,
                id,
                compact_controls,
                settings_modal,
                None,
                tickers_table,
                motion,
            )
        } else {
            let base = self.view_uninitialized(ContentKind::HeatmapChart, motion);
            self.compose_stack_view(
                base,
                id,
                compact_controls,
                || column![].into(),
                None,
                tickers_table,
                motion,
            )
        }
    }

    fn view_body_kline<'a>(
        &'a self,
        id: pane_grid::Pane,
        timezone: UserTimezone,
        tickers_table: &'a TickersTable,
        compact_controls: Option<Element<'a, Message>>,
        chart: &'a Option<Box<KlineChart>>,
        indicators: &'a [KlineIndicator],
        chart_kind: &'a KlineChartKind,
        workspace_market: Option<TickerInfo>,
        motion: MotionContext,
    ) -> Element<'a, Message> {
        if let Some(chart) = chart {
            let base = chart::view(chart.as_ref(), indicators, timezone)
                .map(move |message| Message::PaneEvent(id, Event::ChartInteraction(message)));
            let settings_modal = || {
                kline_cfg_view(
                    chart.study_configurator(),
                    chart.visual_config(),
                    chart_kind,
                    id,
                    chart.basis(),
                    self.market_source(),
                    workspace_market,
                )
            };

            self.compose_stack_view(
                base,
                id,
                compact_controls,
                settings_modal,
                None,
                tickers_table,
                motion,
            )
        } else {
            let content_kind = match chart_kind {
                data::chart::KlineChartKind::Candles => ContentKind::CandlestickChart,
                data::chart::KlineChartKind::Footprint { .. } => ContentKind::FootprintChart,
            };
            let base = self.view_uninitialized(content_kind, motion);
            self.compose_stack_view(
                base,
                id,
                compact_controls,
                || column![].into(),
                None,
                tickers_table,
                motion,
            )
        }
    }

    fn view_body_shader_heatmap<'a>(
        &'a self,
        id: pane_grid::Pane,
        timezone: UserTimezone,
        tickers_table: &'a TickersTable,
        compact_controls: Option<Element<'a, Message>>,
        chart: &'a Option<Box<HeatmapShader>>,
        workspace_market: Option<TickerInfo>,
        motion: MotionContext,
    ) -> Element<'a, Message> {
        if let Some(chart) = chart {
            let base = HeatmapShader::view(chart, timezone).map(move |message| {
                Message::PaneEvent(id, Event::HeatmapShaderInteraction(message))
            });

            let ticker_info = self.stream_pair();
            let basis = self
                .settings
                .selected_basis
                .unwrap_or(Basis::default_heatmap_time(ticker_info));

            let settings_modal = || {
                heatmap_shader_cfg_view(
                    chart.visual_config(),
                    id,
                    chart.study_configurator(),
                    &chart.studies,
                    basis,
                    self.market_source(),
                    workspace_market,
                )
            };

            self.compose_stack_view(
                base,
                id,
                compact_controls,
                settings_modal,
                None,
                tickers_table,
                motion,
            )
        } else {
            let base = self.view_uninitialized(ContentKind::HeatmapChart, motion);
            self.compose_stack_view(
                base,
                id,
                compact_controls,
                || column![].into(),
                None,
                tickers_table,
                motion,
            )
        }
    }

    #[cfg(test)]
    pub(super) fn view_status_indicator<'a>(&'a self) -> Option<Element<'a, Message>> {
        self.view_status_indicator_with_motion(true)
    }

    fn view_status_indicator_with_motion<'a>(
        &'a self,
        animated: bool,
    ) -> Option<Element<'a, Message>> {
        match &self.status {
            Status::Loading { info, source } => {
                let action = match (source, info) {
                    (LoadingSource::Historical, InfoKind::FetchingKlines) => {
                        "Loading historical candlesticks".to_string()
                    }
                    (LoadingSource::Historical, InfoKind::FetchingTrades(count)) => {
                        format!("Loading historical trades ({count} received)")
                    }
                    (LoadingSource::Historical, InfoKind::FetchingBubbleSummaries) => {
                        "Analyzing historical trades for volume bubbles".to_string()
                    }
                    (LoadingSource::Historical, InfoKind::FetchingOI) => {
                        "Loading historical open interest".to_string()
                    }
                    (LoadingSource::Reconnect, InfoKind::FetchingKlines) => {
                        "Connection restored: recovering missed candlesticks".to_string()
                    }
                    (LoadingSource::Reconnect, InfoKind::FetchingTrades(count)) => {
                        format!("Connection restored: recovering missed trades ({count} received)")
                    }
                    (LoadingSource::Reconnect, InfoKind::FetchingBubbleSummaries) => {
                        "Connection restored: rebuilding missed volume bubbles".to_string()
                    }
                    (LoadingSource::Reconnect, InfoKind::FetchingOI) => {
                        "Connection restored: recovering missed open interest".to_string()
                    }
                };
                let content: Element<'a, Message> =
                    if let Some(label) = status_badge_label(&self.status) {
                        row![
                            widget::loading_spinner(animated),
                            status_badge(label, StatusBadgeKind::Info),
                        ]
                        .spacing(style::spacing::XS)
                        .align_y(Alignment::Center)
                        .into()
                    } else {
                        widget::loading_spinner(animated)
                    };
                let indicator = iced::widget::tooltip(
                    content,
                    container(text(action))
                        .style(style::tooltip)
                        .padding(style::spacing::SM),
                    tooltip::Position::Bottom,
                )
                .delay(widget::DEFAULT_TOOLTIP_DELAY);
                Some(indicator.into())
            }
            Status::Stale(msg) => {
                let label = status_badge_label(&self.status)?;
                let indicator = iced::widget::tooltip(
                    status_badge(label, StatusBadgeKind::Warning),
                    container(text(msg.clone()))
                        .style(style::tooltip)
                        .padding(style::spacing::SM),
                    tooltip::Position::Bottom,
                )
                .delay(widget::DEFAULT_TOOLTIP_DELAY);
                Some(indicator.into())
            }
            Status::Ready => None,
        }
    }

    pub(super) fn pane_action_count(
        &self,
        panes: usize,
        is_popout: bool,
        allow_native_popout: bool,
    ) -> usize {
        let is_news = matches!(self.content, Content::News(_));
        let treat_as_starter =
            matches!(&self.content, Content::Starter) || !self.content.initialized();
        let mut count = 0;

        if !treat_as_starter && !is_news {
            count += 1;
        }
        if self.supports_indicator_modal() {
            count += 1;
        }
        if panes > 1 {
            count += 1;
        }
        if allow_native_popout && (is_popout || panes > 1) {
            count += 1;
        }
        if panes > 1 {
            count += 1;
        }

        count
    }

    pub(super) fn header_modifier_labels(&self) -> Vec<String> {
        match &self.content {
            Content::Comparison(Some(c)) => vec![Basis::Time(c.timeframe).to_string()],
            Content::Ladder(Some(_)) => {
                let tick_multiply = self.settings.tick_multiply.unwrap_or(TickMultiplier(1));
                vec![tick_multiply.to_string()]
            }
            Content::Heatmap { chart: Some(_), .. }
            | Content::ShaderHeatmap { chart: Some(_), .. } => {
                let basis = self
                    .settings
                    .selected_basis
                    .unwrap_or(Basis::default_heatmap_time(self.stream_pair()));
                let tick_multiply = self.settings.tick_multiply.unwrap_or(TickMultiplier(5));
                vec![basis.to_string(), tick_multiply.to_string()]
            }
            Content::Kline {
                chart: Some(c),
                kind: KlineChartKind::Candles,
                ..
            } => vec![c.basis().to_string()],
            Content::Kline {
                chart: Some(c),
                kind: KlineChartKind::Footprint { .. },
                ..
            } => {
                let tick_multiply = self.settings.tick_multiply.unwrap_or(TickMultiplier(10));
                let trailing = if c.visual_config().footprint_auto_grouping {
                    "Auto".to_string()
                } else {
                    tick_multiply.to_string()
                };
                vec![c.basis().to_string(), trailing]
            }
            _ => Vec::new(),
        }
    }

    pub(super) fn standard_header_left_width(
        &self,
        maximized: bool,
        modifier_labels: &[String],
    ) -> f32 {
        let mut width = 0.0;
        let mut items = 0usize;

        if let Some(title) = self.pane_component_title() {
            width += estimate_header_text_width(title, style::text_size::PANE_TITLE);
            items += 1;
        }

        if let Some(label) = self.pane_ticker_label() {
            width += estimate_header_text_width(&label, style::text_size::TABLE_LABEL) + 14.0;
            items += 1;
        }

        if self.market_source() == MarketSource::Independent {
            width += independent_badge_width();
            items += 1;
        }

        for label in modifier_labels {
            width += estimate_header_text_width(label, style::text_size::TABLE_LABEL) + 14.0;
            items += 1;
        }

        match &self.status {
            Status::Ready => {}
            Status::Stale(_) => {
                if let Some(label) = status_badge_label(&self.status) {
                    width += estimate_header_text_width(label, style::text_size::SMALL) + 16.0;
                }
                items += 1;
            }
            Status::Loading { .. } => {
                width += 24.0;
                if let Some(label) = status_badge_label(&self.status) {
                    width += style::spacing::XS
                        + estimate_header_text_width(label, style::text_size::SMALL)
                        + 16.0;
                }
                items += 1;
            }
        }

        if let Some((badge_label, restore_label)) = maximized_mode_labels(maximized) {
            width += estimate_header_text_width(badge_label, style::text_size::SMALL) + 16.0;
            width += 12.0
                + 3.0
                + estimate_header_text_width(restore_label, style::text_size::SMALL)
                + 16.0;
            items += 2;
        }

        if items > 1 {
            width += style::spacing::XS * (items - 1) as f32;
        }

        width + style::spacing::SM + style::spacing::XS
    }

    fn view_header_modifiers<'a>(
        &'a self,
        id: pane_grid::Pane,
        modifier: Option<modal::stream::Modifier>,
    ) -> Option<Element<'a, Message>> {
        let ticker_info = self.stream_pair();
        let min_ticksize = ticker_info.map(|info| info.min_ticksize);
        let exchange = ticker_info.map(|info| info.exchange());

        let row = match &self.content {
            Content::Comparison(Some(c)) => {
                let basis = Basis::Time(c.timeframe);
                row![basis_modifier(
                    id,
                    basis,
                    modifier,
                    ModifierKind::Comparison(basis),
                )]
            }
            Content::Ladder(Some(panel)) => {
                let basis = self
                    .settings
                    .selected_basis
                    .unwrap_or(Basis::default_heatmap_time(ticker_info));
                let tick_multiply = self.settings.tick_multiply.unwrap_or(TickMultiplier(1));
                row![ticksize_modifier(
                    id,
                    panel.tick_size(),
                    min_ticksize,
                    tick_multiply,
                    modifier,
                    ModifierKind::Orderbook(basis, tick_multiply),
                    exchange,
                    false,
                )]
            }
            Content::Heatmap {
                chart: Some(chart), ..
            } => {
                let basis = self
                    .settings
                    .selected_basis
                    .unwrap_or(Basis::default_heatmap_time(ticker_info));
                let tick_multiply = self.settings.tick_multiply.unwrap_or(TickMultiplier(5));
                row![
                    basis_modifier(
                        id,
                        basis,
                        modifier,
                        ModifierKind::Heatmap(basis, tick_multiply),
                    ),
                    ticksize_modifier(
                        id,
                        chart.tick_size(),
                        min_ticksize,
                        tick_multiply,
                        modifier,
                        ModifierKind::Heatmap(basis, tick_multiply),
                        exchange,
                        false,
                    ),
                ]
            }
            Content::ShaderHeatmap {
                chart: Some(chart), ..
            } => {
                let basis = self
                    .settings
                    .selected_basis
                    .unwrap_or(Basis::default_heatmap_time(ticker_info));
                let tick_multiply = self.settings.tick_multiply.unwrap_or(TickMultiplier(5));
                row![
                    basis_modifier(
                        id,
                        basis,
                        modifier,
                        ModifierKind::Heatmap(basis, tick_multiply),
                    ),
                    ticksize_modifier(
                        id,
                        chart.tick_size(),
                        min_ticksize,
                        tick_multiply,
                        modifier,
                        ModifierKind::Heatmap(basis, tick_multiply),
                        exchange,
                        false,
                    ),
                ]
            }
            Content::Kline {
                chart: Some(c),
                kind: KlineChartKind::Candles,
                ..
            } => {
                let basis = c.basis();
                row![basis_modifier(
                    id,
                    basis,
                    modifier,
                    ModifierKind::Candlestick(basis),
                )]
            }
            Content::Kline {
                chart: Some(c),
                kind: KlineChartKind::Footprint { .. },
                ..
            } => {
                let basis = c.basis();
                let tick_multiply = self.settings.tick_multiply.unwrap_or(TickMultiplier(10));
                let auto_grouping = c.visual_config().footprint_auto_grouping;
                row![
                    basis_modifier(
                        id,
                        basis,
                        modifier,
                        ModifierKind::Footprint(basis, tick_multiply),
                    ),
                    ticksize_modifier(
                        id,
                        c.tick_size(),
                        min_ticksize,
                        tick_multiply,
                        modifier,
                        ModifierKind::Footprint(basis, tick_multiply),
                        exchange,
                        auto_grouping,
                    ),
                ]
            }
            _ => return None,
        };

        Some(
            row.spacing(style::spacing::XS)
                .align_y(Alignment::Center)
                .into(),
        )
    }

    pub(super) fn view_compact_pane_controls<'a>(
        &'a self,
        id: pane_grid::Pane,
    ) -> Element<'a, Message> {
        let menu_open = self.modal == Some(Modal::Controls);
        let more_active = menu_open || self.modal == Some(Modal::Settings);
        container(compact_more_button(id, more_active, menu_open))
            .align_y(Alignment::Center)
            .padding([0.0, style::spacing::XS])
            .into()
    }

    fn view_title_bar<'a>(
        &'a self,
        content: pane_grid::Content<'a, Message, Theme, Renderer>,
        id: pane_grid::Pane,
        panes: usize,
        maximized: bool,
        is_popout: bool,
        allow_native_popout: bool,
        motion: MotionContext,
    ) -> pane_grid::Content<'a, Message, Theme, Renderer> {
        if matches!(self.content, Content::Gex { .. }) {
            return content.title_bar(
                pane_grid::TitleBar::new(self.view_gex_title(
                    id,
                    panes,
                    maximized,
                    is_popout,
                    allow_native_popout,
                ))
                .padding([0.0, 0.0])
                .style(style::pane_title_bar),
            );
        }

        let modifier = self.view_active_stream_modifier();
        let modifier_labels = self.header_modifier_labels();
        let action_count = self.pane_action_count(panes, is_popout, allow_native_popout);
        let controls_modal_open = self.modal == Some(Modal::Controls);

        let header: Element<'a, Message> = responsive(move |size| -> Element<'a, Message> {
            let left_required_width = self.standard_header_left_width(maximized, &modifier_labels);
            let expanded = should_expand_pane_actions(
                size.width,
                left_required_width,
                action_count,
                controls_modal_open,
            );

            let top_left_buttons = self.build_title_left(id, maximized, modifier, motion);
            let left = container(
                top_left_buttons
                    .align_y(Alignment::Center)
                    .spacing(style::spacing::XS),
            )
            .width(Length::Fill)
            .height(Length::Fixed(style::sizing::PANE_HEADER_HEIGHT))
            .align_y(Alignment::Center)
            .padding(padding::left(style::spacing::SM).right(style::spacing::XS))
            .clip(true);

            let controls: Element<'a, Message> = if expanded {
                self.view_controls(id, panes, maximized, is_popout, allow_native_popout)
            } else {
                self.view_compact_pane_controls(id)
            };

            let header_row = row![
                left,
                container(controls)
                    .width(Length::Shrink)
                    .height(Length::Fixed(style::sizing::PANE_HEADER_HEIGHT))
                    .align_y(Alignment::Center)
            ]
            .width(Length::Fill)
            .height(Length::Fixed(style::sizing::PANE_HEADER_HEIGHT))
            .align_y(Alignment::Center);

            container(iced::widget::stack![header_row, pane_header_hairline()])
                .width(Length::Fill)
                .height(Length::Fixed(style::sizing::PANE_HEADER_HEIGHT))
                .into()
        })
        .width(Length::Fill)
        .height(Length::Fixed(style::sizing::PANE_HEADER_HEIGHT))
        .into();

        let title_bar = pane_grid::TitleBar::new(pane_header_shell(header))
            .padding([0.0, 0.0])
            .style(style::pane_title_bar);

        content.title_bar(title_bar)
    }

    fn build_title_left<'a>(
        &'a self,
        id: pane_grid::Pane,
        maximized: bool,
        modifier: Option<modal::stream::Modifier>,
        motion: MotionContext,
    ) -> Row<'a, Message> {
        let mut left = self.view_title_left(id);
        if self.market_source() == MarketSource::Independent {
            left = left.push(independent_badge());
        }
        if let Some(modifiers) = self.view_header_modifiers(id, modifier) {
            left = left.push(modifiers);
        }
        if let Some(status) = self.view_status_indicator_with_motion(motion.should_animate_ui(true))
        {
            left = left.push(status);
        }
        if let Some((badge_label, restore_label)) = maximized_mode_labels(maximized) {
            left = left.push(focused_badge(badge_label));
            left = left.push(restore_button(restore_label));
        }
        left
    }

    pub(super) fn view_controls<'a>(
        &'a self,
        pane: pane_grid::Pane,
        total_panes: usize,
        is_maximized: bool,
        is_popout: bool,
        allow_native_popout: bool,
    ) -> Element<'a, Message> {
        let modal_btn_style = |modal: Modal| {
            let is_active = self.modal == Some(modal);
            move |theme: &Theme, status: button::Status| {
                style::controls::icon_button(theme, status, is_active)
            }
        };

        let treat_as_starter =
            matches!(&self.content, Content::Starter) || !self.content.initialized();

        let mut buttons = row![];

        let show_modal = |modal: Modal| Message::PaneEvent(pane, Event::ShowModal(modal));

        if !treat_as_starter && !matches!(self.content, Content::News(_)) {
            buttons = buttons.push(pane_control_button(
                UiIcon::Sliders,
                show_modal(Modal::Settings),
                "Settings",
                modal_btn_style(Modal::Settings),
            ));
        }
        if self.supports_indicator_modal() {
            buttons = buttons.push(pane_control_button(
                UiIcon::Activity,
                show_modal(Modal::Indicators),
                "Indicators",
                modal_btn_style(Modal::Indicators),
            ));
        }

        if total_panes > 1 {
            let (resize_icon, message, resize_tooltip) = pane_resize_control(is_maximized, pane);

            buttons = buttons.push(pane_control_button(
                resize_icon,
                message,
                resize_tooltip,
                move |theme, status| style::controls::icon_button(theme, status, is_maximized),
            ));
        }

        if is_popout && allow_native_popout {
            buttons = buttons.push(pane_control_button(
                UiIcon::Popout,
                Message::Merge(pane),
                "Merge",
                move |theme, status| style::controls::icon_button(theme, status, is_popout),
            ));
        } else if total_panes > 1 && allow_native_popout {
            buttons = buttons.push(pane_control_button(
                UiIcon::Popout,
                Message::Popout,
                "Pop out",
                move |theme, status| style::controls::icon_button(theme, status, is_popout),
            ));
        }

        if total_panes > 1 {
            buttons = buttons.push(pane_control_button(
                UiIcon::Close,
                Message::ClosePane(pane),
                "Close pane",
                |theme, status| style::controls::icon_button(theme, status, false),
            ));
        }

        buttons
            .spacing(style::spacing::XXS)
            .padding(padding::right(style::spacing::XS).left(style::spacing::XS))
            .align_y(Alignment::Center)
            .height(Length::Fixed(style::sizing::PANE_HEADER_HEIGHT))
            .into()
    }

    fn compose_stack_view<'a, F>(
        &'a self,
        base: Element<'a, Message>,
        pane: pane_grid::Pane,
        compact_controls: Option<Element<'a, Message>>,
        settings_modal: F,
        selected_tickers: Option<&'a [TickerInfo]>,
        tickers_table: &'a TickersTable,
        motion: MotionContext,
    ) -> Element<'a, Message>
    where
        F: FnOnce() -> Element<'a, Message>,
    {
        let base =
            widget::toast::Manager::new(base, &self.notifications, Alignment::End, move |msg| {
                Message::PaneEvent(pane, Event::DeleteNotification(msg))
            })
            .motion(motion)
            .into();

        let on_blur = Message::PaneEvent(pane, Event::HideModal);

        match &self.modal {
            Some(Modal::StreamModifier(modifier)) => stack_modal(
                base,
                modifier.view(self.stream_pair_kind()).map(move |message| {
                    Message::PaneEvent(pane, Event::StreamModifierChanged(message))
                }),
                Message::PaneEvent(pane, Event::HideModal),
                padding::right(12).left(48),
                Alignment::Start,
            ),
            Some(Modal::MiniTickersList(panel)) => {
                let tickers = if matches!(self.content, Content::TimeAndSales(Some(_))) {
                    self.streams
                        .ready_iter()
                        .map(|streams| streams.map(StreamKind::ticker_info).collect())
                } else {
                    selected_tickers.map(<[_]>::to_vec)
                };
                let mini_list =
                    panel
                        .view(tickers_table, tickers, self.stream_pair())
                        .map(move |msg| {
                            Message::PaneEvent(pane, Event::MiniTickersListInteraction(msg))
                        });

                let mut sources = column![mini_list].spacing(8);
                if let ResolvedStream::PartiallyReady {
                    ready, configured, ..
                } = &self.streams
                {
                    for ticker in configured.iter().map(PersistStreamKind::ticker) {
                        if !ready
                            .iter()
                            .any(|stream| stream.ticker_info().ticker == ticker)
                        {
                            sources = sources.push(
                                row![
                                    text(format!("{ticker} (unavailable)"))
                                        .width(iced::Length::Fill),
                                    button(text("Remove")).on_press(Message::PaneEvent(
                                        pane,
                                        Event::RemoveUnavailableTapeTicker(ticker)
                                    )),
                                ]
                                .spacing(8),
                            );
                        }
                    }
                }
                let content: Element<_> = container(sources)
                    .width(iced::Length::Fit.max(260))
                    .padding(16)
                    .style(style::chart_modal)
                    .into();

                stack_modal(
                    base,
                    content,
                    Message::PaneEvent(pane, Event::HideModal),
                    padding::left(12),
                    Alignment::Start,
                )
            }
            Some(Modal::GexLiquidityReference(panel)) => {
                let reference = match &self.content {
                    Content::Gex {
                        chart,
                        liquidity_reference,
                        ..
                    } => chart
                        .as_ref()
                        .and_then(GexChart::liquidity_reference)
                        .or(*liquidity_reference),
                    _ => None,
                };
                let mini_list = panel.view(tickers_table, None, reference).map(move |msg| {
                    Message::PaneEvent(pane, Event::MiniTickersListInteraction(msg))
                });
                let content = column![
                    text("Reference market").size(crate::style::text_size::SECTION),
                    text("Choose a market with the same GEX underlying.")
                        .size(crate::style::text_size::SMALL),
                    mini_list
                ]
                .spacing(8);
                stack_modal(
                    base,
                    container(content)
                        .width(iced::Length::Fit.max(280))
                        .padding(16)
                        .style(style::chart_modal),
                    on_blur,
                    padding::left(12),
                    Alignment::Start,
                )
            }
            Some(Modal::Settings) => stack_modal(
                base,
                settings_modal(),
                on_blur,
                padding::right(12).left(12),
                Alignment::End,
            ),
            Some(Modal::Indicators) => base,
            Some(Modal::Controls) => stack_modal(
                base,
                if let Some(controls) = compact_controls {
                    controls
                } else {
                    column![].into()
                },
                on_blur,
                padding::top(style::spacing::XXS)
                    .right(style::spacing::XS)
                    .left(style::spacing::SM),
                Alignment::End,
            ),
            None => base,
        }
    }
}

fn ticksize_modifier<'a>(
    id: pane_grid::Pane,
    price_step: PriceStep,
    min_ticksize: Option<exchange::unit::MinTicksize>,
    multiplier: TickMultiplier,
    modifier: Option<modal::stream::Modifier>,
    kind: ModifierKind,
    exchange: Option<exchange::adapter::Exchange>,
    auto_grouping: bool,
) -> Element<'a, Message> {
    let modifier_modal = Modal::StreamModifier(
        modal::stream::Modifier::new(kind)
            .with_ticksize_view(price_step, min_ticksize, multiplier, exchange)
            .with_auto_ticksize(auto_grouping),
    );

    let is_active = modifier.is_some_and(|m| {
        matches!(
            m.view_mode,
            modal::stream::ViewMode::TicksizeSelection { .. }
        )
    });

    let label = if auto_grouping {
        "Auto".to_string()
    } else {
        multiplier.to_string()
    };

    button(
        text(label)
            .align_y(Alignment::Center)
            .wrapping(iced::widget::text::Wrapping::None),
    )
    .style(move |theme, status| style::button::modifier(theme, status, is_active))
    .on_press(Message::PaneEvent(id, Event::ShowModal(modifier_modal)))
    .padding([2.0, 6.0])
    .height(widget::PANE_CONTROL_BTN_HEIGHT)
    .into()
}

fn basis_modifier<'a>(
    id: pane_grid::Pane,
    selected_basis: Basis,
    modifier: Option<modal::stream::Modifier>,
    kind: ModifierKind,
) -> Element<'a, Message> {
    let modifier_modal = Modal::StreamModifier(
        modal::stream::Modifier::new(kind).with_view_mode(modal::stream::ViewMode::BasisSelection),
    );

    let is_active =
        modifier.is_some_and(|m| m.view_mode == modal::stream::ViewMode::BasisSelection);

    button(
        text(selected_basis.to_string())
            .align_y(Alignment::Center)
            .wrapping(iced::widget::text::Wrapping::None),
    )
    .style(move |theme, status| style::button::modifier(theme, status, is_active))
    .on_press(Message::PaneEvent(id, Event::ShowModal(modifier_modal)))
    .padding([2.0, 6.0])
    .height(widget::PANE_CONTROL_BTN_HEIGHT)
    .into()
}

/// Determines whether the popout button should be shown in pane controls.
///
/// Returns `false` when native popout is not allowed (e.g., `SingleWindowEmbedded`)
/// to avoid showing a button that would be blocked at runtime.
#[cfg(test)]
pub(super) fn should_show_popout_button(
    total_panes: usize,
    is_popout: bool,
    allow_native_popout: bool,
) -> bool {
    if is_popout {
        // Merge button only shown for real native popout windows
        allow_native_popout
    } else {
        // Pop out button only shown when there are multiple panes AND native popout is allowed
        total_panes > 1 && allow_native_popout
    }
}

pub(super) fn estimate_header_text_width(label: &str, font_size: f32) -> f32 {
    label.chars().count() as f32 * font_size * 0.6 + 4.0
}

pub(super) fn independent_badge_width() -> f32 {
    estimate_header_text_width(INDEPENDENT_BADGE_LABEL, style::text_size::SMALL) + 16.0
}

pub(super) fn independent_badge<'a>() -> Element<'a, Message> {
    let badge = container(
        text(INDEPENDENT_BADGE_LABEL)
            .size(style::text_size::SMALL)
            .wrapping(iced::widget::text::Wrapping::None),
    )
    .padding([style::spacing::XXS, style::spacing::SM])
    .style(|theme: &Theme| style::controls::badge(theme, style::controls::BadgeTone::Neutral));

    crate::widget::tooltip::SmartTooltip::new(
        badge,
        container(text(INDEPENDENT_BADGE_TOOLTIP))
            .style(style::tooltip)
            .padding(8),
        tooltip::Position::Bottom,
    )
    .delay(widget::DEFAULT_TOOLTIP_DELAY)
    .into()
}

pub(super) fn expanded_controls_width(action_count: usize) -> f32 {
    if action_count == 0 {
        0.0
    } else {
        action_count as f32 * 22.0
            + (action_count.saturating_sub(1)) as f32 * style::spacing::XXS
            + style::spacing::XS * 2.0
    }
}

pub(super) fn should_expand_pane_actions(
    available_width: f32,
    left_required_width: f32,
    action_count: usize,
    controls_modal_open: bool,
) -> bool {
    if action_count <= 1 {
        return true;
    }
    if controls_modal_open {
        return false;
    }
    available_width >= left_required_width + 8.0 + expanded_controls_width(action_count)
}

const FOCUSED_BADGE_LABEL: &str = "Focused";
const RESTORE_ACTION_LABEL: &str = "Restore";
const INDEPENDENT_BADGE_LABEL: &str = "Independent";
const INDEPENDENT_BADGE_TOOLTIP: &str =
    "Independent market: does not follow workspace market changes";
const STALE_BADGE_LABEL: &str = "! Stale";
const RECONNECT_BADGE_LABEL: &str = "Reconnecting";

#[derive(Clone, Copy)]
enum StatusBadgeKind {
    Info,
    Warning,
}

pub(super) fn maximized_mode_labels(maximized: bool) -> Option<(&'static str, &'static str)> {
    maximized.then_some((FOCUSED_BADGE_LABEL, RESTORE_ACTION_LABEL))
}

pub(super) fn status_badge_label(status: &Status) -> Option<&'static str> {
    match status {
        Status::Loading {
            source: LoadingSource::Reconnect,
            ..
        } => Some(RECONNECT_BADGE_LABEL),
        Status::Stale(_) => Some(STALE_BADGE_LABEL),
        _ => None,
    }
}

fn pane_control_button_element<'a>(
    icon: UiIcon,
    message: Message,
    style_fn: impl Fn(&Theme, button::Status) -> button::Style + 'static,
) -> Element<'a, Message> {
    let content = container(style::icons::ui_icon(icon, 14))
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(Alignment::Center)
        .align_y(Alignment::Center);

    button(content)
        .on_press(message)
        .style(style_fn)
        .padding(0)
        .width(22.0)
        .height(22.0)
        .into()
}

fn pane_control_button<'a>(
    icon: UiIcon,
    message: Message,
    tooltip_label: &'static str,
    style_fn: impl Fn(&Theme, button::Status) -> button::Style + 'static,
) -> Element<'a, Message> {
    let btn = pane_control_button_element(icon, message, style_fn);
    widget::tooltip_with_delay(
        btn,
        Some(tooltip_label),
        tooltip::Position::Bottom,
        widget::DEFAULT_TOOLTIP_DELAY,
    )
}

pub(super) fn compact_more_button<'a>(
    id: pane_grid::Pane,
    is_active: bool,
    menu_open: bool,
) -> Element<'a, Message> {
    let btn = pane_control_button_element(
        UiIcon::MoreHorizontal,
        Message::PaneEvent(id, Event::ShowModal(Modal::Controls)),
        move |theme, status| style::controls::icon_button(theme, status, is_active),
    );
    widget::tooltip_suppressed(
        btn,
        Some("Pane controls"),
        tooltip::Position::Bottom,
        widget::DEFAULT_TOOLTIP_DELAY,
        menu_open,
    )
}

pub(super) fn pane_header_divider(theme: &Theme) -> iced::widget::rule::Style {
    let tokens = style::UiTokens::from_theme(theme);

    iced::widget::rule::Style {
        color: tokens.divider,
        radius: iced::border::Radius::default(),
        fill_mode: iced::widget::rule::FillMode::Full,
        snap: true,
    }
}

pub(super) fn pane_header_hairline<'a>() -> Element<'a, Message> {
    container(rule::horizontal(1.0).style(pane_header_divider))
        .width(Length::Fill)
        .height(Length::Fill)
        .align_y(Alignment::End)
        .into()
}

pub(super) fn pane_resize_control(
    is_maximized: bool,
    pane: pane_grid::Pane,
) -> (UiIcon, Message, &'static str) {
    if is_maximized {
        (UiIcon::Minimize, Message::Restore, RESTORE_ACTION_LABEL)
    } else {
        (UiIcon::Maximize, Message::MaximizePane(pane), "Maximize")
    }
}

fn focused_badge<'a>(label: &'a str) -> Element<'a, Message> {
    container(text(label).size(style::text_size::SMALL))
        .padding([style::spacing::XXS, style::spacing::SM])
        .style(|theme: &Theme| {
            let tokens = style::UiTokens::from_theme(theme);

            container::Style {
                text_color: Some(tokens.accent),
                background: Some(tokens.accent_subtle.into()),
                border: iced::Border {
                    radius: style::radius::LG.into(),
                    width: 1.0,
                    color: tokens.accent,
                },
                ..Default::default()
            }
        })
        .into()
}

fn restore_button<'a>(label: &'a str) -> Element<'a, Message> {
    button(
        row![
            style::icons::ui_icon(UiIcon::Minimize, 12),
            text(label).size(style::text_size::SMALL),
        ]
        .spacing(style::spacing::XS)
        .align_y(Alignment::Center),
    )
    .on_press(Message::Restore)
    .style(|theme: &Theme, status| {
        let tokens = style::UiTokens::from_theme(theme);

        let (text_color, border_color, background) = match status {
            button::Status::Disabled => (tokens.text_disabled, tokens.border_subtle, None),
            button::Status::Hovered => (
                tokens.accent_hover,
                tokens.accent_hover,
                Some(tokens.selection_bg),
            ),
            button::Status::Pressed => (
                tokens.text_on_accent,
                tokens.accent_pressed,
                Some(tokens.accent_pressed),
            ),
            button::Status::Active => (tokens.accent, tokens.accent, Some(tokens.accent_subtle)),
        };

        button::Style {
            text_color,
            background: background.map(|color| color.into()),
            border: iced::Border {
                radius: style::radius::LG.into(),
                width: 1.0,
                color: border_color,
            },
            ..Default::default()
        }
    })
    .padding([0.0, style::spacing::SM])
    .height(widget::PANE_CONTROL_BTN_HEIGHT)
    .into()
}

fn status_badge<'a>(label: &'a str, kind: StatusBadgeKind) -> Element<'a, Message> {
    container(text(label).size(style::text_size::SMALL))
        .padding([style::spacing::XXS, style::spacing::SM])
        .style(move |theme: &Theme| {
            let tokens = style::UiTokens::from_theme(theme);
            let (text_color, border_color, background) = match kind {
                StatusBadgeKind::Info => (tokens.accent, tokens.accent, tokens.accent_subtle),
                StatusBadgeKind::Warning => {
                    (tokens.highlight, tokens.highlight, tokens.highlight_subtle)
                }
            };

            container::Style {
                text_color: Some(text_color),
                background: Some(background.into()),
                border: iced::Border {
                    radius: style::radius::LG.into(),
                    width: 1.0,
                    color: border_color,
                },
                ..Default::default()
            }
        })
        .into()
}
