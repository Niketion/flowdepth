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
    style::{self, Icon, icon_text, icons::UiIcon},
    widget::{self, button_with_tooltip, chart::heatmap::HeatmapShader, link_group_button},
    window::{self, Window},
};
use data::{
    UserTimezone,
    chart::{
        Basis, KlineChartKind,
        indicator::{HeatmapIndicator, KlineIndicator},
    },
    layout::pane::{ContentKind, LinkGroup},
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

impl State {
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
    ) -> pane_grid::Content<'a, Message, Theme, Renderer> {
        let mut top_left_buttons = self.view_title_left(id);
        let modifier = self.view_active_stream_modifier();
        let is_popout = window != main_window.id;

        let compact_controls =
            self.view_compact_controls(id, panes, maximized, is_popout, allow_native_popout);

        let (body, modifiers) =
            self.view_body(id, timezone, tickers_table, compact_controls, modifier);
        if let Some(modifiers) = modifiers {
            top_left_buttons = top_left_buttons.push(modifiers);
        }
        if let Some(status) = self.view_status_indicator() {
            top_left_buttons = top_left_buttons.push(status);
        }
        if let Some((badge_label, restore_label)) = maximized_mode_labels(maximized) {
            top_left_buttons = top_left_buttons.push(focused_badge(badge_label));
            top_left_buttons = top_left_buttons.push(restore_button(restore_label));
        }

        let content = pane_grid::Content::new(body)
            .style(move |theme| style::pane_background(theme, is_focused));

        self.view_title_bar(
            content,
            id,
            panes,
            maximized,
            is_popout,
            allow_native_popout,
            top_left_buttons,
        )
    }

    pub(super) fn pane_component_title(&self) -> Option<&'static str> {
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

        if matches!(self.content, Content::News(_)) {
            // The News Tracker header has no ticker pill.
        } else if let Some(kind) = self.stream_pair_kind() {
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

            let content = text(label)
                .size(style::text_size::TABLE_LABEL)
                .font(style::UI_FONT_MEDIUM)
                .align_y(Alignment::Center)
                .line_height(1.4);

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
        } else if !self.has_stream() {
            let content = text("Choose a ticker")
                .size(style::text_size::TABLE_LABEL)
                .font(style::UI_FONT_MEDIUM)
                .align_y(Alignment::Center)
                .line_height(1.4);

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
        if self.modal == Some(Modal::Controls) {
            Some(
                container(self.view_controls(id, panes, maximized, is_popout, allow_native_popout))
                    .style(style::chart_modal)
                    .into(),
            )
        } else {
            None
        }
    }

    fn view_uninitialized<'a>(&'a self, kind: ContentKind) -> Element<'a, Message> {
        match &self.streams {
            ResolvedStream::Waiting { streams, .. } if !streams.is_empty() => {
                center(text("Waiting for metadata…").size(crate::style::text_size::TITLE)).into()
            }
            ResolvedStream::Ready(streams) if !streams.is_empty() => center(
                text("Waiting for pane initialization...").size(crate::style::text_size::TITLE),
            )
            .into(),
            ResolvedStream::Blocked {
                streams, reason, ..
            } => {
                let blocked_exchanges = streams
                    .iter()
                    .map(|s| s.exchange())
                    .collect::<std::collections::BTreeSet<_>>();

                center(
                    column![
                        text(format!(
                            "Couldn't resolve streams for {}",
                            blocked_exchanges
                                .iter()
                                .map(|v| v.to_string())
                                .collect::<Vec<_>>()
                                .join(", ")
                        ))
                        .size(crate::style::text_size::SECTION),
                        text((if reason.is_empty() { "" } else { reason }).to_string())
                            .size(crate::style::text_size::BODY),
                    ]
                    .spacing(8)
                    .align_x(Alignment::Center),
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
        modifier: Option<modal::stream::Modifier>,
    ) -> (Element<'a, Message>, Option<Element<'a, Message>>) {
        match &self.content {
            Content::News(news) => (
                news.view()
                    .map(move |message| Message::PaneEvent(id, Event::NewsInteraction(message))),
                None,
            ),
            Content::Starter => self.view_body_starter(id, compact_controls, tickers_table),
            Content::Comparison(chart) => self.view_body_comparison(
                id,
                timezone,
                tickers_table,
                compact_controls,
                modifier,
                chart,
            ),
            Content::Gex {
                chart, unsupported, ..
            } => self.view_body_gex(id, tickers_table, compact_controls, chart, *unsupported),
            Content::TimeAndSales(panel) => {
                self.view_body_time_and_sales(id, timezone, tickers_table, compact_controls, panel)
            }
            Content::Ladder(panel) => self.view_body_ladder(
                id,
                timezone,
                tickers_table,
                compact_controls,
                modifier,
                panel,
            ),
            Content::Heatmap {
                chart, indicators, ..
            } => self.view_body_heatmap(
                id,
                timezone,
                tickers_table,
                compact_controls,
                modifier,
                chart,
                indicators,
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
                modifier,
                chart,
                indicators,
                chart_kind,
            ),
            Content::ShaderHeatmap { chart, .. } => self.view_body_shader_heatmap(
                id,
                timezone,
                tickers_table,
                compact_controls,
                modifier,
                chart,
            ),
        }
    }

    fn view_body_starter<'a>(
        &'a self,
        id: pane_grid::Pane,
        compact_controls: Option<Element<'a, Message>>,
        tickers_table: &'a TickersTable,
    ) -> (Element<'a, Message>, Option<Element<'a, Message>>) {
        let base: Element<_> = widget::toast::Manager::new(
            responsive(move |size| -> Element<'a, Message> {
                center(
                    column![
                        text("Choose a view to get started").size(crate::style::text_size::TITLE),
                        container(widget::add_view::selector(
                            if size.width < 420.0 { 1 } else { 2 },
                            move |kind| Message::PaneEvent(id, Event::ContentSelected(kind)),
                        ))
                        .width(Length::Fixed(size.width.min(620.0)))
                    ]
                    .align_x(Alignment::Center)
                    .spacing(12),
                )
                .into()
            }),
            &self.notifications,
            Alignment::End,
            move |msg| Message::PaneEvent(id, Event::DeleteNotification(msg)),
        )
        .into();

        (
            self.compose_stack_view(
                base,
                id,
                compact_controls,
                || column![].into(),
                None,
                tickers_table,
            ),
            None,
        )
    }

    fn view_body_comparison<'a>(
        &'a self,
        id: pane_grid::Pane,
        timezone: UserTimezone,
        tickers_table: &'a TickersTable,
        compact_controls: Option<Element<'a, Message>>,
        modifier: Option<modal::stream::Modifier>,
        chart: &'a Option<ComparisonChart>,
    ) -> (Element<'a, Message>, Option<Element<'a, Message>>) {
        if let Some(c) = chart {
            let selected_basis = Basis::Time(c.timeframe);
            let kind = ModifierKind::Comparison(selected_basis);

            let modifiers = row![basis_modifier(id, selected_basis, modifier, kind),].spacing(4);

            let base = c.view(timezone).map(move |message| {
                Message::PaneEvent(id, Event::ComparisonChartInteraction(message))
            });

            let settings_modal = || comparison_cfg_view(id, c);

            (
                self.compose_stack_view(
                    base,
                    id,
                    compact_controls,
                    settings_modal,
                    Some(c.selected_tickers()),
                    tickers_table,
                ),
                Some(modifiers.into()),
            )
        } else {
            let base = self.view_uninitialized(ContentKind::ComparisonChart);
            (
                self.compose_stack_view(
                    base,
                    id,
                    compact_controls,
                    || column![].into(),
                    None,
                    tickers_table,
                ),
                None,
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
    ) -> (Element<'a, Message>, Option<Element<'a, Message>>) {
        if unsupported {
            let base = center(text(
                "GEX data is currently available for BTC, ETH, SOL, XAUT via GLD, and NQ/NAS100 via NDX.",
            ))
            .into();
            (
                self.compose_stack_view(
                    base,
                    id,
                    compact_controls,
                    || column![].into(),
                    None,
                    tickers_table,
                ),
                None,
            )
        } else if let Some(chart) = chart {
            let base = chart
                .view()
                .map(move |message| Message::PaneEvent(id, Event::GexChartInteraction(message)));
            let settings_modal = || gex_cfg_view(*chart.config(), id);
            (
                self.compose_stack_view(
                    base,
                    id,
                    compact_controls,
                    settings_modal,
                    None,
                    tickers_table,
                ),
                None,
            )
        } else {
            let base = self.view_uninitialized(ContentKind::GexChart);
            (
                self.compose_stack_view(
                    base,
                    id,
                    compact_controls,
                    || column![].into(),
                    None,
                    tickers_table,
                ),
                None,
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
    ) -> (Element<'a, Message>, Option<Element<'a, Message>>) {
        if let Some(panel) = panel {
            let base = panel::view(panel, timezone)
                .map(move |message| Message::PaneEvent(id, Event::PanelInteraction(message)));

            let settings_modal = || modal::pane::settings::timesales_cfg_view(panel.config, id);

            (
                self.compose_stack_view(
                    base,
                    id,
                    compact_controls,
                    settings_modal,
                    None,
                    tickers_table,
                ),
                None,
            )
        } else {
            let base = self.view_uninitialized(ContentKind::TimeAndSales);
            (
                self.compose_stack_view(
                    base,
                    id,
                    compact_controls,
                    || column![].into(),
                    None,
                    tickers_table,
                ),
                None,
            )
        }
    }

    fn view_body_ladder<'a>(
        &'a self,
        id: pane_grid::Pane,
        timezone: UserTimezone,
        tickers_table: &'a TickersTable,
        compact_controls: Option<Element<'a, Message>>,
        modifier: Option<modal::stream::Modifier>,
        panel: &'a Option<Ladder>,
    ) -> (Element<'a, Message>, Option<Element<'a, Message>>) {
        if let Some(panel) = panel {
            let basis = self
                .settings
                .selected_basis
                .unwrap_or(Basis::default_heatmap_time(self.stream_pair()));
            let tick_multiply = self.settings.tick_multiply.unwrap_or(TickMultiplier(1));

            let stream_pair = self.stream_pair();

            let price_step = panel.tick_size();

            let exchange = stream_pair.map(|ti| ti.ticker.exchange);
            let min_ticksize = stream_pair.map(|ti| ti.min_ticksize);

            let modifiers = ticksize_modifier(
                id,
                price_step,
                min_ticksize,
                tick_multiply,
                modifier,
                ModifierKind::Orderbook(basis, tick_multiply),
                exchange,
            );

            let base = panel::view(panel, timezone)
                .map(move |message| Message::PaneEvent(id, Event::PanelInteraction(message)));

            let settings_modal = || modal::pane::settings::ladder_cfg_view(panel.config, id);

            (
                self.compose_stack_view(
                    base,
                    id,
                    compact_controls,
                    settings_modal,
                    None,
                    tickers_table,
                ),
                Some(modifiers),
            )
        } else {
            let base = self.view_uninitialized(ContentKind::Ladder);
            (
                self.compose_stack_view(
                    base,
                    id,
                    compact_controls,
                    || column![].into(),
                    None,
                    tickers_table,
                ),
                None,
            )
        }
    }

    fn view_body_heatmap<'a>(
        &'a self,
        id: pane_grid::Pane,
        timezone: UserTimezone,
        tickers_table: &'a TickersTable,
        compact_controls: Option<Element<'a, Message>>,
        modifier: Option<modal::stream::Modifier>,
        chart: &'a Option<Box<HeatmapChart>>,
        indicators: &'a [HeatmapIndicator],
    ) -> (Element<'a, Message>, Option<Element<'a, Message>>) {
        if let Some(chart) = chart {
            let ticker_info = self.stream_pair();
            let exchange = ticker_info.as_ref().map(|info| info.ticker.exchange);

            let basis = self
                .settings
                .selected_basis
                .unwrap_or(Basis::default_heatmap_time(ticker_info));
            let tick_multiply = self.settings.tick_multiply.unwrap_or(TickMultiplier(5));

            let kind = ModifierKind::Heatmap(basis, tick_multiply);
            let price_step = chart.tick_size();
            let min_ticksize = ticker_info.map(|ti| ti.min_ticksize);

            let modifiers = row![
                basis_modifier(id, basis, modifier, kind),
                ticksize_modifier(
                    id,
                    price_step,
                    min_ticksize,
                    tick_multiply,
                    modifier,
                    kind,
                    exchange
                ),
            ]
            .spacing(style::spacing::XS);

            let base = chart::view(chart.as_ref(), indicators, timezone)
                .map(move |message| Message::PaneEvent(id, Event::ChartInteraction(message)));
            let settings_modal = || {
                heatmap_cfg_view(
                    chart.visual_config(),
                    id,
                    chart.study_configurator(),
                    &chart.studies,
                    basis,
                )
            };

            (
                self.compose_stack_view(
                    base,
                    id,
                    compact_controls,
                    settings_modal,
                    None,
                    tickers_table,
                ),
                Some(modifiers.into()),
            )
        } else {
            let base = self.view_uninitialized(ContentKind::HeatmapChart);
            (
                self.compose_stack_view(
                    base,
                    id,
                    compact_controls,
                    || column![].into(),
                    None,
                    tickers_table,
                ),
                None,
            )
        }
    }

    fn view_body_kline<'a>(
        &'a self,
        id: pane_grid::Pane,
        timezone: UserTimezone,
        tickers_table: &'a TickersTable,
        compact_controls: Option<Element<'a, Message>>,
        modifier: Option<modal::stream::Modifier>,
        chart: &'a Option<Box<KlineChart>>,
        indicators: &'a [KlineIndicator],
        chart_kind: &'a KlineChartKind,
    ) -> (Element<'a, Message>, Option<Element<'a, Message>>) {
        if let Some(chart) = chart {
            let modifiers: Element<'a, Message> = match chart_kind {
                data::chart::KlineChartKind::Footprint { .. } => {
                    let basis = chart.basis();
                    let tick_multiply = self.settings.tick_multiply.unwrap_or(TickMultiplier(10));

                    let kind = ModifierKind::Footprint(basis, tick_multiply);
                    let stream_pair = self.stream_pair();
                    let price_step = chart.tick_size();

                    let exchange = stream_pair.as_ref().map(|info| info.ticker.exchange);
                    let min_ticksize = stream_pair.map(|ti| ti.min_ticksize);

                    row![
                        basis_modifier(id, basis, modifier, kind),
                        ticksize_modifier(
                            id,
                            price_step,
                            min_ticksize,
                            tick_multiply,
                            modifier,
                            kind,
                            exchange
                        ),
                    ]
                    .spacing(4)
                    .into()
                }
                data::chart::KlineChartKind::Candles => {
                    let selected_basis = chart.basis();
                    let kind = ModifierKind::Candlestick(selected_basis);

                    row![basis_modifier(id, selected_basis, modifier, kind),]
                        .spacing(4)
                        .into()
                }
            };

            let base = chart::view(chart.as_ref(), indicators, timezone)
                .map(move |message| Message::PaneEvent(id, Event::ChartInteraction(message)));
            let settings_modal = || {
                kline_cfg_view(
                    chart.study_configurator(),
                    chart.visual_config(),
                    chart_kind,
                    id,
                    chart.basis(),
                )
            };

            (
                self.compose_stack_view(
                    base,
                    id,
                    compact_controls,
                    settings_modal,
                    None,
                    tickers_table,
                ),
                Some(modifiers),
            )
        } else {
            let content_kind = match chart_kind {
                data::chart::KlineChartKind::Candles => ContentKind::CandlestickChart,
                data::chart::KlineChartKind::Footprint { .. } => ContentKind::FootprintChart,
            };
            let base = self.view_uninitialized(content_kind);
            (
                self.compose_stack_view(
                    base,
                    id,
                    compact_controls,
                    || column![].into(),
                    None,
                    tickers_table,
                ),
                None,
            )
        }
    }

    fn view_body_shader_heatmap<'a>(
        &'a self,
        id: pane_grid::Pane,
        timezone: UserTimezone,
        tickers_table: &'a TickersTable,
        compact_controls: Option<Element<'a, Message>>,
        modifier: Option<modal::stream::Modifier>,
        chart: &'a Option<Box<HeatmapShader>>,
    ) -> (Element<'a, Message>, Option<Element<'a, Message>>) {
        if let Some(chart) = chart {
            let base = HeatmapShader::view(chart, timezone).map(move |message| {
                Message::PaneEvent(id, Event::HeatmapShaderInteraction(message))
            });

            let ticker_info = self.stream_pair();
            let exchange = ticker_info.as_ref().map(|info| info.ticker.exchange);

            let basis = self
                .settings
                .selected_basis
                .unwrap_or(Basis::default_heatmap_time(ticker_info));
            let tick_multiply = self.settings.tick_multiply.unwrap_or(TickMultiplier(5));

            let kind = ModifierKind::Heatmap(basis, tick_multiply);

            let price_step = chart.tick_size();
            let min_ticksize = ticker_info.map(|ti| ti.min_ticksize);

            let settings_modal = || {
                heatmap_shader_cfg_view(
                    chart.visual_config(),
                    id,
                    chart.study_configurator(),
                    &chart.studies,
                    basis,
                )
            };

            let modifiers = row![
                basis_modifier(id, basis, modifier, kind),
                ticksize_modifier(
                    id,
                    price_step,
                    min_ticksize,
                    tick_multiply,
                    modifier,
                    kind,
                    exchange
                ),
            ]
            .spacing(style::spacing::XS);

            (
                self.compose_stack_view(
                    base,
                    id,
                    compact_controls,
                    settings_modal,
                    None,
                    tickers_table,
                ),
                Some(modifiers.into()),
            )
        } else {
            let base = self.view_uninitialized(ContentKind::HeatmapChart);
            (
                self.compose_stack_view(
                    base,
                    id,
                    compact_controls,
                    || column![].into(),
                    None,
                    tickers_table,
                ),
                None,
            )
        }
    }

    pub(super) fn view_status_indicator<'a>(&'a self) -> Option<Element<'a, Message>> {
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
                            widget::loading_spinner(),
                            status_badge(label, StatusBadgeKind::Info),
                        ]
                        .spacing(style::spacing::XS)
                        .align_y(Alignment::Center)
                        .into()
                    } else {
                        widget::loading_spinner()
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

    fn view_top_right_controls<'a>(
        &'a self,
        id: pane_grid::Pane,
        panes: usize,
        maximized: bool,
        is_popout: bool,
        allow_native_popout: bool,
    ) -> Element<'a, Message> {
        if panes > 1 && !maximized {
            return self.view_compact_pane_controls(id);
        }

        responsive(move |size| -> Element<'a, Message> {
            let controls: Element<'a, Message> =
                if size.width >= FULL_CONTROLS_MIN_WIDTH && self.modal != Some(Modal::Controls) {
                    self.view_controls(id, panes, maximized, is_popout, allow_native_popout)
                } else {
                    self.view_compact_pane_controls(id)
                };

            container(controls)
                .width(Length::Fill)
                .height(Length::Fixed(style::sizing::PANE_HEADER_HEIGHT))
                .align_x(Alignment::End)
                .align_y(Alignment::Center)
                .into()
        })
        .width(Length::Fill)
        .height(Length::Fixed(style::sizing::PANE_HEADER_HEIGHT))
        .into()
    }

    fn view_compact_pane_controls<'a>(&'a self, id: pane_grid::Pane) -> Element<'a, Message> {
        let more_active =
            self.modal == Some(Modal::Controls) || self.modal == Some(Modal::Settings);
        let mut controls = row![]
            .spacing(style::spacing::XXS)
            .align_y(Alignment::Center);

        if !matches!(self.content, Content::Starter) && !matches!(self.content, Content::News(_)) {
            controls = controls.push(link_group_button(id, self.link_group, |id| {
                Message::PaneEvent(id, Event::ShowModal(Modal::LinkGroup))
            }));
        }
        controls = controls.push(compact_more_button(id, more_active));

        container(controls)
            .align_y(Alignment::Center)
            .padding(style::spacing::XS)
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
        top_left_buttons: Row<'a, Message>,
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

        let right_controls =
            self.view_top_right_controls(id, panes, maximized, is_popout, allow_native_popout);
        let header = row![
            container(
                top_left_buttons
                    .align_y(Alignment::Center)
                    .spacing(style::spacing::XS)
            )
            .width(Length::Fill)
            .height(Length::Fixed(style::sizing::PANE_HEADER_HEIGHT))
            .align_y(Alignment::Center)
            .padding(padding::left(style::spacing::SM).right(style::spacing::XS))
            .clip(true),
            right_controls
        ]
        .width(Length::Fill)
        .height(Length::Fixed(style::sizing::PANE_HEADER_HEIGHT))
        .align_y(Alignment::Center);

        let title_bar = pane_grid::TitleBar::new(
            container(iced::widget::stack![header, pane_header_hairline()])
                .width(Length::Fill)
                .height(Length::Fixed(style::sizing::PANE_HEADER_HEIGHT)),
        )
        .padding([0.0, 0.0])
        .style(style::pane_title_bar);

        content.title_bar(title_bar)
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

        if !matches!(self.content, Content::Starter) && !matches!(self.content, Content::News(_)) {
            buttons = buttons.push(link_group_button(pane, self.link_group, |id| {
                Message::PaneEvent(id, Event::ShowModal(Modal::LinkGroup))
            }));
        }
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
    ) -> Element<'a, Message>
    where
        F: FnOnce() -> Element<'a, Message>,
    {
        let base =
            widget::toast::Manager::new(base, &self.notifications, Alignment::End, move |msg| {
                Message::PaneEvent(pane, Event::DeleteNotification(msg))
            })
            .into();

        let on_blur = Message::PaneEvent(pane, Event::HideModal);

        match &self.modal {
            Some(Modal::LinkGroup) => {
                let content = link_group_modal(pane, self.link_group);

                stack_modal(
                    base,
                    content,
                    on_blur,
                    padding::right(12).left(4),
                    Alignment::Start,
                )
            }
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
                padding::left(12),
                Alignment::End,
            ),
            None => base,
        }
    }
}

