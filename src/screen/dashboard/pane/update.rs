use crate::{
    chart::{self, gex::GexChart},
    connector::ResolvedStream,
    modal::{
        self,
        pane::{Modal, mini_tickers_list::MiniPanel},
    },
    screen::dashboard::panel,
    widget::chart::heatmap::HeatmapShader,
};
use data::{
    chart::{Basis, indicator::UiIndicator},
    layout::pane::{ContentKind, MarketSource, Settings, VisualConfig},
    stream::PersistStreamKind,
};
use exchange::{
    TickMultiplier, TickerInfo,
    adapter::{StreamKind, StreamTicksize},
};
use std::time::Instant;

use super::{Content, Effect, Event, GexChartAsset, GexLiquidityReferenceSource, State, Status};

impl State {
    pub fn update(&mut self, msg: Event) -> Option<Effect> {
        match msg {
            Event::ShowModal(requested_modal) => self.show_modal_with_focus(requested_modal),
            Event::HideModal => {
                self.modal = None;
                None
            }
            Event::NewsInteraction(message) => self.handle_news_interaction(message),
            Event::ContentSelected(kind) => self.handle_content_selected(kind),
            Event::ChartInteraction(msg) => self.handle_chart_interaction(msg),
            Event::GexChartInteraction(message) => self.handle_gex_chart_interaction(message),
            Event::GexAssetSelected(asset) => self.handle_gex_asset_selected(asset),
            Event::PanelInteraction(msg) => {
                self.handle_panel_interaction(msg);
                None
            }
            Event::IndicatorMenu(action) => self.handle_indicator_menu(action),
            Event::ToggleIndicator(indicator) => self.handle_toggle_indicator(indicator),
            Event::DeleteNotification(idx) => {
                self.handle_delete_notification(idx);
                None
            }
            Event::ClusterKindSelected(kind) => {
                self.handle_cluster_kind_selected(kind);
                None
            }
            Event::ClusterScalingSelected(scaling) => {
                self.handle_cluster_scaling_selected(scaling);
                None
            }
            Event::StudyConfigurator(study_msg) => {
                self.handle_study_configurator(study_msg);
                None
            }
            Event::StreamModifierChanged(message) => self.handle_stream_modifier_changed(message),
            Event::ComparisonChartInteraction(message) => {
                self.handle_comparison_chart_interaction(message)
            }
            Event::HeatmapShaderInteraction(message) => {
                self.handle_heatmap_shader_interaction(message);
                None
            }
            Event::RemoveUnavailableTapeTicker(ticker) => self.remove_tape_ticker(ticker),
            Event::MiniTickersListInteraction(message) => {
                self.handle_mini_tickers_list_interaction(message)
            }
            Event::SetMarketSource(source) => {
                self.set_market_source(source);
                None
            }
        }
    }

    fn handle_news_interaction(&mut self, message: crate::chart::news::Message) -> Option<Effect> {
        if let Content::News(news) = &mut self.content {
            let reveal = matches!(message, crate::chart::news::Message::RevealNew);
            news.update(message);
            if reveal {
                return Some(Effect::ScrollNews(news.scroll_id.clone()));
            }
        }
        None
    }

