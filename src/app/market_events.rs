//! Market WebSocket events and GEX fetch completions.

use std::sync::Arc;

use crate::{
    Message, Toast,
    app::state::{GexServices, MarketServices, WorkspaceState},
    market_service,
    notify::Notifications,
    window,
};
use iced::Task;

pub(crate) fn sync_gex_dashboard(
    gex: &mut GexServices,
    workspace: &mut WorkspaceState,
    now: exchange::UnixMs,
) {
    let layout = workspace
        .layout_manager
        .active_layout_id()
        .map(|layout| layout.unique);
    let coordinator = &mut gex.gex_coordinator;
    for dashboard in workspace.layout_manager.iter_dashboards_mut() {
        dashboard.sync_gex(coordinator, now);
    }
    gex.last_synced_gex_revision = Some(gex.gex_coordinator.state_revision());
    gex.last_synced_gex_layout = layout;
}

pub(crate) fn apply_connectivity_transition(
    transition: market_service::ConnectivityTransition,
    market: &mut MarketServices,
    gex: &mut GexServices,
    workspace: &mut WorkspaceState,
    main_window_id: window::Id,
) -> Task<Message> {
    match transition {
        market_service::ConnectivityTransition::None => Task::none(),
        market_service::ConnectivityTransition::WentOffline => {
            log::warn!(
                "MARKET Offline | connected_streams={} expected_streams={} reason={:?}",
                market.market_connectivity.connected_count(),
                market.market_connectivity.expected_count(),
                market.market_connectivity.last_reason()
            );
            Task::none()
        }
        market_service::ConnectivityTransition::Restored => {
            log::info!(
                "MARKET Restored | connected_streams={} expected_streams={} action=resume_and_backfill",
                market.market_connectivity.connected_count(),
                market.market_connectivity.expected_count()
            );
            gex.gex_coordinator.reconnect();

            let data_sources = Arc::clone(&market.data_sources);
            let reconnect_time = exchange::UnixMs::now();
            workspace
                .active_dashboard_mut()
                .execute_reconnect_backfill(&data_sources, main_window_id, reconnect_time)
                .map(move |msg| Message::Dashboard {
                    layout_id: None,
                    event: msg,
                })
        }
    }
}