fn link_group_modal<'a>(
    pane: pane_grid::Pane,
    selected_group: Option<LinkGroup>,
) -> Element<'a, Message> {
    let mut grid = column![].spacing(style::spacing::XS);
    let rows = LinkGroup::ALL.chunks(3);

    for row_groups in rows {
        let mut button_row = row![].spacing(style::spacing::XS);

        for &group in row_groups {
            let is_selected = selected_group == Some(group);
            let btn_content: Element<'a, Message> = if is_selected {
                row![
                    icon_text(Icon::Checkmark, 10),
                    style::mono_text(group.to_string()),
                ]
                .spacing(style::spacing::XXS)
                .align_y(Alignment::Center)
                .into()
            } else {
                style::mono_text(group.to_string())
                    .align_x(Alignment::Center)
                    .into()
            };

            let btn = if is_selected {
                button_with_tooltip(
                    btn_content,
                    Message::SwitchLinkGroup(pane, None),
                    Some("Unlink"),
                    tooltip::Position::Bottom,
                    move |theme, status| style::button::menu_body(theme, status, true),
                )
            } else {
                button(btn_content)
                    .on_press(Message::SwitchLinkGroup(pane, Some(group)))
                    .style(move |theme, status| style::button::menu_body(theme, status, false))
                    .into()
            };

            button_row = button_row.push(btn);
        }

        grid = grid.push(button_row);
    }

    let independent_selected = selected_group.is_none();
    let independent_btn = button(
        row![
            icon_text(
                if independent_selected {
                    Icon::Checkmark
                } else {
                    Icon::Link
                },
                10,
            ),
            text("Independent (Unlinked)").size(style::text_size::SMALL),
        ]
        .spacing(style::spacing::XS)
        .align_y(Alignment::Center),
    )
    .on_press(Message::SwitchLinkGroup(pane, None))
    .style(move |theme, status| style::button::menu_body(theme, status, independent_selected))
    .width(Length::Fill);

    container(
        column![
            text("Link group").size(style::text_size::SECTION),
            grid,
            independent_btn,
        ]
        .spacing(style::spacing::SM),
    )
    .width(Length::Fit.max(240))
    .padding(style::spacing::LG)
    .style(style::chart_modal)
    .into()
}

