use super::view::{
    estimate_header_text_width, expanded_controls_width, independent_badge_width,
    maximized_mode_labels, pane_resize_control, should_expand_pane_actions,
    should_paint_pane_selection_outline, should_show_popout_button, status_badge_label,
};
use super::*;
use crate::{
    chart::gex::GexChart,
    screen::dashboard::tickers_table::TickersTable,
    window::{self, Window},
};
use data::{
    UserTimezone,
    chart::{
        Basis,
        indicator::{HeatmapIndicator, KlineIndicator},
    },
};
use exchange::{
    StreamPairKind, Ticker, Timeframe, UnixMs,
    adapter::{Exchange, StreamKind},
};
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
    let restored = state.set_content_and_streams(vec![primary, other], ContentKind::TimeAndSales);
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
        let mut shell = iced_core::Shell::new(&window, iced_core::shell::Waker::noop(), &mut bus);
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
            let bounds = iced::Rectangle::with_size(iced::Size::new(width as f32, height as f32));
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
                    None,
                    crate::style::motion::MotionContext::new(
                        data::MotionPreference::Standard,
                        true,
                        std::time::Instant::now(),
                    ),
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
fn stale_and_reconnect_statuses_render_compact_status_indicators() {
    let mut state = State {
        status: Status::Stale("feed stale for 45s".to_string()),
        ..Default::default()
    };
    let stale_label = status_badge_label(&state.status).expect("stale badge label");
    assert!(!stale_label.is_empty());
    assert_eq!(stale_label, "! Stale");
    assert!(state.view_status_indicator().is_some());

    state.status = Status::Loading {
        info: crate::connector::fetcher::InfoKind::FetchingKlines,
        source: LoadingSource::Reconnect,
    };
    let reconnect_label = status_badge_label(&state.status).expect("reconnect badge label");
    assert!(!reconnect_label.is_empty());
    assert_eq!(reconnect_label, "Reconnecting");
    assert!(state.view_status_indicator().is_some());

    state.status = Status::Loading {
        info: crate::connector::fetcher::InfoKind::FetchingKlines,
        source: LoadingSource::Historical,
    };
    assert_eq!(status_badge_label(&state.status), None);
    assert!(state.view_status_indicator().is_some());

    state.status = Status::Ready;
    assert_eq!(status_badge_label(&state.status), None);
    assert!(state.view_status_indicator().is_none());
}