pub(crate) fn handle_ws_event(
    market: &mut MarketServices,
    gex: &mut GexServices,
    workspace: &mut WorkspaceState,
    notifications: &mut Notifications,
    main_window_id: window::Id,
    event: exchange::Event,
) -> Task<Message> {
    if let exchange::Event::Connected(streams) = &event {
        log::info!("WS Connected | streams={}", streams.len());
        for (idx, stream) in streams.iter().enumerate() {
            log::debug!(
                "WS ConnectedStream | idx={idx} stream={}",
                crate::connector::fetcher::format_stream(stream)
            );
        }

        let connected_at = exchange::UnixMs::now();
        workspace
            .active_dashboard_mut()
            .market_streams_connected(streams, connected_at);

        let transition = market
            .market_connectivity
            .record_connected(streams, std::time::Instant::now());
        return apply_connectivity_transition(transition, market, gex, workspace, main_window_id);
    }

    if let exchange::Event::Disconnected(streams, reason) = &event {
        let now = exchange::UnixMs::now();
        log::info!(
            "WS Disconnected | reason={reason:?} streams={} now={}",
            streams.len(),
            crate::connector::fetcher::format_time_short(now)
        );
        for (idx, stream) in streams.iter().enumerate() {
            log::debug!(
                "WS DisconnectedStream | idx={idx} stream={}",
                crate::connector::fetcher::format_stream(stream)
            );
        }

        // Accumulate every independently disconnected WS group.
        // Backfill starts only when the aggregate connection state
        // reports that all required streams have recovered.
        workspace
            .active_dashboard_mut()
            .record_pending_disconnect_gaps(streams, now);
        workspace
            .active_dashboard_mut()
            .market_streams_disconnected(streams);
        let transition = market.market_connectivity.record_disconnected(
            streams,
            reason.clone(),
            std::time::Instant::now(),
        );
        return apply_connectivity_transition(transition, market, gex, workspace, main_window_id);
    }

    if let exchange::Event::OrderFlow(orderflow) = &event {
        let requirements = workspace
            .active_dashboard()
            .iceberg_requirements(main_window_id);
        market
            .iceberg_detectors
            .sync_requirements(requirements, exchange::UnixMs::now());
        if !market.iceberg_detectors.has_active_detectors() {
            return Task::none();
        }
        let visible_updates = market.iceberg_detectors.ingest(orderflow.clone());
        if !visible_updates.is_empty() {
            workspace
                .active_dashboard_mut()
                .ingest_iceberg_events(&visible_updates, main_window_id);
        }
        return Task::none();
    }

    if let exchange::Event::OrderFlowTrades(trades) = &event {
        // Raw Binance trades are batched only for transport. Their original
        // timestamps and IDs remain intact for deterministic detector ordering.
        // Syncing pane requirements once per batch also avoids traversing the
        // dashboard for every market trade on busy symbols.
        let requirements = workspace
            .active_dashboard()
            .iceberg_requirements(main_window_id);
        market
            .iceberg_detectors
            .sync_requirements(requirements, exchange::UnixMs::now());
        if !market.iceberg_detectors.has_active_detectors() {
            return Task::none();
        }
        let visible_updates = trades
            .iter()
            .flat_map(|trade| {
                market
                    .iceberg_detectors
                    .ingest(exchange::orderflow::OrderFlowEvent::Trade(*trade))
            })
            .collect::<Vec<_>>();
        if !visible_updates.is_empty() {
            workspace
                .active_dashboard_mut()
                .ingest_iceberg_events(&visible_updates, main_window_id);
        }
        return Task::none();
    }

    match event {
        exchange::Event::Connected(..)
        | exchange::Event::Disconnected(..)
        | exchange::Event::OrderFlow(..)
        | exchange::Event::OrderFlowTrades(..) => {
            unreachable!("connection events are handled before dashboard routing")
        }
        exchange::Event::DepthReceived(stream, update_t, depth) => {
            log::trace!(
                "WS DepthReceived | stream={} update_t={} routed=true",
                crate::connector::fetcher::format_stream(&stream),
                crate::connector::fetcher::format_time_short(update_t)
            );
            workspace
                .active_dashboard_mut()
                .ingest_depth(&stream, update_t, &depth, main_window_id)
                .map(move |msg| Message::Dashboard {
                    layout_id: None,
                    event: msg,
                })
        }
        exchange::Event::DepthDiscontinuous {
            stream,
            time,
            depth,
            reason,
        } => {
            log::trace!(
                "WS DepthDiscontinuous | stream={} update_t={} reason={reason:?} routed=true",
                crate::connector::fetcher::format_stream(&stream),
                crate::connector::fetcher::format_time_short(time)
            );
            workspace
                .active_dashboard_mut()
                .ingest_depth_discontinuous(&stream, time, &depth, reason, main_window_id)
                .map(move |msg| Message::Dashboard {
                    layout_id: None,
                    event: msg,
                })
        }
        exchange::Event::TradesReceived(stream, update_t, buffer) => {
            let now = exchange::UnixMs::now();
            let first_trade_t = buffer.first().map(|trade| trade.time);
            let last_trade_t = buffer.last().map(|trade| trade.time);
            log::trace!(
                "WS TradesReceived | stream={} update_t={} batch_len={} first_trade_t={} last_trade_t={} lag_ms={}",
                crate::connector::fetcher::format_stream(&stream),
                crate::connector::fetcher::format_time_short(update_t),
                buffer.len(),
                crate::connector::fetcher::format_optional_time(first_trade_t),
                crate::connector::fetcher::format_optional_time(last_trade_t),
                now.saturating_diff(last_trade_t.unwrap_or(update_t))
            );
            if let Some(msg) = market.audio_stream.try_play_sound(&stream, &buffer) {
                notifications.push(Toast::error(msg));
            }

            workspace
                .active_dashboard_mut()
                .ingest_trades(&stream, buffer, update_t, main_window_id)
                .map(move |msg| Message::Dashboard {
                    layout_id: None,
                    event: msg,
                })
        }
        exchange::Event::KlineReceived(stream, kline) => {
            // This is the chart's receive-time watermark for a live
            // kline update, captured as the event is handled.
            let received_at = exchange::UnixMs::now();
            log::trace!(
                "WS KlineReceived | stream={} kline_t={} open={:?} high={:?} low={:?} close={:?} volume={:?} lag_ms={}",
                crate::connector::fetcher::format_stream(&stream),
                crate::connector::fetcher::format_time_short(kline.time),
                kline.open,
                kline.high,
                kline.low,
                kline.close,
                kline.volume,
                received_at.saturating_diff(kline.time)
            );
            workspace
                .active_dashboard_mut()
                .update_latest_klines(&stream, &kline, received_at, main_window_id)
                .map(move |msg| Message::Dashboard {
                    layout_id: None,
                    event: msg,
                })
        }
    }
}

