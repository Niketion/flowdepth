//! Periodic application tick handler.

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use crate::{
    DEBUG_WINDOW_DIAGNOSTICS, Message,
    app::{
        market_events::{
            apply_connectivity_transition, schedule_persistent_save, sync_gex_dashboard,
        },
        state::{
            GexServices, MarketServices, ModalState, SettingsState, WindowState, WorkspaceState,
        },
    },
    connector, market_service,
    notify::Notifications,
    screen::dashboard::Dashboard,
    update, window,
};
use iced::Task;

pub(crate) fn handle(
    window_state: &mut WindowState,
    market: &mut MarketServices,
    gex: &mut GexServices,
    workspace: &mut WorkspaceState,
    modals: &mut ModalState,
    settings: &mut SettingsState,
    notifications: &Notifications,
    now: Instant,
) -> Task<Message> {
    run_maintenance(market, window_state, workspace, modals, now);
    update_motion_clock(window_state, workspace, modals, notifications, now);
    let update_task = update_check_task(settings, now);

    let expected_streams = expected_streams(workspace);
    let connectivity_task = connectivity_task(
        market,
        gex,
        workspace,
        window_state.main_window.id,
        &expected_streams,
        now,
    );

    sync_gex(gex, workspace, now);

    let startup_task = startup_task(
        window_state,
        workspace,
        market,
        gex,
        modals,
        expected_streams.len(),
        now,
    );

    let gex_now = exchange::UnixMs::now();
    let gex_persist_task = schedule_persistent_save(gex, gex_now);

    // Keep WS subscriptions alive so their reconnect loop can run,
    // but freeze chart timers/fetch scheduling while offline. The
    // reconnect transition performs the missing-range backfill.
    if market.market_connectivity.overlay_visible() {
        let cache_tasks = cache_load_tasks(gex, gex_now);
        return Task::batch(
            [
                connectivity_task,
                startup_task,
                gex_persist_task,
                update_task,
            ]
            .into_iter()
            .chain(cache_tasks)
            .collect::<Vec<_>>(),
        );
    }

    let gex_tasks = gex_fetch_tasks(gex, gex_now);
    let cache_tasks = cache_load_tasks(gex, gex_now);
    let chart_tick = chart_tick(workspace, market, window_state.main_window.id, now);

    Task::batch(
        [
            connectivity_task,
            chart_tick,
            startup_task,
            gex_persist_task,
            update_task,
        ]
        .into_iter()
        .chain(gex_tasks)
        .chain(cache_tasks)
        .collect::<Vec<_>>(),
    )
}

fn update_motion_clock(
    window_state: &mut WindowState,
    workspace: &WorkspaceState,
    modals: &ModalState,
    notifications: &Notifications,
    now: Instant,
) {
    let dashboard = workspace.active_dashboard();
    let has_pane_toasts = dashboard
        .panes
        .iter()
        .any(|(_, pane)| !pane.notifications.is_empty())
        || dashboard
            .popout
            .values()
            .any(|(panes, _)| panes.iter().any(|(_, pane)| !pane.notifications.is_empty()));
    let decorative_surface_active = window_state.startup_loading.is_active()
        || modals.settings_page.open
        || modals.command_palette.is_open()
        || modals.market_switcher.is_open()
        || !notifications.toasts().is_empty()
        || has_pane_toasts;
    let active = !workspace.effective_motion_preference().is_disabled()
        && window_state.is_main_window_visible()
        && decorative_surface_active;
    window_state.advance_motion_clock(now, active);
}

fn run_maintenance(
    market: &mut MarketServices,
    window_state: &WindowState,
    workspace: &WorkspaceState,
    modals: &ModalState,
    now: Instant,
) {
    if market.iceberg_detectors.has_active_detectors() {
        market
            .iceberg_detectors
            .collect_garbage(exchange::UnixMs::now());
    }
    if DEBUG_WINDOW_DIAGNOSTICS {
        static LAST_TICK_LOG: std::sync::Mutex<Option<std::time::Instant>> =
            std::sync::Mutex::new(None);
        if let Ok(mut last) = LAST_TICK_LOG.lock()
            && last.is_none_or(|t| t.elapsed() > Duration::from_secs(2))
        {
            let popout_count = workspace.active_dashboard().popout.len();
            log::trace!(
                "[tick] main={:?}, debug_term={:?}, popouts={}",
                window_state.main_window.id,
                modals.debug_terminal.window(),
                popout_count
            );
            *last = Some(now);
        }
    }
}