#[test]
fn maximized_pane_exposes_focused_badge_and_restore_action() {
    assert_eq!(maximized_mode_labels(true), Some(("Focused", "Restore")));
    assert_eq!(maximized_mode_labels(false), None);

    let (_grid, pane) = pane_grid::State::new(());
    let (_, message, tooltip) = pane_resize_control(true, pane);
    assert!(matches!(message, Message::Restore));
    assert_eq!(tooltip, "Restore");
    let (_, message, tooltip) = pane_resize_control(false, pane);
    assert!(matches!(message, Message::MaximizePane(_)));
    assert_eq!(tooltip, "Maximize");

    assert_eq!(crate::widget::PANE_CONTROL_BTN_HEIGHT, 22.0);
    const {
        assert!(
            crate::widget::PANE_CONTROL_BTN_HEIGHT < crate::style::sizing::PANE_HEADER_HEIGHT,
            "pane control buttons must fit inside the pane header"
        )
    };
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
        state.set_gex_liquidity_reference(Some(next), Some(GexLiquidityReferenceSource::Manual))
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

#[test]
fn manual_gex_asset_selection_recovers_unsupported_pane() {
    let unsupported_gex = || Content::Gex {
        chart: None,
        underlying: exchange::options::OptionsUnderlying::Btc,
        liquidity_reference: None,
        liquidity_reference_source: None,
        unsupported: true,
    };
    let mut state = State::from_config(unsupported_gex(), Vec::new(), Settings::default());
    state.set_market_source(MarketSource::Workspace);
    assert!(matches!(
        state.update(Event::GexAssetSelected(GexChartAsset::Btc)),
        Some(Effect::RefreshStreams)
    ));
    assert_eq!(state.market_source(), MarketSource::Independent);
    let Content::Gex {
        chart,
        underlying,
        unsupported,
        ..
    } = &state.content
    else {
        panic!("GEX content")
    };
    assert!(!*unsupported);
    assert_eq!(*underlying, exchange::options::OptionsUnderlying::Btc);
    assert_eq!(
        chart.as_ref().map(GexChart::underlying),
        Some(exchange::options::OptionsUnderlying::Btc)
    );

    state.content = unsupported_gex();
    state.set_market_source(MarketSource::Workspace);
    assert!(matches!(
        state.update(Event::GexAssetSelected(GexChartAsset::Eth)),
        Some(Effect::RefreshStreams)
    ));
    assert_eq!(state.market_source(), MarketSource::Independent);
    let Content::Gex {
        chart,
        underlying,
        unsupported,
        ..
    } = &state.content
    else {
        panic!("GEX content")
    };
    assert!(!*unsupported);
    assert_eq!(*underlying, exchange::options::OptionsUnderlying::Eth);
    assert_eq!(
        chart.as_ref().map(GexChart::underlying),
        Some(exchange::options::OptionsUnderlying::Eth)
    );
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

fn select_basis(state: &mut State, kind: crate::modal::pane::stream::ModifierKind, basis: Basis) {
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
            state.set_content_and_streams(vec![ticker_on(exchange)], ContentKind::CandlestickChart);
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
fn footprint_header_modifier_reflects_auto_and_static_tick_multiplier() {
    use crate::modal::pane::stream::{Message as StreamMessage, Modifier, ModifierKind};

    let mut state = State::default();
    state.set_content_and_streams(vec![ticker()], ContentKind::FootprintChart);

    let footprint_config = |state: &State| {
        let Content::Kline { chart: Some(c), .. } = &state.content else {
            panic!("expected footprint chart");
        };
        c.visual_config()
    };

    assert!(footprint_config(&state).footprint_auto_grouping);
    let labels = state.header_modifier_labels();
    assert_eq!(labels.len(), 2);
    assert_eq!(labels.last().map(String::as_str), Some("Auto"));

    let basis = Basis::Time(Timeframe::M5);
    let kind = ModifierKind::Footprint(basis, exchange::TickMultiplier(10));
    state.modal = Some(Modal::StreamModifier(Modifier::new(kind)));
    let _ = state.update(Event::StreamModifierChanged(
        StreamMessage::TicksizeSelected(exchange::TickMultiplier(50)),
    ));
    assert!(!footprint_config(&state).footprint_auto_grouping);
    assert_eq!(
        state
            .settings
            .visual_config
            .as_ref()
            .and_then(VisualConfig::kline)
            .map(|cfg| cfg.footprint_auto_grouping),
        Some(false)
    );
    let labels = state.header_modifier_labels();
    assert_eq!(labels.len(), 2);
    assert_eq!(labels.last().map(String::as_str), Some("50x"));

    let _ = state.update(Event::StreamModifierChanged(
        StreamMessage::AutoTicksizeSelected,
    ));
    assert!(footprint_config(&state).footprint_auto_grouping);
    assert_eq!(
        state
            .settings
            .visual_config
            .as_ref()
            .and_then(VisualConfig::kline)
            .map(|cfg| cfg.footprint_auto_grouping),
        Some(true)
    );
    let labels = state.header_modifier_labels();
    assert_eq!(labels.len(), 2);
    assert_eq!(labels.last().map(String::as_str), Some("Auto"));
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

#[test]
fn pane_actions_expand_by_width_and_modal_state() {
    assert!(should_expand_pane_actions(0.0, 500.0, 0, false));
    assert!(should_expand_pane_actions(0.0, 500.0, 1, true));

    let left = 220.0;
    let actions = 4;
    let threshold = left + 8.0 + expanded_controls_width(actions);
    assert!(!should_expand_pane_actions(
        threshold - 0.5,
        left,
        actions,
        false
    ));
    assert!(should_expand_pane_actions(threshold, left, actions, false));
    assert!(should_expand_pane_actions(
        threshold + 60.0,
        left,
        actions,
        false
    ));
    assert!(!should_expand_pane_actions(
        threshold + 60.0,
        left,
        actions,
        true
    ));
}

#[test]
fn pane_action_count_tracks_content_panes_and_popout_mode() {
    let starter = State::default();
    assert_eq!(starter.pane_action_count(1, false, false), 0);
    assert_eq!(starter.pane_action_count(1, true, true), 1);
    assert_eq!(starter.pane_action_count(2, false, false), 2);
    assert_eq!(starter.pane_action_count(2, false, true), 3);
    assert_eq!(starter.pane_action_count(2, true, true), 3);

    let mut news = State::default();
    news.set_content_and_streams(Vec::new(), ContentKind::NewsTracker);
    assert!(matches!(news.content, Content::News(_)));
    assert_eq!(news.pane_action_count(1, false, false), 0);
    assert_eq!(news.pane_action_count(1, true, true), 1);
    assert_eq!(news.pane_action_count(3, false, false), 2);
    assert_eq!(news.pane_action_count(3, false, true), 3);

    let mut candlestick = State::default();
    candlestick.set_content_and_streams(vec![ticker()], ContentKind::CandlestickChart);
    assert_eq!(candlestick.pane_action_count(1, false, false), 2);
    assert_eq!(candlestick.pane_action_count(1, false, true), 2);
    assert_eq!(candlestick.pane_action_count(1, true, false), 2);
    assert_eq!(candlestick.pane_action_count(1, true, true), 3);
    assert_eq!(candlestick.pane_action_count(2, false, false), 4);
    assert_eq!(candlestick.pane_action_count(2, false, true), 5);
    assert_eq!(candlestick.pane_action_count(2, true, true), 5);

    let mut heatmap = State::default();
    heatmap.set_content_and_streams(vec![ticker()], ContentKind::HeatmapChart);
    assert_eq!(heatmap.pane_action_count(1, false, false), 2);
    assert_eq!(heatmap.pane_action_count(2, false, true), 5);

    let mut gex = State::default();
    gex.set_content_and_streams(vec![ticker()], ContentKind::GexChart);
    assert_eq!(gex.pane_action_count(1, false, false), 1);
    assert_eq!(gex.pane_action_count(1, true, true), 2);
    assert_eq!(gex.pane_action_count(2, false, false), 3);
    assert_eq!(gex.pane_action_count(2, false, true), 4);
}

#[test]
fn standard_header_width_grows_for_symbols_modifiers_status_and_maximized() {
    let mut short = State::default();
    short.set_content_and_streams(vec![ticker()], ContentKind::CandlestickChart);
    let mut long = State::default();
    long.set_content_and_streams(
        vec![TickerInfo::new(
            Ticker::new("ETHUSDTLONG", Exchange::BinanceLinear),
            0.01,
            0.001,
            None,
        )],
        ContentKind::CandlestickChart,
    );
    let base = short.standard_header_left_width(false, &[]);
    assert!(long.standard_header_left_width(false, &[]) > base);

    let candlestick_labels = vec![Basis::Time(Timeframe::M15).to_string()];
    let footprint_labels = vec![
        Basis::Time(Timeframe::M5).to_string(),
        exchange::TickMultiplier(10).to_string(),
    ];
    let candlestick_width = short.standard_header_left_width(false, &candlestick_labels);
    let footprint_width = short.standard_header_left_width(false, &footprint_labels);
    assert!(candlestick_width > base);
    assert!(footprint_width > candlestick_width);

    let mut heatmap = State::default();
    heatmap.set_content_and_streams(vec![ticker()], ContentKind::HeatmapChart);
    let heatmap_candlestick = heatmap.standard_header_left_width(false, &candlestick_labels);
    let heatmap_full = heatmap.standard_header_left_width(false, &footprint_labels);
    assert!(heatmap_full > heatmap_candlestick);

    short.status = Status::Stale("feed stale".to_string());
    let stale = short.standard_header_left_width(false, &[]);
    let stale_badge = estimate_header_text_width("! Stale", crate::style::text_size::SMALL) + 16.0;
    assert!(stale > base);
    assert!(((stale - base) - (stale_badge + crate::style::spacing::XS)).abs() < 0.01);

    short.status = Status::Loading {
        info: crate::connector::fetcher::InfoKind::FetchingKlines,
        source: LoadingSource::Reconnect,
    };
    let reconnect = short.standard_header_left_width(false, &[]);
    let reconnect_badge =
        estimate_header_text_width("Reconnecting", crate::style::text_size::SMALL) + 16.0;
    let reconnect_delta =
        24.0 + crate::style::spacing::XS + reconnect_badge + crate::style::spacing::XS;
    assert!(reconnect > base);
    assert!(((reconnect - base) - reconnect_delta).abs() < 0.01);

    short.status = Status::Ready;
    let normal = short.standard_header_left_width(false, &[]);
    let maximized = short.standard_header_left_width(true, &[]);
    assert!(maximized > normal);
}

#[test]
fn header_width_includes_independent_badge_only_when_independent() {
    let mut state = State::default();
    state.set_content_and_streams(vec![ticker()], ContentKind::CandlestickChart);
    let workspace_width = state.standard_header_left_width(false, &[]);
    state.set_market_source(MarketSource::Independent);
    let independent_width = state.standard_header_left_width(false, &[]);
    let badge_delta = independent_badge_width() + crate::style::spacing::XS;
    assert!(((independent_width - workspace_width) - badge_delta).abs() < 0.01);

    let mut gex = gex_state(data::chart::gex::Config::default());
    let gex_workspace_width = gex.gex_header_left_width(500.0);
    gex.set_market_source(MarketSource::Independent);
    let gex_independent_width = gex.gex_header_left_width(500.0);
    assert!(((gex_independent_width - gex_workspace_width) - badge_delta).abs() < 0.01);
}

#[test]
fn gex_header_width_grows_for_longer_references_and_wider_asset_selector() {
    let short = gex_state(data::chart::gex::Config::default());
    let reference = TickerInfo::new(
        Ticker::new("ETHUSDTLONG", Exchange::BinanceLinear),
        0.01,
        0.001,
        None,
    );
    let long = State::from_config(
        Content::Gex {
            chart: Some(GexChart::new(
                exchange::options::OptionsUnderlying::Btc,
                Some(data::chart::gex::Config::default()),
                Some(reference),
            )),
            underlying: exchange::options::OptionsUnderlying::Btc,
            liquidity_reference: Some(reference),
            liquidity_reference_source: Some(GexLiquidityReferenceSource::Persisted),
            unsupported: false,
        },
        Vec::new(),
        Settings::default(),
    );
    assert!(long.gex_header_left_width(500.0) > short.gex_header_left_width(500.0));
    assert!(short.gex_header_left_width(300.0) > short.gex_header_left_width(299.0));
}

#[test]
fn maximize_and_restore_clear_pane_controls_modal() {
    use crate::connector::client::DataSources;
    use crate::windowing::WindowingMode;
    use exchange::adapter::{AdapterHandles, Venue};
    use iced::widget::pane_grid::Configuration;

    let main_window = Window::new(window::Id::unique());
    let layout_id = uuid::Uuid::new_v4();
    let pane_state = State {
        modal: Some(Modal::Controls),
        ..Default::default()
    };
    let mut dashboard = crate::screen::dashboard::Dashboard::from_config(
        Configuration::Pane(pane_state),
        Vec::new(),
        layout_id,
    );
    let pane = *dashboard.panes.iter().next().expect("pane").0;
    let client = reqwest::Client::new();
    let exchange = AdapterHandles::spawn_venues(&client, std::iter::empty::<Venue>(), None);
    let data_sources = DataSources {
        exchange,
        server: None,
    };

    let _ = dashboard.update_pane_message(
        main_window.id,
        Message::MaximizePane(pane),
        &main_window,
        &layout_id,
        &data_sources,
        WindowingMode::SingleWindowEmbedded,
    );
    assert_eq!(dashboard.panes.iter().next().expect("pane").1.modal, None);

    dashboard
        .get_mut_pane(main_window.id, main_window.id, pane)
        .expect("pane")
        .modal = Some(Modal::Controls);
    let _ = dashboard.update_pane_message(
        main_window.id,
        Message::Restore,
        &main_window,
        &layout_id,
        &data_sources,
        WindowingMode::SingleWindowEmbedded,
    );
    assert_eq!(
        dashboard
            .get_pane(main_window.id, main_window.id, pane)
            .expect("pane")
            .modal,
        None
    );
}

#[test]
fn controls_modal_toggles_and_closes_on_escape_or_outside_click() {
    let mut state = State::default();
    assert!(state.update(Event::ShowModal(Modal::Controls)).is_none());
    assert_eq!(state.modal, Some(Modal::Controls));
    assert!(state.update(Event::ShowModal(Modal::Controls)).is_none());
    assert_eq!(state.modal, None);

    state.update(Event::ShowModal(Modal::Controls));
    assert!(state.update(Event::HideModal).is_none());
    assert_eq!(state.modal, None);

    use iced::widget::pane_grid::Configuration;

    let main_window = Window::new(window::Id::unique());
    let layout_id = uuid::Uuid::new_v4();
    let pane_state = State {
        modal: Some(Modal::Controls),
        ..Default::default()
    };
    let mut dashboard = crate::screen::dashboard::Dashboard::from_config(
        Configuration::Pane(pane_state),
        Vec::new(),
        layout_id,
    );
    dashboard.focus = None;
    assert!(dashboard.go_back(main_window.id));
    assert_eq!(dashboard.panes.iter().next().expect("pane").1.modal, None);
}

#[test]
fn pane_selection_outline_only_paints_in_multi_pane_normal_mode() {
    assert!(should_paint_pane_selection_outline(true, false, 3));
    assert!(!should_paint_pane_selection_outline(false, false, 3));
    assert!(!should_paint_pane_selection_outline(true, true, 3));
    assert!(!should_paint_pane_selection_outline(true, false, 1));
    assert!(should_paint_pane_selection_outline(true, false, 3));
}

#[test]
fn pane_frame_styles_keep_constant_geometry_across_builtin_themes() {
    use crate::style::{self, UiTokens, radius};

    let mut themes = data::config::theme::predefined_themes();
    themes.push(Theme::Custom(data::config::theme::default_theme().into()));
    themes.push(Theme::Custom(
        data::config::theme::legacy_flowsurface_theme().into(),
    ));
    themes.push(Theme::Light);
    themes.push(Theme::Dark);
    themes.push(Theme::TokyoNight);

    let inner_radius = (radius::MD - 1.0).max(0.0);
    assert_eq!(inner_radius, 3.0);

    for theme in &themes {
        let tokens = UiTokens::from_theme(theme);

        let selected = style::pane_background(theme, true);
        let unselected = style::pane_background(theme, false);
        assert_eq!(selected.border.width, 1.0);
        assert_eq!(unselected.border.width, 1.0);
        assert_eq!(selected.border.radius.top_left, radius::MD);
        assert_eq!(selected.border.radius.top_right, radius::MD);
        assert_eq!(selected.border.radius.bottom_left, radius::MD);
        assert_eq!(selected.border.radius.bottom_right, radius::MD);
        assert_eq!(unselected.border.radius.top_left, radius::MD);
        assert_eq!(unselected.border.radius.bottom_right, radius::MD);
        assert_eq!(selected.border.color, tokens.accent.scale_alpha(0.75));
        assert_eq!(unselected.border.color, tokens.border_default);
        assert!(matches!(
            selected.background,
            Some(iced::Background::Color(color)) if color == tokens.panel_bg
        ));
        assert!(matches!(
            unselected.background,
            Some(iced::Background::Color(color)) if color == tokens.panel_bg
        ));

        let title_bar = style::pane_title_bar(theme);
        assert!(title_bar.background.is_none());
        assert_eq!(title_bar.border.width, 0.0);

        let header = style::pane_header_surface(theme);
        assert!(matches!(
            header.background,
            Some(iced::Background::Color(color)) if color == tokens.header_bg
        ));
        assert_eq!(header.border.width, 0.0);
        assert_eq!(header.border.radius.top_left, inner_radius);
        assert_eq!(header.border.radius.top_right, inner_radius);
        assert_eq!(header.border.radius.bottom_left, 0.0);
        assert_eq!(header.border.radius.bottom_right, 0.0);
    }
}

#[test]
fn maximize_and_restore_preserve_focused_pane() {
    use crate::connector::client::DataSources;
    use crate::windowing::WindowingMode;
    use exchange::adapter::{AdapterHandles, Venue};
    use iced::widget::pane_grid::Configuration;

    let main_window = Window::new(window::Id::unique());
    let layout_id = uuid::Uuid::new_v4();
    let configuration = Configuration::Split {
        axis: pane_grid::Axis::Vertical,
        ratio: 0.5,
        a: Box::new(Configuration::Pane(State::default())),
        b: Box::new(Configuration::Pane(State::default())),
    };
    let mut dashboard =
        crate::screen::dashboard::Dashboard::from_config(configuration, Vec::new(), layout_id);
    assert_eq!(dashboard.panes.len(), 2);
    let focused = *dashboard.panes.iter().next().expect("pane").0;
    dashboard.focus = Some((main_window.id, focused));

    let client = reqwest::Client::new();
    let exchange = AdapterHandles::spawn_venues(&client, std::iter::empty::<Venue>(), None);
    let data_sources = DataSources {
        exchange,
        server: None,
    };

    let _ = dashboard.update_pane_message(
        main_window.id,
        Message::MaximizePane(focused),
        &main_window,
        &layout_id,
        &data_sources,
        WindowingMode::SingleWindowEmbedded,
    );
    assert_eq!(dashboard.panes.maximized(), Some(focused));
    assert_eq!(dashboard.focus, Some((main_window.id, focused)));

    let _ = dashboard.update_pane_message(
        main_window.id,
        Message::Restore,
        &main_window,
        &layout_id,
        &data_sources,
        WindowingMode::SingleWindowEmbedded,
    );
    assert_eq!(dashboard.panes.maximized(), None);
    assert_eq!(dashboard.focus, Some((main_window.id, focused)));
}