pub(crate) fn handle_gex_cache_load_completed(
    gex: &mut GexServices,
    workspace: &mut WorkspaceState,
    result: crate::connector::gex::GexCacheLoadResult,
) -> Task<Message> {
    let now = exchange::UnixMs::now();
    gex.gex_coordinator.complete_cache_load(result, now);
    sync_gex_dashboard(gex, workspace, now);
    Task::none()
}

pub(crate) fn handle_gex_fetch_completed(
    gex: &mut GexServices,
    workspace: &mut WorkspaceState,
    completion: crate::connector::gex::GexFetchResult,
) -> Task<Message> {
    let now = exchange::UnixMs::now();
    gex.gex_coordinator.complete(completion, now);
    sync_gex_dashboard(gex, workspace, now);
    schedule_persistent_save(gex, now)
}

pub(crate) fn schedule_persistent_save(
    gex: &mut GexServices,
    now: exchange::UnixMs,
) -> Task<Message> {
    let Some(save) = gex.gex_coordinator.take_persistent_save(now) else {
        return Task::none();
    };
    let epoch = save.epoch();
    let revision = save.revision();
    Task::perform(save.write(), move |result| {
        Message::GexPersistentSaveCompleted {
            epoch,
            revision,
            result: result.map_err(|error| error.to_string()),
        }
    })
}

pub(crate) fn handle_gex_persistent_save_completed(
    gex: &mut GexServices,
    epoch: u64,
    revision: u64,
    result: Result<(), String>,
) -> Task<Message> {
    gex.gex_coordinator
        .complete_persistent_save(epoch, revision, result, exchange::UnixMs::now());
    Task::none()
}

pub(crate) fn handle_quantwheel_gex_fetch_completed(
    gex: &mut GexServices,
    workspace: &mut WorkspaceState,
    result: crate::connector::gex::QuantWheelFetchCompletion,
) -> Task<Message> {
    let now = exchange::UnixMs::now();
    gex.gex_coordinator.complete_quantwheel_fetch(result, now);
    sync_gex_dashboard(gex, workspace, now);
    Task::none()
}

pub(crate) fn handle_gex_proxy_fetch_completed(
    gex: &mut GexServices,
    workspace: &mut WorkspaceState,
    completion: crate::connector::gex::GexProxyFetchCompletion,
) -> Task<Message> {
    let now = exchange::UnixMs::now();
    gex.gex_coordinator.complete_proxy(completion, now);
    sync_gex_dashboard(gex, workspace, now);
    Task::none()
}

pub(crate) fn handle_derive_instruments_fetch_completed(
    gex: &mut GexServices,
    workspace: &mut WorkspaceState,
    completion: crate::connector::gex::DeriveInstrumentsFetchResult,
) -> Task<Message> {
    let now = exchange::UnixMs::now();
    gex.gex_coordinator
        .complete_derive_instruments(completion, now);
    sync_gex_dashboard(gex, workspace, now);
    Task::none()
}

pub(crate) fn handle_derive_trades_fetch_completed(
    gex: &mut GexServices,
    workspace: &mut WorkspaceState,
    completion: crate::connector::gex::DeriveTradesFetchResult,
) -> Task<Message> {
    let now = exchange::UnixMs::now();
    gex.gex_coordinator.complete_derive_trades(completion, now);
    sync_gex_dashboard(gex, workspace, now);
    Task::none()
}