fn expected_streams(workspace: &WorkspaceState) -> Vec<exchange::adapter::StreamKind> {
    let tickers_info = workspace.sidebar.tickers_info();
    workspace
        .active_dashboard()
        .configured_market_streams(|ticker| tickers_info.get(ticker).and_then(|opt| *opt))
}

fn connectivity_task(
    market: &mut MarketServices,
    gex: &mut GexServices,
    workspace: &mut WorkspaceState,
    main_window_id: window::Id,
    expected_streams: &[exchange::adapter::StreamKind],
    now: Instant,
) -> Task<Message> {
    let sync_transition = market
        .market_connectivity
        .sync_expected(expected_streams, now);
    let transition = if sync_transition != market_service::ConnectivityTransition::None {
        sync_transition
    } else {
        market.market_connectivity.tick(now)
    };
    apply_connectivity_transition(transition, market, gex, workspace, main_window_id)
}

fn sync_gex(gex: &mut GexServices, workspace: &mut WorkspaceState, now: Instant) {
    let consumers = workspace
        .layout_manager
        .iter_dashboards()
        .flat_map(Dashboard::gex_consumers)
        .collect::<Vec<_>>();
    if consumers != gex.last_submitted_consumers {
        gex.gex_coordinator.set_consumers(consumers.clone());
        gex.last_submitted_consumers = consumers;
    }
    let revision = gex.gex_coordinator.state_revision();
    let active_layout = workspace
        .layout_manager
        .active_layout_id()
        .map(|layout| layout.unique);
    let periodic_due = gex
        .last_periodic_gex_sync
        .is_none_or(|last| now.saturating_duration_since(last) >= Duration::from_secs(1));
    let should_sync = gex.last_synced_gex_revision != Some(revision)
        || gex.last_synced_gex_layout != active_layout
        || periodic_due;
    if !should_sync {
        return;
    }
    sync_gex_dashboard(gex, workspace, exchange::UnixMs::now());
    gex.last_synced_gex_revision = Some(gex.gex_coordinator.state_revision());
    gex.last_synced_gex_layout = active_layout;
    if periodic_due {
        gex.last_periodic_gex_sync = Some(now);
    }
}

fn startup_dependencies_ready(
    workspace: &WorkspaceState,
    window_state: &WindowState,
    market: &MarketServices,
    gex: &GexServices,
) -> bool {
    let mut dashboard = workspace
        .active_dashboard()
        .startup_load_status(window_state.main_window.id);
    if gex.deribit_options_client.is_none() {
        dashboard.loading_gex = 0;
    }

    !workspace.sidebar.is_metadata_loading()
        && dashboard.is_ready()
        && market.market_connectivity.is_online()
}

fn startup_task(
    window_state: &mut WindowState,
    workspace: &mut WorkspaceState,
    market: &MarketServices,
    gex: &GexServices,
    modals: &mut ModalState,
    expected_stream_count: usize,
    now: Instant,
) -> Task<Message> {
    let startup_ready = startup_dependencies_ready(workspace, window_state, market, gex);
    let startup_completed = window_state.startup_loading.observe(startup_ready, now);
    if !startup_completed {
        return Task::none();
    }

    log::info!(
        "STARTUP Ready | elapsed_ms={} panes={} streams={}",
        now.duration_since(window_state.startup_loading.started_at)
            .as_millis(),
        workspace
            .active_dashboard()
            .startup_load_status(window_state.main_window.id)
            .pane_count,
        expected_stream_count
    );
    let dashboard_window = open_main_dashboard_window(window_state);
    let popouts = open_startup_popouts(window_state, workspace);
    let debug_terminal = if modals.debug_terminal.enabled() {
        modals
            .debug_terminal
            .open(window_state.windowing_mode)
            .map(Message::DebugTerminal)
    } else {
        Task::none()
    };
    Task::batch([dashboard_window, popouts, debug_terminal])
}

