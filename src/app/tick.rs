//! Periodic application tick handler.

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use crate::{
    DEBUG_WINDOW_DIAGNOSTICS, Flowsurface, Message, connector, market_service,
    screen::dashboard::Dashboard,
};
use iced::Task;

pub(crate) fn handle(app: &mut Flowsurface, now: Instant) -> Task<Message> {
    app.iceberg_detectors
        .collect_garbage(exchange::UnixMs::now());
    if DEBUG_WINDOW_DIAGNOSTICS {
        static LAST_TICK_LOG: std::sync::Mutex<Option<std::time::Instant>> =
            std::sync::Mutex::new(None);
        if let Ok(mut last) = LAST_TICK_LOG.lock()
            && last.is_none_or(|t| t.elapsed() > Duration::from_secs(2))
        {
            let popout_count = app.active_dashboard().popout.len();
            log::trace!(
                "[tick] main={:?}, debug_term={:?}, popouts={}",
                app.window.main_window.id,
                app.debug_terminal.window(),
                popout_count
            );
            *last = Some(now);
        }
    }

    let expected_streams = {
        let tickers_info = app.workspace.sidebar.tickers_info();
        app.active_dashboard()
            .configured_market_streams(|ticker| tickers_info.get(ticker).and_then(|opt| *opt))
    };
    let sync_transition = app
        .market_connectivity
        .sync_expected(&expected_streams, now);
    let transition = if sync_transition != market_service::ConnectivityTransition::None {
        sync_transition
    } else {
        app.market_connectivity.tick(now)
    };
    let connectivity_task = app.apply_connectivity_transition(transition);

    let consumers = app
        .workspace
        .layout_manager
        .iter_dashboards()
        .flat_map(Dashboard::gex_consumers)
        .collect::<Vec<_>>();
    app.gex_coordinator.set_consumers(consumers);
    app.sync_gex_dashboard(exchange::UnixMs::now());

    let startup_ready = app.startup_dependencies_ready();
    let startup_completed = app.window.startup_loading.observe(startup_ready, now);
    let startup_task = if startup_completed {
        log::info!(
            "STARTUP Ready | elapsed_ms={} panes={} streams={}",
            now.duration_since(app.window.startup_loading.started_at)
                .as_millis(),
            app.active_dashboard()
                .startup_load_status(app.window.main_window.id)
                .pane_count,
            expected_streams.len()
        );
        let dashboard_window = app.open_main_dashboard_window();
        let popouts = app.open_startup_popouts();
        let debug_terminal = if app.debug_terminal.enabled() {
            app.debug_terminal
                .open(app.window.windowing_mode)
                .map(Message::DebugTerminal)
        } else {
            Task::none()
        };
        Task::batch([dashboard_window, popouts, debug_terminal])
    } else {
        Task::none()
    };

    let gex_now = exchange::UnixMs::now();
    let gex_persist_task = crate::app::market_events::schedule_persistent_save(app, gex_now);

    // Keep WS subscriptions alive so their reconnect loop can run,
    // but freeze chart timers/fetch scheduling while offline. The
    // reconnect transition performs the missing-range backfill.
    if app.market_connectivity.overlay_visible() {
        let cache_tasks = app
            .gex_coordinator
            .take_cache_load_requests(gex_now)
            .into_iter()
            .map(|request: connector::gex::GexCacheLoadRequest| {
                Task::perform(
                    connector::gex::execute_cache_load(request),
                    Message::GexCacheLoadCompleted,
                )
            })
            .collect::<Vec<_>>();
        return Task::batch(
            [connectivity_task, startup_task, gex_persist_task]
                .into_iter()
                .chain(cache_tasks)
                .collect::<Vec<_>>(),
        );
    }

    let gex_fetch_epoch = app.gex_coordinator.persistence_epoch();
    let gex_tasks = if let Some(client) = app.deribit_options_client.clone() {
        app.gex_coordinator
            .due_fetches(gex_now, true)
            .into_iter()
            .map(|request| {
                let instruments = app.gex_coordinator.instruments_for(request.key());
                Task::perform(
                    connector::gex::execute_fetch(
                        client.clone(),
                        request,
                        instruments,
                        gex_fetch_epoch,
                    ),
                    Message::GexFetchCompleted,
                )
            })
            .collect::<Vec<_>>()
    } else {
        Vec::new()
    };
    let proxy_tasks = if let Some(client) = app.gex_monitor_client.clone() {
        app.gex_coordinator
            .due_proxy_fetches(gex_now, true)
            .into_iter()
            .map(|underlying| {
                Task::perform(
                    connector::gex::execute_proxy_fetch(
                        client.clone(),
                        underlying,
                        gex_fetch_epoch,
                    ),
                    Message::GexProxyFetchCompleted,
                )
            })
            .collect::<Vec<_>>()
    } else {
        Vec::new()
    };
    let quantwheel_tasks = if let Some(client) = app.quantwheel_gex_client.clone() {
        app.gex_coordinator
            .due_quantwheel_fetches(gex_now, true)
            .into_iter()
            .map(|(underlying, expiry_filter)| {
                Task::perform(
                    connector::gex::execute_quantwheel_fetch(
                        client.clone(),
                        underlying,
                        expiry_filter,
                        gex_fetch_epoch,
                    ),
                    Message::QuantWheelGexFetchCompleted,
                )
            })
            .collect()
    } else {
        Vec::new()
    };
    let derive_instrument_tasks = if let Some(client) = app.derive_options_client.clone() {
        app.gex_coordinator
            .due_derive_instrument_fetches(gex_now, true)
            .into_iter()
            .map(|underlying| {
                Task::perform(
                    connector::gex::execute_derive_instruments_fetch(
                        client.clone(),
                        underlying,
                        gex_fetch_epoch,
                    ),
                    Message::DeriveInstrumentsFetchCompleted,
                )
            })
            .collect::<Vec<_>>()
    } else {
        Vec::new()
    };
    let derive_trade_tasks = if let Some(client) = app.derive_options_client.clone() {
        app.gex_coordinator
            .due_derive_trade_fetches(gex_now, true)
            .into_iter()
            .map(|request| {
                let instruments = app
                    .gex_coordinator
                    .derive_instruments_for(request.underlying);
                Task::perform(
                    connector::gex::execute_derive_trades_fetch(
                        client.clone(),
                        request,
                        instruments,
                        gex_fetch_epoch,
                    ),
                    Message::DeriveTradesFetchCompleted,
                )
            })
            .collect::<Vec<_>>()
    } else {
        Vec::new()
    };

    let cache_tasks = app
        .gex_coordinator
        .take_cache_load_requests(gex_now)
        .into_iter()
        .map(|request| {
            Task::perform(
                connector::gex::execute_cache_load(request),
                Message::GexCacheLoadCompleted,
            )
        })
        .collect::<Vec<_>>();

    let main_window_id = app.window.main_window.id;
    let data_sources = Arc::clone(&app.data_sources);

    let chart_tick = app
        .active_dashboard_mut()
        .tick(now, &data_sources, main_window_id)
        .map(move |msg| Message::Dashboard {
            layout_id: None,
            event: msg,
        });

    Task::batch(
        [
            connectivity_task,
            chart_tick,
            startup_task,
            gex_persist_task,
        ]
        .into_iter()
        .chain(gex_tasks)
        .chain(proxy_tasks)
        .chain(quantwheel_tasks)
        .chain(derive_instrument_tasks)
        .chain(derive_trade_tasks)
        .chain(cache_tasks)
        .collect::<Vec<_>>(),
    )
}