    fn handle_content_selected(&mut self, kind: ContentKind) -> Option<Effect> {
        if kind == ContentKind::NewsTracker {
            self.content = Content::placeholder(kind);
            self.settings = Settings::default();
            self.status = Status::Ready;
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
        None
    }

    fn handle_chart_interaction(&mut self, msg: chart::Message) -> Option<Effect> {
        match &mut self.content {
            Content::Heatmap { chart: Some(c), .. } => {
                chart::update(c.as_mut(), &msg);
            }
            Content::Kline { chart: Some(c), .. } => {
                if let chart::Message::Drawing(drawing) = &msg {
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
                    if let chart::DrawingMessage::ToggleFavoriteTool(tool) = drawing
                        && matches!(c.kind(), data::chart::KlineChartKind::Candles)
                    {
                        return Some(Effect::ToggleFavoriteDrawingTool(*tool));
                    }
                    let focus_id = if matches!(drawing, chart::DrawingMessage::PointerPressed(_, _))
                    {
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
                    chart::update(c.as_mut(), &msg);
                }
            }
            _ => {}
        }
        None
    }

    fn handle_gex_chart_interaction(
        &mut self,
        message: crate::chart::gex::Message,
    ) -> Option<Effect> {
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
        None
    }

    fn handle_gex_asset_selected(&mut self, asset: GexChartAsset) -> Option<Effect> {
        let next = asset.underlying();
        if matches!(self.content, Content::Gex { .. }) {
            self.set_market_source(MarketSource::Independent);
        }
        let config = self
            .settings
            .visual_config
            .as_ref()
            .and_then(VisualConfig::gex);
        if let Content::Gex {
            chart,
            underlying,
            liquidity_reference,
            liquidity_reference_source,
            unsupported,
        } = &mut self.content
        {
            if *underlying == next && !*unsupported && chart.is_some() {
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
            } else {
                *chart = Some(GexChart::new(next, config, compatible_reference));
            }
            self.reconcile_gex_liquidity_stream();
            return Some(Effect::RefreshStreams);
        }
        None
    }

    fn handle_panel_interaction(&mut self, msg: panel::Message) {
        match &mut self.content {
            Content::Ladder(Some(p)) => panel::update(p, msg),
            Content::TimeAndSales(Some(p)) => panel::update(p, msg),
            _ => {}
        }
    }

    fn handle_indicator_menu(&mut self, action: crate::indicators::Action) -> Option<Effect> {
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
                    return self.handle_toggle_indicator(indicator);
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
        None
    }

    fn handle_toggle_indicator(&mut self, ind: UiIndicator) -> Option<Effect> {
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
        None
    }

    fn handle_delete_notification(&mut self, idx: usize) {
        if idx < self.notifications.len() {
            self.notifications.remove(idx);
        }
    }

    fn handle_cluster_kind_selected(&mut self, kind: data::chart::kline::ClusterKind) {
        if let Content::Kline {
            chart, kind: cur, ..
        } = &mut self.content
            && let Some(c) = chart
        {
            c.set_cluster_kind(kind);
            *cur = c.kind.clone();
        }
    }

    fn handle_cluster_scaling_selected(&mut self, scaling: data::chart::kline::ClusterScaling) {
        if let Content::Kline { chart, kind, .. } = &mut self.content
            && let Some(c) = chart
        {
            c.set_cluster_scaling(scaling);
            *kind = c.kind.clone();
        }
    }

    fn handle_study_configurator(&mut self, study_msg: modal::pane::settings::study::StudyMessage) {
        match study_msg {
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
        }
    }

    fn handle_stream_modifier_changed(
        &mut self,
        message: modal::stream::Message,
    ) -> Option<Effect> {
        let Some(Modal::StreamModifier(mut modifier)) = self.modal.take() else {
            return None;
        };
        let mut effect: Option<Effect> = None;

        if let Some(action) = modifier.update(message) {
            match action {
                modal::stream::Action::TabSelected(tab) => {
                    modifier.tab = tab;
                }
                modal::stream::Action::TicksizeSelected(tm) => {
                    modifier.set_auto_ticksize(false);
                    modifier.update_kind_with_multiplier(tm);
                    effect = self.apply_stream_ticksize(tm);
                }
                modal::stream::Action::AutoTicksizeSelected => {
                    modifier.set_auto_ticksize(true);
                    self.apply_footprint_auto_grouping(true);
                }
                modal::stream::Action::BasisSelected(new_basis) => {
                    modifier.update_kind_with_basis(new_basis);
                    effect = self.apply_stream_basis(new_basis);
                }
            }
        }

        self.modal = Some(Modal::StreamModifier(modifier));
        effect
    }

    fn apply_footprint_auto_grouping(&mut self, enabled: bool) {
        if let Content::Kline { chart: Some(c), .. } = &mut self.content
            && matches!(c.kind(), data::chart::KlineChartKind::Footprint { .. })
        {
            let mut cfg = c.visual_config();
            cfg.footprint_auto_grouping = enabled;
            c.set_visual_config(cfg);
            self.settings.visual_config = Some(VisualConfig::Kline(Box::new(cfg)));
        }
    }

    fn apply_stream_ticksize(&mut self, tm: TickMultiplier) -> Option<Effect> {
        self.settings.tick_multiply = Some(tm);

        if let Some(ticker) = self.stream_pair() {
            match &mut self.content {
                Content::Kline { chart: Some(c), .. } => {
                    if matches!(c.kind(), data::chart::KlineChartKind::Footprint { .. }) {
                        let mut cfg = c.visual_config();
                        cfg.footprint_auto_grouping = false;
                        c.set_visual_config(cfg);
                        self.settings.visual_config = Some(VisualConfig::Kline(Box::new(cfg)));
                    }
                    c.change_tick_size(tm.multiply_with_min_tick_step(ticker));
                    c.reset_request_handler();
                }
                Content::Heatmap { chart: Some(c), .. } => {
                    c.change_tick_size(tm.multiply_with_min_tick_step(ticker));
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
            Some(Effect::RefreshStreams)
        } else {
            None
        }
    }

    fn apply_stream_basis(&mut self, new_basis: Basis) -> Option<Effect> {
        self.settings.selected_basis = Some(new_basis);

        let base_ticker = self.stream_pair();

        match &mut self.content {
            Content::Heatmap { chart: Some(c), .. } => {
                c.set_basis(new_basis);
                apply_custom_push_frequency(&mut self.streams, new_basis);
                Some(Effect::RefreshStreams)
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
                apply_custom_push_frequency(&mut self.streams, new_basis);
                Some(Effect::RefreshStreams)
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

                            let needs_trades =
                                matches!(c.kind, data::chart::KlineChartKind::Footprint { .. })
                                    || (matches!(c.kind, data::chart::KlineChartKind::Candles)
                                        && (indicators.iter().any(|indicator| {
                                            indicator.requires_trades(base_ticker.exchange())
                                        }) || c.visual_config().volume_bubbles.enabled))
                                    || c.has_fixed_volume_profiles();

                            if needs_trades {
                                streams.push(StreamKind::Trades {
                                    ticker_info: base_ticker,
                                });
                            }

                            self.streams = ResolvedStream::Ready(streams);
                            let action = c.set_basis(new_basis);

                            if let Some(chart::Action::RequestFetch(fetch)) = action {
                                return Some(Effect::RequestFetch(fetch));
                            }
                            None
                        }
                        Basis::Tick(_) => {
                            self.streams = ResolvedStream::Ready(vec![StreamKind::Trades {
                                ticker_info: base_ticker,
                            }]);
                            c.set_basis(new_basis);

                            self.status = Status::Ready;
                            Some(Effect::RefreshStreams)
                        }
                    }
                } else {
                    None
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

                    if let Some(chart::Action::RequestFetch(fetch)) = action {
                        return Some(Effect::RequestFetch(fetch));
                    }
                }
                None
            }
            _ => None,
        }
    }

    fn handle_comparison_chart_interaction(
        &mut self,
        message: crate::chart::comparison::Message,
    ) -> Option<Effect> {
        if let Content::Comparison(chart_opt) = &mut self.content
            && let Some(chart) = chart_opt
            && let Some(action) = chart.update(message)
        {
            match action {
                chart::comparison::Action::SeriesColorChanged(t, color) => {
                    chart.set_series_color(t, color);
                }
                chart::comparison::Action::SeriesNameChanged(t, name) => {
                    chart.set_series_name(t, name);
                }
                chart::comparison::Action::OpenSeriesEditor => {
                    self.modal = Some(Modal::Settings);
                }
                chart::comparison::Action::RemoveSeries(ti) => {
                    let rebuilt = chart.remove_ticker(&ti);
                    self.streams = ResolvedStream::Ready(rebuilt);

                    return Some(Effect::RefreshStreams);
                }
            }
        }
        None
    }

    fn handle_heatmap_shader_interaction(
        &mut self,
        message: crate::widget::chart::heatmap::Message,
    ) {
        if let Content::ShaderHeatmap { chart: Some(c), .. } = &mut self.content {
            c.update(message);
        }
    }

    fn handle_mini_tickers_list_interaction(
        &mut self,
        message: crate::modal::pane::mini_tickers_list::Message,
    ) -> Option<Effect> {
        let gex_action = match self.modal.as_mut() {
            Some(Modal::GexLiquidityReference(panel)) => Some(panel.update(message.clone())),
            _ => None,
        };
        if let Some(gex_action) = gex_action {
            return gex_action.and_then(|action| self.apply_gex_liquidity_reference_action(action));
        }
        self.handle_mini_tickers_modal(message)
    }

    fn apply_gex_liquidity_reference_action(
        &mut self,
        action: crate::modal::pane::mini_tickers_list::Action,
    ) -> Option<Effect> {
        match action {
            crate::modal::pane::mini_tickers_list::Action::ToggleFavorite(ticker) => {
                return Some(Effect::ToggleFavoriteTicker(ticker));
            }
            crate::modal::pane::mini_tickers_list::Action::RowSelected(
                crate::modal::pane::mini_tickers_list::RowSelection::Switch(ticker),
            ) => {
                let compatible = self
                    .gex_liquidity_resolution()
                    .is_some_and(|(underlying, ..)| {
                        exchange::options::resolve_gex_source(ticker.ticker)
                            .is_some_and(|source| source.source_underlying() == underlying)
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
            _ => {}
        }
        None
    }

    fn handle_mini_tickers_modal(
        &mut self,
        message: crate::modal::pane::mini_tickers_list::Message,
    ) -> Option<Effect> {
        let updated = match self.modal.as_mut() {
            Some(Modal::MiniTickersList(mini_panel)) => mini_panel
                .update(message)
                .map(|action| (action, mini_panel.clone())),
            _ => None,
        };
        let (action, mini_panel) = updated?;
        self.modal = Some(Modal::MiniTickersList(mini_panel));

        let sel = match action {
            crate::modal::pane::mini_tickers_list::Action::ToggleFavorite(ticker) => {
                return Some(Effect::ToggleFavoriteTicker(ticker));
            }
            crate::modal::pane::mini_tickers_list::Action::RowSelected(sel) => sel,
        };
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
                self.set_market_source(MarketSource::Independent);
                return Some(Effect::SwitchFocusedPaneTicker(ti));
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

    pub(in crate::screen::dashboard) fn restore_tape_sources(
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
            return chart.handle_drawing(&chart::DrawingMessage::CancelOrCommit);
        }
        false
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
            Modal::MiniTickersList(m) | Modal::GexLiquidityReference(m) => Some(m.search_box_id()),
            _ => None,
        };

        self.modal = Some(requested_modal);
        focus_widget_id.map(Effect::FocusWidget)
    }
}

fn apply_custom_push_frequency(streams: &mut ResolvedStream, new_basis: Basis) {
    if let Some(stream_type) = streams
        .ready_iter_mut()
        .and_then(|mut it| it.find(|s| matches!(s, StreamKind::Depth { .. })))
        && let StreamKind::Depth {
            push_freq,
            ticker_info,
            ..
        } = stream_type
        && ticker_info.exchange().is_custom_push_freq()
    {
        match new_basis {
            Basis::Time(tf) => *push_freq = exchange::PushFrequency::Custom(tf),
            Basis::Tick(_) => *push_freq = exchange::PushFrequency::ServerDefault,
        }
    }
}