fn open_startup_popouts(
    window_state: &WindowState,
    workspace: &mut WorkspaceState,
) -> Task<Message> {
    if !window_state.windowing_mode.allows_native_popout() {
        return Task::none();
    }
    let Some(layout_id) = workspace
        .layout_manager
        .active_layout_id()
        .map(|id| id.unique)
    else {
        return Task::none();
    };

    workspace
        .layout_manager
        .get_mut(layout_id)
        .map(|layout| {
            layout
                .dashboard
                .open_popout_windows()
                .map(move |event| Message::Dashboard {
                    layout_id: Some(layout_id),
                    event,
                })
        })
        .unwrap_or_else(Task::none)
}

fn open_main_dashboard_window(window_state: &mut WindowState) -> Task<Message> {
    let old_window = window_state.main_window.id;
    let target = window_state.startup_main_window_target;
    let config = window::Settings {
        size: target.size,
        position: target.position,
        exit_on_close_request: false,
        ..window::settings()
    };
    let (new_window, open) = window::open(config);
    window_state.closing_startup_window = Some(old_window);
    window_state.main_window = window::Window::new(new_window);

    #[cfg(target_os = "windows")]
    let open = open.then(window::docking::register_main);
    #[cfg(not(target_os = "windows"))]
    let open = open.discard();
    Task::batch([window::close(old_window), open])
}

fn cache_load_tasks(gex: &mut GexServices, now: exchange::UnixMs) -> Vec<Task<Message>> {
    gex.gex_coordinator
        .take_cache_load_requests(now)
        .into_iter()
        .map(|request: connector::gex::GexCacheLoadRequest| {
            Task::perform(
                connector::gex::execute_cache_load(request),
                Message::GexCacheLoadCompleted,
            )
        })
        .collect()
}

fn gex_fetch_tasks(gex: &mut GexServices, now: exchange::UnixMs) -> Vec<Task<Message>> {
    let gex_fetch_epoch = gex.gex_coordinator.persistence_epoch();
    let chain_tasks = if let Some(client) = gex.deribit_options_client.clone() {
        gex.gex_coordinator
            .due_fetches(now, true)
            .into_iter()
            .map(|request| {
                let instruments = gex.gex_coordinator.instruments_for(request.key());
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
    let proxy_tasks = if let Some(client) = gex.gex_monitor_client.clone() {
        gex.gex_coordinator
            .due_proxy_fetches(now, true)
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
    let quantwheel_tasks = if let Some(client) = gex.quantwheel_gex_client.clone() {
        gex.gex_coordinator
            .due_quantwheel_fetches(now, true)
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
    let derive_instrument_tasks = if let Some(client) = gex.derive_options_client.clone() {
        gex.gex_coordinator
            .due_derive_instrument_fetches(now, true)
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
    let derive_trade_tasks = if let Some(client) = gex.derive_options_client.clone() {
        gex.gex_coordinator
            .due_derive_trade_fetches(now, true)
            .into_iter()
            .map(|request| {
                let instruments = gex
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

    [
        chain_tasks,
        proxy_tasks,
        quantwheel_tasks,
        derive_instrument_tasks,
        derive_trade_tasks,
    ]
    .into_iter()
    .flatten()
    .collect()
}

fn update_check_task(settings: &mut SettingsState, now: Instant) -> Task<Message> {
    let utc_now = chrono::Utc::now();
    if settings.update.should_run_periodic_check(now, utc_now)
        && settings.update.begin_check(false, now, utc_now)
    {
        let installed = settings.update.installed.clone();
        let snapshot = settings.update.cached_snapshot.clone();
        let proxy = settings.network_config.proxy.clone();
        Task::perform(
            update::check_for_updates(
                installed,
                update::TargetPlatform::current(),
                proxy,
                snapshot,
            ),
            Message::UpdateCheckCompleted,
        )
    } else {
        Task::none()
    }
}

fn chart_tick(
    workspace: &mut WorkspaceState,
    market: &MarketServices,
    main_window_id: window::Id,
    now: Instant,
) -> Task<Message> {
    let data_sources = Arc::clone(&market.data_sources);
    workspace
        .active_dashboard_mut()
        .tick(now, &data_sources, main_window_id)
        .map(move |msg| Message::Dashboard {
            layout_id: None,
            event: msg,
        })
}