fn ticksize_modifier<'a>(
    id: pane_grid::Pane,
    price_step: PriceStep,
    min_ticksize: Option<exchange::unit::MinTicksize>,
    multiplier: TickMultiplier,
    modifier: Option<modal::stream::Modifier>,
    kind: ModifierKind,
    exchange: Option<exchange::adapter::Exchange>,
) -> Element<'a, Message> {
    let modifier_modal =
        Modal::StreamModifier(modal::stream::Modifier::new(kind).with_ticksize_view(
            price_step,
            min_ticksize,
            multiplier,
            exchange,
        ));

    let is_active = modifier.is_some_and(|m| {
        matches!(
            m.view_mode,
            modal::stream::ViewMode::TicksizeSelection { .. }
        )
    });

    button(text(multiplier.to_string()).align_y(Alignment::Center))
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

    button(text(selected_basis.to_string()).align_y(Alignment::Center))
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

const FULL_CONTROLS_MIN_WIDTH: f32 = 170.0;
const FOCUSED_BADGE_LABEL: &str = "Focused";
const RESTORE_ACTION_LABEL: &str = "Restore";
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

fn pane_control_button<'a>(
    icon: UiIcon,
    message: Message,
    tooltip_label: &'static str,
    style_fn: impl Fn(&Theme, button::Status) -> button::Style + 'static,
) -> Element<'a, Message> {
    let content = container(style::icons::ui_icon(icon, 14))
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(Alignment::Center)
        .align_y(Alignment::Center);

    let btn = button(content)
        .on_press(message)
        .style(style_fn)
        .padding(0)
        .width(22.0)
        .height(22.0);

    widget::tooltip(btn, Some(tooltip_label), tooltip::Position::Bottom)
}

pub(super) fn compact_more_button<'a>(
    id: pane_grid::Pane,
    is_active: bool,
) -> Element<'a, Message> {
    pane_control_button(
        UiIcon::MoreHorizontal,
        Message::PaneEvent(id, Event::ShowModal(Modal::Controls)),
        "Pane controls",
        move |theme, status| style::controls::icon_button(theme, status, is_active),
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
